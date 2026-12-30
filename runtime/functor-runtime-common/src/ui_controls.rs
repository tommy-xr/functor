//! `GET /ui`: the controls the game shows, from its `ui` tree and its
//! `webview`, without pixels ([`crate::bounded_read`]).

use serde::Serialize;

use crate::bounded_read::{bounded_text, Page, PageBuilder, ReadQuery};
use crate::protocol::GameProducer;
use crate::ui::View;
use crate::webview::HtmlNode;

const BUTTON: &str = "button";
const SLIDER: &str = "slider";
const TEXT_INPUT: &str = "text_input";

/// `GET /ui`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct UiControls {
    /// In the order the trees hold them, `ui` before `webview`.
    pub controls: Page<UiControl>,
}

/// One control. `event` and `slot` are the `type` and `slot` of the `POST
/// /input` that uses it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct UiControl {
    /// `ui_event`, or `webview_event` for one in the `webview`, whose slots are
    /// its own.
    #[cfg_attr(feature = "ts", ts(type = r#""ui_event" | "webview_event""#))]
    pub event: &'static str,
    pub slot: u32,
    /// `button`, `slider` or `text_input`: it takes `Clicked`, `SliderChanged`
    /// or `TextChanged`. In a `webview`, whatever has `Attr.onClick` is a
    /// `button`, and `Attr.onInput` a `text_input`.
    #[cfg_attr(feature = "ts", ts(type = r#""button" | "slider" | "text_input""#))]
    pub kind: &'static str,
    /// A button's text. In a `webview`, the element's `aria-label`, text (a
    /// button's), `title` or `placeholder`, whichever comes first. At most 200
    /// characters, then `…`; so is `text`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub label: Option<String>,
    /// `false` when its event would be refused, as under `Ui.disabled` or in a
    /// game without `update`. In a
    /// `webview`, also in a form element with the `disabled` attribute, which
    /// the runtime itself does not enforce.
    pub enabled: bool,
    /// What a `text_input` holds; absent when its element doesn't say.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub text: Option<String>,
    /// Where a `slider` stands.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub slider: Option<SliderState>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SliderState {
    pub value: f64,
    pub min: f64,
    pub max: f64,
}

/// `limit=`, `kind=button,slider`.
pub struct UiQuery {
    kinds: Option<Vec<String>>,
    limit: usize,
}

impl UiQuery {
    pub fn parse(query: &str) -> Result<Self, String> {
        let query = ReadQuery::parse(query, &["kind"])?;
        Ok(UiQuery {
            kinds: query.names("kind", &[BUTTON, SLIDER, TEXT_INPUT])?,
            limit: query.limit()?,
        })
    }
}

/// What the game last drew, and which slots its handlers take events for.
#[derive(Default)]
pub struct UiTrees {
    pub ui: View,
    pub open_ui: Vec<bool>,
    pub webview: Option<HtmlNode>,
    pub open_webview: Vec<bool>,
}

impl UiTrees {
    pub fn of(game: &(impl GameProducer + ?Sized)) -> Self {
        UiTrees {
            ui: game.ui(),
            open_ui: game.open_ui_slots(),
            webview: game.webview(),
            open_webview: game.open_webview_slots(),
        }
    }
}

pub fn list(trees: &UiTrees, query: UiQuery) -> UiControls {
    let mut found = Found { trees, page: PageBuilder::new(query.limit), kinds: query.kinds };
    found.view(&trees.ui);
    if let Some(root) = &trees.webview {
        found.html(root, false);
    }
    UiControls { controls: found.page.finish() }
}

struct Found<'a> {
    trees: &'a UiTrees,
    page: PageBuilder<UiControl>,
    kinds: Option<Vec<String>>,
}

