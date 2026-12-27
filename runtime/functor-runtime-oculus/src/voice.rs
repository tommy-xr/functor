//! Push-to-talk: hold the right thumbstick click
//! ([`functor_runtime_common::link_overlay::PushToTalk`]), speak, release.
//! The microphone is open only while the button is held and the link is up;
//! its audio goes straight onto the link ([`functor_device_link::talk`]),
//! and nothing is written to storage. The desktop's progress comes back on
//! the toast.
//!
//! The microphone is AAudio, read without blocking once a frame: AAudio is
//! the NDK's own. The first hold asks for `RECORD_AUDIO`; the toast says
//! when it was allowed (no restart needed) or how to allow it.
//!
//! The desktop's spoken reply (D47) plays here: its audio arrives on the
//! link ([`functor_device_link::play`]) and is written to an AAudio output
//! without blocking once a frame. Holding push-to-talk silences it at once.
//!
//! While worn, the headset's mic is also the desktop composer's (D50): the
//! desktop asks on [`LISTEN_CHANNEL`], and the recording goes up as an
//! utterance whose capsule names the ask, with the same toast.

use std::time::{Duration, Instant};

use functor_device_link::client::Client;
use functor_device_link::play::Player;
use functor_device_link::talk::{Stopped, Talk};
use functor_device_link::voice::{
    Capsule, Listen, Pose, Speech, Spot, SpotCode, Stage, Status, LISTEN_CHANNEL, MAX_SECONDS, PLAYS,
    SPEECH_CHANNEL, STATUS_CHANNEL,
};
use functor_runtime_common::debug_protocol::{VoiceStage, VoiceToast};
use functor_runtime_common::link_overlay::{self, Follow, Progress, PushToTalk, Toast};
use functor_runtime_common::microphone::{Capture, MicEvent};
use functor_runtime_common::source_pick::Aimed;
use functor_runtime_common::{TrackingPose, XrInputSnapshot};
use jni::objects::JObject;
use jni::{jni_sig, jni_str, JValue};
use ndk_sys as ffi;

/// The countdown shows for the last seconds before it sends by itself.
const COUNTDOWN: u64 = 5;
const LIMIT: Duration = Duration::from_secs(MAX_SECONDS as u64);
const PERMISSION: &str = "android.permission.RECORD_AUDIO";
/// After asking: how often, and how long, the answer is looked for.
const PERMISSION_POLL: Duration = Duration::from_millis(500);
const PERMISSION_WAIT: Duration = Duration::from_secs(120);
/// The speaker closes after this long with nothing to play or arriving:
/// longer than its buffer holds, so a reply's end is heard, and a reply
/// whose rest never comes (it is sent whole) is dropped.
const SPEAKER_IDLE: Duration = Duration::from_secs(2);
/// Frames the speaker's stream holds: half a second at 16 kHz, so a frame
/// that stalls leaves no gap, and under `SPEAKER_IDLE` at any rate.
const SPEAKER_BUFFER: usize = 8_000;

pub struct Voice {
    gesture: PushToTalk,
    talk: Talk,
    mic: Option<Mic>,
    /// The microphone prompt was shown at this time, and its answer is
    /// looked for at `next_check`; `asked` stays once asked.
    prompted: Option<(Instant, Instant)>,
    asked: bool,
    /// The link the utterance is on ([`Client::link`]).
    link: u64,
    started: Instant,
    /// The utterance the desktop's statuses are about.
    last: Option<u64>,
    toast: Toast,
    pub follow: Follow,
    samples: Vec<i16>,
    /// The desktop's spoken reply, and the output it plays on while there
    /// is one.
    player: Player,
    speaker: Option<Speaker>,
    /// The link told this headset plays replies ([`PLAYS`]).
    speech_link: Option<u64>,
    /// Its session is focused: it may record for the desktop's composer.
    worn: bool,
    /// The link last told `worn` ([`Listen::Ready`]), and what it was told.
    ready: Option<(u64, bool)>,
    /// The desktop's ask the utterance in progress answers, if it is one.
    desktop_ask: Option<u64>,
}

