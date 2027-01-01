//! Read-class inference (`functor_lang::reads::infer`): which `impure[…]`
//! classes each top-level def can reach, report-only.

use functor_lang::project::{BundledModule, Project};
use functor_lang::reads::{infer, Inferred, ReadClass};
use std::path::PathBuf;

/// Stand-ins for the engine prelude's impure built-ins.
fn prelude() -> Vec<BundledModule> {
    vec![
        BundledModule::interface(
            "File",
            "impure[file]\nlet exists : (string) => bool\n\
             impure[file]\nlet size : (string) => float\n",
        ),
        BundledModule::interface(
            "Physics",
            "impure[physics]\nlet height : (string) => float\nlet gravity : () => float\n",
        ),
        BundledModule::interface(
            "Ui",
            "type view = host\nimpure[ui]\nlet button : (string, float) => view\n",
        ),
        BundledModule::interface(
            "Job",
            "let run : (string, ('i) => 'o, 'i, ('r) => 'msg) => Effect.t\n",
        ),
        BundledModule::interface(
            "Effect",
            "type t = host\nlet none : () => t\nlet log : (float) => t\n\
             let after : (() => bool) => t\nlet batch : (List<t>) => t\n",
        ),
    ]
}

fn project(files: &[(&str, &str)]) -> Project {
    let sources = files
        .iter()
        .map(|(path, src)| (PathBuf::from(path), src.to_string()))
        .collect();
    functor_lang::project::load_sources_with_bundled_modules(sources, &prelude())
        .unwrap_or_else(|e| panic!("{}", e.render()))
}

fn load(files: &[(&str, &str)]) -> (Project, Inferred) {
    let project = project(files);
    let (errors, types) = project.check_with_types();
    assert!(errors.is_empty(), "{errors:?}");
    let inferred = infer(&project.module, &types);
    (project, inferred)
}

fn classes(inferred: &Inferred, def: &str) -> Vec<&'static str> {
    inferred.classes(def).into_iter().map(ReadClass::name).collect()
}

#[test]
fn direct_and_transitive_calls_reach_the_builtin() {
    let (_, inferred) = load(&[(
        "game.fun",
        "let has = (p) => File.exists(p)\n\
         let check = (p) => has(p)\n\
         let outer = (p) => if check(p) then Physics.height(\"a\") else 0.0\n\
         let calm = (x) => x + Physics.gravity()\n",
    )]);
    assert_eq!(classes(&inferred, "has"), ["file"]);
    assert_eq!(inferred.path("has", ReadClass::File), ["File.exists"]);
    assert_eq!(inferred.path("check", ReadClass::File), ["has", "File.exists"]);
    assert_eq!(classes(&inferred, "outer"), ["file", "physics"]);
    assert_eq!(
        inferred.path("outer", ReadClass::File),
        ["check", "has", "File.exists"]
    );
    // A pure built-in in an impure module reads nothing.
    assert!(classes(&inferred, "calm").is_empty());
}

#[test]
fn mutual_recursion_reaches_a_fixed_point() {
    let (_, inferred) = load(&[(
        "game.fun",
        "let a = (n) => if n > 0.0 then b(n - 1.0) else File.exists(\"x\")\n\
         let b = (n) => a(n)\n",
    )]);
    assert_eq!(classes(&inferred, "a"), ["file"]);
    assert_eq!(classes(&inferred, "b"), ["file"]);
    assert_eq!(inferred.path("b", ReadClass::File), ["a", "File.exists"]);
}

#[test]
fn calls_across_modules_carry_their_classes() {
    let (_, inferred) = load(&[
        (
            "game.fun",
            "let level = World.load(\"level.bin\")\n\
             let reload = (p) => World.load(p)\n\
             let tick = (m) => m + level\n",
        ),
        ("world.fun", "let load = (p) => File.size(p) * 2.0\n"),
    ]);
    assert_eq!(classes(&inferred, "World.load"), ["file"]);
    assert_eq!(inferred.path("reload", ReadClass::File), ["World.load", "File.size"]);
    assert_eq!(classes(&inferred, "level"), ["file"]);
    // `level` is a float: already read at load, so using it reads nothing.
    assert!(classes(&inferred, "tick").is_empty());
}

#[test]
fn a_function_passed_or_stored_is_charged_where_it_is_named() {
    let (_, inferred) = load(&[(
        "game.fun",
        "type Api = { has: (string) => bool }\n\
         let apply = (f, x) => f(x)\n\
         let viaArg = (p) => apply(File.exists, p)\n\
         let reader = File.exists\n\
         let viaValue = (p) => reader(p)\n\
         let api: Api = { has: (p) => File.exists(p) }\n\
         let viaRecord = (p) => api.has(p)\n",
    )]);
    // The higher-order function itself is pure; its caller pays.
    assert!(classes(&inferred, "apply").is_empty());
    assert_eq!(inferred.path("viaArg", ReadClass::File), ["File.exists"]);
    // A stored function (a partial, a record field) keeps spreading.
    assert_eq!(classes(&inferred, "reader"), ["file"]);
    assert_eq!(inferred.path("viaValue", ReadClass::File), ["reader", "File.exists"]);
    assert_eq!(inferred.path("viaRecord", ReadClass::File), ["api.has", "File.exists"]);
}

