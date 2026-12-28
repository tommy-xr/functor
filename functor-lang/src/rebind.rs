//! Hot-reload rebinding for closures stored in the model — B5 part 2
//! (docs/functor-lang.md; design: `~/notes/ideas/functor-lang/closures.md`).
//!
//! Globals rebind across a reload for free (they are late-bound by name at
//! call time), but a closure VALUE held in the model keeps `Rc`s into the
//! old module's IR — before this pass, editing a stored behavior did
//! nothing. The design note's decisions, implemented here:
//!
//! - **Rebind, not content-address**: a stored closure adopts the edited
//!   code, exactly like `tick` does. Its captured environment is carried
//!   over — new code, old data.
//! - **Stable ids by name/path, never by bare index** (the note's explicit
//!   warning): a lambda's id is its enclosing def's name plus a path of
//!   NAMED segments where the source provides names — record fields
//!   (`make/fn/.mul`), `let` binders (`=f`) — with positional segments
//!   (`[2]`, `:0`, `|1`) only where nothing is named. Named positions are
//!   stable under inserting/removing siblings; a lambda that only has a
//!   positional identity can still drift on such edits — give it a `let`
//!   name to give it a stable identity.
//! - **Identity resolved at the boundary**: runtime closures carry only
//!   their [`ExprId`]; both id tables are derived HERE, at reload time,
//!   off the hot path.
//! - **Fail loud, keep running**: a closure whose id has no match in the
//!   new module, whose new body captures a name the old one didn't, or
//!   whose capture is now made by a different KIND of binder (a parameter
//!   vs a `let` vs a pattern variable) keeps its old behavior and reports
//!   a warning — a reload must never kill the session.
//!
//! Captured-env carry-over resolves each free variable of the NEW body
//! against the OLD lambda's own free list (name → the exact old
//! `BindingId` the old code referred to → its value in the saved env) —
//! never by scanning the env chain, so a stale shadowed binding of the
//! same name can't be picked up. Carried values rebind recursively
//! (closures capturing closures), as do values inside lists, records, and
//! variants. Functor Lang data is acyclic (immutable values, late-bound recursion),
//! so the walk terminates.
//!
//! A stale closure from TWO reloads ago (kept once with a warning) carries
//! an id from a module we no longer have; ids could collide, so the body
//! `Rc` pointer-identity guard makes it unidentifiable rather than wrongly
//! identified: a closure only rebinds if its body IS the old module's node
//! for that id.

use std::collections::HashMap;
use std::rc::Rc;

use crate::ir::{BindingId, Expr, ExprId, ExprKind, Module, Param, Pattern, PatternKind};
use crate::pmap::{map_changed, NodeMemo};
use crate::value::{Closure, Env, MapKey, Value};

/// What a reload's rebind pass did — the producer prints this.
#[derive(Debug, Default)]
pub struct RebindReport {
    /// Closures rebound to new code (old env carried over).
    pub rebound: usize,
    /// Closures kept on their old code, with why.
    pub warnings: Vec<String>,
}

/// What kind of binder introduced a binding — carried captures must agree
/// (a `k` that was a parameter and is now a `let` is a semantic change the
/// old saved value can't stand in for; see the module doc).
#[derive(Clone, Copy, PartialEq, Debug)]
enum BinderKind {
    Param,
    Let,
    PatternVar,
}

impl BinderKind {
    fn describe(self) -> &'static str {
        match self {
            BinderKind::Param => "a parameter",
            BinderKind::Let => "a `let`",
            BinderKind::PatternVar => "a pattern variable",
        }
    }
}

/// One lambda of a module, keyed by stable id.
struct LambdaInfo {
    params: Rc<Vec<Param>>,
    body: Rc<Expr>,
    expr_id: ExprId,
    /// Free variables of the body — captured LOCALS only (globals are
    /// late-bound by name and need no carry-over): `(name, binding)` pairs
    /// in first-use order. Names are unique within one lambda (lexical
    /// scoping: every free use of a name sees the same binding).
    free: Vec<(String, BindingId)>,
}

