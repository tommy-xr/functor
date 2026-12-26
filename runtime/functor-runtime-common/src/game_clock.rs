//! The shared game clock owned by both runtime shells (docs/time-travel.md).
//!
//! It turns wall-clock frame deltas into the game's `tts` (total time) — the
//! value handed to `tick` / `subscriptions` / `draw`. Unlike a raw wall clock,
//! `tts` is a GAME clock:
//!
//! - **Live:** it ACCUMULATES the real frame delta (`game_time += real_delta`),
//!   so it equals wall-clock elapsed only as long as the game is never paused.
//! - **Paused** (scrubber pause / debug pin): it FREEZES (`dts = 0`, `tts`
//!   held). Resuming continues from `game_time`, NOT wall-clock — this is what
//!   kills the pause→resume jump (a pause of any wall-clock length costs the
//!   game clock nothing).
//! - **Rebase:** [`GameClock::rebase`] jumps `game_time` to an arbitrary time —
//!   used when a time-travel branch resumes from a scrubbed frame, so play
//!   continues from the scrubbed scene time rather than snapping to "now".
//!
//! `--fixed-time` / `?fixed-time` is an UNCONDITIONAL pin: every frame returns
//! `{ dts: 0, tts: <const> }`, bypassing accumulation, pause, step, and rebase.
//! This is the deterministic-capture / golden-image path and MUST stay
//! byte-identical, so it is checked first, ahead of every other control.

use std::collections::VecDeque;

use crate::debug_protocol::PausedBy;
use crate::FrameTime;

/// The fixed model timestep, in seconds — the interval `tick` advances by under
/// [`GameClock::fixed_frames`]. It is `1/60`, matching BOTH the physics fixed
/// step (`physics::world::FIXED_DT`) — so the model and physics fixed-frames
/// advance in lockstep — AND the forward-ghost's `sub_dt`, so one recorded frame
/// IS exactly one forward-step fine step (the mapping the ghost replay assumes;
/// docs/time-travel.md). Recording at variable wall-clock dt breaks that mapping
/// and scrambles the strobe.
pub const FIXED_DT: f32 = 1.0 / 60.0;

/// Spiral-of-death clamp: never run more than this many fixed model steps for a
/// single rendered frame. After a long stall (breakpoint, alt-tab, a heavy load
/// frame) the backlog is capped rather than replayed as a burst — mirrors
/// physics' `MAX_SUBSTEPS_PER_FRAME`.
const MAX_SUBSTEPS: usize = 8;

/// Most steps `POST /time` `advance` may leave queued at once. They drain at
/// [`MAX_SUBSTEPS`] per rendered frame, so this is ~3.5 hours of stepping at
/// 60fps — far past any real harness, and short of a request that would wedge
/// the clock indefinitely (or grow the queue without bound).
const MAX_QUEUED_STEPS: u32 = 1_000_000;

/// A frame-time source shared by the desktop and web shells. Constructed once
/// per session (seeded with the shell's fixed-time option) and called each
/// rendered frame via [`GameClock::fixed_frames`] (the fixed-timestep model
/// loop) — or the legacy one-tick [`GameClock::frame`].
pub struct GameClock {
    /// Accumulated game time in seconds — the `tts` handed to the game. Advances
    /// by the real frame delta while live; frozen while paused; jumps on rebase.
    game_time: f32,
    /// Unspent real time (seconds) not yet consumed by a whole [`FIXED_DT`]
    /// model step. [`GameClock::fixed_frames`] drains it in `FIXED_DT` chunks;
    /// the remainder carries to the next rendered frame. Untouched by the legacy
    /// [`GameClock::frame`] path.
    accumulator: f32,
    /// Scrubber / debug pause. While paused, `dts = 0` and `game_time` is
    /// frozen. A queued [`GameClock::step`] also sets this.
    paused: bool,
    /// Who asked for the pause, where the request said. `None` while running.
    paused_by: Option<PausedBy>,
    /// Queued one-shot steps that advance `game_time`, then hold. Queued by
    /// Step / debug Advance (both imply pause), and drained in order at up to
    /// [`MAX_SUBSTEPS`] per rendered frame.
    ///
    /// It is a QUEUE, not a single slot: steps ACCUMULATE, so N advances always
    /// run N steps. A single slot silently collapsed two advances that landed
    /// between one frame's consumption into one step — unreachable through the
    /// synchronous debug-HTTP transport (one in-flight request at a time), but
    /// a live trap for any caller that can queue two commands before a frame
    /// runs, and the reason a batch advance can mean anything at all.
    ///
    /// Consecutive steps of the same `dts` coalesce into one `(dts, count)`
    /// run, so a 10,000-frame batch — or a per-frame `step` caller under a
    /// fixed-time pin — costs one entry, not one per step.
    pending_steps: VecDeque<(f32, u32)>,
    /// Queued FIXED-frame steps (the scrubber's drag-into-the-future
    /// catch-up): consumed up to [`MAX_SUBSTEPS`] whole `FIXED_DT` sub-frames
    /// per rendered frame — never one fat tick, preserving the fixed-timestep
    /// invariant (`FIXED_DT` == the forward-step `sub_dt`) that keeps the
    /// recording/replay seams sound. Implies pause; holds when drained.
    pending_frames: u32,
    /// Unconditional pin (`--fixed-time` / `?fixed-time`). When set, every frame
    /// is `{ dts: 0, tts: <const> }` — no accumulation, no pause, no rebase.
    fixed_time: Option<f32>,
    /// Whether [`Self::fixed_frames`] has run the body yet (live, stepped or
    /// paused before its first frame). The live
    /// path emits ZERO sub-frames when under one whole [`FIXED_DT`] has
    /// accumulated — normal at >60fps, but on the VERY FIRST frame that would
    /// draw before the model/physics has run at all (physics never reconciles,
    /// so a `Physics.transformed` in `draw` errors). This forces one bootstrap
    /// `{ dts: 0 }` frame the first time, so the body runs before the first draw
    /// (the physics driver has the same first-frame guarantee, but only once
    /// `advance` is actually called — which needs a sub-frame here).
    started: bool,
    /// The producer's `invariant` failure count last seen by
    /// [`Self::pause_on_invariant`].
    invariant_failures: u64,
    /// See [`Self::take_input_stale`].
    input_stale: bool,
}

impl GameClock {
    /// A clock seeded with the shell's fixed-time option (`None` = live).
    pub fn new(fixed_time: Option<f32>) -> Self {
        GameClock {
            game_time: 0.0,
            accumulator: 0.0,
            paused: false,
            paused_by: None,
            pending_steps: VecDeque::new(),
            pending_frames: 0,
            fixed_time,
            started: false,
            invariant_failures: 0,
            input_stale: false,
        }
    }

