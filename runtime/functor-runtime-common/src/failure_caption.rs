//! The caption under a failure's GIF: which part of `invariant` was false,
//! its two sides, and the model fields the failing step changed.

use std::collections::HashSet;
use std::rc::Rc;

use functor_lang::value::HostData;
use functor_lang::Value;

use crate::functor_lang_prelude::{FunctorLangColor, FunctorLangVec3};
use crate::functor_lang_producer::{bounded_display, EXPOSED};
use crate::link_overlay::{Shape, CYAN, PINK, WHITE};
use crate::overlay_font::{self, Style};

/// Changed fields shown; the rest are counted.
const FIELDS: usize = 4;
/// Bytes of one value.
const VALUE_BYTES: usize = 32;
/// Values compared before the walk stops, for a huge model.
const COMPARED: usize = 20_000;

/// Pixels.
const MARGIN: f32 = 12.0;
const TEXT: f32 = 10.0;
const GAP: f32 = 8.0;

/// The false operand of `invariant`'s `&&`s, as written, and its sides when
/// it is a comparison (`15 > 15`).
pub type Condition = (String, Option<String>);

/// What a failing step shows of its cause; both empty when unknown.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FailureDetails {
    pub condition: Option<Condition>,
    /// `path: before → after`, those the condition names first.
    pub changed: Vec<String>,
}

