//! Print the `.fun` source of what a point on a game's first frame shows, or of
//! what a headset's controller points at in it (poses as `POST /input` takes).
//!
//! ```sh
//! cargo run -q -p functor_runtime_common --example pick_source -- examples/primitives 560 330
//! cargo run -q -p functor_runtime_common --example pick_source -- <dir> <x> <y> [<width> <height> [<tts>]]
//! cargo run -q -p functor_runtime_common --example pick_source -- <dir> --controller '{"position":[0.2,-0.3,0]}' ['<head>' [<tts>]]
//! ```

use std::collections::HashMap;
use std::path::Path;

use functor_runtime_common::source_pick::{pick_project, Pointer};
use functor_runtime_common::viewer::DebugCamera;
use functor_runtime_common::TrackingPose;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number = |i: usize, default: Option<f32>| -> f32 {
        match (args.get(i), default) {
            (Some(text), _) => text.parse().unwrap_or_else(|_| usage()),
            (None, Some(default)) => default,
            (None, None) => usage(),
        }
    };
    let dir = args.first().map(String::as_str).unwrap_or_else(|| usage());
    let manifest: serde_json::Value =
        match std::fs::read_to_string(Path::new(dir).join("functor.json")) {
            Ok(text) => {
                serde_json::from_str(&text).unwrap_or_else(|e| fail(format!("functor.json: {e}")))
            }
            Err(_) => serde_json::Value::Null,
        };
    let project = functor_lang::project::load_with_bundled_modules(
        &Path::new(dir).join(manifest["entry"].as_str().unwrap_or("game.fun")),
        &HashMap::new(),
        &functor_prelude::bundled_modules(),
    )
    .unwrap_or_else(|e| fail(e.render()));
    // Asset and file paths are relative to the game.
    std::env::set_current_dir(dir).unwrap_or_else(|e| fail(e.to_string()));
    let pose = |i: usize| match args.get(i) {
        Some(text) => {
            serde_json::from_str(text).unwrap_or_else(|e| fail(format!("bad pose {text}: {e}")))
        }
        None => TrackingPose::IDENTITY,
    };
    let attached = DebugCamera::default();
    let (pointer, tts) = match args.get(1).map(String::as_str) {
        Some("--controller") if args.len() < 3 => usage(),
        Some("--controller") => {
            // As without a camera feed: a stand-in room is drawn.
            let pointer = Pointer::Controller {
                aim: pose(2),
                head: pose(3),
                feed_composited: false,
            };
            (pointer, number(4, Some(0.0)))
        }
        _ => {
            let at = (number(1, None), number(2, None));
            let size = (number(3, Some(800.0)), number(4, Some(600.0)));
            let view = &attached;
            (Pointer::Screen { at, size, view }, number(5, Some(0.0)))
        }
    };
    match pick_project(&project, pointer, tts) {
        Ok(json) => println!(
            "{}",
            serde_json::to_string_pretty(&json).expect("plain JSON")
        ),
        Err(e) => fail(project.sources.render(e.span.start, &e.message)),
    }
}

fn usage() -> ! {
    fail(
        "usage: pick_source <project dir> <x> <y> [<width> <height> [<tts>]]\n\
       pick_source <project dir> --controller <aim pose> [<head pose> [<tts>]]"
            .to_string(),
    )
}

fn fail(message: String) -> ! {
    eprintln!("{message}");
    std::process::exit(1)
}