#[test]
fn closure_free_values_stop_the_spread() {
    let (_, inferred) = load(&[(
        "game.fun",
        "type Level = { size: float, tags: List<string> }\n\
         type Tree =\n  | Leaf\n  | Node(left: Tree, right: Tree, size: float)\n\
         type Lazy =\n  | Done(size: float)\n  | Later(next: (float) => Lazy)\n\
         let level: Level = { size: File.size(\"a\"), tags: [] }\n\
         let tree = Node(Leaf, Leaf, File.size(\"b\"))\n\
         let lazy = Later((x) => Done(File.size(\"c\")))\n\
         let fx = Effect.after(() => File.exists(\"d\"))\n\
         let pair = (File.size(\"e\"), Physics.height(\"f\"))\n\
         let draw = (m) => level.size + m\n\
         let walk = (t) => match tree with | Node(l, r, s) => s | Leaf => 0.0\n\
         let force = (m) => match lazy with | Later(f) => f(m) | Done(s) => Done(s)\n\
         let effects = (m) => fx\n\
         let both = (m) => pair\n",
    )]);
    for value in ["level", "tree", "lazy", "fx"] {
        assert_eq!(classes(&inferred, value), ["file"], "{value}");
    }
    // Records, recursive variants and tuples of data stop it.
    assert!(classes(&inferred, "draw").is_empty());
    assert!(classes(&inferred, "walk").is_empty());
    assert!(classes(&inferred, "both").is_empty());
    // A variant holding a function, and an `Effect.t`, don't.
    assert_eq!(inferred.path("force", ReadClass::File), ["lazy", "File.size"]);
    assert_eq!(inferred.path("effects", ReadClass::File), ["fx", "File.exists"]);
}

/// A value whose type is still generic (`Result.t<float, 'e>`, `List<'a>`)
/// is data too: nothing but `unknown` can put a function there.
#[test]
fn generic_data_values_stop_the_spread() {
    let (_, inferred) = load(&[(
        "game.fun",
        "let size = if File.exists(\"a\") then Result.Ok(File.size(\"a\")) else Result.Ok(0.0)\n\
         let none = if File.exists(\"b\") then [] else []\n\
         let tick = (m) => match size with | Result.Ok(s) => s + m | Result.Error(e) => m\n\
         let count = (m) => List.length(none) + m\n",
    )]);
    assert_eq!(classes(&inferred, "size"), ["file"]);
    assert!(classes(&inferred, "tick").is_empty());
    assert!(classes(&inferred, "count").is_empty());
}

/// A local lambda counts where it's called, not where it's named.
#[test]
fn a_local_lambda_counts_only_when_called() {
    let (_, inferred) = load(&[(
        "game.fun",
        "let idle = (m) => let f = (x) => File.exists(x) in m\n\
         let busy = (m) => let f = (x) => File.exists(x) in f(\"a\")\n",
    )]);
    assert!(classes(&inferred, "idle").is_empty());
    assert_eq!(classes(&inferred, "busy"), ["file"]);
}

/// The pass is sound only modulo `unknown`: erasing a function's type hides
/// it. The run-time `note_read` is the authority for exactly this reason.
#[test]
fn unknown_erasure_is_a_known_miss() {
    let (_, inferred) = load(&[(
        "game.fun",
        "let erase = (x: unknown): float => x\n\
         let hidden = erase(File.exists)\n\
         let invoke = (f: unknown) => f(\"flag\")\n\
         let observed = (m) => invoke(hidden)\n",
    )]);
    assert_eq!(classes(&inferred, "hidden"), ["file"]);
    assert!(classes(&inferred, "observed").is_empty());
}

#[test]
fn hover_shows_a_defs_inferred_classes() {
    let src = "let has = (p) => File.exists(p)\n\
               let size = File.size(\"a\")\n\
               let tick = (m) => if has(\"x\") then size else m\n\
               let calm = (m) => m + size\n";
    let (project, _) = load(&[("game.fun", src)]);
    let (_, types) = project.check_with_types();
    let base = project
        .sources
        .file_by_path(std::path::Path::new("game.fun"))
        .expect("the entry")
        .base;
    let hover = |needle: &str| {
        let offset = base + src.find(needle).expect("in source") + 1;
        functor_lang::hover::hover_text(&project.module, &types, offset).map(|(_, text)| text)
    };
    assert_eq!(
        hover("tick =").as_deref(),
        Some("impure[file]\ntick : (float) => float")
    );
    assert_eq!(hover("size =").as_deref(), Some("impure[file]\nsize : float"));
    assert_eq!(hover("calm =").as_deref(), Some("calm : (float) => float"));
    // A reference to a def leads with its header too.
    assert_eq!(
        hover("has(\"x\")").as_deref(),
        Some("impure[file]\nhas : (string) => bool")
    );
}

/// [`functor_lang::reads::phase_errors`] for the plain entry contract, each
/// as `line: message`.
fn phase(src: &str) -> Vec<String> {
    let (project, _) = load(&[("game.fun", src)]);
    let (_, types) = project.check_with_types();
    let entry = functor_lang::reads::Entry {
        hooks: &["tick", "draw", "ui"],
        init: "init",
        config: "config",
        loading: "loading",
    };
    functor_lang::reads::phase_errors(&project.module, &types, &entry)
        .into_iter()
        .map(|error| {
            let (_, line, _) = project.sources.resolve(error.span.start);
            format!("{line}: {}", error.message)
        })
        .collect()
}

