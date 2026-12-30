//! Pins the GPU residency of `Model.skinned` models:
//!
//! - one model drawn by several nodes (plain and instanced) uploads its mesh
//!   once, and steady frames upload nothing;
//! - once no node draws it, its buffers, VAOs (including the instanced
//!   renderer's) and texture are deleted;
//! - it draws, and a pose moves its pixels;
//! - a texture samples at its uvs, plain and instanced, uploaded once;
//! - a `Model.rig` draws and casts shadows as its loose shapes do, plain and
//!   instanced, posed too;
//! - `Scene.keepResident` keeps a drawn model and its pixel texture loaded.
//!
//! Self-skipping like `stereo_shadow` (needs a GL display; GLFW on the main
//! thread, so `harness = false`):
//!
//! ```sh
//! cargo test -p functor-runtime-desktop --test skinned_data -- --ignored --nocapture
//! ```

use std::sync::Arc;

use functor_runtime_common::anim::AnimExpr;
use functor_runtime_common::asset::AssetCache;
use functor_runtime_common::gpu_counters::gpu_counters;
use functor_runtime_common::math::Angle;
use functor_runtime_common::model::{
    ClipSource, JointSource, ModelData, ModelSource, TrackSource,
};
use functor_runtime_common::render::VertexPositionTextureSkinned;
use functor_runtime_common::shadow::ShadowMap;
use functor_runtime_common::texture::{ColorSpace, PixelData, PixelEncoding};
use functor_runtime_common::{
    render_frame_with_projection, Camera, DebugRenderMode, Frame, FrameTime, InstanceData, Light,
    ModelDescription, ModelHandle, Scene3D, SceneContext, SceneObject, TextureDescription,
    Viewport,
};
use glow::HasContext;

const SIZE: u32 = 128;

