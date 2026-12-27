//! A screen point answers with the `.fun` code that drew what is there.

use std::collections::HashMap;
use std::path::Path;

use cgmath::{Matrix4, Vector4};
use functor_lang::project::{
    load_single_file_with_bundled_modules, load_with_bundled_modules, Project,
};
use functor_runtime_common::math::Angle;
use functor_runtime_common::source_pick::{pick_project, Pointer};
use functor_runtime_common::viewer::DebugCamera;
use functor_runtime_common::{Camera, Camera2D, Frame, Scene3D, SpriteLayer, TrackingPose};
use serde_json::{json, Value};

const SIZE: (f32, f32) = (800.0, 600.0);

fn example(name: &str) -> Project {
    let entry = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(name)
        .join("game.fun");
    load_with_bundled_modules(&entry, &HashMap::new(), &functor_prelude::bundled_modules())
        .unwrap_or_else(|e| panic!("{}", e.render()))
}

/// Where a world point lands on the surface.
fn on_screen(camera: &Camera, p: [f32; 3]) -> (f32, f32) {
    let clip: Matrix4<f32> = camera.projection_matrix(SIZE.0 / SIZE.1) * camera.view_matrix();
    let c = clip * Vector4::new(p[0], p[1], p[2], 1.0);
    (
        (c.x / c.w + 1.0) * 0.5 * SIZE.0,
        (1.0 - c.y / c.w) * 0.5 * SIZE.1,
    )
}

fn pick(project: &Project, at: (f32, f32)) -> Value {
    pick_seen(project, at, &DebugCamera::default())
}

fn pick_seen(project: &Project, at: (f32, f32), view: &DebugCamera) -> Value {
    let size = SIZE;
    pick_with(project, Pointer::Screen { at, size, view })
}

fn pick_with(project: &Project, pointer: Pointer) -> Value {
    let out = pick_project(project, pointer, 0.0)
        .unwrap_or_else(|e| panic!("{}", project.sources.render(e.span.start, &e.message)));
    assert_eq!(out["replay_matches"], true, "the replay drew another frame");
    out
}

/// The 1-based line of `file` holding `text`, so an edit above it moves both.
fn line_of(project: &Project, file: &str, text: &str) -> usize {
    let source = project
        .sources
        .files()
        .iter()
        .find(|f| f.path.ends_with(file))
        .expect("file");
    source
        .src
        .lines()
        .position(|line| line.contains(text))
        .expect("text")
        + 1
}

