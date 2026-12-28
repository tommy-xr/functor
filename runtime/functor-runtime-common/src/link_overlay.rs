//! The headset's link overlay: a head-locked panel the shell draws over any
//! game while the device link pairs, the push-to-talk [`Toast`], and the
//! controller gestures that drive them. Shell-owned: the game sees neither
//! the panel nor the presses.
//!
//! The left menu button (☰) is shared: a press shorter than [`HOLD`] is
//! the game's ([`Gestures::game_view`]), a hold opens the headset panel
//! ([`crate::link_panel`]), a ring filling while held ([`hold_ring`]).
//! With no game running, or the panel open, a short press opens or closes
//! the panel too, so a first pairing needs no hold. While the pairing code
//! shows, A says it matches the desktop's and B cancels. Once paired, hold
//! the right thumbstick click [`TALK_HOLD`] to talk, release to send; B
//! while talking cancels.

use std::time::{Duration, Instant};

use cgmath::Matrix4;
use glow::HasContext;

use crate::color_space::{OutputAlpha, OutputEncodeUniform};
use crate::debug_protocol::{PairingState, PausedBy, VoiceStage, VoiceToast};
use crate::input::{XrControllerSnapshot, XrInputSnapshot};
use crate::overlay_font;
use crate::shader::{Shader, ShaderType};
use crate::shader_program::{ShaderProgram, UniformLocation};
use crate::TrackingPose;

/// How long the menu button is held to open the panel.
pub const HOLD: Duration = Duration::from_millis(500);
/// The ring shows only after this, so a game's short press never flashes it.
const RING_AFTER: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gesture {
    Matches,
    Cancel,
    /// Open or close the panel.
    Panel,
}

/// Turns controller samples into [`Gesture`]s, on press edges, and keeps
/// the menu button from the game until a press proves short.
#[derive(Default)]
pub struct Gestures {
    menu_since: Option<Instant>,
    /// This hold already acted (opened the panel, or began over the pairing
    /// card): its release is nothing.
    menu_spent: bool,
    /// A short press to hand the game on its next step.
    tap: bool,
    /// This press began as the game's (`game` when it went down).
    menu_game: bool,
    a: bool,
    b: bool,
}

impl Gestures {
    /// One sample; `pairing` while the pairing card shows; `game` when a
    /// short press is the game's (one runs and the panel is closed).
    pub fn step(
        &mut self,
        xr: Option<&XrInputSnapshot>,
        pairing: bool,
        game: bool,
        now: Instant,
    ) -> Option<Gesture> {
        // No sample (focus went to the system): a hold in progress is dropped,
        // not read as a release.
        if xr.is_none() {
            self.menu_since = None;
        }
        // A tap not yet handed over is dropped once the game can't take it.
        self.tap &= xr.is_some() && game;
        let (menu, a, b) = xr.map_or((false, false, false), |xr| {
            (
                xr.left.menu_pressed,
                xr.right.primary_pressed,
                xr.right.secondary_pressed,
            )
        });
        let pressed = |was: &mut bool, is: bool| !std::mem::replace(was, is) && is;
        let (a, b) = (pressed(&mut self.a, a), pressed(&mut self.b, b));
        if menu && self.menu_since.is_none() {
            self.menu_since = Some(now);
            self.menu_game = game;
        }
        let held = self
            .menu_since
            .map_or(Duration::ZERO, |since| now.duration_since(since));
        let released = !menu && self.menu_since.take().is_some();
        let spent = match menu {
            true => self.menu_spent,
            false => std::mem::take(&mut self.menu_spent),
        };
        if pairing {
            // A hold that outlasts the card must be released first.
            self.menu_spent |= menu;
            return match (a, b) {
                (_, true) => Some(Gesture::Cancel),
                (true, _) => Some(Gesture::Matches),
                _ => None,
            };
        }
        if menu && !spent && held >= HOLD {
            self.menu_spent = true;
            // The panel opens over the game: an earlier tap is not its.
            self.tap = false;
            return Some(Gesture::Panel);
        }
        // Decided on release: the game never sees the start of a hold.
        if !released || spent {
            return None;
        }
        // Settled when it went down: a press begun over the panel does not
        // become the game's as B closes it, nor a game's toggle the panel.
        if game != self.menu_game {
            return None;
        }
        if game && held < HOLD {
            self.tap = true;
            return None;
        }
        self.tap = false;
        Some(Gesture::Panel)
    }

    /// No samples for a while (the session dozed, tracking was lost): a
    /// hold in progress and a tap not yet handed over are dropped. Spent
    /// holds and A/B stay as they were, so a button still held on return
    /// is not a fresh press.
    pub fn interrupted(&mut self) {
        self.menu_since = None;
        self.tap = false;
    }

    /// How far the menu button's hold is toward [`HOLD`], `0..1`, while
    /// the ring shows.
    pub fn ring(&self, now: Instant) -> Option<f32> {
        let held = now.duration_since(self.menu_since.filter(|_| !self.menu_spent)?);
        let filling = held.checked_sub(RING_AFTER)?;
        Some((filling.as_secs_f32() / (HOLD - RING_AFTER).as_secs_f32()).min(1.0))
    }

    /// What the game sees of the menu button: never a press in progress,
    /// and a short one once released, on a frame that steps. Whether it
    /// handed one over ([`Taps`]).
    pub fn game_view(&mut self, xr: &mut XrInputSnapshot, stepping: bool) -> bool {
        xr.left.menu_pressed = self.tap && stepping;
        self.tap &= !stepping;
        xr.left.menu_pressed
    }
}

/// The short presses a frame's sample handed the game: the sample is cloned
/// into each of the frame's fixed steps, and a tap is one step's.
#[derive(Clone, Copy, Debug, Default)]
pub struct Taps {
    /// [`Gestures::game_view`]'s menu press.
    pub menu: bool,
    /// [`PushToTalk::game_view`]'s thumbstick click.
    pub click: bool,
}

impl Taps {
    /// After a fixed step took `xr`: the rest of the frame's steps see no tap.
    pub fn spend(&mut self, xr: &mut XrInputSnapshot) {
        let taps = std::mem::take(self);
        xr.left.menu_pressed &= !taps.menu;
        xr.right.thumbstick_pressed &= !taps.click;
    }
}

/// ☰ (the Quest's menu button), which the overlay font lacks: drawn as
/// [`MENU_BARS`] where the font would draw its missing-glyph box.
pub const MENU: char = '\u{2630}';
/// ☰'s three bars, `[x, y, w, h]` in em from the pen on the baseline,
/// inside the missing-glyph box's advance.
const MENU_BARS: [[f32; 4]; 3] = [
    [0.05, 0.04, 0.56, 0.1],
    [0.05, 0.31, 0.56, 0.1],
    [0.05, 0.58, 0.56, 0.1],
];

/// Dots around the hold ring, and its radius, in metres.
const RING_DOTS: usize = 24;
const RING_RADIUS: f32 = 0.022;
const RING_DOT: f32 = 0.0045;

/// The hold ring `filled` of the way round (clockwise from the top), with
/// "FUNCTOR" under it, centred on the origin.
pub fn hold_ring(filled: f32) -> Vec<Shape> {
    let lit = (filled * RING_DOTS as f32).round() as usize;
    let mut out: Vec<Shape> = (0..RING_DOTS)
        .map(|i| {
            let angle = i as f32 / RING_DOTS as f32 * std::f32::consts::TAU;
            let (x, y) = (RING_RADIUS * angle.sin(), RING_RADIUS * angle.cos());
            let [r, g, b] = if i < lit { CYAN } else { DIM };
            let alpha = if i < lit { 1.0 } else { 0.5 };
            Shape::Rect {
                rect: [x - RING_DOT / 2.0, y - RING_DOT / 2.0, RING_DOT, RING_DOT],
                color: [r, g, b, alpha],
            }
        })
        .collect();
    let size = overlay_font::SMALL * 0.8;
    out.push(Shape::Text {
        at: [-overlay_font::width("FUNCTOR", size) / 2.0, -RING_RADIUS - RING_DOT],
        size,
        color: WHITE,
        text: "FUNCTOR".to_string(),
        style: None,
    });
    out
}

/// Where the hold ring sits in head space: 0.8 m ahead, at the gaze.
pub fn hold_ring_place() -> Matrix4<f32> {
    Matrix4::from_translation(cgmath::vec3(0.0, 0.0, -0.8))
}

/// The mark's ring and dots, as seen a metre away.
const MARK_RADIUS: f32 = 0.022;
const MARK_DOT: f32 = 0.006;
const MARK_DOTS: usize = 16;

/// The mark on the spot a spoken request is about: a dotted ring and its
/// middle, on dark squares that show over a bright scene.
pub fn aim_mark() -> Vec<Shape> {
    let ring = (0..MARK_DOTS).map(|i| {
        let angle = i as f32 / MARK_DOTS as f32 * std::f32::consts::TAU;
        [MARK_RADIUS * angle.sin(), MARK_RADIUS * angle.cos()]
    });
    let dots: Vec<[f32; 2]> = ring.chain([[0.0, 0.0]]).collect();
    let squares = |size: f32, [r, g, b]: [f32; 3], alpha: f32| {
        dots.iter().map(move |[x, y]| Shape::Rect {
            rect: [x - size / 2.0, y - size / 2.0, size, size],
            color: [r, g, b, alpha],
        })
    };
    squares(MARK_DOT * 1.6, [0.0; 3], 0.6).chain(squares(MARK_DOT, CYAN, 1.0)).collect()
}

