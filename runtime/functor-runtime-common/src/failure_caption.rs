//! The caption under a failure's GIF: which part of `invariant` was false,
//! its two sides, and the model fields the failing step changed.

use functor_lang::Value;

use crate::link_overlay::{Shape, CYAN, PINK, WHITE};
use crate::overlay_font::{self, Style};

/// Changed fields shown; the rest are counted.
const FIELDS: usize = 4;
/// Characters of one value.
const VALUE_CHARS: usize = 32;

/// Pixels.
const MARGIN: f32 = 12.0;
const TEXT: f32 = 10.0;
const GAP: f32 = 8.0;

/// What a failing step shows of its cause; both empty when unknown.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FailureDetails {
    /// The false operand of `invariant`'s `&&`s, as written, and its sides
    /// when it is a comparison (`15 > 15`).
    pub condition: Option<(String, Option<String>)>,
    /// `path: before → after`, those the condition names first.
    pub changed: Vec<String>,
}

/// The caption's lines, laid out `width` pixels wide: the shapes, in pixels
/// from the bottom-left corner, and the height.
pub fn layout(frame: u64, message: &str, details: &FailureDetails, width: u32) -> (Vec<Shape>, u32) {
    let max = width as f32 - 2.0 * MARGIN;
    let mut lines = Vec::new();
    let mut add = |text: &str, color, style, most| {
        for text in overlay_font::wrap_in(text, TEXT, style, max, most) {
            lines.push((text, color, style));
        }
    };
    add(&format!("INVARIANT FAILED AT FRAME {frame}"), PINK, Style::LABEL, 1);
    match &details.condition {
        Some((condition, sides)) => {
            add(condition, WHITE, Style::REGULAR, 2);
            if let Some(sides) = sides {
                add(&format!("{sides} is false"), CYAN, Style::REGULAR, 1);
            }
        }
        None => {
            let message = message.strip_prefix("[functor-lang] ").unwrap_or(message);
            add(message, WHITE, Style::REGULAR, 2);
        }
    }
    for field in details.changed.iter().take(FIELDS) {
        add(field, WHITE, Style::REGULAR, 1);
    }
    let more = details.changed.len().saturating_sub(FIELDS);
    if more > 0 {
        add(&format!("and {more} more changed"), WHITE, Style::REGULAR, 1);
    }
    let height = 2.0 * MARGIN + lines.len() as f32 * (TEXT + GAP) - GAP;
    let shapes = lines.into_iter().enumerate().map(|(row, (text, color, style))| Shape::Text {
        at: [MARGIN, height - MARGIN - row as f32 * (TEXT + GAP)],
        size: TEXT,
        color,
        text,
        style: Some(style),
    });
    (shapes.collect(), height as u32)
}

/// The fields that differ between two models, as `path: before → after`,
/// those whose last name `condition` mentions first.
pub fn changed_fields(before: &Value, after: &Value, condition: &str) -> Vec<String> {
    let mut found = Vec::new();
    walk(String::new(), before, after, &mut found);
    let words: Vec<&str> =
        condition.split(|c: char| !c.is_alphanumeric() && c != '_').collect();
    // Stable: otherwise in the model's order.
    found.sort_by_key(|(path, _)| {
        let name = path.rsplit('.').next().unwrap_or(path);
        !words.contains(&name.split('[').next().unwrap_or(name))
    });
    found.into_iter().map(|(path, change)| format!("{path}: {change}")).collect()
}

