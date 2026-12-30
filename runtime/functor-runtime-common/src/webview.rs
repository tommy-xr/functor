//! The game-authored HTML/CSS webview overlay — the serializable tree behind
//! the `webview : model => Html.node` entry point.
//!
//! Games build this tree with the `Html.*` / `Attr.*` prelude (Elm-style:
//! `Html.div([Attr.class("hud")], [...])`); the shells render it:
//!
//! - **native** — serialized to an HTML string ([`HtmlNode::to_html`]) and fed
//!   to blitz (Stylo + Taffy + Parley), CPU-painted to an RGBA buffer, and
//!   composited as a GL texture over the 3D frame.
//! - **wasm** — the same HTML string becomes `innerHTML` of a DOM overlay div
//!   above the canvas; the browser is the renderer.
//!
//! Interaction mirrors the egui `ui` path exactly (see [`crate::ui`]):
//! `Attr.onClick(msg)` / `Attr.onInput(tagger)` register their handler in the
//! per-frame table during `webview(model)` evaluation and stamp the node with
//! the slot index, serialized as a `data-fn-click="N"` / `data-fn-input="N"`
//! attribute. The shell reports interactions as `UiEvent { slot, kind }` via
//! `GameProducer::webview_event`; the handler `Value` itself never crosses,
//! so the tree stays serializable/inspectable.

use serde::{Deserialize, Serialize};

/// A node in the webview tree. Only names, strings and slot indexes — never
/// closures or bytes — so it round-trips as JSON and survives time travel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum HtmlNode {
    /// A text node. Escaped on serialization, as CSS inside `<style>`.
    Text(String),
    Element {
        /// Tag name (`div`, `button`, `style`, ...), checked by the prelude. A
        /// game can come from anyone (a share link), and on the web this tree
        /// becomes part of the page, so nothing in it may become script.
        tag: String,
        /// Plain string attributes in emission order (`class`, `style`, `id`, ...).
        attrs: Vec<(String, String)>,
        /// Handler-table slot for a click on this element (`Attr.onClick`).
        click_slot: Option<u32>,
        /// Handler-table slot for an input edit on this element (`Attr.onInput`).
        input_slot: Option<u32>,
        children: Vec<HtmlNode>,
    },
}

/// The disabled element a node is in, if any.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Within {
    Enabled,
    /// A `<fieldset disabled>`, which disables the form controls in it.
    DisabledFieldset,
    /// A disabled control, which takes no events for anything in it.
    DisabledControl,
}

/// The elements `disabled` works on.
pub fn is_form_control(tag: &str) -> bool {
    ["button", "input", "select", "textarea"].iter().any(|form| tag.eq_ignore_ascii_case(form))
}

/// Void elements: serialized without children or a closing tag.
fn is_void(tag: &str) -> bool {
    matches!(tag, "input" | "br" | "hr" | "img")
}

fn escape_text(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
}

fn escape_attr(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            _ => out.push(c),
        }
    }
}

/// Write CSS so that none of it reads as markup: a `<` that could open a tag
/// becomes the CSS escape `\3C `, which means the same inside a CSS string.
/// `</` alone isn't enough: inside an `<svg>`, a style's text is parsed as tags.
fn escape_css(css: &str, out: &mut String) {
    let mut chars = css.chars().peekable();
    // Whether an unpaired `\` came just before: `\<b` is already an escape.
    let mut escaped = false;
    while let Some(c) = chars.next() {
        let opens_tag = |next: &char| next.is_ascii_alphabetic() || matches!(next, '/' | '!' | '?');
        if c == '<' && chars.peek().is_some_and(opens_tag) {
            out.push_str(if escaped { "3C " } else { "\\3C " });
        } else {
            out.push(c);
        }
        escaped = c == '\\' && !escaped;
    }
}

impl HtmlNode {
    /// Serialize the tree to an HTML string — the shared wire format for both
    /// shells. Handler slots become `data-fn-click` / `data-fn-input`
    /// attributes so events can be routed back by walking the bubble chain.
    pub fn to_html(&self) -> String {
        let mut out = String::new();
        self.write_html(None, &mut out);
        out
    }

    /// [`HtmlNode::to_html`] for blitz, which reads only a control's own
    /// `disabled`: one in a disabled `fieldset` gets it too
    /// (so it also matches `[disabled]` in the game's CSS there).
    pub fn to_blitz_html(&self) -> String {
        let mut out = String::new();
        self.write_html(Some(Within::Enabled), &mut out);
        out
    }

