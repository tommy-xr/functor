//! GL pins for the blend materials (`Scene.multiply` / `additive` /
//! `reflection`), through the real renderer into an RGBA32F target with no
//! sRGB epilogue, so each pixel is the exact linear value:
//!
//! - multiply is `dst × src` and additive `dst + src`, over an opaque
//!   background; a textured additive adds `color × texel`, so black texels
//!   leave the background, whatever their alpha;
//! - within a mode, swapping two overlapping panes' order gives identical
//!   pixels, and the nearer pane writes no depth (the farther one still
//!   composes); an opaque wall in front hides a pane;
//! - reflection adds `color × sky × fresnel`, at 0° and 80° to the pane;
//! - hardware-instanced panes match plain ones;
//! - a fully fogged pane leaves the background untouched;
//! - `Scene.text` keeps the colour and facing around it through the blend
//!   and `Scene.opacity` passes, and none leaks into the next frame;
//! - `Frame.withCloseUp` covers the world with what is nearer than the near
//!   plane, in its own order, and leaves the depth right for `render_over`.
//!
//! Self-skipping like `fog_sky` (needs a GL display; GLFW on the main
//! thread, so `harness = false`):
//!
//! ```sh
//! cargo test -p functor-runtime-desktop --test blend_modes -- --ignored --nocapture
//! ```

use std::sync::Arc;

use cgmath::{vec4, Deg, Matrix4};
use functor_runtime_common::asset::AssetCache;
use functor_runtime_common::color_space::srgb_to_linear3;
use functor_runtime_common::gpu_counters::gpu_counters;
use functor_runtime_common::math::Angle;
use functor_runtime_common::shadow::ShadowMap;
use functor_runtime_common::text_layout::TextLayout;
use functor_runtime_common::texture::{ColorSpace, PixelData, PixelEncoding};
use functor_runtime_common::{
    render_frame, render_over, Camera, DebugRenderMode, Fog, Frame, FrameTime, InstanceData,
    MaterialDescription, OutputColorspace, Scene3D, SceneContext, SceneObject, TextureDescription, Viewport,
};
use glow::HasContext;

fn main() {
    if !std::env::args().any(|arg| arg == "--ignored" || arg == "--include-ignored") {
        println!("blend_modes: skipped (needs a GL display; pass `-- --ignored` to run)");
        return;
    }
    let (gl, _window, _glfw) = gl_context();
    let h = Harness::new(&gl);
    multiply_and_additive_compose_onto_the_background(&h);
    println!("test multiply_and_additive_compose_onto_the_background ... ok");
    textured_additive_adds_the_texel(&h);
    println!("test textured_additive_adds_the_texel ... ok");
    order_within_a_mode_does_not_matter(&h);
    println!("test order_within_a_mode_does_not_matter ... ok");
    reflection_follows_the_fresnel_term(&h);
    println!("test reflection_follows_the_fresnel_term ... ok");
    instanced_panes_match_plain_ones(&h);
    println!("test instanced_panes_match_plain_ones ... ok");
    a_tint_fades_a_textured_additive(&h);
    println!("test a_tint_fades_a_textured_additive ... ok");
    textured_additive_copies_share_one_instanced_draw(&h);
    println!("test textured_additive_copies_share_one_instanced_draw ... ok");
    a_fully_fogged_pane_leaves_the_background(&h);
    println!("test a_fully_fogged_pane_leaves_the_background ... ok");
    nesting_matches_the_stamp(&h);
    println!("test nesting_matches_the_stamp ... ok");
    text_keeps_the_state_around_it(&h);
    println!("test text_keeps_the_state_around_it ... ok");
    a_close_up_draws_before_the_near_plane(&h);
    println!("test a_close_up_draws_before_the_near_plane ... ok");
}

const BACKGROUND: [f32; 3] = [0.8, 0.6, 0.4];

