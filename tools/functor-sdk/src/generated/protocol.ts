// Generated from the Rust debug-protocol types by ts-rs. Do not edit.
// Regenerate: UPDATE_TS=1 cargo test -p functor_runtime_common --features ts ts_bindings

/**
 * One-shots the shell has taken from the game since launch (`GET
 * /state.audio`): `played` was handed to the output device (or, in a
 * hidden run, played silently), `dropped` didn't (no
 * device, a missing or undecodable file). `recent` names the last few,
 * oldest first. Seeks and rewinds restore frames without re-running their
 * effects, so these stay put across one.
 */
export type AudioCounts = { played: number, dropped: number, recent: Array<string>, };

/**
 * A device battery reading, as `GET /state` reports it. A field the device
 * does not report is `null`.
 */
export type BatteryState = { level_pct: number | null, 
/**
 * `charging`, `discharging`, `not charging`, `full`, or `unknown`.
 */
status: "charging" | "discharging" | "not charging" | "full" | "unknown", 
/**
 * Connected to any charger (AC, USB, wireless, or dock).
 */
plugged: boolean, 
/**
 * Instantaneous battery current: negative = discharging, positive =
 * charging. On Quest 3 (µA from the device): about -2.6 A under a 120 Hz
 * scene, 0 when full on AC and asleep.
 */
current_now_ma: number | null, 
/**
 * The device's averaged current, same sign; Quest 3 doesn't report it.
 */
current_avg_ma: number | null, 
/**
 * Remaining charge, µAh.
 */
charge_uah: number | null, voltage_mv: number | null, temp_c: number | null, 
/**
 * Device wall clock (Unix epoch ms) when this reading was taken.
 */
sampled_ms: number, };

export type BodyFidelity = "unknown" | "low" | "high";

export type BodySummary = { tag: string, kind: "dynamic" | "kinematic" | "fixed" | "character", 
/**
 * It detects overlaps and pushes nothing.
 */
sensor: boolean, position: [number, number, number], 
/**
 * Unit quaternion, `[x, y, z, w]`.
 */
rotation: [number, number, number, number], velocity: [number, number, number], 
/**
 * A `dynamic` body at rest, which the solver skips until it is disturbed.
 */
sleeping: boolean, 
/**
 * Whether a `character` stands on walkable ground.
 */
grounded?: boolean, };

/**
 * A camera description produced by the game's `draw3d`. Stores plain scalars
 * (so it serializes cleanly across the wasm boundary); the runtime turns it
 * into view/projection matrices at render time via `view_matrix` /
 * `projection_matrix`.
 */
export type Camera = { eye: [number, number, number], target: [number, number, number], up: [number, number, number], 
/**
 * Vertical field of view, in radians.
 */
fov_radians: number, near: number, far: number, 
/**
 * Orthographic: half the view's height in world units
 * (`Camera3D.orthographic`), and `fov_radians` is unused. `None` is a
 * perspective camera.
 */
ortho_half_height?: number, };

/**
 * One frame's `Scene.cells` portal culling, summed over its eye and
 * render-target passes: portal walks, the cells they reached, and
 * `Scene.inCells` subtrees hidden; then each walk.
 */
export type CellsCounts = { walks: number, visible: number, hidden: number, 
/**
 * One per walk (graph and pass) in draw order, the first
 * [`MAX_CELLS_WALKS`]. `default` because a runtime that doesn't report
 * it omits it.
 */
graphs: Array<CellsWalk>, };

/**
 * One `Scene.cells` graph's walk from one eye: the cells it reached (all
 * when it drew everything), its portal crossings and those it cut for
 * size, whether it started outside every cell, and whether it drew
 * everything (an eye in no cell and no exterior portal, or a walk too long).
 */
export type CellsWalk = { visible: number, portals: number, cut: number, outside: boolean, everything: boolean, };

/**
 * `GET /state`'s `clock` (v37): whether time runs, and the recorded window
 * a timeline can seek in.
 */
export type ClockState = { 
/**
 * Pinned by `POST /time` (`set`, `advance`, `cancel`), `POST /seek`, or
 * the shell's own scrubber. Steps an `advance` queued still run.
 */
paused: boolean, 
/**
 * Who asked for the pause (v52). Omitted while running, and when the
 * request did not say (the shell's own scrubber, `POST /seek`, a client
 * that sends no `by`).
 */
paused_by?: PausedBy, 
/**
 * The seekable window, numbered as `frame`. Omitted before the first
 * recorded step, and for producers that record no history.
 */
recorded?: RecordedFrames, 
/**
 * Bumps when recorded frames are replaced (a branch, a hot reload that
 * restarts history, a project load); `GET /input-log`'s `generation`.
 */
generation: number, 
/**
 * Successful code swaps (hot reloads) since the program loaded.
 */
program_revision: number, };

/**
 * Two bodies that touch, `a` before `b`. Solid ones count from just before
 * they meet, as `Physics.events` does.
 */
export type ContactSummary = { a: string, b: string, 
/**
 * One is a sensor: they overlap, and neither is pushed.
 */
sensor: boolean, 
/**
 * World point with the largest normal impulse, when a solver pair is available.
 */
point?: [number, number, number], 
/**
 * World normal at that point, directed from a to b.
 */
normal?: [number, number, number], 
/**
 * Normal impulse at that point, in N·s.
 */
impulse?: number, };

/**
 * One frame's frustum culling, summed over every pass (shadow, render
 * targets, each eye): draws tested against the pass's frustum, and those
 * skipped. A hardware-instanced node counts once.
 */
export type CullCounts = { tested: number, culled: number, };

/**
 * `/state.link`: the headset's device link.
 */
export type DeviceLinkState = { 
/**
 * The paired desktop's name.
 */
paired: string | null, linked: boolean, 
/**
 * A pairing in progress or just ended, as the headset's overlay shows it.
 */
pairing: PairingState | null, 
/**
 * The push-to-talk toast, while it shows (v42).
 */
voice?: VoiceToast, 
/**
 * The headset panel (v43). Omitted before the shell has one.
 */
panel?: PanelState, };

/**
 * A headset display's refresh-rate state, in Hz, as `GET /state` reports it.
 */
export type DisplayRefreshRate = { 
/**
 * The rate the display is running at, as last confirmed by the runtime.
 */
current: number, 
/**
 * The rate this session last asked for; `None` before any request.
 */
requested: number | null, 
/**
 * The rates the display offers.
 */
available: Array<number>, };

/**
 * Where a shell's environment depth comes from, as `GET /state.xr.depth`
 * reports it.
 */
export type EnvironmentDepthMode = "device" | "waiting" | "emulated" | "unavailable";

/**
 * `GET /state.xr.depth` (debug protocol v25): present when the game's
 * `config` requests `Xr.scene`.
 */
export type EnvironmentDepthState = { mode: EnvironmentDepthMode, 
/**
 * The depth image's size in texels; 0 until one exists.
 */
width: number, height: number, 
/**
 * Depth images acquired (device) or stand-in depth passes rendered
 * (emulated) since launch.
 */
frames: number, warning?: string, };

/**
 * Fixed foveated rendering level (`Xr.Off` … `Xr.High`): how coarsely the
 * eye-buffer periphery is shaded. Maps 1:1 onto `XR_FB_foveation`'s levels.
 */
export type FoveationLevel = "off" | "low" | "medium" | "high";

/**
 * One frame as the shell saw it. Times are µs; counts are this frame's (the
 * sim side's since the previous snapshot).
 */
