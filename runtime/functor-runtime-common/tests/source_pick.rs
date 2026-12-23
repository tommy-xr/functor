//! A screen point answers with the `.fun` code that drew what is there.

use std::collections::HashMap;
use std::path::Path;

use cgmath::{Matrix4, Vector4};
use functor_lang::project::{
    load_single_file_with_bundled_modules, load_with_bundled_modules, Project,
};
use functor_runtime_common::math::Angle;
use functor_runtime_common::source_pick::pick_project;
use functor_runtime_common::Camera;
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
    let out = pick_project(project, at, SIZE, 0.0)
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

#[test]
fn a_miss_has_no_hit() {
    let out = pick_centre(
        "",
        "1.0",
        "Scene.cube() |> Scene.translate(Vec3.make(50.0, 0.0, 0.0))",
    );
    assert_eq!(out["hit"], Value::Null);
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