fn multiply_and_additive_compose_onto_the_background(h: &Harness) {
    let b = linear(BACKGROUND);
    let m = [0.5, 0.7, 0.9];
    let multiplied = h.pixel(&frame(vec![background(), plain(multiply(m), -2.0, 0.0)]));
    assert_near(multiplied, mul(b, linear(m)), "multiply");
    let a = [0.1, 0.2, 0.3];
    let added = h.pixel(&frame(vec![background(), plain(additive(a), -2.0, 0.0)]));
    assert_near(added, add(b, linear(a)), "additive");
    // Both on one pane: multiply first, whatever the scene order.
    let both = h.pixel(&frame(vec![
        background(),
        plain(additive(a), -2.0, 0.0),
        plain(multiply(m), -2.0, 0.0),
    ]));
    assert_near(both, add(mul(b, linear(m)), linear(a)), "multiply then additive");
    // An opaque wall in front hides a pane: depth testing is on.
    let hidden = h.pixel(&frame(vec![
        background(),
        plain(multiply(m), -5.0, 0.0),
        wall(-3.0),
    ]));
    assert_eq!(hidden, h.pixel(&frame(vec![background(), wall(-3.0)])), "pane behind a wall");
}

fn textured_additive_adds_the_texel(h: &Harness) {
    let b = linear(BACKGROUND);
    let tint = [0.5, 0.7, 0.9];
    let pane = |rgba| frame(vec![background(), plain(additive_texture(tint, rgba), -2.0, 0.0)]);
    let texel = linear([102.0 / 255.0, 51.0 / 255.0, 153.0 / 255.0]);
    let want = add(b, mul(linear(tint), texel));
    // Alpha is ignored: opaque and clear texels add the same light.
    for alpha in [255, 0] {
        let got = h.pixel(&pane([102, 51, 153, alpha]));
        assert_near(got, want, &format!("textured additive, alpha {alpha}"));
    }
    let bare = h.pixel(&frame(vec![background()]));
    assert_eq!(h.pixel(&pane([0, 0, 0, 255])), bare, "a black texel adds nothing");
}

fn order_within_a_mode_does_not_matter(h: &Harness) {
    // A white (multiply) or black (additive) background keeps one rounding,
    // so the swapped order is bit-identical. The panes sit at two depths: the
    // farther one composing behind the nearer shows no depth was written.
    for (name, back, near, far) in [
        ("multiply", [1.0; 3], multiply([0.5, 0.7, 0.9]), multiply([0.3, 0.6, 0.8])),
        ("additive", [0.0; 3], additive([0.1, 0.2, 0.3]), additive([0.25, 0.05, 0.15])),
        (
            "additive texture",
            [0.0; 3],
            additive_texture([0.5; 3], [102, 51, 153, 255]),
            additive_texture([0.7; 3], [51, 153, 102, 255]),
        ),
    ] {
        let behind = || colored_background(back);
        let one = h.pixel(&frame(vec![
            behind(),
            plain(near.clone(), -2.0, 0.0),
            plain(far.clone(), -4.0, 0.0),
        ]));
        let other = h.pixel(&frame(vec![
            behind(),
            plain(far.clone(), -4.0, 0.0),
            plain(near.clone(), -2.0, 0.0),
        ]));
        assert_eq!(one, other, "{name}: swapped order");
        let single = h.pixel(&frame(vec![behind(), plain(near.clone(), -2.0, 0.0)]));
        assert_ne!(one, single, "{name}: the farther pane composed");
    }
}

fn reflection_follows_the_fresnel_term(h: &Harness) {
    let b = linear(BACKGROUND);
    let sky = [0.6, 0.7, 0.8];
    let tint = [1.0, 0.9, 0.8];
    let base = 0.04;
    for degrees in [0.0f32, 80.0] {
        let pane = plain(reflection(tint, base), -2.0, degrees);
        let got = h.pixel(&Frame::with_clear_color(
            frame(vec![background(), pane]),
            sky[0],
            sky[1],
            sky[2],
        ));
        // The centre pixel's ray meets the pane's centre, along -z.
        let nv = degrees.to_radians().cos();
        let f = base + (1.0 - base) * (1.0 - nv).powi(5);
        let want = add(b, mul(linear(tint), linear(sky)).map(|c| c * f));
        assert_near(got, want, &format!("reflection at {degrees}°"));
    }
}