export type FrameRecord = { 
/**
 * The shell's sim step count after this frame's steps.
 */
frame: number, 
/**
 * `/state.rendered_frames` after this frame (0 under `--headless`).
 */
rendered_frame: number, 
/**
 * Fixed sim steps this frame ran.
 */
steps: number, 
/**
 * Wall time since the previous frame (headless: this iteration's work).
 */
frame_us: number, 
/**
 * All producer work in this frame's snapshot; the stages below are parts
 * of it.
 */
sim_us: number, update_us: number, tick_us: number, 
/**
 * The whole physics phase, `physics_reconcile_us` and `physics_step_us`
 * included.
 */
physics_us: number, physics_reconcile_us: number, physics_step_us: number, draw_us: number, 
/**
 * The render thread blocked on the sim thread.
 */
sim_wait_us: number, 
/**
 * Shell asset driving: preloads and terrain heightmap decodes.
 */
assets_us: number, 
/**
 * Shell rendering. Quest's includes swapchain waits and frame submission.
 */
render_us: number, 
/**
 * Desktop: the buffer swap. Quest: `xrWaitFrame`.
 */
present_us: number, 
/**
 * `Scene.instanced` instance-buffer uploads.
 */
instance_uploads: number, 
/**
 * GPU bytes uploaded: buffers and textures, instance data included.
 */
upload_bytes: number, 
/**
 * Frustum tests and the draws they skipped.
 */
cull_tested: number, cull_culled: number, bodies_created: number, bodies_removed: number, 
/**
 * The physics world's size after its last step.
 */
bodies: number, colliders: number, 
/**
 * Quest: display periods since the previous frame's predicted display
 * time (1 = on time, 2 or more = missed). 0 where unknown.
 */
display_periods: number, };

/**
 * `/state.frame_stats`: the ring's stage distributions.
 */
export type FrameStats = { 
/**
 * Frames in the ring.
 */
frames: number, 
/**
 * Spikes since launch.
 */
spikes: number, spike_threshold_us: number, 
/**
 * `frame`, `sim`, `update`, `tick`, `physics`, `physics.reconcile`,
 * `physics.step`, `draw`, `sim.wait`, `assets`, `render`, `present`.
 */
stages: { [key in string]: StagePercentiles }, };

/**
 * `GET /frames`.
 */
export type FramesReport = { stats: FrameStats, 
/**
 * The newest frames, oldest first.
 */
frames: Array<FrameRecord>, };

export type FunctionKind = "function" | "lambda" | "builtin" | "engine";

/**
 * `POST /profile`'s answer. Timing each call adds to `total_us`, so compare
 * functions with each other rather than with `GET /frames`.
 */
export type FunctionProfile = { 
/**
 * Frames recorded; every number below is a mean per frame.
 */
frames: number, 
/**
 * Every function called, the most `self_us` first.
 */
functions: Array<FunctionTime>, };

export type FunctionTime = { name: string, kind: FunctionKind, 
/**
 * Where it is defined, `waves.fun:12`, and the column of a
 * lambda's body; none for a builtin or the engine's.
 */
at?: string, calls: number, 
/**
 * In it, but not in what it called.
 */
self_us: number, 
/**
 * In it and all it called.
 */
total_us: number, };

/**
 * `GET /state.xr.mesh` (debug protocol v25): the room fused from the
 * environment depth (`Frame.withFusedRoom`).
 */
export type FusedMeshState = { 
/**
 * Chunks with surface (each 8 voxels on a side).
 */
chunks: number, triangles: number, 
/**
 * Depth frames fused since `Xr.scene` turned on.
 */
fused_frames: number, 
/**
 * Voxel edge, metres.
 */
voxel_m: number, 
/**
 * Chunk colliders of a `Physics.fusedRoom` body (0 without one).
 */
colliders: number, 
/**
 * The floor height those colliders are snapped to, metres; absent until
 * the floor has been seen.
 */
floor_m?: number, };

/**
 * The launch-time `config` value.
 */
export type GameConfig = { xr: XrConfig, };

/**
 * The per-frame `settings(model)` value.
 */
export type GameSettings = { xr: XrSettings, };

/**
 * Target-neutral state for the primary connected gamepad, aligned to the
 * standard mapping GLFW (`glfwGetGamepadState`) and the Web Gamepad API
 * share.
 *
 * Face buttons are POSITIONAL (`south` is the bottom face button — A on
 * Xbox, Cross on PlayStation, B on Nintendo), because letter names swap
 * between vendors. Sticks are `-1..1` with **up-positive Y**, matching the
 * XR thumbstick convention — a shell that polls a pad must negate GLFW's
 * and the browser's down-positive axes at its boundary. Triggers are
 * `0..1`. Values are raw (no deadzone shaping); games apply their own.
 *
 * The desktop windowed shell polls the first standard-mapping pad via GLFW
 * (`desktop_gamepad` in `functor-runtime-desktop`), with debug injection
 * (`POST /input` `{"type":"gamepad",…}`) winning over the poll; the web
 * shell polls the browser Gamepad API each frame (`web_gamepad` in
 * `functor-runtime-web`). Presence is sticky on both: while input is gated
 * (window/document unfocused, clock pinned) a connected pad reads
 * rest-level controls rather than vanishing. Headless has no GLFW instance,
 * so there the domain exists only while injected.
 *
 * Levels only, no edge sets: pads are polled, so a press always spans at
 * least one render frame and shows up in at least one sample — games detect
 * edges against their model, exactly as XR games do.
 *
 * Deserialization defaults every missing field, so a debug-injected sample
 * (`POST /input` `{"type":"gamepad",…}`) can name only the controls it
 * drives.
 */
export type GamepadSnapshot = { left_stick: [number, number], right_stick: [number, number], left_trigger: number, right_trigger: number, south: boolean, east: boolean, west: boolean, north: boolean, left_bumper: boolean, right_bumper: boolean, left_stick_pressed: boolean, right_stick_pressed: boolean, dpad_up: boolean, dpad_down: boolean, dpad_left: boolean, dpad_right: boolean, start: boolean, select: boolean, };

/**
 * Pulses since launch (`GET /state.haptics`): `sent` were handed to the
 * controller (counted without one on desktop and headless), `dropped` lost
 * their frame's arbitration or were refused (an unfocused headset session,
 * or one that stopped before they played). `recent` keeps the last few sent, oldest first.
 */
export type HapticCounts = { sent: number, dropped: number, recent: Array<HapticRecord>, };

/**
 * Which controller vibrates (`Xr.Left` / `Xr.Right`).
 */
export type HapticHand = "left" | "right";

/**
 * A pulse the shell took, as `GET /state` lists it.
 */
export type HapticRecord = { hand: HapticHand, amplitude: number, seconds: number, 
/**
 * `GET /state`'s `frame` when the shell took it.
 */
frame: number, };

/**
 * `GET /state`'s `http`: the shell's `Effect.httpGet`/`httpPost` requests
 * since launch. A `pending` that stays above 0 is a request that never
 * answers.
 */
export type HttpStats = { 
/**
 * Handed to the transport; result not yet delivered to the game.
 */
pending: number, 
/**
 * Delivered with an HTTP status (any status, 404 included).
 */
completed: number, 
/**
 * Delivered as `Net.Failure`: transport errors, and requests the shell
 * cannot perform.
 */
failed: number, };

/**
 * An event injected by `POST /input`.
 */