/// Both directions of a module's lambda identity, derived on demand.
struct ModuleIndex {
    by_stable: HashMap<String, LambdaInfo>,
    stable_by_expr: HashMap<u32, String>,
    binder_kinds: HashMap<u32, BinderKind>,
    /// Canonical constructor name to the arity declared by this module.
    ctors: HashMap<String, usize>,
}

/// Rebind every closure reachable from `value`: closures created by
/// `old` whose stable id resolves in `new` get the new code with their
/// captured env carried over. Everything else is preserved.
pub fn rebind_value(value: &Value, old: &Module, new: &Module) -> (Value, RebindReport) {
    let old_index = index_module(old);
    let new_index = index_module(new);
    let mut report = RebindReport::default();
    let mut memo = Memo::default();
    let rebound = walk(value, &old_index, &new_index, &mut report, &mut memo);
    (rebound.unwrap_or_else(|| value.clone()), report)
}

/// Results by identity, so a value or map node the model shares (a
/// retained history) is walked once and stays shared. Keys pair the shared
/// allocation with a kind/constructor tag: a host may share one `args`
/// vector between two variants, which must not share a result.
#[derive(Default)]
struct Memo {
    values: HashMap<(*const (), usize), Option<Value>>,
    map_nodes: NodeMemo<MapKey, Value>,
}

impl AsMut<NodeMemo<MapKey, Value>> for Memo {
    fn as_mut(&mut self) -> &mut NodeMemo<MapKey, Value> {
        &mut self.map_nodes
    }
}

/// The rebound value, or `None` when nothing inside changed: unchanged
/// containers are kept, not rebuilt.
fn walk(
    value: &Value,
    old: &ModuleIndex,
    new: &ModuleIndex,
    report: &mut RebindReport,
    memo: &mut Memo,
) -> Option<Value> {
    // Tag: 1 list, 2 tuple, a variant's constructor address, else 0.
    let key = match value {
        Value::List(items) => Some((Rc::as_ptr(items) as *const (), 1)),
        Value::Tuple(items) => Some((Rc::as_ptr(items) as *const (), 2)),
        Value::Record(fields) => Some((Rc::as_ptr(fields) as *const (), 0)),
        Value::Variant { ctor, args } => Some((
            Rc::as_ptr(args) as *const (),
            Rc::as_ptr(ctor) as *const u8 as usize,
        )),
        Value::Closure(closure) => Some((Rc::as_ptr(closure) as *const (), 0)),
        Value::Partial(partial) => Some((Rc::as_ptr(partial) as *const (), 0)),
        _ => None,
    };
    if let Some(done) = key.and_then(|key| memo.values.get(&key)) {
        return done.clone();
    }
    let rebound = match value {
        Value::Number(_)
        | Value::String(_)
        | Value::Bool(_)
        | Value::Builtin(_)
        | Value::HostFn(_)
        // Host values are opaque to the language; they cannot hold Functor Lang
        // closures.
        | Value::HostData(_) => None,
        Value::Ctor { name, arity } => match rebind_ctor(name, *arity, old, new, report) {
            Value::Ctor { arity: kept, .. } if kept == *arity => None,
            rebound => Some(rebound),
        },
        Value::List(items) => {
            walk_all(items, old, new, report, memo).map(|items| Value::List(Rc::new(items)))
        }
        Value::Map(entries) => entries
            .map_values(memo, &mut |value, memo| walk(value, old, new, report, memo))
            .map(Value::Map),
        Value::Tuple(items) => {
            walk_all(items, old, new, report, memo).map(|items| Value::Tuple(Rc::new(items)))
        }
        Value::Record(fields) => map_changed(fields, |(name, value)| {
            Some((name.clone(), walk(value, old, new, report, memo)?))
        })
        .map(|fields| Value::Record(Rc::new(fields))),
        Value::Variant { ctor, args } => {
            walk_all(args, old, new, report, memo).map(|args| Value::Variant {
                ctor: ctor.clone(),
                args: Rc::new(args),
            })
        }
        Value::Closure(closure) => match rebind_closure(closure, old, new, report, memo) {
            Value::Closure(kept) if Rc::ptr_eq(&kept, closure) => None,
            rebound => Some(rebound),
        },
        Value::Partial(partial) => rebind_partial(partial, old, new, report, memo),
    };
    if let Some(key) = key {
        memo.values.insert(key, rebound.clone());
    }
    rebound
}

