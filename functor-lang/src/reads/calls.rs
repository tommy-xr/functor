//! The calls an editor marks with `!`: each one that reads host state,
//! directly (`Physics.position(tag)`) or through the function it calls.
//!
//! [`infer`](super::infer) answers what a def *may* reach, so it charges a
//! record's other fields or a factory's returned closure when it can't tell
//! them apart. A mark claims this call reads, so here a call counts only when
//! the one function it runs is known; any other call goes unmarked.

use std::collections::{HashMap, HashSet};

use super::{Context, Inferred, ReadClass, Set, Target, Use};
use crate::eval::builtin;
use crate::ir::{Expr, ExprKind, Module};
use crate::types::{builtin_signature, ExprTypes, Type};

/// A call that reads host state.
pub struct ReadingCall {
    /// Just after the called name: `Physics.position‸(tag)`.
    pub offset: usize,
    /// Each class read, with the names from the call to the built-in
    /// (`["World.load", "File.bytes"]`).
    pub reads: Vec<(ReadClass, Vec<String>)>,
}

impl ReadingCall {
    /// A line per class: `reads file (project files): World.load → File.bytes`.
    pub fn describe(&self) -> String {
        let lines: Vec<String> = self
            .reads
            .iter()
            .map(|(class, path)| {
                format!("reads {class} ({}): {}", super::what(*class), path.join(" → "))
            })
            .collect();
        lines.join("\n")
    }
}

/// Every call in `module` known to read host state, in source order.
pub fn reading_calls(module: &Module, types: &ExprTypes) -> Vec<ReadingCall> {
    let cx = Context::of(module, types);
    let inferred = cx.spread(
        module
            .defs
            .iter()
            .filter_map(|def| {
                let ExprKind::Lambda { body, .. } = &def.value.kind else { return None };
                let mut walk = CallWalker::new(&cx);
                walk.now(body);
                Some(((def.name.clone(), Set::Call), walk.uses))
            })
            .collect(),
    );
    let mut marks = Vec::new();
    for root in super::roots(module) {
        mark(root, &mut CallWalker::new(&cx), &inferred, &mut marks);
    }
    marks.sort_by_key(|call| call.offset);
    marks
}

fn mark<'m>(
    expr: &'m Expr,
    walk: &mut CallWalker<'_, 'm>,
    inferred: &Inferred,
    marks: &mut Vec<ReadingCall>,
) {
    if let ExprKind::Let { binding, value, .. } = &expr.kind {
        walk.lets.insert(binding.0, value);
    }
    if let ExprKind::Call { callee, args } = &expr.kind {
        walk.uses.clear();
        walk.ran.clear();
        walk.call(expr, callee, args);
        let reads = inferred.resolve(&walk.uses);
        if !reads.is_empty() {
            marks.push(ReadingCall {
                offset: callee.span.end,
                reads: reads
                    .iter()
                    .map(|(&class, step)| {
                        let path = inferred.follow(step, class);
                        (class, path.into_iter().map(str::to_string).collect())
                    })
                    .collect(),
            });
        }
    }
    crate::rebind::each_child(expr, &mut |child| mark(child, walk, inferred, marks));
}

/// Collects what an expression surely runs, as far as each function called
/// can be named.
struct CallWalker<'c, 'm> {
    cx: &'c Context<'m>,
    /// `let` values in scope.
    lets: HashMap<u32, &'m Expr>,
    /// Function values already run, by expression id: once is enough.
    ran: HashSet<u32>,
    uses: Vec<Use<'m>>,
}

impl<'c, 'm> CallWalker<'c, 'm> {
    fn new(cx: &'c Context<'m>) -> Self {
        CallWalker {
            cx,
            lets: HashMap::new(),
            ran: HashSet::new(),
            uses: Vec::new(),
        }
    }

    /// `expr` evaluates now. A lambda is only built.
    fn now(&mut self, expr: &'m Expr) {
        match &expr.kind {
            ExprKind::Lambda { .. } => return,
            ExprKind::Let { binding, value, .. } => {
                self.lets.insert(binding.0, value);
            }
            ExprKind::Call { callee, args } => self.call(expr, callee, args),
            _ => {}
        }
        crate::rebind::each_child(expr, &mut |child| self.now(child));
    }

