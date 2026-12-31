//! `frame_bench` — a headless MACRO benchmark of the interpreter's real
//! per-frame cost under the engine prelude.
//!
//! # Why this exists (vs the other two numbers)
//!
//! - The `functor-lang bench` micro-suite (`functor-lang/benches/README.md`) times language
//!   micro-ops under the plain prelude. It is the right tool for isolating a
//!   language change, but a derived estimate from it has twice misjudged what
//!   a real game pays per frame.
//! - The windowed runtime's `draw_us` telemetry inflates ~2x on sub-saturated
//!   scenes (vsync idle time plus DVFS downclocking between frames), so it
//!   cannot be trusted for perf work either.
//!
//! This harness is the honest middle: it loads a game-shaped program under the
//! REAL engine prelude ([`functor_runtime_common::functor_lang_prelude::FunctorHost`] — the
//! same `Scene.*`/`Camera3D.*`/`Frame.*` host both shells use) and calls its
//! `draw` back-to-back in a tight loop at full clock. No GL, no window, no
//! GPU — pure CPU, runnable by an agent or CI box.
//!
//! # The workload
//!
//! A hermetic, embedded `.fun` program modeled on `examples/synthwave/game.fun`'s
//! draw: a `List.grid` heightmap whose per-cell closure does a few `Math.sin`
//! calls, plus typical scene construction (sphere + quad + group + camera).
//! It is deliberately NOT the live example file — the example can change under
//! the bench. Parameterized by grid side; default sizes 20x20 / 40x40 / 56x56
//! (400 / 1600 / 3136 cells; 40x40 is synthwave's shipped resolution).
//!
//! # What it reports
//!
//! Per grid size: us/frame (min + median over a FIXED number of timed frames,
//! so every run and both sides of an A/B draw from the same sample count),
//! derived us/cell (from the min — under background load the median inflates
//! far more), and — the deterministic, future-gateable number — allocations
//! and bytes per frame via a counting `#[global_allocator]` local to this
//! binary. Wall time is noisy; alloc counts are exactly reproducible
//! run-to-run. A "frame" here mirrors the producers' render path: the `draw`
//! call plus `Frame` extraction and the retained `last_frame` clone the shells
//! perform (their GL rendering of that frame is out of scope by design).
//! Report-only: no thresholds, no CI gate (see the micro-suite README for why
//! raw perf thresholds flake on shared hardware).
//!
//! The counting allocator stays enabled during timing; its two relaxed
//! fetch-adds per allocation cost a few percent on this alloc-heavy workload,
//! identically on both sides of an A/B.
//!
//! # Run it
//!
//! ```sh
//! cargo run -q --release -p functor_runtime_common --example frame_bench
//! cargo run -q --release -p functor_runtime_common --example frame_bench -- 40 80   # grid sides
//! cargo run -q --release -p functor_runtime_common --example frame_bench -- paints  # instance paints
//! cargo run -q --release -p functor_runtime_common --example frame_bench -- raycast # Instance.raycast
//! cargo run -q --release -p functor_runtime_common --example frame_bench -- particles # Scene.particles
//! cargo run -q --release -p functor_runtime_common --example frame_bench -- text3d  # Scene.text labels
//! cargo run -q --release -p functor_runtime_common --example frame_bench -- lines   # Scene.polyline
//! ```
//!
//! Always `--release` — a debug interpreter is many times slower and not
//! representative (the binary prints a loud warning if you forget). To A/B a
//! change, run on the base ref and on your branch on the same machine and
//! compare (2-3 runs each side); the alloc columns are exact, the time columns
//! carry a few percent of noise.

use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use functor_lang::Value;
use functor_runtime_common::functor_lang_prelude::{frame_value, FunctorHost};
use functor_runtime_common::Frame;

// --- Counting allocator (this binary only) --------------------------------
//
// Counts every allocation and its size on top of the system allocator.
// Relaxed atomics: the bench is single-threaded and only reads deltas between
// two points on the same thread. `realloc`/`alloc_zeroed` delegate to `System`
// (NOT the default alloc+copy fallback) so timing behavior matches a normal
// build; each counts as one allocation of the new size.

static ALLOC_COUNT: AtomicU64 = AtomicU64::new(0);
static ALLOC_BYTES: AtomicU64 = AtomicU64::new(0);

struct CountingAlloc;

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOC_COUNT.fetch_add(1, Relaxed);
        ALLOC_BYTES.fetch_add(layout.size() as u64, Relaxed);
        System.alloc(layout)
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOC_COUNT.fetch_add(1, Relaxed);
        ALLOC_BYTES.fetch_add(layout.size() as u64, Relaxed);
        System.alloc_zeroed(layout)
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOC_COUNT.fetch_add(1, Relaxed);
        ALLOC_BYTES.fetch_add(new_size as u64, Relaxed);
        System.realloc(ptr, layout, new_size)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

