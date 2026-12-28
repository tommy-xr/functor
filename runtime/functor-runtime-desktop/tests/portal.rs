//! GL pins for `Frame.withPortal`, through the real renderer.
//!
//! - `onto_the_same_frame_it_is_invisible`: a frame seen through an opening in
//!   itself renders as it does without one, from afar, aslant and with the eye
//!   within the near plane, under a skyless clear, a sky gradient and fog, with
//!   glass and text before and beyond it.
//! - `it_shows_only_what_lies_beyond`: probes: the other frame's scene and
//!   background inside the opening, this one's outside it; what stands in front
//!   covers it, what is behind it here and before it there is not seen; from
//!   behind there is no opening.
//! - `it_shows_in_a_wall_without_a_hole`: over a face in its own plane.
//! - `nothing_before_it_shows_to_an_eye_beside_it`: nor aslant from within the
//!   near plane.
//! - `its_cells_are_all_drawn`: the eye may stand in one of them by accident.
//! - `nearer_openings_cover_farther_ones`, in either order.
//! - `openings_show_through_openings`: what each shows stays inside every
//!   opening it is seen through, behind what stands in the frames between.
//! - `an_eye_through_it_is_in_the_other_frame`: a stereo eye past the opening
//!   sees the other frame, and this one back through it.
//! - `either_frame_draws_the_same_from_the_head`: `portals_from`, with the
//!   camera outside, gives one picture just before and just after the switch.
//! - `elsewhere_looks_as_it_would_here`: a frame moved and turned away, seen
//!   through `Frame.withPortalTo`, gives the picture `withPortal` gives of it in
//!   place: near and far, lit and fogged, through a second one, and to an eye
//!   that has gone through.
//! - `terrain_elsewhere_is_as_detailed_as_here`: terrain through `withPortalTo`
//!   draws the patches, and the picture, that it draws in place, for each eye of
//!   a stereo pair.
//!
//! Self-skipping like `fog_sky` (needs a GL display; GLFW on the main thread,
//! so `harness = false`):
//!
//! ```sh
//! cargo test -p functor-runtime-desktop --test portal -- --ignored --nocapture
//! ```

use std::sync::Arc;

use functor_runtime_common::asset::AssetCache;
use functor_runtime_common::cells::{Cell, Cells, CellsData, Plane};
use functor_runtime_common::math::Angle;
use functor_runtime_common::portal::Opening;
use functor_runtime_common::text_layout::TextLayout;
use functor_runtime_common::shadow::ShadowMap;
use functor_runtime_common::{
    render_frame, render_frame_with_projection, Camera, CellsNode, DebugRenderMode, Fog, Frame, FrameTime, MaterialDescription, Scene3D,
    SceneContext, SceneObject, TerrainDescription, Viewport,
};
use glow::HasContext;

const SIZE: u32 = 256;
const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const PINK: [u8; 3] = [255, 0, 255];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255, 255, 255];
const BLACK: [u8; 3] = [0, 0, 0];

fn main() {
    if !std::env::args().any(|arg| arg == "--ignored" || arg == "--include-ignored") {
        println!("portal: skipped (needs a GL display; pass `-- --ignored` to run)");
        return;
    }
    let (gl, _window, _glfw) = gl_context();
    let gl = Gl::new(&gl);
    onto_the_same_frame_it_is_invisible(&gl);
    println!("test onto_the_same_frame_it_is_invisible ... ok");
    it_shows_only_what_lies_beyond(&gl);
    println!("test it_shows_only_what_lies_beyond ... ok");
    it_shows_in_a_wall_without_a_hole(&gl);
    println!("test it_shows_in_a_wall_without_a_hole ... ok");
    nothing_before_it_shows_to_an_eye_beside_it(&gl);
    println!("test nothing_before_it_shows_to_an_eye_beside_it ... ok");
    its_cells_are_all_drawn(&gl);
    println!("test its_cells_are_all_drawn ... ok");
    nearer_openings_cover_farther_ones(&gl);
    println!("test nearer_openings_cover_farther_ones ... ok");
    openings_show_through_openings(&gl);
    println!("test openings_show_through_openings ... ok");
    an_eye_through_it_is_in_the_other_frame(&gl);
    println!("test an_eye_through_it_is_in_the_other_frame ... ok");
    either_frame_draws_the_same_from_the_head(&gl);
    println!("test either_frame_draws_the_same_from_the_head ... ok");
    elsewhere_looks_as_it_would_here(&gl);
    println!("test elsewhere_looks_as_it_would_here ... ok");
    terrain_elsewhere_is_as_detailed_as_here(&gl);
    println!("test terrain_elsewhere_is_as_detailed_as_here ... ok");
}

