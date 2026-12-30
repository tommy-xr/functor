# Diagnostic codes

Every diagnostic carries a stable code. Key on the code: messages change freely.

- `functor --json build` / `test`: `code` on each `diagnostic` event
  ([cli-output.md](cli-output.md)), and on an `error` event about the program.
- `functor-lang check`, `ir`, `run`, `trace` and `parse`: `file:line:col: error[code]: message`.
- Editors: the language server's `code` field, and `code` in the web editor's analysis.

A code names what is wrong, not which pass noticed. Codes are never renamed or
reused; new ones may appear, so treat an unknown code as an ordinary error.

They come from `functor-lang/src/code.rs`, and every error type requires one.
This table is tested against it (`UPDATE_GOLDENS=1 cargo test -p functor-lang
--test codes` rewrites it).

The programs in `functor-lang/tests/must_reject/<code>/` and, with the engine,
`cli/tests/must_reject/<code>/` must each be rejected with that code. Every
`parse.`, `name.` and `check.` code has one.

<!-- codes: generated -->
| Code | Means |
| --- | --- |
| `parse.unexpected-token` | the parser needed something else here |
| `parse.invalid-string` | an unterminated string or interpolation, a bad escape, or an unmatched `}` |
| `parse.too-deep` | an expression, type or interpolation nested past the limit |
| `parse.misplaced` | valid syntax where it isn't allowed: a definition in a `.funi`, a `module` in a `module`, a top-level `let mut`, `open` of the module itself |
| `parse.invalid-form` | a construct written wrongly: `<-` for `:=`, a lowercase constructor, `Shape.Circle` for `Circle` |
| `load.unreadable` | a project file or directory can't be read |
| `load.module-name` | a file whose name can't name a module |
| `load.cycle` | files that depend on each other in a cycle |
| `name.unknown` | no such value or constructor in scope |
| `name.unknown-module` | no such module |
| `name.unknown-member` | a module or built-in namespace that has no such member |
| `name.unknown-type` | no such type, or an undeclared type parameter |
| `name.unknown-unit` | a literal suffix no `unit` declares |
| `name.duplicate` | one name declared twice: definitions, fields, parameters, units |
| `name.collision` | an `open` or a module that brings in a name already in scope |
| `name.reserved` | a name the language or engine owns: `module Scene`, `type float` |
| `check.type-mismatch` | one type where another is needed |
| `check.operand-type` | an operator on a type it doesn't take |
| `check.not-comparable` | `==` or `!=` on functions, engine values, or two different types |
| `check.ambiguous` | a record literal or operator that fits several types: annotate it |
| `check.arity` | the wrong number of arguments, type arguments or pattern fields |
| `check.not-callable` | a call on something that isn't a function |
| `check.needs-parentheses` | an operator that took more, or less, than the line reads as |
| `check.unknown-field` | a record type that has no such field |
| `check.missing-field` | a record literal without one of its type's fields |
| `check.non-exhaustive` | a `match` that leaves cases out |
| `check.impossible-pattern` | a pattern that can never match its scrutinee |
| `check.mutability` | assigning to a binding that isn't `let mut`, or capturing one that is |
| `check.invalid-unit` | a `unit` whose target isn't a function or constructor name, or an operator on a type it can't attach to |
| `check.job-function` | `Job.run` given something other than a top-level function |
| `check.forall-count` | a `forall` case count that is out of range, or that can't apply |
| `read.wrong-phase` | files, physics, UI or launch args read where that isn't allowed, such as a file in `tick` |
| `entry.contract` | an entry point that is missing or has the wrong shape, such as an Effect in `init`, or that `functor.json` declares wrongly |
| `run.error` | a run-time error outside an `expect`, such as in a top-level value |
| `expect.failed` | an `expect` that is false |
| `expect.error` | an `expect` that hit a run-time error |
| `play.failed` | `test --play` found inputs that break the game |
| `asset.missing` | an `Asset.*` path or URL that doesn't exist |
| `asset.unverified` | an `Asset.*` that couldn't be checked, such as a URL while offline |
| `shell.unsupported` | a built-in this platform's shell can't perform |
<!-- /codes -->