    /// Whether the clock was paused or moved to another frame since this was
    /// last asked, so what the game believes is held may no longer be. True once;
    /// the shell asks before running steps, and then calls
    /// [`crate::protocol::release_stale_input`].
    pub fn take_input_stale(&mut self) -> bool {
        std::mem::take(&mut self.input_stale)
    }

    /// Take the next queued step's `dts`, if any.
    fn take_step(&mut self) -> Option<f32> {
        let (dts, count) = self.pending_steps.front_mut()?;
        let dts = *dts;
        *count -= 1;
        if *count == 0 {
            self.pending_steps.pop_front();
        }
        Some(dts)
    }

    /// This frame's [`FrameTime`], given the real wall-clock delta since the last
    /// frame. Fixed-time pins unconditionally (checked first, so golden captures
    /// stay byte-identical); a pending step advances once then holds; a pause
    /// freezes; otherwise the clock advances by `real_delta`.
    pub fn frame(&mut self, real_delta: f32) -> FrameTime {
        if let Some(t) = self.fixed_time {
            return FrameTime { dts: 0.0, tts: t };
        }
        if let Some(step) = self.take_step() {
            self.game_time += step;
            return FrameTime {
                dts: step,
                tts: self.game_time,
            };
        }
        if self.paused {
            return FrameTime {
                dts: 0.0,
                tts: self.game_time,
            };
        }
        self.game_time += real_delta;
        FrameTime {
            dts: real_delta,
            tts: self.game_time,
        }
    }

    /// The fixed-timestep model loop: the zero-or-more [`FIXED_DT`] sub-frames to
    /// run `tick` for this rendered frame, given the real wall-clock delta since
    /// the last frame. Unlike [`Self::frame`] (one variable-dt tick per rendered
    /// frame) this decouples the model rate from the render rate — so the sim is
    /// deterministic and a recorded frame is exactly one forward-step fine step
    /// (docs/time-travel.md). The shell runs `tick` once per returned frame, in
    /// order, then renders ONCE at [`Self::current_tts`].
    ///
    /// - **Fixed-time** pins unconditionally (checked first): a single
    ///   `{ dts: 0, tts: <const> }` — the golden-capture path runs the body once
    ///   with `dts = 0`, byte-identical to [`Self::frame`].
    /// - **Pending steps** (Step / debug Advance): the queued steps, in order,
    ///   at most [`MAX_SUBSTEPS`] per rendered frame. One queued step — all a
    ///   single advance can be — is one `{ dts: step, … }`, so one advance is
    ///   one observable stepped frame.
    /// - **Paused**: EMPTY — no model advance. The shell still renders the frozen
    ///   (or scrubbed) pose once at the held `tts`. Paused before the first
    ///   frame, it emits the one `{ dts: 0 }` bootstrap first.
    /// - **Live**: accumulate `real_delta` and emit one frame per whole
    ///   [`FIXED_DT`] of backlog, clamped to [`MAX_SUBSTEPS`] so a stall doesn't
    ///   replay as a burst. The remainder carries to the next rendered frame, so
    ///   at >60fps most frames emit 0 and every ~Nth emits 1; at <60fps a frame
    ///   emits 2+ to keep the model caught up to wall-clock.
    pub fn fixed_frames(&mut self, real_delta: f32) -> Vec<FrameTime> {
        if let Some(t) = self.fixed_time {
            return vec![FrameTime { dts: 0.0, tts: t }];
        }
        self.input_stale |= self.paused;
        if !self.pending_steps.is_empty() {
            // Up to MAX_SUBSTEPS queued steps per rendered frame — the same
            // clamp `pending_frames` uses. One advance at a time (all the
            // synchronous debug transport can deliver) is therefore exactly one
            // stepped frame, observable on its own; a `frames: n` batch
            // fast-forwards without one round trip and one render per step.
            let mut frames = Vec::new();
            while frames.len() < MAX_SUBSTEPS {
                let Some(step) = self.take_step() else { break };
                self.game_time += step;
                frames.push(FrameTime {
                    dts: step,
                    tts: self.game_time,
                });
            }
            self.started = true;
            return frames;
        }
        if self.pending_frames > 0 {
            // Catch-up: whole FIXED_DT sub-frames, at most MAX_SUBSTEPS per
            // rendered frame, so a long drag into the future animates over a
            // few frames instead of hitching one frame with a giant backlog.
            let k = self.pending_frames.min(MAX_SUBSTEPS as u32);
            self.pending_frames -= k;
            let mut frames = Vec::with_capacity(k as usize);
            for _ in 0..k {
                self.game_time += FIXED_DT;
                frames.push(FrameTime {
                    dts: FIXED_DT,
                    tts: self.game_time,
                });
            }
            self.started = true;
            return frames;
        }
        // Paused, nothing advances; paused before the first frame (a
        // `--paused` launch), the bootstrap below still runs once.
        if self.paused && self.started {
            return Vec::new();
        }
        let mut frames = Vec::new();
        if !self.paused {
            self.accumulator += real_delta;
            let max_backlog = FIXED_DT * MAX_SUBSTEPS as f32;
            if self.accumulator > max_backlog {
                self.accumulator = max_backlog;
            }
            while self.accumulator >= FIXED_DT {
                self.accumulator -= FIXED_DT;
                self.game_time += FIXED_DT;
                frames.push(FrameTime {
                    dts: FIXED_DT,
                    tts: self.game_time,
                });
            }
        }
        // First frame: run the body once even if under a whole step has
        // accumulated, so the model/physics settles before the first draw. A
        // zero-dt sub-frame advances nothing (the accumulator keeps its time for
        // the next frame) — it just guarantees `tick`/`physics` run frame one.
        if !self.started {
            self.started = true;
            if frames.is_empty() {
                frames.push(FrameTime {
                    dts: 0.0,
                    tts: self.game_time,
                });
            }
        }
        frames
    }

    /// The current game time (`tts`) for rendering / hot-reload / capture — the
    /// value after this frame's fixed steps, or the frozen `game_time` while
    /// paused, or the pinned constant under `--fixed-time`. The shell renders at
    /// this `tts` so the drawn pose reflects the settled sim.
    pub fn current_tts(&self) -> f32 {
        self.fixed_time.unwrap_or(self.game_time)
    }