fn instanced_panes_match_plain_ones(h: &Harness) {
    for (name, material) in [
        ("multiply", multiply([0.5, 0.7, 0.9])),
        ("additive", additive([0.1, 0.2, 0.3])),
        ("additive texture", additive_texture([0.5, 0.7, 0.9], [102, 51, 153, 255])),
        ("reflection", reflection([1.0, 1.0, 1.0], 0.3)),
    ] {
        let plain_pixel = h.pixel(&frame(vec![background(), plain(material.clone(), -2.0, 30.0)]));
        let instanced = Scene3D::instanced(
            with(material, Scene3D::quad()),
            vec![InstanceData::at([0.0, 0.0, -2.0])
                .rotated(cgmath::Quaternion::from(cgmath::Euler::new(
                    Deg(0.0),
                    Deg(30.0),
                    Deg(0.0),
                )))
                .scaled(4.0)],
        );
        let instanced_pixel = h.pixel(&frame(vec![background(), instanced]));
        assert_near(instanced_pixel, plain_pixel, &format!("{name}: instanced vs plain"));
    }
}

fn a_tint_fades_a_textured_additive(h: &Harness) {
    let texel = [102, 51, 153, 255];
    let faded = |k: f32| {
        let pane = with(additive_texture([1.0; 3], texel), Scene3D::quad());
        let copy = InstanceData::at([0.0, 0.0, -2.0]).scaled(4.0).tinted([k; 3]);
        h.pixel(&frame(vec![background(), Scene3D::instanced(pane, vec![copy])]))
    };
    let darker = h.pixel(&frame(vec![background(), plain(additive_texture([0.5; 3], texel), -2.0, 0.0)]));
    assert_near(faded(0.5), darker, "tinted copy vs darker colour");
    assert_eq!(faded(0.0), h.pixel(&frame(vec![background()])), "faded out");
}

fn textured_additive_copies_share_one_instanced_draw(h: &Harness) {
    let depths = [-2.0, -3.0, -4.0];
    let material = additive_texture([0.5, 0.7, 0.9], [102, 51, 153, 255]);
    let mut panes = vec![background()];
    panes.extend(depths.map(|z| plain(material.clone(), z, 0.0)));
    let want = h.pixel(&frame(panes));
    let copies = depths.map(|z| InstanceData::at([0.0, 0.0, z]).scaled(4.0));
    let instanced = Scene3D::instanced(with(material, Scene3D::quad()), copies.to_vec());
    let got = h.pixel(&frame(vec![background(), instanced]));
    // Only the hardware path uploads an instance buffer; it then draws once.
    assert_eq!(gpu_counters().frame_instance_uploads().count, 1, "hardware-instanced");
    assert_near(got, want, "three copies vs three panes");
}

fn a_fully_fogged_pane_leaves_the_background(h: &Harness) {
    let fogged = |items: Vec<Scene3D>| {
        let mut frame = frame(items);
        frame.fog = Some(Fog::linear(1.0, 5.0, 0.3, 0.4, 0.5));
        frame
    };
    let bare = h.pixel(&fogged(vec![background()]));
    for (name, material) in [
        ("multiply", multiply([0.2, 0.2, 0.2])),
        ("additive", additive([0.5, 0.5, 0.5])),
        ("additive texture", additive_texture([1.0; 3], [128, 128, 128, 255])),
        ("reflection", reflection([1.0, 1.0, 1.0], 1.0)),
    ] {
        let got = h.pixel(&fogged(vec![background(), plain(material.clone(), -6.0, 0.0)]));
        assert_eq!(got, bare, "{name}: fully fogged");
        // Inside the fog it shows.
        let near = h.pixel(&fogged(vec![background(), plain(material, -2.0, 0.0)]));
        assert_ne!(near, bare, "{name}: inside the fog");
    }
}

