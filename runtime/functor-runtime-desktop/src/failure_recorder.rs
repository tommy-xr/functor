//! Writes a GIF of the steps up to each `invariant` failure of a dev run, and
//! a PNG of the failing frame. The recorded frames are redrawn into the back
//! buffer, one per loop pass before the pass draws its own picture, so the
//! window and `/state` never show them; a thread encodes them.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use functor_runtime_common::debug_protocol::InvariantViolation;
use functor_runtime_common::failure_gif;
use functor_runtime_common::protocol::GameProducer;
use functor_runtime_common::sim_driver::SimDriver;
use functor_runtime_common::{events, frame_capture, Frame, FrameTime};
use image::RgbaImage;

/// A flickering invariant fails over and over; later ones say little new.
const MAX_RECORDINGS: u32 = 20;

/// The failure last written, by the producer's count, and its GIF's path.
type Written = Arc<Mutex<Option<(u64, String)>>>;

pub struct FailureRecorder {
    enabled: bool,
    /// The producer's failure count last looked at.
    seen: u64,
    recordings: u32,
    active: Option<Recording>,
    encoder: Option<JoinHandle<()>>,
    written: Written,
}

/// Dropped early, it writes nothing.
struct Recording {
    /// Scene frames still to draw, oldest first, ending on the failure.
    picks: VecDeque<u64>,
    /// The history and program they belong to.
    history: History,
    /// The framebuffer the first frame was read from.
    size: Option<(u32, u32)>,
    pixels: SyncSender<Shot>,
    /// Read back, waiting for room in `pixels`.
    unsent: Option<Shot>,
}

struct Shot {
    /// Bottom row first, as GL reads it.
    image: RgbaImage,
    failing: bool,
}

type History = (u64, u64);

fn history(game: &dyn GameProducer) -> History {
    (game.scene_timeline_generation(), game.scene_program_revision())
}

impl FailureRecorder {
    pub fn new(enabled: bool) -> Self {
        FailureRecorder {
            enabled,
            seen: 0,
            recordings: 0,
            active: None,
            encoder: None,
            written: Written::default(),
        }
    }

    /// Start on a new failure a recorded step holds; `failures` is the
    /// producer's count. One that lands before the last is written is skipped.
    pub fn observe(&mut self, failures: u64, sim: &mut SimDriver) {
        if failures <= self.seen {
            return;
        }
        self.seen = failures;
        let busy = self.active.is_some()
            || self.encoder.as_ref().is_some_and(|encoder| !encoder.is_finished());
        if !self.enabled || busy || self.recordings == MAX_RECORDINGS {
            return;
        }
        let Some((frame, picks, history)) = sim.call(|game| {
            let failing = game.invariant_violation().filter(|v| v.recorded)?.frame;
            // `/state` numbers scene frame N as N + 1.
            let (oldest, _) = game.scene_frame_range()?;
            let picks: VecDeque<u64> = failure_gif::frames_shown(failing, oldest + 1)
                .into_iter()
                .map(|frame| frame - 1)
                .collect();
            Some((failing, picks, history(game)))
        }) else {
            return;
        };
        self.recordings += 1;
        let (pixels, received) = sync_channel(2);
        let written = self.written.clone();
        let name = format!("invariant-{frame}-{failures}");
        self.encoder = Some(std::thread::spawn(move || match write(&name, received) {
            Ok(None) => {}
            Ok(Some(path)) => {
                let path = path.display().to_string();
                *written.lock().unwrap() = Some((failures, path.clone()));
                events::emit(events::RuntimeEvent::CaptureWritten { path });
            }
            Err(error) => eprintln!("[functor] no failure GIF: {error}"),
        }));
        self.active = Some(Recording { picks, history, size: None, pixels, unsent: None });
    }

    pub fn is_recording(&self) -> bool {
        self.active.is_some()
    }

