//! `functor bake` end to end through the real binary: a project's `bakes`
//! become a lightmap PNG and a mesh, the same flags give the same bytes, and
//! bad input is an error that says what is wrong.

use std::path::{Path, PathBuf};
use std::process::Command;

/// A 2 m floor quad under a lamp.
const FLOOR: &str = r#"let floorData = {
  positions: Bytes.fromF32le([-1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 1.0, 0.0, -1.0, -1.0, 0.0, -1.0]),
  normals: Bytes.fromF32le([0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0]),
  uvs: Bytes.fromF32le([]),
  uvs2: Bytes.fromF32le([]),
  triangles: Bytes.fromU32le([0.0, 1.0, 2.0, 0.0, 2.0, 3.0]),
  groups: [],
  lightmap: Option.None
}
let lights = [Light.ambient(Color.rgb(0.2, 0.2, 0.2)), Light.point(Vec3.make(0.0, 1.0, 0.0), Color.rgb(1.0, 1.0, 1.0), 1.0, 3.0)]
// The loading pattern `lightmap.funi` documents: guarded, so the first bake runs.
let floor = if File.exists(Path.of("baked/floor.png")) then
  Model.static({ Lightmap.readMesh(File.bytes(Path.of("baked/floor.mesh.bin"))) with
    lightmap: Option.Some({ texture: Texture.fromPng(File.bytes(Path.of("baked/floor.png")), Texture.Srgb),
      scale: 1.0, floor: Color.rgb(0.0, 0.0, 0.0) }) })
  else Model.static(floorData)
"#;

/// A one-file project: [`FLOOR`] plus `bakes`.
fn project(name: &str, bakes: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("functor-bake-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("functor.json"),
        r#"{"language":"functor-lang","entry":"game.fun"}"#,
    )
    .unwrap();
    std::fs::write(dir.join("game.fun"), format!("{FLOOR}{bakes}\n")).unwrap();
    dir
}

/// Run `functor bake` with `args`; its output either way.
fn bake(dir: &Path, args: &[&str]) -> Result<String, String> {
    let run = Command::new(env!("CARGO_BIN_EXE_functor"))
        .arg("-d")
        .arg(dir)
        .arg("bake")
        .args(args)
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&run.stdout).into_owned() + &String::from_utf8_lossy(&run.stderr);
    if run.status.success() {
        Ok(text)
    } else {
        Err(text)
    }
}

const ONE: &str = r#"let bakes = [{ name: "floor", mesh: floorData, lights: lights, albedo: [Color.rgb(0.8, 0.8, 0.8)], scale: 1.0 }]"#;

