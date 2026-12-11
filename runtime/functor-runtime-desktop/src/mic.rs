//! The desktop's side of `Sub.microphone`: the default input device through
//! cpal (rodio's), or — headless — the fixed clip of [`FakeCapture`], so a
//! scripted run records without hardware.

use std::sync::{Arc, Mutex};

use functor_runtime_common::microphone::{Capture, FakeCapture, MicEvent, MicHost};
use functor_runtime_common::sim_driver::{SimDriver, SimSnapshot};
use rodio::cpal::{
    self,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};

/// The shell's [`MicHost`] and which microphone it opens.
pub struct DesktopMic {
    pub host: MicHost,
    fake: bool,
}

impl DesktopMic {
    /// `fake` records the fixed clip instead of the default input.
    pub fn new(fake: bool) -> DesktopMic {
        DesktopMic {
            host: MicHost::default(),
            fake,
        }
    }

    /// Apply the commands this frame queued.
    pub fn dispatch(&mut self, snapshot: &mut SimSnapshot) {
        let fake = self.fake;
        self.host.dispatch(snapshot, || {
            if fake {
                Ok(Box::new(FakeCapture::tone()))
            } else {
                open_default_input()
            }
        });
    }

    /// Record, and push what the game hears into it. Whether anything was.
    pub fn deliver(&mut self, sim: &mut SimDriver) -> bool {
        self.host.deliver(sim)
    }
}

/// The default input device, recording: its first channel as 16-bit
/// samples, buffered by cpal's callback until taken, or the stream's error.
struct CpalCapture {
    _stream: cpal::Stream,
    rate: u32,
    buffer: Arc<Mutex<Vec<i16>>>,
    error: Arc<Mutex<Option<String>>>,
}

impl Capture for CpalCapture {
    fn rate(&self) -> u32 {
        self.rate
    }

    fn take(&mut self, out: &mut Vec<i16>) -> Result<(), String> {
        if let Some(e) = self.error.lock().unwrap_or_else(|e| e.into_inner()).take() {
            return Err(e);
        }
        out.append(&mut self.buffer.lock().unwrap_or_else(|e| e.into_inner()));
        Ok(())
    }
}

fn open_default_input() -> Result<Box<dyn Capture>, MicEvent> {
    let failed = |e: String| {
        log::warn!("microphone: {e}");
        MicEvent::Failed(e)
    };
    let device = cpal::default_host()
        .default_input_device()
        .ok_or_else(|| failed("no input device".to_string()))?;
    let supported = device
        .default_input_config()
        .map_err(|e| failed(e.to_string()))?;
    let channels = supported.channels().max(1) as usize;
    let config = supported.config();
    let buffer = Arc::new(Mutex::new(Vec::new()));
    let sink = buffer.clone();
    let push = move |samples: &mut dyn Iterator<Item = i16>| {
        sink.lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend(samples.step_by(channels));
    };
    let failure = Arc::new(Mutex::new(None));
    let report = failure.clone();
    // A disconnected device: the next take fails, so the game hears `Failed`.
    let error = move |e: cpal::StreamError| {
        *report.lock().unwrap_or_else(|e| e.into_inner()) = Some(format!("microphone: {e}"));
    };
    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => device.build_input_stream(
            &config,
            move |data: &[f32], _: &cpal::InputCallbackInfo| {
                push(&mut data.iter().map(|s| (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16))
            },
            error,
            None,
        ),
        cpal::SampleFormat::I16 => device.build_input_stream(
            &config,
            move |data: &[i16], _: &cpal::InputCallbackInfo| push(&mut data.iter().copied()),
            error,
            None,
        ),
        cpal::SampleFormat::U16 => device.build_input_stream(
            &config,
            move |data: &[u16], _: &cpal::InputCallbackInfo| {
                push(&mut data.iter().map(|s| (*s as i32 - 32_768) as i16))
            },
            error,
            None,
        ),
        other => return Err(failed(format!("unsupported sample format {other}"))),
    }
    .map_err(|e| failed(e.to_string()))?;
    stream.play().map_err(|e| failed(e.to_string()))?;
    Ok(Box::new(CpalCapture {
        _stream: stream,
        rate: config.sample_rate.0,
        buffer,
        error: failure,
    }))
}