// --- The workload ----------------------------------------------------------

/// The synthwave-shaped frame, with the grid side formatted in. Modeled on
/// `examples/synthwave/game.fun` (hermetic copy — see the module docs): the
/// same resolution-independent height field, texture bindings, and scene
/// shape (terrain heightmap + sun sphere + sky quad + first-person camera).
fn workload(side: u32) -> String {
    format!(
        r#"
let rows = {side}.0
let cols = {side}.0
let refRes = 80.0
let rowScale = refRes / rows
let colScale = refRes / cols
let terrainSize = 160.0
let scrollSpeed = 4.0

let terrainHeight = (phase: float, r: float, c: float): float =>
  let z = r * rowScale + phase in
  let x = c * colScale in
  Math.sin(z * 0.35) * 1.6
    + Math.sin(z * 0.16 + x * 0.10) * 1.1
    + Math.sin(x * 0.22) * 0.5
    + 2.0

let gridTexture = Texture.file("grid-neon.png")
let skyTexture = Texture.file("sky.png")

let init = 0.0

let tick = (m: float, dt: float, tts: float) => m

let draw = (m: float, tts: float) =>
  let phase = tts * scrollSpeed in
  let terrain =
    Scene.heightmap(List.grid((r, c) => terrainHeight(phase, r, c), rows, cols))
    |> Scene.scaleXYZ(terrainSize, 1.0, terrainSize)
    |> Scene.translate(Vec3.make(0.0, -2.0, 0.0))
    |> Scene.emissiveTexture(gridTexture) in
  let sun =
    Scene.sphere()
    |> Scene.scale(16.0)
    |> Scene.translate(Vec3.make(0.0, 9.0, 78.0))
    |> Scene.emissive(Color.rgb(1.0, 0.82, 0.6)) in
  let sky =
    Scene.quad()
    |> Scene.scaleXYZ(500.0, 280.0, 1.0)
    |> Scene.translate(Vec3.make(0.0, 60.0, 84.0))
    |> Scene.emissiveTexture(skyTexture) in
  let scene = Scene.group([sky, sun, terrain]) in
  Frame.create(
    Camera3D.firstPerson(
      Vec3.make(0.0, 5.0, -12.0),
      Angle.radians(0.0), Angle.radians(-0.05), Angle.degrees(70.0)),
    scene)
"#
    )
}

/// A text-bearing 2D frame: `lines` rows of `columns` characters drawn with
/// `Sprite.text`, plus a measured panel behind them, in a `Frame.create2D`
/// sprite pass.
///
/// This is a NEW workload, not a variant of the one above — text draws no 3D
/// scene, so the two tables are not comparable to each other. Its purpose is to
/// price glyph expansion: every visible glyph lowers to its own quad + material
/// during `Frame.create2D`, so `allocs/frame` here scales with glyph count and
/// is the number to watch when that expansion is optimized (batching is the
/// named follow-up in `docs/2d-presentation.md`).
fn text_workload(columns: u32, lines: u32) -> String {
    // A fixed, repeating ASCII line — content is irrelevant to cost as long as
    // every character is a visible glyph, which is the worst case.
    let line: String = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"
        .chars()
        .cycle()
        .take(columns as usize)
        .collect();
    let rows: Vec<String> = (0..lines)
        .map(|row| {
            format!(
                "    Sprite.text(Color.rgb(0.8, 0.9, 1.0), 0.6, \"{line}\") \
                 |> Sprite.moveY({}.0 - {row}.0 * 0.7),",
                lines / 2
            )
        })
        .collect();
    format!(
        r#"
let caption = "{line}"

let init = 0.0

let tick = (m: float, dt: float, tts: float) => m

let draw = (m: float, tts: float) =>
  let box = Sprite.measure(0.6, caption) in
  Sprite.group([
    Sprite.rectangle(Color.rgb(0.08, 0.05, 0.16), box.width + 1.0, box.height + 1.0),
{}
  ])
  |> Frame.create2D(Camera2D.create(64.0, 36.0))
"#,
        rows.join("\n")
    )
}

