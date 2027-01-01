//! The Quest's sound engine, without its device: [`Player`] on the frame
//! thread turns one-shots and the soundscape into voices, and [`Mixer`] in
//! the device's audio callback sums them. Two bounded wait-free rings join
//! them, so the callback never allocates, frees or waits.
//!
//! Sounds decode once, on one thread in turn, to [`RATE`]; a repeat shares
//! the samples. Pan and distance are the shared [`gains`].
//!
//! A `playThen` that is dropped never reports, as on desktop.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Cursor;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use rtrb::{Consumer, Producer, PushError, RingBuffer};

use crate::asset::AssetCache;
use crate::audio::{
    gains, reconcile, record_one_shot, sound_bytes_if_current, AudioCommand, AudioScene, AudioSource, Listener,
    SceneUpdate,
};

/// The mix's sample rate; its output is interleaved stereo.
pub const RATE: u32 = 48_000;
/// Voices at once; a one-shot past them is dropped.
pub const MAX_VOICES: usize = 128;
/// Frames a gain change, a loop's start or a stop fades over (5 ms).
const RAMP: u32 = RATE / 200;
/// Frames the limiter holds after a peak (10 ms, a 50 Hz wave's half): let go
/// between a wave's peaks, it would flatten each one.
const HOLD: u32 = RATE / 100;
/// How fast it then lets go, per frame (about 100 ms).
const RELEASE: f32 = 10.0 / RATE as f32;
/// Commands waiting for the callback; more wait in [`Player`].
const QUEUE: usize = 1024;
/// How long a sound that failed to load stays failed before another try.
const RETRY: Duration = Duration::from_secs(1);
/// Sample rates a file may claim: a tiny one would resample to gigabytes.
const RATES: std::ops::RangeInclusive<u32> = 4_000..=384_000;
/// The longest sound, decoded: 5 minutes of stereo at [`RATE`] is 115 MB.
const MAX_SECONDS: usize = 300;
/// Bound intermediate PCM as well as sounds in the cache, mixer and queues.
const MAX_INPUT_SAMPLES: usize = 128 * 1024 * 1024 / size_of::<f32>();
const MAX_LIVE_SAMPLES: usize = 256 * 1024 * 1024 / size_of::<f32>();
/// Read errors in a row that end a damaged file.
const MAX_ERRORS: u32 = 3;

/// Decoded samples at [`RATE`], interleaved when stereo.
#[derive(Debug)]
pub struct Sound {
    samples: Vec<f32>,
    stereo: bool,
}

impl Sound {
    fn frames(&self) -> usize {
        self.samples.len() / if self.stereo { 2 } else { 1 }
    }

    fn frame(&self, at: usize) -> [f32; 2] {
        if self.stereo {
            [self.samples[at * 2], self.samples[at * 2 + 1]]
        } else {
            [self.samples[at]; 2]
        }
    }

    /// Decodes a WAV or Ogg Vorbis file, resampled to [`RATE`]. Channels past
    /// the second are dropped. `name` is for the log.
    /// None means other live sounds currently occupy the required space.
    fn decode(name: &str, bytes: Vec<u8>, available: usize) -> Result<Option<Sound>, String> {
        use symphonia::core::errors::Error;
        use symphonia::core::formats::FormatOptions;
        use symphonia::core::io::MediaSourceStream;

        let source = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
        let gapless = FormatOptions { enable_gapless: true, ..Default::default() };
        let mut format = symphonia::default::get_probe()
            .format(&Default::default(), source, &gapless, &Default::default())
            .map_err(|e| e.to_string())?
            .format;
        let track = format.default_track().ok_or("no audio track")?;
        let id = track.id;
        let mut decoder = symphonia::default::get_codecs()
            .make(&track.codec_params, &Default::default())
            .map_err(|e| e.to_string())?;

        let mut samples = Vec::new();
        // The first packet's rate and channels; `buffer` is reused.
        let mut spec = None;
        let mut buffer = None;
        let mut errors = 0;
        loop {
            let packet = match format.next_packet() {
                Ok(packet) => packet,
                Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                // Damaged: read on if it can, else keep what there is.
                Err(e) => {
                    log::warn!("[audio] '{name}': {e}");
                    errors += 1;
                    if errors == MAX_ERRORS {
                        break;
                    }
                    continue;
                }
            };
            errors = 0;
            if packet.track_id() != id {
                continue;
            }
            let decoded = match decoder.decode(&packet) {
                Ok(decoded) => decoded,
                // A damaged packet is skipped.
                Err(Error::DecodeError(_)) => continue,
                Err(e) => return Err(e.to_string()),
            };
            if *spec.get_or_insert(*decoded.spec()) != *decoded.spec() {
                return Err("its sample rate or channels change midway".to_string());
            }
            let rate = decoded.spec().rate;
            if !RATES.contains(&rate) {
                return Err(format!("its sample rate is {rate} Hz"));
            }
            let channels = decoded.spec().channels.count();
            if channels == 0 || decoded.capacity() > MAX_INPUT_SAMPLES / channels {
                return Err("invalid audio packet size".to_string());
            }
            let frames = samples.len() / channels + decoded.frames();
            if frames > MAX_SECONDS * rate as usize {
                return Err(format!("it is longer than {MAX_SECONDS} s"));
            }
            let output = (frames as u64 * RATE as u64).div_ceil(rate as u64);
            if output * channels.min(2) as u64 > available as u64 {
                return Ok(None);
            }
            let buffer = buffer.get_or_insert_with(|| {
                symphonia::core::audio::SampleBuffer::<f32>::new(
                    decoded.capacity() as u64,
                    *decoded.spec(),
                )
            });
            // Leave room for the conversion packet. Vec's default doubling
            // can overshoot the source budget on the last growth.
            let limit = MAX_INPUT_SAMPLES - buffer.capacity();
            let needed = frames * channels;
            if needed > limit {
                return Err("too much source PCM".to_string());
            }
            if needed > samples.capacity() {
                let capacity = needed.max(samples.capacity() * 2).min(limit);
                samples.reserve_exact(capacity - samples.len());
            }
            buffer.copy_interleaved_ref(decoded);
            samples.extend_from_slice(buffer.samples());
        }
        let spec = spec.ok_or("no audio")?;
        Sound::new(&samples, spec.channels.count(), spec.rate).map(Some)
    }