#[test]
fn primitives_name_the_expression_and_its_call_site() {
    let project = example("primitives");
    let camera = Camera::first_person(
        [0.0, 3.5, -8.0],
        Angle::from_radians(0.0),
        Angle::from_radians(-0.3),
        Angle::from_degrees(60.0),
    );

    let cube = pick(&project, on_screen(&camera, [2.2, 0.5, 0.0]));
    let hit = &cube["hit"];
    assert_eq!(hit["shape"], "cube");
    assert_eq!(hit["source"]["file"], "game.fun");
    assert_eq!(
        hit["source"]["line"],
        line_of(&project, "game.fun", "Scene.cube() |>")
    );
    assert_eq!(
        hit["source"]["code"],
        "Scene.cube() |> Scene.translate(Vec3.make(2.2, 0.5, 0.0))"
    );
    assert_eq!(hit["source"]["in"], "whiteShapes");
    assert_eq!(hit["stack"][0]["code"], "whiteShapes()");
    assert_eq!(hit["stack"][0]["in"], "draw");
    // Its colour is set past the group, so changing it changes the others.
    let lit = hit["modifiers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["call"] == "Scene.lit")
        .unwrap();
    assert_eq!(lit["shared"], true);

    // Two spheres from one helper: the call site tells them apart. At tts 0
    // marker 1 is at angle pi: x = -3.2.
    let marker = pick(&project, on_screen(&camera, [-3.2, 2.2, 0.0]));
    assert_eq!(marker["hit"]["shape"], "sphere");
    assert_eq!(marker["hit"]["source"]["in"], "marker");
    assert_eq!(
        marker["hit"]["stack"][0]["line"],
        line_of(&project, "game.fun", "marker(1.0, tts")
    );
}

#[test]
fn a_list_drawn_object_names_its_element() {
    let project = example("hello-cubes");
    let camera = Camera::look_at(
        [0.0, 3.5, -9.0],
        [0.0; 3],
        [0.0, 1.0, 0.0],
        Angle::from_degrees(45.0),
    );
    // The near half of the ring; the far half can hide behind the centre.
    for i in 1..6 {
        let (n, turn) = (i as f32, i as f32 * std::f32::consts::TAU / 12.0);
        let at = [4.0 * turn.cos(), n.sin() * 0.6, -4.0 * turn.sin()];
        let out = pick(&project, on_screen(&camera, at));
        let hit = &out["hit"];
        assert_eq!(hit["shape"], "cube", "cube {i}: {out:#}");
        assert_eq!(hit["source"]["file"], "pieces.fun");
        assert_eq!(hit["source"]["in"], "Pieces.ringCube");
        assert_eq!(
            hit["source"]["line"],
            line_of(&project, "pieces.fun", "Scene.cube()")
        );
        // Innermost first: the lambda's call, then the `List.map` running it.
        assert_eq!(hit["stack"][0]["code"], "Pieces.ringCube(model.spin, i)");
        assert_eq!(
            hit["stack"][1]["element"],
            json!({ "of": "List.map", "index": i })
        );
        assert_eq!(hit["stack"][1]["args"], json!([i.to_string()]));
    }
}

/// `scene` drawn five units in front of the camera, picked at the centre.
fn pick_centre(defs: &str, init: &str, scene: &str) -> Value {
    let src = format!(
        "{defs}\nlet init = {init}\nlet draw = (m, tts) =>\n  Frame.create(\n    \
Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), Vec3.make(0.0, 0.0, 0.0)),\n    {scene})\n"
    );
    pick(&single(&src), (SIZE.0 / 2.0, SIZE.1 / 2.0))
}

fn single(src: &str) -> Project {
    load_single_file_with_bundled_modules(
        Path::new("game.fun"),
        src,
        &functor_prelude::bundled_modules(),
    )
    .unwrap_or_else(|e| panic!("{}", e.render()))
}

/// Built once at load, so its own calls never run in `draw`.
#[test]
fn a_top_level_scene_names_its_definition_and_its_use() {
    let out = pick_centre(
        "let tree = Scene.cube() |> Scene.scale(2.0)",
        "[0.0]",
        "Scene.group(m |> List.map((x) => tree |> Scene.translate(Vec3.make(x, 0.0, 0.0))))",
    );
    let hit = &out["hit"];
    assert_eq!(hit["exact"], true);
    assert_eq!(hit["source"]["in"], "tree");
    assert_eq!(hit["source"]["line"], 1);
    assert_eq!(hit["uses"][0]["element"]["index"], 0, "{out:#}");
    assert_eq!(hit["stack"], json!([]), "built at load");
    assert_eq!(hit["modifiers"][1]["in"], "draw");
}

/// Both ran at load, outside any call, yet they are two expressions.
#[test]
fn a_top_level_scene_wrapped_by_another_keeps_its_own_source() {
    let out = pick_centre(
        "let trunk = Scene.cube() |> Scene.scale(2.0)\nlet other = 1.0\nlet tree = trunk |> Scene.scale(1.5)",
        "0.0",
        "tree",
    );
    assert_eq!(
        out["hit"]["source"]["code"],
        "Scene.cube() |> Scene.scale(2.0)"
    );
}

/// A flat transform has no inverse, but its two other axes still draw.
#[test]
fn a_flattened_shape_is_hit() {
    for shape in ["Scene.quad()", "Scene.cube()", "Scene.sphere()"] {
        let out = pick_centre(
            "",
            "0.0",
            &format!("{shape} |> Scene.scaleXYZ(4.0, 3.0, 0.0)"),
        );
        assert_eq!(out["hit"]["exact"], true, "{shape}: {out:#}");
        assert!(
            (out["hit"]["distance"].as_f64().unwrap() - 5.0).abs() < 1e-3,
            "{shape}: {out:#}"
        );
    }
}

/// However wide it is, a flat shape stays behind what is just in front of it.
#[test]
fn a_flattened_shape_gains_no_depth() {
    let out = pick_centre(
        "",
        "0.0",
        "Scene.group([Scene.cube() |> Scene.scaleXYZ(10000.0, 1.0, 0.0), Scene.quad() |> Scene.translate(Vec3.make(0.0, 0.0, -0.002))])",
    );
    assert_eq!(out["hit"]["shape"], "quad", "{out:#}");
}

/// Each copy tests the template's one set of triangles, and only those. Seen
/// along z this ridge fills the lower left half of its box.
#[test]
fn triangles_are_hit_in_every_copy() {
    for (x, y, hit) in [(-0.25, 0.25, true), (0.25, 0.75, false)] {
        let scene = format!(
            "Scene.heightmap([[0.0, 0.0], [1.0, 0.0]]) |> Scene.instanced([9.0, {}] |> List.map((x) => Instance.at(Vec3.make(x, {}, 0.0))))",
            -x, -y
        );
        let out = pick_centre("", "0.0", &scene);
        assert_eq!(out["hit"].is_object(), hit, "{out:#}");
        if hit {
            assert_eq!(out["hit"]["shape"], "heightmap");
            assert_eq!(out["hit"]["instance"], 1);
        }
    }
}

/// Turned first, no axis of its transform is zero, yet it is as flat.
#[test]
fn a_shape_flattened_after_a_turn_is_hit() {
    for turn in [
        "rotateY(45deg)",
        "rotateX(30deg)",
        "rotateY(45deg) |> Scene.rotateX(30deg)",
    ] {
        let out = pick_centre(
            "",
            "0.0",
            &format!("Scene.cube() |> Scene.{turn} |> Scene.scaleXYZ(1.0, 1.0, 0.0)"),
        );
        assert_eq!(out["hit"]["shape"], "cube", "{turn}: {out:#}");
        assert!(
            (out["hit"]["distance"].as_f64().unwrap() - 5.0).abs() < 1e-3,
            "{turn}: {out:#}"
        );
    }
}

/// Far away, a flat disc still has its edge where it is drawn.
#[test]
fn a_flattened_sphere_is_exact_far_away() {
    for (at, hit) in [(0.5, true), (0.8, true), (1.2, false), (1.5, false)] {
        let scene = format!("Scene.sphere() |> Scene.scaleXYZ(1.0, 1.0, 0.0) |> Scene.translate(Vec3.make({at}, 0.0, 85.0))");
        let out = pick_centre("", "0.0", &scene);
        assert_eq!(out["hit"].is_object(), hit, "{at}: {out:#}");
    }
}

/// A key used twice in a frame answers the second time from its cache, live.
#[test]
fn a_repeated_memo_names_the_use_clicked() {
    let out = pick_centre(
        "let build = (n) => Scene.cube()\nlet tree = () => Scene.memo(\"tree\", 0.0, build)",
        "[9.0, 0.0]",
        "Scene.group(m |> List.map((x) => tree() |> Scene.translate(Vec3.make(x, 0.0, 0.0))))",
    );
    let stack = out["hit"]["stack"].as_array().unwrap();
    let elements: Vec<_> = stack
        .iter()
        .filter_map(|call| call.get("element"))
        .collect();
    assert_eq!(
        elements,
        [&json!({ "of": "List.map", "index": 1 })],
        "{out:#}"
    );
}

/// Made by one call, moved by another that never called it.
#[test]
fn a_later_use_is_not_in_the_stack() {
    let out = pick_centre(
        "let make = () => Scene.cube()\nlet place = (c) => c |> Scene.scale(2.0)",
        "0.0",
        "let c = make() in place(c)",
    );
    assert_eq!(out["hit"]["stack"].as_array().unwrap().len(), 1, "{out:#}");
    assert_eq!(out["hit"]["stack"][0]["code"], "make()");
    assert_eq!(out["hit"]["uses"][0]["code"], "place(c)");
}

/// A unit's constructor is tried before the function it calls exists; that
/// failed call must not stay on the stack.
#[test]
fn a_failed_call_leaves_no_frame_behind() {
    let out = pick_centre(
        "type Px = | Px(value: float)\nlet early = 1.0\nlet px = (n) => late(n)\n\
let late = (n) => Px(n)\nunit px = px\nunit px (+) = (a: Px, b: Px) => a",
        "0.0",
        "Scene.cube()",
    );
    assert_eq!(out["hit"]["stack"], json!([]), "{out:#}");
}

/// Its builder doesn't run again on a hit, live; the replay must run it.
#[test]
fn a_memoized_scene_is_traced_into_its_builder() {
    let out = pick_centre(
        "let trees = (n) => Scene.group([Scene.cube()])",
        "1.0",
        "Scene.memo(\"trees\", m, trees)",
    );
    assert_eq!(out["hit"]["exact"], true);
    assert_eq!(out["hit"]["source"]["in"], "trees");
    // `pick` checks the frame too: facing treats a memo's group as one node.
    let turned = pick_centre(
        "let trees = (n) => Scene.group([Scene.cube()])",
        "1.0",
        "Scene.memo(\"trees\", m, trees) |> Scene.facing",
    );
    assert_eq!(turned["hit"]["exact"], true);
    assert_eq!(turned["hit"]["source"]["in"], "trees");
}

/// These rebuild the tree they are given, or look at its outer node.
#[test]
fn tags_survive_calls_that_rewrite_the_tree() {
    for call in [
        "Scene.animate(Anim.rest())",
        "Scene.modelParts([\"a\"])",
        "Scene.facing",
    ] {
        for object in ["Scene.cube()", "Scene.cube() |> Scene.scale(2.0)"] {
            let out = pick_centre(
                "",
                "1.0",
                &format!("{object} |> Scene.color(Color.rgb(1.0, 0.0, 0.0)) |> {call}"),
            );
            let calls: Vec<_> = out["hit"]["modifiers"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m["call"].clone())
                .collect();
            assert_eq!(out["hit"]["exact"], true, "{object} |> {call}");
            assert_eq!(
                calls.len(),
                if object.contains("scale") { 3 } else { 2 },
                "{calls:?}"
            );
        }
    }
}

#[test]
fn an_instanced_copy_names_its_index() {
    let out = pick_centre(
        "",
        "[9.0, 0.0, 4.0]",
        "Scene.cube() |> Scene.scale(0.5) |> Scene.instanced(m |> List.map((x) => Instance.at(Vec3.make(x, 0.0, 0.0))))",
    );
    assert_eq!(out["hit"]["instance"], 1);
    // Editing the template changes every copy.
    assert_eq!(out["hit"]["modifiers"][0]["call"], "Scene.scale");
    assert_eq!(out["hit"]["modifiers"][0]["shared"], true);
}

/// The model's scene was built by an earlier `init` or `tick`: only what
/// `draw` wraps around it is known, and the answer says so.
#[test]
fn a_scene_from_the_model_is_not_exact() {
    let out = pick_centre("", "Scene.cube()", "m |> Scene.scale(2.0)");
    assert_eq!(out["hit"]["exact"], false);
    assert_eq!(out["hit"]["source"]["code"], "Scene.scale(2.0)");
    assert_eq!(out["hit"]["stack"], json!([]), "its maker is unknown");
    // This one tags the model's own node instead of wrapping it.
    let out = pick_centre("", "Scene.cube()", "m |> Scene.opacity(1.0)");
    assert_eq!(out["hit"]["exact"], false);
}

/// `sprite` on a layer 8 by 6 units, so one unit is 100 pixels; picked at `at`
/// in those units.
fn pick_sprite(defs: &str, init: &str, sprite: &str, at: (f32, f32)) -> Value {
    let src = format!(
        "let red = Color.rgb(1.0, 0.0, 0.0)\n{defs}\nlet init = {init}\nlet draw = (m, tts) =>\n  \
{sprite} |> Frame.create2D(Camera2D.create(8.0, 6.0))\n"
    );
    pick(&single(&src), (400.0 + at.0 * 100.0, 300.0 - at.1 * 100.0))
}

#[test]
fn a_sprite_names_its_element_and_its_helper() {
    let out = pick_sprite(
        "let brick = (x) => Sprite.rectangle(red, 0.8, 0.4) |> Sprite.moveX(x)",
        "[-2.0, 0.0, 2.0]",
        "Sprite.group(m |> List.map((x) => brick(x))) |> Sprite.moveY(1.0)",
        (2.1, 1.1),
    );
    let hit = &out["hit"];
    assert_eq!(hit["shape"], "rectangle", "{out:#}");
    assert_eq!(hit["exact"], true);
    assert_eq!(hit["layer"], 0);
    assert_eq!(hit["source"]["in"], "brick");
    assert_eq!(hit["source"]["line"], 2);
    assert_eq!(hit["stack"][0]["code"], "brick(x)");
    assert_eq!(hit["stack"][1]["element"]["index"], 2, "{out:#}");
    let position = &hit["position"];
    assert!((position[0].as_f64().unwrap() - 2.1).abs() < 1e-4);
    assert!((position[1].as_f64().unwrap() - 1.1).abs() < 1e-4);
    // Moving the brick moves it alone; moving the group moves them all.
    let calls: Vec<_> = hit["modifiers"].as_array().unwrap().iter().collect();
    let shared = |call: &str| &calls.iter().find(|m| m["call"] == call).unwrap()["shared"];
    assert_eq!(shared("Sprite.moveX"), false);
    assert_eq!(shared("Sprite.moveY"), true);
}

/// Sprites have no depth: the last drawn is on top.
#[test]
fn the_sprite_drawn_last_is_hit() {
    let out = pick_sprite(
        "",
        "0.0",
        "Sprite.group([Sprite.square(red, 2.0), Sprite.circle(red, 0.5), \
Sprite.square(red, 3.0) |> Sprite.opacity(0.0)])",
        (0.0, 0.0),
    );
    assert_eq!(out["hit"]["shape"], "circle", "{out:#}");
    assert_eq!(out["behind"][0]["shape"], "square");
    assert_eq!(out["behind"].as_array().unwrap().len(), 1, "invisible");
}

/// A sprite squashed to a line draws nothing, so what is under it is hit.
#[test]
fn a_collapsed_sprite_is_not_hit() {
    let out = pick_sprite(
        "",
        "0.0",
        "Sprite.group([Sprite.circle(red, 1.0), Sprite.square(red, 2.0) |> Sprite.scaleXY(0.0, 1.0)])",
        (0.0, 0.0),
    );
    assert_eq!(out["hit"]["shape"], "circle", "{out:#}");
    assert_eq!(out["behind"], serde_json::json!([]));
}

#[test]
fn every_kind_of_sprite_is_exact() {
    let corners = "[{ x: -1.0, y: -1.0 }, { x: 1.0, y: -1.0 }, { x: 0.0, y: 1.0 }]";
    for (sprite, shape) in [
        ("Sprite.text(red, 2.0, \"H\")".to_string(), "text"),
        (format!("Sprite.polygon(red, {corners})"), "polygon"),
        (
            "Sprite.line(red, 0.2, { x: -1.0, y: 0.0 }, { x: 1.0, y: 0.0 })".to_string(),
            "line",
        ),
        (
            "Sprite.image(2.0, 2.0, Asset.texture(\"a.png\"))".to_string(),
            "image",
        ),
    ] {
        // Tint and sampling draw nothing of their own, yet are edits to offer.
        let code = format!("{sprite} |> Sprite.tint(red) |> Sprite.nearest");
        let out = pick_sprite("", "0.0", &code, (0.0, 0.0));
        let hit = &out["hit"];
        assert_eq!(hit["shape"], shape, "{out:#}");
        assert_eq!(hit["exact"], true);
        let source = hit["source"]["code"].as_str().unwrap();
        assert!(source.starts_with(&sprite), "{source}");
        assert_eq!(hit["modifiers"][0]["call"], "Sprite.tint", "{out:#}");
        assert_eq!(hit["modifiers"][1]["call"], "Sprite.nearest");
    }
}

#[test]
fn a_top_level_sprite_names_its_definition() {
    let out = pick_sprite(
        "let ship = Sprite.square(red, 1.0)",
        "0.0",
        "ship |> Sprite.scale(2.0)",
        (0.8, 0.0),
    );
    assert_eq!(out["hit"]["exact"], true, "{out:#}");
    assert_eq!(out["hit"]["source"]["in"], "ship");
    assert_eq!(out["hit"]["source"]["line"], 2);
}

#[test]
fn a_sprite_from_the_model_is_not_exact() {
    let init = "Sprite.square(red, 1.0)";
    let out = pick_sprite("", init, "m |> Sprite.scale(2.0)", (0.0, 0.0));
    assert_eq!(out["hit"]["exact"], false, "{out:#}");
    assert_eq!(out["hit"]["source"]["code"], "Sprite.scale(2.0)");
}

/// A cube filling the middle, under two layers; the 4:3 surface letterboxes
/// the second, square, one.
#[test]
fn a_layer_is_hit_before_the_scene_under_it() {
    let project = single(
        "let red = Color.rgb(1.0, 0.0, 0.0)\nlet init = 0.0\nlet draw = (m, tts) =>\n  \
Frame.create(\n    \
Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), Vec3.make(0.0, 0.0, 0.0)),\n    \
Scene.cube() |> Scene.scale(20.0) |> Scene.translate(Vec3.make(0.0, 0.0, 15.0)))\n  \
|> Frame.with2D(Camera2D.create(8.0, 6.0), Sprite.square(red, 2.0))\n  \
|> Frame.with2D(Camera2D.create(6.0, 6.0), Sprite.group([Sprite.circle(red, 0.5), \
Sprite.square(red, 1.0) |> Sprite.moveX(3.3)]))\n",
    );
    let shapes = |at| {
        let out = pick(&project, at);
        let hits = std::iter::once(&out["hit"]).chain(out["behind"].as_array().unwrap());
        hits.map(|hit| (hit["shape"].clone(), hit["layer"].clone()))
            .collect::<Vec<_>>()
    };
    let (circle, square, cube) = (
        (json!("circle"), json!(1)),
        (json!("square"), json!(0)),
        (json!("cube"), Value::Null),
    );
    assert_eq!(
        shapes((400.0, 300.0)),
        [circle, square.clone(), cube.clone()]
    );
    assert_eq!(shapes((480.0, 300.0)), [square, cube.clone()]);
    // In the second layer's bar, where its off-edge square isn't drawn.
    assert_eq!(shapes((720.0, 300.0)), [cube]);
    // A controller reaches the scene, not the flat layers over it.
    let (aim, head) = (TrackingPose::IDENTITY, TrackingPose::IDENTITY);
    let feed_composited = false;
    let held = Pointer::Controller {
        aim,
        head,
        feed_composited,
    };
    assert_eq!(pick_with(&project, held)["hit"]["shape"], "cube");
}

#[test]
fn a_miss_has_no_hit() {
    let out = pick_centre(
        "",
        "1.0",
        "Scene.cube() |> Scene.translate(Vec3.make(50.0, 0.0, 0.0))",
    );
    assert_eq!(out["hit"], Value::Null);
}

/// Seen through the detached camera, the point is on what that shows there.
#[test]
fn a_detached_view_is_picked_through() {
    let red = "Color.rgb(1.0, 0.0, 0.0)";
    let scene = format!(
        "let init = 0.0\nlet draw = (m, tts) =>\n  Frame.create(\n    \
Camera3D.lookAt(Vec3.make(0.0, 0.0, -5.0), Vec3.make(0.0, 0.0, 0.0)),\n    \
Scene.group([Scene.cube(), Scene.sphere() |> Scene.translate(Vec3.make(20.0, 0.0, 0.0))]))\n"
    );
    let sprites = format!(
        "let init = 0.0\nlet draw = (m, tts) =>\n  \
Sprite.group([Sprite.square({red}, 1.0), Sprite.circle({red}, 1.0) |> Sprite.moveX(20.0)])\n    \
|> Frame.create2D(Camera2D.create(8.0, 6.0))\n"
    );
    let mut camera = Camera::default();
    (camera.eye, camera.target) = ([20.0, 0.0, -5.0], [20.0, 0.0, 0.0]);
    let mut camera_2d = Camera2D::new(8.0, 6.0);
    camera_2d.center = [20.0, 0.0];
    let layer = SpriteLayer {
        camera: camera_2d,
        scene: Scene3D::cube(),
    };
    for (src, there, near, far) in [
        (scene, Frame::new(camera, Scene3D::cube()), "cube", "sphere"),
        (sprites, Frame::new_2d(layer), "square", "circle"),
    ] {
        let project = single(&src);
        let mut view = DebugCamera::default();
        let centre = (SIZE.0 / 2.0, SIZE.1 / 2.0);
        assert_eq!(pick_seen(&project, centre, &view)["hit"]["shape"], near);
        assert!(view.detach(&there));
        assert_eq!(pick_seen(&project, centre, &view)["hit"]["shape"], far);
    }
}

/// Its own camera draws a layer, whatever the 3D one is.
#[test]
fn a_broken_3d_camera_leaves_the_layers_over_it() {
    let draw = "let init = 0.0\nlet draw = (m, tts) =>\n  \
Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, 0.0), Vec3.make(0.0, 0.0, 0.0)), \
Scene.cube() |> Scene.scale(9.0))";
    let layer = "|> Frame.with2D(Camera2D.create(8.0, 6.0), \
Sprite.square(Color.rgb(1.0, 0.0, 0.0), 1.0))";
    let project = single(&format!("{draw}\n  {layer}\n"));
    let out = pick(&project, (400.0, 300.0));
    assert_eq!(out["hit"]["shape"], "square", "{out:#}");
    assert_eq!(out["behind"], json!([]));
    // Nothing to hit without one, nor anywhere off the surface.
    for out in [
        pick(&single(draw), (400.0, 300.0)),
        pick(&project, (-1.0, 300.0)),
    ] {
        assert!(out["error"].is_string(), "{out:#}");
    }
}

/// `draw` reads the live world, which the replay reads again, unstepped.
#[test]
fn a_body_drawn_from_the_live_world_is_found_where_it_is() {
    use functor_runtime_common::physics::{with_world, DEFAULT_WORLD};
    let project = single(
        "let ball = Physics.tag(\"ball\")\n\
let init = 0.0\n\
let physics = (m) => Physics.scene(Vec3.make(0.0, -9.81, 0.0), [\n\
  Physics.dynamic(ball, Physics.sphere(0.5)) |> Physics.at(Vec3.make(0.0, 0.0, 0.0))])\n\
let draw = (m, tts) => Frame.create(\n\
  Camera3D.lookAt(Vec3.make(0.0, 0.0, -9.0), Vec3.make(0.0, 0.0, 0.0)),\n\
  Scene.sphere() |> Scene.scale(0.5) |> Physics.transformed(ball))\n",
    );
    let centre = (SIZE.0 / 2.0, SIZE.1 / 2.0);
    assert_eq!(pick(&project, centre)["hit"]["shape"], "sphere");
    // Half a second later it has fallen out from under the centre.
    with_world(DEFAULT_WORLD, |w| {
        (0..30).for_each(|_| {
            w.step_fixed();
        })
    });
    assert_eq!(pick(&project, centre)["hit"], Value::Null);
    let camera = Camera::look_at(
        [0.0, 0.0, -9.0],
        [0.0; 3],
        [0.0, 1.0, 0.0],
        Angle::from_degrees(45.0),
    );
    let fallen = pick(&project, on_screen(&camera, [0.0, -1.3, 0.0]));
    assert_eq!(fallen["hit"]["source"]["line"], 7);
}

/// A file for one test, as a `.fun` string: project paths may be absolute.
fn file(test: &str, name: &str, bytes: &[u8]) -> String {
    let dir = std::env::temp_dir().join(format!("functor-pick-{}-{test}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    // A Windows path would need its backslashes escaped.
    format!("\"{}\"", path.to_str().unwrap().replace('\\', "/"))
}

/// A right triangle over (0,0)-(1,1), drawn by three nodes: `left` at x = -2,
/// `back` right behind it, `right` at x = 2 and twice the size. Its buffer is a file beside it.
fn triangles_file(test: &str) -> String {
    let corners = [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    let mut bin: Vec<u8> = corners
        .iter()
        .flatten()
        .flat_map(|f| f.to_le_bytes())
        .collect();
    bin.extend([0u32, 1, 2].iter().flat_map(|i| i.to_le_bytes()));
    file(test, "tri.bin", &bin);
    let gltf = json!({
        "asset": { "version": "2.0" },
        "scenes": [{ "nodes": [0, 1, 2] }],
        "nodes": [
            { "name": "left", "mesh": 0, "translation": [-2.0, 0.0, 0.0] },
            { "name": "right", "mesh": 0, "translation": [2.0, 0.0, 0.0], "scale": [2.0, 2.0, 1.0] },
            { "name": "back", "mesh": 0, "translation": [-2.0, 0.0, 1.0] },
        ],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 }, "indices": 1 }] }],
        "accessors": [
            { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3",
              "min": [0.0, 0.0, 0.0], "max": [1.0, 1.0, 0.0] },
            { "bufferView": 1, "componentType": 5125, "count": 3, "type": "SCALAR" },
        ],
        "bufferViews": [
            { "buffer": 0, "byteOffset": 0, "byteLength": 36 },
            { "buffer": 0, "byteOffset": 36, "byteLength": 12 },
        ],
        "buffers": [{ "uri": "tri.bin", "byteLength": 48 }],
        // Not there, and not needed: only its triangles are.
        "images": [{ "uri": "paint.png" }],
    });
    file(test, "triangles.gltf", gltf.to_string().as_bytes())
}

