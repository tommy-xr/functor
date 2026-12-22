//! The GIF of a recorded `invariant` failure (`capture_failure`): which
//! recorded frames it shows, and their encoding.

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

/// The frames to show, oldest first, ending exactly on `failing`.
pub(super) fn frames_shown(failing: u64, oldest: u64) -> Vec<u64> {
    let mut frames: Vec<u64> = (0..=STEPS_BEFORE / STRIDE)
        .map_while(|back| failing.checked_sub(back * STRIDE))
        .take_while(|frame| *frame >= oldest)
        .collect();
    frames.reverse();
    frames
}

/// Decode a captured PNG at the GIF's size.
pub(super) fn shrink(png: &[u8]) -> Result<RgbaImage, String> {
    let image = image::load_from_memory(png)
        .map_err(|error| format!("could not decode a captured frame: {error}"))?
        .to_rgba8();
    let (width, height) = image.dimensions();
    if width <= MAX_WIDTH {
        return Ok(image);
    }
    let height = (height * MAX_WIDTH / width).max(1);
    Ok(image::imageops::thumbnail(&image, MAX_WIDTH, height))
}

/// Encode a looping GIF that rests on the last frame, outlined in red.
pub(super) fn encode(mut images: Vec<RgbaImage>) -> Result<Vec<u8>, String> {
    if let Some(failing) = images.last_mut() {
        outline(failing);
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
        let gif = encode(vec![blue.clone(), blue]).unwrap();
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
    }

    #[test]
    fn wide_captures_shrink_in_proportion() {
        let rgba = vec![0; 960 * 600 * 4];
        let png = functor_runtime_common::frame_capture::encode_rgba_png(960, 600, &rgba).unwrap();
        assert_eq!(shrink(&png).unwrap().dimensions(), (480, 300));
    }
}