/// Rebind each item; `None` when none changed.
fn walk_all(
    items: &[Value],
    old: &ModuleIndex,
    new: &ModuleIndex,
    report: &mut RebindReport,
    memo: &mut Memo,
) -> Option<Vec<Value>> {
    map_changed(items, |item| walk(item, old, new, report, memo))
}

fn rebind_ctor(
    name: &Rc<str>,
    arity: usize,
    old: &ModuleIndex,
    new: &ModuleIndex,
    report: &mut RebindReport,
) -> Value {
    // As with closures, only identify a value that agrees with the module we
    // are actually replacing. This prevents a constructor kept across an
    // earlier reload from being silently matched to a later declaration that
    // happens to reuse its name.
    if old.ctors.get(name.as_ref()) != Some(&arity) {
        report.warnings.push(format!(
            "stored constructor `{name}` predates the previous reload; keeping its old arity"
        ));
        return Value::Ctor {
            name: name.clone(),
            arity,
        };
    }

    let Some(&new_arity) = new.ctors.get(name.as_ref()) else {
        report.warnings.push(format!(
            "stored constructor `{name}` has no match after the edit; keeping its old arity"
        ));
        return Value::Ctor {
            name: name.clone(),
            arity,
        };
    };

    if new_arity == 0 {
        Value::Variant {
            ctor: name.clone(),
            args: Rc::new(Vec::new()),
        }
    } else {
        Value::Ctor {
            name: name.clone(),
            arity: new_arity,
        }
    }
}

/// A partial's callee is a closure or a builtin — constructors apply fully, so
/// no partial can name one (see [`crate::eval`]). Both halves just rebind.
fn rebind_partial(
    partial: &Rc<crate::value::Partial>,
    old: &ModuleIndex,
    new: &ModuleIndex,
    report: &mut RebindReport,
    memo: &mut Memo,
) -> Option<Value> {
    let callee = walk(&partial.callee, old, new, report, memo);
    let applied = walk_all(&partial.applied, old, new, report, memo);
    if callee.is_none() && applied.is_none() {
        return None;
    }
    Some(Value::Partial(Rc::new(crate::value::Partial {
        callee: callee.unwrap_or_else(|| partial.callee.clone()),
        applied: applied.unwrap_or_else(|| partial.applied.clone()),
    })))
}

fn rebind_closure(
    closure: &Rc<Closure>,
    old: &ModuleIndex,
    new: &ModuleIndex,
    report: &mut RebindReport,
    memo: &mut Memo,
) -> Value {
    // A kept closure is kept ATOMICALLY: its captured env is not walked, so
    // closures inside it stay on their old bodies too — the old body refers
    // to old binding ids, and mixing rebuilt inner values into it would be
    // incoherent. The warning names the outermost closure.
    let keep = |report: &mut RebindReport, why: String| {
        report.warnings.push(why);
        Value::Closure(closure.clone())
    };
    // Identify the closure against the OLD module. The pointer guard makes a
    // stale id (a closure kept across an earlier reload) unidentifiable
    // rather than wrongly identified.
    let old_info = old
        .stable_by_expr
        .get(&closure.expr_id.raw())
        .and_then(|id| old.by_stable.get(id.as_str()).map(|info| (id, info)))
        .filter(|(_, info)| Rc::ptr_eq(&info.body, &closure.body));
    let Some((stable, old_info)) = old_info else {
        return keep(
            report,
            "a stored closure predates the previous reload; keeping its old body".to_string(),
        );
    };
    let Some(info) = new.by_stable.get(stable) else {
        return keep(
            report,
            format!(
                "stored closure `{stable}` has no match after the edit \
(renamed, deleted, or moved); keeping its old body"
            ),
        );
    };
    // An arity change would rebind cleanly and then fail at every call
    // site, one frame later and with a worse message — report it HERE.
    if info.params.len() != closure.params.len() {
        return keep(
            report,
            format!(
                "stored closure `{stable}` changed arity ({} -> {} parameters); \
keeping its old body",
                closure.params.len(),
                info.params.len()
            ),
        );
    }
    // Carry the captured env over: each free variable of the NEW body must
    // be a capture the OLD body also made (same name, same kind of binder) —
    // then the value comes from the exact binding the old code referred to.
    let mut vars = Vec::with_capacity(info.free.len());
    for (name, new_binding) in &info.free {
        let Some((_, old_binding)) = old_info.free.iter().find(|(n, _)| n == name) else {
            return keep(
                report,
                format!(
                    "stored closure `{stable}` now captures `{name}`, which it did not \
capture before; keeping its old body"
                ),
            );
        };
        let (old_kind, new_kind) = (
            old.binder_kinds.get(&old_binding.0).copied(),
            new.binder_kinds.get(&new_binding.0).copied(),
        );
        if old_kind != new_kind {
            let describe = |k: Option<BinderKind>| k.map_or("unknown", BinderKind::describe);
            return keep(
                report,
                format!(
                    "stored closure `{stable}` captures `{name}` differently after the \
edit ({} before, {} now); keeping its old body",
                    describe(old_kind),
                    describe(new_kind)
                ),
            );
        }
        let Some(value) = closure.env.lookup(*old_binding) else {
            return keep(
                report,
                format!(
                    "stored closure `{stable}`: its saved environment is missing \
`{name}`; keeping its old body"
                ),
            );
        };
        let value = walk(&value, old, new, report, memo).unwrap_or(value);
        vars.push((*new_binding, value));
    }
    report.rebound += 1;
    Value::Closure(Rc::new(Closure {
        params: info.params.clone(),
        body: info.body.clone(),
        env: Env::empty().child(vars),
        expr_id: info.expr_id,
    }))
}

