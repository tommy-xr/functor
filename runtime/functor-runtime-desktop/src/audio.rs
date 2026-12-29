//! Native audio output via rodio.
//!
//! The host owns the output device (a rodio `OutputStream`) for the lifetime of
//! the runner, so it survives hot reload — the game dylib only *queues*
//! `AudioCommand`s, which `main.rs` drains each frame and hands here. Sounds
//! play on rodio's own thread, so a play call never stalls the frame loop.
//!
//! Fire-and-forget one-shots are detached and free themselves when done; a
//! `playThen` one-shot (with a token) plays on a thread that waits for it to
//! finish and reports the token over `completion_tx`, which `main.rs` forwards
//! back to the game. Positioned sounds (`Audio.playAt`, soundscape voices) are
//! spread to stereo with the shared `spatialize` gain + an equal-power pan via a
//! `Panned` source — the same model the wasm backend uses (we don't use rodio's
//! `SpatialSink`, whose pan law is too gentle to localize).
//!
//! A hidden run is silent: it opens no device (macOS can keep the system awake
//! for one whose process was killed), but `playThen` still completes on time.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io::{BufReader, Cursor};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

use functor_runtime_common::asset::AssetCache;
use functor_runtime_common::audio::{
    record_one_shot, AudioCommand, AudioScene, AudioSource, Listener, SceneUpdate,
};
use rodio::source::Source;
use rodio::{Decoder, OutputStream, OutputStreamHandle, PlayError, Sink};

/// Per-channel `[left, right]` gains, stored as f32 bits so the frame loop can
/// update a live voice's pan/volume while it plays on rodio's thread.
type PanGains = Arc<[AtomicU32; 2]>;

fn store_gains(gains: &PanGains, left: f32, right: f32) {
    gains[0].store(left.to_bits(), Ordering::Relaxed);
    gains[1].store(right.to_bits(), Ordering::Relaxed);
}

/// Equal-power stereo pan (matching the wasm `StereoPannerNode`): `pan` −1 → all
/// left, +1 → all right, 0 → −3dB both. Scaled by the distance `gain`.
fn equal_power(pan: f32, gain: f32) -> (f32, f32) {
    let theta = (pan.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
    (gain * theta.cos(), gain * theta.sin())
}

/// A mono rodio source spread to stereo with live per-channel gains. Assumes a
/// mono input (the demo/audio assets are mono); each input sample is emitted to
/// both channels, scaled by that channel's current gain.
struct Panned<I> {
    input: I,
    gains: PanGains,
    // Next output channel: 0 = left, 1 = right.
    channel: usize,
    sample: f32,
}

impl<I> Panned<I>
where
    I: Source<Item = f32>,
{
    fn new(input: I, gains: PanGains) -> Panned<I> {
        Panned {
            input,
            gains,
            channel: 0,
            sample: 0.0,
        }
    }
}

impl<I> Iterator for Panned<I>
where
    I: Source<Item = f32>,
{
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.channel == 0 {
            self.sample = self.input.next()?;
            self.channel = 1;
            Some(self.sample * f32::from_bits(self.gains[0].load(Ordering::Relaxed)))
        } else {
            self.channel = 0;
            Some(self.sample * f32::from_bits(self.gains[1].load(Ordering::Relaxed)))
        }
    }
}