impl Default for Voice {
    fn default() -> Voice {
        // Ids unique across restarts: start from the clock.
        let first = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| d.as_millis() as u64);
        Voice {
            gesture: PushToTalk::default(),
            talk: Talk::new(first),
            mic: None,
            prompted: None,
            asked: false,
            link: 0,
            started: Instant::now(),
            last: None,
            toast: Toast::default(),
            follow: Follow::default(),
            samples: Vec::new(),
            player: Player::default(),
            speaker: None,
            speech_link: None,
            worn: false,
            ready: None,
            desktop_ask: None,
        }
    }
}

impl Voice {
    /// One frame: `received` is the link's channel messages since the last
    /// (statuses, speech and the desktop's asks are taken from it), `sample`
    /// drives the gesture, `armed` while it may talk; `capsule` (JSON, naming
    /// the desktop's ask if any) is made only when an utterance starts.
    pub fn frame(
        &mut self,
        client: &Client,
        received: &[(u16, Vec<u8>)],
        sample: Option<&XrInputSnapshot>,
        armed: bool,
        mut capsule: impl FnMut(Option<u64>) -> String,
        now: Instant,
    ) {
        // A new link, or none: a reply from the last is cut off, and the new
        // one is told replies play here.
        if client.link() != self.speech_link {
            self.quiet();
            self.speech_link = client
                .link()
                .filter(|&link| client.send_channel(link, SPEECH_CHANNEL, PLAYS.to_vec(), false));
        }
        let mut listens = Vec::new();
        for (channel, data) in received {
            if *channel == STATUS_CHANNEL {
                match Status::decode(data) {
                    Ok(status) => self.status(status, now),
                    Err(e) => log::warn!("voice: a status we cannot read: {e}"),
                }
            }
            if *channel == SPEECH_CHANNEL {
                match Speech::decode(data) {
                    Ok(speech) => self.speech(speech, now),
                    Err(e) => log::warn!("voice: speech we cannot read: {e}"),
                }
            }
            if *channel == LISTEN_CHANNEL {
                match Listen::decode(data) {
                    Ok(listen) => listens.push(listen),
                    Err(e) => log::warn!("voice: a desktop ask we cannot read: {e}"),
                }
            }
        }
        for (i, listen) in listens.iter().enumerate() {
            match *listen {
                // One the desktop gave up on before it was read (it waited
                // while the session dozed): never opened.
                Listen::Start { ask }
                    if listens[i..].contains(&Listen::Cancel { ask }) => {}
                Listen::Start { ask } => self.start_asked(client, ask, || capsule(Some(ask)), now),
                Listen::Stop { ask } if self.desktop_ask == Some(ask) => self.send(client, now),
                Listen::Cancel { ask } if self.desktop_ask == Some(ask) => {
                    self.cancel(client, "Cancelled", now)
                }
                _ => {}
            }
        }
        self.permission_answered(now);
        match self.gesture.step(sample, armed, now) {
            Some(link_overlay::Talk::Start) => {
                // The user is talking: the reply stops at once, and the
                // desktop's recording gives way.
                self.quiet();
                if self.desktop_ask.take().is_some() {
                    self.talk.cancel(&mut (client, self.link));
                    self.mic = None;
                }
                self.start(client, || capsule(None), now)
            }
            Some(link_overlay::Talk::Send) => self.send(client, now),
            Some(link_overlay::Talk::Cancel) => self.cancel(client, "Cancelled", now),
            None => {}
        }
        self.play(now);
        if self.talk.utterance().is_none() {
            return;
        }
        // Gone, or gone and back: this utterance was on the last link.
        if client.link() != Some(self.link) {
            let stopped = self.talk.lost();
            return self.stopped(stopped, now);
        }
        if let Err(e) = self.listen(client, now) {
            return self.cancel(client, &e, now);
        }
        if self.talk.utterance().is_none() {
            return;
        }
        let held = now.duration_since(self.started);
        if held >= LIMIT {
            return self.send(client, now);
        }
        let left = (LIMIT - held).as_secs_f32().ceil() as u64;
        self.toast.show(
            VoiceStage::Listening {
                level: (self.talk.level() * link_overlay::METER as f32).round() as u8,
                seconds_left: (left <= COUNTDOWN).then_some(left as u32),
            },
            now,
        );
    }

