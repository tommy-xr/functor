//! The game's microphone (`Sub.microphone(url, recording, tagger)`).
//!
//! The producer reconciles the declared sub into [`MicCommand`]s on a
//! process-wide queue; the shell drains them (through the frame snapshot)
//! into its [`MicHost`], which records from the shell's [`Capture`] and, on
//! stop, POSTs the clip — 16 kHz mono 16-bit WAV — to the url off the frame
//! thread. What comes back is [`MicEvent`]s, which the shell pushes into the
//! game ([`crate::protocol::GameProducer::mic_push_event`]); the producer logs
//! each as an arrival, so a replay hands back the answer and never the audio.

use std::sync::{mpsc, Mutex};

use crate::net::{HttpMethod, HttpResult, NetCommand};
#[cfg(not(target_arch = "wasm32"))]
use crate::sim_driver::{SimDriver, SimSnapshot};

/// The rate a clip is POSTed at (the device link's voice rate too).
pub const SAMPLE_RATE: u32 = 16_000;
/// A recording stops (and is sent) at this length (the device link's limit
/// too).
pub const MAX_SECONDS: u32 = 60;
/// Shorter than this, or quieter than [`SILENT`], a clip is `TooShort`.
const MIN_SECONDS: f64 = 0.25;
/// Loudness (see [`level`]) under which a whole clip counts as silent:
/// about −54 dBFS.
const SILENT: f32 = 0.1;
/// `Listening` repeats this often (in seconds of audio) for a meter.
const LISTENING_EVERY: f64 = 0.1;

/// What the game asked of the microphone, keyed by the POST url.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MicCommand {
    /// Record for `key`.
    Start { key: String },
    /// Stop and POST the clip to `key`.
    Stop { key: String },
    /// Stop and discard the clip (the sub was dropped, or the game rewound).
    Cancel { key: String },
}

/// What the game hears back: `Mic.event` in Functor Lang.
#[derive(Clone, Debug, PartialEq)]
pub enum MicEvent {
    /// The permission prompt is showing; nothing is recorded this time.
    Asking,
    /// Permission was granted after `Asking`: the next recording works.
    Allowed,
    /// No permission; says how to allow it.
    Denied(String),
    /// Recording: once as the microphone opens, then about ten times a
    /// second. `level` is loudness 0..1, `seconds` recorded so far, `left`
    /// until the clip is sent anyway.
    Listening { level: f32, seconds: f64, left: f64 },
    /// Released: the clip is being POSTed.
    Sending,
    /// The server's answer, or the transport failure.
    Sent(HttpResult),
    /// Under a quarter second, or silent: not sent.
    TooShort,
    /// Reached [`MAX_SECONDS`]: it is sent now (`Sending` follows).
    TooLong,
    /// The shell's own push-to-talk holds the microphone.
    Busy,
    /// This shell has no microphone.
    Unsupported,
    /// The microphone failed to open or read, or the shell stopped it.
    Failed(String),
}

static COMMANDS: Mutex<Vec<MicCommand>> = Mutex::new(Vec::new());

/// Producer: queue a command for the shell.
pub fn push_command(cmd: MicCommand) {
    COMMANDS.lock().unwrap_or_else(|e| e.into_inner()).push(cmd);
}

