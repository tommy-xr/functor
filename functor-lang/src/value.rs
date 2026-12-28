//! Runtime values for the B3 interpreter. `Rc`-shared and cheap to clone;
//! Functor Lang data is immutable, so sharing is safe.
//!
//! The `Display` impl is the canonical textual form used by `functor-lang run`/`trace`
//! output (and the committed `.run`/`.trace` goldens): numbers via Rust's
//! `f64` `Display`, strings in double quotes with `Debug` escaping, records
//! and collections structurally (Maps in canonical key order), closures as
//! `<fn(param, …)>` (their environment is not printed).

use crate::eval::builtin_name;
use crate::ir::{BindingId, Expr, Param};
use crate::pmap::PMap;
use std::cmp::Ordering;
use std::fmt;
use std::rc::Rc;

/// A record field's name, shared by every record built at the same place, so
/// copying a record (`{ m with x: 1.0 }`) doesn't copy its names.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FieldName(Rc<str>);

impl FieldName {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The value of field `name`. Names from one module are shared, so an
    /// address usually finds it without reading any text.
    pub(crate) fn find<'a>(&self, fields: &'a [(FieldName, Value)]) -> Option<&'a Value> {
        fields
            .iter()
            .find(|(name, _)| Rc::ptr_eq(&name.0, &self.0))
            .or_else(|| fields.iter().find(|(name, _)| name == self))
            .map(|(_, value)| value)
    }
}

impl std::ops::Deref for FieldName {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

impl std::borrow::Borrow<str> for FieldName {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl<T: AsRef<str> + ?Sized> PartialEq<T> for FieldName {
    fn eq(&self, other: &T) -> bool {
        *self.0 == *other.as_ref()
    }
}

impl PartialEq<FieldName> for String {
    fn eq(&self, other: &FieldName) -> bool {
        *self == *other.0
    }
}

impl From<&str> for FieldName {
    fn from(name: &str) -> Self {
        FieldName(name.into())
    }
}

impl From<String> for FieldName {
    fn from(name: String) -> Self {
        FieldName(name.into())
    }
}

impl fmt::Display for FieldName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl fmt::Debug for FieldName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// One key in an immutable [`Value::Map`].
///
/// The language deliberately bounds map keys to scalar plain data: bools,
/// finite floats, and strings. The explicit cross-kind order keeps maps that
/// arrive through an `unknown` seam canonical too; normally HM inference makes
/// a map homogeneous.
#[derive(Clone)]
pub enum MapKey {
    Bool(bool),
    Number(f64),
    String(Rc<str>),
}

impl MapKey {
    /// The canonical target-independent key order:
    /// bool < float < string, then false < true / numeric / lexicographic
    /// Unicode scalar-value text (Rust UTF-8 `str` order).
    pub fn compare(&self, other: &MapKey) -> Ordering {
        let rank = |key: &MapKey| match key {
            MapKey::Bool(_) => 0,
            MapKey::Number(_) => 1,
            MapKey::String(_) => 2,
        };
        match rank(self).cmp(&rank(other)) {
            Ordering::Equal => match (self, other) {
                (MapKey::Bool(a), MapKey::Bool(b)) => a.cmp(b),
                // Construction rejects non-finite values and normalizes -0,
                // so partial_cmp is total and agrees with language equality.
                (MapKey::Number(a), MapKey::Number(b)) => {
                    a.partial_cmp(b).expect("map keys are finite")
                }
                (MapKey::String(a), MapKey::String(b)) => a.as_ref().cmp(b.as_ref()),
                _ => unreachable!("equal key ranks have equal variants"),
            },
            order => order,
        }
    }

    /// Conservative fuel units for comparing two keys. String ordering may
    /// inspect every byte of their common extent, while kind/bool/number
    /// comparisons are constant work.
    pub fn comparison_units(&self, other: &MapKey) -> u64 {
        match (self, other) {
            (MapKey::String(a), MapKey::String(b)) => u64::try_from(a.len().min(b.len()))
                .unwrap_or(u64::MAX)
                .saturating_add(1),
            _ => 1,
        }
    }