/// A filled-shape 2D frame: `count` circles, convex polygons, and lines in a
/// `Frame.create2D` sprite pass.
///
/// Like the text workload this is a NEW workload, priced per shape. What it
/// measures is the CPU side of lowering: a circle expands to a 32-point unit ring
/// during `Frame.create2D`, which is where its allocations come from. The GPU
/// side (one draw call per shape, and the vertex re-upload that same-vertex-count
/// polygons share) is invisible here — see the note the `shapes` header prints.
fn shape_workload(count: u32) -> String {
    let shapes: Vec<String> = (0..count)
        .map(|i| {
            let t = i as f32 * 0.37;
            match i % 3 {
                0 => format!(
                    "    Sprite.circle(Color.rgb(1.0, 0.4, 0.8), {:.2}) \
                     |> Sprite.move({:.2}, {:.2}),",
                    0.4 + (i % 5) as f32 * 0.2,
                    t.cos() * 12.0,
                    t.sin() * 7.0
                ),
                1 => format!(
                    "    Sprite.polygon(Color.rgb(0.6, 1.0, 0.45), [\
                     {{ x: {:.2}, y: {:.2} }}, {{ x: {:.2}, y: {:.2} }}, \
                     {{ x: {:.2}, y: {:.2} }}]),",
                    t.cos() * 12.0,
                    t.sin() * 7.0,
                    t.cos() * 12.0 + 1.4,
                    t.sin() * 7.0,
                    t.cos() * 12.0,
                    t.sin() * 7.0 + 1.1
                ),
                _ => format!(
                    "    Sprite.line(Color.rgb(0.35, 0.95, 1.0), 0.12, \
                     {{ x: {:.2}, y: {:.2} }}, {{ x: {:.2}, y: {:.2} }}),",
                    t.cos() * 12.0,
                    t.sin() * 7.0,
                    t.cos() * 12.0 + 2.0,
                    t.sin() * 7.0 + 1.5
                ),
            }
        })
        .collect();
    format!(
        r#"
let init = 0.0

let tick = (m: float, dt: float, tts: float) => m

let draw = (m: float, tts: float) =>
  Sprite.group([
{}
  ])
  |> Frame.create2D(Camera2D.create(32.0, 18.0))
"#,
        shapes.join("\n")
    )
}

// --- The harness -----------------------------------------------------------

/// Warmup wall-clock before timing begins (caches / branch predictor).
const WARMUP: Duration = Duration::from_millis(300);
/// Timed frames per size. FIXED (not a wall-clock budget) so every run — and
/// both sides of an A/B — draws from the same number of samples; a time
/// budget would hand faster runs more chances at an anomalously low min.
const SAMPLES: usize = 200;
/// Frames the alloc counters are averaged over (they are deterministic, so
/// this only guards against a miscount, not noise).
const ALLOC_FRAMES: u64 = 5;

struct SizeResult {
    side: u32,
    cells: u64,
    min_us: f64,
    median_us: f64,
    allocs_per_frame: u64,
    bytes_per_frame: u64,
}

/// Parse + lower + load a workload under the engine prelude.
fn load_source(src: &str) -> (functor_lang::Session, Value) {
    load_with_contracts(src, false)
}

fn load_with_contracts(src: &str, erase: bool) -> (functor_lang::Session, Value) {
    let mut module = functor_lang::lower(functor_lang::parse(src).expect("workload parses"))
        .expect("workload lowers");
    if erase {
        module.erase_contracts();
    }
    let session = functor_lang::Session::load(&module, &mut FunctorHost)
        .unwrap_or_else(|f| panic!("workload load failed: {}", f.error.message));
    let model = session.global("init").expect("workload defines init");
    (session, model)
}

/// One `draw(model, tts)` frame, mirroring the producers' render path: call
/// `draw`, extract the `Frame`, and clone it into a retained slot exactly as
/// the shells' `last_frame` does — so extraction + clone cost is part of the
/// measured frame, and a non-Frame return fails loudly instead of being timed
/// as garbage. Fixed `tts` keeps the frame — and therefore the alloc counts —
/// byte-for-byte identical across iterations and runs.
fn draw_frame(session: &functor_lang::Session, model: &Value, last_frame: &mut Option<Frame>) {
    let value = session
        .call(
            "draw",
            functor_runtime_common::functor_lang_producer::draw_args(
                session,
                "draw",
                model.clone(),
                1.0,
                0.0,
            ),
            &mut FunctorHost,
        )
        .unwrap_or_else(|e| panic!("draw failed: {}", e.message));
    let frame = frame_value(&value).unwrap_or_else(|| {
        panic!(
            "draw must return Frame.create(camera, scene), got {}",
            value.kind_name()
        )
    });
    *last_frame = Some(frame.clone());
    black_box(last_frame);
}

/// The measured columns for one workload source: wall time (min + median over
/// `SAMPLES` frames) and the deterministic alloc counters.
struct Measured {
    min_us: f64,
    median_us: f64,
    allocs_per_frame: u64,
    bytes_per_frame: u64,
}

fn bench_source(src: &str) -> Measured {
    measure(load_source(src))
}

