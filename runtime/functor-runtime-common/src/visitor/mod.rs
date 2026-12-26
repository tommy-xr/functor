//! A visitor in a running game (`POST /visitor`): the agent's character, Lop,
//! standing on a spot the user pointed at. A shell steps and draws it over the
//! finished 3D picture ([`crate::render_over`]), so the game's model, replay,
//! picks and captures never have it.
//!
//! It is Functor Lang itself (`visitor.fun`), run on a thread of its own:
//! loading it, or a slow step, never holds the game up.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};

use functor_lang::{Session, Value};

use crate::debug_protocol::{VisitorCommand, VisitorMood};
use crate::functor_lang_prelude::{frame_value, FunctorHost};
use crate::{Camera, Frame};

/// The lines of a diff it shows, and how much of each.
const LINES: usize = 64;
const LINE: usize = 22;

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
}

/// One step: where to, seen from where, after how long.
struct Ask {
    spot: Option<Spot>,
    eye: [f32; 3],
    dt: f32,
}

/// The visitor of one session. It costs nothing until the first `stand`.
#[derive(Default)]
pub struct Visitor {
    spot: Option<Spot>,
    /// Its thread: asks go in, the frame to draw comes out (`None`: it is away).
    thread: Option<(Sender<Ask>, Receiver<Option<Frame>>)>,
    asked: bool,
    /// Time passed since the last ask.
    since: f32,
    frame: Option<Frame>,
}

impl Visitor {
    /// Does as told, for a view from `camera`.
    pub fn command(&mut self, command: VisitorCommand, camera: &Camera) -> Result<(), String> {
        self.spot = match command {
            VisitorCommand::Stand { position, normal, mood, diff } => {
                let up = normal.unwrap_or([0.0, 1.0, 0.0]);
                let length = up.iter().map(|v| v * v).sum::<f32>().sqrt();
                if !position.iter().all(|v| v.is_finite()) || !(length.is_finite() && length > 1e-6) {
                    return Err("position and normal must be finite, and normal not zero".to_string());
                }
                // A new mood, or a camera that moved, does not resize it.
                let size = match &self.spot {
                    Some(spot) if spot.at == position => spot.size,
                    _ => size(camera, position),
                };
                Some(Spot { at: position, up: up.map(|v| v / length), size, mood, diff: lines(&diff) })
            }
            VisitorCommand::Leave => None,
        };
        if self.spot.is_some() && self.thread.is_none() {
            self.thread = Some(start());
        }
        Ok(())
    }

    /// Whether it is there, coming or going: it moves though the game is paused.
    pub fn is_here(&self) -> bool {
        self.thread.is_some() && (self.spot.is_some() || self.frame.is_some())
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
            // It failed, and said so.
            Err(TryRecvError::Disconnected) => {
                self.thread = None;
                self.frame = None;
                self.spot = None;
                return None;
            }
        }
        if !self.asked && (self.spot.is_some() || self.frame.is_some()) {
            // Not all at once after a wait.
            let dt = std::mem::take(&mut self.since).min(0.1);
            self.asked = ask.send(Ask { spot: self.spot.clone(), eye: camera.eye, dt }).is_ok();
        }
        self.frame.as_ref()
    }
}

/// The changed lines of a unified diff, without their indentation.
fn lines(diff: &str) -> std::sync::Arc<[String]> {
    diff.lines()
        .filter(|l| !l.starts_with("+++") && !l.starts_with("---"))
        .filter_map(|l| {
            let mark = l.chars().next().filter(|c| matches!(c, '+' | '-'))?;
            let text = l[1..].trim();
            let shown = text.chars().map(|c| if c.is_control() { ' ' } else { c });
            (!text.is_empty()).then(|| format!("{mark} ").chars().chain(shown).take(LINE).collect())
        })
        .take(LINES)
        .collect()
}

