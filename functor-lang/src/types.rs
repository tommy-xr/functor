//! Typechecking over the core IR — B4's gradual checker upgraded to real
//! **Hindley–Milner inference** (Track B7 of `docs/functor-lang.md`).
//!
//! Unannotated code gets genuine types: fresh inference variables, solved
//! by unification, with **let-polymorphism** — each top-level def
//! generalizes as its dependency group finishes (strongly-connected
//! components of the call graph, so mutual recursion is monomorphic inside
//! its group and forward references still work), and every use
//! instantiates fresh (`id` at Float and String in one module is fine).
//! Builtins carry generic schemes (`List.map : (('a) => 'b, List<'a>) =>
//! List<'b>`), so element types flow through pipelines. Lowercase names in
//! annotations are scoped type variables (`(xs: List<a>, f: (a) => b)`).
//!
//! **Gradualness survives at the seams**: [`Type::Unknown`] remains for
//! host values and for the annotation `unknown`, absorbs anything in
//! unification, and never binds a variable — dynamic where the world is
//! dynamic, inferred everywhere else. It is no longer where UNRECOGNIZED
//! type names land: an unknown name is a check error (see
//! `Checker::unknown_type_message`), because resolving `Float` to `Unknown`
//! silently disabled checking wherever someone capitalized a primitive.
//! Record literals resolve NOMINALLY, F#-style: the unique declared type
//! with exactly that field set (no match → anonymous data, still gradual;
//! several → ambiguity error asking for an annotation).
//!
//! ## The type language
//!
//! - Primitives `float`, `string`, `bool` (numbers are all `float`).
//!   Lowercase — a capitalized `Float` is a diagnosed error, not a type.
//! - `unknown` — the explicit dynamic seam, compatible with everything.
//! - Declared record types (`type Position = { x: float, y: float }`) —
//!   nominal, by name.
//! - Declared variant types (`type Shape = | Circle(radius: float) | Point`)
//!   — nominal, by name, like records.
//! - `List<T>` and `Map<K, V>`.
//! - Function types, from lambda annotations
//!   (`(a: float, b: float): float => …`); an unannotated return type is the
//!   body's type when that is known (inferred in a single quiet enrichment
//!   pass — a *chain* of unannotated-return functions may stay Unknown).
//!
//! Note that nominality exists **only in annotations**: the runtime's record
//! equality and field access are structural (`value_eq` has no type tags), so
//! nominal diagnostics catch annotation-level intent, not runtime crashes.
//!
//! ## What is checked
//!
//! Arithmetic/comparison/unary-minus operand types; `==` across known types
//! that *cannot* be equal at runtime (different primitive/list/function
//! kinds, or record types whose declared field shapes differ — equality is
//! structural, so same-shaped nominal types may legitimately compare) and on
//! two functions (always a runtime error); record literals against a declared
//! record type where one is expected (a return annotation, an argument of a
//! call with a known signature) and against any *non*-record expectation (a
//! record literal is never a Float); field access on a known record type;
//! call arity and argument types where the callee's function type is known —
//! including the builtins, whose generic schemes live in
//! [`builtin_signature`] and instantiate fresh at every use (element types
//! flow through `List.map`); return annotations against the body's type;
//! and type-argument arity (`Position<Float>` is an error, an *unknown* type
//! name is not). Constructors carry function types from their declarations
//! (`Circle : (Float) => Shape`; nullary constructors are the variant type
//! itself), so construction checks like any call. `match` checks pattern
//! compatibility against a known scrutinee type (a foreign constructor, a
//! literal of the wrong type), binds pattern variables to the declared field
//! types (a bare-variable arm binds the scrutinee's type), requires
//! **exhaustiveness** when the scrutinee's type is known — every constructor
//! of a variant type, both `true` and `false` for Bool, and always a
//! catch-all for Float/String literal matches, unless a catch-all arm
//! exists — and joins the arm result types (compatible where known; the
//! match's type is Unknown unless all arms agree exactly).
//!
//! Top-level `let`s get placeholder signatures (annotations, with fresh
//! variables for whatever is unannotated) before bodies are checked, so
//! forward references see full signatures (matching the interpreter's late
//! binding); bodies then infer in dependency (SCC) order and generalize.
//!
//! [`check`] walks the whole module and returns **every** diagnostic, sorted
//! by source position — it never stops at the first error.

use crate::ast::{BinOp, TypeBody, TypeName};
use crate::eval::{builtin, builtin_members, callee_label, Builtin, BUILTIN_NAMESPACES};
use crate::ir::{
    BindingId, Expr, ExprId, ExprKind, Field, MatchArm, Module, Pattern, PatternKind, StringPart,
};
use crate::span::Span;
use crate::{CheckError, Code};
use std::collections::{HashMap, HashSet};
use std::fmt;

#[derive(Clone, PartialEq)]
pub enum Type {
    /// Not known statically; compatible with everything (see module docs).
    /// After B7 this is the GRADUAL seam only (host values, and the
    /// explicitly-written `unknown` annotation) — unannotated code gets real
    /// [`Type::Var`]s, and an unrecognized type NAME is now an error rather
    /// than a silent arrival here.
    Unknown,
    /// An inference variable (B7). Solved through the checker's
    /// substitution; a variable still free after a def's inference is
    /// GENERALIZED there (let-polymorphism) and instantiated fresh at every
    /// use. Displays as `'a`, `'b`, … (normalized per top-level def).
    Var(u32),
    Float,
    String,
    Bool,
    List(Box<Type>),
    /// An immutable keyed collection. Runtime keys are bounded to bool,
    /// finite float, and string; inference keeps a map's key type
    /// homogeneous in ordinary (non-`unknown`) code.
    Map(Box<Type>, Box<Type>),
    /// A product type: `Float * Float` in annotations. Structural, like the
    /// runtime.
    Tuple(Vec<Type>),
    /// A declared record type, nominal by name, with its type arguments
    /// (`Pair<Float, String>`; empty for non-generic declarations).
    Record(String, Vec<Type>),
    /// A declared variant type, nominal by name, with its type arguments
    /// (`Box<Float>`).
    Variant(String, Vec<Type>),
    Fn(Vec<Type>, Box<Type>),
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // Spelled as it is WRITTEN: `unknown` is a real annotation now,
            // so a type copied out of hover into the source still checks.
            Type::Unknown => write!(f, "unknown"),
            // Raw display; hover/errors normalize vars to 'a, 'b first
            // (see `Checker::zonk_normalized`).
            Type::Var(v) => write!(f, "'{}", var_name(*v)),
            Type::Float => write!(f, "float"),
            Type::String => write!(f, "string"),
            Type::Bool => write!(f, "bool"),
            Type::List(elem) => write!(f, "List<{elem}>"),
            Type::Map(key, value) => write!(f, "Map<{key}, {value}>"),
            Type::Tuple(elems) => {
                write!(f, "(")?;
                for (i, elem) in elems.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{elem}")?;
                }
                write!(f, ")")
            }
            Type::Record(name, args) | Type::Variant(name, args) => {
                write!(f, "{name}")?;
                if args.is_empty() {
                    return Ok(());
                }
                write!(f, "<")?;
                for (i, arg) in args.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{arg}")?;
                }
                write!(f, ">")
            }
            Type::Fn(params, ret) => {
                write!(f, "(")?;
                for (i, param) in params.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{param}")?;
                }
                write!(f, ") => {ret}")
            }
        }
    }
}

/// Spell an inference variable: 0 → a, 1 → b, …, 26 → a1, ….
fn var_name(v: u32) -> String {
    let letter = (b'a' + (v % 26) as u8) as char;
    if v < 26 {
        letter.to_string()
    } else {
        format!("{letter}{}", v / 26)
    }
}

/// A polymorphic type: universally quantified variables plus a body. What
/// a top-level def (or generalized `let`-bound lambda) contributes to the
/// environment; instantiated with fresh variables at every use site.
#[derive(Clone)]
pub struct Scheme {
    pub vars: Vec<u32>,
    pub ty: Type,
}

/// Gradual compatibility: true unless the two types are known to disagree.
/// Unknown (at any depth) is compatible with everything. (Incompatibility is
/// an annotation-level claim, not a runtime guarantee — nominality only
/// exists in annotations; see the module doc.)
pub fn compatible(a: &Type, b: &Type) -> bool {
    match (a, b) {
        (Type::Unknown, _) | (_, Type::Unknown) => true,
        // An unsolved variable is compatible with anything at this level of
        // scrutiny (the unifier is where variables get COMMITTED).
        (Type::Var(_), _) | (_, Type::Var(_)) => true,
        (Type::Float, Type::Float) | (Type::String, Type::String) | (Type::Bool, Type::Bool) => {
            true
        }
        (Type::List(x), Type::List(y)) => compatible(x, y),
        (Type::Map(xk, xv), Type::Map(yk, yv)) => compatible(xk, yk) && compatible(xv, yv),
        (Type::Tuple(xs), Type::Tuple(ys)) => {
            xs.len() == ys.len() && xs.iter().zip(ys).all(|(x, y)| compatible(x, y))
        }
        (Type::Record(x, xa), Type::Record(y, ya))
        | (Type::Variant(x, xa), Type::Variant(y, ya)) => {
            x == y && xa.len() == ya.len() && xa.iter().zip(ya).all(|(a, b)| compatible(a, b))
        }
        (Type::Fn(p1, r1), Type::Fn(p2, r2)) => {
            p1.len() == p2.len()
                && p1.iter().zip(p2).all(|(x, y)| compatible(x, y))
                && compatible(r1, r2)
        }
        _ => false,
    }
}

/// The nominal name a BRAND could be declared on — a declared record or
/// variant type (an opaque `type t` is a variant with no constructors, which
/// is exactly what `Angle.t` is). Everything else can carry no unit operator.
fn brand_name(ty: &Type) -> Option<String> {
    match ty {
        Type::Record(name, _) | Type::Variant(name, _) => Some(name.clone()),
        _ => None,
    }
}

/// The type an operator's SECOND operand takes on a given brand: a plain
/// float for the scalar `*` and `/`, and the brand itself for everything else
/// (`+`/`-` stay inside the brand, and a comparison compares like with like).
fn operand_type(op: BinOp, brand: &Type) -> Type {
    match op {
        BinOp::Mul | BinOp::Div => Type::Float,
        _ => brand.clone(),
    }
}

/// What an operator on a brand ANSWERS: `bool` for the comparisons, the brand
/// itself for arithmetic.
fn result_type(op: BinOp, brand: &Type) -> Type {
    if op.is_comparison() {
        Type::Bool
    } else {
        brand.clone()
    }
}

/// Does this type (or, for products, any element) denote a function?
/// Runtime `==` errors on functions at any depth it actually compares, so a
/// known function anywhere in a compared tuple is a certain runtime error.
fn contains_fn(ty: &Type) -> bool {
    match ty {
        Type::Fn(..) => true,
        Type::Map(key, value) => contains_fn(key) || contains_fn(value),
        Type::Tuple(elems) => elems.iter().any(contains_fn),
        // A generic nominal can carry a function in its ARGUMENTS
        // (`Box<(Float) => Float>`) even when the declaration's own fields
        // are just parameters — recurse. [Codex H — generics review]
        Type::Record(_, args) | Type::Variant(_, args) => args.iter().any(contains_fn),
        _ => false,
    }
}

/// Every variable binding a pattern introduces (shallow — the pattern
/// language has no nesting beyond ctor/tuple args).
fn pattern_var_bindings(pattern: &Pattern, f: &mut impl FnMut(u32)) {
    match &pattern.kind {
        PatternKind::Var { binding, .. } => f(binding.0),
        PatternKind::Ctor { args, .. } | PatternKind::Tuple(args) => {
            for arg in args {
                pattern_var_bindings(arg, f);
            }
        }
        PatternKind::List { items, tail } => {
            for arg in items {
                pattern_var_bindings(arg, f);
            }
            if let Some(tail) = tail {
                pattern_var_bindings(tail, f);
            }
        }
        PatternKind::Wildcard
        | PatternKind::Number(_)
        | PatternKind::Bool(_)
        | PatternKind::String(_) => {}
    }
}

/// Is `pattern` (a tuple/ctor sub-pattern) irrefutable — matching any value of
/// the right type? Only names and `_` count here. Used by
/// exhaustiveness: a tuple/ctor arm only counts as a catch-all / as covering
/// its constructor when every sub-pattern is irrefutable.
fn sub_pattern_irrefutable(pattern: &Pattern) -> bool {
    matches!(
        pattern.kind,
        PatternKind::Wildcard | PatternKind::Var { .. }
    )
}

/// Substitute declaration parameter placeholders (`Var(i)`, i < args.len())
/// with concrete type arguments — how generic record/variant field types
/// meet their use sites. Non-generic declarations contain no placeholders,
/// so this is the identity for them.
fn subst_params(ty: &Type, args: &[Type]) -> Type {
    if args.is_empty() {
        return ty.clone();
    }
    match ty {
        Type::Var(v) => args
            .get(*v as usize)
            .cloned()
            .unwrap_or_else(|| Type::Var(*v)),
        Type::List(e) => Type::List(Box::new(subst_params(e, args))),
        Type::Map(key, value) => Type::Map(
            Box::new(subst_params(key, args)),
            Box::new(subst_params(value, args)),
        ),
        Type::Tuple(es) => Type::Tuple(es.iter().map(|e| subst_params(e, args)).collect()),
        Type::Fn(ps, r) => Type::Fn(
            ps.iter().map(|p| subst_params(p, args)).collect(),
            Box::new(subst_params(r, args)),
        ),
        Type::Record(n, a) => {
            Type::Record(n.clone(), a.iter().map(|t| subst_params(t, args)).collect())
        }
        Type::Variant(n, a) => {
            Type::Variant(n.clone(), a.iter().map(|t| subst_params(t, args)).collect())
        }
        other => other.clone(),
    }
}

/// Rewrite variables to their position in `order` (display normalization).
fn renumber_with(ty: &Type, order: &[u32]) -> Type {
    match ty {
        Type::Var(v) => {
            let idx = order.iter().position(|o| o == v).expect("collected") as u32;
            Type::Var(idx)
        }
        Type::List(e) => Type::List(Box::new(renumber_with(e, order))),
        Type::Map(key, value) => Type::Map(
            Box::new(renumber_with(key, order)),
            Box::new(renumber_with(value, order)),
        ),
        Type::Tuple(es) => Type::Tuple(es.iter().map(|e| renumber_with(e, order)).collect()),
        Type::Fn(ps, r) => Type::Fn(
            ps.iter().map(|p| renumber_with(p, order)).collect(),
            Box::new(renumber_with(r, order)),
        ),
        Type::Record(n, args) => Type::Record(
            n.clone(),
            args.iter().map(|a| renumber_with(a, order)).collect(),
        ),
        Type::Variant(n, args) => Type::Variant(
            n.clone(),
            args.iter().map(|a| renumber_with(a, order)).collect(),
        ),
        other => other.clone(),
    }
}

/// Free inference variables of `ty`, appended to `out` (deduplicated).
fn free_vars_of(ty: &Type, out: &mut Vec<u32>) {
    match ty {
        Type::Var(v) => {
            if !out.contains(v) {
                out.push(*v);
            }
        }
        Type::List(elem) => free_vars_of(elem, out),
        Type::Map(key, value) => {
            free_vars_of(key, out);
            free_vars_of(value, out);
        }
        Type::Tuple(elems) => {
            for elem in elems {
                free_vars_of(elem, out);
            }
        }
        Type::Fn(params, ret) => {
            for param in params {
                free_vars_of(param, out);
            }
            free_vars_of(ret, out);
        }
        Type::Record(_, args) | Type::Variant(_, args) => {
            for arg in args {
                free_vars_of(arg, out);
            }
        }
        Type::Unknown | Type::Float | Type::String | Type::Bool => {}
    }
}

/// The diagnostic for an external path in a BUILTIN namespace that the
/// registry has no member for (`List.nth`) — `None` for any other unresolved
/// external, which stays the gradual host seam. The message mirrors the
/// interpreter's wording (`eval::unknown_external_error`) so the same typo
/// reads identically at check and at run time, and adds either the nearest
/// member name or the namespace's full member list.
///
/// In practice this closes FOUR namespaces, not five: `Random` is a bundled
/// interface module (`project.rs`), so lowering rejects `Random.nope` with
/// "module `Random` has no `nope`" before checking ever runs. The `Random`
/// arm is kept anyway — it costs nothing and would matter the day that
/// module stops being bundled.
fn unknown_builtin_member(path: &[String]) -> Option<String> {
    let (head, rest) = path.split_first()?;
    if rest.is_empty() || !BUILTIN_NAMESPACES.contains(&head.as_str()) {
        return None;
    }
    let member = rest.join(".");
    let members = builtin_members(head);
    let hint = match nearest_member(&member, &members) {
        Some(near) => format!("did you mean `{head}.{near}`?"),
        None => format!("`{head}` has: {}", members.join(", ")),
    };
    Some(format!("`{head}` has no builtin `{member}` — {hint}"))
}

/// The closest member name to `member`: an UNAMBIGUOUS prefix relation
/// (`Math.clamp` → `Math.clamp01`) or a typo-scale edit distance (≤ 2, and
/// never more than a third of the name), so an honestly-missing function like
/// `nth` suggests nothing instead of something misleading.
///
/// Both restrictions are load-bearing. Only `name.starts_with(member)` — "you
/// typed a prefix of the real name" — counts: the converse direction would
/// answer `List.mapIndexed` with "did you mean `List.map`?", pointing at a
/// function with different semantics. And a prefix shared by SEVERAL members
/// (`List.f` → filter/flatten/fold) names none of them, since picking the
/// shortest would be arbitrary; those fall through to the full member list.
fn nearest_member(member: &str, members: &[&'static str]) -> Option<&'static str> {
    let mut prefixed = members.iter().filter(|name| name.starts_with(member));
    if let (Some(name), None) = (prefixed.next(), prefixed.next()) {
        return Some(name);
    }
    let budget = 2.min(member.chars().count() / 3);
    members
        .iter()
        .map(|name| (edit_distance(member, name), *name))
        .filter(|(distance, _)| *distance <= budget)
        .min_by_key(|(distance, name)| (*distance, *name))
        .map(|(_, name)| name)
}

/// The primitive a capitalized/aliased spelling was reaching for. Functor
/// Lang's primitives are lowercase, but nearly every other language
/// capitalizes them, so `Float`/`String`/`Bool` are the mistake people
/// actually make — and `Int`/`Number`/`Double` name a type Functor Lang
/// doesn't have (all numbers are `float`).
///
/// Deliberately NOT here: `Any`/`Object`/`Dynamic`. Answering those with
/// "did you mean `unknown`?" would recommend the check-disabling seam as a
/// typo fix — reinstating, by suggestion, the exact trap this diagnostic
/// exists to close. They fall through to the neutral message, which mentions
/// `unknown` as a deliberate choice without endorsing it.
fn miscased_primitive(name: &str) -> Option<&'static str> {
    match name.to_lowercase().as_str() {
        "float" | "int" | "integer" | "number" | "double" | "num" => Some("float"),
        "string" | "str" | "text" => Some("string"),
        "bool" | "boolean" => Some("bool"),
        _ => None,
    }
}

/// Levenshtein distance, for [`nearest_member`]'s typo suggestions.
fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut row = prev.clone();
    for (i, ca) in a.chars().enumerate() {
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != *cb);
            row[j + 1] = (prev[j] + cost).min(prev[j + 1] + 1).min(row[j] + 1);
        }
        std::mem::swap(&mut prev, &mut row);
    }
    prev[b.len()]
}

