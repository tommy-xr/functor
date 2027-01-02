//! The Quest (Meta Horizon OS) runtime shell: OpenXR + EGL/GLES, rendering
//! through the same `functor_runtime_common::render_frame` path as the
//! desktop and web shells.
//!
//! Phase 1 (this file): a complete, honest OpenXR shell that cross-compiles —
//! android_main → EGL context → OpenXR instance/session → per-eye swapchains →
//! frame loop rendering a `Frame` per eye with head-pose cameras. The scene is
//! a placeholder until device bring-up wires the Functor Lang producer + network
//! reload (`POST /reload-source`) so games arrive over the network — the
//! runtime APK ships once, games are text.
//!
//! Structure mirrors shock2quest's `runtimes/oculus_runtime` (the reference
//! implementation) with its hard-won Quest gotchas kept:
//! - EGL config chosen MANUALLY, not via `eglChooseConfig` (Android injects
//!   multisample flags into the match).
//! - A tiny pbuffer surface backs the context; OpenXR renders into swapchain
//!   images, never a window surface.
//! - Swapchains are `SRGB8_ALPHA8`; `FRAMEBUFFER_SRGB` must NOT be enabled on
//!   top (double-sRGB washout). GLES has no GL_FRAMEBUFFER_SRGB toggle — the
//!   sRGB encode happens because the swapchain format says so.
//! - Two swapchains, one per eye, two render passes. Multiview
//!   (`GL_OVR_multiview2`) is an optimization for later.
//!
//! Modernized vs shock2quest: crates.io `openxr` 0.21 (its vendored openxrs
//! fork predates the 0.18 release that shipped GLES/Android support),
//! `android-activity` instead of the deprecated `ndk-glue`.

use std::collections::HashSet;
use std::sync::{mpsc, Arc};
use std::time::Instant;

use android_activity::{AndroidApp, InputStatus, MainEvent, PollEvent};
use functor_runtime_common::asset::AssetCache;
use functor_runtime_common::audio::Listener;
use functor_runtime_common::debug_protocol::{
    CaptureError, Captured, DebugRequest, DisplayRefreshRate, InputCommand, MirrorSnapshot, RuntimeState,
    RuntimeView, RuntimeViewport, PickCommand, PickHand, ProjectSession,
};
use functor_runtime_common::device_files::{Candidate, DeviceFiles};
use functor_runtime_common::environment_depth::EnvironmentDepthSource;
use functor_runtime_common::frame_telemetry::{us, FrameRecord, FrameTelemetry};
use functor_runtime_common::functor_lang_game_embedded::{FunctorLangEmbeddedGame, NativePlatform};
use functor_runtime_common::protocol::GameProducer;
use functor_runtime_common::reload_indicator::{ReloadIndicator, ReloadIndicatorPainter};
use functor_runtime_common::runtime_settings::FoveationLevel;
use functor_runtime_common::haptics::{Hand, HapticPulse};
use functor_runtime_common::net::ws_host;
use functor_runtime_common::sim_driver::{FrameRequest, SimDriver, SimSnapshot};
use functor_runtime_common::source_pick::{self, Pointer};
use functor_runtime_common::{
    rig_reference, Frame, FrameTime, GameClock, InputSnapshot, Key, SceneContext, TrackingPose,
    Viewport, XrControllerSnapshot, XrInputSnapshot,
};
use cgmath::{Matrix4, SquareMatrix};
use khronos_egl as egl;
use openxr as xr;

mod aaudio;
mod audio;
mod battery;
mod link;
mod multiview;
mod body;
mod environment_depth;
mod passthrough;
mod panel;
mod passthrough_camera;
mod voice;
mod web_page;

/// GLES version to request. Quest 3 supports 3.2.
/// Display refresh rate to aim for at startup, in Hz.
///
/// Quest 3 offers 72/80/90/120 (120 only when enabled in headset settings);
/// the runtime defaults to 72 and only changes on request. This picks the
/// highest offered rate that does not exceed the target, so a headset
/// advertising fewer options still gets a sane choice. A session can ask for
/// another offered rate later via `POST /display-refresh-rate`
/// (`functor run vr --refresh-rate <hz>`), and a game's `config` replaces this
/// default with `Xr.refreshRate` each time it loads.
///
/// Raising this raises the frame budget's difficulty in exact proportion —
/// 13.8 ms at 72 Hz, 12.5 at 80, 11.1 at 90, 8.3 at 120 — so it is a measured
/// decision, not a preference. See the `oculus-profiling` skill.
///
/// 80 Hz measured clean on a Quest 3 running `examples/terrain` once foveation
/// was enabled (10.6 ms of a 12.5 ms budget, zero stale frames). 90 Hz did not
/// hold: the mean looks close, but p5 collapses to 45-70 fps and 670-998 frames
/// go stale in 30 s, which is visible judder rather than a rounding error.
const TARGET_REFRESH_RATE: f32 = 80.0;

const GLES_MAJOR: i32 = 3;
const GLES_MINOR: i32 = 2;

/// Color format for the swapchains (GL_SRGB8_ALPHA8): the compositor expects
/// sRGB-encoded output, and an sRGB internal format makes GL do the encode.
///
/// The contract with the shared renderer (`functor_runtime_common::color_space`):
/// this shell declares `OutputColorspace::Srgb` at init, so the shared
/// shaders' `functorOutput` epilogue passes linear values through and THIS
/// format's hardware encode is the single linear→sRGB conversion — the same
/// linear-space shading desktop/web produce, encoded by the surface instead
/// of the shader. Changing either side alone double- or un-encodes every
/// pixel on device.
const COLOR_FORMAT: u32 = glow::SRGB8_ALPHA8;

struct EglContext {
    instance: egl::DynamicInstance<egl::EGL1_4>,
    display: egl::Display,
    config: egl::Config,
    context: egl::Context,
    /// A throwaway 16x16 pbuffer: EGL requires *some* surface to make the
    /// context current, but all real rendering goes to swapchain FBOs.
    _pbuffer: egl::Surface,
}

/// Create the EGL context OpenXR will share. The config is selected by hand:
/// `eglChooseConfig` on Android silently prefers multisampled configs, which
/// the XR compositor rejects — iterate `get_configs` and match exact
/// attributes instead (the shock2quest lesson).
fn init_egl() -> EglContext {
    let lib = unsafe { libloading::Library::new("libEGL.so") }.expect("load libEGL.so");
    let instance = unsafe { egl::DynamicInstance::<egl::EGL1_4>::load_required_from(lib) }
        .expect("load EGL 1.4");

    let display = unsafe { instance.get_display(egl::DEFAULT_DISPLAY) }.expect("EGL display");
    instance.initialize(display).expect("EGL initialize");

    // EGL_OPENGL_ES3_BIT: not exposed by khronos-egl's 1.4 API surface (it's
    // an EGL 1.5 / KHR_create_context constant), value per the Khronos
    // registry.
    const OPENGL_ES3_BIT: egl::Int = 0x0040;

    let mut chosen = None;
    let configs = {
        // Size to the driver's real count — Adreno exposes hundreds, and a
        // truncated list can hide the one config we need (`get_configs` fills
        // only up to the Vec's capacity).
        let count = instance
            .get_config_count(display)
            .expect("EGL config count");
        let mut configs = Vec::with_capacity(count);
        instance
            .get_configs(display, &mut configs)
            .expect("EGL configs");
        configs
    };
    for config in configs {
        let attr = |a: egl::Int| instance.get_config_attrib(display, config, a).unwrap_or(-1);
        // Exact 8888, no depth/stencil (per-eye renderbuffers own depth), no
        // MSAA — plus the two masks Meta's reference ovrEgl checks: the
        // config must back an ES3 context and a pbuffer surface.
        if attr(egl::RED_SIZE) == 8
            && attr(egl::GREEN_SIZE) == 8
            && attr(egl::BLUE_SIZE) == 8
            && attr(egl::ALPHA_SIZE) == 8
            && attr(egl::DEPTH_SIZE) == 0
            && attr(egl::STENCIL_SIZE) == 0
            && attr(egl::SAMPLES) == 0
            && attr(egl::RENDERABLE_TYPE) & OPENGL_ES3_BIT != 0
            && attr(egl::SURFACE_TYPE) & egl::PBUFFER_BIT != 0
        {
            chosen = Some(config);
            break;
        }
    }
    let config = chosen.expect("no ES3-capable 8888 EGL config without MSAA");

    let context = instance
        .create_context(
            display,
            config,
            None,
            &[
                egl::CONTEXT_MAJOR_VERSION,
                GLES_MAJOR,
                egl::CONTEXT_MINOR_VERSION,
                GLES_MINOR,
                egl::NONE,
            ],
        )
        .expect("EGL context");

    let pbuffer = instance
        .create_pbuffer_surface(
            display,
            config,
            &[egl::WIDTH, 16, egl::HEIGHT, 16, egl::NONE],
        )
        .expect("EGL pbuffer");

    instance
        .make_current(display, Some(pbuffer), Some(pbuffer), Some(context))
        .expect("EGL make_current");

    EglContext {
        instance,
        display,
        config,
        context,
        _pbuffer: pbuffer,
    }
}


/// Default foveation level, used dynamically until a game's `settings` pins
/// one. `HIGH` shades the far periphery at the lowest rate and is the usual
/// choice for content whose edges are ground texture rather than text or thin
/// geometry — which is exactly a terrain vista.
const FOVEATION_LEVEL: xr::sys::FoveationLevelFB = xr::sys::FoveationLevelFB::HIGH;

/// Build and attach a foveation profile to every swapchain: `level` pins the game's
/// `Xr.foveation`, `None` restores the default (HIGH, dynamic, so the runtime
/// lowers it while the GPU has headroom). Profiles can change at any time.
fn apply_foveation(
    instance: &xr::Instance,
    session: &xr::Session<xr::OpenGlEs>,
    eyes: &[EyeTarget],
    shared: Option<&multiview::SharedTarget>,
    level: Option<FoveationLevel>,
) {
    use xr::sys::{FoveationDynamicFB as Dynamic, FoveationLevelFB as Level};
    let (fb_level, dynamic) = match level {
        None => (FOVEATION_LEVEL, Dynamic::LEVEL_ENABLED),
        Some(FoveationLevel::Off) => (Level::NONE, Dynamic::DISABLED),
        Some(FoveationLevel::Low) => (Level::LOW, Dynamic::DISABLED),
        Some(FoveationLevel::Medium) => (Level::MEDIUM, Dynamic::DISABLED),
        Some(FoveationLevel::High) => (Level::HIGH, Dynamic::DISABLED),
    };
    match session.create_foveation_profile(Some(xr::FoveationLevelProfile {
        level: fb_level,
        vertical_offset: 0.0,
        dynamic,
    })) {
        Ok(profile) => {
            for (eye, target) in ["left", "right"].iter().zip(eyes.iter()) {
                attach_foveation(instance, &target.swapchain, &profile, eye);
            }
            if let Some(shared) = shared {
                attach_foveation(instance, &shared.swapchain, &profile, "shared");
            }
            let source = if level.is_some() {
                "fixed, from settings"
            } else {
                "dynamic, default"
            };
            log::info!("fixed foveated rendering: {fb_level:?} ({source})");
        }
        Err(e) => log::warn!("cannot create a foveation profile: {e}"),
    }
}

/// Attach a fixed-foveation profile to one swapchain.
///
/// `xrUpdateSwapchainFB` has no safe wrapper in the `openxr` crate — only the
/// raw function pointer — so the state struct is built and passed by hand. The
/// call is per swapchain, and we render one per eye.
///
/// Failure is logged and ignored: foveation is an optimisation, and a headset
/// that refuses it should still render.
fn attach_foveation(
    instance: &xr::Instance,
    swapchain: &xr::Swapchain<xr::OpenGlEs>,
    profile: &xr::FoveationProfileFB,
    eye: &str,
) {
    let Some(ext) = instance.exts().fb_swapchain_update_state.as_ref() else {
        return;
    };
    let mut state = xr::sys::SwapchainStateFoveationFB {
        ty: xr::sys::SwapchainStateFoveationFB::TYPE,
        next: std::ptr::null_mut(),
        flags: xr::sys::SwapchainStateFoveationFlagsFB::EMPTY,
        profile: profile.as_raw(),
    };
    // The state structs are a tagged union discriminated by `ty`; the API takes
    // the base header and reads the concrete struct behind it.
    let header = &mut state as *mut _ as *mut xr::sys::SwapchainStateBaseHeaderFB;
    let result = unsafe { (ext.update_swapchain)(swapchain.as_raw(), header) };
    if result != xr::sys::Result::SUCCESS {
        log::warn!("foveation not applied to the {eye} swapchain: {result:?}");
    }
}

/// `GL_EXT_multisampled_render_to_texture`: an FBO that multisamples into a
/// single-sample texture. On a tiler (Adreno) the samples live only in tile
/// memory and resolve as each tile is stored, so `Xr.msaa` costs shading and
/// tile passes, not bandwidth or memory.
#[derive(Clone, Copy)]
struct Msrtt {
    max_samples: u32,
    /// `glRenderbufferStorageMultisampleEXT`, which glow does not expose. The
    /// depth attachment must come from it to match the color's samples.
    renderbuffer_storage: unsafe extern "system" fn(u32, i32, u32, i32, i32),
}

/// `GL_MAX_SAMPLES_EXT` / `GL_TEXTURE_SAMPLES_EXT`.
const MAX_SAMPLES_EXT: u32 = 0x8D57;
const TEXTURE_SAMPLES_EXT: u32 = 0x8D6C;

impl Msrtt {
    /// `None` when the driver lacks the extension.
    fn load(gl: &glow::Context, egl: &EglContext) -> Option<Self> {
        use glow::HasContext;
        if !gl
            .supported_extensions()
            .contains("GL_EXT_multisampled_render_to_texture")
        {
            return None;
        }
        let proc = egl
            .instance
            .get_proc_address("glRenderbufferStorageMultisampleEXT")?;
        Some(Self {
            max_samples: unsafe { gl.get_parameter_i32(MAX_SAMPLES_EXT) }.max(1) as u32,
            // SAFETY: the extension defines this signature for the entry point.
            renderbuffer_storage: unsafe { std::mem::transmute(proc) },
        })
    }
}

/// One eye's rendering target: an OpenXR swapchain plus an FBO + depth
/// renderbuffer per swapchain image.
struct EyeTarget {
    swapchain: xr::Swapchain<xr::OpenGlEs>,
    images: Vec<u32>,
    framebuffers: Vec<glow::Framebuffer>,
    depth: Vec<glow::Renderbuffer>,
    /// `Xr.msaa`'s samples the FBOs were built for, and the samples the
    /// driver allocated (1 without `Msrtt`).
    requested_samples: u32,
    samples: u32,
    width: u32,
    height: u32,
    capture_supported: bool,
}

impl EyeTarget {
    /// Rebuild the FBOs at `requested` samples. The swapchain, and the
    /// foveation attached to it, are untouched.
    fn set_samples(&mut self, gl: &glow::Context, requested: u32, msrtt: Option<Msrtt>) {
        use glow::HasContext;
        unsafe {
            for fbo in self.framebuffers.drain(..) {
                gl.delete_framebuffer(fbo);
            }
            for depth in self.depth.drain(..) {
                gl.delete_renderbuffer(depth);
            }
        }
        let samples = match msrtt {
            Some(msrtt) => requested.min(msrtt.max_samples),
            None => 1,
        };
        let (width, height) = (self.width as i32, self.height as i32);
        for &texture in &self.images {
            unsafe {
                let texture = glow::NativeTexture(std::num::NonZeroU32::new(texture).unwrap());
                let fbo = gl.create_framebuffer().expect("fbo");
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
                let depth = gl.create_renderbuffer().expect("depth rb");
                gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth));
                match msrtt.filter(|_| samples > 1) {
                    Some(msrtt) => {
                        gl.framebuffer_texture_2d_multisample(
                            glow::FRAMEBUFFER,
                            glow::COLOR_ATTACHMENT0,
                            glow::TEXTURE_2D,
                            Some(texture),
                            0,
                            samples as i32,
                        );
                        (msrtt.renderbuffer_storage)(
                            glow::RENDERBUFFER,
                            samples as i32,
                            glow::DEPTH24_STENCIL8,
                            width,
                            height,
                        );
                    }
                    None => {
                        gl.framebuffer_texture_2d(
                            glow::FRAMEBUFFER,
                            glow::COLOR_ATTACHMENT0,
                            glow::TEXTURE_2D,
                            Some(texture),
                            0,
                        );
                        gl.renderbuffer_storage(
                            glow::RENDERBUFFER,
                            glow::DEPTH24_STENCIL8,
                            width,
                            height,
                        );
                    }
                }
                gl.framebuffer_renderbuffer(
                    glow::FRAMEBUFFER,
                    glow::DEPTH_STENCIL_ATTACHMENT,
                    glow::RENDERBUFFER,
                    Some(depth),
                );
                self.framebuffers.push(fbo);
                self.depth.push(depth);
                // A real check, not debug_assert: in a release APK an incomplete
                // FBO would otherwise become silent garbage on the display. A
                // driver may round color and depth samples differently, so MSAA
                // falls back to 1 rather than crash on a game's config.
                let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
                if status != glow::FRAMEBUFFER_COMPLETE && samples > 1 {
                    log::warn!(
                        "{samples}x MSAA framebuffer incomplete (0x{status:x}); rendering with 1"
                    );
                    return self.set_samples(gl, requested, None);
                }
                assert_eq!(
                    status,
                    glow::FRAMEBUFFER_COMPLETE,
                    "swapchain framebuffer incomplete: 0x{status:x}"
                );
            }
        }
        // The driver may round the count up; report what it allocated.
        self.samples = if samples > 1 {
            unsafe {
                gl.get_framebuffer_attachment_parameter_i32(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    TEXTURE_SAMPLES_EXT,
                )
            }
            .max(1) as u32
        } else {
            1
        };
        self.requested_samples = requested;
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.bind_renderbuffer(glow::RENDERBUFFER, None);
        }
    }
}