fn measure((session, model): (functor_lang::Session, Value)) -> Measured {
    let mut last_frame: Option<Frame> = None;

    // Warmup.
    let warm_start = Instant::now();
    while warm_start.elapsed() < WARMUP {
        draw_frame(&session, &model, &mut last_frame);
    }

    // Allocations per frame (deterministic; averaged only as a self-check).
    let count_before = ALLOC_COUNT.load(Relaxed);
    let bytes_before = ALLOC_BYTES.load(Relaxed);
    for _ in 0..ALLOC_FRAMES {
        draw_frame(&session, &model, &mut last_frame);
    }
    let allocs_per_frame = (ALLOC_COUNT.load(Relaxed) - count_before) / ALLOC_FRAMES;
    let bytes_per_frame = (ALLOC_BYTES.load(Relaxed) - bytes_before) / ALLOC_FRAMES;

    // Timed phase: per-frame wall time over a fixed sample count (frames are
    // ms-scale, so per-call Instant reads are far above clock resolution).
    let mut samples_ns: Vec<u128> = Vec::with_capacity(SAMPLES);
    for _ in 0..SAMPLES {
        let start = Instant::now();
        draw_frame(&session, &model, &mut last_frame);
        samples_ns.push(start.elapsed().as_nanos());
    }
    samples_ns.sort_unstable();

    Measured {
        min_us: samples_ns[0] as f64 / 1_000.0,
        median_us: samples_ns[samples_ns.len() / 2] as f64 / 1_000.0,
        allocs_per_frame,
        bytes_per_frame,
    }
}

// One contract per terrain cell. Erasing it must restore the plain draw's
// allocation counts. The checked run verifies the workload exercises the clauses.
fn bench_contracts() {
    let plain = workload(40);
    let guarded = plain.replace("c: float): float =>", "c: float): float requires r >= 0.0 ensures result < 100.0 =>");
    assert_ne!(plain, guarded);
    let baseline = bench_source(&plain);
    let erased = measure(load_with_contracts(&guarded, true));
    let checked = bench_source(&guarded);
    let counts = |m: &Measured| (m.allocs_per_frame, m.bytes_per_frame);
    for (label, m) in [("plain", &baseline), ("erased", &erased), ("checked", &checked)] {
        println!("{label}: {:.1} us/frame, {} allocs/frame, {} bytes/frame", m.min_us, m.allocs_per_frame, m.bytes_per_frame);
    }
    assert_eq!(counts(&baseline), counts(&erased));
}

fn bench_size(side: u32) -> SizeResult {
    let m = bench_source(&workload(side));
    SizeResult {
        side,
        cells: side as u64 * side as u64,
        min_us: m.min_us,
        median_us: m.median_us,
        allocs_per_frame: m.allocs_per_frame,
        bytes_per_frame: m.bytes_per_frame,
    }
}

/// `tick` is the identity in this workload, so this is pure entry-point call
/// overhead — reported once for completeness (it does not depend on the grid).
fn bench_tick(side: u32) -> f64 {
    let (session, model) = load_source(&workload(side));
    let call = |n: u64| {
        let start = Instant::now();
        for _ in 0..n {
            let value = session
                .call(
                    "tick",
                    vec![model.clone(), Value::Number(0.016), Value::Number(1.0)],
                    &mut FunctorHost,
                )
                .unwrap_or_else(|e| panic!("tick failed: {}", e.message));
            black_box(value);
        }
        start.elapsed()
    };
    call(1_000); // warmup
    call(10_000).as_nanos() as f64 / 10_000.0 / 1_000.0 // us/call
}

/// The always-on frame telemetry (`GET /frames`): one span per sim stage, the
/// snapshot drain, and one ring push — what every shell frame adds. Returns
/// (ns/frame, allocs/frame); allocs must stay 0.
fn bench_telemetry() -> (f64, f64) {
    use functor_runtime_common::frame_telemetry::{self as telemetry, FrameRecord, SimStage};
    let mut ring = telemetry::FrameTelemetry::new(60.0);
    let mut frame = |n: u64| {
        for stage in [
            SimStage::Update,
            SimStage::Tick,
            SimStage::Physics,
            SimStage::PhysicsReconcile,
            SimStage::PhysicsStep,
            SimStage::Draw,
        ] {
            drop(telemetry::span(stage));
        }
        let mut record = FrameRecord { frame: n, ..FrameRecord::default() };
        record.set_sim(0, &telemetry::take_sim());
        black_box(ring.push(record));
    };
    (0..1_000).for_each(&mut frame); // warmup
    const FRAMES: u64 = 100_000;
    let allocs = ALLOC_COUNT.load(Relaxed);
    let start = Instant::now();
    (0..FRAMES).for_each(&mut frame);
    let ns = start.elapsed().as_nanos() as f64 / FRAMES as f64;
    (ns, (ALLOC_COUNT.load(Relaxed) - allocs) as f64 / FRAMES as f64)
}