/// Derive a module's lambda-identity index (both directions) plus its
/// binder-kind table. Runs only at the reload boundary.
fn index_module(module: &Module) -> ModuleIndex {
    let mut index = ModuleIndex {
        by_stable: HashMap::new(),
        stable_by_expr: HashMap::new(),
        binder_kinds: HashMap::new(),
        ctors: HashMap::new(),
    };
    for ty in &module.types {
        if let crate::ast::TypeBody::Variants(variants) = &ty.body {
            for variant in variants {
                index
                    .ctors
                    .insert(variant.name.clone(), variant.fields.len());
            }
        }
    }
    for def in &module.defs {
        let mut path: Vec<String> = Vec::new();
        collect(&def.value, &def.name, &mut path, &mut index);
    }
    index
}

/// Walk one def's expression tree building path-based ids (see the module
/// doc) and the binder-kind table. Every multi-child edge contributes a
/// segment — named where the source names it — so ids are unique; a def's
/// root lambda gets the bare def name.
fn collect(expr: &Expr, def: &str, path: &mut Vec<String>, index: &mut ModuleIndex) {
    let seg = |expr: &Expr, segment: String, path: &mut Vec<String>, index: &mut ModuleIndex| {
        path.push(segment);
        collect(expr, def, path, index);
        path.pop();
    };
    match &expr.kind {
        ExprKind::Lambda { params, body, .. } => {
            let stable = if path.is_empty() {
                def.to_string()
            } else {
                format!("{def}/{}", path.join("/"))
            };
            for param in params.iter() {
                index
                    .binder_kinds
                    .insert(param.binding.0, BinderKind::Param);
            }
            let mut free = Vec::new();
            let mut bound: Vec<BindingId> = params.iter().map(|p| p.binding).collect();
            free_vars(body, &mut bound, &mut free);
            index.stable_by_expr.insert(expr.id.raw(), stable.clone());
            index.by_stable.insert(
                stable,
                LambdaInfo {
                    params: params.clone(),
                    body: body.clone(),
                    expr_id: expr.id,
                    free,
                },
            );
            seg(body, "fn".to_string(), path, index);
        }
        // The body is transparent, so adding a clause shifts no ids in it.
        ExprKind::Contract {
            clauses,
            result,
            body,
            ..
        } => {
            index.binder_kinds.insert(result.0, BinderKind::Let);
            for (i, clause) in clauses.iter().enumerate() {
                seg(&clause.expr, format!("{}{i}", clause.kind.word()), path, index);
            }
            collect(body, def, path, index);
        }
        ExprKind::Let {
            binding,
            name,
            value,
            body,
            ..
        } => {
            index.binder_kinds.insert(binding.0, BinderKind::Let);
            seg(value, format!("={name}"), path, index);
            // The body is the continuation — transparent, so wrapping code
            // in a new `let` does not shift ids further down the spine.
            collect(body, def, path, index);
        }
        ExprKind::Assign {
            name, value, rest, ..
        } => {
            seg(value, format!(":={name}"), path, index);
            collect(rest, def, path, index);
        }
        ExprKind::Record(fields) => {
            for field in fields {
                seg(&field.value, format!(".{}", field.name), path, index);
            }
        }
        ExprKind::RecordUpdate { base, fields } => {
            seg(base, "base".to_string(), path, index);
            for field in fields {
                seg(&field.value, format!(".{}", field.name), path, index);
            }
        }
        ExprKind::List(items) => {
            for (i, item) in items.iter().enumerate() {
                seg(item, format!("[{i}]"), path, index);
            }
        }
        ExprKind::ListCons { items, tail } => {
            for (i, item) in items.iter().enumerate() {
                seg(item, format!("[{i}]"), path, index);
            }
            seg(tail, "..tail".to_string(), path, index);
        }
        ExprKind::Tuple(items) => {
            for (i, item) in items.iter().enumerate() {
                seg(item, format!("({i})"), path, index);
            }
        }
        ExprKind::InterpolatedString(parts) => {
            for (i, part) in parts.iter().enumerate() {
                if let crate::ir::StringPart::Expr(expr) = part {
                    seg(expr, format!("{{{i}}}"), path, index);
                }
            }
        }
        ExprKind::Call { callee, args } => {
            seg(callee, "callee".to_string(), path, index);
            for (i, arg) in args.iter().enumerate() {
                seg(arg, format!(":{i}"), path, index);
            }
        }
        ExprKind::Binary { lhs, rhs, .. } | ExprKind::Logical { lhs, rhs, .. } => {
            seg(lhs, "lhs".to_string(), path, index);
            seg(rhs, "rhs".to_string(), path, index);
        }
        ExprKind::Match { scrutinee, arms } => {
            seg(scrutinee, "match".to_string(), path, index);
            for (i, arm) in arms.iter().enumerate() {
                pattern_binders(&arm.pattern, &mut |binding, _| {
                    index.binder_kinds.insert(binding.0, BinderKind::PatternVar);
                });
                seg(&arm.body, format!("|{i}"), path, index);
            }
        }
        ExprKind::If {
            cond,
            then_branch,
            else_branch,
        } => {
            seg(cond, "if".to_string(), path, index);
            seg(then_branch, "then".to_string(), path, index);
            seg(else_branch, "else".to_string(), path, index);
        }
        // Single-child edges are transparent: uniqueness is preserved, and
        // e.g. negating or field-accessing around a lambda keeps its id.
        ExprKind::Neg(inner) | ExprKind::Not(inner) => collect(inner, def, path, index),
        ExprKind::FieldAccess { object, .. } => collect(object, def, path, index),
        ExprKind::Number(_)
        | ExprKind::String(_)
        | ExprKind::Bool(_)
        | ExprKind::Local { .. }
        | ExprKind::LocalMut { .. }
        | ExprKind::Global(_)
        | ExprKind::External(_)
        | ExprKind::Ctor { .. } => {}
    }
}

