//! A program's step errors: the runtime errors its entry points raise as it
//! steps, kept for `GET /state.errors`, `reload.last.first_step_ok` and the
//! shells' error card, plus the gate that keeps a repeating error from
//! flooding the log. Pure: the producer's [`crate::functor_lang_producer::Reporter`]
//! feeds it, and the caller supplies the clock.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::link_overlay::{Line, BODY, HEADING, PINK, WHITE};
use crate::overlay_font;
use crate::timetravel::DEFAULT_HISTORY_FRAMES;

/// Distinct errors `/state.errors.last` keeps.
pub const KEPT: usize = 5;

/// A repeating log line prints once, then its count at most this often.
pub const LOG_EVERY_MS: f64 = 10_000.0;

/// Distinct lines the log gate remembers before starting over.
const GATE_LINES: usize = 64;

/// `/state.errors` (v55).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct StepErrors {
    /// Errors raised since the program loaded, repeats included. A reload or
    /// load starts over.
    pub count: u64,
    /// The latest step (its draw included), or anything since, raised
    /// one: the game is not stepping, whatever `frame` and `stages` say.
    /// After a seek or rewind, the step shown did, or redrawing it.
    pub failing: bool,
    /// The most recently raised distinct errors (at most [`KEPT`]), in the
    /// order first raised.
    pub last: Vec<StepError>,
}

/// One distinct error in [`StepErrors::last`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct StepError {
    /// What raised it: an entry point (`tick`, `draw`, `sampledInput`, …), a
    /// handler (`http response`, `ui event tagger`, …) or `effects`.
    pub entry: String,
    /// `path:line:col`; empty when unknown (an effect drain's report).
    pub at: String,
    /// As last raised: it can name values that differ each time.
    pub message: String,
    /// `/state.frame` of the step that last raised it.
    pub frame: u64,
    /// Times raised.
    pub count: u64,
}

/// `draw at game.fun:3:7: …`
impl std::fmt::Display for StepError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}: {}", self.place(), self.message)
    }
}

impl StepError {
    /// The same error raised again, whenever: from the same place, since a
    /// message can name values that change each frame. With no place, the
    /// same message.
    fn is(&self, entry: &str, at: &str, message: &str) -> bool {
        self.entry == entry && self.at == at && (!at.is_empty() || self.message == message)
    }

    /// What raised it, and where when known: `draw at game.fun:3:7`.
    fn place(&self) -> String {
        match self.at.as_str() {
            "" => self.entry.clone(),
            at => format!("{} at {at}", self.entry),
        }
    }
}

/// The running program's step errors.
#[derive(Default)]
pub struct ErrorLog {
    count: u64,
    kept: Vec<StepError>,
    /// When each of `kept` was last raised, as a `count`: recency that a
    /// rewind's smaller frames can't reorder.
    raised: Vec<u64>,
    /// Errors raised since the latest step began (its draw included).
    this_step: u64,
    /// Errors raised between steps (input hooks, arrivals): the next step's.
    between: u64,
    /// The first of `this_step`'s errors, and of `between`'s.
    first: Option<StepError>,
    first_between: Option<StepError>,
    /// Errors no step has: from hooks read on demand ([`Self::record_aside`])
    /// and input a seek discarded.
    aside: u64,
    steps: u64,
    /// A step is running: begun, not yet ended.
    stepping: bool,
    first_step_ok: Option<bool>,
    /// `/state.frame` of the latest step.
    frame: u64,
    /// The error that began the current failing run: what the card shows.
    run: Option<StepError>,
    /// The step before the latest raised one, so the latest's errors carry
    /// its run on.
    prev_failed: bool,
    /// The recorded steps that failed before their draw, oldest first, for a
    /// seek back: it redraws, but runs nothing else again.
    failed: Vec<FailedRun>,
    /// The program came from a file watch or a load, which no pushed
    /// reload's outcome describes.
    untracked: bool,
    /// What its hot reload added to the kept model from its `init`.
    filled: functor_lang::FillReport,
}