fn gl_context() -> (glow::Context, glfw::PWindow, glfw::Glfw) {
    use glfw::Context as _;
    let mut glfw = glfw::init(glfw::fail_on_errors).expect("init GLFW");
    glfw.window_hint(glfw::WindowHint::ContextVersion(4, 1));
    glfw.window_hint(glfw::WindowHint::OpenGlProfile(
        glfw::OpenGlProfileHint::Core,
    ));
    glfw.window_hint(glfw::WindowHint::OpenGlForwardCompat(true));
    glfw.window_hint(glfw::WindowHint::Visible(false));
    let (mut window, _events) = glfw
        .create_window(64, 64, "portal-test", glfw::WindowMode::Windowed)
        .expect("create hidden GLFW window");
    window.make_current();
    let gl =
        unsafe { glow::Context::from_loader_function(|s| window.get_proc_address(s) as *const _) };
    (gl, window, glfw)
}

struct Gl<'a> {
    gl: &'a glow::Context,
    context: SceneContext,
    shadow_map: ShadowMap,
}

type Pixels = Vec<u8>;

impl Gl<'_> {
    fn new(gl: &glow::Context) -> Gl<'_> {
        unsafe {
            let color = gl.create_texture().expect("texture");
            gl.bind_texture(glow::TEXTURE_2D, Some(color));
            gl.tex_storage_2d(
                glow::TEXTURE_2D,
                1,
                glow::RGBA8,
                SIZE as i32,
                SIZE as i32,
            );
            let depth = gl.create_renderbuffer().expect("renderbuffer");
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth));
            gl.renderbuffer_storage(
                glow::RENDERBUFFER,
                glow::DEPTH24_STENCIL8,
                SIZE as i32,
                SIZE as i32,
            );
            let fbo = gl.create_framebuffer().expect("fbo");
            let shadow_map = ShadowMap::new(gl, 16);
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
                glow::DEPTH_STENCIL_ATTACHMENT,
                glow::RENDERBUFFER,
                Some(depth),
            );
            assert_eq!(
                gl.check_framebuffer_status(glow::FRAMEBUFFER),
                glow::FRAMEBUFFER_COMPLETE
            );
            gl.enable(glow::DEPTH_TEST);
            Gl {
                gl,
                context: SceneContext::new(),
                shadow_map,
            }
        }
    }

    /// `frame` from `camera` (an eye that may have left the frame's own).
    fn draw(&self, frame: &Frame, camera: &Camera) -> Pixels {
        render_frame(
            self.gl,
            "#version 410",
            Arc::new(AssetCache::new()),
            &self.context,
            &self.shadow_map,
            frame,
            camera,
            FrameTime { tts: 0.0, dts: 0.0 },
            Viewport::new(SIZE, SIZE),
            DebugRenderMode::Default,
        );
        self.pixels()
    }

    fn pixels(&self) -> Pixels {
        let mut pixels = vec![0u8; (SIZE * SIZE * 4) as usize];
        unsafe {
            self.gl.read_pixels(
                0,
                0,
                SIZE as i32,
                SIZE as i32,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut pixels)),
            );
            assert_eq!(self.gl.get_error(), glow::NO_ERROR);
            assert!(!self.gl.is_enabled(glow::STENCIL_TEST));
        }
        pixels
    }
}

/// The pixel at (x, y), each -1..1 from the middle, up and right positive.
fn at(pixels: &[u8], x: f32, y: f32) -> [u8; 3] {
    let index = |c: f32| (((c + 1.0) / 2.0 * SIZE as f32) as usize).min(SIZE as usize - 1);
    let i = (index(y) * SIZE as usize + index(x)) * 4;
    [pixels[i], pixels[i + 1], pixels[i + 2]]
}

fn differing(a: &[u8], b: &[u8]) -> usize {
    a.chunks(4)
        .zip(b.chunks(4))
        .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 1))
        .count()
}

fn camera(eye: [f32; 3], target: [f32; 3]) -> Camera {
    Camera::look_at(eye, target, [0.0, 1.0, 0.0], Angle::from_degrees(60.0))
}