/// A swapchain of `layers` images of `view`'s size, and whether it can be
/// read back.
fn create_swapchain(
    session: &xr::Session<xr::OpenGlEs>,
    view: &xr::ViewConfigurationView,
    layers: u32,
) -> xr::Result<(xr::Swapchain<xr::OpenGlEs>, bool)> {
    let create = |usage_flags| {
        session.create_swapchain(&xr::SwapchainCreateInfo {
            create_flags: xr::SwapchainCreateFlags::EMPTY,
            usage_flags,
            format: COLOR_FORMAT,
            sample_count: 1,
            width: view.recommended_image_rect_width,
            height: view.recommended_image_rect_height,
            face_count: 1,
            array_size: layers,
            mip_count: 1,
        })
    };
    // Readback makes the image a transfer source under OpenXR. Prefer a
    // swapchain that declares that usage, but do not make the entire VR app
    // unstartable on a runtime that cannot provide it: rendering remains
    // available and `/capture` reports 503 instead.
    let base_usage = xr::SwapchainUsageFlags::COLOR_ATTACHMENT | xr::SwapchainUsageFlags::SAMPLED;
    match create(base_usage | xr::SwapchainUsageFlags::TRANSFER_SRC) {
        Ok(swapchain) => Ok((swapchain, true)),
        Err(xr::sys::Result::ERROR_FEATURE_UNSUPPORTED) => {
            log::warn!(
                "OpenXR runtime does not support transfer-source swapchains; capture disabled"
            );
            Ok((create(base_usage)?, false))
        }
        Err(error) => Err(error),
    }
}

fn create_eye_target(
    gl: &glow::Context,
    session: &xr::Session<xr::OpenGlEs>,
    view: &xr::ViewConfigurationView,
) -> EyeTarget {
    let (swapchain, capture_supported) = create_swapchain(session, view, 1).expect("create swapchain");
    let images = swapchain.enumerate_images().expect("swapchain images");

    let mut eye = EyeTarget {
        swapchain,
        images,
        framebuffers: Vec::new(),
        depth: Vec::new(),
        requested_samples: 1,
        samples: 1,
        width: view.recommended_image_rect_width,
        height: view.recommended_image_rect_height,
        capture_supported,
    };
    eye.set_samples(gl, 1, None);
    eye
}

/// Convert OpenXR's pose layout into the shell-independent tracking pose used
/// by the authored camera rig and sampled controller input.
fn tracking_pose(pose: xr::Posef) -> TrackingPose {
    let p = pose.position;
    let o = pose.orientation;
    TrackingPose::new([p.x, p.y, p.z], [o.x, o.y, o.z, o.w])
}

/// The header of a camera image exposed at `sensor_ns` (`CLOCK_MONOTONIC`):
/// the head (`view` in `stage`) located then and placed in the game world as
/// the eyes are — `camera` composed with the rig `reference`. `None` if the
/// time does not convert.
fn camera_frame_header(
    instance: &xr::Instance,
    view: &xr::Space,
    stage: &xr::Space,
    camera: &functor_runtime_common::Camera,
    reference: TrackingPose,
    calibration: &passthrough_camera::Calibration,
    sensor_ns: i64,
) -> Option<functor_runtime_common::camera_frame::CameraFrameHeader> {
    use cgmath::{Matrix4, SquareMatrix};
    use functor_runtime_common::camera_frame::{self, CameraFrameSource, CameraFrameTime};
    let convert = instance.exts().khr_convert_timespec_time.as_ref()?;
    let timespec = libc::timespec {
        tv_sec: sensor_ns.div_euclid(1_000_000_000),
        tv_nsec: sensor_ns.rem_euclid(1_000_000_000),
    };
    let mut time = xr::Time::from_nanos(0);
    let converted =
        unsafe { (convert.convert_timespec_time_to_time)(instance.as_raw(), &timespec, &mut time) };
    if converted != xr::sys::Result::SUCCESS {
        return None;
    }
    let head = view.locate(stage, time).ok().filter(|location| {
        location.location_flags.contains(
            xr::SpaceLocationFlags::POSITION_VALID | xr::SpaceLocationFlags::ORIENTATION_VALID,
        )
    });
    let camera_to_world = head.and_then(|head| {
        let head_to_world = camera
            .compose_tracked_view(reference, tracking_pose(head.pose))
            .view_matrix()
            .invert()?;
        Some(head_to_world * calibration.camera_to_head)
    });
    let columns = functor_runtime_common::depth_frame::columns;
    Some(camera_frame::CameraFrameHeader {
        schema: camera_frame::SCHEMA.to_string(),
        stream: String::new(),
        seq: 0,
        source: CameraFrameSource::Device,
        camera: "left".to_string(),
        width: calibration.width,
        height: calibration.height,
        encoding: camera_frame::ENCODING.to_string(),
        intrinsics: calibration.intrinsics,
        distortion: calibration.distortion,
        camera_to_world: columns(camera_to_world.unwrap_or(Matrix4::identity())),
        camera_to_head: columns(calibration.camera_to_head),
        time: CameraFrameTime {
            clock: "xr".to_string(),
            exposure_ns: time.as_nanos(),
            sensor_ns: Some(sensor_ns),
        },
        tracking: camera_to_world.is_some(),
        space_epoch: 0,
        payload_len: camera_frame::i420_len(calibration.width, calibration.height),
    })
}

fn tracking_pose_from_view(view: &xr::View) -> TrackingPose {
    tracking_pose(view.pose)
}

/// OpenXR action set backing the target-neutral sampled-input snapshot.
///
/// One action per logical control uses left/right subaction paths. That keeps
/// the public snapshot symmetric and lets another OpenXR target bind the same
/// controls without introducing Quest button names into the engine contract.
struct XrActions {
    action_set: xr::ActionSet,
    left_path: xr::Path,
    right_path: xr::Path,
    grip: xr::Action<xr::Posef>,
    aim: xr::Action<xr::Posef>,
    trigger: xr::Action<f32>,
    squeeze: xr::Action<f32>,
    thumbstick: xr::Action<xr::Vector2f>,
    primary: xr::Action<bool>,
    secondary: xr::Action<bool>,
    thumbstick_click: xr::Action<bool>,
    menu: xr::Action<bool>,
    haptic: xr::Action<xr::Haptic>,
    left_grip_space: xr::Space,
    right_grip_space: xr::Space,
    left_aim_space: xr::Space,
    right_aim_space: xr::Space,
}

impl XrActions {
    fn create(instance: &xr::Instance, session: &xr::Session<xr::OpenGlEs>) -> Self {
        let left_path = instance
            .string_to_path("/user/hand/left")
            .expect("left hand path");
        let right_path = instance
            .string_to_path("/user/hand/right")
            .expect("right hand path");
        let hands = [left_path, right_path];
        let action_set = instance
            .create_action_set("gameplay", "Gameplay input", 0)
            .expect("create gameplay action set");
        let grip = action_set
            .create_action::<xr::Posef>("grip_pose", "Grip pose", &hands)
            .expect("create grip action");
        let aim = action_set
            .create_action::<xr::Posef>("aim_pose", "Aim pose", &hands)
            .expect("create aim action");
        let trigger = action_set
            .create_action::<f32>("trigger", "Trigger", &hands)
            .expect("create trigger action");
        let squeeze = action_set
            .create_action::<f32>("squeeze", "Squeeze", &hands)
            .expect("create squeeze action");
        let thumbstick = action_set
            .create_action::<xr::Vector2f>("thumbstick", "Thumbstick", &hands)
            .expect("create thumbstick action");
        let primary = action_set
            .create_action::<bool>("primary", "Primary button", &hands)
            .expect("create primary action");
        let secondary = action_set
            .create_action::<bool>("secondary", "Secondary button", &hands)
            .expect("create secondary action");
        let thumbstick_click = action_set
            .create_action::<bool>("thumbstick_click", "Thumbstick click", &hands)
            .expect("create thumbstick click action");
        let menu = action_set
            .create_action::<bool>("menu", "Menu button", &hands)
            .expect("create menu action");
        let haptic = action_set
            .create_action::<xr::Haptic>("haptic", "Haptic pulse", &hands)
            .expect("create haptic action");

        let path = |value: &str| instance.string_to_path(value).expect("OpenXR input path");
        let touch_profile = path("/interaction_profiles/oculus/touch_controller");
        instance
            .suggest_interaction_profile_bindings(
                touch_profile,
                &[
                    xr::Binding::new(&grip, path("/user/hand/left/input/grip/pose")),
                    xr::Binding::new(&grip, path("/user/hand/right/input/grip/pose")),
                    xr::Binding::new(&aim, path("/user/hand/left/input/aim/pose")),
                    xr::Binding::new(&aim, path("/user/hand/right/input/aim/pose")),
                    xr::Binding::new(&trigger, path("/user/hand/left/input/trigger/value")),
                    xr::Binding::new(&trigger, path("/user/hand/right/input/trigger/value")),
                    xr::Binding::new(&squeeze, path("/user/hand/left/input/squeeze/value")),
                    xr::Binding::new(&squeeze, path("/user/hand/right/input/squeeze/value")),
                    xr::Binding::new(&thumbstick, path("/user/hand/left/input/thumbstick")),
                    xr::Binding::new(&thumbstick, path("/user/hand/right/input/thumbstick")),
                    xr::Binding::new(&primary, path("/user/hand/left/input/x/click")),
                    xr::Binding::new(&primary, path("/user/hand/right/input/a/click")),
                    xr::Binding::new(&secondary, path("/user/hand/left/input/y/click")),
                    xr::Binding::new(&secondary, path("/user/hand/right/input/b/click")),
                    xr::Binding::new(
                        &thumbstick_click,
                        path("/user/hand/left/input/thumbstick/click"),
                    ),
                    xr::Binding::new(
                        &thumbstick_click,
                        path("/user/hand/right/input/thumbstick/click"),
                    ),
                    xr::Binding::new(&menu, path("/user/hand/left/input/menu/click")),
                    xr::Binding::new(&haptic, path("/user/hand/left/output/haptic")),
                    xr::Binding::new(&haptic, path("/user/hand/right/output/haptic")),
                ],
            )
            .expect("suggest Touch controller bindings");

        // Portable simple-controller fallback for non-Meta OpenXR runtimes.
        // Analog controls remain inactive; fully tracked grip/aim poses plus
        // select/menu still populate the same typed snapshot.
        instance
            .suggest_interaction_profile_bindings(
                path("/interaction_profiles/khr/simple_controller"),
                &[
                    xr::Binding::new(&grip, path("/user/hand/left/input/grip/pose")),
                    xr::Binding::new(&grip, path("/user/hand/right/input/grip/pose")),
                    xr::Binding::new(&aim, path("/user/hand/left/input/aim/pose")),
                    xr::Binding::new(&aim, path("/user/hand/right/input/aim/pose")),
                    xr::Binding::new(&primary, path("/user/hand/left/input/select/click")),
                    xr::Binding::new(&primary, path("/user/hand/right/input/select/click")),
                    xr::Binding::new(&menu, path("/user/hand/left/input/menu/click")),
                    xr::Binding::new(&menu, path("/user/hand/right/input/menu/click")),
                    xr::Binding::new(&haptic, path("/user/hand/left/output/haptic")),
                    xr::Binding::new(&haptic, path("/user/hand/right/output/haptic")),
                ],
            )
            .expect("suggest simple controller bindings");

        session
            .attach_action_sets(&[&action_set])
            .expect("attach gameplay action set");
        let left_grip_space = grip
            .create_space(session, left_path, xr::Posef::IDENTITY)
            .expect("left grip space");
        let right_grip_space = grip
            .create_space(session, right_path, xr::Posef::IDENTITY)
            .expect("right grip space");
        let left_aim_space = aim
            .create_space(session, left_path, xr::Posef::IDENTITY)
            .expect("left aim space");
        let right_aim_space = aim
            .create_space(session, right_path, xr::Posef::IDENTITY)
            .expect("right aim space");

        Self {
            action_set,
            left_path,
            right_path,
            grip,
            aim,
            trigger,
            squeeze,
            thumbstick,
            primary,
            secondary,
            thumbstick_click,
            menu,
            haptic,
            left_grip_space,
            right_grip_space,
            left_aim_space,
            right_aim_space,
        }
    }

    fn hand_path(&self, hand: Hand) -> xr::Path {
        match hand {
            Hand::Left => self.left_path,
            Hand::Right => self.right_path,
        }
    }

    /// Vibrate one controller (`Effect.haptic`); false if the runtime refused.
    fn pulse(&self, session: &xr::Session<xr::OpenGlEs>, pulse: &HapticPulse) -> bool {
        // 0 s asks for the runtime's shortest pulse.
        let nanos = (f64::from(pulse.seconds) * 1e9) as i64;
        let duration = if nanos > 0 {
            xr::Duration::from_nanos(nanos)
        } else {
            xr::Duration::MIN_HAPTIC
        };
        let vibration = xr::HapticVibration::new()
            .amplitude(pulse.amplitude)
            .duration(duration)
            .frequency(xr::FREQUENCY_UNSPECIFIED);
        self.haptic
            .apply_feedback(session, self.hand_path(pulse.hand), &vibration)
            .map_err(|error| log::warn!("haptic pulse refused: {error}"))
            .is_ok()
    }

    /// Stop both controllers' vibration (the session is ending).
    fn stop_haptics(&self, session: &xr::Session<xr::OpenGlEs>) {
        for hand in [Hand::Left, Hand::Right] {
            let _ = self.haptic.stop_feedback(session, self.hand_path(hand));
        }
    }

    fn sample(
        &self,
        session: &xr::Session<xr::OpenGlEs>,
        stage: &xr::Space,
        time: xr::Time,
        reference: TrackingPose,
        head: TrackingPose,
    ) -> XrInputSnapshot {
        let controller = |path, grip_space: &xr::Space, aim_space: &xr::Space| {
            let grip_active = self.grip.is_active(session, path).unwrap_or(false);
            let aim_active = self.aim.is_active(session, path).unwrap_or(false);
            let trigger = self.trigger.state(session, path).expect("trigger state");
            let squeeze = self.squeeze.state(session, path).expect("squeeze state");
            let thumbstick = self
                .thumbstick
                .state(session, path)
                .expect("thumbstick state");
            let primary = self.primary.state(session, path).expect("primary state");
            let secondary = self
                .secondary
                .state(session, path)
                .expect("secondary state");
            let thumbstick_click = self
                .thumbstick_click
                .state(session, path)
                .expect("thumbstick click state");
            let menu = self.menu.state(session, path).expect("menu state");
            let locate = |active: bool, space: &xr::Space| {
                active
                    .then(|| space.locate(stage, time).ok())
                    .flatten()
                    .filter(|location| {
                        location
                            .location_flags
                            .contains(xr::SpaceLocationFlags::POSITION_VALID)
                            && location
                                .location_flags
                                .contains(xr::SpaceLocationFlags::ORIENTATION_VALID)
                            && location
                                .location_flags
                                .contains(xr::SpaceLocationFlags::POSITION_TRACKED)
                            && location
                                .location_flags
                                .contains(xr::SpaceLocationFlags::ORIENTATION_TRACKED)
                    })
                    .and_then(|location| tracking_pose(location.pose).relative_to(reference))
            };
            XrControllerSnapshot {
                active: grip_active
                    || aim_active
                    || trigger.is_active
                    || squeeze.is_active
                    || thumbstick.is_active
                    || primary.is_active
                    || secondary.is_active
                    || thumbstick_click.is_active
                    || menu.is_active,
                grip: locate(grip_active, grip_space),
                aim: locate(aim_active, aim_space),
                trigger: trigger
                    .is_active
                    .then_some(trigger.current_state.clamp(0.0, 1.0))
                    .unwrap_or(0.0),
                squeeze: squeeze
                    .is_active
                    .then_some(squeeze.current_state.clamp(0.0, 1.0))
                    .unwrap_or(0.0),
                thumbstick: if thumbstick.is_active {
                    [
                        thumbstick.current_state.x.clamp(-1.0, 1.0),
                        thumbstick.current_state.y.clamp(-1.0, 1.0),
                    ]
                } else {
                    [0.0, 0.0]
                },
                primary_pressed: primary.is_active && primary.current_state,
                secondary_pressed: secondary.is_active && secondary.current_state,
                thumbstick_pressed: thumbstick_click.is_active && thumbstick_click.current_state,
                menu_pressed: menu.is_active && menu.current_state,
            }
        };

        XrInputSnapshot {
            body: None,
            head: head.relative_to(reference),
            left: controller(self.left_path, &self.left_grip_space, &self.left_aim_space),
            right: controller(
                self.right_path,
                &self.right_grip_space,
                &self.right_aim_space,
            ),
        }
    }
}

/// Placeholder frame until the Functor Lang producer is wired (device bring-up): an
/// empty scene under a shadow-casting directional light, so `render_frame`
/// runs the full shadow + forward pipeline every frame — the point of phase 1
/// is proving the shared renderer's whole GLES path, not just a clear.
/// The boot scene: what the tool APK renders before any game is pushed
/// (the network reload replaces it live, model preserved). Interpreted by
/// the same embedded producer a pushed game runs under.
const BOOT_SCENE: &str = include_str!("boot.fun");

/// The push endpoint's device-loopback port (`adb forward tcp:8123 tcp:8123`).
const RELOAD_PORT: u16 = 8123;

/// Which build is running (`/state.build`, startup log): CI stamps
/// `pr | <sha7>` via `FUNCTOR_BUILD_LABEL`; local builds are `dev`.
const BUILD_LABEL: &str = match option_env!("FUNCTOR_BUILD_LABEL") {
    Some(label) => label,
    None => "dev",
};