export type InputCommand = { "type": "key", key: string, down: boolean, } | { "type": "mouse_move", x: number, y: number, } | { "type": "mouse_wheel", delta: number, } | { "type": "mouse_button", button: string, down: boolean, } | { "type": "ui_event", slot: number, kind: UiEventKind, } | { "type": "webview_event", slot: number, kind: UiEventKind, } | { "type": "xr" } & XrInputSnapshot | { "type": "xr_clear" } | { "type": "gamepad" } & GamepadSnapshot | { "type": "gamepad_clear" } | { "type": "touch", phase: TouchPhase, id: number, x: number, y: number, };

/**
 * `GET /input-log`: the recorder's retained steps, numbered as `GET /state`
 * numbers `frame` (step `N` produced the state reported as frame `N`).
 * Retention is bounded (the time-travel window), so a recording client polls
 * with `from` = the last step it holds + 1 and treats `oldest > from` as lost
 * steps.
 */
export type InputLog = { 
/**
 * Bumps when recorded history may be replaced (a rewind, a reload that
 * resets it, a project load): steps from before a change don't continue.
 */
generation: number, 
/**
 * For each of the latest generations, newest last: the last step it
 * shares with the generation before it (0: none; v63). A client that kept
 * older steps drops those past the lowest since its last read.
 */
branches: Array<number>, 
/**
 * Oldest and newest retained steps; 0 and 0 when none are.
 */
oldest: number, newest: number, steps: Array<InputLogStep>, };

/**
 * One recorded step of [`InputLog`].
 */
export type InputLogStep = { frame: number, 
/**
 * The game clock after the step, and the step's delta (seconds).
 */
tts: number, dts: number, 
/**
 * The sampled snapshot `sampledInput` received; `None` for a game that
 * doesn't define it.
 */
input: InputSnapshot | null, 
/**
 * The step's recorded edge events (v37), as timeline marks. `default`
 * because a pre-v37 runtime omits it.
 */
marks: Array<TimelineMark>, 
/**
 * The same events as data (v41), in order, for `run native
 * --replay-input`; `default` because a pre-v41 runtime omits it.
 */
events: Array<unknown>, };

/**
 * Runtime-owned input sampled for one fixed simulation step.
 *
 * Keyboard and mouse retain their event entry points, while this plain-data
 * snapshot exposes both levels and de-duplicated transitions through the
 * extensible shell → producer seam. XR, gamepad, and touch are typed device
 * domains; further devices add sibling fields without turning device
 * capabilities into stringly-typed maps or adding target-specific producer
 * methods.
 */
export type InputSnapshot = { 
/**
 * Keys currently held, in canonical discriminant order.
 */
held_keys: Array<Key>, 
/**
 * Keys whose level changed from up to down since the previous simulation
 * step, in canonical discriminant order.
 */
pressed_keys: Array<Key>, 
/**
 * Keys whose level changed from down to up since the previous simulation
 * step, in canonical discriminant order.
 */
released_keys: Array<Key>, 
/**
 * Last known mouse position and the logical surface extent sharing its
 * coordinate space.
 */
mouse: MouseSnapshot, 
/**
 * Live XR tracking/controller state when the target supplies it.
 *
 * Omitted rather than serialized as `null` on non-XR targets, preserving
 * the existing desktop `/state` wire shape.
 */
xr?: XrInputSnapshot, 
/**
 * Live state of the primary connected gamepad when the target supplies
 * one. `None` means no pad is connected — a capability signal, so a game
 * can key control hints off it.
 *
 * Omitted rather than serialized as `null` when absent, like `xr`.
 */
gamepad?: GamepadSnapshot, 
/**
 * Live touch contacts when the target supplies them. `Some` signals
 * touch CAPABILITY (a touch surface exists), so a game can decide to
 * show touch UI; an idle touchscreen is `Some` with empty lists, and
 * `None` means no touch surface at all. The web shell declares
 * capability up front on touch-capable devices (`maxTouchPoints > 0`)
 * and folds the page's touch events through the shared reducer; desktop
 * has no touch hardware source, so there the domain exists only while
 * debug-injected.
 *
 * Omitted rather than serialized as `null` when absent, like `xr`.
 */
touch?: TouchSnapshot, };

/**
 * One frame's `Scene.instanced` instance-buffer uploads.
 */
export type InstanceUploads = { count: number, bytes: number, };

/**
 * `GET /state`'s `invariant` (v56): the latest settled failure of the
 * game's `invariant` hook.
 */
export type InvariantViolation = { 
/**
 * The frame the failure was observed in, numbered as `frame` (what
 * `POST /seek` takes): the recorded step it happened during, or the
 * frame shown when no step recorded it (a zero-delta bootstrap,
 * `--fixed-time`, input between steps). A failing `init` names frame
 * 0, the bootstrap, which `POST /seek` can't reach. That frame's model
 * may hold again: an input can break the model and the same step's
 * `tick` repair it.
 */
frame: number, 
/**
 * Whether a recorded step observed it, so seeking to `frame` shows that
 * step. `false` when `frame` only names the frame shown: its recording
 * predates the failure, and a seek drops the failing model (v57).
 */
recorded: boolean, 
/**
 * The report: the failing model, or the hook's error.
 */
message: string, 
/**
 * The GIF of the steps up to the failure, once written (v58): a path on
 * the runtime's machine, its PNG of the failing frame beside it.
 * Desktop, with a window (`--hidden` counts), when `recorded`.
 */
gif?: string, };

export type JsonValue = number | string | boolean | Array<JsonValue> | { [key in string]: JsonValue } | null;

/**
 * Canonical key identifier shared across the F# <-> Rust boundary and all
 * runtimes (desktop GLFW, web). Producers (e.g. the desktop runtime's
 * `glfw::Key` mapping in `functor-runtime-desktop`) translate their platform
 * key into this enum and pass its `as i32` discriminant across the dylib/wasm
 * boundary. The F# `Input.Key` DU mirrors these discriminants in
 * `Input.ofKeyCode` — keep the two in sync when adding keys.
 */
export type Key = "Unknown" | "A" | "B" | "C" | "D" | "E" | "F" | "G" | "H" | "I" | "J" | "K" | "L" | "M" | "N" | "O" | "P" | "Q" | "R" | "S" | "T" | "U" | "V" | "W" | "X" | "Y" | "Z" | "Up" | "Down" | "Left" | "Right" | "Space" | "Enter" | "Escape" | "Num0" | "Num1" | "Num2" | "Num3" | "Num4" | "Num5" | "Num6" | "Num7" | "Num8" | "Num9" | "Tab" | "Shift" | "Control" | "Alt" | "F1" | "F2" | "F3" | "F4" | "F5" | "F6" | "F7" | "F8" | "F9" | "F10" | "F11" | "F12" | "Minus" | "Equal" | "LeftBracket" | "RightBracket" | "Backslash" | "Semicolon" | "Quote" | "Comma" | "Period" | "Slash";

/**
 * `/state.mirror`: how a `--mirror` session follows its source.
 */
export type MirrorState = { 
/**
 * The debug server mirrored.
 */
source: string, 
/**
 * Whether a client streams this session, so it polls the source.
 */
watched: boolean, 
/**
 * Snapshots received since launch.
 */
frames: number, 
/**
 * Snapshots received in the last second.
 */
fps: number, 
/**
 * The last poll's round trip, in ms.
 */
latency_ms: number | null, 
/**
 * The source's `rendered_frames` in the snapshot shown.
 */
source_frame: number | null, 
/**
 * The source's `tts` in the snapshot shown.
 */
source_tts: number | null, 
/**
 * The view the snapshot was drawn from.
 */
view: Camera | null, 
/**
 * Why the last poll failed, until one succeeds.
 */
error: string | null, };

