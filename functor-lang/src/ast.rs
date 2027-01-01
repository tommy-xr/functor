//! Surface AST for the B1 syntax subset. Every node carries a [`Span`].
//!
//! Deliberately close to the source: pipelines stay explicit
//! ([`ExprKind::Pipeline`]) rather than desugaring to nested calls — that is
//! lowering's job ([`crate::lower`], the core IR), and keeping the surface
//! shape makes error spans and future formatting honest.

use crate::span::Span;

#[derive(Debug)]
pub struct Program {
    pub items: Vec<Item>,
}

#[derive(Debug)]
pub enum Item {
    Let(LetDecl),
    Type(TypeDecl),
    Open(OpenDecl),
    /// A bodyless value SIGNATURE (`let name : Type`), only in interface files
    /// (`.funi`): the type of a value the host implements (a module is either a
    /// `.fun` or a `.funi`, never both, so there is no paired implementation).
    Sig(SigDecl),
    Expect(ExpectDecl),
    Module(ModuleDecl),
    /// `unit deg = Angle.degrees` — declares the literal suffix `deg`, so
    /// `90deg` desugars to `Angle.degrees(90.0)` (see [`UnitDecl`]).
    Unit(UnitDecl),
    /// `unit deg (+) = Angle.add` — an OPERATOR implementation for the brand
    /// the suffix builds (see [`UnitOpDecl`]).
    UnitOp(UnitOpDecl),
}

/// `unit <suffix> = <name>` — a unit-suffixed literal's meaning: which
/// `(float) => 't` function or constructor a suffixed numeric literal calls.
/// Units are project-wide (file = module, like constructors), so a suffix may
/// be declared exactly once across the whole project. Resolution and
/// desugaring happen in lowering: `90deg` becomes exactly the call
/// `Angle.degrees(90.0)`, so hover, inlay, typechecking, and the host's
/// teaching errors all see an ordinary call.
#[derive(Debug)]
pub struct UnitDecl {
    /// The literal suffix, as spelled (`deg`, `s`, `px`).
    pub suffix: String,
    /// The target's name, one segment per `.` (`["Angle", "degrees"]`).
    pub target: Vec<String>,
    /// The target name's own span (what a resolution error points at).
    pub target_span: Span,
    /// The whole declaration.
    pub span: Span,
}

/// `unit <suffix> (<op>) = <target>` — an arithmetic operator on the BRAND a
/// unit builds. The op attaches to the brand TYPE (resolved through the
/// suffix's declared target), so every suffix of one brand shares it: `s` and
/// `ms` are both `Time.t`, so `1.5s - 200ms` uses the one `(-)` declared for
/// `Time`. Declaring the same brand + operator twice (through any suffix) is
/// an error.
///
/// `+` and `-` take `('t, 't) => 't`; `*` and `/` take the SCALAR form
/// `('t, float) => 't`. The target is an ordinary expression — a name (what
/// the prelude's `.funi` interfaces use, naming a host external) or a
/// lambda.
#[derive(Debug)]
pub struct UnitOpDecl {
    /// The suffix whose brand this operator belongs to (`deg`, `px`).
    pub suffix: String,
    pub suffix_span: Span,
    /// The operator — only `+`, `-`, `*`, `/` (comparisons are not declarable).
    pub op: BinOp,
    pub op_span: Span,
    /// The implementation.
    pub target: Expr,
    /// The whole declaration.
    pub span: Span,
}

/// `module Server { … }` — an INLINE module inside a `.fun` file: a named
/// namespace holding `let`/`type`/`expect` items. One level only (a `module`
/// inside a `module` is a parse error), and only in `.fun` files. Its members
/// canonicalize under the file's module (`utils.fun` + `module Grid` →
/// `Utils.Grid.cell`; the entry file's stay `Grid.cell`), so the IR,
/// interpreter, and rebind treat them as ordinary dotted names.
#[derive(Debug)]
pub struct ModuleDecl {
    pub name: String,
    pub items: Vec<Item>,
    /// The `module Name` header span (not the whole block) — the span
    /// collision errors point at.
    pub span: Span,
    /// The WHOLE block, `module` through the closing `}` — what editor
    /// tooling folds and what decides which module the cursor is in
    /// (see `functor_lang::project::InlineModule`).
    pub block: Span,
}