#[derive(Default)]
struct DebugLoopState {
    start_body: bool,
    body_tracker: Option<body::BodyTracker>,
    /// Preloads from the last pipelined snapshot, for the next frame.
    preloads: Vec<functor_runtime_common::asset::preload::PreloadCommand>,
    frame_count: u64,
    /// `/state.rendered_frames`: frames ended with layers (not dozes, invalid
    /// tracking, or `should_render == false`).
    rendered_frames: u64,
    input: InputSnapshot,
    /// `POST /input` `xr`: replaces live tracking in every fixed step's
    /// `sampledInput` until `xr_clear`. Rendering still follows the headset.
    xr_override: Option<XrInputSnapshot>,
    // Debug requests may arrive while paused or between device fixed steps.
    input_edges: functor_runtime_common::InputEdges,
    last_frame: Option<Arc<Frame>>,
    /// `last_frame`'s camera composed with the head between the eyes, for
    /// `/mirror`; `None` while the head is untracked.
    last_view: Option<functor_runtime_common::Camera>,
    /// Whether the last frame was drawn: not dozing, and the head's pose known.
    drawn: bool,
    /// The clock `last_frame` rendered at.
    last_tts: f32,
    /// `POST /visitor`: the agent's character, drawn over the game, and when
    /// it last moved.
    visitor: functor_runtime_common::visitor::Visitor,
    visitor_stepped: Option<Instant>,
    /// With the game frame it waits for, if any.
    pending_capture: Option<(Option<u64>, mpsc::Sender<Result<Captured, CaptureError>>)>,
    /// The last capture's PNG encode: one at a time (each holds ~140 MB).
    capture_encode: Option<std::thread::JoinHandle<()>>,
    /// `None` when the runtime lacks XR_FB_display_refresh_rate.
    display_refresh_rate: Option<DisplayRefreshRate>,
    /// The loaded game's launch `config` (`None` for the boot scene).
    config: Option<functor_runtime_common::runtime_settings::GameConfig>,
    /// The last completed stage window, for `/state.stages`.
    stages: Option<functor_runtime_common::debug_protocol::StageTimings>,
    /// `/frames`, `/spikes`, `/state.frame_stats`.
    telemetry: FrameTelemetry,
    /// The `/load-project` waiting on a load job, where its status arrives,
    /// its project name and the hold on competing syncs.
    pending_load: Option<(mpsc::Sender<Result<String, String>>, mpsc::Receiver<Result<String, String>>, Option<String>, Option<Arc<()>>)>,
    /// Pushed reloads, for the head-locked indicator and `/state.reload`.
    reload: ReloadIndicator,
    /// Why `Xr.streamCamera`'s camera is not open, while wanted.
    camera_error: Option<String>,
    /// The device link to a desktop app (`None` without app storage).
    link: Option<functor_device_link::client::Client>,
    /// `xr_override` drives the pairing overlay too: it came from this
    /// device's debug port, not the link's tunnel, while `adb shell setprop
    /// debug.functor.pair_input 1` was set. Game code can reach port 8123
    /// (`Effect.httpPost`) but cannot set a property, so neither a desktop
    /// nor a game it pushed can start or confirm a pairing.
    xr_override_pairs: bool,
    link_gestures: functor_runtime_common::link_overlay::Gestures,
    /// Push-to-talk and its toast, while paired.
    voice: voice::Voice,
    /// The headset panel and the wrist light.
    panel: panel::HeadsetPanel,
    /// The wrist light's place in head space, from the overlay's sample.
    wrist_at: Option<[f32; 3]>,
    /// The spot the request being spoken is about, in the world.
    aimed: Option<[f32; 3]>,
    /// The load status card, the lines it last showed (`/state.load_status`),
    /// and where it sits.
    load_status: functor_runtime_common::load_status::LoadStatus,
    status_lines: Option<Vec<String>>,
    /// What the desktop last heard of it (its kind, then its lines), on
    /// which link, and when.
    status_said: Vec<String>,
    status_link: Option<u64>,
    status_said_at: Option<Instant>,
    status_follow: functor_runtime_common::link_overlay::Follow,
    /// The load in flight is a game (not the boot scene), and one is running.
    loading_game: bool,
    /// Keep the current voices if a replacement fails to load.
    audio_session_changed: bool,
    candidate: Option<Candidate>,
    loading_staged: bool,
    running_staged: bool,
    running_session: Option<ProjectSession>,
    failed_load_at: Option<Instant>,
    fetched_for_retry: bool,
    game: bool,
}

impl DebugLoopState {
    /// Tell the linked desktop what the status card says (`said`: its kind,
    /// then its lines; empty when hidden): a new step at once, a count that
    /// moves at most four times a second, and all of it again on a new link.
    fn tell_desktop(&mut self, said: Vec<String>, now: Instant) {
        let Some((client, link)) = self.link.as_ref().and_then(|client| Some((client, client.link()?))) else {
            return;
        };
        let relinked = self.status_link != Some(link);
        if said == self.status_said && !relinked {
            return;
        }
        let stepped = said.first() != self.status_said.first();
        let due = self.status_said_at.is_none_or(|at| now.duration_since(at) >= std::time::Duration::from_millis(250));
        if !(relinked || stepped || due) {
            return;
        }
        // Small and never resent by the link: unbounded, and tried again
        // next frame if the link went.
        let data = functor_device_link::load::encode(&said);
        if client.send_channel(link, functor_device_link::load::CHANNEL, data, false) {
            (self.status_said, self.status_link, self.status_said_at) = (said, Some(link), Some(now));
        }
    }

    /// No frame renders (the headset dozes): the card is not showing, and
    /// the desktop must not keep its last word.
    fn status_hidden(&mut self) {
        self.status_lines = None;
        self.tell_desktop(Vec::new(), Instant::now());
    }

    fn resume_project(&mut self, audio: &mut audio::Audio, files: &DeviceFiles) {
        self.failed_load_at = None;
        self.audio_session_changed = false;
        // Before the first game there is no reader to restore. Session
        // zero would make run vr report a restart instead of the load error.
        if self.game || self.running_session.is_some() {
            files.begin(self.running_session.clone());
        }
        audio.player.retry_reads();
    }

    /// A `/load-project` ended: which program runs now, or why it failed.
    fn loaded(&mut self, result: &Result<String, String>, name: Option<String>, audio: &mut audio::Audio, sim: &mut SimDriver, files: &DeviceFiles, scene: &SceneContext) {
        let staged = std::mem::take(&mut self.loading_staged);
        if result.is_ok() {
            self.running_staged = staged;
        }
        if staged && result.is_ok() {
            audio.player.retry_reads();
            for path in self.candidate.take().expect("staged load").commit(files) {
                scene.evict_asset(&path);
            }
        }
        match result {
            Ok(_) => {
                link::set_project(name);
                // Only a successful competing load supersedes a staged replacement.
                self.candidate = None;
                self.running_session = files.session();
                if let Some(cache) = functor_runtime_common::push_cache::installed() {
                    cache.set_running(self.running_session.as_ref().filter(|_| staged).map(|s| s.id));
                }
                // A full load replaces the model and its completion tokens,
                // even when the same host retries. Hot reload keeps both.
                self.audio_session_changed = false;
                audio.player.resumed(sim.take_one_shots());
                audio.player.evict_all();
                self.game = self.loading_game;
                // Its spot was in the game before.
                self.visitor = Default::default();
                self.undrawn();
                match self.game {
                    true => self.load_status.launched(Instant::now()),
                    false => self.load_status.succeeded(),
                }
            }
            Err(message) => {
                // Keep the failed load's file queue available to run vr. A
                // compile error with no file requests can roll back immediately.
                if self.audio_session_changed {
                    if files.has_pending_requests() {
                        self.failed_load_at = Some(Instant::now());
                        self.fetched_for_retry = false;
                    } else {
                        self.resume_project(audio, files);
                    }
                }
                self.load_status.fail(message.clone(), Instant::now());
            }
        }
    }

    /// This frame drew nothing, or a new project has yet to.
    fn undrawn(&mut self) {
        self.drawn = false;
        self.visitor_stepped = None;
    }
}

/// Where a link overlay is drawn: head-locked, or by a matrix from its
/// metres to head space.
enum Place {
    HeadLocked,
    Head(Matrix4<f32>),
}

/// What the game samples: an injected `xr` sample wins over live tracking.
fn apply_xr_override(input: &mut InputSnapshot, sample: Option<&XrInputSnapshot>) {
    if let Some(sample) = sample {
        input.xr = Some(sample.clone());
    }
}

/// Ask the runtime for `hz`, which must be one of the display's offered rates.
/// The switch is asynchronous: `current` only moves when the runtime confirms
/// it with DisplayRefreshRateChangedFB.
fn request_display_refresh_rate(
    session: &xr::Session<xr::OpenGlEs>,
    display: &mut DisplayRefreshRate,
    hz: f32,
) -> Result<String, String> {
    let Some(rate) = display
        .available
        .iter()
        .copied()
        .find(|rate| (rate - hz).abs() <= 0.5)
    else {
        return Err(format!(
            "{hz} Hz is not offered by this display (available: {:?}); 120 Hz must be enabled \
in the headset's display settings",
            display.available
        ));
    };
    session
        .request_display_refresh_rate(rate)
        .map_err(|e| format!("display refresh rate {rate} Hz refused: {e}"))?;
    display.requested = Some(rate);
    let message = format!("requested {rate} Hz (current {} Hz)", display.current);
    log::info!("{message}");
    Ok(message)
}

/// Request a loading game's rate: its `config`'s `Xr.refreshRate` when the
/// display offers it, else the highest offered rate no faster than
/// [`TARGET_REFRESH_RATE`]. Asking for more than the frame can sustain just
/// converts headroom into stale frames. Returns the warning when the
/// `config` rate was refused, for the load response.
fn request_launch_refresh_rate(
    session: &xr::Session<xr::OpenGlEs>,
    display: &mut DisplayRefreshRate,
    config_hz: Option<f32>,
) -> Option<String> {
    let mut refused = None;
    if let Some(hz) = config_hz {
        match request_display_refresh_rate(session, display, hz) {
            Ok(_) => return None,
            Err(e) => {
                let warning = format!("config Xr.refreshRate: {e}; using the default");
                log::warn!("{warning}");
                refused = Some(warning);
            }
        }
    }
    let choice = display
        .available
        .iter()
        .copied()
        .filter(|rate| *rate <= TARGET_REFRESH_RATE + 0.5)
        .fold(f32::NAN, f32::max);
    if choice.is_finite() {
        if let Err(e) = request_display_refresh_rate(session, display, choice) {
            log::warn!("{e}");
        }
    }
    refused
}

/// How [`launch`] starts the clock.
#[derive(Clone, Copy, PartialEq)]
enum Start {
    Load,
    /// `POST /reset`: a paused clock stays paused.
    Reset,
}

/// A finished `/load-project` or `/reset`: on success the game launches, so
/// restart the clock and honour its `config`. Warnings join the status.
#[allow(clippy::too_many_arguments)]
fn launch(
    mut result: Result<String, String>,
    start: Start,
    session: &xr::Session<xr::OpenGlEs>,
    sim: &mut SimDriver,
    clock: &mut GameClock,
    debug: &mut DebugLoopState,
    asset_cache: &AssetCache,
    scene_context: &SceneContext,
    passthrough: &passthrough::Passthrough,
    environment_depth: &environment_depth::EnvironmentDepth,
) -> Result<String, String> {
    // A fresh load primes physics, which requests its heightmaps outside
    // any frame.
    if result.is_ok() && matches!(start, Start::Load) {
        sim.discard_project_asset_commands();
        scene_context.restore_terrain_requests(Vec::new());
    }
    sim.queue_terrain_requests(scene_context);
    if result.is_ok() {
        match start {
            Start::Load => {
                clock.restart();
                // Now, not at the request: the old game draws until here.
                debug.preloads.clear();
                scene_context.forget_unloaded_remote(asset_cache);
            }
            Start::Reset => clock.reset(),
        }
        clock.seen_invariant_failures(sim.call(|g| g.invariant_failures()));
        debug.frame_count = 0;
        let config = sim.call(|g| g.config());
        debug.config = config;
        // A reset can adopt a changed config just like a project load.
        debug.body_tracker = None;
        debug.start_body = config.is_some_and(|config| config.xr.body_tracking);
        debug.input.xr = None;
        let config_hz = config.and_then(|c| c.xr.refresh_rate);
        let refused = debug
            .display_refresh_rate
            .as_mut()
            .and_then(|display| request_launch_refresh_rate(session, display, config_hz));
        let warnings = refused
            .into_iter()
            .chain(passthrough.load_warning(config))
            .chain(environment_depth.load_warning(config));
        if let Ok(status) = &mut result {
            for warning in warnings {
                status.push_str(&format!(" — warning: {warning}"));
            }
        }
    }
    result
}

/// A frame that renders nothing (a doze, a declined or untracked frame) still
/// ends: a failure from input or the network settles and can pause the clock.
fn settle_unrendered(sim: &mut SimDriver, clock: &mut GameClock) {
    clock.pause_on_invariant(sim.call(|g| {
        g.settle_invariant();
        g.invariant_failures()
    }));
}

