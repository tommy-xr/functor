//! Run a game project's inline `expect` tests under the ENGINE prelude,
//! headlessly — no GL context, no window, no game loop.
//!
//! `functor-lang test` (the language crate's CLI) evaluates expects under the
//! plain `NoHost` prelude, so it fails on any project whose modules mention
//! `Scene.*` / `Sprite.*` / `Camera3D.*` — and `file = module` means *every*
//! sibling loads, so one rendering module is enough to make a whole game
//! untestable. This module supplies the real [`FunctorHost`] instead, which is
//! the same host the shells run and is a unit struct: no external in the
//! registry touches GL, performs IO, or spawns a thread — they build protocol
//! values (a `Scene.cube(…)` builds a scene node) or *descriptors* (an
//! `Effect.*` describes an effect; performing it is the producer's effect
//! broker, which never runs here). So it is safe to instantiate off-GPU.
//!
//! Two externals are not quite pure: the `Ui.*` widget constructors push into
//! the prelude's `UI_HANDLERS` thread-local. The producer drains that after
//! every `ui(model)` evaluation; [`run_project_expects`] does the same at the
//! end, so a project whose expects construct widgets doesn't leak closures.
//!
//! This is the library core behind `functor test`; the CLI command is a thin
//! wrapper that renders [`ExpectRun`] as diagnostics.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use functor_lang::project::ProjectError;
use functor_lang::Code;

use crate::functor_lang_prelude::FunctorHost;

/// One evaluated `expect`, located in the file that wrote it.
#[derive(Debug, Clone)]
pub struct ExpectCase {
    pub file: PathBuf,
    pub line: usize,
    pub col: usize,
    /// The offending source line, carried from the already-in-memory
    /// `SourceFile` so the caller renders a caret without re-reading (and
    /// without risking a *different* snapshot than the one evaluated).
    pub source_line: Option<String>,
    /// `None` when the expect held; otherwise the error at it, saying why (a
    /// rendered comparison, or a located runtime error).
    pub failure: Option<ProjectError>,
    /// The run-time error that stopped it, where it happened: often in a
    /// function it calls, such as a broken contract's clause.
    pub cause: Option<ProjectError>,
    /// The final failing view, preceded by any numeric sweep.
    pub frames: Vec<crate::Frame>,
    /// Worst completed property body in evaluator steps.
    pub max_case_steps: Option<u64>,
}

/// Every expect in the project, in source order.
#[derive(Debug, Clone)]
pub struct ExpectRun {
    pub cases: Vec<ExpectCase>,
}

impl ExpectRun {
    pub fn total(&self) -> usize {
        self.cases.len()
    }

    pub fn failed(&self) -> usize {
        self.cases.iter().filter(|c| c.failure.is_some()).count()
    }

    pub fn passed(&self) -> usize {
        self.total() - self.failed()
    }
}

/// Load `entry` as a project (the entry plus every sibling `.fun`, plus the
/// engine's bundled modules and `.funi` interfaces — exactly what `build` and
/// the producers load) and evaluate its `expect` tests under the engine host.
/// An `Err` means none ran: the project wouldn't load, or its top-level defs
/// failed.
///
/// Callers that already hold a loaded (and typechecked) project should use
/// [`run_expects_in`] instead — loading twice would let an edit land between
/// the check and the run, so the bytes evaluated would not be the bytes
/// verified.
pub fn run_project_expects(entry: &Path) -> Result<ExpectRun, ProjectError> {
    let project = functor_lang::project::load_with_bundled_modules(
        entry,
        &HashMap::new(),
        &functor_prelude::bundled_modules(),
    )?;
    run_expects_in(&project)
}

/// Evaluate an ALREADY-LOADED project's `expect` tests under the engine host.
///
/// Like `functor-lang test`, this does NOT typecheck: `check` is the static
/// gate, and callers that want it (the `functor test` command does) run it on
/// this same project first. A non-bool expect therefore reports as its own
/// failure here.
///
/// Expects from the engine's own bundled modules are EXCLUDED: they are not
/// the user's tests, and their `<builtin>/…` paths are not files anyone can
/// open. (`build`'s module count filters the same marker.)
pub fn run_expects_in(project: &functor_lang::project::Project) -> Result<ExpectRun, ProjectError> {
    run_with_media(project, false)
}

