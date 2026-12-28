//! Time per function: [`start`] arms this thread, every [`crate::Session`]
//! call then times each function it runs, and [`stop`] returns the totals.
//! Off, it costs one flag read per `Session` call.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use crate::value::Value;

/// What was called.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Callee {
    /// A function or lambda of the program, by its body's `span.start`.
    Function(usize),
    /// `List.map`.
    Builtin(&'static str),
    /// A function of the host: `Scene.cube`.
    Host(Rc<str>),
}

/// One function's time since [`start`].
#[derive(Clone, Debug, PartialEq)]
pub struct CallTime {
    pub callee: Callee,
    pub calls: u64,
    /// In it, but not in what it called, nor in timing those calls.
    pub self_ns: u64,
    /// In it and all it called; a recursive call counts once.
    pub total_ns: u64,
}

struct Open {
    callee: Callee,
    /// When [`enter`] was called, and when it returned.
    called: Instant,
    entered: Instant,
    children_ns: u64,
}

#[derive(Default)]
struct Totals {
    calls: u64,
    self_ns: u64,
    total_ns: u64,
    /// Calls to it on the stack now.
    open: u32,
}

#[derive(Default)]
struct Recorder {
    stack: Vec<Open>,
    totals: HashMap<Callee, Totals>,
}

thread_local! {
    static ARMED: Cell<bool> = const { Cell::new(false) };
    static RECORDER: RefCell<Recorder> = RefCell::default();
}

/// Time this thread's calls from here on, forgetting any earlier recording.
/// Call it between `Session` calls.
pub fn start() {
    RECORDER.take();
    ARMED.set(true);
}

/// Stop, and take every function's time, in no order.
pub fn stop() -> Vec<CallTime> {
    ARMED.set(false);
    RECORDER
        .take()
        .totals
        .into_iter()
        .map(|(callee, t)| CallTime { callee, calls: t.calls, self_ns: t.self_ns, total_ns: t.total_ns })
        .collect()
}

pub(crate) fn armed() -> bool {
    ARMED.get()
}

/// `None` for what isn't timed: a constructor, or a value that isn't callable.
fn callee_of(value: &Value) -> Option<Callee> {
    match value {
        Value::Closure(closure) => Some(Callee::Function(closure.body.span.start)),
        Value::Builtin(b) => Some(Callee::Builtin(crate::eval::builtin_name(*b))),
        Value::HostFn(path) => Some(Callee::Host(path.clone())),
        _ => None,
    }
}

pub(crate) fn enter(value: &Value) {
    let called = Instant::now();
    let Some(callee) = callee_of(value) else { return };
    RECORDER.with_borrow_mut(|r| {
        let totals = r.totals.entry(callee.clone()).or_default();
        totals.calls += 1;
        totals.open += 1;
        r.stack.push(Open { callee, called, entered: Instant::now(), children_ns: 0 });
    });
}

/// The call [`enter`] last heard of returned or failed.
pub(crate) fn exit(value: &Value) {
    let now = Instant::now();
    if callee_of(value).is_none() {
        return;
    }
    RECORDER.with_borrow_mut(|r| {
        let Some(open) = r.stack.pop() else { return };
        let ns = now.duration_since(open.entered).as_nanos() as u64;
        if let Some(totals) = r.totals.get_mut(&open.callee) {
            totals.open -= 1;
            totals.self_ns += ns.saturating_sub(open.children_ns);
            if totals.open == 0 {
                totals.total_ns += ns;
            }
        }
        if let Some(caller) = r.stack.last_mut() {
            // The timing itself is nobody's.
            caller.children_ns += open.called.elapsed().as_nanos() as u64;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::NoHost;

    #[test]
    fn times_calls_only_while_armed() {
        let source = "let down = (n) => if n > 0.0 then down(n - 1.0) else 0.0\n\
                      let main = () => [1.0, 2.0] |> List.map((x) => down(x))";
        let module = crate::lower(crate::parse(source).unwrap()).unwrap();
        let session = crate::Session::load(&module, &mut NoHost).map_err(|f| f.error).unwrap();
        let run = || session.call("main", vec![], &mut NoHost).map(|_| ()).unwrap();

        run();
        start();
        run();
        let times = stop();
        run();
        assert!(stop().is_empty());

        let of = |callee: Callee| times.iter().find(|t| t.callee == callee).unwrap();
        let at = |text: &str| Callee::Function(source.find(text).unwrap());
        let (down, lambda, main) = (of(at("if n")), of(at("down(x)")), of(at("List.map")));
        let map = of(Callee::Builtin("List.map"));
        assert_eq!((down.calls, lambda.calls, map.calls, main.calls), (5, 2, 1, 1));
        // Recursion counts once, so nothing takes longer than its caller.
        assert!(down.total_ns <= lambda.total_ns && lambda.total_ns <= map.total_ns && map.total_ns <= main.total_ns);
        assert!(times.iter().map(|t| t.self_ns).sum::<u64>() <= main.total_ns);
    }

    #[test]
    fn a_failed_call_closes() {
        let source = "let bad = () => List.nth(\"x\", [])\nlet main = () => bad()";
        let module = crate::lower(crate::parse(source).unwrap()).unwrap();
        let session = crate::Session::load(&module, &mut NoHost).map_err(|f| f.error).unwrap();
        start();
        assert!(session.call("main", vec![], &mut NoHost).is_err());
        RECORDER.with_borrow(|r| assert!(r.stack.is_empty()));
        assert_eq!(stop().iter().map(|t| t.calls).sum::<u64>(), 3);
    }
}
