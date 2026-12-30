//! The debug server's bounded reads: how `?summary=1` and the like keep a
//! large answer small, and say what they left out.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::debug_protocol::percent_decode;

/// Items a [`Page`] holds without `limit=`, and the most it can ask for.
pub const DEFAULT_LIMIT: usize = 100;
pub const MAX_LIMIT: usize = 1000;
/// Serialized bytes of items after which a page ends, whatever its limit.
pub const MAX_PAGE_BYTES: usize = 256 * 1024;
/// The same for one optional field of an item: a value, or a page inside it.
pub const MAX_FIELD_BYTES: usize = 64 * 1024;
/// Characters of a name or a description before [`bounded_text`] cuts it.
pub const MAX_TEXT_CHARS: usize = 200;

/// The first items of a list in its documented order, and how many it has in
/// all: `{"total":812,"truncated":true,"items":[…]}`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Page<T> {
    /// Items that matched, whether or not they are here.
    pub total: usize,
    /// Some that matched are not here: the page reached its limit or its
    /// size bound.
    pub truncated: bool,
    pub items: Vec<T>,
}

/// Fills a [`Page`]; each item is built only while there is room for it.
pub struct PageBuilder<T> {
    page: Page<T>,
    limit: usize,
    max_bytes: usize,
    bytes: usize,
}

impl<T: Serialize> PageBuilder<T> {
    pub fn new(limit: usize) -> Self {
        let page = Page { total: 0, truncated: false, items: Vec::new() };
        PageBuilder { page, limit, max_bytes: MAX_PAGE_BYTES, bytes: 0 }
    }

    pub fn push_with(&mut self, item: impl FnOnce() -> T) {
        self.page.total += 1;
        if self.page.truncated {
            return;
        }
        if self.page.items.len() < self.limit {
            let item = item();
            let bytes = self.bytes + json_bytes(&item);
            if bytes <= self.max_bytes {
                self.bytes = bytes;
                self.page.items.push(item);
                return;
            }
        }
        self.page.truncated = true;
    }

    pub fn finish(self) -> Page<T> {
        self.page
    }
}

fn json_bytes(value: &impl Serialize) -> usize {
    serde_json::to_vec(value).map_or(usize::MAX / 2, |json| json.len())
}

/// What a page's optional fields may add in all: [`MAX_PAGE_BYTES`] of its own,
/// spent once the items are chosen, so detail never costs a page its items.
pub struct DetailBudget {
    left: usize,
}

impl DetailBudget {
    pub fn new() -> Self {
        DetailBudget { left: MAX_PAGE_BYTES }
    }

    /// `value`, or a marker in its place when there is no room for it.
    pub fn field(&mut self, value: serde_json::Value) -> serde_json::Value {
        let bytes = json_bytes(&value);
        if bytes > MAX_FIELD_BYTES {
            return serde_json::json!({ "$truncated": format!("over {} KiB", MAX_FIELD_BYTES / 1024) });
        }
        if bytes > self.left {
            return serde_json::json!({ "$truncated": "page detail budget" });
        }
        self.left -= bytes;
        value
    }

    /// A page inside an item, filled by `fill`.
    pub fn page<T: Serialize>(&mut self, limit: usize, fill: impl FnOnce(&mut PageBuilder<T>)) -> Page<T> {
        let max_bytes = self.left.min(MAX_FIELD_BYTES);
        let mut page = PageBuilder { max_bytes, ..PageBuilder::new(limit) };
        fill(&mut page);
        self.left -= page.bytes;
        page.finish()
    }
}

/// `text`, ending in `…` when it is cut to [`MAX_TEXT_CHARS`].
pub fn bounded_text(text: &str) -> String {
    match text.char_indices().nth(MAX_TEXT_CHARS) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}

/// A bounded read's query: each key once, and only keys the read knows, so a
/// misspelled filter is an error rather than an unfiltered answer.
pub struct ReadQuery<'a> {
    values: BTreeMap<&'a str, String>,
}

impl<'a> ReadQuery<'a> {
    /// `keys` are the read's own; `summary` and `limit` are every read's.
    pub fn parse(query: &'a str, keys: &[&str]) -> Result<Self, String> {
        let mut values = BTreeMap::new();
        for pair in query.split('&').filter(|pair| !pair.is_empty()) {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            if !["summary", "limit"].contains(&key) && !keys.contains(&key) {
                return Err(format!("unknown key `{key}`: this read takes limit, {}", keys.join(", ")));
            }
            let value = percent_decode(value).map_err(|error| format!("{key}: {error}"))?;
            if key == "summary" && value != "1" {
                return Err(format!("summary must be 1, got {value:?}"));
            }
            if values.insert(key, value).is_some() {
                return Err(format!("`{key}` is given twice"));
            }
        }
        Ok(ReadQuery { values })
    }