fn nesting_matches_the_stamp(h: &Harness) {
    // An instanced additive pane inside a multiply material takes the
    // multiply pass, as the same pane drawn plainly does.
    let pane = || with(additive([0.5, 0.7, 0.9]), Scene3D::quad());
    let at = InstanceData::at([0.0, 0.0, -2.0]).scaled(4.0);
    let nested = |inner: Scene3D| frame(vec![background(), with(multiply([1.0; 3]), inner)]);
    let plain_pixel = h.pixel(&nested(Scene3D {
        obj: SceneObject::Group(vec![pane()]),
        xform: Matrix4::from_translation(cgmath::vec3(0.0, 0.0, -2.0)) * Matrix4::from_scale(4.0),
    }));
    let instanced_pixel = h.pixel(&nested(Scene3D::instanced(pane(), vec![at.clone()])));
    assert_near(instanced_pixel, plain_pixel, "nested: instanced vs plain");
    assert_near(plain_pixel, mul(linear(BACKGROUND), linear([0.5, 0.7, 0.9])), "nested: multiplied");
    // Under `Scene.opacity` a blend material draws nothing, inside an
    // expanded (two-leaf) template too.
    let translucent = Scene3D {
        obj: SceneObject::Opacity(0.5, vec![pane()]),
        xform: Matrix4::from_scale(1.0),
    };
    let template = Scene3D {
        obj: SceneObject::Group(vec![
            translucent,
            Scene3D {
                obj: SceneObject::Group(vec![pane()]),
                xform: Matrix4::from_translation(cgmath::vec3(9.0, 0.0, 0.0)),
            },
        ]),
        xform: Matrix4::from_scale(1.0),
    };
    let expanded = h.pixel(&frame(vec![background(), Scene3D::instanced(template, vec![at])]));
    assert_eq!(expanded, h.pixel(&frame(vec![background()])), "under Scene.opacity");
    // `Scene.opacity` inside a blend material draws nothing either.
    let inside = with(
        additive([0.5, 0.7, 0.9]),
        Scene3D {
            obj: SceneObject::Opacity(0.5, vec![Scene3D::quad()]),
            xform: Matrix4::from_translation(cgmath::vec3(0.0, 0.0, -2.0)) * Matrix4::from_scale(4.0),
        },
    );
    assert_eq!(h.pixel(&frame(vec![background(), inside])), h.pixel(&frame(vec![background()])), "opacity inside");
}

fn text_keeps_the_state_around_it(h: &Harness) {
    let solid = |rgb: [f32; 3]| {
        let quad = plain(MaterialDescription::emissive(rgb[0], rgb[1], rgb[2], 1.0), -2.0, 0.0);
        h.pixel(&frame(vec![quad]))
    };
    let (white, red, green) = (solid([1.0; 3]), solid([1.0, 0.0, 0.0]), solid([0.0, 1.0, 0.0]));
    // An earlier frame's `Scene.opacity` colour does not tint root text.
    let offscreen =
        Scene3D::cube().transform(Matrix4::from_translation(cgmath::vec3(50.0, 0.0, -2.0)));
    let tinted_opacity = with(
        color([1.0, 0.0, 0.0]),
        Scene3D {
            obj: SceneObject::Opacity(0.5, vec![offscreen]),
            xform: Matrix4::from_scale(1.0),
        },
    );
    let scene = frame(vec![background(), tinted_opacity, bar(0.0)]);
    assert_near(h.pixel(&scene), white, "root text, first frame");
    assert_near(h.pixel(&scene), white, "root text, next frame");
    // Inside a blend material, the colour around that material.
    let blended = with(color([1.0, 0.0, 0.0]), with(additive([0.0; 3]), bar(0.0)));
    assert_near(h.pixel(&frame(vec![background(), blended])), red, "text in a blend material");
    // `Scene.facing` reaches text the blend and opacity passes draw: edge-on
    // (turned 90°) text faces the camera again.
    let facing_blend = with(color([0.0, 1.0, 0.0]), with(additive([0.0; 3]), bar(90.0))).facing();
    assert_near(h.pixel(&frame(vec![background(), facing_blend])), green, "facing, blend pass");
    let facing_opacity = Scene3D {
        obj: SceneObject::Opacity(0.5, vec![with(color([0.0, 1.0, 0.0]), bar(90.0))]),
        xform: Matrix4::from_scale(1.0),
    }
    .facing();
    assert_near(h.pixel(&frame(vec![background(), facing_opacity])), green, "facing, opacity pass");
    // Without it, edge-on text leaves the background.
    let edge_on = with(color([0.0, 1.0, 0.0]), bar(90.0));
    let bare = h.pixel(&frame(vec![background()]));
    assert_eq!(h.pixel(&frame(vec![background(), edge_on])), bare, "edge-on");
}