#[allow(clippy::too_many_arguments)]
fn service_debug_request(
    request: DebugRequest,
    session: &xr::Session<xr::OpenGlEs>,
    sim: &mut SimDriver,
    // `/state.sim_thread`: where the game logic runs and how it is tagged.
    sim_thread: &str,
    clock: &mut GameClock,
    debug: &mut DebugLoopState,
    eyes: &[EyeTarget],
    session_running: bool,
    asset_cache: &Arc<AssetCache>,
    audio: &mut audio::Audio,
    device_files: &DeviceFiles,
    scene_context: &SceneContext,
    passthrough: &passthrough::Passthrough,
    environment_depth: &environment_depth::EnvironmentDepth,
    // Arrived through the device link's tunnel.
    via_link: bool,
) {
    let mut evict_upload = |path: &str| {
        scene_context.evict_asset(path);
        audio.player.evict_asset(path);
        if let Some(alias) = device_files.entry_alias(path) {
            audio.player.evict_asset(alias);
        }
    };
    // An untagged sender cannot prove it owns this game's files. An empty
    // load explicitly unloads it and restores legacy push support.
    {
        let reject = match &request {
            DebugRequest::ReloadAsset(_, ticket, response) | DebugRequest::SyncAssets(_, ticket, response)
                if debug.running_staged || (ticket.strong_count() == 0 && functor_runtime_common::push_cache::installed().is_some()) => Some(response),
            DebugRequest::LoadProject(files, _, host, response) if debug.running_staged && !host.staged && !files.is_empty() => Some(response),
            _ => None,
        };
        if let Some(reply) = reject {
            let _ = reply.send(Err("unload the staged project before using an older sender".into()));
            return;
        }
    }
    match request {
        DebugRequest::Capture(frame, response) => {
            if !session_running {
                let _ = response.send(Err(CaptureError::Unavailable(
                    "capture is unavailable while the XR session is not rendering".to_string(),
                )));
            } else if eyes.iter().any(|eye| !eye.capture_supported) {
                let _ = response.send(Err(CaptureError::Unavailable(
                    "capture is unsupported by this OpenXR runtime".to_string(),
                )));
            } else if debug.pending_capture.is_some()
                || debug.capture_encode.as_ref().is_some_and(|encode| !encode.is_finished())
            {
                let _ = response.send(Err(CaptureError::Busy));
            } else {
                debug.pending_capture = Some((frame, response));
            }
        }
        DebugRequest::State(selection, response) => {
            let width = eyes
                .iter()
                .try_fold(0_u32, |total, eye| total.checked_add(eye.width))
                .unwrap_or(u32::MAX);
            let height = eyes.iter().map(|eye| eye.height).max().unwrap_or(0);
            let names = ["left", "right"];
            let views = eyes
                .iter()
                .enumerate()
                .map(|(index, eye)| RuntimeView {
                    samples: Some(eye.samples),
                    ..RuntimeView::new(
                        names.get(index).copied().unwrap_or("view"),
                        eye.width,
                        eye.height,
                    )
                })
                .collect();
            let mut input = debug.input.clone();
            apply_xr_override(&mut input, debug.xr_override.as_ref());
            debug.input_edges.apply_to(&mut input);
            let (frame, rendered_frames, tts, pending_steps, paused, paused_by) = (
                debug.frame_count,
                debug.rendered_frames,
                clock.current_tts(),
                clock.pending_steps(),
                clock.is_paused(),
                clock.paused_by(),
            );
            let sim_thread = sim_thread.to_string();
            let display_refresh_rate = debug.display_refresh_rate.clone();
            // The camera's own failure explains an empty stream first.
            let passthrough = passthrough.state(debug.config).map(|mut state| {
                state.camera = scene_context.camera_stream_state().map(|mut camera| {
                    camera.last_error = debug.camera_error.clone().or(camera.last_error);
                    camera
                });
                state
            });
            let battery = battery::latest();
            let xr = environment_depth.state(
                debug.config,
                scene_context.fused_room_state(),
                scene_context.depth_stream_state(),
            );
            let instance_uploads =
                functor_runtime_common::gpu_counters::gpu_counters().frame_instance_uploads();
            let terrain = functor_runtime_common::gpu_counters::gpu_counters().frame_terrain();
            let skinned = functor_runtime_common::gpu_counters::gpu_counters().frame_skinned();
            let cull = functor_runtime_common::gpu_counters::gpu_counters().frame_cull();
            let cells = functor_runtime_common::gpu_counters::gpu_counters().frame_cells();
            let stages = debug.stages;
            let frame_stats = debug.telemetry.stats();
            let toast = debug.voice.toast(Instant::now()).map(|(toast, _)| toast.clone());
            let link = debug.link.as_ref().map(|client| {
                link::state(client, toast, debug.panel.debug(client.linked()))
            });
            let reload = debug.reload.state(Instant::now());
            let load_status = debug.status_lines.clone();
            // Replies from the sim side, after every call queued before it.
            sim.post(move |g| {
                // Before `errors`, which a failing hook adds to.
                let (model, model_debug, pointing_at) = selection.read(g);
                let _ = response.send(RuntimeState {
                    // Recorded steps (what `/rewind` takes) where the game
                    // records history; else the shell's tick count.
                    frame: g.state_frame().unwrap_or(frame),
                    rendered_frames,
                    tts,
                    pending_steps,
                    model_revision: g.model_revision(),
                    pending_net: functor_runtime_common::net::inbound_pending(),
                    http: functor_runtime_common::net::http_stats(),
                    reload: reload.with_first_step(g.step_errors()),
                    errors: g.step_errors().map(|errors| errors.state()),
                    clock: functor_runtime_common::protocol::clock_state(g, paused, paused_by),
                    viewport: RuntimeViewport::new(width, height),
                    views,
                    model,
                    model_debug,
                    input,
                    sim_thread: Some(sim_thread),
                    pointer: None,
                    display_refresh_rate,
                    instance_uploads,
                    config: g.config(),
                    settings: g.settings(),
                    terrain,
                    passthrough,
                    battery,
                    skinned,
                    cull,
                    cells,
                    stages,
                    build: Some(BUILD_LABEL.to_string()),
                    xr: xr.map(|mut xr| {
                        xr.mesh = xr.mesh.with_colliders();
                        xr
                    }),
                    audio: Some(functor_runtime_common::audio::one_shot_counts()),
                    load_status,
                    haptics: Some(functor_runtime_common::haptics::counts()),
                    frame_stats,
                    link,
                    mirror: None,
                    invariant: g.invariant_violation(),
                    pointing_at,
                });
            });
        }
        DebugRequest::Frames(last, response) => {
            let _ = response.send(debug.telemetry.frames(last));
        }
        DebugRequest::Spikes(response) => {
            let _ = response.send(debug.telemetry.spikes());
        }
        DebugRequest::Profile(command, until, resp) => {
            sim.post(move |g| functor_runtime_common::function_profile::start(g, command, until, resp));
        }
        DebugRequest::InputLog(from, response) => {
            sim.post(move |g| {
                let _ = response.send(functor_runtime_common::protocol::input_log(g, from));
            });
        }
        DebugRequest::Scene(response) => {
            let json = debug
                .last_frame
                .as_ref()
                .map(|frame| serde_json::to_string_pretty(frame))
                .transpose()
                .unwrap_or_else(|error| Some(format!("{{\"error\":{:?}}}", error.to_string())))
                .unwrap_or_else(|| "{\"error\":\"no frame rendered yet\"}".to_string());
            let _ = response.send(json);
        }
        DebugRequest::Mirror(response) => {
            let _ = response.send(debug.last_frame.clone().map(|scene| MirrorSnapshot {
                rendered_frames: debug.rendered_frames,
                tts: debug.last_tts,
                view: debug.last_view.clone(),
                scene,
            }));
        }
        DebugRequest::Physics(query, response) => sim.post(move |_| {
            let _ = response.send(functor_runtime_common::physics_summary::of_game(&query));
        }),
        DebugRequest::Ui(response) => sim.post(move |g| {
            let _ = response.send(functor_runtime_common::ui_controls::UiTrees::of(g));
        }),
        DebugRequest::Trace(response) => {
            let paused = clock.is_paused();
            sim.post(move |g| {
                let _ = response.send(g.inspector_trace(paused));
            });
        }
        DebugRequest::Input(command, response) => {
            let result = match command {
                InputCommand::Key { key, down } => match Key::from_name(&key) {
                    Some(key) if down => {
                        sim.key_event(key as i32, true);
                        functor_runtime_common::apply_key_transition_to_snapshot(
                            &mut debug.input,
                            &mut debug.input_edges,
                            key,
                            true,
                            true,
                        );
                        Ok(())
                    }
                    Some(key) => {
                        if functor_runtime_common::apply_key_transition_to_snapshot(
                            &mut debug.input,
                            &mut debug.input_edges,
                            key,
                            false,
                            true,
                        ) {
                            sim.key_event(key as i32, false);
                        }
                        Ok(())
                    }
                    None => Err(format!("unknown key: {key}")),
                },
                InputCommand::MouseMove { x, y } => {
                    debug.input.mouse.x = x;
                    debug.input.mouse.y = y;
                    sim.mouse_move(x, y);
                    Ok(())
                }
                InputCommand::MouseWheel { delta } => {
                    sim.mouse_wheel(delta);
                    Ok(())
                }
                // Edge + held level, mirroring the injected-key discipline: a
                // release only reaches the game if it saw the press. There is
                // no cursor capture to respect on this runtime.
                InputCommand::MouseButton { button, down } => {
                    match functor_runtime_common::MouseButton::from_name(&button) {
                        Some(b) => {
                            if down {
                                functor_runtime_common::apply_mouse_transition_to_snapshot(
                                    &mut debug.input,
                                    &mut debug.input_edges,
                                    b,
                                    true,
                                    true,
                                );
                                sim.mouse_button(b as i32, true);
                            } else if functor_runtime_common::apply_mouse_transition_to_snapshot(
                                &mut debug.input,
                                &mut debug.input_edges,
                                b,
                                false,
                                true,
                            ) {
                                sim.mouse_button(b as i32, false);
                            }
                            Ok(())
                        }
                        None => Err(format!("unknown mouse button: {button}")),
                    }
                }
                InputCommand::UiEvent { slot, kind } => {
                    sim.ui_event(functor_runtime_common::ui::UiEvent { slot, kind });
                    Ok(())
                }
                InputCommand::WebviewEvent { slot, kind } => {
                    sim.webview_event(functor_runtime_common::ui::UiEvent { slot, kind });
                    Ok(())
                }
                // Applied over the live sample just before the fixed steps.
                InputCommand::Xr(sample) => {
                    debug.xr_override = Some(*sample);
                    debug.xr_override_pairs = !via_link
                        && system_property("debug.functor.pair_input").as_deref() == Some("1");
                    Ok(())
                }
                InputCommand::XrClear => {
                    // The injected sample went into `input`: nothing is live
                    // until the next frame samples.
                    if debug.xr_override.take().is_some() {
                        debug.input.xr = None;
                    }
                    debug.xr_override_pairs = false;
                    Ok(())
                }
                // Rejected: the device runtime does not sample pads (Quest controllers ARE the xr domain), so
                // honoring an injection here would invent a device the shell
                // can never refresh or clear on its own.
                InputCommand::Gamepad(_) | InputCommand::GamepadClear => Err(
                    "gamepad injection is unsupported on the device runtime; use the \
desktop runtime's --headless/--debug-port path"
                        .to_string(),
                ),
                InputCommand::Touch { .. } => Err(
                    "touch injection is unsupported on the device runtime; use the \
desktop runtime's --headless/--debug-port path"
                        .to_string(),
                ),
            };
            if clock.is_paused() {
                sim.post(|g| g.absorb_paused_input());
            }
            let _ = response.send(result);
        }
        DebugRequest::Time(request, response) => {
            let _ = response.send(clock.apply(request.command, request.by));
        }
        DebugRequest::Project(response) => {
            sim.post(move |g| {
                let _ = response.send(g.project_sources());
            });
        }
        DebugRequest::ReloadSource(source, response) => {
            // A heavy reload answers when it lands off the frame thread.
            let response = debug.reload.track(response, Instant::now());
            sim.post(move |g| {
                let result = g.reload_source(&source);
                functor_runtime_common::protocol::answer_reload(g, result, response);
            });
        }
        DebugRequest::ReloadProject(files, role, response) => {
            let response = debug.reload.track(response, Instant::now());
            sim.post(move |g| {
                let result = functor_runtime_common::protocol::reload_with_role(
                    g,
                    role,
                    |g| g.reload_project(&files),
                );
                functor_runtime_common::protocol::answer_reload(g, result, response);
            });
        }
        DebugRequest::LoadProject(files, role, host, response) => {
            let hold = functor_runtime_common::push_cache::installed().map(|cache| cache.hold_replacements());
            let candidate = if host.staged && !files.is_empty() {
                let reader = debug.candidate.as_ref().ok_or_else(|| "no staged assets".to_string())
                    .and_then(|c| c.start(host.session.clone().expect("validated staged session")));
                match reader {
                    Ok(reader) => Some(reader),
                    Err(error) => {
                        let _ = response.send(Err(error));
                        return;
                    }
                }
            } else {
                None
            };
            debug.loading_staged = candidate.is_some();
            // An empty load unloads: the boot scene, under the plain
            // contract, and no uploads (a desktop app stopping the game here).
            // Reported over the link once the load lands.
            debug.loading_game = !files.is_empty();
            let (files, role, name) = if files.is_empty() {
                let removed = asset_cache.retain_uploaded(&HashSet::new());
                for path in &removed {
                    evict_upload(path);
                }
                let boot = vec![("boot.fun".to_string(), BOOT_SCENE.to_string())];
                let plain = functor_runtime_common::functor_lang_producer::EntryRole::Prefix(String::new());
                (boot, Some(plain), None)
            } else {
                (files, role, host.name)
            };
            // Files the device lacks are asked of this host, if any (before
            // the load reads them).
            let previous = device_files.session();
            let already_changed = debug.audio_session_changed;
            debug.failed_load_at = None;
            // Cancel queued reads before the reader can see the next host.
            if !debug.loading_staged {
                if previous != host.session || host.session.is_none() {
                    audio.player.retry_reads();
                    debug.audio_session_changed = true;
                }
                device_files.begin(if debug.loading_game { host.session } else { None });
            } else if debug.audio_session_changed {
                debug.resume_project(audio, device_files);
            }
            // The load job evaluates off the frame: the loading screen draws
            // until it lands, and the request is answered then.
            let (done, landed) = mpsc::channel();
            let begun = sim.call(move |g| {
                functor_runtime_common::protocol::load_with_role(g, role, |g| {
                    match candidate {
                        Some(reader) => reader.during_load(|| g.begin_load_project(&files)),
                        None => g.begin_load_project(&files),
                    }
                })
                .map(|status| {
                    let pending = g.load_pending();
                    if pending {
                        g.when_loaded(Box::new(move |status| {
                            let _ = done.send(status);
                        }));
                    }
                    (status, pending)
                })
            });
            match begun {
                Ok((_, true)) => {
                    if let Some((superseded, ..)) = debug.pending_load.replace((response, landed, name, hold)) {
                        let _ = superseded.send(Err("superseded by a newer /load-project".to_string()));
                    }
                }
                // A compile error does not supersede the earlier load.
                Err(message) if debug.pending_load.is_some() => {
                    device_files.begin(previous);
                    debug.audio_session_changed = already_changed;
                    let _ = response.send(Err(message));
                }
                done => {
                    let result = launch(done.map(|(status, _)| status), Start::Load, session, sim, clock, debug, asset_cache, scene_context, passthrough, environment_depth);
                    debug.loaded(&result, name, audio, sim, device_files, scene_context);
                    drop(hold);
                    let _ = response.send(result);
                }
            }
        }
        DebugRequest::Reset(response) => {
            let result = sim.call(|g| g.reset());
            let result = launch(result, Start::Reset, session, sim, clock, debug, asset_cache, scene_context, passthrough, environment_depth);
            let _ = response.send(result);
        }
        DebugRequest::ReloadAsset(asset, _, response) => {
            let changed = asset_cache.replace_uploaded(&asset.path, asset.bytes);
            if changed {
                evict_upload(&asset.path);
            }
            let status = if changed { "reloaded" } else { "unchanged" };
            log::info!("{status} project asset '{}'", asset.path);
            let _ = response.send(Ok(format!("{status} asset {}", asset.path)));
        }
        DebugRequest::StageAssets(assets, response) => {
            // A replacement finished before a legacy load took its hold
            // can wait privately. Only legacy success discards it.
            let result = if debug.pending_load.is_some() && assets.live != debug.loading_staged {
                Err("a project is loading".to_string())
            } else if assets.live {
                device_files.apply_edit(assets).map(|paths| {
                    for path in paths {
                        evict_upload(&path);
                    }
                    "synced live assets".to_string()
                })
            } else {
                Candidate::new(assets, device_files).map(|candidate| {
                    debug.candidate = Some(candidate);
                    "staged project assets".to_string()
                })
            };
            let _ = response.send(result);
        }
        DebugRequest::ProjectFileRequests(session, response) => {
            let reader = debug.candidate.as_ref().filter(|c| Some(c.session()) == session)
                .map_or(device_files, |c| c.reader.as_ref());
            let result = if session.is_some_and(|id| reader.session().is_none_or(|s| s.id != id)) {
                Err("unknown project session".to_string())
            } else {
                Ok(reader.requests())
            };
            let _ = response.send(result);
        }
        DebugRequest::ProjectFileReply(reply, response) => {
            if let Some(candidate) = debug.candidate.as_ref().filter(|c| c.session() == reply.session) {
                let _ = response.send(candidate.reader.accept(reply).map(|(status, _)| status));
                return;
            }
            let path = reply.path.clone();
            let missing = matches!(reply.status, functor_runtime_common::debug_protocol::ProjectFileStatus::Missing { .. });
            let result = device_files.accept(reply).map(|(status, locator)| {
                // Wake the original entry-relative request even on a missing
                // reply. Uploaded assets also have a project-root locator.
                // A candidate project's files must not stop running loops.
                // A successful switch evicts all of them together.
                if !debug.audio_session_changed {
                    audio.player.evict_asset(&path);
                }
                if let Some(locator) = locator {
                    asset_cache.evict(&locator);
                    scene_context.evict_asset(&locator);
                    if !debug.audio_session_changed && locator != path {
                        audio.player.evict_asset(&locator);
                    }
                }
                status
            });
            if result.is_ok() && debug.failed_load_at.is_some() {
                // run vr retries if any file arrived, even when the
                // final reply in the batch was a missing optional file.
                debug.fetched_for_retry |= !missing;
                if !debug.fetched_for_retry && !device_files.has_pending_requests() {
                    debug.resume_project(audio, device_files);
                } else {
                    debug.failed_load_at = Some(Instant::now());
                }
            }
            let _ = response.send(result);
        }
        DebugRequest::SyncAssets(paths, _, response) => {
            let current: HashSet<String> = paths.into_iter().collect();
            let removed = asset_cache.retain_uploaded(&current);
            for path in &removed {
                evict_upload(path);
                log::info!("removed project asset '{path}'");
            }
            let _ = response.send(Ok(format!(
                "synced {} asset(s), removed {}",
                current.len(),
                removed.len()
            )));
        }
        DebugRequest::Camera(_, response) => {
            let _ = response.send(Err(
                "the headset's view follows the wearer; POST /camera is desktop-only".to_string(),
            ));
        }
        DebugRequest::Pick(PickCommand::Point(_), response) => {
            let _ = response.send(Err(
                "the headset draws two views; point with {\"hand\":\"right\"}".to_string(),
            ));
        }
        DebugRequest::Pick(PickCommand::Hand(PickHand { hand }), response) => {
            let mut input = debug.input.clone();
            apply_xr_override(&mut input, debug.xr_override.as_ref());
            let feed = scene_context.passthrough_composited();
            let pick = input
                .xr
                .as_ref()
                .ok_or("no tracked controllers: the headset is off or shows its own menu".to_string())
                .and_then(|xr| Pointer::from_hand(xr, hand, feed))
                .and_then(|pointer| sim.call(move |g| g.pick_source(pointer)));
            let _ = response.send(pick);
        }
        DebugRequest::Surface(_, response) => {
            let _ = response.send(Err(
                "the headset sets its own picture size; POST /surface is desktop-only".to_string(),
            ));
        }
        DebugRequest::Visitor(command, response) => {
            let leaves = matches!(command, functor_runtime_common::debug_protocol::VisitorCommand::Leave);
            let flat = debug.last_frame.as_ref().is_some_and(|frame| frame.is_pure_2d());
            let told = match &debug.last_view {
                Some(view) if leaves => debug.visitor.command(command, view),
                Some(_) if debug.drawn && flat => Err("a 2D game has no place for a visitor to stand".to_string()),
                Some(view) if debug.drawn => debug.visitor.command(command, view),
                _ => Err("no view for a visitor to stand in: the headset isn't drawing".to_string()),
            };
            let _ = response.send(told.map(|()| "ok".to_string()));
        }
        DebugRequest::Preview(_, response) => {
            let _ = response.send(Err(
                "the headset draws no extrapolation; POST /preview is desktop-only".to_string(),
            ));
        }
        // Desktop-only for now: the headset would pay for an eye readback
        // per streamed frame inside its frame budget.
        DebugRequest::Stream(_, response) => {
            let _ = response.send(Err(
                "GET /stream is desktop-only; use POST /capture on the headset".to_string(),
            ));
        }
        DebugRequest::DisplayRefreshRate(hz, response) => {
            let _ = response.send(match debug.display_refresh_rate.as_mut() {
                Some(display) => request_display_refresh_rate(session, display, hz),
                None => Err(
                    "this OpenXR runtime lacks XR_FB_display_refresh_rate; the rate cannot change"
                        .to_string(),
                ),
            });
        }
        DebugRequest::Rewind(frame, response) => {
            let (result, tts) = sim.call(move |g| {
                let result = functor_runtime_common::protocol::rewind_to_state_frame(g, frame);
                let tts = result.is_ok().then(|| g.current_scene_tts()).flatten();
                (result, tts)
            });
            if let Some(tts) = tts {
                clock.rebase(tts as f32);
            }
            let _ = response.send(result);
        }
        DebugRequest::Seek(frame, response) => {
            let (result, tts) = sim.call(move |g| {
                let result = functor_runtime_common::protocol::seek_to_state_frame(g, frame);
                let tts = result.is_ok().then(|| g.current_scene_tts()).flatten();
                (result, tts)
            });
            if result.is_ok() {
                if let Some(tts) = tts {
                    clock.rebase(tts as f32);
                }
                clock.pause();
            }
            let _ = response.send(result);
        }
        // The embedder transport is a NATIVE-HOST facility: a device session's
        // network is a real socket to a real peer, and there is no coordinator
        // on the other side of adb. Refusing keeps the protocol honest instead
        // of letting a driver drain the queue the device's own dispatcher owns.
        DebugRequest::NetOutbound(response) | DebugRequest::NetDeliver(_, response) => {
            let _ = response.send(Err(
                "the embedder transport is not available on the device runtime — \
its networking is real sockets"
                    .to_string(),
            ));
        }
    }
}