/// The signature of a builtin (kept in sync with [`crate::eval`]'s registry
/// by matching on [`Builtin`]). Generic slots are Unknown rather than
/// instantiated type variables — e.g. `List.map : ((T) => U, List<T>) =>
/// List<U>` is `((Unknown) => Unknown, List<Unknown>) => List<Unknown>` — so
/// element types don't flow through, but arity and the known parts (like
/// `List.filter`'s Bool-returning predicate) still check.
pub fn builtin_signature(b: Builtin) -> Type {
    use Type::*;
    fn func(params: Vec<Type>, ret: Type) -> Type {
        Fn(params, Box::new(ret))
    }
    fn seed() -> Type {
        Variant("Random.Seed".to_string(), Vec::new())
    }
    /// `Option.t<value>` — the bundled `Option` module's type, named exactly
    /// as its declaration in `stdlib/option.fun` lowers, so a builtin's
    /// result unifies with a hand-written `Option.Some(x)`.
    fn option(value: Type) -> Type {
        Variant("Option.t".to_string(), vec![value])
    }
    match b {
        // Generic slots are Var(0)/Var(1); every use site instantiates
        // them fresh (B7), so element types genuinely flow through.
        // Subject-LAST. List.map : (('a) => 'b, List<'a>) => List<'b>
        Builtin::ListMap => func(
            vec![func(vec![Var(0)], Var(1)), List(Box::new(Var(0)))],
            List(Box::new(Var(1))),
        ),
        // Subject-LAST. List.filter : (('a) => Bool, List<'a>) => List<'a>
        Builtin::ListFilter => func(
            vec![func(vec![Var(0)], Bool), List(Box::new(Var(0)))],
            List(Box::new(Var(0))),
        ),
        // Subject-LAST. List.fold : (('b, 'a) => 'b, 'b, List<'a>) => 'b
        Builtin::ListFold => func(
            vec![
                func(vec![Var(1), Var(0)], Var(1)),
                Var(1),
                List(Box::new(Var(0))),
            ],
            Var(1),
        ),
        // Subject-LAST. List.tryMapAccum :
        //   (('s, 'a) => Result.t<('s, 'b), 'e>, 's, List<'a>) => Result.t<('s, List<'b>), 'e>
        Builtin::ListTryMapAccum => {
            let result = |ok: Type| Variant("Result.t".to_string(), vec![ok, Var(3)]);
            func(
                vec![
                    func(vec![Var(0), Var(1)], result(Tuple(vec![Var(0), Var(2)]))),
                    Var(0),
                    List(Box::new(Var(1))),
                ],
                result(Tuple(vec![Var(0), List(Box::new(Var(2)))])),
            )
        }
        // Subject-LAST. Loop.until : (('a) => Bool, ('a) => 'a, 'a) => 'a
        Builtin::LoopUntil => func(
            vec![func(vec![Var(0)], Bool), func(vec![Var(0)], Var(0)), Var(0)],
            Var(0),
        ),
        // List.range : (Float) => List<Float>
        Builtin::ListRange => func(vec![Float], List(Box::new(Float))),
        // Subject-LAST. List.grid : ((Float, Float) => 'a, Float, Float) => List<List<'a>>
        Builtin::ListGrid => func(
            vec![func(vec![Float, Float], Var(0)), Float, Float],
            List(Box::new(List(Box::new(Var(0))))),
        ),
        // List.maximum : (List<Float>) => Option.t<Float> — partial like
        // `nth`/`head`/`last`/`find`: an empty list is `Option.None`.
        Builtin::ListMaximum => func(vec![List(Box::new(Float))], option(Float)),
        // List.minimum : (List<Float>) => Option.t<Float> — the Option-shaped
        // counterpart to `List.maximum`.
        Builtin::ListMinimum => func(vec![List(Box::new(Float))], option(Float)),
        // List.length : (List<'a>) => Float
        Builtin::ListLength => func(vec![List(Box::new(Var(0)))], Float),
        // Subject-LAST. List.append : (List<'a>, List<'a>) => List<'a> — (other, list)
        Builtin::ListAppend => func(
            vec![List(Box::new(Var(0))), List(Box::new(Var(0)))],
            List(Box::new(Var(0))),
        ),
        // List.flatten : (List<List<'a>>) => List<'a>
        Builtin::ListFlatten => func(
            vec![List(Box::new(List(Box::new(Var(0)))))],
            List(Box::new(Var(0))),
        ),
        // Subject-LAST. List.any / List.all : (('a) => Bool, List<'a>) => Bool
        Builtin::ListAny | Builtin::ListAll => func(
            vec![func(vec![Var(0)], Bool), List(Box::new(Var(0)))],
            Bool,
        ),
        // List.reverse : (List<'a>) => List<'a>
        Builtin::ListReverse => func(vec![List(Box::new(Var(0)))], List(Box::new(Var(0)))),
        // List.isEmpty : (List<'a>) => Bool
        Builtin::ListIsEmpty => func(vec![List(Box::new(Var(0)))], Bool),
        // The PARTIAL accessors answer with the bundled `Option` module's
        // type (`crate::project`'s `stdlib/option.fun`), so the checker
        // forces the absent case to be handled instead of letting a sentinel
        // number flow onward. `option(t)` is `Option.t<t>`.
        // Subject-LAST. List.nth : (Float, List<'a>) => Option.t<'a>
        Builtin::ListNth => func(
            vec![Float, List(Box::new(Var(0)))],
            option(Var(0)),
        ),
        // List.head / List.last : (List<'a>) => Option.t<'a>
        Builtin::ListHead | Builtin::ListLast => {
            func(vec![List(Box::new(Var(0)))], option(Var(0)))
        }
        // Subject-LAST. List.find : (('a) => Bool, List<'a>) => Option.t<'a>
        Builtin::ListFind => func(
            vec![func(vec![Var(0)], Bool), List(Box::new(Var(0)))],
            option(Var(0)),
        ),
        // Subject-LAST. List.indexedMap : ((Float, 'a) => 'b, List<'a>) => List<'b>
        Builtin::ListIndexedMap => func(
            vec![func(vec![Float, Var(0)], Var(1)), List(Box::new(Var(0)))],
            List(Box::new(Var(1))),
        ),
        // Subject-LAST. List.sortBy : (('a) => Float, List<'a>) => List<'a>
        Builtin::ListSortBy => func(
            vec![func(vec![Var(0)], Float), List(Box::new(Var(0)))],
            List(Box::new(Var(0))),
        ),
        // Subject-LAST. List.minBy : (('a) => Float, List<'a>) => Option.t<'a>
        Builtin::ListMinBy => func(
            vec![func(vec![Var(0)], Float), List(Box::new(Var(0)))],
            option(Var(0)),
        ),
        // Subject-LAST. List.partition :
        //   (('a) => Bool, List<'a>) => (List<'a>, List<'a>) — (accepted, rejected)
        Builtin::ListPartition => func(
            vec![func(vec![Var(0)], Bool), List(Box::new(Var(0)))],
            Tuple(vec![List(Box::new(Var(0))), List(Box::new(Var(0)))]),
        ),
        // Subject-LAST. List.cons : ('a, List<'a>) => List<'a>
        Builtin::ListCons => func(
            vec![Var(0), List(Box::new(Var(0)))],
            List(Box::new(Var(0))),
        ),
        // Subject-LAST. List.set : (Float, 'a, List<'a>) => List<'a> — (index, value, list)
        Builtin::ListSet => func(
            vec![Float, Var(0), List(Box::new(Var(0)))],
            List(Box::new(Var(0))),
        ),
        // Subject-LAST. List.zip : (List<'b>, List<'a>) => List<('a, 'b)> —
        // (other, list); the PIPED list is the first slot of each pair.
        Builtin::ListZip => func(
            vec![List(Box::new(Var(1))), List(Box::new(Var(0)))],
            List(Box::new(Tuple(vec![Var(0), Var(1)]))),
        ),
        // Subject-LAST. List.take / List.drop : (Float, List<'a>) => List<'a>
        Builtin::ListTake | Builtin::ListDrop => func(
            vec![Float, List(Box::new(Var(0)))],
            List(Box::new(Var(0))),
        ),
        // List.sum : (List<Float>) => Float
        Builtin::ListSum => func(vec![List(Box::new(Float))], Float),
        // Subject-LAST. List.concatMap : (('a) => List<'b>, List<'a>) => List<'b>
        Builtin::ListConcatMap => func(
            vec![
                func(vec![Var(0)], List(Box::new(Var(1)))),
                List(Box::new(Var(0))),
            ],
            List(Box::new(Var(1))),
        ),
        // Map keys infer normally but are dynamically bounded to bool,
        // finite float, and string (the HM type language has no type-class
        // constraint syntax). Every operation preserves one K/V pair.
        // Map.empty : () => Map<'key, 'value>
        Builtin::MapEmpty => func(vec![], Map(Box::new(Var(0)), Box::new(Var(1)))),
        // Subject-LAST. Map.get : ('key, Map<'key, 'value>) => Option.t<'value>
        Builtin::MapGet => func(
            vec![Var(0), Map(Box::new(Var(0)), Box::new(Var(1)))],
            option(Var(1)),
        ),
        // Subject-LAST. Map.insert : ('key, 'value, Map<'key, 'value>) => Map<'key, 'value>
        Builtin::MapInsert => func(
            vec![Var(0), Var(1), Map(Box::new(Var(0)), Box::new(Var(1)))],
            Map(Box::new(Var(0)), Box::new(Var(1))),
        ),
        // Subject-LAST. Map.remove : ('key, Map<'key, 'value>) => Map<'key, 'value>
        Builtin::MapRemove => func(
            vec![Var(0), Map(Box::new(Var(0)), Box::new(Var(1)))],
            Map(Box::new(Var(0)), Box::new(Var(1))),
        ),
        // Subject-LAST. Map.member : ('key, Map<'key, 'value>) => bool
        Builtin::MapMember => func(vec![Var(0), Map(Box::new(Var(0)), Box::new(Var(1)))], Bool),
        // Map.values : (Map<'key, 'value>) => List<'value>
        Builtin::MapValues => func(
            vec![Map(Box::new(Var(0)), Box::new(Var(1)))],
            List(Box::new(Var(1))),
        ),
        // Map.toList : (Map<'key, 'value>) => List<('key, 'value)>
        Builtin::MapToList => func(
            vec![Map(Box::new(Var(0)), Box::new(Var(1)))],
            List(Box::new(Tuple(vec![Var(0), Var(1)]))),
        ),
        // Map.fromList : (List<('key, 'value)>) => Map<'key, 'value>
        Builtin::MapFromList => func(
            vec![List(Box::new(Tuple(vec![Var(0), Var(1)])))],
            Map(Box::new(Var(0)), Box::new(Var(1))),
        ),
        // Subject-LAST. Map.update :
        //   ('key, (Option.t<'value>) => Option.t<'value>, Map<'key, 'value>) => Map<'key, 'value>
        Builtin::MapUpdate => func(
            vec![
                Var(0),
                func(vec![option(Var(1))], option(Var(1))),
                Map(Box::new(Var(0)), Box::new(Var(1))),
            ],
            Map(Box::new(Var(0)), Box::new(Var(1))),
        ),
        // Map.keys : (Map<'key, 'value>) => List<'key>
        Builtin::MapKeys => func(
            vec![Map(Box::new(Var(0)), Box::new(Var(1)))],
            List(Box::new(Var(0))),
        ),
        // Map.size : (Map<'key, 'value>) => float
        Builtin::MapSize => func(vec![Map(Box::new(Var(0)), Box::new(Var(1)))], Float),
        // Subject-LAST. Map.fold :
        //   (('acc, 'key, 'value) => 'acc, 'acc, Map<'key, 'value>) => 'acc
        Builtin::MapFold => func(
            vec![
                func(vec![Var(2), Var(0), Var(1)], Var(2)),
                Var(2),
                Map(Box::new(Var(0)), Box::new(Var(1))),
            ],
            Var(2),
        ),
        // Subject-LAST. Map.map :
        //   (('key, 'value) => 'out, Map<'key, 'value>) => Map<'key, 'out>
        Builtin::MapMap => func(
            vec![
                func(vec![Var(0), Var(1)], Var(2)),
                Map(Box::new(Var(0)), Box::new(Var(1))),
            ],
            Map(Box::new(Var(0)), Box::new(Var(2))),
        ),
        // Subject-LAST. Map.groupBy :
        //   (('item) => 'key, List<'item>) => Map<'key, List<'item>>
        Builtin::MapGroupBy => func(
            vec![func(vec![Var(0)], Var(1)), List(Box::new(Var(0)))],
            Map(Box::new(Var(1)), Box::new(List(Box::new(Var(0))))),
        ),
        // Subject-LAST. Map.getOr : ('key, 'value, Map<'key, 'value>) => 'value
        Builtin::MapGetOr => func(
            vec![Var(0), Var(1), Map(Box::new(Var(0)), Box::new(Var(1)))],
            Var(1),
        ),
        // Text.concat : (String, String) => String
        Builtin::TextConcat => func(vec![String, String], String),
        // Text.fromFloat, Text.compact : (Float) => String
        Builtin::TextFromFloat | Builtin::TextCompact => func(vec![Float], String),
        // Text.fixed : (Float, Float) => String — n at a fixed decimal count
        Builtin::TextFixed => func(vec![Float, Float], String),
        // Text.toBullets : (List<String>) => String
        Builtin::TextToBullets => func(vec![List(Box::new(String))], String),
        // Subject-LAST. Text.split : (String, String) => List<String> — (sep, s)
        Builtin::TextSplit => func(vec![String, String], List(Box::new(String))),
        // Subject-LAST. Text.join : (String, List<String>) => String — (sep, list)
        Builtin::TextJoin => func(vec![String, List(Box::new(String))], String),
        // Text.parseFloat : (String) => Float
        Builtin::TextParseFloat => func(vec![String], Float),
        // Text.length : (String) => Float — in Unicode scalar values
        Builtin::TextLength => func(vec![String], Float),
        // Text.chars : (String) => List<String> — one-character strings
        Builtin::TextChars => func(vec![String], List(Box::new(String))),
        // Text.toUpper / toLower / trim : (String) => String
        Builtin::TextToUpper | Builtin::TextToLower | Builtin::TextTrim => {
            func(vec![String], String)
        }
        // Subject-LAST. Text.contains : (String, String) => Bool — (needle, s)
        Builtin::TextContains => func(vec![String, String], Bool),
        // Subject-LAST. Text.replace : (String, String, String) => String — (from, to, s)
        Builtin::TextReplace => func(vec![String, String, String], String),
        // Subject-LAST. Text.repeat : (Float, String) => String — (count, s)
        Builtin::TextRepeat => func(vec![Float, String], String),
        // Subject-LAST. Text.padLeft : (Float, String, String) => String — (width, fill, s)
        Builtin::TextPadLeft => func(vec![Float, String, String], String),
        // Math.clamp01 / sin / cos / sqrt / abs / floor / tan / asin / acos /
        // atan / round / ceil / log / log10 / exp / sign : (Float) => Float
        Builtin::MathClamp01
        | Builtin::MathSin
        | Builtin::MathCos
        | Builtin::MathSqrt
        | Builtin::MathAbs
        | Builtin::MathFloor
        | Builtin::MathTan
        | Builtin::MathAsin
        | Builtin::MathAcos
        | Builtin::MathAtan
        | Builtin::MathRound
        | Builtin::MathCeil
        | Builtin::MathLog
        | Builtin::MathLog10
        | Builtin::MathExp
        | Builtin::MathSign => func(vec![Float], Float),
        // Math.atan2 / hypot / mod / min / max / pow : (Float, Float) => Float
        Builtin::MathAtan2
        | Builtin::MathHypot
        | Builtin::MathMod
        | Builtin::MathMin
        | Builtin::MathMax
        | Builtin::MathPow => func(vec![Float, Float], Float),
        // Subject-LAST. Math.clamp : (Float, Float, Float) => Float — (low, high, n)
        // Math.lerp : (Float, Float, Float) => Float — (target, t, from),
        // `Vec3.lerp`'s shape, unclamped
        // Math.smoothstep : (Float, Float, Float) => Float — (edge0, edge1, x)
        Builtin::MathClamp | Builtin::MathLerp | Builtin::MathSmoothstep => {
            func(vec![Float, Float, Float], Float)
        }
        // Math.pi : Float — a constant, not a function.
        Builtin::MathPi => Float,
        // Random.* — seeds are BRANDED: `Random.Seed` is the injected
        // `Random` interface module's abstract type (see
        // `crate::project::RANDOM_MODULE_SRC`). These schemes are the
        // fallback behind those injected signatures (a signature wins at the
        // External seam) — keep the two in sync.
        // Random.seed : (Float) => Seed
        Builtin::RandomSeed => func(vec![Float], seed()),
        // Random.step : (Seed) => (Float, Seed) — (value in [0,1), nextSeed)
        Builtin::RandomStep => func(vec![seed()], Tuple(vec![Float, seed()])),
        // Random.range : (Float, Float, Seed) => (Float, Seed) — (value in [lo,hi), nextSeed)
        Builtin::RandomRange => func(vec![Float, Float, seed()], Tuple(vec![Float, seed()])),
        // Subject-LAST. Random.fork : (Float, Seed) => Seed — child stream i
        Builtin::RandomFork => func(vec![Float, seed()], seed()),
        // Subject-LAST. Debug.log : (String, 'a) => 'a — label first, subject
        // last; logs `label: subject` and returns the subject unchanged (Var(0)
        // is generic, so it's transparent in a pipe).
        Builtin::DebugView => func(vec![Var(0)], Var(0)),
        Builtin::DebugLog => func(vec![String, Var(0)], Var(0)),
        // Bits.* — u32 values as floats; shift/test/extract are subject-LAST.
        Builtin::BitsComplement | Builtin::BitsPopcount => func(vec![Float], Float),
        Builtin::BitsAnd
        | Builtin::BitsOr
        | Builtin::BitsXor
        | Builtin::BitsShl
        | Builtin::BitsShr => func(vec![Float, Float], Float),
        Builtin::BitsTestBit => func(vec![Float, Float], Bool),
        Builtin::BitsExtract => func(vec![Float, Float, Float], Float),
    }
}

/// The checker's best-known types — the substrate for editor hover (see
/// [`crate::hover`]): one table per expression node ([`ExprId`]) and one per
/// value binding ([`BindingId`] — lambda params, `let … in`s, and pattern
/// variables, whose types have no expression node of their own).
pub struct ExprTypes {
    exprs: HashMap<u32, Type>,
    bindings: HashMap<u32, Type>,
}

impl ExprTypes {
    pub fn expr(&self, id: ExprId) -> Option<&Type> {
        self.exprs.get(&id.raw())
    }

    pub fn binding(&self, id: BindingId) -> Option<&Type> {
        self.bindings.get(&id.0)
    }
}

/// Which record types are visible UNQUALIFIED per module — a multi-file
/// project (B8, [`crate::project`]) hands this to [`check_with_scopes`] so
/// a bare record literal only resolves nominally against types in scope
/// where it is written (its own module's plus `open`ed ones). Without it,
/// an unreferenced sibling declaring a same-shaped type would make an
/// existing literal ambiguous — an implicit cross-module dependency the
/// project's dependency graph never sees. Annotated positions are
/// unaffected (a qualified annotation reaches any module's type).
#[derive(Default)]
pub struct RecordLiteralScopes {
    /// Def-name prefix (the module: `"Utils"`; `""` for the entry, whose
    /// canonical names are bare) → visible canonical record-type names.
    pub by_module: HashMap<String, std::collections::HashSet<String>>,
}

/// Check a lowered module; returns every diagnostic, sorted by position.
/// Empty means clean. Single-module: every declared record type is in
/// scope for literal resolution (see [`RecordLiteralScopes`]).
pub fn check(module: &Module) -> Vec<CheckError> {
    check_impl(module, None).0
}

/// [`check`] for a merged multi-file module, with per-module record-literal
/// scopes (see [`RecordLiteralScopes`]; `crate::project::Project::check`
/// is the caller-facing seam).
pub fn check_with_scopes(module: &Module, scopes: &RecordLiteralScopes) -> Vec<CheckError> {
    check_impl(module, Some(scopes)).0
}

/// [`check`], also returning the per-expression types recorded during the
/// (final, loud) inference pass.
pub fn check_with_types(module: &Module) -> (Vec<CheckError>, ExprTypes) {
    check_impl(module, None)
}

/// [`check_with_types`] for a merged multi-file module, with per-module
/// record-literal scopes — the typed counterpart of [`check_with_scopes`]
/// (`crate::project::Project::check_with_types` is the caller-facing seam,
/// letting the LSP hover/inlay/codelens over a whole project).
pub fn check_with_scopes_and_types(
    module: &Module,
    scopes: &RecordLiteralScopes,
) -> (Vec<CheckError>, ExprTypes) {
    check_impl(module, Some(scopes))
}