/// Consecutive recorded steps `from..=to` that failed with one `error`, its
/// message as the first of them raised it.
struct FailedRun {
    from: u64,
    to: u64,
    error: StepError,
}

impl ErrorLog {
    /// A new program: nothing raised, no step run. The frame stamp carries on.
    pub fn reset(&mut self) {
        *self = ErrorLog { frame: self.frame, ..ErrorLog::default() };
    }

    /// A step begins; it will be `/state.frame` `frame`. Everything raised
    /// until it ends is this step's, and so is its draw.
    pub fn begin_step(&mut self, frame: u64) {
        self.first_step_ok = self.first_step_ok();
        self.steps += 1;
        self.stepping = true;
        self.prev_failed = self.failing();
        self.this_step = std::mem::take(&mut self.between);
        self.first = self.first_between.take();
        self.frame = frame;
    }

    /// Whether an error raised now, other than by drawing, is the latest
    /// step's rather than the next one's.
    pub fn stepping(&self) -> bool {
        self.stepping
    }

    /// The step begun is done, its draw still to come. `recorded` as its
    /// frame, unless its `dt` was zero.
    pub fn end_step(&mut self, recorded: bool) {
        self.stepping = false;
        if !recorded {
            return;
        }
        let frame = self.frame;
        let oldest = frame.saturating_sub(DEFAULT_HISTORY_FRAMES as u64);
        // Recorded again after a rewind or a branch: what followed is gone.
        self.failed.retain(|run| run.from < frame && run.to > oldest);
        if let Some(run) = self.failed.last_mut() {
            run.to = run.to.min(frame.saturating_sub(1));
        }
        let Some(error) = &self.first else { return };
        match self.failed.last_mut() {
            Some(run) if run.to + 1 == frame && run.error.is(&error.entry, &error.at, &error.message) => {
                run.to = frame;
            }
            _ => self.failed.push(FailedRun { from: frame, to: frame, error: error.clone() }),
        }
    }

    /// A seek or rewind shows `frame`: it fails if its step did before
    /// drawing, or if redrawing it does.
    pub fn show_frame(&mut self, frame: u64) {
        self.first_step_ok = self.first_step_ok();
        // Input it discarded reaches no step.
        self.aside += std::mem::take(&mut self.between);
        self.first_between = None;
        let failed = self.failed.iter().find(|run| (run.from..=run.to).contains(&frame));
        self.run = failed.map(|run| run.error.clone());
        self.this_step = self.run.is_some().into();
        self.prev_failed = false;
        self.frame = frame;
    }

    pub fn record(&mut self, entry: &str, at: &str, message: &str) {
        let starts_run = self.this_step == 0 && !self.prev_failed;
        self.this_step += 1;
        let i = self.keep(entry, at, message);
        self.first.get_or_insert_with(|| self.kept[i].clone());
        self.start_run(i, starts_run);
    }

    /// [`Self::record`] for a hook read on demand (`pointingAt`, for a
    /// `/state` read or a voice capsule), stamped with `frame`, the frame
    /// shown: kept and counted, but no step's, so reading never fails one.
    pub fn record_aside(&mut self, entry: &str, at: &str, message: &str, frame: u64) {
        self.aside += 1;
        let stamp = std::mem::replace(&mut self.frame, frame);
        self.keep(entry, at, message);
        self.frame = stamp;
    }

    /// [`Self::record`] for an error raised between steps: it
    /// counts toward the next step too, so the step after it still fails.
    pub fn record_between(&mut self, entry: &str, at: &str, message: &str) {
        // The latest step has run by now: clean, this begins a run.
        let starts_run = !self.failing();
        self.between += 1;
        let i = self.keep(entry, at, message);
        self.first_between.get_or_insert_with(|| self.kept[i].clone());
        self.start_run(i, starts_run);
    }

