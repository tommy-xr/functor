//! Recursive-descent parser for the B1 subset.
//!
//! Grammar (whitespace and newlines are insignificant):
//!
//! ```text
//! program   := (letDecl | typeDecl)*
//! letDecl   := "let" ident "=" expr
//! typeDecl  := "type" ident ("<" typevar ("," typevar)* ">")?
//!              "=" ("{" (ident ":" type),* "}" | variant+)
//! variant   := "|" upperIdent ("(" (ident ":" type),+ ")")?
//! type      := "(" type,* ")" "=>" type              (function: params in parens)
//!            | "(" type,* ")"                         (tuple >=2, or group of 1)
//!            | tatom
//!   (in a lambda RETURN annotation the `=>` is the body arrow, so a bare
//!    "(" … ")" is only a tuple/group — a function return type is parenthesized)
//! tatom     := typevar | ident ("<" type ("," type)* ">")?
//! expr      := letIn | assign | match | ifExpr | pipeline
//! letIn     := "let" ("mut"? ident | tuplePat) "=" expr "in" expr
//!              (a tuple-pattern let is sugar for a single-arm match)
//! assign    := ident ":=" expr ";" expr
//! match     := "match" expr "with" ("|" pattern "=>" expr)+
//! ifExpr    := "if" expr "then" expr "else" (ifExpr | expr)   (else required)
//! pattern   := "_" | lowerIdent | upperIdent ("(" subpat,+ ")")?
//!            | tuplePat | "true" | "false" | "-"? number | string
//! tuplePat  := "(" subpat ("," subpat)+ ","? ")"
//! subpat    := "_" | lowerIdent | literal | upperIdent ("(" subpat,+ ")")?
//! pipeline  := cmp ("|>" cmp)*
//! cmp       := add (("<" | ">" | "<=" | ">=" | "==" | "!=") add)*
//!                                                   (left-assoc)
//! add       := mul (("+" | "-") mul)*               (left-assoc)
//! mul       := unary (("*" | "/") unary)*           (left-assoc)
//! unary     := "-" unary | postfix
//! postfix   := primary ("(" expr,* ")" | "." ident)*
//! primary   := number | string | interpolatedString | "true" | "false" | qualifiedIdent
//!            | record | list | tuple | lambda | "(" expr ")"
//! interpolatedString := '$"' (text | "{{" | "}}" | "{" expr "}")* '"'
//! tuple     := "(" expr ("," expr)+ ","? ")"
//! record    := "{" (ident ":" expr),* "}"
//!            | "{" expr "with" (ident ":" expr),+ "}"
//! list      := "[" (expr ("," expr)* ("," ".." expr)?)? "]"   (cons if ..)
//! lambda    := "(" ((ident | tuplePat) (":" type)?),* ")" (":" type)? clause* "=>" expr
//! clause    := ("requires" | "ensures") expr | "within" NUMBER "steps" | "total"
//! ```
//!
//! Comma lists allow a trailing comma. `(` is disambiguated between lambda
//! and parenthesized expression by scanning to the matching `)`: it is a
//! lambda iff the next token is `=>` or `:` (a return-type annotation).
//!
//! **Where a clause ends.** A clause is a full expression, and ends where one
//! does: at the next `requires`/`ensures`, or at the `=>` before the body. So
//! that `requires (a > 0.0) => body` has one reading, a lambda in a clause must
//! sit inside brackets (`xs |> List.all((x) => x > 0.0)`); a `match` keeps the
//! `=>`s of its arms.
//!
//! **Greedy match arms.** Arm bodies are full expressions, so a nested
//! `match` inside an arm consumes the following `|` arms as its own —
//! parenthesize the inner match to return to the outer one (the same
//! convention as F#/OCaml). The leading `|` is required before *every* arm
//! (and every variant alternative), including the first — that keeps the
//! layout-free grammar unambiguous.

use crate::ast::*;
use crate::lexer::{describe, lex, Token, TokenKind};
use crate::reads::ReadClass;
use crate::span::Span;
use crate::{Code, ParseError};

/// Parse a whole source file into a [`Program`].
pub fn parse(src: &str) -> Result<Program, ParseError> {
    parse_with_base(src, 0)
}

/// Parse an INTERFACE file (`.funi`): top-level `let name : Type` is a bodyless
/// signature (not a definition), and a `let … = …` with a body is an error.
/// `type` declarations (including abstract) and `open` are unchanged.
pub fn parse_interface(src: &str) -> Result<Program, ParseError> {
    parse_interface_with_base(src, 0)
}

/// [`parse`] with a span base: every span is offset by `base`, placing the
/// file in a project-wide span space (see [`crate::lexer::lex`] and
/// [`crate::project`]).
pub(crate) fn parse_with_base(src: &str, base: usize) -> Result<Program, ParseError> {
    parse_impl(src, base, false)
}

/// [`parse_interface`] with a span base (the `.funi` sibling of
/// [`parse_with_base`]).
pub(crate) fn parse_interface_with_base(src: &str, base: usize) -> Result<Program, ParseError> {
    parse_impl(src, base, true)
}

fn parse_impl(src: &str, base: usize, interface: bool) -> Result<Program, ParseError> {
    let tokens = lex(src, base)?;
    Parser {
        src,
        base,
        tokens,
        pos: 0,
        depth: 0,
        interface,
        in_assign_value: 0,
        contract_at: None,
        brackets: 0,
        clause_brackets: None,
    }
    .program()
}

/// Nesting cap for the recursive entry points: pathological input
/// (`((((…))))`) must fail as a clean spanned error, not a stack overflow —
/// Functor Lang sources may be machine-generated. Each nesting level costs ~13 debug
/// frames (the operator-precedence descent — pipeline → `||` → `&&` → `not` →
/// comparison → … → primary), so the cap must fit a 2 MiB test-thread stack
/// with margin.
const MAX_DEPTH: usize = 76;

struct Parser<'s> {
    src: &'s str,
    /// Where `src` starts in the project-wide span space.
    base: usize,
    tokens: Vec<Token>,
    pos: usize,
    depth: usize,
    /// Parsing a `.funi` interface file: `let` is a bodyless signature.
    interface: bool,
    /// Nesting depth inside an assignment's VALUE (`acc := <here>; rest`).
    /// A `;` is produced by nothing but `assign`, so while this is non-zero
    /// the `;` an expression ends at may be an enclosing assignment's rather
    /// than a mistyped `<-`'s — see [`Parser::arrow_assign`], which then
    /// stays quiet. Deliberately conservative: a genuine `<-` nested inside
    /// an assignment value keeps the old (worse) error instead of risking a
    /// wrong one on valid code.
    in_assign_value: u32,
    /// Where a top-level `let`'s value starts: the one lambda that may carry
    /// `requires`/`ensures` clauses.
    contract_at: Option<usize>,
    /// How many brackets the cursor is inside.
    brackets: isize,
    /// While parsing a clause, [`Self::brackets`] where its condition starts.
    clause_brackets: Option<isize>,
}

