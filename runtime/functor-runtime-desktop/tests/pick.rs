//! `POST /pick`'s depth read, through the real renderer and the window's own
//! framebuffer: a floor, a wall and a ceiling answer where they are and which
//! way they face; the sky answers nothing.
//!
//! Self-skipping (needs a GL display; GLFW on the main thread, so
//! `harness = false`):
//!
//! ```sh
//! cargo test -p functor-runtime-desktop --test pick -- --ignored --nocapture
//! ```

use std::sync::Arc;

use cgmath::Matrix4;
use functor_runtime_common::asset::AssetCache;
use functor_runtime_common::math::Angle;
use functor_runtime_common::shadow::ShadowMap;
use functor_runtime_common::{
    pick, render_frame, Camera, DebugRenderMode, Frame, FrameTime, Scene3D, SceneContext,
    SceneObject, Viewport,
};
use glow::HasContext;

fn main() {
    if !std::env::args().any(|arg| arg == "--ignored" || arg == "--include-ignored") {
        println!("pick: skipped (needs a GL display; pass `-- --ignored` to run)");
        return;
    }
    use glfw::Context as _;
    let mut glfw = glfw::init(glfw::fail_on_errors).expect("init GLFW");
    glfw.window_hint(glfw::WindowHint::ContextVersion(4, 1));
    glfw.window_hint(glfw::WindowHint::OpenGlProfile(
        glfw::OpenGlProfileHint::Core,
    ));
    glfw.window_hint(glfw::WindowHint::OpenGlForwardCompat(true));
    glfw.window_hint(glfw::WindowHint::Visible(false));
    let (mut window, _events) = glfw
        .create_window(320, 180, "pick-test", glfw::WindowMode::Windowed)
        .expect("create hidden GLFW window");
    window.make_current();
    let gl =
        unsafe { glow::Context::from_loader_function(|s| window.get_proc_address(s) as *const _) };
    let (width, height) = window.get_framebuffer_size();
    let viewport = Viewport::new(width as u32, height as u32);

    // A 1 m corridor-high slice: slabs whose faces are y = 0, y = 3 and z = 5.
    let slab = |at: [f32; 3], size: [f32; 3]| {
        let mut slab = Scene3D::cube();
        slab.xform = Matrix4::from_translation(at.into())
            * Matrix4::from_nonuniform_scale(size[0], size[1], size[2]);
        slab
    };
    let scene = Scene3D {
        obj: SceneObject::Group(vec![
            slab([0.0, -0.5, 0.0], [4.0, 1.0, 20.0]),
            slab([0.0, 3.5, 0.0], [4.0, 1.0, 20.0]),
            slab([0.0, 1.5, 5.5], [4.0, 3.0, 1.0]),
        ]),
        xform: Matrix4::from_scale(1.0),
    };
    let camera = Camera::look_at(
        [0.0, 1.5, -3.0],
        [0.0, 1.5, 0.0],
        [0.0, 1.0, 0.0],
        Angle::from_degrees(60.0),
    );
    let frame = Frame::new(camera, scene);
    unsafe { gl.enable(glow::DEPTH_TEST) };
    render_frame(
        &gl,
        "#version 410",
        Arc::new(AssetCache::new()),
        &SceneContext::new(),
        &ShadowMap::new(&gl, 16),
        &frame,
        &frame.camera,
        FrameTime { tts: 0.0, dts: 0.0 },
        viewport,
        DebugRenderMode::Default,
    );

    // (name, picked point, the axis its face is across, that face's coordinate, its normal)
    for (name, at, axis, coordinate, normal) in [
        ("floor", [0.5, 0.95], 1, 0.0, [0.0, 1.0, 0.0]),
        ("ceiling", [0.5, 0.05], 1, 3.0, [0.0, -1.0, 0.0]),
        ("wall", [0.5, 0.5], 2, 5.0, [0.0, 0.0, -1.0]),
    ] {
        let hit = pick::read(&gl, &frame.camera, viewport, at)
            .unwrap()
            .unwrap_or_else(|| panic!("{name}: nothing picked"));
        assert!(
            (hit.position[axis] - coordinate).abs() < 0.01,
            "{name}: {hit:?}"
        );
        let facing: f32 = (0..3).map(|i| hit.normal.unwrap()[i] * normal[i]).sum();
        assert!(facing > 0.999, "{name}: {hit:?}");
        println!("test pick_the_{name} ... ok");
    }
    let sky = pick::read(&gl, &frame.camera, viewport, [0.01, 0.5]).unwrap();
    assert_eq!(sky, None);
    println!("test the_sky_is_no_hit ... ok");
}