/**
 * A fixed set of modeled mouse buttons.
 *
 * A record rather than a `Vec<MouseButton>`: buttons are a tiny fixed set,
 * and a game asks a named question (`snapshot.mouse.buttons.left` or
 * `snapshot.mouse.pressed.left`) rather than iterating them. Further buttons
 * (back/forward) can join as sibling fields.
 */
export type MouseButtons = { left: boolean, right: boolean, middle: boolean, };

/**
 * Last known mouse position in logical shell coordinates, the matching
 * surface extent, held buttons, and this step's button transitions.
 *
 * Desktop supplies GLFW window points and web supplies CSS pixels. Keeping
 * the extent beside the position makes pointer mapping independent of
 * framebuffer/Retina scale.
 */
export type MouseSnapshot = { x: number, y: number, 
/**
 * Logical width in the same coordinate space as [`Self::x`].
 */
surface_width: number, 
/**
 * Logical height in the same coordinate space as [`Self::y`].
 */
surface_height: number, 
/**
 * Buttons held right now — the level complement of the `mouseButton`
 * edges. Defaulted on the wire so an older `/state` capture (and a
 * hand-written debug injection) still deserializes.
 */
buttons: MouseButtons, 
/**
 * Buttons whose level changed from up to down since the previous
 * simulation step.
 */
pressed: MouseButtons, 
/**
 * Buttons whose level changed from down to up since the previous
 * simulation step.
 */
released: MouseButtons, };

/**
 * The first items of a list in its documented order, and how many it has in
 * all: `{"total":812,"truncated":true,"items":[…]}`.
 */
export type Page<T> = { 
/**
 * Items that matched, whether or not they are here.
 */
total: number, 
/**
 * Some that matched are not here: the page reached its limit or its
 * size bound.
 */
truncated: boolean, items: Array<T>, };

/**
 * A pairing as the headset shows it.
 */
export type PairingState = { "stage": "searching" } | { "stage": "code", desktop: string, code: string, confirmed: boolean, } | { "stage": "paired", desktop: string, } | { "stage": "failed", reason: string, };

/**
 * The headset panel as navigated, and the wrist light shown while it is
 * closed. Ids and counts only.
 */
export type PanelState = { open: boolean, 
/**
 * `now`, `talk`, `tasks` or `pair`.
 */
section: string, 
/**
 * The task whose page shows.
 */
page: number | null, 
/**
 * The focused content item; `None`: the section list.
 */
focus: number | null, 
/**
 * The action waiting for its confirm press: `keep`, `revert`, `stop`.
 */
confirm: string | null, 
/**
 * The desktop's task in front of the user, and how many it listed.
 */
now: number | null, tasks: number, 
/**
 * While closed and linked with a task.
 */
wrist: WristLight | null, 
/**
 * The task whose conversation page shows (v46).
 */
conversation: number | null, 
/**
 * That page shows the newest text (not scrolled up).
 */
following: boolean, 
/**
 * Items in the conversation the desktop sent, and whether the agent
 * waits on a question.
 */
said: number, question: boolean, };

/**
 * How a shell is showing the real world behind `Frame.withPassthrough`
 * frames, as `GET /state.passthrough` reports it.
 */
export type PassthroughMode = "composited" | "emulated" | "paused" | "unavailable";

/**
 * `GET /state.passthrough` (debug protocol v20): present when the game's
 * `config` requests passthrough.
 */
export type PassthroughState = { mode: PassthroughMode, 
/**
 * Why the feed is unavailable, when it is.
 */
warning?: string, 
/**
 * `GET /state.passthrough.camera`: the `Xr.streamCamera` stream, present
 * while `settings` asks for one.
 */
camera?: SensorStreamState, };

/**
 * Who paused the clock (v52).
 */
export type PausedBy = "agent" | "user" | "start" | "invariant";

/**
 * `GET /physics`: the world as of its last step, in world units.
 */
export type PhysicsSummary = { 
/**
 * By tag, whole: it is the body's identity.
 */
bodies: Page<BodySummary>, 
/**
 * The pairs the last step found touching, by tag, of which one is
 * `dynamic`: the solver pairs no others. One that touched and parted
 * between two reads is not here.
 */
contacts: Page<ContactSummary>, 
/**
 * Last 64 transitions, newest first, filtered before pagination.
 */
recent: Page<RecentContact>, 
/**
 * Older transitions were evicted before filtering by tag.
 */
history_evicted: boolean, 
/**
 * What this read cannot tell.
 */
unsupported: Array<string>, };

/**
 * `POST /pick`'s answer.
 */
export type Pick = { 
/**
 * The state frame it was read in, as `GET /state` numbers `frame`.
 */
frame: number, 
/**
 * `None` where nothing wrote depth: sky, 2D, a translucent surface. A
 * controller hits geometry, translucent or not.
 */
hit: PickHit | null, 
/**
 * The `.fun` code that drew it, for a controller or where asked for:
 * [`crate::source_pick::pick_json`]. Its `error` says why there is none.
 */
source?: unknown, };

/**
 * What to point with, sent through `POST /pick`: a point where there is one
 * picture, or a controller.
 */
export type PickCommand = PickPoint | PickHand;

/**
 * Along a controller's aim (real, emulated or injected): the latest sample, which can be newer
 * than the last step's `sampledInput`.
 */
export type PickHand = { hand: HapticHand, };

/**
 * The surface drawn at a picked point, in world space.
 */
export type PickHit = { position: [number, number, number], 
/**
 * Unit, facing the viewer. `None` when no neighbouring pixel shows a
 * surface, and for a controller.
 */
normal: [number, number, number] | null, 
/**
 * From the view's eye, or the controller.
 */
distance: number, };

/**
 * A point of the rendered picture: 0..1 from its top left, so a scaled
 * `/stream` or `/capture` needs no pixel sizes.
 */
export type PickPoint = { x: number, y: number, 
/**
 * Also find the code that drew it ([`Pick::source`], v66): runs `draw`
 * once more, so only when asked.
 */
source?: boolean, };

/**
 * `GET /state`'s `pointer` (v45): whether the game takes the mouse captured
 * (`"mouseCapture"` on, the cursor policy not `visible`, and the game has a
 * mouse hook) or with a visible cursor.
 */
export type PointerMode = "captured" | "visible";

/**
 * `POST /profile`'s body.
 */
export type ProfileCommand = { 
/**
 * How many frames to record, 1 to [`MAX_FRAMES`]; [`DEFAULT_FRAMES`]
 * when left out.
 */
frames: number, };

export type RecentContact = { 
/**
 * Fixed physics step, starting at one.
 */
step: number, started: boolean, 
/**
 * Stops carry the pair alone. Starts include any available solver details.
 */
contact: ContactSummary, };

/**
 * The oldest and newest frames of a recorded window, inclusive.
 */
export type RecordedFrames = { oldest: number, newest: number, };

/**
 * How the last pushed reload settled.
 */
export type ReloadOutcome = { 
/**
 * False when the reload was rejected (the old program keeps running) or
 * superseded by a newer push.
 */
ok: boolean, 
/**
 * From the push reaching the shell to its answer.
 */
ms: number, 
/**
 * `/state.rendered_frames` when it settled.
 */
rendered_frame: number, 
/**
 * Whether the running program's first step after the swap (with any
 * draw before it) raised no error (v55, `/state.errors`). Omitted until
 * that step has run, for a rejected reload, and once a file-watch reload
 * or a load replaces the pushed program.
 */
first_step_ok?: boolean, 
/**
 * The fields the kept model lacked, added from the new `init`, by dotted
 * path (`player.eyeY`); a reload that recomputed the timeline plays them
 * on from there. Omitted when none, and as `first_step_ok` is once
 * another program replaces the pushed one.
 */
filled_fields?: Array<string>, };