/// The height that fills [`SHARE`] of `camera`'s view at `position`.
fn size(camera: &Camera, position: [f32; 3]) -> f32 {
    let half = camera.ortho_half_height.unwrap_or_else(|| {
        let away: f32 = (0..3).map(|i| (position[i] - camera.eye[i]).powi(2)).sum();
        away.sqrt() * (camera.fov_radians / 2.0).tan()
    });
    (half * 2.0 * SHARE).max(1e-3)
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

/// The character's code: Lop, how it visits, and the examples' own neon.
fn project() -> Result<functor_lang::project::Project, String> {
    let sources = [
        ("visitor.fun", include_str!("visitor.fun")),
        ("lop.fun", include_str!("lop.fun")),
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
    let vec3 = |v: [f32; 3]| session.call("vec", v.map(number).to_vec(), &mut FunctorHost);
    let to = match &ask.spot {
        Some(spot) => {
            let mood = Value::Variant {
                ctor: format!("Neon.{:?}", spot.mood).into(),
                args: Default::default(),
            };
            let diff = Value::List(spot.diff.iter().map(|l| Value::String(l.as_str().into())).collect::<Vec<_>>().into());
            session.call("to_", vec![vec3(spot.at)?, vec3(spot.up)?, number(spot.size), mood, diff], host)?
        }
        None => session.global("leave").expect("visitor.fun has `leave`"),
    };
    let eye = vec3(ask.eye)?;
    let model = session.call("step", vec![model, to, number(ask.dt)], host)?;
    if matches!(session.call("away", vec![model.clone()], host)?, Value::Bool(true)) {
        return Ok((model, None));
    }
    let frame = session.call("draw", vec![model.clone(), eye], host)?;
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
        VisitorCommand::Stand { position, normal, mood, diff: "+let a = 1".into() }
    }

    #[test]
    fn its_code_checks_and_its_expects_pass() {
        let project = project().unwrap();
        assert_eq!(project.check().len(), 0);
        let run = crate::functor_lang_test::run_expects_in(&project).unwrap();
        assert!(run.cases.iter().all(|c| c.failure.is_none()), "{:?}", run.cases);
    }

    /// Also: each mood names a `Neon.Mood`, or `parts` would fail to match it.
    #[test]
    fn it_comes_moves_and_leaves() {
        use VisitorMood::*;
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
        for (i, mood) in [Curious, Focused, Pleased, Waiting, Stuck].into_iter().enumerate() {
            visitor.command(stand([i as f32, 0.0, 10.0], None, mood), &camera).unwrap();
            until(&mut visitor, true);
            // A step in each mood is answered too.
            for _ in 0..2 {
                visitor.asked = true;
                let answer = {
                    let (ask, answers) = visitor.thread.as_ref().unwrap();
                    while answers.try_recv().is_ok() {}
                    ask.send(Ask { spot: visitor.spot.clone(), eye: [0.0; 3], dt: 0.1 }).unwrap();
                    answers.recv().unwrap()
                };
                assert!(answer.is_some(), "{mood:?}");
                visitor.asked = false;
            }
        }
        visitor.command(VisitorCommand::Leave, &camera).unwrap();
        until(&mut visitor, false);
        assert!(!visitor.is_here());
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
    fn it_shows_the_changed_lines_of_a_diff_cut_to_fit() {
        let diff = "--- a/game.fun\n+++ b/game.fun\n@@ -1 +1 @@\n let x = 1\n-  let y = 2\n+\tlet speed = 24.0 * boost(level)\n+\n";
        assert_eq!(*lines(diff), ["- let y = 2", "+ let speed = 24.0 * b"]);
        assert_eq!(lines(&"+a\n".repeat(100)).len(), LINES);
    }

    #[test]
    fn a_spot_without_a_direction_or_a_place_is_refused() {
        let mut visitor = Visitor::default();
        for (position, normal) in [([0.0; 3], [0.0; 3]), ([f32::NAN, 0.0, 0.0], [0.0, 1.0, 0.0])] {
            let command = stand(position, Some(normal), VisitorMood::Curious);
            assert!(visitor.command(command, &camera([0.0; 3])).is_err());
        }
        assert!(!visitor.is_here());
    }
}