fn cube(color: [u8; 3], at: [f32; 3], size: [f32; 3]) -> Scene3D {
    let [r, g, b] = color.map(|c| f32::from(c) / 255.0);
    let xform = cgmath::Matrix4::from_translation(at.into())
        * cgmath::Matrix4::from_nonuniform_scale(size[0], size[1], size[2]);
    Scene3D {
        obj: SceneObject::Material(
            MaterialDescription::emissive(r, g, b, 1.0),
            vec![Scene3D::cube().transform(xform)],
        ),
        xform: cgmath::Matrix4::from_scale(1.0),
    }
}

fn glass(scene: Scene3D) -> Scene3D {
    Scene3D {
        obj: SceneObject::Opacity(0.5, vec![scene]),
        xform: cgmath::Matrix4::from_scale(1.0),
    }
}

fn label(at: [f32; 3]) -> Scene3D {
    Scene3D::text("way through", TextLayout::LABEL)
        .transform(cgmath::Matrix4::from_translation(at.into()) * cgmath::Matrix4::from_scale(0.3))
}

fn frame(camera: &Camera, background: [u8; 3], scene: Vec<Scene3D>) -> Frame {
    let mut frame = Frame::new(
        camera.clone(),
        Scene3D {
            obj: SceneObject::Group(scene),
            xform: cgmath::Matrix4::from_scale(1.0),
        },
    );
    frame.clear_color = Some(background.map(|c| f32::from(c) / 255.0));
    frame
}

/// A 2 × 2 opening facing +Z about (x, 0, z).
fn opening(x: f32, z: f32) -> Opening {
    Opening::new(vec![
        [x - 1.0, -1.0, z],
        [x + 1.0, -1.0, z],
        [x + 1.0, 1.0, z],
        [x - 1.0, 1.0, z],
    ])
    .expect("a square")
}

fn onto_the_same_frame_it_is_invisible(gl: &Gl) {
    // Things near, straddling and far beyond the opening, within the camera's
    // far plane (the clipped projection reaches past it).
    let scene = vec![
        cube(RED, [0.6, -0.4, -1.5], [0.5, 0.5, 0.5]),
        cube(GREEN, [-0.9, 0.2, 0.0], [0.4, 0.4, 0.4]),
        cube(BLUE, [0.3, 0.9, 1.0], [0.3, 0.3, 0.3]),
        cube(BLUE, [-15.0, 5.0, -60.0], [20.0, 20.0, 20.0]),
        cube(WHITE, [0.0, -1.5, -30.0], [60.0, 0.1, 80.0]),
        // What blends draws after the openings: before and beyond this one.
        glass(cube(PINK, [-0.2, 0.3, 0.8], [0.4, 0.4, 0.01])),
        glass(cube(PINK, [0.2, 0.1, -1.0], [0.4, 0.4, 0.01])),
        label([0.1, 0.0, 0.9]),
        label([-0.4, -0.3, -1.2]),
    ];
    let plain = |camera: &Camera| frame(camera, [40, 80, 120], scene.clone());
    type Sky = fn(Frame) -> Frame;
    let skies: [(&str, Sky); 3] = [
        ("clear", |frame| frame),
        ("gradient", |mut frame| {
            frame.sky_zenith = Some([0.1, 0.0, 0.4]);
            frame
        }),
        ("fog", |mut frame| {
            frame.clear_color = None;
            Frame::with_fog(frame, Fog::linear(2.0, 60.0, 0.4, 0.5, 0.6))
        }),
    ];
    for (name, sky) in skies {
        for (eye, target) in [
            ([0.0, 0.0, 4.0], [0.0, 0.0, 0.0]),
            ([3.0, 0.5, 1.0], [0.0, 0.0, -1.0]),
            ([0.1, 0.1, 0.3], [-0.5, 0.0, -3.0]),
            ([0.1, 0.1, 0.04], [0.4, 0.0, -3.0]),
            ([0.1, 0.1, 0.0002], [0.4, -0.4, -1.5]),
        ] {
            let camera = camera(eye, target);
            let without = sky(plain(&camera));
            let with = Frame::with_portal(without.clone(), opening(0.0, 0.0), without.clone());
            let different = differing(&gl.draw(&without, &camera), &gl.draw(&with, &camera));
            // Rounding along an edge or two at most.
            assert!(
                different <= 40,
                "{name} from {eye:?}: {different} pixels differ"
            );
            // And so is one seen through it, with one more through that.
            let deep = [-3.0, -1.0, 0.0].iter().fold(without.clone(), |seen, &z| {
                Frame::with_portal(without.clone(), opening(0.3, z), seen)
            });
            let different = differing(&gl.draw(&without, &camera), &gl.draw(&deep, &camera));
            assert!(
                different <= 120,
                "{name} from {eye:?}: {different} pixels differ, three deep"
            );
        }
    }
}