    /// Whether `?summary=1` asks for the bounded form of a read that also has
    /// a whole one. Any other value does too, for `parse` to refuse.
    pub fn wants_summary(query: &str) -> bool {
        query.split('&').any(|pair| pair.split('=').next() == Some("summary"))
    }

    pub fn limit(&self) -> Result<usize, String> {
        let Some(limit) = self.values.get("limit") else {
            return Ok(DEFAULT_LIMIT);
        };
        limit
            .parse()
            .ok()
            .filter(|limit| (1..=MAX_LIMIT).contains(limit))
            .ok_or_else(|| format!("limit must be 1 to {MAX_LIMIT} (default {DEFAULT_LIMIT}), got {limit:?}"))
    }

    /// `key=a,b` as names, or `None` when it is absent. `known`, when not
    /// empty, is every name there is.
    pub fn names(&self, key: &str, known: &[&str]) -> Result<Option<Vec<&str>>, String> {
        let Some(value) = self.values.get(key) else {
            return Ok(None);
        };
        let names: Vec<&str> = value.split(',').filter(|name| !name.is_empty()).collect();
        if names.is_empty() {
            return Err(format!("`{key}` names nothing"));
        }
        if let Some(name) = names.iter().find(|name| !known.is_empty() && !known.contains(name)) {
            return Err(format!("unknown {key} `{name}`: one of {}", known.join(", ")));
        }
        Ok(Some(names))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page<T: Serialize>(items: impl IntoIterator<Item = T>, limit: usize) -> Page<T> {
        let mut page = PageBuilder::new(limit);
        items.into_iter().for_each(|item| page.push_with(|| item));
        page.finish()
    }

    #[test]
    fn a_page_counts_what_it_leaves_out() {
        assert_eq!(page(0..3, 3), Page { total: 3, truncated: false, items: vec![0, 1, 2] });
        assert_eq!(page(0..4, 3), Page { total: 4, truncated: true, items: vec![0, 1, 2] });
        assert_eq!(page(0..0, 3), Page { total: 0, truncated: false, items: vec![] });
    }

    #[test]
    fn a_page_ends_at_its_byte_bound_and_stays_a_prefix() {
        let big = "x".repeat(MAX_PAGE_BYTES / 2);
        let cut = page([big.as_str(), &big, "small"], 100);
        assert_eq!((cut.total, cut.truncated, cut.items.len()), (3, true, 1));
    }

    #[test]
    fn pages_inside_items_share_the_detail_budget() {
        let mut detail = DetailBudget::new();
        let big = "x".repeat(60 * 1024);
        let mut inner = || detail.page(100, |page| page.push_with(|| big.as_str()));
        for _ in 0..4 {
            assert!(!inner().truncated);
        }
        assert_eq!(inner(), Page { total: 1, truncated: true, items: vec![] });
    }

    #[test]
    fn a_cut_text_says_so() {
        let fits = "é".repeat(MAX_TEXT_CHARS);
        assert_eq!(bounded_text(&fits), fits);
        assert_eq!(bounded_text(&format!("{fits}x")), format!("{fits}…"));
    }

    #[test]
    fn queries_refuse_what_they_do_not_know() {
        let read = |query| ReadQuery::parse(query, &["kind"]);
        assert!(read("summary=1&kinds=cube").err().unwrap().contains("limit, kind"));
        assert!(ReadQuery::wants_summary("limit=1&summary=true") && !ReadQuery::wants_summary("limit=1"));
        assert!(read("summary=true").err().unwrap().contains("must be 1"));
        assert!(read("limit=1&limit=2").err().unwrap().contains("twice"));
        for bad in ["limit=0", "limit=1001", "limit=x", "limit="] {
            assert!(read(bad).unwrap().limit().unwrap_err().contains("1 to 1000"), "{bad}");
        }
        assert_eq!(read("").unwrap().limit(), Ok(DEFAULT_LIMIT));
        assert_eq!(read("limit=1000").unwrap().limit(), Ok(1000));
        let known = ["cube", "model"];
        assert_eq!(read("kind=cube,model").unwrap().names("kind", &known), Ok(Some(known.to_vec())));
        assert!(read("kind=cub").unwrap().names("kind", &known).unwrap_err().contains("cube, model"));
        assert_eq!(read("kind=cube%2Cmodel").unwrap().names("kind", &known), Ok(Some(known.to_vec())));
        assert!(read("kind=cube%26limit%3D1").unwrap().names("kind", &known).unwrap_err().contains("`cube&limit=1`"));
        assert!(read("kind=").unwrap().names("kind", &known).is_err());
    }
}
