//! A visitor in a running game (`POST /visitor`): the agent's character, Lop,
//! standing on a spot the user pointed at, and a Stilt beside it per subagent. A
//! shell steps and draws it over the finished 3D picture ([`crate::render_over`]),
//! so the game's model, replay, picks and captures never have it.
//!
//! It is Functor Lang itself (`visitor.fun`), run on a thread of its own:
//! loading it, or a slow step, never holds the game up.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};

use functor_lang::{Session, Value};

use crate::debug_protocol::{VisitorCommand, VisitorMood};
use crate::functor_lang_prelude::{frame_value, solid::vec3_value, FunctorHost};
use crate::{Camera, Frame};

/// The lines of a diff it shows, and how much of each.
const LINES: usize = 64;
const LINE: usize = 22;
/// How many helpers it has places for.
const HELPERS: usize = 3;

/// How much of the view's height it takes, seen from where it was called.
const SHARE: f32 = 0.17;

/// Where it stands and how it feels; `size` is its height in world units.
#[derive(Clone, Debug, PartialEq)]
struct Spot {
    at: [f32; 3],
    up: [f32; 3],
    size: f32,
    mood: VisitorMood,
    /// What it is changing: lines that start with `+` or `-`.
    diff: std::sync::Arc<[String]>,
    /// Its helpers' moods.
    helpers: Vec<VisitorMood>,
}

/// One step: where to, seen from where, after how long.
struct Ask {
    spot: Option<Spot>,
    /// The camera's place, or without perspective (`flat`) the way back to it.
    eye: [f32; 3],
    /// The screen's right.
    right: [f32; 3],
    flat: bool,
    dt: f32,
}

/// The visitor of one session. It costs nothing until the first `stand`.
#[derive(Default)]
pub struct Visitor {
    spot: Option<Spot>,
    /// Its thread: asks go in, the frame to draw comes out (`None`: it is away).
    thread: Option<(Sender<Ask>, Receiver<Option<Frame>>)>,
    asked: bool,
    /// Told to stand somewhere since the last ask.
    fresh: bool,
    /// Time passed since the last ask.
    since: f32,
    frame: Option<Frame>,
}

impl Visitor {
    /// Does as told, for a view from `camera`.
    pub fn command(&mut self, command: VisitorCommand, camera: &Camera) -> Result<(), String> {
        self.spot = match command {
            VisitorCommand::Stand { position, normal, mood, diff, mut helpers } => {
                helpers.truncate(HELPERS);
                // A new mood, or a camera that moved, neither turns nor resizes it.
                let same = self.spot.as_ref().filter(|spot| spot.at == position);
                let up = normal.or(same.map(|spot| spot.up)).unwrap_or([0.0, 1.0, 0.0]);
                let length = up.iter().map(|v| v * v).sum::<f32>().sqrt();
                if !position.iter().all(|v| v.is_finite()) || !(length.is_finite() && length > 1e-6) {
                    return Err("position and normal must be finite, and normal not zero".to_string());
                }
                let size = match same {
                    Some(spot) => spot.size,
                    None => size(camera, position).ok_or("position is too far from the camera")?,
                };
                Some(Spot { at: position, up: up.map(|v| v / length), size, mood, diff: lines(&diff), helpers })
            }
            VisitorCommand::Leave => None,
        };
        self.fresh = self.spot.is_some();
        if self.fresh && self.thread.is_none() {
            self.thread = Some(start());
        }
        Ok(())
    }

    /// Whether it is there, coming or going: it moves though the game is paused.
    pub fn is_here(&self) -> bool {
        // An ask still out may bring it back after a `leave`.
        self.thread.is_some() && (self.spot.is_some() || self.frame.is_some() || self.asked)
    }

    /// Its latest frame, `dt` real seconds after the last call; the next is
    /// asked for meanwhile.
    pub fn frame(&mut self, camera: &Camera, dt: f32) -> Option<&Frame> {
        self.since += dt;
        let (ask, answers) = self.thread.as_ref()?;
        match answers.try_recv() {
            Ok(frame) => {
                self.asked = false;
                self.frame = frame;
            }
            Err(TryRecvError::Empty) => {}
            // It failed, and said so; a `stand` it never saw starts another, once.
            Err(TryRecvError::Disconnected) => {
                let spot = self.spot.take().filter(|_| self.fresh);
                let thread = spot.is_some().then(start);
                *self = Self { spot, thread, ..Self::default() };
                return None;
            }
        }
        let Some(view) = camera.world_basis() else {
            return self.frame.as_ref();
        };
        if !self.asked && (self.spot.is_some() || self.frame.is_some()) {
            // Not all at once after a wait.
            let dt = std::mem::take(&mut self.since).min(0.1);
            let flat = camera.ortho_half_height.is_some();
            let eye = if flat { (-view.forward).into() } else { camera.eye };
            // A failed send shows as `Disconnected` above.
            let sent = ask.send(Ask { spot: self.spot.clone(), eye, right: view.right.into(), flat, dt });
            self.asked = true;
            self.fresh &= sent.is_err();
        }
        self.frame.as_ref()
    }
}