#[test]
fn the_loading_screen_reads_nothing() {
    let errors = phase(
        "let size = (p) => File.size(p)\n\
         let loading = (p, tts) => p + size(\"level.bin\")\n",
    );
    assert_eq!(
        errors,
        ["2: `loading` can't read project files (loading → size → File.size): it draws the \
loading screen before the top-level values have loaded — draw from its `progress`, `tts` and \
plain values"]
    );
    assert!(phase("let loading = (p, tts) => p * 2.0\n").is_empty());
    let errors = phase(
        "let logo = File.size(\"logo.bin\")\n\
         let loading = (p, tts) => p + logo\n",
    );
    assert_eq!(
        errors,
        ["1: `loading` uses `logo`, which reads project files at load (logo → File.size): the \
loading screen draws before the top-level values have loaded — draw from its `progress`, `tts` \
and plain values"]
    );
}

#[test]
fn a_file_read_reached_from_a_hook_is_an_error() {
    let errors = phase(
        "let load = (p) => File.size(p)\n\
         let clip = (p) => load(p) * 2.0\n\
         let level = clip(\"level.bin\")\n\
         let tick = (m) => m + clip(\"walk.anim\") + level\n",
    );
    assert_eq!(
        errors,
        ["4: `tick` reads project files (tick → clip → load → File.size), but files are read \
only at load, so the answer isn't pinned for replay — read it in a top-level value and use \
that value in `tick`, or ask for it with `File.load` (or compute with it in `Job.run`): the \
result arrives through `update`"]
    );
}

#[test]
fn physics_and_ui_reads_at_load_are_errors() {
    let errors = phase(
        "let eye = (t) => Physics.height(t) + 1.0\n\
         let start = eye(\"player\")\n\
         let menu = Ui.button(\"go\", 1.0)\n\
         let tick = (m) => m + eye(\"player\")\n",
    );
    assert_eq!(
        errors,
        [
            "2: `start` reads the live physics world at load (start → eye → Physics.height), \
but no world has been stepped yet — read it in a hook (`tick`, `draw`, …), or compute it \
from data",
            "3: `menu` builds UI handlers at load (menu → Ui.button), but their slots belong \
to one frame — build the view in `ui`",
        ]
    );
}

/// Fable H1: a lambda passed to a call may run now; one stored in a record,
/// list or variant only runs when called later. File data a value holds is
/// already read, so a hook using it reads nothing.
#[test]
fn only_lambdas_that_may_run_count_at_load() {
    let errors = phase(
        "type Viewer = { tick: (float) => float, size: float }\n\
         let viewer: Viewer = { tick: (m) => m + Physics.height(\"a\"), size: File.size(\"v\") }\n\
         let held = [(m) => Physics.height(\"b\")]\n\
         type Box = | Boxed(f: (float) => float)\n\
         let boxed = Boxed((m) => Physics.height(\"c\"))\n\
         let mapped = List.map((t) => Physics.height(t), [\"d\"])\n\
         let local = let f = (t) => Physics.height(t) in f(\"e\")\n\
         let tick = (m) => viewer.tick(m) + viewer.size\n",
    );
    assert_eq!(errors.len(), 2, "{errors:#?}");
    assert!(errors[0].starts_with("6: `mapped` reads the live physics world"), "{errors:#?}");
    assert!(errors[1].starts_with("7: `local` reads the live physics world"), "{errors:#?}");
}

#[test]
fn init_and_config_read_nothing() {
    let errors = phase(
        "let level = File.size(\"level.bin\")\n\
         let init = { size: level, probe: File.size(\"x\") }\n\
         let config = if File.exists(\"y\") then 1.0 else 0.0\n",
    );
    assert_eq!(
        errors,
        [
            "2: `init` can't read project files (init → File.size): read them in a top-level \
value (`let level = …`) and use that value in `init`",
            "3: `config` can't read project files (config → File.exists): it's read first, to \
learn which paths are external — read them in a top-level value `config` doesn't use",
        ]
    );
}

#[test]
fn memo_builders_read_nothing() {
    let errors = phase(
        "let build = (d) => if Physics.height(\"a\") > d then Scene.cube() else Scene.cube()\n\
         let pure = (d) => Scene.cube()\n\
         let draw = (m) => Scene.group([\n\
           Scene.memo(\"a\", m, build),\n\
           Scene.memo(\"b\", m, (d) => if File.exists(\"c\") then Scene.cube() else Scene.cube()),\n\
           Scene.memo(\"c\", m, pure)])\n",
    );
    assert_eq!(
        errors,
        [
            "4: a Scene.memo builder can't read the live physics world (builder → build → \
Physics.height): deps can't capture it, so the cached result would freeze — make that read \
outside the memo and pass the values the builder needs in deps",
            // The memo error stands for the hook's file error at the same read.
            "5: a Scene.memo builder can't read project files (builder → File.exists): deps \
can't capture it, so the cached result would freeze — read the file in a top-level value and \
use that value in the builder",
        ]
    );
}