fn main() {
    if !std::env::args().any(|arg| arg == "--ignored" || arg == "--include-ignored") {
        println!("skinned_data: skipped (needs a GL display; pass `-- --ignored` to run)");
        return;
    }
    let mut harness = Harness::new();
    let arm = Arc::new(ModelData::new(arm()).expect("valid model"));
    // Vertices, indices, and the 1×1 white base texture.
    let mesh_bytes = arm.source().positions.len()
        * std::mem::size_of::<VertexPositionTextureSkinned>()
        + arm.source().triangles.len() * 12
        + 4;

    // Three plain nodes and an instanced node share one upload.
    let before = gpu_counters().live();
    gpu_counters().take_window();
    let shared = harness.render(&frame(&arm, 3, true, None));
    let first = gpu_counters().take_window();
    assert_eq!(gpu_counters().frame_skinned().draws, 4, "every node draws");
    assert_eq!(
        (first.bytes_uploaded - first.instance_upload_bytes) as usize,
        mesh_bytes,
        "mesh uploaded once"
    );
    assert_eq!((first.cache_misses, first.cache_hits), (1, 3));
    harness.render(&frame(&arm, 3, true, None));
    let steady = gpu_counters().take_window();
    assert_eq!(
        (steady.bytes_uploaded, steady.cache_misses),
        (0, 0),
        "steady frame re-uploaded"
    );
    println!("test one_upload_for_many_nodes ... ok ({mesh_bytes} bytes)");

    // Undrawn for longer than it was drawn, it is evicted: every GL object it created is deleted.
    let resident = gpu_counters().live();
    assert!(resident.buffers > before.buffers && resident.vaos > before.vaos);
    for _ in 0..5 {
        harness.render(&frame(&arm, 0, false, None));
    }
    let after = gpu_counters().live();
    assert_eq!(
        (after.buffers, after.vaos, after.textures),
        (before.buffers, before.vaos, before.textures)
    );
    println!("test evicted_when_unused ... ok");

    // Under `keep_resident`, a drawn model and its pixel texture stay loaded
    // through frames that don't draw it.
    let pixels = PixelData::new(1, 1, PixelEncoding::Rgb8, ColorSpace::Srgb, &[255, 0, 0]);
    let red = TextureDescription::Data(Arc::new(pixels.expect("valid pixels")));
    let kept = Arc::new(ModelData::new(ModelSource { uvs: vec![[0.0, 0.0]; 4], texture: Some(red), ..self::arm() }).expect("valid model"));
    harness.render(&frame(&kept, 1, false, None));
    let mut hidden = frame(&kept, 0, false, None);
    hidden.scene = Scene3D::keep_resident(vec![frame(&kept, 1, false, None).scene]);
    for _ in 0..3 {
        harness.render(&hidden);
    }
    gpu_counters().take_window();
    harness.render(&frame(&kept, 1, false, None));
    let back = gpu_counters().take_window();
    assert_eq!((back.cache_misses, back.bytes_uploaded), (0, 0), "kept: re-uploaded");
    println!("test keep_resident ... ok");

    // It draws, a pose moves it, and a rebuilt residency draws the same.
    let blank = harness.render(&frame(&arm, 0, false, None));
    let rest = harness.render(&frame(&arm, 1, false, None));
    let bent = harness.render(&frame(
        &arm,
        1,
        false,
        Some(AnimExpr::Clip {
            name: "bend".to_string(),
            playhead: 0.5,
        }),
    ));
    assert!(rest != blank, "the model drew nothing");
    assert!(bent != rest, "the clip did not move the model");
    assert!(shared != blank);
    println!("test draws_and_poses ... ok");

    // A texture samples at the uvs (v = 0 is the image top), on the plain
    // and the instanced path, from one load however many nodes draw it.
    let dir = tempfile::tempdir().expect("temp dir");
    let gif = dir.path().join("skin.gif");
    image::RgbaImage::from_fn(1, 4, |_, y| match y {
        0 | 1 => image::Rgba([255, 0, 0, 255]),
        _ => image::Rgba([0, 0, 255, 255]),
    })
    .save(&gif)
    .expect("write gif");
    let skin = || {
        Arc::new(
            ModelData::new(ModelSource {
                uvs: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
                texture: Some(TextureDescription::File(gif.to_str().unwrap().to_string())),
                ..self::arm()
            })
            .expect("valid model"),
        )
    };
    let textured = skin();
    // Without the resources of the tests above.
    for _ in 0..20 {
        harness.render(&frame(&arm, 0, false, None));
    }
    for instanced in [false, true] {
        let frame = textured_frame(&textured, instanced);
        gpu_counters().take_window();
        // The file loads asynchronously; the checkerboard stands in until then.
        for _ in 0..200 {
            harness.render(&frame);
            if harness.asset_cache.progress().loaded > 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let pixels = harness.render(&frame);
        let window = gpu_counters().take_window();
        assert_eq!(window.instance_upload_bytes > 0, instanced, "instanced path ran");
        // v = 0.25 (world y 1.5) is the red half, v = 0.75 (y 0.5) the blue.
        let [r, g, b] = rgb(&pixels, 64, 78);
        assert!(r > 200 && g < 40 && b < 40, "instanced {instanced}: top {r},{g},{b}");
        let [r, g, b] = rgb(&pixels, 64, 50);
        assert!(r < 40 && g < 40 && b > 200, "instanced {instanced}: bottom {r},{g},{b}");
        if !instanced {
            // Three more models with the same file add no texture.
            let one = gpu_counters().live().textures;
            let models = [textured.clone(), skin(), skin(), skin()];
            harness.render(&lit_frame(
                models
                    .iter()
                    .enumerate()
                    .map(|(i, m)| textured_frame(m, false).scene.translate_x(i as f32 * 0.5))
                    .collect(),
            ));
            assert_eq!(gpu_counters().live().textures, one);
        }
    }
    println!("test textured ... ok");
    rig(&mut harness);
}

/// A two-joint rig of lit, unlit, textured, additive and reflective shapes against the same shapes placed by
/// hand: the same picture, in one draw per surface.
fn rig(harness: &mut Harness) {
    use functor_runtime_common::MaterialDescription;
    let turn = 0.7;
    let paint = |material, shape: Scene3D| Scene3D {
        obj: SceneObject::Material(material, vec![shape]),
        xform: cgmath::Matrix4::from_scale(1.0),
    };
    let group = |items: Vec<Scene3D>, xform| Scene3D { obj: SceneObject::Group(items), xform };
    let at = cgmath::Matrix4::from_translation;
    let shape = |shape: Scene3D, x: f32, size: f32| group(vec![shape], at(cgmath::vec3(x, 0.0, 0.0)) * cgmath::Matrix4::from_scale(size));
    let red = || MaterialDescription::lit(0.9, 0.3, 0.2, 1.0);
    let glow = || MaterialDescription::emissive(0.2, 0.9, 0.7, 1.0);
    let still = cgmath::Matrix4::from_scale(1.0);
    // Two texels across, so a mirrored or swapped texture shows.
    let texture = |texels: [u8; 6]| {
        let pixels = PixelData::new(2, 1, PixelEncoding::Rgb8, ColorSpace::Srgb, &texels);
        TextureDescription::Data(Arc::new(pixels.expect("valid pixels")))
    };
    // As `Scene.additive` and `Scene.reflection`.
    let shine = |r, g, b, fresnel| MaterialDescription::Additive { color: cgmath::vec4(r, g, b, 1.0), fresnel, texture: None };
    let warm = texture([255, 40, 40, 255, 220, 40]);
    let cool = texture([40, 60, 255, 40, 230, 90]);
    let body = || {
        let hat = group(vec![Scene3D::cube()], at(cgmath::vec3(0.0, 0.7, 0.0)) * cgmath::Matrix4::from_scale(0.5));
        group(
            vec![
                paint(red(), shape(Scene3D::sphere(), 0.0, 0.8)),
                paint(shine(0.1, 0.25, 0.1, None), shape(Scene3D::sphere(), 0.0, 0.81)),
                paint(glow(), shape(Scene3D::cube(), -0.6, 0.3)),
                paint(MaterialDescription::lit_texture(warm.clone()), hat.clone()),
                paint(
                    MaterialDescription::Additive { color: cgmath::vec4(0.5, 0.5, 0.5, 1.0), fresnel: None, texture: Some(cool.clone()) },
                    group(vec![hat], at(cgmath::vec3(0.0, -0.014, 0.0)) * cgmath::Matrix4::from_scale(1.02)),
                ),
            ],
            still,
        )
    };
    let hand = || {
        let blue = MaterialDescription::lit(0.2, 0.4, 0.9, 1.0);
        group(vec![
            paint(blue, shape(Scene3D::cylinder(), 0.5, 0.4)),
            paint(shine(0.9, 0.8, 1.0, Some(0.5)), shape(Scene3D::cylinder(), 0.5, 0.41)),
            paint(glow(), shape(Scene3D::sphere(), 0.9, 0.3)),
            // Mirrored and stretched.
            paint(
                MaterialDescription::lit_texture(cool.clone()),
                group(vec![Scene3D::sphere()], at(cgmath::vec3(0.7, 0.5, 0.0)) * cgmath::Matrix4::from_nonuniform_scale(-0.7, 0.4, 0.5)),
            ),
        ], still)
    };
    let joint = |name: &str, parent: Option<&str>, at, scene| functor_runtime_common::RigJoint {
        name: name.to_string(),
        parent: parent.map(str::to_string),
        at,
        scene,
    };
    let rig = functor_runtime_common::rig(&[
        joint("body", None, [0.0, 1.2, 0.0], body()),
        joint("hand", Some("body"), [0.3, 0.2, 0.0], hand()),
    ]);
    let rig = Arc::new(ModelData::new(rig.expect("a rig")).expect("valid model"));
    let mut posed = textured_frame(&rig, false);
    let SceneObject::Group(items) = &mut posed.scene.obj else { unreachable!() };
    let SceneObject::Model(node) = &mut items[0].obj else { unreachable!() };
    node.animation = Some(AnimExpr::Rotate {
        joint: "hand".to_string(),
        euler: [0.0, 0.0, turn],
        expr: Box::new(AnimExpr::Rest),
    });
    let node = items[0].clone();
    let loose = group(
        vec![
            group(vec![body()], at(cgmath::vec3(0.0, 1.2, 0.0))),
            group(vec![hand()], at(cgmath::vec3(0.3, 1.4, 0.0)) * cgmath::Matrix4::from_angle_z(cgmath::Rad(turn))),
        ],
        still,
    );
    let floor = || paint(MaterialDescription::lit(0.8, 0.8, 0.8, 1.0), group(vec![Scene3D::plane()], cgmath::Matrix4::from_scale(6.0)));
    let mut draw = |figure: Vec<Scene3D>| {
        let frame = lit_frame(figure.into_iter().chain([floor()]).collect());
        // Something to reflect.
        let mut frame = Frame::with_sky_gradient(frame, [0.2, 0.5, 1.0]);
        frame.lights = vec![
            Light::ambient(0.2, 0.2, 0.2),
            Light::directional(0.3, -1.0, 0.5, 1.0, 1.0, 1.0, 1.0).cast_shadows(),
        ];
        gpu_counters().take_window();
        harness.render(&frame);
        let uploaded = gpu_counters().take_window().instance_upload_bytes;
        (harness.render(&frame), gpu_counters().frame_skinned().draws, uploaded)
    };
    let (empty, ..) = draw(vec![]);
    let (want, ..) = draw(vec![loose]);
    let differ = |a: &[u8], b: &[u8]| a.chunks(4).zip(b.chunks(4)).filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 3)).count();
    let figure = differ(&want, &empty);
    assert!(figure > 1500, "the loose shapes drew {figure} pixels");
    let copies = Scene3D::instanced(node.clone(), vec![InstanceData::at([0.0; 3])]);
    for (path, scene) in [("plain", node), ("instanced", copies)] {
        let (drawn, draws, uploaded) = draw(vec![scene]);
        assert_eq!(uploaded > 0, path == "instanced", "{path}: instanced path ran");
        let wrong = differ(&drawn, &want);
        assert!(wrong * 200 < figure, "{path}: {wrong} of {figure} pixels differ");
        // Four surfaces, in the picture and in the shadow, and three layers.
        assert_eq!(draws, 11, "{path}: draws");
        println!("test rig_draws_as_its_shapes ({path}) ... ok ({wrong} of {figure} pixels differ)");
    }

    // Stretched unevenly from outside, a reflection still matches.
    let ball = || paint(shine(1.0, 1.0, 1.0, Some(0.3)), Scene3D::sphere());
    let ball_rig = functor_runtime_common::rig(&[joint("ball", None, [0.0; 3], ball())]);
    let ball_rig = Arc::new(ModelData::new(ball_rig.expect("a rig")).expect("valid model"));
    let stretch = |scene| group(vec![scene], at(cgmath::vec3(0.0, 1.2, 0.0)) * cgmath::Matrix4::from_nonuniform_scale(2.5, 0.6, 1.0));
    let (want, ..) = draw(vec![stretch(ball())]);
    let figure = differ(&want, &empty);
    assert!(figure > 1000, "the ball drew {figure} pixels");
    for instanced in [false, true] {
        let (drawn, _, uploaded) = draw(vec![stretch(textured_frame(&ball_rig, instanced).scene)]);
        let wrong = differ(&drawn, &want);
        assert_eq!(uploaded > 0, instanced, "instanced path ran");
        println!("test stretched_reflection (instanced {instanced}) ... {wrong} of {figure} pixels differ");
        assert_eq!(wrong, 0);
    }
}