/// Through `opening(0, 0)`: a red cube far beyond it over blue, with a white
/// wall between it and the eye that mustn't show.
fn beyond(camera: &Camera) -> Frame {
    frame(
        camera,
        BLUE,
        vec![
            cube(RED, [0.0, 0.0, -4.0], [1.0, 1.0, 1.0]),
            cube(WHITE, [0.0, 0.0, 1.0], [9.0, 9.0, 0.1]),
        ],
    )
}

fn it_shows_only_what_lies_beyond(gl: &Gl) {
    let camera = camera([0.0, 0.0, 4.0], [0.0, 0.0, 0.0]);
    // Behind the opening here, a green wall that hides nothing through it.
    let wall = cube(GREEN, [0.0, 0.0, -0.5], [4.0, 4.0, 0.1]);
    // A post before the opening's right half.
    let post = cube(WHITE, [0.35, 0.0, 2.0], [0.1, 9.0, 0.1]);
    let near = frame(&camera, BLACK, vec![wall, post]);
    let both = Frame::with_portal(near.clone(), opening(0.0, 0.0), beyond(&camera));
    let seen = gl.draw(&both, &camera);
    assert_eq!(at(&seen, 0.0, 0.0), RED, "its scene");
    assert_eq!(at(&seen, 0.0, 0.3), BLUE, "its background");
    assert_eq!(at(&seen, -0.55, 0.0), GREEN, "this scene beside it");
    assert_eq!(at(&seen, 0.0, 0.95), BLACK, "this background");
    let through_post = 0.35 / 2.0 / (camera.fov_radians / 2.0).tan();
    assert_eq!(at(&seen, through_post, 0.3), WHITE, "a post before it");

    // Turned the other way it isn't there.
    let away = Frame::with_portal(near.clone(), opening(0.0, 0.0).reversed(), beyond(&camera));
    assert_eq!(gl.draw(&away, &camera), gl.draw(&near, &camera));
}

fn it_shows_in_a_wall_without_a_hole(gl: &Gl) {
    // The wall's face is in the opening's plane.
    let camera = camera([0.2, 0.1, 4.0], [0.2, 0.1, 0.0]);
    let wall = cube(GREEN, [0.0, 0.0, -0.5], [9.0, 9.0, 1.0]);
    let post = cube(WHITE, [0.7, 0.0, 0.1], [0.2, 9.0, 0.1]);
    let room = frame(&camera, BLACK, vec![wall, post]);
    let one = Frame::with_portal(room, opening(0.0, 0.0), frame(&camera, RED, vec![]));
    // Of two in one place the first given shows.
    let two = Frame::with_portal(one.clone(), opening(0.0, 0.0), frame(&camera, BLUE, vec![]));
    for frame in [one, two] {
        let seen = gl.draw(&frame, &camera);
        assert_eq!(at(&seen, 0.0, 0.0), RED);
        assert_eq!(at(&seen, -0.8, 0.0), GREEN, "the wall beside it");
        let post = 0.5 / 3.85 / (camera.fov_radians / 2.0).tan();
        assert_eq!(at(&seen, post, 0.0), WHITE, "a post before it");
        assert_eq!(seen.chunks(4).filter(|p| p[..3] == BLUE).count(), 0);
    }
}

fn nothing_before_it_shows_to_an_eye_beside_it(gl: &Gl) {
    // 5 cm off the opening, looking along it at a post 1-3 cm before it.
    let camera = camera([-0.9, 0.0, 0.05], [0.3, 0.0, 0.0]);
    let post = cube(WHITE, [0.0, 0.0, 0.02], [0.02, 9.0, 0.02]);
    let seen = frame(&camera, BLUE, vec![post]);
    let through = gl.draw(&seen, &camera);
    assert!(through.chunks(4).any(|p| p[..3] == WHITE), "the post is in view");
    let both = Frame::with_portal(frame(&camera, BLACK, vec![]), opening(0.0, 0.0), seen);
    let through = gl.draw(&both, &camera);
    assert!(through.chunks(4).any(|p| p[..3] == BLUE), "the opening is in view");
    assert!(!through.chunks(4).any(|p| p[..3] == WHITE), "the post shows");
}