    /// The children whose own elements and text show: a void element's are
    /// dropped, and a `style`'s are CSS.
    pub(crate) fn shown_children(&self) -> &[HtmlNode] {
        match self {
            HtmlNode::Element { tag, children, .. } if !is_void(tag) && !tag.eq_ignore_ascii_case("style") => children,
            _ => &[],
        }
    }

    fn has_disabled_attr(&self) -> bool {
        matches!(self, HtmlNode::Element { attrs, .. }
            if attrs.iter().any(|(name, _)| name.eq_ignore_ascii_case("disabled")))
    }

    /// Whether a browser gives this element no clicks or edits: a form control
    /// with the `disabled` attribute or in a disabled `fieldset`, and all that
    /// is in one. On other elements the attribute does nothing.
    pub(crate) fn is_disabled(&self, within: Within) -> bool {
        match self {
            HtmlNode::Text(_) => false,
            HtmlNode::Element { tag, .. } => {
                within == Within::DisabledControl
                    || is_form_control(tag) && (within == Within::DisabledFieldset || self.has_disabled_attr())
            }
        }
    }

    /// The children, each with what it is within, for [`HtmlNode::is_disabled`].
    pub(crate) fn children_within(&self, within: Within) -> impl Iterator<Item = (&HtmlNode, Within)> {
        let is = |node: &HtmlNode, name: &str| matches!(node, HtmlNode::Element { tag, .. } if tag.eq_ignore_ascii_case(name));
        let children = self.shown_children();
        let fences = is(self, "fieldset") && self.has_disabled_attr();
        // A disabled fieldset leaves its first legend alone.
        let legend = if fences { children.iter().position(|child| is(child, "legend")) } else { None };
        let inside = match within {
            _ if self.is_disabled(within) => Within::DisabledControl,
            Within::Enabled if fences => Within::DisabledFieldset,
            _ => within,
        };
        children.iter().enumerate().map(move |(index, child)| {
            (child, if Some(index) == legend { within } else { inside })
        })
    }

    /// Each handler slot in the tree, and whether its element is disabled.
    pub(crate) fn for_each_slot(&self, f: &mut impl FnMut(u32, bool)) {
        fn walk(node: &HtmlNode, within: Within, f: &mut impl FnMut(u32, bool)) {
            if let HtmlNode::Element { tag, click_slot, input_slot, .. } = node {
                for slot in [click_slot, input_slot].into_iter().flatten() {
                    f(*slot, node.is_disabled(within));
                }
                if tag.eq_ignore_ascii_case("textarea") {
                    return; // its elements show as text
                }
                node.children_within(within).for_each(|(child, within)| walk(child, within, f));
            }
        }
        walk(self, Within::Enabled, f);
    }