#[test]
fn bakes_write_a_lightmap_and_a_mesh() {
    let dir = project("ok", ONE);
    // Default: `baked/` in the project.
    let out = bake(
        &dir,
        &[
            "--ao-samples",
            "4",
            "--gi-samples",
            "4",
            "--texels-per-meter",
            "8",
        ],
    )
    .unwrap();
    assert!(
        out.contains("baked `floor`: 2 triangles, 2 lights, 32×32 lightmap"),
        "{out}"
    );
    let png = std::fs::read(dir.join("baked/floor.png")).unwrap();
    let mesh = std::fs::read(dir.join("baked/floor.mesh.bin")).unwrap();
    assert_eq!(&mesh[..4], b"FLMB");
    let mut names: Vec<_> = std::fs::read_dir(dir.join("baked"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["floor.mesh.bin", "floor.png"], "no temp files left");

    let reader = png::Decoder::new(std::io::Cursor::new(&png))
        .read_info()
        .unwrap();
    let info = reader.info();
    assert_eq!(
        (info.width, info.height, info.color_type),
        (32, 32, png::ColorType::Rgba)
    );
    let text: Vec<_> = info
        .uncompressed_latin1_text
        .iter()
        .map(|t| (t.keyword.as_str(), t.text.as_str()))
        .collect();
    assert!(text.contains(&("functor-bake-version", "2")), "{text:?}");
    assert!(
        text.contains(&("functor-bake-color-space", "srgb"))
            && text.contains(&("functor-bake-scale", "1")),
        "{text:?}"
    );
    assert!(
        text.contains(&(
            "functor-bake-settings",
            "texelsPerMeter=8 aoSamples=4 aoDistance=1 bounces=1 giSamples=4 seed=0 maxSize=2048"
        )),
        "{text:?}"
    );

    // The same flags, the same bytes — and this run loads the first one's
    // files (readMesh, fromPng, Model.static) before baking.
    let again = dir.join("again");
    bake(
        &dir,
        &[
            "--ao-samples",
            "4",
            "--gi-samples",
            "4",
            "--texels-per-meter",
            "8",
            "-o",
            again.to_str().unwrap(),
        ],
    )
    .unwrap();
    assert_eq!(std::fs::read(again.join("floor.png")).unwrap(), png);
    assert_eq!(std::fs::read(again.join("floor.mesh.bin")).unwrap(), mesh);

    // A stale bake (here garbage) reads as missing while the next one runs.
    std::fs::write(dir.join("baked/floor.mesh.bin"), b"stale").unwrap();
    std::fs::write(dir.join("baked/floor.png"), b"stale").unwrap();
    bake(
        &dir,
        &[
            "--ao-samples",
            "4",
            "--gi-samples",
            "4",
            "--texels-per-meter",
            "8",
        ],
    )
    .unwrap();
    assert_eq!(std::fs::read(dir.join("baked/floor.png")).unwrap(), png);
    std::fs::remove_dir_all(dir).ok();
}

/// Only the named jobs bake, and only when their inputs or settings changed.
#[test]
fn unchanged_jobs_are_skipped() {
    let job = |name: &str, scale: &str| {
        format!(
            r#"{{ name: "{name}", mesh: floorData, lights: lights, albedo: [Color.rgb(0.8, 0.8, 0.8)], scale: {scale} }}"#
        )
    };
    let bakes = |b: &str| format!("let bakes = [{}, {}]", job("a", "1.0"), job("b", b));
    let dir = project("skip", &bakes("1.0"));
    let fast = [
        "--ao-samples",
        "4",
        "--gi-samples",
        "4",
        "--texels-per-meter",
        "8",
    ];
    let run = |extra: &[&str]| bake(&dir, &[&fast[..], extra].concat());
    let edit = |b: &str, more: &str| {
        std::fs::write(
            dir.join("game.fun"),
            format!("{FLOOR}{}\n{more}\n", bakes(b)),
        )
        .unwrap()
    };
    let says = |out: &str, expected: [&str; 2]| {
        for text in expected {
            assert!(out.contains(text), "{text}: {out}");
        }
    };

    let err = run(&["c"]).unwrap_err();
    assert!(err.contains("`bakes` has no `c`; it has: a, b"), "{err}");
    let out = run(&["a"]).unwrap();
    assert!(out.contains("baked `a`") && !out.contains("`b`"), "{out}");
    assert!(!dir.join("baked/b.png").exists());
    says(&run(&[]).unwrap(), ["unchanged `a`", "baked `b`"]);

    // An edit that changes no job skips both; one that does bakes its job.
    edit("1.0", "// a comment\nlet other = 1.0");
    says(&run(&[]).unwrap(), ["unchanged `a`", "unchanged `b`"]);
    edit("2.0", "");
    says(&run(&[]).unwrap(), ["unchanged `a`", "baked `b`"]);
    says(&run(&["--seed", "1"]).unwrap(), ["baked `a`", "baked `b`"]);

    // Another bake's mesh, or a cut-off lightmap, is no bake.
    std::fs::write(dir.join("baked/a.mesh.bin"), b"other").unwrap();
    says(
        &run(&["--seed", "1"]).unwrap(),
        ["baked `a`", "unchanged `b`"],
    );
    let png = std::fs::read(dir.join("baked/b.png")).unwrap();
    std::fs::write(dir.join("baked/b.png"), &png[..png.len() - 40]).unwrap();
    says(
        &run(&["--seed", "1"]).unwrap(),
        ["unchanged `a`", "baked `b`"],
    );
    std::fs::remove_dir_all(dir).ok();
}

/// A floor meeting a wall: direct light, shadow edges, occlusion and a bounce.
/// Means, not bytes, since `sin` and `cos` differ a little between platforms.
#[test]
fn a_changed_baker_bumps_its_version() {
    let dir = project(
        "pin",
        r#"let corner = { floorData with
  positions: Bytes.fromF32le([-1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 1.0, 0.0, -1.0, -1.0, 0.0, -1.0,
    -1.0, 0.0, -1.0, 1.0, 0.0, -1.0, 1.0, 2.0, -1.0, -1.0, 2.0, -1.0]),
  normals: Bytes.fromF32le([0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0,
    0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]),
  triangles: Bytes.fromU32le([0.0, 1.0, 2.0, 0.0, 2.0, 3.0, 4.0, 5.0, 6.0, 4.0, 6.0, 7.0]) }
let bakes = [{ name: "corner", mesh: corner, lights: lights, albedo: [Color.rgb(0.8, 0.4, 0.2)], scale: 1.0 }]"#,
    );
    bake(&dir, &["--texels-per-meter", "8"]).unwrap();
    let png = std::fs::read(dir.join("baked/corner.png")).unwrap();
    let mut reader = png::Decoder::new(std::io::Cursor::new(&png))
        .read_info()
        .unwrap();
    let mut pixels = vec![0; reader.output_buffer_size()];
    reader.next_frame(&mut pixels).unwrap();
    let mean = |c: usize| {
        let values: Vec<_> = pixels
            .iter()
            .skip(c)
            .step_by(4)
            .map(|&v| f64::from(v))
            .collect();
        values.iter().sum::<f64>() / values.len() as f64
    };
    let means = [0, 1, 2, 3].map(mean);
    let pinned = [38.61, 37.04, 36.70, 49.80];
    assert!(
        means.iter().zip(pinned).all(|(m, p)| (m - p).abs() < 0.2),
        "the same job bakes differently ({means:?}, was {pinned:?}): bump BAKE_VERSION, then these"
    );
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn bad_bakes_and_flags_are_errors() {
    let cases: [(&str, &str, &[&str], &str); 10] = [
        (
            "none",
            "let x = 1.0",
            &[],
            "no top-level `let bakes = …` (a List<Lightmap.bakeJob>) to bake",
        ),
        (
            "empty",
            "let bakes : List<Lightmap.bakeJob> = []",
            &[],
            "`bakes` is empty: nothing to bake",
        ),
        (
            "twice",
            r#"let bakes = [{ name: "floor", mesh: floorData, lights: lights, albedo: [], scale: 1.0 }, { name: "floor", mesh: floorData, lights: [], albedo: [], scale: 1.0 }]"#,
            &[],
            "`bakes`: bakes[1].name: \"floor\" is used twice",
        ),
        (
            "density",
            ONE,
            &["--texels-per-meter", "0"],
            "`floor`: texelsPerMeter must be a finite number above 0, got 0",
        ),
        (
            "size",
            ONE,
            &["--max-size", "100"],
            "`floor`: maxSize must be a power of two, got 100",
        ),
        (
            "small",
            ONE,
            &["--max-size", "8"],
            "`floor`: the chart from triangle 0 is 32×32 texels plus padding, over maxSize 8",
        ),
        (
            "distance",
            ONE,
            &["--ao-distance", "0"],
            "`floor`: the occlusion distance must be a finite number above 0, got 0",
        ),
        (
            "scale",
            r#"let bakes = [{ name: "floor", mesh: floorData, lights: lights, albedo: [Color.rgb(0.8, 0.8, 0.8)], scale: 0.0 }]"#,
            &[],
            "`bakes`: bakes[0].scale: must be above 0, got 0",
        ),
        (
            "albedo",
            r#"let bakes = [{ name: "floor", mesh: floorData, lights: lights, albedo: [], scale: 1.0 }]"#,
            &[],
            "`floor`: albedo: one colour per group: expected 1, got 0",
        ),
        (
            "reflectance",
            r#"let bakes = [{ name: "floor", mesh: floorData, lights: lights, albedo: [Color.rgb(1.5, 0.0, 0.0)], scale: 1.0 }]"#,
            &[],
            "`floor`: albedo[0]: a reflectance, each channel from 0 to 1, got [1.5, 0.0, 0.0]",
        ),
    ];
    for (name, bakes, args, expected) in cases {
        let dir = project(name, bakes);
        let err = bake(&dir, args).unwrap_err();
        assert!(err.contains(expected), "{name}: {err}");
        // Nothing is written on an error.
        assert!(!dir.join("baked").exists(), "{name}");
        std::fs::remove_dir_all(dir).ok();
    }
}