    /// Whether it is worn (its session focused), told to each link once and
    /// on change, even while the session dozes: the desktop asks for the
    /// mic only while it is. No longer worn (or the system took focus), a
    /// recording for the desktop is dropped.
    pub fn worn(&mut self, client: &Client, worn: bool, now: Instant) {
        self.worn = worn;
        if !worn && self.desktop_ask.is_some() {
            self.cancel(client, "The headset paused", now);
        }
        let link = client.link();
        if link.map(|l| (l, worn)) != self.ready {
            let ready = Listen::Ready { worn }.encode();
            self.ready = link
                .filter(|&l| client.send_channel(l, LISTEN_CHANNEL, ready, false))
                .map(|l| (l, worn));
        }
    }

    /// No frames for a while (the session stopped, tracking lost): an
    /// utterance in progress is cancelled rather than left recording.
    pub fn pause(&mut self, client: &Client, now: Instant) {
        if self.talk.utterance().is_some() {
            self.cancel(client, "The headset paused", now);
        }
    }

    /// The right hand is the gesture's: the panel leaves it alone.
    pub fn busy(&self) -> bool {
        self.gesture.busy()
    }

    /// Recording a request: what is said shows in the panel's Talk section
    /// (the composer's recording goes to the desktop's draft instead).
    pub fn listening(&self) -> bool {
        self.talk.utterance().is_some() && self.desktop_ask.is_none()
    }

    /// The mic is push-to-talk's or the desktop composer's.
    pub fn recording(&self) -> bool {
        self.talk.utterance().is_some()
    }

    /// The microphone for the game's `Sub.microphone`, through the same
    /// permission prompt as push-to-talk; either use above holding it is `Busy`.
    pub fn game_microphone(&mut self, now: Instant) -> Result<Box<dyn Capture>, MicEvent> {
        if self.recording() {
            return Err(MicEvent::Busy);
        }
        match Mic::tone().map(Ok).unwrap_or_else(|| self.microphone(now)) {
            Ok(mic) => Ok(Box::new(mic)),
            Err(VoiceStage::AllowMicrophone) => Err(MicEvent::Asking),
            Err(VoiceStage::MicrophoneDenied) => Err(MicEvent::Denied(
                "Allow the microphone for Functor in the headset's Settings, then try again".into(),
            )),
            Err(VoiceStage::NotSent { reason }) => Err(MicEvent::Failed(reason)),
            Err(other) => Err(MicEvent::Failed(format!("{other:?}"))),
        }
    }

    /// The game's view of the right hand while the gesture holds it.
    pub fn game_view(&mut self, xr: &mut XrInputSnapshot, stepping: bool) -> bool {
        self.gesture.game_view(xr, stepping)
    }

    /// What the agent is doing, for the toast while it works.
    pub fn doing(&mut self, doing: Option<&str>) {
        self.toast.doing(doing);
    }

    pub fn toast(&mut self, now: Instant) -> Option<(&VoiceToast, f32)> {
        let look = self.toast.look(now);
        if look.is_none() {
            self.follow.reset();
        }
        look
    }

    /// A message of the desktop's spoken reply. Each `Start` opens a fresh
    /// speaker, so nothing the last one holds is heard; one that cannot
    /// open plays nothing.
    fn speech(&mut self, speech: Speech, now: Instant) {
        match speech {
            Speech::Start { .. } => {
                self.quiet();
                // Sent before the desktop knew the user is talking (or the
                // desktop's recording runs): not played.
                if self.gesture.talking() || self.talk.utterance().is_some() {
                    return;
                }
                match Speaker::open(now) {
                    Ok(speaker) => self.speaker = Some(speaker),
                    Err(e) => log::warn!("voice: {e}"),
                }
            }
            // With what the speaker holds of it.
            Speech::Stop { reply } if self.player.reply() == Some(reply) => return self.quiet(),
            _ => {}
        }
        match &mut self.speaker {
            Some(speaker) => {
                speaker.busy = now;
                self.player.receive(speech, speaker.rate);
            }
            None => self.player.stop(),
        }
    }

