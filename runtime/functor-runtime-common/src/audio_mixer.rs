//! The Quest's sound engine, without its device: [`Player`] on the frame
//! thread turns one-shots and the soundscape into voices, and [`Mixer`] in
//! the device's audio callback sums them. Two bounded queues join them, so
//! the callback never allocates, frees or locks.
//!
//! Sounds decode once, on their own thread, to [`RATE`]; a repeat shares the
//! samples. Pan and distance are the shared [`Listener::spatialize`] and
//! [`equal_power`].

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Cursor;
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::asset::AssetCache;
use crate::audio::{
    equal_power, reconcile, record_one_shot, sound_bytes, AudioCommand, AudioScene, AudioSource,
    Listener, SceneUpdate,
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
    /// the second are dropped.
    pub fn decode(bytes: Vec<u8>) -> Result<Sound, String> {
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
        // The end of the file is an IO error.
        while let Ok(packet) = format.next_packet() {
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
            let buffer = buffer.get_or_insert_with(|| {
                symphonia::core::audio::SampleBuffer::<f32>::new(
                    decoded.capacity() as u64,
                    *decoded.spec(),
                )
            });
            buffer.copy_interleaved_ref(decoded);
            samples.extend_from_slice(buffer.samples());
        }
        let spec = spec.filter(|spec| spec.rate > 0).ok_or("no audio")?;
        Sound::new(&samples, spec.channels.count(), spec.rate)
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
            if s.is_finite() { s } else { 0.0 }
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
            if self.at == frames {
                if !self.looping {
                    return false;
                }
                self.at = 0;
            }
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
        }
        !(self.stopping && self.ramp == 0)
    }
}

/// The audio callback's half: the playing voices.
pub struct Mixer {
    commands: Receiver<Command>,
    ended: SyncSender<Ended>,
    voices: Vec<Voice>,
    /// The limiter's gain, 1 while the mix fits.
    limit: f32,
    /// Frames until it may let go.
    hold: u32,
}