/// Its nodes place its parts, `Scene.modelParts` leaves some out.
#[test]
fn a_model_file_is_hit_where_its_parts_are_drawn() {
    let path = triangles_file("parts");
    let only_left = " |> Scene.modelParts([\"left\"])";
    for (x, y, parts, hit) in [
        (-1.7, 0.3, "", true),
        (-1.2, 0.8, "", false),
        (3.2, 0.3, "", true),
        (0.3, 0.3, "", false),
        (-1.7, 0.3, only_left, true),
        (3.2, 0.3, only_left, false),
    ] {
        let out = pick_centre(
            &format!("let made = () => Scene.model(Asset.model({path}))"),
            "0.0",
            &format!(
                "made(){parts} |> Scene.translate(Vec3.make({}, {}, 0.0))",
                -x, -y
            ),
        );
        assert_eq!(out["hit"].is_object(), hit, "{x}, {y}{parts}: {out:#}");
        assert_eq!(out["skipped"], json!([]));
        if hit {
            assert_eq!(out["hit"]["shape"], "model");
            // One object, however many of its meshes the ray meets.
            assert_eq!(out["behind"], json!([]));
            assert_eq!(out["hit"]["exact"], true);
            assert_eq!(out["hit"]["source"]["in"], "made");
            assert!((out["hit"]["distance"].as_f64().unwrap() - 5.0).abs() < 1e-3);
        }
    }
}