fn walk(path: String, before: &Value, after: &Value, found: &mut Vec<(String, String)>) {
    let items = |list: &[Value], other: &[Value], found: &mut Vec<_>| {
        for (index, (before, after)) in list.iter().zip(other).enumerate() {
            walk(format!("{path}[{index}]"), before, after, found);
        }
    };
    match (before, after) {
        (Value::Record(a), Value::Record(b)) if a.iter().map(|f| &f.0).eq(b.iter().map(|f| &f.0)) => {
            for ((name, before), (_, after)) in a.iter().zip(b.iter()) {
                let path = if path.is_empty() { name.clone() } else { format!("{path}.{name}") };
                walk(path, before, after, found);
            }
        }
        (Value::List(a), Value::List(b)) if a.len() == b.len() => items(a, b, found),
        (Value::Tuple(a), Value::Tuple(b)) if a.len() == b.len() => items(a, b, found),
        (Value::List(a), Value::List(b)) => {
            found.push((path, format!("{} → {} items", a.len(), b.len())))
        }
        _ => {
            let (long_a, long_b) = (before.to_string(), after.to_string());
            if long_a == long_b {
                return;
            }
            let (a, b) = (short(before, &long_a), short(after, &long_b));
            // Too close to tell apart rounded: in full.
            let change =
                if a == b { format!("{long_a} → {long_b}") } else { format!("{a} → {b}") };
            let path = if path.is_empty() { "model".to_string() } else { path };
            found.push((path, change));
        }
    }
}

fn short(value: &Value, long: &str) -> String {
    match value {
        Value::Number(n) if n.fract() != 0.0 && n.abs() >= 0.001 => format!("{n:.3}"),
        _ => match long.char_indices().nth(VALUE_CHARS) {
            Some((end, _)) => format!("{}…", &long[..end]),
            None => long.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(source: &str) -> Value {
        let project =
            functor_lang::project::load_single_source("Game", &format!("let m = {source}\n"))
                .ok()
                .expect("parses");
        functor_lang::Session::load(&project.module, &mut functor_lang::NoHost)
            .ok()
            .expect("loads")
            .global("m")
            .expect("m")
    }

    #[test]
    fn changed_fields_name_paths_the_conditions_first() {
        let before = value("{ t: 0.1, piece: { x: 3.0, y: 16.0 }, board: [1.0, 2.0], log: [1.0] }");
        let after = value("{ t: 0.11666, piece: { x: 3.0, y: 15.0 }, board: [1.0, 5.0], log: [] }");
        assert_eq!(
            changed_fields(&before, &after, "m.piece.y > 15.0"),
            ["piece.y: 16 → 15", "t: 0.100 → 0.117", "board[1]: 2 → 5", "log: 1 → 0 items"]
        );
        assert!(changed_fields(&before, &before, "").is_empty());
    }

    #[test]
    fn close_numbers_print_in_full_and_a_bare_model_has_a_name() {
        assert_eq!(
            changed_fields(&value("1.00001"), &value("1.00002"), ""),
            ["model: 1.00001 → 1.00002"]
        );
    }

    #[test]
    fn the_caption_fits_its_width_and_counts_what_it_leaves_out() {
        let details = FailureDetails {
            condition: Some(("m.y > 15.0 ".repeat(40), Some("15 > 15".into()))),
            changed: (0..6).map(|n| format!("f{n}: 0 → 1")).collect(),
        };
        let (shapes, height) = layout(130, "", &details, 480);
        let texts: Vec<&str> = shapes
            .iter()
            .map(|shape| match shape {
                Shape::Text { at, size, text, style, .. } => {
                    let right = at[0] + overlay_font::width_in(text, *size, style.unwrap());
                    assert!(right <= 480.0 && at[1] <= height as f32 && at[1] - size >= 0.0);
                    text.as_str()
                }
                _ => panic!("text only"),
            })
            .collect();
        assert_eq!(texts.len(), 9, "{texts:?}");
        assert_eq!(texts[0], "INVARIANT FAILED AT FRAME 130");
        assert!(texts[2].ends_with('…'));
        assert_eq!(texts[3], "15 > 15 is false");
        assert_eq!(texts[8], "and 2 more changed");
    }

    #[test]
    fn without_a_condition_the_caption_is_the_message() {
        let (shapes, _) =
            layout(3, "[functor-lang] invariant error at a.fun:1:2: no", &Default::default(), 480);
        assert!(matches!(&shapes[1], Shape::Text { text, .. } if text == "invariant error at a.fun:1:2: no"));
    }
}