fn its_cells_are_all_drawn(gl: &Gl) {
    // A cell about the eye and one beyond the opening, not joined.
    let camera = camera([0.0, 0.0, 4.0], [0.0, 0.0, 0.0]);
    let slab = |z0: f32, z1: f32| Cell {
        planes: [([1.0, 0.0, 0.0], 9.0), ([-1.0, 0.0, 0.0], 9.0), ([0.0, 1.0, 0.0], 9.0),
            ([0.0, -1.0, 0.0], 9.0), ([0.0, 0.0, 1.0], -z0), ([0.0, 0.0, -1.0], z1)]
        .map(|(n, d)| Plane { n, d })
        .to_vec(),
    };
    let cells = Cells::new(CellsData {
        cells: vec![slab(1.0, 9.0), slab(-9.0, -1.0)],
        ..Default::default()
    });
    let node = |obj| Scene3D { obj, xform: cgmath::Matrix4::from_scale(1.0) };
    let far = node(SceneObject::Cells(
        CellsNode::In(vec![1]),
        vec![cube(RED, [0.0, 0.0, -4.0], [1.0; 3])],
    ));
    let scene = node(SceneObject::Cells(CellsNode::Walk(Arc::new(cells.unwrap())), vec![far]));
    let seen = frame(&camera, BLUE, vec![scene]);
    assert_eq!(at(&gl.draw(&seen, &camera), 0.0, 0.0), BLUE, "walked from the eye");
    let both = Frame::with_portal(frame(&camera, BLACK, vec![]), opening(0.0, 0.0), seen);
    assert_eq!(at(&gl.draw(&both, &camera), 0.0, 0.0), RED);
}

fn nearer_openings_cover_farther_ones(gl: &Gl) {
    let camera = camera([0.0, 0.0, 6.0], [0.0, 0.0, 0.0]);
    let solid = |color| frame(&camera, color, vec![]);
    // The left half of the nearer opening is over the farther one.
    let near = (opening(1.0, 1.0), solid(RED));
    let far = (opening(0.0, 0.0), solid(GREEN));
    let of = |portals: [&(Opening, Frame); 2]| {
        portals
            .iter()
            .fold(solid(BLACK), |frame, (opening, seen)| {
                Frame::with_portal(frame, opening.clone(), seen.clone())
            })
    };
    let seen = gl.draw(&of([&near, &far]), &camera);
    assert_eq!(at(&seen, 0.1, 0.0), RED);
    assert_eq!(at(&seen, -0.1, 0.0), GREEN);
    assert_eq!(seen, gl.draw(&of([&far, &near]), &camera));

    // What is drawn through the nearer one isn't cut by the farther one's depth.
    let deep = frame(&camera, BLACK, vec![cube(BLUE, [0.0, 0.0, -80.0], [90.0, 90.0, 1.0])]);
    let seen = gl.draw(&of([&far, &(near.0, deep)]), &camera);
    assert_eq!(at(&seen, 0.1, 0.0), BLUE);
}