/// One file, posed differently by each node: fingers up, and turned to +x.
#[test]
fn a_skinned_model_file_is_hit_in_its_pose() {
    let glove = format!(
        "{}/../../examples/glove/vr_glove_model.glb",
        env!("CARGO_MANIFEST_DIR")
    );
    let defs = format!(
        "let hand = (turn) => Scene.model(Asset.model({glove:?}))\n  \
|> Scene.animate(Anim.rest() |> Anim.rotate(\"wrist_r\", 0deg, turn, 0deg))\n  \
|> Scene.scale(20.0) |> Scene.rotateX(-90deg)"
    );
    for (x, y, maker) in [(0.0, 2.1, "hand(0deg)"), (2.1, 0.0, "hand(90deg)")] {
        let scene = format!(
            "Scene.group([hand(0deg), hand(90deg)]) |> Scene.translate(Vec3.make({}, {}, 0.0))",
            -x, -y
        );
        let out = pick_centre(&defs, "0.0", &scene);
        assert_eq!(out["hit"]["stack"][0]["code"], maker, "{out:#}");
    }
}

/// A ramp from 0 at x = -2 to 3 at x = 2, turned to climb towards the camera
/// or away from it, which then looks under it.
#[test]
fn terrain_is_hit_on_its_surface() {
    let mut png = std::io::Cursor::new(Vec::new());
    image::ImageBuffer::<image::Luma<u16>, _>::from_raw(2, 2, vec![0u16, 65535, 0, 65535])
        .unwrap()
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let path = file("terrain", "ramp.png", png.get_ref());
    for (turn, z) in [("90deg", 2.0 / 3.0), ("-90deg", -2.0 / 3.0)] {
        let out = pick_centre(
            &format!("let ground = Terrain.heightmap(Asset.texture({path}), 4.0, 4.0, 0.0, 3.0)"),
            "0.0",
            &format!("Scene.terrain(ground) |> Scene.translate(Vec3.make(0.0, -1.0, 0.0)) |> Scene.rotateY({turn})"),
        );
        assert_eq!(out["hit"]["shape"], "terrain", "{turn}: {out:#}");
        let at = out["hit"]["position"][2].as_f64().unwrap();
        assert!((at - z).abs() < 1e-3, "{turn}: {out:#}");
    }
}