/// The changed lines of a unified diff, without their indentation.
fn lines(diff: &str) -> std::sync::Arc<[String]> {
    let mut rest = diff.lines();
    // A file's header is `---`, `+++`, then a hunk; else `--- x` is a removed `-- x`.
    let without_headers = std::iter::from_fn(|| loop {
        let line = rest.next()?;
        let mut ahead = rest.clone();
        if !(line.starts_with("--- ")
            && ahead.next().is_some_and(|l| l.starts_with("+++ "))
            && ahead.next().is_some_and(|l| l.starts_with("@@")))
        {
            return Some(line);
        }
        rest.next();
    });
    without_headers
        .filter_map(|l| {
            let mark = l.chars().next().filter(|c| matches!(c, '+' | '-'))?;
            let text = l[1..].trim();
            let shown = text.chars().map(|c| if c.is_control() { ' ' } else { c });
            (!text.is_empty()).then(|| format!("{mark} ").chars().chain(shown).take(LINE).collect())
        })
        .take(LINES)
        .collect()
}

/// The height that fills [`SHARE`] of `camera`'s view at `position`; `None`
/// where that is beyond what a scene can hold.
fn size(camera: &Camera, position: [f32; 3]) -> Option<f32> {
    let away: f64 = (0..3).map(|i| (position[i] as f64 - camera.eye[i] as f64).powi(2)).sum();
    let away = away.sqrt() as f32;
    let half = camera.ortho_half_height.unwrap_or_else(|| away * (camera.fov_radians / 2.0).tan());
    // False for a NaN too.
    (away < 1e6 && half > 0.0 && half < 1e6).then(|| (half * 2.0 * SHARE).max(1e-3))
}

fn start() -> (Sender<Ask>, Receiver<Option<Frame>>) {
    let (ask, asks) = channel::<Ask>();
    let (answer, answers) = channel();
    let run = move || -> Result<(), String> {
        let session = load()?;
        let mut model = session.global("init").ok_or("no init")?;
        while let Ok(ask) = asks.recv() {
            let (next, frame) = step(&session, model, &ask).map_err(|e| e.message)?;
            model = next;
            if answer.send(frame).is_err() {
                break;
            }
        }
        Ok(())
    };
    let spawned = std::thread::Builder::new().name("visitor".into()).spawn(move || {
        if let Err(error) = run() {
            eprintln!("[visitor] {error}");
        }
    });
    if let Err(error) = spawned {
        eprintln!("[visitor] {error}");
    }
    (ask, answers)
}

/// The characters' code: how they visit, Stilt, and Lop and its neon, which the site shows too.
fn project() -> Result<functor_lang::project::Project, String> {
    let sources = [
        ("visitor.fun", include_str!("visitor.fun")),
        ("lop.fun", include_str!("../../../../examples/neon-run/lop.fun")),
        ("stilt.fun", include_str!("stilt.fun")),
        ("curtain.fun", include_str!("curtain.fun")),
        ("neon.fun", include_str!("../../../../examples/neon-run/neon.fun")),
    ]
    .map(|(path, source)| (PathBuf::from(path), source.to_string()));
    functor_lang::project::load_sources_with_bundled_modules(
        sources.to_vec(),
        &functor_prelude::bundled_modules(),
    )
    .map_err(|e| e.render())
}

fn load() -> Result<Session, String> {
    let project = project()?;
    Session::load(&project.module, &mut FunctorHost).map_err(|failure| failure.error.message)
}