    /// Worst-case units for comparing this key with another map key.
    pub fn comparison_unit_ceiling(&self) -> u64 {
        match self {
            MapKey::String(value) => u64::try_from(value.len())
                .unwrap_or(u64::MAX)
                .saturating_add(1),
            MapKey::Bool(_) | MapKey::Number(_) => 1,
        }
    }

    pub fn to_value(&self) -> Value {
        match self {
            MapKey::Bool(value) => Value::Bool(*value),
            MapKey::Number(value) => Value::Number(*value),
            MapKey::String(value) => Value::String(value.clone()),
        }
    }
}

impl PartialEq for MapKey {
    fn eq(&self, other: &Self) -> bool {
        self.compare(other) == Ordering::Equal
    }
}

impl Eq for MapKey {}

impl fmt::Display for MapKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MapKey::Bool(value) => write!(f, "{value}"),
            MapKey::Number(value) => write!(f, "{value}"),
            MapKey::String(value) => write!(f, "{value:?}"),
        }
    }
}

/// Sort validated map entries into the language's canonical order and fold
/// duplicate keys with the public last-write-wins rule. Returns conservative
/// comparison work units (string bytes, or one for constant-time keys) so
/// bounded evaluators can charge the real sort/dedup work.
///
/// The stable sort is load-bearing: equal keys retain input order before the
/// final value replaces earlier ones.
pub fn canonicalize_map_entries(mut entries: Vec<(MapKey, Value)>) -> (Vec<(MapKey, Value)>, u64) {
    let mut comparison_units = 0u64;
    entries.sort_by(|(a, _), (b, _)| {
        comparison_units = comparison_units.saturating_add(a.comparison_units(b));
        a.compare(b)
    });
    // Compact in place: after the stable sort, equal keys remain in input
    // order. `dedup_by` passes the later entry first; moving its value into the
    // retained earlier slot therefore implements last-write-wins without a
    // second input-sized vector.
    entries.dedup_by(|later, earlier| {
        comparison_units =
            comparison_units.saturating_add(later.0.comparison_units(&earlier.0));
        if later.0 == earlier.0 {
            std::mem::swap(&mut later.1, &mut earlier.1);
            true
        } else {
            false
        }
    });
    // A duplicate-heavy external/replay payload must not leave a tiny map
    // retaining capacity for its full untrusted input.
    entries.shrink_to_fit();
    (entries, comparison_units)
}

#[derive(Clone)]
pub enum Value {
    Number(f64),
    String(Rc<str>),
    Bool(bool),
    List(Rc<Vec<Value>>),
    /// Immutable keyed data in canonical key order: a persistent B+tree, so
    /// an update copies only its root-to-leaf path. Language and host
    /// construction seams validate keys and keep entries unique.
    Map(PMap<MapKey, Value>),
    /// At least two elements; structural equality, `(1, 2)` display.
    Tuple(Rc<Vec<Value>>),
    /// Field order is the construction order (deterministic output).
    Record(Rc<Vec<(FieldName, Value)>>),
    /// A variant-type value: a constructor applied to its (positional)
    /// arguments. Nullary constructors are variants with no args.
    /// Equality is structural (same constructor, equal args).
    Variant {
        ctor: Rc<str>,
        args: Rc<Vec<Value>>,
    },
    /// An unapplied parameterful constructor (`Circle` passed as a value,
    /// e.g. to `List.map`) — callable; applying it with the declared arity
    /// yields a [`Value::Variant`]. Nullary constructors never produce this
    /// (used bare, they ARE the variant value).
    Ctor {
        name: Rc<str>,
        arity: usize,
    },
    Closure(Rc<Closure>),
    /// A partially-applied callable: the underlying callable plus the
    /// arguments supplied so far. Produced only when a call supplies FEWER
    /// arguments than the callee's arity; calling it with the remaining
    /// arguments saturates and dispatches. The saturated call path never
    /// allocates one.
    Partial(Rc<Partial>),
    Builtin(crate::eval::Builtin),
    /// A host-provided external function (see [`crate::eval::Host`]),
    /// identified by its qualified path (`Scene.cube`).
    HostFn(Rc<str>),
    /// An opaque host-owned value (a scene node, a camera, …). The language
    /// can pass it around and hand it back to host functions; it cannot look
    /// inside, compare it, or serialize it.
    HostData(Rc<dyn HostData>),
}