    /// Interleaved `samples` at `rate`, resampled linearly (as rodio does).
    fn new(samples: &[f32], channels: usize, rate: u32) -> Result<Sound, String> {
        let frames = samples.len() / channels.max(1);
        if frames == 0 {
            return Err("no audio".to_string());
        }
        let kept = channels.min(2);
        // A NaN from a float WAV would reach the output.
        let sample = |frame: usize, channel: usize| {
            let s = samples[frame.min(frames - 1) * channels + channel];
            if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 }
        };
        let (from, to) = (rate as u64, RATE as u64);
        let length = ((frames as u64 * to).div_ceil(from)) as usize;
        let mut out = Vec::with_capacity(length * kept);
        for i in 0..length as u64 {
            let at = (i * from / to) as usize;
            let between = (i * from % to) as f32 / to as f32;
            for channel in 0..kept {
                let (a, b) = (sample(at, channel), sample(at + 1, channel));
                out.push(a + (b - a) * between);
            }
        }
        Ok(Sound { samples: out, stereo: kept == 2 })
    }
}

/// What [`Player`] asks of [`Mixer`]. `gains` are left and right.
enum Command {
    Play(Voice),
    Gains { id: u64, gains: [f32; 2] },
    /// Fade a voice out and end it.
    Stop { id: u64 },
}

/// A voice that ended, with its samples: freed off the audio thread.
struct Ended {
    id: u64,
    _sound: Arc<Sound>,
}

struct Voice {
    id: u64,
    sound: Arc<Sound>,
    /// The next frame to play.
    at: usize,
    looping: bool,
    /// A positioned voice: a stereo sound is mixed down before its pan.
    mono: bool,
    gains: [f32; 2],
    /// Where `gains` is heading, by `step` a frame for `ramp` frames.
    target: [f32; 2],
    step: [f32; 2],
    ramp: u32,
    stopping: bool,
}

impl Voice {
    fn fade(&mut self, target: [f32; 2]) {
        self.target = target;
        self.step = [0, 1].map(|c| (target[c] - self.gains[c]) / RAMP as f32);
        self.ramp = RAMP;
    }

    /// Adds the voice to `out`; whether it plays on.
    fn mix(&mut self, out: &mut [f32]) -> bool {
        let frames = self.sound.frames();
        for out in out.chunks_exact_mut(2) {
            if self.ramp > 0 {
                self.ramp -= 1;
                self.gains = if self.ramp == 0 {
                    self.target
                } else {
                    [0, 1].map(|c| self.gains[c] + self.step[c])
                };
            }
            let [mut left, mut right] = self.sound.frame(self.at);
            if self.mono {
                left = (left + right) * 0.5;
                right = left;
            }
            out[0] += left * self.gains[0];
            out[1] += right * self.gains[1];
            self.at += 1;
            if self.at == frames {
                if !self.looping {
                    return false;
                }
                self.at = 0;
            }
        }
        !(self.stopping && self.ramp == 0)
    }
}

/// The audio callback's half: the playing voices.
pub struct Mixer {
    commands: Consumer<Command>,
    ended: Producer<Ended>,
    voices: Vec<Voice>,
    /// The limiter's gain, 1 while the mix fits.
    limit: f32,
    /// Frames until it may let go.
    hold: u32,
}

impl Mixer {
    /// Fills `out` (interleaved stereo at [`RATE`]) with the next frames.
    pub fn render(&mut self, out: &mut [f32]) {
        while let Ok(command) = self.commands.pop() {
            match command {
                // `Player` keeps at most `MAX_VOICES`, this Vec's capacity.
                Command::Play(voice) => self.voices.push(voice),
                Command::Gains { id, gains } => {
                    if let Some(voice) = self.voices.iter_mut().find(|v| v.id == id && !v.stopping) {
                        voice.fade(gains);
                    }
                }
                Command::Stop { id } => {
                    if let Some(voice) = self.voices.iter_mut().find(|v| v.id == id) {
                        voice.fade([0.0; 2]);
                        voice.stopping = true;
                    }
                }
            }
        }

        out.fill(0.0);
        let mut i = 0;
        while i < self.voices.len() {
            if self.voices[i].mix(out) {
                i += 1;
            } else {
                let voice = self.voices.swap_remove(i);
                // Room for every voice, so this never fails.
                let _ = self.ended.push(Ended { id: voice.id, _sound: voice.sound });
            }
        }

        // A mix past full scale is turned down at once, then let back up
        // slowly, both channels alike.
        for frame in out.chunks_exact_mut(2) {
            let peak = frame[0].abs().max(frame[1].abs());
            if peak * self.limit >= 1.0 {
                self.limit = 1.0 / peak;
                self.hold = HOLD;
            } else if self.hold > 0 {
                self.hold -= 1;
            } else {
                self.limit += (1.0 - self.limit) * RELEASE;
            }
            for sample in frame {
                *sample = (*sample * self.limit).clamp(-1.0, 1.0);
            }
        }
    }
}

/// A sound's samples, or where they are.
#[derive(Clone)]
enum Load {
    /// Decoding, under this ticket: a result for an older one is stale.
    Decoding(u64),
    /// Evicted on the host reply. Bound the wait if the host disappears.
    Fetching(Instant),
    Ready(Arc<Sound>),
    /// Retry only after a voice ends or a file changes.
    Full,
    /// Transient read errors retry without a file change.
    Failed(Option<Instant>),
}

/// A live soundscape voice.
struct LoopVoice {
    source: AudioSource,
    id: u64,
    /// The gains last sent.
    gains: [f32; 2],
}

/// The frame thread's half: what to play, and from where it is heard.
pub struct Player {
    commands: Producer<Command>,
    /// Commands the queue had no room for, in order.
    outbox: VecDeque<Command>,
    ended: Consumer<Ended>,
    next_id: u64,
    /// Older voices already have a stop queued, even while the callback sleeps.
    retired_before: u64,
    /// Every voice the mixer has or will get, with its `playThen` token.
    live: HashMap<u64, Option<u64>>,
    /// The soundscape, by key.
    voices: HashMap<String, LoopVoice>,
    listener: Listener,
    sounds: HashMap<String, Load>,
    at_capacity: bool,
    released_before: u64,
    /// The decode thread's inbox (path and ticket) and its results. It ends
    /// with the inbox.
    session: Arc<()>,
    decodes: mpsc::SyncSender<DecodeRequest>,
    decoded: mpsc::Receiver<Decoded>,
    /// One-shots waiting for their sound to decode: per sound, every
    /// `playThen` and the newest of the others.
    waiting: Vec<AudioCommand>,
    /// Sounds whose failure was logged.
    warned: HashSet<String>,
    /// Whether a device is open: without one, one-shots drop.
    pub output: bool,
}

