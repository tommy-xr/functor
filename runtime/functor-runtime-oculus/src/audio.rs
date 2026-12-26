//! The game's sound: a low-latency AAudio output whose callback pulls the
//! shared mixer ([`functor_runtime_common::audio_mixer`]). The mixer outlives
//! the stream, so a lost device (a route change) or a doze resumes where it
//! was, and so does a hot reload.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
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

pub struct Audio {
    pub player: Player,
    /// Leaked, as a callback may outlast the frame that closes its stream.
    output: &'static Output,
    stream: Option<Stream>,
    /// Whether the session runs: off-head, the sound pauses.
    running: bool,
    retry_at: Option<Instant>,
    bursts: i32,
    underruns: i32,
}

/// What the callbacks share with the frame.
struct Output {
    /// Locked only by the callback, and only one runs at a time.
    mixer: Mutex<Mixer>,
    /// The error callback's: the stream is dead.
    lost: AtomicBool,
    /// Callback calls and time since the last [`Audio::log`].
    calls: AtomicU32,
    total_ns: AtomicU64,
    worst_ns: AtomicU64,
}

impl Audio {
    pub fn new(asset_cache: Arc<AssetCache>) -> Audio {
        let (player, mixer) = player(asset_cache);
        let output = Box::leak(Box::new(Output {
            mixer: Mutex::new(mixer),
            lost: AtomicBool::new(false),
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
            bursts: BURSTS,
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
        if self.output.lost.swap(false, Relaxed) && self.stream.is_some() {
            log::warn!("[audio] the output device went away");
            self.close();
        }
        if self.stream.is_none() && self.running && self.retry_at.is_none_or(|at| now >= at) {
            match open(self.output) {
                Ok(stream) => {
                    self.stream = Some(stream);
                    self.retry_at = None;
                    (self.bursts, self.underruns) = (BURSTS, 0);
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
            if underruns > self.underruns && self.bursts < MAX_BURSTS {
                self.bursts += 1;
                let _ = stream.set_buffer(self.bursts * burst(stream));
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
                "[audio] {calls} callbacks, mean {:.0} us, worst {:.0} us; {} underruns, buffer {} bursts",
                total as f64 / calls as f64 / 1e3,
                worst as f64 / 1e3,
                self.underruns,
                self.bursts
            );
        }
    }

    fn close(&mut self) {
        self.stream = None;
        self.player.output = false;
    }
}

fn burst(stream: &Stream) -> i32 {
    // SAFETY: an open stream.
    unsafe { ffi::AAudioStream_getFramesPerBurst(stream.raw) }
}

fn open(output: &'static Output) -> Result<Stream, String> {
    let data = output as *const Output as *mut c_void;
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
            ffi::AAudioStreamBuilder_setErrorCallback(builder, Some(lost), data);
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
    stream.set_buffer(BURSTS * burst(&stream))?;
    stream.start()?;
    log::info!(
        "[audio] output open: {RATE} Hz stereo, burst {} frames, buffer {BURSTS} bursts, low latency: {low_latency}",
        burst(&stream)
    );
    Ok(stream)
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
    match output.mixer.try_lock() {
        Ok(mut mixer) => mixer.render(out),
        // A closing stream's last call.
        Err(_) => out.fill(0.0),
    }
    let took = began.elapsed().as_nanos() as u64;
    output.calls.fetch_add(1, Relaxed);
    output.total_ns.fetch_add(took, Relaxed);
    output.worst_ns.fetch_max(took, Relaxed);
    ffi::AAUDIO_CALLBACK_RESULT_CONTINUE as _
}

/// AAudio's error callback: a stream can't be closed from here.
unsafe extern "C" fn lost(_: *mut ffi::AAudioStream, data: *mut c_void, _: ffi::aaudio_result_t) {
    // SAFETY: `open`'s leaked `Output`.
    (*(data as *const Output)).lost.store(true, Relaxed);
}