#[no_mangle]
pub fn android_main(app: AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("functor"),
    );
    log::info!("functor oculus runtime starting ({BUILD_LABEL})");
    // Android drops stderr: route panics (including the sim thread's) to logcat.
    std::panic::set_hook(Box::new(|info| log::error!("{info}")));

    // Route runtime events (asset errors, hot-reload status, Debug.log
    // traces) into logcat — without a sink they fall back to eprintln!,
    // which Android discards.
    functor_runtime_common::events::set_sink(Box::new(|event| {
        use functor_runtime_common::events::RuntimeEvent as R;
        match event {
            R::AssetError { path, message } => match path {
                Some(path) => {
                    log::error!("asset '{path}' failed to load; using fallback: {message}")
                }
                None => log::error!("asset failed to load; using fallback: {message}"),
            },
            R::HotReload { ok, message } => {
                if ok {
                    log::info!("hot-reload: {message}");
                } else {
                    log::error!("hot-reload: {message}");
                }
            }
            R::FunctorLangTrace { message } => log::info!("{message}"),
            // CLI-stream concerns; quiet on device.
            R::Ready | R::FrameStats { .. } | R::CaptureWritten { .. } => {}
        }
    }));

    // Meta's runtime refuses to bind a session to an activity that isn't
    // resumed with a window ("xrCreateSession: Activity is not yet in the
    // ready state") — the session then parks in IDLE forever and Horizon's
    // loading interstitial times out. Pump the Android event loop until the
    // activity is ready before touching EGL/OpenXR.
    let mut resumed = false;
    let mut destroyed = false;
    while !destroyed && !(resumed && app.native_window().is_some()) {
        app.poll_events(Some(std::time::Duration::from_millis(16)), |event| {
            if let PollEvent::Main(main) = event {
                match main {
                    MainEvent::Resume { .. } => resumed = true,
                    MainEvent::Pause => resumed = false,
                    MainEvent::Destroy => destroyed = true,
                    _ => {}
                }
            }
        });
    }
    if destroyed {
        return;
    }
    log::info!("activity resumed with window; initializing EGL + OpenXR");

    let egl_ctx = init_egl();
    let gl = unsafe {
        glow::Context::from_loader_function(|s| {
            egl_ctx
                .instance
                .get_proc_address(s)
                .map(|p| p as *const _)
                .unwrap_or(std::ptr::null())
        })
    };
    let gl = Arc::new(gl);
    let msrtt = Msrtt::load(&gl, &egl_ctx);
    battery::init(app.vm_as_ptr(), app.activity_as_ptr());

    // Voice permission requests need the Activity in ndk_context. Do the
    // swap here before any voice callbacks run.
    unsafe {
        ndk_context::release_android_context();
        ndk_context::initialize_android_context(app.vm_as_ptr(), app.activity_as_ptr());
    }

    // The loader and instance need the lifecycle Activity, not the Application.
    // Both JNI handles remain valid throughout android_main.
    let platform = unsafe { xr::AndroidPlatformInfo::new(app.vm_as_ptr(), app.activity_as_ptr()) };
    let entry = unsafe { xr::Entry::load(&platform) }
        .expect("load and initialize libopenxr_loader.so — is an OpenXR loader bundled in the APK? (see README)");

    // Only ask for what the runtime advertises: an unsupported extension in the
    // set fails xrCreateInstance outright, which would take the whole app down
    // on a headset that happens not to offer it.
    let available = entry
        .enumerate_extensions()
        .expect("enumerate OpenXR extensions");

    let mut extensions = xr::ExtensionSet::default();
    extensions.khr_opengl_es_enable = true;
    // Without this the runtime picks the display rate and the app has no say —
    // Quest defaults to 72 Hz no matter how much headroom the frame has.
    extensions.fb_display_refresh_rate = available.fb_display_refresh_rate;
    // Fixed foveated rendering: shade the eye-buffer periphery at reduced
    // resolution. All three are needed together — the profile comes from
    // `fb_foveation`, and attaching it to a swapchain goes through
    // `fb_swapchain_update_state` (plus its GLES variant for a GLES swapchain).
    let foveation_available = available.fb_foveation
        && available.fb_foveation_configuration
        && available.fb_swapchain_update_state
        && available.fb_swapchain_update_state_opengl_es;
    extensions.fb_foveation = foveation_available;
    extensions.fb_foveation_configuration = foveation_available;
    extensions.fb_swapchain_update_state = foveation_available;
    extensions.fb_swapchain_update_state_opengl_es = foveation_available;
    // Enable the extension for the Activity and JVM supplied by AndroidPlatformInfo.
    extensions.khr_android_create_instance = true;
    // Lets the runtime schedule the sim and render threads for XR (Meta pins
    // them to the right cores and priorities); see `tag_xr_threads`.
    extensions.khr_android_thread_settings = available.khr_android_thread_settings;
    // Mixed reality (`config`'s `Xr.passthrough`). Enabling it only makes the
    // camera feed creatable; nothing starts until a game asks (see
    // `passthrough.rs`), so every run requests it when offered.
    extensions.fb_passthrough = available.fb_passthrough;
    // Scene understanding (`config`'s `Xr.scene`): likewise inert until a
    // game asks (see `environment_depth.rs`).
    extensions.meta_environment_depth = available.meta_environment_depth;
    // `Xr.streamCamera`: camera timestamps (CLOCK_MONOTONIC) → XrTime, to
    // locate the head when an image was exposed.
    extensions.khr_convert_timespec_time = available.khr_convert_timespec_time;
    let body_mode = system_property("debug.functor.body_input");
    if matches!(body_mode.as_deref(), Some("1" | "high")) {
        log::info!("body: FB={} META full={}", available.fb_body_tracking, available.meta_body_tracking_full_body);
        let full = available.fb_body_tracking && available.meta_body_tracking_full_body;
        extensions.fb_body_tracking = full;
        extensions.meta_body_tracking_full_body = full;
        extensions.meta_body_tracking_fidelity = full && available.meta_body_tracking_fidelity;
    }
    let instance = entry
        .create_instance(
            &xr::ApplicationInfo {
                application_name: "functor-runner",
                application_version: 0,
                engine_name: "functor",
                engine_version: 0,
                api_version: xr::Version::new(1, 0, 34),
            },
            &extensions,
            &[],
            &platform,
        )
        .expect("create OpenXR instance");
    let system = instance
        .system(xr::FormFactor::HEAD_MOUNTED_DISPLAY)
        .expect("no HMD system");

    // The spec requires this call before create_session — and requires the
    // app to verify its GLES version is inside the supported range; a clear
    // panic here beats on-device UB.
    let reqs = instance
        .graphics_requirements::<xr::OpenGlEs>(system)
        .expect("graphics requirements");
    let requested = xr::Version::new(GLES_MAJOR as u16, GLES_MINOR as u16, 0);
    log::info!(
        "GLES {GLES_MAJOR}.{GLES_MINOR} requested; runtime supports {} – {}",
        reqs.min_api_version_supported,
        reqs.max_api_version_supported
    );
    assert!(
        requested >= reqs.min_api_version_supported && requested <= reqs.max_api_version_supported,
        "GLES {GLES_MAJOR}.{GLES_MINOR} outside the runtime's supported range"
    );

    let (session, mut frame_wait, mut frame_stream) = unsafe {
        instance.create_session::<xr::OpenGlEs>(
            system,
            &xr::opengles::SessionCreateInfo::Android {
                display: egl_ctx.display.as_ptr(),
                config: egl_ctx.config.as_ptr(),
                context: egl_ctx.context.as_ptr(),
            },
        )
    }
    .expect("create session");

    // Display refresh rate. Requesting one is a *request*: the runtime may
    // refuse, and it can change underneath us (battery, thermals, system UI),
    // so report what was actually granted rather than what was asked for.
    let mut display_refresh_rate = None;
    if available.fb_display_refresh_rate {
        match session
            .enumerate_display_refresh_rates()
            .and_then(|rates| Ok((rates, session.get_display_refresh_rate()?)))
        {
            Ok((rates, current)) => {
                log::info!("display refresh rates available: {rates:?} (current {current} Hz)");
                let mut display = DisplayRefreshRate {
                    current,
                    requested: None,
                    available: rates,
                };
                // The boot scene has no `config`; a pushed game's load
                // requests its own.
                let _ = request_launch_refresh_rate(&session, &mut display, None);
                display_refresh_rate = Some(display);
            }
            Err(e) => log::warn!("cannot read display refresh rates: {e}"),
        }
    } else {
        log::info!("XR_FB_display_refresh_rate unavailable; using the runtime default");
    }

    // STAGE (floor-origin, room-scale) preferred; LOCAL (head-origin) is the
    // portable baseline when the runtime has no stage bounds set up.
    let (stage, stage_type) =
        match session.create_reference_space(xr::ReferenceSpaceType::STAGE, xr::Posef::IDENTITY) {
            Ok(stage) => (stage, xr::ReferenceSpaceType::STAGE),
            Err(e) => {
                log::warn!("STAGE reference space unavailable ({e}); falling back to LOCAL");
                (
                    session
                        .create_reference_space(xr::ReferenceSpaceType::LOCAL, xr::Posef::IDENTITY)
                        .expect("local space"),
                    xr::ReferenceSpaceType::LOCAL,
                )
            }
        };
    let xr_actions = XrActions::create(&instance, &session);

    let view_config_views = instance
        .enumerate_view_configuration_views(system, xr::ViewConfigurationType::PRIMARY_STEREO)
        .expect("view config views");
    // Fail with a clear message rather than XR_ERROR_SWAPCHAIN_FORMAT_UNSUPPORTED.
    let formats = session.enumerate_swapchain_formats().expect("formats");
    assert!(
        formats.contains(&COLOR_FORMAT),
        "runtime does not offer SRGB8_ALPHA8 swapchains (offered: {formats:x?})"
    );
    let mut eyes: Vec<EyeTarget> = view_config_views
        .iter()
        .map(|v| create_eye_target(&gl, &session, v))
        .collect();
    // Launch-time opt-in, like `debug.functor.pipelined`: frames that can be
    // drawn for both eyes at once go to this target, the rest to `eyes`.
    let mut shared = (system_property("debug.functor.multiview").as_deref() == Some("1"))
        .then(|| multiview::SharedTarget::new(&gl, &egl_ctx, &session, &view_config_views))
        .flatten();
    let mut shared_frames = 0_u32;
    // Foveation attaches per swapchain, so it has to happen after the eye
    // targets exist. A dynamic profile lets the runtime scale the level with
    // GPU load rather than pinning the worst case all the time; a game's
    // `settings` may pin a level instead (applied on change, below).
    if foveation_available {
        apply_foveation(&instance, &session, &eyes, shared.as_ref(), None);
    } else {
        log::info!("fixed foveated rendering unavailable on this runtime");
    }

    let mut passthrough = passthrough::Passthrough::new(
        &instance,
        system,
        xr::ViewConfigurationType::PRIMARY_STEREO,
        available.fb_passthrough,
    );
    let mut environment_depth = environment_depth::EnvironmentDepth::new(&instance);
    let mut passthrough_camera = passthrough_camera::PassthroughCamera::default();
    let view_space = session
        .create_reference_space(xr::ReferenceSpaceType::VIEW, xr::Posef::IDENTITY)
        .expect("view space");

    log::info!(
        "swapchains ready: {}x{} per eye",
        eyes[0].width,
        eyes[0].height
    );

    // A model takes seconds to decode here: off the frame, the headset
    // keeps rendering meanwhile.
    let asset_cache = Arc::new(AssetCache::new().decode_in_background());
    // Outlives every reload, so its loops play through them.
    let mut audio = audio::Audio::new(asset_cache.clone());
    // `File.bytes` reads the files `functor run vr` pushed, then those it
    // fetched from the host, kept in app storage across launches.
    let device_files = Arc::new(DeviceFiles::new(
        asset_cache.clone(),
        app.internal_data_path()
            .map(|dir| dir.join("project-files")),
        functor_runtime_common::device_files::DEFAULT_STORE_BYTES,
    ));
    functor_runtime_common::storage::set_project_reader(Some(device_files.clone()));
    // Pushed files kept by content hash: a push sends only what is new.
    if let Some(dir) = app.internal_data_path() {
        functor_runtime_common::push_cache::install(
            &dir.join("push-cache"),
            functor_runtime_common::push_cache::DEFAULT_CAP_BYTES,
        );
        // Android's cache directory for the app, beside `files/`: the system
        // empties it when storage runs low.
        if let Err(error) =
            functor_runtime_common::io::install_device_remote_assets(dir.with_file_name("cache").join("remote-assets"))
        {
            log::error!("remote assets are off: {error}");
        }
    }
    let scene_context = SceneContext::new();
    // The eye swapchain is SRGB8_ALPHA8 (COLOR_FORMAT): the hardware encodes
    // on write, so the shared shader epilogue must pass through — see the
    // contract on COLOR_FORMAT.
    scene_context.set_output_colorspace(functor_runtime_common::OutputColorspace::Srgb);
    let shadow_map = functor_runtime_common::shadow::ShadowMap::new(&gl, 2048);
    // `Frame.withUiTarget` passes: constructed lazily on the first frame that
    // declares one, so games without ui targets never build an egui painter.
    let mut ui_target_renderer: Option<functor_runtime_common::ui::UiTargetRenderer> = None;
    // `Frame.withWebPage`: made for the first frame that shows one.
    let mut web_pages: Option<web_page::WebPages> = None;
    let mut web_pages_failed = false;
    // The hot-reload indicator, built on the first reload's frame.
    let mut reload_painter: Option<ReloadIndicatorPainter> = None;
    // The pairing overlay, built the first time it shows.
    let mut link_painter: Option<functor_runtime_common::link_overlay::LinkOverlayPainter> = None;
    let mut wrist_painter: Option<functor_runtime_common::link_overlay::LinkOverlayPainter> = None;
    let mut mark_painter: Option<functor_runtime_common::link_overlay::LinkOverlayPainter> = None;
    let mut ring_painter: Option<functor_runtime_common::link_overlay::LinkOverlayPainter> = None;
    // The wrist light's pulse.
    let pulse_clock = Instant::now();

    // The real Functor Lang producer, booting the embedded scene. A broken embedded
    // scene is a build bug, not a runtime condition — fail loud.
    let make_game = || -> Box<dyn GameProducer> {
        Box::new(
            FunctorLangEmbeddedGame::create(
                vec![("boot.fun".to_string(), BOOT_SCENE.to_string())],
                Box::new(NativePlatform),
            )
            .expect("embedded boot scene loads")
            // A heavy reload runs on the loader while the headset plays on.
            .load_in_background(),
        )
    };
    // Launch-time opt-in, like desktop `--pipelined` (the APK has no command
    // line): `adb shell setprop debug.functor.pipelined 1`, then restart.
    let pipelined = system_property("debug.functor.pipelined").as_deref() == Some("1");
    // Origins besides loopback `Xr.streamDepth` may upload to, comma
    // separated: `adb shell setprop debug.functor.allow_sensor_upload
    // http://192.168.1.5:9000`, then restart.
    scene_context.set_sensor_upload_origins(
        system_property("debug.functor.allow_sensor_upload")
            .unwrap_or_default()
            .split(',')
            .filter(|origin| !origin.trim().is_empty())
            .filter_map(|origin| {
                functor_runtime_common::sensor_stream::parse_origin(origin.trim())
                    .map_err(|e| log::warn!("debug.functor.allow_sensor_upload: {e}"))
                    .ok()
            })
            .collect(),
    );
    let mut sim = if pipelined {
        SimDriver::spawn(make_game)
    } else {
        SimDriver::inline(make_game())
    };
    // SAFETY: gettid has no preconditions.
    let render_tid = unsafe { libc::gettid() };
    let sim_tid = sim.call(|_| unsafe { libc::gettid() });
    let sim_thread = tag_xr_threads(&instance, &session, pipelined, sim_tid, render_tid);
    log::info!("game logic: {sim_thread}");
    let mut caps = sim.caps();
    sim.queue_terrain_requests(&scene_context);

    // The isomorphic debug endpoint lives on device loopback. The dev PC and
    // browser reach it through `adb forward tcp:8123 tcp:8123` (see README).
    // A bind failure degrades to a standalone boot scene, loudly.
    let debug_rx = match functor_runtime_common::debug_http::spawn(("127.0.0.1", RELOAD_PORT)) {
        Ok((_bound, rx)) => {
            log::info!("debug endpoint: http://127.0.0.1:{RELOAD_PORT}");
            Some(rx)
        }
        Err(error) => {
            log::error!("debug endpoint failed to bind port {RELOAD_PORT}: {error}");
            None
        }
    };
    // The same endpoint for requests tunnelled from a paired desktop, on a
    // port of its own so the shell knows where each came from.
    // Body samples can survive in models and replay after a project swap.
    // Keep this runner local for its lifetime unless explicitly shared.
    let (debug_link, link_rx) = if extensions.fb_body_tracking
        && system_property("debug.functor.body_link").as_deref() != Some("1")
    {
        log::info!("body input: paired desktop link disabled");
        (None, None)
    } else {
        match functor_runtime_common::debug_http::spawn(("127.0.0.1", 0)) {
            Ok((bound, rx)) => (link::start(app.internal_data_path(), bound, BUILD_LABEL), Some(rx)),
            Err(error) => {
                log::error!("device link: no tunnel endpoint: {error}");
                (None, None)
            }
        }
    };

    // `Effect.httpGet`/`httpPost`, performed off the frame thread; results
    // come back over `http_rx`.
    let (http_tx, http_rx) = mpsc::channel();
    let http = functor_runtime_common::net::HttpWorkers::spawn(http_tx);
    // `Sub.microphone`: the game's recordings, on push-to-talk's microphone.
    let mut game_mic = functor_runtime_common::microphone::MicHost::default();
    // While a game recording waits on the permission prompt, when to look
    // for the answer next.
    let mut mic_permission_check = Instant::now();
    // `Sub.connect` over ws://; socket events come back over `ws_rx`.
    let (ws_tx, ws_rx) = mpsc::channel();
    let mut sockets: Sockets = None;

    let mut clock = GameClock::new(None);
    let mut last_frame_at: Option<Instant> = None;
    // The last rendered frame's predicted display time, for `/frames`'
    // `display_periods`.
    let mut last_display_ns: Option<i64> = None;
    let mut deferred_load: Option<(DebugRequest, bool)> = None;
    let mut debug = DebugLoopState {
        display_refresh_rate,
        link: debug_link,
        ..DebugLoopState::default()
    };
    let mut session_running = false;
    let mut session_focused = false;
    // The next snapshot's pulses predate a session stop.
    let mut haptics_stale = false;
    // Frames went by unrendered: the next snapshot's one-shots are old.
    let mut one_shots_stale = false;
    // The first valid center-eye pose becomes the tracking origin for the
    // authored `Frame.camera`. It survives source reload and session doze so
    // model-driven locomotion and physical room-scale motion remain additive.
    // `tracking_centre` is the raw center-eye pose the rig centred on;
    // `tracking_reference` is derived from it each frame (`rig_reference`), so
    // a load that changes `config` changes the rig without a recentre.
    let mut tracking_centre: Option<TrackingPose> = None;
    let mut tracking_reference: Option<TrackingPose> = None;
    let mut tracking_reference_reset_at: Option<xr::Time> = None;
    // What placed the depth in the world when the fused room was built: a
    // recentred rig or a moved authored camera puts new depth elsewhere.
    let mut fused_room_anchor: Option<(Option<TrackingPose>, functor_runtime_common::Camera)> =
        None;
    let mut terrain_frame_id = 0_u64;
    // Pipelined only (see the desktop loop): step in lockstep with the sim
    // while render-derived feedback or a debug driver is active.
    let mut lockstep = true;
    let mut heightmap_mirror = functor_runtime_common::sim_driver::HeightmapMirror::default();
    let mut fused_room_mirror = functor_runtime_common::sim_driver::FusedRoomMirror::default();
    let mut shown: Option<SimSnapshot> = None;
    // The `settings` foveation level last applied (`None` = the default).
    let mut applied_foveation: Option<FoveationLevel> = None;
    // Per-stage frame cost: the sim stage (all producer work, timed where it
    // runs), the render stage (both eyes, including swapchain waits and frame
    // submission), and the render thread's waits on the sim (snapshots and
    // blocking debug calls). The embedded producer has no stats reporter, so
    // the shell logs them.
    let mut stages = functor_runtime_common::debug_protocol::StageWindow::default();
    let mut last_rendered = Instant::now();
    let mut quit = false;
    let mut event_storage = xr::EventDataBuffer::new();

    while !quit {
        // Android lifecycle first (non-blocking).
        app.poll_events(Some(std::time::Duration::ZERO), |event| {
            if let PollEvent::Main(main) = event {
                match main {
                    MainEvent::Destroy => quit = true,
                    // Session state (FOCUSED/VISIBLE/…) drives rendering; the
                    // window is compositor-owned, so Pause/Resume need no GL
                    // work here.
                    _ => {}
                }
            }
        });

        // Drain Android input events: real input arrives via OpenXR actions,
        // but an undrained queue is an "isn't responding" ANR — the
        // dispatcher times out waiting on the unread events. Key events are
        // consumed (Handled): default-handling an unhandled BACK would
        // finish the activity.
        if let Ok(mut input_iter) = app.input_events_iter() {
            while input_iter.next(|event| match event {
                android_activity::input::InputEvent::KeyEvent(_) => InputStatus::Handled,
                _ => InputStatus::Unhandled,
            }) {}
        }

        // OpenXR events: drive the session state machine.
        while let Some(event) = instance.poll_event(&mut event_storage).expect("poll_event") {
            use xr::Event::*;
            match event {
                DisplayRefreshRateChangedFB(e) => {
                    log::info!(
                        "display refresh rate changed: {} Hz -> {} Hz",
                        e.from_display_refresh_rate(),
                        e.to_display_refresh_rate()
                    );
                    if let Some(display) = debug.display_refresh_rate.as_mut() {
                        display.current = e.to_display_refresh_rate();
                    }
                }
                SessionStateChanged(e) => {
                    log::info!("session state: {:?}", e.state());
                    let focused = e.state() == xr::SessionState::FOCUSED;
                    if focused != session_focused {
                        if focused {
                            audio.player.resumed(sim.take_one_shots());
                        }
                        audio.set_running(focused);
                    }
                    session_focused = focused;
                    if session_focused {
                        passthrough.retry();
                        environment_depth.retry();
                    }
                    match e.state() {
                        xr::SessionState::READY => {
                            // Pulses from debug-driven ticks while it dozed.
                            functor_runtime_common::haptics::record(
                                &functor_runtime_common::haptics::take(),
                                0,
                                |_| false,
                            );
                            session
                                .begin(xr::ViewConfigurationType::PRIMARY_STEREO)
                                .expect("session begin");
                            session_running = true;
                            // The system-menu/headset-off gap is not game time.
                            last_frame_at = None;
                        }
                        xr::SessionState::STOPPING => {
                            // No buzz outlives the session, nor fires on
                            // resume: the first snapshot after it (which may
                            // carry a frame in flight at the stop) drops its
                            // pulses, and so does anything queued now.
                            xr_actions.stop_haptics(&session);
                            haptics_stale = true;
                            functor_runtime_common::haptics::record(
                                &functor_runtime_common::haptics::take(),
                                0,
                                |_| false,
                            );
                            if let Some((_, response)) = debug.pending_capture.take() {
                                let _ = response.send(Err(CaptureError::Unavailable(
                                    "capture cancelled because the XR session stopped".to_string(),
                                )));
                            }
                            session.end().expect("session end");
                            session_running = false;
                            session_focused = false;
                            last_frame_at = None;
                            // Taken off: an open panel stands in front again
                            // when it is back on (the room may recentre).
                            debug.panel.anchor = None;
                        }
                        xr::SessionState::EXITING | xr::SessionState::LOSS_PENDING => {
                            quit = true;
                        }
                        _ => {}
                    }
                }
                InstanceLossPending(_) => quit = true,
                ReferenceSpaceChangePending(e) if e.reference_space_type() == stage_type => {
                    tracking_reference_reset_at = Some(e.change_time());
                    log::info!("tracking-space change pending; camera rig will recenter");
                }
                _ => {}
            }
        }

        // Service debug requests before the XR session gate. Source reload,
        // state, trace, input, and time control remain useful while the headset
        // dozes; capture reports an honest 503 until rendering resumes.
        if let Some(pages) = web_pages.as_mut().filter(|_| !session_running) {
            pages.pause(true);
        }
        if !session_running || !session_focused {
            debug.input.xr = None;
        }
        // A host can disconnect without answering or retrying the load.
        if debug.failed_load_at.is_some_and(|at| at.elapsed().as_secs() >= 30) {
            debug.resume_project(&mut audio, &device_files);
        }
        let mut debug_active = false;
        let receivers = [(debug_rx.as_ref(), false), (link_rx.as_ref(), true)];
        for (rx, via_link) in receivers {
            let Some(rx) = rx else { continue };
            let ready = debug.pending_load.is_none()
                && deferred_load.as_ref().is_some_and(|(_, link)| *link == via_link);
            let first = if ready { deferred_load.take().map(|(load, _)| load) } else { None };
            for request in first.into_iter().chain(rx.try_iter()) {
                // A second host must not change the reader under a load job.
                // Keep only the newest waiting push and service other routes.
                if let DebugRequest::LoadProject(_, _, host, _) = &request {
                    if deferred_load.is_some() || (debug.pending_load.is_some() && (host.staged || debug.loading_staged || host.session != device_files.session())) {
                        if let Some((DebugRequest::LoadProject(_, _, _, reply), _)) =
                            deferred_load.replace((request, via_link))
                        {
                            let _ = reply.send(Err("superseded by a newer /load-project".into()));
                        }
                        continue;
                    }
                }
                // A mirror's snapshot is self-contained: no lockstep for it.
                debug_active |= !matches!(request, DebugRequest::Mirror(_));
                debug.telemetry.note(request.route());
                service_debug_request(
                    request,
                    &session,
                    &mut sim,
                    &sim_thread,
                    &mut clock,
                    &mut debug,
                    &eyes,
                    session_running,
                    &asset_cache,
                    &mut audio,
                    &device_files,
                    &scene_context,
                    &passthrough,
                    &environment_depth,
                    via_link,
                );
            }
        }
        // A load job that landed answers its `/load-project`: installed
        // here, between frames (and while the session is stopped), so the
        // clock restarts before the new game's first frame.
        if debug.pending_load.is_some() {
            sim.call(|g| g.poll_load());
        }
        let landed = debug.pending_load.as_ref().and_then(|(_, landed, ..)| landed.try_recv().ok());
        if let Some(result) = landed {
            let result = launch(result, Start::Load, &session, &mut sim, &mut clock, &mut debug, &asset_cache, &scene_context, &passthrough, &environment_depth);
            if let Some((response, _, name, hold)) = debug.pending_load.take() {
                debug.loaded(&result, name, &mut audio, &mut sim, &device_files, &scene_context);
                drop(hold);
                let _ = response.send(result);
            }
        }
        debug.reload.poll(Instant::now(), debug.rendered_frames);
        // A newer push answers for a superseded one.
        match debug.reload.take_outcome() {
            // A reload replaces the boot scene too (`/reload-source`).
            Some(Ok(())) => {
                debug.game = true;
                debug.load_status.succeeded();
            }
            Some(Err(message)) if !message.starts_with("superseded") => {
                debug.load_status.fail(message, Instant::now())
            }
            _ => {}
        }
        // Finished requests and socket events reach the game before this
        // frame's ticks, and while the session dozes too: arrivals go
        // through `update` with the clock stopped instead of piling up.
        while let Ok(result) = http_rx.try_recv() {
            functor_runtime_common::net::note_inbound_delivered();
            sim.post(move |g| functor_runtime_common::net::http_client::deliver(g, result));
        }
        while let Ok(event) = ws_rx.try_recv() {
            functor_runtime_common::net::note_inbound_delivered();
            sim.post(move |g| ws_host::deliver(g, event));
        }
        audio.frame(Instant::now());
        for token in audio.player.finished() {
            sim.post(move |g| g.audio_push_finished(token as i32));
        }
        // The game's microphone: its recording, and the permission prompt's
        // answer (`Mic.Allowed`).
        if game_mic.asking() && Instant::now() >= mic_permission_check {
            mic_permission_check = Instant::now() + std::time::Duration::from_millis(500);
            if voice::microphone_allowed() {
                game_mic.allowed();
            }
        }
        game_mic.deliver(&mut sim);

        // Worn or not (D50), told to the desktop while the session dozes too.
        if let Some(client) = &debug.link {
            debug.voice.worn(client, session_running && session_focused, Instant::now());
        }
        if !session_running {
            if let Some(client) = &debug.link {
                debug.voice.pause(client, Instant::now());
            }
            debug.link_gestures.interrupted();
            // Not recording off-head, where the game can't let go.
            game_mic.cancel(functor_runtime_common::microphone::MicEvent::Failed("The headset paused".into()));
            std::thread::sleep(std::time::Duration::from_millis(50));
            // A doze is not frame time.
            last_rendered = Instant::now();
            last_display_ns = None;
            debug.status_hidden();
            debug.undrawn();
            debug.telemetry.idle();
            settle_unrendered(&mut sim, &mut clock);
            continue;
        }

        let wait_started = Instant::now();
        let xr_frame_state = frame_wait.wait().expect("frame wait");
        let wait_ns = wait_started.elapsed().as_nanos() as u64;
        frame_stream.begin().expect("frame begin");
        if session_focused {
            session
                .sync_actions(&[(&xr_actions.action_set).into()])
                .expect("sync gameplay actions");
        }

        if tracking_reference_reset_at.is_some_and(|change_time| {
            xr_frame_state.predicted_display_time.as_nanos() >= change_time.as_nanos()
        }) {
            tracking_centre = None;
            tracking_reference_reset_at = None;
        }

        let (view_state, views) = session
            .locate_views(
                xr::ViewConfigurationType::PRIMARY_STEREO,
                xr_frame_state.predicted_display_time,
                &stage,
            )
            .expect("locate views");
        let tracking_valid = view_state.contains(xr::ViewStateFlags::POSITION_VALID)
            && view_state.contains(xr::ViewStateFlags::ORIENTATION_VALID);
        if !tracking_valid {
            one_shots_stale = true;
            debug.input.xr = None;
            if let Some(client) = &debug.link {
                debug.voice.pause(client, Instant::now());
            }
            game_mic.cancel(functor_runtime_common::microphone::MicEvent::Failed("The headset paused".into()));
            // OpenXR leaves the view poses undefined when either validity bit
            // is absent. Do not read those poses or submit them for compositor
            // reprojection; a mono authored-camera fallback would be actively
            // misleading here.
            if let Some((_, response)) = debug.pending_capture.take() {
                let _ = response.send(Err(CaptureError::Unavailable(
                    "capture is unavailable because XR tracking is invalid".to_string(),
                )));
            }
            frame_stream
                .end(
                    xr_frame_state.predicted_display_time,
                    xr::EnvironmentBlendMode::OPAQUE,
                    &[],
                )
                .expect("frame end (invalid tracking)");
            debug.link_gestures.interrupted();
            last_frame_at = None;
            last_display_ns = None;
            debug.status_hidden();
            debug.undrawn();
            debug.telemetry.idle();
            last_rendered = Instant::now();
            settle_unrendered(&mut sim, &mut clock);
            continue;
        }
        let center_pose = views.first().and_then(|left| {
            let left = tracking_pose_from_view(left);
            views
                .get(1)
                .and_then(|right| TrackingPose::midpoint(left, tracking_pose_from_view(right)))
                .or_else(|| TrackingPose::midpoint(left, left))
        });
        if tracking_centre.is_none() {
            tracking_centre = center_pose;
            if tracking_centre.is_some() {
                log::info!("camera rig centered: Frame.camera is the reference center-eye pose");
            }
        }
        // Level/floor-lock the reference as `config` asks (`rig_reference`).
        tracking_reference = tracking_centre.map(|pose| {
            rig_reference(
                pose,
                debug.config,
                debug.last_frame.as_deref().map(|f| f.camera.eye[1]),
                stage_type == xr::ReferenceSpaceType::STAGE,
            )
        });
        // Both the device owner and the game must opt in. Try once per load.
        if session_focused && std::mem::take(&mut debug.start_body) && extensions.fb_body_tracking {
            debug.body_tracker = body::BodyTracker::new(&instance, system, &session, body_mode.as_deref() == Some("high"));
        }
        debug.input.xr = session_focused
            .then(|| {
                tracking_reference
                    .zip(center_pose)
                    .map(|(reference, head)| {
                        let mut sample = xr_actions.sample(
                            &session,
                            &stage,
                            xr_frame_state.predicted_display_time,
                            reference,
                            head,
                        );
                        if let Some(tracker) = &mut debug.body_tracker {
                            sample.body = tracker.sample(&stage, xr_frame_state.predicted_display_time, reference);
                        }
                        sample
                    })
            })
            .flatten();
        // The pairing overlay and the panel, shown over any game. Driven by
        // the live sample (read here, before any injected one replaces it) or
        // by a sample injected on this device's own debug port, never the
        // link's.
        let sample = if debug.xr_override_pairs {
            debug.xr_override.as_ref()
        } else {
            debug.input.xr.as_ref()
        };
        let pairing = debug.link.as_ref().and_then(|client| client.pairing()).map(link::pairing_state);
        // Classify taps even when the paired desktop and its panel are disabled.
        let game = debug.game && !debug.panel.nav.is_open();
        let gesture = debug.link_gestures.step(sample, pairing.is_some(), game, Instant::now());
        if let Some(client) = &debug.link {
            if let Some(gesture) = gesture {
                log::info!("device link: {gesture:?} pressed");
                match link::command(gesture) {
                    Some(command) => client.send(command),
                    // Onto the conversation while the toast hints it.
                    None => {
                        let hinted = debug.voice.toast(Instant::now()).is_some_and(|(toast, _)| {
                            functor_runtime_common::link_overlay::hints_conversation(&toast.stage)
                        });
                        debug.panel.toggle(hinted, client.paired())
                    }
                }
            }
            // The wrist light rides the left grip.
            debug.wrist_at = sample.and_then(|xr| {
                functor_runtime_common::link_panel::wrist_position(xr.head?, xr.left.grip?)
            });
            let received = client.received();
            for (channel, data) in &received {
                if *channel == functor_device_link::panel::UPDATE_CHANNEL {
                    debug.panel.received(data, Instant::now());
                }
            }
            let (frame, tts) = (debug.frame_count, clock.current_tts());
            // The frame and the game's target from one sim call: the model
            // `pointingAt` reads is the one `frame` names.
            let feed = scene_context.passthrough_composited();
            let mut aimed = None;
            let capsule = |asked: Option<u64>| {
                // A request for the composer is typed on: it means no place.
                let aim = sample
                    .filter(|_| asked.is_none())
                    .and_then(|xr| Pointer::from_hand(xr, Hand::Right, feed).ok());
                let asked_at = Instant::now();
                let (state_frame, pointing_at, pick) = sim.call(move |g| {
                    (g.state_frame(), g.pointing_at(), aim.map(|aim| g.pick_source(aim)))
                });
                let spot = match pick {
                    Some(Ok(pick)) => {
                        log::info!("voice: found what is pointed at in {:?}", asked_at.elapsed());
                        source_pick::aimed(&pick)
                    }
                    Some(Err(e)) => {
                        log::warn!("voice: cannot tell what is pointed at: {e}");
                        None
                    }
                    None => None,
                };
                aimed = spot.as_ref().map(|spot| spot.position);
                voice::capsule(state_frame.unwrap_or(frame), tts.into(), sample, pointing_at, spot, asked)
            };
            // Not while the pairing panel hides the toast.
            let armed = client.paired() && pairing.is_none();
            debug.voice.frame(client, &received, sample, armed, capsule, Instant::now());
            debug.aimed = aimed.or(debug.aimed).filter(|_| debug.voice.listening());
            // The agent's step (the panel's progress line) under the toast's WORKING.
            debug.voice.doing(debug.panel.doing());
            // Push-to-talk and the desktop's ask win: they drop the game's
            // recording (`Mic.Busy`).
            if debug.voice.recording() {
                game_mic.cancel(functor_runtime_common::microphone::MicEvent::Busy);
            }
            if pairing.is_some() {
                debug.panel.nav.close();
            }
            // What is said shows in Talk.
            if debug.voice.listening() {
                debug.panel.nav.talk();
            }
            debug.panel.frame(client, sample, debug.voice.busy());
        }

        if !xr_frame_state.should_render {
            one_shots_stale = true;
            if let Some(pages) = &mut web_pages {
                pages.pause(true);
            }
            // `should_render` controls layer submission, not tracking
            // validity. Keep the freshly sampled input visible to `/state`
            // while honestly declining a framebuffer capture.
            if let Some((_, response)) = debug.pending_capture.take() {
                let _ = response.send(Err(CaptureError::Unavailable(
                    "capture is unavailable because the XR compositor declined rendering"
                        .to_string(),
                )));
            }
            frame_stream
                .end(
                    xr_frame_state.predicted_display_time,
                    xr::EnvironmentBlendMode::OPAQUE,
                    &[],
                )
                .expect("frame end (no render)");
            last_rendered = Instant::now();
            // A declined frame is the compositor's choice, not a miss.
            last_display_ns = None;
            debug.status_hidden();
            debug.undrawn();
            debug.telemetry.idle();
            settle_unrendered(&mut sim, &mut clock);
            continue;
        }

        let now = Instant::now();
        // Discard stale shots before the first fresh ticks can add their own.
        if std::mem::take(&mut one_shots_stale) {
            audio.player.resumed(sim.take_one_shots());
        }
        let real_delta = last_frame_at
            .replace(now)
            .map_or(0.0, |last| now.duration_since(last).as_secs_f32());
        let sub_frames = clock.fixed_frames(real_delta);
        let frame_time = FrameTime {
            dts: 0.0,
            tts: clock.current_tts(),
        };
        let alpha = clock.alpha();

        // The game produces this frame (sampledInput → subscriptions → update
        // → tick → physics inside `tick`; `render` = the pure `draw`).
        // Frame.camera is the authored center-eye rig; live OpenXR eye deltas
        // compose onto it below, so the same camera positions the world on
        // every target.
        sim.post(move |g| g.check_hot_reload(frame_time));
        if !sim.is_threaded() {
            caps = sim.caps();
        }
        let progress = asset_cache.progress();
        let assets_settled = (progress.loaded + progress.failed.len(), progress.total);
        let pushed_progress = sim.is_threaded().then(|| progress.clone());
        sim.post(move |g| g.push_asset_progress(progress));
        let mut feedback = false;
        debug.preloads.extend(sim.drain_preloads());
        let assets_started = Instant::now();
        let settled = scene_context.drive_preloads(&asset_cache, std::mem::take(&mut debug.preloads));
        let assets_ns = assets_started.elapsed().as_nanos() as u64;
        for token in settled {
            sim.post(move |g| g.preload_push_settled(token));
        }
        let loads_pending = scene_context.has_pending_loads();
        feedback |= heightmap_mirror.sync(&mut sim);
        // The room the last render fused, for `Physics.fusedRoom`.
        fused_room_mirror.sync(
            &mut sim,
            &scene_context,
            shown.as_ref().is_some_and(|s| s.wants_fused_room),
        );
        apply_xr_override(&mut debug.input, debug.xr_override.as_ref());
        // The overlay's presses are not the game's.
        let mut taps = functor_runtime_common::link_overlay::Taps::default();
        if let Some(xr) = &mut debug.input.xr {
            if pairing.is_some() {
                functor_runtime_common::link_overlay::without_presses(xr);
            }
            debug.panel.game_view(xr);
            // An injected sample the overlay does not read keeps its menu press.
            if debug.xr_override.is_none() || debug.xr_override_pairs {
                taps.menu = debug.link_gestures.game_view(xr, !sub_frames.is_empty());
            }
            taps.click = debug.voice.game_view(xr, !sub_frames.is_empty());
        }
        for sub_frame in &sub_frames {
            if caps.samples_input || sim.is_threaded() {
                debug.input_edges.apply_to(&mut debug.input);
                sim.sampled_input(debug.input.clone());
            }
            debug.input_edges.clear();
            debug.input.clear_edges();
            // A short press is the first step's alone.
            if let Some(xr) = &mut debug.input.xr {
                taps.spend(xr);
            }
            sim.tick(*sub_frame);
            debug.frame_count += 1;
        }
        let capture_due = debug.pending_capture.is_some();
        let fresh = sim.frame(
            FrameRequest {
                time: frame_time,
                alpha,
                paused: clock.is_paused(),
                ui: false,
                webview: false,
                audio_scene: true,
                physics_lines: false,
                conn_commands: true,
            },
            // A stale first frame would restart the previous project's downloads.
            lockstep || capture_due || !debug.drawn,
        );
        let mut record = FrameRecord {
            steps: sub_frames.len() as u32,
            present_us: us(wait_ns),
            assets_us: us(assets_ns),
            ..FrameRecord::default()
        };
        let mut one_shots = Vec::new();
        if let Some(mut fresh) = fresh {
            clock.pause_on_invariant(fresh.invariant_failures);
            for cmd in std::mem::take(&mut fresh.net_commands) {
                http.submit(cmd);
            }
            for cmd in std::mem::take(&mut fresh.conn_commands) {
                dispatch_connection(&mut sockets, &ws_tx, &mut sim, cmd);
            }
            game_mic.dispatch(&mut fresh, || debug.voice.game_microphone(Instant::now()));
            caps = fresh.caps;
            feedback |= !fresh.preload_commands.is_empty() || fresh.terrain_pending;
            debug.preloads.append(&mut fresh.preload_commands);
            scene_context.queue_terrain_requests(std::mem::take(&mut fresh.terrain_requests));
            record.set_sim(fresh.sim_ns, &fresh.stages);
            // Actuate the frame's pulses once, as its snapshot arrives; an
            // unfocused session can't vibrate, so they count as dropped.
            let live = !std::mem::take(&mut haptics_stale);
            functor_runtime_common::haptics::record(&fresh.haptics, fresh.state_frame(), |pulse| {
                live && session_focused && xr_actions.pulse(&session, pulse)
            });
            one_shots = std::mem::take(&mut fresh.audio_commands);
            let foveation = fresh.settings.as_ref().and_then(|settings| settings.xr.foveation);
            if foveation_available && foveation != applied_foveation {
                apply_foveation(&instance, &session, &eyes, shared.as_ref(), foveation);
                applied_foveation = foveation;
            }
            stages.sim_ns += fresh.sim_ns;
            shown = Some(fresh);
        }
        let sim_wait_ns = sim.take_wait_ns();
        stages.wait_ns += sim_wait_ns;
        record.sim_wait_us = us(sim_wait_ns);
        let snapshot = shown.as_ref().expect("the first frame always yields a snapshot");
        // Not the frame asked for yet: answered before the eyes are read back.
        let shown_frame = snapshot.state_frame();
        if let Some((_, response)) = debug
            .pending_capture
            .take_if(|(wanted, _)| wanted.is_some_and(|wanted| shown_frame < wanted))
        {
            let _ = response.send(Err(CaptureError::NotYet(shown_frame)));
        }
        let capture_due = debug.pending_capture.is_some();
        // Run the camera feed while `config` asks and `settings` allows; a
        // passthrough frame clears transparent only while it is composited.
        passthrough.update(
            &session,
            functor_runtime_common::runtime_settings::passthrough_wanted(
                debug.config,
                snapshot.settings.as_ref(),
            ),
        );
        scene_context.set_passthrough_composited(passthrough.composited());
        scene_context.set_fused_room_wanted(snapshot.wants_fused_room);
        // `Xr.streamDepth` (with `Xr.scene`) uploads only while the clock
        // runs (not paused or scrubbed).
        scene_context.set_depth_stream(
            snapshot
                .settings
                .as_ref()
                .and_then(|settings| settings.xr.stream_depth.as_ref())
                .filter(|_| {
                    functor_runtime_common::runtime_settings::scene_requested(debug.config)
                }),
            !clock.is_pinned(),
        );
        // Likewise the depth provider while `config` asks for `Xr.scene`.
        environment_depth.update(
            &session,
            &gl,
            functor_runtime_common::runtime_settings::scene_requested(debug.config),
        );
        let depth_image =
            environment_depth.acquire(&stage, xr_frame_state.predicted_display_time);
        let frame = snapshot.frame.clone();
        // Re-lock to the camera this frame renders, not the previous one.
        tracking_reference = tracking_centre.map(|pose| {
            rig_reference(
                pose,
                debug.config,
                Some(frame.camera.eye[1]),
                stage_type == xr::ReferenceSpaceType::STAGE,
            )
        });
        let anchor = Some((tracking_reference, frame.camera.clone()));
        if fused_room_anchor.is_some() && fused_room_anchor != anchor {
            scene_context.reset_fused_room(&gl);
        }
        fused_room_anchor = anchor;
        // `Xr.streamCamera` (with `Xr.passthrough`): the left camera runs
        // while a stream asks and the feed runs; frames upload only while
        // the clock runs too.
        let feed_wanted = functor_runtime_common::runtime_settings::passthrough_wanted(
            debug.config,
            snapshot.settings.as_ref(),
        );
        scene_context.set_camera_stream(
            snapshot
                .settings
                .as_ref()
                .and_then(|settings| settings.xr.stream_camera.as_ref())
                .filter(|_| {
                    functor_runtime_common::runtime_settings::passthrough_requested(debug.config)
                }),
            !clock.is_pinned() && feed_wanted,
        );
        let camera_wanted = feed_wanted && scene_context.camera_stream_accepts_frames();
        if camera_wanted && !available.khr_convert_timespec_time {
            debug.camera_error = Some(
                "Xr.streamCamera: the runtime lacks XR_KHR_convert_timespec_time, so camera \
images cannot be posed"
                    .to_string(),
            );
        } else {
            passthrough_camera.update(camera_wanted);
            debug.camera_error = passthrough_camera.error();
        }
        if let Some(image) = passthrough_camera.acquire() {
            if let (Some(reference), Some(capture)) =
                (tracking_reference, scene_context.camera_capture())
            {
                let header = image.sensor_ns().and_then(|sensor_ns| {
                    camera_frame_header(
                        &instance,
                        &view_space,
                        &stage,
                        &frame.camera,
                        reference,
                        image.calibration,
                        sensor_ns,
                    )
                });
                if let Some((header, payload)) = header.zip(image.i420()) {
                    scene_context.send_camera_frame(capture, header, payload);
                }
            }
        }
        // The time `frame` was drawn at: render-time animation samples it.
        let frame_time = snapshot.time;
        // `config`'s `Xr.msaa`, rebuilt on each load that changes it.
        let msaa = debug.config.and_then(|c| c.xr.msaa).unwrap_or(1);
        if eyes.iter().any(|eye| eye.requested_samples != msaa) {
            for eye in &mut eyes {
                eye.set_samples(&gl, msaa, msrtt);
            }
            if let Some(shared) = &mut shared {
                shared.set_samples(&gl, msaa, msrtt);
                if !shared.matches(eyes[0].samples) {
                    log::warn!("multiview off: unavailable at this game's MSAA");
                }
            }
            let missing = if msrtt.is_none() && msaa > 1 {
                " (GL_EXT_multisampled_render_to_texture unavailable)"
            } else {
                ""
            };
            log::info!("MSAA: {msaa}x requested, {}x in use{missing}", eyes[0].samples);
        }
        let render_started = Instant::now();
        if !frame.ui_targets.is_empty() {
            // Paint ui-target passes ONCE per frame, before the per-eye
            // passes — both eyes sample the same published image. The
            // renderer saves and restores the ambient FBO binding, so the
            // eye swapchain bindings below are unaffected.
            let renderer = ui_target_renderer.get_or_insert_with(|| {
                functor_runtime_common::ui::UiTargetRenderer::new(gl.clone(), "#version 300 es")
            });
            renderer.render(&scene_context, &frame);
        }
        if web_pages.is_none() && !web_pages_failed && !frame.web_pages.is_empty() {
            match web_page::WebPages::new(app.clone(), gl.clone()) {
                Ok(pages) => web_pages = Some(pages),
                Err(e) => {
                    log::error!("web pages are off: {e}");
                    web_pages_failed = true;
                }
            }
        }
        if let Some(pages) = &mut web_pages {
            let hz = debug.display_refresh_rate.as_ref().map_or(72.0, |display| display.current);
            pages.render(&scene_context, &frame.web_pages, hz);
        }
        let mut captured_eyes = capture_due.then(Vec::new);
        let mut capture_error = None;

        // Terrain LOD follows the tracked center pose for distance, while
        // culling uses the exact union of both displaced/canted eye frusta.
        // Both eye draws receive the same fixed-size data and pixel scale, so
        // selection is conservative and byte-identical across the pair.
        let tracked_center = views.first().and_then(|left| {
            let left = tracking_pose_from_view(left);
            views
                .get(1)
                .and_then(|right| TrackingPose::midpoint(left, tracking_pose_from_view(right)))
                .or_else(|| TrackingPose::midpoint(left, left))
        });
        let lod_camera = frame.camera.at_head(tracking_reference, tracked_center);
        // Heard from the head, as it is seen.
        // A loading snapshot may still carry the previous game's loops.
        if debug.pending_load.is_none() && !debug.audio_session_changed && session_focused {
            audio.player.frame(
                Listener::from_camera(&lod_camera),
                one_shots,
                snapshot.audio_scene.as_ref(),
            );
        } else {
            audio.player.resumed(one_shots);
        }
        let eye_camera = |view: &xr::View| {
            let camera = frame.camera.at_head(tracking_reference, Some(tracking_pose_from_view(view)));
            let projection = camera.projection_matrix_from_fov_angles(
                view.fov.angle_left,
                view.fov.angle_right,
                view.fov.angle_down,
                view.fov.angle_up,
            );
            (camera, projection)
        };
        let fallback_lod_projection = lod_camera.projection_matrix(1.0);
        let mut lod_view_projections = [fallback_lod_projection * lod_camera.view_matrix(); 2];
        let mut lod_frustum_count = 0;
        let mut lod_projection_scale = 0.0_f32;
        let mut lod_viewport_height = 1.0_f32;
        for (slot, (eye, view)) in eyes.iter().zip(views.iter()).take(2).enumerate() {
            let (camera, eye_projection) = eye_camera(view);
            lod_view_projections[slot] = eye_projection * camera.view_matrix();
            lod_frustum_count += 1;
            lod_projection_scale = lod_projection_scale.max(eye_projection.y.y.abs());
            lod_viewport_height = lod_viewport_height.max(eye.height as f32);
        }
        if lod_frustum_count == 0 {
            lod_frustum_count = 1;
            lod_projection_scale = fallback_lod_projection.y.y.abs();
        }
        terrain_frame_id = terrain_frame_id.wrapping_add(1);
        // The reload mark, else the game-microphone mark while it records.
        let reload_look = debug
            .reload
            .look(Instant::now())
            .or_else(|| game_mic.level().map(functor_runtime_common::reload_indicator::mic_look));
        // The pairing card, else the open panel, else the voice toast, else
        // the paused marker: shapes, opacity and placement, worked out once
        // for both eyes.
        use functor_runtime_common::link_overlay::{
            card, paused_lines, paused_marker_transform, toast_card,
        };
        use functor_runtime_common::link_panel::{placement, pose_matrix, wrist_shapes};
        let panel = match (&pairing, &debug.link) {
            (Some(pairing), _) => {
                let shapes = card(&functor_runtime_common::link_overlay::lines(pairing));
                Some((std::rc::Rc::new(shapes), 1.0, Place::HeadLocked))
            }
            (None, Some(client)) if debug.panel.nav.is_open() => tracked_center.map(|head| {
                // Where it opened, in the world: back into head space.
                let anchor = *debug.panel.anchor.get_or_insert_with(|| placement(head));
                let world = pose_matrix(head).invert().unwrap_or(Matrix4::identity());
                let toast = debug.voice.toast(Instant::now()).map(|(t, _)| t.clone());
                let shapes =
                    debug.panel.shapes(panel::connection(&client.view()), toast, Instant::now());
                (shapes, 1.0, Place::Head(world * anchor))
            }),
            _ => tracked_center
                .and_then(|head| {
                    let (toast, alpha) = debug.voice.toast(Instant::now())?;
                    let shapes = card(&toast_card(toast, debug.panel.conversation().is_some()));
                    let place = debug.voice.follow.transform(head.orientation, real_delta);
                    Some((std::rc::Rc::new(shapes), alpha, Place::Head(place)))
                })
                .or_else(|| {
                    // A capture shows the game, not the marker.
                    let head = tracked_center.filter(|_| !capture_due)?;
                    let shapes = card(&paused_lines(clock.is_paused(), clock.paused_by())?);
                    let place = paused_marker_transform(head.orientation);
                    Some((std::rc::Rc::new(shapes), 1.0, Place::Head(place)))
                }),
        };
        // The load status, where the toast sits, when nothing above shows.
        let link_view = debug.link.as_ref().filter(|_| !debug.game).map(|client| client.view());
        let status = debug.load_status.step(
            &functor_runtime_common::load_status::Facts {
                linked: link_view.as_ref().is_some_and(|view| view.linked),
                desktop: link_view.and_then(|view| view.paired),
                game: debug.game,
                files: functor_runtime_common::debug_http::asset_files_received(),
                bytes: functor_runtime_common::debug_http::asset_bytes_received(),
                announced: functor_runtime_common::debug_http::push_announced(),
                // Legacy activity clears staged progress before counting
                // bytes. Sample the selected transfer last.
                transfer: functor_runtime_common::push_cache::installed().and_then(|cache| cache.progress()),
                loading: debug.pending_load.is_some() && debug.loading_game,
                reloading: debug.reload.in_progress(),
                assets: assets_settled,
            },
            Instant::now(),
        );
        let kind = status.as_ref().map(|(step, _)| functor_runtime_common::load_status::kind(step));
        let status = status.map(|(step, alpha)| (functor_runtime_common::load_status::lines(&step), alpha));
        let status_lines: Option<Vec<String>> = status.as_ref().map(|(lines, _)| lines.iter().map(|l| l.text.clone()).collect());
        if status_lines != debug.status_lines {
            // Logged per step, not per count: a push's count moves every frame.
            let heading = |lines: &Option<Vec<String>>| lines.as_ref().and_then(|lines| lines.first().cloned());
            if heading(&status_lines) != heading(&debug.status_lines) {
                log::info!("load status: {}", status_lines.as_ref().map_or("(hidden)".to_string(), |l: &Vec<String>| l.join(" | ")));
            }
            debug.status_lines = status_lines.clone();
        }
        // The desktop hears it too: its kind, then its lines.
        let said = kind.into_iter().map(str::to_string).chain(status_lines.into_iter().flatten()).collect();
        debug.tell_desktop(said, Instant::now());
        // While the game's steps fail, the error that began it, where the
        // status card shows (and when it doesn't): the last good frame
        // otherwise keeps rendering as if the game ran.
        let status = status.or_else(|| {
            let error = snapshot.step_error.as_ref()?;
            Some((functor_runtime_common::step_errors::lines(error), 1.0))
        });
        let panel = match (panel, status, tracked_center) {
            (None, Some((lines, alpha)), Some(head)) => {
                let shapes = card(&lines);
                let place = debug.status_follow.transform(head.orientation, real_delta);
                Some((std::rc::Rc::new(shapes), alpha, Place::Head(place)))
            }
            (panel, ..) => {
                // Hidden: it appears in front next time.
                debug.status_follow.reset();
                panel
            }
        };
        // The hold ring, while the menu button is held toward the panel.
        let ring = debug
            .link
            .as_ref()
            .and_then(|_| debug.link_gestures.ring(Instant::now()))
            .map(functor_runtime_common::link_overlay::hold_ring);
        // The wrist light, while the panel is closed.
        let wrist = debug
            .link
            .as_ref()
            .filter(|_| pairing.is_none())
            .and_then(|client| debug.panel.wrist(client.linked()))
            .zip(debug.wrist_at)
            .map(|(light, at)| {
                let (shapes, alpha) = wrist_shapes(light, pulse_clock.elapsed().as_secs_f32());
                (shapes, alpha, Matrix4::from_translation(at.into()))
            });

        let mark = debug
            .aimed
            .and_then(|spot| functor_runtime_common::link_overlay::aim_place(&lod_camera, spot))
            .map(|place| (functor_runtime_common::link_overlay::aim_mark(), place));

        // `POST /visitor`: one step for both eyes. `/capture` never has it.
        let visitor = if debug.visitor.is_here() && !frame.is_pure_2d() {
            let stepped = debug.visitor_stepped.replace(Instant::now());
            let dt = stepped.map_or(0.0, |at| at.elapsed().as_secs_f32());
            debug.visitor.frame(&lod_camera, dt).filter(|_| captured_eyes.is_none())
        } else {
            debug.visitor_stepped = None;
            None
        };

        let overlaid = reload_look.is_some() || panel.is_some() || wrist.is_some() || ring.is_some() || mark.is_some();
        let render_eye = |camera: &functor_runtime_common::Camera, projection: &Matrix4<f32>, width, height| {
            functor_runtime_common::render_frame_with_projection(
                &gl,
                "#version 300 es",
                asset_cache.clone(),
                &scene_context,
                &shadow_map,
                &frame,
                camera,
                projection,
                &lod_camera,
                &lod_view_projections[..lod_frustum_count],
                lod_projection_scale,
                lod_viewport_height,
                terrain_frame_id,
                None,
                frame_time.clone(),
                Viewport::new(width, height),
                functor_runtime_common::DebugRenderMode::Default,
            )
        };

        // Both eyes at once, for a frame with nothing that needs drawing per
        // eye; else, below, one after the other.
        let other_eye = shared
            .as_ref()
            .filter(|shared| {
                views.len() == 2
                    && shared.matches(eyes[0].samples)
                    && (captured_eyes.is_none() || shared.capture_supported)
                    && !overlaid
                    && visitor.is_none()
                    && depth_image.is_none()
                    && EnvironmentDepthSource::stand_in(debug.config) == EnvironmentDepthSource::None
                    && functor_runtime_common::multiview::supports(&frame)
            })
            .and_then(|_| {
                let [left, right] = [&views[0], &views[1]].map(|view| {
                    let (camera, projection) = eye_camera(view);
                    [projection, camera.view_matrix()]
                });
                functor_runtime_common::multiview::OtherEye::new(left, right)
            });
        let at_once = shared.as_mut().filter(|_| other_eye.is_some());
        if let Some(target) = at_once {
            let (camera, projection) = eye_camera(&views[0]);
            let (width, height) = (target.width, target.height);
            scene_context.set_environment_depth_source(EnvironmentDepthSource::None);
            scene_context.set_other_eye(other_eye);
            let drawn = target.draw(
                &gl,
                || render_eye(&camera, &projection, width, height),
                captured_eyes.as_mut(),
            );
            scene_context.set_other_eye(None);
            capture_error = drawn.err();
            shared_frames += 1;
        }

        let each_eye = if other_eye.is_some() { &mut [][..] } else { &mut eyes[..] };
        for (index, (eye, view)) in each_eye.iter_mut().zip(views.iter()).enumerate() {
            use glow::HasContext;
            let image_index = eye.swapchain.acquire_image().expect("acquire") as usize;
            eye.swapchain
                .wait_image(xr::Duration::INFINITE)
                .expect("wait image");
            unsafe {
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(eye.framebuffers[image_index]));
                gl.disable(glow::SCISSOR_TEST);
                gl.enable(glow::DEPTH_TEST);
            }
            let (camera, projection) = eye_camera(view);
            // This eye's layer of the device depth, else the stand-in room.
            scene_context.set_environment_depth_source(match (&depth_image, tracking_reference) {
                (Some(image), Some(reference)) => {
                    EnvironmentDepthSource::Device(image.view(index, &frame.camera, reference))
                }
                _ => EnvironmentDepthSource::stand_in(debug.config),
            });
            render_eye(&camera, &projection, eye.width, eye.height);
            if let Some(over) = visitor {
                unsafe {
                    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(eye.framebuffers[image_index]));
                }
                functor_runtime_common::render_over(
                    &gl,
                    "#version 300 es",
                    asset_cache.clone(),
                    &scene_context,
                    over,
                    frame.close_up_at(camera.eye),
                    &camera,
                    Some(&projection),
                    frame_time.clone(),
                    Viewport::new(eye.width, eye.height),
                );
            }
            // Head-locked over the game, placed from the head center so both
            // eyes agree on their depth.
            let eye_in_head = tracked_center
                .filter(|_| overlaid)
                .and_then(|center| tracking_pose_from_view(view).relative_to(center));
            if let Some(eye_in_head) = eye_in_head {
                let fov = [view.fov.angle_left, view.fov.angle_right, view.fov.angle_down, view.fov.angle_up];
                unsafe {
                    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(eye.framebuffers[image_index]));
                }
                if let Some(look) = reload_look {
                    let painter = reload_painter
                        .get_or_insert_with(|| ReloadIndicatorPainter::new(&gl, "#version 300 es"));
                    painter.draw(
                        &gl,
                        functor_runtime_common::reload_indicator::head_locked_transform(fov, eye_in_head, &look),
                        &look,
                        (eye.width, eye.height),
                        scene_context.output_srgb_encode(),
                    );
                }
                if let Some((shapes, place)) = &mark {
                    let painter = mark_painter.get_or_insert_with(|| {
                        functor_runtime_common::link_overlay::LinkOverlayPainter::new(&gl, "#version 300 es")
                    });
                    painter.draw(
                        &gl,
                        shapes,
                        1.0,
                        functor_runtime_common::reload_indicator::head_to_clip(fov, eye_in_head) * place,
                        (eye.width, eye.height),
                        scene_context.output_srgb_encode(),
                    );
                }
                if let Some((shapes, alpha, place)) = &panel {
                    let painter = link_painter.get_or_insert_with(|| {
                        functor_runtime_common::link_overlay::LinkOverlayPainter::new(&gl, "#version 300 es")
                    });
                    let transform = match place {
                        Place::Head(place) => functor_runtime_common::reload_indicator::head_to_clip(fov, eye_in_head) * place,
                        Place::HeadLocked => functor_runtime_common::link_overlay::head_locked_transform(fov, eye_in_head),
                    };
                    painter.draw(
                        &gl,
                        shapes,
                        *alpha,
                        transform,
                        (eye.width, eye.height),
                        scene_context.output_srgb_encode(),
                    );
                }
                if let Some(shapes) = &ring {
                    let painter = ring_painter.get_or_insert_with(|| {
                        functor_runtime_common::link_overlay::LinkOverlayPainter::new(&gl, "#version 300 es")
                    });
                    painter.draw(
                        &gl,
                        shapes,
                        1.0,
                        functor_runtime_common::reload_indicator::head_to_clip(fov, eye_in_head)
                            * functor_runtime_common::link_overlay::hold_ring_place(),
                        (eye.width, eye.height),
                        scene_context.output_srgb_encode(),
                    );
                }
                // A painter of its own, so neither re-uploads its mesh each frame.
                if let Some((shapes, alpha, place)) = &wrist {
                    let painter = wrist_painter.get_or_insert_with(|| {
                        functor_runtime_common::link_overlay::LinkOverlayPainter::new(&gl, "#version 300 es")
                    });
                    painter.draw(
                        &gl,
                        shapes,
                        *alpha,
                        functor_runtime_common::reload_indicator::head_to_clip(fov, eye_in_head) * place,
                        (eye.width, eye.height),
                        scene_context.output_srgb_encode(),
                    );
                }
            }
            if let Some(captured) = &mut captured_eyes {
                // A render-target pass is allowed to change the ambient FBO;
                // bind the swapchain image explicitly at the readback seam.
                unsafe {
                    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(eye.framebuffers[image_index]));
                    match functor_runtime_common::frame_capture::read_bound_framebuffer_rgba(
                        &gl, eye.width, eye.height,
                    ) {
                        Ok(pixels) => captured.push(pixels),
                        Err(error) => capture_error = Some(error),
                    }
                }
            }
            unsafe {
                gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            }
            eye.swapchain.release_image().expect("release image");
        }

        let projection_views: Vec<_> = views
            .iter()
            .zip(eyes.iter())
            .enumerate()
            .map(|(index, (view, eye))| {
                // Together, each eye is a layer of the shared swapchain.
                let (swapchain, layer) = match &shared {
                    Some(shared) if other_eye.is_some() => (&shared.swapchain, index as u32),
                    _ => (&eye.swapchain, 0),
                };
                let rect = xr::Rect2Di {
                    offset: xr::Offset2Di { x: 0, y: 0 },
                    extent: xr::Extent2Di {
                        width: eye.width as i32,
                        height: eye.height as i32,
                    },
                };
                xr::CompositionLayerProjectionView::new()
                    .pose(view.pose)
                    .fov(view.fov)
                    .sub_image(
                        xr::SwapchainSubImage::new()
                            .swapchain(swapchain)
                            .image_array_index(layer)
                            .image_rect(rect),
                    )
            })
            .collect();
        passthrough
            .end_frame(
                &mut frame_stream,
                xr_frame_state.predicted_display_time,
                xr::CompositionLayerProjection::new()
                    .space(&stage)
                    .views(&projection_views),
            )
            .expect("frame end");
        debug.rendered_frames += 1;

        let render_ns = render_started.elapsed().as_nanos() as u64;
        let frame_ns = last_rendered.elapsed().as_nanos() as u64;
        stages.render_ns += render_ns;
        stages.frame_ns += frame_ns;
        last_rendered = Instant::now();
        // One `/frames` record per rendered frame. `display_periods` counts
        // display refreshes since the last one's: 2+ means a missed refresh.
        let display_ns = xr_frame_state.predicted_display_time.as_nanos();
        let period_ns = xr_frame_state.predicted_display_period.as_nanos();
        if period_ns > 0 {
            debug.telemetry.set_display_hz(1e9 / period_ns as f32);
            record.display_periods = last_display_ns
                .map_or(0, |last| ((display_ns - last) as f64 / period_ns as f64).round() as u32);
        }
        last_display_ns = Some(display_ns);
        record.frame = debug.frame_count;
        record.rendered_frame = debug.rendered_frames;
        record.render_us = us(render_ns);
        record.frame_us = us(frame_ns);
        debug.telemetry.record_gpu(&mut record);
        if let Some(note) = debug.telemetry.push(record) {
            log::warn!("{note}");
        }
        if let Some(timings) = stages.end_frame() {
            log::info!(
                "stages over {} frames: sim {:.2} ms, render {:.2} ms, sim-wait {:.2} ms ({sim_thread})",
                timings.frames,
                timings.sim_ms,
                timings.render_ms,
                timings.sim_wait_ms
            );
            audio.log();
            if shared.is_some() {
                log::info!("multiview: {shared_frames} frames drew both eyes at once");
                shared_frames = 0;
            }
            debug.stages = Some(timings);
        }

        // `/scene` and `/mirror` serve the frame on screen.
        debug.last_frame = Some(frame);
        // The head between the eyes, through an eye's vertical field of view.
        debug.last_view = tracking_reference.and(tracked_center).map(|_| {
            functor_runtime_common::Camera {
                fov_radians: views
                    .first()
                    .map_or(lod_camera.fov_radians, |v| v.fov.angle_up - v.fov.angle_down),
                ..lod_camera
            }
        });
        debug.drawn = true;
        debug.last_tts = frame_time.tts;
        if let Some(pushed) = pushed_progress {
            lockstep = feedback
                || functor_runtime_common::sim_driver::assets_busy(&pushed, &asset_cache.progress())
                || loads_pending
                || debug_active;
        }
        if let Some((_, response)) = debug.pending_capture.take() {
            let result = if let Some(error) = capture_error {
                Err(CaptureError::Failed(error))
            } else if eyes.len() != 2 || captured_eyes.as_ref().map(Vec::len) != Some(2) {
                Err(CaptureError::Failed(format!(
                    "stereo capture requires two rendered views (got {})",
                    captured_eyes.as_ref().map_or(0, Vec::len)
                )))
            } else if eyes[0].width != eyes[1].width || eyes[0].height != eyes[1].height {
                Err(CaptureError::Failed(format!(
                    "stereo capture requires equal eye sizes (left {}x{}, right {}x{})",
                    eyes[0].width, eyes[0].height, eyes[1].width, eyes[1].height
                )))
            } else {
                Ok((eyes[0].width, eyes[0].height, captured_eyes.expect("two captured views checked above")))
            };
            match result {
                // The PNG encodes off the frame: 140 ms for two eyes (seconds
                // in a debug build), which froze the view.
                Ok((width, height, captured)) => {
                    let step_error = snapshot.step_error.clone();
                    let encode = move || {
                        let png = functor_runtime_common::frame_capture::encode_stereo_side_by_side_png(
                            width,
                            height,
                            &captured[0],
                            &captured[1],
                        );
                        let _ = response.send(
                            png.map(|png| Captured { png, frame: shown_frame, step_error }).map_err(CaptureError::Failed),
                        );
                    };
                    // Unstarted, the request's sender drops: it answers 500.
                    debug.capture_encode =
                        std::thread::Builder::new().name("functor-capture".to_string()).spawn(encode).ok();
                }
                Err(error) => {
                    let _ = response.send(Err(error));
                }
            }
        }
    }

    if let Some((_, response)) = debug.pending_capture.take() {
        let _ = response.send(Err(CaptureError::Unavailable(
            "capture cancelled because the XR runtime is exiting".to_string(),
        )));
    }
    if let Some(pages) = &mut web_pages {
        pages.close_all();
    }
    sim.quit();
    log::info!("functor oculus runtime exiting");
}