    /// Silence: the speaker closes, so what it had buffered is not heard.
    fn quiet(&mut self) {
        self.player.stop();
        self.speaker = None;
    }

    /// The reply's next samples to the speaker, which closes once idle.
    fn play(&mut self, now: Instant) {
        let Some(speaker) = &mut self.speaker else {
            return;
        };
        if !self.player.pending().is_empty() {
            speaker.busy = now;
        }
        if let Err(e) = speaker.play(&mut self.player) {
            log::warn!("voice: {e}");
            return self.quiet();
        }
        if now.duration_since(speaker.busy) >= SPEAKER_IDLE {
            self.quiet();
        }
    }

    /// Push-to-talk's utterance.
    fn start(&mut self, client: &Client, capsule: impl FnOnce() -> String, now: Instant) {
        if let Err(stage) = self.open(client, capsule, now) {
            self.gesture.stop();
            self.toast.show(stage, now);
        }
    }

    /// The desktop composer's utterance for its ask `ask`, or why not: told
    /// to the desktop, and shown as push-to-talk's would be.
    fn start_asked(
        &mut self,
        client: &Client,
        ask: u64,
        capsule: impl FnOnce() -> String,
        now: Instant,
    ) {
        let refused = if !self.worn {
            "The headset is not being worn".to_string()
        } else if self.talk.utterance().is_some() || self.gesture.busy() {
            "The headset is already recording".to_string()
        } else {
            match self.open(client, capsule, now) {
                Ok(()) => {
                    // A reply playing now would be recorded: it stops.
                    self.quiet();
                    self.desktop_ask = Some(ask);
                    return;
                }
                Err(stage) => {
                    let reason = refusal(&stage);
                    self.toast.show(stage, now);
                    reason
                }
            }
        };
        log::info!("voice: the desktop's ask {ask} refused: {refused}");
        if let Some(link) = client.link() {
            let refused = Listen::Refused { ask, reason: refused };
            client.send_channel(link, LISTEN_CHANNEL, refused.encode(), false);
        }
    }

    /// Opens the mic and starts an utterance on the link, with the
    /// listening toast; or the stage that says why not.
    fn open(
        &mut self,
        client: &Client,
        capsule: impl FnOnce() -> String,
        now: Instant,
    ) -> Result<(), VoiceStage> {
        let link = client.link().ok_or(VoiceStage::NotConnected)?;
        let mic = Mic::tone().map(Ok).unwrap_or_else(|| self.microphone(now))?;
        let id = (self.talk.start(mic.rate, capsule(), &mut (client, link)))
            .ok_or(VoiceStage::NotConnected)?;
        log::info!("voice: utterance {id} at {} Hz", mic.rate);
        self.mic = Some(mic);
        self.link = link;
        self.last = Some(id);
        self.started = now;
        self.toast.show(
            VoiceStage::Listening {
                level: 0,
                seconds_left: None,
            },
            now,
        );
        Ok(())
    }

    /// The microphone, or the stage that says why not: the system's prompt
    /// the first time, how to allow it in Settings after (Android shows the
    /// prompt only so often).
    fn microphone(&mut self, now: Instant) -> Result<Mic, VoiceStage> {
        let failed = |reason: String| VoiceStage::NotSent { reason };
        match permission_granted() {
            Ok(true) => {
                self.prompted = None;
                Mic::open().map_err(|e| {
                    log::warn!("voice: {e}");
                    failed(e)
                })
            }
            Ok(false) if self.asked => Err(VoiceStage::MicrophoneDenied),
            Ok(false) => {
                if let Err(e) = request_permission() {
                    log::warn!("voice: asking for the microphone: {e}");
                }
                self.asked = true;
                self.prompted = Some((now, now + PERMISSION_POLL));
                Err(VoiceStage::AllowMicrophone)
            }
            Err(e) => Err(failed(format!("Microphone permission: {e}"))),
        }
    }