    /// What the call itself runs: its function, and the ones it's handed to
    /// call. Not its arguments' own evaluation.
    fn call(&mut self, call: &'m Expr, callee: &'m Expr, args: &'m [Expr]) {
        // Too few arguments build a function and run nothing.
        if self.missing_args(callee, args) {
            return;
        }
        self.run(callee);
        // A result that holds code may keep a function rather than call it
        // (`Effect.after(() => …)`).
        if self.cx.types.expr(call.id).is_some_and(|ty| self.cx.plain.holds(ty)) {
            for (i, arg) in args.iter().enumerate() {
                let function = matches!(self.cx.types.expr(arg.id), Some(Type::Fn(..)));
                if function && self.calls_param(callee, i) {
                    self.run(arg);
                }
            }
        }
    }

    /// Whether `args` leave parameters of `callee` open, or how many it
    /// takes is unknown.
    fn missing_args(&self, callee: &'m Expr, args: &[Expr]) -> bool {
        if let Some(Type::Fn(params, _)) = self.cx.types.expr(callee.id) {
            return args.len() < params.len();
        }
        // An undeclared record's field has no type.
        match &self.value(callee, 8).kind {
            ExprKind::Lambda { params, .. } => args.len() < params.len(),
            _ => true,
        }
    }

    /// Calling the function `expr` names.
    fn run(&mut self, expr: &'m Expr) {
        if !self.ran.insert(expr.id.raw()) {
            return;
        }
        match &expr.kind {
            ExprKind::External(path) => {
                let path = path.join(".");
                if let Some(&classes) = self.cx.builtins.get(&path) {
                    self.uses.push(Use {
                        to: Target::Builtin(path, classes),
                        span: expr.span,
                    });
                }
            }
            ExprKind::Global(name) if self.cx.functions.contains(name.as_str()) => {
                self.uses.push(Use {
                    to: Target::Def(name.clone(), Set::Call),
                    span: expr.span,
                });
            }
            ExprKind::Lambda { body, .. } => self.now(body),
            // `File.exists` given only some of its arguments.
            ExprKind::Call { callee, args } if self.missing_args(callee, args) => self.run(callee),
            _ => {
                let value = self.value(expr, 8);
                if value.id.raw() != expr.id.raw() {
                    self.run(value);
                }
            }
        }
    }

    /// What a name or a record's field is bound to, through at most `hops`
    /// aliases; `expr` itself if it's neither.
    fn value(&self, expr: &'m Expr, hops: u8) -> &'m Expr {
        let bound = match &expr.kind {
            _ if hops == 0 => None,
            ExprKind::Local { binding, .. } => self.lets.get(&binding.0).copied(),
            ExprKind::Global(name) => self.cx.values.get(name.as_str()).copied(),
            ExprKind::FieldAccess { object, field } => match &self.value(object, hops - 1).kind {
                ExprKind::Record(fields) => {
                    fields.iter().find(|f| &f.name == field).map(|f| &f.value)
                }
                _ => None,
            },
            _ => None,
        };
        bound.map_or(expr, |bound| self.value(bound, hops - 1))
    }

    /// Whether `callee` calls its `i`th argument: a built-in declared to take
    /// a function there (`List.map`), or a function whose body calls that
    /// parameter or hands it on.
    fn calls_param(&self, callee: &'m Expr, i: usize) -> bool {
        match &self.value(callee, 8).kind {
            ExprKind::External(path) => {
                if let Some(builtin) = builtin(path) {
                    return matches!(
                        builtin_signature(builtin),
                        Type::Fn(params, _) if matches!(params.get(i), Some(Type::Fn(..)))
                    );
                }
                let path = path.join(".");
                self.cx.module.signatures.iter().any(|sig| {
                    // `(A, B) => R` is `=>` over `[A, B, R]`.
                    sig.name == path
                        && i + 1 < sig.ty.args.len()
                        && sig.ty.args[i].name == "=>"
                })
            }
            ExprKind::Lambda { params, body, .. } => params.get(i).is_some_and(|param| {
                matches!(self.cx.types.binding(param.binding), Some(Type::Fn(..)))
                    && calls_or_passes(body, param.binding.0)
            }),
            _ => false,
        }
    }
}

/// Whether `expr` calls the local `binding`, or passes it to a call.
fn calls_or_passes(expr: &Expr, binding: u32) -> bool {
    let is_it = |expr: &Expr| matches!(&expr.kind, ExprKind::Local { binding: b, .. } if b.0 == binding);
    let mut found = match &expr.kind {
        ExprKind::Call { callee, args } => is_it(callee) || args.iter().any(is_it),
        _ => false,
    };
    crate::rebind::each_child(expr, &mut |child| found = found || calls_or_passes(child, binding));
    found
}
