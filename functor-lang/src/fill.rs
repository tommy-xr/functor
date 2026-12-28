//! Fill the record fields a model kept across a hot reload lacks: an edit
//! that adds one to `init` runs its new code on that older model.
//!
//! Records only, down through those on both sides. The records inside a
//! list, map, tuple or variant have no counterpart in `init` to fill from.

use std::collections::HashMap;
use std::rc::{Rc, Weak};

use crate::eval::is_function;
use crate::value::Value;

/// What [`fill_fields`] did, by dotted path (`player.eyeY`).
#[derive(Debug, Default, PartialEq)]
pub struct FillReport {
    /// The fields added.
    pub added: Vec<String>,
    /// Fields kept though `init`'s are now another kind of value, as
    /// `` `hp` is a number, a record in `init` ``.
    pub conflicts: Vec<String>,
}

/// Add to `model` each field of `init` it lacks. What it has never changes.
pub fn fill_fields(model: &mut Value, init: &Value) -> FillReport {
    let mut pass = Pass::Report(FillReport::default());
    if let Some(filled) = fill(model, init, &mut Vec::new(), &mut pass) {
        *model = filled;
    }
    match pass {
        Pass::Report(report) => report,
        Pass::History(_) => unreachable!("a report pass stays one"),
    }
}

/// [`fill_fields`] for a history of models, unreported. A record frames share
/// is filled once and stays shared.
pub fn fill_history<'a>(models: impl IntoIterator<Item = &'a mut Value>, init: &Value) {
    let mut pass = Pass::History(HashMap::new());
    for model in models {
        if let Some(filled) = fill(model, init, &mut Vec::new(), &mut pass) {
            *model = filled;
        }
    }
}

/// What a fill leaves besides the value.
enum Pass {
    Report(FillReport),
    /// By a record's address and its `init`'s, what it became. The `Weak`
    /// keeps the address from being reused, but not the record alive.
    History(HashMap<(*const (), *const ()), (Weak<Vec<(String, Value)>>, Option<Value>)>),
}

/// The filled value, or `None` when it lacks nothing. `path` leads to it,
/// joined only to report.
fn fill<'a>(value: &Value, init: &'a Value, path: &mut Vec<&'a str>, pass: &mut Pass) -> Option<Value> {
    let (Value::Record(fields), Value::Record(wanted)) = (value, init) else {
        if let Pass::Report(report) = pass {
            if kind(value) != kind(init) {
                let place = if path.is_empty() { "the model".to_string() } else { format!("`{}`", path.join(".")) };
                report.conflicts.push(format!("{place} is {}, {} in `init`", kind(value), kind(init)));
            }
        }
        return None;
    };
    let key = (Rc::as_ptr(fields) as *const (), Rc::as_ptr(wanted) as *const ());
    if let Pass::History(done) = pass {
        if let Some((_, filled)) = done.get(&key) {
            return filled.clone();
        }
    }
    let mut out: Option<Vec<(String, Value)>> = None;
    // Usually in the same order: look on from the last match.
    let mut next = 0;
    for (name, init) in wanted.iter() {
        path.push(name);
        let found = (next..fields.len()).chain(0..next).find(|&i| fields[i].0 == *name);
        match found {
            Some(i) => {
                next = i + 1;
                if let Some(filled) = fill(&fields[i].1, init, path, pass) {
                    out.get_or_insert_with(|| fields.to_vec())[i].1 = filled;
                }
            }
            None => {
                out.get_or_insert_with(|| fields.to_vec()).push((name.clone(), init.clone()));
                if let Pass::Report(report) = pass {
                    report.added.push(path.join("."));
                }
            }
        }
        path.pop();
    }
    let filled = out.map(|fields| Value::Record(Rc::new(fields)));
    if let Pass::History(done) = pass {
        done.insert(key, (Rc::downgrade(fields), filled.clone()));
    }
    filled
}