    /// The next recorded frame to draw into the back buffer; follow it with
    /// [`Self::read_back`]. `None` while the encoder is behind, so the window
    /// never waits for it. A resized window, a rewind or a reload ends the
    /// recording.
    pub fn next_frame(
        &mut self,
        size: (u32, u32),
        sim: &mut SimDriver,
    ) -> Option<(Frame, FrameTime)> {
        let recording = self.active.as_mut()?;
        let next = recording.advance(size, sim);
        if next.is_none() && recording.unsent.is_none() {
            // Hanging up tells the encoder.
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
            .and_then(|rgba| RgbaImage::from_raw(width, height, rgba))
            .map(|image| Shot { image, failing: recording.picks.is_empty() });
        if recording.unsent.is_none() {
            self.active = None;
        }
    }

    /// Adds the GIF's path to the latest failure, given the producer's count,
    /// for `/state`; callable off the render thread.
    pub fn annotate(
        &self,
    ) -> impl FnOnce(u64, Option<InvariantViolation>) -> Option<InvariantViolation> + Send + 'static
    {
        let written = self.written.clone();
        move |failures, violation| {
            let written = written.lock().unwrap();
            let gif = written.as_ref().filter(|(failure, _)| *failure == failures);
            let gif = gif.map(|(_, path)| path.clone());
            violation.map(|violation| InvariantViolation { gif, ..violation })
        }
    }
}

impl Recording {
    /// `None` with `unsent` still held: try again next pass. Otherwise the
    /// recording is over.
    fn advance(&mut self, size: (u32, u32), sim: &mut SimDriver) -> Option<(Frame, FrameTime)> {
        if *self.size.get_or_insert(size) != size {
            self.unsent = None;
            return None;
        }
        if let Some(shot) = self.unsent.take() {
            if let Err(TrySendError::Full(shot)) = self.pixels.try_send(shot) {
                self.unsent = Some(shot);
                return None;
            }
        }
        let expected = self.history;
        // A frame that can't be redrawn is left out.
        while let Some(pick) = self.picks.pop_front() {
            let redrawn = sim.call(move |game| {
                (history(game) == expected).then(|| game.recorded_frames(&[pick]))
            })?;
            if let Some((_, frame, time)) = redrawn.into_iter().next() {
                return Some((frame, time));
            }
        }
        None
    }
}

/// Encode what is `received`, oldest first, and write the GIF and PNG. `None`
/// if the recording ended before the failing frame.
fn write(name: &str, received: Receiver<Shot>) -> Result<Option<PathBuf>, String> {
    let mut images = Vec::new();
    let mut png = None;
    for Shot { mut image, failing } in received {
        image::imageops::flip_vertical_in_place(&mut image);
        if failing {
            png = Some(frame_capture::encode_rgba_png(image.width(), image.height(), &image)?);
        }
        images.push(failure_gif::shrink(image));
    }
    let Some(png) = png else { return Ok(None) };
    let gif = failure_gif::encode(images)?;
    failure_gif::save(&failure_gif::default_dir("run"), name, &gif, &png).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn received(shots: Vec<Shot>) -> Receiver<Shot> {
        let (pixels, received) = sync_channel(shots.len());
        for shot in shots {
            pixels.send(shot).ok().unwrap();
        }
        received
    }

    #[test]
    fn a_recording_that_ends_early_writes_nothing() {
        let shots = vec![Shot { image: RgbaImage::new(8, 8), failing: false }];
        assert_eq!(write("early", received(shots)), Ok(None));
    }

    #[test]
    fn a_full_recording_writes_an_upright_png_beside_the_gif() {
        let mut image = RgbaImage::new(8, 8);
        image.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        let gif = write("full", received(vec![Shot { image, failing: true }])).unwrap().unwrap();
        assert!(std::fs::read(&gif).unwrap().starts_with(b"GIF89a"));
        let png = image::open(gif.with_extension("png")).unwrap().to_rgba8();
        assert_eq!(png.get_pixel(0, 7).0, [255, 0, 0, 255]);
        std::fs::remove_dir_all(gif.parent().unwrap()).unwrap();
    }

    /// A game counting its steps, its invariant failing at 10, run to there.
    fn failed_game(name: &str) -> (SimDriver, PathBuf) {
        let dir = std::env::temp_dir().join(format!("functor-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("game.fun"),
            "let init = { n: 0.0 }\n\
             let tick = (m, dt, tts) => { n: m.n + 1.0 }\n\
             let invariant = (m) => m.n < 10.0\n\
             let draw = (m, tts) => Frame.create(\n\
               Camera3D.lookAt(Vec3.make(m.n, 2.0, -6.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n",
        )
        .unwrap();
        let game = crate::functor_lang_game::FunctorLangGame::create(
            dir.join("game.fun").to_str().unwrap(),
        );
        let mut sim = SimDriver::inline(Box::new(game));
        for step in 1..=10 {
            sim.tick(FrameTime { tts: step as f32 / 60.0, dts: 1.0 / 60.0 });
        }
        (sim, dir)
    }

    #[test]
    fn the_recorded_frames_come_back_in_order_up_to_the_failure() {
        let (mut sim, dir) = failed_game("failure-order");
        let mut recorder = FailureRecorder::new(true);
        let failures = sim.call(|game| game.invariant_failures());
        assert_eq!(failures, 1);
        recorder.observe(failures, &mut sim);
        let eyes: Vec<f32> = std::iter::from_fn(|| recorder.next_frame((8, 8), &mut sim))
            .map(|(frame, _)| frame.camera.eye[0])
            .collect();
        assert_eq!(eyes, [1.0, 4.0, 7.0, 10.0]);
        assert!(!recorder.is_recording());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_rewind_or_a_resize_ends_the_recording() {
        for rewound in [true, false] {
            let (mut sim, dir) = failed_game(&format!("failure-ended-{rewound}"));
            let mut recorder = FailureRecorder::new(true);
            recorder.observe(1, &mut sim);
            assert!(recorder.next_frame((8, 8), &mut sim).is_some());
            if rewound {
                sim.call(|game| game.rewind_scene_to(4)).unwrap();
            }
            let size = if rewound { (8, 8) } else { (9, 8) };
            assert!(recorder.next_frame(size, &mut sim).is_none());
            assert!(!recorder.is_recording());
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    /// The same frame and message can fail again after a rewind.
    #[test]
    fn a_repeated_failure_does_not_show_the_old_gif() {
        let recorder = FailureRecorder::new(true);
        *recorder.written.lock().unwrap() = Some((1, "a.gif".into()));
        let violation =
            InvariantViolation { frame: 5, recorded: true, message: "x".into(), gif: None };
        let gif = |failures| recorder.annotate()(failures, Some(violation.clone())).unwrap().gif;
        assert_eq!(gif(1).as_deref(), Some("a.gif"));
        assert_eq!(gif(2), None);
    }
}