/// Ridges one sample wide on more samples than physics keeps, clicked from
/// beside, above and along a grid line: no ray slips between them.
#[test]
fn terrain_is_hit_at_full_detail_from_any_side() {
    const N: u32 = 2049;
    let mut png = std::io::Cursor::new(Vec::new());
    image::ImageBuffer::<image::Luma<u16>, Vec<u16>>::from_fn(N, 3, |x, _| {
        image::Luma([if x % 2 == 1 { 65535 } else { 0 }])
    })
    .write_to(&mut png, image::ImageFormat::Png)
    .unwrap();
    let path = file("ridges", "ridges.png", png.get_ref());
    let defs = format!(
        "let ground = Scene.terrain(Terrain.heightmap(Asset.texture({path}), 100.0, 100.0, 0.0, 3.0))"
    );
    for (view, place, near, far) in [
        // From the side, below the crests: the first ridge at the edge.
        ("Scene.rotateY(90deg)", "0.0, -1.5, 60.0", 14.9, 15.1),
        ("Scene.rotateY(37deg)", "0.0, -1.5, 80.0", 14.0, 36.0),
        // Straight down, onto the trough at x = 0 and a crest beside it.
        ("Scene.rotateX(-90deg)", "0.0, 0.0, 5.0", 9.999, 10.001),
        (
            "Scene.translate(Vec3.make(-0.048828125, 0.0, 0.0)) |> Scene.rotateX(-90deg)",
            "0.0, 0.0, 5.0",
            6.999,
            7.001,
        ),
    ] {
        let out = pick_centre(
            &defs,
            "0.0",
            &format!("ground |> {view} |> Scene.translate(Vec3.make({place}))"),
        );
        let distance = out["hit"]["distance"].as_f64().unwrap_or(f64::NAN);
        assert!((near..far).contains(&distance), "{view}: {out:#}");
    }
}

