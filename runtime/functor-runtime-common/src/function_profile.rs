//! `POST /profile`: time per `.fun` function over the next frames.
//!
//! The recording lives on the producer's thread. [`start`] arms it, the sim
//! driver counts each frame with [`end_frame`], and the last one answers.

use std::cell::RefCell;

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

/// `POST /profile`'s answer. Timing each call adds to it, so compare functions
/// with each other rather than with `GET /frames`.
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
    /// Where it is defined, `waves.fun:12`; none for a builtin or the engine's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub at: Option<String>,
    pub calls: f64,
    /// In it, but not in what it called.
    pub self_us: f64,
    /// In it and all it called.
    pub total_us: f64,
}

type Respond = Box<dyn FnOnce(Result<FunctionProfile, String>)>;

struct Recording {
    wanted: u32,
    frames: u32,
    /// The program it times. A reload moves what the offsets mean, so it
    /// starts over.
    revision: u64,
    respond: Respond,
}

thread_local! {
    static RECORDING: RefCell<Option<Recording>> = const { RefCell::new(None) };
}

/// Record the next `command.frames` frames of `game` and hand the answer to
/// `respond`. It replaces a recording still going, whose `respond` is dropped.
pub fn start(game: &dyn GameProducer, command: ProfileCommand, respond: Respond) {
    RECORDING.set(Some(Recording {
        wanted: command.frames,
        frames: 0,
        revision: game.scene_program_revision(),
        respond,
    }));
    functor_lang::profile::start();
}

/// A frame of `game` is done.
pub fn end_frame(game: &dyn GameProducer) {
    let done = RECORDING.with_borrow_mut(|slot| {
        let recording = slot.as_mut()?;
        let revision = game.scene_program_revision();
        if recording.revision != revision {
            (recording.revision, recording.frames) = (revision, 0);
            functor_lang::profile::start();
            return None;
        }
        recording.frames += 1;
        if recording.frames < recording.wanted { None } else { slot.take() }
    });
    if let Some(done) = done {
        let times = functor_lang::profile::stop();
        (done.respond)(game.function_profile(done.frames, times));
    }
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
                    let (file, line, _) = sources.resolve(at);
                    let file = match file.path.to_string_lossy() {
                        // `<stdlib>/option.fun`.
                        bundled if bundled.starts_with('<') => bundled.into_owned(),
                        path => path.rsplit(['/', '\\']).next().unwrap_or_default().to_string(),
                    };
                    (name, kind, Some(format!("{file}:{line}")))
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