    /// Keep `kept[i]` as what the card shows, if it begins a failing run.
    fn start_run(&mut self, i: usize, starts_run: bool) {
        if starts_run || self.run.is_none() {
            self.run = Some(self.kept[i].clone());
        }
    }

    /// Count the error and keep it in [`Self::kept`]; its index there.
    fn keep(&mut self, entry: &str, at: &str, message: &str) -> usize {
        let frame = self.frame;
        self.count += 1;
        let i = match self.kept.iter().position(|e| e.is(entry, at, message)) {
            Some(i) => {
                self.kept[i].message = message.to_string();
                self.kept[i].frame = frame;
                self.kept[i].count += 1;
                i
            }
            None => {
                if self.kept.len() == KEPT {
                    // Evict the least recently raised.
                    let stalest = (0..KEPT).min_by_key(|&i| self.raised[i]).unwrap_or(0);
                    self.kept.remove(stalest);
                    self.raised.remove(stalest);
                }
                self.kept.push(StepError {
                    entry: entry.to_string(),
                    at: at.to_string(),
                    message: message.to_string(),
                    frame,
                    count: 1,
                });
                self.raised.push(0);
                self.kept.len() - 1
            }
        };
        self.raised[i] = self.count;
        i
    }

    /// The latest step (its draw included), or anything since, raised
    /// an error; after a seek or rewind, the step shown or its redraw did.
    pub fn failing(&self) -> bool {
        self.this_step > 0 || self.between > 0
    }

    /// While failing, the error that began it.
    pub fn failing_error(&self) -> Option<&StepError> {
        self.run.as_ref().filter(|_| self.failing())
    }

    /// Whether the program's first step (with any draw before or after it)
    /// ran without an error; `None` until it has run.
    pub fn first_step_ok(&self) -> Option<bool> {
        // An input error since is the next step's; an aside error no step's.
        self.first_step_ok.or_else(|| (self.steps == 1).then_some(self.count == self.between + self.aside))
    }

    /// The running program came from a file watch or a load, not a push.
    pub fn note_untracked(&mut self) {
        self.untracked = true;
    }

    /// [`Self::first_step_ok`] for a program a push installed: `None` once a
    /// file watch or a load has replaced it, so `reload.last` never claims
    /// another program's first step.
    pub fn pushed_first_step_ok(&self) -> Option<bool> {
        self.first_step_ok().filter(|_| !self.untracked)
    }

    /// The program's hot reload filled the kept model.
    pub fn note_filled(&mut self, report: functor_lang::FillReport) {
        self.filled = report;
    }

    /// The fill, for the reload's status line: empty, or
    /// `` ; filled `eyeY` from the new `init` `` and the fields it couldn't.
    pub fn filled_status(&self) -> String {
        let functor_lang::FillReport { added, conflicts } = &self.filled;
        let mut status = String::new();
        if !added.is_empty() {
            status = format!("; filled `{}` from the new `init`", added.join("`, `"));
        }
        if !conflicts.is_empty() {
            status += &format!("; {}: if the game fails, `POST /reset` or a restart starts over", conflicts.join(", "));
        }
        status
    }

    /// The fields a pushed reload filled, under [`Self::pushed_first_step_ok`]'s
    /// rule; `None` for none.
    pub fn pushed_filled(&self) -> Option<Vec<String>> {
        let added = &self.filled.added;
        (!added.is_empty() && !self.untracked).then(|| added.clone())
    }

    pub fn state(&self) -> StepErrors {
        StepErrors { count: self.count, failing: self.failing(), last: self.kept.clone() }
    }
}

/// Rate-limits repeating log lines: a line prints the first time, then at
/// most once per [`LOG_EVERY_MS`] with how often it repeated meanwhile.
#[derive(Default)]
pub struct LogGate {
    seen: HashMap<String, Seen>,
}

struct Seen {
    since_ms: f64,
    repeats: u64,
}