/// What a host value must provide: a type name for display/errors, and
/// `Any` access so the host can downcast its own values back out.
pub trait HostData {
    /// Shown as `<{type_name}>` in run/trace output and error messages.
    fn type_name(&self) -> &'static str;
    fn as_any(&self) -> &dyn std::any::Any;
    /// Whether this opaque value is safe to retain in a model snapshot across
    /// a module reload. Conservative by default: host values such as effects,
    /// subscriptions, and UI trees may contain Functor Lang taggers/messages
    /// that the generic value walker cannot inspect.
    fn is_reload_safe_snapshot(&self) -> bool {
        false
    }
}

/// A lambda value: its IR params/body (shared with the [`crate::ir::Module`])
/// plus the environment captured at its creation site.
pub struct Closure {
    pub params: Rc<Vec<Param>>,
    pub body: Rc<Expr>,
    pub env: Env,
    /// The lambda's node id in the module that created it — the hook
    /// hot-reload rebinding resolves to a *stable* id at the reload boundary
    /// (see [`crate::rebind`]; runtime closures stay lean, Decision 3 of the
    /// closures design note). Guarded by body pointer identity there, so a
    /// stale id from an older module can never mis-rebind.
    pub expr_id: crate::ir::ExprId,
}

/// A partially-applied callable. `callee` is the underlying callable (a
/// closure or a builtin — never a host fn, which the host saturates; never a
/// constructor, which applies fully; nor another `Partial`, which is unwrapped
/// before capture);
/// `applied` are the arguments already supplied. Only produced when a call
/// supplies FEWER args than the callee's arity — the saturated call path never
/// allocates one. The count still needed is derived from the callee's arity
/// (see `Display`), so it can never drift out of sync (e.g. after a hot-reload
/// that changes the callee's parameter count).
pub struct Partial {
    pub callee: Value,
    pub applied: Vec<Value>,
}

/// Lexical environment: one scope per enclosing lambda call, as a persistent
/// parent chain (closures keep their creation-site chain alive via `Rc`).
#[derive(Clone)]
pub struct Env(Option<Rc<Scope>>);

struct Scope {
    vars: Vars,
    parent: Env,
}

/// A scope's bindings; one (a `let`, a one-parameter call) needs no `Vec`.
enum Vars {
    One(BindingId, Value),
    Many(Vec<(BindingId, Value)>),
}

impl Env {
    pub fn empty() -> Env {
        Env(None)
    }

    pub fn child(&self, vars: Vec<(BindingId, Value)>) -> Env {
        Env(Some(Rc::new(Scope {
            vars: Vars::Many(vars),
            parent: self.clone(),
        })))
    }

    /// [`Env::child`] with one binding.
    pub fn bind(&self, binding: BindingId, value: Value) -> Env {
        Env(Some(Rc::new(Scope {
            vars: Vars::One(binding, value),
            parent: self.clone(),
        })))
    }

    pub fn lookup(&self, binding: BindingId) -> Option<Value> {
        let mut cur = self;
        while let Some(scope) = &cur.0 {
            match &scope.vars {
                Vars::One(b, value) if *b == binding => return Some(value.clone()),
                Vars::One(..) => {}
                Vars::Many(vars) => {
                    if let Some((_, value)) = vars.iter().find(|(b, _)| *b == binding) {
                        return Some(value.clone());
                    }
                }
            }
            cur = &scope.parent;
        }
        None
    }
}

/// Preview caps (see [`Value::preview`]): the longest string shown unelided,
/// and how many list/tuple elements and record fields render before `…`.
const MAX_PREVIEW_STRING: usize = 40;
const MAX_PREVIEW_ITEMS: usize = 4;
const MAX_PREVIEW_FIELDS: usize = 6;

