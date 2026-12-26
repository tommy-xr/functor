//! The game's sound: a low-latency AAudio output whose callback pulls the
//! shared mixer ([`functor_runtime_common::audio_mixer`]). The mixer outlives
//! the stream, so a lost device (a route change) or a doze resumes where it
//! was, and so does a hot reload.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use functor_runtime_common::asset::AssetCache;
use functor_runtime_common::audio_mixer::{player, Mixer, Player, RATE};
use ndk_sys as ffi;

use crate::aaudio::Stream;

/// The buffer in bursts: as opened, and the most underruns grow it to.
const BURSTS: i32 = 2;
const MAX_BURSTS: i32 = 6;
/// How long after a failed open to try again.
const RETRY: Duration = Duration::from_secs(1);

/// Streams opened, which numbers each, and the newest one lost.
static OPENED: AtomicUsize = AtomicUsize::new(0);
static LOST: AtomicUsize = AtomicUsize::new(0);

pub struct Audio {
    pub player: Player,
    /// Leaked, as closing a stream may not wait for a data callback already
    /// running. Dropping `Audio` empties it: a few words stay per launch.
    output: &'static Output,
    stream: Option<Stream>,
    /// Whether the session runs: off-head, the sound pauses.
    running: bool,
    retry_at: Option<Instant>,
    /// The stream's number.
    opened: usize,
    /// The buffer in use, in frames.
    buffer: i32,
    underruns: i32,
}

/// What the callbacks share with the frame.
struct Output {
    /// Locked by the callback, one at a time, and once to empty it.
    mixer: Mutex<Option<Mixer>>,
    /// Callback calls and time since the last [`Audio::log`].
    calls: AtomicU32,
    total_ns: AtomicU64,
    worst_ns: AtomicU64,
}

impl Audio {
    pub fn new(asset_cache: Arc<AssetCache>) -> Audio {
        let (player, mixer) = player(asset_cache);
        let output = Box::leak(Box::new(Output {
            mixer: Mutex::new(Some(mixer)),
            calls: AtomicU32::new(0),
            total_ns: AtomicU64::new(0),
            worst_ns: AtomicU64::new(0),
        }));
        Audio {
            player,
            output,
            stream: None,
            running: false,
            retry_at: None,
            opened: 0,
            buffer: 0,
            underruns: 0,
        }
    }

    /// Pauses the sound off-head and resumes it.
    pub fn set_running(&mut self, running: bool) {
        self.running = running;
        let Some(stream) = &self.stream else { return };
        let done = if running { stream.start() } else { stream.pause() };
        if let Err(e) = done {
            // `frame` opens another.
            log::warn!("[audio] {e}");
            self.close();
        }
    }

    /// Once a frame: opens the device, again after losing it, and widens its
    /// buffer when it underran.
    pub fn frame(&mut self, now: Instant) {
        if self.stream.is_some() && LOST.load(Relaxed) == self.opened {
            log::warn!("[audio] the output device went away");
            self.close();
        }
        if self.stream.is_none() && self.running && self.retry_at.is_none_or(|at| now >= at) {
            match open(self.output) {
                Ok((stream, opened, buffer)) => {
                    self.stream = Some(stream);
                    self.retry_at = None;
                    (self.opened, self.buffer, self.underruns) = (opened, buffer, 0);
                }
                Err(e) => {
                    // Said once, not at every retry.
                    if self.retry_at.is_none() {
                        log::warn!("[audio] no output, retrying: {e}");
                    }
                    self.retry_at = Some(now + RETRY);
                }
            }
        }
        self.player.output = self.stream.is_some();
        if let Some(stream) = &self.stream {
            // SAFETY: an open stream.
            let underruns = unsafe { ffi::AAudioStream_getXRunCount(stream.raw) };
            let wider = self.buffer + burst(stream);
            if underruns > self.underruns && wider <= MAX_BURSTS * burst(stream) {
                if let Ok(buffer) = stream.set_buffer(wider) {
                    self.buffer = buffer;
                }
            }
            self.underruns = underruns;
        }
    }

    /// The callback's cost since the last call.
    pub fn log(&self) {
        let calls = self.output.calls.swap(0, Relaxed);
        let total = self.output.total_ns.swap(0, Relaxed);
        let worst = self.output.worst_ns.swap(0, Relaxed);
        if calls > 0 {
            log::info!(
                "[audio] {calls} callbacks, mean {:.0} us, worst {:.0} us; {} underruns, buffer {} frames",
                total as f64 / calls as f64 / 1e3,
                worst as f64 / 1e3,
                self.underruns,
                self.buffer
            );
        }
    }