/// A decode's path, ticket and result.
type Decoded = (String, u64, DecodeResult);

enum DecodeResult {
    Ready(Arc<Sound>),
    Fetching,
    Full,
    Transient(String),
    Invalid(String),
}

type DecodeRequest = (String, u64, std::sync::Weak<()>);

/// Starts the decode thread. If it can't start, asking it fails.
fn decoder(cache: Arc<AssetCache>, limit: usize) -> (mpsc::SyncSender<DecodeRequest>, mpsc::Receiver<Decoded>) {
    let (asks, asked) = mpsc::sync_channel::<DecodeRequest>(MAX_VOICES);
    let (done, decoded) = mpsc::sync_channel(MAX_VOICES);
    let spawned = std::thread::Builder::new().name("functor-sound".to_string()).spawn(move || {
        crate::jobs::lower_priority();
        // Count a shared sound once, even after eviction while it still plays.
        let mut live = Vec::<std::sync::Weak<Sound>>::new();
        for (name, ticket, session) in asked {
            // Never start a queued read for a retired project.
            if session.strong_count() == 0 {
                continue;
            }
            let began = Instant::now();
            live.retain(|s| s.strong_count() != 0);
            let used: usize = live.iter().filter_map(|s| s.upgrade()).map(|s| s.samples.capacity()).sum();
            let reader = crate::storage::project_reader();
            let mut read = false;
            let sound = caught(|| {
                let bytes = sound_bytes_if_current(&cache, reader.as_deref(), &name, &|| session.strong_count() != 0)?;
                read = true;
                Sound::decode(&name, bytes, limit.saturating_sub(used))
            });
            let sound = match sound {
                Err(e) if read => DecodeResult::Invalid(e),
                Err(_) if reader.is_some_and(|r| r.pending(&name)) => DecodeResult::Fetching,
                Err(e) => DecodeResult::Transient(e),
                Ok(None) => DecodeResult::Full,
                Ok(Some(sound)) => {
                    let sound = Arc::new(sound);
                    live.push(Arc::downgrade(&sound));
                    DecodeResult::Ready(sound)
                }
            };
            if let DecodeResult::Ready(sound) = &sound {
                let seconds = sound.frames() as f32 / RATE as f32;
                log::info!("[audio] decoded '{name}' ({seconds:.2} s) in {:?}", began.elapsed());
            }
            let _ = done.send((name, ticket, sound));
        }
    });
    if let Err(e) = spawned {
        log::warn!("[audio] no decode thread: {e}");
    }
    (asks, decoded)
}

/// `decode`'s result; a panic in it fails that sound alone.
fn caught(decode: impl FnOnce() -> Result<Option<Sound>, String>) -> Result<Option<Sound>, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(decode))
        .unwrap_or_else(|_| Err("the decoder panicked".to_string()))
}