/**
 * What the indicator draws.
 */
export type ReloadShown = "loading" | "ok" | "failed";

/**
 * `/state.reload`.
 */
export type ReloadState = { 
/**
 * A pushed reload has not answered yet.
 */
in_progress: boolean, 
/**
 * What the indicator draws now, fades included; omitted when hidden.
 */
shown?: ReloadShown, last?: ReloadOutcome, };

/**
 * Snapshot returned by `GET /state`.
 *
 * `viewport`, `input`, and `model` retain the desktop wire shape. `views` is
 * the target-neutral representation of mono or stereo output; `viewport` is
 * retained as the primary/legacy output extent for SDK compatibility.
 */
export type RuntimeState = { 
/**
 * The recorded sim steps behind the state the scene shows (v28): 0 before
 * the first, one more per step, the target after `POST /rewind` (which
 * takes this number), the scrubbed frame's while scrubbing. Zero-dt ticks
 * record nothing, so it stays 0 under `--fixed-time`. The shell's tick
 * count for a game that records no history.
 */
frame: number, 
/**
 * Frames the shell has rendered and submitted since launch (v29): one per
 * buffer swap on desktop, one per `xrEndFrame` with layers on a headset,
 * 0 under `--headless`. Unlike `frame` it advances while the clock is
 * paused or pinned, so it is the liveness signal for "is it rendering".
 * `default` because a pre-v29 runtime omits it.
 */
rendered_frames: number, tts: number, 
/**
 * Clock steps queued by `POST /time` `advance` and not yet run. Zero means
 * every requested step has been simulated, which is how a harness knows a
 * batched advance has fully landed without guessing a frame target.
 */
pending_steps: number, 
/**
 * How many times the game's model has been REPLACED by game logic since
 * the program loaded — every `tick`/`input`/`update` return and every
 * effect or network fold, counted at the producer's single model
 * assignment.
 *
 * This is the version label for a networked model, and `frame` is not:
 * pausing pins the CLOCK, not the transport, so a paused session keeps
 * folding inbound messages through `update` while `frame` stands still.
 * A driver that wants "did anything land since my snapshot" compares this.
 *
 * It counts replacements BY GAME LOGIC. Replacing the model from OUTSIDE
 * the game deliberately does not count: a hot reload (which rebinds it),
 * a whole-project load, a `/rewind` or a timeline seek. Those are things
 * the driver itself just performed, and each hands back fresh state to
 * re-baseline from — a counter that moved for them too could not tell
 * "the network changed my model" from "I rewound it". `default` because a
 * pre-v10 runtime omits it.
 */
model_revision: number, 
/**
 * Inbound network events the shell has accepted from its transport and
 * not yet delivered into the game
 * ([`crate::net::inbound_pending`]) — connection events and completed
 * HTTP responses. Zero is the quiescence signal a harness waits on before
 * snapshotting a baseline; it cannot see a packet still on the wire, so it
 * is a lower bound on outstanding network work. `default` because a
 * pre-v10 runtime omits it.
 */
pending_net: number, 
/**
 * The shell's `Effect.httpGet`/`httpPost` requests (v31): a `pending`
 * that never falls is a request that never answers. `default` because
 * a pre-v31 runtime omits it.
 */
http: HttpStats, 
/**
 * Pushed hot reloads (v35): one in flight, what the shell's indicator
 * draws, and how the last settled. The indicator shows in `/capture`
 * for [`crate::reload_indicator::HOLD`] after a push answers, then fades
 * for [`crate::reload_indicator::FADE`]. `default`
 * because a pre-v35 runtime omits it.
 */
reload: ReloadState, 
/**
 * The game's step errors (v55): what its entry points raised since the
 * program loaded, and whether the latest step, or the one sought,
 * raised one. Omitted by producers that don't keep them.
 */
errors?: StepErrors, 
/**
 * The clock and its recorded history (v37). `default` because a pre-v37
 * runtime omits it.
 */
clock: ClockState, viewport: RuntimeViewport, views: Array<RuntimeView>, 
/**
 * The structured JSON view of the model
 * ([`crate::protocol::GameProducer::state_json`]) — the default thing to
 * read: parseable, total, lossy (callables/host values are sigil
 * placeholders). `Null` for producers without a structured model.
 * `default` because pre-v4 payloads carry Debug TEXT under this key —
 * version-gate before reading (see [`DEBUG_PROTOCOL_VERSION`]).
 */
model: JsonValue, 
/**
 * The Rust-`Debug` pretty-print of the model — the human/eyeball view,
 * strictly more faithful where `model` is lossy (full depth,
 * construction order, closure params). Opaque text; don't parse it.
 */
model_debug: string, input: InputSnapshot, 
/**
 * Where the game logic runs (`inline` on the render thread, or
 * `pipelined` on its own sim thread) and that thread's scheduling class
 * (v16). Omitted by runtimes that don't report it.
 */
sim_thread?: string, 
/**
 * How the game's own window treats the mouse (v45): `captured` when a
 * click would capture it for relative free-look, `visible` when the
 * cursor stays and moves are absolute. Omitted by runtimes without a
 * desktop pointer (the headset).
 */
pointer?: PointerMode, 
/**
 * The headset display's refresh rate (v15). `None` — and omitted from the
 * JSON — on runtimes that do not control one, such as desktop.
 */
display_refresh_rate?: DisplayRefreshRate, 
/**
 * The last rendered frame's `Scene.instanced` instance-buffer uploads
 * (0 on a headless runtime, which renders nothing). `default` because a
 * pre-v17 runtime omits it.
 */
instance_uploads: InstanceUploads, 
/**
 * The game's launch-time `config` (v18), fixed at load. Omitted when the
 * game defines none.
 */
config?: GameConfig, 
/**
 * The game's latest `settings(model)` (v18), which a headset runtime
 * applies on change. Omitted when the game defines no `settings` hook.
 */
settings?: GameSettings, 
/**
 * The last rendered frame's terrain draws (0 on a headless runtime).
 * `default` because a pre-v19 runtime omits it.
 */
terrain: TerrainDraws, 
/**
 * How the shell shows the real world behind passthrough frames (v20).
 * Omitted unless the game's `config` requests passthrough.
 */
passthrough?: PassthroughState, 
/**
 * The device battery (v21), sampled at most once per second. Omitted on
 * runtimes without one, such as desktop.
 */
battery?: BatteryState, 
/**
 * The last rendered frame's skinned-model work (0 on a headless
 * runtime). `default` because a pre-v22 runtime omits it.
 */
skinned: SkinnedWork, 
/**
 * The last rendered frame's frustum culling (0 on a headless runtime).
 * `default` because a runtime that doesn't report it omits it.
 */
cull: CullCounts, 
/**
 * The last rendered frame's portal culling (0 on a headless runtime).
 * `default` because a runtime that doesn't report it omits it.
 */
cells: CellsCounts, 
/**
 * Mean stage cost over the shell's last completed stats window (v22).
 * Omitted until a window completes, and by runtimes that render nothing.
 */
stages?: StageTimings, 
/**
 * Which runtime build is answering (v23): `pr | <sha7>` for a CI-built
 * Quest APK, `dev` for a local one. Omitted by runtimes that don't report it.
 */
build?: string, 
/**
 * The headset's scene understanding (v25): `depth`, its environment
 * depth. Omitted unless the game's `config` requests `Xr.scene`.
 */
xr?: XrState, 
/**
 * One-shot sounds played and dropped since launch
 * ([`crate::audio::AudioCounts`]). Omitted by runtimes that don't count
 * them, such as Quest.
 */
audio?: AudioCounts, 
/**
 * The headset's load status card (v50, [`crate::load_status`]): its
 * lines, heading first. Omitted while it is hidden and on desktop.
 */
load_status?: Array<string>, 
/**
 * Controller pulses (`Effect.haptic`) sent and dropped since launch
 * (v34, [`crate::haptics::HapticCounts`]). Omitted by runtimes that don't
 * count them.
 */
haptics?: HapticCounts, 
/**
 * p50/p99/max per stage over the shell's frame ring (v30); `GET /frames`
 * has the frames. Omitted before the first frame.
 */
frame_stats?: FrameStats, 
/**
 * The headset's device link to a desktop app (v38). Omitted by runtimes
 * without one, such as desktop.
 */
link?: DeviceLinkState, 
/**
 * The session this one mirrors (`--mirror`, v44). Omitted otherwise.
 */
mirror?: MirrorState, 
/**
 * The game's latest settled `invariant` failure (v56), not the first.
 * A hot reload keeps it while the new program still defines `invariant`
 * and the report was a failing model (an erroring or deleted hook is
 * forgotten), unless it recomputes a scrubbed history; a project load
 * clears it; a branch or rewind before its frame drops it and re-arms.
 * Omitted without one.
 */
invariant?: InvariantViolation, 
/**
 * The game's `pointingAt(model)` answer for the model shown (v60): what
 * the user points at, by the game's name for it, at most
 * [`crate::functor_lang_producer::MAX_POINTING_AT`] bytes. Omitted
 * without the hook, when it answers `None`, and under `?model=0`.
 */
pointing_at?: string, };

