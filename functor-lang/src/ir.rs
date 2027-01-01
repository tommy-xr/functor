//! Core IR for the B2 milestone — the lowered, name-resolved form of a
//! parsed program, produced by [`crate::lower`]. Differences from the
//! surface AST:
//!
//! - **Stable IDs.** Every top-level item, lambda parameter, and expression
//!   node carries a deterministic sequential ID assigned during lowering
//!   (file order / traversal order), so the same source always produces
//!   byte-identical IR. Top-level items *also* carry their name — the stable
//!   name-based identity that future hot-reload rebinds on (docs/functor-lang.md B5).
//! - **Names are resolved** (see [`crate::lower`] for the rules): every
//!   identifier is a [`ExprKind::Local`], [`ExprKind::Global`], or
//!   [`ExprKind::External`] reference.
//! - **No pipelines.** `x |> f |> g(a)` desugars to `g(f(x), a)` during
//!   lowering (see [`crate::lower`]); the IR has no pipeline node.
//! - **Spans everywhere.** Every node keeps the source span of the AST node
//!   it came from.
//! - **Type annotations stay symbolic** ([`TypeName`] carried through
//!   verbatim) — no inference or checking until B4.

use crate::ast::{BinOp, ClauseKind, LogicalOp, TypeBody, TypeName};
use crate::span::Span;
use std::fmt;
use std::rc::Rc;

/// ID of a top-level item ([`TypeDef`] or [`Def`]), assigned in file order.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct DefId(pub(crate) u32);

/// ID of a value binding (a lambda parameter), assigned in traversal order.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct BindingId(pub(crate) u32);

/// ID of an expression node, assigned in traversal order.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ExprId(pub(crate) u32);

impl ExprId {
    /// The raw id, for keying external per-node tables
    /// ([`crate::types::ExprTypes`]).
    pub fn raw(self) -> u32 {
        self.0
    }
}

// Compact `d0` / `b0` / `e0` forms keep the pretty-Debug IR (and the
// committed `.ir` goldens) readable, like `Span`'s `start..end`.
impl fmt::Debug for DefId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "d{}", self.0)
    }
}

impl fmt::Debug for BindingId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "b{}", self.0)
    }
}

impl fmt::Debug for ExprId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "e{}", self.0)
    }
}

/// A lowered source file. Item order within each list is file order;
/// [`DefId`]s number types and defs together, also in file order.
#[derive(Debug)]
pub struct Module {
    pub types: Vec<TypeDef>,
    pub defs: Vec<Def>,
    /// Bodyless value signatures from interface (`.funi`) modules: the
    /// declared type of a HOST-implemented value (`Scene.cube : () =>
    /// SceneNode`). They give the checker types for otherwise-`Unknown`
    /// externals. The host provides the value. A signature can check its result.
    pub signatures: Vec<Signature>,
    /// `expect <expr>` inline tests, in file order. Deliberately OUTSIDE
    /// `defs`: loading a session ([`crate::eval::Session::load`]) never
    /// evaluates them — only test tooling does
    /// ([`crate::eval::run_expects`]).
    pub expects: Vec<ExpectDef>,
    /// `unit deg = Angle.degrees` declarations, in file order. Uses are
    /// already desugared (a suffixed literal lowers to the plain call), so
    /// these exist only so the CHECKER can verify each target really is a
    /// `(float) => 't` function and can teach the suffix form in
    /// branded-value errors. Evaluation ignores them.
    pub units: Vec<UnitDef>,
    /// `unit deg (+) = Angle.add` declarations, in file order — the arithmetic
    /// operators declared on unit BRANDS. Read by the checker (which resolves
    /// a branded `+` to the implementation here) and by the interpreter (which
    /// dispatches on a branded operand value).
    pub unit_ops: Vec<UnitOpDef>,
    /// In a linked project, the entry file's defs, and any others a host looks
    /// up by name: a running game evaluates only the values these reach
    /// ([`crate::reuse`]).
    pub roots: Option<Vec<String>>,
}

impl Module {
    /// Remove function contracts from freshly checked IR before loading a release
    /// session. The evaluator sees the plain body and pays no per-call branch.
    pub fn erase_contracts(&mut self) {
        fn strip(expr: &mut Expr) {
            match &mut expr.kind {
                ExprKind::Contract { body, .. } => {
                    *expr = std::mem::replace(body.as_mut(), Expr {
                        id: expr.id, span: expr.span, kind: ExprKind::Bool(false),
                    });
                }
                // Tuple parameters lower to single-arm matches around the contract.
                ExprKind::Match { arms, .. } if arms.len() == 1 => strip(&mut arms[0].body),
                _ => {}
            }
        }
        for sig in &mut self.signatures {
            sig.ensures = None;
        }
        for def in &mut self.defs {
            if let ExprKind::Lambda { body, .. } = &mut def.value.kind {
                strip(Rc::get_mut(body).expect("erase contracts before loading any closures"));
            }
        }
    }
}

