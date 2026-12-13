//! The GL-free half of `Scene.text`: a string laid out as glyph quads of the
//! Inter MSDF atlas (`overlay_font`) in the text's own plane, cached by
//! content so a label that doesn't change is laid out once.
//!
//! `Scene.textMono` sets it in the atlas's monospace face instead, as a grid
//! of cells.
//!
//! Units: one line box is 1 tall, so `Scene.scale(s)` makes lines `s` tall.
//! X runs along the line, Y up; the text reads from +Z.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use super::Aabb;
use crate::overlay_font;

/// How a `Scene.text` leaf is set: a label (`width: None`) centres each
/// line and breaks only at `\n`; a block wraps to `width`, its lines
/// left-aligned. `mono` is a grid of cells instead, from its top-left
/// corner at the origin: it breaks only at `\n`.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TextLayout {
    /// Wrap at this width (line boxes).
    pub width: Option<f32>,
    /// At most this many lines; the last is cut with an ellipsis.
    pub lines: u32,
    /// Set in the monospace face (`Scene.textMono`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mono: bool,
}

impl TextLayout {
    /// `Scene.text`.
    pub const LABEL: TextLayout = TextLayout {
        width: None,
        lines: u32::MAX,
        mono: false,
    };
    /// `Scene.textMono`.
    pub const MONO: TextLayout = TextLayout {
        mono: true,
        ..TextLayout::LABEL
    };
}

/// From one line's top to the next's, in line boxes: room for descenders.
pub const LINE_PITCH: f32 = 1.25;

/// One glyph: its quad in the text plane and its atlas cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlyphQuad {
    /// Left, bottom, right, top.
    pub rect: [f32; 4],
    /// Atlas UV: left, top, right, bottom (V down, as the atlas rows).
    pub uv: [f32; 4],
}

/// A laid-out text: its glyphs and their bounds (z = 0), for culling.
#[derive(Debug, Clone)]
pub struct LaidText {
    pub quads: Arc<[GlyphQuad]>,
    pub bounds: Aabb,
}

/// The quads of `text` set by `layout`, centred on the origin (a block's
/// middle; each line aligned within the block's width). Remembered by
/// content, so a label that doesn't change lays out once.
pub fn layout(text: &str, layout: TextLayout) -> LaidText {
    // Keyed by a hash, the text kept to confirm a hit: a lookup — once per
    // label per pass — allocates nothing.
    type Entry = (String, TextLayout, LaidText);
    thread_local! {
        static MEMO: RefCell<HashMap<u64, Entry>> = RefCell::default();
    }
    let key = {
        use std::hash::{Hash, Hasher};
        let mut hasher = crate::host_registry::FxHasher::default();
        text.hash(&mut hasher);
        (layout.width.map(f32::to_bits), layout.lines, layout.mono).hash(&mut hasher);
        hasher.finish()
    };
    let hit = MEMO.with_borrow(|memo| {
        memo.get(&key)
            .filter(|(t, l, _)| t == text && *l == layout)
            .map(|(_, _, laid)| laid.clone())
    });
    if let Some(hit) = hit {
        return hit;
    }
    let quads = layout_uncached(text, layout);
    let mut bounds = Aabb::empty();
    for quad in quads.iter() {
        let [l, b, r, t] = quad.rect;
        bounds.extend(cgmath::vec3(l, b, 0.0));
        bounds.extend(cgmath::vec3(r, t, 0.0));
    }
    let laid = LaidText { quads, bounds };
    MEMO.with_borrow_mut(|memo| {
        // Far above a scene's distinct labels; past it, they lay out again.
        if memo.len() >= 16384 {
            memo.clear();
        }
        memo.insert(key, (text.to_string(), layout, laid.clone()));
    });
    laid
}

/// `text`'s lines: each `\n`-separated paragraph wrapped to the width,
/// at most `lines` in all (the last cut with an ellipsis).
fn lines_of(text: &str, layout: TextLayout) -> Vec<String> {
    let style = overlay_font::Style::REGULAR;
    let budget = layout.lines as usize;
    let mut out: Vec<String> = Vec::new();
    let paragraphs: Vec<&str> = text.split('\n').map(|p| p.strip_suffix('\r').unwrap_or(p)).collect();
    for (k, paragraph) in paragraphs.iter().enumerate() {
        let left = budget - out.len();
        if left == 0 {
            break;
        }
        let more = k + 1 < paragraphs.len();
        let lines = match layout.width {
            Some(width) => {
                // An empty paragraph is a blank line, as `\n\n` reads.
                let wrapped = overlay_font::wrap_in(paragraph, 1.0, style, width, left);
                if wrapped.is_empty() { vec![String::new()] } else { wrapped }
            }
            None => vec![paragraph.to_string()],
        };
        out.extend(lines);
        // Paragraphs past the budget: mark the cut on the last line kept.
        if more && out.len() >= budget {
            if let Some(last) = out.last_mut().filter(|last| !last.ends_with('\u{2026}')) {
                let width = layout.width.unwrap_or(f32::INFINITY);
                *last = overlay_font::fit_in(&format!("{last}\u{2026}"), 1.0, style, width);
            }
            break;
        }
    }
    out.truncate(budget);
    out
}