// ---- Scenes ---------------------------------------------------------------

fn a_close_up_draws_before_the_near_plane(h: &Harness) {
    let (red, blue) = ([0.9, 0.1, 0.2], [0.1, 0.2, 0.9]);
    let solid = |c: [f32; 3], z| plain(MaterialDescription::emissive(c[0], c[1], c[2], 1.0), z, 0.0);
    let group = |items: Vec<Scene3D>| Scene3D { obj: SceneObject::Group(items), xform: Matrix4::from_scale(1.0) };
    // The world, and what is held: in the frame's scene and again close up.
    let held = |items: Vec<Scene3D>| {
        let near = group(items);
        Frame::with_close_up(frame(vec![wall(-3.0), near.clone()]), 0.01, near)
    };
    let bare = h.pixel(&frame(vec![wall(-3.0)]));
    assert_eq!(h.pixel(&frame(vec![wall(-3.0), solid(red, -0.05)])), bare, "cut off by the near plane");
    assert_near(h.pixel(&held(vec![solid(red, -0.05)])), linear(red), "close up");
    assert_near(h.pixel(&held(vec![solid(blue, -0.03), solid(red, -0.05)])), linear(blue), "nearest first");
    assert_near(h.pixel(&held(vec![solid(red, -0.05), solid(blue, -0.03)])), linear(blue), "nearest last");
    assert_near(h.pixel(&held(vec![solid(red, -0.05), solid(blue, -0.5)])), linear(red), "over the rest of it");
    // Even a wall touching the near plane stays behind the slice.
    let touching = Frame::with_close_up(frame(vec![solid(blue, -0.10001)]), 0.01, solid(red, -0.09));
    assert_near(h.pixel(&touching), linear(red), "over what all but touches the near plane");
    assert_eq!(h.pixel(&held(vec![solid(red, -0.005)])), bare, "nearer than its own near plane");
    // Only the slice is drawn again: what is beyond it stays behind the wall.
    assert_eq!(h.pixel(&held(vec![solid(red, -5.0)])), bare, "beyond the slice");
    let sheer = Scene3D { obj: SceneObject::Opacity(0.5, vec![solid(red, -0.05)]), xform: Matrix4::from_scale(1.0) };
    let mixed = add(mul(linear(red), [0.5; 3]), mul(bare, [0.5; 3]));
    assert_near(h.pixel(&held(vec![sheer])), mixed, "half see-through");

    let glow = [0.1, 0.2, 0.3];
    let lit = h.pixel(&held(vec![solid(red, -0.05), plain(additive(glow), -0.03, 0.0)]));
    assert_near(lit, add(linear(red), linear(glow)), "additive before what is held");

    let against_wall = |item| Frame::with_close_up(frame(vec![solid(blue, -0.1002)]), 0.01, item);
    let half = Scene3D { obj: SceneObject::Opacity(0.5, vec![solid(red, -0.05)]), xform: Matrix4::from_scale(1.0) };
    assert_near(h.pixel(&against_wall(half)), mul(add(linear(red), linear(blue)), [0.5; 3]), "opacity before a near wall");
    assert_near(h.pixel(&against_wall(plain(additive(glow), -0.05, 0.0))), add(linear(blue), linear(glow)), "additive before a near wall");
    for z in [-0.05, -0.5] {
        let drawn = held(vec![solid(red, z)]);
        h.pixel(&drawn);
        let hit = functor_runtime_common::pick::read_with_close_up(
            h.gl, &drawn.camera, Viewport::new(1, 1), [0.5, 0.5], drawn.close_up.as_deref(),
        ).unwrap().unwrap();
        assert!((hit.position[2] - z).abs() < 1e-4, "pick at {z}: {:?}", hit.position);
    }

    // A real-room portal draws before the world. Its near-clipped mask
    // must still be behind a close-up.
    let opening = functor_runtime_common::portal::Opening::new(vec![
        [-0.5, -0.5, -0.08], [0.5, -0.5, -0.08], [0.5, 0.5, -0.08], [-0.5, 0.5, -0.08],
    ]).unwrap();
    let room = Frame::with_passthrough(held(vec![solid(red, -0.05)]));
    let portal = Frame::with_portal(room, opening, frame(vec![solid(blue, -1.0)]));
    assert_near(h.pixel(&portal), linear(red), "close up over a room portal");

    // What a shell adds is still hidden by the wall, and by what is held.
    let over = |drawn: &Frame, z| {
        h.pixel(drawn);
        h.over(drawn, &frame(vec![solid(blue, z)]))
    };
    assert_near(over(&held(vec![solid(red, -0.05)]), -0.1002), linear(red), "over: touching near plane");
    assert_eq!(over(&held(vec![]), -5.0), bare, "over: behind the wall");
    assert_near(over(&held(vec![]), -2.0), linear(blue), "over: before the wall");
    assert_near(over(&held(vec![solid(red, -0.05)]), -0.2), linear(red), "over: behind what is held");
}