    /// After the prompt: once the microphone is allowed, says so.
    fn permission_answered(&mut self, now: Instant) {
        let Some((since, next)) = self.prompted else {
            return;
        };
        if now < next {
            return;
        }
        if permission_granted().unwrap_or(false) {
            self.prompted = None;
            self.toast.show(VoiceStage::MicrophoneAllowed, now);
        } else if now.duration_since(since) >= PERMISSION_WAIT {
            self.prompted = None;
        } else {
            self.prompted = Some((since, now + PERMISSION_POLL));
        }
    }

    /// What the microphone recorded since the last frame, onto the link.
    fn listen(&mut self, client: &Client, now: Instant) -> Result<(), String> {
        self.samples.clear();
        if let Some(mic) = &mut self.mic {
            mic.take(&mut self.samples)?;
        }
        if let Some(stopped) = self.talk.push(&self.samples, &mut (client, self.link)) {
            self.stopped(Some(stopped), now);
        }
        Ok(())
    }

    /// Released, or at the limit: the rest of the audio, then `End`.
    fn send(&mut self, client: &Client, now: Instant) {
        if let Err(e) = self.listen(client, now) {
            return self.cancel(client, &e, now);
        }
        let stopped = self.talk.finish(&mut (client, self.link));
        self.stopped(stopped, now);
    }

    fn cancel(&mut self, client: &Client, reason: &str, now: Instant) {
        if self.talk.cancel(&mut (client, self.link)).is_some() {
            log::info!("voice: cancelled: {reason}");
            self.stopped(None, now);
            self.toast.show(
                VoiceStage::NotSent {
                    reason: reason.to_string(),
                },
                now,
            );
        }
    }

    fn stopped(&mut self, stopped: Option<Stopped>, now: Instant) {
        self.mic = None;
        self.desktop_ask = None;
        self.gesture.stop();
        let reason = |r: &str| VoiceStage::NotSent {
            reason: r.to_string(),
        };
        let stage = match stopped {
            None => return,
            Some(Stopped::Sent) => VoiceStage::Sending,
            Some(Stopped::Cancelled) => reason("Cancelled"),
            Some(Stopped::TooSlow) => reason("The link is too slow"),
            Some(Stopped::Lost) => reason("The desktop link dropped"),
        };
        log::info!("voice: {stopped:?}");
        self.toast.show(stage, now);
    }

    /// The desktop's progress, queued on the toast. Ignored while the user
    /// is talking, and for an utterance older than the last (one from
    /// before this app started still shows).
    fn status(&mut self, status: Status, now: Instant) {
        let stale = status
            .utterance
            .is_some_and(|u| self.last.is_some_and(|last| u < last));
        let shown = !stale && self.talk.utterance().is_none();
        log::info!(
            "voice: the desktop says {:?} for {:?}{}",
            status.stage,
            status.utterance,
            if shown { "" } else { " (not shown)" }
        );
        if !shown {
            return;
        }
        let step = match status.stage {
            Stage::Heard => Progress::Stage(VoiceStage::Heard),
            Stage::Transcribed { text } => Progress::Transcript(text),
            Stage::Working => Progress::Stage(VoiceStage::Working),
            Stage::Reloaded => Progress::Stage(VoiceStage::Reloaded),
            Stage::Failed { reason } => Progress::Stage(VoiceStage::Failed { reason }),
            Stage::Idle => Progress::Idle,
            Stage::Answered { text } => Progress::Stage(VoiceStage::Answered { text }),
            Stage::Switched { text } => Progress::Stage(VoiceStage::Switched { text }),
        };
        self.toast.progress(step, now);
    }
}

/// Why the desktop's ask could not open the mic, as its page says it.
fn refusal(stage: &VoiceStage) -> String {
    match stage {
        VoiceStage::AllowMicrophone => "Allow the microphone in the headset, then try again".into(),
        VoiceStage::MicrophoneDenied => {
            "The microphone is off: allow it for Functor in the headset's Settings".into()
        }
        VoiceStage::NotSent { reason } => reason.clone(),
        _ => "The headset could not open its microphone".into(),
    }
}