fn openings_show_through_openings(gl: &Gl) {
    let camera = camera([0.0, 0.0, 6.0], [0.0, 0.0, 0.0]);
    let solid = |color, scene| frame(&camera, color, scene);
    // Where `x` at depth `z` is on the screen.
    let on = |x: f32, z: f32| x / (6.0 - z) / (camera.fov_radians / 2.0).tan();
    // Through the opening at 0 a green frame; in that, 2 m on and to the
    // right, one onto red, and through that one onto blue; a post before the
    // second, and openings before the first and right on it.
    let post = cube(WHITE, [0.5, 0.0, -1.0], [0.1, 9.0, 0.1]);
    let red = Frame::with_portal(solid(RED, vec![]), opening(1.6, -4.0), solid(BLUE, vec![]));
    let middle = Frame::with_portal(solid(GREEN, vec![post]), opening(0.6, -2.0), red);
    let middle = Frame::with_portal(middle, opening(-0.8, 1.0), solid(BLUE, vec![]));
    let middle = Frame::with_portal(middle, opening(0.0, 0.0), solid(BLUE, vec![]));
    let both = Frame::with_portal(solid(BLACK, vec![]), opening(0.0, 0.0), middle.clone());
    let seen = gl.draw(&both, &camera);
    assert_eq!(at(&seen, on(0.1, -2.0), 0.0), RED, "two deep");
    assert_eq!(at(&seen, on(1.1, -4.0), 0.0), BLUE, "three deep");
    assert_eq!(at(&seen, on(0.5, -1.0), 0.0), WHITE, "a post between");
    assert_eq!(at(&seen, on(-0.8, 0.0), 0.0), GREEN, "nearer than the first: not there");
    assert_eq!(at(&seen, on(1.5, -2.0), 0.0), BLACK, "cut off by the first's edge");
    // A sibling drawn after it, nearer, covers it all; one farther doesn't.
    let near = Frame::with_portal(both.clone(), opening(0.0, 1.0), solid(BLUE, vec![]));
    assert_eq!(at(&gl.draw(&near, &camera), on(0.1, -2.0), 0.0), BLUE);
    let far = Frame::with_portal(both, opening(0.0, -1.0), solid(BLUE, vec![]));
    assert_eq!(gl.draw(&far, &camera), seen);
}

fn an_eye_through_it_is_in_the_other_frame(gl: &Gl) {
    // The body is just outside, looking along the opening's plane.
    let body = camera([0.0, 0.0, 0.03], [1.0, 0.0, 0.03]);
    let outside = frame(&body, BLACK, vec![cube(GREEN, [0.0, 0.0, 9.0], [40.0, 40.0, 1.0])]);
    let both = Frame::with_portal(outside, opening(0.0, 0.0), beyond(&body));
    // One eye through, looking on in: the other frame, all of it.
    let ahead = gl.draw(&both, &camera([0.0, 0.0, -0.02], [0.0, 0.0, -1.0]));
    assert_eq!(at(&ahead, 0.0, 0.0), RED);
    assert_eq!(at(&ahead, 0.9, 0.9), BLUE);
    // Looking back out: this frame, not the other one's white wall.
    let back = gl.draw(&both, &camera([0.0, 0.0, -0.4], [0.0, 0.0, 1.0]));
    assert_eq!(at(&back, 0.0, 0.0), GREEN);
    // Through the nearer of two, whichever was added first.
    let far = (opening(0.0, -0.01), frame(&body, WHITE, vec![]));
    let near = (opening(0.0, 0.0), beyond(&body));
    for portals in [[&near, &far], [&far, &near]] {
        let two = portals.iter().fold(frame(&body, BLACK, vec![]), |f, (o, seen)| {
            Frame::with_portal(f, o.clone(), seen.clone())
        });
        let seen = gl.draw(&two, &camera([0.0, 0.0, -0.02], [0.0, 0.0, -1.0]));
        assert_eq!(at(&seen, 0.0, 0.0), RED);
    }
    // Either side of the opening the view is the same but for the 2 mm between.
    let eye = |z: f32| camera([0.0, 0.0, z], [0.0, 0.0, -3.0]);
    let step = differing(
        &gl.draw(&both, &eye(0.001)),
        &gl.draw(&both, &eye(-0.001)),
    );
    assert!(step <= 200, "stepping through changes {step} pixels");
}

fn either_frame_draws_the_same_from_the_head(gl: &Gl) {
    // The camera is 1 m outside; the head, at the opening, is just outside or
    // just inside, and the eye 1 cm outside, looking away from it.
    let body = camera([0.0, 0.0, 1.0], [0.0, 0.0, 0.0]);
    let eye = camera([0.0, 0.0, 0.01], [0.0, 0.0, 3.0]);
    let outside = frame(&body, BLACK, vec![cube(GREEN, [0.0, 0.0, 9.0], [40.0, 40.0, 1.0])]);
    let from = |z: f32, frame: Frame| Frame::with_portals_from(frame, [0.0, 0.0, z]);
    let before = Frame::with_portal(outside.clone(), opening(0.0, 0.0), beyond(&body));
    let after = Frame::with_portal(beyond(&body), opening(0.0, 0.0).reversed(), outside);
    let seen = gl.draw(&from(0.02, before), &eye);
    assert_eq!(at(&seen, 0.0, 0.0), GREEN);
    assert_eq!(differing(&seen, &gl.draw(&from(-0.01, after.clone()), &eye)), 0);
    // The head right on it: the game has moved on, and the eye still sees back.
    assert_eq!(differing(&seen, &gl.draw(&from(0.0, after.clone()), &eye)), 0);
    // Judged from the camera, the eye would be left in the other frame.
    assert_ne!(at(&gl.draw(&after, &eye), 0.0, 0.0), GREEN);
}

