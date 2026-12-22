//! Writes a GIF of the steps up to each `invariant` failure of a dev run, and
//! a PNG of the failing frame. The recorded frames are redrawn into the back
//! buffer, one per loop pass before the pass draws its own picture, so the
//! window and `/state` never show them; a thread encodes them.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};

use functor_runtime_common::debug_protocol::InvariantViolation;
use functor_runtime_common::failure_gif;
use functor_runtime_common::sim_driver::SimDriver;
use functor_runtime_common::{events, frame_capture, Frame, FrameTime};
use image::RgbaImage;

/// A flickering invariant fails over and over; later ones say little new.
const MAX_RECORDINGS: u32 = 20;

/// The failure last written, its `gif` set.
type Written = Arc<Mutex<Option<InvariantViolation>>>;

pub struct FailureRecorder {
    enabled: bool,
    /// The producer's failure count last looked at.
    seen: u64,
    recordings: u32,
    active: Option<Recording>,
    written: Written,
}

/// Dropped early, it writes nothing.
struct Recording {
    frames: VecDeque<(Frame, FrameTime)>,
    /// The framebuffer the first frame was read from.
    size: Option<(u32, u32)>,
    pixels: SyncSender<RgbaImage>,
    /// Read back, waiting for room in `pixels`.
    unsent: Option<RgbaImage>,
}

impl FailureRecorder {
    pub fn new(enabled: bool) -> Self {
        FailureRecorder {
            enabled,
            seen: 0,
            recordings: 0,
            active: None,
            written: Written::default(),
        }
    }

    /// Start on a new failure a recorded step holds; `failures` is the
    /// producer's count. One that lands while another records is skipped.
    pub fn observe(&mut self, failures: u64, sim: &mut SimDriver) {
        if failures <= self.seen {
            return;
        }
        self.seen = failures;
        if !self.enabled || self.active.is_some() || self.recordings == MAX_RECORDINGS {
            return;
        }
        let Some((violation, frames)) = sim.call(|game| {
            let violation = game.invariant_violation().filter(|v| v.recorded)?;
            // `/state` numbers scene frame N as N + 1.
            let (oldest, _) = game.scene_frame_range()?;
            let picks: Vec<u64> = failure_gif::frames_shown(violation.frame, oldest + 1)
                .into_iter()
                .rev()
                .map(|frame| frame - 1)
                .collect();
            let frames = game.recorded_frames(&picks);
            // Without the failing frame there is nothing to show.
            (frames.first()?.0 + 1 == violation.frame).then_some((violation, frames))
        }) else {
            return;
        };
        self.recordings += 1;
        let frames: VecDeque<_> =
            frames.into_iter().rev().map(|(_, frame, time)| (frame, time)).collect();
        let (pixels, received) = sync_channel(2);
        let (count, written) = (frames.len(), self.written.clone());
        std::thread::spawn(move || match write(&violation, count, received) {
            Ok(None) => {}
            Ok(Some(path)) => {
                let path = path.display().to_string();
                *written.lock().unwrap() =
                    Some(InvariantViolation { gif: Some(path.clone()), ..violation });
                events::emit(events::RuntimeEvent::CaptureWritten { path });
            }
            Err(error) => eprintln!("[functor] could not write the failure GIF: {error}"),
        });
        self.active = Some(Recording { frames, size: None, pixels, unsent: None });
    }

    pub fn is_recording(&self) -> bool {
        self.active.is_some()
    }

    /// The next recorded frame to draw into the back buffer; follow it with
    /// [`Self::read_back`]. `None` while the encoder is behind, so the window
    /// never waits for it. A resized window ends the recording.
    pub fn next_frame(&mut self, size: (u32, u32)) -> Option<(Frame, FrameTime)> {
        let recording = self.active.as_mut()?;
        if *recording.size.get_or_insert(size) != size {
            self.active = None;
            return None;
        }
        if let Some(image) = recording.unsent.take() {
            match recording.pixels.try_send(image) {
                Ok(()) => {}
                Err(TrySendError::Full(image)) => {
                    recording.unsent = Some(image);
                    return None;
                }
                Err(TrySendError::Disconnected(_)) => {
                    self.active = None;
                    return None;
                }
            }
        }
        let next = recording.frames.pop_front();
        if next.is_none() {
            // All sent: hanging up tells the encoder.
            self.active = None;
        }
        next
    }