#[test]
fn unit_constructors_and_operators_read_nothing() {
    let errors = phase(
        "type len = | Len(m: float)\n\
         let meters = (x): len => Len(x * File.size(\"scale\"))\n\
         let add = (a: len, b: len): len => Len(Physics.height(\"a\"))\n\
         unit u = meters\n\
         unit u (+) = add\n",
    );
    assert_eq!(
        errors,
        [
            "4: the `u` unit can't read project files (u → meters → File.size): it runs \
wherever a `1u` literal appears, so it must be pure",
            "5: the `u` unit's (+) can't read the live physics world ((+) → add → \
Physics.height): it runs wherever (+) meets a `u` value, so it must be pure",
        ]
    );
}

#[test]
fn expects_may_read_files_but_not_physics() {
    let errors = phase(
        "expect File.size(\"a\") > 0.0\n\
         expect Physics.height(\"b\") > 0.0\n",
    );
    assert_eq!(
        errors,
        ["2: this `expect` can't read the live physics world (expect → Physics.height): \
expects run at load, outside any frame"]
    );
}

/// A value built by a function holds only the code the function returns: a
/// file read made while building it (`mesh`) ran at load.
#[test]
fn a_built_value_holds_only_its_results_code() {
    let errors = phase(
        "type Viewer = { tick: (float) => float, mesh: float }\n\
         let make = (p): Viewer => { tick: (m) => m + Physics.height(p), mesh: File.size(p) }\n\
         let viewer = make(\"v.bin\")\n\
         let tick = (m) => viewer.tick(m) + viewer.mesh\n\
         let draw = (m) => make(\"w.bin\").tick(m)\n",
    );
    assert_eq!(errors.len(), 1, "{errors:#?}");
    assert!(
        errors[0].starts_with("5: `draw` reads project files (draw → make → File.size)"),
        "{errors:#?}"
    );
}

#[test]
fn an_ensures_that_calls_its_result_runs_the_returned_code() {
    let errors = phase(
        "type Api = { has: (string) => bool, size: (string) => float }\n\
         let probe = () ensures result() => () => File.exists(\"map.txt\")\n\
         let kept = () ensures true => () => File.exists(\"map.txt\")\n\
         let api = (): Api ensures result.has(\"a\") => { has: (p) => File.exists(p), size: (p) => 0.0 }\n\
         let calm = (): Api ensures result.size(\"a\") == 0.0 => { has: (p) => File.exists(p), size: (p) => 0.0 }\n\
         let tick = (m, dt, tts) => let a = probe() in let b = kept() in m\n\
         let draw = (m, tts) => let a = api() in let b = calm() in m\n",
    );
    assert_eq!(errors.len(), 2, "{errors:?}");
    assert!(errors.iter().any(|e| e.contains("tick → probe → File.exists")), "{errors:?}");
    assert!(errors.iter().any(|e| e.contains("draw → api → File.exists")), "{errors:?}");
}

/// A call through a local record charges the field called, not its siblings.
#[test]
fn a_local_records_field_is_charged_alone() {
    let draw = |body: &str| {
        phase(&format!(
            "type Api = {{ step: (float) => float, read: (string) => bool }}\n\
             let api: Api = {{ step: (x) => x, read: (p) => File.exists(p) }}\n\
             let make = (): Api ensures result.step(1.0) == 1.0 => api\n\
             let draw = (m, tts) => {body}\n"
        ))
    };
    let local = "let a: Api = { step: (x) => x, read: (p) => File.exists(p) } in let b = a in";
    for (body, reads) in [
        ("let a = api in a.step(1.0)", false),
        ("let a = api in a.read(\"x\")", true),
        (&format!("{local} b.step(1.0)"), false),
        (&format!("{local} b.read(\"x\")"), true),
        ("let a = make() in m", false),
        // Code the call only returns doesn't run.
        ("let a = { mk: () => () => File.exists(\"x\") } in let b = a.mk() in m", false),
        ("let a = { mk: () => { read: () => File.exists(\"x\") } } in let b = a.mk() in m", false),
    ] {
        assert_eq!(!draw(body).is_empty(), reads, "{body}");
    }
}