/// Free variables of `body`: `Local` references whose binding is not in
/// `bound` (params of the lambda itself plus binders introduced inside).
/// `LocalMut` cannot cross a lambda boundary (lowering rejects the capture),
/// so only `Local` matters. First-use order, deduplicated by binding.
fn free_vars(expr: &Expr, bound: &mut Vec<BindingId>, free: &mut Vec<(String, BindingId)>) {
    match &expr.kind {
        ExprKind::Local { binding, name } => {
            if !bound.contains(binding) && !free.iter().any(|(_, b)| b == binding) {
                free.push((name.clone(), *binding));
            }
        }
        ExprKind::Let {
            binding,
            value,
            body,
            ..
        } => {
            // Functor Lang `let` is non-recursive: the value cannot see the binding.
            free_vars(value, bound, free);
            bound.push(*binding);
            free_vars(body, bound, free);
            bound.pop();
        }
        ExprKind::Contract { result, .. } => {
            bound.push(*result);
            each_child(expr, &mut |child| free_vars(child, bound, free));
            bound.pop();
        }
        ExprKind::Match { scrutinee, arms } => {
            free_vars(scrutinee, bound, free);
            for arm in arms {
                let before = bound.len();
                pattern_binders(&arm.pattern, &mut |binding, _| bound.push(binding));
                free_vars(&arm.body, bound, free);
                bound.truncate(before);
            }
        }
        // A nested lambda's own params bind inside it; its OTHER free vars
        // are (transitively) free here too.
        ExprKind::Lambda { params, body, .. } => {
            let before = bound.len();
            bound.extend(params.iter().map(|p| p.binding));
            free_vars(body, bound, free);
            bound.truncate(before);
        }
        _ => each_child(expr, &mut |child| free_vars(child, bound, free)),
    }
}