/// `expect <expr>` — an inline test: a bool expression evaluated by test
/// tooling (`functor-lang test`, the editor), NEVER by the game loop. Like
/// `open`, `expect` is a *contextual* keyword: it only means this at the top
/// level, so the name stays usable everywhere else. Tests are unnamed — the
/// span (file:line) is their identity.
#[derive(Debug)]
pub struct ExpectDecl {
    /// `expect forall (x in g, …) => body` — the property's binders; empty
    /// for a plain example `expect`. `expr` is the body either way.
    pub binders: Vec<ForallBinder>,
    /// `forall 20 (…)`: how many generated cases to try.
    pub cases: Option<(usize, Span)>,
    pub expr: Expr,
    pub span: Span,
}

/// One `x in source` or `x: T` binder of an `expect forall`.
#[derive(Debug)]
pub struct ForallBinder {
    pub name: String,
    pub source: ForallSource,
    pub span: Span,
}

#[derive(Debug)]
pub enum ForallSource {
    Explicit(Expr),
    Derived(TypeName),
}

/// `let name : Type` in a `.funi` — a value signature with no body —
/// optionally under an `impure[file]` header naming what it reads.
#[derive(Debug)]
pub struct SigDecl {
    pub ensures: Option<Clause>,
    pub name: String,
    pub ty: TypeName,
    /// The header's read classes; empty for a pure built-in.
    pub reads: Vec<crate::reads::ReadClass>,
    /// From the `impure` header when there is one, so the `///` block above
    /// it documents the signature.
    pub span: Span,
}

/// `open Utils` — bring a sibling module's defs, constructors, and types
/// into scope unqualified (B8 modules; qualified access `Utils.x` needs no
/// `open`). `open` is a *contextual* keyword: it only means this at the top
/// level, so `open` stays usable as an ordinary name everywhere else.
#[derive(Debug)]
pub struct OpenDecl {
    pub module: String,
    pub span: Span,
}

/// `let name = expr` or `let name: Type = expr` — the expr may be a lambda
/// (`let f = (a, b) => …`). An optional binding type annotation (`ty`) is
/// checked against the value (see `crate::types`).
#[derive(Debug)]
pub struct LetDecl {
    pub name: String,
    pub ty: Option<TypeName>,
    pub value: Expr,
    pub span: Span,
}

/// `type Position = { x: Float, y: Float }` (a record type) or
/// `type Shape = | Circle(radius: Float) | Point` (a variant type),
/// optionally generic: `type Box<a> = | Full(v: a) | Empty`.
#[derive(Clone, Debug)]
pub struct TypeDecl {
    pub name: String,
    /// Declared type parameters, lowercase (`<a, b>`); empty when the
    /// declaration is not generic.
    pub params: Vec<String>,
    pub body: TypeBody,
    pub span: Span,
}

/// What a `type` declares: a record shape, one-or-more variant constructors
/// (each `|`-led, including the first), or — with no `= body` — an ABSTRACT
/// (opaque) nominal type: a named handle with no fields and no constructors,
/// produced/consumed only by host functions (`type SceneNode`).
#[derive(Clone, Debug)]
pub enum TypeBody {
    Record(Vec<FieldTy>),
    Variants(Vec<VariantDecl>),
    Abstract,
    /// `type t = host` — an abstract type whose values are HOST values with
    /// no observable structure (a `Scene.t`, a `Frame.t`, an `Effect.t`).
    /// Typing-wise it is exactly [`TypeBody::Abstract`]; the marker adds one
    /// fact the checker cannot otherwise know — structural equality on such a
    /// value is a RUNTIME error — so `==`/`!=` on one is refused at check
    /// time instead (unless the brand declares its own `==`, as `Angle.t` and
    /// `Time.t` do). Only interface (`.funi`) files may declare it.
    ///
    /// A plain `type t` stays comparable: some abstract prelude types
    /// (`Sprite.t`, `Physics.tag`) are ordinary Functor Lang data behind the
    /// name and compare structurally today.
    Host,
}