/// What the user was looking at as they started speaking: the frame (as
/// `/state` numbers it), game time, head and grip poses (as
/// `/state.input.xr` reports them), the game's `pointingAt` answer and the
/// `spot` aimed at; `asked`, the desktop's ask it answers.
pub fn capsule(
    frame: u64,
    tts: f64,
    xr: Option<&XrInputSnapshot>,
    pointing_at: Option<String>,
    spot: Option<Aimed>,
    asked: Option<u64>,
) -> String {
    let pose = |p: Option<TrackingPose>| {
        p.map(|p| Pose {
            position: p.position,
            orientation: p.orientation,
        })
    };
    Capsule {
        frame: Some(frame),
        tts: Some(tts),
        head: pose(xr.and_then(|x| x.head)),
        left: pose(xr.and_then(|x| x.left.grip)),
        right: pose(xr.and_then(|x| x.right.grip)),
        pointing_at,
        spot: spot.map(|spot| Spot {
            position: spot.position,
            code: spot.code.map(|c| SpotCode { shape: c.shape, within: c.within, file: c.file, line: c.line }),
        }),
        asked,
    }
    .to_json()
}

/// The open microphone. Closed (and stopped) on drop.
struct Mic {
    rate: u32,
    source: Source,
}

enum Source {
    Aaudio {
        input: Stream,
        channels: usize,
        buffer: Vec<i16>,
        /// Since opening: for the log when it closes.
        opened: Instant,
        first: Option<Duration>,
        frames: usize,
        peak: u16,
    },
    /// `debug.functor.voice_tone`: a 440 Hz tone instead of the microphone,
    /// for on-device tests nobody is speaking in. Debug builds only; a
    /// system property, so nothing over the link can turn it on.
    Tone { since: Instant, taken: u64 },
}

impl Mic {
    /// The test tone, when set.
    fn tone() -> Option<Mic> {
        (cfg!(debug_assertions)
            && crate::system_property("debug.functor.voice_tone").as_deref() == Some("1"))
        .then(|| Mic {
            rate: functor_device_link::voice::SAMPLE_RATE,
            source: Source::Tone {
                since: Instant::now(),
                taken: 0,
            },
        })
    }

    /// The microphone, recording; `Err` names what failed.
    fn open() -> Result<Mic, String> {
        let input = Stream::microphone()?;
        let rate = input.rate();
        let channels = input.channels();
        Ok(Mic {
            rate,
            source: Source::Aaudio {
                // A second of audio: more than one frame ever waits.
                buffer: vec![0; rate as usize * channels],
                input,
                channels,
                opened: Instant::now(),
                first: None,
                frames: 0,
                peak: 0,
            },
        })
    }

    /// What it recorded since the last call, first channel only, appended
    /// to `out`.
    fn take(&mut self, out: &mut Vec<i16>) -> Result<(), String> {
        let start = out.len();
        match &mut self.source {
            Source::Aaudio {
                input,
                channels,
                buffer,
                opened,
                first,
                frames,
                peak,
            } => {
                let read = input.read(buffer, *channels)?;
                out.extend(buffer[..read * *channels].iter().step_by(*channels));
                if read > 0 {
                    first.get_or_insert_with(|| opened.elapsed());
                }
                *frames += read;
                *peak = out[start..].iter().map(|s| s.unsigned_abs()).fold(*peak, u16::max);
            }
            Source::Tone { since, taken } => {
                let due = (since.elapsed().as_secs_f64() * self.rate as f64) as u64;
                out.extend((*taken..due).map(|i| {
                    let t = i as f32 / self.rate as f32;
                    (8000.0 * (t * 440.0 * std::f32::consts::TAU).sin()) as i16
                }));
                *taken = due;
            }
        }
        Ok(())
    }
}

impl Capture for Mic {
    fn rate(&self) -> u32 {
        self.rate
    }

    fn take(&mut self, out: &mut Vec<i16>) -> Result<(), String> {
        Mic::take(self, out)
    }
}

impl Drop for Mic {
    fn drop(&mut self) {
        if let Source::Aaudio {
            opened,
            first,
            frames,
            peak,
            ..
        } = &self.source
        {
            log::info!(
                "voice: microphone open {:.2} s, first audio after {first:?}, {:.2} s of audio at {} Hz, peak {peak}",
                opened.elapsed().as_secs_f32(),
                *frames as f32 / self.rate as f32,
                self.rate
            );
        }
    }
}