#[test]
fn local_record_results_are_charged_only_when_called() {
    let factory = "let a = { mk: () => () => File.exists(\"x\") } in";
    let record = "let a = { mk: () => { read: (p) => File.exists(p), ok: () => true } } in";
    for (body, reads) in [
        (
            "let a = { mk: () => let f = () => File.exists(\"x\") in f } in a.mk()()".into(),
            true,
        ),
        (
            "let a = { mk: () => (p, q) => File.exists(p) } in let f = a.mk()(\"x\") in f(\"y\")".into(),
            true,
        ),
        (
            "let a = { mk: (x) => (y) => { read: () => File.exists(y) } } in \
             a.mk(\"unused\", \"x\").read()".into(),
            true,
        ),
        ("let a = { mk: (x) => (y) => File.exists(y) } in a.mk(\"x\", \"y\")".into(), true),
        (
            "let a = { inner: { mk: () => let f = () => File.exists(\"x\") in f } } in \
             a.inner.mk()()".into(),
            true,
        ),
        (
            "let a = { inner: { mk: () => let ok = File.exists(\"x\") in () => ok } } in \
             a.inner.mk()()".into(),
            true,
        ),
        (
            "let a = { mk: () => () => let f = (p, q) => File.exists(p) && File.exists(q) in \
             let unused = f(\"x\") in true } in a.mk()()".into(),
            false,
        ),
        ("let f = (p, q) => File.exists(p) in let b = f(\"x\") in b(\"y\")".into(), true),
        ("let a = { mk: () => { read: File.exists } } in a.mk().read(\"x\")".into(), true),
        ("let a = { mk: () => File.exists } in let b = a.mk() in true".into(), false),
        (format!("{factory} a.mk()()"), true),
        (format!("{factory} let b = a.mk() in b()"), true),
        (format!("{record} a.mk().read(\"x\")"), true),
        (format!("{record} let b = a.mk() in b.ok()"), false),
        (format!("{record} let b = a.mk() in b.ok() && b.read(\"x\")"), true),
        (
            "let a = { mk: () => (p, q) => File.exists(p) } in let b = a.mk()(\"x\") in true".into(),
            false,
        ),
        (
            "let mut a = { mk: () => () => File.exists(\"x\") } in \
             a := { mk: () => () => true }; a.mk()()".into(),
            false,
        ),
    ] {
        let errors = phase(&format!("let draw = (m, tts) => {body}\n"));
        assert_eq!(errors.len(), usize::from(reads), "{body}: {errors:?}");
        if reads {
            assert!(errors[0].contains("File.exists"), "{errors:?}");
        }
    }
}

#[test]
fn local_factory_lookup_has_a_shared_visit_limit() {
    // The call, field, local, record and two lambdas use six visits.
    for (aliases, expected) in [(26, 1), (27, 0)] {
        let mut src = "let draw = (m, tts) => let a0 = { mk: () => () => File.exists(\"x\") } in ".to_string();
        for n in 1..=aliases {
            src += &format!("let a{n} = a{} in ", n - 1);
        }
        src += &format!("a{aliases}.mk()()\n");
        assert_eq!(phase(&src).len(), expected, "{aliases} aliases");
    }
}

#[test]
fn building_or_discarding_a_factory_result_does_not_call_it() {
    let errors = phase(
        "let exported = let api = { mk: () => () => File.exists(\"x\") } in api.mk\n\
         let make = () => let h = { mk: () => let n = File.size(\"x\") in (x) => x + n } in\n\
           let f = h.mk() in { step: (x) => f(x) }\n\
         let built = make()\n\
         let draw = (m, tts) => let b = exported() in let a = built in a.step(1.0)\n",
    );
    assert!(errors.is_empty(), "{errors:?}");
}

/// Each field is walked once, however many calls reach it.
#[test]
fn nested_local_records_are_walked_once() {
    let mut body = "let r0: R = { ok: () => File.exists(\"x\") } in ".to_string();
    for i in 1..30 {
        body += &format!("let r{i}: R = {{ ok: () => r{0}.ok() && r{0}.ok() }} in ", i - 1);
    }
    let errors = phase(&format!(
        "type R = {{ ok: () => bool }}\nlet draw = (m, tts) => {body} r29.ok()\n"
    ));
    assert_eq!(errors.len(), 1, "{errors:?}");
}

/// Code that only runs while a value is built, or that a value holds but no
/// one calls, isn't charged where the value is used.
#[test]
fn reads_that_cannot_run_are_not_errors() {
    let errors = phase(
        "type Viewer = { tick: (float) => float, size: float, present: bool }\n\
         let shown = (x) => x\n\
         let viewer: Viewer = { tick: (m) => m + Physics.height(\"a\"), size: 1.0, present: true }\n\
         let size = shown(viewer.size)\n\
         let make = (p): Viewer =>\n\
           let probe = () => File.exists(p) in { tick: (m) => m, size: 0.0, present: probe() }\n\
         let built = make(\"x\")\n\
         let tick = (m) => let unused = () => File.exists(\"y\") in built.tick(m)\n",
    );
    assert!(errors.is_empty(), "{errors:#?}");
}

/// Calling one field of a record value runs that field only; a lambda handed
/// to a call that keeps it (an `Effect.t`, a record of handlers) only runs
/// later.
#[test]
fn stored_code_is_charged_where_it_runs() {
    let errors = phase(
        "type Viewer = { tick: (float) => float, reload: () => bool, start: () => float }\n\
         type Probe = { label: string, read: () => float }\n\
         let viewer: Viewer = {\n\
           tick: (m) => m + 1.0,\n\
           reload: () => File.exists(\"v.bin\"),\n\
           start: () => Physics.height(\"p\") }\n\
         let fresh = viewer.reload()\n\
         let probe = (label: string, read: () => float): Probe => { label: label, read: read }\n\
         let probes = [probe(\"x\", () => Physics.height(\"p\"))]\n\
         let later = Effect.after(() => Physics.height(\"p\") > 0.0)\n\
         let tick = (m) => viewer.tick(m) + List.length(probes)\n\
         let draw = (m) => Scene.memo(\"k\", m, viewer.tick)\n\
         let init = viewer.start()\n",
    );
    // Only `init` runs a physics read at load.
    assert_eq!(errors.len(), 1, "{errors:#?}");
    assert!(
        errors[0].starts_with(
            "13: `init` reads the live physics world at load (init → viewer.start → Physics.height)"
        ),
        "{errors:#?}"
    );
}