impl Mixer {
    /// Fills `out` (interleaved stereo at [`RATE`]) with the next frames.
    pub fn render(&mut self, out: &mut [f32]) {
        while let Ok(command) = self.commands.try_recv() {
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
                let _ = self.ended.try_send(Ended { id: voice.id, _sound: voice.sound });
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
    Ready(Arc<Sound>),
    Failed(Instant),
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
    commands: SyncSender<Command>,
    /// Commands the queue had no room for, in order.
    outbox: VecDeque<Command>,
    ended: Receiver<Ended>,
    next_id: u64,
    /// Every voice the mixer has or will get, with its `playThen` token.
    live: HashMap<u64, Option<u64>>,
    /// The soundscape, by key.
    voices: HashMap<String, LoopVoice>,
    listener: Listener,
    sounds: HashMap<String, Load>,
    decoded: (mpsc::Sender<Decoded>, Receiver<Decoded>),
    /// One-shots waiting for their sound to decode.
    waiting: Vec<AudioCommand>,
    /// Sounds whose failure was logged.
    warned: HashSet<String>,
    /// Whether a device is open: without one, one-shots drop.
    pub output: bool,
    asset_cache: Arc<AssetCache>,
}

/// A decode's path, ticket and result.
type Decoded = (String, u64, Result<Sound, String>);

/// A player and the mixer it feeds.
pub fn player(asset_cache: Arc<AssetCache>) -> (Player, Mixer) {
    let (commands, queued) = mpsc::sync_channel(QUEUE);
    let (ending, ended) = mpsc::sync_channel(MAX_VOICES);
    let player = Player {
        commands,
        outbox: VecDeque::new(),
        ended,
        next_id: 0,
        live: HashMap::new(),
        voices: HashMap::new(),
        listener: Listener::from_eye_target_up([0.0; 3], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        sounds: HashMap::new(),
        decoded: mpsc::channel(),
        waiting: Vec::new(),
        warned: HashSet::new(),
        output: false,
        asset_cache,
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
        let live = &mut self.live;
        self.ended.try_iter().filter_map(|voice| live.remove(&voice.id).flatten()).collect()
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

    /// Forget a sound whose bytes changed: one-shots in flight finish, loops
    /// restart with the new bytes.
    pub fn evict_asset(&mut self, path: &str) {
        self.sounds.remove(path);
        self.warned.remove(path);
        let stale = self.voices.iter().filter(|(_, voice)| voice.source.sound == path);
        let stale: Vec<String> = stale.map(|(key, _)| key.clone()).collect();
        for key in stale {
            self.stop(&key);
        }
    }

    fn play(&mut self, command: AudioCommand) {
        let AudioCommand::PlayOneShot { token, sound, gain, position } = &command;
        if !self.output {
            return record_one_shot(&command, false);
        }
        let sound = match self.sound(sound) {
            Load::Decoding(_) => return self.waiting.push(command),
            Load::Failed(_) => return record_one_shot(&command, false),
            Load::Ready(sound) => sound,
        };
        let gains = gains(&self.listener, *gain, *position);
        let started = self.start(sound, gains, position.is_some(), false, *token);
        record_one_shot(&command, started.is_some());
    }

    fn reconcile_scene(&mut self, scene: &AudioScene) {
        let live = self.voices.iter().map(|(key, voice)| (key.clone(), voice.source.clone())).collect();
        for update in reconcile(&live, scene) {
            match update {
                // Not yet decoded, it is asked for again next frame.
                SceneUpdate::Spawn(source) => self.spawn(source),
                SceneUpdate::Update(source) => match self.voices.get_mut(&source.key) {
                    Some(voice) if voice.source.position.is_some() == source.position.is_some() => {
                        voice.source = source
                    }
                    // Gaining or losing a position changes the mixdown.
                    _ => {
                        self.stop(&source.key);
                        self.spawn(source);
                    }
                },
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
            if let Err(mpsc::TrySendError::Full(command)) = self.commands.try_send(command) {
                return self.outbox.push_front(command);
            }
        }
    }

    /// `path`'s samples, starting a decode the first time (and again some
    /// time after a failure: a missing file may have arrived).
    fn sound(&mut self, path: &str) -> Load {
        match self.sounds.get(path) {
            Some(Load::Failed(at)) if at.elapsed() >= RETRY => {}
            Some(load) => return load.clone(),
            None => {}
        }
        let ticket = self.next_id;
        self.next_id += 1;
        let (cache, done, name) = (self.asset_cache.clone(), self.decoded.0.clone(), path.to_string());
        let spawned = std::thread::Builder::new().name("functor-sound".to_string()).spawn(move || {
            crate::jobs::lower_priority();
            let began = Instant::now();
            let reader = crate::storage::project_reader();
            let sound = sound_bytes(&cache, reader.as_deref(), &name)
                .and_then(|bytes| Sound::decode(bytes).map_err(|e| format!("'{name}': {e}")));
            if let Ok(sound) = &sound {
                let seconds = sound.frames() as f32 / RATE as f32;
                log::info!("[audio] decoded '{name}' ({seconds:.2} s) in {:?}", began.elapsed());
            }
            let _ = done.send((name, ticket, sound));
        });
        let load = match spawned {
            Ok(_) => Load::Decoding(ticket),
            Err(e) => self.failed(path, &format!("decode thread: {e}")),
        };
        self.sounds.insert(path.to_string(), load.clone());
        load
    }

    fn land_decodes(&mut self) {
        while let Ok((path, ticket, sound)) = self.decoded.1.try_recv() {
            if matches!(self.sounds.get(&path), Some(Load::Decoding(t)) if *t == ticket) {
                let load = match sound {
                    Ok(sound) => Load::Ready(Arc::new(sound)),
                    Err(e) => self.failed(&path, &e),
                };
                self.sounds.insert(path, load);
            }
        }
    }

    /// Logged once per sound: a missing loop is asked for every frame.
    fn failed(&mut self, path: &str, error: &str) -> Load {
        if self.warned.insert(path.to_string()) {
            log::warn!("[audio] {error}");
        }
        Load::Failed(Instant::now())
    }
}

/// Left and right gains: `gain` alone in both, or panned and attenuated from
/// a `position`.
fn gains(listener: &Listener, gain: f32, position: Option<[f32; 3]>) -> [f32; 2] {
    let (left, right) = match position {
        None => (gain, gain),
        Some(position) => {
            let heard = listener.spatialize(position);
            equal_power(heard.pan, gain * heard.gain)
        }
    };
    // A NaN would never compare equal to the one last sent.
    [left, right].map(|gain| if gain.is_finite() { gain } else { 0.0 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{one_shot_counts, ONE_SHOTS_TEST_LOCK};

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
        player.output = false;
        one_shots(&mut player, vec![play("ok.wav")]);
        let after = one_shot_counts();
        assert_eq!((after.played, after.dropped), (before.played, before.dropped + 3));
    }

    #[test]
    fn voices_past_the_cap_drop() {
        let _guard = ONE_SHOTS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (mut player, mut mixer, _) = playing(&[("a.wav", wav(&[0.001; 100], 1, RATE))]);
        let before = one_shot_counts();
        one_shots(&mut player, vec![AudioCommand::play_one_shot("a.wav".into()); MAX_VOICES + 1]);
        settle(&mut player, None);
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
    fn play_then_reports_its_token_once_the_sound_ends() {
        let _guard = ONE_SHOTS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (mut player, mut mixer, _) = playing(&[("a.wav", wav(&[0.1; 1000], 1, RATE))]);
        one_shots(&mut player, vec![AudioCommand::play_one_shot_token(7, "a.wav".into())]);
        settle(&mut player, None);
        render(&mut mixer, 999);
        assert!(player.finished().is_empty());
        let out = render(&mut mixer, 10);
        assert!(near(out[0][0], 0.1) && out[1] == [0.0; 2]);
        assert_eq!(player.finished(), vec![7]);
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
        // Gone from the soundscape.
        player.frame(ears(), Vec::new(), Some(&scene(&[])));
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
    }

    #[test]
    fn sounds_resample_to_the_mix_rate() {
        // Half a second of a 100 Hz sine stays that long and that high.
        for rate in [22_050, 44_100, 48_000, 96_000] {
            let n = rate / 2;
            let wave: Vec<f32> =
                (0..n).map(|i| 0.5 * (i as f32 / rate as f32 * 100.0 * std::f32::consts::TAU).sin()).collect();
            let sound = Sound::decode(wav(&wave, 1, rate)).unwrap();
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
            let sound = Sound::decode(std::fs::read(format!("{examples}{path}")).unwrap()).unwrap();
            assert_eq!(sound.stereo, stereo, "{path}");
            assert!(sound.frames() > RATE as usize / 20, "{path}: {}", sound.frames());
            assert!(sound.samples.iter().any(|s| s.abs() > 0.05), "{path} is silent");
        }
    }
}