fn color(rgb: [f32; 3]) -> MaterialDescription {
    MaterialDescription::Color(vec4(rgb[0], rgb[1], rgb[2], 1.0))
}

/// A `|` label whose stroke covers the centre pixel, at depth 2, turned
/// `degrees` about y.
fn bar(degrees: f32) -> Scene3D {
    Scene3D::text("|", TextLayout::LABEL).transform(
        Matrix4::from_translation(cgmath::vec3(0.0, 0.0, -2.0))
            * Matrix4::from_angle_y(Deg(degrees))
            * Matrix4::from_scale(20.0),
    )
}

fn multiply(rgb: [f32; 3]) -> MaterialDescription {
    MaterialDescription::Multiply {
        color: vec4(rgb[0], rgb[1], rgb[2], 1.0),
        texture: None,
    }
}

fn additive(rgb: [f32; 3]) -> MaterialDescription {
    MaterialDescription::Additive {
        color: vec4(rgb[0], rgb[1], rgb[2], 1.0),
        fresnel: None,
        texture: None,
    }
}

/// An additive whose texture is the one sRGB texel `rgba`.
fn additive_texture(rgb: [f32; 3], rgba: [u8; 4]) -> MaterialDescription {
    let pixels = PixelData::new(1, 1, PixelEncoding::Rgba8, ColorSpace::Srgb, &rgba).unwrap();
    MaterialDescription::Additive {
        color: vec4(rgb[0], rgb[1], rgb[2], 1.0),
        fresnel: None,
        texture: Some(TextureDescription::Data(Arc::new(pixels))),
    }
}

fn reflection(rgb: [f32; 3], base: f32) -> MaterialDescription {
    MaterialDescription::Additive {
        color: vec4(rgb[0], rgb[1], rgb[2], 1.0),
        fresnel: Some(base),
        texture: None,
    }
}

fn with(material: MaterialDescription, child: Scene3D) -> Scene3D {
    Scene3D {
        obj: SceneObject::Material(material, vec![child]),
        xform: Matrix4::from_scale(1.0),
    }
}

/// A 4 m quad facing +z at depth `z`, turned `degrees` about y.
fn plain(material: MaterialDescription, z: f32, degrees: f32) -> Scene3D {
    with(
        material,
        Scene3D::quad().transform(
            Matrix4::from_translation(cgmath::vec3(0.0, 0.0, z))
                * Matrix4::from_angle_y(Deg(degrees))
                * Matrix4::from_scale(4.0),
        ),
    )
}

fn colored_background(rgb: [f32; 3]) -> Scene3D {
    plain(MaterialDescription::emissive(rgb[0], rgb[1], rgb[2], 1.0), -10.0, 0.0)
}

fn background() -> Scene3D {
    colored_background(BACKGROUND)
}