/// An alias of a record value, a local factory and a discarded match
/// scrutinee hold no more code than they return.
#[test]
fn returned_code_follows_aliases_and_locals() {
    let errors = phase(
        "type Api = { step: (float) => float, read: () => bool }\n\
         type Box = | Boxed(read: () => bool)\n\
         let api: Api = { step: (m) => m, read: () => File.exists(\"x\") }\n\
         let alias = api\n\
         let saved = let make = () => let present = File.exists(\"y\") in (m: float) => m in make()\n\
         let boxed = match Boxed(() => File.exists(\"z\")) with | Boxed(r) => (m: float) => m\n\
         let tick = (m) => alias.step(m) + saved(m) + boxed(m)\n",
    );
    assert!(errors.is_empty(), "{errors:#?}");
}

#[test]
fn a_job_function_may_read_files_but_not_live_state() {
    let errors = phase(
        "type Msg = | Done(r: float)\n\
         let size = (p) => File.size(p)\n\
         let fine = (p) => size(p)\n\
         let live = (p) => Physics.height(p)\n\
         let tick = (m) => (m, Effect.batch([Job.run(\"a\", fine, \"x\", Done), Job.run(\"b\", live, \"x\", Done)]))\n",
    );
    assert_eq!(
        errors,
        ["5: a `Job.run` function can't read the live physics world (job → live → Physics.height): it \
runs on a worker, off the frame — read it in a hook and put it in the input"]
    );
}

/// `game.fun` as an editor shows it: each `!` hint in place, then its
/// tooltips in order. Parameter type hints are left out.
fn marked(files: &[(&str, &str)]) -> (String, Vec<String>) {
    let project = project(files);
    let (errors, types) = project.check_with_types();
    assert!(errors.is_empty(), "{errors:?}");
    let file = project
        .sources
        .file_by_path(std::path::Path::new("game.fun"))
        .expect("the entry");
    let ours = |offset| (file.base..=file.base + file.src.len()).contains(&offset);
    let hints = functor_lang::inlay::read_hints(&project.module, &types, ours);
    let mut shown = file.src.to_string();
    for hint in hints.iter().rev() {
        shown.insert_str(hint.offset - file.base, &hint.label);
    }
    let tooltips = hints.into_iter().filter_map(|hint| hint.tooltip).collect();
    (shown, tooltips)
}

/// Asserts `expected` is what the editor shows for it without its `!`s.
/// (`!=` and `!x` would lose theirs, so cases don't use them.)
fn assert_marked(expected: &str) {
    let (shown, _) = marked(&[("game.fun", &expected.replace('!', ""))]);
    assert_eq!(shown, expected);
}

#[test]
fn a_call_that_reads_is_marked_with_its_class_and_path() {
    let (shown, tooltips) = marked(&[
        (
            "game.fun",
            "let level = File.size(\"a\")\n\
             let ground = (tag) => Physics.height(tag)\n\
             let feet = (m) => ground(\"player\") + m\n\
             let tick = (m) => feet(m) + Physics.gravity()\n\
             let ui = (m) => Ui.button(\"go\", m)\n\
             let world = World.load(\"b\")\n\
             let both = (p) => if File.exists(p) then Physics.height(p) else 0.0\n\
             let all = (m) => both(\"c\")\n",
        ),
        ("world.fun", "let load = (p) => File.size(p) * 2.0\n"),
    ]);
    assert_eq!(
        shown,
        "let level = File.size!(\"a\")\n\
         let ground = (tag) => Physics.height!(tag)\n\
         let feet = (m) => ground!(\"player\") + m\n\
         let tick = (m) => feet!(m) + Physics.gravity()\n\
         let ui = (m) => Ui.button!(\"go\", m)\n\
         let world = World.load!(\"b\")\n\
         let both = (p) => if File.exists!(p) then Physics.height!(p) else 0.0\n\
         let all = (m) => both!(\"c\")\n"
    );
    assert_eq!(
        tooltips,
        [
            "reads file (project files): File.size",
            "reads physics (the live physics world): Physics.height",
            "reads physics (the live physics world): ground → Physics.height",
            "reads physics (the live physics world): feet → ground → Physics.height",
            "reads ui (UI handler slots): Ui.button",
            "reads file (project files): World.load → File.size",
            "reads file (project files): File.exists",
            "reads physics (the live physics world): Physics.height",
            "reads file (project files): both → File.exists\n\
             reads physics (the live physics world): both → Physics.height",
        ]
    );
}

#[test]
fn a_piped_call_is_marked_after_its_name() {
    assert_marked("let f = (p) => p |> File.exists!\n");
    assert_marked("let f = (ps) => ps |> List.map!(File.size) |> List.length\n");
}

/// The call that runs a function it's handed reads what that function reads.
#[test]
fn a_function_handed_to_a_call_is_charged_when_it_runs() {
    assert_marked("let f = (ps) => List.map!((p) => File.size!(p), ps)\n");
    assert_marked("let apply = (f, x) => f(x)\nlet g = (p) => apply!(File.exists, p)\n");
    assert_marked(
        "let each = (f, xs) => List.map(f, xs)\nlet g = (ps) => each!(File.exists, ps)\n",
    );
}