impl Found<'_> {
    fn add(&mut self, kind: &'static str, control: impl FnOnce() -> UiControl) {
        if self.kinds.as_ref().is_none_or(|kinds| kinds.iter().any(|wanted| wanted == kind)) {
            self.page.push_with(control);
        }
    }

    fn view(&mut self, view: &View) {
        let trees = self.trees;
        let control = |slot: u32, kind| UiControl {
            event: "ui_event",
            slot,
            kind,
            label: None,
            enabled: is_open(&trees.open_ui, slot),
            text: None,
            slider: None,
        };
        match view {
            View::Button { slot, label } => self.add(BUTTON, || UiControl {
                label: Some(bounded_text(label)),
                ..control(*slot, BUTTON)
            }),
            &View::Slider { slot, min, max, value } => self.add(SLIDER, || UiControl {
                slider: Some(SliderState { value, min, max }),
                ..control(slot, SLIDER)
            }),
            View::TextInput { slot, value } => self.add(TEXT_INPUT, || UiControl {
                text: Some(bounded_text(value)),
                ..control(*slot, TEXT_INPUT)
            }),
            View::Column(items) | View::Row(items) => items.iter().for_each(|item| self.view(item)),
            View::Panel { child, .. } | View::Disabled(child) => self.view(child),
            View::Empty | View::Text { .. } | View::Progress { .. } => {}
        }
    }

    /// `fenced`: inside a disabled `fieldset`, which disables form elements only.
    fn html(&mut self, node: &HtmlNode, fenced: bool) {
        let HtmlNode::Element { tag, attrs, click_slot, input_slot, .. } = node else {
            return;
        };
        let trees = self.trees;
        let attr = |name: &str| attrs.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str());
        let tag = tag.to_ascii_lowercase();
        let is_form = matches!(tag.as_str(), "button" | "input" | "select" | "textarea");
        let disabled = attr("disabled").is_some();
        let named = |name| attr(name).filter(|value| !value.trim().is_empty()).map(str::to_string);
        for (kind, slot) in [(BUTTON, click_slot), (TEXT_INPUT, input_slot)] {
            let &Some(slot) = slot else { continue };
            self.add(kind, || UiControl {
                event: "webview_event",
                slot,
                kind,
                label: named("aria-label")
                    // The text in a textarea or a select is what it holds.
                    .or_else(|| {
                        (kind == BUTTON && (tag == "button" || !is_form))
                            .then(|| text_of(node))
                            .filter(|text| !text.is_empty())
                    })
                    .or_else(|| named("title"))
                    .or_else(|| named("placeholder"))
                    .map(|label| bounded_text(&label)),
                enabled: !(is_form && (disabled || fenced)) && is_open(&trees.open_webview, slot),
                text: match tag.as_str() {
                    "input" if kind == TEXT_INPUT => attr("value").map(bounded_text),
                    "textarea" if kind == TEXT_INPUT => Some(bounded_text(&typed_text(node))),
                    _ => None,
                },
                slider: None,
            });
        }
        if tag == "textarea" {
            return; // its elements show as text
        }
        let fences = tag == "fieldset" && disabled;
        // A disabled fieldset leaves its first legend alone.
        let is_legend = |child: &HtmlNode| matches!(child, HtmlNode::Element { tag, .. } if tag.eq_ignore_ascii_case("legend"));
        let legend = node.shown_children().iter().position(is_legend);
        for (index, child) in node.shown_children().iter().enumerate() {
            self.html(child, fenced || (fences && Some(index) != legend));
        }
    }
}

fn is_open(slots: &[bool], slot: u32) -> bool {
    slots.get(slot as usize).copied().unwrap_or(false)
}

