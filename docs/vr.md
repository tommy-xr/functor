# VR / XR track — status

Functor on headsets, built as a train of small PRs (2026-07-03/04). Two devices,
one architecture: the **Xreal One** as a desktop 3DoF stereo dev display, and
the **Quest 3** as the real standalone target. The through-line is Functor's
existing principles doing the heavy lifting: `draw` is a pure `Frame`, so
stereo is "render it twice with shell-supplied cameras"; Functor Lang games are text
interpreted at runtime, so the headset runtime is a **tool APK built once** and
games deploy over the network.

## Milestones

| PR | What | Status |
| --- | --- | --- |
| [#175](https://github.com/tommy-xr/functor/pull/175) | `--stereo-sbs`: side-by-side stereo in functor-runner (`Camera::stereo_eyes`, `render_frame` takes the camera explicitly) | merged |
| [#177](https://github.com/tommy-xr/functor/pull/177) | `--xreal-tracking`: Xreal One 3DoF head tracking — IMU over TCP (the glasses expose a USB network interface; no drivers), gyro-bias calibration + Mahony fusion, head rotation composed onto the game camera in its local basis | merged |
| [#185](https://github.com/tommy-xr/functor/pull/185) | Axis remap corrected from a live wear-test (raw sensor frame is right/down/forward — the optical convention; the first guess was an improper det −1 transform, which mirrors gyro vs accel) + auto/yaw-only recenter | merged |
| [#183](https://github.com/tommy-xr/functor/pull/183) | Network hot-reload: `POST /reload-source`, `--debug-bind`, and `functor push <addr> [--watch]` | merged |
| [#189](https://github.com/tommy-xr/functor/pull/189) | Quest OpenXR shell: EGL/GLES 3.2, per-eye sRGB swapchains, head-pose cameras, shared renderer | merged |
| [#428](https://github.com/tommy-xr/functor/pull/428) | Embedded Functor Lang producer: the tool APK interprets pushed games directly | merged |
| [#430](https://github.com/tommy-xr/functor/pull/430) | Device-loopback source reload over adb forwarding | merged |
| [#431](https://github.com/tommy-xr/functor/pull/431) | `functor run vr`: launch, forward, whole-project push, watch, and log streaming | merged |
| [#437](https://github.com/tommy-xr/functor/pull/437) | Exact asymmetric OpenXR projections, fixing binocular double vision | merged; Quest 3 verified |
| [#438](https://github.com/tommy-xr/functor/pull/438) | Shared desktop/Quest debug protocol, whole-project REPL, raw stereo capture, TypeScript SDK parity, device benchmark | merged; Quest 3 verified |
| [#453](https://github.com/tommy-xr/functor/pull/453) | Compose live OpenXR head/eye tracking onto the authored `Frame.camera` rig | merged; Quest 3 verified |
| [#460](https://github.com/tommy-xr/functor/pull/460) | Push project `.glb` models, textures, and sounds through the shared debug protocol; initialize the first pushed project from `init` | merged; Quest 3 verified with synthwave textures + animated Xbot |
| [#463](https://github.com/tommy-xr/functor/pull/463) | Sample Quest Touch grip/aim poses, analog controls, and buttons into the shared typed input snapshot | ready; Quest 3 + debug/SDK verified |

## Working today on the Xreal One

```sh
functor -d examples/hello-cubes run native --stereo-sbs --xreal-tracking
```

Glasses in 3D mode (OSD → Spatial Screen → 3D Mode → Full SBS), window
fullscreened on the glasses display: head-tracked stereo, auto-recentered,
F1 to recenter. Disable the on-glasses stabilizer/anchor — the X1 chip's own
correction fights engine-side tracking. 3DoF only (yaw drifts slowly without a
magnetometer; the Xreal Eye's 6DoF is not host-accessible).

## Key decisions & findings

- **Xreal One IMU**: streams ~1kHz gyro+accel over TCP at `169.254.2.1:52998`
  (USB CDC-NCM interface, macOS-native, no handshake). Protocol + verified
  axis conventions live in `runtime/functor-runtime-desktop/src/xreal.rs`.
- **shock2quest's vendored openxrs is obsolete**: it back-ported unreleased
  GLES/Android support during a crates.io release gap; everything shipped in
  `openxr` 0.18 (Feb 2024). We use crates.io 0.21 + `android-activity`
  (replaces deprecated `ndk-glue`) + `cargo-ndk`/`cargo-apk`.
- Quest gotchas inherited from shock2quest (comments in the oculus `lib.rs`):
  manual EGL config selection, sRGB swapchains without `FRAMEBUFFER_SRGB`,
  pbuffer-backed context, two swapchains by default.
- Android builds use an isolated `CARGO_TARGET_DIR=target-android` (fingerprint
  races on the shared `target/`) and the oculus crate is its **own** cargo
  workspace (`ndk-sys` hard-fails host compiles).
- The shared shaders are gamma-naive; the Quest's sRGB swapchain will render
  brighter than desktop until the pipeline is gamma-explicit (TODO'd at
  `COLOR_FORMAT`).
- **Quest camera composition:** the first valid center-eye tracking pose maps
  to the authored `Frame.camera`. Later eye translation/rotation composes in
  that camera's local basis; authored camera changes move the rig, while
  OpenXR owns IPD/optical FOV and the camera keeps its near/far range. Verified
  on Quest 3 with raw stereo capture and a live authored-camera translation.
- **Floor-locked rig (opt-in):** that first pose includes pitch and roll, so
  by default `xr.head.y` starts at 0 whatever your height, "up" tilts if you
  looked down when it centred, and a recentre re-zeroes to the current head.
  `config`'s `Xr.floorLocked(true)` centres the rig on the floor under the
  head instead, level and yaw-only (the same lock passthrough uses, at floor
  height):
  - `Frame.camera`'s eye stands for that floor point. Keep it level and
    author it at the player's feet; the eye renders at `Frame.camera` +
    `xr.head`.
  - Rig-local `y = 0` is the floor and up is gravity, so `xr.head.y` is the
    eye's height above the floor.
  - A recentre (`ReferenceSpaceChangePending`) re-centres on the current head
    but keeps the floor, so only heading and floor position move; heights
    survive. The snapshot carries no recentre signal.
  - The floor comes from STAGE. Without STAGE (LOCAL fallback, origin at the
    head) the floor is assumed 1.6 m below the starting head, and a recentre
    re-assumes it.
  - It overrides passthrough's room lock.
  - The mapping is `functor_runtime_common::rig_reference`, unit-tested on
    desktop; device verification is pending.

- **Web pages (experimental, Quest only):** `Frame.withWebPage(target, page)`
  shows a live page, by the system's WebView, on a render target of its size.
  - Each page is a WebView on a private virtual display at the headset's
    refresh rate; its newest paint is copied into the target. Three pages at
    most; one no frame declares for 5 s closes. Pages pause while the
    headset is asleep.
  - It needs Horizon OS on Android 14. If a page's own process crashes or is
    killed for memory, Android ends the app with it.
  - The page's `pointer` hovers, and is a finger while `pressed` (a press must
    start on the page; sliding off cancels it); `scroll` is a wheel. There is no keyboard yet.
  - `zoom` is a browser's: the page is laid out again at another display
    density. `back`, `forward` and `reload` act once as they turn true.
  - Until it has content to paint (a WebView is blank white before), and on
    every other shell, the target's own `withRenderTarget` pass shows.
  - Plain `http://` works (the APK's manifest allows it), so a dev server on
    this machine does through a `reverse` port.
  - `adb logcat -s functor` has its paint rate and CPU cost every 5 s.
    `examples/web-page/quest.sh` drives one on a worn headset.

## Device-day checklist (Quest 3)

Use the **`vr-device-loop` skill** (`.claude/skills/vr-device-loop/`) for the
full, proven sequence. The short path is:

1. `npm run build:oculus:apk` (it fetches the standard Khronos Android OpenXR
   loader into `runtime/functor-runtime-oculus/lib/arm64-v8a/` when missing),
   then `adb install -r …`.
2. Run `functor -d yourgame run vr`. It uses device-loopback port 8123 through
   adb, loads every `.fun`/`.funi` plus the project's other files (models,
   textures, sounds, and data for `File.bytes`), and re-pushes changed files on
   save; any changed file hot-reloads the game, so top-level `File.bytes`
   re-reads it. Hidden entries, `dist/`, `target/`, `node_modules/`, `.gltf`
   files and symlinks out of the project aren't pushed; paths are
   case-sensitive and resolve from the entry's folder. Pushes are capped at 64 MB per file and 512 MB in total
   (`--max-file-mb`, `--max-push-mb`). Files the headset lacks, such as
   `config`'s `Config.external` prefixes (this machine's mounts), are fetched from this
   machine when the game asks for them; the game reloads once they arrive, and
   the headset keeps them for later sessions.
   A role can list host ports to `adb reverse` before the push —
   `"entries": { "vr": { "file": "scanner.fun", "reverse": [9000] } }` — so
   the game's `http://127.0.0.1:9000` reaches this machine on the headset as
   it does on desktop. Ports are 1–65535, without duplicates or 8123; other
   shells ignore the field. Like the forward, adb drops the rule on
   disconnect; re-running `run vr` recreates both.
   With the headset paired to the desktop app, `run vr --device-url
   http://127.0.0.1:<port>` (its tunnel, which `functor-app --print` lists)
   pushes over the Wi-Fi device link instead and runs no adb: no launch,
   forward, `reverse` or log. It waits while the headset is away, loads the
   game again if the headset's app restarted meanwhile, and needs a
   v40 runtime, which sends files over 8 MiB in parts. A file the headset
   fetches on demand (an `external` prefix) still goes whole, so over the
   link it must be under 16 MiB. Without the flag,
   `run vr` uses adb. Installing the APK always needs the cable.
   On the headset `Effect.httpGet`/`httpPost` speak plain `http://` only
   (`https://` fails as `Net.Failure`); `/state`'s `http` counts requests
   pending, completed, and failed. `Sub.connect` dials plain `ws://` only
   (`wss://` fails as `Net.Error`); reach a desktop server at its LAN address
   or through a `reverse` port.
   `functor build vr` and `run vr` warn, with file and line, at each built-in
   the headset can't perform: `Sub.listen` (fails as `Net.Error`) and audio
   (`Effect.play*`, `AudioScene.create`: silent).
   `build wasm`/`run wasm` do the same for the browser.
3. If Meta Home remains visible, recreate `adb forward` (and any `reverse`), send `prox_close`, and
   restart NativeActivity with `am start -S`. Wait for `/state`'s
   `rendered_frames` to advance; server readiness alone does not mean XR is
   rendering.
4. Capture with `POST /capture` using curl's `--fail` and retry flags. A focused
   Quest 3 returns a raw 3360x1760 left/right PNG.
5. Install a non-debuggable release APK, push the explicit workload, and run
   `npm run bench:quest -- --label NAME --warmup 10 --seconds 30`.

### Display refresh rate

The APK starts at the highest rate the display offers up to 80 Hz. A game's
`config` can name its own (`Xr.refreshRate`, see below), requested each time
the game loads. To ask for a different one from the command line, use
`functor -d yourgame run vr --refresh-rate 90` (or `120`), which overrides
`config`.
This requests the rate once, after the initial push, through
`POST /display-refresh-rate`. The rate must be one the display offers; Quest 3
offers 120 Hz only when it is enabled in the headset's display settings. The
switch is asynchronous, so confirm it with `/state`'s
`display_refresh_rate.current` (logged as `display refresh rate changed`).
`bench:quest` prints the requested and current rate next to VrApi's FPS target,
and fails if the rate changes during the sample.

Quest 3 release APK, 30-second samples after a 10-second warmup (2026-10-23).
"Default" is a fresh start with no request. Times are VrApi means.

| Scene | Rate | FPS mean / p5 / min | Stale / torn | App | Compositor | CPU+GPU | CPU / GPU load | CPU / GPU level |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| terrain | default (80) | 80.6 / 80 / 80 | 0 / 3 | 9.54 ms | 0.76 ms | 12.00 ms | 0.06 / 0.86 | 2 / 3 |
| terrain | 90 | 90.2 / 90 / 90 | 0 / 0 | 8.41 ms | 0.69 ms | 10.69 ms | 0.06 / 0.85 | 2 / 4 |
| terrain | 120 | 120.3 / 120 / 119 | 5 / 18 | 6.93 ms | 0.65 ms | 9.24 ms | 0.08 / 0.95 | 2 / 4 |
| synthwave | default (80) | 80.7 / 80 / 80 | 0 / 1 | 0.80 ms | 1.03 ms | 8.84 ms | 0.25 / 0.17 | 2 / 2 |
| synthwave | 90 | 90.5 / 90 / 90 | 0 / 0 | 0.79 ms | 1.04 ms | 7.97 ms | 0.26 / 0.19 | 2 / 2 |
| synthwave | 120 | 120.3 / 120 / 120 | 7 / 0 | 0.90 ms | 1.00 ms | 7.06 ms | 0.28 / 0.26 | 2 / 2 |

Terrain is GPU-bound. At 120 Hz its GPU load reaches 0.95, and it is the only
run with a minimum below target (119 FPS) and many torn frames (18).

The first measured Quest 3 release run (`primitives`, 15 seconds after a
5-second warmup) sustained 72.7 FPS mean / 72 FPS minimum, with zero stale or
torn frames and 3.09 ms mean application time.

The authored-camera release verification sustained 72 FPS minimum in two
30-second `primitives` runs (3.31–3.36 ms mean application time). A
source/geometry-heavy `synthwave` run also held 72 FPS minimum with zero stale
or torn frames. Project texture/model synchronization is verified on Quest 3
with the textured synthwave scene and the animated `Xbot.glb` example. Matched
30-second release runs held 72 FPS minimum: synthwave used 1.66 ms mean
application time and animation used 3.95 ms. The few VrApi `Stale` samples
occurred despite ample application/GPU headroom and zero torn frames,
consistent with occasional compositor reuse rather than missed application
deadlines.

With Touch action sampling enabled, a matched synthwave release rerun held 72
FPS p5/min with 0.78 ms mean application time and zero stale/torn frames.

At 90 or 120 Hz the fixed 60 Hz `tick` leaves frames with no step, so
authored motion (a vehicle rig, the world under a moving camera) judders while
head tracking stays smooth. Interpolate it with a three-parameter
`draw = (model, tts, alpha)` — see "Interpolating between steps" in the
`functor-lang` skill and `examples/interpolation`.

### Game options: `config` and `settings`

A game declares headset options through two optional entry points, split by
when the shell can honour them:

```functor
// Read once at load. Changing it on a hot reload prints a one-line
// "restart to apply" warning and keeps the running value.
let config = Config.create() |> Config.xr(Xr.create() |> Xr.refreshRate(90))

// A pure function of the model, evaluated every frame. The shell applies
// it when the value changes.
let settings = (model) =>
  Settings.create() |> Settings.xr(Xr.create() |> Xr.foveation(Xr.Medium))
```

- `Xr.refreshRate(hz)` belongs in `config`. The APK requests it each time a
  project loads (`functor run vr`'s initial push). An unoffered rate logs a
  warning and falls back to the default.
- `Xr.msaa(samples)` belongs in `config`: 1, 2 or 4 MSAA samples per
  eye-buffer pixel, applied each time a project loads (default 1). It
  smooths thin, high-contrast edges that crawl at a distance (window bands,
  rooflines). Quest renders through `GL_EXT_multisampled_render_to_texture`,
  so the samples stay in tile memory and resolve as each tile is stored; a
  driver without it renders with 1. Only the eye pass is multisampled, not
  `Frame.withRenderTarget` passes. Logcat prints `MSAA: …x requested, …x in
  use` on each change, and `/state.views[].samples` reports the count in use.
  It costs GPU time, so bench it (`npm run bench:quest`) before opting a game
  in. Desktop and web ignore it.
- `Xr.foveation(level)` belongs in `settings`. `Xr.Off`/`Low`/`Medium`/`High`
  pin the `XR_FB_foveation` level with dynamic scaling off. Without it the APK
  uses `High` with dynamic scaling on. Logcat prints
  `fixed foveated rendering: …` on each change.
- A knob in the wrong bucket is a load error that names the right one.
- Every sibling `.fun` loads with the game, so `config` and `settings` can live
  in a sibling such as `examples/terrain/adapter.fun`, leaving `game.fun`
  unchanged. Each is resolved on its own. The entry's own definition wins. A
  sibling that defines `init` (another role's entry) is skipped. Two siblings
  defining the same one is a load error.
- `/state` reports both as `config` and `settings` (debug protocol v18).
  Desktop reports them too but has no headset to apply them to.
- An unoffered `config` rate also appears as a warning in the `/load-project`
  response.

### Passthrough (mixed reality)

A game shows the room behind its scene with three pieces
(`examples/passthrough` is the kata):

```functor
let config = Config.create() |> Config.xr(Xr.create() |> Xr.passthrough(true))
let settings = (model) =>
  Settings.create() |> Settings.xr(Xr.create() |> Xr.passthroughEnabled(model.mixedReality))
let draw = (model, tts) => Frame.createLit(camera, scene, lights) |> Frame.withPassthrough
```

- `Xr.passthrough(true)` (`config`) starts the camera feed when the project
  loads. The APK enables `XR_FB_passthrough` whenever the runtime offers it
  (and declares `com.oculus.feature.PASSTHROUGH`, not required); the feed is
  only created once a game asks. A headset without it logs a warning, appends
  it to the `/load-project` response, and runs opaque.
- `Xr.passthroughEnabled(on)` (`settings`) pauses or resumes the feed on
  change. Without it the feed runs while `config` asks, even under frames that
  are not passthrough frames, so drive it from the same model state that picks
  `Frame.withPassthrough` (as the kata does) to keep the cameras off otherwise. Logcat prints
  `XrPassthroughFB started` / `stopped`. A pause destroys the feed and a
  resume recreates it running.
- `Frame.withPassthrough` drops the skybox and clears the eye buffer to
  transparent black while the feed is composited; elsewhere (desktop, web,
  feed paused or unavailable) it draws a stand-in room (a darker floor at `y = 0` with a faint 1 m grid, grey walls above the horizon) behind the scene — a
  procedural skybox-like pass, no assets — so scale and floor height read
  without a headset and captures and goldens stay deterministic. It never runs
  under a composited feed.
- Composition: the passthrough layer goes UNDER the projection layer, which is
  flagged `BLEND_TEXTURE_SOURCE_ALPHA`. The eye buffer is premultiplied (the
  transparent clear plus the renderer's source-over blending store
  `color * alpha`), so `UNPREMULTIPLIED_ALPHA` stays off. Opaque geometry
  writes alpha 1 and hides the room, whatever its texture's alpha; translucent
  2D sprites and `Scene.opacity` subtrees let it through. glTF `alphaMode` is not read
  yet, so MASK and BLEND materials render opaque, as they do on desktop.
  The environment blend mode stays `OPAQUE` — the layer brings in the room. A
  runtime without `XR_FB_passthrough` that enumerates `ALPHA_BLEND` uses that
  blend mode instead, with no layer.
- The rig is room-locked: a passthrough game's camera rig stays upright however
  the head was tilted when it centered, and its height is taken from
  `Frame.camera`'s eye, so the stage floor is world `y = 0` under a level
  camera. 1 unit = 1 metre, so a model authored in metres appears at true
  scale.
- `/state.passthrough` (debug protocol v20) reports `mode` —
  `composited`, `paused`, or `unavailable` with a `warning` — while `config`
  requests passthrough; desktop reports `emulated`. `/capture` reads the eye
  buffers before composition, so it shows the game layer over transparent
  black, not the room.

### Scene understanding (environment depth)

`config`'s `Xr.scene(true)` gives the renderer the depth of the real room, for
passes that shade onto its surfaces:

```functor
let config =
  Config.create() |> Config.xr(Xr.create() |> Xr.passthrough(true) |> Xr.scene(true))
let draw = (model, tts) =>
  Frame.createLit(camera, scene, lights)
    |> Frame.withPassthrough
    |> Frame.withStandInRoom(deskAndWall)   // what desktop sees instead
```

- On Quest 3/3S it starts `XR_META_environment_depth` for the run. Each frame
  the shell acquires the newest depth image: a 320x320 two-layer GLES depth
  texture array (left, right) with each layer's pose, field of view and
  near/far (far is infinite). Each eye's layer reaches the renderer with the
  transform that wrote it, composed onto `Frame.camera` like that eye's view,
  so a texel unprojects to the world point behind it.
- No Space Setup is needed, but Horizon gates the depth on the **spatial data
  permission**. The APK declares `com.oculus.permission.USE_SCENE` (without it
  the runtime does not even offer the extension) but does not request it at
  runtime yet, so grant it once per install:
  `adb shell pm grant dev.functor.runner com.oculus.permission.USE_SCENE`.
  Until then `/state.xr.depth` reads `unavailable` with that command in its
  warning.
- `/state.xr.depth` (debug protocol v25) reports `{mode, width, height,
  frames, warning?}`: `device` (an image this frame), `waiting` (the provider
  runs but has none yet), `emulated`, or `unavailable`. `frames` counts images
  acquired since launch. It is omitted unless `config` requests `Xr.scene`.
- Wherever the stand-in room is drawn — desktop, web, a paused or missing
  feed — `Frame.withStandInRoom(scene)` is the environment depth instead.
  That scene is ordinary geometry in metres (floor at `y = 0`), drawn with
  the frame's scene there (so, unlike a camera feed, it occludes virtual
  objects behind it) and also rendered depth-only, from the pass's own
  camera at its resolution, into the same kind of depth texture array. The
  procedural stand-in floor is not part of that depth, so declare a floor in
  the scene if it should count. Desktop reports it as `mode: emulated`, with
  zeros until a stand-in pass has rendered. Under a composited feed it is never
  drawn. Its depth comes from the shadow pass's depth-only walk, so terrain,
  billboards and `Scene.opacity` subtrees in it are drawn but write no depth.
- On Quest, `/state.xr.depth` reports the headset's provider. With the feed
  paused and a stand-in room declared, frames shade the stand-in room even
  while the provider reads `device`.
- Quest 3, nobody wearing it (`prox_close`, 2026-10-26): with the permission
  granted, `/state.xr.depth` reads `{"mode":"device","width":320,
  "height":320}` and `frames` advances (about 66 images a second at 80 Hz).

### Room occlusion

`Frame.withRoomOcclusion` makes real surfaces hide the scene behind them: a
hand, or a tablet held up to a virtual case, shows in front of it. Before the
scene, a depth-only fullscreen pass walks each pixel's eye ray onto the
environment depth (the surface grid's walk) and writes that point's depth, so
the scene's own depth test drops what lies behind; over a composited feed
those pixels keep the transparent clear. The surface is pushed back by 3% of
its distance plus 1 cm, so a part resting on a real desk isn't cut by sensor
noise. Edges follow the 320x320 depth image, so they are coarse.

- Needs `Xr.scene(true)`; without environment depth nothing is hidden.
- `PartMR` turns it on in mixed reality, except while a part is held (the
  hand holding it would cut into it).
- Only over a composited feed: elsewhere a hole would show the clear, not
  the room.
- Verified headlessly by `runtime/functor-runtime-desktop/tests/passthrough_alpha.rs`
  (a synthetic device depth under a composited clear).
- Horizon gates the depth on the spatial data permission (see above); until
  it is granted nothing is hidden.

### Scene-grid kata

`examples/scene-grid` shades a world-aligned grid (25 cm cells, thin cyan
lines) onto whatever surfaces the depth finds — floor, desk, walls, you —
with nothing modelled:

```sh
functor -d examples/scene-grid run vr
functor -d examples/scene-grid run native   # the stand-in floor, desk and wall
```

- `frame |> Frame.withSurfaceGrid(cell, color)` is a fullscreen pass between
  the room and the scene. Each pixel walks its eye ray onto the environment
  depth (a nearest step from a 1.5 m guess, then a bilinear one — the depth
  cameras sit a few centimetres off the eyes), unprojects the world point,
  and draws triplanar lines there, fading 4–8 m out and where a pixel spans
  a large share of a cell (depth edges, grazing angles). Desktop and web run
  the same shader over the stand-in room's depth; the golden
  `scene-grid-t2` covers it.
- X cycles the source (G on desktop): raw depth (`withSurfaceGrid`), the
  fused room mesh (`withFusedRoom`, same cells and colour, see below), and
  off, so the two sources can be compared directly and both judged against
  plain passthrough. `toggle.script` cycles them headlessly; the goldens
  `scene-grid-fused` (frame 90) and `scene-grid-off` (frame 120) capture it.
  Once the fused mode has been shown, fusion keeps running in the background
  in every mode, so the mesh is still there on the next cycle.
- On Quest the lines follow real walls and furniture but wave where the
  320x320 depth is noisy, and round off into corners, which the depth
  smooths.
- Quest 3, release APK, 120 Hz, foveation Off, nobody wearing it
  (2026-10-26): grid on 120.4 fps, App 3.27–3.29 ms, 82–171 stale frames in
  30 s; grid off App 0.55 ms, 0 stale. The pass is about 2.7 ms of GPU at
  full eye resolution.

### Fused room mesh

The surface grid reads each frame's depth afresh, so it only covers what the
headset sees now, and it waves with the depth noise. While `config` requests
`Xr.scene`, the runtime also fuses the depth into a mesh of the room that
fills in as the headset looks around — the approach Lasertag and Hauntify
take on Quest 3, with no Space Setup:

```functor
frame |> Frame.withFusedRoom(0.25, Color.rgb(0.35, 0.9, 1.0))
```

- Every 4th frame the main pass packs its environment depth layer (the
  left eye on Quest; desktop's stand-in depth, downsampled) into a 320x320
  RGBA8 target and `glReadPixels` it into a pixel-pack buffer. A later frame
  maps the buffer once its fence has signalled, so the render thread never
  waits on the GPU.
- A background thread folds each frame into a truncated signed distance
  volume: 8 cm voxels in 8³ chunks hashed by position, distances truncated
  at 3 voxels, a weighted average capped at 32 observations. Voxels a ray
  passes through on its way to a surface count as free space, so a surface
  that is no longer there — a chair that moved — wears away within about 40
  fusions (1–2 s of looking where it was). Marching cubes re-meshes only
  the chunks whose voxels changed sign or drifted about a centimetre, and
  the chunk meshes reach the renderer as ordinary `Shape::Mesh` geometry.
- `Frame.withFusedRoom(cell, color)` draws those meshes with the surface
  grid's lines (the same GLSL): a depth pass first, then the lines of the
  nearest surface, so the mesh also hides virtual geometry behind real
  surfaces. Fusion starts on the first frame that draws the room and keeps
  running while `config` requests `Xr.scene`, so a game can switch back to it
  without starting over; without `Xr.scene(true)` nothing is fused or drawn.
- The mesh lives in world coordinates, which on Quest come from the rig
  reference and `Frame.camera`. Recentring the rig or moving the authored
  camera starts the mesh over.
- Depth beyond 4 m builds no surface but still clears the free space in
  front of it, so a chair moved away from a far wall still fades.
- `/state.xr.mesh` (debug protocol v25) reports `{chunks, triangles,
  fused_frames, voxel_m, colliders, floor_m?}`; the last two are the
  `Physics.fusedRoom` colliders below.
- Desktop and web fuse the stand-in room's depth through the same code.
  Runs pinned by `--fixed-time` or `--input-script` (and wasm, which has no
  threads) fuse inline on the render thread, so a capture after a fixed
  number of frames always shows the same mesh.
- GLES 3.0 has no compute shaders, so fusion runs on the CPU; a GLES 3.1
  compute path is the follow-up if the CPU cost matters.

#### The fused room as colliders

One body makes the fused room solid, whether or not a frame draws it
(`examples/room-bounce` shoots bouncy balls at it):

```functor
let physics = (model) =>
  Physics.scene(gravity, [
    Physics.fusedRoom(roomTag) |> Physics.restitution(0.7),
    // … balls
  ])
```

- Each chunk mesh becomes a static triangle-mesh collider on one fixed body,
  and a re-meshed chunk rebuilds only its own collider. Rays and contacts on
  any chunk report the body's tag.
- The floor is a plane. The fused floor ripples by a few millimetres, which
  keeps a resting ball rolling, and it has holes wherever nobody looked
  (behind the desk). The runtime takes as the floor the lowest level surface
  with at least 0.5 m² within 3 cm of one height, at least 1 m below the
  highest the headset (the depth camera) has been, drops the level
  triangles there from the chunks, and puts an infinite plane at that
  height. It moves only when the estimate moves by 2 mm, and stays until
  the shell starts the room over.
  - Below the head, not at `y = 0`: in a stationary boundary Quest puts the
    stage origin near head height, not on the floor.
  - Seated, 1 m below the head rules out everything but the floor;
    standing, it usually rules out a desk or table. Until the floor itself
    has been seen, a bed or coffee table (or, for someone tall, a desk)
    can pass for it; the floor is lower, and wins once it is seen.
  - A headset at rest on a desk is under 1 m above the floor, so it finds
    no plane until it is worn.
- The meshes reach physics through the same ordered message queue as every
  other shell call: the room fused while rendering frame N collides from the
  physics step of frame N+1. Desktop runs pinned by `--fixed-time` or
  `--input-script` fuse inline, and a pipelined run of them steps in
  lockstep while `config` requests `Xr.scene`, so a scripted capture is the
  same pipelined or not. On Quest fusion runs on its own thread and new
  chunks arrive whenever it finishes.
- Contacts are per body: a ball touching two chunks, or a chunk re-meshed
  under a resting ball, is one contact with the room's tag.
- Walls are surfaces with no thickness. A body that moves farther than its
  radius in one 1/60 s step can end a step behind one, so give small, fast
  bodies `|> Physics.continuous` (continuous collision detection).
- Chunks are built as `Physics.trimesh` meshes are, so contacts are
  one-sided: a body that meets a wall from behind (inside the wall or
  furniture, the side the headset never saw) passes through it.
  Rays hit both sides.

### Depth streaming

`Xr.streamDepth` sends the environment depth to a host, for tools that run
beside the game (a room scanner fusing a mesh on the desktop):

```functor
let config = Config.create() |> Config.xr(Xr.create() |> Xr.scene(true))
let settings = (model) =>
  Settings.create()
  |> Settings.xr(Xr.create() |> Xr.streamDepth({ url: "http://127.0.0.1:9000/frames", hz: 15.0 }))
```

- A `settings` knob; it needs `config`'s `Xr.scene(true)` (without it a
  one-time warning says so). Omitting it stops the stream; a new `url` or
  `hz` starts a new one (a new `stream` id, `seq` from 0).
- Frames come from the same readback as the fused room, whether or not the
  room is drawn: at most every 4th frame (30 a second at 120 Hz), so `hz`
  above that streams at that rate. Each readback carries the pose it was
  taken with; pixels never pair with a newer pose.
- Bounded: one readback pending, one POST in flight, one frame waiting. A
  newer frame replaces the waiting one and counts as `dropped`. A request
  times out after 3 s (1 s to connect), is never retried, and redirects are
  not followed. One sender thread POSTs for every stream, so a new `url` or
  `hz` never adds a second request in flight.
- Nothing enters the model or the time-travel journal. `/state.xr.stream`
  reports `{url, hz, sent, dropped, errors, last_error?}`.
- Uploads stop while the clock is paused, scrubbed or pinned
  (`--fixed-time`), and on desktop under `--replay` or `--input-script`.
  Resuming starts a new stream.
- Only `http://` URLs. Loopback (`127.0.0.0/8`, `::1`, `localhost`) is
  allowed; any other origin needs the operator: `--allow-sensor-upload
  http://host:port` (repeatable) on desktop, `adb shell setprop
  debug.functor.allow_sensor_upload http://host:port` (comma-separated)
  plus a restart on Quest. A refused origin streams nothing and reports why
  in `last_error`. On Quest, the role's `"reverse": [9000]` in
  functor.json makes `run vr` bridge the host's port 9000 to the headset's
  loopback (see the device-day checklist).
- Desktop streams the stand-in room's depth through the same path, with
  `source: "emulated"`. Web does not stream; a one-time warning says so.

The wire format, `functor.depth-frame/1`: one frame per `POST <url>`,
`Content-Type: application/vnd.functor.depth-frame`. Any 2xx is accepted;
anything else counts as an error.

| Bytes | Content |
|---|---|
| 4 | `N`: header length, big-endian u32 |
| N | header, UTF-8 JSON |
| `payload_len` | depth payload |

```jsonc
{
  "schema": "functor.depth-frame/1",
  "stream": "a1b2c3",            // new id each time a stream starts
  "seq": 0,                       // per stream, +1 per sent frame; gaps = dropped frames
  "source": "device",             // "device" (headset) | "emulated" (desktop stand-in room)
  "eye": "left",
  "width": 320, "height": 320,
  "encoding": "rgba8-depth24",    // RGB = 24-bit window depth, MSB first; A = 255
  "rows": "bottom-up",            // row 0 is the bottom of the image
  "camera_to_world": [16 floats], // depth camera pose; column-major; metres, right-handed, Y-up
  "projection": [16 floats],      // clip from camera, column-major
  "view_projection": [16 floats], // clip from world = projection · inverse(camera_to_world)
  "near": 0.1, "far": null,       // null = infinite far plane
  "tracking": true,               // false: pose not valid this frame
  "space_epoch": 0,               // +1 whenever the world frame changes (recentre)
  "time": { "clock": "xr", "display_ns": 0, "acquire_ns": null, "sensor_ns": null },
  "payload_len": 409600
}
```

Decoding pixel `(x, y)`, `y` counted from the bottom row:

```
d     = (R << 16 | G << 8 | B) / 16777215        // window depth in [0, 1]
d == 1                                            // no surface: skip
ndc   = ((x + 0.5) / width * 2 - 1, (y + 0.5) / height * 2 - 1, 2d - 1, 1)
world = inverse(view_projection) · ndc;  world /= world.w
```

What each field holds today:

- `stream` is 16 hex digits.
- `eye` is `"left"`: only a frame's first pass reads back — the left eye in
  stereo, the only view on mono desktop.
- `time.clock` is `"xr"` for device frames (`display_ns` is the OpenXR
  display time the image was acquired for) and `"steady"` for emulated ones
  (the sender's monotonic clock). `acquire_ns` and `sensor_ns` are `null`.
- `tracking` is `true`: shells render, and so read back, only while
  tracking is valid.
- `space_epoch` counts the times the rig's world frame moved (a recentre, or
  `Frame.camera` moving the rig) — the same events that start the fused
  room over. It stays 0 on desktop.

### Camera streaming

`Xr.streamCamera` sends the left passthrough camera's image to a host, for
tools that colour or reconstruct the room beside the game:

```functor
let config = Config.create() |> Config.xr(Xr.create() |> Xr.passthrough(true))
let settings = (model) =>
  Settings.create()
  |> Settings.xr(Xr.create() |> Xr.streamCamera({ url: "http://127.0.0.1:9001/camera", hz: 5.0 }))
```

- A `settings` knob; it needs `config`'s `Xr.passthrough(true)` (without it a
  one-time warning says so): the headset delivers camera images only while
  passthrough runs. It streams only while the feed runs, so
  `Xr.passthroughEnabled(false)` pauses it like a paused clock, and resuming
  starts a new stream.
- Otherwise it behaves as depth streaming: the same bounds, timeouts,
  suppression (pause, scrub, `--fixed-time`, `--replay`, `--input-script`)
  and origin policy (`--allow-sensor-upload` / `debug.functor.allow_sensor_upload`
  cover both). Camera frames have their own sender thread, so a camera POST
  never waits behind a depth POST. `/state.passthrough.camera` reports
  `{url, hz, sent, dropped, errors, last_error?}`.
- A frame is large (640×480 is 460 KB, 1280×960 is 1.8 MB): keep `hz` to a
  few a second.
- Desktop renders the stand-in room — the procedural room plus
  `Frame.withStandInRoom`, never the game's scene — from the game's view
  (the emulated head under `--emulate-xr`) through a fixed pinhole camera:
  640×480, `fx = fy = 500`, `cx = 320`, `cy = 240`, `source: "emulated"`.
  Web does not stream; a one-time warning says so.
- Quest streams the left passthrough camera through the NDK Camera2 API,
  picked by Meta's camera-source and position vendor tags: 1280×960 when
  offered (else the largest YUV size), repacked from `YUV_420_888` to I420.
  `intrinsics` are the camera's calibration rescaled to that image (a centre
  crop of the sensor, scaled); `distortion` is its `LENS_DISTORTION` when
  non-zero; `camera_to_head` is its lens pose. It needs the runtime's
  `XR_KHR_convert_timespec_time` to pose images, and the
  `horizonos.permission.HEADSET_CAMERA` permission, which the shell does not
  request yet — grant it once per install with `adb shell pm grant
  dev.functor.runner horizonos.permission.HEADSET_CAMERA` (or `adb install
  -g`), then restart. Until then `last_error` says why nothing streams.

The wire format, `functor.camera-frame/1`: one frame per `POST <url>`,
`Content-Type: application/vnd.functor.camera-frame`, framed as depth frames
are (a big-endian u32 header length, the JSON header, then `payload_len`
bytes).

```jsonc
{
  "schema": "functor.camera-frame/1",
  "stream": "a1b2c3", "seq": 0,     // as depth frames
  "source": "device",               // "device" (headset camera) | "emulated" (desktop stand-in room)
  "camera": "left",                 // "left" | "right", as the wearer sees them
  "width": 640, "height": 480,
  "encoding": "i420",               // Y, then U, then V; rows top-down; BT.601 full range
  "intrinsics": { "fx": 500.0, "fy": 500.0, "cx": 320.0, "cy": 240.0 }, // pixels of this image
  "distortion": null,               // null = pinhole; else Android LENS_DISTORTION [k1, k2, k3, p1, p2]
  "camera_to_world": [16 floats],   // camera → the depth frames' world; column-major
  "camera_to_head": [16 floats],    // camera → head (OpenXR VIEW: x right, y up, z back)
  "time": { "clock": "steady", "exposure_ns": 0, "sensor_ns": null },
  "tracking": true,                 // false: no head pose at exposure; camera_to_world is the identity
  "space_epoch": 0,                 // as depth frames
  "payload_len": 460800
}
```

The camera frame is OpenCV's — x right, y down, z forward — with pixel
centres at integers and row 0 at the top. Projecting world point `p`:

```
(x, y, z) = inverse(camera_to_world) · p      // z > 0: in front
u = fx · x / z + cx,  v = fy · y / z + cy
Y = payload[v · width + u]
U = payload[width · height + (v / 2) · ⌈width / 2⌉ + u / 2]
V = payload[width · height + ⌈width / 2⌉ · ⌈height / 2⌉ + (v / 2) · ⌈width / 2⌉ + u / 2]
```

What each field holds today:

- `camera` is `"left"`.
- `time.clock` is `"xr"` for device frames: `exposure_ns` is the start of
  the first row's exposure in OpenXR time, the clock of depth frames'
  `display_ns`, and `sensor_ns` is the camera's own `CLOCK_MONOTONIC`
  timestamp. Emulated frames use `"steady"`: `exposure_ns` is when the image
  was rendered, and `sensor_ns` is `null`.
- `camera_to_world` is the head's pose at `exposure_ns` times
  `camera_to_head`. The emulated camera sits at the view, so its
  `camera_to_head` only flips y and z.

### Room-bounce

`examples/room-bounce` shoots bouncy balls at the real room:

```sh
functor -d examples/room-bounce run vr
functor -d examples/room-bounce run native   # desktop stand-in room
```

- The right trigger shoots a 5 cm ball along the controller's aim, once per
  press. X shows or hides the fused room the balls hit. The room fills in as
  you look around, and a ball thrown where nobody has looked yet flies
  through.
- The newest 40 balls stay; the 41st recycles the oldest.
- On desktop the stand-in room (a floor, a desk and three walls) is fused
  instead. Space shoots along the view, a click shoots through the clicked
  point, and G toggles the mesh. `shoot.script` replays a few shots for the
  goldens (its click positions assume `--capture-size 1600x1200`).

### Placing on the room

`examples/room-place` pins markers flush on whatever surface the aim ray
meets:

```sh
functor -d examples/room-place run vr
functor -d examples/room-place run native   # desktop stand-in room
```

`Physics.fusedRoom` makes the room hittable, and `Physics.cast` returns the
point and the surface normal, facing the ray:

```functor
// Stand a +Y-up node on the hit surface: tilt, then turn toward the normal.
let placed = (hit: Physics.rayHit, node) =>
  node
    |> Scene.rotateX(Angle.radians(Math.acos(Math.clamp(-1.0, 1.0, hit.ny))))
    |> Scene.rotateY(Angle.radians(Math.atan2(hit.nx, hit.nz)))
    |> Scene.translate(Vec3.make(hit.x, hit.y, hit.z))

let hit = Physics.cast(ray.origin, ray.direction, 10.0) in
if hit.hit then Option.Some(placed(hit, marker)) else Option.None
```

- A ring shows where the right controller's aim ray meets the room. A ray
  that hits nothing shows no ring. Each trigger press plants a pin standing
  straight out of the surface. The newest 12 stay.
- The aim comes from `snapshot.xr` when present (Quest, `--emulate-xr`, or a
  `POST /input {"type":"xr"}` sample), else from the mouse. On desktop a
  click or Space plants. The emulated controller has a fixed orientation, so
  it only aims straight ahead. Inject `xr` samples to aim elsewhere.
- The ring floats 2.5 cm off the surface: on desktop `Frame.withFusedRoom`
  hides anything within 2 cm of the stand-in room it was fused from.
- `place.script` sweeps the ring across the back wall, desk, floor and a side
  wall, planting at each stop, then aims above the walls. The goldens
  `room-place-aim` (frame 222) and `room-place-miss` (frame 260) capture it
  at `--capture-size 1600x1200`.

### Mixed-reality parts viewer

`examples/parts-mr` shows a printable part in your real room at true scale
before you print it:

```sh
functor -d examples/parts-mr run vr
functor -d examples/parts-mr run native --emulate-xr   # desktop stand-in room
```

- `Solid.toScene` turns millimetres into metres, and passthrough's floor-level
  stage space makes 1 unit = 1 metre with `y = 0` on the floor, so 1 mm in the
  part is 1 mm in the room.
- The viewer is the stdlib's `PartMR`, so any project can show its own
  views: `PartMR.views([{ name, pieces }, …])` takes named lists of PartViews
  pieces (e.g. an assembly and its exploded view), and the label names the
  view. `examples/parts-mr/game.fun` is the whole wiring.
- Parts rest on the real room. `PartMR.physics` makes the room the headset
  fuses from its depth solid (`Physics.fusedRoom`), and a released part drops
  onto the surface a ray straight down finds under it (a desk, the floor).
  The ray starts at the part's top, so one let go half inside a desk still
  rests on it, and reaches half a metre: over nothing seen that close (the
  desk under it not fused yet) it stays where you let go rather than falling
  to the floor; look at the surface and it settles. To put a part on the
  floor, let go of it near the floor. It starts half a metre ahead of your head at
  launch, a little below your eyes (`Frame.camera`'s eye is your head then).
- A beam from the right hand shows where it points, stopping on a part's
  surface (its posed box) or the room, whichever is nearer; the room counts
  from 10 cm out, clear of the hand. A see-through cyan box marks the part a
  squeeze would take: the one in reach of the hand, else the one the beam is
  on (the beam is cyan when it is that one). Taken with the beam, a part
  rides the beam at that distance, so pointing moves it.
- Squeeze the right grip near a part to hold it: it follows your hand, kept
  where you took it and turned with it. Assembled, the grip takes the whole
  view; B takes it apart, each piece staying exactly where the assembly had
  it until you move it, and B again puts it back together. A piece you have
  moved rests on the room, not on other pieces. The grip takes above 0.6 and
  lets go below 0.4, and a hand pointing straight down keeps its heading.
- The right thumbstick turns (left/right) and tilts (forward/back) the part
  in hand, or the one last held, A cycles the views (the next keeps the turn and tilt, and shows
  assembled) and X toggles passthrough. A dot at the hand turns cyan with a
  part in reach and green while holding one.
- Real things in front hide the parts (`Frame.withRoomOcclusion`), except
  while one is held.
- On desktop the stand-in room is a floor and a 75 cm desk; it fuses like the
  real one, from a wide authored view above the desk. `--emulate-xr` maps the
  grip to Enter (move the mouse down and left to reach the part), turn/tilt
  to the arrows, A to 1; B takes apart, P toggles passthrough, and N also
  cycles without `--emulate-xr`. `tour.script` replays a tour, and an
  injected `{"type":"xr"}` sample drives grabs headlessly. The stand-in room
  is declared on the headset too, but draws (and fuses) only if the camera
  feed is unavailable: X switches to the plain VR view, which has none.
- A label in front of the assembled part gives its name and bounding size in
  mm (raised lettering included, so the 20 mm cube reads 20.6). It is
  `Sketch.text` extruded and shown with `Solid.toScene`, like the part.
- `parts.fun` holds the parts (the keychain tag from `examples/parts`, the
  bookmark from `examples/bookmark` and a 20 mm calibration cube). Any
  `Solid.*` works.

### Sniper scope (desktop first)

`examples/sniper-scope` is a magnified rifle scope: a second camera renders
into a 512² render target shown on a lens at the back of a hollow tube. It is
desktop-only for now; tracked-rifle VR controls come later. Under XR every
render-target pass currently runs once per eye, so a scope pass costs twice.
See its `README.md`.

### Controller haptics

`Effect.haptic(Xr.Left, 0.6, 30ms)` vibrates one controller once: amplitude
`0..1`, a duration up to 5 s (`0ms` = the runtime's shortest pulse). Out of
range is a teaching error. Return it from `tick`/`sampledInput`/`update` like
any effect; nothing comes back.

- **Per frame, one pulse per hand.** The strongest wins, ties to the longer;
  the losers count as `dropped`. A frame is what the shell takes in one
  snapshot, so two pulses a step apart can merge on a slow frame; `sent +
  dropped` is the same either way.
- **Quest:** a `haptic` output action on the gameplay set, bound to
  `/user/hand/{left,right}/output/haptic` for Touch and the simple controller,
  driven by `xrApplyHapticFeedback` (`frequency` unspecified) as each
  snapshot lands, so pipelined mode works. An unfocused session drops the
  pulse; `STOPPING` stops both controllers and drops anything queued,
  including the first snapshot after the session resumes (it may carry a
  frame in flight at the stop).
- **Desktop, headless:** no actuator; each pulse counts as `sent`. Web ignores
  pulses (it serves no `/state`).
- **Replay:** pulses are logged intents (`xr.haptic`). A fork or ghost runs
  with outbound suppressed, and a seek, rewind or hot reload re-runs no
  effects, so none buzzes or counts. Replaying a fixture through `/input` is a
  live run and pulses exactly as the recording did.
- `GET /state.haptics` is `{sent, dropped, recent}`; `recent` is the last 8
  sent, each `{hand, amplitude, seconds, frame}`.

### Game microphone

`Sub.microphone(url, model.talking, Heard)` records while its second argument
is true; when it turns false the clip goes to `url` as a 16 kHz mono 16-bit
WAV POST (plain `http://`; reach the desktop through `adb reverse` or its LAN
address). `examples/voice-note` shows every stage; the `Mic.event` order is
`Listening(level, seconds, left)` (the next frame after the mic opens, then
about ten a second), `Sending` on release, `Sent(response)`.

```functor
let subscriptions = (model) =>
  Sub.microphone("http://127.0.0.1:8765/clip", model.talking, Heard)
```

- **Quest:** the same AAudio input and `RECORD_AUDIO` prompt as
  push-to-talk. The first recording shows the system prompt and hears
  `Mic.Asking`; once allowed it hears `Mic.Allowed` (hold again), and a
  refusal is `Mic.Denied(how)`. Push-to-talk (right thumbstick click) and the
  desktop composer's mic win: either drops the game's recording, which hears
  `Mic.Busy`, and a game recording asked for while one holds the mic hears
  `Busy` too. A session
  that dozes or loses tracking stops the recording (`Mic.Failed`). While the
  game records, the shell shows a red Functor mark head-locked, swelling with
  the level, whatever the game draws. Debug builds with
  `debug.functor.voice_tone=1` record a 440 Hz tone instead.
- **Desktop:** the default input device, with the same red mark in the
  corner; `--headless`, `--hidden` and captures record a fixed 1 s tone.
  **Web:** `Mic.Unsupported`.
- A clip under a quarter second, or silent, is `Mic.TooShort` and not sent.
  At 60 s it is sent (`Mic.TooLong`, then `Sending`); holding on records
  nothing more until the game lets go.
- Keep the sub declared (with `false`) until `Sent` lands: events for a dropped
  sub are dropped, and dropping it mid-recording discards the clip.
- **Replay:** events are logged arrivals; audio is never logged. A fork or
  ghost reproduces the model from them without opening the microphone. A
  rewind or seek discards a recording in progress, and a `Sent` cut off by a
  branch never arrives.

### Pipelined sim thread and XR thread hints

The APK can run the game logic on its own sim thread, like desktop
`--pipelined`. There is no command line on the headset, so it is a launch-time
opt-in read once at startup:

```sh
adb shell setprop debug.functor.pipelined 1        # 0 (default) = inline
adb shell setprop debug.functor.thread_settings 1  # 1/0 force the XR thread hints on/off
adb shell am force-stop dev.functor.runner         # then launch / `functor run vr`
```

Pipelined, and with `XR_KHR_android_thread_settings` available (Quest 3 has
it), the shell tags the sim thread `APPLICATION_MAIN` and the GL thread
`RENDERER_MAIN` so the runtime can schedule both for XR; inline runs stay
untagged unless the property forces it. `/state.sim_thread` reports the result
(e.g. `pipelined: APPLICATION_MAIN sim + RENDERER_MAIN render`), and logcat
prints `stages over 300 frames: sim … ms, render … ms, sim-wait … ms` every 300
rendered frames.

Pipelined, the frame on screen was drawn one frame earlier than the head pose
it is shown with: the head is late-latched, but anything the game places from
controller input trails the controller by one frame (about 11 ms at 90 Hz).
`/state` answers from the sim's newest frame while `/scene` and `/capture`
show the frame on screen; the shell steps in lockstep after any debug request,
so they agree from the next frame on.

Quest 3 release APK, `terrain`, 30-second sample after a 10-second warmup
(2026-10-23):

| Mode | Rate | FPS mean / p5 / min | Stale / torn | App | CPU+GPU | CPU / GPU load | sim / render / wait |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| inline, `RENDERER_MAIN` | 90 | 90.6 / 90 / 90 | 3 / 6 | 8.25 ms | 14.77 ms | 0.11 / 0.95 | 0.33 / 0.75 / 0.00 ms |

Terrain is GPU-bound on Quest (GPU load 0.95; sim and render CPU are each under
1 ms), so pipelining is not expected to move its FPS. The full matrix (90 and
120 Hz × inline/pipelined × untagged/tagged) reproduces with a release APK
installed:

```sh
node scripts/quest-pipeline-matrix.mjs --functor target/release/functor \
  -d examples/terrain --rates 90,120 --warmup 10 --seconds 30
```

Desktop per-stage numbers come from `node scripts/pipeline-stages.mjs`.

#### `terrain` matrix, 2026-10-24

Quest 3 release APK built from `b9d7a3cf` (debug protocol v17), 30-second
samples after a 10-second warmup, Guardian paused. The headset was stationary
in low light, so tracking ran in 3DoF for every row; the matrix script refuses
that state, so these rows used the same sequence with the tracking gate
relaxed. App is VrApi's per-frame GPU time; sim/render are the shell's CPU
stage means.

| Mode | Rate | FPS mean / p5 / min | Stale / torn | App | CPU+GPU | CPU / GPU load | sim / render / wait |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| inline, untagged | 90 | 90.5 / 90 / 90 | 0 / 9 | 8.14 ms | 9.56 ms | 0.08 / 0.87 | 0.27 / 0.58 / 0.00 ms |
| inline, `RENDERER_MAIN` | 90 | 90.4 / 90 / 90 | 0 / 0 | 8.67 ms | 11.01 ms | 0.07 / 0.88 | 0.27 / 0.60 / 0.00 ms |
| pipelined, untagged | 90 | 90.5 / 90 / 90 | 0 / 8 | 8.08 ms | 9.15 ms | 0.10 / 0.87 | 0.26 / 0.58 / 0.01 ms |
| pipelined, tagged | 90 | 90.6 / 90 / 90 | 0 / 4 | 8.66 ms | 10.78 ms | 0.08 / 0.88 | 0.27 / 0.59 / 0.01 ms |
| inline, untagged | 120 | 113.5 / 103 / 102 | 405 / 11 | 7.08 ms | 14.57 ms | 0.10 / 0.97 | 0.29 / 0.69 / 0.00 ms |
| inline, `RENDERER_MAIN` | 120 | 120.1 / 119 / 118 | 10 / 1 | 7.06 ms | 9.34 ms | 0.09 / 0.96 | 0.31 / 0.70 / 0.00 ms |
| pipelined, untagged | 120 | 113.5 / 103 / 102 | 399 / 17 | 7.11 ms | 13.82 ms | 0.11 / 0.97 | 0.29 / 0.72 / 0.01 ms |
| pipelined, tagged | 120 | 120.2 / 119 / 119 | 15 / 6 | 7.05 ms | 9.17 ms | 0.09 / 0.96 | 0.26 / 0.69 / 0.00 ms |

- **Pipelining is a wash** at both rates: terrain's CPU stages total under
  1 ms against 7–9 ms of GPU time.
- **Tagging decides 120 Hz.** Untagged runs fell to ~113 FPS with ~400 stale
  frames; tagged runs held 120. A repeat inline pair reproduced it (113.8 vs
  120.3 FPS, 392 vs 10 stale). Tagged runs also show lower compositor time in
  every scene (0.66–0.71 ms vs 1.02–1.05 ms untagged). At 90 Hz tagging
  changes nothing measurable.
- Unverified: the 2026-10-23 untagged 120 Hz terrain run held 120.3 FPS in
  what was likely 6DoF tracking. The untagged shortfall may depend on today's
  3DoF/low-light state or device temperature (41–46 °C, charging).

`neon-city` (#724), inline, untagged unless noted, same build and session:

| Rate | FPS mean / p5 / min | Stale / torn | App | Compositor | CPU+GPU | CPU / GPU load | CPU / GPU level | sim / render |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| default (80) | 80.6 / 79 / 79 | 0 / 0 | 6.82 ms | 1.41 ms | 8.77 ms | 0.10 / 0.72 | 2 / 2 | 0.82 / 0.95 ms |
| 90 | 90.9 / 90 / 90 | 0 / 0 | 6.52 ms | 0.90 ms | 9.93 ms | 0.09 / 0.72 | 2 / 2 | 0.67 / 0.80 ms |
| 120 | 120.5 / 120 / 120 | 0 / 0 | 5.35 ms | 1.09 ms | 7.80 ms | 0.13 / 0.83 | 2 / 4 | 0.61 / 0.77 ms |
| 120, `RENDERER_MAIN` | 120.2 / 120 / 120 | 0 / 0 | 5.45 ms | 0.71 ms | 8.42 ms | 0.11 / 0.80 | 2 / 4 | 0.61 / 0.75 ms |

neon-city holds 120 Hz with about 3 ms of GPU headroom (5.35 ms of 8.33 ms,
after the governor raised the GPU to level 4) and about 1.4 ms of CPU.
`/state.instance_uploads` reads 0 or 1 per frame: the only upload is the
2,080-byte hover-car list, rebuilt from `tts` every frame. The static city
lists stay retained (#726).

`night-terrain`, same session:

| Mode | Rate | FPS mean / p5 / min | Stale / torn | App | CPU+GPU | CPU / GPU load | sim / render / wait |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| inline, untagged | 90 | 90.5 / 90 / 88 | 6 / 0 | 8.93 ms | 14.15 ms | 0.24 / 0.94 | 5.11 / 0.77 / 0.00 ms |
| inline, `RENDERER_MAIN` | 90 | 90.7 / 90 / 90 | 0 / 5 | 8.57 ms | 15.35 ms | 0.20 / 0.86 | 4.71 / 0.77 / 0.00 ms |
| inline, untagged | 120 | 103.3 / 85 / 85 | 976 / 8 | 7.91 ms | 17.47 ms | 0.18 / 0.98 | 3.60 / 0.72 / 0.00 ms |
| inline, `RENDERER_MAIN` | 120 | 97.1 / 97 / 97 | 684 / 0 | 8.70 ms | 14.55 ms | 0.18 / 0.96 | 3.60 / 0.70 / 0.00 ms |
| pipelined, untagged | 120 | 103.3 / 85 / 85 | 944 / 11 | 8.00 ms | 15.06 ms | 0.20 / 0.98 | 3.65 / 0.75 / 0.06 ms |
| pipelined, tagged | 120 | 97.9 / 97 / 97 | 665 / 0 | 8.58 ms | 11.03 ms | 0.19 / 0.96 | 3.64 / 0.74 / 0.07 ms |

night-terrain holds 90 Hz but not 120 Hz: it is GPU-bound (load 0.96–0.98,
App about 8 ms of an 8.33 ms budget). Its 3.6–5 ms sim is the largest CPU stage
measured, but moving it off the render thread does not change FPS. Tagging
trades the untagged 85–120 FPS swing for a steady 97 FPS; neither holds the
rate.

### Measuring pixel cost on Quest

Set `adb shell setprop debug.functor.eye_percent 80` and restart the runner
to use 80% of each recommended eye dimension (64% of the pixels). The same
scale applies to multiview, two-pass rendering and captures. This also affects
screen-space terrain LOD. The field of view stays fixed. Use a whole percent
from 50 to 100. Unset or invalid values use the recommended resolution.
Restore the previous value and restart after measuring.

### Both eyes at once (multiview, experimental)

The APK can draw a frame for both eyes with one set of draw calls
(`GL_OVR_multiview2`) instead of once per eye. Off by default; read once at
startup:

```sh
adb shell setprop debug.functor.multiview 1        # 0 (default) = one eye after the other
adb shell am force-stop dev.functor.runner         # then launch / `functor run vr`
```

Shapes, models, materials, instances, text, lights, shadows, fog, skies and terrain
draw this way. `Scene.cells` draws the union of rooms visible to either eye.
With a frame portal, a render target,
passthrough, environment depth, a close-up (`Frame.withCloseUp`) or one of the shell's own overlays, the whole
frame draws once per eye as before; the first such frame compiles that way's
shaders, which can hitch. A pinned foveation level keeps the outer
edge of each eye sharper this way. Every 300 frames logcat prints how many
drew both eyes at once.

### Terrain vertex budget (#731)

Quest 3, release APKs: `main` at `b9d7a3cf` (protocol 17) vs #731 (protocol
19). Each build pushes its own `game.fun`, so `main` runs `maxPixelError` 2 and
#731 runs 4. All runs are inline with thread tags forced on, at 120 Hz. Each
sample is 30 seconds after a 10-second warmup, in 2 interleaved runs. The room
was dark, so tracking was **3DoF** with Guardian paused, and the head pose was
identical in every run. Vertices per frame are `ovrgpuprofiler`'s
`Vertices Shaded / Second` divided by FPS (2026-10-24):

| Scene | Build | FPS mean / p5 | Stale / torn | App | GPU load | GPU clock | Verts/frame | Vertex / fragment ms | `/state.terrain` |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| terrain | main | 118.5–118.8 / 109 | 63–87 / 2–3 | 7.00–7.03 ms | 0.96 | 640 MHz | 3.78 M | 3.09 / 3.91 | — |
| terrain | #731 | 120.2–120.3 / 120 | 0–2 / 0–2 | 5.85–6.05 ms | 0.84–0.85 | ~605 MHz | 1.82 M | 1.56 / 4.49 | 582,530 (130 patches) |
| night-terrain | main | 99.3–99.4 / 90 | 699–707 / 0 | 8.43–8.48 ms | 0.96 | 640 MHz | 4.28 M | 3.60 / 4.88 | — |
| night-terrain | #731 | 120.3–120.4 / 120 | 1 / 0 | 6.00–6.03 ms | 0.85–0.86 | ~604 MHz | 2.36 M | 1.96 / 4.05 | 331,594 (74 patches) |

The vertex/fragment split is App time weighted by the profiler's `% Time
Shading` counters, from run 1. #731 brings both scenes to a steady 120 Hz. The
profiler counts all geometry, including grass and trees, plus Adreno's binning
pass. It therefore reads well above `/state.terrain` and stays above the 1.5 M
target. With the vertex stage halved, fragment shading is now 67–74% of the
frame. On terrain, texture fetch stalls are 34%.

## Desktop XR emulation

Run a Functor Lang game with `--emulate-xr` to synthesize the same
`Input.snapshot.xr` record that Quest supplies:

```sh
functor -d examples/my-xr-game run native --emulate-xr
```

The mouse moves the right controller over a rig-local plane; left-click or
Space drives trigger, Enter drives squeeze, arrows drive the thumbstick, and
1/2/3 drive primary, secondary, and thumbstick-click. No key drives the menu
button (desktop and web have none); inject `menu_pressed` through `POST /input`
to test a game's use of it. Both controller poses and
the identity head pose appear in `/state.input.xr`, including under
`--headless`. An `--input-script` can therefore drive the same emulated
controller levels for deterministic captures without adding a desktop-only
game API. `POST /pick {"hand":"right"}` finds the code that drew what a
controller points at (`docs/debug-runtime.md`).

For a floor-locked game (`Xr.floorLocked(true)`) the emulated head stands
`--xr-eye-height` metres above the floor (default 1.6), with the hands lifted
by the same amount, and the desktop view composes that head (or an injected
one) onto `Frame.camera`, as a headset would. Other games keep the identity
head and the authored view. Without `--emulate-xr` or an injected head (plain
desktop, web), there is no head to compose and the view is `Frame.camera` at the
feet, so a floor-locked game adds an eye height itself when
`Input.snapshot.xr` is `None`. `npm run test:floor-locked` checks the emulated
head height, floor-locked and not, headlessly; the view composition is
unit-tested (`view_camera`). `--xreal-tracking` does not compose the head. This is one shell adapter over the canonical snapshot; future
gamepad/mobile adapters should produce that same target-neutral record.

The emulator's fidelity is deliberately low: both hands sit on a fixed
rig-local plane (`z = -0.55`) with **identity orientations**, so gestures that
depend on depth (pulling a hand back toward your face) or on a controller's
rotation (aiming along a grip's forward) cannot be expressed by mouse and
keyboard at all. For those, **inject the sample directly** over the debug
server — `POST /input {"type":"xr", …}` sets the XR sample every following fixed
step feeds to `sampledInput`, so an arbitrary two-handed pose sequence is
scriptable and deterministic with no headset and no window. See
`docs/debug-runtime.md`, and `e2e/xr-pose-injection.mjs` for a worked
pose-sequence driver.

`examples/xr-controllers` is the shared-path reference: it maps both grip
poses through the authored camera, visualizes each aim direction, and pulls an
orb toward the right controller while trigger is held. Run it unchanged on
desktop or Quest:

```sh
functor -d examples/xr-controllers run native --emulate-xr
functor -d examples/xr-controllers run vr

# Reproducible held-trigger frame (the script path is project-relative):
functor -d examples/xr-controllers run native --emulate-xr \
  --input-script grab.script --capture-frame /tmp/xr-grab.png \
  --capture-at-frame 60
```

To hold an object, author it facing `+Z` with `+Y` up and place it at the
mapped grip with `Scene.atPose`, which keeps the controller's full orientation
(roll included; local `+X` lands on the hand's left):

```functor
let held = (camera, grip: Input.pose) =>
  Scene.cube()
    |> Scene.scaleXYZ(0.03, 0.03, 0.18)
    |> Scene.translate(Vec3.make(0.0, 0.0, 0.06))   // the blade sticks out ahead
    |> Scene.atPose(Camera3D.mapTrackedPose(camera, grip))
```

`examples/held-pose` draws an asymmetric marker this way.

`examples/fullbody` drives a whole upper body (Xbot) from the head and both
grips: `Anim.reach` + `Anim.orient` arms, a lagging torso, finger curls, and
tracking-loss blends, with a front-view twin on a render-target panel. It is
floor-locked and calibrates its scale from your eye height. `npm run
test:fullbody` injects crossed-arm, overhead, wrist-roll, loss and recentre
samples and checks the solved joints numerically.

## After bring-up (in rough order)

- The typed XR snapshot is exposed to Functor Lang through the per-tick
  `sampledInput` hook and maps through the authored rig with
  `Camera3D.mapTrackedPose`; desktop can synthesize the same record with
  `--emulate-xr`, and `examples/xr-controllers` exercises both paths. Keep
  gamepad and mobile-touch input as typed sibling domains rather than
  XR-specific producer APIs.
- Add the Android audio host; sound bytes already synchronize, but Quest
  currently drains playback commands.
- Add a browser surface over the isomorphic debug API for edit/push/inspect/
  capture without target-specific SDK calls.
- Make the release APK reproducible and publishable (release signing, CI
  artifact, install/update documentation).
- Visual/performance pass: gamma, then `GL_OVR_multiview2`; compare the current
  two-pass device benchmark against multiview on the same headset.