/// `Job.run`'s function must name a top-level function: a worker compiles
/// the project and calls it by name, so it can't capture locals or be
/// built at run time (docs/time-travel.md, "Jobs").
fn check_job_functions(module: &Module, diags: &mut Vec<CheckError>) {
    let defs: HashMap<&str, &Expr> = module.defs.iter().map(|d| (d.name.as_str(), &d.value)).collect();
    // Follow `let g = f` aliases to the def they name; a cycle isn't a function.
    let top_level_function = |name: &str| {
        let mut at = name;
        for _ in 0..defs.len() {
            match defs.get(at).map(|value| &value.kind) {
                Some(ExprKind::Lambda { .. }) => return true,
                Some(ExprKind::Global(next)) => at = next,
                _ => return false,
            }
        }
        false
    };
    let mut work: Vec<&Expr> = module.defs.iter().map(|d| &d.value).collect();
    while let Some(expr) = work.pop() {
        crate::rebind::each_child(expr, &mut |child| work.push(child));
        let ExprKind::Call { callee, args } = &expr.kind else { continue };
        let is_run = matches!(&callee.kind, ExprKind::External(path) if path == &["Job", "run"]);
        let Some(f) = args.get(1).filter(|_| is_run) else { continue };
        let why = match &f.kind {
            ExprKind::Global(name) if top_level_function(name) => continue,
            ExprKind::Global(name) => format!("`{name}` is computed, not a top-level function"),
            ExprKind::Lambda { .. } => "a lambda here may capture locals".to_string(),
            _ => "this isn't a top-level function's name".to_string(),
        };
        diags.push(CheckError {
            code: Code::JobFunction,
            message: format!(
                "`Job.run` needs a top-level function, called by name on a worker: {why} — \
write `let f = (input) => …` at top level and pass `f`"
            ),
            span: f.span,
        });
    }
}

fn check_impl(
    module: &Module,
    scopes: Option<&RecordLiteralScopes>,
) -> (Vec<CheckError>, ExprTypes) {
    let mut checker = Checker {
        scopes,
        current_module: String::new(),
        subst: HashMap::new(),
        next_var: 0,
        schemes: HashMap::new(),
        signatures: HashMap::new(),
        in_type_decl: false,
        annot_vars: HashMap::new(),
        records: HashMap::new(),
        variants: HashMap::new(),
        ctors: HashMap::new(),
        globals: HashMap::new(),
        locals: HashMap::new(),
        diags: Vec::new(),
        expr_types: HashMap::new(),
        partials: HashMap::new(),
        piped_operands: HashMap::new(),
        def_param_names: HashMap::new(),
        match_scrutinees: Vec::new(),
        unit_hints: HashMap::new(),
        host_types: HashSet::new(),
        brand_ops: HashMap::new(),
        pending_ops: Vec::new(),
        pending_negations: Vec::new(),
        negation_floats: Vec::new(),
        pending_eq: Vec::new(),
    };

    // Record type names first (nominal references may be forward), then
    // resolve each declaration's field types (reporting bad type arity).
    for decl in &module.types {
        match &decl.body {
            TypeBody::Record(_) => {
                checker
                    .records
                    .insert(decl.name.clone(), (decl.params.len(), Vec::new()));
            }
            TypeBody::Variants(variants) => {
                checker.variants.insert(
                    decl.name.clone(),
                    (
                        decl.params.len(),
                        variants.iter().map(|v| v.name.clone()).collect(),
                    ),
                );
            }
            // An opaque nominal: a variant with NO constructors, so
            // annotations resolve to `Type::Variant` (reusing unify/display)
            // and its values can only come from host code.
            TypeBody::Abstract => {
                checker
                    .variants
                    .insert(decl.name.clone(), (decl.params.len(), Vec::new()));
            }
            // `type t = host` — abstract, PLUS the one fact the checker
            // cannot infer: its values are host values, which structural
            // equality refuses at run time. Recorded so `==` on one is a
            // check-time error (see `Checker::host_opaque`).
            TypeBody::Host => {
                checker
                    .variants
                    .insert(decl.name.clone(), (decl.params.len(), Vec::new()));
                checker.host_types.insert(decl.name.clone());
            }
        }
    }
    checker.in_type_decl = true;
    for decl in &module.types {
        // Declared params resolve to out-of-band placeholders Var(0..n); an
        // UNDECLARED lowercase name in a declaration is still the teaching
        // error (see resolve_type).
        checker.annot_vars.clear();
        for (i, param) in decl.params.iter().enumerate() {
            checker
                .annot_vars
                .insert(param.clone(), Type::Var(i as u32));
        }
        match &decl.body {
            TypeBody::Record(decl_fields) => {
                let fields = decl_fields
                    .iter()
                    .map(|f| (f.name.clone(), checker.resolve_type(&f.ty, true)))
                    .collect();
                checker
                    .records
                    .insert(decl.name.clone(), (decl.params.len(), fields));
            }
            TypeBody::Variants(variants) => {
                for variant in variants {
                    let fields = variant
                        .fields
                        .iter()
                        .map(|f| checker.resolve_type(&f.ty, true))
                        .collect();
                    checker.ctors.insert(
                        variant.name.clone(),
                        (decl.name.clone(), decl.params.len(), fields),
                    );
                }
            }
            // Nothing to resolve — an abstract type has no fields or ctors.
            TypeBody::Abstract | TypeBody::Host => {}
        }
    }

    checker.in_type_decl = false;
    checker.annot_vars.clear();

    // Interface (`.funi`) value signatures: resolve each declared type now that
    // all types (including the interfaces' own) are registered, and generalize
    // it — an `External` reference then instantiates it fresh (like a builtin).
    for sig in &module.signatures {
        checker.annot_vars.clear();
        let ty = checker.resolve_type(&sig.ty, true);
        if let (Some(check), Type::Fn(_, result)) = (&sig.ensures, &ty) {
            // Checking a generic result against a literal could specialize the signature.
            if matches!(result.as_ref(), Type::Float | Type::Bool | Type::String) {
                checker.locals.insert(check.result.0, *result.clone());
                checker.expect(&check.predicate, &Type::Bool, "`ensures`");
            } else {
                checker.diag(
                    Code::TypeMismatch,
                    check.span,
                    "host `ensures` requires a float, bool or string result".into(),
                );
            }
        }
        let scheme = checker.generalize(&ty);
        checker.signatures.insert(sig.name.clone(), scheme);
    }
    checker.annot_vars.clear();

    // Placeholder signatures: annotation-derived, with FRESH inference
    // variables where nothing is annotated (B7 — this is what makes
    // unannotated code inferable instead of Unknown). Param/return annotation
    // resolution is silent here (the body pass resolves them again and reports
    // once); a whole-binding `def.ty` is the exception — resolved once, so it
    // reports here.
    for def in &module.defs {
        checker.annot_vars.clear();
        // Param names, so a partial application of this def can name the
        // arguments it is still missing — recorded even for annotated defs.
        if let ExprKind::Lambda { params, .. } = &def.value.kind {
            checker.def_param_names.insert(
                def.name.clone(),
                params.iter().map(|p| p.name.clone()).collect(),
            );
        }
        let ty = match &def.ty {
            // A binding annotation IS the signature (`let f: (Float) => Float
            // = …`); the body pass checks the value against it. Resolved with
            // `report:true` — unlike param/return annotations (re-resolved in
            // the body pass), `def.ty` is resolved ONCE here, so its own
            // diagnostics (e.g. an arity error) must be emitted now or lost.
            Some(annot) => checker.resolve_type(annot, true),
            None => match &def.value.kind {
                ExprKind::Lambda { params, ret, .. } => {
                    let params = params
                        .iter()
                        .map(|p| checker.resolve_annotation(p.ty.as_ref(), false))
                        .collect();
                    let ret = checker.resolve_annotation(ret.as_ref(), false);
                    Type::Fn(params, Box::new(ret))
                }
                ExprKind::Number(_) => Type::Float,
                ExprKind::String(_) => Type::String,
                ExprKind::InterpolatedString(_) => Type::String,
                ExprKind::Bool(_) => Type::Bool,
                _ => checker.fresh(),
            },
        };
        checker.globals.insert(def.name.clone(), ty);
    }

    // Declared units, indexed by the branded type they build — available
    // before any def is inferred, so every branded-value mismatch below can
    // teach the suffix form. Derived from what is already known (a `.funi`
    // signature's return type, or a constructor's owning type); the units
    // themselves are TYPE-CHECKED after inference, once their targets have
    // real types.
    //
    // The brand TYPE (not just its name) is kept per suffix, because operator
    // declarations resolve through it: `unit deg (+)` acts on whatever
    // `Angle.degrees` returns.
    let mut unit_brands: HashMap<String, Type> = HashMap::new();
    for unit in &module.units {
        // The declared shape is read here rather than inferred: a branded
        // type is nominal, so a `.funi` signature's return type or a
        // constructor's owning type already says which brand it is.
        let branded = |ty: &Type| match ty {
            Type::Variant(_, args) | Type::Record(_, args) if args.is_empty() => {
                brand_name(ty).map(|name| (name, ty.clone()))
            }
            _ => None,
        };
        let (result, call) = match &unit.target.kind {
            ExprKind::External(path) => {
                let call = path.join(".");
                let result = match checker.signatures.get(&call).map(|s| &s.ty) {
                    Some(Type::Fn(_, ret)) => branded(ret),
                    _ => None,
                };
                (result, call)
            }
            // A constructor's brand is its own (non-generic) variant type.
            ExprKind::Ctor { name, .. } => {
                let result = checker.ctors.get(name).and_then(|(owner, params, _)| {
                    (*params == 0).then(|| (owner.clone(), Type::Variant(owner.clone(), Vec::new())))
                });
                (result, name.clone())
            }
            ExprKind::Global(name) => {
                let result = match checker.globals.get(name) {
                    Some(Type::Fn(_, ret)) => branded(ret),
                    _ => None,
                };
                (result, name.clone())
            }
            _ => (None, String::new()),
        };
        if let Some((name, brand)) = result {
            unit_brands.insert(unit.suffix.clone(), brand);
            checker
                .unit_hints
                .entry(name)
                .or_default()
                .push((unit.suffix.clone(), call));
        }
    }

    // Declared unit OPERATORS, indexed by (brand, operator) — also before any
    // def is inferred, so `90deg + 45deg` resolves while the body containing
    // it is being checked. An operator attaches to the BRAND, so every suffix
    // of one brand shares it, and a second declaration of the same brand +
    // operator (through any suffix) is a duplicate.
    //
    // `op_brands` runs alongside `module.unit_ops` (None where a declaration
    // was rejected here), so the implementation check further down uses
    // exactly the brand resolution recorded now.
    let mut op_brands: Vec<Option<Type>> = Vec::with_capacity(module.unit_ops.len());
    for unit_op in &module.unit_ops {
        op_brands.push(None);
        let Some(brand) = unit_brands.get(&unit_op.suffix).cloned() else {
            // The suffix exists (lowering checked that) but its target's
            // brand is not knowable from a declaration — an unannotated
            // function target, or a generic type.
            checker.diag(
                Code::InvalidUnit,
                unit_op.span,
                format!(
                    "`unit {} ({})` cannot tell which type `{}` builds — an operator attaches \
to a branded type, so the unit's target must be a constructor or a function with a declared \
(non-generic) return type",
                    unit_op.suffix,
                    unit_op.op.symbol(),
                    unit_op.suffix
                ),
            );
            continue;
        };
        let Some(name) = brand_name(&brand) else {
            continue;
        };
        // The interpreter dispatches on a VALUE's runtime tag — a variant's
        // constructor, or an opaque host value's type name. A record carries
        // no tag, and a multi-constructor type carries a different one per
        // constructor while the brand (and so the operator) is one. Both are
        // refused here rather than checking clean and failing at run time.
        let dispatchable = match &brand {
            Type::Variant(_, _) => match checker.variants.get(&name) {
                Some((_, ctors)) => ctors.len() <= 1,
                // Not a variant declared in this project — an opaque `.funi`
                // type like `Angle.t`, whose values the host tags itself.
                None => true,
            },
            _ => false,
        };
        if !dispatchable {
            checker.diag(
                Code::InvalidUnit,
                unit_op.span,
                format!(
                    "`unit {} ({})` needs a brand whose values are distinguishable at run time — \
`{name}` is a record, or has several constructors, so an operator on it could not be dispatched; \
use a single-constructor variant (`type Px = | Px(value: float)`)",
                    unit_op.suffix,
                    unit_op.op.symbol()
                ),
            );
            continue;
        }
        if let Some(previous) = checker.brand_ops.get(&(name.clone(), unit_op.op)) {
            let previous = format!(
                "`{}` already declares `{}` (through `unit {}`)",
                name,
                unit_op.op.symbol(),
                previous
            );
            // Point at the `(<op>)` itself — the part that is the duplicate.
            checker.diag(
                Code::NameDuplicate,
                unit_op.op_span,
                format!(
                    "duplicate operator: {previous} — an operator belongs to the BRAND, so every \
suffix of `{name}` shares one implementation"
                ),
            );
            continue;
        }
        *op_brands.last_mut().expect("pushed above") = Some(brand.clone());
        checker
            .brand_ops
            .insert((name, unit_op.op), unit_op.suffix.clone());
    }

    // Infer in dependency order, one strongly-connected component at a
    // time: within a group (mutual recursion) uses are monomorphic — the
    // standard HM letrec rule — and each def GENERALIZES as its group
    // finishes, so later defs instantiate real schemes (`id` used at Float
    // and String in one module works).
    for group in scc_groups(module) {
        for &i in &group {
            let def = &module.defs[i];
            checker.annot_vars.clear();
            // The def's module, from its canonical name ("Utils.foo" →
            // "Utils"; "Utils.Grid.cell" → "Utils.Grid", an inline module;
            // bare → the entry) — scopes bare record literals.
            checker.current_module = def
                .name
                .rsplit_once('.')
                .map(|(module, _)| module.to_string())
                .unwrap_or_default();
            let placeholder = checker
                .globals
                .get(&def.name)
                .cloned()
                .unwrap_or(Type::Unknown);
            if def.ty.is_some() {
                // Check the value against its binding annotation — flows the
                // type in (unannotated params/returns get it) and checks
                // literals structurally (`let m: Model = { wrong }`).
                checker.expect(&def.value, &placeholder, &format!("`{}`", def.name));
            } else {
                let inferred = checker.infer(&def.value);
                checker.unify(
                    &inferred,
                    &placeholder,
                    def.value.span,
                    &format!("`{}`", def.name),
                );
            }
        }
        // Inference for this group has settled — resolve its deferred
        // operators BEFORE generalization, so a brand that only became known
        // through a sibling def still reaches the node that needs it.
        checker.flush_pending_ops();
        for &i in &group {
            let def = &module.defs[i];
            let ty = checker
                .globals
                .get(&def.name)
                .cloned()
                .unwrap_or(Type::Unknown);
            let scheme = checker.generalize(&ty);
            checker.schemes.insert(def.name.clone(), scheme);
        }
    }

    // `unit` declarations: the target must be exactly a `(float) => 't`
    // function or constructor, since that is what a suffixed literal calls.
    // Checked after inference, so a target defined in Functor Lang has its
    // real type.
    for unit in &module.units {
        checker.annot_vars.clear();
        checker.current_module = String::new();
        let got = checker.infer(&unit.target);
        let result = checker.fresh();
        let want = Type::Fn(vec![Type::Float], Box::new(result));
        checker.unify(
            &got,
            &want,
            unit.target.span,
            &format!("`unit {}`", unit.suffix),
        );
    }

    // `unit … (<op>)` declarations: the implementation must have exactly the
    // operator's shape for that brand — `('t, 't) => 't` for `+` and `-`, the
    // scalar `('t, float) => 't` for `*` and `/`. Checked against the DECLARED
    // shape (not the implementation's inferred type), so which implementation
    // an operator resolves to never depends on inference order.
    for (unit_op, brand) in module.unit_ops.iter().zip(&op_brands) {
        checker.annot_vars.clear();
        checker.current_module = unit_op.module.clone();
        let Some(brand) = brand.clone() else { continue };
        let want = Type::Fn(
            vec![brand.clone(), operand_type(unit_op.op, &brand)],
            Box::new(result_type(unit_op.op, &brand)),
        );
        checker.expect(
            &unit_op.target,
            &want,
            &format!("`unit {} ({})`", unit_op.suffix, unit_op.op.symbol()),
        );
    }
    checker.flush_pending_ops();

    // `expect` tests: each must be a bool. Checked after every def has
    // generalized, so an expect instantiates the same schemes a later def
    // would (`expect id(1.0) == 1.0` beside `id` used at string elsewhere).
    for exp in &module.expects {
        checker.annot_vars.clear();
        checker.current_module = exp.module.clone();
        // `forall (x in src)`: a `List<'a>` ranges over its elements, any
        // other source must be a `Gen.t<'a>`; either way `x : 'a`.
        let mut generated = false;
        for binder in &exp.binders {
            let source = checker.infer(&binder.source);
            let source = checker.zonk(&source);
            generated |= !matches!(source, Type::List(_));
            let elem = match source {
                Type::List(elem) => *elem,
                Type::Unknown => Type::Unknown,
                other => {
                    let elem = checker.fresh();
                    let gen = Type::Variant("Gen.t".to_string(), vec![elem.clone()]);
                    checker.unify(
                        &other,
                        &gen,
                        binder.source.span,
                        "a `forall` source (a List or a Gen.t)",
                    );
                    elem
                }
            };
            checker.locals.insert(binder.binding.0, elem);
        }
        if let (false, Some((_, span))) = (generated, exp.cases) {
            checker.diags.push(CheckError {
                code: Code::ForallCount,
                message: "a `forall` over Lists runs every element, so it takes no case count — \
drop it, or draw from a Gen.t"
                    .to_string(),
                span,
            });
        }
        checker.expect(&exp.expr, &Type::Bool, "an `expect` test");
        checker.flush_pending_ops();
    }

    check_job_functions(module, &mut checker.diags);
    checker.diags.sort_by_key(|d| d.span.start);
    // ONE display order for the whole table: the same variable must hover
    // as the same 'a everywhere (per-entry renumbering showed `q : 'a`
    // while the signature said 'b — review F5c).
    let mut order: Vec<u32> = Vec::new();
    let mut expr_items: Vec<(u32, Type)> = checker
        .expr_types
        .iter()
        .map(|(id, ty)| (*id, checker.zonk(ty)))
        .collect();
    expr_items.sort_by_key(|(id, _)| *id);
    let mut binding_items: Vec<(u32, Type)> = checker
        .locals
        .iter()
        .map(|(id, ty)| (*id, checker.zonk(ty)))
        .collect();
    binding_items.sort_by_key(|(id, _)| *id);
    for (_, ty) in expr_items.iter().chain(binding_items.iter()) {
        free_vars_of(ty, &mut order);
    }
    let exprs = expr_items
        .into_iter()
        .map(|(id, ty)| (id, renumber_with(&ty, &order)))
        .collect();
    let bindings = binding_items
        .into_iter()
        .map(|(id, ty)| (id, renumber_with(&ty, &order)))
        .collect();
    (checker.diags, ExprTypes { exprs, bindings })
}

/// Strongly-connected components of the def call graph (edges = `Global`
/// references), in dependency order — the generalization boundaries.
/// Iterative Tarjan; module-sized inputs, no recursion depth concerns.
fn scc_groups(module: &Module) -> Vec<Vec<usize>> {
    let index_of: HashMap<&str, usize> = module
        .defs
        .iter()
        .enumerate()
        .map(|(i, d)| (d.name.as_str(), i))
        .collect();
    let n = module.defs.len();
    let mut edges: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (i, def) in module.defs.iter().enumerate() {
        // Iterative worklist — the only whole-tree walk in `check`, and a
        // deep binary spine must not overflow the stack (the lowerer and
        // eval walk spines iteratively for the same reason).
        let mut work: Vec<&Expr> = vec![&def.value];
        while let Some(expr) = work.pop() {
            if let ExprKind::Global(name) = &expr.kind {
                if let Some(&j) = index_of.get(name.as_str()) {
                    if !edges[i].contains(&j) {
                        edges[i].push(j);
                    }
                }
            }
            crate::rebind::each_child(expr, &mut |child| work.push(child));
        }
    }
    // Tarjan, iterative.
    let mut index = vec![usize::MAX; n];
    let mut low = vec![0usize; n];
    let mut on_stack = vec![false; n];
    let mut stack: Vec<usize> = Vec::new();
    let mut next_index = 0usize;
    let mut components: Vec<Vec<usize>> = Vec::new();
    for start in 0..n {
        if index[start] != usize::MAX {
            continue;
        }
        // (node, next child position)
        let mut call: Vec<(usize, usize)> = vec![(start, 0)];
        while let Some(&mut (v, ref mut ci)) = call.last_mut() {
            if *ci == 0 {
                index[v] = next_index;
                low[v] = next_index;
                next_index += 1;
                stack.push(v);
                on_stack[v] = true;
            }
            if *ci < edges[v].len() {
                let w = edges[v][*ci];
                *ci += 1;
                if index[w] == usize::MAX {
                    call.push((w, 0));
                } else if on_stack[w] {
                    low[v] = low[v].min(index[w]);
                }
            } else {
                if low[v] == index[v] {
                    let mut component = Vec::new();
                    loop {
                        let w = stack.pop().expect("tarjan stack");
                        on_stack[w] = false;
                        component.push(w);
                        if w == v {
                            break;
                        }
                    }
                    components.push(component);
                }
                call.pop();
                if let Some(&mut (parent, _)) = call.last_mut() {
                    low[parent] = low[parent].min(low[v]);
                }
            }
        }
    }
    components
}