/// The 2D text table: cost as a function of glyphs on screen. Reported
/// per-glyph as well as per-frame, since glyph count is the thing a game
/// controls.
fn bench_text() {
    println!("frame_bench: headless per-frame cost under the engine prelude (no GL)");
    println!("workload: Sprite.text 2D pass — a measured panel plus N lines of text");
    println!("NOTE: a NEW workload, not comparable to the synthwave table; it draws no 3D scene.");
    println!("NOTE: CPU only. This cannot see the GPU cost of one draw call per glyph.");
    println!();
    println!(
        "{:>7} {:>9} {:>15} {:>15} {:>10} {:>13} {:>12}",
        "glyphs", "layout", "us/frame(min)", "us/frame(med)", "us/glyph", "allocs/frame",
        "bytes/frame"
    );
    // 20 glyphs ~ a score line; 400 ~ a dense HUD; 1500 ~ a full screen of text.
    for (columns, lines) in [(20, 1), (40, 10), (60, 25)] {
        let glyphs = columns as u64 * lines as u64;
        let m = bench_source(&text_workload(columns, lines));
        println!(
            "{:>7} {:>9} {:>15.1} {:>15.1} {:>10.3} {:>13} {:>12}",
            glyphs,
            format!("{columns}x{lines}"),
            m.min_us,
            m.median_us,
            m.min_us / glyphs as f64,
            m.allocs_per_frame,
            m.bytes_per_frame,
        );
    }
}

/// The filled-shape table: cost as a function of shapes on screen.
fn bench_shapes() {
    println!("frame_bench: headless per-frame cost under the engine prelude (no GL)");
    println!("workload: Sprite.circle / polygon / line in a 2D pass (equal thirds)");
    println!("NOTE: a NEW workload, not comparable to the synthwave table; it draws no 3D scene.");
    println!("NOTE: CPU only — one draw call per shape, and the vertex re-upload that");
    println!("      same-vertex-count polygons share, are both invisible here.");
    println!();
    println!(
        "{:>7} {:>15} {:>15} {:>10} {:>13} {:>12}",
        "shapes", "us/frame(min)", "us/frame(med)", "us/shape", "allocs/frame", "bytes/frame"
    );
    for count in [12, 120, 600] {
        let m = bench_source(&shape_workload(count));
        println!(
            "{:>7} {:>15.1} {:>15.1} {:>10.3} {:>13} {:>12}",
            count,
            m.min_us,
            m.median_us,
            m.min_us / count as f64,
            m.allocs_per_frame,
            m.bytes_per_frame,
        );
    }
}

/// A line through `count` points, made anew every frame, drawn `mode`'s way.
fn line_workload(count: u32, mode: &str) -> String {
    let scene = match mode {
        "points" => "Scene.group([]) |> Scene.emissive(paint)",
        "line" => "Scene.polyline(0.1, path) |> Scene.emissive(paint)",
        _ => unreachable!(),
    };
    format!(
        r#"
let paint = Color.rgb(0.3, 0.8, 0.9)
let init = 0.0
let tick = (m: float, dt: float, tts: float) => m
let draw = (m: float, tts: float) =>
  let path = List.range({count}.0) |> List.map((i) => Vec3.make(i * 0.1, Math.sin(i * 0.2 + tts), 0.0)) in
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 0.0, -20.0), Vec3.make(0.0, 0.0, 0.0)),
    {scene})
"#
    )
}

/// The line table: a polyline rebuilt every frame, beside making its points.
fn bench_lines() {
    println!("frame_bench: headless per-frame cost under the engine prelude (no GL)");
    println!("workload: one line, its points made anew every frame");
    println!("  points = making the points, no line");
    println!("  line   = and Scene.polyline through them");
    println!("NOTE: CPU only; the upload (2304 B/segment, 1728 B for the ends) is not seen.");
    println!();
    println!(
        "{:>7} {:>7} {:>15} {:>15} {:>13} {:>12}",
        "points", "mode", "us/frame(min)", "us/frame(med)", "allocs/frame", "bytes/frame"
    );
    for count in [2, 20, 200, 1000] {
        for mode in ["points", "line"] {
            let m = bench_source(&line_workload(count, mode));
            println!(
                "{:>7} {:>7} {:>15.1} {:>15.1} {:>13} {:>12}",
                count, mode, m.min_us, m.median_us, m.allocs_per_frame, m.bytes_per_frame
            );
        }
    }
}

