//! `POST /profile`: time per `.fun` function over the next frames.
//!
//! The recording lives on the producer's thread. [`start`] arms it, the sim
//! driver counts each frame with [`end_frame`], and the last one answers.

use std::cell::RefCell;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use functor_lang::ir::{ExprKind, Module};
use functor_lang::profile::{CallTime, Callee};
use functor_lang::project::SourceMap;
use serde::{Deserialize, Serialize};

use crate::protocol::GameProducer;

/// The most frames one recording takes (5 s at 120 Hz).
pub const MAX_FRAMES: u32 = 600;
pub const DEFAULT_FRAMES: u32 = 120;

/// `POST /profile`'s body.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ProfileCommand {
    /// How many frames to record, 1 to [`MAX_FRAMES`]; [`DEFAULT_FRAMES`]
    /// when left out.
    #[serde(default = "default_frames")]
    pub frames: u32,
}

fn default_frames() -> u32 {
    DEFAULT_FRAMES
}

impl ProfileCommand {
    pub fn check(self) -> Result<Self, String> {
        match self.frames {
            1..=MAX_FRAMES => Ok(self),
            n => Err(format!("frames is 1 to {MAX_FRAMES}, not {n}")),
        }
    }
}

/// `POST /profile`'s answer. Timing each call adds to `total_us`, so compare
/// functions with each other rather than with `GET /frames`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct FunctionProfile {
    /// Frames recorded; every number below is a mean per frame.
    pub frames: u32,
    /// Every function called, the most `self_us` first.
    pub functions: Vec<FunctionTime>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum FunctionKind {
    /// A top-level function.
    Function,
    /// A lambda; `name` is the definition it is written in.
    Lambda,
    /// `List.map` and the like.
    Builtin,
    /// The engine's: `Scene.cube`.
    Engine,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct FunctionTime {
    pub name: String,
    pub kind: FunctionKind,
    /// Where it is defined, `waves.fun:12`, and the column of a
    /// lambda's body; none for a builtin or the engine's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub at: Option<String>,
    pub calls: f64,
    /// In it, but not in what it called.
    pub self_us: f64,
    /// In it and all it called.
    pub total_us: f64,
}

pub type Respond = Sender<Result<FunctionProfile, String>>;

/// How long the debug server waits for one.
pub const DEADLINE: Duration = Duration::from_secs(25);

struct Recording {
    wanted: u32,
    frames: u32,
    /// Nobody is listening after this.
    until: Instant,
    /// The program it times. Another one moves what the offsets mean, so the
    /// recording starts over.
    program: (u64, u64),
    respond: Respond,
}

thread_local! {
    static RECORDING: RefCell<Option<Recording>> = const { RefCell::new(None) };
}

fn program(game: &dyn GameProducer) -> (u64, u64) {
    (game.scene_timeline_generation(), game.scene_program_revision())
}

/// Record the next `command.frames` frames of `game` and send the answer to
/// `respond`, unless `until` comes first. It replaces a recording still going.
/// One that is late or replaced drops its `respond`.
pub fn start(game: &dyn GameProducer, command: ProfileCommand, until: Instant, respond: Respond) {
    if Instant::now() >= until {
        return;
    }
    RECORDING.set(Some(Recording {
        wanted: command.frames,
        frames: 0,
        until,
        program: program(game),
        respond,
    }));
    functor_lang::profile::start();
}

/// A frame of `game` is done; `paused` if its clock stood still.
pub fn end_frame(game: &dyn GameProducer, paused: bool) {
    let done = RECORDING.with_borrow_mut(|slot| {
        let recording = slot.as_mut()?;
        if Instant::now() >= recording.until {
            *slot = None;
            functor_lang::profile::stop();
            return None;
        }
        if paused {
            return slot.take();
        }
        let now = program(game);
        if recording.program != now {
            (recording.program, recording.frames) = (now, 0);
            functor_lang::profile::start();
            return None;
        }
        recording.frames += 1;
        if recording.frames < recording.wanted { None } else { slot.take() }
    });
    let Some(done) = done else { return };
    let times = functor_lang::profile::stop();
    let _ = done.respond.send(match paused {
        true => Err("the game is paused: resume it to profile".to_string()),
        false => game.function_profile(done.frames, times),
    });
}

/// `times` over `frames` frames, named from the program they ran in.
pub fn report(module: &Module, sources: &SourceMap, frames: u32, times: Vec<CallTime>) -> FunctionProfile {
    let mean_us = |ns: u64| ns as f64 / 1000.0 / frames as f64;
    let mut functions: Vec<FunctionTime> = times
        .into_iter()
        .map(|time| {
            let (name, kind, at) = match time.callee {
                Callee::Builtin(name) => (name.to_string(), FunctionKind::Builtin, None),
                Callee::Host(path) => (path.to_string(), FunctionKind::Engine, None),
                Callee::Function(offset) => {
                    let (name, kind, at) = named(module, offset);
                    let (file, line, column) = sources.resolve(at);
                    // A bundled one keeps its place: `<stdlib>/option.fun`.
                    let path = file.path.to_string_lossy();
                    let file = match file.path.file_name() {
                        Some(name) if !path.starts_with('<') => name.to_string_lossy(),
                        _ => path,
                    };
                    // A line may hold several lambdas.
                    let column = if kind == FunctionKind::Lambda { format!(":{column}") } else { String::new() };
                    (name, kind, Some(format!("{file}:{line}{column}")))
                }
            };
            FunctionTime {
                name,
                kind,
                at,
                calls: time.calls as f64 / frames as f64,
                self_us: mean_us(time.self_ns),
                total_us: mean_us(time.total_ns),
            }
        })
        .collect();
    functions.sort_by(|a, b| b.self_us.total_cmp(&a.self_us).then_with(|| a.name.cmp(&b.name)));
    FunctionProfile { frames, functions }
}

/// The definition whose code the body at `offset` is, whether it is the whole
/// of it or a lambda inside, and where that starts.
fn named(module: &Module, offset: usize) -> (String, FunctionKind, usize) {
    let Some(def) = module.defs.iter().find(|def| (def.value.span.start..def.value.span.end).contains(&offset)) else {
        return ("?".to_string(), FunctionKind::Lambda, offset);
    };
    let whole = matches!(&def.value.kind, ExprKind::Lambda { body, .. } if body.span.start == offset);
    match whole {
        true => (def.name.clone(), FunctionKind::Function, def.span.start),
        false => (def.name.clone(), FunctionKind::Lambda, offset),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functor_lang_game_embedded::{tests::INTERPOLATED, FunctorLangEmbeddedGame, NativePlatform};
    use std::sync::mpsc::{channel, TryRecvError};

    fn later() -> Instant {
        Instant::now() + DEADLINE
    }

    fn files(source: &str) -> Vec<(String, String)> {
        vec![("game.fun".to_string(), source.to_string())]
    }

    fn frame(game: &mut FunctorLangEmbeddedGame, paused: bool) {
        game.render_at(crate::FrameTime { dts: 0.0, tts: 0.0 }, 0.0);
        end_frame(game, paused);
    }

    #[test]
    fn a_recording_is_of_one_program_running() {
        let mut game = FunctorLangEmbeddedGame::create(files(INTERPOLATED), Box::new(NativePlatform)).expect("loads");
        let (tx, rx) = channel();
        start(&game, ProfileCommand { frames: 2 }, later(), tx);
        frame(&mut game, false);
        // Another game starts it over: neither has been reloaded, so only the
        // timeline tells them apart.
        let other = format!("let eye = (x) => x\n{}", INTERPOLATED.replace("Vec3.make(0.0, 0.0, 0.0)", "eye(Vec3.make(0.0, 0.0, 0.0))"));
        game.load_project(&files(&other)).expect("loads");
        frame(&mut game, false);
        frame(&mut game, false);
        assert!(rx.try_recv().is_err(), "one frame of the new game so far");
        frame(&mut game, false);
        let profile = rx.try_recv().expect("its second").unwrap();
        let of = |name: &str| profile.functions.iter().find(|f| f.name == name).unwrap();
        assert_eq!((profile.frames, of("draw").calls, of("eye").calls), (2, 1.0, 1.0));

        // So does an edit.
        let (tx, rx) = channel();
        start(&game, ProfileCommand { frames: 2 }, later(), tx);
        frame(&mut game, false);
        game.reload_project(&files(&other.replace("eye", "gaze"))).expect("loads");
        frame(&mut game, false);
        frame(&mut game, false);
        assert!(rx.try_recv().is_err());
        frame(&mut game, false);
        let profile = rx.try_recv().unwrap().unwrap();
        assert!(profile.functions.iter().any(|f| f.name == "gaze") && !profile.functions.iter().any(|f| f.name == "eye"));

        // A pause ends it, and nothing is timed after.
        let (tx, rx) = channel();
        start(&game, ProfileCommand { frames: 2 }, later(), tx);
        frame(&mut game, false);
        frame(&mut game, true);
        assert!(rx.try_recv().unwrap().unwrap_err().contains("paused"));
        frame(&mut game, false);
        assert!(functor_lang::profile::stop().is_empty());

        // Late, it ends without an answer, or never begins.
        let (tx, rx) = channel();
        start(&game, ProfileCommand { frames: 1 }, later(), tx);
        RECORDING.with_borrow_mut(|r| r.as_mut().unwrap().until = Instant::now());
        frame(&mut game, false);
        assert_eq!(rx.try_recv(), Err(TryRecvError::Disconnected));
        let (tx, rx) = channel();
        start(&game, ProfileCommand { frames: 1 }, Instant::now(), tx);
        assert_eq!(rx.try_recv(), Err(TryRecvError::Disconnected));
        frame(&mut game, false);
        assert!(functor_lang::profile::stop().is_empty());
    }

    #[test]
    fn a_lambda_is_told_from_its_neighbour_and_a_bundled_file_from_a_projects() {
        let twice = "let up = (x) => Option.Some(x) |> Option.map((y) => y) |> Option.map((z) => z)\n";
        let source = format!("{twice}{}", INTERPOLATED.replace("Scene.cube()", "(match up(1.0) with | Option.Some(_) => Scene.cube() | Option.None => Scene.group([]))"));
        let mut game = FunctorLangEmbeddedGame::create(files(&source), Box::new(NativePlatform)).expect("loads");
        let (tx, rx) = channel();
        start(&game, ProfileCommand { frames: 1 }, later(), tx);
        frame(&mut game, false);
        let profile = rx.try_recv().unwrap().unwrap();
        let mut lambdas: Vec<_> = profile.functions.iter().filter(|f| f.kind == FunctionKind::Lambda).map(|f| f.at.clone().unwrap()).collect();
        lambdas.sort();
        let at = |body: &str| format!("game.fun:1:{}", twice.find(body).unwrap() + 1);
        assert_eq!(lambdas, [at("y) |>"), at("z)\n")]);
        let map = profile.functions.iter().find(|f| f.name == "Option.map").unwrap();
        assert!(map.at.as_ref().unwrap().starts_with("<stdlib>/"), "{map:?}");
    }
}
