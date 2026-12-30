//! The calls an editor marks with `!`: each one that reads host state,
//! directly (`Physics.position(tag)`) or through the function it calls.
//!
//! [`infer`](super::infer) answers what a def *may* reach, so it charges a
//! record's other fields or a factory's returned closure when it can't tell
//! them apart. A mark claims this call reads, so here a call counts only when
//! the one function it runs is known; any other call goes unmarked.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::{Context, ReadClass, Set, Target, Use};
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

/// The calls in `module` known to read host state, in source order: those
/// whose mark's offset is `shown`.
pub fn reading_calls(
    module: &Module,
    types: &ExprTypes,
    shown: impl Fn(usize) -> bool,
) -> Vec<ReadingCall> {
    let cx = Context::of(module, types);
    let mut calls = Calls {
        cx: &cx,
        lets: HashMap::new(),
        defs: HashMap::new(),
        ran: RefCell::default(),
        depth: Cell::new(0),
    };
    let mut found = Vec::new();
    let mut lambdas = Vec::new();
    let mut work: Vec<&Expr> = super::roots(module).collect();
    while let Some(expr) = work.pop() {
        match &expr.kind {
            ExprKind::Let { binding, value, .. } => {
                calls.lets.insert(binding.0, value);
            }
            ExprKind::Lambda { .. } => lambdas.push(expr),
            // A lambda called where it's written has no name to mark.
            ExprKind::Call { callee, args }
                if shown(callee.span.end) && !matches!(callee.kind, ExprKind::Lambda { .. }) =>
            {
                found.push((callee, args));
            }
            _ => {}
        }
        crate::rebind::each_child(expr, &mut |child| work.push(child));
    }
    if found.is_empty() {
        return Vec::new();
    }
    let functions = || module.defs.iter().filter(|def| cx.functions.contains(def.name.as_str()));
    calls.defs = functions().map(|def| (def.value.id.raw(), def.name.as_str())).collect();
    // All of them, in one order: where recursion cuts one short mustn't depend
    // on which calls are shown.
    lambdas.iter().for_each(|lambda| drop(calls.run_by(lambda)));
    let edges = functions()
        .map(|def| ((def.name.clone(), Set::Call), calls.run_by(&def.value).uses.clone()))
        .collect();
    let inferred = cx.spread(edges);

    let mut marks: Vec<ReadingCall> = found
        .into_iter()
        .filter_map(|(callee, args)| {
            let mut runs = Runs::default();
            calls.call(callee, args, &mut runs);
            let reads: Vec<_> = inferred
                .resolve(&runs.uses)
                .iter()
                .map(|(&class, step)| {
                    let mut path: Vec<String> =
                        inferred.follow(step, class).into_iter().map(str::to_string).collect();
                    // An alias, a field or `List.map` leads to its function.
                    let called = name(callee).filter(|called| *called != path[0]);
                    path.splice(0..0, called);
                    (class, path)
                })
                .collect();
            (!reads.is_empty()).then_some(ReadingCall { offset: callee.span.end, reads })
        })
        .collect();
    marks.sort_by_key(|call| call.offset);
    marks
}

/// A called name as written: `World.load`, `api.read`.
fn name(callee: &Expr) -> Option<String> {
    match &callee.kind {
        ExprKind::External(path) => Some(path.join(".")),
        ExprKind::Global(name) | ExprKind::Local { name, .. } => Some(name.clone()),
        ExprKind::FieldAccess { object, field } => Some(format!("{}.{field}", name(object)?)),
        _ => None,
    }
}

/// What running some code surely calls, as far as each function can be
/// named.
#[derive(Default)]
struct Runs<'m> {
    /// Built-ins that read, and top-level functions.
    uses: Vec<Use<'m>>,
    /// Their names, to hold each once.
    named: HashSet<String>,
    /// Parameters it calls, with the most arguments it gives each.
    params: HashMap<u32, usize>,
}

impl<'m> Runs<'m> {
    fn add(&mut self, used: Use<'m>) {
        let (Target::Builtin(name, _) | Target::Def(name, _)) = &used.to;
        if !self.named.contains(name) {
            self.named.insert(name.clone());
            self.uses.push(used);
        }
    }

    fn add_param(&mut self, binding: u32, given: usize) {
        let most = self.params.entry(binding).or_insert(given);
        *most = given.max(*most);
    }
}

/// The function a call runs: a lambda, a built-in or a parameter, and how
/// many arguments a partial call already gave it.
struct Callee<'m> {
    function: &'m Expr,
    bound: usize,
}

/// How far to follow aliases, and lambdas that run lambdas.
const HOPS: u8 = 8;
const DEPTH: u8 = 32;

/// Whether `function` can be given its arguments a few at a time. A host
/// function can't, and a parameter may be one.
fn curries(function: &Expr) -> bool {
    match &function.kind {
        ExprKind::Lambda { .. } => true,
        ExprKind::External(path) => builtin(path).is_some(),
        _ => false,
    }
}

struct Calls<'c, 'm> {
    cx: &'c Context<'m>,
    /// Every `let` in the module: binding ids are unique across it.
    lets: HashMap<u32, &'m Expr>,
    /// The name of each top-level function, by its lambda's id.
    defs: HashMap<u32, &'m str>,
    /// [`Calls::run_by`] for each lambda, by id.
    ran: RefCell<HashMap<u32, Rc<Runs<'m>>>>,
    depth: Cell<u8>,
}