/// Collect media in the same evaluation that produces the diagnostics.
pub fn run_with_media(project: &functor_lang::project::Project, media: bool) -> Result<ExpectRun, ProjectError> {
    let reports = if media {
        functor_lang::eval::run_expects_with_sweeps(&project.module, &mut FunctorHost, |value| {
            use crate::functor_lang_prelude::{frame_value, FunctorLangScene};
            frame_value(value).is_some() || matches!(value, functor_lang::Value::HostData(data)
                if data.as_any().is::<FunctorLangScene>())
        })
    } else {
        functor_lang::run_expects(&project.module, &mut FunctorHost)
            .map(|reports| reports.into_iter().map(|r| (r, Vec::new())).collect())
    }.map_err(|failure| {
        let error = failure.error;
        project.sources.error(Code::RunError, error.span, error.message)
    });
    // The `Ui.*` constructors register handlers in a thread-local the producer
    // drains per frame; nothing consumes them here, so drop whatever the
    // expects accumulated (also on the error path — the def load runs first).
    let _ = crate::functor_lang_prelude::take_ui_handlers();
    let reports = reports?;

    let cases = reports
        .iter()
        .filter(|(report, _)| {
            !project
                .sources
                .resolve(report.span.start)
                .0
                .path
                .starts_with("<builtin>")
        })
        .map(|(report, views)| {
            let (file, line, col) = project.sources.resolve(report.span.start);
            let failure = match &report.outcome {
                functor_lang::ExpectOutcome::Pass => None,
                functor_lang::ExpectOutcome::Fail(Some(cmp)) => Some((
                    Code::ExpectFailed,
                    format!(
                        "expect failed: left {} right — left: {}, right: {}",
                        cmp.op, cmp.lhs, cmp.rhs
                    ),
                )),
                functor_lang::ExpectOutcome::Fail(None) => Some((
                    Code::ExpectFailed,
                    "expect failed: expected true, got false".to_string(),
                )),
                // The error's own span can be inside a callee (a different
                // file), so carry its location in the text — the case stays
                // reported at the `expect` the developer wrote.
                functor_lang::ExpectOutcome::Error(error) => Some((
                    Code::ExpectError,
                    format!(
                        "expect errored: {}",
                        project.sources.render(error.span.start, &error.message)
                    ),
                )),
            };
            // A red `forall` names the inputs that broke it.
            let failure = match (failure, &report.counterexample) {
                (Some((code, failure)), Some(case)) => {
                    Some((code, format!("{failure}\n  counterexample: {case}")))
                }
                (failure, _) => failure,
            };
            let failure =
                failure.map(|(code, message)| project.sources.error(code, report.span, message));
            let cause = match &report.outcome {
                functor_lang::ExpectOutcome::Error(error) => {
                    Some(project.sources.error(Code::RunError, error.span, error.message.clone()))
                }
                _ => None,
            };
            ExpectCase {
                file: file.path.clone(),
                line,
                col,
                source_line: nth_line(&file.src, line),
                failure,
                cause,
                frames: view_frames(views),
                max_case_steps: report.max_case_steps,
            }
        })
        .collect();

    Ok(ExpectRun { cases })
}

// A passing sample can omit geometry. Never substitute it for the failure.
fn view_frames(views: &[functor_lang::Value]) -> Vec<crate::Frame> {
    let Some((last, samples)) = views.split_last() else { return Vec::new() };
    let Some(failure) = view_frame(last) else { return Vec::new() };
    let mut frames: Vec<_> = samples.iter().filter_map(view_frame).collect();
    frames.push(failure);
    frames
}

// A frame supplies its own camera. Bare scenes use a fixed oblique view
// so moving geometry stays in the same coordinates throughout a sweep.
fn view_frame(value: &functor_lang::Value) -> Option<crate::Frame> {
    use crate::functor_lang_prelude::{frame_value, FunctorLangScene};
    if let Some(frame) = frame_value(value) {
        return Some(frame.clone());
    }
    let functor_lang::Value::HostData(data) = value else { return None };
    let scene = data.as_any().downcast_ref::<FunctorLangScene>()?;
    let camera = crate::Camera::look_at(
        [5.0, 4.0, -8.0], [0.0; 3], [0.0, 1.0, 0.0], crate::math::Angle::from_degrees(45.0),
    );
    Some(crate::Frame::new(camera, scene.0.clone()))
}