fn elsewhere_looks_as_it_would_here(gl: &Gl) {
    use cgmath::{Matrix4, Transform};
    // A quarter turn and more, tipped a little, 60 m off.
    let away = Matrix4::from_translation([60.0, 7.0, -25.0].into())
        * Matrix4::from_angle_y(cgmath::Deg(110.0))
        * Matrix4::from_angle_x(cgmath::Deg(15.0));
    // And on from there: neither undoes the other.
    let on = Matrix4::from_translation([-8.0, 90.0, 40.0].into()) * Matrix4::from_angle_y(cgmath::Deg(-70.0));
    let moved = |by: Matrix4<f32>, x: f32, z: f32| {
        let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
        Opening::new(corners.map(|(dx, y)| by.transform_point([x + dx, y, z].into()).into()).to_vec()).unwrap()
    };
    // Lit, so that the light and the eye's side of a highlight move too.
    let lit = |frame: &Frame, by: Matrix4<f32>| {
        let mut frame = frame.clone();
        let ball = Scene3D {
            obj: SceneObject::Material(
                MaterialDescription::lit(0.8, 0.7, 0.6, 1.0),
                vec![Scene3D::sphere().transform(Matrix4::from_translation([-1.0, 0.3, -5.0].into()))],
            ),
            xform: Matrix4::from_scale(1.0),
        };
        let SceneObject::Group(nodes) = &mut frame.scene.obj else { unreachable!() };
        nodes.push(ball);
        frame.scene = frame.scene.transform(by);
        let lamp = by.transform_point([1.0, 2.0, -3.0].into());
        frame.lights = vec![functor_runtime_common::Light::point(lamp.x, lamp.y, lamp.z, 1.0, 1.0, 1.0, 1.0, 30.0)];
        Frame::with_fog(frame, Fog::linear(2.0, 40.0, 0.1, 0.2, 0.5))
    };
    let here = Matrix4::from_scale(1.0);
    enum Shows {
        First,
        Second,
        Third,
    }
    for (eye, target, shows) in [
        ([0.0, 0.0, 4.0], [0.0, 0.0, 0.0], Shows::Third),
        ([2.0, 0.5, 1.0], [0.0, 0.0, -1.0], Shows::Second),
        ([0.1, 0.1, 0.04], [0.4, 0.0, -3.0], Shows::Third),
        // Gone through, looking on and looking back.
        ([0.1, 0.0, -0.05], [0.0, 0.0, -4.0], Shows::Third),
        ([-1.5, 0.0, -1.2], [0.0, 0.0, 3.0], Shows::First),
    ] {
        let eye = camera(eye, target);
        let mut body = eye.clone();
        body.eye = [0.0, 0.0, 0.5];
        let street = frame(&body, BLACK, vec![cube(GREEN, [0.0, 0.0, 9.0], [40.0, 3.0, 1.0])]);
        // In the far one, a door on from it to a third, moved again.
        let last = |by: Matrix4<f32>| {
            let mut last = frame(&body, WHITE, vec![cube(PINK, [0.5, 0.0, -9.0], [1.0, 1.0, 1.0])]);
            last.scene = last.scene.transform(by);
            last
        };
        let near = Frame::with_portal(lit(&beyond(&body), here), opening(0.7, -2.0), last(here));
        let same = Frame::with_portal(street.clone(), opening(0.0, 0.0), near);
        let far = Frame::with_portal_to(lit(&beyond(&body), away), moved(away, 0.7, -2.0), moved(on, 0.7, -2.0), last(on)).unwrap();
        let elsewhere = Frame::with_portal_to(street.clone(), opening(0.0, 0.0), moved(away, 0.0, 0.0), far).unwrap();
        let (same, elsewhere) = (gl.draw(&same, &eye), gl.draw(&elsewhere, &eye));
        let different = differing(&same, &elsewhere);
        assert!(different <= 40, "from {:?}: {different} pixels differ", eye.eye);
        // What it is of: the far frame, the third through its door, the first looking back.
        assert!(differing(&gl.draw(&street, &eye), &elsewhere) > 1000, "from {:?}", eye.eye);
        let of = |color: [u8; 3]| elsewhere.chunks(4).filter(|p| p[..3] == color).count();
        match shows {
            Shows::Third => assert!(of(PINK) > 20, "from {:?}: {} pink", eye.eye, of(PINK)),
            Shows::First => assert!(of(GREEN) > 1000, "from {:?}: {} green", eye.eye, of(GREEN)),
            Shows::Second => {}
        }
    }
}