/// Shell: the commands queued since the last drain, in order.
pub fn drain_commands() -> Vec<MicCommand> {
    std::mem::take(&mut *COMMANDS.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Held by tests that use the process-wide command queue (or drain it, as
/// every [`SimDriver`] snapshot does).
#[cfg(test)]
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

/// For a shell with no microphone: every `Start` is answered `Unsupported`.
pub fn unsupported(commands: Vec<MicCommand>) -> Vec<(String, MicEvent)> {
    commands
        .into_iter()
        .filter_map(|cmd| match cmd {
            MicCommand::Start { key } => Some((key, MicEvent::Unsupported)),
            MicCommand::Stop { .. } | MicCommand::Cancel { .. } => None,
        })
        .collect()
}

/// An open microphone, read without blocking once a frame. Closed on drop.
pub trait Capture {
    /// Samples per second of what [`Capture::take`] returns.
    fn rate(&self) -> u32;
    /// What it recorded since the last call (mono), appended to `out`.
    fn take(&mut self, out: &mut Vec<i16>) -> Result<(), String>;
}

/// A stand-in microphone for headless runs and tests: a fixed clip (one
/// second of a 440 Hz tone at [`SAMPLE_RATE`]), all of it on the first take.
pub struct FakeCapture {
    clip: Option<Vec<i16>>,
}

impl FakeCapture {
    pub fn tone() -> FakeCapture {
        let clip = (0..SAMPLE_RATE)
            .map(|i| {
                let t = i as f32 / SAMPLE_RATE as f32;
                (8000.0 * (t * 440.0 * std::f32::consts::TAU).sin()) as i16
            })
            .collect();
        FakeCapture { clip: Some(clip) }
    }
}

impl Capture for FakeCapture {
    fn rate(&self) -> u32 {
        SAMPLE_RATE
    }

    fn take(&mut self, out: &mut Vec<i16>) -> Result<(), String> {
        out.extend(self.clip.take().unwrap_or_default());
        Ok(())
    }
}

/// `samples` at `rate` as a mono 16-bit PCM WAV file.
pub fn wav(samples: &[i16], rate: u32) -> Vec<u8> {
    let data = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for sample in samples {
        out.extend_from_slice(&sample.to_le_bytes());
    }
    out
}

/// `samples` from `from` Hz to `to` Hz, each output sample the average of
/// its span of input (48 kHz to 16: every three, so what's above 8 kHz is
/// damped rather than folded into speech); to a higher rate samples repeat.
fn resample(samples: &[i16], from: u32, to: u32) -> Vec<i16> {
    if from == to || samples.is_empty() {
        return samples.to_vec();
    }
    let len = (samples.len() as u64 * to as u64 / from as u64) as usize;
    let step = from as f64 / to as f64;
    (0..len)
        .map(|i| {
            let start = (i as f64 * step) as usize;
            let end = (((i + 1) as f64 * step) as usize).clamp(start + 1, samples.len());
            let span = &samples[start..end];
            (span.iter().map(|&s| s as i64).sum::<i64>() / span.len() as i64) as i16
        })
        .collect()
}

/// RMS loudness on a −60..0 dBFS scale, as 0..1 (the push-to-talk meter's
/// scale).
fn level(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let mean = samples.iter().map(|&s| (s as f32).powi(2)).sum::<f32>() / samples.len() as f32;
    let db = 20.0 * (mean.sqrt() / i16::MAX as f32).max(1e-6).log10();
    ((db + 60.0) / 60.0).clamp(0.0, 1.0)
}

struct Recording {
    key: String,
    capture: Box<dyn Capture>,
    samples: Vec<i16>,
    /// Where the samples the next `Listening` measures start.
    reported: usize,
    /// The last `Listening`'s level, for the shell's indicator.
    level: f32,
}

/// The shell's side of `Sub.microphone`: one recording at a time, its clip
/// POSTed on a background thread when the game stops it.
pub struct MicHost {
    recording: Option<Recording>,
    /// The key that saw `Asking`, told `Allowed` once permission arrives.
    asking: Option<String>,
    events: Vec<(String, MicEvent)>,
    sent_tx: mpsc::Sender<(String, MicEvent)>,
    sent_rx: mpsc::Receiver<(String, MicEvent)>,
}

impl Default for MicHost {
    fn default() -> MicHost {
        let (sent_tx, sent_rx) = mpsc::channel();
        MicHost {
            recording: None,
            asking: None,
            events: Vec::new(),
            sent_tx,
            sent_rx,
        }
    }
}

impl MicHost {
    /// Apply this frame's commands. `open` opens the microphone when a
    /// recording starts; `Err` is the event that says why it can't (`Busy`,
    /// `Asking`, `Denied`, `Failed`, …).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn dispatch(
        &mut self,
        snapshot: &mut SimSnapshot,
        mut open: impl FnMut() -> Result<Box<dyn Capture>, MicEvent>,
    ) {
        for cmd in std::mem::take(&mut snapshot.mic_commands) {
            self.command(cmd, &mut open);
        }
    }

    /// Record, and push what the game hears into it. Whether anything was.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn deliver(&mut self, sim: &mut SimDriver) -> bool {
        self.frame();
        let events = self.take_events();
        let delivered = !events.is_empty();
        for (key, event) in events {
            sim.post(move |g| g.mic_push_event(key, event));
        }
        delivered
    }

    /// Apply one game command (see [`Self::dispatch`]).
    pub fn command(
        &mut self,
        cmd: MicCommand,
        open: impl FnOnce() -> Result<Box<dyn Capture>, MicEvent>,
    ) {
        match cmd {
            MicCommand::Start { key } => match open() {
                Ok(capture) => {
                    let left = MAX_SECONDS as f64;
                    let listening = MicEvent::Listening { level: 0.0, seconds: 0.0, left };
                    self.events.push((key.clone(), listening));
                    self.recording = Some(Recording {
                        key,
                        capture,
                        samples: Vec::new(),
                        reported: 0,
                        level: 0.0,
                    });
                }
                Err(event) => {
                    if event == MicEvent::Asking {
                        self.asking = Some(key.clone());
                    }
                    self.events.push((key, event));
                }
            },
            MicCommand::Stop { key } => {
                if self.recording.as_ref().is_some_and(|r| r.key == key) {
                    self.send();
                }
            }
            MicCommand::Cancel { key } => {
                self.recording.take_if(|r| r.key == key);
            }
        }
    }

    /// Read what the microphone recorded: `Listening` with its level every
    /// [`LISTENING_EVERY`]; at [`MAX_SECONDS`] the clip is sent (`TooLong`).
    /// Call once a frame.
    pub fn frame(&mut self) {
        while let Ok(event) = self.sent_rx.try_recv() {
            self.events.push(event);
        }
        let Some(recording) = &mut self.recording else {
            return;
        };
        let rate = recording.capture.rate() as usize;
        if let Err(e) = recording.capture.take(&mut recording.samples) {
            let key = self.recording.take().expect("recording").key;
            return self.events.push((key, MicEvent::Failed(e)));
        }
        let recorded = recording.samples.len();
        if recorded >= MAX_SECONDS as usize * rate {
            self.events.push((recording.key.clone(), MicEvent::TooLong));
            return self.send();
        }
        if (recorded - recording.reported) as f64 >= LISTENING_EVERY * rate as f64 {
            recording.level = level(&recording.samples[recording.reported..]);
            recording.reported = recorded;
            let seconds = recorded as f64 / rate as f64;
            let listening = MicEvent::Listening {
                level: recording.level,
                seconds,
                left: MAX_SECONDS as f64 - seconds,
            };
            self.events.push((recording.key.clone(), listening));
        }
    }

    /// Stop the recording without sending it, telling the game `event`:
    /// push-to-talk took the microphone (`Busy`), or the headset paused.
    pub fn cancel(&mut self, event: MicEvent) {
        if let Some(recording) = self.recording.take() {
            self.events.push((recording.key, event));
        }
    }

    /// Whether a key is waiting on the permission prompt.
    pub fn asking(&self) -> bool {
        self.asking.is_some()
    }

    /// Permission arrived after `Asking`: that key hears `Allowed`.
    pub fn allowed(&mut self) {
        if let Some(key) = self.asking.take() {
            self.events.push((key, MicEvent::Allowed));
        }
    }

    pub fn recording(&self) -> bool {
        self.recording.is_some()
    }

    /// The recording's last loudness, 0..1, while there is one: the shell
    /// shows that the microphone is on whatever the game draws.
    pub fn level(&self) -> Option<f32> {
        self.recording.as_ref().map(|r| r.level)
    }

    /// The events since the last call, in order, for the shell to push to
    /// the game.
    pub fn take_events(&mut self) -> Vec<(String, MicEvent)> {
        std::mem::take(&mut self.events)
    }

    /// Stop the recording and POST its clip off the frame thread, unless
    /// it's too short or silent.
    fn send(&mut self) {
        let Some(mut recording) = self.recording.take() else {
            return;
        };
        // What arrived since the last frame belongs to the clip too.
        let _ = recording.capture.take(&mut recording.samples);
        let rate = recording.capture.rate();
        drop(recording.capture);
        recording.samples.truncate(MAX_SECONDS as usize * rate as usize);
        let key = recording.key;
        let short = (recording.samples.len() as f64) < MIN_SECONDS * rate as f64;
        if short || level(&recording.samples) < SILENT {
            return self.events.push((key, MicEvent::TooShort));
        }
        self.events.push((key.clone(), MicEvent::Sending));
        let tx = self.sent_tx.clone();
        let body = wav(&resample(&recording.samples, rate, SAMPLE_RATE), SAMPLE_RATE);
        let cmd = NetCommand::HttpRequest {
            token: 0,
            method: HttpMethod::Post,
            url: key.clone(),
            headers: vec![("Content-Type".to_string(), "audio/wav".to_string())],
            body,
        };
        std::thread::Builder::new()
            .name("functor-mic-post".to_string())
            .spawn(move || {
                let result = HttpResult::from(crate::net::http_client::perform(cmd));
                let _ = tx.send((key, MicEvent::Sent(result)));
            })
            .expect("spawn the microphone's POST");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A capture that hands back `per_take` loud samples at `rate` each take.
    struct Steady {
        rate: u32,
        per_take: usize,
    }

    impl Capture for Steady {
        fn rate(&self) -> u32 {
            self.rate
        }
        fn take(&mut self, out: &mut Vec<i16>) -> Result<(), String> {
            out.extend((0..self.per_take).map(|i| if i % 2 == 0 { 8000 } else { -8000 }));
            Ok(())
        }
    }

    fn steady(rate: u32, per_take: usize) -> impl FnOnce() -> Result<Box<dyn Capture>, MicEvent> {
        move || Ok(Box::new(Steady { rate, per_take }))
    }

    fn kinds(events: &[(String, MicEvent)]) -> Vec<String> {
        events
            .iter()
            .map(|(_, e)| format!("{e:?}").split([' ', '(', '{']).next().unwrap().to_string())
            .collect()
    }

    #[test]
    fn a_wav_header_describes_mono_16_bit_pcm() {
        let bytes = wav(&[1, -1, 2], 16_000);
        assert_eq!(bytes.len(), 44 + 6);
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(&bytes[8..16], b"WAVEfmt ");
        assert_eq!(u16::from_le_bytes([bytes[22], bytes[23]]), 1);
        assert_eq!(u32::from_le_bytes(bytes[24..28].try_into().unwrap()), 16_000);
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 6);
    }

    #[test]
    fn resampling_keeps_the_duration_and_averages_down() {
        assert_eq!(resample(&[7; 48_000], 48_000, 16_000).len(), 16_000);
        assert_eq!(resample(&[1, 2, 3, 10, 10, 10], 48_000, 16_000), vec![2, 10]);
        assert_eq!(resample(&[7; 8_000], 8_000, 16_000), vec![7; 16_000]);
    }

    /// A refused open answers with its event and records nothing; a stop
    /// with nothing recording sends nothing.
    #[test]
    fn a_refused_open_is_answered_and_nothing_is_sent() {
        let mut host = MicHost::default();
        let key = "http://127.0.0.1:1/clip".to_string();
        host.command(MicCommand::Start { key: key.clone() }, || Err(MicEvent::Busy));
        host.command(MicCommand::Stop { key: key.clone() }, || unreachable!());
        host.frame();
        assert_eq!(host.take_events(), vec![(key, MicEvent::Busy)]);
        assert!(!host.recording());
    }

    /// Asking for permission remembers the key; permission arriving tells it.
    #[test]
    fn asking_then_allowed() {
        let mut host = MicHost::default();
        host.command(MicCommand::Start { key: "k".into() }, || Err(MicEvent::Asking));
        assert!(host.asking());
        host.allowed();
        host.allowed();
        assert_eq!(
            host.take_events(),
            vec![("k".to_string(), MicEvent::Asking), ("k".to_string(), MicEvent::Allowed)]
        );
    }

    /// Listening comes at once, then with the meter as audio arrives; the
    /// release sends.
    #[test]
    fn listening_then_sending() {
        let mut host = MicHost::default();
        let key = "http://127.0.0.1:1/clip".to_string();
        host.command(MicCommand::Start { key: key.clone() }, steady(1_000, 200));
        assert!(matches!(host.take_events()[..], [(_, MicEvent::Listening { level, seconds, .. })] if level == 0.0 && seconds == 0.0));
        host.frame();
        match &host.take_events()[..] {
            [(_, MicEvent::Listening { level, seconds, left })] => {
                assert!(*level > 0.5, "{level}");
                assert_eq!((*seconds, *left), (0.2, 59.8));
            }
            other => panic!("{other:?}"),
        }
        assert!(host.level().is_some_and(|l| l > 0.5));
        host.command(MicCommand::Stop { key }, || unreachable!());
        assert_eq!(kinds(&host.take_events()), ["Sending"]);
        assert_eq!(host.level(), None);
    }

    /// A tap, or silence, is too short to send.
    #[test]
    fn a_short_or_silent_clip_is_not_sent() {
        let mut host = MicHost::default();
        host.command(MicCommand::Start { key: "k".into() }, steady(1_000, 100));
        host.command(MicCommand::Stop { key: "k".into() }, || unreachable!());
        let quiet = || -> Result<Box<dyn Capture>, MicEvent> { Ok(Box::new(Steady { rate: 1_000, per_take: 0 })) };
        host.command(MicCommand::Start { key: "k".into() }, quiet);
        if let Some(r) = &mut host.recording {
            r.samples = vec![0; 5_000];
        }
        host.command(MicCommand::Stop { key: "k".into() }, || unreachable!());
        assert_eq!(kinds(&host.take_events()), ["Listening", "TooShort", "Listening", "TooShort"]);
    }

    /// At the limit the clip is sent capped at the limit, read included.
    #[test]
    fn the_limit_sends_a_capped_clip() {
        let mut host = MicHost::default();
        let key = "http://127.0.0.1:1/clip".to_string();
        host.command(MicCommand::Start { key: key.clone() }, steady(1_000, 40_000));
        host.frame();
        host.frame();
        assert_eq!(kinds(&host.take_events()), ["Listening", "Listening", "TooLong", "Sending"]);
        assert!(!host.recording());
    }

    #[test]
    fn cancelling_drops_the_clip_and_says_why() {
        let mut host = MicHost::default();
        let key = "k".to_string();
        host.command(MicCommand::Start { key: key.clone() }, || Ok(Box::new(FakeCapture::tone())));
        host.cancel(MicEvent::Busy);
        assert_eq!(kinds(&host.take_events()), ["Listening", "Busy"]);
        assert!(!host.recording());
    }
}