/// `model` after `ask`, and what to draw of it.
fn step(
    session: &Session,
    model: Value,
    ask: &Ask,
) -> Result<(Value, Option<Frame>), functor_lang::RunError> {
    let host = &mut FunctorHost;
    let number = |v: f32| Value::Number(v as f64);
    let vec3 = |v: [f32; 3]| vec3_value(v.map(f64::from));
    let to = match &ask.spot {
        Some(spot) => {
            let mood = |mood: &VisitorMood| Value::Variant {
                ctor: format!("Neon.{mood:?}").into(),
                args: Default::default(),
            };
            let helpers = Value::List(spot.helpers.iter().map(mood).collect::<Vec<_>>().into());
            let diff = Value::List(spot.diff.iter().map(|l| Value::String(l.as_str().into())).collect::<Vec<_>>().into());
            session.call("to_", vec![vec3(spot.at), vec3(spot.up), number(spot.size), mood(&spot.mood), diff, helpers], host)?
        }
        None => session.global("leave").expect("visitor.fun has `leave`"),
    };
    let model = session.call("step", vec![model, to, number(ask.dt)], host)?;
    if matches!(session.call("away", vec![model.clone()], host)?, Value::Bool(true)) {
        return Ok((model, None));
    }
    let frame = session.call("draw", vec![model.clone(), vec3(ask.eye), vec3(ask.right), Value::Bool(ask.flat)], host)?;
    Ok((model, frame_value(&frame).cloned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Angle;

    fn camera(eye: [f32; 3]) -> Camera {
        Camera::look_at(eye, [0.0, 0.0, 10.0], [0.0, 1.0, 0.0], Angle::from_degrees(90.0))
    }

    fn stand(position: [f32; 3], normal: Option<[f32; 3]>, mood: VisitorMood) -> VisitorCommand {
        VisitorCommand::Stand { position, normal, mood, diff: "+let a = 1".into(), helpers: Vec::new() }
    }

    #[test]
    fn its_code_checks_and_its_expects_pass() {
        let project = project().unwrap();
        assert_eq!(project.check().len(), 0);
        let run = crate::functor_lang_test::run_expects_in(&project).unwrap();
        assert!(run.cases.iter().all(|c| c.failure.is_none()), "{:?}", run.cases);
    }

    #[test]
    fn it_comes_and_leaves() {
        let camera = camera([0.0; 3]);
        let mut visitor = Visitor::default();
        assert!(visitor.frame(&camera, 0.1).is_none() && !visitor.is_here());
        let until = |visitor: &mut Visitor, there: bool| {
            // Long: a debug build on a busy machine takes a minute to load it.
            let started = std::time::Instant::now();
            while visitor.frame(&camera, 0.1).is_some() != there {
                assert!(started.elapsed().as_secs() < 300, "there: {there}");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        visitor.command(stand([0.0, 0.0, 10.0], None, VisitorMood::Curious), &camera).unwrap();
        until(&mut visitor, true);
        visitor.command(VisitorCommand::Leave, &camera).unwrap();
        until(&mut visitor, false);
        // Left, not failed: its thread waits for the next `stand`.
        assert!(visitor.thread.is_some() && !visitor.is_here());
    }

    /// Each mood names a `Neon.Mood`, or a step would fail to match it.
    #[test]
    fn it_draws_every_mood_until_it_stands_there() {
        use VisitorMood::*;
        let session = load().unwrap();
        for (mood, flat) in [(Curious, false), (Focused, false), (Focused, true), (Pleased, false), (Waiting, false), (Stuck, false)] {
            let settled = |helpers: &[VisitorMood]| {
                let diff = lines("-let a = 1\n+let a = 2");
                let spot = Some(Spot { at: [0.0; 3], up: [0.0, 1.0, 0.0], size: 1.0, mood, diff, helpers: helpers.to_vec() });
                let mut model = session.global("init").unwrap();
                let mut last = None;
                // 1.4 s to come, as long for its helpers, then a while at it.
                for i in 0..40 {
                    let ask = Ask { spot: spot.clone(), eye: [0.0, 1.0, 5.0], right: [1.0, 0.0, 0.0], flat, dt: 0.1 };
                    let (next, frame) = step(&session, model, &ask).unwrap_or_else(|e| panic!("{mood:?}: {}", e.message));
                    assert!(frame.is_some(), "{mood:?} {i}");
                    (model, last) = (next, frame);
                }
                last
            };
            let other = if mood == Stuck { Curious } else { Stuck };
            assert!(settled(&[mood]) != settled(&[]), "{mood:?}: its helper shows");
            assert!(settled(&[mood, mood]) != settled(&[mood, other]), "{mood:?}: each in its own mood");
        }
    }

    #[test]
    fn it_has_as_many_places_as_it_takes_helpers() {
        let mut visitor = Visitor::default();
        let mut command = stand([0.0, 0.0, 10.0], None, VisitorMood::Curious);
        if let VisitorCommand::Stand { helpers, .. } = &mut command {
            *helpers = vec![VisitorMood::Focused; 1000];
        }
        visitor.command(command, &camera([0.0; 3])).unwrap();
        assert_eq!(visitor.spot.unwrap().helpers.len(), HELPERS);
        let Some(Value::Record(model)) = load().unwrap().global("init") else { panic!() };
        let Some((_, Value::List(places))) = model.iter().find(|(name, _)| name == "helpers") else { panic!() };
        assert_eq!(places.len(), HELPERS);
    }

    #[test]
    fn it_comes_again_after_its_thread_failed() {
        let camera = camera([0.0; 3]);
        let command = || stand([0.0, 0.0, 10.0], None, VisitorMood::Curious);
        let failed = || Some((channel().0, channel().1));
        let mut visitor = Visitor::default();
        visitor.command(command(), &camera).unwrap();
        // It failed on the ask: no use asking again.
        (visitor.thread, visitor.asked, visitor.fresh) = (failed(), true, false);
        assert!(visitor.frame(&camera, 0.1).is_none() && !visitor.is_here());
        // Told before that showed, and after: a new thread is asked.
        for thread in [failed(), None] {
            (visitor.thread, visitor.asked) = (thread, visitor.thread.is_some());
            visitor.command(command(), &camera).unwrap();
            visitor.frame(&camera, 0.1);
            visitor.frame(&camera, 0.1);
            assert!(visitor.is_here() && visitor.asked && visitor.thread.is_some());
            visitor = Visitor::default();
        }
    }

    #[test]
    fn it_is_as_tall_as_a_share_of_the_view_where_it_was_called() {
        let mut visitor = Visitor::default();
        let mut size = |command, eye| {
            visitor.command(command, &camera(eye)).unwrap();
            visitor.spot.as_ref().unwrap().size
        };
        let spot = [0.0, 0.0, 10.0];
        let first = size(stand(spot, None, VisitorMood::Curious), [0.0; 3]);
        assert!((first - 20.0 * SHARE).abs() < 1e-3);
        // The camera came nearer: a new mood does not shrink it, a new spot does.
        assert_eq!(size(stand(spot, None, VisitorMood::Focused), [0.0, 0.0, 5.0]), first);
        assert!(size(stand([0.0, 0.0, 9.0], None, VisitorMood::Focused), [0.0, 0.0, 5.0]) < first);
    }

    #[test]
    fn a_new_mood_keeps_the_way_its_surface_faces() {
        let mut visitor = Visitor::default();
        let mut up = |normal| {
            visitor.command(stand([0.0, 0.0, 10.0], normal, VisitorMood::Curious), &camera([0.0; 3])).unwrap();
            visitor.spot.as_ref().unwrap().up
        };
        assert_eq!(up(Some([0.0, 0.0, -2.0])), [0.0, 0.0, -1.0]);
        assert_eq!(up(None), [0.0, 0.0, -1.0]);
    }

    #[test]
    fn it_shows_the_changed_lines_of_a_diff_cut_to_fit() {
        let diff = "--- a/game.fun\n+++ b/game.fun\n@@ -1 +1 @@\n let x = 1\n-  let y = 2\n+\tlet speed = 24.0 * boost(level)\n+\n";
        assert_eq!(*lines(diff), ["- let y = 2", "+ let speed = 24.0 * b"]);
        assert_eq!(*lines("--- old note\n+++i"), ["- -- old note", "+ ++i"]);
        assert_eq!(*lines("@@ -1 +1 @@\n--- a\n+++ b\n"), ["- -- a", "+ ++ b"]);
        assert_eq!(lines(&"+a\n".repeat(100)).len(), LINES);
    }

    #[test]
    fn a_spot_without_a_direction_or_a_place_is_refused() {
        let mut visitor = Visitor::default();
        for (position, normal) in [([0.0; 3], [0.0; 3]), ([f32::NAN, 0.0, 0.0], [0.0, 1.0, 0.0]), ([1e20, 0.0, 0.0], [0.0, 1.0, 0.0])] {
            let command = stand(position, Some(normal), VisitorMood::Curious);
            assert!(visitor.command(command, &camera([0.0; 3])).is_err());
        }
        let command = stand([0.0; 3], None, VisitorMood::Curious);
        assert!(visitor.command(command, &camera([f32::NAN, 0.0, 0.0])).is_err());
        assert!(!visitor.is_here());
    }
}