fn pattern_binders(pattern: &Pattern, f: &mut impl FnMut(BindingId, &str)) {
    match &pattern.kind {
        PatternKind::Var { binding, name } => f(*binding, name),
        PatternKind::Ctor { args, .. } | PatternKind::Tuple(args) => {
            for arg in args {
                pattern_binders(arg, f);
            }
        }
        PatternKind::List { items, tail } => {
            for arg in items {
                pattern_binders(arg, f);
            }
            if let Some(tail) = tail {
                pattern_binders(tail, f);
            }
        }
        PatternKind::Wildcard
        | PatternKind::Number(_)
        | PatternKind::Bool(_)
        | PatternKind::String(_) => {}
    }
}

/// Apply `f` to every direct child expression of `expr`.
pub(crate) fn each_child<'a>(expr: &'a Expr, f: &mut impl FnMut(&'a Expr)) {
    match &expr.kind {
        ExprKind::Number(_)
        | ExprKind::String(_)
        | ExprKind::Bool(_)
        | ExprKind::Local { .. }
        | ExprKind::LocalMut { .. }
        | ExprKind::Global(_)
        | ExprKind::External(_)
        | ExprKind::Ctor { .. } => {}
        ExprKind::Record(fields) => {
            for field in fields {
                f(&field.value);
            }
        }
        ExprKind::RecordUpdate { base, fields } => {
            f(base);
            for field in fields {
                f(&field.value);
            }
        }
        ExprKind::List(items) => {
            for item in items {
                f(item);
            }
        }
        ExprKind::ListCons { items, tail } => {
            for item in items {
                f(item);
            }
            f(tail);
        }
        ExprKind::Tuple(items) => {
            for item in items {
                f(item);
            }
        }
        ExprKind::InterpolatedString(parts) => {
            for part in parts {
                if let crate::ir::StringPart::Expr(expr) = part {
                    f(expr);
                }
            }
        }
        ExprKind::Let { value, body, .. } => {
            f(value);
            f(body);
        }
        ExprKind::Assign { value, rest, .. } => {
            f(value);
            f(rest);
        }
        ExprKind::FieldAccess { object, .. } => f(object),
        ExprKind::Lambda { body, .. } => f(body),
        ExprKind::Contract { clauses, body, .. } => {
            for clause in clauses {
                f(&clause.expr);
            }
            f(body);
        }
        ExprKind::Call { callee, args } => {
            f(callee);
            for arg in args {
                f(arg);
            }
        }
        ExprKind::Binary { lhs, rhs, .. } | ExprKind::Logical { lhs, rhs, .. } => {
            f(lhs);
            f(rhs);
        }
        ExprKind::Neg(inner) | ExprKind::Not(inner) => f(inner),
        ExprKind::Match { scrutinee, arms } => {
            f(scrutinee);
            for arm in arms {
                f(&arm.body);
            }
        }
        ExprKind::If {
            cond,
            then_branch,
            else_branch,
        } => {
            f(cond);
            f(then_branch);
            f(else_branch);
        }
    }
}