/// Where [`aim_mark`] sits in head space to be on world `spot`, for a head
/// that sees as `viewer`: the same size at any distance. `None` behind it.
pub fn aim_place(viewer: &crate::Camera, spot: [f32; 3]) -> Option<Matrix4<f32>> {
    let at = (viewer.view_matrix() * cgmath::Vector3::from(spot).extend(1.0)).truncate();
    let distance = -at.z;
    (distance > 0.05).then(|| Matrix4::from_translation(at) * Matrix4::from_scale(distance))
}

/// What the game samples while the overlay shows: poses, no presses.
pub fn without_presses(xr: &mut XrInputSnapshot) {
    for hand in [&mut xr.left, &mut xr.right] {
        *hand = XrControllerSnapshot {
            active: hand.active,
            grip: hand.grip,
            aim: hand.aim,
            ..XrControllerSnapshot::default()
        };
    }
}

/// How long the right thumbstick click is held before it talks; a shorter
/// click is the game's.
pub const TALK_HOLD: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Talk {
    Start,
    /// Released: send what was said.
    Send,
    Cancel,
}

/// Push-to-talk on the right thumbstick click. While it is held the game
/// does not see the click; a click shorter than [`TALK_HOLD`] reaches it
/// on release. While talking, B cancels and is not the game's either.
#[derive(Default)]
pub struct PushToTalk {
    since: Option<Instant>,
    talking: bool,
    /// Ended while still held (cancelled, or by the shell): wait for release.
    done: bool,
    /// A short click to hand the game.
    tap: bool,
    b: bool,
    /// B cancelled: it is not the game's until released.
    keep_b: bool,
}

impl PushToTalk {
    /// One sample; `armed` while paired. Unarmed, the click is the game's.
    pub fn step(
        &mut self,
        xr: Option<&XrInputSnapshot>,
        armed: bool,
        now: Instant,
    ) -> Option<Talk> {
        let (click, b) = xr.map_or((false, false), |xr| {
            (xr.right.thumbstick_pressed, xr.right.secondary_pressed)
        });
        let pressed_b = !std::mem::replace(&mut self.b, b) && b;
        self.keep_b &= b;
        // Before a release in the same sample: B wins. No sample (focus
        // went to the system) cancels too.
        if self.talking && (pressed_b || xr.is_none()) {
            self.talking = false;
            self.done = click;
            self.keep_b = true;
            if !click {
                self.since = None;
            }
            return Some(Talk::Cancel);
        }
        if !click {
            let held = self.since.take().is_some();
            let done = std::mem::take(&mut self.done);
            if std::mem::take(&mut self.talking) {
                return Some(Talk::Send);
            }
            self.tap |= held && !done;
            return None;
        }
        if !armed && self.since.is_none() {
            return None;
        }
        let since = *self.since.get_or_insert(now);
        if !self.talking && !self.done && now.duration_since(since) >= TALK_HOLD {
            self.talking = true;
            return Some(Talk::Start);
        }
        None
    }

    /// The click is held, or B is still the gesture's: the panel leaves
    /// the right hand alone.
    pub fn busy(&self) -> bool {
        self.since.is_some() || self.talking || self.keep_b
    }

    /// Held to talk, whether or not the shell's utterance started (no
    /// link, the microphone prompt), until released.
    pub fn talking(&self) -> bool {
        self.talking || self.done
    }

    /// The shell ended the utterance itself (its time limit, a lost link):
    /// the button must be released before it talks again.
    pub fn stop(&mut self) {
        self.done |= std::mem::take(&mut self.talking);
    }

    /// What the game sees of the right hand this frame; `stepping` when it
    /// is sampled (a short click is handed over then). Whether it handed
    /// one over ([`Taps`]).
    pub fn game_view(&mut self, xr: &mut XrInputSnapshot, stepping: bool) -> bool {
        if self.since.is_some() {
            xr.right.thumbstick_pressed = false;
        }
        if self.talking || self.keep_b {
            xr.right.secondary_pressed = false;
        }
        let tap = self.tap && stepping;
        if tap {
            self.tap = false;
            xr.right.thumbstick_pressed = true;
        }
        tap
    }
}

/// One line of the panel: text, cell height in metres, authored sRGB color.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub text: String,
    pub size: f32,
    pub color: [f32; 3],
}

pub(crate) const CYAN: [f32; 3] = [65.0 / 255.0, 216.0 / 255.0, 230.0 / 255.0];
pub(crate) const PINK: [f32; 3] = [1.0, 0.36, 0.72];
pub(crate) const WHITE: [f32; 3] = [0.95, 0.95, 0.98];
/// A run that changed nothing: not a failure, not a finish either.
const AMBER: [f32; 3] = [0.949, 0.69, 0.369];
const DIM: [f32; 3] = [0.65, 0.65, 0.75];
const BACKGROUND: [f32; 4] = [0.06, 0.04, 0.12, 0.92];
/// Text sizes for a card a metre away ([`overlay_font`]'s scale): a
/// heading, the rest, and the pairing code.
pub(crate) const HEADING: f32 = overlay_font::TITLE;
pub(crate) const BODY: f32 = overlay_font::BODY;
const CODE: f32 = 0.07;

/// `482913` as `482 913`.
pub fn spaced(code: &str) -> String {
    match code.len() {
        6 if code.is_ascii() => format!("{} {}", &code[..3], &code[3..]),
        _ => code.to_string(),
    }
}

/// The panel's lines for `pairing`.
pub fn lines(pairing: &PairingState) -> Vec<Line> {
    let line = |text: &str, size, color| Line {
        text: text.to_string(),
        size,
        color,
    };
    match pairing {
        PairingState::Searching => vec![
            line("PAIR WITH A DESKTOP", HEADING, CYAN),
            line("Looking for Functor on this network...", BODY, WHITE),
            line("B  Cancel", BODY, DIM),
        ],
        PairingState::Code {
            desktop,
            code,
            confirmed,
        } => vec![
            line(
                &format!("PAIR WITH {}", desktop.to_uppercase()),
                HEADING,
                CYAN,
            ),
            line(&spaced(code), CODE, WHITE),
            if *confirmed {
                line("Now click Allow on the desktop", BODY, WHITE)
            } else {
                line("Does the desktop show this code?", BODY, WHITE)
            },
            if *confirmed {
                line("B  Cancel", BODY, DIM)
            } else {
                line("A  Matches      B  Cancel", BODY, PINK)
            },
        ],
        PairingState::Paired { desktop } => vec![
            line("PAIRED", HEADING, CYAN),
            line(&format!("with {desktop}"), BODY, WHITE),
        ],
        PairingState::Failed { reason } => {
            vec![line("NOT PAIRED", HEADING, PINK), line(reason, BODY, WHITE)]
        }
    }
}

/// Steps on the toast's level meter.
pub const METER: u8 = 12;
/// How long an outcome shows, and the fade after.
const OUTCOME: Duration = Duration::from_secs(4);
/// How long an answer shows: it is read, not glanced at.
const ANSWER: Duration = Duration::from_secs(10);
const FADE: Duration = Duration::from_millis(500);
/// The least time a desktop stage, and the transcript, stay on screen before
/// the next one replaces them: arriving together, each is still seen.
const HOLD_STAGE: Duration = Duration::from_millis(1500);
const HOLD_TRANSCRIPT: Duration = Duration::from_secs(4);
/// A step still going says for how long after this; one that never ends
/// stops showing after `STALE`. Sent and never heard (a desktop without
/// voice) says so after `UNHEARD`.
const STILL: Duration = Duration::from_secs(2);
const STALE: Duration = Duration::from_secs(120);
const UNHEARD: Duration = Duration::from_secs(15);
/// The transcript's measure in metres (about 40 characters), and its most
/// lines.
const WRAP: f32 = 0.5;
const WRAP_LINES: usize = 3;

/// What the desktop said about an utterance, in the order it said it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    Stage(VoiceStage),
    /// The words it heard: shown under the stages that follow.
    Transcript(String),
    /// Nothing in progress: fade.
    Idle,
}

/// The push-to-talk toast: a stage, the words the desktop heard, and a fade
/// once done. The desktop's progress is queued, so each step is seen for a
/// moment however fast the next follows, and one arriving after the toast
/// faded shows it again. Hidden, it holds nothing and costs one check a
/// frame.
#[derive(Default)]
pub struct Toast {
    shown: Option<VoiceToast>,
    /// When it starts fading; `None` stays until changed.
    fade_at: Option<Instant>,
    /// Steps waiting, with when they arrived.
    queue: std::collections::VecDeque<(Progress, Instant)>,
    /// Until when the step on screen holds off the next.
    hold_until: Option<Instant>,
    /// When the step on screen arrived (its "going for" clock).
    since: Option<Instant>,
}

