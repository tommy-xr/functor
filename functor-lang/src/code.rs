//! Stable diagnostic codes: what tools and tests key on, so messages stay
//! free to change. Every error type carries one, as a required field.
//!
//! A code names what is wrong, not which pass noticed. Add one only for a
//! mistake a tool would handle differently, and never rename or reuse one.

macro_rules! codes {
    ($($name:ident = $text:literal, $meaning:literal;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Code {
            $(#[doc = $meaning] $name,)*
        }

        impl Code {
            pub const ALL: &'static [Code] = &[$(Code::$name,)*];

            /// The stable name (`check.type-mismatch`).
            pub fn as_str(self) -> &'static str {
                match self { $(Code::$name => $text,)* }
            }

            /// One line for the published table (docs/diagnostics.md).
            pub fn meaning(self) -> &'static str {
                match self { $(Code::$name => $meaning,)* }
            }
        }
    };
}

codes! {
    ParseUnexpected = "parse.unexpected-token", "the parser needed something else here";
    ParseString = "parse.invalid-string", "an unterminated string or interpolation, a bad escape, or an unmatched `}`";
    ParseDepth = "parse.too-deep", "an expression, type or interpolation nested past the limit";
    ParseMisplaced = "parse.misplaced", "valid syntax where it isn't allowed: a definition in a `.funi`, a `module` in a `module`, a top-level `let mut`, `open` of the module itself";
    ParseForm = "parse.invalid-form", "a construct written wrongly: `<-` for `:=`, a lowercase constructor, `Shape.Circle` for `Circle`";

    LoadUnreadable = "load.unreadable", "a project file or directory can't be read";
    LoadModuleName = "load.module-name", "a file whose name can't name a module";
    LoadCycle = "load.cycle", "files that depend on each other in a cycle";

    NameUnknown = "name.unknown", "no such value or constructor in scope";
    NameUnknownModule = "name.unknown-module", "no such module";
    NameUnknownMember = "name.unknown-member", "a module or built-in namespace that has no such member";
    NameUnknownType = "name.unknown-type", "no such type, or an undeclared type parameter";
    NameUnknownUnit = "name.unknown-unit", "a literal suffix no `unit` declares";
    NameDuplicate = "name.duplicate", "one name declared twice: definitions, fields, parameters, units";
    NameCollision = "name.collision", "an `open` or a module that brings in a name already in scope";
    NameReserved = "name.reserved", "a name the language or engine owns: `module Scene`, `type float`";

    TypeMismatch = "check.type-mismatch", "one type where another is needed";
    OperandType = "check.operand-type", "an operator on a type it doesn't take";
    NotComparable = "check.not-comparable", "`==` or `!=` on functions, engine values, or two different types";
    Ambiguous = "check.ambiguous", "a record literal or operator that fits several types: annotate it";
    Arity = "check.arity", "the wrong number of arguments, type arguments or pattern fields";
    NotCallable = "check.not-callable", "a call on something that isn't a function";
    NeedsParentheses = "check.needs-parentheses", "an operator that took more, or less, than the line reads as";
    UnknownField = "check.unknown-field", "a record type that has no such field";
    MissingField = "check.missing-field", "a record literal without one of its type's fields";
    NonExhaustive = "check.non-exhaustive", "a `match` that leaves cases out";
    ImpossiblePattern = "check.impossible-pattern", "a pattern that can never match its scrutinee";
    Mutability = "check.mutability", "assigning to a binding that isn't `let mut`, or capturing one that is";
    InvalidUnit = "check.invalid-unit", "a `unit` whose target isn't a function or constructor name, or an operator on a type it can't attach to";
    JobFunction = "check.job-function", "`Job.run` given something other than a top-level function";
    ForallCount = "check.forall-count", "a `forall` case count that is out of range, or that can't apply";

    ReadPhase = "read.wrong-phase", "files, physics, UI or launch args read where that isn't allowed, such as a file in `tick`";

    EntryContract = "entry.contract", "an entry point that is missing or has the wrong shape, such as an Effect in `init`, or that `functor.json` declares wrongly";
    RunError = "run.error", "a run-time error outside an `expect`, such as in a top-level value";
    ExpectFailed = "expect.failed", "an `expect` that is false";
    ExpectError = "expect.error", "an `expect` that hit a run-time error";
    PlayFailed = "play.failed", "`test --play` found inputs that break the game";
    AssetMissing = "asset.missing", "an `Asset.*` path or URL that doesn't exist";
    AssetUnverified = "asset.unverified", "an `Asset.*` that couldn't be checked, such as a URL while offline";
    ShellUnsupported = "shell.unsupported", "a built-in this platform's shell can't perform";
}

impl std::fmt::Display for Code {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}
