//! Type-derived property sources. Generate ordinary Gen.t expressions so the
//! runner, case budget and counterexample reporting stay shared.
use super::*;
use std::rc::Rc;

pub(crate) fn needed(items: &[ast::Item]) -> bool {
    items.iter().any(|item| match item {
        ast::Item::Module(m) => needed(&m.items),
        ast::Item::Expect(e) => e.binders.iter().any(|b| matches!(b.source, ast::ForallSource::Derived(_))),
        _ => false,
    })
}

pub(crate) fn collect(
    items: &[ast::Item],
    env: &ProjectEnv,
    types: &mut HashMap<String, ast::TypeDecl>,
) -> Result<(), LowerError> {
    if !items.iter().any(|item| matches!(item, ast::Item::Type(_) | ast::Item::Module(_))) {
        return Ok(());
    }
    let mut scope = prepare(items, Some(env), IdBases::default())?;
    for item in items {
        let members = match item {
            ast::Item::Module(m) => {
                scope.inline = Some(m.name.clone());
                &m.items[..]
            }
            _ => std::slice::from_ref(item),
        };
        for member in members {
            if let ast::Item::Type(decl) = member {
                let mut decl = decl.clone();
                decl.body = scope.canon_type_body(decl.body)?;
                types.insert(scope.self_qualify(&decl.name), decl);
            }
        }
        scope.inline = None;
    }
    Ok(())
}