impl Toast {
    /// Shows `stage` now (this headset's own), dropping queued progress.
    pub fn show(&mut self, stage: VoiceStage, now: Instant) {
        self.queue.clear();
        self.hold_until = None;
        self.set(stage, now, now);
    }

    /// The desktop's next step: shown once the one on screen has held.
    pub fn progress(&mut self, step: Progress, now: Instant) {
        self.queue.push_back((step, now));
        self.advance(now);
    }

    /// What the agent is doing (the panel's progress line, D43): shown under
    /// `Working`, dropped at any other stage.
    pub fn doing(&mut self, doing: Option<&str>) {
        if let Some(shown) = &mut self.shown {
            let doing = doing.filter(|_| shown.stage == VoiceStage::Working);
            if shown.doing.as_deref() != doing {
                shown.doing = doing.map(str::to_string);
            }
        }
    }

    /// Shows `stage` from `now`; it arrived at `arrived`.
    fn set(&mut self, stage: VoiceStage, now: Instant, arrived: Instant) {
        self.fade_at = match stage {
            VoiceStage::Listening { .. } => None,
            ref s if in_flight(s) => Some(now + STALE),
            VoiceStage::Answered { .. } | VoiceStage::Switched { .. } => Some(now + ANSWER),
            _ => Some(now + OUTCOME),
        };
        self.since = Some(arrived);
        // A new utterance starts clean.
        let transcript = self
            .shown
            .take()
            .and_then(|t| t.transcript)
            .filter(|_| !matches!(stage, VoiceStage::Listening { .. }));
        self.shown = Some(VoiceToast {
            stage,
            transcript,
            waiting: None,
            doing: None,
        });
    }

    /// Applies queued steps whose turn has come by `now`, each from when
    /// its turn came (not when this is called), so unseen frames add no
    /// delay. (A step that comes and goes while the pairing card or panel
    /// covers the toast is not seen; those show the link's own state.)
    fn advance(&mut self, now: Instant) {
        while let Some(&(_, arrived)) = self.queue.front() {
            let at = self.hold_until.map_or(arrived, |until| until.max(arrived));
            if at > now {
                return;
            }
            let (step, _) = self.queue.pop_front().expect("a front");
            self.hold_until = match step {
                Progress::Stage(stage) => {
                    self.set(stage, at, arrived);
                    Some(at + HOLD_STAGE)
                }
                Progress::Transcript(text) => {
                    if self.shown.is_none() {
                        self.set(VoiceStage::Heard, at, arrived);
                    }
                    if let Some(shown) = &mut self.shown {
                        shown.transcript = Some(text);
                    }
                    Some(at + HOLD_TRANSCRIPT)
                }
                Progress::Idle => {
                    self.hide(at);
                    None
                }
            };
        }
    }

    /// Fades out from `now`.
    fn hide(&mut self, now: Instant) {
        if self.shown.is_some() {
            self.fade_at = Some(self.fade_at.map_or(now, |at| at.min(now)));
        }
    }

    /// What shows at `now`, and its opacity.
    pub fn look(&mut self, now: Instant) -> Option<(&VoiceToast, f32)> {
        self.advance(now);
        // Sent, never heard: say so rather than wait out `STALE`.
        let unheard = self.since.is_some_and(|since| now >= since + UNHEARD);
        if unheard && self.queue.is_empty() {
            if let Some(VoiceToast {
                stage: VoiceStage::Sending,
                ..
            }) = self.shown
            {
                let reason = "The desktop did not answer".to_string();
                self.set(VoiceStage::NotSent { reason }, now, now);
            }
        }
        let alpha = match self.fade_at {
            // Faded: gone, unless the desktop has more to say.
            Some(at) if now >= at + FADE => {
                if self.queue.is_empty() {
                    self.shown = None;
                    self.hold_until = None;
                }
                return None;
            }
            Some(at) if now > at => {
                (1.0 - now.duration_since(at).as_secs_f32() / FADE.as_secs_f32()).max(0.0)
            }
            _ => 1.0,
        };
        let shown = self.shown.as_mut()?;
        // Going for a while: say so, rather than sit still.
        shown.waiting = self
            .since
            .map(|since| now.saturating_duration_since(since))
            .filter(|d| in_flight(&shown.stage) && *d >= STILL)
            .map(|d| d.as_secs() as u32);
        Some((shown, alpha))
    }
}

/// A step the desktop (or the link) has yet to finish.
fn in_flight(stage: &VoiceStage) -> bool {
    matches!(
        stage,
        VoiceStage::Sending | VoiceStage::Heard | VoiceStage::Working
    )
}

/// The toast's lines.
pub fn toast_lines(toast: &VoiceToast) -> Vec<Line> {
    let line = |text: &str, size, color| Line {
        text: text.to_string(),
        size,
        color,
    };
    // A step going for a while counts its seconds: "WORKING... 12s".
    let going = |heading: &str| match toast.waiting {
        Some(s) => format!("{heading} {s}s"),
        None => heading.to_string(),
    };
    let mut out = match &toast.stage {
        VoiceStage::NotConnected => vec![
            line("NOT CONNECTED", HEADING, PINK),
            line("Not connected to a desktop", BODY, WHITE),
        ],
        VoiceStage::AllowMicrophone => vec![
            line("MICROPHONE", HEADING, PINK),
            line("Allow it in the prompt or in Settings,", BODY, WHITE),
            line("then hold again", BODY, WHITE),
        ],
        VoiceStage::MicrophoneAllowed => vec![
            line("MICROPHONE ALLOWED", HEADING, CYAN),
            line("Hold again to talk", BODY, WHITE),
        ],
        VoiceStage::MicrophoneDenied => vec![
            line("MICROPHONE OFF", HEADING, PINK),
            line("Allow it for Functor in the headset's", BODY, WHITE),
            line("Settings, then hold again", BODY, WHITE),
        ],
        VoiceStage::Listening {
            level,
            seconds_left,
        } => {
            let on = usize::from((*level).min(METER));
            let meter = format!("{}{}", "|".repeat(on), ".".repeat(usize::from(METER) - on));
            vec![
                line("LISTENING...", HEADING, CYAN),
                line(&meter, HEADING, WHITE),
                match seconds_left {
                    Some(s) => line(&format!("Sending in {s}"), BODY, PINK),
                    None => line("Release to send      B  Cancel", BODY, DIM),
                },
            ]
        }
        VoiceStage::Sending => vec![line(&going("SENDING..."), HEADING, CYAN)],
        VoiceStage::Heard => vec![line(&going("HEARD"), HEADING, CYAN)],
        VoiceStage::Working => vec![line(&going("WORKING..."), HEADING, CYAN)],
        VoiceStage::Reloaded => vec![line("RELOADED", HEADING, CYAN)],
        // Changed nothing (the line says why), or switched the project.
        VoiceStage::Answered { text } | VoiceStage::Switched { text } => {
            let heading = match toast.stage {
                VoiceStage::Answered { .. } => line("NO CHANGE", HEADING, AMBER),
                _ => line("SWITCHED", HEADING, CYAN),
            };
            let wrapped = overlay_font::wrap(text, BODY, WRAP, WRAP_LINES);
            let mut lines = vec![heading];
            lines.extend(wrapped.iter().map(|l| line(l, BODY, WHITE)));
            lines
        }
        VoiceStage::Failed { reason } => {
            vec![line("FAILED", HEADING, PINK), line(reason, BODY, WHITE)]
        }
        VoiceStage::NotSent { reason } => {
            vec![line("NOT SENT", HEADING, PINK), line(reason, BODY, WHITE)]
        }
    };
    // An answer or a switch has the toast to itself: the request was just made.
    let transcript = (toast.transcript.as_ref()).filter(|_| {
        !matches!(toast.stage, VoiceStage::Answered { .. } | VoiceStage::Switched { .. })
    });
    if let Some(text) = transcript {
        let quoted = format!("\u{201c}{text}\u{201d}");
        out.extend(
            overlay_font::wrap(&quoted, BODY, WRAP, WRAP_LINES)
                .iter()
                .map(|l| line(l, BODY, WHITE)),
        );
    }
    out
}

/// The menu hold that opens the conversation, as the toast hints it.
pub const CONVERSATION_HINT: &str = "Hold \u{2630}  Conversation";

/// Whether the toast follows a request the desktop has (heard, working, or
/// its outcome): the menu press then opens its conversation. Not after a
/// switch: the panel then shows the other project.
pub fn hints_conversation(stage: &VoiceStage) -> bool {
    matches!(
        stage,
        VoiceStage::Heard
            | VoiceStage::Working
            | VoiceStage::Reloaded
            | VoiceStage::Answered { .. }
            | VoiceStage::Failed { .. }
    )
}

