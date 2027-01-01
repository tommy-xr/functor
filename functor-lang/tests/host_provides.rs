//! An external is re-checked with the host each time it's evaluated, so a
//! host that stops providing a function is obeyed (the interpreter caches
//! resolved externals per call site).

use functor_lang::{Host, HostReturn, RunError, Session, Span, Tracing, Value};

/// Provides `T.once` until it's been called once.
#[derive(Default)]
struct OnceHost {
    called: bool,
}

impl Host for OnceHost {
    fn provides(&self, path: &str) -> bool {
        path == "T.once" && !self.called
    }

    fn call(&mut self, _path: &str, args: Vec<Value>, _span: Span) -> Result<HostReturn, RunError> {
        self.called = true;
        Ok(HostReturn::Value(args.into_iter().next().unwrap()))
    }
}

#[test]
fn a_withdrawn_host_function_is_an_unknown_external() {
    let src = "let main = () => List.map((i) => T.once(i), [1.0, 2.0])";
    let module = functor_lang::lower(functor_lang::parse(src).expect("parse")).expect("lower");
    let failure = functor_lang::run_with_host(&module, Tracing::Off, &mut OnceHost::default())
        .err()
        .expect("the second call should fail");
    assert!(failure.error.message.contains("T.once"), "{}", failure.error.message);
}

#[test]
fn each_call_of_a_session_asks_its_own_host() {
    let src = "let tick = (m) => T.once(m)";
    let module = functor_lang::lower(functor_lang::parse(src).expect("parse")).expect("lower");
    let mut host = OnceHost::default();
    let Ok(session) = Session::load(&module, &mut host) else {
        panic!("module should load");
    };
    let tick = |host: &mut OnceHost| session.call("tick", vec![Value::Number(1.0)], host);
    assert!(tick(&mut host).is_ok());
    let error = tick(&mut host).err().expect("withdrawn since the last call");
    assert!(error.message.contains("T.once"), "{}", error.message);
    assert!(tick(&mut OnceHost::default()).is_ok());
}

fn checked_signature(sig: &str, src: &str) -> functor_lang::project::Project {
    functor_lang::project::load_sources_with_prelude(
        vec![("game.fun".into(), src.into())],
        &[("T".into(), sig.into())],
    )
    .unwrap_or_else(|e| panic!("{}", e.message))
}

#[test]
fn host_postcondition_checks_the_return_and_can_be_erased() {
    let mut project = checked_signature(
        "let once : (float) => float ensures result >= 0.0",
        "let tick = (m) => T.once(m)",
    );
    assert!(project.check().is_empty());
    let tick = |module: &functor_lang::ir::Module, n| {
        let mut host = OnceHost::default();
        let session = Session::load(module, &mut host).unwrap_or_else(|_| panic!("load"));
        session.call("tick", vec![Value::Number(n)], &mut host)
    };
    assert!(tick(&project.module, 0.0).is_ok());
    let err = tick(&project.module, -1.0).err().expect("bad host result");
    assert!(
        err.message.contains("T.once") && err.message.contains("ensures result >= 0.0"),
        "{}",
        err.message
    );
    let (file, _, _) = project.sources.resolve(err.span.start);
    assert!(
        file.path.ends_with("t.funi") || file.path.ends_with("T.funi"),
        "{:?}",
        file.path
    );
    project.module.erase_contracts();
    assert!(tick(&project.module, -1.0).is_ok());
}

#[test]
fn host_postcondition_checks_the_result_type_and_requires_a_bool() {
    for condition in ["result", "result + true > 0.0"] {
        let project = checked_signature(
            &format!("let once : (float) => float ensures {condition}"),
            "let value = T.once(1.0)",
        );
        assert!(!project.check().is_empty(), "{condition}");
    }
}

#[test]
fn host_checks_cannot_specialize_a_polymorphic_signature() {
    let project = checked_signature(
        "let once : ('a) => 'a ensures result >= 0.0",
        "let value = T.once(1.0)",
    );
    assert!(project.check().iter().any(|d| d.message.contains("float, bool or string")));
}

#[test]
fn host_postconditions_only_see_result() {
    for sig in [
        "let once : (float) => float ensures x >= 0.0",
        "let once : (float) => float ensures T.once(result) == result",
        "let once : float ensures result >= 0.0",
    ] {
        assert!(functor_lang::parse_interface(sig).is_err(), "{sig}");
    }
}

#[test]
fn changed_postcondition_rechecks_a_loaded_value() {
    let load = |limit: &str, previous: Option<&Session>| {
        let project = checked_signature(
            &format!("let once : (float) => float ensures result >= {limit}"),
            "let value = T.once(1.0)",
        );
        let (errors, types) = project.check_with_types();
        assert!(errors.is_empty());
        let types = functor_lang::reuse::def_types(&project.module, &types);
        Session::load_reusing(&project.module, &mut OnceHost::default(), previous, types)
    };
    let (first, _) = load("0.0", None).unwrap_or_else(|_| panic!("cold load"));
    let err = load("2.0", Some(&first)).err().expect("tightened bound");
    assert!(
        err.error.message.contains("ensures result >= 2.0"),
        "{}",
        err.error.message
    );
}

#[test]
fn a_builtin_also_checks_its_declared_result() {
    let project = functor_lang::project::load_sources_with_prelude(
        vec![("game.fun".into(), "let value = Math.abs(1.0)".into())],
        &[(
            "Math".into(),
            include_str!("../stdlib/math.funi").replace(
                "let abs : (float) => float",
                "let abs : (float) => float ensures result < 0.0",
            ),
        )],
    )
    .unwrap_or_else(|e| panic!("{}", e.message));
    let err = Session::load(&project.module, &mut OnceHost::default())
        .err()
        .expect("broken bound");
    assert!(
        err.error.message.contains("Math.abs"),
        "{}",
        err.error.message
    );
}
