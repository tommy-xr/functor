//! The headset's load status: one short card saying what the shell is doing
//! while there is nothing to look at yet (waiting for a desktop, receiving a
//! project, checking its code, loading its assets), while a reload or an
//! asset load outlasts [`QUIET`], and when a load fails. Shell-owned, like the
//! reload indicator: a pure function of what the shell knows each frame.

use std::time::{Duration, Instant};

use crate::link_overlay::{Line, BODY, CYAN, HEADING, PINK, WHITE};
use crate::overlay_font;

/// Work over a running game shows only once it has taken this long.
pub const QUIET: Duration = Duration::from_millis(150);
/// Uploads this far apart are separate pushes. Longer than one part of a
/// large file takes over a slow link (8 MiB at ~2 MB/s over Wi-Fi).
const BURST: Duration = Duration::from_secs(20);
/// Files arriving for a running game show once they have for this long: an
/// edit's source arrives just before its reload.
const SYNC: Duration = Duration::from_millis(500);
/// How long "RUNNING" shows, and its fade out.
const RAN: Duration = Duration::from_millis(1500);
const FADE: Duration = Duration::from_millis(300);
/// How long a failure shows over a running game (it stays over none).
const FAILED: Duration = Duration::from_secs(10);
/// A launched game with nothing to load says so after this.
const SETTLE: Duration = Duration::from_millis(300);
/// Frames this far apart had a doze between them: what arrived meanwhile
/// is not arriving now.
const DOZE: Duration = Duration::from_secs(1);

/// What the push in flight will send, and what it need not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Push {
    /// Files and bytes to upload.
    pub files: u64,
    pub bytes: u64,
    /// Bytes the device already held (`POST /push-manifest`).
    pub held_bytes: u64,
    /// Counted by the device from a manifest, not announced by the sender
    /// (`/reload-asset?push_files=…&push_bytes=…`).
    pub from_manifest: bool,
}

impl Push {
    /// A manifest's push the device already held all of.
    fn nothing_to_send(&self) -> bool {
        self.files == 0 && self.from_manifest
    }
}

/// One manifest's counts, independent of simultaneous uploads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transfer {
    pub sequence: u64,
    pub files: u64,
    pub bytes: u64,
    pub total: Push,
}

/// What the shell knows this frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    /// The paired desktop's name, and whether its link is up.
    pub desktop: Option<String>,
    pub linked: bool,
    /// A pushed game is running (not the boot scene).
    pub game: bool,
    /// The most recently active staged upload, if any.
    pub transfer: Option<Transfer>,
    /// Legacy files and bytes received since the process started.
    pub files: u64,
    pub bytes: u64,
    /// What the push in flight will send, when it said.
    pub announced: Option<Push>,
    /// A `/load-project` is in flight.
    pub loading: bool,
    /// A pushed reload is in flight.
    pub reloading: bool,
    /// Assets settled (loaded or failed) of those requested, since the
    /// process started.
    pub assets: (usize, usize),
}

/// What the card says.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// No desktop is linked.
    Waiting,
    /// Linked, with nothing pushed yet.
    Connected(Option<String>),
    /// Files of this push so far, and of how many when the sender said.
    Receiving { files: u64, bytes: u64, of: Option<Push> },
    Checking,
    Assets { settled: usize, total: usize },
    Running,
    Reloading,
    Failed(String),
}

/// A push's uploads: what had arrived before it, and when it began and last grew.
struct Burst {
    files: u64,
    bytes: u64,
    began: Instant,
    last: Instant,
    /// What the push said it will send, kept once it stops saying.
    announced: Option<Push>,
}

#[derive(Default)]
pub struct LoadStatus {
    seen: Facts,
    stepped: Option<Instant>,
    /// The asset counts when the running game launched: the card counts from there.
    base: (usize, usize),
    burst: Option<Burst>,
    legacy_visible: bool,
    /// First and last activity of the displayed staged transfer.
    staged: Option<(Instant, Instant)>,
    reloading_since: Option<Instant>,
    assets_since: Option<Instant>,
    /// A load landed and its game's assets have yet to settle.
    launched: Option<Instant>,
    ran: Option<Instant>,
    failed: Option<(String, Instant)>,
}