/// The toast on its own, with the panel closed: under `Working`, what the
/// agent is doing; and, with a `conversation` to open, the hint for it.
/// (The open panel shows [`toast_lines`] and its own progress line.)
pub fn toast_card(toast: &VoiceToast, conversation: bool) -> Vec<Line> {
    let line = |text: &str, color| Line {
        text: text.to_string(),
        size: BODY,
        color,
    };
    let mut out = toast_lines(toast);
    // Set only under `Working` ([`Toast::doing`]).
    if let Some(doing) = &toast.doing {
        let wrapped = overlay_font::wrap(doing, BODY, WRAP, 2);
        out.splice(1..1, wrapped.iter().map(|l| line(l, WHITE)));
    }
    if conversation && hints_conversation(&toast.stage) {
        out.push(line(CONVERSATION_HINT, DIM));
    }
    out
}

/// The paused marker's lines: `PAUSED` while the game clock holds, and why
/// when an agent's tools or a failed `invariant` hold it. `None` while the
/// clock runs. It stays as long as the pause does, and gives its place to the
/// pairing card, the open panel and the toast.
pub fn paused_lines(paused: bool, by: Option<PausedBy>) -> Option<Vec<Line>> {
    let line = |text: &str, size, color| Line {
        text: text.to_string(),
        size,
        color,
    };
    let mut out = vec![line("PAUSED", HEADING, CYAN)];
    match by {
        Some(PausedBy::Agent) => out.push(line("Agent is checking its change", BODY, WHITE)),
        Some(PausedBy::Invariant) => out.push(line("Invariant failed", BODY, WHITE)),
        _ => {}
    }
    paused.then_some(out)
}

/// Head space from the paused marker's own, for `head`: in front and low,
/// where the toast appears.
pub fn paused_marker_transform(head: [f32; 4]) -> Matrix4<f32> {
    Follow::default().transform(head, 0.0)
}

/// Where the toast sits: a metre out and low in the view, following the
/// head's turns lazily — still within [`FOLLOW_SLACK`], then easing back in
/// front.
#[derive(Default)]
pub struct Follow {
    yaw: Option<f32>,
    catching: bool,
}

const FOLLOW_SLACK: f32 = 20.0 * std::f32::consts::PI / 180.0;

impl Follow {
    /// Head space (metres) from the toast's own, for `head` (the head's
    /// orientation `[x, y, z, w]` in tracking space) after `dt` seconds.
    pub fn transform(&mut self, head: [f32; 4], dt: f32) -> Matrix4<f32> {
        let [x, y, z, w] = head;
        let forward = cgmath::Quaternion::new(w, x, y, z) * cgmath::vec3(0.0, 0.0, -1.0);
        let facing = (-forward.x).atan2(-forward.z);
        let yaw = self.yaw.get_or_insert(facing);
        let behind = wrap_angle(facing - *yaw);
        self.catching |= behind.abs() > FOLLOW_SLACK;
        if self.catching {
            *yaw = wrap_angle(*yaw + behind * (dt * 4.0).min(1.0));
            self.catching = wrap_angle(facing - *yaw).abs() > 2f32.to_radians();
        }
        Matrix4::from_angle_y(cgmath::Rad(wrap_angle(*yaw - facing)))
            * Matrix4::from_translation(cgmath::vec3(0.0, -0.3, -1.0))
    }

    /// Hidden: it appears in front next time.
    pub fn reset(&mut self) {
        *self = Follow::default();
    }
}

fn wrap_angle(a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (a + PI).rem_euclid(TAU) - PI
}

/// Floats per vertex: position (2), atlas uv (2, negative for a solid
/// fill), linear RGBA (4).
const STRIDE: usize = 8;
const PAD: f32 = 0.03;
const GAP: f32 = 0.018;

/// What the painter draws, in metres, y up; colors are authored sRGB.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// `rect` is `[x, y, w, h]` from its bottom-left corner.
    Rect { rect: [f32; 4], color: [f32; 4] },
    /// One line from its top-left corner `at`; `size` is its box height
    /// ([`overlay_font`]: capitals fill it, descenders hang below). `style`
    /// sets it; `None` follows the copy ([`overlay_font::Style::of`]).
    Text {
        at: [f32; 2],
        size: f32,
        color: [f32; 3],
        text: String,
        style: Option<overlay_font::Style>,
    },
}

/// `lines` centred on a background card around the origin.
pub fn card(lines: &[Line]) -> Vec<Shape> {
    let width = |l: &Line| overlay_font::width(&l.text, l.size);
    let inner_w = lines.iter().map(width).fold(0.0, f32::max);
    let inner_h =
        lines.iter().map(|l| l.size).sum::<f32>() + GAP * lines.len().saturating_sub(1) as f32;
    let (w, h) = (inner_w + 2.0 * PAD, inner_h + 2.0 * PAD);
    let mut out = vec![Shape::Rect {
        rect: [-w / 2.0, -h / 2.0, w, h],
        color: BACKGROUND,
    }];
    let mut top = h / 2.0 - PAD;
    for line in lines {
        out.push(Shape::Text {
            at: [-width(line) / 2.0, top],
            size: line.size,
            color: line.color,
            text: line.text.clone(),
            style: None,
        });
        top -= line.size + GAP;
    }
    out
}

/// The triangles for `shapes`, in order: one quad per rect and per
/// visible glyph.
pub fn mesh(shapes: &[Shape]) -> Vec<f32> {
    let mut out = Vec::new();
    let atlas = [
        overlay_font::ATLAS_WIDTH as f32,
        overlay_font::ATLAS_HEIGHT as f32,
    ];
    let linear = |c: [f32; 3]| crate::color_space::srgb_to_linear3(c);
    for shape in shapes {
        match shape {
            Shape::Rect { rect, color } => {
                let [r, g, b] = linear([color[0], color[1], color[2]]);
                quad(&mut out, *rect, None, [r, g, b, color[3]]);
            }
            Shape::Text {
                at,
                size,
                color,
                text,
                style,
            } => {
                let [r, g, b] = linear(*color);
                let em = overlay_font::em(*size);
                let style = style.unwrap_or_else(|| overlay_font::Style::of(text));
                // One glyph per char, in order: ☰ is drawn in its missing-glyph box's place.
                let mut chars = text.chars();
                overlay_font::place_in(text, *size, style, *at, |glyph, [x, y]| {
                    if chars.next() == Some(MENU) {
                        for [bx, by, bw, bh] in MENU_BARS {
                            let rect = [x + bx * em, y + by * em, bw * em, bh * em];
                            quad(&mut out, rect, None, [r, g, b, 1.0]);
                        }
                        return;
                    }
                    let [cx, cy, cw, ch] = glyph.cell.map(f32::from);
                    if cw == 0.0 {
                        return;
                    }
                    let [left, bottom, right, top] = glyph.plane;
                    let uv = [cx / atlas[0], cy / atlas[1], cw / atlas[0], ch / atlas[1]];
                    let rect = [
                        x + left * em,
                        y + bottom * em,
                        (right - left) * em,
                        (top - bottom) * em,
                    ];
                    quad(&mut out, rect, Some(uv), [r, g, b, 1.0]);
                });
            }
        }
    }
    out
}

/// `rect` is `[x, y, w, h]` (y up); `uv` is the atlas cell `[u, v, w, h]`
/// with v down, as the atlas is stored.
fn quad(out: &mut Vec<f32>, rect: [f32; 4], uv: Option<[f32; 4]>, color: [f32; 4]) {
    let [x, y, w, h] = rect;
    let corner = |dx: f32, dy: f32| {
        let (u, v) = uv.map_or((-1.0, -1.0), |[u, v, uw, vh]| {
            (u + dx * uw, v + (1.0 - dy) * vh)
        });
        [
            x + dx * w,
            y + dy * h,
            u,
            v,
            color[0],
            color[1],
            color[2],
            color[3],
        ]
    };
    for (dx, dy) in [
        (0.0, 0.0),
        (1.0, 0.0),
        (1.0, 1.0),
        (0.0, 0.0),
        (1.0, 1.0),
        (0.0, 1.0),
    ] {
        out.extend(corner(dx, dy));
    }
}

/// Head-locked for one eye: a metre ahead, 10° below the gaze. `fov`
/// is the eye's `[left, right, down, up]` in radians; `eye_in_head` its pose
/// relative to the head centre, so both eyes agree on the panel's depth.
pub fn head_locked_transform(fov: [f32; 4], eye_in_head: TrackingPose) -> Matrix4<f32> {
    crate::reload_indicator::head_to_clip(fov, eye_in_head)
        * Matrix4::from_translation(cgmath::vec3(0.0, -0.18, -1.0))
}

/// A [`card`] over a `width`×`height` framebuffer: top centre, a body line
/// 1.8% of the height tall, narrowed to fit the width.
pub fn screen_transform(shapes: &[Shape], width: u32, height: u32) -> Matrix4<f32> {
    let (w, h) = (width.max(1) as f32, height.max(1) as f32);
    let (card_w, card_h) = match shapes.first() {
        Some(Shape::Rect { rect: [_, _, cw, ch], .. }) => (*cw, *ch),
        _ => (0.0, 0.0),
    };
    // Pixels per metre.
    let px = (0.9 * h).min(0.95 * w / card_w.max(1e-6));
    let center_y = h - 0.04 * h - card_h * px / 2.0;
    Matrix4::from_translation(cgmath::vec3(0.0, 2.0 * center_y / h - 1.0, 0.0))
        * Matrix4::from_nonuniform_scale(2.0 * px / w, 2.0 * px / h, 0.0)
}