impl LogGate {
    pub fn reset(&mut self) {
        self.seen.clear();
    }

    /// What to print for `line` at `now_ms`, if anything. Lines with one
    /// `key` repeat each other.
    pub fn admit(&mut self, key: &str, line: &str, now_ms: f64) -> Option<String> {
        let Some(seen) = self.seen.get_mut(key) else {
            if self.seen.len() >= GATE_LINES {
                self.seen.clear();
            }
            self.seen.insert(key.to_string(), Seen { since_ms: now_ms, repeats: 0 });
            return Some(line.to_string());
        };
        let elapsed = now_ms - seen.since_ms;
        if elapsed < LOG_EVERY_MS {
            seen.repeats += 1;
            return None;
        }
        let out = match seen.repeats {
            0 => line.to_string(),
            n => format!("{line} ({n} more in {:.0} s)", elapsed / 1000.0),
        };
        *seen = Seen { since_ms: now_ms, repeats: 0 };
        Some(out)
    }
}

/// A line's width in metres on the error card, and the message's most lines.
const WRAP: f32 = 0.5;
const WRAP_LINES: usize = 4;

/// The error card's lines: `GAME ERROR`, where, and the message.
pub fn lines(error: &StepError) -> Vec<Line> {
    let body = |text: &str, lines| {
        overlay_font::wrap(text, BODY, WRAP, lines)
            .into_iter()
            .map(|text| Line { text, size: BODY, color: WHITE })
            .collect::<Vec<_>>()
    };
    std::iter::once(Line { text: "GAME ERROR".to_string(), size: HEADING, color: PINK })
        .chain(body(&error.place(), 2))
        .chain(body(&error.message, WRAP_LINES))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_shown_fails_if_its_step_or_redraw_does() {
        let mut log = ErrorLog::default();
        // Input discarded before the first step isn't the first step's.
        log.record_between("input", "game.fun:5:1", "no key");
        log.show_frame(0);
        assert!(!log.failing());
        log.begin_step(1);
        assert_eq!(log.first_step_ok(), Some(true));

        // `tick` fails from 8 on.
        for frame in 2..=9 {
            log.begin_step(frame);
            if frame >= 8 {
                log.record("tick", "game.fun:3:5", "no field");
            }
            log.end_step(true);
        }
        assert_eq!(log.failed.len(), 1, "one run");
        log.show_frame(4);
        assert_eq!(log.failing_error(), None);
        log.record("draw", "game.fun:9:1", "no field");
        let error = log.failing_error().unwrap();
        assert_eq!((error.entry.as_str(), error.frame), ("draw", 4), "the frame shown");
        // Back at any step whose `tick` failed, it still did.
        for frame in [9, 8] {
            log.show_frame(frame);
            assert_eq!(log.failing_error().unwrap().entry, "tick");
        }
        log.show_frame(7);
        assert_eq!(log.failing_error(), None);
        // A step played on from an earlier frame starts clean, and errors
        // raised later, while paused, aren't its.
        log.show_frame(4);
        log.begin_step(5);
        log.end_step(true);
        log.record("draw", "game.fun:9:1", "no field");
        assert!(log.failing());
        log.show_frame(5);
        assert!(!log.failing());
        // The steps it replaced are gone, and so are their errors.
        log.show_frame(8);
        assert!(!log.failing());
        // A step that only follows a failing one shows its own error.
        log.begin_step(6);
        log.record("tick", "game.fun:3:5", "no field");
        log.end_step(true);
        log.begin_step(7);
        log.end_step(true);
        log.show_frame(7);
        log.record("draw", "game.fun:9:1", "no field");
        assert_eq!(log.failing_error().unwrap().entry, "draw");
        // As does one that fails in another hook.
        log.begin_step(8);
        log.record("sampledInput", "game.fun:4:1", "no pad");
        log.end_step(true);
        log.show_frame(8);
        assert_eq!(log.failing_error().unwrap().entry, "sampledInput");
        // Past the recorded window, a run is dropped.
        log.begin_step(8 + DEFAULT_HISTORY_FRAMES as u64);
        log.end_step(true);
        assert!(log.failed.is_empty());
        assert_eq!(log.first_step_ok(), Some(true));
    }

    #[test]
    fn failing_follows_the_latest_step() {
        let mut log = ErrorLog::default();
        log.begin_step(1);
        assert!(!log.failing());
        log.record("tick", "game.fun:3:5", "record has no field `scroll`");
        assert!(log.failing(), "the latest step raised one");
        log.begin_step(2);
        log.record("tick", "game.fun:3:5", "record has no field `scroll`");
        log.record("draw", "game.fun:9:1", "record has no field `scroll`");
        assert!(log.failing());
        log.begin_step(3);
        assert!(!log.failing(), "one clean step clears it");
        assert_eq!(log.failing_error(), None);

        let state = log.state();
        assert_eq!(state.count, 3);
        let tick = &state.last[0];
        assert_eq!((tick.entry.as_str(), tick.frame, tick.count), ("tick", 2, 2));
        assert_eq!((state.last[1].entry.as_str(), state.last[1].frame), ("draw", 2));
    }

    #[test]
    fn an_input_error_between_steps_fails_the_next() {
        let mut log = ErrorLog::default();
        log.begin_step(1);
        log.record_between("input", "game.fun:4:1", "bad key");
        assert!(log.failing());
        log.begin_step(2);
        assert!(log.failing(), "the step it fed");
        assert_eq!(log.failing_error().unwrap().entry, "input");
        log.begin_step(3);
        assert!(!log.failing());

        // After a failing step and a clean one, an input error begins its own run.
        log.record("tick", "game.fun:2:1", "old");
        log.begin_step(4);
        log.record_between("input", "game.fun:4:1", "bad key");
        assert_eq!(log.failing_error().unwrap().entry, "input");

        // One between the first step and the second is the second's.
        log.reset();
        log.begin_step(5);
        log.record_between("input", "game.fun:4:1", "bad key");
        assert_eq!(log.first_step_ok(), Some(true));
        log.begin_step(6);
        assert_eq!(log.first_step_ok(), Some(true));
    }

    #[test]
    fn the_card_shows_what_began_the_run() {
        let mut log = ErrorLog::default();
        log.begin_step(1);
        log.record("sampledInput", "game.fun:1:1", "a");
        log.record("tick", "game.fun:2:1", "b");
        log.begin_step(2);
        log.record("tick", "game.fun:2:1", "b");
        assert_eq!(log.failing_error().unwrap().entry, "sampledInput");
        log.begin_step(3);
        log.begin_step(4);
        log.record("draw", "game.fun:3:1", "c");
        assert_eq!(log.failing_error().unwrap().entry, "draw", "a new run");
    }

    #[test]
    fn keeps_the_most_recently_raised() {
        let mut log = ErrorLog::default();
        for i in 0..=KEPT as u64 {
            log.begin_step(i);
            log.record("tick", &format!("game.fun:{i}:1"), &format!("e{i}"));
            // e0 keeps being raised; e1 is the stalest when the sixth arrives.
            log.record("tick", "game.fun:0:1", "e0");
        }
        let messages: Vec<_> = log.state().last.into_iter().map(|e| e.message).collect();
        assert_eq!(messages, ["e0", "e2", "e3", "e4", "e5"]);

        // Rewound to an earlier frame: e6 is the newest, whatever its frame.
        log.begin_step(1);
        log.record("tick", "game.fun:6:1", "e6");
        log.record("tick", "game.fun:7:1", "e7");
        let messages: Vec<_> = log.state().last.into_iter().map(|e| e.message).collect();
        assert_eq!(messages, ["e0", "e4", "e5", "e6", "e7"]);
    }

    #[test]
    fn first_step_ok_covers_the_first_step_after_a_reset() {
        let mut log = ErrorLog::default();
        log.begin_step(7);
        log.record("tick", "game.fun:1:1", "old");
        log.reset();
        assert!(!log.failing() && log.state().count == 0, "a reload starts over");
        assert_eq!(log.first_step_ok(), None, "no step yet");
        log.record("draw", "game.fun:1:1", "before the first step");
        log.begin_step(8);
        assert_eq!(log.first_step_ok(), Some(false), "known once one step has run");
        log.begin_step(9);
        assert_eq!(log.first_step_ok(), Some(false));

        log.reset();
        log.begin_step(10);
        assert_eq!(log.first_step_ok(), Some(true));
        log.record("draw", "game.fun:1:1", "its draw");
        assert_eq!(log.first_step_ok(), Some(false), "the step's draw counts");

        log.reset();
        log.begin_step(10);
        log.begin_step(11);
        log.record("tick", "game.fun:1:1", "later");
        log.begin_step(12);
        assert_eq!(log.first_step_ok(), Some(true), "the first step ran clean");
        assert_eq!(log.pushed_first_step_ok(), Some(true));

        log.reset();
        log.note_untracked();
        log.begin_step(13);
        log.begin_step(14);
        assert_eq!(log.first_step_ok(), Some(true));
        assert_eq!(log.pushed_first_step_ok(), None, "a file reload or load is no push's");
        log.reset();
        log.begin_step(15);
        log.begin_step(16);
        assert_eq!(log.pushed_first_step_ok(), Some(true), "the next push's again");
    }

    #[test]
    fn a_message_whose_values_change_is_one_error() {
        let mut log = ErrorLog::default();
        for step in 1..=9 {
            log.begin_step(step);
            log.record("tick", "game.fun:3:5", &format!("failed at {step}"));
            log.end_step(true);
        }
        let last = log.state().last;
        assert_eq!(last.len(), 1, "{last:?}");
        assert_eq!((last[0].message.as_str(), last[0].count, last[0].frame), ("failed at 9", 9, 9));
        assert_eq!(log.failed.len(), 1, "one run for a seek to find");
        // An effect drain's reports have no place: only the message tells.
        log.record("effects", "", "a");
        log.record("effects", "", "b");
        assert_eq!(log.state().last.len(), 3);
    }

    #[test]
    fn a_repeating_line_logs_once_then_a_count() {
        let mut gate = LogGate::default();
        assert_eq!(gate.admit("a", "a", 0.0).as_deref(), Some("a"));
        assert_eq!(gate.admit("b", "b", 1.0).as_deref(), Some("b"), "lines alternate");
        for ms in 2..100 {
            assert_eq!(gate.admit("a", "a", ms as f64), None);
            assert_eq!(gate.admit("b", "b", ms as f64), None);
        }
        assert_eq!(gate.admit("a", "a", 10_000.0).as_deref(), Some("a (98 more in 10 s)"));
        assert_eq!(gate.admit("a", "a", 10_001.0), None);
        assert_eq!(gate.admit("a", "a", 30_000.0).as_deref(), Some("a (1 more in 20 s)"));
        assert_eq!(gate.admit("a", "a", 60_000.0).as_deref(), Some("a"), "back after a quiet spell");
        gate.reset();
        assert_eq!(gate.admit("b", "b", 60_001.0).as_deref(), Some("b"));
    }

    #[test]
    fn the_card_names_entry_place_and_message() {
        let error = StepError {
            entry: "tick".into(),
            at: "console.fun:722:13".into(),
            message: "record has no field `stream`".into(),
            frame: 1,
            count: 1,
        };
        let texts: Vec<_> = lines(&error).into_iter().map(|l| l.text).collect();
        assert_eq!(texts, ["GAME ERROR", "tick at console.fun:722:13", "record has no field `stream`"]);
        let unplaced = StepError { entry: "effects".into(), at: String::new(), ..error };
        assert_eq!(lines(&unplaced)[1].text, "effects");
    }
}
