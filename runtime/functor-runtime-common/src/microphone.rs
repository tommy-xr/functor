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

use crate::net::{HttpMethod, HttpResult, NetCommand, NetInbound};

/// The rate a clip is POSTed at.
pub const SAMPLE_RATE: u32 = 16_000;
/// A recording stops (and is sent) at this length.
pub const MAX_SECONDS: u32 = 60;

/// What the game asked of the microphone, keyed by the POST url.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MicCommand {
    /// Record for `key`.
    Start { key: String },
    /// Stop and POST the clip to `key`.
    Stop { key: String },
    /// Stop and discard the clip (the sub was dropped).
    Cancel { key: String },
}

/// What the game hears back: `Mic.event` in Functor Lang.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MicEvent {
    /// The microphone opened.
    Recording,
    /// The clip was POSTed: the server's answer, or the transport failure.
    Sent(HttpResult),
    /// The recording reached [`MAX_SECONDS`]; it is being sent.
    TooLong,
    /// The shell's own push-to-talk holds the microphone.
    Busy,
    /// No permission to record.
    Denied,
    /// This shell has no microphone.
    Unsupported,
    /// The microphone failed to open or read.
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

/// Held by tests that use the process-wide command queue.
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

/// `samples` from `from` Hz to `to` Hz, linearly interpolated: devices pick
/// their own rate (48 kHz is common), the clip is always [`SAMPLE_RATE`].
fn resample(samples: &[i16], from: u32, to: u32) -> Vec<i16> {
    if from == to || samples.is_empty() {
        return samples.to_vec();
    }
    let len = (samples.len() as u64 * to as u64 / from as u64) as usize;
    let step = from as f64 / to as f64;
    (0..len)
        .map(|i| {
            let at = i as f64 * step;
            let j = at as usize;
            let next = samples[(j + 1).min(samples.len() - 1)] as f64;
            let frac = at - j as f64;
            (samples[j] as f64 * (1.0 - frac) + next * frac).round() as i16
        })
        .collect()
}

struct Recording {
    key: String,
    capture: Box<dyn Capture>,
    samples: Vec<i16>,
}

/// The shell's side of `Sub.microphone`: one recording at a time, its clip
/// POSTed on a background thread when the game stops it.
pub struct MicHost {
    recording: Option<Recording>,
    /// A recording sent at the limit: its `Start` stays answered until the
    /// game stops it, so holding past the limit records once.
    finished: Option<String>,
    events: Vec<(String, MicEvent)>,
    sent_tx: mpsc::Sender<(String, MicEvent)>,
    sent_rx: mpsc::Receiver<(String, MicEvent)>,
}

impl Default for MicHost {
    fn default() -> MicHost {
        let (sent_tx, sent_rx) = mpsc::channel();
        MicHost {
            recording: None,
            finished: None,
            events: Vec::new(),
            sent_tx,
            sent_rx,
        }
    }
}

impl MicHost {
    /// Apply one game command. `open` opens the microphone when a recording
    /// starts; `Err` is the event that says why it can't (`Busy`, `Denied`,
    /// `Failed`, …).
    pub fn command(
        &mut self,
        cmd: MicCommand,
        open: impl FnOnce() -> Result<Box<dyn Capture>, MicEvent>,
    ) {
        match cmd {
            MicCommand::Start { key } => {
                if self.finished.as_ref() == Some(&key)
                    || self.recording.as_ref().is_some_and(|r| r.key == key)
                {
                    return;
                }
                // Another url: the last recording goes where it was meant to.
                self.send();
                match open() {
                    Ok(capture) => {
                        self.events.push((key.clone(), MicEvent::Recording));
                        self.recording = Some(Recording {
                            key,
                            capture,
                            samples: Vec::new(),
                        });
                    }
                    Err(event) => self.events.push((key, event)),
                }
            }
            MicCommand::Stop { key } => {
                if self.recording.as_ref().is_some_and(|r| r.key == key) {
                    self.send();
                }
                self.finished.take_if(|k| *k == key);
            }
            MicCommand::Cancel { key } => {
                self.recording.take_if(|r| r.key == key);
                self.finished.take_if(|k| *k == key);
            }
        }
    }