/// The overlay's GL program, font atlas and current mesh.
pub struct LinkOverlayPainter {
    program: ShaderProgram,
    transform: UniformLocation,
    alpha: UniformLocation,
    atlas_uniform: UniformLocation,
    linear_blend: UniformLocation,
    output: OutputEncodeUniform,
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    /// Uploaded with the first text, so a painter of rects (the wrist
    /// light) never holds it.
    atlas: Option<glow::Texture>,
    /// What the mesh shows, so it is rebuilt only on change.
    shown: Vec<Shape>,
    vertices: i32,
}

const VERTEX_SHADER: &str = r#"
    layout(location = 0) in vec2 a_pos;
    layout(location = 1) in vec2 a_uv;
    layout(location = 2) in vec4 a_color;
    uniform mat4 u_transform;
    out vec2 v_uv;
    out vec4 v_color;
    void main() {
        v_uv = a_uv;
        v_color = a_color;
        gl_Position = u_transform * vec4(a_pos, 0.0, 1.0);
    }
"#;

/// Glyphs sample the font's field ([`overlay_font::msdf_glsl`]); a
/// negative `v_uv` is a solid fill.
const FRAGMENT_SHADER: &str = r#"
    uniform sampler2D u_atlas;
    uniform float u_alpha;
    uniform bool u_linear_blend;
    // Full precision: a mediump uv is off by half a texel across the atlas.
    in highp vec2 v_uv;
    in vec4 v_color;
    out vec4 frag_color;
    void main() {
        highp vec2 texels = functorMsdfTexels(v_uv);
        float coverage = 1.0;
        if (v_uv.x >= 0.0) {
            coverage = functorMsdfCoverage(u_atlas, v_uv, texels, v_color.rgb, u_linear_blend);
        }
        frag_color = functorOutput(vec4(v_color.rgb, v_color.a * coverage * u_alpha));
    }
"#;

impl LinkOverlayPainter {
    pub fn new(gl: &glow::Context, shader_version: &str) -> Self {
        let vertex = Shader::build(gl, ShaderType::Vertex, VERTEX_SHADER, shader_version);
        let fragment = Shader::build(
            gl,
            ShaderType::Fragment,
            &format!("{}{FRAGMENT_SHADER}", overlay_font::msdf_glsl()),
            shader_version,
        );
        let program = ShaderProgram::link(gl, &vertex, &fragment);
        let counters = crate::gpu_counters::gpu_counters();
        unsafe {
            let vao = gl.create_vertex_array().expect("create link overlay vao");
            counters.vao_created();
            gl.bind_vertex_array(Some(vao));
            let vbo = gl.create_buffer().expect("create link overlay vbo");
            counters.buffer_created();
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            let stride = (STRIDE * 4) as i32;
            for (index, (size, offset)) in [(2, 0), (2, 2), (4, 4)].into_iter().enumerate() {
                gl.enable_vertex_attrib_array(index as u32);
                gl.vertex_attrib_pointer_f32(
                    index as u32,
                    size,
                    glow::FLOAT,
                    false,
                    stride,
                    offset * 4,
                );
            }
            gl.bind_vertex_array(None);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            LinkOverlayPainter {
                transform: program.get_uniform_location(gl, "u_transform"),
                alpha: program.get_uniform_location(gl, "u_alpha"),
                atlas_uniform: program.get_uniform_location(gl, "u_atlas"),
                linear_blend: program.get_uniform_location(gl, "u_linear_blend"),
                output: OutputEncodeUniform::get(&program, gl),
                program,
                vao,
                vbo,
                atlas: None,
                shown: Vec::new(),
                vertices: 0,
            }
        }
    }

    /// The font atlas texture: decoded and uploaded once.
    fn atlas(&mut self, gl: &glow::Context) -> glow::Texture {
        *self.atlas.get_or_insert_with(|| overlay_font::upload_atlas(gl))
    }