/// `glyph`'s quad with its pen at `x` on `baseline`, in an em of `em`; none
/// for an empty cell (a space).
fn quad(glyph: &overlay_font::Glyph, x: f32, baseline: f32, em: f32) -> Option<GlyphQuad> {
    let (aw, ah) = (overlay_font::ATLAS_WIDTH as f32, overlay_font::ATLAS_HEIGHT as f32);
    let [cx, cy, cw, ch] = glyph.cell.map(f32::from);
    let [l, b, r, t] = glyph.plane;
    (cw > 0.0 && ch > 0.0).then(|| GlyphQuad {
        rect: [x + l * em, baseline + b * em, x + r * em, baseline + t * em],
        uv: [cx / aw, cy / ah, (cx + cw) / aw, (cy + ch) / ah],
    })
}

/// How much a box-drawing or block glyph grows about its cell's centre.
const JOIN: f32 = 1.06;

/// `text` as a grid of the monospace face's cells, its top-left corner at
/// the origin: row `r`, column `c` is the cell from `(c, -r)` advances and
/// pitches. A zero-width mark takes no cell (and is not drawn).
fn mono_quads(text: &str) -> Arc<[GlyphQuad]> {
    use overlay_font::mono::{glyph, zero_width, ADVANCE, BASELINE, EM, PITCH};
    let mut quads = Vec::new();
    for (row, line) in text.split('\n').enumerate() {
        let baseline = -PITCH * row as f32 - BASELINE;
        let cells = line.chars().filter(|&c| c != '\r' && !zero_width(c));
        for (column, c) in cells.enumerate() {
            let x = ADVANCE * column as f32;
            let Some(mut quad) = quad(glyph(c), x, baseline, EM) else { continue };
            // Box drawing and blocks grow a little about the cell's centre, to
            // overlap the next cell's: two antialiased edges that only meet
            // leave a seam.
            if ('\u{2500}'..='\u{259F}').contains(&c) {
                let [cx, cy] = [x + ADVANCE / 2.0, -PITCH * (row as f32 + 0.5)];
                let grow = |v: f32, centre: f32| centre + (v - centre) * JOIN;
                let [l, b, r, t] = quad.rect;
                quad.rect = [grow(l, cx), grow(b, cy), grow(r, cx), grow(t, cy)];
            }
            quads.push(quad);
        }
    }
    quads.into()
}