/// `Sub.connect` sockets: the shared ws host on a one-worker tokio
/// runtime, started at the first connect so a game without connections
/// pays for no thread.
type Sockets = Option<(tokio::runtime::Runtime, ws_host::WsManager)>;

/// Perform one connection command. `Sub.listen` fails into the game's
/// decoder as `Net.Error`: a headset dials out, it does not serve.
fn dispatch_connection(
    sockets: &mut Sockets,
    events: &mpsc::Sender<ws_host::HostNetEvent>,
    sim: &mut SimDriver,
    cmd: functor_runtime_common::net::ConnCommand,
) {
    use functor_runtime_common::net::{warn_once, ConnCommand};
    if let ConnCommand::Listen { key, .. } = cmd {
        let message = "Sub.listen is not supported on Quest: connect out with Sub.connect";
        warn_once("listen", message);
        sim.post(move |g| g.net_push_conn_error(key, 0, message.to_string()));
        return;
    }
    // Nothing is open before the first connect.
    if sockets.is_none() && !matches!(cmd, ConnCommand::Connect { .. }) {
        return;
    }
    let (_, manager) = sockets.get_or_insert_with(|| {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("functor-ws")
            .enable_all()
            .build()
            .expect("start the socket runtime");
        let manager = ws_host::WsManager::new(events.clone(), runtime.handle().clone());
        (runtime, manager)
    });
    manager.handle(cmd);
}