    /// Draws `shapes` (a [`card`] of [`lines`] or [`toast_lines`], the
    /// panel) at `alpha` over the bound framebuffer, unoccluded; `transform`
    /// maps metres to clip space ([`head_locked_transform`]). Restores the
    /// capabilities it toggles, but leaves the viewport and blend function set.
    pub fn draw(
        &mut self,
        gl: &glow::Context,
        shapes: &[Shape],
        alpha: f32,
        transform: Matrix4<f32>,
        viewport: (u32, u32),
        // The shell's `SceneContext::output_srgb_encode()`.
        output_srgb_encode: bool,
    ) {
        let caps = [
            glow::CULL_FACE,
            glow::DEPTH_TEST,
            glow::SCISSOR_TEST,
            glow::BLEND,
        ];
        unsafe {
            if self.shown != shapes {
                let mesh = mesh(shapes);
                let bytes = crate::terrain_renderer::slice_bytes(&mesh);
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::DYNAMIC_DRAW);
                gl.bind_buffer(glow::ARRAY_BUFFER, None);
                crate::gpu_counters::gpu_counters().uploaded(bytes.len());
                self.vertices = (mesh.len() / STRIDE) as i32;
                self.shown = shapes.to_vec();
            }
            let was = caps.map(|cap| gl.is_enabled(cap));
            for cap in caps {
                gl.disable(cap);
            }
            gl.enable(glow::BLEND);
            gl.blend_equation(glow::FUNC_ADD);
            gl.blend_func_separate(
                glow::SRC_ALPHA,
                glow::ONE_MINUS_SRC_ALPHA,
                glow::ONE,
                glow::ONE_MINUS_SRC_ALPHA,
            );
            gl.viewport(0, 0, viewport.0 as i32, viewport.1 as i32);
            self.program.use_program(gl);
            self.program
                .set_uniform_matrix4(gl, &self.transform, &transform);
            self.program.set_uniform_1f(gl, &self.alpha, alpha);
            let text = shapes.iter().any(|s| matches!(s, Shape::Text { .. }));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, text.then(|| self.atlas(gl)));
            self.program.set_uniform_1i(gl, &self.atlas_uniform, 0);
            let linear_blend = !output_srgb_encode;
            self.program
                .set_uniform_1i(gl, &self.linear_blend, linear_blend as i32);
            self.output
                .set(&self.program, gl, output_srgb_encode, OutputAlpha::Blend);
            gl.bind_vertex_array(Some(self.vao));
            gl.draw_arrays(glow::TRIANGLES, 0, self.vertices);
            gl.bind_vertex_array(None);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.use_program(None);
            for (cap, on) in caps.into_iter().zip(was) {
                if on {
                    gl.enable(cap);
                } else {
                    gl.disable(cap);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mark_sits_on_its_spot_at_one_size() {
        let viewer = crate::Camera { eye: [0.0, 1.0, 0.0], target: [1.0, 1.0, 0.0], ..Default::default() };
        // 4 m ahead (+X) and 1 m to the right (+Z).
        for (spot, at) in [([4.0, 1.0, 1.0], [1.0, 0.0, -4.0]), ([40.0, 1.0, 10.0], [10.0, 0.0, -40.0])] {
            let place = aim_place(&viewer, spot).unwrap();
            let seen: [f32; 3] = place.w.truncate().into();
            assert!(seen.iter().zip(at).all(|(a, b)| (a - b).abs() < 1e-4), "{seen:?}");
            assert!((place.x.x / -at[2] - 1.0).abs() < 1e-4);
        }
        assert_eq!(aim_place(&viewer, [-4.0, 1.0, 0.0]), None);
    }

    #[test]
    fn a_screen_card_sits_top_centre_within_the_width() {
        let shapes = card(&[Line { text: "GAME ERROR".into(), size: HEADING, color: PINK }]);
        let Shape::Rect { rect: [x, y, w, h], .. } = shapes[0] else { panic!("a card's ground") };
        for (width, height) in [(1600, 1200), (300, 1200)] {
            let t = screen_transform(&shapes, width, height);
            let at = |px: f32, py: f32| t * cgmath::vec4(px, py, 0.0, 1.0);
            let (top_left, bottom_right) = (at(x, y + h), at(x + w, y));
            assert!((top_left.y - 0.92).abs() < 1e-4, "{top_left:?}");
            assert!((top_left.x + bottom_right.x).abs() < 1e-4, "centred");
            assert!(bottom_right.x <= 0.95 + 1e-4, "within the width: {bottom_right:?}");
        }
    }

    fn xr(menu: bool, a: bool, b: bool) -> XrInputSnapshot {
        let mut xr = XrInputSnapshot::default();
        xr.left.menu_pressed = menu;
        xr.right.primary_pressed = a;
        xr.right.secondary_pressed = b;
        xr
    }

    /// The game's view of the menu button after `g`'s last step.
    fn game_menu(g: &mut Gestures, stepping: bool) -> bool {
        let mut sample = xr(true, false, false);
        g.game_view(&mut sample, stepping);
        sample.left.menu_pressed
    }

    #[test]
    fn a_short_press_is_the_games_and_the_panel_stays_closed() {
        let t = Instant::now();
        let mut g = Gestures::default();
        let ms = Duration::from_millis;
        assert_eq!(g.step(Some(&xr(true, false, false)), false, true, t), None);
        // Held: not yet the game's, and no ring for a press this short.
        assert!(!game_menu(&mut g, true));
        assert_eq!(g.ring(t + ms(100)), None);
        assert_eq!(g.step(Some(&xr(false, false, false)), false, true, t + ms(150)), None);
        // Released: one press, on the next frame that steps.
        assert!(!game_menu(&mut g, false));
        assert!(game_menu(&mut g, true));
        assert!(!game_menu(&mut g, true));
    }

    #[test]
    fn an_ordinary_tap_shows_no_ring() {
        let t = Instant::now();
        let mut g = Gestures::default();
        g.step(Some(&xr(true, false, false)), false, true, t);
        assert_eq!(g.ring(t + Duration::from_millis(200)), None);
    }

    #[test]
    fn a_pending_tap_is_dropped_once_the_game_cannot_take_it() {
        let t = Instant::now();
        let short = Duration::from_millis(100);
        let tap = |g: &mut Gestures| {
            g.step(Some(&xr(true, false, false)), false, true, t);
            g.step(Some(&xr(false, false, false)), false, true, t + short);
        };
        // Focus went to the system before a step took it.
        let mut g = Gestures::default();
        tap(&mut g);
        g.step(None, false, true, t + short);
        assert!(!game_menu(&mut g, true));
        // The panel opened, or the game stopped.
        let mut g = Gestures::default();
        tap(&mut g);
        g.step(Some(&xr(false, false, false)), false, false, t + short);
        assert!(!game_menu(&mut g, true));
    }

    #[test]
    fn a_press_keeps_the_owner_it_began_with() {
        let t = Instant::now();
        let short = Duration::from_millis(100);
        let mut g = Gestures::default();
        // Begun over the open panel, released after B closed it.
        assert_eq!(g.step(Some(&xr(true, false, false)), false, false, t), None);
        assert_eq!(g.step(Some(&xr(false, false, false)), false, true, t + short), None);
        assert!(!game_menu(&mut g, true));
        // A tap not yet handed over when a hold opens the panel is dropped.
        g.step(Some(&xr(true, false, false)), false, true, t);
        g.step(Some(&xr(false, false, false)), false, true, t + short);
        g.step(Some(&xr(true, false, false)), false, true, t + short);
        assert_eq!(
            g.step(Some(&xr(true, false, false)), false, true, t + short + HOLD),
            Some(Gesture::Panel)
        );
        assert!(!game_menu(&mut g, true));
    }

    #[test]
    fn an_interruption_drops_the_tap_but_not_what_is_held() {
        let t = Instant::now();
        let short = Duration::from_millis(100);
        let mut g = Gestures::default();
        g.step(Some(&xr(true, false, false)), false, true, t);
        g.step(Some(&xr(false, false, false)), false, true, t + short);
        g.interrupted();
        assert!(!game_menu(&mut g, true));
        // A held over the pairing card through it: no new press on return.
        g.step(Some(&xr(false, true, false)), true, false, t);
        g.interrupted();
        assert_eq!(g.step(Some(&xr(false, true, false)), true, false, t + short), None);
    }

    #[test]
    fn a_tap_reaches_one_fixed_step_of_a_frame_that_runs_several() {
        let t = Instant::now();
        let short = Duration::from_millis(100);
        let mut g = Gestures::default();
        g.step(Some(&xr(true, false, false)), false, true, t);
        g.step(Some(&xr(false, false, false)), false, true, t + short);
        let mut ptt = PushToTalk::default();
        ptt.step(Some(&stick(true, false)), true, t);
        ptt.step(Some(&stick(false, false)), true, t + short);
        // As the shell does: hand the frame's taps over once, then each
        // step takes a clone of the sample.
        let mut sample = XrInputSnapshot::default();
        let mut taps = Taps {
            menu: g.game_view(&mut sample, true),
            click: ptt.game_view(&mut sample, true),
        };
        let steps: Vec<_> = (0..2)
            .map(|_| {
                let seen = sample.clone();
                taps.spend(&mut sample);
                (seen.left.menu_pressed, seen.right.thumbstick_pressed)
            })
            .collect();
        assert_eq!(steps, [(true, true), (false, false)]);
    }

    #[test]
    fn a_hold_opens_the_panel_with_a_ring_and_the_game_sees_nothing() {
        let t = Instant::now();
        let mut g = Gestures::default();
        let held = xr(true, false, false);
        assert_eq!(g.step(Some(&held), false, true, t), None);
        assert_eq!(g.ring(t + RING_AFTER / 2), None);
        let half = g.ring(t + (RING_AFTER + HOLD) / 2).unwrap();
        assert!((half - 0.5).abs() < 0.01, "{half}");
        assert_eq!(g.step(Some(&held), false, true, t + HOLD / 2), None);
        assert!(!game_menu(&mut g, true));
        assert_eq!(g.step(Some(&held), false, true, t + HOLD), Some(Gesture::Panel));
        // Once: holding on, then letting go, is nothing more.
        assert_eq!(g.ring(t + HOLD), None);
        assert_eq!(g.step(Some(&held), false, false, t + HOLD * 3), None);
        let up = xr(false, false, false);
        assert_eq!(g.step(Some(&up), false, false, t + HOLD * 4), None);
        assert!(!game_menu(&mut g, true));
        // A hold that the samples skip past still opens it, on release.
        assert_eq!(g.step(Some(&held), false, true, t), None);
        assert_eq!(g.step(Some(&up), false, true, t + HOLD * 2), Some(Gesture::Panel));
        assert!(!game_menu(&mut g, true));
    }

    #[test]
    fn with_no_game_or_the_panel_open_a_short_press_toggles_the_panel() {
        let t = Instant::now();
        let mut g = Gestures::default();
        let short = Duration::from_millis(100);
        assert_eq!(g.step(Some(&xr(true, false, false)), false, false, t), None);
        assert_eq!(
            g.step(Some(&xr(false, false, false)), false, false, t + short),
            Some(Gesture::Panel)
        );
        assert!(!game_menu(&mut g, true));
    }

    #[test]
    fn a_press_lost_to_focus_or_begun_over_the_pairing_card_is_nothing() {
        let t = Instant::now();
        let mut g = Gestures::default();
        let short = Duration::from_millis(100);
        // Focus lost mid-press: not a release.
        assert_eq!(g.step(Some(&xr(true, false, false)), false, true, t), None);
        assert_eq!(g.step(None, false, true, t), None);
        assert_eq!(g.step(Some(&xr(false, false, false)), false, true, t + short), None);
        assert!(!game_menu(&mut g, true));
        // Begun over the pairing card: neither the panel's nor the game's.
        assert_eq!(g.step(Some(&xr(true, false, false)), true, true, t), None);
        assert_eq!(g.ring(t + HOLD / 2), None);
        assert_eq!(g.step(Some(&xr(true, false, false)), false, true, t + HOLD), None);
        assert_eq!(g.step(Some(&xr(false, false, false)), false, true, t + HOLD), None);
        assert!(!game_menu(&mut g, true));
    }

    #[test]
    fn the_ring_fills_clockwise_from_the_top() {
        let lit = |shapes: &[Shape]| {
            (shapes.iter())
                .filter(|s| matches!(s, Shape::Rect { color, .. } if color[3] == 1.0))
                .count()
        };
        assert_eq!(lit(&hold_ring(0.0)), 0);
        assert_eq!(lit(&hold_ring(0.5)), RING_DOTS / 2);
        assert_eq!(lit(&hold_ring(1.0)), RING_DOTS);
        // The first dot is at the top.
        match &hold_ring(0.1)[0] {
            Shape::Rect { rect, .. } => assert!(rect[0] < 0.0 && rect[1] > 0.0),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_and_b_answer_only_while_open_and_only_on_a_press() {
        let t = Instant::now();
        let mut g = Gestures::default();
        // Held before the overlay opened: not a press now.
        assert_eq!(g.step(Some(&xr(false, true, false)), false, false, t), None);
        assert_eq!(g.step(Some(&xr(false, true, false)), true, false, t), None);
        assert_eq!(g.step(Some(&xr(false, false, false)), true, false, t), None);
        assert_eq!(
            g.step(Some(&xr(false, true, false)), true, false, t),
            Some(Gesture::Matches)
        );
        assert_eq!(g.step(Some(&xr(false, true, false)), true, false, t), None);
        assert_eq!(
            g.step(Some(&xr(false, true, true)), true, false, t),
            Some(Gesture::Cancel)
        );
        // Closed, A is the game's.
        assert_eq!(g.step(Some(&xr(false, false, false)), false, false, t), None);
        assert_eq!(g.step(Some(&xr(false, true, false)), false, false, t), None);
    }

    #[test]
    fn the_game_keeps_poses_but_loses_presses_while_open() {
        let mut sample = xr(true, true, true);
        sample.right.active = true;
        sample.right.trigger = 1.0;
        sample.right.aim = Some(TrackingPose::default());
        without_presses(&mut sample);
        assert!(sample.right.active && sample.right.aim.is_some());
        assert_eq!(sample.right.trigger, 0.0);
        assert!(
            !sample.left.menu_pressed
                && !sample.right.primary_pressed
                && !sample.right.secondary_pressed
        );
    }

    #[test]
    fn the_code_reads_in_two_groups_and_the_panel_fits_its_lines() {
        assert_eq!(spaced("482913"), "482 913");
        let code = PairingState::Code {
            desktop: "Mac".into(),
            code: "482913".into(),
            confirmed: false,
        };
        let lines = lines(&code);
        assert_eq!(lines[0].text, "PAIR WITH MAC");
        assert_eq!(lines[1].text, "482 913");
        assert!(lines[3].text.contains("Matches"));
        let mesh = mesh(&card(&lines));
        // Background plus one quad per visible glyph (spaces draw nothing).
        let glyphs: usize = lines
            .iter()
            .map(|l| l.text.chars().filter(|c| *c != ' ').count())
            .sum();
        assert_eq!(mesh.len(), (1 + glyphs) * 6 * STRIDE);
        // Every glyph lies inside the background.
        let xs: Vec<f32> = mesh.chunks(STRIDE).map(|v| v[0]).collect();
        let ys: Vec<f32> = mesh.chunks(STRIDE).map(|v| v[1]).collect();
        let (bw, bh) = (xs[1] - xs[0], ys[2] - ys[0]);
        assert!(
            xs.iter().all(|x| x.abs() <= bw / 2.0 + 1e-6)
                && ys.iter().all(|y| y.abs() <= bh / 2.0 + 1e-6)
        );
        let confirmed = PairingState::Code {
            desktop: "Mac".into(),
            code: "482913".into(),
            confirmed: true,
        };
        assert!(super::lines(&confirmed)[2].text.contains("Allow"));
    }

    fn stick(click: bool, b: bool) -> XrInputSnapshot {
        let mut xr = XrInputSnapshot::default();
        xr.right.thumbstick_pressed = click;
        xr.right.secondary_pressed = b;
        xr
    }

    #[test]
    fn holding_the_right_stick_talks_and_a_short_click_is_the_games() {
        let t = Instant::now();
        let mut ptt = PushToTalk::default();
        let seen = |ptt: &mut PushToTalk, click, b| {
            let mut xr = stick(click, b);
            ptt.game_view(&mut xr, true);
            (xr.right.thumbstick_pressed, xr.right.secondary_pressed)
        };
        // Held: the game sees nothing; past the hold it talks.
        assert_eq!(ptt.step(Some(&stick(true, false)), true, t), None);
        assert_eq!(seen(&mut ptt, true, false), (false, false));
        assert_eq!(
            ptt.step(Some(&stick(true, false)), true, t + TALK_HOLD),
            Some(Talk::Start)
        );
        assert_eq!(
            ptt.step(Some(&stick(true, false)), true, t + TALK_HOLD * 4),
            None
        );
        // B is ours while talking.
        assert_eq!(seen(&mut ptt, true, true), (false, false));
        assert_eq!(
            ptt.step(Some(&stick(false, false)), true, t + TALK_HOLD * 5),
            Some(Talk::Send)
        );
        assert_eq!(
            seen(&mut ptt, false, true),
            (false, true),
            "released: no tap"
        );

        // A short click reaches the game on release, once.
        assert_eq!(ptt.step(Some(&stick(true, false)), true, t), None);
        assert_eq!(
            ptt.step(Some(&stick(false, false)), true, t + TALK_HOLD / 2),
            None
        );
        let mut xr = stick(false, false);
        ptt.game_view(&mut xr, false);
        assert!(!xr.right.thumbstick_pressed, "kept for a frame that steps");
        assert_eq!(seen(&mut ptt, false, false), (true, false));
        assert_eq!(seen(&mut ptt, false, false), (false, false));

        // Unpaired, the click is the game's alone.
        assert_eq!(ptt.step(Some(&stick(true, false)), false, t), None);
        assert_eq!(
            ptt.step(Some(&stick(true, false)), false, t + TALK_HOLD * 2),
            None
        );
        assert_eq!(seen(&mut ptt, true, false), (true, false));
    }

    #[test]
    fn b_cancels_and_the_hold_must_end_before_talking_again() {
        let t = Instant::now();
        let mut ptt = PushToTalk::default();
        ptt.step(Some(&stick(true, false)), true, t);
        assert_eq!(
            ptt.step(Some(&stick(true, false)), true, t + TALK_HOLD),
            Some(Talk::Start)
        );
        assert_eq!(
            ptt.step(Some(&stick(true, true)), true, t + TALK_HOLD * 2),
            Some(Talk::Cancel)
        );
        assert_eq!(
            ptt.step(Some(&stick(true, false)), true, t + TALK_HOLD * 9),
            None
        );
        // Released after a cancel: neither a send nor a tap.
        assert_eq!(
            ptt.step(Some(&stick(false, false)), true, t + TALK_HOLD * 10),
            None
        );
        let mut xr = stick(false, false);
        ptt.game_view(&mut xr, true);
        assert!(!xr.right.thumbstick_pressed);
        // B and the release in one sample: still a cancel, and B stays ours
        // until it is let go.
        ptt.step(Some(&stick(true, false)), true, t);
        ptt.step(Some(&stick(true, false)), true, t + TALK_HOLD);
        assert_eq!(
            ptt.step(Some(&stick(false, true)), true, t + TALK_HOLD * 2),
            Some(Talk::Cancel)
        );
        let mut xr = stick(false, true);
        ptt.game_view(&mut xr, true);
        assert!(!xr.right.secondary_pressed && !xr.right.thumbstick_pressed);
        ptt.step(Some(&stick(false, false)), true, t + TALK_HOLD * 3);
        let mut xr = stick(false, true);
        ptt.game_view(&mut xr, true);
        assert!(
            xr.right.secondary_pressed,
            "released, B is the game's again"
        );
        // Focus lost mid-sentence: cancelled, not sent.
        ptt.step(Some(&stick(true, false)), true, t);
        ptt.step(Some(&stick(true, false)), true, t + TALK_HOLD);
        assert_eq!(ptt.step(None, true, t + TALK_HOLD * 2), Some(Talk::Cancel));
        // The shell's own stop (the time limit) waits for release too.
        ptt.step(Some(&stick(true, false)), true, t);
        ptt.step(Some(&stick(true, false)), true, t + TALK_HOLD);
        ptt.stop();
        // Still held to talk (a reply waits) until released.
        assert!(ptt.talking());
        assert_eq!(
            ptt.step(Some(&stick(false, false)), true, t + TALK_HOLD * 2),
            None
        );
        assert!(!ptt.talking());
    }

    #[test]
    fn the_toast_walks_its_stages_shows_the_transcript_a_while_and_fades() {
        let t = Instant::now();
        let mut toast = Toast::default();
        assert!(toast.look(t).is_none());
        toast.show(
            VoiceStage::Listening {
                level: 5,
                seconds_left: None,
            },
            t,
        );
        let (shown, alpha) = toast.look(t + Duration::from_secs(50)).unwrap();
        assert_eq!(alpha, 1.0, "listening stays");
        let lines = toast_lines(shown);
        assert_eq!(lines[0].text, "LISTENING...");
        assert_eq!(lines[1].text, "|||||.......");
        assert!(lines[2].text.contains("Cancel"));
        let countdown = VoiceToast {
            stage: VoiceStage::Listening {
                level: 0,
                seconds_left: Some(3),
            },
            transcript: None,
            waiting: None,
            doing: None,
        };
        assert_eq!(toast_lines(&countdown)[2].text, "Sending in 3");

        toast.progress(Progress::Stage(VoiceStage::Heard), t);
        toast.progress(Progress::Transcript("make the ball red".into()), t);
        toast.progress(Progress::Stage(VoiceStage::Working), t);
        let lines = toast_lines(toast.look(t + Duration::from_secs(10)).unwrap().0);
        assert_eq!(
            lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
            ["WORKING... 10s", "\u{201c}make the ball red\u{201d}"],
            "the words stay under the stages that follow, which count their seconds"
        );

        let done = t + Duration::from_secs(30);
        toast.show(VoiceStage::Reloaded, done);
        assert_eq!(toast.look(done + OUTCOME).unwrap().1, 1.0);
        let fading = toast.look(done + OUTCOME + FADE / 2).unwrap().1;
        assert!((fading - 0.5).abs() < 0.01, "{fading}");
        assert!(toast.look(done + OUTCOME + FADE).is_none());
        assert!(toast.shown.is_none(), "hidden holds nothing");

        // Idle from the desktop fades it now.
        toast.show(VoiceStage::Working, t);
        toast.progress(Progress::Idle, t);
        assert!(toast.look(t + FADE).is_none());
    }

    /// The timings seen in the headset: heard at once, the words 11 s
    /// later with work starting a moment after, the answer at 43 s.
    #[test]
    fn each_step_of_a_slow_answer_is_seen_in_order() {
        let t = Instant::now();
        let at = |s: f32| t + Duration::from_secs_f32(s);
        let mut toast = Toast::default();
        let seen = |toast: &mut Toast, s: f32| {
            toast
                .look(at(s))
                .map(|(v, _)| (v.stage.clone(), v.transcript.clone()))
        };
        let words = Some("make the ball red".to_string());
        toast.show(VoiceStage::Sending, at(0.0));
        toast.progress(Progress::Stage(VoiceStage::Heard), at(0.05));
        assert_eq!(seen(&mut toast, 1.0), Some((VoiceStage::Heard, None)));
        assert_eq!(toast.look(at(1.0)).unwrap().0.waiting, None);
        // Still going: it says so, and does not fade.
        assert_eq!(seen(&mut toast, 10.9), Some((VoiceStage::Heard, None)));
        assert_eq!(toast.look(at(10.9)).unwrap().0.waiting, Some(10));
        toast.progress(Progress::Transcript("make the ball red".into()), at(11.0));
        toast.progress(Progress::Stage(VoiceStage::Working), at(11.1));
        // The words get their moment before Working takes the heading.
        assert_eq!(
            seen(&mut toast, 14.9),
            Some((VoiceStage::Heard, words.clone()))
        );
        assert_eq!(
            seen(&mut toast, 15.1),
            Some((VoiceStage::Working, words.clone()))
        );
        assert_eq!(
            seen(&mut toast, 42.0),
            Some((VoiceStage::Working, words.clone()))
        );
        let answer = VoiceStage::Failed {
            reason: "no change".into(),
        };
        toast.progress(Progress::Stage(answer.clone()), at(43.0));
        assert_eq!(seen(&mut toast, 43.0), Some((answer, words)));
        assert_eq!(seen(&mut toast, 48.0), None, "then it fades");

        // A step that arrives after the toast faded shows it again.
        toast.show(VoiceStage::Sending, at(50.0));
        let unanswered = VoiceStage::NotSent {
            reason: "The desktop did not answer".into(),
        };
        assert_eq!(seen(&mut toast, 65.0), Some((unanswered, None)));
        assert_eq!(seen(&mut toast, 70.0), None, "then it fades");
        toast.progress(Progress::Transcript("late".into()), at(80.0));
        assert_eq!(
            seen(&mut toast, 80.0),
            Some((VoiceStage::Heard, Some("late".into())))
        );
        toast.progress(Progress::Stage(VoiceStage::Reloaded), at(80.1));
        assert_eq!(
            seen(&mut toast, 84.1),
            Some((VoiceStage::Reloaded, Some("late".into())))
        );
    }

    #[test]
    fn a_long_transcript_wraps_into_a_few_lines() {
        let toast = |text: String| {
            toast_lines(&VoiceToast {
                stage: VoiceStage::Heard,
                transcript: Some(text),
                waiting: None,
                doing: None,
            })
        };
        assert_eq!(toast("make the ball red".into()).len(), 2);
        for text in ["word ".repeat(100), "é".repeat(2000)] {
            let lines = toast(text);
            assert_eq!(lines.len(), 1 + WRAP_LINES);
            assert!(lines[WRAP_LINES].text.ends_with('\u{2026}'));
            assert!(lines.iter().all(|l| overlay_font::width(&l.text, l.size) <= WRAP));
        }
    }

    /// The desktop clears the toast before an answer (for a headset that
    /// cannot read one): the answer still shows, as no change, long enough
    /// to read.
    #[test]
    fn an_answer_shows_after_the_clear_that_precedes_it() {
        let t = Instant::now();
        let at = |s: f32| t + Duration::from_secs_f32(s);
        let mut toast = Toast::default();
        toast.show(VoiceStage::Working, at(0.0));
        toast.progress(Progress::Idle, at(5.0));
        let text = "The ball is red already, so there was nothing to change.".to_string();
        let answer = VoiceStage::Answered { text };
        toast.progress(Progress::Stage(answer.clone()), at(5.0));
        let (shown, alpha) = toast.look(at(9.0)).unwrap();
        assert_eq!((&shown.stage, alpha), (&answer, 1.0));
        let lines = toast_lines(shown);
        assert_eq!((lines[0].text.as_str(), lines[0].color), ("NO CHANGE", AMBER));
        assert!(lines.len() > 1 && lines[1].text.starts_with("The ball is red"));
        assert!(lines.iter().all(|l| overlay_font::width(&l.text, l.size) <= WRAP));
        let mut asked = shown.clone();
        asked.transcript = Some("is the ball red?".into());
        assert_eq!(toast_lines(&asked), lines, "without what was asked");
        assert!(toast.look(at(14.0)).is_some());
        assert!(toast.look(at(16.0)).is_none(), "then it fades");
    }

    /// Closed, the toast names the agent's step under WORKING, drops it at
    /// the outcome, and hints the menu press once a conversation is there.
    #[test]
    fn the_toast_card_shows_the_step_and_how_to_open_the_conversation() {
        let t = Instant::now();
        let mut toast = Toast::default();
        toast.show(VoiceStage::Working, t);
        toast.doing(Some("reading game.fun"));
        let texts = |toast: &mut Toast, conversation| {
            let (shown, _) = toast.look(t).unwrap();
            toast_card(shown, conversation).into_iter().map(|l| l.text).collect::<Vec<_>>()
        };
        assert_eq!(texts(&mut toast, true), ["WORKING...", "reading game.fun", CONVERSATION_HINT]);
        assert_eq!(texts(&mut toast, false), ["WORKING...", "reading game.fun"]);
        // The open panel has its own progress line: not twice.
        assert_eq!(toast_lines(toast.look(t).unwrap().0).len(), 1);

        let answer = VoiceStage::Answered {
            text: "I can only change this game.".into(),
        };
        toast.show(answer, t);
        toast.doing(Some("reading game.fun"));
        assert_eq!(
            texts(&mut toast, true),
            ["NO CHANGE", "I can only change this game.", CONVERSATION_HINT]
        );
        // A switch: no hint (the panel shows the other project), nor what
        // was said.
        toast.progress(Progress::Transcript("switch to b".into()), t);
        toast.show(VoiceStage::Switched { text: "Switched to b".into() }, t);
        assert_eq!(texts(&mut toast, true), ["SWITCHED", "Switched to b"]);
        // Its own stages are the headset's: no conversation yet.
        toast.show(VoiceStage::Sending, t);
        assert!(!texts(&mut toast, true).iter().any(|l| l == CONVERSATION_HINT));
    }

    #[test]
    fn the_paused_marker_says_paused_and_when_an_agent_holds_it() {
        let texts = |paused, by| {
            paused_lines(paused, by).map(|lines| {
                lines.into_iter().map(|l| l.text).collect::<Vec<_>>()
            })
        };
        assert_eq!(
            texts(true, Some(PausedBy::Agent)),
            Some(vec!["PAUSED".to_string(), "Agent is checking its change".to_string()])
        );
        assert_eq!(
            texts(true, Some(PausedBy::Invariant)),
            Some(vec!["PAUSED".to_string(), "Invariant failed".to_string()])
        );
        for by in [Some(PausedBy::User), Some(PausedBy::Start), None] {
            assert_eq!(texts(true, by), Some(vec!["PAUSED".to_string()]), "{by:?}");
        }
        // Running: no marker, whatever the cause last was.
        assert_eq!(texts(false, None), None);
        assert_eq!(texts(false, Some(PausedBy::Agent)), None);
        // It sits where the toast appears, whichever way the head faces.
        let turned = [0.0, 0.5f32.sin(), 0.0, 0.5f32.cos()];
        assert_eq!(
            paused_marker_transform(turned),
            Follow::default().transform(turned, 0.01)
        );
        let at = paused_marker_transform(turned) * cgmath::vec4(0.0, 0.0, 0.0, 1.0);
        assert!(at.x.abs() < 1e-6 && (at.y + 0.3).abs() < 1e-6 && (at.z + 1.0).abs() < 1e-6);
    }

    #[test]
    fn the_toast_follows_the_head_lazily() {
        let yaw = |deg: f32| {
            let half = deg.to_radians() / 2.0;
            [0.0, half.sin(), 0.0, half.cos()]
        };
        // Where the toast's centre sits in head space.
        let centre = |m: Matrix4<f32>| {
            let p = m * cgmath::vec4(0.0, 0.0, 0.0, 1.0);
            p.x.atan2(-p.z).to_degrees()
        };
        let mut follow = Follow::default();
        assert!(centre(follow.transform(yaw(0.0), 0.01)).abs() < 1e-3);
        // A small turn: it stays put in the world (so moves in view).
        let offset = centre(follow.transform(yaw(15.0), 0.01));
        assert!((offset - 15.0).abs() < 0.1, "{offset}");
        // A big turn: it eases back in front.
        let first = centre(follow.transform(yaw(60.0), 0.01));
        assert!(first > 50.0, "{first}");
        let mut last = first;
        for _ in 0..200 {
            last = centre(follow.transform(yaw(60.0), 0.016));
        }
        assert!(last.abs() < 2.5, "{last}");
        follow.reset();
        assert!(centre(follow.transform(yaw(90.0), 0.01)).abs() < 1e-3);
    }
}