#[test]
fn effects_and_stored_functions_are_not_marked() {
    assert_marked("let f = (m) => (m, Effect.log(m))\n");
    // The lambda's own call reads, whenever it runs; building the effect doesn't.
    assert_marked("let f = (m) => (m, Effect.after(() => File.exists!(\"x\")))\n");
    assert_marked(
        "type Msg = | Done(r: float)\n\
         let size = (p) => File.size!(p)\n\
         let f = (m) => (m, Job.run(\"a\", size, \"x\", Done))\n",
    );
    assert_marked("let has = (a, b) => File.exists!(a) && b\nlet f = (m) => has(\"x\")\n");
}

/// Names a call goes through: aliases, partial calls, local functions and
/// record fields.
#[test]
fn a_call_is_followed_to_the_function_it_runs() {
    assert_marked("let has = File.exists\nlet f = (p) => has!(p)\n");
    assert_marked(
        "let has = (a, b) => File.exists!(a) && b\nlet x = has(\"x\")\nlet f = (b) => x!(b)\n",
    );
    assert_marked("let f = (p) => let has = (q) => File.exists!(q) in has!(p)\n");
    assert_marked("let f = (m) => let has = (q) => File.exists!(q) in m\n");
    assert_marked(
        "type Api = { read: (string) => bool, step: (float) => float }\n\
         let api: Api = { read: (p) => File.exists!(p), step: (x) => x }\n\
         let f = (p) => let a = api in a.read!(p)\n\
         let g = (x) => api.step(x)\n\
         let h = (x) => g(x)\n",
    );
}

/// Where [`infer`] charges what it can't tell apart, a mark would be wrong.
#[test]
fn a_call_that_only_might_read_is_not_marked() {
    // A nested record's sibling field.
    let (_, inferred) = load(&[(
        "game.fun",
        "let api = { io: { read: (p) => File.exists(p), step: (x) => x } }\n\
         let f = (x) => api.io.step(x)\n",
    )]);
    assert_eq!(classes(&inferred, "f"), ["file"]);
    assert_marked(
        "let api = { io: { read: (p) => File.exists!(p), step: (x) => x } }\n\
         let f = (x) => api.io.step(x)\n\
         let g = (x) => f(x)\n\
         let h = (p) => api.io.read!(p)\n",
    );
    // Code a call only returns.
    assert_marked(
        "let api = { mk: () => () => File.exists!(\"x\") }\n\
         let f = (m) => let g = api.mk() in m\n",
    );
    assert_marked(
        "let mk = () => () => File.exists!(\"x\")\n\
         let alias = mk\n\
         let f = (m) => let g = alias() in m\n",
    );
}

#[test]
fn calls_in_expects_and_modules_are_marked() {
    assert_marked(
        "module World {\n  let has = (p) => File.exists!(p)\n}\nexpect World.has!(\"x\")\n",
    );
}

/// A type error leaves the marks, its own call's included.
#[test]
fn a_type_error_keeps_the_marks() {
    let src = "let bad = 1.0 + \"x\"\nlet f = (p) => File.exists(p)\nlet g = (m) => File.size(m + 1.0)\n";
    let project = project(&[("game.fun", src)]);
    let (errors, types) = project.check_with_types();
    assert_eq!(errors.len(), 2, "{errors:?}");
    let hints = functor_lang::inlay::read_hints(&project.module, &types, |_| true);
    assert_eq!(hints.len(), 2);
}

/// A function that is handed over but never called reads nothing.
#[test]
fn a_function_that_is_only_passed_around_is_not_marked() {
    let name = "let name = (f: (string) => bool) => \"f\"\n";
    for body in [
        // Ignored, directly and by the function it's forwarded to.
        "let g = (m) => name(File.exists)",
        "let via = (f: (string) => bool) => name(f)\nlet g = (m) => via(File.exists)",
        // Called only by a lambda nothing runs.
        "let mk = (f: (string) => bool) => let later = () => f(\"x\") in 1.0\n\
         let g = (m) => mk(File.exists)",
        // Kept by an effect or a variant.
        "let mk = (f: () => bool) => let e = Effect.after(f) in 1.0\n\
         let g = (m) => mk(() => File.exists!(\"x\"))",
        "type Box = | Boxed(f: (string) => bool)\n\
         let mk = (f: (string) => bool) => match Boxed(f) with | Boxed(_) => 1.0\n\
         let g = (m) => mk(File.exists)",
        // Given too few arguments.
        "let has = (a, b) => File.exists!(a) && b\n\
         let ap = (f: (string, bool) => bool) => let h = f(\"x\") in 1.0\n\
         let g = (m) => ap(has)",
        // Given its arguments in two calls, which a host function refuses.
        "let ap = (f: (string, float) => Ui.view) => let part = f(\"a\") in part(1.0)\n\
         let g = (m) => ap(Ui.button)",
        // Handed over second, after a partial call: only the first is called.
        "let pick = (f: (string) => bool, g: (string) => bool) => f(\"x\")\n\
         let p = pick((x) => true)\n\
         let g = (m) => p(File.exists)",
        // Handed to a function that is itself a parameter.
        "let later = (f: (string) => bool, wrap: (() => bool) => 'r) => wrap(() => f(\"x\"))\n\
         let g = (wrap) => later(File.exists, wrap)\n\
         let h = (m) => g(Effect.after)",
    ] {
        assert_marked(&format!("{name}{body}\n"));
    }
    // The same shapes, called.
    for body in [
        "let use = (f: (string) => bool) => f(\"x\")\n\
         let via = (f: (string) => bool) => use(f)\n\
         let g = (m) => via!(File.exists)",
        "let mk = (f: (string) => bool) => let now = () => f(\"x\") in now()\n\
         let g = (m) => mk!(File.exists)",
        "let any = (f: (string) => bool, ps) => List.map((p) => f(p), ps)\n\
         let g = (ps) => any!(File.exists, ps)",
    ] {
        assert_marked(&format!("{body}\n"));
    }
}