/// `value` rendered flat (nested fields kept — one may be what broke) but
/// stopped after `max` bytes, marked `…`, so a huge model costs no more.
pub fn bounded_display(value: &Value, max: usize) -> String {
    struct Capped(String, usize);
    impl std::fmt::Write for Capped {
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            let room = self.1 - self.0.len();
            if text.len() <= room {
                self.0.push_str(text);
                return Ok(());
            }
            let mut end = room;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            self.0.push_str(&text[..end]);
            Err(std::fmt::Error)
        }
    }
    let mut out = Capped(String::new(), max);
    match std::fmt::write(&mut out, format_args!("{value}")) {
        Ok(()) => out.0,
        Err(_) => out.0 + "…",
    }
}

impl Value {
    /// Whether this value renders short and complete on one line — the
    /// editor shows primitives inline in full, while composites get the
    /// depth-limited [`Value::preview`] inline and the full `Display` on
    /// hover. Callables and host data count as primitive: their `Display` is
    /// already a short opaque tag (`<fn(x)>`, `<ctor Circle>`). Empty
    /// collections are primitive too (`[]` / `Map.fromList([])` are complete).
    pub fn is_primitive(&self) -> bool {
        match self {
            Value::Number(_) | Value::Bool(_) => true,
            // The cap is CHARACTERS; `take(N+1)` bounds the count work.
            Value::String(s) => s.chars().take(MAX_PREVIEW_STRING + 1).count() <= MAX_PREVIEW_STRING,
            Value::Variant { args, .. } => args.is_empty(),
            Value::List(items) => items.is_empty(),
            Value::Map(entries) => entries.is_empty(),
            Value::Record(fields) => fields.is_empty(),
            Value::Tuple(_) => false, // never empty (two elements minimum)
            Value::Ctor { .. }
            | Value::Closure(_)
            | Value::Partial(_)
            | Value::Builtin(_)
            | Value::HostFn(_)
            | Value::HostData(_) => true,
        }
    }

    /// A one-line, depth-limited preview: scalars in full (long strings
    /// capped), ONE level of structure with nested composites elided to `…`,
    /// and long collections elided after a few items. The full rendering is
    /// `Display`; a primitive's preview equals it.
    pub fn preview(&self) -> String {
        self.preview_at(0)
    }

    fn preview_at(&self, depth: usize) -> String {
        // Below the top level, only scalar-shaped values still render —
        // nested structure elides.
        if depth >= 1 && !self.is_primitive() {
            return "…".to_string();
        }
        match self {
            Value::String(s) if !self.is_primitive() => {
                // Cap at MAX_PREVIEW_STRING CHARACTERS; the trailing ellipsis
                // (inside the quotes) marks the cut. Pop exactly the closing
                // delimiter — a trim would also eat an escaped quote at the cut.
                let cut = s
                    .char_indices()
                    .nth(MAX_PREVIEW_STRING)
                    .map(|(i, _)| i)
                    .unwrap_or(s.len());
                let mut out = format!("{:?}", &s[..cut]);
                out.pop();
                out.push('…');
                out.push('"');
                out
            }
            Value::List(items) => {
                let shown: Vec<String> = items
                    .iter()
                    .take(MAX_PREVIEW_ITEMS)
                    .map(|v| v.preview_at(depth + 1))
                    .collect();
                let tail = if items.len() > MAX_PREVIEW_ITEMS { ", …" } else { "" };
                format!("[{}{tail}]", shown.join(", "))
            }
            Value::Map(entries) => {
                let shown: Vec<String> = entries
                    .iter()
                    .take(MAX_PREVIEW_ITEMS)
                    .map(|(key, value)| {
                        format!(
                            "({}, {})",
                            key.to_value().preview_at(depth + 1),
                            value.preview_at(depth + 1)
                        )
                    })
                    .collect();
                let tail = if entries.len() > MAX_PREVIEW_ITEMS {
                    ", …"
                } else {
                    ""
                };
                format!("Map.fromList([{}{tail}])", shown.join(", "))
            }
            Value::Tuple(items) => {
                let shown: Vec<String> = items
                    .iter()
                    .take(MAX_PREVIEW_ITEMS)
                    .map(|v| v.preview_at(depth + 1))
                    .collect();
                let tail = if items.len() > MAX_PREVIEW_ITEMS { ", …" } else { "" };
                format!("({}{tail})", shown.join(", "))
            }
            Value::Record(fields) => {
                let shown: Vec<String> = fields
                    .iter()
                    .take(MAX_PREVIEW_FIELDS)
                    .map(|(name, value)| format!("{name}: {}", value.preview_at(depth + 1)))
                    .collect();
                let tail = if fields.len() > MAX_PREVIEW_FIELDS { ", …" } else { "" };
                format!("{{ {}{tail} }}", shown.join(", "))
            }
            Value::Variant { ctor, args } if !args.is_empty() => {
                let shown: Vec<String> = args
                    .iter()
                    .take(MAX_PREVIEW_ITEMS)
                    .map(|v| v.preview_at(depth + 1))
                    .collect();
                let tail = if args.len() > MAX_PREVIEW_ITEMS { ", …" } else { "" };
                format!("{ctor}({}{tail})", shown.join(", "))
            }
            // Every remaining shape is primitive: `Display` is already short.
            other => other.to_string(),
        }
    }
}