struct Checker<'s> {
    /// Per-module record-literal visibility (multi-file projects only —
    /// `None` checks a single module, where everything is visible).
    scopes: Option<&'s RecordLiteralScopes>,
    /// The module owning the def currently being inferred (`""` = entry).
    current_module: String,
    /// The substitution: solved inference variables (B7). Types are read
    /// through it via [`Checker::zonk`].
    subst: HashMap<u32, Type>,
    next_var: u32,
    /// Generalized top-level defs (populated as each dependency group
    /// finishes inference); instantiated fresh at every later use.
    schemes: HashMap<String, Scheme>,
    /// Interface (`.funi`) value signatures, keyed by canonical name
    /// (`Scene.cube`); an `External` reference to one is typed from here
    /// instead of `Unknown`, instantiated fresh per use.
    signatures: HashMap<String, Scheme>,
    /// Resolving a TYPE DECLARATION's field annotations (lowercase names
    /// are refused there — see `resolve_type`).
    in_type_decl: bool,
    /// Lowercase annotation names in the CURRENT def's signature are scoped
    /// type variables (`(xs: List<a>, f: (a) => b): List<b>`); this maps
    /// them to their variable for the def's duration.
    annot_vars: HashMap<String, Type>,
    /// Declared record types: name → resolved fields, in declaration order.
    /// name → (type-parameter count, fields). Field types hold parameter
    /// PLACEHOLDERS as `Type::Var(i)` with i < the param count — an
    /// out-of-band namespace like the builtins': never unified raw, always
    /// [`subst_params`]-substituted first.
    records: HashMap<String, (usize, Vec<(String, Type)>)>,
    /// Declared variant types: name → (type-parameter count, constructor
    /// names in declaration order — the exhaustiveness universe). The param
    /// count is pre-seeded before field resolution, so recursive and
    /// forward generic references (`type L<a> = | Cons(h: a, t: L<a>)`)
    /// resolve at the right arity. [Codex H — generics review]
    variants: HashMap<String, (usize, Vec<String>)>,
    /// Declared constructors: name → (owning variant type, field types in
    /// declaration order). Names are module-unique (lowering enforces it).
    /// ctor name → (owning type, its param count, field types with the
    /// same placeholder convention as `records`).
    ctors: HashMap<String, (String, usize, Vec<Type>)>,
    globals: HashMap<String, Type>,
    /// Parameter types by binding ID (IDs are unique module-wide, so entries
    /// are never shadowed or popped).
    locals: HashMap<u32, Type>,
    diags: Vec<CheckError>,
    /// Best-known type per expression, recorded by [`Checker::infer`]. The
    /// loud pass runs last, so its (better-informed) types win.
    expr_types: HashMap<u32, Type>,
    /// Provenance for under-applied calls (partial applications), keyed by
    /// the call expression's id — the seam for the forgotten-argument
    /// diagnostic (see [`Checker::report_forgotten_arg`]). Purely a
    /// diagnostic side channel: never read by unification or generalization,
    /// so HM inference is untouched.
    partials: HashMap<u32, PartialApp>,
    /// Operator operands a pipeline was probably meant for (see
    /// [`piped_operand`]), and whether each proved to be a function. Such a
    /// function types as `Unknown`, so the operator has no complaint about it
    /// and the pipe's own error stands alone.
    piped_operands: HashMap<u32, bool>,
    /// Top-level def name → its lambda parameter names, in order — so a
    /// partial application can NAME the arguments it is missing.
    def_param_names: HashMap<String, Vec<String>>,
    /// Scrutinee types of the `match`es currently being checked, outermost
    /// first (the innermost is the one whose arms are being checked). Purely
    /// a diagnostic side channel: it turns "`Y` is not a constructor of `B`"
    /// into the greedy-arm hint when `Y` belongs to an ENCLOSING match's
    /// scrutinee — the nested-match-ate-the-following-arms mistake. Each
    /// entry is that match's scrutinee type plus the ctor names it already
    /// has arms for (an arm it still has cannot have been stolen).
    match_scrutinees: Vec<(Type, HashSet<String>)>,
    /// Declared units, indexed by the BRANDED TYPE they produce: `"Angle.t"`
    /// → `[("deg", "Angle.degrees"), ("rad", "Angle.radians")]`. Purely a
    /// diagnostic side channel — it turns "expected Angle.t, got float" into
    /// a message that teaches both spellings.
    unit_hints: HashMap<String, Vec<(String, String)>>,
    /// Types declared `type t = host` — abstract nominals whose values are
    /// opaque HOST values. Structural equality on one is a runtime error, so
    /// `==`/`!=` on one is refused at CHECK time instead (unless the brand
    /// declares its own `==` — see [`Checker::brand_ops`]).
    host_types: HashSet<String>,
    /// Declared unit OPERATORS, indexed by the branded type they act on and
    /// the operator: `("Angle.t", BinOp::Add)` → the `unit deg (+)`
    /// declaration. Unlike [`Self::unit_hints`] this is not a side channel —
    /// it is what resolves `90deg + 45deg` (see [`Checker::brand_binary`]).
    /// The value is the SUFFIX the operator was declared through (`deg`),
    /// which only diagnostics need — brands are shared across suffixes.
    brand_ops: HashMap<(String, BinOp), String>,
    /// Arithmetic nodes whose operands were still unsolved when they were
    /// first seen, deferred to [`Checker::flush_pending_ops`] (which runs at
    /// every point where inference has settled: the end of each SCC group,
    /// and after each expect/unit target). Ad-hoc overloading is resolved
    /// AFTER inference, never during unification.
    pending_ops: Vec<PendingOp>,
    /// Unary `-` operands still unsolved when seen, deferred the same way.
    pending_negations: Vec<(Type, Span)>,
    /// The variables that would be floats already if those operands were, in
    /// inference order: read by [`Self::record_operand`].
    negation_floats: Vec<Type>,
    /// `==`/`!=` nodes whose operand type was still unsolved when they were
    /// seen: equality types the same either way (it answers `bool`), so
    /// nothing about INFERENCE is deferred — only the host-opacity verdict,
    /// which needs the solved type. Flushed beside [`Self::pending_ops`].
    pending_eq: Vec<(BinOp, Type, Span)>,
}

/// Whether a BRANDED reading of an operator node is still possible, once the
/// solved sides have had their say:
///
/// - `*` puts the brand on either side (scaling commutes), so one unsolved
///   operand is enough.
/// - `/` divides a brand BY a float, so only an unsolved LEFT counts.
/// - everything else — `+`, `-`, and the orderings — combines or compares
///   like with like, so a side already solved to a non-brand settles the node
///   as float. That matters: `Math.abs(d) < step` pins `step` immediately
///   instead of leaving it (and the `rate * dt` that produced it) undecided
///   until the flush.
fn may_be_branded(op: BinOp, lhs: &Type, rhs: &Type) -> bool {
    let unsolved = |ty: &Type| matches!(ty, Type::Var(_));
    match op {
        BinOp::Mul => unsolved(lhs) || unsolved(rhs),
        BinOp::Div => unsolved(lhs),
        _ => unsolved(lhs) && unsolved(rhs),
    }
}

/// A deferred arithmetic node: its operands, the fresh variable standing for
/// its result, and the spans its diagnostics need.
struct PendingOp {
    op: BinOp,
    lhs: Type,
    lhs_span: Span,
    rhs: Type,
    rhs_span: Span,
    result: Type,
    node_span: Span,
}

/// `xs |> List.length == 2.0` pipes into the whole comparison, since every
/// operator binds tighter than `|>`. An operator never answers a function, so
/// that is always a mistake. Answers the operand the pipe was meant for, the
/// leftmost, and its operator's symbol; `None` for any other call.
fn piped_operand<'e>(callee: &'e Expr, args: &[Expr]) -> Option<(&'e Expr, &'static str)> {
    // Only a pipe puts an argument before its callee in the source.
    if args.first()?.span.start >= callee.span.start {
        return None;
    }
    let mut found = None;
    let mut operand = callee;
    loop {
        let (symbol, lhs) = match &operand.kind {
            ExprKind::Binary { op, lhs, .. } => (op.symbol(), lhs),
            ExprKind::Logical { op, lhs, .. } => (op.symbol(), lhs),
            _ => return found,
        };
        operand = lhs;
        found = Some((operand, symbol));
    }
}

fn needs_parentheses(operand: &Expr, symbol: &str) -> String {
    let (head, applied) = match &operand.kind {
        ExprKind::Call { callee, .. } => (&**callee, "(…)"),
        _ => (operand, ""),
    };
    let name = match &head.kind {
        ExprKind::Global(_)
        | ExprKind::Local { .. }
        | ExprKind::External(_)
        | ExprKind::Ctor { .. } => callee_label(head),
        ExprKind::FieldAccess { field, .. } => format!("….{field}"),
        _ => "…".to_string(),
    };
    format!(
        "`|>` pipes into the whole `{name}{applied} {symbol} …` — put parentheses around the \
pipeline: `(… |> {name}{applied}) {symbol} …`"
    )
}

/// An under-applied call's provenance: enough to say `` `shift` is applied to
/// 1 of 2 arguments here — missing `dy: Float` `` when that partial later
/// flows into a position wanting a concrete non-function value. The
/// OCaml-Warning-5 / F#-FS0020 recovery for currying's "a forgotten argument
/// is now a legal partial" regression.
struct PartialApp {
    /// The callee as the user wrote it (`callee_label`).
    label: String,
    /// How many arguments were supplied, and how many the callee takes.
    applied: usize,
    total: usize,
    /// The not-yet-supplied parameters: name (when the callee's params are
    /// named — user defs and constructors) plus type.
    missing: Vec<(Option<String>, Type)>,
}