impl<'m> Calls<'_, 'm> {
    /// What one call of `lambda` runs. Empty while it's being worked out
    /// (recursion) or too deep, which only misses reads.
    fn run_by(&self, lambda: &'m Expr) -> Rc<Runs<'m>> {
        let id = lambda.id.raw();
        if let Some(runs) = self.ran.borrow().get(&id) {
            return runs.clone();
        }
        let ExprKind::Lambda { body, .. } = &lambda.kind else { return Rc::default() };
        if self.depth.get() == DEPTH {
            return Rc::default();
        }
        self.ran.borrow_mut().insert(id, Rc::default());
        self.depth.set(self.depth.get() + 1);
        let mut runs = Runs::default();
        self.now(body, &mut runs);
        self.depth.set(self.depth.get() - 1);
        let runs = Rc::new(runs);
        self.ran.borrow_mut().insert(id, runs.clone());
        runs
    }

    /// `expr` evaluates now. A lambda is only built. A work list, since a sum
    /// can have thousands of terms.
    fn now(&self, expr: &'m Expr, runs: &mut Runs<'m>) {
        let mut work = vec![expr];
        while let Some(expr) = work.pop() {
            match &expr.kind {
                ExprKind::Lambda { .. } => continue,
                ExprKind::Call { callee, args } => self.call(callee, args, runs),
                _ => {}
            }
            crate::rebind::each_child(expr, &mut |child| work.push(child));
        }
    }

    /// What a call itself runs: its function, and those it hands over to be
    /// called. Not its arguments' own evaluation.
    fn call(&self, callee: &'m Expr, args: &'m [Expr], runs: &mut Runs<'m>) {
        let Some(called) = self.callee(callee, HOPS) else { return };
        if !self.run(&called, args.len(), runs) {
            return;
        }
        for (i, arg) in args.iter().enumerate() {
            let Some(handed) = self.callee(arg, HOPS) else { continue };
            if let Some(given) = self.gives(called.function, called.bound + i) {
                self.run(&handed, given, runs);
            }
        }
    }

    /// Calls `callee` with `given` more arguments. False when that's too few,
    /// which only builds a function, or when how many it takes is unknown.
    fn run(&self, callee: &Callee<'m>, given: usize, runs: &mut Runs<'m>) -> bool {
        let Callee { function, bound } = *callee;
        let Some(arity) = self.arity(function) else { return false };
        // A host function refuses extra arguments.
        if bound + given < arity || (!curries(function) && bound + given > arity) {
            return false;
        }
        match &function.kind {
            ExprKind::External(path) => {
                let path = path.join(".");
                if let Some(&classes) = self.cx.builtins.get(&path) {
                    runs.add(Use { to: Target::Builtin(path, classes), span: function.span });
                }
            }
            ExprKind::Local { binding, .. } => runs.add_param(binding.0, bound + given),
            _ => match self.defs.get(&function.id.raw()) {
                Some(name) => runs.add(Use {
                    to: Target::Def(name.to_string(), Set::Call),
                    span: function.span,
                }),
                None => {
                    let inner = self.run_by(function);
                    inner.uses.iter().for_each(|used| runs.add(used.clone()));
                    inner.params.iter().for_each(|(&b, &given)| runs.add_param(b, given));
                }
            },
        }
        true
    }

    /// The function `expr` names, through aliases, record fields and partial
    /// calls, `hops` of each at most.
    fn callee(&self, expr: &'m Expr, hops: u8) -> Option<Callee<'m>> {
        let function = self.value(expr, hops);
        match &function.kind {
            ExprKind::Lambda { .. } | ExprKind::External(_) | ExprKind::Local { .. } => {
                Some(Callee { function, bound: 0 })
            }
            ExprKind::Call { callee, args } => {
                let mut partial = self.callee(callee, hops.checked_sub(1)?)?;
                partial.bound += args.len();
                let open = partial.bound < self.arity(partial.function)?;
                (open && curries(partial.function)).then_some(partial)
            }
            _ => None,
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

    /// How many arguments `function` takes.
    fn arity(&self, function: &Expr) -> Option<usize> {
        match (&function.kind, self.cx.types.expr(function.id)) {
            (ExprKind::Lambda { params, .. }, _) => Some(params.len()),
            (_, Some(Type::Fn(params, _))) => Some(params.len()),
            _ => None,
        }
    }

    /// How many arguments `function` gives its `i`th parameter when it calls
    /// it, if it does. A language built-in calls each function it takes
    /// (`List.map`); a host one may keep it (`Effect.after`).
    fn gives(&self, function: &'m Expr, i: usize) -> Option<usize> {
        match &function.kind {
            ExprKind::Lambda { params, .. } => {
                self.run_by(function).params.get(&params.get(i)?.binding.0).copied()
            }
            ExprKind::External(path) => {
                let Type::Fn(params, _) = builtin_signature(builtin(path)?) else { return None };
                let Type::Fn(given, _) = params.get(i)? else { return None };
                Some(given.len())
            }
            _ => None,
        }
    }
}