/// The instanced-paint workload: a `side`×`side` grid of lit cubes whose
/// light changes every frame, drawn `mode`'s way. The instance list is a
/// top-level def (built once) in every mode but `rebuild`.
fn paint_workload(side: u32, mode: &str) -> String {
    let scene = match mode {
        // The way without paints: re-tint every instance each frame.
        "rebuild" => "Scene.instanced(spots |> List.zip(dists) |> List.map((pair) => \
             match pair with | (spot, d) => \
               let g = glowAt(d, tts) in spot |> Instance.tint(Color.rgb(g, g, g))))",
        "paint" => "Scene.instancedPaint(spots, Bytes.fromF32le(dists |> List.concatMap((d) => \
             [1.0, 1.0, 1.0, glowAt(d, tts)])))",
        "static" => "Scene.instancedPaint(spots, still)",
        _ => unreachable!(),
    };
    format!(
        r#"
let side = {side}.0
let cells = List.range(side * side)
let spots = cells |> List.map((i) =>
  Instance.trs(Vec3.make(Math.mod(i, side), 0.0, Math.floor(i / side)), Angle.degrees(0.0), 0.8, 1.0, 0.8))
let dists = cells |> List.map((i) =>
  let x = Math.mod(i, side) - side / 2.0 in
  let z = Math.floor(i / side) - side / 2.0 in
  Math.sqrt(x * x + z * z))
let still = Bytes.fromF32le(dists |> List.concatMap((d) => [1.0, 1.0, 1.0, 0.0]))
let glowAt = (d: float, tts: float): float => 0.5 + 0.5 * Math.sin(d * 0.5 - tts * 3.0)

let init = 0.0
let tick = (m: float, dt: float, tts: float) => m

let draw = (m: float, tts: float) =>
  let city = Scene.cube() |> Scene.lit(Color.rgb(0.3, 0.5, 0.9)) |> {scene} in
  Frame.create(
    Camera3D.firstPerson(Vec3.make(0.0, 20.0, -20.0),
      Angle.radians(0.0), Angle.degrees(-30.0), Angle.degrees(70.0)),
    city)
"#
    )
}

/// The paint table: per-frame cost of changing every copy's light at N
/// copies — rebuilding the instance list vs a paint stream vs no change.
fn bench_paints() {
    println!("frame_bench: headless per-frame cost under the engine prelude (no GL)");
    println!("workload: a grid of lit instanced cubes whose light changes every frame");
    println!("  rebuild = Scene.instanced, every instance re-tinted each frame");
    println!("  paint   = Scene.instancedPaint, static instances + per-frame paint bytes");
    println!("  static  = Scene.instancedPaint, static instances + static paints");
    println!("NOTE: CPU only; GL uploads (52 B/copy for instances, 16 B/copy for paints) not seen.");
    println!();
    println!(
        "{:>7} {:>8} {:>15} {:>15} {:>10} {:>13} {:>12}",
        "copies", "mode", "us/frame(min)", "us/frame(med)", "us/copy", "allocs/frame", "bytes/frame"
    );
    for side in [32, 100] {
        let copies = side * side;
        for mode in ["rebuild", "paint", "static"] {
            let m = bench_source(&paint_workload(side, mode));
            println!(
                "{:>7} {:>8} {:>15.1} {:>15.1} {:>10.3} {:>13} {:>12}",
                copies,
                mode,
                m.min_us,
                m.median_us,
                m.min_us / copies as f64,
                m.allocs_per_frame,
                m.bytes_per_frame,
            );
        }
    }
}

/// `count` chips, `age` seconds after they were thrown, placed `mode`'s way.
fn particle_workload(count: u32, age: f64, mode: &str) -> String {
    let chips = match mode {
        // Worked out in the game each frame: a flight and a turn, not even a bounce.
        "instances" => "Scene.instanced(born |> List.map((c) =>
             Instance.at(Vec3.make(c.x + t * c.vx, Math.max(0.05, c.y + t * c.vy - 4.9 * t * t), 0.0))
               |> Instance.scaleXYZ(0.1, 0.06, 0.03) |> Instance.rotateX(Angle.radians(t * c.spin))
               |> Instance.tint(white)))",
        "particles" => "Scene.particles(t, motion, chips)",
        "thrown" => "Scene.particles(t, motion, born |> List.map(chip))",
        _ => unreachable!(),
    };
    format!(
        r#"
let white = Color.rgb(1.0, 1.0, 1.0)
let born = List.range({count}.0) |> List.map((i) =>
  {{ x: Math.mod(i, 40.0) * 0.1, y: 1.5, vx: Math.sin(i), vy: 2.0 + Math.cos(i), spin: 9.0 * Math.sin(i * 1.7) }})
let motion = Particle.motion() |> Particle.gravity(9.8)
let chip = (c) => Instance.at(Vec3.make(c.x, c.y, 0.0)) |> Instance.scaleXYZ(0.1, 0.06, 0.03)
  |> Particle.thrown(Vec3.make(c.vx, c.vy, 0.0), Angle.radians(c.spin), 0.0, 5.0) |> Particle.landsAt(0.0)
let chips = born |> List.map(chip)
let init = 0.0
let tick = (m: float, dt: float, tts: float) => m
let draw = (m: float, tts: float) =>
  let t = {age} + 0.001 * Math.mod(tts, 1.0) in
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 2.0, -9.0), Vec3.make(0.0, 1.0, 0.0)),
    Scene.cube() |> Scene.lit(white) |> {chips})