    /// The presentation sub-step alpha in `[0, 1)`: how far this render frame
    /// sits between the last fixed step and the next (`accumulator / FIXED_DT`).
    /// `draw` interpolates its previous→current poses by it. Exactly 0 under
    /// `--fixed-time` and while paused — which covers stepping, scripted
    /// playback and scrubbing, all of which pause — so captures and
    /// time-travel draws never depend on wall-clock jitter.
    pub fn alpha(&self) -> f32 {
        if self.is_pinned() {
            return 0.0;
        }
        // The accumulator is drained below one step, so this is < 1.
        self.accumulator / FIXED_DT
    }

    /// Whether the scrubber/debug pause is engaged (Step also pauses).
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Who paused the clock, where the request said; `None` while it runs.
    pub fn paused_by(&self) -> Option<PausedBy> {
        self.paused_by.filter(|_| self.paused)
    }

    /// A project installed: failures counted before it (a pipelined snapshot
    /// may still carry one) were the old game's.
    pub fn seen_invariant_failures(&mut self, failures: u64) {
        self.invariant_failures = self.invariant_failures.max(failures);
    }

    /// Pause as the game opens (`--paused`).
    pub fn pause_at_start(&mut self) {
        self.pause();
        self.paused_by = Some(PausedBy::Start);
    }

    /// Pause on a new `invariant` failure: `failures` is the producer's count
    /// ([`crate::protocol::GameProducer::invariant_failures`]), so a model
    /// that stays broken after a resume doesn't pause again. A clock already
    /// pinned (paused, stepping, `--fixed-time`) is left as it is. The count
    /// only rises, so an older snapshot's can't pause.
    pub fn pause_on_invariant(&mut self, failures: u64) {
        if failures <= self.invariant_failures {
            return;
        }
        self.invariant_failures = failures;
        if !self.is_pinned() {
            self.pause();
            self.paused_by = Some(PausedBy::Invariant);
        }
    }

    /// Whether time is pinned by the deterministic `--fixed-time` mode rather
    /// than by the interactive pause transport.
    pub fn is_fixed_time(&self) -> bool {
        self.fixed_time.is_some()
    }

    /// Whether the clock is pinned this frame — paused OR fixed-time. The shells
    /// use this to freeze user input in deterministic/paused modes (matching the
    /// old `held_time.is_some()`).
    pub fn is_pinned(&self) -> bool {
        self.paused || self.fixed_time.is_some()
    }

    /// Toggle the pause state. Resuming continues from `game_time` (NOT wall
    /// clock) — this is what kills the pause→resume jump.
    pub fn toggle_pause(&mut self) {
        self.input_stale = true;
        self.paused = !self.paused;
        self.paused_by = None;
        self.pending_steps.clear();
        self.pending_frames = 0;
    }

    /// Engage the pause (idempotent), dropping any queued step. Used by the
    /// scrubber's seek/step controls, which park on a frame.
    pub fn pause(&mut self) {
        self.paused = true;
        self.pending_steps.clear();
        self.pending_frames = 0;
    }

    /// Return to live wall-clock accumulation, continuing from the current
    /// `game_time` (debug `POST /time` Resume).
    pub fn resume(&mut self) {
        self.input_stale = true;
        self.paused = false;
        self.paused_by = None;
        self.pending_steps.clear();
        self.pending_frames = 0;
    }

    /// Start a newly loaded game at its beginning while preserving an
    /// unconditional `--fixed-time` capture pin.
    pub fn restart(&mut self) {
        self.game_time = 0.0;
        self.accumulator = 0.0;
        self.paused = false;
        self.paused_by = None;
        self.pending_steps.clear();
        self.pending_frames = 0;
        self.started = false;
    }

    /// [`Self::restart`] for the same game started over (`POST /reset`): a
    /// paused clock stays paused, by whoever paused it, so the game waits for
    /// the agent's next step (after the first frame's zero-dt bootstrap).
    pub fn reset(&mut self) {
        let (paused, paused_by) = (self.paused, self.paused_by);
        self.restart();
        self.paused = paused;
        self.paused_by = paused_by;
    }

    /// Pause and queue a one-frame step of `dt` seconds (Step / debug Advance).
    pub fn step(&mut self, dt: f32) {
        self.step_n(dt, 1);
    }

    /// Pause and queue `count` steps of `dt` seconds each — [`Self::step`]'s
    /// batch form (debug `POST /time` `{"type":"advance","dts":d,"frames":n}`).
    ///
    /// Steps ACCUMULATE onto whatever is already queued, so `n` advances always
    /// run `n` model steps regardless of when they arrive relative to a frame.
    /// They drain at up to [`MAX_SUBSTEPS`] per rendered frame, so a batch
    /// fast-forwards instead of costing one rendered frame per step.
    ///
    /// A `--fixed-time` pin swallows the request (`count` is dropped, not
    /// queued): the pin is unconditional, so a queued step could never run, and
    /// a per-frame caller would otherwise grow the queue forever. Shells report
    /// that conflict to the operator at the transport, not here.
    pub fn step_n(&mut self, dt: f32, count: u32) {
        self.paused = true;
        if count == 0 || self.fixed_time.is_some() {
            return;
        }
        match self.pending_steps.back_mut() {
            Some((queued_dt, queued)) if *queued_dt == dt => {
                *queued = queued.saturating_add(count)
            }
            _ => self.pending_steps.push_back((dt, count)),
        }
    }

    /// Steps still queued from [`Self::step`] / [`Self::step_n`].
    pub fn pending_steps(&self) -> u32 {
        self.pending_steps
            .iter()
            .fold(0u32, |total, (_, count)| total.saturating_add(*count))
    }

    /// Pause and queue `n` whole FIXED-frame steps — the scrubber's
    /// drag-into-the-future catch-up. Consumed at most [`MAX_SUBSTEPS`] per
    /// rendered frame (see [`Self::fixed_frames`]), so long drags animate.
    /// Queuing again REPLACES the backlog (the newest drag wins) — including
    /// any debug `advance` steps still queued, which would otherwise run FIRST
    /// (they have priority in [`Self::fixed_frames`]) and overshoot the frame
    /// the drag selected.
    pub fn step_frames(&mut self, n: u32) {
        self.paused = true;
        self.pending_steps.clear();
        self.pending_frames = n;
    }

    /// Fixed-frame steps still queued from [`Self::step_frames`].
    pub fn pending_frames(&self) -> u32 {
        self.pending_frames
    }

    /// Debug `POST /time` Set: pin the clock to `tts` (pause + rebase).
    pub fn set(&mut self, tts: f32) {
        self.paused = true;
        self.pending_steps.clear();
        self.pending_frames = 0;
        self.game_time = tts;
    }

    /// Abort queued debug/fixed steps without rebasing time. The model and
    /// clock therefore remain aligned at the last step that actually landed.
    pub fn cancel_pending(&mut self) {
        self.paused = true;
        self.pending_steps.clear();
        self.pending_frames = 0;
    }