/// A player and the mixer it feeds.
pub fn player(asset_cache: Arc<AssetCache>) -> (Player, Mixer) {
    let (commands, queued) = RingBuffer::new(QUEUE);
    let (ending, ended) = RingBuffer::new(MAX_VOICES);
    let (decodes, decoded) = decoder(asset_cache, MAX_LIVE_SAMPLES);
    let player = Player {
        commands,
        outbox: VecDeque::new(),
        ended,
        next_id: 0,
        retired_before: 0,
        live: HashMap::new(),
        voices: HashMap::new(),
        listener: Listener::from_eye_target_up([0.0; 3], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        sounds: HashMap::new(),
        at_capacity: false,
        released_before: 0,
        session: Arc::new(()),
        decodes,
        decoded,
        waiting: Vec::new(),
        warned: HashSet::new(),
        output: false,
    };
    let mixer = Mixer {
        commands: queued,
        ended: ending,
        voices: Vec::with_capacity(MAX_VOICES),
        limit: 1.0,
        hold: 0,
    };
    (player, mixer)
}

impl Player {
    /// The `playThen` tokens that finished since the last call.
    pub fn finished(&mut self) -> Vec<u64> {
        let mut tokens = Vec::new();
        while let Ok(voice) = self.ended.pop() {
            if let Some(token) = self.live.remove(&voice.id).flatten() {
                tokens.push(token);
            }
            self.released_before = self.next_id;
            if self.at_capacity {
                self.retry_full();
            }
        }
        tokens
    }

    /// Back from a pause: what it left waiting, and the `one_shots` queued
    /// before and during it, don't burst out. The game may be waiting for a
    /// `playThen`, so those still play.
    pub fn resumed(&mut self, one_shots: Vec<AudioCommand>) {
        self.waiting.extend(one_shots);
        let mut kept = 0;
        self.waiting.retain(|command| {
            let AudioCommand::PlayOneShot { token, .. } = command;
            if token.is_none() || kept == MAX_VOICES {
                record_one_shot(command, false);
                return false;
            }
            kept += 1;
            true
        });
    }

    /// One rendered frame: its listener, its one-shots (each counted in
    /// `/state.audio`) and the soundscape it wants.
    pub fn frame(
        &mut self,
        listener: Listener,
        one_shots: Vec<AudioCommand>,
        scene: Option<&AudioScene>,
    ) {
        self.listener = listener;
        self.land_decodes();
        for command in std::mem::take(&mut self.waiting).into_iter().chain(one_shots) {
            self.play(command);
        }
        if let Some(scene) = scene {
            self.reconcile_scene(scene);
        } else if !self.voices.is_empty() {
            self.reconcile_scene(&AudioScene::new(Vec::new()));
        }
        self.flush();
        // Loops follow their source and the listener. Behind a full queue
        // they catch up later instead of piling up.
        if self.outbox.is_empty() {
            for voice in self.voices.values_mut() {
                let gains = gains(&self.listener, voice.source.gain, voice.source.position);
                if gains != voice.gains {
                    voice.gains = gains;
                    self.outbox.push_back(Command::Gains { id: voice.id, gains });
                }
            }
            self.flush();
        }
    }

    fn retry_full(&mut self) {
        self.sounds.retain(|_, load| !matches!(load, Load::Full));
        self.at_capacity = false;
    }

    /// The previous project resumed after a failed load. Its host requests
    /// were cleared by the attempted session switch.
    pub fn retry_reads(&mut self) {
        self.session = Arc::new(());
        self.sounds.retain(|_, load| !matches!(load, Load::Fetching(_) | Load::Decoding(_)));
    }

    /// Forget a sound whose bytes changed: one-shots in flight finish, loops
    /// restart with the new bytes.
    pub fn evict_asset(&mut self, path: &str) {
        if self.at_capacity {
            self.retry_full();
        }
        self.released_before = self.next_id;
        self.sounds.remove(path);
        self.warned.remove(path);
        let stale = self.voices.iter().filter(|(_, voice)| voice.source.sound == path);
        let stale: Vec<String> = stale.map(|(key, _)| key.clone()).collect();
        for key in stale {
            self.stop(&key);
        }
    }

    /// Forget every sound: another project may use the same paths.
    pub fn evict_all(&mut self) {
        self.session = Arc::new(());
        self.sounds.clear();
        self.at_capacity = false;
        self.warned.clear();
        for command in self.waiting.drain(..) {
            record_one_shot(&command, false);
        }
        self.voices.clear();
        for (&id, token) in &mut self.live {
            if id >= self.retired_before {
                *token = None;
                self.outbox.push_back(Command::Stop { id });
            }
        }
        self.retired_before = self.next_id;
        self.flush();
    }

    fn play(&mut self, command: AudioCommand) {
        let AudioCommand::PlayOneShot { token, sound, gain, position } = &command;
        if !self.output || (self.waiting.len() >= MAX_VOICES && !self.sounds.contains_key(sound)) {
            return record_one_shot(&command, false);
        }
        let sound = match self.sound(sound) {
            Load::Decoding(_) | Load::Fetching(_) => return self.wait(command),
            Load::Full | Load::Failed(_) => return record_one_shot(&command, false),
            Load::Ready(sound) => sound,
        };
        let gains = gains(&self.listener, *gain, *position);
        let started = self.start(sound, gains, position.is_some(), false, *token);
        record_one_shot(&command, started.is_some());
    }

    /// Hold a one-shot until its sound decodes. Those fired meanwhile would
    /// all start on one frame, so only the newest is kept.
    fn wait(&mut self, command: AudioCommand) {
        let AudioCommand::PlayOneShot { token, sound: wanted, .. } = &command;
        if token.is_none() {
            let older = self.waiting.iter().position(|waiting| {
                let AudioCommand::PlayOneShot { token, sound, .. } = waiting;
                token.is_none() && sound == wanted
            });
            if let Some(older) = older {
                record_one_shot(&self.waiting.remove(older), false);
            }
        }
        if self.waiting.len() >= MAX_VOICES {
            return record_one_shot(&command, false);
        }
        self.waiting.push(command);
    }

    fn reconcile_scene(&mut self, scene: &AudioScene) {
        let live = self.voices.iter().map(|(key, voice)| (key.clone(), voice.source.clone())).collect();
        for update in reconcile(&live, scene) {
            match update {
                // Not yet decoded, it is asked for again next frame.
                SceneUpdate::Spawn(source) => self.spawn(source),
                SceneUpdate::Update(source) => {
                    if let Some(voice) = self.voices.get_mut(&source.key) {
                        voice.source = source;
                    }
                }
                SceneUpdate::Stop(key) => self.stop(&key),
            }
        }
    }

    fn spawn(&mut self, source: AudioSource) {
        let Load::Ready(sound) = self.sound(&source.sound) else { return };
        let gains = gains(&self.listener, source.gain, source.position);
        if let Some(id) = self.start(sound, gains, source.position.is_some(), true, None) {
            self.voices.insert(source.key.clone(), LoopVoice { source, id, gains });
        }
    }

    fn stop(&mut self, key: &str) {
        if let Some(voice) = self.voices.remove(key) {
            self.outbox.push_back(Command::Stop { id: voice.id });
        }
    }

    /// Queue a voice; `None` when [`MAX_VOICES`] are playing.
    fn start(
        &mut self,
        sound: Arc<Sound>,
        gains: [f32; 2],
        mono: bool,
        looping: bool,
        token: Option<u64>,
    ) -> Option<u64> {
        if self.live.len() >= MAX_VOICES {
            return None;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.live.insert(id, token);
        let mut voice = Voice {
            id,
            sound,
            at: 0,
            looping,
            mono,
            gains,
            target: gains,
            step: [0.0; 2],
            ramp: 0,
            stopping: false,
        };
        // A loop may start mid-wave; a one-shot keeps its attack.
        if looping {
            voice.gains = [0.0; 2];
            voice.fade(gains);
        }
        self.outbox.push_back(Command::Play(voice));
        Some(id)
    }

    fn flush(&mut self) {
        while let Some(command) = self.outbox.pop_front() {
            if let Err(PushError::Full(command)) = self.commands.push(command) {
                return self.outbox.push_front(command);
            }
        }
    }

    /// `path`'s samples, starting a decode the first time (and again some
    /// time after a failure: a missing file may have arrived).
    fn sound(&mut self, path: &str) -> Load {
        match self.sounds.get(path) {
            Some(Load::Fetching(at)) if at.elapsed() >= Duration::from_secs(30) => {
                let failed = self.failed(path, "host file request timed out");
                self.sounds.insert(path.to_string(), failed.clone());
                return failed;
            }
            Some(Load::Failed(Some(at))) if at.elapsed() >= RETRY => {}
            Some(load) => return load.clone(),
            None => {}
        }
        let ticket = self.next_id;
        self.next_id += 1;
        let load = match self.decodes.try_send((path.to_string(), ticket, Arc::downgrade(&self.session))) {
            Ok(()) => Load::Decoding(ticket),
            Err(mpsc::TrySendError::Full(_)) => return Load::Full,
            Err(mpsc::TrySendError::Disconnected(_)) => self.failed(path, &format!("'{path}': no decode thread")),
        };
        self.sounds.insert(path.to_string(), load.clone());
        load
    }

    fn land_decodes(&mut self) {
        while let Ok((path, ticket, sound)) = self.decoded.try_recv() {
            if matches!(self.sounds.get(&path), Some(Load::Decoding(t)) if *t == ticket) {
                let load = match sound {
                    DecodeResult::Ready(sound) => Load::Ready(sound),
                    DecodeResult::Fetching => Load::Fetching(Instant::now()),
                    DecodeResult::Full => {
                        // Only the cache owns idle samples. Keep voices and shots
                        // whose decode landed earlier in this batch.
                        let before = self.sounds.len();
                        self.sounds.retain(|name, load| {
                            !matches!(load, Load::Ready(sound) if Arc::strong_count(sound) == 1)
                                || self.waiting.iter().any(|cmd| {
                                    let AudioCommand::PlayOneShot { sound, .. } = cmd;
                                    sound == name
                                })
                        });
                        // A voice can finish after the decoder measured usage
                        // but before its refusal reaches the player.
                        if self.sounds.len() < before || ticket < self.released_before {
                            self.sounds.remove(&path);
                            self.sound(&path);
                            continue;
                        }
                        self.at_capacity = true;
                        Load::Full
                    }
                    DecodeResult::Transient(e) => self.failed(&path, &e),
                    DecodeResult::Invalid(e) => {
                        log::warn!("[audio] '{path}': {e}");
                        Load::Failed(None)
                    }
                };
                self.sounds.insert(path, load);
            } else if matches!(sound, DecodeResult::Ready(_)) {
                // A replacement may have been refused while this stale
                // result still counted against the sample budget.
                self.released_before = self.next_id;
            }
        }
    }

    /// Logged once per sound: a missing loop is asked for every frame.
    fn failed(&mut self, path: &str, error: &str) -> Load {
        if self.warned.insert(path.to_string()) {
            log::warn!("[audio] {error}");
        }
        Load::Failed(Some(Instant::now()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{equal_power, one_shot_counts, ONE_SHOTS_TEST_LOCK};

    /// A 16-bit WAV of interleaved `samples`.
    fn wav(samples: &[f32], channels: u16, rate: u32) -> Vec<u8> {
        let data: Vec<u8> =
            samples.iter().flat_map(|s| ((s * 32767.0) as i16).to_le_bytes()).collect();
        let mut wav = b"RIFF".to_vec();
        wav.extend((36 + data.len() as u32).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0");
        wav.extend(channels.to_le_bytes());
        wav.extend(rate.to_le_bytes());
        wav.extend((rate * channels as u32 * 2).to_le_bytes());
        wav.extend((channels * 2).to_le_bytes());
        wav.extend(b"\x10\0data");
        wav.extend((data.len() as u32).to_le_bytes());
        wav.extend(data);
        wav
    }

    /// A player whose cache holds `sounds`, on an open device.
    fn playing(sounds: &[(&str, Vec<u8>)]) -> (Player, Mixer, Arc<AssetCache>) {
        let cache = Arc::new(AssetCache::new());
        for (path, bytes) in sounds {
            cache.replace_uploaded(path, bytes.clone());
        }
        let (mut player, mixer) = player(cache.clone());
        player.output = true;
        (player, mixer, cache)
    }

    /// At the origin facing −Z, so +X is to the right.
    fn ears() -> Listener {
        Listener::from_eye_target_up([0.0; 3], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0])
    }

    fn one_shots(player: &mut Player, commands: Vec<AudioCommand>) {
        player.frame(ears(), commands, None);
    }

    fn scene(sources: &[AudioSource]) -> AudioScene {
        AudioScene::new(sources.to_vec())
    }

    /// Runs frames until every decode asked for has landed.
    fn settle(player: &mut Player, scene: Option<&AudioScene>) {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            player.frame(ears(), Vec::new(), scene);
            if !player.sounds.values().any(|load| matches!(load, Load::Decoding(_))) {
                return;
            }
            assert!(Instant::now() < deadline, "a decode never landed");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn render(mixer: &mut Mixer, frames: usize) -> Vec<[f32; 2]> {
        let mut out = vec![9.0; frames * 2];
        mixer.render(&mut out);
        out.chunks_exact(2).map(|f| [f[0], f[1]]).collect()
    }

    /// The biggest jump between neighbouring samples, either channel.
    fn biggest_step(frames: &[[f32; 2]]) -> f32 {
        let step = |w: &[[f32; 2]]| (w[1][0] - w[0][0]).abs().max((w[1][1] - w[0][1]).abs());
        frames.windows(2).map(step).fold(0.0, f32::max)
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    fn at(sound: &str, x: f32) -> AudioCommand {
        AudioCommand::play_one_shot_at(sound.into(), x, 0.0, 0.0)
    }

    #[test]
    fn a_repeat_overlaps_and_shares_the_decode() {
        let _guard = ONE_SHOTS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (mut player, mut mixer, _) = playing(&[("shot.wav", wav(&[0.25; 1000], 1, RATE))]);
        let shot = || AudioCommand::play_one_shot("shot.wav".into());
        let before = one_shot_counts();
        one_shots(&mut player, vec![shot()]);
        settle(&mut player, None);
        assert!(near(render(&mut mixer, 500)[499][0], 0.25));
        let Load::Ready(first) = player.sound("shot.wav") else { panic!("not decoded") };
        // Ready, it starts on the frame that asks, over the first.
        one_shots(&mut player, vec![shot()]);
        let out = render(&mut mixer, 1000);
        assert!(near(out[0][0], 0.5) && near(out[0][1], 0.5), "{:?}", out[0]);
        assert!(near(out[600][0], 0.25), "only the second is left");
        let Load::Ready(second) = player.sound("shot.wav") else { panic!("not decoded") };
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(one_shot_counts().played, before.played + 2);
        assert_eq!(one_shot_counts().dropped, before.dropped);
    }

    #[test]
    fn missing_sounds_and_a_missing_device_drop() {
        let _guard = ONE_SHOTS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (mut player, _mixer, _) = playing(&[("junk.wav", vec![1, 2, 3]), ("ok.wav", wav(&[0.1; 9], 1, RATE))]);
        let before = one_shot_counts();
        let play = |sound: &str| AudioCommand::play_one_shot(sound.into());
        one_shots(&mut player, vec![play("no/such.wav"), play("junk.wav")]);
        settle(&mut player, None);
        assert!(matches!(player.sound("junk.wav"), Load::Failed(None)));
        assert!(matches!(player.sound("no/such.wav"), Load::Failed(Some(_))));
        player.output = false;
        one_shots(&mut player, vec![play("ok.wav")]);
        let after = one_shot_counts();
        assert_eq!((after.played, after.dropped), (before.played, before.dropped + 3));
    }

    #[test]
    fn voices_past_the_cap_drop() {
        let _guard = ONE_SHOTS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (mut player, mut mixer, _) = playing(&[("a.wav", wav(&[0.001; 100], 1, RATE))]);
        one_shots(&mut player, vec![AudioCommand::play_one_shot("a.wav".into())]);
        settle(&mut player, None);
        render(&mut mixer, 200);
        player.finished();
        let before = one_shot_counts();
        one_shots(&mut player, vec![AudioCommand::play_one_shot("a.wav".into()); MAX_VOICES + 1]);
        let after = one_shot_counts();
        assert_eq!(after.played, before.played + MAX_VOICES as u64);
        assert_eq!(after.dropped, before.dropped + 1);
        // Ended ones make room.
        render(&mut mixer, 200);
        player.finished();
        one_shots(&mut player, vec![AudioCommand::play_one_shot("a.wav".into())]);
        assert_eq!(one_shot_counts().played, after.played + 1);
    }

    #[test]
    fn a_first_decode_keeps_the_newest_shot_and_every_play_then() {
        let _guard = ONE_SHOTS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let near_by = wav(&[0.1; 1000], 1, RATE);
        let (mut player, mut mixer, _) = playing(&[("a.wav", near_by.clone()), ("b.wav", near_by)]);
        let before = one_shot_counts();
        let then = |token| AudioCommand::play_one_shot_token(token, "a.wav".into());
        // One frame's worth, so none can land in between.
        one_shots(
            &mut player,
            vec![at("a.wav", -0.5), then(1), at("b.wav", 0.5), at("a.wav", -0.5), then(2), at("a.wav", 0.5)],
        );
        assert_eq!(one_shot_counts().dropped, before.dropped + 2);
        assert_eq!(player.waiting.len(), 4);
        settle(&mut player, None);
        assert_eq!(one_shot_counts().played, before.played + 4);
        // Both `playThen`s in each ear, then the newest `a` and `b` right.
        let out = render(&mut mixer, 1000)[0];
        assert!(near(out[0], 0.2) && near(out[1], 0.4), "{out:?}");
        assert_eq!(player.finished(), vec![1, 2]);
    }

    #[test]
    fn a_host_reply_resumes_a_waiting_play_then_but_a_new_project_drops_it() {
        let _guard = ONE_SHOTS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (mut player, mut mixer, cache) = playing(&[]);
        let then = |token| AudioCommand::play_one_shot_token(token, "a.wav".into());
        player.sounds.insert("a.wav".into(), Load::Fetching(Instant::now()));
        one_shots(&mut player, vec![then(1)]);
        assert_eq!(player.waiting.len(), 1);
        player.evict_all();
        assert!(player.waiting.is_empty());
        player.sounds.insert("a.wav".into(), Load::Fetching(Instant::now()));
        one_shots(&mut player, vec![then(2)]);
        cache.replace_uploaded("a.wav", wav(&[0.2; 300], 1, RATE));
        player.evict_asset("a.wav");
        settle(&mut player, None);
        render(&mut mixer, 300);
        assert_eq!(player.finished(), vec![2]);
    }

    #[test]
    fn a_pause_drops_what_waited_but_not_play_then_nor_later_shots() {
        let _guard = ONE_SHOTS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (mut player, mut mixer, _) = playing(&[("a.wav", wav(&[0.1; 1000], 1, RATE))]);
        let play = || AudioCommand::play_one_shot("a.wav".into());
        let before = one_shot_counts();
        one_shots(&mut player, vec![play()]);
        player.resumed(vec![play(), AudioCommand::play_one_shot_token(5, "a.wav".into())]);
        assert_eq!(one_shot_counts().dropped, before.dropped + 2);
        one_shots(&mut player, vec![play()]);
        settle(&mut player, None);
        assert_eq!(one_shot_counts().played, before.played + 2);
        assert!(near(render(&mut mixer, 1000)[0][0], 0.2));
        assert_eq!(player.finished(), vec![5]);
    }

    /// As on desktop, which counts it dropped and sends nothing.
    #[test]
    fn a_dropped_play_then_never_reports() {
        let _guard = ONE_SHOTS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (mut player, mut mixer, _) = playing(&[("a.wav", wav(&[0.001; 100], 1, RATE))]);
        let then = |token, sound: &str| AudioCommand::play_one_shot_token(token, sound.into());
        let before = one_shot_counts();
        // No file; then no device; then no voice.
        one_shots(&mut player, vec![then(1, "no/such.wav"), then(2, "a.wav")]);
        settle(&mut player, None);
        player.output = false;
        one_shots(&mut player, vec![then(3, "a.wav")]);
        player.output = true;
        one_shots(&mut player, (4..4 + MAX_VOICES as u64).map(|token| then(token, "a.wav")).collect());
        assert_eq!(one_shot_counts().dropped, before.dropped + 3);
        render(&mut mixer, 200);
        let expected: Vec<u64> = [2].into_iter().chain(4..3 + MAX_VOICES as u64).collect();
        let mut finished = player.finished();
        finished.sort();
        assert_eq!(finished, expected);
    }

    #[test]
    fn a_decoder_panic_fails_the_sound() {
        let caught = caught(|| panic!("bad file"));
        assert_eq!(caught.unwrap_err(), "the decoder panicked");
    }

    #[test]
    fn an_absurd_sample_rate_is_refused() {
        for rate in [1, 3_999, 400_000] {
            let error = Sound::decode("a.wav", wav(&[0.1; 100], 1, rate), MAX_LIVE_SAMPLES).unwrap_err();
            assert_eq!(error, format!("its sample rate is {rate} Hz"));
        }
    }

    #[test]
    fn play_then_reports_its_token_once_the_sound_ends() {
        let _guard = ONE_SHOTS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (mut player, mut mixer, _) = playing(&[("a.wav", wav(&[0.1; 1000], 1, RATE))]);
        one_shots(&mut player, vec![AudioCommand::play_one_shot_token(7, "a.wav".into())]);
        settle(&mut player, None);
        render(&mut mixer, 999);
        assert!(player.finished().is_empty());
        // Exactly its last frame.
        assert!(near(render(&mut mixer, 1)[0][0], 0.1));
        assert_eq!(player.finished(), vec![7]);
        assert_eq!(render(&mut mixer, 1)[0], [0.0; 2]);
        assert!(player.finished().is_empty());
    }

    #[test]
    fn a_positioned_one_shot_has_the_shared_pan_and_distance() {
        let _guard = ONE_SHOTS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Stereo, to be mixed down: 0.6 and 0.2 make 0.4.
        let (mut player, mut mixer, _) = playing(&[("a.wav", wav(&[0.6, 0.2].repeat(500), 2, RATE))]);
        for x in [5.0, -5.0, 0.5] {
            one_shots(&mut player, vec![at("a.wav", x)]);
            settle(&mut player, None);
            let heard = ears().spatialize([x, 0.0, 0.0]);
            let (left, right) = equal_power(heard.pan, heard.gain);
            let out = render(&mut mixer, 600);
            assert!(near(out[0][0], 0.4 * left) && near(out[0][1], 0.4 * right), "{x}: {:?}", out[0]);
        }
        one_shots(&mut player, vec![at("a.wav", 5.0)]);
        let out = render(&mut mixer, 1)[0];
        assert!(out[1] > 0.05 && out[0].abs() < 1e-3, "+X is on the right: {out:?}");
        // Unpositioned, stereo stays stereo.
        render(&mut mixer, 600);
        one_shots(&mut player, vec![AudioCommand::play_one_shot("a.wav".into())]);
        let out = render(&mut mixer, 1)[0];
        assert!(near(out[0], 0.6) && near(out[1], 0.2), "{out:?}");
    }

    #[test]
    fn a_loop_repeats_ramps_and_fades_out() {
        // A constant, so every step heard is a gain's.
        let (mut player, mut mixer, _) = playing(&[("wind.wav", wav(&[0.5; 300], 1, RATE))]);
        let wind = AudioSource::ambient("wind".into(), "wind.wav".into());
        settle(&mut player, Some(&scene(&[wind.clone()])));
        let mut heard = render(&mut mixer, 1000);
        assert!(near(heard[999][0], 0.5), "looped past its end");
        // Quieter, through a queue of its own, in place.
        player.frame(ears(), Vec::new(), Some(&scene(&[wind.with_gain(0.2)])));
        heard.extend(render(&mut mixer, 500));
        assert!(near(heard[1499][0], 0.1));
        assert_eq!(mixer.voices.len(), 1);
        // Hot reload removed the soundscape hook.
        player.frame(ears(), Vec::new(), None);
        heard.extend(render(&mut mixer, 500));
        assert_eq!(heard[1999], [0.0; 2]);
        assert!(mixer.voices.is_empty());
        player.finished();
        assert!(player.live.is_empty());
        // A cut would step by 0.5.
        assert!(biggest_step(&heard) < 0.005, "{}", biggest_step(&heard));
    }

    #[test]
    fn a_positioned_loop_follows_the_listener() {
        let (mut player, mut mixer, _) = playing(&[("a.wav", wav(&[0.5; 300], 1, RATE))]);
        let scene = scene(&[AudioSource::at("a".into(), "a.wav".into(), 0.5, 0.0, 0.0)]);
        settle(&mut player, Some(&scene));
        let right = render(&mut mixer, 500)[499];
        assert!(near(right[1], 0.5) && near(right[0], 0.0), "{right:?}");
        // The same scene, facing the other way.
        let behind = Listener::from_eye_target_up([0.0; 3], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
        player.frame(behind, Vec::new(), Some(&scene));
        let left = render(&mut mixer, 500)[499];
        assert!(near(left[0], 0.5) && near(left[1], 0.0), "{left:?}");
        assert_eq!(mixer.voices.len(), 1, "panned, not restarted");
    }

    #[test]
    fn an_evicted_sound_plays_its_new_bytes() {
        let (mut player, mut mixer, cache) = playing(&[("a.wav", wav(&[0.5; 300], 1, RATE))]);
        let scene = scene(&[AudioSource::ambient("a".into(), "a.wav".into())]);
        settle(&mut player, Some(&scene));
        assert!(near(render(&mut mixer, 500)[499][0], 0.5));
        cache.replace_uploaded("a.wav", wav(&[0.2; 300], 1, RATE));
        player.evict_asset("a.wav");
        settle(&mut player, Some(&scene));
        let out = render(&mut mixer, 1000);
        assert!(near(out[999][0], 0.2), "{:?}", out[999]);
    }

    #[test]
    fn the_sample_budget_counts_resampled_stereo() {
        let bytes = wav(&[0.1; 800], 2, 4_000);
        let needed = 800 * (RATE / 4_000) as usize;
        assert!(Sound::decode("a.wav", bytes.clone(), needed - 1).unwrap().is_none());
        assert_eq!(Sound::decode("a.wav", bytes, needed).unwrap().unwrap().samples.len(), needed);
    }

    #[test]
    fn a_replacement_can_retry_after_the_old_voice_finishes() {
        let _guard = ONE_SHOTS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (mut player, mut mixer, cache) = playing(&[("a.wav", wav(&[0.1; 800], 1, RATE))]);
        (player.decodes, player.decoded) = decoder(cache, 800);
        one_shots(&mut player, vec![AudioCommand::play_one_shot("a.wav".into())]);
        settle(&mut player, None);
        player.evict_asset("a.wav");
        player.sound("a.wav");
        // Hold the refusal until the old voice has already finished.
        let refused = player.decoded.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(refused.2, DecodeResult::Full));
        render(&mut mixer, 900);
        player.finished();
        let (tx, rx) = mpsc::channel();
        tx.send(refused).unwrap();
        let original = std::mem::replace(&mut player.decoded, rx);
        player.land_decodes();
        player.decoded = original;
        settle(&mut player, None);
        assert!(matches!(player.sound("a.wav"), Load::Ready(_)));
    }

    #[test]
    fn excess_shots_do_not_schedule_decodes() {
        let _guard = ONE_SHOTS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (mut player, _, _) = playing(&[]);
        let (tx, rx) = mpsc::sync_channel(MAX_VOICES + 1);
        player.decodes = tx;
        for id in 0..=MAX_VOICES {
            player.play(AudioCommand::play_one_shot(format!("{id}.wav")));
        }
        assert_eq!(player.waiting.len(), MAX_VOICES);
        player.evict_all();
        let queued: Vec<_> = rx.try_iter().collect();
        assert_eq!(queued.len(), MAX_VOICES);
        assert!(queued.iter().all(|(_, _, session)| session.strong_count() == 0));
    }

    #[test]
    fn replacing_projects_while_paused_stops_each_voice_once() {
        let _guard = ONE_SHOTS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (mut player, mut mixer, _) = playing(&[("a.wav", wav(&[0.1; 800], 1, RATE))]);
        one_shots(&mut player, vec![AudioCommand::play_one_shot_token(1, "a.wav".into())]);
        settle(&mut player, None);
        render(&mut mixer, 1);
        for _ in 0..=QUEUE {
            player.evict_all();
        }
        assert_eq!(mixer.commands.slots(), 1);
        assert!(player.outbox.is_empty());
        render(&mut mixer, 900);
        assert!(player.finished().is_empty());
        assert!(player.live.is_empty());
    }

    #[test]
    fn paused_completions_are_bounded() {
        let _guard = ONE_SHOTS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (mut player, _, _) = playing(&[]);
        let before = one_shot_counts();
        for id in 0..MAX_VOICES + 1 {
            player.resumed(vec![AudioCommand::play_one_shot_token(id as u64, "a.wav".into())]);
        }
        assert_eq!(player.waiting.len(), MAX_VOICES);
        assert_eq!(one_shot_counts().dropped, before.dropped + 1);
    }

    #[test]
    fn a_new_sound_reclaims_idle_samples_without_a_file_change() {
        let _guard = ONE_SHOTS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let wav = wav(&[0.1; 800], 1, RATE);
        let (mut player, mut mixer, cache) = playing(&[("a.wav", wav.clone()), ("b.wav", wav)]);
        (player.decodes, player.decoded) = decoder(cache, 800);
        for (id, path) in [(1, "a.wav"), (2, "b.wav")] {
            one_shots(&mut player, vec![AudioCommand::play_one_shot_token(id, path.into())]);
            settle(&mut player, None);
            render(&mut mixer, 900);
            assert_eq!(player.finished(), vec![id]);
        }
    }

    #[test]
    fn a_sound_past_the_limit_is_refused() {
        let long = |seconds| Sound::decode("a.wav", wav(&vec![0.1; seconds * 4_000], 1, 4_000), MAX_LIVE_SAMPLES);
        assert!(long(MAX_SECONDS).unwrap().is_some());
        assert_eq!(long(MAX_SECONDS + 5).unwrap_err(), "it is longer than 300 s");
    }

    #[test]
    fn a_loud_mix_is_limited_and_a_quiet_one_untouched() {
        let _guard = ONE_SHOTS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let sine: Vec<f32> = (0..RATE).map(|i| (i as f32 * 0.05).sin()).collect();
        let (mut player, mut mixer, _) = playing(&[("a.wav", wav(&sine, 1, RATE))]);
        let play = AudioCommand::play_one_shot("a.wav".into());
        one_shots(&mut player, vec![play.clone()]);
        settle(&mut player, None);
        let one = render(&mut mixer, RATE as usize + 1);
        assert!(one.iter().zip(&sine).all(|(out, s)| near(out[0], *s)), "full scale passes");
        one_shots(&mut player, vec![play; 8]);
        let eight = render(&mut mixer, RATE as usize + 1);
        assert!(eight.iter().all(|f| f[0].abs() <= 1.0));
        // Turned down whole, not flattened at the ceiling.
        let flat = eight.iter().filter(|f| f[0].abs() > 0.999).count();
        assert!(flat < RATE as usize / 20, "{flat} samples at the ceiling");
        render(&mut mixer, RATE as usize);
        assert!(mixer.limit > 0.99, "it lets go: {}", mixer.limit);
        let mut loud = AudioCommand::play_one_shot("a.wav".into());
        let AudioCommand::PlayOneShot { gain, .. } = &mut loud;
        *gain = f32::MAX;
        one_shots(&mut player, vec![loud; 2]);
        assert!(render(&mut mixer, 256).iter().flatten().all(|s| s.is_finite()));
    }

    #[test]
    fn sounds_resample_to_the_mix_rate() {
        // Half a second of a 100 Hz sine stays that long and that high.
        for rate in [22_050, 44_100, 48_000, 96_000] {
            let n = rate / 2;
            let wave: Vec<f32> =
                (0..n).map(|i| 0.5 * (i as f32 / rate as f32 * 100.0 * std::f32::consts::TAU).sin()).collect();
            let sound = Sound::decode("a.wav", wav(&wave, 1, rate), MAX_LIVE_SAMPLES).unwrap().unwrap();
            assert_eq!(sound.frames() as u32, RATE / 2, "{rate}");
            let rises = sound.samples.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
            assert!((49..=50).contains(&rises), "{rate}: {rises}");
        }
    }

    /// The example games' own files: Ogg Vorbis (stereo, mono) and WAV.
    #[test]
    fn example_sounds_decode() {
        let examples = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/");
        for (path, stereo) in
            [("shooting-range/shot.ogg", true), ("shooting-range/hit.ogg", false), ("lighting/gunshot.wav", false)]
        {
            let sound = Sound::decode(path, std::fs::read(format!("{examples}{path}")).unwrap(), MAX_LIVE_SAMPLES).unwrap().unwrap();
            assert_eq!(sound.stereo, stereo, "{path}");
            assert!(sound.frames() > RATE as usize / 20, "{path}: {}", sound.frames());
            assert!(sound.samples.iter().any(|s| s.abs() > 0.05), "{path} is silent");
        }
    }
}