/// Terrain moved and turned away, with both eyes' frusta supplied as a headset's
/// shell does: the same patches and picture as in place, before and after the
/// eyes go through.
fn terrain_elsewhere_is_as_detailed_as_here(gl: &Gl) {
    use cgmath::{Matrix4, Transform};
    let dir = std::env::temp_dir().join(format!("functor-portal-terrain-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let height = dir.join("height.png");
    image::ImageBuffer::from_fn(257, 257, |x, y| {
        let wave = (x as f32 * 0.31).sin() * (y as f32 * 0.23).cos();
        image::Luma([((wave + 1.0) * 30000.0) as u16])
    })
    .save(&height)
    .expect("write heightmap");
    let terrain = TerrainDescription::heightmap(height.to_string_lossy().into_owned(), Vec::new(), 400.0, 400.0, 0.0, 20.0);
    let away = Matrix4::from_translation([900.0, 7.0, -300.0].into()) * Matrix4::from_angle_y(cgmath::Deg(110.0));
    let there = Opening::new(
        Vec::from(opening(0.0, 0.0)).into_iter().map(|c: [f32; 3]| away.transform_point(c.into()).into()).collect(),
    )
    .unwrap();
    let cache = Arc::new(AssetCache::new());
    let mut id = 0;
    let mut draw = |frame: &Frame, middle: &Camera, side: f32| {
        id += 1;
        let eye = |side: f32| {
            let mut eye = middle.clone();
            eye.eye[0] += side;
            eye.target[0] += side;
            eye
        };
        let projection = middle.projection_matrix(1.0);
        let both = [-0.03, 0.03].map(|side| projection * eye(side).view_matrix());
        functor_runtime_common::gpu_counters::gpu_counters().begin_terrain_frame();
        render_frame_with_projection(
            gl.gl, "#version 410", cache.clone(), &gl.context, &gl.shadow_map, frame, &eye(side), &projection,
            middle, &both, projection.y.y, SIZE as f32, id, None, FrameTime { tts: 0.0, dts: 0.0 },
            Viewport::new(SIZE, SIZE), DebugRenderMode::Default,
        );
        (gl.pixels(), functor_runtime_common::gpu_counters::gpu_counters().frame_terrain())
    };
    for (z, target) in [(1.2, -30.0), (-0.3, -30.0)] {
        let middle = camera([0.1, 0.0, z], [0.0, -4.0, target]);
        let mut body = middle.clone();
        body.eye[2] = 1.2;
        let hills = |by: Matrix4<f32>| {
            let ground = Scene3D::terrain(terrain.clone()).transform(by * Matrix4::from_translation([0.0, -25.0, 0.0].into()));
            let mut hills = frame(&body, BLUE, vec![ground]);
            hills.lights = vec![functor_runtime_common::Light::Ambient { color: [0.8, 0.8, 0.8], baked: false }];
            Frame::with_fog(hills, Fog::linear(5.0, 200.0, 0.1, 0.2, 0.5))
        };
        let street = frame(&body, BLACK, vec![]);
        let same = Frame::with_portal(street.clone(), opening(0.0, 0.0), hills(Matrix4::from_scale(1.0)));
        let elsewhere = Frame::with_portal_to(street, opening(0.0, 0.0), there.clone(), hills(away)).unwrap();
        // The heightmap decodes off this thread.
        let ready = (0..500).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(5));
            draw(&same, &middle, 0.0).1.patches > 1
        });
        assert!(ready, "the heightmap loads");
        for side in [-0.03, 0.03] {
            let (same, here) = draw(&same, &middle, side);
            let (moved, there) = draw(&elsewhere, &middle, side);
            assert_eq!(here, there, "from z {z}");
            let different = differing(&same, &moved);
            assert!(different <= 200, "from z {z}: {different} pixels differ");
            println!("  terrain from z {z}, eye {side}: {} patches, {different} pixels differ", here.patches);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