/// Flat ground, met anywhere on or off its grid lines.
#[test]
fn flat_terrain_is_hit() {
    let mut png = std::io::Cursor::new(Vec::new());
    image::ImageBuffer::<image::Luma<u16>, Vec<u16>>::new(5, 5)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let path = file("flat", "flat.png", png.get_ref());
    for x in ["0.0", "0.3", "1.0", "1.9"] {
        let out = pick_centre(
            "",
            "0.0",
            &format!("Scene.terrain(Terrain.heightmap(Asset.texture({path}), 4.0, 4.0, 0.0, 3.0)) |> Scene.translate(Vec3.make({x}, 0.0, 0.0)) |> Scene.rotateX(-90deg)"),
        );
        let distance = out["hit"]["distance"].as_f64().unwrap_or(f64::NAN);
        assert!((distance - 5.0).abs() < 1e-3, "{x}: {out:#}");
    }
}

/// Seen exactly along its surface, flat ground shows no pixel.
#[test]
fn edge_on_terrain_is_not_hit() {
    let mut png = std::io::Cursor::new(Vec::new());
    image::ImageBuffer::<image::Luma<u16>, Vec<u16>>::new(5, 5)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let path = file("edge", "flat.png", png.get_ref());
    let out = pick_centre(
        "",
        "0.0",
        &format!("Scene.terrain(Terrain.heightmap(Asset.texture({path}), 4.0, 4.0, 0.0, 3.0))"),
    );
    assert_eq!(out["hit"], Value::Null, "{out:#}");
}