    /// Read what the microphone recorded; at [`MAX_SECONDS`] the clip is
    /// sent (`TooLong`). Call once a frame.
    pub fn frame(&mut self) {
        while let Ok(event) = self.sent_rx.try_recv() {
            self.events.push(event);
        }
        let Some(recording) = &mut self.recording else {
            return;
        };
        let limit = MAX_SECONDS as usize * recording.capture.rate() as usize;
        if let Err(e) = recording.capture.take(&mut recording.samples) {
            let key = self.recording.take().expect("recording").key;
            return self.events.push((key, MicEvent::Failed(e)));
        }
        if recording.samples.len() >= limit {
            recording.samples.truncate(limit);
            let key = recording.key.clone();
            self.events.push((key.clone(), MicEvent::TooLong));
            self.send();
            self.finished = Some(key);
        }
    }

    /// The shell's push-to-talk took the microphone: the recording is
    /// dropped and the game told `Busy`.
    pub fn preempt(&mut self) {
        if let Some(recording) = self.recording.take() {
            self.events.push((recording.key, MicEvent::Busy));
        }
    }

    pub fn recording(&self) -> bool {
        self.recording.is_some()
    }

    /// The events since the last call, in order, for the shell to push to
    /// the game.
    pub fn take_events(&mut self) -> Vec<(String, MicEvent)> {
        std::mem::take(&mut self.events)
    }

    /// Stop the recording and POST its clip off the frame thread.
    fn send(&mut self) {
        let Some(mut recording) = self.recording.take() else {
            return;
        };
        // What arrived since the last frame belongs to the clip too.
        let _ = recording.capture.take(&mut recording.samples);
        let rate = recording.capture.rate();
        drop(recording.capture);
        let key = recording.key;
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
                let result = match crate::net::http_client::perform(cmd) {
                    NetInbound::HttpResponse { status, body, .. } => HttpResult {
                        token: 0,
                        status,
                        body,
                        error: None,
                    },
                    NetInbound::HttpError { message, .. } => HttpResult {
                        token: 0,
                        status: 0,
                        body: Vec::new(),
                        error: Some(message),
                    },
                };
                let _ = tx.send((key, MicEvent::Sent(result)));
            })
            .expect("spawn the microphone's POST");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A capture that hands back `per_take` samples at `rate` every take.
    struct Steady {
        rate: u32,
        per_take: usize,
    }

    impl Capture for Steady {
        fn rate(&self) -> u32 {
            self.rate
        }
        fn take(&mut self, out: &mut Vec<i16>) -> Result<(), String> {
            out.extend(std::iter::repeat_n(100, self.per_take));
            Ok(())
        }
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
    fn resampling_keeps_the_duration() {
        assert_eq!(resample(&[7; 48_000], 48_000, 16_000).len(), 16_000);
        assert_eq!(resample(&[7; 8_000], 8_000, 16_000), vec![7; 16_000]);
    }

    /// A refused open answers with its event and records nothing; a stop
    /// with nothing recording sends nothing.
    #[test]
    fn a_refused_open_is_answered_and_nothing_is_sent() {
        let mut host = MicHost::default();
        let key = "http://127.0.0.1:1/clip".to_string();
        host.command(MicCommand::Start { key: key.clone() }, || Err(MicEvent::Denied));
        host.command(MicCommand::Stop { key: key.clone() }, || unreachable!());
        host.frame();
        assert_eq!(host.take_events(), vec![(key, MicEvent::Denied)]);
        assert!(!host.recording());
    }

    /// At the limit the clip is sent once, and the still-declared sub does
    /// not start another until the game stops it.
    #[test]
    fn the_limit_sends_once_until_stopped() {
        let mut host = MicHost::default();
        let key = "http://127.0.0.1:1/clip".to_string();
        let open = || -> Result<Box<dyn Capture>, MicEvent> {
            Ok(Box::new(Steady {
                rate: 1_000,
                per_take: 40_000,
            }))
        };
        host.command(MicCommand::Start { key: key.clone() }, open);
        host.frame();
        host.frame();
        let events = host.take_events();
        assert_eq!(events[..2], [(key.clone(), MicEvent::Recording), (key.clone(), MicEvent::TooLong)]);
        assert!(!host.recording());
        host.command(MicCommand::Start { key: key.clone() }, || unreachable!());
        assert!(!host.recording());
        host.command(MicCommand::Stop { key: key.clone() }, || unreachable!());
        host.command(MicCommand::Start { key }, open);
        assert!(host.recording());
    }

    #[test]
    fn preempting_drops_the_clip_and_says_busy() {
        let mut host = MicHost::default();
        let key = "k".to_string();
        host.command(MicCommand::Start { key: key.clone() }, || Ok(Box::new(FakeCapture::tone())));
        host.preempt();
        assert_eq!(
            host.take_events(),
            vec![(key.clone(), MicEvent::Recording), (key, MicEvent::Busy)]
        );
        assert!(!host.recording());
    }
}