fn wall(z: f32) -> Scene3D {
    plain(MaterialDescription::emissive(0.1, 0.9, 0.2, 1.0), z, 0.0)
}

/// Looking down -z from the origin.
fn frame(items: Vec<Scene3D>) -> Frame {
    let camera = Camera::look_at(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, -1.0],
        [0.0, 1.0, 0.0],
        Angle::from_degrees(10.0),
    );
    Frame::new(
        camera,
        Scene3D {
            obj: SceneObject::Group(items),
            xform: Matrix4::from_scale(1.0),
        },
    )
}

// ---- Values ---------------------------------------------------------------

fn linear(c: [f32; 3]) -> [f32; 3] {
    srgb_to_linear3(c)
}

fn mul(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn assert_near(got: [f32; 3], want: [f32; 3], what: &str) {
    for i in 0..3 {
        assert!(
            (got[i] - want[i]).abs() < 1e-4,
            "{what}: got {got:?}, want {want:?}"
        );
    }
}

// ---- GL -------------------------------------------------------------------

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
        .create_window(64, 64, "blend-modes-test", glfw::WindowMode::Windowed)
        .expect("create hidden GLFW window");
    window.make_current();
    let gl =
        unsafe { glow::Context::from_loader_function(|s| window.get_proc_address(s) as *const _) };
    (gl, window, glfw)
}

/// A 1×1 RGBA32F colour + depth target and a scene context that writes the
/// shaded linear value (no epilogue encode).
struct Harness<'a> {
    gl: &'a glow::Context,
    fbo: glow::Framebuffer,
    context: SceneContext,
}

impl<'a> Harness<'a> {
    fn new(gl: &'a glow::Context) -> Self {
        let fbo = unsafe {
            let color = gl.create_texture().expect("texture");
            gl.bind_texture(glow::TEXTURE_2D, Some(color));
            gl.tex_storage_2d(glow::TEXTURE_2D, 1, glow::RGBA32F, 1, 1);
            let depth = gl.create_renderbuffer().expect("renderbuffer");
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth));
            gl.renderbuffer_storage(glow::RENDERBUFFER, glow::DEPTH24_STENCIL8, 1, 1);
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
                glow::DEPTH_STENCIL_ATTACHMENT,
                glow::RENDERBUFFER,
                Some(depth),
            );
            assert_eq!(
                gl.check_framebuffer_status(glow::FRAMEBUFFER),
                glow::FRAMEBUFFER_COMPLETE
            );
            fbo
        };
        let context = SceneContext::new();
        context.set_output_colorspace(OutputColorspace::Srgb);
        Self { gl, fbo, context }
    }

    fn pixel(&self, frame: &Frame) -> [f32; 3] {
        let gl = self.gl;
        let shadow_map = ShadowMap::new(gl, 16);
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.fbo));
            gl.enable(glow::DEPTH_TEST);
        }
        render_frame(
            gl,
            "#version 410",
            Arc::new(AssetCache::new()),
            &self.context,
            &shadow_map,
            frame,
            &frame.camera,
            FrameTime { tts: 0.0, dts: 0.0 },
            Viewport::new(1, 1),
            DebugRenderMode::Default,
        );
        self.read()
    }

    /// `over` added to the picture `pixel` just drew.
    fn over(&self, drawn: &Frame, over: &Frame) -> [f32; 3] {
        render_over(
            self.gl,
            "#version 410",
            Arc::new(AssetCache::new()),
            &self.context,
            over,
            drawn.close_up.as_deref(),
            &over.camera,
            None,
            FrameTime { tts: 0.0, dts: 0.0 },
            Viewport::new(1, 1),
        );
        self.read()
    }

    fn read(&self) -> [f32; 3] {
        let gl = self.gl;
        let mut pixel = [0f32; 4];
        unsafe {
            gl.read_pixels(
                0,
                0,
                1,
                1,
                glow::RGBA,
                glow::FLOAT,
                glow::PixelPackData::Slice(Some(std::slice::from_raw_parts_mut(
                    pixel.as_mut_ptr() as *mut u8,
                    16,
                ))),
            );
        }
        [pixel[0], pixel[1], pixel[2]]
    }
}