    /// Apply one debug `POST /time` command, shared by every shell that hosts
    /// the debug server so the contract cannot drift between them.
    ///
    /// `Err` is a CONFLICT, surfaced to the operator as `409`: under a
    /// `--fixed-time` pin no clock command can do anything, and answering `ok`
    /// to a no-op strands a stepping harness. The pin stays unconditional (the
    /// golden-capture path must not become network-dependent), so the fix is to
    /// relaunch without it.
    ///
    /// `by` is who asked (`POST /time`'s `by`): a command that pauses records
    /// it as the cause, replacing the last one.
    pub fn apply(
        &mut self,
        command: crate::debug_protocol::TimeCommand,
        by: Option<PausedBy>,
    ) -> Result<(), String> {
        use crate::debug_protocol::TimeCommand;
        if let Some(pinned) = self.fixed_time {
            return Err(format!(
                "the clock is pinned at tts = {pinned} by --fixed-time, which is an \
unconditional capture pin: /time cannot set, advance, or resume it. Relaunch without \
--fixed-time and POST {{\"type\":\"set\",\"tts\":{pinned}}} to start pinned at the same \
time, then advance from there."
            ));
        }
        match command {
            TimeCommand::Set { tts } => self.set(tts),
            TimeCommand::Advance { dts, frames } => {
                if !dts.is_finite() || dts <= 0.0 {
                    return Err(format!(
                        "advance dts must be a finite positive number, got {dts}"
                    ));
                }
                // Bounded so one request cannot park the clock for weeks: the
                // queue drains at MAX_SUBSTEPS per rendered frame, so the cap
                // is ~3.5 hours of stepping at 60fps. Refuse loudly rather
                // than accept a number we will not honor in any useful time.
                let queued = self.pending_steps();
                if queued.saturating_add(frames) > MAX_QUEUED_STEPS {
                    return Err(format!(
                        "advance would queue {frames} steps on top of {queued} already queued, \
past the {MAX_QUEUED_STEPS} step cap. Advance in smaller batches, or POST \
{{\"type\":\"set\",\"tts\":<t>}} to jump the clock instead of stepping to it."
                    ));
                }
                self.step_n(dts, frames)
            }
            TimeCommand::Cancel => self.cancel_pending(),
            TimeCommand::Resume => {
                self.resume();
                return Ok(());
            }
        }
        // The user's own pause is theirs. An agent's (its `step` on a game
        // already paused) or an unnamed one keeps the cause it found. No
        // request is the start or a failed invariant: those name nobody.
        self.paused_by = match by {
            Some(PausedBy::User) => by,
            Some(PausedBy::Start | PausedBy::Invariant) => self.paused_by,
            _ => self.paused_by.or(by),
        };
        Ok(())
    }

    /// Rebase the clock so play continues from `tts` — used when a time-travel
    /// branch resumes from a scrubbed frame's recorded time (docs/time-travel.md).
    pub fn rebase(&mut self, tts: f32) {
        self.game_time = tts;
        self.input_stale = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_goes_stale_over_a_pause_or_a_jump() {
        let mut clock = GameClock::new(None);
        clock.fixed_frames(FIXED_DT);
        assert!(!clock.take_input_stale(), "playing on keeps it");
        clock.pause();
        clock.fixed_frames(FIXED_DT);
        clock.resume();
        assert!(clock.take_input_stale(), "a pause");
        assert!(!clock.take_input_stale(), "once");
        clock.rebase(0.0);
        assert!(clock.take_input_stale(), "a rewind");
        clock.step_frames(3 * MAX_SUBSTEPS as u32);
        for _ in 0..3 {
            clock.fixed_frames(FIXED_DT);
            assert!(clock.take_input_stale(), "each batch of paused steps");
        }
    }

    #[test]
    fn step_frames_drains_in_fixed_chunks_and_holds() {
        let mut clock = GameClock::new(None);
        clock.step_frames(11);
        let a = clock.fixed_frames(0.0);
        assert_eq!(a.len(), MAX_SUBSTEPS, "first chunk capped at MAX_SUBSTEPS");
        assert!(a.iter().all(|f| (f.dts - FIXED_DT).abs() < 1e-6));
        let b = clock.fixed_frames(0.0);
        assert_eq!(b.len(), 11 - MAX_SUBSTEPS, "remainder drains next frame");
        assert!(clock.fixed_frames(0.0).is_empty(), "drained → holds paused");
        assert!(clock.is_paused());
        // Any pause-state transition clears the backlog.
        clock.step_frames(5);
        clock.toggle_pause();
        assert_eq!(clock.pending_frames(), 0);
    }

    #[test]
    fn restart_clears_live_history_but_preserves_fixed_time() {
        let mut clock = GameClock::new(None);
        let _ = clock.fixed_frames(0.25);
        clock.pause();
        clock.restart();
        assert!(!clock.is_paused());
        let first = clock.fixed_frames(0.0);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].dts, 0.0);
        assert_eq!(first[0].tts, 0.0);

