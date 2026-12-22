//! The GIF of a recorded `invariant` failure: which recorded frames it shows,
//! and their encoding. The desktop shell writes one on each failure; the MCP
//! `capture_failure` tool records one over the debug server.

use std::path::{Path, PathBuf};
use std::time::Duration;

use image::codecs::gif::{GifEncoder, Repeat};
use image::{Delay, Frame, Rgba, RgbaImage};

/// Two seconds of 60 Hz steps, every third one: real time at 20 fps, which a
/// GIF's 10 ms delay units hold exactly. Steps of another `dt` play at this
/// rate too.
const STEPS_BEFORE: u64 = 120;
const STRIDE: u64 = 3;
const FRAME_DELAY: Duration = Duration::from_millis(50);
/// How long the loop rests on the failing frame.
const HOLD: Duration = Duration::from_millis(1500);
/// Wider captures shrink to this; the PNG keeps full size.
const MAX_WIDTH: u32 = 480;
const BORDER: u32 = 4;
const RED: Rgba<u8> = Rgba([255, 40, 60, 255]);

/// Where a failure's files go unless told: outside the project, so they land
/// in no commit, export or push. The pid keeps two processes' `run`s apart.
pub fn default_dir(run: &str) -> PathBuf {
    std::env::temp_dir()
        .join("functor-failures")
        .join(format!("{}-{run}", std::process::id()))
}

/// Write `<name>.png`, then `<name>.gif`, whose path it returns.
pub fn save(dir: &Path, name: &str, gif: &[u8], png: &[u8]) -> Result<PathBuf, String> {
    let path = dir.join(format!("{name}.gif"));
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(path.with_extension("png"), png))
        .and_then(|()| std::fs::write(&path, gif))
        .map_err(|error| format!("could not write {}: {error}", path.display()))?;
    Ok(path)
}

/// The frames to show, oldest first, ending exactly on `failing`.
pub fn frames_shown(failing: u64, oldest: u64) -> Vec<u64> {
    let mut frames: Vec<u64> = (0..=STEPS_BEFORE / STRIDE)
        .map_while(|back| failing.checked_sub(back * STRIDE))
        .take_while(|frame| *frame >= oldest)
        .collect();
    frames.reverse();
    frames
}

/// Decode a captured PNG at the GIF's size.
pub fn shrink_png(png: &[u8]) -> Result<RgbaImage, String> {
    image::load_from_memory(png)
        .map(|image| shrink(image.to_rgba8()))
        .map_err(|error| format!("could not decode a captured frame: {error}"))
}

/// The GIF's size for a `width`×`height` capture.
pub fn size(width: u32, height: u32) -> (u32, u32) {
    crate::frame_stream::fit_within(width, height, Some(MAX_WIDTH), None)
}

/// Fit an image to the GIF's width.
pub fn shrink(image: RgbaImage) -> RgbaImage {
    let (width, height) = size(image.width(), image.height());
    if (width, height) == image.dimensions() {
        return image;
    }
    image::imageops::thumbnail(&image, width, height)
}

/// Encode a looping GIF that rests on the last frame, outlined in red, with
/// `caption` under every frame.
pub fn encode(mut images: Vec<RgbaImage>, caption: Option<&RgbaImage>) -> Result<Vec<u8>, String> {
    if let Some(failing) = images.last_mut() {
        outline(failing);
    }
    if let Some(caption) = caption {
        for image in &mut images {
            let height = image.height();
            let mut taller = RgbaImage::new(image.width(), height + caption.height());
            image::imageops::replace(&mut taller, image, 0, 0);
            image::imageops::replace(&mut taller, caption, 0, height as i64);
            *image = taller;
        }
    }
    let last = images.len().saturating_sub(1);
    let mut gif = Vec::new();
    // Speed 10 of 1 (best palette) to 30 (fastest).
    let mut encoder = GifEncoder::new_with_speed(&mut gif, 10);
    encoder
        .set_repeat(Repeat::Infinite)
        .and_then(|()| {
            encoder.encode_frames(images.into_iter().enumerate().map(|(index, image)| {
                let delay = if index == last { HOLD } else { FRAME_DELAY };
                Frame::from_parts(image, 0, 0, Delay::from_saturating_duration(delay))
            }))
        })
        .map_err(|error| format!("could not encode the GIF: {error}"))?;
    drop(encoder);
    Ok(gif)
}

fn outline(image: &mut RgbaImage) {
    let (width, height) = image.dimensions();
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        if x.min(y).min(width - 1 - x).min(height - 1 - y) < BORDER {
            *pixel = RED;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::gif::GifDecoder;
    use image::AnimationDecoder;

    #[test]
    fn frames_end_on_the_failure_and_stay_in_the_recording() {
        let frames = frames_shown(130, 1);
        assert_eq!((frames.len(), frames[0], frames[40]), (41, 10, 130));
        assert_eq!(frames_shown(8, 1), [2, 5, 8]);
        assert_eq!(frames_shown(130, 126), [127, 130]);
        assert_eq!(frames_shown(1, 1), [1]);
    }

    #[test]
    fn the_gif_rests_on_an_outlined_last_frame() {
        let blue = RgbaImage::from_pixel(20, 20, Rgba([0, 0, 255, 255]));
        let caption = RgbaImage::from_pixel(20, 6, Rgba([0, 255, 0, 255]));
        let gif = encode(vec![blue.clone(), blue], Some(&caption)).unwrap();
        let frames = GifDecoder::new(std::io::Cursor::new(gif))
            .unwrap()
            .into_frames()
            .collect_frames()
            .unwrap();
        let delays: Vec<Duration> = frames.iter().map(|f| f.delay().into()).collect();
        assert_eq!(delays, [FRAME_DELAY, HOLD]);
        let red = |frame: &Frame, at| frame.buffer().get_pixel(at, at).0[0] > 200;
        assert!(!red(&frames[0], 0), "only the failing frame is outlined");
        assert!(red(&frames[1], 0) && !red(&frames[1], 10));
        for frame in &frames {
            assert_eq!(frame.buffer().dimensions(), (20, 26));
            assert!(frame.buffer().get_pixel(10, 23).0[1] > 200, "the caption is below");
        }
    }

    #[test]
    fn wide_captures_shrink_in_proportion() {
        let shrunk = shrink(RgbaImage::new(960, 600));
        assert_eq!(shrunk.dimensions(), (480, 300));
    }
}