    /// `within`: `Some` to write the `disabled` a fieldset gives a control.
    fn write_html(&self, within: Option<Within>, out: &mut String) {
        match self {
            HtmlNode::Text(text) => escape_text(text, out),
            HtmlNode::Element {
                tag,
                attrs,
                click_slot,
                input_slot,
                children,
            } => {
                out.push('<');
                out.push_str(tag);
                for (name, value) in attrs {
                    out.push(' ');
                    out.push_str(name);
                    out.push_str("=\"");
                    escape_attr(value, out);
                    out.push('"');
                }
                if let Some(slot) = click_slot {
                    out.push_str(&format!(" data-fn-click=\"{slot}\""));
                }
                if let Some(slot) = input_slot {
                    out.push_str(&format!(" data-fn-input=\"{slot}\""));
                }
                if within == Some(Within::DisabledFieldset) && is_form_control(tag) && !self.has_disabled_attr() {
                    out.push_str(" disabled=\"\"");
                }
                out.push('>');
                if is_void(tag) {
                    return;
                }
                if tag.eq_ignore_ascii_case("style") {
                    // CSS needs `>` selectors and the like as they are. Joined
                    // first, so a tag can't be split across two text nodes.
                    let css: String = children
                        .iter()
                        .filter_map(|child| match child {
                            HtmlNode::Text(text) => Some(text.as_str()),
                            HtmlNode::Element { .. } => None,
                        })
                        .collect();
                    escape_css(&css, out);
                } else {
                    // A textarea's elements are its text: written as they are.
                    let within = within.filter(|_| !tag.eq_ignore_ascii_case("textarea"));
                    for (child, inside) in self.children_within(within.unwrap_or(Within::Enabled)) {
                        child.write_html(within.map(|_| inside), out);
                    }
                }
                out.push_str("</");
                out.push_str(tag);
                out.push('>');
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(tag: &str, attrs: &[(&str, &str)], children: Vec<HtmlNode>) -> HtmlNode {
        HtmlNode::Element {
            tag: tag.to_string(),
            attrs: attrs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            click_slot: None,
            input_slot: None,
            children,
        }
    }

    #[test]
    fn serializes_nested_elements_with_attrs() {
        let tree = el(
            "div",
            &[("class", "hud")],
            vec![el("span", &[], vec![HtmlNode::Text("Score: 7".into())])],
        );
        assert_eq!(
            tree.to_html(),
            r#"<div class="hud"><span>Score: 7</span></div>"#
        );
    }

    #[test]
    fn escapes_text_and_attrs() {
        let tree = el(
            "div",
            &[("title", "a\"b<c")],
            vec![HtmlNode::Text("1 < 2 & 3".into())],
        );
        assert_eq!(
            tree.to_html(),
            r#"<div title="a&quot;b&lt;c">1 &lt; 2 &amp; 3</div>"#
        );
    }

    #[test]
    fn style_text_is_raw() {
        let tree = el(
            "style",
            &[],
            vec![HtmlNode::Text(".a > .b { color: red; }".into())],
        );
        assert_eq!(tree.to_html(), "<style>.a > .b { color: red; }</style>");
    }

    #[test]
    fn style_text_cannot_become_markup() {
        let style = |parts: &[&str]| {
            let text = parts.iter().map(|t| HtmlNode::Text(t.to_string())).collect();
            el("style", &[], text).to_html()
        };
        assert_eq!(
            style(&["</style><img src=x>"]),
            r"<style>\3C /style>\3C img src=x></style>"
        );
        assert_eq!(style(&["<", "/STYLE>"]), r"<style>\3C /STYLE></style>");
        assert_eq!(style(&["<!--<?"]), r"<style>\3C !--\3C ?</style>");
        assert_eq!(style(&[r".\<a, .\\<b"]), r"<style>.\3C a, .\\\3C b</style>");
        let upper = el("STYLE", &[], vec![HtmlNode::Text("a > b<i".into())]);
        assert_eq!(upper.to_html(), r"<STYLE>a > b\3C i</STYLE>");
        // A range query's `<` is not a tag.
        let query = "@media (400px < width <= 900px) { a { b: c } }";
        assert_eq!(style(&[query]), format!("<style>{query}</style>"));
    }

    #[test]
    fn handler_slots_become_data_attributes() {
        let tree = HtmlNode::Element {
            tag: "button".into(),
            attrs: vec![("class".into(), "go".into())],
            click_slot: Some(3),
            input_slot: None,
            children: vec![HtmlNode::Text("Go".into())],
        };
        assert_eq!(
            tree.to_html(),
            r#"<button class="go" data-fn-click="3">Go</button>"#
        );
    }

    #[test]
    fn void_elements_have_no_closing_tag() {
        let tree = HtmlNode::Element {
            tag: "input".into(),
            attrs: vec![("value".into(), "hi".into())],
            click_slot: None,
            input_slot: Some(5),
            children: vec![],
        };
        assert_eq!(tree.to_html(), r#"<input value="hi" data-fn-input="5">"#);
    }

    /// Blitz reads only a control's own `disabled`.
    #[test]
    fn a_disabled_fieldset_disables_its_controls_for_blitz() {
        let off: &[(&str, &str)] = &[("DISABLED", "false")];
        let button = || el("button", &[], vec![]);
        let html = |tree: HtmlNode| tree.to_blitz_html().replace(r#" DISABLED="false""#, "!").replace(r#" disabled="""#, "+");
        assert_eq!(html(el("div", off, vec![button()])), "<div!><button></button></div>");
        assert_eq!(
            html(el("fieldset", off, vec![
                el("legend", &[], vec![button()]),
                el("legend", &[], vec![button()]),
                el("p", &[], vec![el("INPUT", &[], vec![]), el("button", off, vec![])]),
                el("textarea", &[], vec![button()]),
            ])),
            "<fieldset!><legend><button></button></legend><legend><button+></button></legend>\
             <p><INPUT+></INPUT><button!></button></p><textarea+><button></button></textarea></fieldset>"
        );
        let fieldset = || el("fieldset", off, vec![button()]);
        assert_eq!(fieldset().to_html(), r#"<fieldset DISABLED="false"><button></button></fieldset>"#, "the web's is as written");
        assert_eq!(html(el("textarea", &[], vec![fieldset()])), "<textarea><fieldset!><button></button></fieldset></textarea>");
        // An inner fieldset's legend is still in the outer one.
        let inner = el("fieldset", off, vec![el("legend", &[], vec![button()])]);
        assert_eq!(
            html(el("fieldset", off, vec![inner])),
            "<fieldset!><fieldset!><legend><button+></button></legend></fieldset></fieldset>"
        );
    }
}