        let mut fixed = GameClock::new(Some(3.0));
        fixed.restart();
        let pinned = fixed.fixed_frames(100.0);
        assert_eq!(pinned.len(), 1);
        assert_eq!(pinned[0].dts, 0.0);
        assert_eq!(pinned[0].tts, 3.0);
    }

    #[test]
    fn reset_starts_over_but_keeps_the_pause() {
        let mut clock = GameClock::new(None);
        let _ = clock.fixed_frames(0.0);
        clock
            .apply(crate::debug_protocol::TimeCommand::Advance { dts: 0.5, frames: 3 }, Some(PausedBy::Agent))
            .unwrap();
        let _ = clock.fixed_frames(0.0);
        assert!(clock.current_tts() > 0.0);
        clock.reset();
        assert_eq!(clock.current_tts(), 0.0);
        assert_eq!(clock.paused_by(), Some(PausedBy::Agent));
        // Paused, it runs only the first frame's zero-dt bootstrap.
        assert_eq!(clock.fixed_frames(1.0).iter().map(|f| f.dts).collect::<Vec<_>>(), vec![0.0]);
        assert!(clock.fixed_frames(1.0).is_empty());

        let mut live = GameClock::new(None);
        live.reset();
        assert!(!live.is_paused());
    }

    #[test]
    fn live_accumulates_real_delta() {
        let mut clock = GameClock::new(None);
        let a = clock.frame(0.1);
        assert_eq!(a.dts, 0.1);
        assert_eq!(a.tts, 0.1);
        let b = clock.frame(0.2);
        assert_eq!(b.dts, 0.2);
        assert!((b.tts - 0.3).abs() < 1e-6);
    }

    #[test]
    fn fixed_time_is_an_unconditional_pin() {
        let mut clock = GameClock::new(Some(2.0));
        assert!(clock.is_fixed_time());
        // Every frame is the constant, regardless of delta, pause, or step.
        assert_eq!(clock.frame(0.1).tts, 2.0);
        assert_eq!(clock.frame(0.1).dts, 0.0);
        clock.pause();
        clock.step(1.0 / 60.0);
        clock.rebase(9.0);
        let f = clock.frame(0.5);
        assert_eq!(f.tts, 2.0);
        assert_eq!(f.dts, 0.0);
    }

    #[test]
    fn a_new_invariant_failure_pauses_once() {
        use crate::debug_protocol::TimeCommand;
        let mut clock = GameClock::new(None);
        clock.pause_on_invariant(0);
        assert!(!clock.is_paused(), "no failure yet");
        clock.pause_on_invariant(1);
        assert_eq!((clock.is_paused(), clock.paused_by()), (true, Some(PausedBy::Invariant)));
        clock.apply(TimeCommand::Resume, None).unwrap();
        // The same failure, seen again on every later snapshot: still running.
        clock.pause_on_invariant(1);
        assert!(!clock.is_paused());
        clock.pause_on_invariant(2);
        assert_eq!(clock.paused_by(), Some(PausedBy::Invariant));
        // Already pinned: a failure while stepping changes nothing.
        let mut stepping = GameClock::new(None);
        stepping.apply(TimeCommand::Advance { dts: FIXED_DT, frames: 3 }, Some(PausedBy::Agent))
            .unwrap();
        stepping.pause_on_invariant(1);
        assert_eq!(stepping.pending_steps(), 3);
        assert_eq!(stepping.paused_by(), Some(PausedBy::Agent));
        let mut pinned = GameClock::new(Some(1.0));
        pinned.pause_on_invariant(1);
        assert!(!pinned.is_paused());
        // A project load sees the old game's count: its last snapshot can't
        // pause the new game.
        let mut loaded = GameClock::new(None);
        loaded.seen_invariant_failures(3);
        loaded.restart();
        loaded.pause_on_invariant(3);
        loaded.pause_on_invariant(2);
        assert!(!loaded.is_paused());
        loaded.pause_on_invariant(4);
        assert_eq!(loaded.paused_by(), Some(PausedBy::Invariant));
    }

    #[test]
    fn pause_then_resume_does_not_jump() {
        let mut clock = GameClock::new(None);
        // Advance to t = 1.0 while live.
        for _ in 0..10 {
            clock.frame(0.1);
        }
        assert!((clock.frame(0.0).tts - 1.0).abs() < 1e-6);
        clock.pause();
        // Wall clock keeps ticking while paused (large deltas), but tts freezes.
        for _ in 0..100 {
            let f = clock.frame(1.0);
            assert_eq!(f.dts, 0.0);
            assert!((f.tts - 1.0).abs() < 1e-6);
        }
        // On resume, tts continues from the freeze point, NOT wall-clock (which
        // advanced ~100s while paused).
        clock.toggle_pause();
        let f = clock.frame(0.1);
        assert_eq!(f.dts, 0.1);
        assert!((f.tts - 1.1).abs() < 1e-6, "resumed at {}", f.tts);
    }

    #[test]
    fn step_advances_one_frame_then_holds() {
        let mut clock = GameClock::new(None);
        clock.frame(0.5); // t = 0.5
        clock.step(1.0 / 60.0);
        let a = clock.frame(1.0); // real delta ignored — a single step
        assert!((a.dts - 1.0 / 60.0).abs() < 1e-6);
        assert!((a.tts - (0.5 + 1.0 / 60.0)).abs() < 1e-6);
        // ...then holds (paused) until the next control.
        let b = clock.frame(1.0);
        assert_eq!(b.dts, 0.0);
        assert!((b.tts - a.tts).abs() < 1e-6);
    }

    #[test]
    fn rebase_continues_from_the_branch_time() {
        let mut clock = GameClock::new(None);
        for _ in 0..50 {
            clock.frame(0.1); // t ≈ 5.0 (wall-clock "now")
        }
        // A time-travel branch resumes from an early recorded frame (tts ≈ 1.0).
        clock.rebase(1.0);
        let f = clock.frame(0.1);
        assert_eq!(f.dts, 0.1);
        assert!((f.tts - 1.1).abs() < 1e-6, "rebased play at {}", f.tts);
    }

    // --- fixed_frames (the fixed-timestep model loop) ---

    #[test]
    fn fixed_frames_bootstraps_the_first_live_frame() {
        let mut clock = GameClock::new(None);
        // First frame with less than one whole step of real time: without the
        // bootstrap this is EMPTY (so `draw` runs before physics reconciles);
        // with it, one zero-dt sub-frame runs the body once.
        let first = clock.fixed_frames(FIXED_DT * 0.3);
        assert_eq!(first.len(), 1, "first live frame must run the body once");
        assert_eq!(first[0].dts, 0.0, "bootstrap sub-frame advances nothing");
        // The carried 0.3 step is NOT consumed by the bootstrap: a later 0.8
        // still crosses a whole step.
        let next = clock.fixed_frames(FIXED_DT * 0.8);
        assert_eq!(next.len(), 1);
        // ...and the bootstrap is one-shot: a second sub-one-step frame is empty.
        let third = clock.fixed_frames(FIXED_DT * 0.1);
        assert!(third.is_empty(), "bootstrap fires only once");
    }

    #[test]
    fn fixed_frames_bootstrap_a_clock_paused_before_its_first_frame() {
        let mut clock = GameClock::new(None);
        clock.pause();
        let first = clock.fixed_frames(FIXED_DT * 5.0);
        assert_eq!(first.len(), 1, "the paused first frame still runs the body");
        assert_eq!((first[0].dts, first[0].tts), (0.0, 0.0));
        assert!(clock.fixed_frames(FIXED_DT * 5.0).is_empty(), "then it holds");
        assert_eq!(clock.current_tts(), 0.0);
        // Resuming plays on from frame 0, with no second bootstrap.
        clock.resume();
        let played = clock.fixed_frames(FIXED_DT * 1.5);
        assert_eq!(played.len(), 1);
        assert!((played[0].dts - FIXED_DT).abs() < 1e-6);
    }

    #[test]
    fn fixed_frames_emit_whole_steps_at_fixed_dt() {
        let mut clock = GameClock::new(None);
        // One render frame worth 2.5 fixed steps of real time → 2 steps emitted,
        // 0.5 * FIXED_DT carried.
        let frames = clock.fixed_frames(FIXED_DT * 2.5);
        assert_eq!(frames.len(), 2);
        assert!((frames[0].dts - FIXED_DT).abs() < 1e-6);
        assert!((frames[0].tts - FIXED_DT).abs() < 1e-6);
        assert!((frames[1].tts - 2.0 * FIXED_DT).abs() < 1e-6);
        // The carried 0.5 step + another 0.6 crosses one whole step next frame.
        let next = clock.fixed_frames(FIXED_DT * 0.6);
        assert_eq!(next.len(), 1);
        assert!((next[0].tts - 3.0 * FIXED_DT).abs() < 1e-6);
        assert!((clock.current_tts() - 3.0 * FIXED_DT).abs() < 1e-6);
    }

    #[test]
    fn fixed_frames_above_60fps_mostly_zero_then_one() {
        // At 144fps each render frame is ~0.4 of a fixed step: most frames emit
        // 0, and a step lands roughly every ~2.4 frames. Over many frames the
        // game time tracks wall-clock elapsed to within one fixed step.
        let mut clock = GameClock::new(None);
        let dt = 1.0 / 144.0;
        let mut total = 0usize;
        for _ in 0..144 {
            total += clock.fixed_frames(dt).len();
        }
        // ~1s of wall-clock → ~60 fixed steps.
        assert!((59..=61).contains(&total), "emitted {total} steps in 1s");
        // Game time tracks wall-clock to within a fixed step (plus f32 slop from
        // summing 144 deltas).
        assert!((clock.current_tts() - 1.0).abs() < 2.0 * FIXED_DT);
    }

    #[test]
    fn fixed_frames_below_60fps_catches_up_with_multiple_steps() {
        // At 30fps each render frame is 2 fixed steps → 2 emitted per frame.
        let mut clock = GameClock::new(None);
        let frames = clock.fixed_frames(1.0 / 30.0);
        assert_eq!(frames.len(), 2);
    }

    #[test]
    fn fixed_frames_clamps_the_backlog_after_a_stall() {
        // A 10s stall must not replay as 600 steps — capped at MAX_SUBSTEPS.
        let mut clock = GameClock::new(None);
        let frames = clock.fixed_frames(10.0);
        assert_eq!(frames.len(), MAX_SUBSTEPS);
    }

    #[test]
    fn fixed_frames_paused_emits_nothing_and_holds_tts() {
        let mut clock = GameClock::new(None);
        clock.fixed_frames(FIXED_DT * 3.0); // advance to 3 * FIXED_DT
        let held = clock.current_tts();
        clock.pause();
        for _ in 0..100 {
            assert!(clock.fixed_frames(1.0).is_empty());
        }
        // Paused: no steps, tts frozen — the shell renders the held pose.
        assert!((clock.current_tts() - held).abs() < 1e-6);
    }

    #[test]
    fn fixed_frames_fixed_time_is_a_single_pinned_step() {
        let mut clock = GameClock::new(Some(2.0));
        let frames = clock.fixed_frames(0.1);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].dts, 0.0);
        assert_eq!(frames[0].tts, 2.0);
        assert_eq!(clock.current_tts(), 2.0);
    }

    #[test]
    fn advances_accumulate_instead_of_collapsing() {
        // Two advances queued before ANY frame consumes them must run TWO
        // steps. With a single `pending_step` slot the second overwrote the
        // first and the pose between them was never sampled.
        let mut clock = GameClock::new(None);
        clock.step_n(FIXED_DT, 1);
        clock.step_n(FIXED_DT, 1);
        assert_eq!(clock.pending_steps(), 2);
        let frames = clock.fixed_frames(0.0);
        assert_eq!(frames.len(), 2, "both advances ran");
        assert!((clock.current_tts() - 2.0 * FIXED_DT).abs() < 1e-6);
        assert!(clock.fixed_frames(0.0).is_empty(), "then holds paused");
    }

    #[test]
    fn one_advance_is_exactly_one_stepped_frame() {
        // The property a stepping harness needs: post one advance, observe one
        // frame. Queue-and-drain must not run ahead of what was asked for.
        let mut clock = GameClock::new(None);
        for i in 1..=5 {
            clock.step_n(FIXED_DT, 1);
            let frames = clock.fixed_frames(0.0);
            assert_eq!(frames.len(), 1, "advance {i} stepped once");
            assert!((frames[0].dts - FIXED_DT).abs() < 1e-6);
            assert!(clock.fixed_frames(0.0).is_empty(), "and holds after {i}");
        }
    }

    #[test]
    fn a_batch_advance_runs_every_step_capped_per_rendered_frame() {
        let mut clock = GameClock::new(None);
        clock.step_n(FIXED_DT, 20);
        assert_eq!(clock.pending_steps(), 20);
        let a = clock.fixed_frames(0.0);
        assert_eq!(a.len(), MAX_SUBSTEPS, "capped like the scrubber catch-up");
        let b = clock.fixed_frames(0.0);
        assert_eq!(b.len(), MAX_SUBSTEPS);
        let c = clock.fixed_frames(0.0);
        assert_eq!(c.len(), 20 - 2 * MAX_SUBSTEPS, "remainder drains");
        assert!(clock.fixed_frames(0.0).is_empty());
        // Every requested step ran, in order, at the requested dt.
        assert!((clock.current_tts() - 20.0 * FIXED_DT).abs() < 1e-5);
        // A zero-frame batch queues nothing (it still parks the clock).
        clock.step_n(FIXED_DT, 0);
        assert_eq!(clock.pending_steps(), 0);
        assert!(clock.is_paused());
    }

    #[test]
    fn queued_steps_keep_heterogeneous_dts_in_order() {
        let mut clock = GameClock::new(None);
        clock.step_n(0.5, 1);
        clock.step_n(0.25, 2);
        clock.step_n(0.5, 1);
        let frames = clock.fixed_frames(0.0);
        let dts: Vec<f32> = frames.iter().map(|f| f.dts).collect();
        assert_eq!(dts, vec![0.5, 0.25, 0.25, 0.5]);
        assert!((clock.current_tts() - 1.5).abs() < 1e-6);
    }

    #[test]
    fn the_legacy_frame_path_consumes_one_queued_step_per_call() {
        let mut clock = GameClock::new(None);
        clock.step_n(0.25, 3);
        for i in 1..=3 {
            let f = clock.frame(1.0);
            assert!((f.dts - 0.25).abs() < 1e-6, "call {i} stepped");
        }
        assert_eq!(clock.frame(1.0).dts, 0.0, "drained → holds paused");
    }

    #[test]
    fn a_pause_transition_drops_every_queued_step() {
        for (name, transition) in [
            ("pause", GameClock::pause as fn(&mut GameClock)),
            ("resume", GameClock::resume),
            ("toggle", GameClock::toggle_pause),
            ("restart", GameClock::restart),
        ] {
            let mut clock = GameClock::new(None);
            clock.step_n(FIXED_DT, 40);
            transition(&mut clock);
            assert_eq!(clock.pending_steps(), 0, "{name} cleared the queue");
        }
        let mut clock = GameClock::new(None);
        clock.step_n(FIXED_DT, 40);
        clock.set(4.0);
        assert_eq!(clock.pending_steps(), 0, "set cleared the queue");

        // A scrubber drag supersedes a debug batch: queued steps have priority
        // in fixed_frames, so keeping them would overshoot the dragged-to frame.
        let mut clock = GameClock::new(None);
        clock.step_n(FIXED_DT, 40);
        clock.step_frames(3);
        assert_eq!(clock.pending_steps(), 0, "the drag dropped the batch");
        assert_eq!(clock.pending_frames(), 3);
    }

    #[test]
    fn fixed_time_swallows_queued_steps_rather_than_hoarding_them() {
        // The pin is unconditional, so a queued step could never run. Dropping
        // it keeps a per-frame `step` caller (the --input-script driver) from
        // growing the queue forever under `--fixed-time`.
        let mut clock = GameClock::new(Some(2.0));
        for _ in 0..1000 {
            clock.step_n(FIXED_DT, 8);
            let frames = clock.fixed_frames(0.016);
            assert_eq!(frames.len(), 1);
            assert_eq!(frames[0].tts, 2.0);
            assert_eq!(frames[0].dts, 0.0);
        }
        assert_eq!(clock.pending_steps(), 0);
        assert_eq!(clock.current_tts(), 2.0);
    }

    #[test]
    fn apply_refuses_every_time_command_under_a_fixed_time_pin() {
        use crate::debug_protocol::TimeCommand;
        // Silently accepting these was the bug: the clock cannot move, but the
        // pinned path still emits a frame each iteration, so even a harness
        // waiting for /state.frame to increment saw a FALSE success.
        let mut pinned = GameClock::new(Some(1.5));
        for command in [
            TimeCommand::Advance {
                dts: FIXED_DT,
                frames: 1,
            },
            TimeCommand::Set { tts: 9.0 },
            TimeCommand::Cancel,
            TimeCommand::Resume,
        ] {
            let error = pinned.apply(command, None).expect_err("must be a conflict");
            assert!(error.contains("--fixed-time"), "teaching message: {error}");
            assert!(error.contains("1.5"), "names the pinned time: {error}");
        }
        assert_eq!(pinned.current_tts(), 1.5, "the pin never moved");

        // Live, the same commands apply.
        let mut clock = GameClock::new(None);
        assert!(clock
            .apply(TimeCommand::Advance {
                dts: FIXED_DT,
                frames: 3
            }, None)
            .is_ok());
        assert_eq!(clock.pending_steps(), 3);
        assert!(clock.apply(TimeCommand::Set { tts: 4.0 }, None).is_ok());
        assert_eq!(clock.pending_steps(), 0, "set drops the queue");
        assert_eq!(clock.current_tts(), 4.0);
        assert!(clock.apply(TimeCommand::Resume, None).is_ok());
        assert!(!clock.is_paused());
    }

    #[test]
    fn cancel_drops_queued_steps_without_rebasing_landed_time() {
        use crate::debug_protocol::TimeCommand;
        let mut clock = GameClock::new(None);
        clock.step_n(FIXED_DT, 20);
        let landed = clock.fixed_frames(0.0);
        assert_eq!(landed.len(), MAX_SUBSTEPS);
        let landed_tts = clock.current_tts();
        assert!(clock.pending_steps() > 0);

        clock.apply(TimeCommand::Cancel, None).unwrap();
        assert_eq!(clock.pending_steps(), 0);
        assert_eq!(clock.current_tts(), landed_tts);
        assert!(clock.is_paused());
    }

    #[test]
    fn apply_refuses_a_batch_past_the_queue_cap() {
        use crate::debug_protocol::TimeCommand;
        let mut clock = GameClock::new(None);
        let over = TimeCommand::Advance {
            dts: FIXED_DT,
            frames: MAX_QUEUED_STEPS + 1,
        };
        let error = clock.apply(over, None).expect_err("past the cap");
        assert!(error.contains("cap"), "teaching message: {error}");
        assert_eq!(clock.pending_steps(), 0, "nothing was queued");

        // At the cap is fine; one more on top is not (the cap counts what is
        // ALREADY queued, so a caller cannot walk past it in small batches).
        assert!(clock
            .apply(TimeCommand::Advance {
                dts: FIXED_DT,
                frames: MAX_QUEUED_STEPS
            }, None)
            .is_ok());
        assert_eq!(clock.pending_steps(), MAX_QUEUED_STEPS);
        assert!(clock
            .apply(TimeCommand::Advance {
                dts: FIXED_DT,
                frames: 1
            }, None)
            .is_err());
        assert_eq!(clock.pending_steps(), MAX_QUEUED_STEPS);
    }

    #[test]
    fn apply_refuses_non_positive_or_non_finite_advance_time() {
        use crate::debug_protocol::TimeCommand;
        let mut clock = GameClock::new(None);
        for dts in [0.0, -FIXED_DT, f32::INFINITY, f32::NAN] {
            let error = clock
                .apply(TimeCommand::Advance { dts, frames: 1 }, None)
                .expect_err("invalid dts must not reach the queue");
            assert!(error.contains("finite positive"), "{error}");
            assert_eq!(clock.pending_steps(), 0);
            assert_eq!(clock.current_tts(), 0.0);
        }
    }

    #[test]
    fn fixed_frames_step_advances_one_then_holds() {
        let mut clock = GameClock::new(None);
        clock.fixed_frames(FIXED_DT); // t = FIXED_DT
        clock.step(1.0 / 60.0);
        let a = clock.fixed_frames(1.0); // real delta ignored — one step
        assert_eq!(a.len(), 1);
        assert!((a[0].dts - 1.0 / 60.0).abs() < 1e-6);
        // ...then holds (paused).
        assert!(clock.fixed_frames(1.0).is_empty());
    }

    /// The `(steps, alpha)` trace of a live clock fed `deltas`.
    fn alpha_trace(deltas: &[f32]) -> Vec<(usize, f32)> {
        let mut clock = GameClock::new(None);
        deltas
            .iter()
            .map(|&dt| (clock.fixed_frames(dt).len(), clock.alpha()))
            .collect()
    }

    #[test]
    fn alpha_stays_in_unit_interval_across_display_rates() {
        // 120/90/30 Hz displays, a jittery mix, and a stall past the
        // MAX_SUBSTEPS clamp (catch-up).
        let jitter: Vec<f32> = (0..500).map(|i| 0.004 + (i % 7) as f32 * 0.003).collect();
        let runs: [Vec<f32>; 5] = [
            vec![1.0 / 120.0; 500],
            vec![1.0 / 90.0; 500],
            vec![1.0 / 30.0; 500],
            jitter,
            vec![1.0 / 120.0, 0.5, 1.0 / 120.0, 1.0 / 30.0, 0.0],
        ];
        for deltas in &runs {
            for (steps, alpha) in alpha_trace(deltas) {
                assert!((0.0..1.0).contains(&alpha), "alpha {alpha} out of [0,1)");
                assert!(steps <= MAX_SUBSTEPS);
            }
        }
        // 120 Hz alternates half-way and on-step frames; 90 Hz walks thirds.
        let at_120 = alpha_trace(&[1.0 / 120.0; 4]);
        assert!((at_120[0].1 - 0.5).abs() < 1e-4, "{at_120:?}");
        assert!(at_120.iter().any(|&(steps, _)| steps == 0), "some frames run no step");
        assert!(at_120.iter().any(|&(_, a)| a > 0.25), "and draw between steps");
        let at_90 = alpha_trace(&[1.0 / 90.0; 3]);
        assert!((at_90[0].1 - 2.0 / 3.0).abs() < 1e-4, "{at_90:?}");
        assert!((at_90[1].1 - 1.0 / 3.0).abs() < 1e-4, "{at_90:?}");
    }

    #[test]
    fn alpha_is_deterministic_for_a_delta_sequence() {
        let deltas: Vec<f32> = (0..300).map(|i| 1.0 / 120.0 + (i % 5) as f32 * 1e-3).collect();
        let a = alpha_trace(&deltas);
        let b = alpha_trace(&deltas);
        assert!(a
            .iter()
            .zip(&b)
            .all(|(x, y)| x.0 == y.0 && x.1.to_bits() == y.1.to_bits()));
    }

    #[test]
    fn alpha_is_zero_when_pinned_paused_or_stepped() {
        let mut fixed = GameClock::new(Some(2.0));
        fixed.fixed_frames(1.0 / 120.0);
        assert_eq!(fixed.alpha(), 0.0);

        let mut clock = GameClock::new(None);
        clock.fixed_frames(1.0 / 120.0);
        assert!(clock.alpha() > 0.0, "live mid-step frame");
        clock.pause();
        clock.fixed_frames(1.0 / 120.0);
        assert_eq!(clock.alpha(), 0.0, "paused (scrubbing)");
        clock.step(FIXED_DT);
        clock.fixed_frames(1.0 / 120.0);
        assert_eq!(clock.alpha(), 0.0, "stepped (scripted / debug advance)");
        clock.step_frames(3);
        clock.fixed_frames(1.0 / 120.0);
        assert_eq!(clock.alpha(), 0.0, "scrubber catch-up");
        // Resuming picks the live remainder back up.
        clock.resume();
        clock.fixed_frames(0.0);
        assert!(clock.alpha() > 0.0);
    }

    #[test]
    fn a_pause_remembers_who_asked_until_the_clock_runs() {
        use crate::debug_protocol::TimeCommand;
        let advance = TimeCommand::Advance {
            dts: FIXED_DT,
            frames: 1,
        };
        let mut clock = GameClock::new(None);
        assert_eq!(clock.paused_by(), None);
        for command in [advance, TimeCommand::Set { tts: 1.0 }, TimeCommand::Cancel] {
            clock.apply(command, Some(PausedBy::Agent)).unwrap();
            assert_eq!(clock.paused_by(), Some(PausedBy::Agent), "{command:?}");
            clock.apply(TimeCommand::Resume, Some(PausedBy::Agent)).unwrap();
            assert_eq!(clock.paused_by(), None, "resumed after {command:?}");
        }
        // The user's pause takes an agent's over; an agent's step on a game
        // the user paused, or a request without `by`, leaves it the user's.
        clock.apply(advance, Some(PausedBy::Agent)).unwrap();
        clock.apply(advance, Some(PausedBy::User)).unwrap();
        assert_eq!(clock.paused_by(), Some(PausedBy::User));
        clock.apply(advance, Some(PausedBy::Agent)).unwrap();
        clock.apply(TimeCommand::Cancel, None).unwrap();
        assert_eq!((clock.is_paused(), clock.paused_by()), (true, Some(PausedBy::User)));
        clock.resume();
        // Without `by` from running, or claiming to be the start or a failed
        // invariant: paused, no cause.
        for by in [None, Some(PausedBy::Start), Some(PausedBy::Invariant)] {
            clock.apply(advance, by).unwrap();
            assert_eq!((clock.is_paused(), clock.paused_by()), (true, None));
            clock.resume();
        }
        clock.apply(advance, None).unwrap();
        clock.resume();
        // The shell's own pause (a seek) keeps the cause it found.
        clock.apply(advance, Some(PausedBy::Agent)).unwrap();
        clock.pause();
        clock.step_frames(2);
        assert_eq!(clock.paused_by(), Some(PausedBy::Agent));
        // Whatever runs the clock again forgets it.
        for run in [GameClock::resume as fn(&mut GameClock), GameClock::toggle_pause, GameClock::restart] {
            clock.apply(advance, Some(PausedBy::Agent)).unwrap();
            run(&mut clock);
            assert_eq!((clock.is_paused(), clock.paused_by()), (false, None));
        }
        // The shell's own pause from running names no cause.
        clock.toggle_pause();
        assert_eq!((clock.is_paused(), clock.paused_by()), (true, None));
        // A refused command changes nothing.
        let mut pinned = GameClock::new(Some(1.0));
        assert!(pinned.apply(advance, Some(PausedBy::Agent)).is_err());
        assert_eq!(pinned.paused_by(), None);
    }

    #[test]
    fn a_clock_paused_as_the_game_opens_says_so() {
        let mut clock = GameClock::new(None);
        clock.pause_at_start();
        assert_eq!((clock.is_paused(), clock.paused_by()), (true, Some(PausedBy::Start)));
        // An agent stepping it does not make the pause the agent's.
        let step = crate::debug_protocol::TimeCommand::Advance {
            dts: FIXED_DT,
            frames: 1,
        };
        clock.apply(step, Some(PausedBy::Agent)).unwrap();
        assert_eq!(clock.paused_by(), Some(PausedBy::Start));
        clock.resume();
        assert_eq!(clock.paused_by(), None);
    }
}