"#
    )
}

/// The particle table: chips placed by the game each frame, or by the engine.
fn bench_particles() {
    println!("frame_bench: headless per-frame cost under the engine prelude (no GL)");
    println!("  instances = Scene.instanced, each chip's flight worked out in the game");
    println!("  particles = Scene.particles, the list held; bounces and rest included");
    println!("  thrown    = Scene.particles, every chip thrown anew each frame");
    println!();
    println!(
        "{:>7} {:>7} {:>10} {:>15} {:>15} {:>13} {:>12}",
        "copies", "age", "mode", "us/frame(min)", "us/frame(med)", "allocs/frame", "bytes/frame"
    );
    for count in [200, 2000] {
        // In flight, bouncing, at rest.
        for age in [0.2, 0.9, 4.0] {
            for mode in ["instances", "particles", "thrown"] {
                let m = bench_source(&particle_workload(count, age, mode));
                println!(
                    "{:>7} {:>7} {:>10} {:>15.1} {:>15.1} {:>13} {:>12}",
                    count, age, mode, m.min_us, m.median_us, m.allocs_per_frame, m.bytes_per_frame
                );
            }
        }
    }
}

/// The pick workload: `queries` `Instance.raycast`s per frame against a
/// `side`×`side` grid of boxes held in a top-level list.
fn raycast_workload(side: u32, queries: u32) -> String {
    format!(
        r#"
let side = {side}.0
let boxes = List.range(side * side) |> List.map((i) =>
  Instance.trs(Vec3.make(Math.mod(i, side), 0.5, Math.floor(i / side)), Angle.degrees(0.0), 0.8, 1.0, 0.8))
let rays = List.range({queries}.0) |> List.map((k) =>
  {{ origin: Vec3.make(k * 0.37, 50.0, k * 0.21), direction: Vec3.make(0.1, -1.0, 0.05) }})
let init = 0.0
let tick = (m: float, dt: float, tts: float) => m
let draw = (m: float, tts: float) =>
  let hits = rays |> List.map((r) => Instance.raycast(r, boxes)) in
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 5.0, -5.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.cube() |> Scene.translate(Vec3.make(List.length(hits) * 0.0, 0.0, 0.0)))
"#
    )
}

/// The pick table: time per `Instance.raycast` against N boxes.
fn bench_raycast() {
    println!("frame_bench: Instance.raycast — one ray against every box (brute force)");
    println!("workload: 100 queries per frame against a held side×side grid of boxes");
    println!();
    println!(
        "{:>7} {:>15} {:>12} {:>13} {:>12}",
        "boxes", "us/query(min)", "ns/box", "allocs/frame", "bytes/frame"
    );
    let queries = 100;
    for side in [32, 100, 317] {
        let boxes = side * side;
        let m = bench_source(&raycast_workload(side, queries));
        let per_query = m.min_us / queries as f64;
        println!(
            "{:>7} {:>15.2} {:>12.2} {:>13} {:>12}",
            boxes,
            per_query,
            per_query * 1000.0 / boxes as f64,
            m.allocs_per_frame,
            m.bytes_per_frame,
        );
    }
}

/// The 3D text workload: `count` short facing labels (`Scene.text`) over a
/// grid, rebuilt in `draw` every frame as a game's labels would be.
fn text3d_workload(count: u32) -> String {
    format!(
        r#"
let ids = List.range({count}.0)
let init = 0.0
let tick = (m: float, dt: float, tts: float) => m
let label = (i: float) =>
  Scene.text($"lot {{i}}") |> Scene.scale(0.3) |> Scene.facing
  |> Scene.translate(Vec3.make(Math.mod(i, 32.0), 1.0, Math.floor(i / 32.0)))
let draw = (m: float, tts: float) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(16.0, 20.0, -20.0), Vec3.make(16.0, 0.0, 16.0)),
    Scene.group(ids |> List.map(label)) |> Scene.emissive(Color.rgb(1.0, 1.0, 1.0)))
"#
    )
}