/// One `| Ctor(name: Type, …)` / `| Ctor` alternative of a variant type.
/// Fields are named in the declaration (self-documenting) but constructors
/// are *called* positionally: `Circle(2.0)`.
#[derive(Clone, Debug)]
pub struct VariantDecl {
    pub name: String,
    pub fields: Vec<FieldTy>,
    pub span: Span,
}

/// One `name: Type` entry of a type declaration.
#[derive(Clone, Debug)]
pub struct FieldTy {
    pub name: String,
    pub ty: TypeName,
    pub span: Span,
}

/// A type reference: a name plus optional generic arguments (`Float`,
/// `List<String>`, `Position`).
#[derive(Clone, Debug)]
pub struct TypeName {
    pub name: String,
    pub args: Vec<TypeName>,
    pub span: Span,
}

#[derive(Debug)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug)]
pub enum ExprKind {
    /// Ints and floats both parse to f64 (Functor Lang has one number type for now).
    Number(f64),
    /// `90deg` / `0.5s` — a numeric literal with a unit suffix. Lowering
    /// resolves the suffix against the project's `unit` declarations and
    /// desugars it to the plain call (`Angle.degrees(90.0)`); the IR has no
    /// unit-literal node.
    NumberUnit { value: f64, suffix: String },
    String(String),
    /// `$"score: {score}"` — text and full expression holes, evaluated
    /// left-to-right. `{{` / `}}` produce literal braces.
    InterpolatedString(Vec<StringPart>),
    Bool(bool),
    /// A possibly-qualified name: `x` is `["x"]`, `Text.toBullets` is
    /// `["Text", "toBullets"]`. The parser absorbs a `.segment` into the
    /// name while the segment left of the `.` starts uppercase (a module or
    /// type qualifier); a lowercase name followed by `.` is [`Self::FieldAccess`]
    /// instead (`position.x`). The rule is purely syntactic — field access on
    /// a value bound to an uppercase name also parses as a qualified name;
    /// B2 name resolution reinterprets the segments against the environment
    /// (nothing is lost: segments and span are preserved).
    Ident(Vec<String>),
    /// `{ x: 1.0, y: 2.0 }`
    Record(Vec<Field>),
    /// `{ base with x: 1.0 }` — a copy of `base` with the listed fields
    /// replaced. Pure; every named field must exist on the base at runtime.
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
    /// `(1.0, "a")` — at least two elements (`(e)` is grouping, not a
    /// 1-tuple).
    Tuple(Vec<Expr>),
    /// `let x = e in body` / `let mut x = e in body` — an expression-level
    /// binding scoped to `body`. Only `mut` bindings may be assigned
    /// ([`Self::Assign`]), and a lambda may not capture one (lowering
    /// enforces both — see `~/notes/ideas/functor-lang/mutability.md`).
    Let {
        mutable: bool,
        name: String,
        ty: Option<TypeName>,
        value: Box<Expr>,
        body: Box<Expr>,
    },
    /// `x := e; rest` — rebind a `mut` binding, then continue with `rest`
    /// (the assignment always carries its continuation, so no sequencing
    /// operator or Unit type is needed).
    Assign {
        name: String,
        value: Box<Expr>,
        rest: Box<Expr>,
    },
    /// `position.x`
    FieldAccess {
        object: Box<Expr>,
        field: String,
    },
    /// `(a: Type, b) : RetType => body` — param and return annotations are
    /// optional.
    Lambda {
        params: Vec<Param>,
        ret: Option<TypeName>,
        body: Box<Expr>,
    },
    /// `requires a requires b ensures c => body` — a lambda's body behind the
    /// contract written before its `=>`. The parser builds it only as the
    /// whole body of a top-level `let` function.
    Contract {
        clauses: Vec<Clause>,
        body: Box<Expr>,
    },
    /// `f(x, y)`
    Call {
        callee: Box<Expr>,
        args: Vec<Expr>,
    },
    /// `head |> stages[0] |> stages[1] …` — kept explicit, not desugared
    /// (see module docs).
    Pipeline {
        head: Box<Expr>,
        stages: Vec<Expr>,
    },
    Binary {
        op: BinOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    /// `a && b` / `a || b` — short-circuiting boolean operators. Kept distinct
    /// from [`Self::Binary`] because the right operand is evaluated lazily
    /// (only when the left doesn't already decide the result), so they can't
    /// ride the eager left-assoc binary spine.
    Logical {
        op: LogicalOp,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    /// Unary minus.
    Neg(Box<Expr>),
    /// `not e` — boolean negation (prefix operator).
    Not(Box<Expr>),
    /// `if cond then a else b` — a conditional EXPRESSION (both branches
    /// required; there is no else-less form). `else if` is just an `if` in the
    /// `else_branch`, so a chain nests down the `else_branch` — only the taken
    /// branch is evaluated (see [`crate::eval`]). Both branches unify to one
    /// type, like `match` arms (see [`crate::types`]). The bool-literal
    /// `match cond with | true => a | false => b` remains valid.
    If {
        cond: Box<Expr>,
        then_branch: Box<Expr>,
        else_branch: Box<Expr>,
    },
    /// `match expr with | pattern => expr | …` — first matching arm wins,
    /// top to bottom. Arm bodies are full expressions, so a nested `match`
    /// inside an arm greedily consumes the following `|` arms — parenthesize
    /// inner matches (the F#/OCaml convention; see [`crate::parser`]).
    Match {
        scrutinee: Box<Expr>,
        arms: Vec<MatchArm>,
    },
}

/// One `requires <condition>` / `ensures <condition>`.
#[derive(Debug)]
pub struct Clause {
    pub kind: ClauseKind,
    pub expr: Expr,
    /// The condition's source on one line, for a failure to quote.
    pub text: String,
    /// The keyword through the end of the condition.
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClauseKind {
    /// Checked on entry; sees the parameters.
    Requires,
    /// Checked on return; sees the parameters and `result`.
    Ensures,
    /// Report a failed body evaluation as a totality violation.
    Total,
    /// Maximum observed fuel charged while evaluating the body.
    Within,
}

impl ClauseKind {
    /// Contextual, like `expect`: a keyword only between a function's
    /// signature and its `=>`.
    pub(crate) fn from_word(word: &str) -> Option<ClauseKind> {
        match word {
            "requires" => Some(ClauseKind::Requires),
            "ensures" => Some(ClauseKind::Ensures),
            "total" => Some(ClauseKind::Total),
            "within" => Some(ClauseKind::Within),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            ClauseKind::Requires => "requires",
            ClauseKind::Ensures => "ensures",
            ClauseKind::Total => "total",
            ClauseKind::Within => "within",
        }
    }
}

#[derive(Debug)]
pub enum StringPart {
    Text(String),
    Expr(Expr),
}

/// One `| pattern => body` arm of a `match`.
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

/// Tuple and constructor fields accept names, wildcards, literals and constructors.
#[derive(Debug)]
pub enum PatternKind {
    /// `_` — matches anything, binds nothing.
    Wildcard,
    /// A bare lowercase name — matches anything, binds it.
    Var(String),
    /// `Circle(r)` / `Point` — an uppercase name is always a constructor
    /// pattern (never a variable).
    Ctor {
        name: String,
        args: Vec<Pattern>,
    },
    /// `(x, _)` — arity must match the tuple exactly.
    Tuple(Vec<Pattern>),
    /// `[]` (empty), `[a, b]` (exact length), `[head, ..rest]` (at least
    /// `items.len()`, `rest` binds the remainder as a list). Element and
    /// tail sub-patterns are variable bindings or `_` only (like tuple/ctor
    /// patterns). `tail: None` means an exact-length match.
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

/// A lambda parameter with its optional type annotation.
#[derive(Debug)]
pub struct Param {
    /// The display name of a tuple parameter is its source pattern.
    pub name: String,
    pub pattern: Option<Pattern>,
    pub ty: Option<TypeName>,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Lt,
    Gt,
    Le,
    Ge,
    Eq,
    /// `!=` — the exact negation of [`BinOp::Eq`]: same operand rules, same
    /// errors on the same inputs.
    Ne,
}

impl BinOp {
    /// Every operator a `unit <suffix> (<op>)` may declare, in declaration
    /// order — the ONE such list, shared by the parser, the typechecker, and
    /// the interpreter's dispatch table (whose slots ARE these indices). The
    /// four arithmetic operators, then the two COMPARISON bases. Only
    /// `==` and `<` are declarable — `!=` derives from `==`, and `>`, `<=`,
    /// `>=` derive from `<` (see [`BinOp::declarable`]) — so a brand cannot
    /// declare an ordering that disagrees with itself.
    pub const DECLARABLE: [BinOp; 6] = [
        BinOp::Add,
        BinOp::Sub,
        BinOp::Mul,
        BinOp::Div,
        BinOp::Eq,
        BinOp::Lt,
    ];

    /// The declarable operator this one is implemented BY — itself for the
    /// six in [`BinOp::DECLARABLE`], and the base of a derived comparison
    /// otherwise. `!=` is `==` negated; `>` is `<` with its operands swapped,
    /// `<=` is `>` negated, and `>=` is `<` negated. One `('t, 't) => bool`
    /// implementation per brand therefore answers all four orderings, so a
    /// brand's ordering is total and self-consistent by construction.
    pub fn declarable(self) -> BinOp {
        match self {
            BinOp::Ne => BinOp::Eq,
            BinOp::Gt | BinOp::Le | BinOp::Ge => BinOp::Lt,
            other => other,
        }
    }

    /// Is this a comparison (`==`, `!=`, `<`, `>`, `<=`, `>=`)? Comparisons
    /// answer `bool` whichever brand claims them, where arithmetic answers
    /// the brand — the one place the two families diverge. Matched
    /// POSITIVELY so a future non-comparison operator cannot silently join
    /// the wrong family. [xreview: Claude Low]
    pub fn is_comparison(self) -> bool {
        matches!(
            self,
            BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge | BinOp::Eq | BinOp::Ne
        )
    }

    /// The operator's source spelling — the single source of truth for
    /// diagnostics in the typechecker and the interpreter.
    pub fn symbol(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Lt => "<",
            BinOp::Gt => ">",
            BinOp::Le => "<=",
            BinOp::Ge => ">=",
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
        }
    }
}

/// What a "this needs float operands" / "arithmetic needs numbers" error adds
/// once a UNIT BRAND is in play: which operators that brand does declare, or
/// how to declare one. Written once so the typechecker's and the interpreter's
/// twin messages cannot drift (they differ only in how the brand is named:
/// the checker knows the type, `Angle.t`; the interpreter knows the runtime
/// tag, `Angle`).
pub(crate) fn declared_operators_hint(brand: &str, declared: &[&str], op: BinOp) -> String {
    if declared.is_empty() {
        return format!(
            " — `{brand}` is a branded value with no declared operators; declare one with \
`unit <suffix> ({}) = …`",
            op.declarable().symbol()
        );
    }
    format!(
        " — `{brand}` declares {}, but not `{}`",
        declared
            .iter()
            .map(|symbol| format!("`{symbol}`"))
            .collect::<Vec<_>>()
            .join(", "),
        // The DECLARABLE spelling: a derived `>` is missing because `<` is.
        op.declarable().symbol()
    )
}

/// The short-circuiting boolean operators. `And` binds tighter than `Or`;
/// both are looser than comparisons and `not` (see [`crate::parser`]).
#[derive(Debug, Clone, Copy)]
pub enum LogicalOp {
    And,
    Or,
}

impl LogicalOp {
    /// The operator's source spelling, for diagnostics.
    pub fn symbol(self) -> &'static str {
        match self {
            LogicalOp::And => "&&",
            LogicalOp::Or => "||",
        }
    }
}