/// Pixel `(x, y)` of a read-back frame (row 0 at the bottom).
fn rgb(pixels: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * SIZE + x) * 4) as usize;
    [pixels[i], pixels[i + 1], pixels[i + 2]]
}

/// One node of `model` (instanced as a single copy when `instanced`) under
/// full ambient light, so the albedo reads back unshaded.
fn textured_frame(model: &Arc<ModelData>, instanced: bool) -> Frame {
    let node = Scene3D::model(ModelDescription {
        handle: ModelHandle::Data(model.clone()),
        overrides: vec![],
        animation: Some(AnimExpr::Rest),
        while_pending: vec![],
        parts: Vec::new(),
    });
    let node = match instanced {
        true => Scene3D::instanced(node, vec![InstanceData::at([0.0, 0.0, 0.0])]),
        false => node,
    };
    lit_frame(vec![node])
}

fn lit_frame(items: Vec<Scene3D>) -> Frame {
    let mut frame = Frame::new(
        camera(),
        Scene3D {
            obj: SceneObject::Group(items),
            xform: cgmath::Matrix4::from_scale(1.0),
        },
    );
    frame.lights = vec![Light::ambient(1.0, 1.0, 1.0)];
    frame
}

fn camera() -> Camera {
    Camera::look_at(
        [0.0, 1.0, -4.0],
        [0.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
        Angle::from_degrees(60.0),
    )
}

/// A 0.4-wide, 2-tall quad: the bottom pair on `upper`, the top pair on
/// `lower` (1 up); `bend` turns `lower` 90° about Z.
fn arm() -> ModelSource {
    let joint = |name: &str, parent, y| JointSource {
        name: name.to_string(),
        parent,
        translation: [0.0, y, 0.0],
        rotation: [0.0, 0.0, 0.0, 1.0],
    };
    let s = std::f32::consts::FRAC_1_SQRT_2;
    ModelSource {
        positions: vec![
            [-0.2, 0.0, 0.0],
            [0.2, 0.0, 0.0],
            [0.2, 2.0, 0.0],
            [-0.2, 2.0, 0.0],
        ],
        normals: vec![[0.0, 0.0, -1.0]; 4],
        uvs: vec![],
        uvs2: vec![],
        colors: vec![],
        joints: vec![[0, 0, 0, 0], [0, 0, 0, 0], [1, 0, 0, 0], [1, 0, 0, 0]],
        weights: vec![[1.0, 0.0, 0.0, 0.0]; 4],
        triangles: vec![[0, 2, 1], [0, 3, 2]],
        groups: vec![],
        lightmap: None,
        skeleton: vec![joint("upper", None, 0.0), joint("lower", Some(0), 1.0)],
        texture: None,
        clips: vec![ClipSource {
            name: "bend".to_string(),
            fps: 2.0,
            frames: 2,
            tracks: vec![TrackSource {
                joint: "lower".to_string(),
                rotations: vec![[0.0, 0.0, 0.0, 1.0], [0.0, 0.0, s, s]],
                translations: vec![],
            }],
        }],
    }
}

/// `count` plain nodes of `arm` (plus an instanced node of three when
/// `instanced`), facing a camera 4 units back.
fn frame(
    arm: &Arc<ModelData>,
    count: usize,
    instanced: bool,
    animation: Option<AnimExpr>,
) -> Frame {
    let node = || {
        Scene3D::model(ModelDescription {
            handle: ModelHandle::Data(arm.clone()),
            overrides: vec![],
            animation: animation.clone(),
            while_pending: vec![],
            parts: Vec::new(),
        })
    };
    let mut items: Vec<Scene3D> = (0..count)
        .map(|i| node().translate_x(i as f32 * 0.6 - 0.6))
        .collect();
    if instanced {
        let copies = (0..3)
            .map(|i| InstanceData::at([i as f32 * 0.6 - 0.6, -1.0, 1.0]))
            .collect::<Vec<_>>();
        items.push(Scene3D::instanced(node(), copies));
    }
    Frame::new(
        camera(),
        Scene3D {
            obj: SceneObject::Group(items),
            xform: cgmath::Matrix4::from_scale(1.0),
        },
    )
}

struct Harness {
    gl: glow::Context,
    fbo: glow::Framebuffer,
    asset_cache: Arc<AssetCache>,
    scene_context: SceneContext,
    shadow_map: ShadowMap,
    frame_id: u64,
    _window: glfw::PWindow,
    _glfw: glfw::Glfw,
}

impl Harness {
    fn new() -> Harness {
        use glfw::Context as _;
        let mut glfw = glfw::init(glfw::fail_on_errors).expect("init GLFW");
        glfw.window_hint(glfw::WindowHint::ContextVersion(4, 1));
        glfw.window_hint(glfw::WindowHint::OpenGlProfile(
            glfw::OpenGlProfileHint::Core,
        ));
        glfw.window_hint(glfw::WindowHint::OpenGlForwardCompat(true));
        glfw.window_hint(glfw::WindowHint::Visible(false));
        let (mut window, _events) = glfw
            .create_window(SIZE, SIZE, "skinned-data-test", glfw::WindowMode::Windowed)
            .expect("create hidden GLFW window");
        window.make_current();
        let gl = unsafe {
            glow::Context::from_loader_function(|s| window.get_proc_address(s) as *const _)
        };
        let fbo = unsafe {
            let color = gl.create_texture().expect("texture");
            gl.bind_texture(glow::TEXTURE_2D, Some(color));
            gl.tex_storage_2d(glow::TEXTURE_2D, 1, glow::RGBA8, SIZE as i32, SIZE as i32);
            let depth = gl.create_renderbuffer().expect("renderbuffer");
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth));
            gl.renderbuffer_storage(
                glow::RENDERBUFFER,
                glow::DEPTH_COMPONENT24,
                SIZE as i32,
                SIZE as i32,
            );
            let fbo = gl.create_framebuffer().expect("fbo");
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(color),
                0,
            );
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::DEPTH_ATTACHMENT,
                glow::RENDERBUFFER,
                Some(depth),
            );
            assert_eq!(
                gl.check_framebuffer_status(glow::FRAMEBUFFER),
                glow::FRAMEBUFFER_COMPLETE
            );
            fbo
        };
        let shadow_map = ShadowMap::new(&gl, 512);
        Harness {
            gl,
            fbo,
            asset_cache: Arc::new(AssetCache::new()),
            scene_context: SceneContext::new(),
            shadow_map,
            frame_id: 0,
            _window: window,
            _glfw: glfw,
        }
    }

    /// Render `frame` as a new frame id and read its pixels back.
    fn render(&mut self, frame: &Frame) -> Vec<u8> {
        self.frame_id += 1;
        let gl = &self.gl;
        let camera = &frame.camera;
        let projection = camera.projection_matrix(1.0);
        let view_projection = projection * camera.view_matrix();
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.fbo));
            gl.disable(glow::SCISSOR_TEST);
            gl.enable(glow::DEPTH_TEST);
        }
        render_frame_with_projection(
            gl,
            "#version 410",
            self.asset_cache.clone(),
            &self.scene_context,
            &self.shadow_map,
            frame,
            camera,
            &projection,
            camera,
            &[view_projection],
            projection.y.y.abs(),
            SIZE as f32,
            self.frame_id,
            None,
            FrameTime { tts: 1.0, dts: 0.0 },
            Viewport::with_offset(0, 0, SIZE, SIZE),
            DebugRenderMode::Default,
        );
        let mut pixels = vec![0u8; (SIZE * SIZE * 4) as usize];
        unsafe {
            gl.read_pixels(
                0,
                0,
                SIZE as i32,
                SIZE as i32,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut pixels)),
            );
        }
        pixels
    }
}