impl<I> Source for Panned<I>
where
    I: Source<Item = f32>,
{
    fn current_frame_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        2
    }
    fn sample_rate(&self) -> u32 {
        self.input.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// A live looping voice in the soundscape: the rodio sink plus the last-applied
/// source (so the reconciler can diff changes), and — for a positioned voice —
/// the pan gains the frame loop updates as the listener moves.
struct LoopVoice {
    source: AudioSource,
    sink: Sink,
    pan_gains: Option<PanGains>,
}

/// Holds the audio device.
pub struct AudioPlayer {
    // `None` in a silent run. The stream must stay alive for anything to play.
    output: Option<(OutputStream, OutputStreamHandle)>,
    completion_tx: Sender<u64>,
    listener: Listener,
    // Live soundscape voices, keyed for cross-frame reconciliation. Lives in the
    // host (not the dylib), so it survives a hot reload — the voices keep playing
    // and the next frame's `soundScape` re-diffs against them.
    voices: HashMap<String, LoopVoice>,
    // Asset paths whose open/decode already failed and were logged. A missing
    // soundscape voice never enters `voices`, so `reconcile` re-spawns it every
    // frame; without this the decode error would print every frame. Warn once per
    // path instead (`RefCell` because `decode` takes `&self`). Not reset on hot
    // reload — a path that's still missing stays quiet until the file appears.
    warned_paths: RefCell<HashSet<String>>,
    asset_cache: Arc<AssetCache>,
}

impl AudioPlayer {
    /// Open the default output device, or none when `silent`. `None` when there
    /// is no device (CI) — the runner then simply drops audio commands.
    /// `completion_tx` carries finished `playThen` tokens back to the main loop.
    pub fn new(
        silent: bool,
        completion_tx: Sender<u64>,
        asset_cache: Arc<AssetCache>,
    ) -> Option<AudioPlayer> {
        let output = if silent {
            None
        } else {
            match OutputStream::try_default() {
                Ok(output) => Some(output),
                Err(e) => {
                    eprintln!("[audio] no output device, audio disabled: {e}");
                    return None;
                }
            }
        };
        Some(AudioPlayer {
            output,
            completion_tx,
            listener: Listener {
                position: [0.0, 0.0, 0.0],
                forward: [0.0, 0.0, 1.0],
                up: [0.0, 1.0, 0.0],
            },
            voices: HashMap::new(),
            warned_paths: RefCell::new(HashSet::new()),
            asset_cache,
        })
    }

    /// A sink on the device; in a silent run, one nothing pulls from.
    fn new_sink(&self) -> Result<Sink, PlayError> {
        match &self.output {
            Some((_, handle)) => Sink::try_new(handle),
            None => Ok(Sink::new_idle().0),
        }
    }

    /// Drop decoded/live state for a sound whose backing bytes changed.
    /// Existing detached one-shots finish; the next command/soundscape frame
    /// decodes the replacement bytes.
    pub fn evict_asset(&mut self, path: &str) {
        self.voices.retain(|_, voice| voice.source.sound != path);
        self.warned_paths.borrow_mut().remove(path);
    }

    /// Update the listener from the render camera (called each frame).
    pub fn set_listener(&mut self, eye: [f32; 3], target: [f32; 3], up: [f32; 3]) {
        self.listener = Listener::from_eye_target_up(eye, target, up);
    }

    /// Reconcile the desired soundscape against the live voices: spawn new ones,
    /// stop gone ones, update changed gain/position in place (no restart), and
    /// restart a voice whose sound changed.
    pub fn reconcile_scene(&mut self, scene: &AudioScene) {
        let live: HashMap<String, AudioSource> = self
            .voices
            .iter()
            .map(|(k, v)| (k.clone(), v.source.clone()))
            .collect();
        for update in functor_runtime_common::audio::reconcile(&live, scene) {
            match update {
                SceneUpdate::Spawn(src) => self.spawn_voice(src),
                SceneUpdate::Update(src) => self.update_voice(src),
                SceneUpdate::Stop(key) => {
                    self.voices.remove(&key); // dropping the sink stops playback
                }
            }
        }
    }

    /// Re-spatialize the live positioned voices for the current listener (called
    /// each frame after `set_listener`), so a looping emitter pans/attenuates as
    /// the camera moves around it — even on frames where its source didn't change.
    pub fn respatialize_voices(&self) {
        for voice in self.voices.values() {
            if let (Some(gains), Some(pos)) = (&voice.pan_gains, voice.source.position) {
                let s = self.listener.spatialize(pos);
                let (l, r) = equal_power(s.pan, voice.source.gain * s.gain);
                store_gains(gains, l, r);
            }
        }
    }

    fn spawn_voice(&mut self, src: AudioSource) {
        let Some(source) = self.decode(&src.sound) else {
            return;
        };
        // Buffered so the decoded samples can be cloned and looped forever.
        let looped = source.buffered().repeat_infinite();
        let sink = match self.new_sink() {
            Ok(sink) => sink,
            Err(e) => {
                eprintln!("[audio] sink: {e}");
                return;
            }
        };
        let pan_gains = match src.position {
            None => {
                sink.set_volume(src.gain);
                sink.append(looped);
                None
            }
            Some(pos) => {
                let s = self.listener.spatialize(pos);
                let (l, r) = equal_power(s.pan, src.gain * s.gain);
                let gains: PanGains = Arc::new([AtomicU32::new(0), AtomicU32::new(0)]);
                store_gains(&gains, l, r);
                sink.append(Panned::new(looped.convert_samples::<f32>(), gains.clone()));
                Some(gains)
            }
        };
        self.voices.insert(
            src.key.clone(),
            LoopVoice {
                source: src,
                sink,
                pan_gains,
            },
        );
    }

    fn update_voice(&mut self, src: AudioSource) {
        // A flip in spatial-ness (None <-> Some) is a different graph, so respawn.
        let spatial_changed = self
            .voices
            .get(&src.key)
            .map(|v| v.source.position.is_some() != src.position.is_some())
            .unwrap_or(true);
        if spatial_changed {
            self.voices.remove(&src.key);
            self.spawn_voice(src);
            return;
        }
        if let Some(voice) = self.voices.get_mut(&src.key) {
            // Non-spatial: apply the gain directly. Spatial voices are re-applied
            // each frame by `respatialize_voices` from the stored source below.
            if voice.pan_gains.is_none() {
                voice.sink.set_volume(src.gain);
            }
            voice.source = src;
        }
    }

    /// Perform one queued command, counting it played or dropped (`/state.audio`).
    pub fn handle(&self, cmd: AudioCommand) {
        let AudioCommand::PlayOneShot {
            token,
            ref sound,
            gain,
            position,
        } = cmd;
        let Some(source) = self.decode(sound) else {
            record_one_shot(&cmd, false);
            return;
        };
        if self.output.is_none() {
            record_one_shot(&cmd, true);
            if let Some(token) = token {
                complete_after(source, token, self.completion_tx.clone());
            }
            return;
        }
        let sink = match self.new_sink() {
            Ok(sink) => sink,
            Err(e) => {
                eprintln!("[audio] sink: {e}");
                record_one_shot(&cmd, false);
                return;
            }
        };
        record_one_shot(&cmd, true);
        match position {
            None => {
                sink.set_volume(gain);
                sink.append(source);
            }
            Some(pos) => {
                let s = self.listener.spatialize(pos);
                let (l, r) = equal_power(s.pan, gain * s.gain);
                let gains: PanGains = Arc::new([AtomicU32::new(0), AtomicU32::new(0)]);
                store_gains(&gains, l, r);
                sink.append(Panned::new(source.convert_samples::<f32>(), gains));
            }
        }
        self.finish(sink, token);
    }

    /// Either detach the sink (fire-and-forget) or, for a `playThen` one-shot,
    /// wait for it on its own thread (so the frame loop never blocks) and report
    /// the token back to the main loop.
    fn finish(&self, sink: Sink, token: Option<u64>) {
        match token {
            None => sink.detach(),
            Some(tok) => {
                let tx = self.completion_tx.clone();
                std::thread::spawn(move || {
                    sink.sleep_until_end();
                    let _ = tx.send(tok);
                });
            }
        }
    }

    fn decode(&self, path: &str) -> Option<Decoder<BufReader<Cursor<Vec<u8>>>>> {
        let reader = functor_runtime_common::storage::project_reader();
        let bytes = match sound_bytes(&self.asset_cache, reader.as_deref(), path) {
            Ok(bytes) => bytes,
            Err(e) => {
                self.warn_once(path, format_args!("[audio] open {e}"));
                return None;
            }
        };
        match Decoder::new(BufReader::new(Cursor::new(bytes))) {
            Ok(s) => Some(s),
            Err(e) => {
                self.warn_once(path, format_args!("[audio] decode '{path}': {e}"));
                None
            }
        }
    }

    /// Log an asset-failure message the first time `path` fails, then stay quiet
    /// for it — a soundscape voice with a missing/undecodable file is re-spawned
    /// every frame, so an un-deduped `eprintln!` would spam the console.
    fn warn_once(&self, path: &str, message: std::fmt::Arguments) {
        if first_failure(&self.warned_paths, path) {
            eprintln!("{message}");
        }
    }
}

/// Report `token` once `source` would have finished playing.
fn complete_after(source: impl Source<Item = i16> + Send + 'static, token: u64, tx: Sender<u64>) {
    let start = Instant::now();
    std::thread::spawn(move || {
        // Counted: not every container states its length.
        let rate = source.sample_rate() as f64 * source.channels() as f64;
        let length = Duration::from_secs_f64(source.count() as f64 / rate);
        std::thread::sleep(length.saturating_sub(start.elapsed()));
        let _ = tx.send(token);
    });
}

/// A sound's bytes: uploaded (remote-dev) bytes, else the file the way models
/// load it — on disk, else through `reader` (`Config.external` mounts).
fn sound_bytes(
    cache: &AssetCache,
    reader: Option<&dyn functor_runtime_common::storage::ProjectReader>,
    path: &str,
) -> Result<Vec<u8>, String> {
    match cache.cached_bytes(path) {
        Some(bytes) => Ok(bytes.to_vec()),
        None => functor_runtime_common::io::read_local_asset(path, reader),
    }
}

/// Record `path` as a failed asset and report whether this is the FIRST failure
/// for it (so the caller logs once and stays quiet thereafter). The `contains`
/// guard matters: a missing soundscape voice is re-`decode`d every frame, so the
/// common case is an already-known path — avoid allocating an owned `String` for
/// it, and only allocate on the genuinely-first failure.
fn first_failure(warned: &RefCell<HashSet<String>>, path: &str) -> bool {
    let mut warned = warned.borrow_mut();
    if warned.contains(path) {
        return false;
    }
    warned.insert(path.to_string());
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_failure_warns_once_per_path() {
        let warned = RefCell::new(HashSet::new());
        // First time a path fails -> warn; repeats (every frame) -> stay quiet.
        assert!(first_failure(&warned, "missing.ogg"));
        assert!(!first_failure(&warned, "missing.ogg"));
        assert!(!first_failure(&warned, "missing.ogg"));
        // A different path warns on its own first failure.
        assert!(first_failure(&warned, "other.ogg"));
        assert!(!first_failure(&warned, "other.ogg"));
    }

    /// A silent player opens no device, yet `playThen` completes, and not
    /// before the sound's length.
    #[test]
    fn silent_play_then_completes_after_the_sounds_length() {
        // 0.2 s of 8 kHz mono 16-bit WAV.
        let data = vec![0u8; 3200];
        let mut wav = b"RIFF".to_vec();
        wav.extend((36 + data.len() as u32).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        wav.extend(8000u32.to_le_bytes());
        wav.extend(16000u32.to_le_bytes());
        wav.extend(b"\x02\0\x10\0data");
        wav.extend((data.len() as u32).to_le_bytes());
        wav.extend(data);

        let cache = Arc::new(AssetCache::new());
        cache.replace_uploaded("beep.wav", wav);
        let (tx, rx) = std::sync::mpsc::channel();
        let player = AudioPlayer::new(true, tx, cache).unwrap();
        assert!(player.output.is_none());
        let start = Instant::now();
        player.handle(AudioCommand::PlayOneShot {
            token: Some(7),
            sound: "beep.wav".to_string(),
            gain: 1.0,
            position: None,
        });
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)), Ok(7));
        assert!(start.elapsed() >= Duration::from_millis(200));
    }

    /// A sound under a mounted prefix (not on disk) loads through the
    /// project reader, like `File.bytes` of the same path; uploaded bytes win.
    #[test]
    fn sounds_load_from_mounted_paths() {
        use functor_runtime_common::storage::{ProjectReadError, ProjectReader};
        /// `ext/snd/beep.wav` on a mount.
        struct Mount;
        impl ProjectReader for Mount {
            fn read(&self, path: &str) -> Result<Arc<[u8]>, ProjectReadError> {
                match path {
                    "ext/snd/beep.wav" => Ok(Arc::from(&[1u8, 2, 3][..])),
                    _ => Err(ProjectReadError::Unreadable("not mounted".to_string())),
                }
            }
            fn exists(&self, path: &str) -> bool {
                path == "ext/snd/beep.wav"
            }
        }
        let cache = AssetCache::new();
        assert_eq!(
            sound_bytes(&cache, Some(&Mount), "ext/snd/beep.wav"),
            Ok(vec![1, 2, 3])
        );
        let err = sound_bytes(&cache, Some(&Mount), "ext/snd/gone.wav").unwrap_err();
        assert_eq!(err, "ext/snd/gone.wav: not mounted");
        cache.replace_uploaded("ext/snd/beep.wav", vec![9]);
        assert_eq!(
            sound_bytes(&cache, Some(&Mount), "ext/snd/beep.wav"),
            Ok(vec![9])
        );
    }
}