    fn close(&mut self) {
        self.stream = None;
        self.player.output = false;
    }
}

impl Drop for Audio {
    /// The mixer holds one end of each queue and shares the samples: without
    /// it, `player`'s drop frees them.
    fn drop(&mut self) {
        self.close();
        *self.output.mixer.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

fn burst(stream: &Stream) -> i32 {
    // SAFETY: an open stream.
    unsafe { ffi::AAudioStream_getFramesPerBurst(stream.raw) }
}

/// The started stream, its number and its buffer in frames.
fn open(output: &'static Output) -> Result<(Stream, usize, i32), String> {
    let data = output as *const Output as *mut c_void;
    let number = OPENED.fetch_add(1, Relaxed) + 1;
    // SAFETY: `builder` is used only here, and `output` is never freed.
    let stream = unsafe {
        Stream::open("Game sound", |builder| {
            ffi::AAudioStreamBuilder_setDirection(builder, ffi::AAUDIO_DIRECTION_OUTPUT as _);
            // Asked for, these are given: AAudio converts for the device.
            ffi::AAudioStreamBuilder_setFormat(builder, ffi::AAUDIO_FORMAT_PCM_FLOAT as _);
            ffi::AAudioStreamBuilder_setChannelCount(builder, 2);
            ffi::AAudioStreamBuilder_setSampleRate(builder, RATE as i32);
            ffi::AAudioStreamBuilder_setPerformanceMode(
                builder,
                ffi::AAUDIO_PERFORMANCE_MODE_LOW_LATENCY as _,
            );
            ffi::AAudioStreamBuilder_setSharingMode(builder, ffi::AAUDIO_SHARING_MODE_SHARED as _);
            ffi::AAudioStreamBuilder_setUsage(builder, ffi::AAUDIO_USAGE_GAME as _);
            ffi::AAudioStreamBuilder_setDataCallback(builder, Some(fill), data);
            ffi::AAudioStreamBuilder_setErrorCallback(builder, Some(lost), number as *mut c_void);
        })?
    };
    // SAFETY: an open stream.
    let (format, low_latency) = unsafe {
        (
            ffi::AAudioStream_getFormat(stream.raw),
            ffi::AAudioStream_getPerformanceMode(stream.raw)
                == ffi::AAUDIO_PERFORMANCE_MODE_LOW_LATENCY as i32,
        )
    };
    // `fill` writes exactly this.
    if (stream.rate(), stream.channels(), format) != (RATE, 2, ffi::AAUDIO_FORMAT_PCM_FLOAT as i32) {
        return Err(format!(
            "Game sound open: got {} Hz, {} channels, format {format}",
            stream.rate(),
            stream.channels()
        ));
    }
    let buffer = stream.set_buffer(BURSTS * burst(&stream))?;
    stream.start()?;
    log::info!(
        "[audio] output open: {RATE} Hz stereo, burst {} frames, buffer {buffer} frames, low latency: {low_latency}",
        burst(&stream)
    );
    Ok((stream, number, buffer))
}

/// AAudio's data callback, on its real-time thread.
unsafe extern "C" fn fill(
    _: *mut ffi::AAudioStream,
    data: *mut c_void,
    out: *mut c_void,
    frames: i32,
) -> ffi::aaudio_data_callback_result_t {
    let began = Instant::now();
    // SAFETY: `open`'s leaked `Output`, and a stereo float stream's buffer.
    let output = &*(data as *const Output);
    let out = std::slice::from_raw_parts_mut(out.cast::<f32>(), frames as usize * 2);
    match output.mixer.try_lock().ok().as_deref_mut().and_then(Option::as_mut) {
        Some(mixer) => mixer.render(out),
        // A closing stream's last call.
        None => out.fill(0.0),
    }
    let took = began.elapsed().as_nanos() as u64;
    output.calls.fetch_add(1, Relaxed);
    output.total_ns.fetch_add(took, Relaxed);
    output.worst_ns.fetch_max(took, Relaxed);
    ffi::AAUDIO_CALLBACK_RESULT_CONTINUE as _
}

/// AAudio's error callback: a stream can't be closed from here. `number` is
/// the stream's, not a pointer, so one that comes late names its own stream
/// and touches nothing freed.
unsafe extern "C" fn lost(_: *mut ffi::AAudioStream, number: *mut c_void, _: ffi::aaudio_result_t) {
    LOST.fetch_max(number as usize, Relaxed);
}