/// [`Value::kind_name`], with everything callable one kind.
fn kind(value: &Value) -> &'static str {
    if is_function(value) { "a function" } else { value.kind_name() }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `model` filled from `init`, both Functor Lang source: the result, the
    /// fields added and the conflicts.
    fn filled(model: &str, init: &str) -> (String, Vec<String>, Vec<String>) {
        let value = |src: &str| {
            let program = crate::parse(&format!("type T = | Some(n: int) | None\nlet v = {src}")).unwrap();
            let module = crate::lower(program).unwrap();
            crate::Session::load(&module, &mut crate::NoHost).ok().unwrap().global("v").unwrap()
        };
        let mut model = value(model);
        let report = fill_fields(&mut model, &value(init));
        (model.to_string(), report.added, report.conflicts)
    }

    #[test]
    fn adds_only_what_the_model_lacks() {
        for (model, init, want, added) in [
            ("{ n: 7.0 }", "{ n: 0.0, eye: 1.0 }", "{ n: 7, eye: 1 }", vec!["eye"]),
            // Wherever the edit put it, and in another order.
            ("{ a: 7.0, b: 8.0 }", "{ b: 0.0, eye: 1.0, a: 0.0 }", "{ a: 7, b: 8, eye: 1 }", vec!["eye"]),
            // Down nested records, and a whole one.
            (
                "{ p: { q: { x: 7.0 } }, n: 7.0 }",
                "{ p: { q: { x: 0.0, y: 1.0 }, r: { z: 2.0 } }, n: 0.0 }",
                "{ p: { q: { x: 7, y: 1 }, r: { z: 2 } }, n: 7 }",
                vec!["p.q.y", "p.r"],
            ),
            // A removed field stays.
            ("{ n: 7.0, old: 1.0 }", "{ n: 0.0 }", "{ n: 7, old: 1 }", vec![]),
            // Nothing says which `init` record an item would match.
            ("{ xs: [{ a: 7.0 }] }", "{ xs: [{ a: 0.0, b: 1.0 }] }", "{ xs: [{ a: 7 }] }", vec![]),
            ("{ t: ({ a: 7.0 }, 1.0) }", "{ t: ({ a: 0.0, b: 1.0 }, 1.0) }", "{ t: ({ a: 7 }, 1) }", vec![]),
            // Another case of a variant is no conflict.
            ("{ o: Some(1) }", "{ o: None }", "{ o: Some(1) }", vec![]),
            ("7.0", "0.0", "7", vec![]),
        ] {
            assert_eq!(
                filled(model, init),
                (want.to_string(), added.iter().map(|a| a.to_string()).collect(), vec![]),
                "{model} from {init}"
            );
        }
    }

    /// Frames that share a record, or are one record, still do once filled.
    #[test]
    fn a_filled_history_stays_shared() {
        let record = |fields: Vec<(&str, Value)>| {
            Value::Record(Rc::new(fields.into_iter().map(|(name, value)| (name.to_string(), value)).collect()))
        };
        let nested = |frame: &Value| match frame {
            Value::Record(fields) => match &fields[1].1 {
                Value::Record(nested) => (Rc::as_ptr(fields), Rc::as_ptr(nested)),
                other => panic!("{other}"),
            },
            other => panic!("{other}"),
        };
        let part = record(vec![("a", Value::Number(7.0))]);
        let frame = |n: f64| record(vec![("n", Value::Number(n)), ("part", part.clone())]);
        let still = frame(2.0);
        let mut history = vec![frame(1.0), still.clone(), still];
        let init = record(vec![
            ("n", Value::Number(0.0)),
            ("part", record(vec![("a", Value::Number(0.0)), ("b", Value::Number(1.0))])),
        ]);
        fill_history(&mut history, &init);
        let shown: Vec<String> = history.iter().map(Value::to_string).collect();
        assert_eq!(shown, ["{ n: 1, part: { a: 7, b: 1 } }", "{ n: 2, part: { a: 7, b: 1 } }", "{ n: 2, part: { a: 7, b: 1 } }"]);
        let frames: Vec<_> = history.iter().map(nested).collect();
        assert_eq!(frames[0].1, frames[1].1, "the record they share");
        assert_eq!(frames[1], frames[2], "one model, drawn twice");
        assert_ne!(frames[0].0, frames[1].0);
    }

    #[test]
    fn a_field_of_another_kind_is_kept_and_named() {
        for (model, init, conflict) in [
            ("{ p: { hp: 7.0 } }", "{ p: { hp: { now: 0.0 } } }", "`p.hp` is a number, a record in `init`"),
            ("{ p: { hp: 7.0 } }", "{ p: [1.0] }", "`p` is a record, a list in `init`"),
            ("7.0", "{ n: 0.0 }", "the model is a number, a record in `init`"),
        ] {
            let (kept, added, conflicts) = filled(model, init);
            assert_eq!(kept, filled(model, model).0, "{model}");
            assert_eq!((added, conflicts), (vec![], vec![conflict.to_string()]));
        }
        // A stored function is one kind, however it is made.
        assert_eq!(filled("{ f: (x) => x }", "{ f: Some }").2, Vec::<String>::new());
    }
}