/**
 * One rendered view. Desktop reports one `main` view; stereo XR reports one
 * entry per eye. `name` is descriptive rather than a closed enum so future
 * runtimes can add views without revising the protocol.
 */
export type RuntimeView = { name: string, viewport: RuntimeViewport, 
/**
 * MSAA samples per pixel this view renders with (v27); omitted by
 * runtimes that don't report it.
 */
samples?: number, };

/**
 * A pixel rectangle in the runtime's output surface.
 */
export type RuntimeViewport = { width: number, height: number, };

export type SceneNodeSummary = { 
/**
 * Child indices from the root: `scene/0/2`, `sprite_layers/0/1`.
 */
path: string, kind: string, 
/**
 * A model's file or label, a text, or the first thing an `instanced` node
 * copies: at most 200 characters, then `…`.
 */
name?: string, 
/**
 * Where its origin is, in the space of its root.
 */
position: [number, number, number], 
/**
 * Copies an `instanced` node draws.
 */
instances?: number, };

/**
 * `GET /scene/summary`.
 */
export type SceneSummary = { 
/**
 * As `/state` numbers `rendered_frames`.
 */
rendered_frames: number, tts: number, 
/**
 * Every node by kind, groups and other wrappers included. An `instanced`
 * or `resident` node counts once, without what is inside it.
 */
counts: { [key in string]: number }, lights: number, 
/**
 * Their own frames are not counted or listed.
 */
render_targets: number, sprite_layers: number, 
/**
 * Depth-first, the 3D scene before the sprite layers.
 */
nodes: Page<SceneNodeSummary>, };

/**
 * Where and how often `Xr.streamDepth` or `Xr.streamCamera` sends frames.
 */
export type SensorStreamSettings = { url: string, 
/**
 * Frames a second, at most as many as the shell captures.
 */
hz: number, };

/**
 * A sensor stream's report: `GET /state.xr.stream` (`Xr.streamDepth`) or
 * `/state.passthrough.camera` (`Xr.streamCamera`), present while `settings`
 * asks for one.
 */
export type SensorStreamState = { url: string, hz: number, 
/**
 * Frames the server answered 2xx.
 */
sent: number, 
/**
 * Frames replaced by a newer one while a POST was in flight.
 */
dropped: number, 
/**
 * Frames that failed: a non-2xx answer, a timeout, no connection.
 */
errors: number, 
/**
 * The latest failure, or why nothing streams (a refused origin).
 */
last_error?: string, };

/**
 * One frame's skinned-model work, summed over every pass (shadow and each
 * eye): mesh draw calls (an instanced draw counts once), and pose
 * evaluations (one per skinned model per pass).
 */
export type SkinnedWork = { draws: number, pose_evals: number, };

export type SliderState = { value: number, min: number, max: number, };

/**
 * A frame over the spike threshold, with its neighbours.
 */
export type SpikeRecord = { frame: FrameRecord, 
/**
 * The disjoint stage that took longest, e.g. `physics.reconcile`.
 */
stage: string, stage_us: number, 
/**
 * Up to [`SPIKE_CONTEXT`] frames either side, oldest first, the spike
 * included. Frames after it fill in as they render.
 */
frames: Array<FrameRecord>, };

/**
 * `GET /spikes`.
 */
export type SpikesReport = { threshold_us: number, 
/**
 * Spikes since launch; `spikes` keeps the newest [`SPIKES`].
 */
total: number, 
/**
 * Oldest first.
 */
spikes: Array<SpikeRecord>, 
/**
 * Frames over [`STALL_US`] since launch, oldest first; the newest
 * [`STALLS`]. `default` because a pre-v48 runtime omits it.
 */
stalls: Array<StallRecord>, };

/**
 * One stage's distribution over the ring, µs.
 */
export type StagePercentiles = { p50_us: number, p99_us: number, max_us: number, };

/**
 * Mean per-frame stage cost over a shell's last completed [`StageWindow`]
 * (`frames` rendered frames): the sim stage, the render stage, the render
 * side's wait on the sim, and the wall time between rendered frames. Quest's
 * render stage includes swapchain waits and frame submission; desktop's
 * excludes the buffer swap.
 */
export type StageTimings = { frames: number, sim_ms: number, render_ms: number, sim_wait_ms: number, frame_ms: number, };

/**
 * A frame over [`STALL_US`], with what the shell was doing.
 */
export type StallRecord = { frame: FrameRecord, 
/**
 * The disjoint stage that took longest.
 */
stage: string, stage_us: number, 
/**
 * What the shell noted during this frame and the one before (work
 * started in one frame can land in the next): debug requests served,
 * e.g. `POST /capture`.
 */
during: Array<string>, };

/**
 * One distinct error in [`StepErrors::last`].
 */
export type StepError = { 
/**
 * What raised it: an entry point (`tick`, `draw`, `sampledInput`, …), a
 * handler (`http response`, `ui event tagger`, …) or `effects`.
 */
entry: string, 
/**
 * `path:line:col`; empty when unknown (an effect drain's report).
 */
at: string, 
/**
 * As last raised: it can name values that differ each time.
 */
message: string, 
/**
 * `/state.frame` of the step that last raised it.
 */
frame: number, 
/**
 * Times raised.
 */
count: number, };

/**
 * `/state.errors` (v55).
 */