#[cfg(test)]
mod map_tests {
    use super::{canonicalize_map_entries, reload_safe_walk, MapKey, Value};
    use crate::pmap::PMap;
    use std::rc::Rc;

    fn insert(map: &mut PMap<MapKey, Value>, key: f64, value: Value) {
        let key = MapKey::Number(key);
        let search = map
            .search(&mut |stored: &MapKey| Ok::<_, ()>(stored.compare(&key)))
            .unwrap();
        map.insert_at(search, key, value);
    }

    /// The gap bench's history (6.8k entries, 900 frames of 20 writes) is
    /// walked once per distinct node, not once per snapshot.
    #[test]
    fn reload_safety_walks_a_shared_history_once() {
        let entries = (0..6800).map(|k| (MapKey::Number(k as f64), Value::Number(0.0)));
        let mut map = PMap::from_sorted(entries.collect()).0;
        let mut history = vec![Value::Map(map.clone())];
        for frame in 0..900 {
            for j in 0..20 {
                let key = ((frame * 13 + j * 7) % 6800) as f64;
                insert(&mut map, key, Value::Number(frame as f64));
            }
            history.push(Value::Map(map.clone()));
        }
        let visited = reload_safe_walk(&history).expect("plain data is safe");
        // Roots, plus the base map's values once, plus each frame's new
        // leaves (at most 20 of 16 values).
        assert!(
            visited <= history.len() + 6800 + 900 * 20 * 16,
            "visited {visited}"
        );
        // A per-snapshot walk would visit 901 x 6800 values.
        assert!(visited * 20 < 901 * 6800);

        // A non-data value in one late snapshot is still found.
        let ctor = Value::Ctor {
            name: Rc::from("Door"),
            arity: 1,
        };
        insert(&mut map, 6799.0, ctor);
        history.push(Value::Map(map));
        assert!(!Value::all_reload_safe(&history));
    }

    #[test]
    fn comparison_units_cover_string_bytes_and_scalar_constant_work() {
        let short = MapKey::String(Rc::from("abc"));
        let long = MapKey::String(Rc::from("abcdef"));

        assert_eq!(MapKey::Bool(false).comparison_units(&MapKey::Bool(true)), 1);
        assert_eq!(
            MapKey::Number(1.0).comparison_units(&MapKey::Number(2.0)),
            1
        );
        assert_eq!(short.comparison_units(&MapKey::Bool(false)), 1);
        assert_eq!(short.comparison_units(&long), 4);
        assert_eq!(short.comparison_unit_ceiling(), 4);
        assert_eq!(long.comparison_unit_ceiling(), 7);
    }

    #[test]
    fn duplicate_heavy_canonicalization_compacts_and_keeps_the_last_value() {
        let entries = (0..1024)
            .map(|value| {
                (
                    MapKey::String(Rc::from("same")),
                    Value::Number(value as f64),
                )
            })
            .collect();
        let (canonical, _) = canonicalize_map_entries(entries);

        assert_eq!(canonical.len(), 1);
        assert!(
            canonical.capacity() < 1024,
            "a one-entry map retained the untrusted input capacity"
        );
        assert!(matches!(canonical[0].1, Value::Number(value) if value == 1023.0));
    }
}