/// What can't be read is named: it might be in front of the hit.
#[test]
fn an_unreadable_asset_is_skipped() {
    let broken = file("broken", "broken.glb", b"glTF, but no more");
    // Its buffer is gone.
    let partial = triangles_file("partial");
    // Its last corner is past the end, which the decoder does not survive.
    let wild = triangles_file("wild");
    let bin = wild.trim_matches('"').replace("triangles.gltf", "tri.bin");
    let mut bytes = std::fs::read(&bin).unwrap();
    bytes[44] = 9;
    std::fs::write(bin, bytes).unwrap();
    std::fs::remove_file(
        partial
            .trim_matches('"')
            .replace("triangles.gltf", "tri.bin"),
    )
    .unwrap();
    for path in [
        "\"absent.glb\"",
        &broken,
        &partial,
        &wild,
        "\"https://functor.invalid/a.glb\"",
    ] {
        let out = pick_centre(
            "",
            "0.0",
            &format!("Scene.group([Scene.cube(), Scene.model(Asset.model({path}))])"),
        );
        assert_eq!(out["hit"]["shape"], "cube");
        let name = format!("model {}", path.trim_matches('"'));
        assert_eq!(out["skipped"], json!([name]));
    }
}

/// A quarter turn or less about an axis, as a tracked orientation.
fn turned(axis: [f32; 3], degrees: f32) -> [f32; 4] {
    let (sin, cos) = (degrees.to_radians() / 2.0).sin_cos();
    [axis[0] * sin, axis[1] * sin, axis[2] * sin, cos]
}

/// The camera looks along +x from (0, 1, 0); the rig turns with it, so the
/// wearer's right is +z.
fn from_headset(scene: &str, aim: TrackingPose, head: TrackingPose) -> Value {
    let project = single(&format!(
        "let init = 0.0\nlet draw = (m, tts) =>\n  Frame.create(\n    \
Camera3D.lookAt(Vec3.make(0.0, 1.0, 0.0), Vec3.make(1.0, 1.0, 0.0)),\n    {scene})\n"
    ));
    let feed_composited = false;
    pick_with(
        &project,
        Pointer::Controller {
            aim,
            head,
            feed_composited,
        },
    )
}

#[test]
fn a_controller_points_from_where_it_is_held() {
    let scene = "Scene.group([\n    \
Scene.cube() |> Scene.translate(Vec3.make(5.0, 1.0, 0.0)),\n    \
Scene.sphere() |> Scene.translate(Vec3.make(5.0, 1.0, 4.0)),\n    \
Scene.cylinder() |> Scene.translate(Vec3.make(-5.0, 1.0, 0.0))])";
    let up = [0.0, 1.0, 0.0];
    for (position, orientation, shape, distance) in [
        // Held at the head: what the eye looks at.
        ([0.0; 3], turned(up, 0.0), "cube", 4.5),
        // Four units to the right, one forward.
        ([4.0, 0.0, -1.0], turned(up, 0.0), "sphere", 3.0),
        // Pointed back over the shoulder, out of view.
        ([0.0; 3], turned(up, 180.0), "cylinder", 4.5),
        // Turned left while held to the right: across, to the cube.
        ([2.0, 0.0, -5.0], turned(up, 90.0), "cube", 1.5),
    ] {
        let aim = TrackingPose::new(position, orientation);
        let out = from_headset(scene, aim, TrackingPose::IDENTITY);
        assert_eq!(out["hit"]["shape"], shape, "{aim:?}: {out:#}");
        let code = out["hit"]["source"]["code"].as_str().unwrap();
        assert!(code.contains(shape), "{aim:?}: {out:#}");
        let at = out["hit"]["distance"].as_f64().unwrap();
        assert!((at - distance).abs() < 1e-3, "{aim:?}: {out:#}");
    }
}

/// Closer than the camera's near plane, to the hand and to the eye.
#[test]
fn a_controller_reaches_what_it_nearly_touches() {
    let scene = "Scene.cube() |> Scene.translate(Vec3.make(0.55, 1.0, 0.0))";
    let aim = TrackingPose::new([0.0, 0.0, -0.04], turned([0.0, 1.0, 0.0], 0.0));
    let out = from_headset(scene, aim, TrackingPose::IDENTITY);
    let distance = out["hit"]["distance"].as_f64().unwrap();
    assert!((distance - 0.01).abs() < 1e-4, "{out:#}");
}

/// Further along the ray than the camera's far plane is deep, yet in view.
#[test]
fn a_controller_reaches_past_the_far_distance() {
    let depth = Camera::default().far * 0.8;
    let scene = format!("Scene.cube() |> Scene.translate(Vec3.make({depth:?}, 1.0, {depth:?}))");
    let aim = TrackingPose::new([0.0; 3], turned([0.0, 1.0, 0.0], -45.0));
    let out = from_headset(&scene, aim, TrackingPose::IDENTITY);
    assert_eq!(out["hit"]["shape"], "cube", "{out:#}");
}

/// A billboard faces the head, wherever the controller is.
#[test]
fn a_controller_meets_a_billboard_turned_to_the_head() {
    let scene = "Scene.billboard() |> Scene.translate(Vec3.make(5.0, 1.0, 0.0))";
    // Beside it, pointing across the view: along its plane, so past its edge.
    let across = TrackingPose::new([5.0, 0.0, -4.8], turned([0.0, 1.0, 0.0], 90.0));
    let ahead = TrackingPose::IDENTITY;
    let out = from_headset(scene, across, ahead);
    assert_eq!(out["hit"], Value::Null, "{out:#}");
    // The head turned to look the same way: it faces both.
    let left = TrackingPose::new([0.0; 3], turned([0.0, 1.0, 0.0], 90.0));
    let out = from_headset(scene, across, left);
    assert_eq!(out["hit"]["shape"], "billboard", "{out:#}");
}