export type StepErrors = { 
/**
 * Errors raised since the program loaded, repeats included. A reload or
 * load starts over.
 */
count: number, 
/**
 * The latest step (its draw included), or anything since, raised
 * one: the game is not stepping, whatever `frame` and `stages` say.
 * After a seek or rewind, the step shown did, or redrawing it.
 */
failing: boolean, 
/**
 * The most recently raised distinct errors (at most [`KEPT`]), in the
 * order first raised.
 */
last: Array<StepError>, };

/**
 * A hidden session's new picture size, sent through `POST /surface`: in
 * points, the space `/input` mouse coordinates are in.
 */
export type SurfaceCommand = { width: number, height: number, };

/**
 * An agent's stance (D34), as the desktop reports it.
 */
export type TaskStance = "thinking" | "working" | "waiting" | "done" | "failed" | "queued";

/**
 * One frame's terrain draws, summed over every draw of the frame (a stereo
 * frame draws the shared patch set once per eye, so it counts twice).
 * `vertices` is patches × the patch mesh's vertex count (grid + skirt).
 */
export type TerrainDraws = { patches: number, vertices: number, };

/**
 * One recorded event as a timeline shows it: `kind` (`key-down`,
 * `mouse-button-up`, `ui-input`, …) and a human `label` (`W down`).
 */
export type TimelineMark = { kind: string, label: string, };

/**
 * One touch contact transition at the shell boundary.
 */
export type TouchPhase = "begin" | "move" | "end" | "cancel";

/**
 * One touch contact in the same top-left-origin logical coordinate space as
 * [`MouseSnapshot`] (window points natively, CSS pixels on web; fractional
 * `f32`, unlike the mouse's integer point). `id` is a small shell-assigned
 * ordinal stable for the contact's lifetime — shells remap the platform's
 * arbitrary identifiers.
 */
export type TouchPoint = { id: number, x: number, y: number, };

/**
 * Touch levels and this step's de-duplicated transitions.
 *
 * `touches` are the active contacts at their current positions — the level
 * complement of the edge lists, exactly the keyboard's
 * `held`/`pressed`/`released` contract: `pressed`/`released` survive render
 * frames with no simulation step, are consumed by the first catch-up step,
 * and are empty on later substeps. A quick tap can appear in both edge
 * lists while `touches` no longer carries the contact. A cancelled contact
 * (the platform stole the gesture) reports through `released` — a touch
 * never leaks held.
 */
export type TouchSnapshot = { touches: Array<TouchPoint>, pressed: Array<TouchPoint>, released: Array<TouchPoint>, };

export type TraceBindingSummary = { name: string, file: string, start: number, site: string, 
/**
 * Times this site was reached; `preview` is the last value.
 */
count: number, preview: string, };

export type TraceInvocationSummary = { entry: string, 
/**
 * Which of the frame's `count` calls of `entry` this is, from 0.
 */
index: number, count: number, 
/**
 * What caused the call. It, names and previews are cut at 200 characters,
 * with `…`.
 */
provenance: string, result_preview: string, 
/**
 * The returned value as structure, with `fields=result`; `{"$truncated":
 * why}` in place of one over 64 KiB, or past the page's 256 KiB of detail
 * or the whole trace's budget.
 */
result?: JsonValue, 
/**
 * The values its binders and variables had, with `fields=bindings`: at most
 * 64 KiB. Also `truncated` when the recorder stopped at its own cap, and
 * then `total` and the counts are of what it recorded.
 */
bindings?: Page<TraceBindingSummary>, };

/**
 * `GET /trace/summary`: which entry points the paused frame ran and what
 * each returned.
 */
export type TraceSummary = { 
/**
 * `false` while the game runs, when there are no invocations.
 */
paused: boolean, 
/**
 * As the whole trace numbers it: from 0, so one less than `/state`'s
 * once a step has run.
 */
frame?: number, tts?: number, 
/**
 * In the order they ran, `draw` last.
 */
invocations: Page<TraceInvocationSummary>, };

/**
 * A pose reported by a tracking system, in its right-handed local space.
 *
 * The orientation is a unit quaternion in `[x, y, z, w]` order. Tracking
 * local `+X` is right, `+Y` is up, and `-Z` is forward, matching OpenXR.
 *
 * Deserialization fills missing fields from [`TrackingPose::IDENTITY`], so a
 * scripted/injected pose can name only the part it cares about.
 */
export type TrackingPose = { position: [number, number, number], orientation: [number, number, number, number], };

/**
 * One control. `event` and `slot` are the `type` and `slot` of the `POST
 * /input` that uses it.
 */
export type UiControl = { 
/**
 * `ui_event`, or `webview_event` for one in the `webview`, whose slots are
 * its own.
 */
event: "ui_event" | "webview_event", slot: number, 
/**
 * `button`, `slider` or `text_input`: it takes `Clicked`, `SliderChanged`
 * or `TextChanged`. In a `webview`, whatever has `Attr.onClick` is a
 * `button`, and `Attr.onInput` a `text_input`.
 */
kind: "button" | "slider" | "text_input", 
/**
 * A button's text. In a `webview`, the element's `aria-label`, text (a
 * button's), `title` or `placeholder`, whichever comes first. At most 200
 * characters, then `…`; so is `text`.
 */
label?: string, 
/**
 * `false` when its event would be refused, as under `Ui.disabled` or in a
 * game without `update`. In a `webview`, for a disabled form element, one
 * in a disabled `fieldset`, and anything inside either; its event still
 * works if an enabled element has the same slot.
 */
enabled: boolean, 
/**
 * What a `text_input` holds; absent when its element doesn't say.
 */
text?: string, 
/**
 * Where a `slider` stands.
 */
slider?: SliderState, };

/**
 * `GET /ui`.
 */
export type UiControls = { 
/**
 * In the order the trees hold them, `ui` before `webview`.
 */
controls: Page<UiControl>, };

/**
 * What happened to the widget. `Clicked` pairs with a verbatim-msg handler
 * (a button); the payload-carrying kinds pair with a tagger applied to the
 * new value (a slider / text input).
 */
export type UiEventKind = "Clicked" | { "SliderChanged": number } | { "TextChanged": string };

/**
 * What the visitor should do, sent through `POST /visitor`.
 */
export type VisitorCommand = { "type": "stand", position: [number, number, number], 
/**
 * Which way the surface faces. Without it: as before at the same
 * position, else up.
 */
normal?: [number, number, number], mood: VisitorMood, 
/**
 * What the agent is changing, as a unified diff: its first changed
 * lines run round the character while it is `focused`.
 */
diff?: string, 
/**
 * The agent's subagents at work, by mood: each has a small character
 * beside it, up to three.
 */
helpers?: Array<VisitorMood>, } | { "type": "leave" };

/**
 * How the visitor looks: its variants are `Neon.Mood`'s.
 */
export type VisitorMood = "curious" | "focused" | "pleased" | "waiting" | "stuck";

/**
 * The headset's push-to-talk toast: where an utterance is, and what the
 * desktop heard while it is recent.
 */
export type VoiceToast = { transcript: string | null, 
/**
 * Seconds the current step has been going, once it is long enough to
 * say so (v46).
 */
waiting?: number, 
/**
 * While `working`, the agent's step: "reading game.fun" (v53).
 */
doing?: string, } & ({ "stage": "not_connected" } | { "stage": "allow_microphone" } | { "stage": "microphone_allowed" } | { "stage": "microphone_denied" } | { "stage": "listening", level: number, seconds_left: number | null, } | { "stage": "sending" } | { "stage": "heard" } | { "stage": "working" } | { "stage": "reloaded" } | { "stage": "answered", text: string, } | { "stage": "switched", text: string, } | { "stage": "failed", reason: string, } | { "stage": "not_sent", reason: string, });