/// The open speaker: the reply's samples to its [`Stream`]. Closed (and
/// silent) on drop.
struct Speaker {
    output: Stream,
    rate: u32,
    channels: usize,
    /// The samples being written, one per channel.
    frames: Vec<i16>,
    /// When it last had something to play.
    busy: Instant,
}

impl Speaker {
    fn open(now: Instant) -> Result<Speaker, String> {
        let output = Stream::speaker()?;
        Ok(Speaker {
            rate: output.rate(),
            channels: output.channels(),
            output,
            frames: Vec::new(),
            busy: now,
        })
    }

    /// Writes as much of what `player` has pending as the stream takes now.
    fn play(&mut self, player: &mut Player) -> Result<(), String> {
        // No more than the stream holds.
        let pending = player.pending();
        let pending = &pending[..pending.len().min(SPEAKER_BUFFER)];
        if pending.is_empty() {
            return Ok(());
        }
        self.frames.clear();
        for sample in pending {
            self.frames
                .extend(std::iter::repeat_n(*sample, self.channels));
        }
        let wrote = self.output.write(&self.frames, self.channels)?;
        player.played(wrote);
        Ok(())
    }
}

/// An AAudio stream (16-bit, mono, 16 kHz asked for; the device may give
/// another rate or more channels), started; closed on drop. Straight on the
/// NDK: the `ndk` crate's `AudioStream::read` takes any non-zero result, a
/// frame count included, for an error.
struct Stream {
    raw: *mut ffi::AAudioStream,
    /// `Microphone` or `Speaker`, for its errors.
    what: &'static str,
}

impl Stream {
    /// About a second of room at any rate the device picks (AAudio clamps
    /// it): a frame that stalls loses no audio (the default holds about
    /// 0.3 s).
    fn microphone() -> Result<Stream, String> {
        Stream::open("Microphone", ffi::AAUDIO_DIRECTION_INPUT, 48_000)
    }

    /// [`SPEAKER_BUFFER`] of room.
    fn speaker() -> Result<Stream, String> {
        Stream::open(
            "Speaker",
            ffi::AAUDIO_DIRECTION_OUTPUT,
            SPEAKER_BUFFER as i32,
        )
    }

    fn open(what: &'static str, direction: u32, capacity: i32) -> Result<Stream, String> {
        let input = direction == ffi::AAUDIO_DIRECTION_INPUT;
        // SAFETY: the builder is used only between its creation and delete;
        // the stream is owned by `Stream` once opened.
        unsafe {
            let mut builder = std::ptr::null_mut();
            check(
                &format!("{what} create"),
                ffi::AAudio_createStreamBuilder(&mut builder),
            )?;
            ffi::AAudioStreamBuilder_setDirection(builder, direction as _);
            ffi::AAudioStreamBuilder_setFormat(builder, ffi::AAUDIO_FORMAT_PCM_I16 as _);
            ffi::AAudioStreamBuilder_setChannelCount(builder, 1);
            ffi::AAudioStreamBuilder_setSampleRate(
                builder,
                functor_device_link::voice::SAMPLE_RATE as i32,
            );
            if input {
                ffi::AAudioStreamBuilder_setInputPreset(
                    builder,
                    ffi::AAUDIO_INPUT_PRESET_VOICE_RECOGNITION as _,
                );
            }
            ffi::AAudioStreamBuilder_setSharingMode(builder, ffi::AAUDIO_SHARING_MODE_SHARED as _);
            ffi::AAudioStreamBuilder_setBufferCapacityInFrames(builder, capacity);
            let mut raw = std::ptr::null_mut();
            let opened = ffi::AAudioStreamBuilder_openStream(builder, &mut raw);
            ffi::AAudioStreamBuilder_delete(builder);
            check(&format!("{what} open"), opened)?;
            let stream = Stream { raw, what };
            // Written once a frame: all of its capacity in use, not the
            // default (as little as a burst), so a late frame leaves no gap.
            if !input {
                let size = ffi::AAudioStream_getBufferCapacityInFrames(raw);
                let set = ffi::AAudioStream_setBufferSizeInFrames(raw, size);
                check(&format!("{what} buffer"), set.min(0))?;
            }
            check(
                &format!("{what} start"),
                ffi::AAudioStream_requestStart(raw),
            )?;
            Ok(stream)
        }
    }