impl Parser<'_> {
    fn peek(&self) -> &Token {
        &self.tokens[self.pos]
    }

    fn peek_kind(&self) -> &TokenKind {
        &self.tokens[self.pos].kind
    }

    /// Kind of the token `n` past the cursor, clamped to the trailing `Eof`.
    fn nth_kind(&self, n: usize) -> &TokenKind {
        let idx = (self.pos + n).min(self.tokens.len() - 1);
        &self.tokens[idx].kind
    }

    /// Consume and return the current token; never advances past `Eof`.
    fn bump(&mut self) -> Token {
        let token = self.tokens[self.pos].clone();
        match token.kind {
            TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace | TokenKind::InterpolatedOpen => {
                self.brackets += 1
            }
            TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace | TokenKind::InterpolatedClose => {
                self.brackets -= 1
            }
            _ => {}
        }
        if token.kind != TokenKind::Eof {
            self.pos += 1;
        }
        token
    }

    fn error<T>(&self, expected: &str) -> Result<T, ParseError> {
        Err(ParseError {
            code: Code::ParseUnexpected,
            message: format!("expected {expected}, found {}", describe(self.peek_kind())),
            span: self.peek().span,
        })
    }

    fn expect(&mut self, kind: TokenKind, expected: &str) -> Result<Token, ParseError> {
        if self.peek_kind() == &kind {
            Ok(self.bump())
        } else {
            self.error(expected)
        }
    }

    /// Close a generic argument list (`Box<'a>`, `List<float>`). Because `>=`
    /// lexes as ONE token, a space-free generic close followed by `=` arrives
    /// here as `>=`: split it, consuming the `>` and putting what remains back
    /// in the stream for the caller. Two shapes reach this, and both are real
    /// grammar — `type Box<'a>= …` / `let xs: List<float>= …` leave an `=`,
    /// and a return annotation (`(xs): List<float>=> xs`, lexed `>=` then `>`)
    /// leaves a `=>` reassembled from the halves.
    fn expect_generic_close(&mut self) -> Result<Token, ParseError> {
        if self.peek_kind() == &TokenKind::GtEq {
            let span = self.peek().span;
            // A `>` sitting immediately after the `>=` means the source wrote
            // `>=>`: the leftover `=` and that `>` are one fat arrow.
            let arrow_end = self
                .tokens
                .get(self.pos + 1)
                .filter(|next| next.kind == TokenKind::Gt && next.span.start == span.end)
                .map(|next| next.span.end);
            let rest = match arrow_end {
                Some(end) => {
                    self.tokens.remove(self.pos + 1);
                    Token {
                        kind: TokenKind::FatArrow,
                        span: Span::new(span.start + 1, end),
                    }
                }
                None => Token {
                    kind: TokenKind::Eq,
                    span: Span::new(span.start + 1, span.end),
                },
            };
            self.tokens[self.pos] = rest;
            return Ok(Token {
                kind: TokenKind::Gt,
                span: Span::new(span.start, span.start + 1),
            });
        }
        self.expect(TokenKind::Gt, "`,` or `>`")
    }

    /// Whether the cursor sits on a generic close — including the `>=` that a
    /// space-free `>` + `=` lexes as (see [`Self::expect_generic_close`]).
    fn at_generic_close(&self) -> bool {
        matches!(self.peek_kind(), TokenKind::Gt | TokenKind::GtEq)
    }

    fn expect_ident(&mut self, expected: &str) -> Result<(String, Span), ParseError> {
        match self.peek_kind() {
            TokenKind::Ident(name) => {
                let name = name.clone();
                Ok((name, self.bump().span))
            }
            _ => self.error(expected),
        }
    }

    fn program(&mut self) -> Result<Program, ParseError> {
        let mut items = Vec::new();
        while self.peek_kind() != &TokenKind::Eof {
            match self.peek_kind() {
                TokenKind::Let => items.push(self.let_item()?),
                TokenKind::Type => items.push(Item::Type(self.type_decl()?)),
                // `open` is contextual: only an `open` in item position is
                // the module directive, so the name stays usable elsewhere.
                TokenKind::Ident(name) if name == "open" => {
                    items.push(Item::Open(self.open_decl()?))
                }
                // `expect` is contextual the same way.
                TokenKind::Ident(name) if name == "expect" => {
                    items.push(Item::Expect(self.expect_decl()?))
                }
                // …and so is `module` (an inline module declaration).
                TokenKind::Ident(name) if name == "module" => {
                    items.push(Item::Module(self.module_decl()?))
                }
                // …and `unit` (a literal-suffix declaration). Contextual too:
                // `unit` stays usable as an ordinary name.
                TokenKind::Ident(name) if name == "unit" => {
                    items.push(self.unit_item()?)
                }
                // …and `impure` (a `.funi` signature's read classes).
                TokenKind::Ident(name) if name == "impure" => {
                    items.push(self.impure_sig()?)
                }
                _ => {
                    self.refuse_stray_clause()?;
                    return self
                        .error("`let`, `type`, `open`, `expect`, `unit`, or `module` at top level")
                }
            }
        }
        Ok(Program { items })
    }

    /// `module Server { <items> }` — an inline module. One level only, and
    /// only `let` / `type` / `expect` inside.
    fn module_decl(&mut self) -> Result<ModuleDecl, ParseError> {
        let kw = self.bump();
        if self.interface {
            return Err(ParseError {
                code: Code::ParseMisplaced,
                message: "interface files (.funi) declare signatures — inline `module` \
declarations belong in a `.fun` file"
                    .to_string(),
                span: kw.span,
            });
        }
        let (name, name_span) = self.expect_ident("a module name after `module`")?;
        if !starts_uppercase(&name) {
            return Err(ParseError {
                code: Code::ParseForm,
                message: format!(
                    "module names are capitalized: `module {}`",
                    capitalize(&name)
                ),
                span: name_span,
            });
        }
        self.expect(TokenKind::LBrace, "`{` after the module name")?;
        let mut items = Vec::new();
        while self.peek_kind() != &TokenKind::RBrace {
            match self.peek_kind() {
                TokenKind::Let => items.push(self.let_item()?),
                TokenKind::Type => items.push(Item::Type(self.type_decl()?)),
                TokenKind::Ident(kw) if kw == "expect" => {
                    items.push(Item::Expect(self.expect_decl()?))
                }
                TokenKind::Ident(kw) if kw == "module" => {
                    return Err(ParseError {
                        code: Code::ParseMisplaced,
                        message: "nested modules are not supported yet — declare \
`module` blocks at the top level of the file"
                            .to_string(),
                        span: self.peek().span,
                    })
                }
                TokenKind::Ident(kw) if kw == "open" => {
                    return Err(ParseError {
                        code: Code::ParseMisplaced,
                        message: format!(
                            "`open` inside `module {name}` is not supported yet — move it to \
the top level of the file"
                        ),
                        span: self.peek().span,
                    })
                }
                // Units are project-wide, so an inline module is never their
                // scope — declare them at the file's top level.
                TokenKind::Ident(kw) if kw == "unit" => {
                    return Err(ParseError {
                        code: Code::ParseMisplaced,
                        message: format!(
                            "`unit` inside `module {name}` is not supported — units are \
project-wide, so declare them at the top level of the file"
                        ),
                        span: self.peek().span,
                    })
                }
                _ => {
                    self.refuse_stray_clause()?;
                    return self.error("`let`, `type`, `expect`, or `}` inside a module");
                }
            }
        }
        let close = self.bump();
        Ok(ModuleDecl {
            name,
            items,
            span: kw.span.to(name_span),
            block: kw.span.to(close.span),
        })
    }

    /// `unit deg = Angle.degrees` — a literal-suffix declaration — or
    /// `unit deg (+) = Angle.add`, an operator on the brand that suffix
    /// builds. A literal's target is a possibly module-qualified NAME (never
    /// an arbitrary expression); an operator's is an ordinary expression (a
    /// name, or a lambda in a `.fun`).
    fn unit_item(&mut self) -> Result<Item, ParseError> {
        let kw = self.bump();
        let (suffix, suffix_span) = match self.peek_kind() {
            TokenKind::Ident(name) => {
                let name = name.clone();
                (name, self.bump().span)
            }
            _ => {
                return self
                    .error("a unit suffix after `unit` (e.g. `unit deg = Angle.degrees`)")
            }
        };
        // The suffix has to be able to follow digits: `90deg` must lex back to
        // this same suffix. Identifiers always do, so only the `_`-led case
        // needs teaching — it reads as a name, not a unit.
        if suffix.starts_with('_') {
            return Err(ParseError {
                code: Code::ParseForm,
                message: format!(
                    "a unit suffix starts with a letter: `{suffix}` cannot follow a number"
                ),
                span: suffix_span,
            });
        }
        // `unit deg (…)` — an operator declaration rather than the suffix's
        // own target.
        if self.peek_kind() == &TokenKind::LParen {
            return Ok(Item::UnitOp(self.unit_op_decl(kw.span, suffix, suffix_span)?));
        }
        self.expect(TokenKind::Eq, "`=` after the unit suffix")?;
        let (mut segment, mut span) =
            self.expect_ident("the name a unit literal calls (e.g. `Angle.degrees`)")?;
        let mut target = vec![segment];
        while self.peek_kind() == &TokenKind::Dot {
            self.bump();
            let (next, next_span) = self.expect_ident("a name after `.`")?;
            segment = next;
            span = span.to(next_span);
            target.push(segment);
        }
        Ok(Item::Unit(UnitDecl {
            suffix,
            target,
            target_span: span,
            span: kw.span.to(span),
        }))
    }

    /// The tail of `unit <suffix> (<op>) = <target>`, from the `(`. Six
    /// operators are declarable: the four arithmetic ones, plus `==` and `<`.
    /// The other comparisons are DERIVED (`!=` from `==`; `>`, `<=`, `>=`
    /// from `<`), so they are not declarable — see
    /// `docs/functor-lang-units.md`.
    fn unit_op_decl(
        &mut self,
        kw: Span,
        suffix: String,
        suffix_span: Span,
    ) -> Result<UnitOpDecl, ParseError> {
        self.bump();
        let op_token = self.peek();
        let op_span = op_token.span;
        let op = match op_token.kind {
            TokenKind::Plus => BinOp::Add,
            TokenKind::Minus => BinOp::Sub,
            TokenKind::Star => BinOp::Mul,
            TokenKind::Slash => BinOp::Div,
            TokenKind::EqEq => BinOp::Eq,
            TokenKind::Lt => BinOp::Lt,
            // The derived comparisons name their base, so the error can be
            // exact rather than a bare list.
            TokenKind::BangEq => {
                return Err(ParseError {
                    code: Code::ParseForm,
                    message: "`!=` is derived from `==` — declare `unit <suffix> (==)` and `!=` \
follows".to_string(),
                    span: op_span,
                })
            }
            TokenKind::Gt | TokenKind::LtEq | TokenKind::GtEq => {
                return Err(ParseError {
                    code: Code::ParseForm,
                    message: "`>`, `<=`, and `>=` are derived from `<` — declare \
`unit <suffix> (<)` and all three follow"
                        .to_string(),
                    span: op_span,
                })
            }
            _ => {
                return self.error(
                    "an operator to declare: `+`, `-`, `*`, `/`, `==`, or `<` \
(e.g. `unit deg (+) = Angle.add`)",
                )
            }
        };
        self.bump();
        self.expect(TokenKind::RParen, "`)` after the operator")?;
        self.expect(TokenKind::Eq, "`=` after the declared operator")?;
        let target = self.expr()?;
        let span = kw.to(target.span);
        Ok(UnitOpDecl {
            suffix,
            suffix_span,
            op,
            op_span,
            target,
            span,
        })
    }

    /// `open Utils` — the module name is capitalized, like the file-derived
    /// module names it refers to. A dotted `open Game.Server` names a sibling
    /// file's inline module.
    fn open_decl(&mut self) -> Result<OpenDecl, ParseError> {
        let kw = self.bump();
        let (mut module, mut module_span) = self.expect_ident("a module name after `open`")?;
        if !starts_uppercase(&module) {
            return Err(ParseError {
                code: Code::ParseForm,
                message: format!(
                    "module names are capitalized: `open {}`",
                    capitalize(&module)
                ),
                span: module_span,
            });
        }
        while self.peek_kind() == &TokenKind::Dot {
            self.bump();
            let (segment, span) = self.expect_ident("a module name after `.`")?;
            if !starts_uppercase(&segment) {
                return Err(ParseError {
                    code: Code::ParseForm,
                    message: format!("module names are capitalized: `{}`", capitalize(&segment)),
                    span,
                });
            }
            module = format!("{module}.{segment}");
            module_span = module_span.to(span);
        }
        Ok(OpenDecl {
            module,
            span: kw.span.to(module_span),
        })
    }

    /// `expect <expr>` — an inline test. The expression is full-width (a
    /// `let … in` chain works as a setup block), checked as `bool`.
    fn expect_decl(&mut self) -> Result<ExpectDecl, ParseError> {
        let kw = self.bump();
        if self.interface {
            return Err(ParseError {
                code: Code::ParseMisplaced,
                message: "interface files (.funi) declare signatures — `expect` tests belong \
in a `.fun` file"
                    .to_string(),
                span: kw.span,
            });
        }
        let (cases, binders) = if self.at_forall() {
            self.bump();
            (self.opt_case_count()?, self.forall_binders()?)
        } else {
            (None, Vec::new())
        };
        let expr = self.expr()?;
        let span = kw.span.to(expr.span);
        Ok(ExpectDecl {
            binders,
            cases,
            expr,
            span,
        })
    }

    /// `forall (x in …` or `forall 20 …` right after `expect`. Contextual:
    /// `forall` is only a keyword followed by a number or a parenthesized
    /// `name in` or `name:`, so `expect forall(x)` still calls a function named `forall`.
    fn at_forall(&self) -> bool {
        matches!(self.peek_kind(), TokenKind::Ident(word) if word == "forall")
            && (matches!(self.nth_kind(1), TokenKind::Number(_))
                || self.nth_kind(1) == &TokenKind::LParen
                    && matches!(self.nth_kind(2), TokenKind::Ident(_))
                    && matches!(self.nth_kind(3), TokenKind::In | TokenKind::Colon))
    }

    /// The `20` of `forall 20 (x in g) =>`.
    fn opt_case_count(&mut self) -> Result<Option<(usize, Span)>, ParseError> {
        let TokenKind::Number(count) = *self.peek_kind() else {
            return Ok(None);
        };
        let span = self.bump().span;
        if !(1.0..=1_000_000.0).contains(&count) || count.fract() != 0.0 {
            return Err(ParseError {
                code: Code::ForallCount,
                message: format!("a `forall` case count must be a whole number from 1 to 1000000, got {count}"),
                span,
            });
        }
        Ok(Some((count as usize, span)))
    }

    /// `(x in g, y in h) =>` — consumes through the `=>`.
    fn forall_binders(&mut self) -> Result<Vec<ForallBinder>, ParseError> {
        self.expect(TokenKind::LParen, "`(`")?;
        let mut binders: Vec<ForallBinder> = Vec::new();
        loop {
            let (name, name_span) = self.expect_ident("a binder name")?;
            let (source, end) = if let Some(ty) = self.opt_binding_annotation()? {
                let end = ty.span;
                (ForallSource::Derived(ty), end)
            } else {
                self.expect(TokenKind::In, "`in` or `:`")?;
                let expr = self.expr()?;
                let end = expr.span;
                (ForallSource::Explicit(expr), end)
            };
            binders.push(ForallBinder {
                name,
                span: name_span.to(end),
                source,
            });
            if self.peek_kind() == &TokenKind::Comma {
                self.bump();
            } else {
                break;
            }
        }
        self.expect(TokenKind::RParen, "`,` or `)`")?;
        self.expect(TokenKind::FatArrow, "`=>`")?;
        Ok(binders)
    }

    /// An optional `: Type` binding annotation between a `let` binder name and
    /// its `=`. A binding is not in return position, so a function type here
    /// needs no extra parens: `let f: (Float) => Float = …`.
    fn opt_binding_annotation(&mut self) -> Result<Option<TypeName>, ParseError> {
        if self.peek_kind() == &TokenKind::Colon {
            self.bump();
            Ok(Some(self.type_name()?))
        } else {
            Ok(None)
        }
    }

    /// A top-level `let` item — a definition (`let name [: T] = value`) in a
    /// `.fun`, or a bodyless signature (`let name : T`) in a `.funi`.
    fn let_item(&mut self) -> Result<Item, ParseError> {
        let kw = self.bump();
        if self.peek_kind() == &TokenKind::Mut {
            return Err(ParseError {
                code: Code::ParseMisplaced,
                message: "top-level bindings cannot be mutable (globals are the hot-reload \
rebind surface); `mut` is for `let mut … in …` inside a function"
                    .to_string(),
                span: self.peek().span,
            });
        }
        let (name, name_span) = self.expect_ident("a name after `let`")?;
        let ty = self.opt_binding_annotation()?;
        if self.interface {
            // `.funi`: a bodyless signature `let name : Type`.
            let ty = ty.ok_or_else(|| ParseError {
                code: Code::ParseForm,
                message: "a signature needs a type: `let name : Type`".to_string(),
                span: name_span,
            })?;
            if self.peek_kind() == &TokenKind::Eq {
                // A full-sentence message, so build the error directly rather
                // than routing through `error()`'s "expected …, found …" shape.
                return Err(ParseError {
                    code: Code::ParseMisplaced,
                    message:
                        "interface files (.funi) declare signatures, not definitions — drop the `= …`"
                            .to_string(),
                    span: self.peek().span,
                });
            }
            let ensures = if clause_kind(self.peek_kind()) == Some(ClauseKind::Ensures) {
                if ty.name != "=>" {
                    return self.error("a function signature before `ensures`");
                }
                let start = self.bump().span;
                let from = self.pos;
                let expr = self.expr()?;
                // A host check must not make another host call or read mutable state.
                let mut pending = vec![&expr];
                while let Some(node) = pending.pop() {
                    match &node.kind {
                        ExprKind::Ident(path) if path.len() == 1 && path[0] == "result" => {}
                        ExprKind::Number(_) | ExprKind::Bool(_) | ExprKind::String(_) => {}
                        ExprKind::Neg(e) | ExprKind::Not(e) => pending.push(e),
                        ExprKind::Logical { lhs, rhs, .. } | ExprKind::Binary { lhs, rhs, .. } => {
                            pending.push(lhs);
                            pending.push(rhs);
                        }
                        _ => return Err(ParseError {
                            code: Code::ParseForm,
                            message: "a host `ensures` can use only `result`, literals and operators".into(),
                            span: node.span,
                        }),
                    }
                }
                Some(Clause {
                    kind: ClauseKind::Ensures,
                    text: self.one_line(from..self.pos),
                    span: start.to(expr.span),
                    expr,
                })
            } else {
                None
            };
            let span = kw.span.to(ensures.as_ref().map_or(ty.span, |c| c.span));
            return Ok(Item::Sig(SigDecl {
                ensures,
                name,
                ty,
                reads: Vec::new(),
                span,
            }));
        }
        self.expect(TokenKind::Eq, "`=`")?;
        self.contract_at = Some(self.pos);
        let value = self.expr()?;
        let span = kw.span.to(value.span);
        Ok(Item::Let(LetDecl {
            name,
            ty,
            value,
            span,
        }))
    }

    /// `impure[file]` above a `.funi` signature: the ambient host state the
    /// built-in reads when called (see [`crate::reads`]).
    fn impure_sig(&mut self) -> Result<Item, ParseError> {
        let kw = self.bump();
        if !self.interface {
            return Err(ParseError {
                code: Code::ParseMisplaced,
                message: "`impure[…]` declares what a host built-in reads, in a `.funi` \
interface — `.fun` code is never annotated"
                    .to_string(),
                span: kw.span,
            });
        }
        self.expect(TokenKind::LBracket, "`[` after `impure`")?;
        let mut reads = Vec::new();
        loop {
            let (name, span) = self.expect_ident("a read class (`file`, `physics`, `ui`)")?;
            let Some(class) = ReadClass::from_name(&name) else {
                let known: Vec<&str> = ReadClass::ALL.iter().map(|c| c.name()).collect();
                return Err(ParseError {
                    code: Code::ParseForm,
                    message: format!(
                        "unknown read class `{name}` — the registered classes are {}",
                        known.join(", ")
                    ),
                    span,
                });
            };
            if reads.contains(&class) {
                return Err(ParseError {
                    code: Code::NameDuplicate,
                    message: format!("read class `{name}` is listed twice"),
                    span,
                });
            }
            reads.push(class);
            if self.peek_kind() != &TokenKind::Comma {
                break;
            }
            self.bump();
        }
        self.expect(TokenKind::RBracket, "`]` after the read classes")?;
        if self.peek_kind() != &TokenKind::Let {
            return self.error("a `let name : Type` signature after `impure[…]`");
        }
        let Item::Sig(sig) = self.let_item()? else {
            unreachable!("an interface `let` parses as a signature");
        };
        Ok(Item::Sig(SigDecl {
            reads,
            span: kw.span.to(sig.span),
            ..sig
        }))
    }

    fn type_decl(&mut self) -> Result<TypeDecl, ParseError> {
        let kw = self.bump();
        let (name, name_span) = self.expect_ident("a name after `type`")?;
        let mut end_span = name_span;
        // Optional type parameters: `type Box<'a, 'b> = …` — apostrophe-prefixed
        // type variables, like annotation type variables.
        let mut params = Vec::new();
        if self.peek_kind() == &TokenKind::Lt {
            self.bump();
            loop {
                let (param, param_span) = match self.peek_kind() {
                    TokenKind::TypeVar(name) => {
                        let name = name.clone();
                        (name, self.bump().span)
                    }
                    _ => return self.error("a type parameter (e.g. `'a`)"),
                };
                if params.contains(&param) {
                    return Err(ParseError {
                        code: Code::NameDuplicate,
                        message: format!("duplicate type parameter `{param}`"),
                        span: param_span,
                    });
                }
                params.push(param);
                if self.peek_kind() == &TokenKind::Comma {
                    self.bump();
                    if self.at_generic_close() {
                        break; // trailing comma
                    }
                } else {
                    break;
                }
            }
            end_span = self.expect_generic_close()?.span;
        }
        // No `= body` → an ABSTRACT type: an opaque nominal (`type SceneNode`),
        // no fields or constructors — host code produces/consumes its values.
        if self.peek_kind() != &TokenKind::Eq {
            // A `{`/`|` here means a forgotten `=` (`type P { … }`), not an
            // abstract type — keep the targeted diagnostic instead of letting
            // the body surface as a confusing top-level error.
            if matches!(self.peek_kind(), TokenKind::LBrace | TokenKind::Pipe) {
                return self.error("`=` before the type body");
            }
            return Ok(TypeDecl {
                name,
                params,
                body: TypeBody::Abstract,
                span: kw.span.to(end_span),
            });
        }
        self.bump(); // `=`
        // `type t = host` — an abstract type whose values are opaque HOST
        // values (see `TypeBody::Host`). Contextual, like `unit`/`open`, so
        // `host` stays usable as an ordinary name everywhere else.
        if matches!(self.peek_kind(), TokenKind::Ident(name) if name == "host") {
            let end = self.bump().span;
            if !self.interface {
                return Err(ParseError {
                    code: Code::ParseMisplaced,
                    message: "`= host` marks a type whose values come from the ENGINE, so it \
belongs in an interface (.funi) file — a `.fun` type is ordinary data"
                        .to_string(),
                    span: end,
                });
            }
            return Ok(TypeDecl {
                name,
                params,
                body: TypeBody::Host,
                span: kw.span.to(end),
            });
        }
        match self.peek_kind() {
            TokenKind::LBrace => {
                self.bump();
                let mut fields = Vec::new();
                while self.peek_kind() != &TokenKind::RBrace {
                    let (field_name, field_span) = self.expect_ident("a field name")?;
                    self.expect(TokenKind::Colon, "`:` after field name")?;
                    let ty = self.type_name()?;
                    fields.push(FieldTy {
                        span: field_span.to(ty.span),
                        name: field_name,
                        ty,
                    });
                    if self.peek_kind() == &TokenKind::Comma {
                        self.bump();
                    } else {
                        break;
                    }
                }
                let close = self.expect(TokenKind::RBrace, "`,` or `}`")?;
                Ok(TypeDecl {
                    name,
                    params,
                    body: TypeBody::Record(fields),
                    span: kw.span.to(close.span),
                })
            }
            TokenKind::Pipe => {
                let mut variants = Vec::new();
                while self.peek_kind() == &TokenKind::Pipe {
                    self.bump();
                    variants.push(self.variant_decl()?);
                }
                let span = kw
                    .span
                    .to(variants.last().expect("at least one variant").span);
                Ok(TypeDecl {
                    name,
                    params,
                    body: TypeBody::Variants(variants),
                    span,
                })
            }
            // A leading `|` is required before every alternative, including
            // the first (see the module docs).
            _ => self.error("`{` (a record type) or `|` (a variant alternative)"),
        }
    }

    /// One `Ctor(name: Type, …)` / `Ctor` alternative (its leading `|`
    /// already consumed).
    fn variant_decl(&mut self) -> Result<VariantDecl, ParseError> {
        let (name, name_span) = self.expect_ident("a constructor name after `|`")?;
        if !starts_uppercase(&name) {
            return Err(ParseError {
                code: Code::ParseForm,
                message: format!("constructor name `{name}` must start uppercase"),
                span: name_span,
            });
        }
        let mut fields = Vec::new();
        let mut span = name_span;
        if self.peek_kind() == &TokenKind::LParen {
            self.bump();
            loop {
                let (field_name, field_span) = self.expect_ident("a field name")?;
                self.expect(TokenKind::Colon, "`:` after field name")?;
                let ty = self.type_name()?;
                fields.push(FieldTy {
                    span: field_span.to(ty.span),
                    name: field_name,
                    ty,
                });
                if self.peek_kind() == &TokenKind::Comma {
                    self.bump();
                    if self.peek_kind() == &TokenKind::RParen {
                        break; // trailing comma
                    }
                } else {
                    break;
                }
            }
            let close = self.expect(TokenKind::RParen, "`,` or `)`")?;
            span = name_span.to(close.span);
        }
        Ok(VariantDecl { name, fields, span })
    }

    /// A type expression: a function type `(A, B) => C`, a tuple `(A, B)`, a
    /// parenthesized group `(A)`, or an atom (`Float`, `List<Float>`). Tuples
    /// and functions share the `( … )` head; a trailing `=>` decides between
    /// them (ReasonML's rule). Structural types are encoded on [`TypeName`]
    /// under reserved names an identifier can never lex as — `*` for tuples,
    /// `=>` for functions (args = `[params…, ret]`) — so downstream passes
    /// that carry `TypeName` verbatim need no new shape.
    fn type_name(&mut self) -> Result<TypeName, ParseError> {
        self.type_expr(true)
    }

    /// A type-return annotation (`): T => body`). Like [`Self::type_name`] but
    /// a bare `( … )` is only ever a tuple or group — never a function —
    /// because the `=>` right after it is the lambda body arrow, not a
    /// function type arrow. A function *return* type must be parenthesized:
    /// `(): ((A) => B) => body`.
    fn type_return(&mut self) -> Result<TypeName, ParseError> {
        self.type_expr(false)
    }

    /// The depth-guarded entry to type parsing. `allow_fn` gates whether a
    /// top-level `( … ) =>` forms a function type (false in return position).
    fn type_expr(&mut self, allow_fn: bool) -> Result<TypeName, ParseError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(ParseError {
                code: Code::ParseDepth,
                message: "type nested too deeply".to_string(),
                span: self.peek().span,
            });
        }
        let ty = self.type_prefix(allow_fn)?;
        self.depth -= 1;
        Ok(ty)
    }

    /// The type-expression body. `allow_fn` gates whether a `( … )` followed
    /// by `=>` forms a function type (false only in return position).
    fn type_prefix(&mut self, allow_fn: bool) -> Result<TypeName, ParseError> {
        if self.peek_kind() != &TokenKind::LParen {
            return self.type_atom();
        }
        let open = self.bump(); // `(`

        // `()` is meaningful only as a zero-argument function type `() => R`.
        if self.peek_kind() == &TokenKind::RParen {
            let close = self.bump();
            if allow_fn && self.peek_kind() == &TokenKind::FatArrow {
                self.bump();
                let ret = self.type_name()?;
                let span = open.span.to(ret.span);
                return Ok(TypeName {
                    name: "=>".to_string(),
                    args: vec![ret],
                    span,
                });
            }
            return Err(ParseError {
                code: Code::ParseForm,
                message: "`()` is only valid as a zero-argument function type, `() => …`"
                    .to_string(),
                span: open.span.to(close.span),
            });
        }

        // A comma-separated list of types.
        let mut elems = vec![self.type_name()?];
        while self.peek_kind() == &TokenKind::Comma {
            self.bump();
            if self.peek_kind() == &TokenKind::RParen {
                break; // trailing comma
            }
            elems.push(self.type_name()?);
        }
        let close = self.expect(TokenKind::RParen, "`,` or `)`")?;

        // `( params ) => ret` — a function type (params position only).
        if allow_fn && self.peek_kind() == &TokenKind::FatArrow {
            self.bump();
            let ret = self.type_name()?;
            let span = open.span.to(ret.span);
            elems.push(ret);
            return Ok(TypeName {
                name: "=>".to_string(),
                args: elems,
                span,
            });
        }
        // `(A, B)` — a tuple.
        if elems.len() >= 2 {
            return Ok(TypeName {
                name: "*".to_string(),
                args: elems,
                span: open.span.to(close.span),
            });
        }
        // `(A)` — grouping; widen the span to include the parens.
        let mut inner = elems.pop().expect("one element");
        inner.span = open.span.to(close.span);
        Ok(inner)
    }

    /// A type-position name, possibly module-qualified: `Shape`,
    /// `Utils.Shape`, or `Game.Server.Cmd` (a sibling file's inline module).
    /// The dotted form is kept as a single dotted [`TypeName::name`];
    /// lowering canonicalizes it against the project (see `crate::lower`).
    fn qualified_type_head(&mut self) -> Result<(String, Span), ParseError> {
        let (mut name, mut span) = self.expect_ident("a type name")?;
        while starts_uppercase(&name)
            && self.peek_kind() == &TokenKind::Dot
            && matches!(self.nth_kind(1), TokenKind::Ident(_))
        {
            self.bump();
            let (member, member_span) = self.expect_ident("a type name after `.`")?;
            name = format!("{name}.{member}");
            span = span.to(member_span);
        }
        Ok((name, span))
    }

    /// A named type with optional generic args (`Float`, `List<Float>`,
    /// `Utils.Shape`) — the atomic, non-parenthesized case of [`type_prefix`].
    fn type_atom(&mut self) -> Result<TypeName, ParseError> {
        // A type variable (`'a`) — marked by the leading apostrophe (kept in
        // the name so the checker can distinguish it); it takes no arguments.
        if let TokenKind::TypeVar(name) = self.peek_kind() {
            let name = name.clone();
            let span = self.bump().span;
            return Ok(TypeName {
                name,
                args: Vec::new(),
                span,
            });
        }
        let (name, mut span) = self.qualified_type_head()?;
        let mut args = Vec::new();
        if self.peek_kind() == &TokenKind::Lt {
            self.bump();
            loop {
                args.push(self.type_name()?);
                if self.peek_kind() == &TokenKind::Comma {
                    self.bump();
                    if self.at_generic_close() {
                        break; // trailing comma
                    }
                } else {
                    break;
                }
            }
            let close = self.expect_generic_close()?;
            span = span.to(close.span);
        }
        Ok(TypeName { name, args, span })
    }

    fn expr(&mut self) -> Result<Expr, ParseError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(ParseError {
                code: Code::ParseDepth,
                message: "expression nested too deeply".to_string(),
                span: self.peek().span,
            });
        }
        let result = match self.peek_kind() {
            TokenKind::Let => self.let_in(),
            TokenKind::Match => self.match_expr(),
            TokenKind::If => self.if_expr(),
            TokenKind::Ident(_) if self.nth_kind(1) == &TokenKind::ColonEq => self.assign(),
            _ => {
                let start = self.pos;
                let expr = self.pipeline();
                // A stray `:=` after a non-name expression would otherwise
                // surface as a baffling error at the enclosing context.
                if expr.is_ok() && self.peek_kind() == &TokenKind::ColonEq {
                    self.error("nothing (assignment targets must be a bare `let mut` name)")
                        .map_err(|e| ParseError { code: Code::ParseForm, ..e })
                } else if expr.is_ok() && self.peek_kind() == &TokenKind::Semi {
                    // `acc <- acc + 1.0;` lexes as the comparison
                    // `acc < (-acc + 1.0)`, which parses fine and only dies at
                    // the `;` — far from the mistake. Teach it here.
                    match self.arrow_assign(start) {
                        Some(span) => Err(ParseError {
                            code: Code::ParseForm,
                            message: "assignment is `:=`, not `<-` (`<-` is reserved for future \
do-binds)"
                                .to_string(),
                            span,
                        }),
                        None => expr,
                    }
                } else {
                    expr
                }
            }
        };
        self.depth -= 1;
        result
    }

    /// Did the expression starting at `start` open with `name<-` — an F#-style
    /// assignment? The lexer has no `<-` token, so it arrives as `<` then `-`
    /// and the whole thing parses as a comparison against a negation; only the
    /// caller's trailing `;` reveals that an assignment was meant. Both halves
    /// of the tell are required, and the pair must be ADJACENT in the source,
    /// so a real `a < -b` comparison (and `a <- b` with no `;` after it) is
    /// untouched. Returns the `<-` span.
    fn arrow_assign(&self, start: usize) -> Option<Span> {
        // The `;` we are standing on may be the terminator of an ENCLOSING
        // assignment, in which case this expression is that assignment's
        // value (possibly several `let … in` / `if` levels down) and the
        // comparison is exactly what was meant. Someone already writing `:=`
        // is never taught `:=`.
        if self.in_assign_value > 0 {
            return None;
        }
        let name = self.tokens.get(start)?;
        let lt = self.tokens.get(start + 1)?;
        let minus = self.tokens.get(start + 2)?;
        let adjacent = lt.span.end == minus.span.start;
        if matches!(name.kind, TokenKind::Ident(_))
            && lt.kind == TokenKind::Lt
            && minus.kind == TokenKind::Minus
            && adjacent
        {
            Some(lt.span.to(minus.span))
        } else {
            None
        }
    }

    /// `let [mut] name = value in body` — expression-level binding.
    fn let_in(&mut self) -> Result<Expr, ParseError> {
        let kw = self.bump();
        let mutable = if self.peek_kind() == &TokenKind::Mut {
            self.bump();
            true
        } else {
            false
        };
        // Destructuring: `let (a, b) = e in body` is sugar for a
        // single-arm match (sub-patterns are irrefutable, so the arm always
        // matches a tuple of the right arity).
        if self.peek_kind() == &TokenKind::LParen {
            if mutable {
                return Err(ParseError {
                    code: Code::ParseForm,
                    message: "`mut` cannot destructure — bind a name, or use plain `let`"
                        .to_string(),
                    span: self.peek().span,
                });
            }
            let pattern = self.tuple_pattern(false)?;
            self.expect(TokenKind::Eq, "`=`")?;
            let value = self.expr()?;
            self.expect(TokenKind::In, "`in`")?;
            let body = self.expr()?;
            let span = kw.span.to(body.span);
            let arm_span = pattern.span.to(body.span);
            return Ok(Expr {
                kind: ExprKind::Match {
                    scrutinee: Box::new(value),
                    arms: vec![MatchArm {
                        pattern,
                        body,
                        span: arm_span,
                    }],
                },
                span,
            });
        }
        let (name, _) = self.expect_ident("a name after `let`")?;
        let ty = self.opt_binding_annotation()?;
        self.expect(TokenKind::Eq, "`=`")?;
        let value = self.expr()?;
        self.expect(TokenKind::In, "`in`")?;
        let body = self.expr()?;
        let span = kw.span.to(body.span);
        Ok(Expr {
            kind: ExprKind::Let {
                mutable,
                name,
                ty,
                value: Box::new(value),
                body: Box::new(body),
            },
            span,
        })
    }

    /// `name := value; rest` — the assignment always carries its
    /// continuation (see the AST docs).
    fn assign(&mut self) -> Result<Expr, ParseError> {
        let (name, name_span) = self.expect_ident("a name")?;
        self.expect(TokenKind::ColonEq, "`:=`")?;
        // The value's `;` terminator is this assignment's, at whatever depth
        // the value's tail expression ends — see `arrow_assign`.
        self.in_assign_value += 1;
        let value = self.expr();
        self.in_assign_value -= 1;
        let value = value?;
        self.expect(
            TokenKind::Semi,
            "`;` (an assignment carries its continuation)",
        )?;
        let rest = self.expr()?;
        let span = name_span.to(rest.span);
        Ok(Expr {
            kind: ExprKind::Assign {
                name,
                value: Box::new(value),
                rest: Box::new(rest),
            },
            span,
        })
    }

    /// `match expr with | pattern => expr | …` — lowest-precedence, like
    /// let-in. Arm bodies are full expressions, so arms are consumed
    /// greedily (see the module docs).
    fn match_expr(&mut self) -> Result<Expr, ParseError> {
        let kw = self.bump();
        let scrutinee = self.expr()?;
        self.expect(TokenKind::With, "`with` after the match scrutinee")?;
        if self.peek_kind() != &TokenKind::Pipe {
            // A leading `|` is required before every arm, including the first.
            return self.error("`|` to begin a match arm");
        }
        let mut arms = Vec::new();
        while self.peek_kind() == &TokenKind::Pipe {
            let bar = self.bump();
            let pattern = self.pattern()?;
            self.expect(TokenKind::FatArrow, "`=>` after the pattern")?;
            let body = self.expr()?;
            arms.push(MatchArm {
                span: bar.span.to(body.span),
                pattern,
                body,
            });
        }
        let span = kw.span.to(arms.last().expect("at least one arm").span);
        Ok(Expr {
            kind: ExprKind::Match {
                scrutinee: Box::new(scrutinee),
                arms,
            },
            span,
        })
    }

    /// `if cond then a else b` — a conditional EXPRESSION. `else` is required
    /// (Functor Lang has no else-less `if`: it is an expression, so both
    /// branches must yield a value). `else if` is just an `if` in the `else`
    /// position — no `elif` keyword. The chain is collected ITERATIVELY (a
    /// loop, not recursion through `expr()`), so an arbitrarily long
    /// `else if …` chain grows neither the parser's `depth` guard nor the host
    /// stack; the right-nested AST is then folded from the back.
    fn if_expr(&mut self) -> Result<Expr, ParseError> {
        // Each link: (if-keyword span, condition, then-branch).
        let mut links: Vec<(Span, Expr, Expr)> = Vec::new();
        let mut kw = self.bump(); // the leading `if`
        let else_branch = loop {
            let cond = self.expr()?;
            self.expect(TokenKind::Then, "`then` after the `if` condition")?;
            let then_branch = self.expr()?;
            // `else` is required — an `if` is an expression, so it must yield a
            // value on both paths (there is no else-less form).
            self.expect(
                TokenKind::Else,
                "`else` (an `if` is an expression — it needs both a `then` \
and an `else` branch)",
            )?;
            links.push((kw.span, cond, then_branch));
            // `else if` continues the chain iteratively; any other `else`
            // body is the final branch.
            if self.peek_kind() == &TokenKind::If {
                kw = self.bump();
            } else {
                break self.expr()?;
            }
        };
        // Fold from the innermost link out: each `if` node spans its own
        // keyword through the accumulated else-branch.
        let mut acc = else_branch;
        for (kw_span, cond, then_branch) in links.into_iter().rev() {
            let span = kw_span.to(acc.span);
            acc = Expr {
                kind: ExprKind::If {
                    cond: Box::new(cond),
                    then_branch: Box::new(then_branch),
                    else_branch: Box::new(acc),
                },
                span,
            };
        }
        Ok(acc)
    }

    fn pattern(&mut self) -> Result<Pattern, ParseError> {
        // A leading `-` folds into a number literal — patterns contain no
        // expressions, so this is the only unary minus they need.
        if self.peek_kind() == &TokenKind::Minus {
            if let TokenKind::Number(n) = self.nth_kind(1) {
                let n = *n;
                let minus = self.bump();
                let number = self.bump();
                return Ok(Pattern {
                    kind: PatternKind::Number(-n),
                    span: minus.span.to(number.span),
                });
            }
        }
        let span = self.peek().span;
        let kind = match self.peek_kind() {
            TokenKind::Number(n) => {
                let n = *n;
                self.bump();
                PatternKind::Number(n)
            }
            TokenKind::Str(s) => {
                let s = s.clone();
                self.bump();
                PatternKind::String(s)
            }
            TokenKind::True => {
                self.bump();
                PatternKind::Bool(true)
            }
            TokenKind::False => {
                self.bump();
                PatternKind::Bool(false)
            }
            TokenKind::Ident(name) if name == "_" => {
                self.bump();
                PatternKind::Wildcard
            }
            TokenKind::Ident(name) if !starts_uppercase(name) => {
                let name = name.clone();
                self.bump();
                PatternKind::Var(name)
            }
            // Uppercase: always a constructor pattern, never a variable.
            TokenKind::Ident(_) => return self.ctor_pattern(),
            TokenKind::LParen => return self.tuple_pattern(false),
            TokenKind::LBracket => return self.list_pattern(),
            _ => return self.error("a pattern"),
        };
        Ok(Pattern { kind, span })
    }

    /// `[]` / `[a, b]` / `[head, ..rest]` — element and tail sub-patterns
    /// are variable bindings or `_` only. `..rest` (last) binds the
    /// remainder as a list; without it, the length must match exactly.
    fn list_pattern(&mut self) -> Result<Pattern, ParseError> {
        let open = self.expect(TokenKind::LBracket, "`[`")?;
        let mut items = Vec::new();
        let mut tail = None;
        while self.peek_kind() != &TokenKind::RBracket {
            if self.peek_kind() == &TokenKind::DotDot {
                self.bump();
                tail = Some(Box::new(self.binding_pattern("a binding name or `_` (list patterns do not nest)")?));
                break;
            }
            items.push(self.binding_pattern("a binding name or `_` (list patterns do not nest)")?);
            if self.peek_kind() == &TokenKind::Comma {
                self.bump();
            } else {
                break;
            }
        }
        let close = self.expect(TokenKind::RBracket, "`,`, `..`, or `]`")?;
        Ok(Pattern {
            kind: PatternKind::List { items, tail },
            span: open.span.to(close.span),
        })
    }

    /// `(x, _)` / `(a, b, c)` — names, wildcards, literals or constructors
    /// only (like ctor patterns); at least two elements.
    fn tuple_pattern(&mut self, bindings_only: bool) -> Result<Pattern, ParseError> {
        let open = self.expect(TokenKind::LParen, "`(`")?;
        let mut args = Vec::new();
        loop {
            args.push(if bindings_only {
                self.binding_pattern("a tuple parameter name or `_`")?
            } else {
                self.sub_pattern()?
            });
            if self.peek_kind() == &TokenKind::Comma {
                self.bump();
                if self.peek_kind() == &TokenKind::RParen {
                    break; // trailing comma
                }
            } else {
                break;
            }
        }
        let close = self.expect(TokenKind::RParen, "`,` or `)`")?;
        if args.len() < 2 {
            return Err(ParseError {
                code: Code::ParseForm,
                message: "a tuple pattern needs at least two elements".to_string(),
                span: open.span.to(close.span),
            });
        }
        Ok(Pattern {
            kind: PatternKind::Tuple(args),
            span: open.span.to(close.span),
        })
    }

    /// `Circle(r, _)` / `Point`.
    fn ctor_pattern(&mut self) -> Result<Pattern, ParseError> {
        let (mut name, mut name_span) = self.expect_ident("a constructor name")?;
        // Module-qualified: `Utils.Circle(r)`, or `Game.Server.Spawn(id)` for
        // a sibling file's inline module — like qualified type names.
        while self.peek_kind() == &TokenKind::Dot && matches!(self.nth_kind(1), TokenKind::Ident(_))
        {
            self.bump();
            let (member, member_span) = self.expect_ident("a constructor name after `.`")?;
            name = format!("{name}.{member}");
            name_span = name_span.to(member_span);
        }
        let mut args = Vec::new();
        let mut span = name_span;
        if self.peek_kind() == &TokenKind::LParen {
            self.bump();
            loop {
                args.push(self.sub_pattern()?);
                if self.peek_kind() == &TokenKind::Comma {
                    self.bump();
                    if self.peek_kind() == &TokenKind::RParen {
                        break; // trailing comma
                    }
                } else {
                    break;
                }
            }
            let close = self.expect(TokenKind::RParen, "`,` or `)`")?;
            span = name_span.to(close.span);
        }
        Ok(Pattern {
            kind: PatternKind::Ctor { name, args },
            span,
        })
    }

    /// Constructors can nest inside tuples and constructors. Keep lists
    /// and tuple products at the top level.
    fn sub_pattern(&mut self) -> Result<Pattern, ParseError> {
        if matches!(self.peek_kind(), TokenKind::LParen | TokenKind::LBracket) {
            return self.error("a binding name, `_`, a literal, or a constructor");
        }
        if self.depth >= MAX_DEPTH {
            return Err(ParseError {
                code: Code::ParseDepth,
                message: "pattern nested too deeply".to_string(),
                span: self.peek().span,
            });
        }
        self.depth += 1;
        let pattern = self.pattern();
        self.depth -= 1;
        pattern
    }

    /// List coverage relies on length alone. A parameter also has to match
    /// every value of its type, so both accept only names and wildcards.
    fn binding_pattern(&mut self, expected: &str) -> Result<Pattern, ParseError> {
        let span = self.peek().span;
        let kind = match self.peek_kind() {
            TokenKind::Ident(name) if name == "_" => {
                self.bump();
                PatternKind::Wildcard
            }
            TokenKind::Ident(name) if !starts_uppercase(name) => {
                let name = name.clone();
                self.bump();
                PatternKind::Var(name)
            }
            _ => return self.error(expected),
        };
        Ok(Pattern { kind, span })
    }

    fn pipeline(&mut self) -> Result<Expr, ParseError> {
        let head = self.logic_or()?;
        if self.peek_kind() != &TokenKind::PipeGt {
            return Ok(head);
        }
        let mut stages = Vec::new();
        while self.peek_kind() == &TokenKind::PipeGt {
            self.bump();
            stages.push(self.logic_or()?);
        }
        let span = head
            .span
            .to(stages.last().expect("at least one stage").span);
        Ok(Expr {
            kind: ExprKind::Pipeline {
                head: Box::new(head),
                stages,
            },
            span,
        })
    }

    /// `a || b` — left-assoc, looser than `&&`. Short-circuit semantics live
    /// in eval; the parser only records the tree. The loop is inlined (rather
    /// than a shared helper) to keep the per-level frame cost — which the
    /// `MAX_DEPTH` guard is calibrated against — small.
    fn logic_or(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.logic_and()?;
        while self.peek_kind() == &TokenKind::PipePipe {
            self.bump();
            let rhs = self.logic_and()?;
            let span = lhs.span.to(rhs.span);
            lhs = Expr {
                kind: ExprKind::Logical {
                    op: LogicalOp::Or,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        Ok(lhs)
    }

    /// `a && b` — left-assoc, tighter than `||`, looser than `not`/comparison.
    fn logic_and(&mut self) -> Result<Expr, ParseError> {
        let mut lhs = self.logic_not()?;
        while self.peek_kind() == &TokenKind::AmpAmp {
            self.bump();
            let rhs = self.logic_not()?;
            let span = lhs.span.to(rhs.span);
            lhs = Expr {
                kind: ExprKind::Logical {
                    op: LogicalOp::And,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
        Ok(lhs)
    }

    /// `not e` — prefix boolean negation, binding looser than comparison (so
    /// `not a == b` is `not (a == b)`) but tighter than `&&`. Iterative so a
    /// `not not not …` chain can't grow the host stack past the depth guard.
    fn logic_not(&mut self) -> Result<Expr, ParseError> {
        let mut not_spans = Vec::new();
        while self.peek_kind() == &TokenKind::Not {
            not_spans.push(self.bump().span);
        }
        let mut expr = self.comparison()?;
        for not_span in not_spans.into_iter().rev() {
            let span = not_span.to(expr.span);
            expr = Expr {
                kind: ExprKind::Not(Box::new(expr)),
                span,
            };
        }
        Ok(expr)
    }

    fn comparison(&mut self) -> Result<Expr, ParseError> {
        use TokenKind::*;
        self.left_assoc(
            &[
                (Lt, BinOp::Lt),
                (Gt, BinOp::Gt),
                (LtEq, BinOp::Le),
                (GtEq, BinOp::Ge),
                (EqEq, BinOp::Eq),
                (BangEq, BinOp::Ne),
            ],
            Self::additive,
        )
    }

    fn additive(&mut self) -> Result<Expr, ParseError> {
        use TokenKind::*;
        self.left_assoc(
            &[(Plus, BinOp::Add), (Minus, BinOp::Sub)],
            Self::multiplicative,
        )
    }

    fn multiplicative(&mut self) -> Result<Expr, ParseError> {
        use TokenKind::*;
        self.left_assoc(&[(Star, BinOp::Mul), (Slash, BinOp::Div)], Self::unary)
    }

    fn left_assoc(
        &mut self,
        ops: &[(TokenKind, BinOp)],
        next: fn(&mut Self) -> Result<Expr, ParseError>,
    ) -> Result<Expr, ParseError> {
        let mut lhs = next(self)?;
        loop {
            let Some((_, op)) = ops.iter().find(|(kind, _)| kind == self.peek_kind()) else {
                return Ok(lhs);
            };
            let op = *op;
            self.bump();
            let rhs = next(self)?;
            let span = lhs.span.to(rhs.span);
            lhs = Expr {
                kind: ExprKind::Binary {
                    op,
                    lhs: Box::new(lhs),
                    rhs: Box::new(rhs),
                },
                span,
            };
        }
    }

    // Iterative (not recursive) so `----x` chains can't grow the stack past
    // the `expr` depth guard.
    fn unary(&mut self) -> Result<Expr, ParseError> {
        // A minus directly on a UNIT LITERAL folds into the literal, as it
        // does in number patterns: `-90deg` is `Angle.degrees(-90.0)`, not a
        // negation of the branded value it would build (branded values have
        // no arithmetic — see `docs/functor-lang-units.md`).
        if self.peek_kind() == &TokenKind::Minus {
            if let TokenKind::NumberUnit(value, suffix) = self.nth_kind(1) {
                let (value, suffix) = (-*value, suffix.clone());
                let minus = self.bump();
                let literal = self.bump();
                return Ok(Expr {
                    kind: ExprKind::NumberUnit { value, suffix },
                    span: minus.span.to(literal.span),
                });
            }
        }
        let mut minus_spans = Vec::new();
        while self.peek_kind() == &TokenKind::Minus {
            minus_spans.push(self.bump().span);
        }
        let mut expr = self.postfix()?;
        for minus_span in minus_spans.into_iter().rev() {
            let span = minus_span.to(expr.span);
            expr = Expr {
                kind: ExprKind::Neg(Box::new(expr)),
                span,
            };
        }
        Ok(expr)
    }

    fn postfix(&mut self) -> Result<Expr, ParseError> {
        let mut expr = self.primary()?;
        loop {
            match self.peek_kind() {
                TokenKind::LParen => {
                    self.bump();
                    let mut args = Vec::new();
                    while self.peek_kind() != &TokenKind::RParen {
                        args.push(self.expr()?);
                        if self.peek_kind() == &TokenKind::Comma {
                            self.bump();
                        } else {
                            break;
                        }
                    }
                    let close = self.expect(TokenKind::RParen, "`,` or `)`")?;
                    let span = expr.span.to(close.span);
                    expr = Expr {
                        kind: ExprKind::Call {
                            callee: Box::new(expr),
                            args,
                        },
                        span,
                    };
                }
                TokenKind::Dot => {
                    self.bump();
                    let (field, field_span) = self.expect_ident("a field name after `.`")?;
                    let span = expr.span.to(field_span);
                    expr = Expr {
                        kind: ExprKind::FieldAccess {
                            object: Box::new(expr),
                            field,
                        },
                        span,
                    };
                }
                _ => return Ok(expr),
            }
        }
    }

    fn primary(&mut self) -> Result<Expr, ParseError> {
        let span = self.peek().span;
        match self.peek_kind() {
            TokenKind::Number(n) => {
                let n = *n;
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Number(n),
                    span,
                })
            }
            // `90deg` — a unit-suffixed literal. Which units exist is a
            // lowering question (see `ast::UnitDecl`); the parser only
            // carries the spelling through.
            TokenKind::NumberUnit(n, suffix) => {
                let (value, suffix) = (*n, suffix.clone());
                self.bump();
                Ok(Expr {
                    kind: ExprKind::NumberUnit { value, suffix },
                    span,
                })
            }
            TokenKind::Str(s) => {
                let s = s.clone();
                self.bump();
                Ok(Expr {
                    kind: ExprKind::String(s),
                    span,
                })
            }
            TokenKind::InterpolatedStart => self.interpolated_string(),
            TokenKind::True => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Bool(true),
                    span,
                })
            }
            TokenKind::False => {
                self.bump();
                Ok(Expr {
                    kind: ExprKind::Bool(false),
                    span,
                })
            }
            TokenKind::Ident(_) => self.ident_expr(),
            TokenKind::LBrace => self.record(),
            TokenKind::LBracket => self.list(),
            TokenKind::LParen => {
                if self.lambda_ahead() {
                    self.lambda()
                } else {
                    self.paren()
                }
            }
            _ => self.error("an expression"),
        }
    }

    fn interpolated_string(&mut self) -> Result<Expr, ParseError> {
        let open = self.bump();
        let mut parts = Vec::new();
        loop {
            match self.peek_kind() {
                TokenKind::InterpolatedText(text) => {
                    let text = text.clone();
                    self.bump();
                    parts.push(StringPart::Text(text));
                }
                TokenKind::InterpolatedOpen => {
                    self.bump();
                    let expr = self.expr()?;
                    self.expect(
                        TokenKind::InterpolatedClose,
                        "`}` after interpolation expression",
                    )?;
                    parts.push(StringPart::Expr(expr));
                }
                TokenKind::InterpolatedEnd => {
                    let close = self.bump();
                    return Ok(Expr {
                        kind: ExprKind::InterpolatedString(parts),
                        span: open.span.to(close.span),
                    });
                }
                _ => {
                    return self
                        .error("interpolated string text, an interpolation expression, or `\"`")
                }
            }
        }
    }

    /// A possibly-qualified identifier. `.segment`s are absorbed into the
    /// name while the segment left of the `.` starts uppercase (a module or
    /// type qualifier, e.g. `Text.toBullets`); once a segment starts
    /// lowercase, any further `.` is field access (handled by [`Self::postfix`]).
    fn ident_expr(&mut self) -> Result<Expr, ParseError> {
        let (first, mut span) = self.expect_ident("an identifier")?;
        let mut segments = vec![first];
        while starts_uppercase(segments.last().expect("non-empty"))
            && self.peek_kind() == &TokenKind::Dot
            && matches!(self.nth_kind(1), TokenKind::Ident(_))
        {
            self.bump();
            let (segment, segment_span) = self.expect_ident("an identifier")?;
            span = span.to(segment_span);
            segments.push(segment);
        }
        Ok(Expr {
            kind: ExprKind::Ident(segments),
            span,
        })
    }

    /// `{` begins a record literal (empty, or `name:` first) or a record
    /// update (`{ base with … }`).
    fn record(&mut self) -> Result<Expr, ParseError> {
        let open = self.bump();
        let literal = self.peek_kind() == &TokenKind::RBrace
            || (matches!(self.peek_kind(), TokenKind::Ident(_))
                && self.nth_kind(1) == &TokenKind::Colon);
        if literal {
            let fields = self.record_fields()?;
            let close = self.expect(TokenKind::RBrace, "`,` or `}`")?;
            return Ok(Expr {
                kind: ExprKind::Record(fields),
                span: open.span.to(close.span),
            });
        }
        let base = self.expr()?;
        self.expect(TokenKind::With, "`with` (or `name:` for a record literal)")?;
        let fields = self.record_fields()?;
        if fields.is_empty() {
            // A zero-field update is always a mistake (a silent copy).
            return self.error("at least one `name: value` after `with`");
        }
        let close = self.expect(TokenKind::RBrace, "`,` or `}`")?;
        Ok(Expr {
            kind: ExprKind::RecordUpdate {
                base: Box::new(base),
                fields,
            },
            span: open.span.to(close.span),
        })
    }

    /// The shared `name: expr` comma list of record literals and updates.
    fn record_fields(&mut self) -> Result<Vec<Field>, ParseError> {
        let mut fields = Vec::new();
        while self.peek_kind() != &TokenKind::RBrace {
            let (name, name_span) = self.expect_ident("a field name")?;
            self.expect(TokenKind::Colon, "`:` after field name")?;
            let value = self.expr()?;
            fields.push(Field {
                span: name_span.to(value.span),
                name,
                value,
            });
            if self.peek_kind() == &TokenKind::Comma {
                self.bump();
            } else {
                break;
            }
        }
        Ok(fields)
    }

    fn list(&mut self) -> Result<Expr, ParseError> {
        let open = self.bump();
        let mut items = Vec::new();
        let mut tail = None;
        while self.peek_kind() != &TokenKind::RBracket {
            // `[a, b, ..tail]` — the spread must be last, after >=1 element.
            if self.peek_kind() == &TokenKind::DotDot {
                let dd = self.bump();
                if items.is_empty() {
                    return Err(ParseError {
                        code: Code::ParseForm,
                        message: "`..tail` needs at least one element before it (`[x, ..xs]`)"
                            .to_string(),
                        span: dd.span,
                    });
                }
                tail = Some(Box::new(self.expr()?));
                break;
            }
            items.push(self.expr()?);
            if self.peek_kind() == &TokenKind::Comma {
                self.bump();
            } else {
                break;
            }
        }
        let close = self.expect(TokenKind::RBracket, "`,`, `..`, or `]`")?;
        let span = open.span.to(close.span);
        let kind = match tail {
            Some(tail) => ExprKind::ListCons { items, tail },
            None => ExprKind::List(items),
        };
        Ok(Expr { kind, span })
    }

    /// `(` begins either a lambda or a parenthesized expression. Scan to the
    /// matching `)` (depth-counted): it is a lambda iff the token after it is
    /// `=>`, `:` (a return-type annotation) or a contract clause. An unmatched
    /// `(` falls through to the paren-expression path, which reports the error
    /// at the offending token. Directly in a clause it is never a lambda: the
    /// `=>` is the function's own (see the module docs).
    fn lambda_ahead(&self) -> bool {
        if self.clause_brackets == Some(self.brackets) {
            return false;
        }
        let mut depth = 0usize;
        let mut i = self.pos;
        loop {
            match &self.tokens[i].kind {
                TokenKind::LParen => depth += 1,
                TokenKind::RParen => {
                    depth -= 1;
                    if depth == 0 {
                        let next = &self.tokens[i + 1].kind;
                        return matches!(next, TokenKind::FatArrow | TokenKind::Colon)
                            || clause_kind(next).is_some() && self.params_ahead();
                    }
                }
                TokenKind::Eof => return false,
                _ => {}
            }
            i += 1;
        }
    }

    /// Whether the `(` ahead opens parameters, not a value like `(x + 1.0)`
    /// with a misplaced clause after it.
    fn params_ahead(&self) -> bool {
        use TokenKind::*;
        match &self.tokens[self.pos + 1].kind {
            RParen | LParen => true,
            Ident(_) => matches!(self.tokens[self.pos + 2].kind, Comma | Colon | RParen),
            _ => false,
        }
    }

    /// The `requires`/`ensures` clauses before a function's `=>`; `start` is
    /// the token its lambda starts at.
    fn clauses(&mut self, start: usize) -> Result<Vec<Clause>, ParseError> {
        let mut clauses = Vec::new();
        while let Some(kind) = clause_kind(self.peek_kind()) {
            if self.contract_at != Some(start) {
                return Err(ParseError {
                    code: Code::ParseMisplaced,
                    message: format!(
                        "`{}` belongs on a top-level `let` function, before its `=>` — to give a nested \
function a contract, name it with a top-level `let`",
                        kind.word()
                    ),
                    span: self.peek().span,
                });
            }
            let kw = self.bump();
            let from = self.pos;
            if kind == ClauseKind::Total {
                if clauses.iter().any(|c: &Clause| c.kind == kind) {
                    return Err(ParseError {
                        code: Code::ParseForm,
                        message: "a function takes only one `total` clause".into(),
                        span: kw.span,
                    });
                }
                // No predicate to run. The body must return successfully.
                clauses.push(Clause {
                    kind,
                    expr: Expr { kind: ExprKind::Bool(true), span: kw.span },
                    text: String::new(),
                    span: kw.span,
                });
                continue;
            }
            if kind == ClauseKind::Within {
                if clauses.iter().any(|c: &Clause| c.kind == kind) {
                    return Err(ParseError {
                        code: Code::ParseForm,
                        message: "a function takes only one `within N steps` bound".into(),
                        span: kw.span,
                    });
                }
                let TokenKind::Number(n) = *self.peek_kind() else {
                    return self.error("a whole number of steps after `within`");
                };
                // Check the spelling too. A fractional literal can round to an integer.
                let token = self.peek().span;
                let digits = &self.src[token.start - self.base..token.end - self.base];
                if !digits.bytes().all(|b| b.is_ascii_digit()) || n > 9_007_199_254_740_991.0 {
                    return Err(ParseError {
                        code: Code::ParseForm,
                        message: format!("write a step count in decimal digits from 0 to 9007199254740991, got `{digits}`"),
                        span: token,
                    });
                }
                let span = self.bump().span;
                let end = self.expect(TokenKind::Ident("steps".into()), "`steps` after the bound")?;
                clauses.push(Clause {
                    kind,
                    expr: Expr { kind: ExprKind::Number(n), span },
                    text: self.one_line(from..self.pos),
                    span: kw.span.to(end.span),
                });
                continue;
            }
            self.clause_brackets = Some(self.brackets);
            let expr = self.expr()?;
            self.clause_brackets = None;
            clauses.push(Clause {
                kind,
                text: self.one_line(from..self.pos),
                span: kw.span.to(expr.span),
                expr,
            });
        }
        Ok(clauses)
    }

    /// The source of `tokens` on one line, without its comments.
    fn one_line(&self, tokens: std::ops::Range<usize>) -> String {
        let mut text = String::new();
        let mut end = None;
        for token in &self.tokens[tokens] {
            if end.is_some_and(|end| end < token.span.start) {
                text.push(' ');
            }
            text.push_str(&self.src[token.span.start - self.base..token.span.end - self.base]);
            end = Some(token.span.end);
        }
        text
    }

    /// Teach where a clause goes when one turns up between items.
    fn refuse_stray_clause(&self) -> Result<(), ParseError> {
        let Some(kind) = clause_kind(self.peek_kind()) else {
            return Ok(());
        };
        Err(ParseError {
            code: Code::ParseMisplaced,
            message: format!(
                "`{}` goes between a top-level function's signature and its `=>`: \
`let f = (x: float): float {} … => …`",
                kind.word(),
                kind.word()
            ),
            span: self.peek().span,
        })
    }

    fn lambda(&mut self) -> Result<Expr, ParseError> {
        let start = self.pos;
        let open = self.bump();
        let mut params = Vec::new();
        let depth = self.depth;
        while self.peek_kind() != &TokenKind::RParen {
            let (name, name_span, pattern) = if self.peek_kind() == &TokenKind::LParen {
                // Each destructuring parameter lowers to one enclosing match.
                self.depth += 1;
                let from = self.pos;
                let pattern = self.tuple_pattern(true)?;
                (self.one_line(from..self.pos), pattern.span, Some(pattern))
            } else {
                let (name, span) = self.expect_ident("a parameter name")?;
                (name, span, None)
            };
            let (ty, span) = if self.peek_kind() == &TokenKind::Colon {
                self.bump();
                let ty = self.type_name()?;
                let span = name_span.to(ty.span);
                (Some(ty), span)
            } else {
                (None, name_span)
            };
            params.push(Param { name, pattern, ty, span });
            if self.peek_kind() == &TokenKind::Comma {
                self.bump();
            } else {
                break;
            }
        }
        self.expect(TokenKind::RParen, "`,` or `)`")?;
        let ret = if self.peek_kind() == &TokenKind::Colon {
            self.bump();
            // Return position: the `=>` that follows is the body arrow, so a
            // function return type must be parenthesized (see `type_return`).
            Some(self.type_return()?)
        } else {
            None
        };
        let clauses = self.clauses(start)?;
        self.expect(TokenKind::FatArrow, "`=>`")?;
        let mut body = self.expr()?;
        self.depth = depth;
        if let Some(first) = clauses.first() {
            body = Expr {
                span: first.span.to(body.span),
                kind: ExprKind::Contract {
                    clauses,
                    body: Box::new(body),
                },
            };
        }
        let span = open.span.to(body.span);
        Ok(Expr {
            kind: ExprKind::Lambda {
                params,
                ret,
                body: Box::new(body),
            },
            span,
        })
    }

    /// Parentheses don't create an AST node; the inner expression's span is
    /// widened to cover them so every span still maps to exact source text.
    /// `(e)` is grouping; `(e1, e2, …)` is a tuple literal (≥ 2 elements,
    /// trailing comma allowed).
    fn paren(&mut self) -> Result<Expr, ParseError> {
        let open = self.bump();
        let mut expr = self.expr()?;
        if self.peek_kind() != &TokenKind::Comma {
            let close = self.expect(TokenKind::RParen, "`)`")?;
            expr.span = open.span.to(close.span);
            return Ok(expr);
        }
        let mut items = vec![expr];
        while self.peek_kind() == &TokenKind::Comma {
            self.bump();
            if self.peek_kind() == &TokenKind::RParen {
                break; // trailing comma
            }
            items.push(self.expr()?);
        }
        let close = self.expect(TokenKind::RParen, "`,` or `)`")?;
        if items.len() < 2 {
            return Err(ParseError {
                code: Code::ParseForm,
                message: "a tuple needs at least two elements (`(e)` is grouping)".to_string(),
                span: open.span.to(close.span),
            });
        }
        Ok(Expr {
            kind: ExprKind::Tuple(items),
            span: open.span.to(close.span),
        })
    }
}

fn clause_kind(token: &TokenKind) -> Option<ClauseKind> {
    match token {
        TokenKind::Ident(word) => ClauseKind::from_word(word),
        _ => None,
    }
}

fn starts_uppercase(s: &str) -> bool {
    s.chars().next().is_some_and(char::is_uppercase)
}

/// Uppercase the first character (module names: `utils` → `Utils`).
pub(crate) fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}