impl Checker<'_> {
    fn diag(&mut self, code: Code, span: Span, message: String) {
        self.diags.push(CheckError { code, message, span });
    }

    /// May a bare record literal in the CURRENT def resolve to `name`?
    /// Only types in scope unqualified there (see [`RecordLiteralScopes`]);
    /// without scopes (single module) everything is a candidate.
    fn literal_candidate(&self, name: &str) -> bool {
        match self.scopes {
            Some(scopes) => scopes
                .by_module
                .get(&self.current_module)
                .is_some_and(|visible| visible.contains(name)),
            None => true,
        }
    }

    fn fresh(&mut self) -> Type {
        let v = self.next_var;
        self.next_var += 1;
        Type::Var(v)
    }

    /// Apply the substitution deeply — the type with everything solved so
    /// far written through.
    fn zonk(&self, ty: &Type) -> Type {
        match ty {
            Type::Var(v) => match self.subst.get(v) {
                Some(solved) => self.zonk(solved),
                None => Type::Var(*v),
            },
            Type::List(elem) => Type::List(Box::new(self.zonk(elem))),
            Type::Map(key, value) => {
                Type::Map(Box::new(self.zonk(key)), Box::new(self.zonk(value)))
            }
            Type::Tuple(elems) => Type::Tuple(elems.iter().map(|e| self.zonk(e)).collect()),
            Type::Fn(params, ret) => Type::Fn(
                params.iter().map(|p| self.zonk(p)).collect(),
                Box::new(self.zonk(ret)),
            ),
            Type::Record(n, args) => {
                Type::Record(n.clone(), args.iter().map(|a| self.zonk(a)).collect())
            }
            Type::Variant(n, args) => {
                Type::Variant(n.clone(), args.iter().map(|a| self.zonk(a)).collect())
            }
            other => other.clone(),
        }
    }

    /// Unify two types, committing variable solutions. On a real conflict,
    /// reports ONE diagnostic at `span` showing the full zonked types
    /// (`got` = `a`, `expected` = `b`) — component mismatches inside lists,
    /// tuples, or functions surface as the whole types, which is what the
    /// source position actually shows. `Unknown` absorbs anything (the gradual
    /// seam); `origin` cites where the expected type came from.
    fn unify(&mut self, a: &Type, b: &Type, span: Span, what: &str) -> bool {
        if self.unify_rec(a, b, span, what) {
            return true;
        }
        let (got, expected) = self.normalize_pair(a, b);
        self.mismatch(&expected, &got, span, what);
        false
    }

    /// The recursive worker: solves what it can, returns false on conflict
    /// WITHOUT reporting (the wrapper reports once, with full types).
    fn unify_rec(&mut self, a: &Type, b: &Type, span: Span, what: &str) -> bool {
        let a = self.zonk(a);
        let b = self.zonk(b);
        match (&a, &b) {
            (Type::Unknown, _) | (_, Type::Unknown) => true,
            (Type::Var(v), _) => self.bind(*v, &b, span, what),
            (_, Type::Var(v)) => self.bind(*v, &a, span, what),
            (Type::Float, Type::Float)
            | (Type::String, Type::String)
            | (Type::Bool, Type::Bool) => true,
            (Type::Record(x, xa), Type::Record(y, ya))
            | (Type::Variant(x, xa), Type::Variant(y, ya))
                if x == y && xa.len() == ya.len() =>
            {
                let (xa, ya) = (xa.clone(), ya.clone());
                let mut ok = true;
                for (a, b) in xa.iter().zip(ya.iter()) {
                    ok &= self.unify_rec(a, b, span, what);
                }
                ok
            }
            (Type::List(x), Type::List(y)) => self.unify_rec(x, y, span, what),
            (Type::Map(xk, xv), Type::Map(yk, yv)) => {
                self.unify_rec(xk, yk, span, what) & self.unify_rec(xv, yv, span, what)
            }
            (Type::Tuple(xs), Type::Tuple(ys)) if xs.len() == ys.len() => {
                let mut ok = true;
                for (x, y) in xs.clone().iter().zip(ys.clone().iter()) {
                    ok &= self.unify_rec(x, y, span, what);
                }
                ok
            }
            (Type::Fn(p1, r1), Type::Fn(p2, r2)) if p1.len() == p2.len() => {
                let (p1, r1, p2, r2) = (p1.clone(), r1.clone(), p2.clone(), r2.clone());
                let mut ok = true;
                for (x, y) in p1.iter().zip(p2.iter()) {
                    ok &= self.unify_rec(x, y, span, what);
                }
                ok & self.unify_rec(&r1, &r2, span, what)
            }
            _ => false,
        }
    }

    /// Solve variable `v` as `ty` (occurs-checked: `'a = List<'a>` is an
    /// infinite type, reported rather than looped on).
    fn bind(&mut self, v: u32, ty: &Type, span: Span, what: &str) -> bool {
        if let Type::Var(w) = ty {
            if *w == v {
                return true;
            }
        }
        let mut free = Vec::new();
        free_vars_of(ty, &mut free);
        if free.contains(&v) {
            let (var, ty) = self.normalize_pair(&Type::Var(v), ty);
            self.diag(
                Code::TypeMismatch,
                span,
                format!("{what}: cannot construct the infinite type {var} = {ty}"),
            );
            // Reported here; treat as absorbed so the wrapper doesn't add a
            // second, vaguer mismatch for the same conflict.
            return true;
        }
        self.subst.insert(v, ty.clone());
        true
    }

    /// Report a unification conflict. The `what` label names where the
    /// expectation came from ("argument 2 of `f`", "return value", "list
    /// element") — the legible-error contract.
    fn mismatch(&mut self, expected: &Type, got: &Type, span: Span, what: &str) {
        let hint = match (expected, got) {
            (Type::Variant(name, _) | Type::Record(name, _), Type::Float) => {
                self.unit_hint(name, None).unwrap_or_default()
            }
            (Type::Variant(name, args), Type::String) if args.is_empty() => {
                self.string_ctor_hint(name).unwrap_or_default()
            }
            _ => String::new(),
        };
        self.diag(Code::TypeMismatch, span, format!("{what}: expected {expected}, got {got}{hint}"));
    }

    /// How to build a host brand from a string — `Path.t` from `Path.of` —
    /// when exactly one `.funi` signature is `(string) => name`.
    fn string_ctor_hint(&self, name: &str) -> Option<String> {
        if !self.host_types.contains(name) {
            return None;
        }
        let mut ctors = self.signatures.iter().filter(|(_, scheme)| {
            matches!(&scheme.ty, Type::Fn(params, ret)
                if matches!(params.as_slice(), [Type::String])
                    && matches!(ret.as_ref(), Type::Variant(n, args) if n == name && args.is_empty()))
        });
        match (ctors.next(), ctors.next()) {
            (Some((ctor, _)), None) => Some(format!(
                " — build a `{name}` from the string with `{ctor}(\"…\")`"
            )),
            _ => None,
        }
    }

    /// The suffix half of a branded-value teaching error: how to build a
    /// `name` value from a number, in both spellings. `None` when no `unit`
    /// produces that type. With the offending literal in hand
    /// (`value: Some(45.0)`) the message quotes it — ``write `45deg` or
    /// `Angle.degrees(45.0)` `` — otherwise it lists the declared suffixes.
    fn unit_hint(&self, name: &str, value: Option<f64>) -> Option<String> {
        let units = self.unit_hints.get(name).filter(|u| !u.is_empty())?;
        let (first, call) = &units[0];
        Some(match value {
            Some(value) => {
                // `90` for a whole number (as the literal would be written
                // with a suffix), `90.0` for the call it desugars to.
                let bare = if value.fract() == 0.0 && value.is_finite() {
                    format!("{}", value as i64)
                } else {
                    format!("{value}")
                };
                let call_arg = if value.fract() == 0.0 && value.is_finite() {
                    format!("{bare}.0")
                } else {
                    bare.clone()
                };
                format!(
                    " — `{name}` is a branded value: write `{bare}{first}` or \
`{call}({call_arg})`"
                )
            }
            // No literal to quote (the value is computed): name the
            // constructor, and at most two suffixes as the shorthand.
            None => {
                let suffixes = units
                    .iter()
                    .take(2)
                    .map(|(suffix, _)| format!("`45{suffix}`"))
                    .collect::<Vec<_>>()
                    .join(" / ");
                format!(
                    " — `{name}` is a branded value: build one with `{call}(…)`, or write a \
unit-suffixed literal ({suffixes})"
                )
            }
        })
    }

    /// Enforce Map's deliberately bounded key domain when a direct builtin
    /// call has made the key type concrete. Unsolved variables and `unknown`
    /// remain valid gradual/generic seams; the evaluator repeats the check on
    /// every operation, so an invalid value can never enter a Map even when a
    /// polymorphic helper delayed the concrete type beyond this call site.
    fn check_map_key_domain(&mut self, callee: &Expr, args: &[Expr], params: &[Type]) {
        let ExprKind::External(path) = &callee.kind else {
            return;
        };
        let Some(builtin) = builtin(path) else {
            return;
        };
        let (key_ty, span) = match builtin {
            Builtin::MapGet
            | Builtin::MapGetOr
            | Builtin::MapInsert
            | Builtin::MapRemove
            | Builtin::MapMember
            | Builtin::MapUpdate => match (params.first(), args.first()) {
                (Some(key), Some(arg)) => (self.zonk(key), arg.span),
                _ => return,
            },
            Builtin::MapFromList => match (params.first(), args.first()) {
                (Some(Type::List(entries)), Some(arg)) => match entries.as_ref() {
                    Type::Tuple(pair) if pair.len() == 2 => (self.zonk(&pair[0]), arg.span),
                    _ => return,
                },
                _ => return,
            },
            // The key is what the callback returns.
            Builtin::MapGroupBy => match (params.first(), args.first()) {
                (Some(Type::Fn(_, key)), Some(arg)) => (self.zonk(key), arg.span),
                _ => return,
            },
            _ => return,
        };
        if !matches!(
            key_ty,
            Type::Bool | Type::Float | Type::String | Type::Unknown | Type::Var(_)
        ) {
            self.diag(
                Code::TypeMismatch,
                span,
                format!("Map keys must be bool, finite float, or string; got {key_ty}"),
            );
        }
    }

    /// Instantiate a scheme: quantified variables become fresh ones.
    fn instantiate(&mut self, scheme: &Scheme) -> Type {
        if scheme.vars.is_empty() {
            return scheme.ty.clone();
        }
        let mapping: HashMap<u32, Type> = scheme.vars.iter().map(|v| (*v, self.fresh())).collect();
        fn walk(ty: &Type, mapping: &HashMap<u32, Type>) -> Type {
            match ty {
                Type::Var(v) => mapping.get(v).cloned().unwrap_or(Type::Var(*v)),
                Type::List(e) => Type::List(Box::new(walk(e, mapping))),
                Type::Map(key, value) => {
                    Type::Map(Box::new(walk(key, mapping)), Box::new(walk(value, mapping)))
                }
                Type::Tuple(es) => Type::Tuple(es.iter().map(|e| walk(e, mapping)).collect()),
                Type::Fn(ps, r) => Type::Fn(
                    ps.iter().map(|p| walk(p, mapping)).collect(),
                    Box::new(walk(r, mapping)),
                ),
                Type::Record(n, args) => {
                    Type::Record(n.clone(), args.iter().map(|a| walk(a, mapping)).collect())
                }
                Type::Variant(n, args) => {
                    Type::Variant(n.clone(), args.iter().map(|a| walk(a, mapping)).collect())
                }
                other => other.clone(),
            }
        }
        // NOT zonked — the load-bearing invariant: a real scheme's body is
        // zonked at generalization and its quantified vars never re-enter
        // unification (same-group uses go through the monomorphic
        // placeholder, later uses through fresh instantiations), while a
        // builtin signature's literal Var(0)/Var(1) ids DO collide with
        // live checker variables — the no-zonk rule is exactly what keeps
        // that collision inert (zonking here read unrelated solutions: the
        // var-collision bug the `functions.fun` golden caught, List.map's
        // 'a arriving pre-solved as Float).
        walk(&scheme.ty, &mapping)
    }

    /// Generalize a def's zonked type: every still-free variable is
    /// quantified (top-level defs close over nothing that could pin one).
    fn generalize(&self, ty: &Type) -> Scheme {
        let ty = self.zonk(ty);
        let mut vars = Vec::new();
        free_vars_of(&ty, &mut vars);
        Scheme { vars, ty }
    }

    /// Normalize TWO types with ONE shared variable order — a diagnostic
    /// showing both sides must name the same variable the same way (and
    /// different variables differently).
    fn normalize_pair(&self, a: &Type, b: &Type) -> (Type, Type) {
        let (a, b) = (self.zonk(a), self.zonk(b));
        let mut order = Vec::new();
        free_vars_of(&a, &mut order);
        free_vars_of(&b, &mut order);
        (renumber_with(&a, &order), renumber_with(&b, &order))
    }

    /// Resolve an annotation to a [`Type`]. An unrecognized type *name* is an
    /// error (generics are spelled `'a`, and the dynamic seam is spelled
    /// `unknown` — so nothing legitimate is unrecognized); so is a recognized
    /// name applied at the wrong arity. `report: false` resolves silently (the
    /// signature pre-pass, whose annotations the body pass resolves again).
    fn resolve_type(&mut self, ty: &TypeName, report: bool) -> Type {
        let arity_error = |checker: &mut Checker, takes: usize| {
            if report {
                checker.diag(
                    Code::Arity,
                    ty.span,
                    format!(
                        "`{}` takes {takes} type argument(s), got {}",
                        ty.name,
                        ty.args.len()
                    ),
                );
            }
            Type::Unknown
        };
        match ty.name.as_str() {
            "float" | "string" | "bool" => {
                if !ty.args.is_empty() {
                    return arity_error(self, 0);
                }
                match ty.name.as_str() {
                    "float" => Type::Float,
                    "string" => Type::String,
                    _ => Type::Bool,
                }
            }
            // The EXPLICIT gradual seam: `unknown` is compatible with
            // everything and disables checking at that position on purpose
            // (a host payload whose real type only the two ends know — see
            // `Net.Data`'s value). Every OTHER unrecognized name is an error,
            // so opting out of checking is a thing you write, not a typo you
            // get away with.
            "unknown" => {
                if !ty.args.is_empty() {
                    return arity_error(self, 0);
                }
                Type::Unknown
            }
            "List" => {
                if ty.args.len() != 1 {
                    return arity_error(self, 1);
                }
                Type::List(Box::new(self.resolve_type(&ty.args[0], report)))
            }
            "Map" => {
                if ty.args.len() != 2 {
                    return arity_error(self, 2);
                }
                let key = self.resolve_type(&ty.args[0], report);
                if report
                    && !matches!(
                        key,
                        Type::Bool | Type::Float | Type::String | Type::Unknown | Type::Var(_)
                    )
                {
                    self.diag(
                        Code::TypeMismatch,
                        ty.args[0].span,
                        format!("Map keys must be bool, finite float, or string; got {key}"),
                    );
                }
                Type::Map(
                    Box::new(key),
                    Box::new(self.resolve_type(&ty.args[1], report)),
                )
            }
            // The parser encodes a tuple annotation (`(Float, Float)`) as the
            // reserved name `*` with the elements as args.
            "*" => Type::Tuple(
                ty.args
                    .iter()
                    .map(|arg| self.resolve_type(arg, report))
                    .collect(),
            ),
            // A function annotation (`(A, B) => C`), encoded under `=>` with
            // args `[params…, ret]` (always at least the return).
            "=>" => {
                let (ret, params) = ty.args.split_last().expect("function type has a return");
                Type::Fn(
                    params.iter().map(|p| self.resolve_type(p, report)).collect(),
                    Box::new(self.resolve_type(ret, report)),
                )
            }
            name if self.records.contains_key(name) => {
                let params = self.records.get(name).map(|(p, _)| *p).unwrap_or(0);
                if ty.args.len() != params {
                    return arity_error(self, params);
                }
                let args = ty
                    .args
                    .iter()
                    .map(|arg| self.resolve_type(arg, report))
                    .collect();
                Type::Record(name.to_string(), args)
            }
            name if self.variants.contains_key(name) => {
                let params = self.variants.get(name).map(|(p, _)| *p).unwrap_or(0);
                if ty.args.len() != params {
                    return arity_error(self, params);
                }
                let args = ty
                    .args
                    .iter()
                    .map(|arg| self.resolve_type(arg, report))
                    .collect();
                Type::Variant(name.to_string(), args)
            }
            // An apostrophe-prefixed name is a TYPE VARIABLE, scoped to the
            // enclosing def's signature: `(xs: List<'a>, f: ('a) => 'b): List<'b>`.
            // The same name maps to the same variable within one def. In a TYPE
            // DECLARATION a variable must be declared on the type (`type Box<'a>`);
            // an undeclared one is a teaching error.
            name if name.starts_with('\'') => {
                if !ty.args.is_empty() {
                    return arity_error(self, 0);
                }
                if let Some(var) = self.annot_vars.get(name) {
                    return var.clone();
                }
                if self.in_type_decl {
                    if report {
                        self.diag(
                            Code::NameUnknownType,
                            ty.span,
                            format!(
                                "undeclared type parameter `{name}` — declare it on \
the type: `type Name<{name}> = …`"
                            ),
                        );
                    }
                    return Type::Unknown;
                }
                let var = self.fresh();
                self.annot_vars.insert(name.to_string(), var.clone());
                var
            }
            // An unrecognized name is an ERROR, not a silent `Unknown`. This
            // used to be the gradual seam, and it was a trap: `let x: Float =
            // "hi"` typechecked clean, because miscased `Float` resolved to
            // `Unknown` and disabled checking at that position instead of
            // meaning `float`. The seam is still reachable — you write
            // `unknown` for it — but you now have to MEAN it.
            //
            // Arguments still resolve first, so nested annotations report too.
            _ => {
                for arg in &ty.args {
                    self.resolve_type(arg, report);
                }
                if report {
                    let message = self.unknown_type_message(&ty.name);
                    self.diag(Code::NameUnknownType, ty.span, message);
                }
                Type::Unknown
            }
        }
    }

    /// The teaching message for an unrecognized type name, with a
    /// did-you-mean when one is confident enough to name.
    ///
    /// A DECLARED type always wins: the name is matched against everything
    /// actually in scope (primitives, `unknown`, and the declared record and
    /// variant types) before any built-in correction table, so a project that
    /// declares `Text` or `Number` gets its own type suggested rather than
    /// `string`/`float`. Declared types are canonical (`Asset.Model`,
    /// `Utils.Position`), so their MEMBER part matches too — writing `Model`
    /// unqualified suggests the qualified `Asset.Model` rather than
    /// misdirecting to "declare it".
    ///
    /// Only then the miscased-primitive table, which covers the common
    /// `Float`-for-`float` mistake. With no confident candidate the message
    /// points at the real options.
    fn unknown_type_message(&self, name: &str) -> String {
        let head = format!("unknown type name `{name}`");
        let lowered = name.to_lowercase();
        // A candidate matches on its full canonical name OR on its member
        // part, so an unqualified `Model` finds `Asset.Model`.
        let member_of = |c: &str| c.rsplit_once('.').map_or(c, |(_, m)| m).to_lowercase();
        let declared: Vec<&str> = self
            .records
            .keys()
            .chain(self.variants.keys())
            .map(String::as_str)
            .collect();
        // A DECLARED type that differs only by case (or by qualification) is
        // a certain hit, and outranks the primitive table — a project that
        // declares `Number` means its own type, not `float`.
        if let Some(hit) = declared
            .iter()
            .find(|c| c.to_lowercase() == lowered || member_of(c) == lowered)
        {
            return format!("{head} — did you mean `{hit}`?");
        }
        if let Some(prim) = miscased_primitive(name) {
            // Distinguish "you capitalized it" from "that type doesn't exist
            // here": `Int`/`Number` are not miscasings of `float`, they are
            // another language's idea of numbers.
            let why = if lowered == prim {
                "Functor Lang's primitive types are lowercase"
            } else {
                "Functor Lang has a single number type, `float`"
            };
            return format!("{head} — did you mean `{prim}`? ({why})");
        }
        // No certain hit: fall back to typo-scale edit distance over
        // everything in scope. Distance is measured case-INSENSITIVELY, so
        // `Flaot` reads as a two-edit typo of `float` rather than a
        // three-edit one that spends its budget on the capital F. Budget: 2
        // for a name long enough that two edits still leave it recognizable,
        // 1 for short names where 2 edits could reach anything.
        let mut candidates: Vec<&str> = vec!["float", "string", "bool", "unknown", "List", "Map"];
        candidates.extend(declared);
        let budget = if name.chars().count() >= 4 { 2 } else { 1 };
        let near = candidates
            .iter()
            .map(|c| {
                let distance = edit_distance(&lowered, &c.to_lowercase())
                    .min(edit_distance(&lowered, &member_of(c)));
                (distance, *c)
            })
            .filter(|(distance, _)| *distance <= budget)
            .min_by_key(|(distance, c)| (*distance, *c))
            .map(|(_, c)| c);
        if let Some(near) = near {
            return format!("{head} — did you mean `{near}`?");
        }
        // A type VARIABLE is apostrophe-prefixed; a bare lowercase name in
        // type position is most often that mistake, not a missing type.
        if name.chars().next().is_some_and(char::is_lowercase) {
            return format!("{head} — a type variable is spelled `'{name}`");
        }
        // "declare it" only makes sense for a name that could BE a
        // declaration; `type Foo.Bar = …` does not parse.
        if name.contains('.') {
            return format!(
                "{head} — that module declares no such type (or write `unknown` \
if this position is deliberately untyped)"
            );
        }
        format!(
            "{head} — declare it (`type {name} = …`), or write `unknown` \
if this position is deliberately untyped"
        )
    }

    fn resolve_annotation(&mut self, ty: Option<&TypeName>, report: bool) -> Type {
        match ty {
            Some(ty) => self.resolve_type(ty, report),
            // Unannotated: a real inference variable, not Unknown — this is
            // what B7 buys.
            None => self.fresh(),
        }
    }

    /// Over-application: a call supplied more args than the callee's `params`.
    /// The first `arity` args are already checked against the params; here the
    /// surplus args (from index `arity` on) are applied to `ret`, which must
    /// itself be a function, `Unknown`, or an unsolved `Var`. Returns the type
    /// after consuming them.
    fn over_apply(
        &mut self,
        callee: &Expr,
        args: &[Expr],
        arity: usize,
        ret: Type,
        span: Span,
    ) -> Type {
        let mut result = ret;
        for (i, arg) in args.iter().enumerate().skip(arity) {
            // Re-zonk each iteration: an earlier surplus arg's `expect` may have
            // solved a var that makes this result concrete (e.g. a `Var` now a
            // `Fn`), and we want to check against the solved shape, not the
            // stale one.
            result = self.zonk(&result);
            match result {
                Type::Fn(ps, r) if !ps.is_empty() => {
                    let what = format!("argument {} of `{}`", i + 1, callee_label(callee));
                    self.expect(arg, &ps[0], &what);
                    result = if ps.len() == 1 {
                        *r
                    } else {
                        Type::Fn(ps[1..].to_vec(), r)
                    };
                }
                Type::Unknown | Type::Var(_) => {
                    self.infer(arg);
                    result = Type::Unknown;
                }
                other => {
                    self.diag(Code::Arity, span, format!("cannot call {other}, not a function"));
                    self.infer(arg);
                    result = Type::Unknown;
                }
            }
        }
        result
    }

    /// Check `expr` against a known expected type. Record and list literals
    /// are checked structurally against the expectation (this is where record
    /// literals meet their declared types); anything else is inferred and
    /// tested for compatibility. `what` names the expectation for the
    /// diagnostic ("argument 2 of `move`", "field `x` of `Position`").
    fn expect(&mut self, expr: &Expr, expected: &Type, what: &str) {
        // The expectation is the body's, so its literals still meet it.
        if let ExprKind::Contract { body, .. } = &expr.kind {
            self.expect(body, expected, what);
            let result = match self.zonk(expected) {
                Type::Unknown => self.expr_types.get(&body.id.raw()).cloned(),
                known => Some(known),
            };
            self.check_clauses(expr, result.unwrap_or(Type::Unknown));
            return;
        }
        let expected = &self.zonk(expected);
        if *expected == Type::Unknown {
            self.infer(expr);
            return;
        }
        // An unsolved variable has no structure to check literals against —
        // infer and commit it.
        if let Type::Var(_) = expected {
            let got = self.infer(expr);
            self.unify(&got, expected, expr.span, what);
            return;
        }
        // A bare number where a branded value belongs — the mistake the unit
        // suffixes exist for, so name the literal the source wrote in the fix.
        if let (ExprKind::Number(value), Type::Variant(name, _) | Type::Record(name, _)) =
            (&expr.kind, expected)
        {
            if let Some(hint) = self.unit_hint(name, Some(*value)) {
                self.diag(
                    Code::TypeMismatch,
                    expr.span,
                    format!("{what}: expected {expected}, got float{hint}"),
                );
                self.expr_types.insert(expr.id.raw(), Type::Float);
                return;
            }
        }
        match (&expr.kind, expected) {
            (ExprKind::Record(fields), Type::Record(name, targs)) => {
                let targs = targs.clone();
                self.check_record_literal(fields, name, &targs, expr.span);
                // Structural paths bypass `infer`, so record the checked
                // type here or hover would honestly-but-wrongly say Unknown
                // (and a stale quiet-pass entry could linger).
                self.expr_types.insert(expr.id.raw(), expected.clone());
            }
            // A record literal can never be a primitive/list/function,
            // whatever nominal type it might otherwise satisfy.
            (ExprKind::Record(fields), _) => {
                self.diag(
                    Code::TypeMismatch,
                    expr.span,
                    format!("{what}: expected {expected}, got a record literal"),
                );
                for field in fields {
                    self.infer(&field.value);
                }
            }
            (ExprKind::List(items), Type::List(elem)) => {
                for item in items {
                    self.expect(item, elem, "list element");
                }
                self.expr_types.insert(expr.id.raw(), expected.clone());
            }
            // A tuple literal against a product expectation: check each
            // element against its slot (so record/list elements meet their
            // declared types instead of hiding behind Unknown).
            (ExprKind::Tuple(items), Type::Tuple(elems)) => {
                if items.len() != elems.len() {
                    self.diag(
                        Code::TypeMismatch,
                        expr.span,
                        format!(
                            "{what}: expected {expected}, got a tuple of {} element(s)",
                            items.len()
                        ),
                    );
                    for item in items {
                        self.infer(item);
                    }
                    return;
                }
                for (i, (item, elem)) in items.iter().zip(elems.iter()).enumerate() {
                    self.expect(item, elem, &format!("tuple element {}", i + 1));
                }
                self.expr_types.insert(expr.id.raw(), expected.clone());
            }
            // A lambda against a known function type: push the expected param
            // types INTO the body (so `let f: (Position) => Float = (p) => p.x`
            // checks `p.x`), and check the body against the expected return.
            // A param/return that also carries its own annotation must agree.
            (ExprKind::Lambda { params, ret, body }, Type::Fn(exp_params, exp_ret))
                if params.len() == exp_params.len() =>
            {
                for (param, exp) in params.iter().zip(exp_params) {
                    let ty = if param.ty.is_some() {
                        let declared = self.resolve_annotation(param.ty.as_ref(), true);
                        self.unify(
                            &declared,
                            exp,
                            param.span,
                            &format!("parameter `{}`", param.name),
                        );
                        declared
                    } else {
                        exp.clone()
                    };
                    self.locals.insert(param.binding.0, ty);
                }
                let ret_ty = if ret.is_some() {
                    let declared = self.resolve_annotation(ret.as_ref(), true);
                    self.unify(&declared, exp_ret, body.span, "return value");
                    declared
                } else {
                    (**exp_ret).clone()
                };
                self.expect(body, &ret_ty, "return value");
                self.expr_types.insert(expr.id.raw(), expected.clone());
            }
            _ => {
                let got = self.infer(expr);
                let expected = self.zonk(expected);
                // A partial application flowing into a concrete non-function
                // position is a forgotten argument — name it, instead of the
                // generic "expected X, got function" mismatch.
                if self.report_forgotten_arg(expr, &got, &expected) {
                    return;
                }
                self.unify(&got, &expected, expr.span, what);
            }
        }
    }

    /// Check a contract's clauses, whose body has type `result`. After the
    /// body, so what it says about an unannotated parameter is known.
    fn check_clauses(&mut self, contract: &Expr, result: Type) {
        let ExprKind::Contract { clauses, result: binding, .. } = &contract.kind else {
            unreachable!("called with a contract");
        };
        self.locals.insert(binding.0, result.clone());
        for clause in clauses {
            let ty = if clause.kind == crate::ast::ClauseKind::Within { Type::Float } else { Type::Bool };
            self.expect(&clause.expr, &ty, &format!("`{}`", clause.kind.word()));
        }
        self.expr_types.insert(contract.id.raw(), result);
    }

    /// The parameter names of `callee`, when it names a def (a partial
    /// application uses them to name its missing arguments; a constructor
    /// never partially applies). A builtin or a local function value has no
    /// names here, so the diagnostic falls back to the parameter types alone.
    fn callee_param_names(&self, callee: &Expr) -> Option<Vec<String>> {
        match &callee.kind {
            ExprKind::Global(name) => self.def_param_names.get(name).cloned(),
            _ => None,
        }
    }

    /// If `expr` is an under-applied call whose partial-function result is
    /// flowing into a **concrete non-function** expectation, emit a diagnostic
    /// naming the forgotten argument(s) and return `true` (the caller then
    /// skips the generic "expected X, got function" mismatch). This recovers
    /// the crisp forgotten-argument error currying traded away (OCaml
    /// Warning-5 / F# FS0020), made precise by the checker's knowledge of the
    /// callee's full arity, param names, and types.
    ///
    /// The non-function guard is essential: a partial passed where a FUNCTION
    /// is wanted (`xs |> List.map(f)` as a value, `let inc = add(1.0)` used as
    /// a callback) or into open inference (an unsolved `Var`/`Unknown`) is a
    /// legitimate partial and stays silent.
    fn report_forgotten_arg(&mut self, expr: &Expr, got: &Type, expected: &Type) -> bool {
        // The value must really be a function (i.e. a partial)…
        if !matches!(self.zonk(got), Type::Fn(..)) {
            return false;
        }
        // …meeting a CONCRETE non-function expectation.
        match expected {
            Type::Var(_) | Type::Unknown | Type::Fn(..) => return false,
            _ => {}
        }
        // …and this exact call site is one we recorded as under-applied.
        let Some(info) = self.partials.get(&expr.id.raw()) else {
            return false;
        };
        let message = format!("{}. Did you forget an argument?", self.under_applied(info));
        self.diag(Code::Arity, expr.span, message);
        true
    }

    /// `` `shift` is applied to 1 of 2 arguments here — missing `dy: float` ``.
    fn under_applied(&self, info: &PartialApp) -> String {
        let missing = info
            .missing
            .iter()
            .map(|(name, ty)| {
                let ty = self.zonk(ty);
                match name {
                    Some(n) => format!("`{n}: {ty}`"),
                    None => format!("`{ty}`"),
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "`{}` is applied to {} of {} arguments here — missing {missing}",
            info.label, info.applied, info.total
        )
    }

    /// Check a record literal against declared record type `name`: every
    /// literal field must exist in the declaration and match its type, and
    /// every declared field must be present.
    fn check_record_literal(&mut self, fields: &[Field], name: &str, args: &[Type], span: Span) {
        let (_, decl) = self
            .records
            .get(name)
            .cloned()
            .expect("Type::Record names a declaration");
        for field in fields {
            match decl.iter().find(|(n, _)| n == &field.name) {
                Some((_, field_ty)) => {
                    let what = format!("field `{}` of `{name}`", field.name);
                    let field_ty = subst_params(field_ty, args);
                    self.expect(&field.value, &field_ty, &what);
                }
                None => {
                    self.diag(
                        Code::UnknownField,
                        field.span,
                        format!("`{name}` has no field `{}`", field.name),
                    );
                    self.infer(&field.value);
                }
            }
        }
        for (declared, _) in &decl {
            if !fields.iter().any(|f| &f.name == declared) {
                self.diag(
                    Code::MissingField,
                    span,
                    format!("record literal for `{name}` is missing field `{declared}`"),
                );
            }
        }
    }

    fn infer(&mut self, expr: &Expr) -> Type {
        let ty = self.infer_inner(expr);
        self.expr_types.insert(expr.id.raw(), ty.clone());
        if !self.piped_operands.is_empty()
            && self.piped_operands.contains_key(&expr.id.raw())
            && matches!(self.zonk(&ty), Type::Fn(params, _) if !params.is_empty())
        {
            self.piped_operands.insert(expr.id.raw(), true);
            return Type::Unknown;
        }
        ty
    }

    fn infer_inner(&mut self, expr: &Expr) -> Type {
        match &expr.kind {
            ExprKind::Number(_) => Type::Float,
            ExprKind::Tuple(items) => {
                Type::Tuple(items.iter().map(|item| self.infer(item)).collect())
            }
            ExprKind::String(_) => Type::String,
            ExprKind::InterpolatedString(parts) => {
                for part in parts {
                    if let StringPart::Expr(part) = part {
                        self.infer(part);
                    }
                }
                Type::String
            }
            ExprKind::Bool(_) => Type::Bool,
            ExprKind::Local { binding, .. } => self
                .locals
                .get(&binding.0)
                .cloned()
                .unwrap_or(Type::Unknown),
            ExprKind::Global(name) => match self.schemes.get(name).cloned() {
                Some(scheme) => self.instantiate(&scheme),
                // Same dependency group: monomorphic placeholder (the HM
                // letrec rule).
                None => self.globals.get(name).cloned().unwrap_or(Type::Unknown),
            },
            // An interface (`.funi`) signature is authoritative when present
            // (the injected `Random` module types its builtins this way);
            // otherwise a builtin's own scheme applies. An external neither
            // declares is the gradual seam (`Unknown` — a HOST's module set
            // is embedding-specific and may grow at runtime), EXCEPT in a
            // BUILTIN namespace, whose member set is closed and identical
            // everywhere Functor Lang runs: there an unknown member is a typo
            // the checker must catch (it would only fail at `run`).
            ExprKind::External(path) => match self.signatures.get(&path.join(".")).cloned() {
                Some(scheme) => self.instantiate(&scheme),
                None => match builtin(path) {
                    Some(b) => {
                        let sig = builtin_signature(b);
                        let mut vars = Vec::new();
                        free_vars_of(&sig, &mut vars);
                        self.instantiate(&Scheme { vars, ty: sig })
                    }
                    None => {
                        if let Some(message) = unknown_builtin_member(path) {
                            self.diag(Code::NameUnknownMember, expr.span, message);
                        }
                        Type::Unknown
                    }
                },
            },
            // A record literal resolves NOMINALLY, F#-style (B7, user
            // decision): the unique declared type with exactly this field
            // set. No match → anonymous record data, still gradual
            // (Unknown); several matches → ambiguous, ask for an
            // annotation. (`expect` handles annotated positions with
            // tailored diagnostics before this is reached.)
            ExprKind::Record(fields) => {
                let mut names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
                names.sort_unstable();
                let matches: Vec<String> = self
                    .records
                    .iter()
                    .filter(|(name, _)| self.literal_candidate(name))
                    .filter(|(_, (_, decl))| {
                        let mut declared: Vec<&str> =
                            decl.iter().map(|(n, _)| n.as_str()).collect();
                        declared.sort_unstable();
                        declared == names
                    })
                    .map(|(name, _)| name.clone())
                    .collect();
                match matches.as_slice() {
                    [name] => {
                        let name = name.clone();
                        // Generic declarations get fresh arguments, solved
                        // by the literal's field types (Pair<Float, String>
                        // from { first: 1.0, second: "s" }).
                        let params = self.records.get(&name).map(|(p, _)| *p).unwrap_or(0);
                        let args: Vec<Type> = (0..params).map(|_| self.fresh()).collect();
                        self.check_record_literal(fields, &name, &args, expr.span);
                        Type::Record(name, args)
                    }
                    [] => {
                        for field in fields {
                            self.infer(&field.value);
                        }
                        Type::Unknown
                    }
                    several => {
                        let mut several: Vec<&str> = several.iter().map(|s| s.as_str()).collect();
                        several.sort_unstable();
                        self.diag(
                            Code::Ambiguous,
                            expr.span,
                            format!(
                                "ambiguous record literal: fields match {} — annotate which one is meant",
                                several.join(" and ")
                            ),
                        );
                        for field in fields {
                            self.infer(&field.value);
                        }
                        Type::Unknown
                    }
                }
            }
            ExprKind::List(items) => {
                // One element type, unified across all items — mixed lists
                // are now real errors (inference with teeth).
                let elem = self.fresh();
                for item in items {
                    let ty = self.infer(item);
                    self.unify(&ty, &elem, item.span, "list element");
                }
                Type::List(Box::new(elem))
            }
            ExprKind::ListCons { items, tail } => {
                let elem = self.fresh();
                for item in items {
                    let ty = self.infer(item);
                    self.unify(&ty, &elem, item.span, "list element");
                }
                let tail_ty = self.infer(tail);
                self.unify(
                    &tail_ty,
                    &Type::List(Box::new(elem.clone())),
                    tail.span,
                    "`..` tail",
                );
                Type::List(Box::new(elem))
            }
            ExprKind::RecordUpdate { base, fields } => {
                let base_ty = self.infer(base);
                let base_ty = self.record_operand(&base_ty, base.span);
                match &base_ty {
                    Type::Record(name, targs) => {
                        let name = name.clone();
                        let targs = targs.clone();
                        for field in fields {
                            let decl_ty = self
                                .records
                                .get(&name)
                                .and_then(|(_, decl)| decl.iter().find(|(n, _)| n == &field.name))
                                .map(|(_, ty)| subst_params(ty, &targs));
                            match decl_ty {
                                Some(ty) => {
                                    let what = format!("field `{}` of `{name}`", field.name);
                                    self.expect(&field.value, &ty, &what);
                                }
                                None => {
                                    self.diag(
                                        Code::UnknownField,
                                        field.span,
                                        format!("`{name}` has no field `{}`", field.name),
                                    );
                                    self.infer(&field.value);
                                }
                            }
                        }
                        base_ty
                    }
                    Type::Unknown | Type::Var(_) => {
                        for field in fields {
                            self.infer(&field.value);
                        }
                        Type::Unknown
                    }
                    other => {
                        self.diag(Code::TypeMismatch, base.span, format!("`with` update on {other}, not a record"));
                        for field in fields {
                            self.infer(&field.value);
                        }
                        Type::Unknown
                    }
                }
            }
            ExprKind::LocalMut { binding, .. } => self
                .locals
                .get(&binding.0)
                .cloned()
                .unwrap_or(Type::Unknown),
            ExprKind::Let {
                binding,
                name,
                ty,
                value,
                body,
                ..
            } => {
                let value_ty = match ty {
                    // An annotated let-in binding: check the value against it
                    // (flows in, checks literals), then the binder has that
                    // type.
                    Some(annot) => {
                        let expected = self.resolve_type(annot, true);
                        self.expect(value, &expected, &format!("`{name}`"));
                        expected
                    }
                    None => self.infer(value),
                };
                self.locals.insert(binding.0, value_ty);
                self.infer(body)
            }
            ExprKind::Assign {
                binding,
                name,
                value,
                rest,
            } => {
                // The slot's type is fixed by its initializer: a `mut Float`
                // stays a Float across assignments.
                let slot_ty = self
                    .locals
                    .get(&binding.0)
                    .cloned()
                    .unwrap_or(Type::Unknown);
                let what = format!("assignment to `{name}`");
                self.expect(value, &slot_ty, &what);
                self.infer(rest)
            }
            ExprKind::FieldAccess { object, field } => {
                let object_ty = self.infer(object);
                let object_ty = self.record_operand(&object_ty, object.span);
                match &object_ty {
                    Type::Record(name, targs) => {
                        let field_ty = self
                            .records
                            .get(name)
                            .and_then(|(_, decl)| decl.iter().find(|(n, _)| n == field))
                            .map(|(_, ty)| subst_params(ty, targs));
                        match field_ty {
                            Some(ty) => ty,
                            None => {
                                self.diag(Code::UnknownField, expr.span, format!("`{name}` has no field `{field}`"));
                                Type::Unknown
                            }
                        }
                    }
                    // No row polymorphism: an unsolved object stays
                    // gradual rather than guessing a nominal type.
                    Type::Unknown | Type::Var(_) => Type::Unknown,
                    other => {
                        self.diag(Code::TypeMismatch, expr.span, format!("`.{field}` on {other}, not a record"));
                        Type::Unknown
                    }
                }
            }
            ExprKind::Lambda { params, ret, body } => {
                let param_tys: Vec<Type> = params
                    .iter()
                    .map(|p| self.resolve_annotation(p.ty.as_ref(), true))
                    .collect();
                for (param, ty) in params.iter().zip(&param_tys) {
                    self.locals.insert(param.binding.0, ty.clone());
                }
                let annotated = ret.is_some();
                let ret_ty = self.resolve_annotation(ret.as_ref(), true);
                if annotated {
                    // expect() keeps the tailored record/list/tuple literal
                    // diagnostics for annotated returns.
                    self.expect(body, &ret_ty, "return value");
                } else {
                    let body_ty = self.infer(body);
                    self.unify(&body_ty, &ret_ty, body.span, "return value");
                }
                Type::Fn(param_tys, Box::new(ret_ty))
            }
            ExprKind::Contract { body, .. } => {
                let result = self.infer(body);
                self.check_clauses(expr, result.clone());
                result
            }
            ExprKind::Call { callee, args } => {
                let into_operator = piped_operand(callee, args);
                if let Some((operand, _)) = into_operator {
                    self.piped_operands.insert(operand.id.raw(), false);
                }
                let callee_ty = self.infer(callee);
                if let Some((operand, symbol)) = into_operator {
                    if self.piped_operands.remove(&operand.id.raw()) == Some(true) {
                        self.diag(Code::NeedsParentheses, expr.span, needs_parentheses(operand, symbol));
                        for arg in args {
                            self.infer(arg);
                        }
                        return Type::Unknown;
                    }
                }
                // Constructors apply FULLY: `Rect(1.0)` on a two-field ctor is
                // an arity error here, not a partial (the interpreter refuses
                // it too, for calls that reach it through a gradual seam).
                if let ExprKind::Ctor { name, arity } = &callee.kind {
                    if args.len() != *arity {
                        self.diag(
                            Code::Arity,
                            expr.span,
                            crate::eval::ctor_arity_message(name, *arity, args.len(), None),
                        );
                        for arg in args {
                            self.infer(arg);
                        }
                        // Recover as the gradual seam so one wrong count is one
                        // diagnostic: neither the variant type (which would add
                        // a mismatch wherever the call is consumed) nor a
                        // partial function type.
                        return Type::Unknown;
                    }
                }
                match callee_ty {
                    // Currying: a call may supply FEWER args (partial
                    // application → a function of the remaining params), an
                    // EXACT count (→ the return type), or MORE (over-
                    // application → apply the leftover to the result, which
                    // must itself be a function).
                    Type::Fn(params, ret) => {
                        // Check every arg that pairs with a declared param.
                        for (i, (arg, param_ty)) in
                            args.iter().zip(params.iter()).enumerate()
                        {
                            let what = format!("argument {} of `{}`", i + 1, callee_label(callee));
                            self.expect(arg, param_ty, &what);
                        }
                        self.check_map_key_domain(callee, args, &params);
                        match args.len().cmp(&params.len()) {
                            std::cmp::Ordering::Equal => *ret,
                            // Under-applied: the value is a function of the
                            // params not yet supplied. Record its provenance so
                            // that IF this partial later flows into a concrete
                            // non-function position, the mismatch can name the
                            // forgotten argument(s) instead of a generic
                            // "expected X, got function" (see
                            // `report_forgotten_arg`).
                            std::cmp::Ordering::Less => {
                                let names = self.callee_param_names(callee);
                                let missing = params[args.len()..]
                                    .iter()
                                    .enumerate()
                                    .map(|(i, ty)| {
                                        let name = names
                                            .as_ref()
                                            .and_then(|ns| ns.get(args.len() + i))
                                            .cloned();
                                        (name, ty.clone())
                                    })
                                    .collect();
                                let info = PartialApp {
                                    label: callee_label(callee),
                                    applied: args.len(),
                                    total: params.len(),
                                    missing,
                                };
                                // Host functions don't curry: the interpreter
                                // calls them with whatever they are given, so
                                // `Scene.lit(red)` would only fail in `draw`.
                                if matches!(&callee.kind, ExprKind::External(path) if builtin(path).is_none())
                                    && !self.piped_operands.contains_key(&expr.id.raw())
                                {
                                    let message = format!(
                                        "{}. Engine functions take every argument at once: add \
the rest, or wrap the call in a lambda to supply them later",
                                        self.under_applied(&info)
                                    );
                                    self.diag(Code::Arity, expr.span, message);
                                    return Type::Unknown;
                                }
                                self.partials.insert(expr.id.raw(), info);
                                Type::Fn(params[args.len()..].to_vec(), ret)
                            }
                            // Over-applied: saturate, then apply the surplus
                            // args to the result type via a synthetic curried
                            // call — the result must itself be a function.
                            std::cmp::Ordering::Greater => {
                                self.over_apply(callee, args, params.len(), *ret, expr.span)
                            }
                        }
                    }
                    Type::Var(_) => {
                        let arg_tys: Vec<Type> = args.iter().map(|arg| self.infer(arg)).collect();
                        let ret = self.fresh();
                        let wanted = Type::Fn(arg_tys, Box::new(ret.clone()));
                        let what = format!("call of `{}`", callee_label(callee));
                        self.unify(&callee_ty, &wanted, expr.span, &what);
                        ret
                    }
                    Type::Unknown => {
                        for arg in args {
                            self.infer(arg);
                        }
                        Type::Unknown
                    }
                    other => {
                        self.diag(Code::NotCallable, expr.span, format!("cannot call {other}, not a function"));
                        for arg in args {
                            self.infer(arg);
                        }
                        Type::Unknown
                    }
                }
            }
            ExprKind::Binary { .. } => {
                // Left-assoc chains nest down the lhs with no parser depth
                // guard — walk the spine iteratively, like lower and eval.
                let mut spine = Vec::new();
                let mut leaf = expr;
                while let ExprKind::Binary { op, lhs, rhs } = &leaf.kind {
                    spine.push((*op, rhs.as_ref(), leaf.span, leaf.id));
                    leaf = lhs;
                }
                let mut acc = self.infer(leaf);
                let mut acc_span = leaf.span;
                for (op, rhs, node_span, node_id) in spine.into_iter().rev() {
                    let rhs_ty = self.infer(rhs);
                    acc = self.binary(op, &acc, acc_span, &rhs_ty, rhs.span, node_span);
                    acc_span = node_span;
                    // Spine nodes never pass through the recording `infer`
                    // wrapper (the walk is iterative) — record each here.
                    self.expr_types.insert(node_id.raw(), acc.clone());
                }
                acc
            }
            ExprKind::Logical { .. } => {
                // Left-assoc chains nest down the lhs with no parser depth
                // guard — walk the spine iteratively, like the Binary arm.
                // Every operand (and every node) is Bool.
                let mut spine = Vec::new();
                let mut leaf = expr;
                while let ExprKind::Logical { lhs, rhs, .. } = &leaf.kind {
                    spine.push((rhs.as_ref(), leaf.id));
                    leaf = lhs;
                }
                let leaf_ty = self.infer(leaf);
                self.require_bool(&leaf_ty, leaf.span, "`&&`/`||`");
                for (rhs, node_id) in spine.into_iter().rev() {
                    let rhs_ty = self.infer(rhs);
                    self.require_bool(&rhs_ty, rhs.span, "`&&`/`||`");
                    // Spine nodes never pass through the recording `infer`
                    // wrapper (the walk is iterative) — record each here.
                    self.expr_types.insert(node_id.raw(), Type::Bool);
                }
                Type::Bool
            }
            ExprKind::Neg(inner) => {
                let ty = self.infer(inner);
                self.negation(&ty, inner.span)
            }
            ExprKind::Not(inner) => {
                let ty = self.infer(inner);
                self.require_bool(&ty, inner.span, "`not`");
                Type::Bool
            }
            // `if cond then a else b` — every condition is bool, and every
            // branch (all the `then`s plus the final `else`) unifies to one
            // type, exactly like `match` arms (via `join_arms`, so the bare-
            // model/effect-seam lift applies here too). `else if` chains nest
            // down `else_branch`; walk the spine iteratively so a long chain
            // (which the parser builds with no depth cost) can't overflow.
            ExprKind::If { .. } => {
                // Collect the spine in source order: each link is its `if`
                // node id + its `then` type; `leaf` is the final (non-`if`)
                // else. Conditions are all bool.
                let mut links = Vec::new();
                let mut leaf = expr;
                while let ExprKind::If {
                    cond,
                    then_branch,
                    else_branch,
                } = &leaf.kind
                {
                    let cond_ty = self.infer(cond);
                    self.require_cond_bool(&cond_ty, cond.span);
                    links.push((leaf.id, self.infer(then_branch), then_branch.span));
                    leaf = else_branch;
                }
                // Fold from the innermost link outward: each `if` node's type
                // is the join of its own `then` with the accumulated else
                // suffix. Record it here — spine nodes bypass the `infer`
                // wrapper (the walk is iterative), and a nested `if` keeps its
                // OWN suffix type, not the outer chain's.
                let mut acc = self.infer(leaf);
                for (node_id, then_ty, then_span) in links.into_iter().rev() {
                    // `then` first so the diagnostic reads "<then> and <else>".
                    acc = self.join_arms(then_ty, acc, then_span, "`if` branches");
                    self.expr_types.insert(node_id.raw(), acc.clone());
                }
                acc
            }
            // A constructor reference: nullary is the variant value itself,
            // parameterful is a function from its declared field types.
            ExprKind::Ctor { name, .. } => match self.ctors.get(name).cloned() {
                Some((type_name, params, fields)) => {
                    // Fresh arguments per USE — `Full(1.0)` and `Full("s")`
                    // coexist as Box<Float> and Box<String>.
                    let args: Vec<Type> = (0..params).map(|_| self.fresh()).collect();
                    if fields.is_empty() {
                        Type::Variant(type_name, args)
                    } else {
                        let fields = fields.iter().map(|f| subst_params(f, &args)).collect();
                        Type::Fn(fields, Box::new(Type::Variant(type_name, args)))
                    }
                }
                // Unreachable (lowering rejects unknown constructors) —
                // stay gradual rather than panic.
                None => Type::Unknown,
            },
            ExprKind::Match { scrutinee, arms } => self.check_match(expr, scrutinee, arms),
        }
    }

    /// Check a `match` (see the module doc): pattern compatibility against
    /// the scrutinee's type, pattern-variable binding types, exhaustiveness
    /// where the scrutinee's type is known, and the arm-result join.
    fn check_match(&mut self, expr: &Expr, scrutinee: &Expr, arms: &[MatchArm]) -> Type {
        let scrutinee_ty = self.infer(scrutinee);
        let scrutinee_ty = self.zonk(&scrutinee_ty);
        let mut has_catch_all = false;
        let mut saw_true = false;
        let mut saw_false = false;
        let mut covered_ctors: Vec<&str> = Vec::new();
        // List coverage: exact-length patterns (`[a, b]` → 2) and min-length
        // tail patterns (`[h, ..t]` → 1, matches len >= 1).
        let mut list_exact: Vec<usize> = Vec::new();
        let mut list_tail_mins: Vec<usize> = Vec::new();
        let mut result: Option<Type> = None;
        // Enclosing-match context for the greedy-arm hint (see
        // `match_scrutinees`); popped below, after the arms are checked. The
        // ctor names THIS match already has arms for come along: an arm it
        // still has was not stolen from it. [BOTH engines — review]
        let own_ctors: HashSet<String> = arms
            .iter()
            .filter_map(|arm| match &arm.pattern.kind {
                PatternKind::Ctor { name, .. } => Some(name.clone()),
                _ => None,
            })
            .collect();
        self.match_scrutinees.push((scrutinee_ty.clone(), own_ctors));
        for arm in arms {
            // Arms after a catch-all are unreachable at runtime — they are
            // still CHECKED (garbage draws diagnostics) but must not
            // CONSTRAIN the scrutinee (an unreachable `"s"` arm must not
            // pin an inferred scrutinee to String). [Codex M — B7 review]
            self.check_pattern_constraining(&arm.pattern, &scrutinee_ty, !has_catch_all);
            match &arm.pattern.kind {
                PatternKind::Wildcard | PatternKind::Var { .. } => has_catch_all = true,
                PatternKind::List { items, tail } => {
                    if tail.is_some() {
                        list_tail_mins.push(items.len());
                    } else {
                        list_exact.push(items.len());
                    }
                }
                // A tuple arm catches every tuple of its arity only when all
                // its sub-patterns are irrefutable (names/`_`); a literal
                // sub-pattern (`("Enter", true)`) makes it refutable, so it no
                // longer counts as a catch-all. And the arity must be able to
                // match the scrutinee (a mismatch is diagnosed in
                // check_pattern; it must not also count as exhaustive).
                PatternKind::Tuple(args) if args.iter().all(sub_pattern_irrefutable) => {
                    match &self.zonk(&scrutinee_ty) {
                        Type::Tuple(elems) if elems.len() != args.len() => {}
                        _ => has_catch_all = true,
                    }
                }
                PatternKind::Tuple(_) => {}
                // A ctor arm fully covers that constructor only when all its
                // sub-patterns are irrefutable; `Circle(0.0)` matches some
                // `Circle`s, not all, so it doesn't count toward coverage.
                PatternKind::Ctor { name, args } if args.iter().all(sub_pattern_irrefutable) => {
                    covered_ctors.push(name)
                }
                PatternKind::Ctor { .. } => {}
                PatternKind::Bool(true) => saw_true = true,
                PatternKind::Bool(false) => saw_false = true,
                PatternKind::Number(_) | PatternKind::String(_) => {}
            }
            // Arms UNIFY into one result type — a var arm is constrained by
            // its siblings instead of collapsing the match to Unknown.
            // [BOTH engines — B7 review]
            let body_ty = self.infer(&arm.body);
            result = Some(match result {
                None => body_ty,
                Some(prev) => self.join_arms(prev, body_ty, arm.body.span, "match arms"),
            });
        }
        self.match_scrutinees.pop();
        // Exhaustiveness fires only where the scrutinee's type is known —
        // RE-ZONKED: the arms' patterns may have just SOLVED it (the
        // stale-zonk hole both engines found: an inferred-scrutinee match
        // silently skipped exhaustiveness). [BOTH engines, High]
        let scrutinee_ty = self.zonk(&scrutinee_ty);
        if !has_catch_all {
            match &scrutinee_ty {
                Type::Variant(name, _) => {
                    let missing: Vec<String> = self
                        .variants
                        .get(name)
                        .map(|(_, declared)| {
                            declared
                                .iter()
                                .filter(|c| !covered_ctors.contains(&c.as_str()))
                                .map(|c| format!("`{c}`"))
                                .collect()
                        })
                        .unwrap_or_default();
                    if !missing.is_empty() {
                        self.diag(
                            Code::NonExhaustive,
                            expr.span,
                            format!(
                                "match on `{name}` is not exhaustive: missing {}",
                                missing.join(", ")
                            ),
                        );
                    }
                }
                Type::Bool => {
                    if !(saw_true && saw_false) {
                        let missing = match (saw_true, saw_false) {
                            (false, true) => "`true`",
                            (true, false) => "`false`",
                            _ => "`true`, `false`",
                        };
                        self.diag(
                            Code::NonExhaustive,
                            expr.span,
                            format!("match on bool is not exhaustive: missing {missing}"),
                        );
                    }
                }
                // Literal patterns can never cover all numbers or strings.
                Type::Float | Type::String => {
                    self.diag(
                        Code::NonExhaustive,
                        expr.span,
                        format!(
                            "match on {scrutinee_ty} is not exhaustive: literal patterns need \
a catch-all arm (`_` or a name)"
                        ),
                    );
                }
                // A list match is exhaustive iff SOME `[x1..xn, ..t]`
                // pattern bounds the tail (covering len >= n) AND every
                // shorter length 0..n is covered by an exact pattern (or a
                // shorter tail pattern). `[]` + `[h, ..t]` is the canonical
                // exhaustive recursion.
                Type::List(_) => {
                    let covered = list_tail_mins.iter().min().is_some_and(|&min| {
                        (0..min).all(|len| {
                            list_exact.contains(&len) || list_tail_mins.iter().any(|&m| m <= len)
                        })
                    });
                    if !covered {
                        self.diag(
                            Code::NonExhaustive,
                            expr.span,
                            format!(
                                "match on {scrutinee_ty} is not exhaustive: add `[..rest]`, a catch-all (`_`), or arms covering the remaining lengths"
                            ),
                        );
                    }
                }
                // A known product left uncovered. Either no arm matches the
                // arity at all, or some do but are all refutable (a literal
                // sub-pattern) with no catch-all — distinguish the two so the
                // message fits the feature's primary use (input mapping).
                Type::Tuple(elems) => {
                    let arity_matched = arms.iter().any(|arm| {
                        matches!(&arm.pattern.kind, PatternKind::Tuple(args) if args.len() == elems.len())
                    });
                    let detail = if arity_matched {
                        "its arms are refutable — add a catch-all (`_` or a name)".to_string()
                    } else {
                        format!("no arm matches a {}-element tuple", elems.len())
                    };
                    self.diag(
                        Code::NonExhaustive,
                        expr.span,
                        format!("match on {scrutinee_ty} is not exhaustive: {detail}"),
                    );
                }
                // Unknown stays gradual; List/Record/Fn scrutinees already
                // drew per-pattern compatibility diagnostics above.
                _ => {}
            }
        }
        result.unwrap_or(Type::Unknown)
    }

    /// Join two match arms' types. Plain unification, with ONE contract
    /// lift first: the B6 producer treats a bare model as
    /// `(model, Effect.none())`, so an arm returning `m` beside an arm
    /// returning `(m, effect)` joins as the PAIR — otherwise the unifier
    /// is asked for the infinite type `'a = 'a * Effect` and every
    /// effect-returning game fails `functor build`. The lift keys on the
    /// pair's second element being the effect seam — `Unknown` under plain
    /// `functor_lang` (no prelude, effects are gradual externals) or the host prelude's
    /// opaque `Effect` type under the runner — so real tuple mismatches
    /// (`(m, 1.0)` vs `m`) still error.
    /// Unify two branch types into one, lifting a bare model to `(model,
    /// Effect)` at the effect seam (the entry-point rule). `noun` names the
    /// two things being joined for the diagnostic — "match arms" or "`if`
    /// branches" — so both conditional forms share this logic.
    fn join_arms(&mut self, prev: Type, body: Type, span: Span, noun: &str) -> Type {
        let (p, b) = (self.zonk(&prev), self.zonk(&body));
        for (pair, bare) in [(&p, &b), (&b, &p)] {
            if let Type::Tuple(items) = pair {
                if items.len() == 2
                    && is_effect_seam(&items[1])
                    && !matches!(bare, Type::Tuple(_))
                    && self.unify_rec(bare, &items[0], span, "match arm")
                {
                    return Type::Tuple(vec![self.zonk(&items[0]), items[1].clone()]);
                }
            }
        }
        if !self.unify_rec(&p, &b, span, "match arm") {
            let (prev_n, body_n) = self.normalize_pair(&p, &b);
            self.diag(
                Code::TypeMismatch,
                span,
                format!("{noun} have incompatible types {prev_n} and {body_n}"),
            );
            Type::Unknown
        } else {
            self.zonk(&p)
        }
    }

    /// The greedy-arm hint for a ctor pattern `name` that belongs to
    /// `type_name` while the match it sits in scrutinizes something else.
    /// When an ENCLOSING match scrutinizes `type_name` and has NO arm for
    /// `name`, the arm was almost certainly meant for that outer match and
    /// was swallowed by a nested `match` in the arm above it (arm bodies are
    /// full expressions). Empty otherwise — an ordinary wrong-constructor
    /// mistake, including one inside a properly parenthesized inner match
    /// whose outer already handles `name`, reads unchanged. [BOTH engines]
    fn greedy_arm_hint(&self, name: &str, type_name: &str) -> String {
        // The LAST entry is the match being checked right now; only the ones
        // enclosing it can have had an arm stolen.
        let enclosing = self.match_scrutinees.split_last().map(|(_, rest)| rest);
        let stolen = enclosing.is_some_and(|entries| {
            entries.iter().any(|(ty, arm_ctors)| {
                !arm_ctors.contains(name)
                    && matches!(self.zonk(ty), Type::Variant(n, _) if n == type_name)
            })
        });
        if stolen {
            format!(
                " — did you mean to parenthesize the inner `match`? arm bodies are full \
expressions, so a nested `match` swallows the arms that follow it (this one reads as an arm of \
the inner match, not of the `{type_name}` match around it)"
            )
        } else {
            String::new()
        }
    }

    /// Check one pattern against the scrutinee's type and record its
    /// variables' binding types (a bare variable binds the scrutinee's type;
    /// constructor sub-patterns bind the declared field types).
    fn check_pattern(&mut self, pattern: &Pattern, scrutinee: &Type) {
        self.check_pattern_constraining(pattern, scrutinee, true);
    }

    fn check_pattern_constraining(&mut self, pattern: &Pattern, scrutinee: &Type, constrain: bool) {
        let scrutinee = &self.zonk(scrutinee);
        // A variable scrutinee is CONSTRAINED by the pattern: a ctor pattern
        // makes it the owning variant type, a tuple pattern a product of
        // fresh elements, a literal its primitive — then check proceeds with
        // the solved structure. (Unreachable arms pass constrain: false —
        // they are checked but must not solve the scrutinee.)
        if let Type::Var(_) = scrutinee {
            if !constrain {
                // Bind this arm's variables gradually and stop.
                pattern_var_bindings(pattern, &mut |binding| {
                    self.locals.insert(binding, Type::Unknown);
                });
                return;
            }
            let ctor_info = match &pattern.kind {
                PatternKind::Ctor { name, .. } => self.ctors.get(name).cloned(),
                _ => None,
            };
            let constrained: Option<Type> = match &pattern.kind {
                PatternKind::Ctor { .. } => ctor_info.map(|(type_name, params, _)| {
                    let targs = (0..params).map(|_| self.fresh()).collect();
                    Type::Variant(type_name, targs)
                }),
                PatternKind::Tuple(args) => {
                    Some(Type::Tuple((0..args.len()).map(|_| self.fresh()).collect()))
                }
                PatternKind::List { .. } => Some(Type::List(Box::new(self.fresh()))),
                PatternKind::Number(_) => Some(Type::Float),
                PatternKind::Bool(_) => Some(Type::Bool),
                PatternKind::String(_) => Some(Type::String),
                PatternKind::Wildcard | PatternKind::Var { .. } => None,
            };
            if let Some(constrained) = constrained {
                self.unify(scrutinee, &constrained, pattern.span, "match pattern");
                return self.check_pattern(pattern, &constrained);
            }
        }
        match &pattern.kind {
            PatternKind::Wildcard => {}
            PatternKind::Var { binding, .. } => {
                self.locals.insert(binding.0, scrutinee.clone());
            }
            PatternKind::Tuple(args) => match scrutinee {
                Type::Tuple(elems) => {
                    if elems.len() != args.len() {
                        self.diag(
                            Code::ImpossiblePattern,
                            pattern.span,
                            format!(
                                "this pattern names {} element(s), but the matched \
value is {scrutinee} — it can never match",
                                args.len()
                            ),
                        );
                    }
                    for (arg, elem) in args.iter().zip(elems.iter()) {
                        self.check_pattern_constraining(arg, elem, constrain);
                    }
                }
                Type::Unknown => {
                    for arg in args {
                        self.check_pattern(arg, &Type::Unknown);
                    }
                }
                other => {
                    self.diag(
                        Code::ImpossiblePattern,
                        pattern.span,
                        format!("a tuple pattern cannot match {other} — it can never match"),
                    );
                    for arg in args {
                        self.check_pattern(arg, &Type::Unknown);
                    }
                }
            },
            PatternKind::List { items, tail } => {
                // Element type from the scrutinee (List<elem>); each item and
                // the tail check against it (tail binds List<elem>).
                let elem = match scrutinee {
                    Type::List(elem) => (**elem).clone(),
                    Type::Unknown | Type::Var(_) => Type::Unknown,
                    other => {
                        self.diag(
                            Code::ImpossiblePattern,
                            pattern.span,
                            format!("a list pattern cannot match {other} — it can never match"),
                        );
                        Type::Unknown
                    }
                };
                for item in items {
                    self.check_pattern(item, &elem);
                }
                if let Some(tail) = tail {
                    self.check_pattern(tail, &Type::List(Box::new(elem)));
                }
            }
            PatternKind::Ctor { name, args } => match self.ctors.get(name).cloned() {
                Some((type_name, _, field_tys)) => {
                    let mut field_tys = field_tys;
                    match scrutinee {
                        Type::Variant(s, _) if *s != type_name => {
                            let hint = self.greedy_arm_hint(name, &type_name);
                            self.diag(
                                Code::ImpossiblePattern,
                                pattern.span,
                                format!("`{name}` is not a constructor of `{s}`{hint}"),
                            );
                        }
                        Type::Variant(_, targs) => {
                            // The scrutinee's arguments give the pattern's
                            // field types (Full(v) on Box<Float> binds
                            // v: Float).
                            field_tys = field_tys.iter().map(|f| subst_params(f, targs)).collect();
                        }
                        Type::Unknown => {}
                        other => {
                            self.diag(
                                Code::ImpossiblePattern,
                                pattern.span,
                                format!(
                                    "pattern `{name}` matches `{type_name}`, but the scrutinee \
is {other}"
                                ),
                            );
                        }
                    }
                    // Lowering fixed the pattern's arity to the declaration.
                    for (sub, field_ty) in args.iter().zip(&field_tys) {
                        self.check_pattern_constraining(sub, field_ty, constrain);
                    }
                }
                // Unreachable (lowering rejects unknown constructors) —
                // stay gradual rather than panic.
                None => {
                    for sub in args {
                        self.check_pattern(sub, &Type::Unknown);
                    }
                }
            },
            PatternKind::Number(_) => self.literal_pattern(scrutinee, Type::Float, pattern.span),
            PatternKind::Bool(_) => self.literal_pattern(scrutinee, Type::Bool, pattern.span),
            PatternKind::String(_) => self.literal_pattern(scrutinee, Type::String, pattern.span),
        }
    }

    fn literal_pattern(&mut self, scrutinee: &Type, literal: Type, span: Span) {
        if !compatible(scrutinee, &literal) {
            self.diag(
                Code::ImpossiblePattern,
                span,
                format!("pattern matches {literal}, but the scrutinee is {scrutinee}"),
            );
        }
    }

    fn binary(
        &mut self,
        op: BinOp,
        lhs: &Type,
        lhs_span: Span,
        rhs: &Type,
        rhs_span: Span,
        node_span: Span,
    ) -> Type {
        match op {
            // Ordering goes through the SAME ad-hoc overloading arithmetic
            // does: a brand that declares `<` claims all four (`>` is `<`
            // swapped; `<=` and `>=` are the negations), and everything else
            // is float arithmetic/ordering exactly as before.
            BinOp::Add
            | BinOp::Sub
            | BinOp::Mul
            | BinOp::Div
            | BinOp::Lt
            | BinOp::Gt
            | BinOp::Le
            | BinOp::Ge => self.arithmetic(op, lhs, lhs_span, rhs, rhs_span, node_span),
            // `==` is an error only where the runtime outcome is certain:
            // comparing functions always fails at runtime, and operands whose
            // known types cannot be equal always yield `false`. Runtime
            // equality is STRUCTURAL, so two same-shaped nominal record types
            // may legitimately compare — only differing declared shapes are
            // errors. `!=` is the exact negation, so it shares every rule
            // here; only the diagnostics' operator and certain verdict differ.
            BinOp::Eq | BinOp::Ne => {
                let sym = op.symbol();
                let certain = if matches!(op, BinOp::Ne) {
                    "always true"
                } else {
                    "always false"
                };
                let (lhs, rhs) = (&self.zonk(lhs), &self.zonk(rhs));
                // A known function on EITHER side is a certain runtime error
                // regardless of the other side — check before variables get
                // a chance to unify with it.
                if contains_fn(lhs) || contains_fn(rhs) {
                    self.diag(
                        Code::NotComparable,
                        node_span,
                        format!("functions cannot be compared with `{sym}`"),
                    );
                    return Type::Bool;
                }
                // Otherwise equality constrains unsolved sides together —
                // vars at ANY depth, not just top level (`(x, 1.0) ==
                // (1.0, 1.0)` must pin x). [Codex H — B7 review]
                let mut vars = Vec::new();
                free_vars_of(lhs, &mut vars);
                free_vars_of(rhs, &mut vars);
                if !vars.is_empty() {
                    if !self.unify(lhs, rhs, node_span, &format!("`{sym}` operands")) {
                        // Two types that differ: the code of the check below.
                        self.diags.last_mut().expect("unify reports").code = Code::NotComparable;
                    }
                    // Whether the settled type is an OPAQUE engine value is
                    // not knowable yet, so that verdict alone is deferred
                    // (inference is not — equality answers `bool` either way).
                    self.pending_eq.push((op, lhs.clone(), node_span));
                    return Type::Bool;
                }
                // An engine value has no structural equality — the runtime
                // refuses it — so `myScene == other` is an error HERE. One
                // report per node: both operands are usually the same type.
                if self.opaque_engine_type(lhs).is_none() {
                    self.reject_host_equality(op, rhs, node_span);
                } else {
                    self.reject_host_equality(op, lhs, node_span);
                }
                match (lhs, rhs) {
                    // One known function operand is enough: the runtime
                    // rejects `==` whenever EITHER side is a function
                    // (closure, builtin, or unapplied constructor), so the
                    // other operand's type — even Unknown — cannot save it.
                    // Runtime equality recurses, so a tuple with a known
                    // function ELEMENT is just as certain to error.
                    _ if contains_fn(lhs) || contains_fn(rhs) => {
                        self.diag(
                            Code::NotComparable,
                            node_span,
                            format!("functions cannot be compared with `{sym}`"),
                        );
                    }
                    (Type::Record(x, xargs), Type::Record(y, yargs)) => {
                        // Same declaration, incompatible arguments: the
                        // substituted fields cannot be equal — certainly
                        // false. [Codex H — generics review]
                        if x == y
                            && (xargs.len() != yargs.len()
                                || xargs.iter().zip(yargs).any(|(a, b)| !compatible(a, b)))
                        {
                            self.diag(
                                Code::NotComparable,
                                node_span,
                                format!(
                                    "`{sym}` compares records with different shapes \
                                     ({lhs} and {rhs}) — {certain}"
                                ),
                            );
                        }
                        if x != y && !self.same_record_shape(x, xargs, y, yargs) {
                            self.diag(
                                Code::NotComparable,
                                node_span,
                                format!(
                                    "`{sym}` compares records with different shapes \
                                     ({x} and {y}) — {certain}"
                                ),
                            );
                        }
                    }
                    _ => {
                        if !compatible(lhs, rhs) {
                            self.diag(
                                Code::NotComparable,
                                node_span,
                                format!(
                                    "`{sym}` compares different types {lhs} and {rhs} ({certain})"
                                ),
                            );
                        }
                    }
                }
                Type::Bool
            }
        }
    }

    /// Whether two declared record types have the same field-name set with
    /// pairwise-compatible types — i.e. their values can be structurally
    /// equal at runtime.
    /// Compare two record types' SUBSTITUTED field shapes — raw declaration
    /// fields hold parameter placeholders whose `compatible` is trivially
    /// true, hiding concrete disagreements. [Codex H — generics review]
    fn same_record_shape(&self, x: &str, xargs: &[Type], y: &str, yargs: &[Type]) -> bool {
        let (Some((_, xf)), Some((_, yf))) = (self.records.get(x), self.records.get(y)) else {
            return true; // unknown decl: stay gradual
        };
        xf.len() == yf.len()
            && xf.iter().all(|(name, ty)| {
                yf.iter().any(|(n, t)| {
                    n == name && compatible(&subst_params(ty, xargs), &subst_params(t, yargs))
                })
            })
    }

    fn require_float(&mut self, op: BinOp, ty: &Type, span: Span) {
        let ty = self.zonk(ty);
        if let Type::Var(_) = ty {
            self.unify(
                &ty,
                &Type::Float,
                span,
                &format!("`{}` operand", op.symbol()),
            );
            return;
        }
        if !compatible(&ty, &Type::Float) {
            let teaching = self.brand_operator_hint(op, &ty);
            self.diag(
                Code::OperandType,
                span,
                format!("`{}` needs float operands, got {ty}{teaching}", op.symbol()),
            );
        }
    }

    /// A node over NUMBERS by default — the four arithmetic operators and
    /// the four orderings — which is the ad-hoc overloading seam.
    ///
    /// A brand with a declared implementation for this operator wins; a node
    /// with no brand in sight is plain float arithmetic/ordering, exactly as
    /// before. The in-between case — an operand still unsolved while SOME
    /// brand declares the operator — cannot be decided yet, so it is DEFERRED
    /// to [`Self::flush_pending_ops`] (resolution runs after inference, never
    /// during unification, so it can't make inference order-dependent).
    ///
    /// Ordering rides the same path as arithmetic because the ambiguity is
    /// identical: with `<` declared on a brand, an unannotated `(a, b) => a <
    /// b` could be either reading. Only its ANSWER differs — a comparison is
    /// `bool` whichever way it resolves, so its deferred node carries `bool`
    /// as its result rather than a fresh variable.
    fn arithmetic(
        &mut self,
        op: BinOp,
        lhs: &Type,
        lhs_span: Span,
        rhs: &Type,
        rhs_span: Span,
        node_span: Span,
    ) -> Type {
        let lhs = self.zonk(lhs);
        let rhs = self.zonk(rhs);
        if let Some(ty) = self.brand_binary(op, &lhs, lhs_span, &rhs, rhs_span, node_span) {
            return ty;
        }
        let declarable = op.declarable();
        if may_be_branded(op, &lhs, &rhs)
            && self
                .brand_ops
                .keys()
                .any(|(_, declared)| *declared == declarable)
        {
            // A comparison's result is settled (`bool`) even while its
            // operands are not, so only arithmetic needs a fresh variable.
            let result = if op.is_comparison() {
                Type::Bool
            } else {
                self.fresh()
            };
            let [l, r] = [&lhs, &rhs].map(|side| match self.is_negation_float(side) {
                true => Type::Float,
                false => side.clone(),
            });
            if !may_be_branded(op, &l, &r) {
                self.negation_floats.extend([lhs.clone(), rhs.clone(), result.clone()]);
            }
            self.pending_ops.push(PendingOp {
                op,
                lhs,
                lhs_span,
                rhs,
                rhs_span,
                result: result.clone(),
                node_span,
            });
            return result;
        }
        self.require_float(op, &lhs, lhs_span);
        self.require_float(op, &rhs, rhs_span);
        result_type(op, &Type::Float)
    }

    /// Unary `-`: a float's, or that of any brand declaring `-` (the
    /// interpreter derives it, `(x - x) - x`). It answers its operand's type,
    /// so an unsolved one stays the same variable until the flush, where it
    /// is a float unless something said otherwise: `(x) => -x` needs no
    /// annotation. A gradual operand gets a variable of its own, so
    /// `-model.yaw` is whatever its use wants.
    fn negation(&mut self, operand: &Type, span: Span) -> Type {
        let mut ty = self.zonk(operand);
        let declared = |name: String| self.brand_ops.contains_key(&(name, BinOp::Sub));
        if brand_name(&ty).is_some_and(declared) {
            return ty;
        }
        let any_declared = self.brand_ops.keys().any(|(_, op)| *op == BinOp::Sub);
        if any_declared && ty == Type::Unknown {
            ty = self.fresh();
        }
        if matches!(ty, Type::Var(_)) {
            if any_declared {
                if !self.is_negation_float(&ty) {
                    self.negation_floats.push(ty.clone());
                }
                self.pending_negations.push((ty.clone(), span));
                return ty;
            }
            self.unify(&ty, &Type::Float, span, "unary `-` operand");
        } else if !compatible(&ty, &Type::Float) {
            let teaching = self.brand_operator_hint(BinOp::Sub, &ty);
            self.diag(
                Code::OperandType,
                span,
                format!("unary `-` needs a float operand, got {ty}{teaching}"),
            );
        }
        Type::Float
    }

    /// Whether `ty` is a float if every deferred negation is.
    fn is_negation_float(&self, ty: &Type) -> bool {
        let ty = self.zonk(ty);
        matches!(ty, Type::Var(_)) && self.negation_floats.iter().any(|f| self.zonk(f) == ty)
    }

    /// The type of a value about to be read as a record. No brand is one, so
    /// here a deferred negation is a float: `(-x * 2.0).len` is refused like
    /// `(-1.0 * 2.0).len`.
    fn record_operand(&mut self, ty: &Type, span: Span) -> Type {
        if self.is_negation_float(ty) {
            self.unify(ty, &Type::Float, span, "unary `-`");
        }
        self.zonk(ty)
    }

    /// Resolve an arithmetic node against the declared unit operators.
    /// `Some` means a brand claimed it (and the other operand has been
    /// constrained to the implementation's signature); `None` means no brand
    /// declares this operator for either operand's type.
    fn brand_binary(
        &mut self,
        op: BinOp,
        lhs: &Type,
        lhs_span: Span,
        rhs: &Type,
        rhs_span: Span,
        node_span: Span,
    ) -> Option<Type> {
        // A derived comparison resolves through the operator it is
        // implemented BY: `>`/`<=`/`>=` all look up the brand's `<`.
        let declarable = op.declarable();
        // The brand on the LEFT is the declared form: `45deg + 45deg`,
        // `45deg * 2.0`.
        if let Some(name) = brand_name(lhs) {
            if self.brand_ops.contains_key(&(name.clone(), declarable)) {
                let want = operand_type(op, lhs);
                self.unify(
                    rhs,
                    &want,
                    rhs_span,
                    &format!("the right operand of `{}` on `{name}`", op.symbol()),
                );
                return Some(result_type(op, lhs));
            }
        }
        let name = brand_name(rhs)?;
        if !self.brand_ops.contains_key(&(name.clone(), declarable)) {
            return None;
        }
        match op {
            // An ordering compares like with like, in either direction: the
            // derived `>` is the declared `<` with its operands swapped, so a
            // brand on the RIGHT is just as resolvable as one on the left.
            BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge => {
                self.unify(
                    lhs,
                    rhs,
                    lhs_span,
                    &format!("the left operand of `{}` on `{name}`", op.symbol()),
                );
                Some(Type::Bool)
            }
            // `+`/`-` stay inside the brand, so the left operand is one too.
            BinOp::Add | BinOp::Sub => {
                self.unify(
                    lhs,
                    rhs,
                    lhs_span,
                    &format!("the left operand of `{}` on `{name}`", op.symbol()),
                );
                Some(rhs.clone())
            }
            // Scaling commutes, so `2.0 * 45deg` is the declared call with
            // its arguments swapped…
            BinOp::Mul => {
                self.unify(
                    lhs,
                    &Type::Float,
                    lhs_span,
                    &format!("the scalar operand of `*` on `{name}`"),
                );
                Some(rhs.clone())
            }
            // …but division does not: the scalar form divides a branded value
            // BY a number, and `2.0 / 45deg` is a different (dimensional)
            // thing Functor Lang deliberately does not model.
            BinOp::Div => {
                self.diag(
                    Code::OperandType,
                    node_span,
                    format!(
                        "`/` on `{name}` divides a branded value by a float — write \
`x / 2.0`, not `2.0 / x`"
                    ),
                );
                Some(Type::Unknown)
            }
            _ => None,
        }
    }

    /// Resolve every deferred node, now that inference has settled. One node
    /// can decide another in either order (`(a, b): Px => -a + b` types `a`
    /// from the `+`), so this repeats until nothing more is decided. What is
    /// left has no brand near it: negations are floats, then the binary nodes
    /// settle in source order.
    fn flush_pending_ops(&mut self) {
        let mut nodes = std::mem::take(&mut self.pending_ops);
        let negations = std::mem::take(&mut self.pending_negations);
        self.negation_floats.clear();
        loop {
            let before = nodes.len();
            nodes.retain(|node| !self.resolve_op(node, false));
            if nodes.len() == before && !self.default_negations(&negations) {
                break;
            }
        }
        for node in &nodes {
            self.resolve_op(node, true);
        }
        for (ty, span) in &negations {
            self.negation(ty, *span);
        }
        self.flush_pending_eq();
    }

    /// Make every still-unsolved negation a float; whether there was one.
    fn default_negations(&mut self, negations: &[(Type, Span)]) -> bool {
        let mut any = false;
        for (ty, span) in negations {
            if matches!(self.zonk(ty), Type::Var(_)) {
                self.unify(ty, &Type::Float, *span, "unary `-` operand");
                any = true;
            }
        }
        any
    }

    /// Resolve one deferred node, or answer `false` if a brand could still
    /// claim it. With `last`, it settles regardless: as float when one
    /// operand is known, but a node whose operands are ALL still unsolved is
    /// ambiguous, and asks for an annotation rather than silently guessing
    /// (the rule that makes `unit` operators safe to add).
    fn resolve_op(&mut self, node: &PendingOp, last: bool) -> bool {
        let mut lhs = self.zonk(&node.lhs);
        let mut rhs = self.zonk(&node.rhs);
        // The RESULT can decide the node on its own: an annotated
        // `(a, b): Px => a + b` says the operands are `Px`, because `+`
        // stays inside its brand. (`*`//` cannot be decided this way —
        // which SIDE is the brand would still be unknown.)
        let result = self.zonk(&node.result);
        if matches!(node.op, BinOp::Add | BinOp::Sub) {
            if let Some(name) = brand_name(&result) {
                if self.brand_ops.contains_key(&(name.clone(), node.op)) {
                    let what = format!("an operand of `{}` on `{name}`", node.op.symbol());
                    self.unify(&lhs, &result, node.lhs_span, &what);
                    self.unify(&rhs, &result, node.rhs_span, &what);
                    lhs = self.zonk(&node.lhs);
                    rhs = self.zonk(&node.rhs);
                }
            }
        }
        if let Some(ty) = self.brand_binary(
            node.op,
            &lhs,
            node.lhs_span,
            &rhs,
            node.rhs_span,
            node.node_span,
        ) {
            self.unify(
                &ty,
                &node.result,
                node.node_span,
                &format!("the result of `{}`", node.op.symbol()),
            );
            return true;
        }
        // `v * v` (the SAME unsolved operand twice) can only be float:
        // the scalar form's operands have different types, so no brand
        // reading exists to be ambiguous with. `v + v` has one, and stays
        // ambiguous.
        let one_operand_twice = matches!((&lhs, &rhs), (Type::Var(a), Type::Var(b)) if a == b);
        let branded_reading_exists =
            !(one_operand_twice && matches!(node.op, BinOp::Mul | BinOp::Div));
        // Nothing about the node — neither operand, nor (for arithmetic)
        // the type its result flows into — says which reading this is. A
        // comparison's result is `bool` either way, so it never carries
        // evidence and only the operands can decide it.
        let result_undecided = node.op.is_comparison()
            || matches!(self.zonk(&node.result), Type::Var(_));
        if !last
            && branded_reading_exists
            && (result_undecided || brand_name(&result).is_some())
            && may_be_branded(node.op, &lhs, &rhs)
        {
            return false;
        }
        if branded_reading_exists
            && matches!(lhs, Type::Var(_))
            && matches!(rhs, Type::Var(_))
            && result_undecided
        {
            let declarable = node.op.declarable();
            let mut brands: Vec<&str> = self
                .brand_ops
                .keys()
                .filter(|(_, declared)| *declared == declarable)
                .map(|(brand, _)| brand.as_str())
                .collect();
            brands.sort_unstable();
            let symbol = node.op.symbol();
            let kind = if node.op.is_comparison() {
                "comparison"
            } else {
                "arithmetic"
            };
            self.diag(
                Code::Ambiguous,
                node.node_span,
                format!(
                    "`{symbol}` here could be float {kind} or {} — annotate an operand \
(e.g. `(a: {})`) so the operator can be resolved",
                    brands
                        .iter()
                        .map(|brand| format!("`{brand}` {kind}"))
                        .collect::<Vec<_>>()
                        .join(" or "),
                    brands.first().copied().unwrap_or("float"),
                ),
            );
        }
        // Either way the node is the float reading from here on: the
        // ambiguous case has already been reported, so this keeps one
        // unannotated operand from cascading through the rest of the def.
        self.require_float(node.op, &lhs, node.lhs_span);
        self.require_float(node.op, &rhs, node.rhs_span);
        self.unify(
            &result_type(node.op, &Type::Float),
            &node.result,
            node.node_span,
            &format!("the result of `{}`", node.op.symbol()),
        );
        true
    }

    /// Resolve every deferred `==`/`!=` node's HOST-OPACITY verdict, now that
    /// its operand type is known. Nothing about inference waited on this —
    /// equality answers `bool` regardless — so this only reports.
    fn flush_pending_eq(&mut self) {
        for (op, ty, span) in std::mem::take(&mut self.pending_eq) {
            let ty = self.zonk(&ty);
            // Still unsolved (a generic helper's `a == b`): equality is
            // polymorphic, so there is nothing to say.
            self.reject_host_equality(op, &ty, span);
        }
    }

    /// `==`/`!=` on a type whose values are opaque ENGINE values is a runtime
    /// error, so it is refused here — unless the brand declares its own `==`
    /// (`Angle.t` and `Time.t` do), which is exactly what makes them
    /// comparable.
    fn reject_host_equality(&mut self, op: BinOp, ty: &Type, span: Span) {
        let Some(name) = self.opaque_engine_type(ty) else {
            return;
        };
        let structural = self.structural_equals_hint(&name, ty);
        self.diag(
            Code::NotComparable,
            span,
            format!(
                "`{}` on `{name}`: engine values are opaque — compare the numbers you derived \
from them instead (`{name}` supports no `==`{structural})",
                op.symbol()
            ),
        );
    }

    /// The one escape hatch a host-opaque type may offer: its own module's
    /// `equals : (t, t) => bool` (`Scene.equals`, `Frame.equals`), an
    /// EXPLICIT structural walk. Nothing is special-cased — the hint appears
    /// exactly when the interface declares that shape, so a module gains it
    /// by adding the signature.
    ///
    /// `operand` is the type the refused `==` actually compares, and the
    /// signature must accept **it**, not merely something with the same
    /// name. That one rule covers both ways the advice could be wrong
    /// [xreview: Claude Medium + Codex Medium, AGREED]:
    ///
    /// - NESTED — `opaque_engine_type` walks into lists/tuples/maps, so
    ///   `[Scene.cube()] == […]` names `Scene.t` while the operand is
    ///   `List<Scene.t>`. `Scene.equals` does not apply to a list.
    /// - GENERIC — an `equals : (Handle<float>, Handle<float>) => bool`
    ///   does not apply to a `Handle<string>` operand.
    ///
    /// In both cases the plain refusal stands on its own; only the
    /// actionable clause is withheld.
    fn structural_equals_hint(&self, name: &str, operand: &Type) -> String {
        let Some((module, _)) = name.rsplit_once('.') else {
            return String::new();
        };
        let path = format!("{module}.equals");
        let Some(Type::Fn(params, result)) = self.signatures.get(&path).map(|s| &s.ty) else {
            return String::new();
        };
        if params.len() == 2 && params.iter().all(|param| param == operand) && **result == Type::Bool
        {
            format!(" — `{path}(a, b)` compares structurally")
        } else {
            String::new()
        }
    }

    /// The name of an opaque ENGINE type this operand would compare, if any.
    ///
    /// It walks exactly what [`contains_fn`] walks — the type itself, map
    /// keys/values, tuple elements, and a nominal's type ARGUMENTS — because
    /// the two are the same rule about the same question: runtime `==` has
    /// precisely two refusals (a function value and a `HostData`), and each
    /// certainty rule reports one of them at check time. Anywhere a compared
    /// function is certainly an error, a compared host value is too. They
    /// stay separate functions only because they answer differently: a bool
    /// versus the NAME the diagnostic teaches with.
    ///
    /// A record's FIELDS are not walked (neither rule walks them), so a host
    /// value buried in a model still meets the runtime error — the
    /// gradual-seam backstop.
    ///
    /// `declares_eq` is the ONE asymmetry between the top level and the walk,
    /// and it is load-bearing. A brand that declares its own `==` is not
    /// opaque *as an operand*, because the operator node dispatches to that
    /// implementation. NESTED, it is opaque again: the structural walk
    /// (`value_eq`) recurses on its own and never consults the brand table,
    /// so `(90deg, 1.0) == (90deg, 1.0)` really is a certain runtime error
    /// even though `90deg == 90deg` is fine. [xreview: Claude High]
    fn opaque_engine_type(&self, ty: &Type) -> Option<String> {
        self.opaque_engine_type_at(ty, true)
    }

    fn opaque_engine_type_at(&self, ty: &Type, operand: bool) -> Option<String> {
        let nested = |ty: &Type| self.opaque_engine_type_at(ty, false);
        match ty {
            Type::Map(key, value) => nested(key).or_else(|| nested(value)),
            Type::List(element) => nested(element),
            Type::Tuple(elements) => elements.iter().find_map(nested),
            Type::Record(_, args) | Type::Variant(_, args) => {
                // The type's OWN name first — a nominal is opaque before its
                // (empty, for every host handle) arguments matter.
                let name = brand_name(ty).filter(|name| {
                    self.host_types.contains(name)
                        && !(operand && self.brand_ops.contains_key(&(name.clone(), BinOp::Eq)))
                });
                name.or_else(|| args.iter().find_map(nested))
            }
            _ => None,
        }
    }

    /// What a branded type adds to a "needs float operands" diagnostic: which
    /// operators that brand DOES declare, or how to declare one.
    fn brand_operator_hint(&self, op: BinOp, ty: &Type) -> String {
        let Some(name) = brand_name(ty) else {
            return String::new();
        };
        // Operator order, not alphabetical — and the same order the
        // interpreter's twin message uses.
        let declared: Vec<&str> = BinOp::DECLARABLE
            .into_iter()
            .filter(|declared| self.brand_ops.contains_key(&(name.clone(), *declared)))
            .map(|declared| declared.symbol())
            .collect();
        // A type nothing knows as a brand gets no unit advice at all — only
        // declared units (which the hint table indexes) can carry operators.
        if declared.is_empty() && !self.unit_hints.contains_key(&name) {
            return String::new();
        }
        crate::ast::declared_operators_hint(&name, &declared, op)
    }

    /// Constrain an operand of a boolean operator (`&&`, `||`, `not`) to
    /// `Bool` — unifying an unsolved variable, erroring on a known non-bool.
    fn require_bool(&mut self, ty: &Type, span: Span, op: &str) {
        let ty = self.zonk(ty);
        if let Type::Var(_) = ty {
            self.unify(&ty, &Type::Bool, span, "boolean operand");
            return;
        }
        if !compatible(&ty, &Type::Bool) {
            self.diag(Code::OperandType, span, format!("{op} needs bool operands, got {ty}"));
        }
    }

    /// Constrain an `if` condition to `Bool` — unifying an unsolved variable,
    /// erroring on a known non-bool with an if-specific message.
    fn require_cond_bool(&mut self, ty: &Type, span: Span) {
        let ty = self.zonk(ty);
        if let Type::Var(_) = ty {
            self.unify(&ty, &Type::Bool, span, "`if` condition");
            return;
        }
        if !compatible(&ty, &Type::Bool) {
            self.diag(Code::TypeMismatch, span, format!("`if` condition needs a bool, got {ty}"));
        }
    }
}

/// The second element of an entry point's `(model, effect)` return, for the
/// bare-model lift in [`Checker::join_arms`]. `Unknown` under plain `functor_lang` (no
/// prelude — `Effect.*` is a gradual external), or the host prelude's opaque
/// `Effect` value type (any type owned by the `Effect` module — a user module
/// cannot claim that name, it is a protected namespace) under the runner.
fn is_effect_seam(ty: &Type) -> bool {
    match ty {
        Type::Unknown => true,
        Type::Variant(name, _) => name
            .rsplit_once('.')
            .is_some_and(|(module, _)| module == "Effect"),
        _ => false,
    }
}