impl LoadStatus {
    /// A load or reload was rejected.
    pub fn fail(&mut self, message: String, now: Instant) {
        self.failed = Some((message, now));
        self.launched = None;
        self.burst = None;
        self.staged = None;
    }

    /// A `/load-project` landed: its game's first frames ask for its assets.
    pub fn launched(&mut self, now: Instant) {
        self.succeeded();
        self.launched = Some(now);
        self.base = self.seen.assets;
    }

    /// A load or reload was accepted: its files are in, and an earlier
    /// failure is stale.
    pub fn succeeded(&mut self) {
        self.failed = None;
        self.burst = None;
        self.staged = None;
    }

    /// The card for this frame and its opacity; `None` when hidden.
    pub fn step(&mut self, facts: &Facts, now: Instant) -> Option<(Step, f32)> {
        let seen = std::mem::replace(&mut self.seen, facts.clone());
        let since = |from: Instant| now.saturating_duration_since(from);

        let dozed = self.stepped.replace(now).is_some_and(|last| since(last) > DOZE);
        // Keep the legacy baseline when a staged upload takes the card.
        // A frame can sample the new legacy counters before it sees the switch.
        if facts.transfer.map(|t| t.sequence) != seen.transfer.map(|t| t.sequence) {
            self.staged = None;
        }
        if facts.transfer.is_some() && facts.transfer != seen.transfer && !dozed {
            self.staged.get_or_insert((now, now)).1 = now;
            self.legacy_visible = false;
        }
        // A push with nothing to send still begins: it says so.
        let announced = facts.announced.is_some() && facts.announced != seen.announced;
        if ((facts.files, facts.bytes) != (seen.files, seen.bytes) || announced) && !dozed {
            // When both senders advanced between samples, the last
            // published staged transfer wins. Keep the legacy baseline.
            self.legacy_visible = facts.transfer.is_none() || facts.transfer == seen.transfer;
            let burst = self.burst.get_or_insert(Burst {
                files: seen.files,
                bytes: seen.bytes,
                began: now,
                last: now,
                announced: None,
            });
            burst.last = now;
        }
        if let Some(burst) = self.burst.as_mut() {
            burst.announced = facts.announced.or(burst.announced);
        }
        if self.burst.as_ref().is_some_and(|burst| since(burst.last) > BURST) {
            self.burst = None;
        }
        let started = (facts.loading && !seen.loading) || (facts.reloading && !seen.reloading);
        if started {
            // The push's files are in; an older failure is stale.
            self.burst = None;
            self.staged = None;
            self.failed = None;
            self.ran = None;
        }
        self.reloading_since = match facts.reloading {
            true => self.reloading_since.or(Some(now)),
            false => None,
        };
        let pending = facts.assets.0 < facts.assets.1;
        self.assets_since = match pending {
            true => self.assets_since.or(Some(now)),
            false => None,
        };

        if facts.loading {
            return Some((Step::Checking, 1.0));
        }
        if self.reloading_since.is_some_and(|from| since(from) >= QUIET) {
            return Some((Step::Reloading, 1.0));
        }
        if let Some(Transfer { files, bytes, total, .. }) = facts.transfer {
            if self.staged.is_some_and(|(began, last)| since(last) <= BURST && (!facts.game || since(began) >= SYNC)) {
                return Some((Step::Receiving { files, bytes, of: Some(total) }, 1.0));
            }
        } else if let Some(burst) = self.burst.as_ref().filter(|b| self.legacy_visible && (!facts.game || since(b.began) >= SYNC)) {
            let (files, bytes) = (facts.files - burst.files, facts.bytes - burst.bytes);
            // A push's count outlasts its last file (until the load begins).
            let of = facts.announced.or(burst.announced);
            return Some((Step::Receiving { files, bytes, of }, 1.0));
        }
        if let Some((message, at)) = &self.failed {
            if !facts.game || since(*at) < FAILED {
                return Some((Step::Failed(message.clone()), 1.0));
            }
            self.failed = None;
        }
        let assets = Step::Assets {
            settled: facts.assets.0.saturating_sub(self.base.0),
            total: facts.assets.1.saturating_sub(self.base.1),
        };
        if let Some(launched) = self.launched {
            // The new game's first frames ask for its assets.
            if pending {
                return Some((assets, 1.0));
            }
            if since(launched) < SETTLE && self.assets_since.is_none() && seen.assets == facts.assets {
                return Some((Step::Checking, 1.0));
            }
            self.launched = None;
            self.ran = Some(now);
        }
        if self.assets_since.is_some_and(|from| since(from) >= QUIET) {
            return Some((assets, 1.0));
        }
        if let Some(left) = self.ran.and_then(|ran| RAN.checked_sub(since(ran))) {
            return Some((Step::Running, (left.as_secs_f32() / FADE.as_secs_f32()).min(1.0)));
        }
        self.ran = None;
        if facts.game {
            return None;
        }
        Some(match facts.linked {
            true => (Step::Connected(facts.desktop.clone()), 1.0),
            false => (Step::Waiting, 1.0),
        })
    }
}