/// One lowered `unit <suffix> = <name>` declaration: the suffix, and the
/// already-resolved target as an expression (an `External` / `Global` /
/// `Ctor` node — exactly what a use site calls).
#[derive(Debug)]
pub struct UnitDef {
    pub suffix: String,
    pub target: Expr,
    pub span: Span,
}

/// One lowered `unit <suffix> (<op>) = <target>` declaration: which suffix's
/// BRAND gains the operator, and the implementation as an ordinary expression
/// (a resolved name, or a lambda). Unlike a suffixed literal, an operator use
/// is NOT desugared at lowering — the operand types are not known there — so
/// both the checker (which resolves `90deg + 45deg` to this implementation)
/// and the interpreter (which dispatches on a branded operand value) read
/// these.
#[derive(Debug)]
pub struct UnitOpDef {
    pub suffix: String,
    pub op: crate::ast::BinOp,
    /// The declaring module's canonical prefix (`"Utils"`; empty for the
    /// entry) — the checker scopes the implementation's bare record literals
    /// by it, exactly as it does a def's or an expect's.
    pub module: String,
    pub target: Expr,
    /// The `(<op>)` span — what an operator diagnostic points at.
    pub op_span: Span,
    pub span: Span,
}

/// One lowered `expect <expr>` test. `module` is the owning module's
/// canonical prefix (`"Utils"`; empty for the entry) — the checker scopes
/// bare record literals by it, like a def's name prefix. Unnamed: the span
/// is the test's identity.
#[derive(Debug)]
pub struct ExpectDef {
    pub module: String,
    /// An `expect forall`'s binders, in source order; empty for a plain
    /// expect. Each source is lowered OUTSIDE the binders' scope; `expr` (the
    /// body) sees them all.
    pub binders: Vec<ForallBinder>,
    /// `forall 20 (…)`: how many generated cases to try.
    pub cases: Option<(usize, Span)>,
    pub expr: Expr,
    pub span: Span,
}

/// One lowered `x in source` binder of an `expect forall`.
#[derive(Debug)]
pub struct ForallBinder {
    pub binding: BindingId,
    pub name: String,
    pub source: Expr,
}

/// The result binder and predicate of a checked external function.
#[derive(Debug)]
pub struct HostCheck {
    pub result: BindingId,
    pub predicate: Expr,
    pub text: String,
    pub span: Span,
}

/// One `.funi` value signature: a canonical name (`Scene.cube`) and its
/// declared type (carried symbolically, like a def annotation).
#[derive(Debug)]
pub struct Signature {
    pub ensures: Option<Rc<HostCheck>>,
    pub name: String,
    pub ty: TypeName,
    /// Its `impure[…]` read classes; empty for a pure built-in.
    pub reads: Vec<crate::reads::ReadClass>,
    pub span: Span,
}

/// `type Position = { x: float, y: float }` or
/// `type Shape = | Circle(radius: float) | Point` — the body ([`TypeBody`])
/// is carried through from the AST verbatim, fields keeping their symbolic
/// [`TypeName`]s; other types reference this one by name. Constructor names
/// live in the *value* namespace (see [`crate::lower`]).
#[derive(Debug)]
pub struct TypeDef {
    pub id: DefId,
    pub name: String,
    /// Declared type parameters (`type Box<a>` → `["a"]`).
    pub params: Vec<String>,
    pub body: TypeBody,
    pub span: Span,
}

/// A lowered top-level `let`. `name` is the def's stable identity. `ty` is the
/// optional binding annotation (`let name: Type = …`), carried symbolically
/// for the checker.
#[derive(Debug)]
pub struct Def {
    pub id: DefId,
    pub name: String,
    pub ty: Option<TypeName>,
    pub value: Expr,
    pub span: Span,
}