/// The caption's lines, laid out `width` pixels wide: the shapes, in pixels
/// from the bottom-left corner, and the height.
pub fn layout(heading: &str, message: &str, details: &FailureDetails, width: u32) -> (Vec<Shape>, u32) {
    let max = width as f32 - 2.0 * MARGIN;
    let mut lines = Vec::new();
    let mut add = |text: &str, color, style, most| {
        for text in overlay_font::wrap_in(text, TEXT, style, max, most) {
            lines.push((text, color, style));
        }
    };
    add(heading, PINK, Style::LABEL, 1);
    match &details.condition {
        Some((condition, sides)) => {
            add(condition, WHITE, Style::REGULAR, 2);
            if let Some(sides) = sides {
                add(&format!("{sides} is false"), CYAN, Style::REGULAR, 2);
            }
        }
        None => {
            let message = message.strip_prefix("[functor-lang] ").unwrap_or(message);
            // `changed` says it, on a line of its own.
            let message = message.strip_suffix(EXPOSED).unwrap_or(message);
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

/// A false comparison's sides, each cut short so both and the operator show.
pub fn compared((lhs, op, rhs): (Value, &'static str, Value)) -> String {
    format!("{} {op} {}", bounded_display(&lhs, VALUE_BYTES), bounded_display(&rhs, VALUE_BYTES))
}

/// The fields that differ between two models, as `path: before → after`:
/// first those `condition` reads (`m.piece.y` for `piece.y`), then those it
/// shares a name with, then the rest, each in the model's order.
pub fn changed_fields(before: &Value, after: &Value, condition: &str) -> Vec<String> {
    let mut found = differences(before, after);
    let words: Vec<&str> = names(condition).collect();
    found.sort_by_key(|(path, _)| {
        if !names(path).any(|name| words.contains(&name)) {
            2
        } else if !reads(condition, path) {
            1
        } else {
            0
        }
    });
    found.into_iter().map(|(path, change)| format!("{path}: {change}")).collect()
}

/// Whether `condition` reads `path` off a variable: `m.piece.y` reads
/// `piece.y`, not `y`.
fn reads(condition: &str, path: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    condition.match_indices(&format!(".{path}")).any(|(at, found)| {
        !condition[..at].trim_end_matches(word).ends_with('.')
            && !condition[at + found.len()..].starts_with(word)
    })
}

fn names(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|name| !name.is_empty())
}

/// Every `(path, change)`, in the model's order. A work list, not recursion:
/// a model may nest deeper than the stack.
fn differences(before: &Value, after: &Value) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut pending = vec![(String::new(), before, after)];
    for _ in 0..COMPARED {
        let Some((path, before, after)) = pending.pop() else { break };
        let mut inner = Vec::new();
        let mut pair = |before, after, name: &dyn Fn() -> String| {
            if inner.len() < COMPARED && !same(before, after) {
                inner.push((name(), before, after));
            }
        };
        let field = |name: &str| if path.is_empty() { name.into() } else { format!("{path}.{name}") };
        let change = match (before, after) {
            (Value::Record(a), Value::Record(b))
                if a.iter().map(|f| &f.0).eq(b.iter().map(|f| &f.0)) =>
            {
                for ((name, a), (_, b)) in a.iter().zip(b.iter()) {
                    pair(a, b, &|| field(name));
                }
                None
            }
            (Value::List(a), Value::List(b)) | (Value::Tuple(a), Value::Tuple(b))
                if a.len() == b.len() =>
            {
                for (index, (a, b)) in a.iter().zip(b.iter()).enumerate() {
                    pair(a, b, &|| format!("{path}[{index}]"));
                }
                None
            }
            (Value::Variant { ctor, args: a }, Value::Variant { ctor: other, args: b })
                if ctor == other && a.len() == b.len() =>
            {
                // `Option.Some` reads as `Some`.
                let name = ctor.rsplit('.').next().unwrap_or(ctor);
                for (index, (a, b)) in a.iter().zip(b.iter()).enumerate() {
                    pair(a, b, &|| format!("{}[{index}]", field(name)));
                }
                None
            }
            (Value::Map(a), Value::Map(b)) if a.iter().map(|e| &e.0).eq(b.iter().map(|e| &e.0)) => {
                for ((key, a), (_, b)) in a.iter().zip(b.iter()) {
                    pair(a, b, &|| format!("{path}[{key}]"));
                }
                None
            }
            (Value::List(a), Value::List(b)) => Some(format!("{} → {} items", a.len(), b.len())),
            (Value::Map(a), Value::Map(b)) if a.len() != b.len() => {
                Some(format!("{} → {} entries", a.len(), b.len()))
            }
            _ => leaf_change(before, after),
        };
        // The last goes on first, so they come off in order.
        pending.extend(inner.into_iter().rev());
        if let Some(change) = change {
            found.push((if path.is_empty() { "model".into() } else { path }, change));
        }
    }
    found
}

/// Whether two models are equal, records in any field order. A work list, as
/// in [`differences`], but not cut short.
pub fn equal(a: &Value, b: &Value) -> bool {
    let mut pending = vec![(a, b)];
    // A shared value is compared once, not once per path to it.
    let mut seen = HashSet::new();
    while let Some((a, b)) = pending.pop() {
        if same(a, b) {
            continue;
        }
        let mut again = |a: *const (), b: *const ()| !seen.insert((a, b));
        match (a, b) {
            (Value::Record(a), Value::Record(b)) if a.len() == b.len() => {
                if again(Rc::as_ptr(a).cast(), Rc::as_ptr(b).cast()) {
                    continue;
                }
                for (index, (name, a)) in a.iter().enumerate() {
                    let named = |field: &&(String, Value)| field.0 == *name;
                    match b.get(index).filter(named).or_else(|| b.iter().find(named)) {
                        Some((_, b)) => pending.push((a, b)),
                        None => return false,
                    }
                }
            }
            (Value::List(a), Value::List(b)) | (Value::Tuple(a), Value::Tuple(b))
                if a.len() == b.len() =>
            {
                if !again(Rc::as_ptr(a).cast(), Rc::as_ptr(b).cast()) {
                    pending.extend(a.iter().zip(b.iter()));
                }
            }
            (Value::Variant { ctor, args: a }, Value::Variant { ctor: other, args: b })
                if ctor == other && a.len() == b.len() =>
            {
                if !again(Rc::as_ptr(a).cast(), Rc::as_ptr(b).cast()) {
                    pending.extend(a.iter().zip(b.iter()));
                }
            }
            (Value::Map(a), Value::Map(b)) if a.len() == b.len() => {
                if again(a.root_ptr(), b.root_ptr()) {
                    continue;
                }
                for ((key, a), (other, b)) in a.iter().zip(b.iter()) {
                    if key != other {
                        return false;
                    }
                    pending.push((a, b));
                }
            }
            (Value::HostData(a), Value::HostData(b)) if same_host(a, b) => {}
            (Value::Closure(a), Value::Closure(b)) if Rc::ptr_eq(a, b) => {}
            (Value::Partial(a), Value::Partial(b)) if Rc::ptr_eq(a, b) => {}
            // They print their names.
            (Value::Ctor { .. }, Value::Ctor { .. })
            | (Value::Builtin(_), Value::Builtin(_))
            | (Value::HostFn(_), Value::HostFn(_))
                if a.to_string() == b.to_string() => {}
            _ => return false,
        }
    }
    true
}

/// Whether two host values are one, or equal ones of the plain kinds models
/// keep. Others can't be compared.
fn same_host(a: &Rc<dyn HostData>, b: &Rc<dyn HostData>) -> bool {
    fn both<'a, T: 'static>(a: &'a dyn HostData, b: &'a dyn HostData) -> Option<(&'a T, &'a T)> {
        Some((a.as_any().downcast_ref()?, b.as_any().downcast_ref()?))
    }
    let (x, y) = (&**a, &**b);
    Rc::ptr_eq(a, b)
        || both::<FunctorLangVec3>(x, y).is_some_and(|(x, y)| x.0 == y.0)
        || both::<FunctorLangColor>(x, y).is_some_and(|(x, y)| x.0 == y.0)
}

/// Whether two values are equal at a glance: one shared, or equal scalars.
fn same(before: &Value, after: &Value) -> bool {
    match (before, after) {
        (Value::Number(a), Value::Number(b)) => a == b || (a.is_nan() && b.is_nan()),
        (Value::String(a), Value::String(b)) => a == b,
        (Value::Bool(a), Value::Bool(b)) => a == b,
        (Value::List(a), Value::List(b)) | (Value::Tuple(a), Value::Tuple(b)) => Rc::ptr_eq(a, b),
        (Value::Record(a), Value::Record(b)) => Rc::ptr_eq(a, b),
        (Value::Map(a), Value::Map(b)) => a.root_ptr() == b.root_ptr(),
        (Value::Variant { ctor, args: a }, Value::Variant { ctor: other, args: b }) => {
            ctor == other && (Rc::ptr_eq(a, b) || (a.is_empty() && b.is_empty()))
        }
        _ => false,
    }
}

/// `before → after`; `None` for two that print alike and can't be compared,
/// as functions can't.
fn leaf_change(before: &Value, after: &Value) -> Option<String> {
    if same(before, after) {
        return None;
    }
    let (a, b) = (short(before), short(after));
    if a != b {
        return Some(format!("{a} → {b}"));
    }
    match (before, after) {
        // Too close to tell apart rounded: in full.
        (Value::Number(a), Value::Number(b)) => Some(format!("{a} → {b}")),
        // Alike only as far as they are shown.
        _ => a.ends_with('…').then(|| "changed".into()),
    }
}

fn short(value: &Value) -> String {
    match value {
        Value::Number(n) if n.fract() != 0.0 && n.abs() >= 0.001 => format!("{n:.3}"),
        _ => bounded_display(value, VALUE_BYTES),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functor_lang_prelude::FunctorLangAngle;
    use functor_lang::{pmap::PMap, value::MapKey};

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

    /// Past what the caption compares, too.
    #[test]
    fn equal_compares_all_of_a_model() {
        let model = |last: f64| {
            let point = |n| Value::Record(Rc::new(vec![("n".into(), Value::Number(n))]));
            let mut points: Vec<Value> = (0..COMPARED).map(|n| point(n as f64)).collect();
            points.insert(0, point(last));
            points.push(point(last));
            Value::List(Rc::new(points))
        };
        assert!(equal(&model(1.0), &model(1.0)));
        assert!(!equal(&model(1.0), &model(2.0)));
        let source = "{ at: Option.Some((1.0, 2.0)), by: Map.fromList([(\"a\", [1.0])]) }";
        assert!(equal(&value(source), &value(source)));
        assert!(equal(&value("{ a: 1.0, b: 2.0 }"), &value("{ b: 2.0, a: 1.0 }")));
        for (from, to) in [("2.0", "3.0"), ("[1.0]", "[4.0]"), ("\"a\"", "\"b\""), ("[1.0]", "[1.0, 1.0]"), ("by", "of")] {
            assert!(!equal(&value(source), &value(&source.replace(from, to))), "{from} → {to}");
        }

        let host = |x| Value::HostData(Rc::new(FunctorLangVec3((x, 0.0, 0.0))));
        assert!(equal(&host(1.0), &host(1.0)) && !equal(&host(1.0), &host(2.0)));
        let color = |r| Value::HostData(Rc::new(FunctorLangColor((r, 0.0, 0.0))));
        assert!(equal(&color(1.0), &color(1.0)) && !equal(&color(1.0), &color(0.5)));
        assert!(!equal(&color(1.0), &host(1.0)));
        // They print alike.
        assert!(!equal(&value("(x) => x"), &value("(x) => 2.0 * x")));

        let named = value("List.map");
        assert!(equal(&named, &named.clone()) && !equal(&named, &value("List.filter")));

        // 2^64 paths to one leaf.
        let tuple = |inner: Value| Value::Tuple(Rc::new(vec![inner.clone(), inner]));
        let map = |inner: Value| {
            let entries = ["a", "b"].map(|key| (MapKey::String(key.into()), inner.clone()));
            Value::Map(PMap::from_sorted(entries.into()).0)
        };
        for wrap in [&tuple as &dyn Fn(Value) -> Value, &map] {
            let shared = |leaf| (0..64).fold(Value::Number(leaf), |inner, _| wrap(inner));
            assert!(equal(&shared(1.0), &shared(1.0)) && !equal(&shared(1.0), &shared(2.0)));
        }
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
        let turned = |deg| {
            let yaw = FunctorLangAngle(crate::math::Angle::from_degrees(deg));
            Value::Record(Rc::new(vec![("yaw".into(), Value::HostData(Rc::new(yaw)))]))
        };
        assert_eq!(changed_fields(&turned(45.0), &turned(90.0), ""), ["yaw: 45deg → 90deg"]);
    }

    #[test]
    fn changed_fields_look_inside_maps_and_variants() {
        let model = |hp: f64, rows: f64, name: &str| {
            let entries: Vec<String> = (0..40)
                .map(|n| format!("({n}.0, {:?})", if n == 30 { hp } else { 100.0 }))
                .collect();
            let entries = entries.join(", ");
            value(&format!(
                "{{ hp: Map.fromList([{entries}]), phase: Option.Some((\"{name}\", {rows:?})), f: (x) => x }}"
            ))
        };
        let long = "a".repeat(60);
        assert_eq!(
            changed_fields(&model(42.5, 1.0, &long), &model(41.5, 2.0, &format!("{long}b")), ""),
            ["hp[30]: 42.500 → 41.500", "phase.Some[0][0]: changed", "phase.Some[0][1]: 1 → 2"]
        );
        assert_eq!(
            changed_fields(&value("Map.fromList([(1.0, 1.0)])"), &value("Map.fromList([])"), ""),
            ["model: 1 → 0 entries"]
        );
    }

    #[test]
    fn the_field_the_condition_reads_comes_before_its_namesakes() {
        let model = |y: f64| value(&format!("{{ enemies: [{{ y: {y:?} }}], other: {y:?}, y: {y:?}, player: {{ y: {y:?} }} }}"));
        assert_eq!(
            changed_fields(&model(1.0), &model(0.0), "m.player.y > 0.0"),
            ["player.y: 1 → 0", "enemies[0].y: 1 → 0", "y: 1 → 0", "other: 1 → 0"]
        );
    }

    #[test]
    fn unchanged_variants_leave_room_for_what_changed() {
        let none = vec!["Option.None"; 20_001].join(", ");
        let model = |hp: f64| value(&format!("{{ slots: [{none}], hp: {hp:?} }}"));
        assert_eq!(changed_fields(&model(2.0), &model(1.0), ""), ["hp: 2 → 1"]);
    }

    #[test]
    fn a_long_side_leaves_room_for_the_other() {
        let long = value(&format!("[{}]", vec!["1.0"; 200].join(", ")));
        let text = compared((long, "==", value("[2.0]")));
        assert!(text.len() < 50 && text.ends_with("… == [2]"), "{text}");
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
        let (shapes, height) = layout("INVARIANT FAILED AT FRAME 130", "", &details, 480);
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
            layout("INVARIANT FAILED AT FRAME 3", "[functor-lang] invariant error at a.fun:1:2: no", &Default::default(), 480);
        assert!(matches!(&shapes[1], Shape::Text { text, .. } if text == "invariant error at a.fun:1:2: no"));
    }
}