/// The 1-based `line`th line of `src`, for the diagnostic caret.
fn nth_line(src: &str, line: usize) -> Option<String> {
    src.lines().nth(line.checked_sub(1)?).map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Write a throwaway project directory and return its entry path.
    fn project(name: &str, files: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        for (file, src) in files {
            std::fs::write(dir.path().join(file), src).expect("write");
        }
        let entry = dir.path().join(name);
        (dir, entry)
    }

    #[test]
    fn only_failed_views_produce_frames_and_only_on_request() {
        let (_dir, entry) = project("game.fun", &[("game.fun", r#"
let camera = Camera3D.lookAt(Vec3.make(1.0, 2.0, -3.0), Vec3.make(0.0, 0.0, 0.0))
expect forall (n in [0.0, 1.0]) => let shown = Debug.view(Scene.cube()) in n == 0.0
expect let shown = Debug.view(Scene.cube()) in true
expect let shown = Debug.view(Frame.create(camera, Scene.sphere())) in false
expect false
expect forall (n in [0.0, 1.0, 2.0]) =>
  if n == 1.0 then Debug.view(true) else let shown = Debug.view(Scene.cube()) in n < 2.0
expect forall (n in [0.0, 1.0]) =>
  if n == 1.0 then Debug.view(false) else let shown = Debug.view(Scene.cube()) in true
"#)]);
        let loaded = functor_lang::project::load_with_bundled_modules(
            &entry, &HashMap::new(), &functor_prelude::bundled_modules(),
        ).unwrap();
        let plain = run_expects_in(&loaded).unwrap();
        assert!(plain.cases.iter().all(|case| case.frames.is_empty()));
        let run = run_with_media(&loaded, true).unwrap();
        assert_eq!(run.failed(), 5);
        assert_eq!(run.cases.iter().map(|case| case.frames.len()).collect::<Vec<_>>(), [2, 0, 1, 0, 2, 0]);
        assert_eq!(run.cases[2].frames[0].camera.eye, [1.0, 2.0, -3.0]);
    }

    /// The whole point. `NoHost` cannot evaluate `Color.rgb`, and it is a
    /// TOP-LEVEL def, so under `functor-lang test` the def load aborts before
    /// any expect runs — the exact error the platformer jam entry hit
    /// (`game.fun: unknown external `Color.rgb``) that forced it to copy its
    /// pure modules to a scratch directory.
    #[test]
    fn expects_run_under_the_engine_prelude_which_nohost_cannot_load() {
        let (_dir, entry) = project(
            "game.fun",
            &[(
                "game.fun",
                r#"let sky = Color.rgb(0.1, 0.2, 0.3)
let ground = Scene.lit(sky, Scene.plane())

let double = (n) => n * 2.0

expect double(2.0) == 4.0
expect List.length([Scene.cube(), Scene.sphere()]) == 2
"#,
            )],
        );
        let run = run_project_expects(&entry).expect("project runs");
        assert_eq!(run.total(), 2);
        assert_eq!(run.failed(), 0, "{:?}", run.cases);
    }

    #[test]
    fn a_failing_expect_is_reported_with_its_location_and_does_not_stop_the_rest() {
        let (_dir, entry) = project(
            "game.fun",
            &[(
                "game.fun",
                "let double = (n) => n * 2.0\nexpect double(2.0) == 5.0\nexpect double(3.0) == 6.0\n",
            )],
        );
        let run = run_project_expects(&entry).expect("project runs");
        assert_eq!(run.total(), 2);
        assert_eq!(run.failed(), 1);
        let bad = &run.cases[0];
        assert_eq!(bad.line, 2);
        assert_eq!(bad.file.file_name().unwrap(), "game.fun");
        let failure = bad.failure.as_ref().expect("a failure detail");
        assert_eq!(failure.code, Code::ExpectFailed);
        assert_eq!((failure.end_line, failure.end_col), (2, 26), "the end is exclusive");
        let message = &failure.message;
        assert!(message.contains('4'), "{message}");
        assert!(message.contains('5'), "{message}");
        assert!(run.cases[1].failure.is_none());
    }

    /// Angles and durations report as the literal that builds them, nested in
    /// data and interpolated too; other engine values stay opaque.
    #[test]
    fn a_failed_expect_on_branded_values_shows_what_they_were() {
        let cases = [
            ("90deg == 47deg", "left == right — left: 90deg, right: 47deg"),
            ("22.5deg * 0.5 > 0.1rad * 2.0", "left > right — left: 11.25deg, right: 11.459156deg"),
            ("-(1.5s) == 200ms", "left == right — left: -1.5s, right: 0.2s"),
            ("2min - 30s < 1min", "left < right — left: 90s, right: 60s"),
            ("-(45deg + 45deg) != -90deg", "left != right — left: -90deg, right: -90deg"),
            // What was printed, pasted back, is the same value.
            ("0.2rad != 11.459156deg", "left != right — left: 11.459156deg, right: 11.459156deg"),
            ("Angle.radians(0.01) != 0.01rad", "left != right — left: 0.01rad, right: 0.01rad"),
            ("200ms != 0.2s", "left != right — left: 0.2s, right: 0.2s"),
            ("$\"{90deg} in {200ms}\" == \"\"", "left == right — left: \"90deg in 0.2s\", right: \"\""),
            (
                "$\"{ [{ yaw: 90deg, at: Vec3.make(1.0, 2.0, 3.0) }] }\" == \"\"",
                "left == right — left: \"[{ yaw: 90deg, at: <Vec3> }]\", right: \"\"",
            ),
        ];
        let src: String = cases.iter().map(|(expr, _)| format!("expect {expr}\n")).collect();
        let (_dir, entry) = project("game.fun", &[("game.fun", &src)]);
        let run = run_project_expects(&entry).expect("project runs");
        assert_eq!(run.total(), cases.len());
        for (case, (expr, shown)) in run.cases.iter().zip(cases) {
            let failure = case.failure.as_ref().map_or("passed", |failure| &failure.message);
            assert_eq!(failure, format!("expect failed: {shown}"), "{expr}");
        }
    }

    #[test]
    fn a_sibling_module_contributes_its_expects() {
        let (_dir, entry) = project(
            "game.fun",
            &[
                ("game.fun", "let sky = Color.rgb(0.1, 0.2, 0.3)\n"),
                (
                    "helpers.fun",
                    "let inc = (n) => n + 1.0\nexpect inc(1.0) == 2.0\n",
                ),
            ],
        );
        let run = run_project_expects(&entry).expect("project runs");
        assert_eq!(run.total(), 1);
        assert_eq!(run.cases[0].file.file_name().unwrap(), "helpers.fun");
        assert_eq!(run.failed(), 0);
    }

    #[test]
    fn a_project_that_will_not_load_is_one_positioned_error() {
        let (_dir, entry) = project("game.fun", &[("game.fun", "let broken = (\n")]);
        let err = run_project_expects(&entry).expect_err("a load error");
        assert_eq!(err.path.file_name().unwrap(), "game.fun");
        assert!(!err.message.is_empty());
    }

    /// Unit-suffix literals under the ENGINE prelude: the built-in suffixes
    /// evaluate to real branded values, and a project's own unit builds
    /// exactly what the handwritten constructor call does.
    #[test]
    fn unit_suffix_literals_evaluate_under_the_engine_prelude() {
        let (_dir, entry) = project(
            "game.fun",
            &[(
                "game.fun",
                r#"type Px = | Px(value: float)

unit px = Px

expect List.length([90deg, 1.5rad]) == 2
expect List.length([0.5s, 500ms, 250us, 2min, 1hr]) == 5
expect 16px == Px(16.0)
expect -2.5px == Px(-2.5)
expect List.length([Scene.cube() |> Scene.rotateY(90deg)]) == 1
"#,
            )],
        );
        let run = run_project_expects(&entry).expect("project runs");
        assert_eq!(run.total(), 5);
        assert_eq!(run.failed(), 0, "{:?}", run.cases);
    }

    #[test]
    fn a_project_with_no_expects_runs_clean() {
        let (_dir, entry) = project("game.fun", &[("game.fun", "let x = 1.0\n")]);
        let run = run_project_expects(&entry).expect("project runs");
        assert_eq!(run.total(), 0);
        assert_eq!(run.failed(), 0);
    }
}