// NOTE on deep values and the native stack: `Value` deliberately has NO
// manual `Drop` — an iterative-teardown Drop was built and measured at ~2x
// frame_bench wall-clock (every dying container paid worklist/TLS churn that
// compiled drop glue does for free), so dropping a deeply nested value
// (an iteratively-built `[acc]` fold nest) still recurses to the value's
// depth, like any Rust tree. Bounded evaluation makes this safe by
// arithmetic instead: a budgeted run cannot BUILD a value deeper than its
// step budget, so tooling that evaluates user code in-process runs it on a
// worker thread whose stack scales with the budget (~100 bytes/level — see
// `run_expects_budgeted`). `Display` and `value_eq` are iterative, so
// rendering/comparing a deep value is depth-safe everywhere.

impl fmt::Display for Value {
    /// Iterative (explicit work stack), NOT recursive: a value's nesting
    /// depth is user-controlled (a fold wrapping `[acc]` per step builds
    /// depth far past any recursion limit for one budget-charge per level),
    /// and rendering runs inside editor/tooling processes where a stack
    /// overflow is a host crash, not an error. Output is byte-identical to
    /// the old recursive rendering (pinned by the run/trace goldens).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        /// Pending work: a value to render, or literal text (separators,
        /// closers, field names — all borrowed from `self` or 'static).
        enum Tok<'a> {
            Val(&'a Value),
            Key(&'a MapKey),
            Text(&'a str),
        }
        let mut stack: Vec<Tok> = vec![Tok::Val(self)];
        while let Some(tok) = stack.pop() {
            let value = match tok {
                Tok::Text(s) => {
                    f.write_str(s)?;
                    continue;
                }
                Tok::Key(key) => {
                    write!(f, "{key}")?;
                    continue;
                }
                Tok::Val(value) => value,
            };
            match value {
                Value::Number(n) => write!(f, "{n}")?,
                Value::String(s) => write!(f, "{s:?}")?,
                Value::Bool(b) => write!(f, "{b}")?,
                // Sequences push their parts in REVERSE (the stack pops
                // last-in-first), so text still emits left-to-right.
                Value::Tuple(items) => {
                    f.write_str("(")?;
                    stack.push(Tok::Text(")"));
                    for (i, item) in items.iter().enumerate().rev() {
                        stack.push(Tok::Val(item));
                        if i > 0 {
                            stack.push(Tok::Text(", "));
                        }
                    }
                }
                Value::List(items) => {
                    f.write_str("[")?;
                    stack.push(Tok::Text("]"));
                    for (i, item) in items.iter().enumerate().rev() {
                        stack.push(Tok::Val(item));
                        if i > 0 {
                            stack.push(Tok::Text(", "));
                        }
                    }
                }
                Value::Map(entries) => {
                    f.write_str("Map.fromList([")?;
                    stack.push(Tok::Text("])"));
                    for (i, (key, value)) in entries.iter().enumerate().rev() {
                        stack.push(Tok::Text(")"));
                        stack.push(Tok::Val(value));
                        stack.push(Tok::Text(", "));
                        stack.push(Tok::Key(key));
                        stack.push(Tok::Text("("));
                        if i > 0 {
                            stack.push(Tok::Text(", "));
                        }
                    }
                }
                Value::Record(fields) => {
                    f.write_str("{ ")?;
                    stack.push(Tok::Text(" }"));
                    for (i, (name, value)) in fields.iter().enumerate().rev() {
                        stack.push(Tok::Val(value));
                        stack.push(Tok::Text(": "));
                        stack.push(Tok::Text(name));
                        if i > 0 {
                            stack.push(Tok::Text(", "));
                        }
                    }
                }
                Value::Variant { ctor, args } => {
                    write!(f, "{ctor}")?;
                    if !args.is_empty() {
                        f.write_str("(")?;
                        stack.push(Tok::Text(")"));
                        for (i, arg) in args.iter().enumerate().rev() {
                            stack.push(Tok::Val(arg));
                            if i > 0 {
                                stack.push(Tok::Text(", "));
                            }
                        }
                    }
                }
                Value::Ctor { name, .. } => write!(f, "<ctor {name}>")?,
                Value::Closure(closure) => {
                    write!(f, "<fn(")?;
                    for (i, param) in closure.params.iter().enumerate() {
                        if i > 0 {
                            write!(f, ", ")?;
                        }
                        write!(f, "{}", param.name)?;
                    }
                    write!(f, ")>")?
                }
                Value::Partial(p) => {
                    // How many args are still needed, derived live from the
                    // callee's arity (a Partial's callee is always a closure or
                    // a builtin — see [`Partial`]).
                    let arity = match &p.callee {
                        Value::Closure(c) => c.params.len(),
                        Value::Builtin(b) => crate::eval::builtin_arity(*b),
                        _ => p.applied.len(),
                    };
                    write!(f, "<partial {} more>", arity.saturating_sub(p.applied.len()))?
                }
                Value::Builtin(b) => write!(f, "<builtin {}>", builtin_name(*b))?,
                Value::HostFn(path) => write!(f, "<host {path}>")?,
                Value::HostData(data) => write!(f, "<{}>", data.type_name())?,
            }
        }
        Ok(())
    }
}

impl Value {
    /// Whether a retained snapshot is independent of a loaded Functor module.
    ///
    /// Closures (including a partially-applied closure) hold `Rc`s into the
    /// module IR that created them. First-class constructors also carry the
    /// arity declared by that module. Plain immutable data is safe; callable
    /// values are conservatively excluded, and opaque host values decide
    /// through [`HostData`].
    pub fn is_reload_safe_snapshot(&self) -> bool {
        Value::all_reload_safe([self])
    }