impl Lowerer<'_> {
    /// Lower a typed binder to the same Gen.t source as an explicit binder.
    pub(super) fn generator(
        &mut self,
        ty: &ast::TypeName,
        list_limit: usize,
        left: &mut usize,
    ) -> Result<Expr, LowerError> {
        let span = ty.span;
        let unsupported = || LowerError {
            code: Code::NameUnknownType,
            message: format!("cannot derive a generator for `{}`; use `x in source` with a List or Gen.t", ty.name),
            span,
        };
        // Bound expansion even for cyclic or branching declarations.
        *left = left.checked_sub(1).ok_or_else(unsupported)?;
        let (name, args) = match (ty.name.as_str(), ty.args.as_slice()) {
            ("bool", []) => return Ok(Expr { id: self.expr_id(), kind: ExprKind::Global("Gen.bool".into()), span }),
            ("float", []) => ("Gen.number", vec![]),
            ("string", []) => ("Gen.string", vec![]),
            ("Option.t", [item]) => ("Gen.option", vec![self.generator(item, list_limit, left)?]),
            ("List", [item]) => {
                // Halve each nested list's bound so the full edge stays small.
                let limit = Expr { id: self.expr_id(), kind: ExprKind::Number(list_limit as f64), span };
                ("Gen.list", vec![limit, self.generator(item, (list_limit / 2).max(1), left)?])
            }
            _ => {
                let decl = self
                    .project
                    .and_then(|p| p.generator_types.get(&ty.name))
                    .filter(|d| d.params.len() == ty.args.len())
                    .ok_or_else(unsupported)?;
                // Charge each alternative too, even constructors with no fields.
                if let ast::TypeBody::Variants(variants) = &decl.body {
                    *left = left.checked_sub(variants.len()).ok_or_else(unsupported)?;
                }
                // A recursive constructor takes its children from the preceding
                // level. Only the first child extends the deterministic edge.
                let spine = self.variable("spine", None, span);
                let sibling = self.variable("sibling", None, span);
                let mut payloads = Vec::new();
                let mut derive = |this: &mut Self, fields: &[ast::FieldTy], ctor: Option<&str>| {
                    if fields.len() > *left {
                        return Err(unsupported());
                    }
                    let mut sources = Vec::new();
                    let recursive = ctor.is_some() && fields.iter().any(|f| f.ty.name == ty.name);
                    let mut children = 0;
                    for field in fields {
                        if recursive && field.ty.name == ty.name {
                            // Only a regular recursive occurrence can share the same generator.
                            if field.ty.args.len() != decl.params.len()
                                || field.ty.args.iter().zip(&decl.params).any(|(arg, param)| arg.name != *param)
                            {
                                return Err(unsupported());
                            }
                            sources.push(this.local(if children == 0 { &spine } else { &sibling }));
                            *left = left.checked_sub(1).ok_or_else(unsupported)?;
                            children += 1;
                            continue;
                        }
                        let field_ty = substitute(&field.ty, &decl.params, ty, &mut 64).ok_or_else(unsupported)?;
                        let source = this.generator(&field_ty, list_limit, left)?;
                        // Bind fixed payload generators once outside grow. Rebuilding
                        // a nested Chain generator per level multiplies the work.
                        if recursive {
                            let var = this.variable(&field.name, None, span);
                            sources.push(this.local(&var));
                            payloads.push((var, source));
                        } else {
                            sources.push(source);
                        }
                    }
                    Ok((this.product(ty, fields, sources, ctor), children))
                };
                match &decl.body {
                    ast::TypeBody::Record(fields) => return derive(self, fields, None).map(|(source, _)| source),
                    ast::TypeBody::Variants(variants) => {
                        let mut base = Vec::new();
                        let mut recursive = Vec::new();
                        let mut width = 0;
                        for variant in variants {
                            let (source, children) = derive(self, &variant.fields, Some(&variant.name))?;
                            width = width.max(children);
                            if children == 0 {
                                base.push(source)
                            } else {
                                recursive.push(source)
                            }
                        }
                        if base.is_empty() {
                            return Err(unsupported());
                        }
                        let base = self.choices(base, recursive.is_empty(), span);
                        if recursive.is_empty() {
                            return Ok(base);
                        }
                        let body = Rc::new(self.choices(recursive, false, span));
                        let params = Rc::new(vec![spine, sibling]);
                        let grow = self.node(ExprKind::Lambda { params, ret: None, body }, span);
                        let width = self.node(ExprKind::Number(width as f64), span);
                        let mut result = self.gen_call("Gen.recursive", vec![width, base, grow], span);
                        for (var, source) in payloads.into_iter().rev() {
                            result = self.bind(var, source, result);
                        }
                        return Ok(result);
                    }
                    _ => return Err(unsupported()),
                }
            }
        };
        Ok(self.gen_call(name, args, span))
    }

    fn choices(&mut self, mut sources: Vec<Expr>, shrink_to_first: bool, span: Span) -> Expr {
        let first = sources.remove(0);
        let rest = self.node(ExprKind::List(sources), span);
        // Only the entire type can shrink to its first edge. A recursive
        // branch's first edge can be deeper than the value being shrunk.
        let name = if shrink_to_first { "Gen.oneOf" } else { "Gen.alternatives" };
        self.gen_call(name, vec![first, rest], span)
    }

    fn node(&mut self, kind: ExprKind, span: Span) -> Expr {
        Expr { id: self.expr_id(), kind, span }
    }

    fn gen_call(&mut self, name: &str, args: Vec<Expr>, span: Span) -> Expr {
        let callee = Box::new(self.node(ExprKind::Global(name.into()), span));
        self.node(ExprKind::Call { callee, args }, span)
    }

    fn variable(&mut self, name: &str, ty: Option<ast::TypeName>, span: Span) -> Param {
        let binding = BindingId(self.next_binding);
        self.next_binding += 1;
        Param { name: name.into(), binding, ty, span }
    }

    fn local(&mut self, param: &Param) -> Expr {
        self.node(ExprKind::Local { name: param.name.clone(), binding: param.binding }, param.span)
    }

    fn lambda(&mut self, arg: Param, body: Expr) -> Expr {
        let span = arg.span;
        self.node(ExprKind::Lambda { params: Rc::new(vec![arg]), ret: None, body: Rc::new(body) }, span)
    }

    // Pair field sources, then convert both ways. The inverse lets Gen shrink
    // each field independently. Explicit annotations disambiguate equal shapes.
    fn product(&mut self, ty: &ast::TypeName, fields: &[ast::FieldTy], sources: Vec<Expr>, ctor: Option<&str>) -> Expr {
        let span = ty.span;
        if fields.is_empty() {
            let kind = match ctor {
                Some(name) => ExprKind::Ctor { name: name.into(), arity: 0 },
                None => ExprKind::Record(Vec::new()),
            };
            let value = self.typed(kind, ty);
            return self.gen_call("Gen.constant", vec![value], span);
        }
        let source = sources.into_iter().reduce(|a, b| self.gen_call("Gen.pair", vec![a, b], span)).unwrap();
        let value = self.variable("value", Some(ty.clone()), span);
        let mut captures = Vec::new();
        let mut parts = Vec::new();
        let mut values = Vec::new();
        let mut patterns = Vec::new();
        for field in fields {
            let name = field.name.clone();
            let var = self.variable(&name, None, span);
            let kind = PatternKind::Var { name: name.clone(), binding: var.binding };
            patterns.push(Pattern { kind, span });
            values.push(Field { name: name.clone(), value: self.local(&var), span });
            if ctor.is_some() {
                let var = self.variable(&name, None, span);
                captures.push(Pattern { kind: PatternKind::Var { name, binding: var.binding }, span });
                parts.push(self.local(&var));
            } else {
                let object = Box::new(self.local(&value));
                parts.push(self.node(ExprKind::FieldAccess { object, field: name }, span));
            }
        }
        let parts = parts.into_iter().reduce(|a, b| self.node(ExprKind::Tuple(vec![a, b]), span)).unwrap();
        let (kind, unpack) = if let Some(name) = ctor {
            let callee = Box::new(self.node(ExprKind::Ctor { name: name.into(), arity: fields.len() }, span));
            let args = values.into_iter().map(|f| f.value).collect();
            // Only this constructor's shrinker may unpack this particular value.
            let scrutinee = Box::new(self.local(&value));
            let pattern = Pattern { kind: PatternKind::Ctor { name: name.into(), args: captures }, span };
            let some = Box::new(self.node(ExprKind::Ctor { name: "Option.Some".into(), arity: 1 }, span));
            let body = self.node(ExprKind::Call { callee: some, args: vec![parts] }, span);
            let mut arms = vec![MatchArm { pattern, body, span }];
            let pattern = Pattern { kind: PatternKind::Wildcard, span };
            let body = self.node(ExprKind::Ctor { name: "Option.None".into(), arity: 0 }, span);
            arms.push(MatchArm { pattern, body, span });
            (ExprKind::Call { callee, args }, self.node(ExprKind::Match { scrutinee, arms }, span))
        } else {
            (ExprKind::Record(values), parts)
        };
        let unpack = self.lambda(value, unpack);
        let pattern =
            patterns.into_iter().reduce(|a, b| Pattern { kind: PatternKind::Tuple(vec![a, b]), span }).unwrap();
        let input = self.variable("fields", None, span);
        let scrutinee = Box::new(self.local(&input));
        let body = self.typed(kind, ty);
        let arms = vec![MatchArm { pattern, body, span }];
        let build = self.node(ExprKind::Match { scrutinee, arms }, span);
        let pack = self.lambda(input, build);
        let convert = if ctor.is_some() { "Gen.branch" } else { "Gen.convert" };
        self.gen_call(convert, vec![source, pack, unpack], span)
    }

    fn typed(&mut self, kind: ExprKind, ty: &ast::TypeName) -> Expr {
        let span = ty.span;
        let typed = self.variable("value", Some(ty.clone()), span);
        let value = self.node(kind, span);
        let body = self.local(&typed);
        self.bind(typed, value, body)
    }

    fn bind(&mut self, var: Param, value: Expr, body: Expr) -> Expr {
        let value = Box::new(value);
        let body = Box::new(body);
        self.node(
            ExprKind::Let { binding: var.binding, name: var.name, ty: var.ty, mutable: false, value, body },
            var.span,
        )
    }
}

// Bound each substituted type too: a recursive generic can double its argument
// at every level, before the generator itself reaches the expansion limit.
fn substitute(
    field: &ast::TypeName,
    params: &[String],
    owner: &ast::TypeName,
    left: &mut usize,
) -> Option<ast::TypeName> {
    if let Some(i) = params.iter().position(|name| *name == field.name) {
        return substitute(&owner.args[i], &[], owner, left);
    }
    *left = left.checked_sub(1)?;
    let args = field.args.iter().map(|arg| substitute(arg, params, owner, left)).collect::<Option<_>>()?;
    Some(ast::TypeName { name: field.name.clone(), args, span: owner.span })
}