/// An Android system property, e.g. `debug.functor.pipelined`.
fn system_property(name: &str) -> Option<String> {
    let name = std::ffi::CString::new(name).ok()?;
    let mut value = [0 as libc::c_char; libc::PROP_VALUE_MAX as usize];
    // SAFETY: `value` is PROP_VALUE_MAX bytes, the documented bound.
    let len = unsafe { libc::__system_property_get(name.as_ptr(), value.as_mut_ptr()) };
    (len > 0).then(|| {
        // SAFETY: the call NUL-terminates within `value`.
        unsafe { std::ffi::CStr::from_ptr(value.as_ptr()) }
            .to_string_lossy()
            .into_owned()
    })
}

/// Tell the XR runtime which thread is which (`XR_KHR_android_thread_settings`)
/// so it can schedule them for XR. Pipelined, the sim thread is the
/// application main thread and this (GL) thread the renderer; inline, this
/// thread is both and is tagged as the renderer. On by default only when
/// pipelined; `debug.functor.thread_settings` 1/0 forces it on/off (A/B).
/// Returns the `/state.sim_thread` label.
fn tag_xr_threads(
    instance: &xr::Instance,
    session: &xr::Session<xr::OpenGlEs>,
    pipelined: bool,
    sim_tid: i32,
    render_tid: i32,
) -> String {
    let mode = if pipelined { "pipelined" } else { "inline" };
    let enabled = match system_property("debug.functor.thread_settings").as_deref() {
        Some("1") => true,
        Some("0") => false,
        _ => pipelined,
    };
    if !enabled {
        return format!("{mode}: untagged");
    }
    let Some(ext) = instance.exts().khr_android_thread_settings else {
        log::info!("XR_KHR_android_thread_settings unavailable; threads untagged");
        return format!("{mode}: untagged (extension unavailable)");
    };
    let tag = |kind: xr::sys::AndroidThreadTypeKHR, tid: i32| {
        // SAFETY: a live session handle and a thread id in this process.
        let result = unsafe { (ext.set_android_application_thread)(session.as_raw(), kind, tid as u32) };
        log::info!("XR thread tag {kind:?} -> tid {tid}: {result:?}");
        result == xr::sys::Result::SUCCESS
    };
    let mut ok = tag(xr::sys::AndroidThreadTypeKHR::RENDERER_MAIN, render_tid);
    if pipelined {
        ok &= tag(xr::sys::AndroidThreadTypeKHR::APPLICATION_MAIN, sim_tid);
    }
    let applied = if pipelined {
        "APPLICATION_MAIN sim + RENDERER_MAIN render"
    } else {
        "RENDERER_MAIN"
    };
    if ok {
        format!("{mode}: {applied}")
    } else {
        format!("{mode}: tagging failed (see log)")
    }
}