    fn rate(&self) -> u32 {
        // SAFETY: an open stream.
        unsafe { ffi::AAudioStream_getSampleRate(self.raw) }.max(1) as u32
    }

    fn channels(&self) -> usize {
        // SAFETY: an open stream.
        unsafe { ffi::AAudioStream_getChannelCount(self.raw) }.max(1) as usize
    }

    /// Reads what is waiting into `buffer` without blocking: the frames read.
    fn read(&mut self, buffer: &mut [i16], channels: usize) -> Result<usize, String> {
        let frames = (buffer.len() / channels) as i32;
        // SAFETY: `buffer` holds `frames * channels` samples.
        let read =
            unsafe { ffi::AAudioStream_read(self.raw, buffer.as_mut_ptr().cast(), frames, 0) };
        check(&format!("{} read", self.what), read.min(0))?;
        Ok(read as usize)
    }

    /// Writes what the stream has room for from `samples` without
    /// blocking: the frames written.
    fn write(&mut self, samples: &[i16], channels: usize) -> Result<usize, String> {
        let frames = (samples.len() / channels) as i32;
        // SAFETY: `samples` holds `frames * channels` samples.
        let wrote =
            unsafe { ffi::AAudioStream_write(self.raw, samples.as_ptr().cast(), frames, 0) };
        check(&format!("{} write", self.what), wrote.min(0))?;
        Ok(wrote as usize)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: opened by `Stream::open`, closed once.
        unsafe { ffi::AAudioStream_close(self.raw) };
    }
}

/// An AAudio result: `Ok` for `AAUDIO_OK`, else what failed and its name
/// (`Microphone read: AAUDIO_ERROR_DISCONNECTED`).
fn check(what: &str, result: ffi::aaudio_result_t) -> Result<(), String> {
    if result == ffi::AAUDIO_OK as ffi::aaudio_result_t {
        return Ok(());
    }
    // SAFETY: AAudio returns a static string for any result.
    let name = unsafe { std::ffi::CStr::from_ptr(ffi::AAudio_convertResultToText(result)) };
    Err(format!("{what}: {}", name.to_string_lossy()))
}

/// Whether the app holds `RECORD_AUDIO` (false if it can't tell).
pub fn microphone_allowed() -> bool {
    permission_granted().unwrap_or(false)
}

/// Whether the app holds `RECORD_AUDIO`.
fn permission_granted() -> jni::errors::Result<bool> {
    with_activity(|env, activity| {
        let name = env.new_string(PERMISSION)?;
        Ok(env
            .call_method(
                activity,
                jni_str!("checkSelfPermission"),
                jni_sig!("(Ljava/lang/String;)I"),
                &[JValue::Object(&name)],
            )?
            .i()?
            == 0)
    })
}

/// Shows the system's microphone prompt (if the user has not turned it off
/// for good); the answer is read back with [`permission_granted`].
fn request_permission() -> jni::errors::Result<()> {
    with_activity(|env, activity| {
        let name = env.new_string(PERMISSION)?;
        let names = env.new_object_array(1, jni_str!("java/lang/String"), &name)?;
        env.call_method(
            activity,
            jni_str!("requestPermissions"),
            jni_sig!("([Ljava/lang/String;I)V"),
            &[JValue::Object(&names), JValue::Int(1)],
        )?;
        Ok(())
    })
}

fn with_activity<T>(
    f: impl FnOnce(&mut jni::Env, &JObject) -> jni::errors::Result<T>,
) -> jni::errors::Result<T> {
    let context = ndk_context::android_context();
    // SAFETY: the VM and the activity outlive the app's frames.
    let vm = unsafe { jni::JavaVM::from_raw(context.vm().cast()) };
    vm.attach_current_thread(|env| {
        let activity = unsafe { JObject::from_raw(env, context.context().cast()) };
        f(env, &activity)
    })
}
