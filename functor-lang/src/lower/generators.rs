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
                let ast::TypeBody::Record(fields) = &decl.body else { return Err(unsupported()) };
                if fields.is_empty() || fields.len() > *left {
                    return Err(unsupported());
                }
                let mut sources = Vec::new();
                for field in fields {
                    let field_ty = substitute(&field.ty, &decl.params, ty, &mut 64).ok_or_else(unsupported)?;
                    sources.push(self.generator(&field_ty, list_limit, left)?);
                }
                return Ok(self.record_source(ty, fields, sources));
            }
        };
        Ok(self.gen_call(name, args, span))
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
    fn record_source(&mut self, ty: &ast::TypeName, fields: &[ast::FieldTy], sources: Vec<Expr>) -> Expr {
        let span = ty.span;
        let source = sources.into_iter().reduce(|a, b| self.gen_call("Gen.pair", vec![a, b], span)).unwrap();
        let record = self.variable("record", Some(ty.clone()), span);
        let mut parts = Vec::new();
        let mut values = Vec::new();
        let mut patterns = Vec::new();
        for field in fields {
            let name = field.name.clone();
            let var = self.variable(&name, None, span);
            let kind = PatternKind::Var { name: name.clone(), binding: var.binding };
            patterns.push(Pattern { kind, span });
            values.push(Field { name: name.clone(), value: self.local(&var), span });
            let object = Box::new(self.local(&record));
            parts.push(self.node(ExprKind::FieldAccess { object, field: name }, span));
        }
        let parts = parts.into_iter().reduce(|a, b| self.node(ExprKind::Tuple(vec![a, b]), span)).unwrap();
        let unpack = self.lambda(record, parts);
        let pattern =
            patterns.into_iter().reduce(|a, b| Pattern { kind: PatternKind::Tuple(vec![a, b]), span }).unwrap();
        let input = self.variable("fields", None, span);
        let scrutinee = Box::new(self.local(&input));
        let typed = self.variable("value", Some(ty.clone()), span);
        let value = Box::new(self.node(ExprKind::Record(values), span));
        let body = Box::new(self.local(&typed));
        let body = self.node(
            ExprKind::Let { binding: typed.binding, name: typed.name, ty: typed.ty, mutable: false, value, body },
            span,
        );
        let arms = vec![MatchArm { pattern, body, span }];
        let build = self.node(ExprKind::Match { scrutinee, arms }, span);
        let pack = self.lambda(input, build);
        self.gen_call("Gen.convert", vec![source, pack, unpack], span)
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