#[derive(Debug)]
pub struct Expr {
    pub id: ExprId,
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug)]
pub enum ExprKind {
    Number(f64),
    String(String),
    /// `$"score: {score}"`, retaining expression nodes so interpolation
    /// participates in checking, tooling, tracing, and hot reload normally.
    InterpolatedString(Vec<StringPart>),
    Bool(bool),
    /// Reference to an enclosing lambda's parameter. `name` duplicates the
    /// binding's name for readability; `binding` is authoritative.
    Local {
        binding: BindingId,
        name: String,
    },
    /// Reference to a top-level `let` in the same file.
    Global(String),
    /// A qualified name (`Text.toBullets`) that resolved to nothing in this
    /// file — kept symbolic until the builtin registry arrives in B3.
    External(Vec<String>),
    /// `{ x: 1.0, y: 2.0 }`
    Record(Vec<Field>),
    /// `{ base with x: 1.0 }` — every field must exist on the base at
    /// runtime.
    RecordUpdate {
        base: Box<Expr>,
        fields: Vec<Field>,
    },
    /// `[1.0, 2.0, 3.0]`
    List(Vec<Expr>),
    /// `[a, b, ..tail]` — a list built by prepending `items` onto the list
    /// `tail` (the cons/spread form; `..tail` must be last). Plain
    /// `[a, b]` stays [`Self::List`].
    ListCons {
        items: Vec<Expr>,
        tail: Box<Expr>,
    },
    /// `(1.0, "a")` — at least two elements.
    Tuple(Vec<Expr>),
    /// Reference to an enclosing `let mut` slot (never crosses a lambda
    /// boundary — lowering rejects capture; see `crate::lower`).
    LocalMut {
        binding: BindingId,
        name: String,
    },
    /// `let [mut] name [: ty] = value in body`.
    Let {
        binding: BindingId,
        name: String,
        mutable: bool,
        ty: Option<TypeName>,
        value: Box<Expr>,
        body: Box<Expr>,
    },
    /// `name := value; rest` — rebinds a `let mut` slot, then continues.
    Assign {
        binding: BindingId,
        name: String,
        value: Box<Expr>,
        rest: Box<Expr>,
    },
    /// `position.x`
    FieldAccess {
        object: Box<Expr>,
        field: String,
    },
    /// Params and body are `Rc` (not `Box`) so a closure *value* can share
    /// them without lifetimes tied to the [`Module`] — see [`crate::eval`].
    /// (`Rc`'s `Debug` delegates, so the pretty-IR goldens are unaffected.)
    Lambda {
        params: Rc<Vec<Param>>,
        ret: Option<TypeName>,
        body: Rc<Expr>,
    },
    /// A function's `requires`/`ensures` clauses around its body — always a
    /// top-level function's whole [`Self::Lambda`] body, so a function
    /// without clauses has no trace of them. Its type and value are the
    /// body's.
    Contract {
        /// The def's canonical name and its parameters, for a failure to name.
        function: String,
        params: Rc<Vec<Param>>,
        /// In source order.
        clauses: Vec<Clause>,
        /// `result` in the `ensures` clauses: the body's value.
        result: BindingId,
        body: Box<Expr>,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<Expr>,
    },
    Binary {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    /// `a && b` / `a || b` — short-circuiting; the right operand is evaluated
    /// only when the left doesn't decide the result (see [`crate::eval`]).
    Logical {
        op: LogicalOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    Neg(Box<Expr>),
    /// `not e` — boolean negation.
    Not(Box<Expr>),
    /// `if cond then a else b` — a conditional; only the taken branch is
    /// evaluated. `else if` chains nest down `else_branch`, walked iteratively
    /// in eval/types (see [`crate::eval`]).
    If {
        cond: Box<Expr>,
        then_branch: Box<Expr>,
        else_branch: Box<Expr>,
    },
    /// Reference to a declared variant constructor (an uppercase identifier
    /// that resolved against the module's constructors — see
    /// [`crate::lower`]). `arity` is the declared field count, carried here
    /// so evaluation needs no type-table lookup: a nullary constructor
    /// evaluates directly to its variant value, a parameterful one to a
    /// callable constructor value.
    Ctor {
        name: String,
        arity: usize,
    },
    /// `match scrutinee with | pattern => body | …` — first matching arm
    /// wins; no arm matching is a runtime error.
    Match {
        scrutinee: Box<Expr>,
        arms: Vec<MatchArm>,
    },
}

/// One lowered contract clause (see [`crate::ast::Clause`]).
#[derive(Debug)]
pub struct Clause {
    pub kind: ClauseKind,
    pub expr: Expr,
    pub text: String,
    pub span: Span,
}

#[derive(Debug)]
pub enum StringPart {
    Text(String),
    Expr(Expr),
}

/// One lowered `| pattern => body` arm. Pattern variables are bindings
/// scoped to `body` (they may shadow; duplicates within one pattern are
/// lowering errors).
#[derive(Debug)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub body: Expr,
    pub span: Span,
}

#[derive(Debug)]
pub struct Pattern {
    pub kind: PatternKind,
    pub span: Span,
}

/// The lowered pattern language (see [`crate::ast::PatternKind`]);
/// variables carry their [`BindingId`]s.
#[derive(Debug)]
pub enum PatternKind {
    Wildcard,
    Var {
        binding: BindingId,
        name: String,
    },
    /// Lowering guarantees `name` is a declared constructor and `args`
    /// matches its declared field count.
    Ctor {
        name: String,
        args: Vec<Pattern>,
    },
    /// `(x, _)` — arity must match.
    Tuple(Vec<Pattern>),
    /// `[]` (empty), `[a, b]` (exact length), `[head, ..rest]` (at least
    /// `items.len()`, `rest` binds the remainder as a list). Element and
    /// tail sub-patterns are variable bindings or `_` only.
    /// `tail: None` means an exact-length match.
    List {
        items: Vec<Pattern>,
        tail: Option<Box<Pattern>>,
    },
    Number(f64),
    Bool(bool),
    String(String),
}

/// One `name: value` entry of a record expression.
#[derive(Debug)]
pub struct Field {
    pub name: String,
    pub value: Expr,
    pub span: Span,
}

/// A lambda parameter: its binding ID plus the annotation B1 parsed.
#[derive(Debug)]
pub struct Param {
    pub binding: BindingId,
    pub name: String,
    pub ty: Option<TypeName>,
    pub span: Span,
}