/// The 3D text table: per-frame cost of N labels — the interpreter's scene
/// build, and the renderer's per-pass vertex fill (GL-free) for them.
fn bench_text3d() {
    use functor_runtime_common::text_layout::{self, TextLayout};
    use functor_runtime_common::{build_text_vertices, TextDraw};
    println!("frame_bench: Scene.text — N short facing labels rebuilt in draw each frame");
    println!("  scene    = the draw call + Frame extraction (interpreter, layout cached)");
    println!("  vertices = the renderer's per-pass vertex fill for the batch (no GL)");
    println!();
    println!(
        "{:>7} {:>15} {:>13} {:>12} {:>14} {:>12}",
        "labels", "us/frame(min)", "allocs/frame", "bytes/frame", "vertices us", "vertex allocs"
    );
    for count in [100u32, 1000] {
        let m = bench_source(&text3d_workload(count));
        let draws: Vec<TextDraw> = (0..count)
            .map(|i| TextDraw {
                quads: text_layout::layout(&format!("lot {i}"), TextLayout::LABEL).quads,
                xform: cgmath::Matrix4::from_translation(cgmath::vec3(i as f32, 1.0, 0.0)),
                color: [1.0; 4],
            })
            .collect();
        let mut vertices = Vec::new();
        build_text_vertices(&draws, &mut vertices);
        let before = ALLOC_COUNT.load(Relaxed);
        let mut best = Duration::MAX;
        for _ in 0..200 {
            let start = Instant::now();
            build_text_vertices(&draws, &mut vertices);
            best = best.min(start.elapsed());
        }
        let vertex_allocs = (ALLOC_COUNT.load(Relaxed) - before) / 200;
        println!(
            "{:>7} {:>15.1} {:>13} {:>12} {:>14.1} {:>12}",
            count,
            m.min_us,
            m.allocs_per_frame,
            m.bytes_per_frame,
            best.as_secs_f64() * 1e6,
            vertex_allocs,
        );
    }
}

fn main() {
    if cfg!(debug_assertions) {
        eprintln!("========================================================================");
        eprintln!("WARNING: debug build — the interpreter is many times slower than");
        eprintln!("release and these numbers are NOT representative. Re-run with:");
        eprintln!("  cargo run -q --release -p functor_runtime_common --example frame_bench");
        eprintln!("========================================================================");
    }

    // Optional args: grid sides (NxN). Default 20 / 40 / 56 = 400 / 1600 /
    // 3136 cells; 40 is examples/synthwave's shipped resolution.
    let args: Vec<String> = std::env::args().skip(1).collect();

    // `text` selects the 2D text workload instead (a separate table — the two
    // are not comparable to each other).
    if args.first().is_some_and(|a| a == "contracts") {
        bench_contracts();
        return;
    }
    if args.first().is_some_and(|a| a == "text") {
        bench_text();
        return;
    }
    if args.first().is_some_and(|a| a == "text3d") {
        bench_text3d();
        return;
    }
    if args.first().is_some_and(|a| a == "shapes") {
        bench_shapes();
        return;
    }
    if args.first().is_some_and(|a| a == "lines") {
        bench_lines();
        return;
    }
    if args.first().is_some_and(|a| a == "paints") {
        bench_paints();
        return;
    }
    if args.first().is_some_and(|a| a == "particles") {
        bench_particles();
        return;
    }
    if args.first().is_some_and(|a| a == "raycast") {
        bench_raycast();
        return;
    }

    let sides: Vec<u32> = if args.is_empty() {
        vec![20, 40, 56]
    } else {
        args.iter()
            .map(|a| {
                let side: u32 = a.parse().unwrap_or(0);
                // Scene.heightmap needs at least 2x2; List.grid caps total
                // cells at 1,000,000, so the largest square side is 1000.
                if !(2..=1000).contains(&side) {
                    eprintln!("frame_bench: expected grid sides in 2..=1000, got `{a}`");
                    std::process::exit(2);
                }
                side
            })
            .collect()
    };

    println!("frame_bench: headless per-frame cost under the engine prelude (no GL)");
    println!("workload: synthwave-shaped draw (modeled on examples/synthwave/game.fun)");
    println!();
    println!(
        "{:>7} {:>7} {:>15} {:>15} {:>9} {:>13} {:>12}",
        "cells", "grid", "us/frame(min)", "us/frame(med)", "us/cell", "allocs/frame", "bytes/frame"
    );
    for &side in &sides {
        let r = bench_size(side);
        println!(
            "{:>7} {:>7} {:>15.1} {:>15.1} {:>9.2} {:>13} {:>12}",
            r.cells,
            format!("{}x{}", r.side, r.side),
            r.min_us,
            r.median_us,
            // Derived from MIN: under background load the median inflates far
            // more, and per-cell cost is the A/B slope to trust.
            r.min_us / r.cells as f64,
            r.allocs_per_frame,
            r.bytes_per_frame,
        );
    }
    println!();
    println!(
        "tick (identity model pass-through): {:.2} us/call",
        bench_tick(sides[0])
    );
    let (ns, allocs) = bench_telemetry();
    println!("frame telemetry (6 stage spans + ring push): {ns:.0} ns/frame, {allocs} allocs/frame");
}