    /// Take the drawn frame for the encoder.
    ///
    /// # Safety
    /// The GL context must be current, with the drawn framebuffer bound.
    pub unsafe fn read_back(&mut self, gl: &glow::Context) {
        let Some(recording) = &mut self.active else { return };
        let Some((width, height)) = recording.size else { return };
        recording.unsent = frame_capture::read_bound_framebuffer_rgba(gl, width, height)
            .ok()
            .and_then(|rgba| RgbaImage::from_raw(width, height, rgba));
        if recording.unsent.is_none() {
            self.active = None;
        }
    }

    /// Adds the GIF's path to the failure it shows, for `/state`; callable
    /// off the render thread.
    pub fn annotate(
        &self,
    ) -> impl FnOnce(Option<InvariantViolation>) -> Option<InvariantViolation> + Send + 'static {
        let written = self.written.clone();
        move |violation| {
            let mut violation = violation?;
            if let Some(shown) = &*written.lock().unwrap() {
                if (shown.frame, &shown.message) == (violation.frame, &violation.message) {
                    violation.gif = shown.gif.clone();
                }
            }
            Some(violation)
        }
    }
}

/// Encode the `count` bottom-up images `received`, oldest first, and write
/// the GIF and PNG. `None` if the recording ended early.
fn write(
    violation: &InvariantViolation,
    count: usize,
    received: Receiver<RgbaImage>,
) -> Result<Option<PathBuf>, String> {
    let mut images = Vec::with_capacity(count);
    let mut failing = None;
    for mut image in received {
        image::imageops::flip_vertical_in_place(&mut image);
        if images.len() + 1 == count {
            failing = Some(image.clone());
        }
        images.push(failure_gif::shrink(image));
    }
    let Some(failing) = failing else { return Ok(None) };
    let gif = failure_gif::encode(images)?;
    let png = frame_capture::encode_rgba_png(failing.width(), failing.height(), &failing)?;
    let dir = failure_gif::default_dir("run");
    let path = dir.join(format!("invariant-{}.gif", violation.frame));
    std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(path.with_extension("png"), png))
        .and_then(|()| std::fs::write(&path, gif))
        .map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(Some(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn violation(frame: u64) -> InvariantViolation {
        InvariantViolation { frame, recorded: true, message: "broke".into(), gif: None }
    }

    #[test]
    fn a_recording_that_ends_early_writes_nothing() {
        let (pixels, received) = sync_channel(2);
        pixels.send(RgbaImage::new(8, 8)).unwrap();
        drop(pixels);
        assert_eq!(write(&violation(3), 2, received), Ok(None));
    }

    #[test]
    fn a_full_recording_writes_an_upright_png_beside_the_gif() {
        let mut bottom_up = RgbaImage::new(8, 8);
        bottom_up.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        let (pixels, received) = sync_channel(1);
        pixels.send(bottom_up).unwrap();
        drop(pixels);
        let gif = write(&violation(987_654), 1, received).unwrap().unwrap();
        assert!(std::fs::read(&gif).unwrap().starts_with(b"GIF89a"));
        let png = image::open(gif.with_extension("png")).unwrap().to_rgba8();
        assert_eq!(png.get_pixel(0, 7).0, [255, 0, 0, 255]);
        std::fs::remove_file(gif.with_extension("png")).unwrap();
        std::fs::remove_file(gif).unwrap();
    }

    #[test]
    fn only_the_failure_shown_gets_the_gif() {
        let recorder = FailureRecorder::new(true);
        *recorder.written.lock().unwrap() =
            Some(InvariantViolation { gif: Some("a.gif".into()), ..violation(5) });
        let gif = |frame| recorder.annotate()(Some(violation(frame))).unwrap().gif;
        assert_eq!(gif(5).as_deref(), Some("a.gif"));
        assert_eq!(gif(6), None);
        assert_eq!(recorder.annotate()(None), None);
    }
}
