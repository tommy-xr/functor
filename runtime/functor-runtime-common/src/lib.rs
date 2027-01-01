#![cfg_attr(feature = "strict", deny(warnings))]

use std::any::Any;

#[cfg(target_arch = "wasm32")]
use serde::*;
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

#[cfg(target_arch = "wasm32")]
pub fn to_js_value<T>(value: &T) -> JsValue
where
    T: Serialize,
{
    serde_wasm_bindgen::to_value(value).unwrap()
}

#[cfg(target_arch = "wasm32")]
pub fn from_js_value<T>(value: JsValue) -> T
where
    T: for<'de> Deserialize<'de>,
{
    serde_wasm_bindgen::from_value(value).unwrap()
}

pub fn add(left: usize, right: usize) -> usize {
    left + right
}

pub struct OpaqueState {
    any: Box<dyn Any>,
}

impl OpaqueState {
    pub fn new<T: 'static>(obj: T) -> OpaqueState {
        OpaqueState { any: Box::new(obj) }
    }

    pub fn coerce<T: 'static + Clone + Sized>(opaque_state: OpaqueState) -> T {
        unsafe {
            // Convert Box<dyn Any> to raw pointer
            let raw = Box::into_raw(opaque_state.any);
            // Convert the raw pointer to Box<T>
            let boxed_t: Box<T> = Box::from_raw(raw as *mut T);
            // Unbox to get the inner T
            *boxed_t
        }
    }
}

pub mod anim;
pub mod animation;
pub mod asset;
pub mod audio;
// Its shell is Quest; `test` runs it on the host.
#[cfg(any(test, target_os = "android"))]
pub mod audio_mixer;
pub mod bounded_read;
mod camera;
pub mod cells;
pub mod close_up;
pub mod color_space;
pub mod composite;
pub mod data_watch;
#[cfg(not(target_arch = "wasm32"))]
pub mod debug_http;
pub mod debug_protocol;
#[cfg(not(target_arch = "wasm32"))]
pub mod device_files;
pub mod camera_frame;
pub mod camera_stream;
pub mod depth_frame;
mod depth_readback;
pub mod sensor_stream;
pub mod environment_depth;
pub mod fused_mesh;
mod fused_room;
pub mod events;
pub mod failure_caption;
pub mod failure_gif;
pub mod fog;
pub mod gpu_counters;
pub mod haptics;
mod frame;
pub mod frame_capture;
pub mod frame_stream;
pub mod frame_telemetry;
mod frame_time;
pub mod game_clock;
pub mod geometry;
mod input;
pub mod inspect;
pub mod inspector;
pub mod source_pick;
pub mod io;
pub mod jobs;
mod light;
pub mod lightmap;
pub mod loading;
pub mod manifest;
pub mod material;
pub mod math;
pub mod function_profile;
pub mod functor_lang_game_embedded;
pub mod functor_lang_prelude;
pub mod host_registry;
pub mod functor_lang_producer;
#[cfg(not(target_arch = "wasm32"))]
pub mod functor_lang_test;
pub mod microphone;
pub mod model;
pub mod multiview;
pub mod nav;
pub mod part_eval;
pub mod net;
pub mod physics;
pub mod physics_summary;
pub mod play_test;
pub mod portal;
pub mod pick;
pub mod protocol;
pub mod link_overlay;
pub mod link_panel;
pub mod load_status;
pub mod overlay_font;
pub mod push_cache;
pub mod reload_indicator;
pub mod render;
pub mod runtime_settings;
mod render_context;
pub mod render_target;
mod renderer;
mod scene3d;
pub mod scene_summary;
mod shader;
pub mod shadow;
pub mod passthrough_room;
pub mod skybox;
pub mod step_errors;
pub mod room_occlusion;
pub mod surface_grid;
mod shader_program;
mod sprite2d;
// The built-in font is an implementation detail of `Sprite.text`, not public
// API — nothing outside this crate should depend on its atlas layout.
mod sprite_font;
pub mod storage;
pub mod terrain;
// The shell's ordered handle on a producer, inline or on a sim thread.
#[cfg(not(target_arch = "wasm32"))]
pub mod sim_driver;
mod terrain_renderer;
pub mod texture;
pub mod timetravel;
pub mod trajectory;
pub mod ui;
pub mod ui_controls;
pub mod viewer;
#[cfg(not(target_arch = "wasm32"))]
pub mod visitor;
pub mod webview;
pub mod web_page;
mod viewport;

pub use camera::*;
pub use color_space::OutputColorspace;
pub use fog::Fog;
pub use frame::*;
pub use frame_time::*;
pub use game_clock::GameClock;
pub use input::*;
pub use light::*;
pub use render_context::*;
pub use render_target::RenderTargetDescriptor;
pub use renderer::*;
pub use skybox::SkyboxDescription;
pub use scene3d::*;
pub use sprite2d::{Camera2D, SpriteLayer};
pub use terrain::{TerrainDescription, TerrainGeometry, TerrainGrass, TerrainLayers};
pub use trajectory::{
    frame_preview, interactive_preview, overlay, presence_ease, presence_phase, presence_step,
    scene_preview, trajectory_trail, FramePreview, InteractivePreview, PreviewMode, PreviewOptions,
    SceneOverlays, ScenePreview, StrobeOptions, PRESENCE_RAMP_SECONDS,
};
pub use viewport::*;

#[cfg(all(test, feature = "ts"))]
mod ts_bindings;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_works() {
        let result = add(2, 2);
        assert_eq!(result, 4);
    }
}