#[test]
fn an_invalid_controller_or_head_pose_is_an_error() {
    let (bad, good) = (
        TrackingPose::new([0.0; 3], [0.0; 4]),
        TrackingPose::IDENTITY,
    );
    for (aim, head) in [(bad, good), (good, bad)] {
        let out = from_headset("Scene.cube()", aim, head);
        assert_eq!(out["hit"], Value::Null);
        assert!(out["error"].is_string(), "{out:#}");
    }
}

/// The game's own hand, drawn around the aim pose, doesn't hide the target.
#[test]
fn what_a_controller_holds_leaves_the_target_behind_it() {
    let scene = "Scene.group([\n    \
Scene.sphere() |> Scene.scale(0.1) |> Scene.translate(Vec3.make(0.0, 1.0, 0.0)),\n    \
Scene.cube() |> Scene.translate(Vec3.make(5.0, 1.0, 0.0))])";
    let out = from_headset(scene, TrackingPose::IDENTITY, TrackingPose::IDENTITY);
    assert_eq!(out["hit"]["shape"], "sphere", "{out:#}");
    assert_eq!(out["behind"][0]["shape"], "cube", "{out:#}");
}

/// The stand-in room is there only while the camera feed isn't.
#[test]
fn a_controller_meets_the_stand_in_room_only_without_the_feed() {
    let project = single(
        "let init = 0.0\nlet draw = (m, tts) =>\n  Frame.create(\n    \
Camera3D.lookAt(Vec3.make(0.0, 1.0, 0.0), Vec3.make(1.0, 1.0, 0.0)),\n    \
Scene.sphere() |> Scene.translate(Vec3.make(9.0, 1.0, 0.0)))\n  \
|> Frame.withPassthrough\n  \
|> Frame.withStandInRoom(Scene.cube() |> Scene.translate(Vec3.make(5.0, 1.0, 0.0)))\n",
    );
    for (feed_composited, shape) in [(false, "cube"), (true, "sphere")] {
        let (aim, head) = (TrackingPose::IDENTITY, TrackingPose::IDENTITY);
        let pointer = Pointer::Controller {
            aim,
            head,
            feed_composited,
        };
        assert_eq!(pick_with(&project, pointer)["hit"]["shape"], shape);
    }
}

/// Aiming is meant past the hand the game draws, and names the project's code.
#[test]
fn a_controller_aims_past_what_it_holds() {
    use functor_runtime_common::debug_protocol::Pick;
    use functor_runtime_common::source_pick::{aimed, Aimed, AimedCode};
    let game = |far: &str| {
        single(&format!(
            "let init = 0.0\nlet part = (i) => Scene.sphere() |> Scene.scale(0.02) |> Scene.translate(Vec3.make(0.05 + 0.03 * i, 1.0, 0.0))\n\
let hand = () => Scene.group(List.range(8.0) |> List.map(part))\n\
let draw = (m, tts) =>\n  Frame.create(\n    \
Camera3D.lookAt(Vec3.make(0.0, 1.0, 0.0), Vec3.make(1.0, 1.0, 0.0)),\n    \
Scene.group([hand(){far}]))\n"
        ))
    };
    let aim = |far: &str| {
        let pose = TrackingPose::IDENTITY;
        let pointer = Pointer::Controller { aim: pose, head: pose, feed_composited: false };
        let source = Some(pick_with(&game(far), pointer));
        aimed(&Pick { frame: 1, hit: None, source })
    };
    let code = |shape: &str, within: &str, line| {
        Some(AimedCode { shape: shape.into(), within: Some(within.into()), file: "game.fun".into(), line })
    };
    let box_ = aim(", Scene.cube() |> Scene.translate(Vec3.make(5.0, 1.0, 0.0))").unwrap();
    assert_eq!(box_.code, code("cube", "draw", 7));
    assert!((box_.position[0] - 4.5).abs() < 0.01, "{box_:?}");
    assert_eq!(aim(""), None, "the sky, past the hand");
    let unread = ", Scene.model(Asset.model(\"gone.glb\")), Scene.cube() |> Scene.translate(Vec3.make(5.0, 1.0, 0.0))";
    assert_eq!(aim(unread), Some(Aimed { code: None, ..box_ }), "the model might be in front");
}

/// The picture's own depth has the last word on what is in front.
#[test]
fn code_behind_what_the_picture_shows_is_not_named() {
    use functor_runtime_common::debug_protocol::{Pick, PickHit};
    use functor_runtime_common::source_pick::source_seen;
    let at = |distance| PickHit { position: [0.0; 3], normal: None, distance };
    let found = |hit: serde_json::Value| {
        Ok(Pick { frame: 7, hit: None, source: Some(serde_json::json!({ "hit": hit })) })
    };
    let hit = |shape: &str| found(serde_json::json!({ "distance": 10.0, "shape": shape }));
    let named = |seen, source| !source_seen(seen, 7, source)["hit"].is_null();
    assert!(named(Some(at(9.9)), hit("cube")));
    assert!(named(Some(at(12.0)), hit("cube")), "a translucent surface writes no depth");
    assert!(named(None, hit("cube")));
    assert!(!named(Some(at(9.0)), hit("cube")), "something is in front, grass say");
    assert!(named(Some(at(9.0)), hit("terrain")), "drawn coarser");
    assert!(!named(Some(at(6.0)), hit("terrain")));
    let beside_a_model = serde_json::json!({
        "hit": { "distance": 10.0, "shape": "terrain" }, "skipped": ["model tree.glb"] });
    let beside_a_model = Pick { frame: 7, hit: None, source: Some(beside_a_model) };
    assert!(!named(Some(at(9.0)), Ok(beside_a_model)), "that may be the model");
    // Only something the replay can't test is there; or nothing is.
    assert!(source_seen(Some(at(6.0)), 7, found(serde_json::Value::Null))["error"].is_string());
    assert!(source_seen(None, 7, found(serde_json::Value::Null))["error"].is_null());
    let moved = source_seen(Some(at(10.0)), 8, hit("cube"));
    assert!(moved["error"].as_str().unwrap().contains("pause"), "{moved}");
    assert_eq!(source_seen(None, 7, Err("why".into()))["error"], "why");
}