    /// [`Self::is_reload_safe_snapshot`] for every value. One walk with one
    /// `seen` set: containers and map nodes shared between values (a
    /// history of snapshots) are checked once, not once per snapshot.
    pub fn all_reload_safe<'a>(values: impl IntoIterator<Item = &'a Value>) -> bool {
        reload_safe_walk(values).is_some()
    }

    /// What kind of value this is, for error messages ("cannot call a number").
    pub fn kind_name(&self) -> &'static str {
        match self {
            Value::Number(_) => "a number",
            Value::String(_) => "a string",
            Value::Bool(_) => "a bool",
            Value::List(_) => "a list",
            Value::Map(_) => "a map",
            Value::Tuple(_) => "a tuple",
            Value::Record(_) => "a record",
            Value::Variant { .. } => "a variant",
            Value::Ctor { .. } => "a constructor",
            Value::Closure(_) => "a function",
            Value::Partial(_) => "a partially-applied function",
            Value::Builtin(_) => "a builtin",
            Value::HostFn(_) => "a host function",
            Value::HostData(data) => data.type_name(),
        }
    }
}

/// The reload-safety walk: `None` if any value is unsafe, else how many
/// values it visited. Iterative, since value depth is user-controlled.
fn reload_safe_walk<'a>(values: impl IntoIterator<Item = &'a Value>) -> Option<usize> {
    let mut seen = std::collections::HashSet::new();
    let mut work: Vec<&Value> = values.into_iter().collect();
    let mut visited = 0;
    while let Some(value) = work.pop() {
        visited += 1;
        match value {
            Value::List(items) | Value::Tuple(items) => {
                if seen.insert(Rc::as_ptr(items) as *const ()) {
                    work.extend(items.iter());
                }
            }
            Value::Map(entries) => {
                entries.for_each_unseen_leaf(&mut seen, |leaf| {
                    work.extend(leaf.iter().map(|(_, value)| value))
                });
            }
            Value::Record(fields) => {
                if seen.insert(Rc::as_ptr(fields) as *const ()) {
                    work.extend(fields.iter().map(|(_, value)| value));
                }
            }
            Value::Variant { args, .. } => {
                if seen.insert(Rc::as_ptr(args) as *const ()) {
                    work.extend(args.iter());
                }
            }
            Value::Partial(partial) => {
                work.push(&partial.callee);
                work.extend(partial.applied.iter());
            }
            Value::Number(_) | Value::String(_) | Value::Bool(_) => {}
            Value::Closure(_) | Value::Ctor { .. } | Value::Builtin(_) | Value::HostFn(_) => {
                return None
            }
            Value::HostData(data) => {
                if !data.is_reload_safe_snapshot() {
                    return None;
                }
            }
        }
    }
    Some(visited)
}