/// The text inside `node` as it reads: its words one space apart, and those of
/// two blocks too (`<div>Play</div><div>again</div>`).
fn text_of(node: &HtmlNode) -> String {
    raw_text(node).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What a textarea holds: its contents as HTML, which it shows with the
/// escapes undone (`<b>A &amp; B</b>` as `<b>A & B</b>`).
fn typed_text(node: &HtmlNode) -> String {
    let html: String = node.shown_children().iter().map(HtmlNode::to_html).collect();
    html.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&")
}

fn raw_text(node: &HtmlNode) -> String {
    fn collect(node: &HtmlNode, out: &mut String) {
        for child in node.shown_children() {
            match child {
                HtmlNode::Text(text) => out.push_str(text),
                HtmlNode::Element { tag, .. } => {
                    let inline = matches!(tag.as_str(), "span" | "b" | "i" | "em" | "strong" | "small" | "a" | "u" | "code");
                    let gap = if inline { "" } else { " " };
                    out.push_str(gap);
                    collect(child, out);
                    out.push_str(gap);
                }
            }
        }
    }
    let mut text = String::new();
    collect(node, &mut text);
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Anchor;

    fn button(slot: u32, label: &str) -> View {
        View::Button { slot, label: label.into() }
    }

    fn el(tag: &str, attrs: &[(&str, &str)], slots: [Option<u32>; 2], children: Vec<HtmlNode>) -> HtmlNode {
        HtmlNode::Element {
            tag: tag.into(),
            attrs: attrs.iter().map(|(key, value)| (key.to_string(), value.to_string())).collect(),
            click_slot: slots[0],
            input_slot: slots[1],
            children,
        }
    }

    fn json(trees: &UiTrees, query: &str) -> serde_json::Value {
        serde_json::to_value(list(trees, UiQuery::parse(query).unwrap())).unwrap()["controls"].take()
    }

    #[test]
    fn lists_each_control_with_what_uses_it() {
        let ui = View::Panel {
            anchor: Anchor::Center,
            child: Box::new(View::Column(vec![
                View::Text { text: "Shop".into(), color: [0; 3], font: None },
                View::Disabled(Box::new(View::Row(vec![button(0, "Buy")]))),
                View::Slider { slot: 1, min: 0.0, max: 10.0, value: 2.5 },
                View::TextInput { slot: 2, value: "kit".into() },
            ])),
        };
        let page = el("div", &[], [None; 2], vec![
            el("style", &[], [None; 2], vec![HtmlNode::Text("b{}".into())]),
            el("div", &[], [Some(1), None], vec![
                el("p", &[], [None; 2], vec![HtmlNode::Text("Play".into())]),
                HtmlNode::Text("again\n now".into()),
            ]),
            el("button", &[("disabled", ""), ("aria-label", "Close")], [Some(0), None], vec![HtmlNode::Text("×".into())]),
            el("input", &[("value", "a"), ("placeholder", "name")], [None, Some(2)], vec![]),
            // A void element's children are dropped, so nobody can press this.
            el("img", &[], [Some(3), None], vec![el("button", &[], [Some(9), None], vec![])]),
            el("textarea", &[("title", "notes")], [Some(8), Some(4)], vec![
                HtmlNode::Text("a  &lt; b".into()),
                el("b", &[], [Some(9), None], vec![HtmlNode::Text("A & B".into())]),
            ]),
            // Only a form element is disabled by the attribute, its own or a
            // fieldset's.
            el("div", &[("disabled", "")], [Some(5), None], vec![
                el("span", &[], [None; 2], vec![HtmlNode::Text("Re".into())]),
                el("span", &[], [None; 2], vec![HtmlNode::Text("set".into())]),
            ]),
            el("fieldset", &[("disabled", "")], [None; 2], vec![
                el("LEGEND", &[], [None; 2], vec![el("button", &[], [Some(10), None], vec![])]),
                el("button", &[], [Some(6), None], vec![]),
                el("div", &[], [Some(7), None], vec![]),
            ]),
        ]);
        let trees = UiTrees { ui, open_ui: vec![false, true, true], webview: Some(page), open_webview: vec![true; 11] };
        assert_eq!(json(&trees, ""), serde_json::json!({ "total": 13, "truncated": false, "items": [
            { "event": "ui_event", "slot": 0, "kind": "button", "label": "Buy", "enabled": false },
            { "event": "ui_event", "slot": 1, "kind": "slider", "enabled": true, "slider": { "value": 2.5, "min": 0.0, "max": 10.0 } },
            { "event": "ui_event", "slot": 2, "kind": "text_input", "enabled": true, "text": "kit" },
            { "event": "webview_event", "slot": 1, "kind": "button", "label": "Play again now", "enabled": true },
            { "event": "webview_event", "slot": 0, "kind": "button", "label": "Close", "enabled": false },
            { "event": "webview_event", "slot": 2, "kind": "text_input", "label": "name", "enabled": true, "text": "a" },
            { "event": "webview_event", "slot": 3, "kind": "button", "enabled": true },
            { "event": "webview_event", "slot": 8, "kind": "button", "label": "notes", "enabled": true },
            { "event": "webview_event", "slot": 4, "kind": "text_input", "label": "notes", "enabled": true, "text": "a  &lt; b<b data-fn-click=\"9\">A & B</b>" },
            { "event": "webview_event", "slot": 5, "kind": "button", "label": "Reset", "enabled": true },
            { "event": "webview_event", "slot": 10, "kind": "button", "enabled": true },
            { "event": "webview_event", "slot": 6, "kind": "button", "enabled": false },
            { "event": "webview_event", "slot": 7, "kind": "button", "enabled": true },
        ]}));
        let inputs = json(&trees, "kind=text_input,slider&limit=2");
        assert_eq!((&inputs["total"], &inputs["truncated"]), (&4.into(), &true.into()));
        assert_eq!(inputs["items"][1]["kind"], "text_input");
    }

    #[test]
    fn a_long_list_and_a_long_label_say_they_are_cut() {
        let ui = View::Column((0..500).map(|slot| button(slot, &"x".repeat(1000))).collect());
        let page = list(&UiTrees { ui, ..Default::default() }, UiQuery::parse("").unwrap()).controls;
        assert_eq!((page.total, page.truncated, page.items.len()), (500, true, 100));
        assert!(page.items[0].label.as_ref().unwrap().ends_with("x…"));
        assert_eq!(list(&UiTrees::default(), UiQuery::parse("").unwrap()).controls.total, 0);
        assert!(UiQuery::parse("kind=menu").err().unwrap().contains("one of button, slider, text_input"));
    }
}