export type WristLight = { stance: TaskStance, 
/**
 * Only for `waiting`.
 */
pulsing: boolean, };

/**
 * A valid position and rotation are independent. Missing components are invalid.
 */
export type XrBodyJoint = { position: [number, number, number] | null, orientation: [number, number, number, number] | null, position_tracked: boolean, orientation_tracked: boolean, };

export type XrBodyJoints = { root: XrBodyJoint, hips: XrBodyJoint, spine_lower: XrBodyJoint, spine_middle: XrBodyJoint, spine_upper: XrBodyJoint, chest: XrBodyJoint, neck: XrBodyJoint, head: XrBodyJoint, left_shoulder: XrBodyJoint, left_scapula: XrBodyJoint, left_upper_arm: XrBodyJoint, left_elbow: XrBodyJoint, left_wrist_twist: XrBodyJoint, right_shoulder: XrBodyJoint, right_scapula: XrBodyJoint, right_upper_arm: XrBodyJoint, right_elbow: XrBodyJoint, right_wrist_twist: XrBodyJoint, left_palm: XrBodyJoint, left_wrist: XrBodyJoint, left_thumb_metacarpal: XrBodyJoint, left_thumb_proximal: XrBodyJoint, left_thumb_distal: XrBodyJoint, left_thumb_tip: XrBodyJoint, left_index_metacarpal: XrBodyJoint, left_index_proximal: XrBodyJoint, left_index_intermediate: XrBodyJoint, left_index_distal: XrBodyJoint, left_index_tip: XrBodyJoint, left_middle_metacarpal: XrBodyJoint, left_middle_proximal: XrBodyJoint, left_middle_intermediate: XrBodyJoint, left_middle_distal: XrBodyJoint, left_middle_tip: XrBodyJoint, left_ring_metacarpal: XrBodyJoint, left_ring_proximal: XrBodyJoint, left_ring_intermediate: XrBodyJoint, left_ring_distal: XrBodyJoint, left_ring_tip: XrBodyJoint, left_little_metacarpal: XrBodyJoint, left_little_proximal: XrBodyJoint, left_little_intermediate: XrBodyJoint, left_little_distal: XrBodyJoint, left_little_tip: XrBodyJoint, right_palm: XrBodyJoint, right_wrist: XrBodyJoint, right_thumb_metacarpal: XrBodyJoint, right_thumb_proximal: XrBodyJoint, right_thumb_distal: XrBodyJoint, right_thumb_tip: XrBodyJoint, right_index_metacarpal: XrBodyJoint, right_index_proximal: XrBodyJoint, right_index_intermediate: XrBodyJoint, right_index_distal: XrBodyJoint, right_index_tip: XrBodyJoint, right_middle_metacarpal: XrBodyJoint, right_middle_proximal: XrBodyJoint, right_middle_intermediate: XrBodyJoint, right_middle_distal: XrBodyJoint, right_middle_tip: XrBodyJoint, right_ring_metacarpal: XrBodyJoint, right_ring_proximal: XrBodyJoint, right_ring_intermediate: XrBodyJoint, right_ring_distal: XrBodyJoint, right_ring_tip: XrBodyJoint, right_little_metacarpal: XrBodyJoint, right_little_proximal: XrBodyJoint, right_little_intermediate: XrBodyJoint, right_little_distal: XrBodyJoint, right_little_tip: XrBodyJoint, left_hip: XrBodyJoint, left_knee: XrBodyJoint, left_ankle_twist: XrBodyJoint, left_ankle: XrBodyJoint, left_foot_subtalar: XrBodyJoint, left_foot_transverse: XrBodyJoint, left_foot_ball: XrBodyJoint, right_hip: XrBodyJoint, right_knee: XrBodyJoint, right_ankle_twist: XrBodyJoint, right_ankle: XrBodyJoint, right_foot_subtalar: XrBodyJoint, right_foot_transverse: XrBodyJoint, right_foot_ball: XrBodyJoint, };

export type XrBodySnapshot = { confidence: number, fidelity: BodyFidelity, joints: XrBodyJoints, };

/**
 * `config`'s XR knobs, read before the XR session starts rendering the game.
 */
export type XrConfig = { 
/**
 * Display refresh rate to request, in Hz. `None` = the shell's default.
 */
refresh_rate?: number, 
/**
 * `Xr.passthrough(true)`: the game may show the real world — the headset
 * prepares its camera feed (`XR_FB_passthrough`) for this run.
 */
passthrough?: boolean, 
/**
 * `Xr.scene(true)`: the game reads the room's surfaces — the headset
 * starts its environment depth (`XR_META_environment_depth`) for this
 * run; elsewhere the frame's stand-in room stands in for it.
 */
scene?: boolean, 
/**
 * `Xr.bodyTracking(true)`: sample body joints when available.
 */
body_tracking?: boolean, 
/**
 * `Xr.floorLocked(true)`: anchor tracked poses to the floor under the
 * head, level and yaw-only, instead of the full first head pose.
 */
floor_locked?: boolean, 
/**
 * `Xr.msaa(samples)`: MSAA samples per eye-buffer pixel (1, 2 or 4).
 * `None` = 1, no multisampling.
 */
msaa?: number, };

/**
 * Target-neutral state for one tracked XR controller.
 *
 * `active` reports whether the runtime currently has an input source for the
 * hand. Each pose is independently optional because OpenXR may have buttons
 * while positional tracking is temporarily invalid.
 */
export type XrControllerSnapshot = { active: boolean, grip: TrackingPose | null, aim: TrackingPose | null, trigger: number, squeeze: number, thumbstick: [number, number], primary_pressed: boolean, secondary_pressed: boolean, thumbstick_pressed: boolean, menu_pressed: boolean, };

/**
 * One frame of XR input in the tracking rig's local coordinates.
 *
 * Poses are relative to the center-eye reference captured when the authored
 * camera rig is established: +X right, +Y up, -Z forward. Keeping them
 * rig-local lets a pure game map them through its current authored camera
 * without a one-frame mismatch when locomotion moves that camera.
 *
 * Deserialization defaults every missing field (no head pose, both hands
 * inactive), so a debug-injected sample (`POST /input` `{"type":"xr",…}`) can
 * name only the hand and controls it drives.
 */
export type XrInputSnapshot = { 
/**
 * Optional synchronized rig-local skeleton. Omitted on tracking loss.
 */
body?: XrBodySnapshot, 
/**
 * Center-eye pose relative to the rig reference.
 */
head: TrackingPose | null, left: XrControllerSnapshot, right: XrControllerSnapshot, };

/**
 * `settings`' XR knobs, applied live on change.
 */
export type XrSettings = { 
/**
 * A pinned foveation level. `None` = the shell's default (dynamic).
 */
foveation?: FoveationLevel, 
/**
 * `Xr.passthroughEnabled(on)`: run or pause the camera feed `config`
 * prepared. `None` = on whenever `config` requested passthrough.
 */
passthrough?: boolean, 
/**
 * `Xr.streamDepth({url, hz})`: POST the environment depth to `url`.
 */
stream_depth?: SensorStreamSettings, 
/**
 * `Xr.streamCamera({url, hz})`: POST the passthrough camera to `url`.
 */
stream_camera?: SensorStreamSettings, };

/**
 * `GET /state.xr`: headset scene state, omitted while it has nothing to say.
 */
export type XrState = { depth: EnvironmentDepthState, mesh: FusedMeshState, stream?: SensorStreamState, };