/// `unknown` hides how many arguments a function takes, not the function's
/// own definition.
#[test]
fn a_partial_call_through_unknown_is_not_marked() {
    assert_marked(
        "let read = (a, b) => File.exists!(a) && b\n\
         let erased: unknown = read\n\
         let unary: (string) => bool = erased\n\
         let g = (m) => unary(\"x\")\n",
    );
    // A host function refuses a call with too few or too many arguments.
    assert_marked(
        "let erased: unknown = File.exists\n\
         let two: (string, bool) => bool = erased\n\
         let none: () => (string) => bool = erased\n\
         let part = none()\n\
         let f = (m) => two(\"x\", true)\n\
         let g = (m) => part(\"x\")\n",
    );
}

/// The path starts at the name called, so an alias isn't skipped.
#[test]
fn a_path_starts_at_the_called_name() {
    let (shown, tooltips) = marked(&[(
        "game.fun",
        "let alias = File.exists\n\
         let f = (p) => alias(p)\n\
         let g = (ps) => List.map(alias, ps)\n\
         let h = (p) => let api = { read: File.exists } in api.read(p)\n",
    )]);
    assert_eq!(shown.matches('!').count(), 3, "{shown}");
    assert_eq!(
        tooltips,
        [
            "reads file (project files): alias → File.exists",
            "reads file (project files): List.map → File.exists",
            "reads file (project files): api.read → File.exists",
        ]
    );
    assert_marked("let f = (p) => ((q) => File.exists!(q))(p)\n");
}

/// A sum nests a term per level, and each function it calls does too.
#[test]
fn long_expressions_do_not_overflow() {
    let mut src = "let r0 = { ok: () => File.size!(\"x\") }\n".to_string();
    let terms = " + 1.0".repeat(3000);
    for i in 1..20 {
        src += &format!("let r{i} = {{ ok: () => r{}.ok!(){terms} }}\n", i - 1);
    }
    assert_marked(&src);
}

/// Each lambda is worked out once, however many calls reach it, and a
/// recursive record or callback ends.
#[test]
fn deep_and_recursive_calls_end() {
    let mut src = "let r0 = { ok: () => File.exists!(\"x\") }\n".to_string();
    for i in 1..30 {
        src += &format!("let r{i} = {{ ok: () => r{0}.ok!() && r{0}.ok!() }}\n", i - 1);
    }
    assert_marked(&src);
    assert_marked(
        "let each = (f: (float) => bool, n: float): bool =>\n  \
           if n > 0.0 then f(n) && each(f, n - 1.0) else true\n\
         let g = (m) => each!((n) => File.exists!(\"x\"), m)\n",
    );
}

/// A value defined by calling itself doesn't check (mostly), but an editor
/// asks for its hints while it's typed.
#[test]
fn a_value_that_calls_itself_ends() {
    for src in [
        "let a = a(1.0)",
        "let a: unknown = a(1.0)",
        "let a = b(1.0)\nlet b = a(1.0)",
        "let a = a",
        "let r = { go: r.go(1.0) }\nlet f = () => r.go(2.0)",
        "let add = (a, b) => a\nlet p = add(1.0)\nlet c = c(p)",
        "module M {\n  let size = size(\"a\")\n}",
    ] {
        let project = project(&[("game.fun", src)]);
        let (_, types) = project.check_with_types();
        let hints = functor_lang::inlay::read_hints(&project.module, &types, |_| true);
        assert!(hints.is_empty(), "{src}");
    }
}

/// Which calls are asked for doesn't change what they're marked with.
#[test]
fn marks_do_not_depend_on_what_is_shown() {
    let project = project(&[(
        "game.fun",
        "let api = { a: (n) => api.b(n) || File.exists(n), b: (n) => api.a(n) }\n\
         let y = api.b(\"q\")\n\
         let x = api.a(\"q\")\n",
    )]);
    let (_, types) = project.check_with_types();
    let at = |shown: &dyn Fn(usize) -> bool| -> Vec<usize> {
        functor_lang::inlay::read_hints(&project.module, &types, shown)
            .into_iter()
            .map(|hint| hint.offset)
            .collect()
    };
    let all = at(&|_| true);
    let sources = &project.sources;
    let game = sources.file_by_path(std::path::Path::new("game.fun")).unwrap();
    for offset in game.base..game.base + game.src.len() {
        let alone = at(&|o| o == offset);
        assert_eq!(!alone.is_empty(), all.contains(&offset), "{offset}");
    }
}