/// A failure's line width in metres, and its most lines.
const WRAP: f32 = 0.5;
const WRAP_LINES: usize = 6;

/// A step's name on the wire (the device link's load channel): stable,
/// where the card's wording is not.
pub fn kind(step: &Step) -> &'static str {
    match step {
        Step::Waiting => "waiting",
        Step::Connected(_) => "connected",
        // A push the device already holds all of.
        Step::Receiving { of: Some(push), .. } if push.nothing_to_send() => "up_to_date",
        Step::Receiving { .. } => "receiving",
        Step::Checking => "starting",
        Step::Assets { .. } => "assets",
        Step::Running => "running",
        Step::Reloading => "reloading",
        Step::Failed(_) => "failed",
    }
}

/// The card's lines.
pub fn lines(step: &Step) -> Vec<Line> {
    let line = |text: &str, size, color| Line { text: text.to_string(), size, color };
    let card = |heading: &str, body: &str| vec![line(heading, HEADING, CYAN), line(body, BODY, WHITE)];
    // How to reach the headset panel, where a game may take a short press.
    let hint = || line("Hold \u{2630} for Functor", BODY, WHITE);
    match step {
        Step::Waiting => [card("WAITING FOR A DESKTOP", "Open Functor on your computer"), vec![hint()]].concat(),
        Step::Connected(Some(desktop)) => card("CONNECTED", &format!("to {desktop}. Run a project to see it here")),
        Step::Connected(None) => card("CONNECTED", "Run a project to see it here"),
        Step::Receiving { files, bytes, of } => {
            let mb = |bytes: u64| bytes as f64 / (1024.0 * 1024.0);
            let count = |n: u64| if n == 1 { "1 file".to_string() } else { format!("{n} files") };
            let held = of.filter(|push| push.held_bytes > 0).map(|push| {
                line(&format!("{:.1} MB already on the headset", mb(push.held_bytes)), BODY, WHITE)
            });
            let mut out = match of {
                // Envelope framing counts a little over the files' own bytes.
                Some(Push { files: all, bytes: total, .. }) if *total > 0 => {
                    let bytes = (*bytes).min(*total);
                    let percent = bytes * 100 / total;
                    let sent = format!("{:.1} of {:.1} MB ({percent}%)", mb(bytes), mb(*total));
                    card("RECEIVING PROJECT", &format!("{sent}, {} of {}", (*files).min(*all), count(*all)))
                }
                Some(push) if push.nothing_to_send() => card("UP TO DATE", "Nothing to send"),
                // Only empty files to send.
                Some(Push { files: all, .. }) if *all > 0 => {
                    card("RECEIVING PROJECT", &format!("{} of {}", (*files).min(*all), count(*all)))
                }
                _ => card("RECEIVING PROJECT", &format!("{}, {:.1} MB", count(*files), mb(*bytes))),
            };
            out.extend(held);
            out
        }
        Step::Checking => card("STARTING", "Checking code"),
        Step::Assets { settled, total } => card("LOADING ASSETS", &format!("{settled} of {total}")),
        Step::Running => vec![line("RUNNING", HEADING, CYAN), hint()],
        Step::Reloading => vec![line("RELOADING...", HEADING, CYAN)],
        Step::Failed(message) => std::iter::once(line("LOAD FAILED", HEADING, PINK))
            .chain(overlay_font::wrap(message, BODY, WRAP, WRAP_LINES).iter().map(|text| line(text, BODY, WHITE)))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The steps shown over `frames`: each a time in ms and that frame's facts.
    fn run(status: &mut LoadStatus, start: Instant, frames: &[(u64, Facts)]) -> Vec<Option<Step>> {
        frames
            .iter()
            .map(|(ms, facts)| status.step(facts, start + Duration::from_millis(*ms)).map(|(step, _)| step))
            .collect()
    }

    #[test]
    fn a_first_load_walks_every_step() {
        let start = Instant::now();
        let idle = Facts::default();
        let linked = Facts { desktop: Some("Studio".into()), linked: true, ..idle.clone() };
        let one = Facts { files: 1, bytes: 3 << 20, ..linked.clone() };
        let two = Facts { files: 2, bytes: 50 << 20, ..linked.clone() };
        let loading = Facts { loading: true, ..two.clone() };
        let landed = Facts { game: true, ..two.clone() };
        let asking = Facts { assets: (0, 4), ..landed.clone() };
        let some = Facts { assets: (3, 4), ..landed.clone() };
        let all = Facts { assets: (4, 4), ..landed.clone() };
        let mut status = LoadStatus::default();
        let mut shown = run(
            &mut status,
            start,
            &[
                (0, idle),
                (10, linked),
                (20, one),
                // Part of a large file: bytes without a file.
                (30, Facts { bytes: 20 << 20, ..one_file() }),
                (40, two),
                (50, loading),
            ],
        );
        status.launched(start + Duration::from_millis(55));
        let frames = [(60, landed), (70, asking), (900, some), (1000, all.clone()), (2000, all.clone()), (2600, all)];
        shown.extend(run(&mut status, start, &frames));
        let receiving = |files, mb: u64| Some(Step::Receiving { files, bytes: mb << 20, of: None });
        assert_eq!(
            shown,
            vec![
                Some(Step::Waiting),
                Some(Step::Connected(Some("Studio".into()))),
                receiving(1, 3),
                receiving(1, 20),
                receiving(2, 50),
                Some(Step::Checking),
                Some(Step::Checking),
                Some(Step::Assets { settled: 0, total: 4 }),
                Some(Step::Assets { settled: 3, total: 4 }),
                Some(Step::Running),
                Some(Step::Running),
                None,
            ]
        );
    }

    fn one_file() -> Facts {
        Facts { desktop: Some("Studio".into()), linked: true, files: 1, ..Facts::default() }
    }

    #[test]
    fn a_game_without_assets_runs_once_its_first_frames_ask_for_none() {
        let start = Instant::now();
        let loading = Facts { loading: true, ..Facts::default() };
        let landed = Facts { game: true, ..Facts::default() };
        let mut status = LoadStatus::default();
        assert_eq!(run(&mut status, start, &[(0, loading)]), vec![Some(Step::Checking)]);
        status.launched(start + Duration::from_millis(5));
        let shown = run(&mut status, start, &[(10, landed.clone()), (200, landed.clone()), (400, landed)]);
        assert_eq!(shown, vec![Some(Step::Checking), Some(Step::Checking), Some(Step::Running)]);
    }

    #[test]
    fn work_over_a_running_game_shows_only_once_it_outlasts_quiet() {
        let start = Instant::now();
        let mut status = LoadStatus::default();
        let game = |files, bytes| Facts { game: true, files, bytes, assets: (2, 2), ..Facts::default() };
        // An edit's source and its quick reload show nothing: the reload
        // seen in flight, or answered between two frames.
        let reloading = Facts { reloading: true, ..game(1, 100) };
        let shown = run(&mut status, start, &[(0, game(0, 0)), (5, game(1, 100)), (10, reloading), (60, game(1, 100))]);
        assert_eq!(shown, vec![None; 4]);
        assert_eq!(run(&mut status, start, &[(70, game(2, 200))]), vec![None]);
        status.succeeded();
        assert_eq!(run(&mut status, start, &[(80, game(2, 200)), (800, game(2, 200))]), vec![None; 2]);
        // Files that take a while to arrive say so.
        let shown = run(&mut status, start, &[(1000, game(3, 9 << 20)), (1400, game(3, 9 << 20)), (1500, game(3, 9 << 20))]);
        assert_eq!(shown, vec![None, None, Some(Step::Receiving { files: 1, bytes: (9 << 20) - 200, of: None })]);
        status.succeeded();
        // So does a slow reload, then it stops.
        let (idle, reloading) = (game(3, 9 << 20), Facts { reloading: true, ..game(3, 9 << 20) });
        let frames = [(2000, reloading.clone()), (2100, reloading.clone()), (2160, reloading), (2200, idle.clone())];
        assert_eq!(run(&mut status, start, &frames), vec![None, None, Some(Step::Reloading), None]);
        // And an asset the new code asks for.
        let asking = Facts { assets: (2, 3), ..idle.clone() };
        let frames = [(3000, asking.clone()), (3100, asking.clone()), (3160, asking), (3200, idle)];
        assert_eq!(run(&mut status, start, &frames), vec![None, None, Some(Step::Assets { settled: 2, total: 3 }), None]);
    }

    #[test]
    fn a_failure_shows_its_message_until_the_next_push() {
        let start = Instant::now();
        let loading = Facts { loading: true, linked: true, ..Facts::default() };
        let idle = Facts { linked: true, ..Facts::default() };
        let mut status = LoadStatus::default();
        assert_eq!(run(&mut status, start, &[(0, loading.clone())]), vec![Some(Step::Checking)]);
        status.fail("game.fun:3:1: unknown name `tik`".into(), start + Duration::from_millis(5));
        let failed = Some(Step::Failed("game.fun:3:1: unknown name `tik`".into()));
        // No game: it stays.
        assert_eq!(run(&mut status, start, &[(10, idle.clone()), (60_000, idle.clone())]), vec![failed.clone(), failed]);
        assert_eq!(run(&mut status, start, &[(60_010, loading)]), vec![Some(Step::Checking)]);
        // Over a running game (a rejected reload) it clears itself.
        let game = Facts { game: true, ..idle };
        status.fail("boom".into(), start + Duration::from_millis(70_000));
        let shown = run(&mut status, start, &[(70_010, game.clone()), (79_000, game.clone()), (80_010, game)]);
        assert_eq!(shown, vec![Some(Step::Failed("boom".into())), Some(Step::Failed("boom".into())), None]);
        // So does a reload that works, however quick.
        let game = Facts { game: true, linked: true, ..Facts::default() };
        status.fail("boom".into(), start + Duration::from_millis(90_000));
        status.succeeded();
        assert_eq!(run(&mut status, start, &[(90_010, game)]), vec![None]);
    }

    #[test]
    fn a_push_that_stops_arriving_stops_showing() {
        let start = Instant::now();
        let got = Facts { files: 1, bytes: 10, ..Facts::default() };
        let mut status = LoadStatus::default();
        let shown = run(&mut status, start, &[(0, Facts::default()), (10, got.clone()), (19_000, got.clone()), (20_100, got)]);
        let receiving = Some(Step::Receiving { files: 1, bytes: 10, of: None });
        assert_eq!(shown, vec![Some(Step::Waiting), receiving.clone(), receiving, Some(Step::Waiting)]);
    }

    #[test]
    fn a_second_game_counts_its_own_assets_and_a_doze_is_not_a_push() {
        let start = Instant::now();
        let mut status = LoadStatus::default();
        let first = Facts { game: true, assets: (6, 6), ..Facts::default() };
        assert_eq!(run(&mut status, start, &[(0, first)]), vec![None]);
        status.launched(start + Duration::from_millis(5));
        let second = Facts { game: true, assets: (7, 9), ..Facts::default() };
        assert_eq!(run(&mut status, start, &[(10, second)]), vec![Some(Step::Assets { settled: 1, total: 3 })]);
        // Files pushed while the headset dozed have arrived by the time it wakes.
        let settled = Facts { game: true, assets: (9, 9), ..Facts::default() };
        let woke = Facts { files: 4, bytes: 9 << 20, ..settled.clone() };
        let frames = [(5000, settled.clone()), (9000, settled), (60_000, woke.clone()), (60_600, woke.clone()), (61_000, woke)];
        assert_eq!(run(&mut status, start, &frames), vec![Some(Step::Running), None, None, None, None]);
    }

    #[test]
    fn staged_counts_follow_the_current_transfer() {
        let total = Push { files: 1, bytes: 4 << 20, held_bytes: 0, from_manifest: true };
        let frame = |sequence, bytes| Facts {
            transfer: Some(Transfer { sequence, files: 0, bytes, total }),
            ..Facts::default()
        };
        let frames = [(0, frame(1, 2 << 20)), (20, frame(2, 0)), (30, Facts::default())];
        let shown = run(&mut LoadStatus::default(), Instant::now(), &frames);
        assert_eq!(lines(shown[0].as_ref().unwrap())[1].text, "2.0 of 4.0 MB (50%), 0 of 1 file");
        assert_eq!(shown[1], Some(Step::Receiving { files: 0, bytes: 0, of: Some(total) }));
        assert_eq!(shown[2], Some(Step::Waiting));

        let legacy = Facts { bytes: 128, ..Facts::default() };
        let frames = [(0, frame(1, 42)), (50, legacy)];
        let shown = run(&mut LoadStatus::default(), Instant::now(), &frames);
        assert_eq!(shown[1], Some(Step::Receiving { files: 0, bytes: 128, of: None }));
    }

    #[test]
    fn legacy_progress_survives_a_staged_card_and_a_split_frame_sample() {
        let total = Push { files: 1, bytes: 4 << 20, held_bytes: 0, from_manifest: false };
        let legacy = |bytes| Facts { bytes, announced: Some(total), ..Facts::default() };
        let staged = Transfer { sequence: 1, files: 0, bytes: 32, total };
        let mixed = |bytes| Facts { transfer: Some(staged), ..legacy(bytes) };
        // Legacy activity followed by a new staged transfer between frames.
        // Finishing the latter must not redisplay the inactive legacy sender.
        let stale = [(0, Facts::default()), (20, mixed(2 << 20)), (40, legacy(2 << 20))];
        let shown = run(&mut LoadStatus::default(), Instant::now(), &stale);
        assert_eq!(shown[2], Some(Step::Waiting));
        let resumed = [(0, legacy(1 << 20)), (20, mixed(1 << 20)), (40, legacy(2 << 20))];
        // A frame saw staged progress before the first legacy part, then
        // read the legacy counters after it. No further parts arrive.
        let split = [(0, Facts { transfer: Some(staged), ..Facts::default() }), (20, mixed(2 << 20)), (40, legacy(2 << 20))];
        for frames in [resumed, split] {
            let shown = run(&mut LoadStatus::default(), Instant::now(), &frames);
            assert_eq!(shown[2], Some(Step::Receiving { files: 0, bytes: 2 << 20, of: Some(total) }));
        }
    }

    #[test]
    fn a_push_with_nothing_to_send_says_so() {
        let start = Instant::now();
        let mut status = LoadStatus::default();
        let idle = Facts { linked: true, ..Facts::default() };
        let held = Some(Push { files: 0, bytes: 0, held_bytes: 71 << 20, from_manifest: true });
        let pushed = Facts { announced: held, ..idle.clone() };
        // It still says so once the push has ended, until the load begins.
        let shown = run(&mut status, start, &[(0, idle.clone()), (10, pushed.clone()), (500, pushed), (600, idle)]);
        let up_to_date = Some(Step::Receiving { files: 0, bytes: 0, of: held });
        assert_eq!(shown, vec![Some(Step::Connected(None)), up_to_date.clone(), up_to_date.clone(), up_to_date]);
        let empty = Step::Receiving { files: 0, bytes: 0, of: Some(Push { files: 1, bytes: 0, held_bytes: 0, from_manifest: true }) };
        assert_eq!(lines(&empty)[1].text, "0 of 1 file");
    }

    #[test]
    fn each_step_has_its_name_on_the_wire() {
        let push = |files, from_manifest| Some(Push { files, bytes: 0, held_bytes: 9, from_manifest });
        let receiving = |of| kind(&Step::Receiving { files: 0, bytes: 0, of });
        assert_eq!(receiving(push(0, true)), "up_to_date");
        // Something still to send, or a sender's own count of nothing: receiving.
        assert_eq!(receiving(push(1, true)), "receiving");
        assert_eq!(receiving(push(0, false)), "receiving");
        assert_eq!(receiving(None), "receiving");
        let others = [
            (Step::Waiting, "waiting"),
            (Step::Connected(None), "connected"),
            (Step::Checking, "starting"),
            (Step::Assets { settled: 0, total: 1 }, "assets"),
            (Step::Running, "running"),
            (Step::Reloading, "reloading"),
            (Step::Failed("x".into()), "failed"),
        ];
        for (step, name) in others {
            assert_eq!(kind(&step), name);
        }
    }

    #[test]
    fn a_failure_wraps_and_running_fades() {
        let long = "cannot load game.fun:12:5: `Scene.modle` is not a member of Scene; did you mean `Scene.model`?";
        let card = lines(&Step::Failed(long.into()));
        assert_eq!(card[0].text, "LOAD FAILED");
        assert!(card.len() > 2 && card[1..].iter().all(|line| overlay_font::width(&line.text, BODY) <= WRAP));
        assert_eq!(lines(&Step::Receiving { files: 3, bytes: 5 << 19, of: None })[1].text, "3 files, 2.5 MB");
        // A sender that says what it will send gets a count against it.
        let push = |files, bytes, held_bytes, from_manifest| Some(Push { files, bytes, held_bytes, from_manifest });
        let text = |files, bytes, of| -> Vec<String> {
            lines(&Step::Receiving { files, bytes, of }).into_iter().map(|line| line.text).collect()
        };
        let of = push(40, 71 << 20, 0, false);
        assert_eq!(text(12, 23 << 20, of)[1], "23.0 of 71.0 MB (32%), 12 of 40 files");
        assert_eq!(text(40, (71 << 20) + 900, of)[1], "71.0 of 71.0 MB (100%), 40 of 40 files");
        // An announcement of nothing, from a sender that cannot know what is held.
        assert_eq!(text(1, 10, push(0, 0, 0, false))[1], "1 file, 0.0 MB");
        // A device that held most of it, or all of it.
        let some = text(0, 1 << 20, push(1, 3 << 20, 68 << 20, true));
        assert_eq!(some, ["RECEIVING PROJECT", "1.0 of 3.0 MB (33%), 0 of 1 file", "68.0 MB already on the headset"]);
        let all = text(0, 0, push(0, 0, 71 << 20, true));
        assert_eq!(all, ["UP TO DATE", "Nothing to send", "71.0 MB already on the headset"]);

        let start = Instant::now();
        let mut status = LoadStatus::default();
        let loading = Facts { loading: true, ..Facts::default() };
        let game = Facts { game: true, ..Facts::default() };
        status.step(&loading, start);
        status.launched(start);
        status.step(&game, start);
        let at = |ms| start + Duration::from_millis(ms);
        assert_eq!(status.step(&game, at(400)), Some((Step::Running, 1.0)));
        let (_, alpha) = status.step(&game, at(400 + 1350)).expect("fading");
        assert!((alpha - 0.5).abs() < 0.01, "{alpha}");
    }
}