fn layout_uncached(text: &str, layout: TextLayout) -> Arc<[GlyphQuad]> {
    if layout.mono {
        return mono_quads(text);
    }
    let style = overlay_font::Style::REGULAR;
    let lines = lines_of(text, layout);
    let widths: Vec<f32> = lines.iter().map(|l| overlay_font::width_in(l, 1.0, style)).collect();
    let block = layout
        .width
        .unwrap_or_else(|| widths.iter().cloned().fold(0.0, f32::max));
    let height = 1.0 + LINE_PITCH * (lines.len().max(1) - 1) as f32;
    let em = overlay_font::em(1.0);
    let mut quads = Vec::new();
    for (row, (line, width)) in lines.iter().zip(&widths).enumerate() {
        let left = match layout.width {
            Some(_) => -block / 2.0,
            None => -width / 2.0,
        };
        let top = height / 2.0 - LINE_PITCH * row as f32;
        overlay_font::place_in(line, 1.0, style, [left, top], |glyph, [x, baseline]| {
            quads.extend(quad(glyph, x, baseline, em));
        });
    }
    quads.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The distance field's range around an outline, in line boxes.
    const PAD: f32 = 0.16;

    fn bounds(quads: &[GlyphQuad]) -> [f32; 4] {
        quads.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, q| {
            [b[0].min(q.rect[0]), b[1].min(q.rect[1]), b[2].max(q.rect[2]), b[3].max(q.rect[3])]
        })
    }

    #[test]
    fn a_label_is_centred_one_line_box_tall() {
        let laid = layout("Hello", TextLayout::LABEL);
        let quads = &laid.quads;
        assert_eq!(quads.len(), 5);
        let [l, b, r, t] = bounds(quads);
        // The cull box is the quads' extent.
        assert_eq!(laid.bounds, Aabb::new([l, b, 0.0], [r, t, 0.0]));
        assert!((l + r).abs() < 0.1, "centred: {l} .. {r}");
        // Capitals fill the line box from its top (0.5); quads add the
        // field's padding (PAD) around each outline.
        assert!(t <= 0.5 + PAD && t > 0.3, "{t}");
        assert!(b >= -0.5 - 0.25 - PAD, "{b}");
        // Every UV sits inside the atlas.
        assert!(quads.iter().all(|q| q.uv.iter().all(|v| (0.0..=1.0).contains(v))));
    }

    #[test]
    fn spaces_draw_nothing_and_unknown_characters_draw_a_box() {
        assert_eq!(layout("a b", TextLayout::LABEL).quads.len(), 2);
        assert_eq!(layout("\u{4e2d}", TextLayout::LABEL).quads.len(), 1, "the missing-glyph box");
        assert!(layout("", TextLayout::LABEL).quads.is_empty());
    }

    #[test]
    fn a_block_wraps_within_its_width_and_aligns_each_line() {
        let text = "the quick brown fox jumps over the lazy dog";
        let set = TextLayout { width: Some(6.0), lines: 9, ..TextLayout::LABEL };
        let left = layout(text, set).quads;
        let [l, b, r, t] = bounds(&left);
        assert!(l >= -3.0 - PAD && r <= 3.0 + PAD, "inside the width: {l} .. {r}");
        assert!(t - b > 1.5, "more than one line: {b} .. {t}");
        // Left-aligned: the first glyph of every line starts at the block's edge.
        assert!((l + 3.0).abs() < PAD, "flush left: {l}");
        // Two lines at most: the second is cut with an ellipsis.
        let short = layout(text, TextLayout { lines: 2, ..set }).quads;
        assert!(short.len() < left.len());
    }

    #[test]
    fn a_newline_breaks_the_line() {
        let two = layout("ab\ncd", TextLayout::LABEL).quads;
        let [_, b, _, t] = bounds(&two);
        assert!(t - b > LINE_PITCH, "two rows: {b} .. {t}");
        // Past the line budget: the last kept line ends with an ellipsis.
        let cut = lines_of("one\ntwo\nthree", TextLayout { lines: 2, ..TextLayout::LABEL });
        assert_eq!(cut.len(), 2);
        assert!(cut[1].ends_with('\u{2026}'), "{cut:?}");
        // A blank paragraph is a blank line in a block.
        let block = TextLayout { width: Some(10.0), lines: 9, ..TextLayout::LABEL };
        assert_eq!(lines_of("a\n\nb", block), ["a", "", "b"]);
        // Windows line endings break the same way.
        assert_eq!(lines_of("a\r\nb", TextLayout::LABEL), ["a", "b"]);
    }

    #[test]
    fn mono_text_is_a_grid_of_cells() {
        use overlay_font::mono::{ADVANCE, PITCH};
        // Narrow and wide letters sit in the same columns, from the origin.
        let laid = layout("iiii\nmmmm", TextLayout::MONO).quads;
        assert_eq!(laid.len(), 8);
        let centre = |q: &GlyphQuad| (q.rect[0] + q.rect[2]) / 2.0;
        for column in 0..4 {
            let (i, m) = (&laid[column], &laid[4 + column]);
            assert!((centre(i) - centre(m)).abs() < 0.05, "column {column}");
            let cell = ADVANCE * (column as f32 + 0.5);
            assert!((centre(m) - cell).abs() < 0.05, "in its cell: {}", centre(m));
        }
        // Rows are a pitch apart, going down from the origin.
        assert!((laid[0].rect[1] - laid[4].rect[1] - PITCH).abs() < 1e-5);
        let [_, b, _, t] = bounds(&laid);
        assert!(t <= PAD && b >= -2.0 * PITCH - PAD, "{b} .. {t}");
        // Spaces hold their cells; a mark on a character takes none.
        let spaced = layout("\u{2588}\n  \u{2588}", TextLayout::MONO).quads;
        assert!((spaced[1].rect[0] - spaced[0].rect[0] - 2.0 * ADVANCE).abs() < 1e-5);
        let marked = layout("\u{26A0}\u{FE0F}x\r\ne\u{0301}x", TextLayout::MONO).quads;
        assert_eq!(marked.len(), 4);
        assert!((marked[1].rect[0] - marked[3].rect[0]).abs() < 1e-5, "both x in column 1");
        // Box drawing overlaps the next cell's; letters keep their size.
        let rule = layout("\u{2500}\u{2500}a", TextLayout::MONO).quads;
        let ink = 0.09375 * overlay_font::mono::EM;
        assert!(rule[0].rect[2] - ink > rule[1].rect[0] + ink + 0.02, "{rule:?}");
        let a = layout("a", TextLayout::MONO).quads[0].rect;
        assert!((rule[2].rect[2] - rule[2].rect[0] - (a[2] - a[0])).abs() < 1e-5);
        // The same string set proportionally is another layout.
        assert_ne!(layout("iiii", TextLayout::MONO).quads[3].rect, layout("iiii", TextLayout::LABEL).quads[3].rect);
    }

    #[test]
    fn the_same_text_lays_out_once() {
        let a = layout("cached", TextLayout::LABEL);
        let b = layout("cached", TextLayout::LABEL);
        assert!(Arc::ptr_eq(&a.quads, &b.quads));
    }
}
