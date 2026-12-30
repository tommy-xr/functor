//! `GET /ui`: the controls the game shows, from its `ui` tree and its
//! `webview`, without pixels ([`crate::bounded_read`]).

use serde::Serialize;

use crate::bounded_read::{bounded_text, Page, PageBuilder, ReadQuery};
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
    pub event: &'static str,
    pub slot: u32,
    /// `button`, `slider` or `text_input`: it takes `Clicked`, `SliderChanged`
    /// or `TextChanged`. In a `webview`, whatever has `Attr.onClick` is a
    /// `button`, and `Attr.onInput` a `text_input`.
    pub kind: &'static str,
    /// A button's text. In a `webview`, the element's `aria-label`, text,
    /// `title` or `placeholder`, whichever comes first. At most 200 characters,
    /// then `…`; so is `text`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub label: Option<String>,
    /// `false` under `Ui.disabled`, which refuses its event. In a `webview`, for
    /// an element with the `disabled` attribute, though an injected event still
    /// arrives.
    pub enabled: bool,
    /// What a `text_input` holds.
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

pub fn list(ui: &View, webview: Option<&HtmlNode>, query: UiQuery) -> UiControls {
    let mut found = Found { page: PageBuilder::new(query.limit), kinds: query.kinds };
    found.view(ui, true);
    if let Some(root) = webview {
        found.html(root);
    }
    UiControls { controls: found.page.finish() }
}

struct Found {
    page: PageBuilder<UiControl>,
    kinds: Option<Vec<String>>,
}

impl Found {
    fn add(&mut self, kind: &'static str, control: impl FnOnce() -> UiControl) {
        if self.kinds.as_ref().is_none_or(|kinds| kinds.iter().any(|wanted| wanted == kind)) {
            self.page.push_with(control);
        }
    }

    fn view(&mut self, view: &View, enabled: bool) {
        let control = |slot: u32, kind| UiControl {
            event: "ui_event",
            slot,
            kind,
            label: None,
            enabled,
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
            View::Column(items) | View::Row(items) => items.iter().for_each(|item| self.view(item, enabled)),
            View::Panel { child, .. } => self.view(child, enabled),
            View::Disabled(child) => self.view(child, false),
            View::Empty | View::Text { .. } | View::Progress { .. } => {}
        }
    }

    fn html(&mut self, node: &HtmlNode) {
        let HtmlNode::Element { attrs, click_slot, input_slot, children, .. } = node else {
            return;
        };
        let attr = |name: &str| attrs.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| value);
        for (kind, slot) in [(BUTTON, click_slot), (TEXT_INPUT, input_slot)] {
            let &Some(slot) = slot else { continue };
            self.add(kind, || UiControl {
                event: "webview_event",
                slot,
                kind,
                label: [attr("aria-label").cloned(), Some(text_of(node)), attr("title").cloned(), attr("placeholder").cloned()]
                    .into_iter()
                    .flatten()
                    .find(|label| !label.trim().is_empty())
                    .map(|label| bounded_text(&label)),
                enabled: attr("disabled").is_none(),
                text: (kind == TEXT_INPUT).then(|| attr("value").map(|value| bounded_text(value))).flatten(),
                slider: None,
            });
        }
        children.iter().for_each(|child| self.html(child));
    }
}

/// The text inside `node`, its words one space apart.
fn text_of(node: &HtmlNode) -> String {
    fn collect(node: &HtmlNode, out: &mut String) {
        match node {
            HtmlNode::Text(text) => out.push_str(text),
            HtmlNode::Element { tag, .. } if tag.eq_ignore_ascii_case("style") => {}
            HtmlNode::Element { children, .. } => {
                out.push(' ');
                children.iter().for_each(|child| collect(child, out));
                out.push(' ');
            }
        }
    }
    let mut text = String::new();
    collect(node, &mut text);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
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

    fn json(ui: &View, webview: Option<&HtmlNode>, query: &str) -> serde_json::Value {
        serde_json::to_value(list(ui, webview, UiQuery::parse(query).unwrap())).unwrap()["controls"].take()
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
                el("b", &[], [None; 2], vec![HtmlNode::Text("Play".into())]),
                HtmlNode::Text("again\n now".into()),
            ]),
            el("button", &[("disabled", ""), ("aria-label", "Close")], [Some(0), None], vec![HtmlNode::Text("×".into())]),
            el("input", &[("value", "a"), ("placeholder", "name")], [None, Some(2)], vec![]),
            el("img", &[], [Some(3), None], vec![]),
        ]);
        assert_eq!(json(&ui, Some(&page), ""), serde_json::json!({ "total": 7, "truncated": false, "items": [
            { "event": "ui_event", "slot": 0, "kind": "button", "label": "Buy", "enabled": false },
            { "event": "ui_event", "slot": 1, "kind": "slider", "enabled": true, "slider": { "value": 2.5, "min": 0.0, "max": 10.0 } },
            { "event": "ui_event", "slot": 2, "kind": "text_input", "enabled": true, "text": "kit" },
            { "event": "webview_event", "slot": 1, "kind": "button", "label": "Play again now", "enabled": true },
            { "event": "webview_event", "slot": 0, "kind": "button", "label": "Close", "enabled": false },
            { "event": "webview_event", "slot": 2, "kind": "text_input", "label": "name", "enabled": true, "text": "a" },
            { "event": "webview_event", "slot": 3, "kind": "button", "enabled": true },
        ]}));
        let inputs = json(&ui, Some(&page), "kind=text_input,slider&limit=2");
        assert_eq!((&inputs["total"], &inputs["truncated"]), (&3.into(), &true.into()));
        assert_eq!(inputs["items"][1]["kind"], "text_input");
    }

    #[test]
    fn a_long_list_and_a_long_label_say_they_are_cut() {
        let ui = View::Column((0..500).map(|slot| button(slot, &"x".repeat(1000))).collect());
        let page = list(&ui, None, UiQuery::parse("").unwrap()).controls;
        assert_eq!((page.total, page.truncated, page.items.len()), (500, true, 100));
        assert!(page.items[0].label.as_ref().unwrap().ends_with("x…"));
        assert_eq!(list(&View::Empty, None, UiQuery::parse("").unwrap()).controls.total, 0);
        assert!(UiQuery::parse("kind=menu").err().unwrap().contains("one of button, slider, text_input"));
    }
}
