//! Transport-neutral wire contract for Functor runtime debugging.
//!
//! Desktop and device runtimes expose this same protocol. Their HTTP servers
//! only parse/encode transport details; requests cross to the runtime loop as
//! [`DebugRequest`] values so rendering and game state remain on that loop's
//! thread.

use std::collections::BTreeMap;
use std::sync::mpsc::Sender;

use serde::{Deserialize, Serialize};

use crate::{ui::UiEventKind, GamepadSnapshot, InputSnapshot, TouchPhase, XrInputSnapshot};

/// Stable name returned by the discovery endpoint on every runtime target.
pub const DEBUG_PROTOCOL_SERVICE: &str = "functor debug runtime";

/// Version of the routes and JSON wire shapes in this module. Bump it only
/// when a client must gate on the change (a removed or reshaped field, or a
/// route a client requires); additive optional fields don't bump it.
///
/// 3 added `pending_steps` to `GET /state` and `frames` to `POST /time`'s
/// `advance`, and made `/time` answer 409 under a `--fixed-time` pin. A client
/// that batches advances or waits on `pending_steps` needs a v3 runtime: a v2
/// one ignores `frames`, runs a single step, and reports no `pending_steps`.
///
/// 4 made `GET /state`'s `model` the structured (total, lossy) JSON view of
/// the model and moved the Rust-`Debug` pretty-print to `model_debug`. This
/// REDEFINES `model`: a pre-v4 runtime sends the Debug text under `model`
/// and has no `model_debug`, so clients must gate on the version before
/// reading `model` as data.
///
/// 5 added `GET /project`, the read half of the project-push routes: the
/// `.fun` sources the program is CURRENTLY running, which for a
/// wire-authored session exist nowhere else. Purely additive — every v4
/// shape is unchanged, so a v4 client needs no revision and only a caller of
/// `/project` needs a v5 runtime (a v4 one answers 404).
///
/// 6 added deterministic fixed-step edge fields to `GET /state`'s `input`:
/// `pressed_keys`, `released_keys`, `mouse.pressed`, and `mouse.released`.
/// This is additive; clients that support older runtimes can treat absent
/// fields as empty.
///
/// 7 adds `surface_width` / `surface_height` to `GET /state`'s mouse sample.
/// They are logical window/CSS dimensions in the same coordinate space as
/// `x` / `y`; clients using resize-correct pointer mapping need v7.
///
/// 8 added `POST /time {"type":"cancel"}` so an external driver can abort a
/// queued batch without leaving clock work behind.
///
/// 9 lets a project push DECLARE its same-file entry role in the query string
/// of `POST /load-project` / `POST /reload-project` (`?module=Server` or
/// `?prefix=server`; see [`encode_entry_role_query`]). Tolerant in both
/// directions: a pre-v9 runtime ignores the query and boots the unprefixed
/// contract (so `functor run vr` refuses to push a role to one), and a v9
/// runtime treats a push with no role query as "the role already in force
/// stands".
///
/// 10 added `model_revision` and `pending_net` to `GET /state`, the two facts
/// a driver of a NETWORKED session cannot derive from `frame`: pausing freezes
/// the clock, not the transport, so a paused game's model still changes as
/// inbound messages fold through `update`. `model_revision` counts model
/// replacements and `pending_net` reports the shell's undelivered inbound
/// events. Additive — a pre-v10 runtime simply omits both, which deserializes
/// as `0`; a client that waits on either must gate on the version rather than
/// read a constant zero as "quiescent".
///
/// 11 added the EMBEDDER TRANSPORT's two endpoints — `GET /net/outbound` and
/// `POST /net/deliver` — through which a host process IS the network for a
/// runtime started with `--net-transport embedder` (no socket is ever opened).
/// Additive, and inert unless that argument was passed: under the default
/// socket transport both routes answer 409, because draining the game's
/// outbound commands there would steal them from the real dispatcher and
/// delivering into it would inject events no peer sent. A pre-v11 runtime
/// answers 404.
///
/// 12 adds gamepad injection — `POST /input` `{"type":"gamepad",…}` /
/// `{"type":"gamepad_clear"}` (the `xr`/`xr_clear` contract for the gamepad
/// domain) — and the optional `gamepad` field on `GET /state`'s input
/// snapshot.
///
/// 13 adds the `Instanced` scene node returned by `GET /scene` — a template
/// subtree plus compact per-copy channel records (position, quaternion
/// rotation, per-axis scale, tint). Clients that decode scene variants
/// exhaustively must gate before reading it.
///
/// 14 adds touch injection — `POST /input` `{"type":"touch","phase":…}`
/// transitions folded through the shared reducer (evented, like `key`, not
/// whole-sample like `xr`) — and the optional `touch` field on `GET /state`'s
/// input snapshot.
///
/// 15 adds `POST /display-refresh-rate` `{"hz":90}` — request a headset
/// display rate (400 on runtimes without one, e.g. desktop) — and the optional
/// `display_refresh_rate` field on `GET /state`, omitted where absent.
///
/// 16 adds the optional `sim_thread` field on `GET /state`: where the game
/// logic runs and with what scheduling class (e.g. `"pipelined:
/// user-interactive"`), omitted by runtimes that don't report it.
///
/// 17 adds `instance_uploads` (`{count, bytes}`) to `GET /state`: the last
/// rendered frame's `Scene.instanced` instance-buffer uploads, so a driver
/// can assert a retained instance list uploads once (0 after the first
/// frame). Additive — a pre-v17 runtime omits it, which deserializes as
/// zero, so gate on the version before reading zero as "retained".
///
/// 18 adds the optional `config` and `settings` fields on `GET /state`: the
/// game's launch-time `config` value and its latest `settings(model)`, each
/// omitted when the game defines none. Desktop reports them too, though it
/// ignores their headset knobs.
///
/// 19 adds `terrain` (`{patches, vertices}`) to `GET /state`: the last
/// rendered frame's terrain draws, summed over its eye draws, so a driver can
/// measure the terrain vertex budget without a GPU profiler. Additive — a
/// pre-v19 runtime omits it, which deserializes as zero.
///
/// 20 adds the optional `passthrough` field on `GET /state` (`{mode,
/// warning?}`): how the shell shows the real world behind
/// `Frame.withPassthrough` frames — `composited` (headset camera feed),
/// `emulated` (desktop/web stand-in room), `paused` (by `settings`), or
/// `unavailable`. Omitted unless the game's `config` requests passthrough.
///
/// 21 adds the optional `battery` field on `GET /state` ([`BatteryState`]):
/// the headset battery as Android's `BatteryManager` reports it, sampled at
/// most once per second. Omitted on runtimes without one, such as desktop.
/// 22 adds `skinned` (`{draws, pose_evals}`: the last rendered frame's skinned
/// mesh draw calls and pose evaluations, summed over its passes) and the optional
/// `stages` (`{frames, sim_ms, render_ms, sim_wait_ms, frame_ms}`: the shell's mean
/// stage cost over its last completed stats window, omitted until one
/// completes) to `GET /state`. Additive — a pre-v22 runtime omits both.
/// 23 adds the optional `build` field on `GET /state`: which runtime build is
/// answering (`pr | <sha7>` for a CI-built Quest APK, `dev` for a local one),
/// omitted by runtimes that don't report it.
///
/// 24 lets the headset get files it lacks
/// from the host: `/load-project` takes `session` and the entry's folder
/// (`dir`), and `GET`/`POST /project-files` carry the device's misses and the
/// host's replies ([`ProjectFileRequests`], [`ProjectFileReply`]).
///
/// 25 adds the optional `xr` field on `GET /state`: `xr.depth` (`{mode,
/// width, height, frames, warning?}`) reports the environment depth behind
/// `Xr.scene` — `device` (a headset depth image this frame), `waiting` (the
/// provider has no image yet), `emulated` (desktop/web: the stand-in room's
/// depth), or `unavailable`. `xr.mesh` (`{chunks, triangles, fused_frames,
/// voxel_m}`) reports the room fused from that depth. Omitted unless the
/// game's `config` requests `Xr.scene`.
///
/// Also reports `cull` (`{tested, culled}`: the last rendered frame's frustum
/// tests and skipped draws, summed over its passes) and `cells` (`{walks,
/// visible, hidden, graphs}`: its `Scene.cells` portal walks, the cells they
/// reached, `Scene.inCells` subtrees hidden, and each walk's `{visible,
/// portals, cut, outside, everything}`) on `GET /state`.
/// Additive — a runtime that doesn't report them omits them, which deserializes as zero.
///
/// 26: `POST /project-files` also takes an unasked reply (bytes or missing)
/// for a file the session already got — the host's copy changed, and
/// `functor run vr` sends it from v26.
///
/// 27 adds the optional `samples` field on each `GET /state` `views` entry:
/// the MSAA samples per pixel that view renders with (`Xr.msaa`), omitted by
/// runtimes that don't report it.
///
/// Also: the optional `audio` field on `GET /state` (`{played, dropped,
/// recent}`: one-shot sounds since launch; without a device they count as
/// dropped).
///
/// 28 numbers `GET /state`'s `frame` and `POST /rewind`'s alike where the
/// game records history: `frame` is the recorded sim steps behind the state
/// shown (0 before the first), so `/rewind {"frame": N}` restores the state
/// `/state` reported as frame `N`, and `frame` reads `N` after it. Before,
/// `frame` counted the shell's ticks (a step or two ahead of the recorder,
/// counting on through a rewind) and `/rewind` took the recorder's index.
///
/// 29 adds `rendered_frames` to `GET /state`: frames the shell has rendered
/// and submitted since launch, which advances under a paused or pinned clock
/// (unlike `frame`). Additive — a pre-v29 runtime omits it, which
/// deserializes as zero, so gate on the version before reading zero as "not
/// rendering".
///
/// 30 adds `GET /frames?last=N` (the shell's per-frame stage timings and
/// counters, [`crate::frame_telemetry::FramesReport`]), `GET /spikes` (frames
/// over the spike threshold with their neighbours,
/// [`crate::frame_telemetry::SpikesReport`]), and the optional `frame_stats`
/// on `GET /state` (p50/p99/max per stage over the ring). A pre-v30 runtime
/// answers 404 and omits `frame_stats`.
///
/// 31 adds `http` to `GET /state` (`{pending, completed, failed}`: the
/// shell's `Effect.httpGet`/`httpPost` requests, [`crate::net::HttpStats`]).
/// Additive — a pre-v31 runtime omits it, which deserializes as zeros.
///
/// 32 adds `POST /camera` ([`CameraCommand`]): detach the desktop shell's
/// debug camera at a given eye/target (`set`), or reattach it (`attach`), so
/// a driver can capture a spectator view of an XR session. A pre-v32 runtime
/// answers 404.
///
/// 33 adds `GET /input-log?from=N` ([`InputLog`]): the sampled input each
/// retained recorded step consumed, numbered as `GET /state`'s `frame`, so a
/// driver can record a live session (a worn headset's) as replayable input.
/// A pre-v33 runtime answers 404.
///
/// 34 adds the optional `haptics` field on `GET /state` (`{sent, dropped,
/// recent}`: `Effect.haptic` pulses since launch, `recent` the last 8 sent
/// with their `hand`, `amplitude`, `seconds` and `frame`).
///
/// 35 adds `reload` to `GET /state` (`{in_progress, shown?, last?}`: pushed
/// hot reloads and the shell's indicator,
/// [`crate::reload_indicator::ReloadState`]). Additive — a pre-v35 runtime
/// omits it, which deserializes as idle.
///
/// 36 adds `GET /stream`: live JPEG frames on one response, as
/// `multipart/x-mixed-replace` or (`?octet=1`) the same bytes as
/// `application/octet-stream`; each part carries `X-Rendered-Frame` (as
/// `/state` numbers `rendered_frames`) and `X-Capture-Ms`. Desktop only; a
/// pre-v36 runtime answers 404.
///
/// 37 is what a timeline bar needs: `clock` on `GET /state` ([`ClockState`]:
/// paused, the recorded window, its generation, the program revision); `GET
/// /state?model=0`, the same document without `model` and `model_debug`, so
/// a fast poll never serializes the model; `POST /seek` ([`SeekCommand`]), a
/// non-destructive scrub that pauses on a recorded frame, which the next step
/// or resume branches from; and `marks` on each `GET /input-log` step, its
/// recorded edge events labelled as the web timeline labels them. Additive:
/// a pre-v37 runtime omits `clock` (read as running, nothing recorded) and
/// `marks`, ignores `?model=0`, and answers `/seek` with 404.
///
/// 38 adds the optional `link` field on `GET /state` ([`DeviceLinkState`]):
/// a headset's device link to a desktop app and the pairing its overlay
/// shows. Omitted on desktop.
///
/// 39 adds `POST /preview` ([`PreviewCommand`]): the timeline's Extrapolate
/// switch, for a shell whose own timeline is hidden. A pre-v39 runtime
/// answers 404.
///
/// 40 lets `POST /reload-asset` arrive in parts (`?upload=&offset=&total=`),
/// each small enough for a device link's frame, and `POST /load-project`
/// declare the project's `name`, which a headset reports over its link; an
/// empty load returns a headset to its boot scene. A pre-v40 runtime refuses
/// both queries with 400.
///
/// 41 adds `events` on each `GET /input-log` step: its recorded edge events
/// as replay data, which `run native --replay-input` replays.
///
/// 42 adds `voice` on `GET /state`'s `link` ([`VoiceToast`]): the headset's
/// push-to-talk toast. Omitted while it is hidden.
///
/// 43 adds `panel` on `GET /state`'s `link` ([`PanelState`]): the headset
/// panel's navigation and the wrist light. Task ids only: titles and
/// summaries stay on the link.
///
/// 44 adds `GET /mirror` ([`MirrorSnapshot`]): the frame on screen and the
/// view it was drawn from, compact and serialized off the render thread, for
/// a desktop mirror; and `mirror` on `GET /state` ([`MirrorState`]) from a
/// session that mirrors one (`--mirror`). A pre-v44 runtime answers 404 and
/// omits `mirror`.
///
/// 45 adds `pointer` on `GET /state` ([`PointerMode`]) and the keys Tab,
/// Shift, Control, Alt, F1–F12 and punctuation (`crate::Key`) to `POST
/// /input` and the reported key sets.
///
/// 46 adds the conversation to `link.panel` ([`PanelState`]: `conversation`,
/// `following`, `said`, `question`).
///
/// 47 adds the `microphone_allowed` and `microphone_denied` voice stages,
/// and the toast's `waiting` seconds.
///
/// 48 adds `stalls` on `GET /spikes`
/// ([`crate::frame_telemetry::StallRecord`]): frames over 250 ms since
/// launch, each with the debug requests the shell served around it.
///
/// 49 adds the `answered` voice stage.
///
/// 50 adds `load_status` on `GET /state`: the lines of the headset's load
/// status card ([`crate::load_status`]) while it shows. `POST /reload-asset` takes
/// `push_files` and `push_bytes` in its query: what the push in flight will
/// send in all, for that card's count; an older runtime ignores them.
///
/// 51 adds `POST /push-manifest` and `POST /clear-push-cache`: a push names
/// its files by content hash first and uploads only those the device's
/// pushed-file cache lacks ([`crate::push_cache`]). A pre-v51 runtime
/// answers 404: send everything.
///
/// 52 adds who paused the clock ([`PausedBy`]): an optional `by` on `POST
/// /time`, reported back as `clock.paused_by` on `GET /state`. Additive: an
/// earlier runtime ignores `by` and omits `paused_by`.
///
/// 53 adds the `switched` voice stage, and the toast's `doing`: the agent's
/// step under `working`.
///
/// 54 adds the numbers of plain-number host values (`Vec3`, `Color`, `Angle`,
/// `Duration`) beside their `$host` sigil in `model`. Additive: an earlier
/// runtime emits the bare sigil.
///
/// 55 adds `errors` on `GET /state` ([`crate::step_errors::StepErrors`]:
/// the game's step errors and whether the latest step raised one) and
/// `reload.last.first_step_ok`. Additive: an earlier runtime omits both.
///
/// 56 adds `invariant` on `GET /state` ([`InvariantViolation`]): the game's
/// latest settled `invariant` failure and the frame it was observed in, and
/// the `invariant` cause in `clock.paused_by`: the dev clock pauses there.
/// Additive: an earlier runtime omits both.
///
/// 57 adds `invariant.recorded`: whether seeking to `invariant.frame` shows
/// the failing step. Additive: an earlier runtime omits it.
///
/// 58 adds `POST /reset`: the running program starts over from its `init`,
/// as a `/load-project` of the same files would. A pre-v58 runtime answers
/// 404.
///
/// 59 adds `invariant.gif`: the GIF of the steps up to the failure.
/// Additive: an earlier runtime omits it.
///
/// 60 adds `pointing_at` on `GET /state`: the game's `pointingAt(model)`
/// answer, what the user points at by the game's name for it. Omitted
/// without the hook, when it answers `None`, and under `?model=0`.
/// Additive: an earlier runtime omits it.
///
/// 61 adds `POST /pick` ([`PickCommand`], [`Pick`]): the world point and
/// surface drawn at a point of the picture. A pre-v61 runtime answers 404.
///
/// 62 adds `POST /surface` ([`SurfaceCommand`]): resize a hidden session's
/// picture. A pre-v62 runtime answers 404.
///
/// 63 adds `branches` on `GET /input-log`: where each recent generation left
/// the one before it. Additive: an earlier runtime omits it.
///
/// 64: `POST /pick` takes `{"hand":"right"}` ([`PickHand`]) and answers with
/// the code that drew the hit ([`Pick::source`]). An earlier headset refuses
/// every pick.
///
/// 65 adds `input` to `POST /time`'s body: events delivered just before the
/// command, in the same request, so a client can step a game with input once a
/// frame. An earlier runtime ignores it.
///
/// 66: `POST /pick` takes `"source": true` with `x` and `y` and answers with
/// the code that drew what is there. An earlier runtime refuses the field.
///
/// 67 adds `POST /visitor` ([`VisitorCommand`]): the agent's character stands
/// on a spot in the picture, outside the game and its captures.
/// 68 adds the visitor's `helpers`: a small character beside it for each.
///
/// 69 adds `POST /profile` ([`crate::function_profile`]): time per `.fun`
/// function over the next frames. A pre-v69 runtime answers 404.
///
/// 70: `POST /capture?frame=N` waits for the picture of game frame N or later,
/// and every capture names the frame it shows ([`FRAME_HEADER`]). An earlier
/// runtime ignores `frame` and omits the header.
///
/// 71 adds `GET /scene/summary` ([`crate::scene_summary`]) and `GET
/// /trace/summary` ([`crate::inspector::TraceSummary`]): bounded, projected
/// reads ([`crate::bounded_read`]).
///
/// 72 adds `GET /ui` ([`crate::ui_controls`]).
///
/// 73 adds `GET /physics` ([`crate::physics_summary`]).
///
/// 74 adds optional `launch_id` discovery and launch-scoped routes.
///
/// 75 adds top-level record projection via `GET /state?fields=score,lives`.
///
/// 76 adds optional solver point, normal and impulse to `GET /physics` contacts.
///
/// 77 adds bounded contact transitions to `GET /physics`.
///
/// 78 adds optional XR body joints to sampled and injected input and body_tracking to XrConfig.
///
/// 79 stages session-tagged asset manifests until the corresponding Quest load succeeds.
pub const DEBUG_PROTOCOL_VERSION: u32 = 79;

/// A launcher supplies a fresh id for its child. Public, not a credential.
pub const LAUNCH_ID_ENV: &str = "FUNCTOR_DEBUG_LAUNCH_ID";

/// Prefix reserved for commands targeting a particular launch.
pub const LAUNCH_PATH_PREFIX: &str = "/launch/";

/// After verifying `GET /` returns the child's `launch_id`, use this base
/// for every request. A replacement server returns 409 before dispatch.
/// Unscoped routes remain available for clients attaching by address.
pub fn launch_url(url: &str, launch_id: &str) -> String {
    format!("{url}{LAUNCH_PATH_PREFIX}{launch_id}")
}

/// The well-known localhost port `functor develop` serves this protocol on
/// when no explicit `--debug-port` is given, so an agent can attach to a
/// human's live session without being told a port number.
pub const DEFAULT_DEVELOP_PORT: u16 = 8077;

/// Maximum accepted body size for either reload operation.
pub const MAX_RELOAD_BYTES: usize = 4 * 1024 * 1024;

/// Maximum accepted size of one uploaded project asset. Assets transfer one
/// at a time so a project with several large models never has to exist as one
/// giant request in either the CLI or the runtime.
pub const MAX_ASSET_BYTES: usize = 256 * 1024 * 1024;

/// Maximum UTF-8 byte length of an uploaded asset's project-relative path.
pub const MAX_ASSET_PATH_BYTES: usize = 4 * 1024;

/// Maximum JSON size of a complete uploaded-asset path manifest. This is
/// intentionally larger than ordinary debug commands: projects can contain
/// thousands of individually small assets.
pub const MAX_ASSET_MANIFEST_BYTES: usize = 16 * 1024 * 1024;

/// One endpoint in the canonical debug-runtime surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DebugRoute {
    pub method: &'static str,
    pub path: &'static str,
    pub description: &'static str,
}

impl DebugRoute {
    /// Discovery-map key used by the existing desktop protocol.
    pub fn label(self) -> String {
        format!("{} {}", self.method, self.path)
    }
}

/// The complete endpoint surface. Both desktop and XR discovery responses are
/// built from this table so adding a route cannot silently create API drift.
pub const DEBUG_ROUTES: &[DebugRoute] = &[
    DebugRoute {
        method: "GET",
        path: "/",
        description: "this endpoint index",
    },
    DebugRoute {
        method: "POST",
        path: "/capture",
        description: "PNG (image/png) of the next rendered frame; ?frame=N waits for one showing game frame N or later, numbered as /state's frame (504 after 8 s without it). X-Functor-Frame names the frame shown. 503 without a framebuffer (--headless)",
    },
    DebugRoute {
        method: "GET",
        path: "/stream",
        description: "live JPEG frames on one response until the client closes: multipart/x-mixed-replace (for <img>), or ?octet=1 for the same bytes as application/octet-stream (for fetch); ?w=&h= fits frames within that size (never up), ?q=1-100 (default 80), ?fps= (>= 1) caps the rate (default: every rendered frame the client keeps up with; slower clients skip frames); unknown keys are ignored. Each part has X-Rendered-Frame (as /state numbers rendered_frames) and X-Capture-Ms (unix ms at readback). No readback while no client is connected. 503 without a framebuffer (--headless, the headset)",
    },
    DebugRoute {
        method: "GET",
        path: "/state",
        description: "runtime state JSON: frame, rendered_frames (frames rendered and submitted; advances while paused, except in a paused hidden session with nothing to change its picture), tts, pending_steps (queued clock steps not yet run), clock (paused, paused_by — agent | user | start | invariant, omitted when nobody was named — the recorded window {oldest, newest} numbered as frame, its generation, program_revision), model_revision (model replacements so far — the version label for a networked model, since pause freezes the clock and not the network), pending_net (inbound network events accepted but not yet delivered to the game), viewport, views, input snapshot (held_keys + mouse position/logical surface/buttons + optional xr/gamepad/touch), model (structured lossy JSON view of the model), model_debug (Rust Debug text), invariant ({frame, recorded, message, gif?}: the latest settled invariant failure and the frame it was observed in; it paused the clock unless already pinned; omitted without one), pointing_at (the game's pointingAt(model) answer, what the user points at; omitted without the hook or when it answers None); ?model=0 leaves model null, model_debug empty and pointing_at out, for a cheap poll. ?fields=score,lives returns only those top-level record fields and skips model_debug and pointing_at",
    },
    DebugRoute {
        method: "GET",
        path: "/frames",
        description: "the last ?last=N frames (default all, up to 600) as {stats, frames}: per-frame stage times in µs (update, tick, physics + its reconcile/step, draw, sim, sim_wait, assets, render, present, frame), steps, GPU uploads, frustum culls, physics bodies created/removed and world size, Quest display periods",
    },
    DebugRoute {
        method: "GET",
        path: "/spikes",
        description: "frames over the spike threshold (1.5 display periods, or FUNCTOR_SPIKE_MS) with the stage that dominated and up to 4 frames either side: {threshold_us, total, spikes}",
    },
    DebugRoute {
        method: "POST",
        path: "/profile",
        description: "time per .fun function over the next {\"frames\":N} frames (1-600, default 120), answered once they have run: {frames, functions: [{name, kind (function | lambda | builtin | engine), at (file:line, and a lambda's column), calls, self_us, total_us}]}, means per frame, most self_us first. 409 while the game is paused",
    },
    DebugRoute {
        method: "GET",
        path: "/scene",
        description: "current frame as JSON: camera + scene + lights",
    },
    DebugRoute {
        method: "GET",
        path: "/scene/summary",
        description: "the current frame, bounded: node counts by kind and the drawn nodes as {path, kind, name?, position, instances?}; ?limit= (default 100, at most 1000), ?kind=cube,model",
    },
    DebugRoute {
        method: "GET",
        path: "/mirror",
        description: "what a mirror draws, compact: {rendered_frames, tts, view (the camera the frame on screen was viewed from: the head on a headset), scene (that frame, as /scene)}; serialized off the render thread. 503 before the first frame, 413 past 8 MiB",
    },
    DebugRoute {
        method: "GET",
        path: "/trace",
        description: "paused-inspector trace: last real frame's entry-point invocations (bindings + result) replayed while paused; {paused:false, invocations:[]} while playing",
    },
    DebugRoute {
        method: "GET",
        path: "/physics",
        description: "the simulated bodies, bounded: {bodies: {tag, kind, sensor, position, rotation, velocity, sleeping, grounded?}, contacts: {a, b, sensor} pairs touching now, one of each dynamic}; ?limit=, ?tag=ball,flipper",
    },
    DebugRoute {
        method: "GET",
        path: "/ui",
        description: "the controls the game shows, bounded: {event, slot, kind, label?, enabled, text?, slider?}, where event and slot are the POST /input that uses one; ?limit=, ?kind=button,slider,text_input",
    },
    DebugRoute {
        method: "GET",
        path: "/trace/summary",
        description: "the trace, bounded: its calls as {entry, index, count, provenance, result_preview}; ?limit=, ?entry=tick,update, ?fields=result,bindings",
    },
    DebugRoute {
        method: "POST",
        path: "/input",
        description: "inject input — {\"type\":\"key\",\"key\":\"w\",\"down\":true} | {\"type\":\"mouse_move\",\"x\":0,\"y\":0} | {\"type\":\"mouse_wheel\",\"delta\":1} | {\"type\":\"mouse_button\",\"button\":\"left\",\"down\":true} (edge + held level, like key) | {\"type\":\"ui_event\",\"slot\":0,\"kind\":\"Clicked\"} | {\"type\":\"webview_event\",\"slot\":0,\"kind\":\"Clicked\"} | {\"type\":\"xr\",\"left\":{...},\"right\":{...},\"head\":{...}} (desktop and headset; level state until the next xr command) | {\"type\":\"xr_clear\"} (drop it, restoring the emulator or no device) | {\"type\":\"gamepad\",\"left_stick\":[0.0,1.0],\"south\":true,...} (desktop only; level state until the next gamepad command) | {\"type\":\"gamepad_clear\"} (drop it, restoring the physical pad or no device) | {\"type\":\"touch\",\"phase\":\"begin\",\"id\":0,\"x\":10,\"y\":20} (evented, like key: phases begin/move/end/cancel fold through the shared touch reducer)",
    },
    DebugRoute {
        method: "POST",
        path: "/time",
        description: "clock control — {\"type\":\"set\",\"tts\":2.0} (pause) | {\"type\":\"advance\",\"dts\":0.016,\"frames\":1} (queue that many steps; advances accumulate) | {\"type\":\"cancel\"} (drop queued steps, stay paused) | {\"type\":\"resume\"}; optional \"by\":\"agent\"|\"user\" says who asks, reported as /state's clock.paused_by — 409 while --fixed-time pins the clock; optional \"input\":[…] delivers /input events just before the command, in one request (400 if one is refused, 409 if the command is: the rest still apply)",
    },
    DebugRoute {
        method: "POST",
        path: "/reload-source",
        description: "swap game logic from the request body (raw .fun source), model preserved — 400 with the load error on a broken push",
    },
    DebugRoute {
        method: "POST",
        path: "/reload-project",
        description: "swap the whole project from a JSON array of [path, source] pairs (entry first), model preserved — 400 with the load error on a broken push; ?module=Server / ?prefix=server declares the same-file entry role",
    },
    DebugRoute {
        method: "POST",
        path: "/load-project",
        description: "load a new whole project from a JSON array of [path, source] pairs (entry first), model initialized from init — 400 with the load error on a broken push; ?module=Server / ?prefix=server declares the same-file entry role; &session=N&dir=src lets the device ask this host for files it lacks (GET /project-files), resolved from the entry's folder; &name= names the project (a headset reports it over its device link); on a headset, an empty array returns to the boot scene and drops the uploads",
    },
    DebugRoute {
        method: "POST",
        path: "/reset",
        description: "start the running program over, keeping its code: the model is init again, with a fresh physics world, effects, connections and step errors, as /load-project gives; tts and frame restart at 0 and the recorded history is a new clock.generation (nothing before the reset can be rewound to or sought); a paused clock stays paused — 400 with the error if the program no longer loads, or while a load is in flight",
    },
    DebugRoute {
        method: "GET",
        path: "/project",
        description: "the running program's own .fun sources as a JSON array of [path, source] pairs (entry first) — the wire truth after a pushed edit; 501 for producers whose logic is not source-shaped",
    },
    DebugRoute {
        method: "POST",
        path: "/reload-asset",
        description: "upload one project asset as a binary path+bytes envelope and evict its decoded render data; ?upload=ID&offset=N&total=T sends the envelope in parts, in order (offset 0 starts an upload, a part out of order is 409, the last part is answered as the whole upload)",
    },
    DebugRoute {
        method: "GET",
        path: "/project-files",
        description: "project files the game asked for that the device lacks, as {session, requests:[{path, have}]} (have = the version it holds, to confirm); 409 on runtimes that read the project from disk",
    },
    DebugRoute {
        method: "POST",
        path: "/project-files",
        description: "answer one request from GET /project-files: a binary envelope (u32 header length, JSON header {session, path, status: bytes|current|missing, version?, message?}, then the bytes); also an unasked update (bytes or missing) of a file this session got; 409 for another session or an unrequested path",
    },
    DebugRoute {
        method: "POST",
        path: "/push-manifest",
        description: "begin a push: {\"files\": [{path, size, hash}]} (hash: lowercase hex sha256). A device with a pushed-file cache installs the files it holds and answers {\"missing\": [hash]}: upload only the files with those hashes (each is kept only if it hashes to the one named); a runtime without one asks for all",
    },
    DebugRoute {
        method: "POST",
        path: "/clear-push-cache",
        description: "forget every file the pushed-file cache holds",
    },
    DebugRoute {
        method: "POST",
        path: "/sync-assets",
        description: "finish an asset sync from a JSON array of current project-relative paths, removing uploads absent from the manifest",
    },
    DebugRoute {
        method: "POST",
        path: "/camera",
        description: "debug view — {\"type\":\"set\",\"eye\":[0,2,-3],\"target\":[0,1,0],\"fov\":60} detaches the shell's debug camera at that view (fov in degrees, default the authored camera's); {\"type\":\"attach\"} returns to the authored camera. Shell-only: the model, input log and replay never see it. 400 without a rendered view (--headless, the headset)",
    },
    DebugRoute {
        method: "POST",
        path: "/pick",
        description: "what is drawn at a point of the picture — {\"x\":0.5,\"y\":0.5} (0..1 from the top left) returns {frame, hit}: `frame` the state frame picked in, `hit` {position, normal, distance} in world space from the next frame's depth (normal null at a lone pixel), or null where nothing wrote depth (sky, 2D, a translucent surface). Ignores the UI drawn over the scene. {\"hand\":\"right\"} picks along that controller's aim instead (headset, --emulate-xr or an injected `xr` sample; --headless too), and adds `source`: the .fun code that drew the hit, what is `behind` it, and what was `skipped`. 400 for a point outside the picture or without a single rendered view (--headless, side-by-side stereo, the headset), and for a hand that isn't tracked",
    },
    DebugRoute {
        method: "POST",
        path: "/surface",
        description: "resize a hidden session's picture — {\"width\":1200,\"height\":700}, in the points `/state` reports as `input.mouse.surface_width`/`surface_height` (the pixels are that times the display's scale). From the next frame on. 400 for a side outside 64..=4096, a window on screen (its user sizes it), a capture or --fixed-time run, --headless and the headset",
    },
    DebugRoute {
        method: "POST",
        path: "/visitor",
        description: "the agent's character, over the game — {\"type\":\"stand\",\"position\":[0,0,3],\"normal\":[0,1,0],\"mood\":\"focused\"} has it come (or move) to stand on that spot, as POST /pick answers it (normal default up; mood: curious, focused, pleased, waiting, stuck); {\"type\":\"leave\"} sends it away. Drawn into the window, /stream and the headset's two views only: the model, input log, replay, /pick and /capture never have it. A stand is 400 without a rendered 3D view (--headless, side-by-side stereo, a 2D game, a capture run, a headset that isn't drawing)",
    },
    DebugRoute {
        method: "GET",
        path: "/input-log",
        description: "recorded sampled input — ?from=N returns {generation, branches, oldest, newest, steps: [{frame, tts, dts, input, marks, events}]}: each retained step from state frame N on (default: all), `input` the sampled snapshot it consumed (null for a game without sampledInput), `marks` its recorded edge events as [{kind, label}], `events` the same events as replay data (`run native --replay-input`); frames as GET /state numbers them",
    },
    DebugRoute {
        method: "POST",
        path: "/rewind",
        description: "coupled scene rewind — {\"frame\":42} restores model + physics to the state GET /state reported as frame 42 (pin the clock first); 400 if unrecorded/pruned",
    },
    DebugRoute {
        method: "POST",
        path: "/preview",
        description: "extrapolation — {\"extrapolate\":true} draws the past and predicted future of the shown frame (under the current code, replaying recorded input) into the rendered frame, as the timeline's Extrapolate switch does; false stops it and its work. 400 without a rendered view (--headless, the headset)",
    },
    DebugRoute {
        method: "POST",
        path: "/seek",
        description: "non-destructive scrub — {\"frame\":42} pauses and shows the state GET /state reported as frame 42, keeping the recorded future: seek again anywhere in clock.recorded; the next step or resume branches from it; clamped to the recorded window; 400 if nothing is recorded",
    },
    DebugRoute {
        method: "POST",
        path: "/display-refresh-rate",
        description: "request a headset display refresh rate — {\"hz\":90}; must be a rate the display offers (/state display_refresh_rate.available); the switch is asynchronous, so confirm it via display_refresh_rate.current; 400 on runtimes without a controllable display (desktop)",
    },
    DebugRoute {
        method: "GET",
        path: "/net/outbound",
        description: "embedder transport (--net-transport embedder): take-and-consume the game's queued ConnCommands as JSON — the host process is this runtime's network; 409 under the default socket transport",
    },
    DebugRoute {
        method: "POST",
        path: "/net/deliver",
        description: "embedder transport (--net-transport embedder): deliver inbound network events, a JSON array of {kind:\"connected\"|\"message\"|\"disconnected\"|\"error\", key, conn, text?/message?}; folded through update before the response; 409 under the default socket transport",
    },
];

/// Build the JSON body returned by `GET /` on every runtime target.
pub fn discovery_json() -> String {
    launch_discovery(None)
}

pub(crate) fn launch_discovery(launch_id: Option<&str>) -> String {
    let endpoints: BTreeMap<_, _> = DEBUG_ROUTES
        .iter()
        .map(|route| (route.label(), route.description))
        .collect();
    let mut info = serde_json::json!({
        "service": DEBUG_PROTOCOL_SERVICE,
        "protocol_version": DEBUG_PROTOCOL_VERSION,
        "endpoints": endpoints,
    });
    if let Some(id) = launch_id {
        info["launch_id"] = serde_json::Value::String(id.to_owned());
    }
    info.to_string()
}

/// `GET /state`'s `pointer` (v45): whether the game takes the mouse captured
/// (`"mouseCapture"` on, the cursor policy not `visible`, and the game has a
/// mouse hook) or with a visible cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum PointerMode {
    Captured,
    Visible,
}

/// A pixel rectangle in the runtime's output surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RuntimeViewport {
    pub width: u32,
    pub height: u32,
}

impl RuntimeViewport {
    pub const fn new(width: u32, height: u32) -> Self {
        Self { width, height }
    }
}

/// One rendered view. Desktop reports one `main` view; stereo XR reports one
/// entry per eye. `name` is descriptive rather than a closed enum so future
/// runtimes can add views without revising the protocol.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RuntimeView {
    pub name: String,
    pub viewport: RuntimeViewport,
    /// MSAA samples per pixel this view renders with (v27); omitted by
    /// runtimes that don't report it.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub samples: Option<u32>,
}

impl RuntimeView {
    pub fn new(name: impl Into<String>, width: u32, height: u32) -> Self {
        Self {
            name: name.into(),
            viewport: RuntimeViewport::new(width, height),
            samples: None,
        }
    }
}

/// Snapshot returned by `GET /state`.
///
/// `viewport`, `input`, and `model` retain the desktop wire shape. `views` is
/// the target-neutral representation of mono or stereo output; `viewport` is
/// retained as the primary/legacy output extent for SDK compatibility.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RuntimeState {
    /// The recorded sim steps behind the state the scene shows (v28): 0 before
    /// the first, one more per step, the target after `POST /rewind` (which
    /// takes this number), the scrubbed frame's while scrubbing. Zero-dt ticks
    /// record nothing, so it stays 0 under `--fixed-time`. The shell's tick
    /// count for a game that records no history.
    pub frame: u64,
    /// Frames the shell has rendered and submitted since launch (v29): one per
    /// buffer swap on desktop, one per `xrEndFrame` with layers on a headset,
    /// 0 under `--headless`. Unlike `frame` it advances while the clock is
    /// paused or pinned, so it is the liveness signal for "is it rendering".
    /// `default` because a pre-v29 runtime omits it.
    #[serde(default)]
    pub rendered_frames: u64,
    pub tts: f32,
    /// Clock steps queued by `POST /time` `advance` and not yet run. Zero means
    /// every requested step has been simulated, which is how a harness knows a
    /// batched advance has fully landed without guessing a frame target.
    pub pending_steps: u32,
    /// How many times the game's model has been REPLACED by game logic since
    /// the program loaded — every `tick`/`input`/`update` return and every
    /// effect or network fold, counted at the producer's single model
    /// assignment.
    ///
    /// This is the version label for a networked model, and `frame` is not:
    /// pausing pins the CLOCK, not the transport, so a paused session keeps
    /// folding inbound messages through `update` while `frame` stands still.
    /// A driver that wants "did anything land since my snapshot" compares this.
    ///
    /// It counts replacements BY GAME LOGIC. Replacing the model from OUTSIDE
    /// the game deliberately does not count: a hot reload (which rebinds it),
    /// a whole-project load, a `/rewind` or a timeline seek. Those are things
    /// the driver itself just performed, and each hands back fresh state to
    /// re-baseline from — a counter that moved for them too could not tell
    /// "the network changed my model" from "I rewound it". `default` because a
    /// pre-v10 runtime omits it.
    #[serde(default)]
    pub model_revision: u64,
    /// Inbound network events the shell has accepted from its transport and
    /// not yet delivered into the game
    /// ([`crate::net::inbound_pending`]) — connection events and completed
    /// HTTP responses. Zero is the quiescence signal a harness waits on before
    /// snapshotting a baseline; it cannot see a packet still on the wire, so it
    /// is a lower bound on outstanding network work. `default` because a
    /// pre-v10 runtime omits it.
    #[serde(default)]
    pub pending_net: u64,
    /// The shell's `Effect.httpGet`/`httpPost` requests (v31): a `pending`
    /// that never falls is a request that never answers. `default` because
    /// a pre-v31 runtime omits it.
    #[serde(default)]
    pub http: crate::net::HttpStats,
    /// Pushed hot reloads (v35): one in flight, what the shell's indicator
    /// draws, and how the last settled. The indicator shows in `/capture`
    /// for [`crate::reload_indicator::HOLD`] after a push answers, then fades
    /// for [`crate::reload_indicator::FADE`]. `default`
    /// because a pre-v35 runtime omits it.
    #[serde(default)]
    pub reload: crate::reload_indicator::ReloadState,
    /// The game's step errors (v55): what its entry points raised since the
    /// program loaded, and whether the latest step, or the one sought,
    /// raised one. Omitted by producers that don't keep them.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub errors: Option<crate::step_errors::StepErrors>,
    /// The clock and its recorded history (v37). `default` because a pre-v37
    /// runtime omits it.
    #[serde(default)]
    pub clock: ClockState,
    pub viewport: RuntimeViewport,
    pub views: Vec<RuntimeView>,
    /// The structured JSON view of the model
    /// ([`crate::protocol::GameProducer::state_json`]) — the default thing to
    /// read: parseable, total, lossy (callables/host values are sigil
    /// placeholders). `Null` for producers without a structured model.
    /// `default` because pre-v4 payloads carry Debug TEXT under this key —
    /// version-gate before reading (see [`DEBUG_PROTOCOL_VERSION`]).
    #[serde(default)]
    pub model: serde_json::Value,
    /// The Rust-`Debug` pretty-print of the model — the human/eyeball view,
    /// strictly more faithful where `model` is lossy (full depth,
    /// construction order, closure params). Opaque text; don't parse it.
    #[serde(default)]
    pub model_debug: String,
    pub input: InputSnapshot,
    /// Where the game logic runs (`inline` on the render thread, or
    /// `pipelined` on its own sim thread) and that thread's scheduling class
    /// (v16). Omitted by runtimes that don't report it.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sim_thread: Option<String>,
    /// How the game's own window treats the mouse (v45): `captured` when a
    /// click would capture it for relative free-look, `visible` when the
    /// cursor stays and moves are absolute. Omitted by runtimes without a
    /// desktop pointer (the headset).
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointer: Option<PointerMode>,
    /// The headset display's refresh rate (v15). `None` — and omitted from the
    /// JSON — on runtimes that do not control one, such as desktop.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_refresh_rate: Option<DisplayRefreshRate>,
    /// The last rendered frame's `Scene.instanced` instance-buffer uploads
    /// (0 on a headless runtime, which renders nothing). `default` because a
    /// pre-v17 runtime omits it.
    #[serde(default)]
    pub instance_uploads: crate::gpu_counters::InstanceUploads,
    /// The game's launch-time `config` (v18), fixed at load. Omitted when the
    /// game defines none.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<crate::runtime_settings::GameConfig>,
    /// The game's latest `settings(model)` (v18), which a headset runtime
    /// applies on change. Omitted when the game defines no `settings` hook.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<crate::runtime_settings::GameSettings>,
    /// The last rendered frame's terrain draws (0 on a headless runtime).
    /// `default` because a pre-v19 runtime omits it.
    #[serde(default)]
    pub terrain: crate::gpu_counters::TerrainDraws,
    /// How the shell shows the real world behind passthrough frames (v20).
    /// Omitted unless the game's `config` requests passthrough.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passthrough: Option<crate::runtime_settings::PassthroughState>,
    /// The device battery (v21), sampled at most once per second. Omitted on
    /// runtimes without one, such as desktop.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub battery: Option<BatteryState>,
    /// The last rendered frame's skinned-model work (0 on a headless
    /// runtime). `default` because a pre-v22 runtime omits it.
    #[serde(default)]
    pub skinned: crate::gpu_counters::SkinnedWork,
    /// The last rendered frame's frustum culling (0 on a headless runtime).
    /// `default` because a runtime that doesn't report it omits it.
    #[serde(default)]
    pub cull: crate::gpu_counters::CullCounts,
    /// The last rendered frame's portal culling (0 on a headless runtime).
    /// `default` because a runtime that doesn't report it omits it.
    #[serde(default)]
    pub cells: crate::gpu_counters::CellsCounts,
    /// Mean stage cost over the shell's last completed stats window (v22).
    /// Omitted until a window completes, and by runtimes that render nothing.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stages: Option<StageTimings>,
    /// Which runtime build is answering (v23): `pr | <sha7>` for a CI-built
    /// Quest APK, `dev` for a local one. Omitted by runtimes that don't report it.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    /// The headset's scene understanding (v25): `depth`, its environment
    /// depth. Omitted unless the game's `config` requests `Xr.scene`.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xr: Option<crate::runtime_settings::XrState>,
    /// One-shot sounds played and dropped since launch
    /// ([`crate::audio::AudioCounts`]). Omitted by runtimes that don't count
    /// them.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<crate::audio::AudioCounts>,
    /// The headset's load status card (v50, [`crate::load_status`]): its
    /// lines, heading first. Omitted while it is hidden and on desktop.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_status: Option<Vec<String>>,
    /// Controller pulses (`Effect.haptic`) sent and dropped since launch
    /// (v34, [`crate::haptics::HapticCounts`]). Omitted by runtimes that don't
    /// count them.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub haptics: Option<crate::haptics::HapticCounts>,
    /// p50/p99/max per stage over the shell's frame ring (v30); `GET /frames`
    /// has the frames. Omitted before the first frame.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_stats: Option<crate::frame_telemetry::FrameStats>,
    /// The headset's device link to a desktop app (v38). Omitted by runtimes
    /// without one, such as desktop.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<DeviceLinkState>,
    /// The session this one mirrors (`--mirror`, v44). Omitted otherwise.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror: Option<MirrorState>,
    /// The game's latest settled `invariant` failure (v56), not the first.
    /// A hot reload keeps it while the new program still defines `invariant`
    /// and the report was a failing model (an erroring or deleted hook is
    /// forgotten), unless it recomputes a scrubbed history; a project load
    /// clears it; a branch or rewind before its frame drops it and re-arms.
    /// Omitted without one.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invariant: Option<InvariantViolation>,
    /// The game's `pointingAt(model)` answer for the model shown (v60): what
    /// the user points at, by the game's name for it, at most
    /// [`crate::functor_lang_producer::MAX_POINTING_AT`] bytes. Omitted
    /// without the hook, when it answers `None`, and under `?model=0`.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointing_at: Option<String>,
}

/// `GET /state`'s `invariant` (v56): the latest settled failure of the
/// game's `invariant` hook.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct InvariantViolation {
    /// The frame the failure was observed in, numbered as `frame` (what
    /// `POST /seek` takes): the recorded step it happened during, or the
    /// frame shown when no step recorded it (a zero-delta bootstrap,
    /// `--fixed-time`, input between steps). A failing `init` names frame
    /// 0, the bootstrap, which `POST /seek` can't reach. That frame's model
    /// may hold again: an input can break the model and the same step's
    /// `tick` repair it.
    pub frame: u64,
    /// Whether a recorded step observed it, so seeking to `frame` shows that
    /// step. `false` when `frame` only names the frame shown: its recording
    /// predates the failure, and a seek drops the failing model (v57).
    #[serde(default)]
    pub recorded: bool,
    /// The report: the failing model, or the hook's error.
    pub message: String,
    /// The GIF of the steps up to the failure, once written (v58): a path on
    /// the runtime's machine, its PNG of the failing frame beside it.
    /// Desktop, with a window (`--hidden` counts), when `recorded`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub gif: Option<String>,
}

/// `GET /mirror`: the frame on screen and the view it was drawn from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MirrorSnapshot {
    /// As `/state` numbers `rendered_frames`.
    pub rendered_frames: u64,
    pub tts: f32,
    /// The camera the frame was viewed from: on a headset, `scene.camera`
    /// composed with the head; on desktop, the camera on screen. `None`
    /// before a headset tracks the head.
    pub view: Option<crate::Camera>,
    pub scene: std::sync::Arc<crate::Frame>,
}

/// Largest `GET /mirror` body: a device link frame carries 16 MiB.
pub const MAX_MIRROR_BYTES: usize = 8 * 1024 * 1024;

/// `/state.mirror`: how a `--mirror` session follows its source.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct MirrorState {
    /// The debug server mirrored.
    pub source: String,
    /// Whether a client streams this session, so it polls the source.
    pub watched: bool,
    /// Snapshots received since launch.
    pub frames: u64,
    /// Snapshots received in the last second.
    pub fps: f32,
    /// The last poll's round trip, in ms.
    pub latency_ms: Option<f32>,
    /// The source's `rendered_frames` in the snapshot shown.
    pub source_frame: Option<u64>,
    /// The source's `tts` in the snapshot shown.
    pub source_tts: Option<f32>,
    /// The view the snapshot was drawn from.
    pub view: Option<crate::Camera>,
    /// Why the last poll failed, until one succeeds.
    pub error: Option<String>,
}

/// `/state.link`: the headset's device link.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct DeviceLinkState {
    /// The paired desktop's name.
    pub paired: Option<String>,
    pub linked: bool,
    /// A pairing in progress or just ended, as the headset's overlay shows it.
    pub pairing: Option<PairingState>,
    /// The push-to-talk toast, while it shows (v42).
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<VoiceToast>,
    /// The headset panel (v43). Omitted before the shell has one.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel: Option<PanelState>,
}

/// The headset panel as navigated, and the wrist light shown while it is
/// closed. Ids and counts only.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PanelState {
    pub open: bool,
    /// `now`, `talk`, `tasks` or `pair`.
    pub section: String,
    /// The task whose page shows.
    pub page: Option<u64>,
    /// The focused content item; `None`: the section list.
    pub focus: Option<usize>,
    /// The action waiting for its confirm press: `keep`, `revert`, `stop`.
    pub confirm: Option<String>,
    /// The desktop's task in front of the user, and how many it listed.
    pub now: Option<u64>,
    pub tasks: usize,
    /// While closed and linked with a task.
    pub wrist: Option<WristLight>,
    /// The task whose conversation page shows (v46).
    #[serde(default)]
    pub conversation: Option<u64>,
    /// That page shows the newest text (not scrolled up).
    #[serde(default)]
    pub following: bool,
    /// Items in the conversation the desktop sent, and whether the agent
    /// waits on a question.
    #[serde(default)]
    pub said: usize,
    #[serde(default)]
    pub question: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct WristLight {
    pub stance: TaskStance,
    /// Only for `waiting`.
    pub pulsing: bool,
}

/// An agent's stance (D34), as the desktop reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum TaskStance {
    Thinking,
    Working,
    Waiting,
    Done,
    Failed,
    /// In the project's queue (D30).
    Queued,
}

/// The headset's push-to-talk toast: where an utterance is, and what the
/// desktop heard while it is recent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct VoiceToast {
    #[serde(flatten)]
    pub stage: VoiceStage,
    pub transcript: Option<String>,
    /// Seconds the current step has been going, once it is long enough to
    /// say so (v46).
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<u32>,
    /// While `working`, the agent's step: "reading game.fun" (v53).
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doing: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum VoiceStage {
    /// Paired, but the link is down.
    NotConnected,
    /// The microphone permission was asked for.
    AllowMicrophone,
    /// Allowed after asking: the next hold talks.
    MicrophoneAllowed,
    /// Asked before and still not allowed.
    MicrophoneDenied,
    /// Recording: `level` 0–[`crate::link_overlay::METER`];
    /// `seconds_left` in the last few seconds before it sends by itself.
    Listening {
        level: u8,
        seconds_left: Option<u32>,
    },
    Sending,
    Heard,
    Working,
    Reloaded,
    /// The agent answered without changing the game: its answer's first line.
    Answered { text: String },
    /// The agent switched the project (D42): "Switched to b" (v53).
    Switched { text: String },
    /// The desktop could not act on it.
    Failed { reason: String },
    /// It never reached the desktop whole: cancelled, or the link failed.
    NotSent { reason: String },
}

/// A pairing as the headset shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "stage", rename_all = "snake_case")]
pub enum PairingState {
    Searching,
    /// The code to compare with the desktop's; `confirmed` once the user
    /// pressed Matches.
    Code {
        desktop: String,
        code: String,
        confirmed: bool,
    },
    Paired {
        desktop: String,
    },
    Failed {
        reason: String,
    },
}

/// `GET /state`'s `clock` (v37): whether time runs, and the recorded window
/// a timeline can seek in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ClockState {
    /// Pinned by `POST /time` (`set`, `advance`, `cancel`), `POST /seek`, or
    /// the shell's own scrubber. Steps an `advance` queued still run.
    pub paused: bool,
    /// Who asked for the pause (v52). Omitted while running, and when the
    /// request did not say (the shell's own scrubber, `POST /seek`, a client
    /// that sends no `by`).
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_by: Option<PausedBy>,
    /// The seekable window, numbered as `frame`. Omitted before the first
    /// recorded step, and for producers that record no history.
    #[cfg_attr(feature = "ts", ts(optional))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded: Option<RecordedFrames>,
    /// Bumps when recorded frames are replaced (a branch, a hot reload that
    /// restarts history, a project load); `GET /input-log`'s `generation`.
    pub generation: u64,
    /// Successful code swaps (hot reloads) since the program loaded.
    pub program_revision: u64,
}

/// Who paused the clock (v52).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum PausedBy {
    /// An agent's tools (`functor mcp`).
    Agent,
    /// A person, at a transport bar.
    User,
    /// The game opened paused (`--paused`).
    Start,
    /// The game's `invariant` began failing on a running clock (v56):
    /// `/state.invariant` names the frame. A pinned clock keeps its cause.
    Invariant,
}

/// The oldest and newest frames of a recorded window, inclusive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RecordedFrames {
    pub oldest: u64,
    pub newest: u64,
}

/// Mean per-frame stage cost over a shell's last completed [`StageWindow`]
/// (`frames` rendered frames): the sim stage, the render stage, the render
/// side's wait on the sim, and the wall time between rendered frames. Quest's
/// render stage includes swapchain waits and frame submission; desktop's
/// excludes the buffer swap.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct StageTimings {
    pub frames: u64,
    pub sim_ms: f64,
    pub render_ms: f64,
    pub sim_wait_ms: f64,
    pub frame_ms: f64,
}

/// A shell's rolling stage-cost accumulator, closed every
/// [`StageWindow::FRAMES`] rendered frames.
#[derive(Default)]
pub struct StageWindow {
    pub frames: u64,
    pub sim_ns: u64,
    pub render_ns: u64,
    pub wait_ns: u64,
    pub frame_ns: u64,
}

impl StageWindow {
    pub const FRAMES: u64 = 300;

    /// Count one rendered frame. Once the window is full, return its means
    /// and start the next window.
    pub fn end_frame(&mut self) -> Option<StageTimings> {
        self.frames += 1;
        if self.frames < Self::FRAMES {
            return None;
        }
        let ms = |ns: u64| ns as f64 / self.frames as f64 / 1e6;
        let timings = StageTimings {
            frames: self.frames,
            sim_ms: ms(self.sim_ns),
            render_ms: ms(self.render_ns),
            sim_wait_ms: ms(self.wait_ns),
            frame_ms: ms(self.frame_ns),
        };
        *self = Self::default();
        Some(timings)
    }
}

/// A headset display's refresh-rate state, in Hz, as `GET /state` reports it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct DisplayRefreshRate {
    /// The rate the display is running at, as last confirmed by the runtime.
    pub current: f32,
    /// The rate this session last asked for; `None` before any request.
    pub requested: Option<f32>,
    /// The rates the display offers.
    pub available: Vec<f32>,
}

/// A device battery reading, as `GET /state` reports it. A field the device
/// does not report is `null`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct BatteryState {
    pub level_pct: Option<i32>,
    /// `charging`, `discharging`, `not charging`, `full`, or `unknown`.
    #[cfg_attr(
        feature = "ts",
        ts(type = r#""charging" | "discharging" | "not charging" | "full" | "unknown""#)
    )]
    pub status: String,
    /// Connected to any charger (AC, USB, wireless, or dock).
    pub plugged: bool,
    /// Instantaneous battery current: negative = discharging, positive =
    /// charging. On Quest 3 (µA from the device): about -2.6 A under a 120 Hz
    /// scene, 0 when full on AC and asleep.
    pub current_now_ma: Option<i32>,
    /// The device's averaged current, same sign; Quest 3 doesn't report it.
    pub current_avg_ma: Option<i32>,
    /// Remaining charge, µAh.
    pub charge_uah: Option<i32>,
    pub voltage_mv: Option<i32>,
    pub temp_c: Option<f64>,
    /// Device wall clock (Unix epoch ms) when this reading was taken.
    pub sampled_ms: u64,
}

/// Raw Android battery integers: `BatteryManager.getIntProperty` values and
/// the sticky `ACTION_BATTERY_CHANGED` intent's extras. `i32::MIN` marks an
/// unsupported property or a missing extra (Android's own sentinel for
/// properties since API 28).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AndroidBatteryRaw {
    pub capacity: i32,
    pub current_now_ua: i32,
    pub current_avg_ua: i32,
    pub charge_counter_uah: i32,
    pub level: i32,
    pub scale: i32,
    pub status: i32,
    pub plugged: i32,
    pub voltage_mv: i32,
    /// Tenths of a degree Celsius.
    pub temperature_dc: i32,
}

impl BatteryState {
    pub fn from_android(raw: AndroidBatteryRaw, sampled_ms: u64) -> Self {
        let known = |v: i32| (v != i32::MIN).then_some(v);
        let level_pct = known(raw.capacity)
            .filter(|pct| (0..=100).contains(pct))
            .or_else(|| (raw.level >= 0 && raw.scale > 0).then(|| raw.level * 100 / raw.scale));
        // BatteryManager.BATTERY_STATUS_* codes.
        let status = match raw.status {
            2 => "charging",
            3 => "discharging",
            4 => "not charging",
            5 => "full",
            _ => "unknown",
        };
        Self {
            level_pct,
            status: status.to_string(),
            plugged: raw.plugged > 0,
            current_now_ma: known(raw.current_now_ua).map(|ua| ua / 1000),
            current_avg_ma: known(raw.current_avg_ua).map(|ua| ua / 1000),
            charge_uah: known(raw.charge_counter_uah),
            voltage_mv: known(raw.voltage_mv),
            temp_c: known(raw.temperature_dc).map(|dc| f64::from(dc) / 10.0),
            sampled_ms,
        }
    }
}

impl RuntimeState {
    /// Serialize with serde so multi-line, quote-bearing model text is escaped.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("RuntimeState contains only serializable values")
    }
}

/// Deserialize any finite JSON number in `i32` range, rounded to the nearest whole.
fn round_to_i32<'de, D: serde::Deserializer<'de>>(d: D) -> Result<i32, D::Error> {
    let v = f64::deserialize(d)?;
    if v.is_finite() && v >= f64::from(i32::MIN) && v <= f64::from(i32::MAX) {
        Ok(v.round() as i32)
    } else {
        Err(serde::de::Error::custom(format!(
            "coordinate out of range: {v}"
        )))
    }
}

/// An event injected by `POST /input`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum InputCommand {
    Key { key: String, down: bool },
    /// Logical cursor position. The wire accepts any JSON number — `/state`
    /// reports logical (CSS-pixel-like) coordinates, so a position derived from
    /// them is often fractional — and rounds it to the runtime's whole pixels.
    MouseMove {
        #[serde(deserialize_with = "round_to_i32")]
        x: i32,
        #[serde(deserialize_with = "round_to_i32")]
        y: i32,
    },
    MouseWheel { delta: i32 },
    /// A mouse-button edge, `button` spelled `"left"` / `"right"` /
    /// `"middle"` (the [`crate::MouseButton::from_name`] wire spelling).
    ///
    /// Both an edge AND level state, exactly like `key`: it calls the game's
    /// `mouseButton` hook and updates the held buttons the next step's
    /// `sampledInput` samples — so full-auto fire is scriptable by holding
    /// `down: true` across several `/time advance` steps.
    MouseButton { button: String, down: bool },
    UiEvent { slot: u32, kind: UiEventKind },
    WebviewEvent { slot: u32, kind: UiEventKind },
    /// Set the XR device sample the next fixed step's `sampledInput` sees, so
    /// tracked poses, grips, and buttons are scriptable without a headset.
    ///
    /// Level state, not an edge event: the injected sample stays in force until
    /// the next `xr` command replaces it, exactly like a held key. It is a
    /// WHOLE-sample replacement — a field the body omits takes its default
    /// (inactive hand, no pose, `0.0`), so a driver sends both hands each step.
    /// Boxed: the sample is an order of magnitude larger than the other
    /// commands, and would otherwise inflate every one of them.
    Xr(Box<XrInputSnapshot>),
    /// Drop an injected sample, restoring whatever the runtime would sample on
    /// its own — the `--emulate-xr` rig, live tracking on Quest, or no `xr`
    /// domain at all.
    ///
    /// The release half of `Xr`'s held-key contract. Without it injection is a
    /// one-way door: the first `xr` command would disable the emulator and make
    /// a game's "no XR device" branch unreachable for the rest of the process.
    XrClear,
    /// Set the gamepad sample the next fixed step's `sampledInput` sees, so
    /// stick/trigger/button state is scriptable without a physical pad.
    ///
    /// The `Xr` contract exactly: level state until the next `gamepad` command
    /// replaces it, a WHOLE-sample replacement (an omitted field takes its
    /// default), no entry-point call — the sample reaches the game through the
    /// same `sampled_input` path a real pad would take, which is what makes it
    /// land in the recorded input log and replay identically. Unboxed, unlike
    /// `Xr`: the sample is a few words of `Copy` scalars, not an order of
    /// magnitude above the other commands.
    Gamepad(GamepadSnapshot),
    /// Drop an injected gamepad sample, restoring whatever the runtime would
    /// sample on its own — the GLFW-polled pad on desktop, or no `gamepad`
    /// domain when none is connected. The release half of `Gamepad`'s
    /// held-key contract.
    GamepadClear,
    /// One touch-contact transition — `{"type":"touch","phase":"begin",
    /// "id":0,"x":10,"y":20}` with phases `begin`/`move`/`end`/`cancel`.
    ///
    /// Unlike `Xr`/`Gamepad` (whole-sample level state), touch is EVENTED:
    /// each command folds through the same transition reducer real platform
    /// touch events take, updating the held contacts later steps sample and
    /// recording the same de-duplicated one-step edges — so a scripted tap
    /// or drag replays identically. Ending every begun id releases the
    /// domain's contacts; no separate clear command exists.
    Touch {
        phase: TouchPhase,
        id: u32,
        x: f32,
        y: f32,
    },
}

/// A clock command sent through `POST /time`.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TimeCommand {
    Set { tts: f32 },
    /// Step the clock, then hold. `frames` (default 1) is the BATCH form: it
    /// queues that many `dts` steps in one request instead of one round trip
    /// per step. Queued steps accumulate — `n` advances always run `n` steps.
    Advance {
        dts: f32,
        #[serde(default = "one_frame")]
        frames: u32,
    },
    /// Drop queued debug/fixed steps without changing the current game time,
    /// and remain paused. This is the safe abort twin of `Advance`.
    Cancel,
    Resume,
}

fn one_frame() -> u32 {
    1
}

/// `POST /time`'s body: a [`TimeCommand`], who sends it (v52), and the input
/// it comes with (v65).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct TimeRequest {
    #[serde(flatten)]
    pub command: TimeCommand,
    /// Recorded as the cause when the command pauses.
    #[serde(default)]
    pub by: Option<PausedBy>,
    /// `POST /input` events, delivered in order just before the command.
    #[serde(default)]
    pub input: Vec<InputCommand>,
}

/// A coupled model-and-physics rewind sent through `POST /rewind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub struct RewindCommand {
    /// A recorded frame, as `GET /state` reports `frame`.
    pub frame: u64,
}

/// A non-destructive scrub sent through `POST /seek` (v37).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeekCommand {
    /// A recorded frame, as `GET /state` reports `frame`.
    pub frame: u64,
}

/// Shows or hides the extrapolation in the rendered frame, sent through
/// `POST /preview` (v38).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewCommand {
    pub extrapolate: bool,
}

/// A debug-view command sent through `POST /camera`.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum CameraCommand {
    /// Detach the debug camera looking from `eye` at `target` (world space,
    /// up +Y), with this vertical field of view in degrees (default: the
    /// authored camera's).
    Set {
        eye: [f32; 3],
        target: [f32; 3],
        #[serde(default)]
        fov: Option<f32>,
    },
    /// Reattach to the authored camera.
    Attach,
}

/// What to point with, sent through `POST /pick`: a point where there is one
/// picture, or a controller.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged, expecting = "expected {\"x\", \"y\"} or {\"hand\": \"left\" | \"right\"}")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum PickCommand {
    Point(PickPoint),
    Hand(PickHand),
}

/// A point of the rendered picture: 0..1 from its top left, so a scaled
/// `/stream` or `/capture` needs no pixel sizes.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PickPoint {
    pub x: f32,
    pub y: f32,
    /// Also find the code that drew it ([`Pick::source`], v66): runs `draw`
    /// once more, so only when asked.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(feature = "ts", ts(optional, as = "Option<bool>"))]
    pub source: bool,
}

/// Along a controller's aim (real, emulated or injected): the latest sample, which can be newer
/// than the last step's `sampledInput`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PickHand {
    pub hand: crate::haptics::Hand,
}

/// A hidden session's new picture size, sent through `POST /surface`: in
/// points, the space `/input` mouse coordinates are in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SurfaceCommand {
    pub width: u32,
    pub height: u32,
}

impl SurfaceCommand {
    /// Either side, in points.
    pub const SIDES: std::ops::RangeInclusive<u32> = 64..=4096;
}

/// What the visitor should do, sent through `POST /visitor`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum VisitorCommand {
    /// Come, or move, to stand on a spot as [`PickHit`] gives it.
    Stand {
        position: [f32; 3],
        /// Which way the surface faces. Without it: as before at the same
        /// position, else up.
        #[serde(default)]
        #[cfg_attr(feature = "ts", ts(optional))]
        normal: Option<[f32; 3]>,
        mood: VisitorMood,
        /// What the agent is changing, as a unified diff: its first changed
        /// lines run round the character while it is `focused`.
        #[serde(default)]
        #[cfg_attr(feature = "ts", ts(optional, as = "Option<String>"))]
        diff: String,
        /// The agent's subagents at work, by mood: each has a small character
        /// beside it, up to three.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[cfg_attr(feature = "ts", ts(optional, as = "Option<Vec<VisitorMood>>"))]
        helpers: Vec<VisitorMood>,
    },
    Leave,
}

/// Maximum body size of `POST /visitor`: its diff can be a large one.
pub const MAX_VISITOR_BYTES: usize = 4 * 1024 * 1024;

/// How the visitor looks: its variants are `Neon.Mood`'s.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub enum VisitorMood {
    Curious,
    Focused,
    Pleased,
    Waiting,
    Stuck,
}

/// `POST /pick`'s answer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Pick {
    /// The state frame it was read in, as `GET /state` numbers `frame`.
    pub frame: u64,
    /// `None` where nothing wrote depth: sky, 2D, a translucent surface. A
    /// controller hits geometry, translucent or not.
    pub hit: Option<PickHit>,
    /// The `.fun` code that drew it, for a controller or where asked for:
    /// [`crate::source_pick::pick_json`]. Its `error` says why there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "unknown"))]
    pub source: Option<serde_json::Value>,
}

/// The surface drawn at a picked point, in world space.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PickHit {
    pub position: [f32; 3],
    /// Unit, facing the viewer. `None` when no neighbouring pixel shows a
    /// surface, and for a controller.
    pub normal: Option<[f32; 3]>,
    /// From the view's eye, or the controller.
    pub distance: f32,
}

/// `GET /input-log`: the recorder's retained steps, numbered as `GET /state`
/// numbers `frame` (step `N` produced the state reported as frame `N`).
/// Retention is bounded (the time-travel window), so a recording client polls
/// with `from` = the last step it holds + 1 and treats `oldest > from` as lost
/// steps.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct InputLog {
    /// Bumps when recorded history may be replaced (a rewind, a reload that
    /// resets it, a project load): steps from before a change don't continue.
    pub generation: u64,
    /// For each of the latest generations, newest last: the last step it
    /// shares with the generation before it (0: none; v63). A client that kept
    /// older steps drops those past the lowest since its last read.
    #[serde(default)]
    pub branches: Vec<u64>,
    /// Oldest and newest retained steps; 0 and 0 when none are.
    pub oldest: u64,
    pub newest: u64,
    pub steps: Vec<InputLogStep>,
}

/// One recorded step of [`InputLog`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct InputLogStep {
    pub frame: u64,
    /// The game clock after the step, and the step's delta (seconds).
    pub tts: f32,
    pub dts: f32,
    /// The sampled snapshot `sampledInput` received; `None` for a game that
    /// doesn't define it.
    pub input: Option<InputSnapshot>,
    /// The step's recorded edge events (v37), as timeline marks. `default`
    /// because a pre-v37 runtime omits it.
    #[serde(default)]
    pub marks: Vec<TimelineMark>,
    /// The same events as data (v41), in order, for `run native
    /// --replay-input`; `default` because a pre-v41 runtime omits it.
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(type = "Array<unknown>"))]
    pub events: Vec<crate::RecordedInput>,
}

/// One recorded event as a timeline shows it: `kind` (`key-down`,
/// `mouse-button-up`, `ui-input`, …) and a human `label` (`W down`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct TimelineMark {
    pub kind: String,
    pub label: String,
}

/// A display refresh-rate request sent through `POST /display-refresh-rate`.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct DisplayRefreshRateCommand {
    pub hz: f32,
}

/// `POST /capture`'s picture.
pub struct Captured {
    pub png: Vec<u8>,
    /// The game frame drawn, as `/state` numbers `frame`. Answered as
    /// [`FRAME_HEADER`].
    pub frame: u64,
    /// The game was failing in the frame drawn, so the picture may be stale
    /// and carry an error card. Answered as [`STEP_ERROR_HEADER`].
    pub step_error: Option<crate::step_errors::StepError>,
}

/// The `POST /capture` response header naming the step error the picture was
/// drawn under; absent when the game is healthy.
pub const STEP_ERROR_HEADER: &str = "x-functor-step-error";

/// The `POST /capture` response header naming the game frame in the picture.
pub const FRAME_HEADER: &str = "x-functor-frame";

/// Why `POST /capture` could not return pixels.
pub enum CaptureError {
    /// No framebuffer is available, such as in desktop headless mode (HTTP 503).
    Unavailable(String),
    /// Readback or PNG encoding failed (HTTP 500).
    Failed(String),
    /// The picture still shows this earlier frame, not yet the one asked for;
    /// the transport asks again until its deadline (HTTP 504).
    NotYet(u64),
    /// Another capture is being taken (HTTP 503); for a capture naming a
    /// frame the transport asks again until its deadline.
    Busy,
}

/// A whole-project push: `(path, source)` pairs with the entry first.
pub type ProjectSources = Vec<(String, String)>;

/// Maximum length of a role name in the project-push query string. Role names
/// are Functor Lang identifiers; this only exists so a hostile query cannot
/// make the runtime allocate.
const MAX_ENTRY_ROLE_NAME_BYTES: usize = 128;

/// Encode a project push's same-file entry ROLE as the query string of
/// `POST /load-project` / `POST /reload-project` — `"?module=Server"` or
/// `"?prefix=server"`, the two forms every other role carrier transports
/// ([`EntryRole::from_parts`](crate::functor_lang_producer::EntryRole::from_parts)).
///
/// The role is a *declaration*, so the plain contract encodes explicitly as
/// `"?prefix="`: a pusher that always declares can switch a live session back
/// to the unprefixed contract, while a pusher that declares nothing (an older
/// CLI, `functor push`, the MCP tools) sends no query and leaves the running
/// role alone. Role names are identifiers, so nothing here needs escaping —
/// [`parse_entry_role_query`] rejects anything else rather than mangling it.
pub fn encode_entry_role_query(role: &crate::functor_lang_producer::EntryRole) -> String {
    use crate::functor_lang_producer::EntryRole;
    match role {
        EntryRole::Module(name) => format!("?module={name}"),
        EntryRole::Prefix(prefix) => format!("?prefix={prefix}"),
    }
}

/// Decode [`encode_entry_role_query`]'s query string (the part AFTER `?`).
///
/// `Ok(None)` means the push declared no role at all — the runtime keeps the
/// role it is already running.
///
/// Everything else about the query is REFUSED rather than interpreted
/// loosely: an unknown key (so `?moduel=Client` is a 400 instead of a typo
/// that silently keeps the previous contract), a key declared twice, both
/// forms at once, and any name the other role carriers would reject — the
/// validation is literally theirs ([`EntryRole::is_valid_module`] /
/// [`EntryRole::is_valid_prefix`]), so this seam cannot boot a role
/// functor.json or the web page would refuse. Silently running the wrong
/// contract is the failure this query exists to prevent, and it is worse
/// than a 400.
pub fn parse_entry_role_query(
    query: &str,
) -> Result<Option<crate::functor_lang_producer::EntryRole>, String> {
    use crate::functor_lang_producer::EntryRole;
    let mut module: Option<&str> = None;
    let mut prefix: Option<&str> = None;
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let slot = match key {
            "module" => &mut module,
            "prefix" => &mut prefix,
            _ => {
                return Err(format!(
                    "unknown entry-role key `{key}` — this push declares `module` or `prefix`"
                ))
            }
        };
        if slot.is_some() {
            return Err(format!("the push declares `{key}` more than once"));
        }
        *slot = Some(value);
    }
    for (key, value) in [("module", module), ("prefix", prefix)] {
        let Some(value) = value else { continue };
        if value.len() > MAX_ENTRY_ROLE_NAME_BYTES {
            return Err(format!("entry {key} is too long"));
        }
        let valid = match key {
            "module" => EntryRole::is_valid_module(value),
            _ => EntryRole::is_valid_prefix(value),
        };
        if !valid {
            return Err(match key {
                "module" => format!(
                    "entry module `{value}` must be a Capitalized inline module name \
(it is the block's own name: `module {value} {{ … }}`)"
                ),
                _ => format!(
                    "entry prefix `{value}` must be a valid identifier \
(it becomes the binding prefix: `{value}Init`, `{value}Tick`, …)"
                ),
            });
        }
    }
    match (module, prefix) {
        (None, None) => Ok(None),
        (Some(module), Some(prefix)) if !module.is_empty() && !prefix.is_empty() => Err(format!(
            "the push declares both an entry module `{module}` and an entry prefix `{prefix}`"
        )),
        (module, prefix) => Ok(Some(EntryRole::from_parts(
            module.unwrap_or(""),
            prefix.unwrap_or(""),
        ))),
    }
}

/// One project-relative asset uploaded by `POST /reload-asset`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectAsset {
    pub path: String,
    pub bytes: Vec<u8>,
}

/// The set of uploaded project assets that should remain available.
pub type ProjectAssetPaths = Vec<String>;

/// A `functor run vr` host that serves the files the device lacks
/// (`/load-project?session=N&dir=src`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectSession {
    /// Chosen per host run; replies from another session are stale.
    pub id: u64,
    /// The entry's folder, `""` or `"src/"`: `File.bytes` paths start there.
    pub entry_dir: String,
}

/// What a `/load-project` declares besides its entry role.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoadHost {
    /// The new game requires the uploads staged for this session.
    pub staged: bool,
    /// The host session serving missing files (`session=N&dir=src`).
    pub session: Option<ProjectSession>,
    /// The project's name (`name=`), which a headset reports over its link.
    pub name: Option<String>,
}

/// Longest project name a load may declare, in bytes.
pub const MAX_PROJECT_NAME_BYTES: usize = 128;

/// Split `session`/`dir`/`name` off a `/load-project` query, returning the
/// rest (the entry role, for [`parse_entry_role_query`]).
pub fn take_load_host(query: &str) -> Result<(LoadHost, String), String> {
    let mut staged = false;
    let (mut id, mut dir, mut name, mut rest) = (None, None, None, Vec::new());
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        match pair.split_once('=') {
            Some(("staged", "1")) if !staged => staged = true,
            Some(("staged", _)) => return Err("expected staged=1 once".into()),
            Some(("session", value)) if id.is_none() => {
                id = Some(
                    value
                        .parse::<u64>()
                        .map_err(|_| "session must be a number")?,
                )
            }
            Some(("dir", value)) if dir.is_none() => dir = Some(value),
            Some(("name", value)) if name.is_none() => name = Some(value),
            Some(("session" | "dir" | "name", _)) => {
                return Err("session, dir or name declared twice".into())
            }
            _ => rest.push(pair),
        }
    }
    let entry_dir = match dir.filter(|dir| !dir.is_empty()) {
        Some(dir) => {
            let dir = percent_decode(dir).map_err(|e| format!("dir: {e}"))?;
            validate_project_asset_path(&dir).map_err(|e| format!("dir: {e}"))?;
            format!("{dir}/")
        }
        None => String::new(),
    };
    let session = match id {
        Some(id) => Some(ProjectSession { id, entry_dir }),
        None if !entry_dir.is_empty() => return Err("dir needs a session".to_string()),
        None => None,
    };
    let name = match name.filter(|name| !name.is_empty()) {
        Some(name) => {
            let name = percent_decode(name).map_err(|e| format!("name: {e}"))?;
            if name.len() > MAX_PROJECT_NAME_BYTES || name.chars().any(char::is_control) {
                return Err(format!(
                    "name must be at most {MAX_PROJECT_NAME_BYTES} bytes, without control characters"
                ));
            }
            Some(name)
        }
        None => None,
    };
    if staged && session.is_none() {
        return Err("staged assets need a session".into());
    }
    Ok((LoadHost { session, name, staged }, rest.join("&")))
}

/// `value` for a query string: everything but unreserved ASCII
/// `%XX`-escaped ([`percent_decode`] undoes it).
pub fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// `%XX` escapes decoded (`my%20src` → `my src`).
pub(crate) fn percent_decode(value: &str) -> Result<String, String> {
    let mut out = Vec::with_capacity(value.len());
    let mut at = 0;
    while at < value.len() {
        if value.as_bytes()[at] == b'%' {
            let byte = value
                .get(at + 1..at + 3)
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
                .ok_or("bad %-escape")?;
            out.push(byte);
            at += 3;
        } else {
            out.push(value.as_bytes()[at]);
            at += 1;
        }
    }
    String::from_utf8(out).map_err(|_| "must be UTF-8".to_string())
}

/// `GET /project-files`: what the device lacks, oldest first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectFileRequests {
    /// The session the requests belong to (0 = none yet).
    pub session: u64,
    pub requests: Vec<ProjectFileRequest>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectFileRequest {
    /// As the game asked for it: relative to the entry's folder.
    pub path: String,
    /// The version the device already holds, to confirm instead of resend.
    pub have: Option<String>,
}

/// `POST /project-files`: the host's answer to one request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectFileReply {
    pub session: u64,
    pub path: String,
    pub status: ProjectFileStatus,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectFileStatus {
    /// The file, with a version (size + mtime, or a zip entry's crc + size)
    /// the device keeps to confirm it next session.
    Bytes { version: String, bytes: Vec<u8> },
    /// The device's copy (`have`) is current.
    Current { version: String },
    /// Not on the host either; the reason, for `File.bytes`'s error.
    Missing { message: String },
}

#[derive(Serialize, Deserialize)]
struct ProjectFileHeader {
    session: u64,
    path: String,
    status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    message: Option<String>,
}

/// The `POST /project-files` body: a big-endian u32 header length, the JSON
/// header, then the file's bytes (empty unless `Bytes`).
pub fn encode_project_file_reply(reply: &ProjectFileReply) -> Vec<u8> {
    let (status, version, message, bytes) = match &reply.status {
        ProjectFileStatus::Bytes { version, bytes } => ("bytes", Some(version), None, &bytes[..]),
        ProjectFileStatus::Current { version } => ("current", Some(version), None, &[][..]),
        ProjectFileStatus::Missing { message } => ("missing", None, Some(message), &[][..]),
    };
    let header = serde_json::to_vec(&ProjectFileHeader {
        session: reply.session,
        path: reply.path.clone(),
        status: status.to_string(),
        version: version.cloned(),
        message: message.cloned(),
    })
    .expect("a plain header serializes");
    let mut body = Vec::with_capacity(4 + header.len() + bytes.len());
    body.extend_from_slice(&(header.len() as u32).to_be_bytes());
    body.extend_from_slice(&header);
    body.extend_from_slice(bytes);
    body
}

/// Decode [`encode_project_file_reply`]'s body.
pub fn decode_project_file_reply(mut body: Vec<u8>) -> Result<ProjectFileReply, String> {
    let header_len = body
        .get(..4)
        .map(|len| u32::from_be_bytes(len.try_into().unwrap()) as usize)
        .ok_or("reply is missing its header length")?;
    let header_end = 4usize
        .checked_add(header_len)
        .filter(|end| *end <= body.len() && header_len <= MAX_ASSET_PATH_BYTES * 2)
        .ok_or("reply is shorter than its header")?;
    let header: ProjectFileHeader =
        serde_json::from_slice(&body[4..header_end]).map_err(|e| format!("reply header: {e}"))?;
    validate_project_asset_path(&header.path)?;
    // The rest is the file: drop the header in place rather than copy it.
    body.drain(..header_end);
    let bytes = body;
    if bytes.len() > MAX_ASSET_BYTES {
        return Err(format!("file is over {MAX_ASSET_BYTES} bytes"));
    }
    let version = || header.version.clone().ok_or("reply needs a version");
    let status = match header.status.as_str() {
        "bytes" => ProjectFileStatus::Bytes {
            version: version()?,
            bytes,
        },
        "current" => ProjectFileStatus::Current {
            version: version()?,
        },
        "missing" => ProjectFileStatus::Missing {
            message: header.message.clone().unwrap_or_default(),
        },
        other => return Err(format!("unknown reply status {other:?}")),
    };
    Ok(ProjectFileReply {
        session: header.session,
        path: header.path,
        status,
    })
}

/// Encode one asset for `POST /reload-asset`: a big-endian u32 path length,
/// UTF-8 project-relative path, then the raw file bytes.
pub fn encode_project_asset(path: &str, bytes: &[u8]) -> Result<Vec<u8>, String> {
    validate_project_asset_path(path)?;
    let path_len = u32::try_from(path.len()).map_err(|_| "asset path is too long".to_string())?;
    let mut body = Vec::with_capacity(4 + path.len() + bytes.len());
    body.extend_from_slice(&path_len.to_be_bytes());
    body.extend_from_slice(path.as_bytes());
    body.extend_from_slice(bytes);
    Ok(body)
}

/// Decode the binary body accepted by `POST /reload-asset`.
pub fn decode_project_asset(body: Vec<u8>) -> Result<ProjectAsset, String> {
    if body.len() < 4 {
        return Err("asset body is missing its path length".to_string());
    }
    let path_len = u32::from_be_bytes(body[..4].try_into().unwrap()) as usize;
    if path_len > MAX_ASSET_PATH_BYTES {
        return Err(format!(
            "asset path is too long ({path_len} bytes; limit is {MAX_ASSET_PATH_BYTES})"
        ));
    }
    let path_end = 4usize
        .checked_add(path_len)
        .filter(|end| *end <= body.len())
        .ok_or_else(|| "asset body is shorter than its declared path".to_string())?;
    let path = std::str::from_utf8(&body[4..path_end])
        .map_err(|_| "asset path must be UTF-8".to_string())?
        .to_string();
    validate_project_asset_path(&path)?;
    let bytes_len = body.len() - path_end;
    if bytes_len > MAX_ASSET_BYTES {
        return Err(format!(
            "asset is too large ({bytes_len} bytes; limit is {MAX_ASSET_BYTES})"
        ));
    }
    Ok(ProjectAsset {
        path,
        bytes: body[path_end..].to_vec(),
    })
}

/// Asset locators uploaded from a project must be portable, relative paths.
/// The bytes remain in memory, but rejecting ambiguous/escaping names keeps
/// browser, desktop, and Quest lookups identical.
pub fn validate_project_asset_path(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("asset path must not be empty".to_string());
    }
    if path.len() > MAX_ASSET_PATH_BYTES {
        return Err(format!(
            "asset path is too long ({} bytes; limit is {MAX_ASSET_PATH_BYTES})",
            path.len()
        ));
    }
    if path.contains('\\') {
        return Err("asset path must use forward slashes".to_string());
    }
    if path.contains('\0') || path.contains("://") || path.starts_with('/') {
        return Err("asset path must be project-relative".to_string());
    }
    if path
        .split('/')
        .any(|segment| segment.is_empty() || segment == "." || segment == "..")
    {
        return Err("asset path must not contain empty, `.` or `..` segments".to_string());
    }
    Ok(())
}

/// How much of the live model a native `GET /state` request needs.
#[derive(Debug, PartialEq)]
pub enum StateModel {
    Full,
    Omit,
    Fields(Vec<String>),
}

impl StateModel {
    /// Only a full read runs the game hook or formats the whole model.
    pub fn read(self, game: &mut dyn crate::protocol::GameProducer) -> (serde_json::Value, String, Option<String>) {
        match self {
            Self::Full => {
                let pointing_at = game.pointing_at();
                (game.state_json(), game.state_debug(), pointing_at)
            }
            Self::Omit => (serde_json::Value::Null, String::new(), None),
            Self::Fields(names) => (game.state_fields(&names), String::new(), None),
        }
    }
}

/// Request delivered from a runtime's transport thread to its frame loop.
pub enum DebugRequest {
    /// Answer [`CaptureError::NotYet`] while the picture shows a game frame
    /// before the one given.
    Capture(Option<u64>, Sender<Result<Captured, CaptureError>>),
    /// `GET /stream`: the render loop's frame tap, which reads back a frame
    /// whenever a client requests one. `Err` (503) without a framebuffer.
    Stream(
        crate::frame_stream::StreamParams,
        Sender<Result<crate::frame_stream::StreamClient, String>>,
    ),
    State(StateModel, Sender<RuntimeState>),
    Scene(Sender<String>),
    /// `GET /mirror`; `None` before the first frame.
    Mirror(Sender<Option<MirrorSnapshot>>),
    Trace(Sender<String>),
    Physics(crate::physics_summary::PhysicsQuery, Sender<crate::physics_summary::PhysicsSummary>),
    /// `GET /ui`: the last drawn `ui` and `webview`.
    Ui(Sender<crate::ui_controls::UiTrees>),
    /// `GET /frames`: the newest `last` frames (all when `None`).
    Frames(Option<usize>, Sender<crate::frame_telemetry::FramesReport>),
    Spikes(Sender<crate::frame_telemetry::SpikesReport>),
    /// `POST /profile`: answered once the frames have run. `Err` while paused.
    Profile(
        crate::function_profile::ProfileCommand,
        /// When the asker stops waiting.
        std::time::Instant,
        Sender<Result<crate::function_profile::FunctionProfile, String>>,
    ),
    /// `GET /input-log`: retained steps from this state frame on.
    InputLog(u64, Sender<InputLog>),
    Input(InputCommand, Sender<Result<(), String>>),
    /// `Err` is a conflict the operator must resolve — today, a `/time` command
    /// under an unconditional `--fixed-time` pin, which the clock cannot honor.
    Time(TimeRequest, Sender<Result<(), String>>),
    /// `None` when the producer's logic is not source-shaped (a replay, a
    /// compiled dylib) — reported as 501 rather than an empty project.
    Project(Sender<Option<ProjectSources>>),
    ReloadSource(String, Sender<Result<String, String>>),
    /// The pushed file set plus the same-file entry role the push DECLARED
    /// (`None` = it declared none, so the running role stands).
    ReloadProject(
        ProjectSources,
        Option<crate::functor_lang_producer::EntryRole>,
        Sender<Result<String, String>>,
    ),
    /// Also the host session serving missing files and the project's name,
    /// when declared.
    LoadProject(
        ProjectSources,
        Option<crate::functor_lang_producer::EntryRole>,
        LoadHost,
        Sender<Result<String, String>>,
    ),
    /// `POST /reset`: start the running program over from its `init`.
    Reset(Sender<Result<String, String>>),
    /// `Err` (409) on runtimes that read the project from disk.
    ProjectFileRequests(Option<u64>, Sender<Result<ProjectFileRequests, String>>),
    /// `Err` (409) for a stale session or an unrequested path.
    ProjectFileReply(ProjectFileReply, Sender<Result<String, String>>),
    ReloadAsset(ProjectAsset, std::sync::Weak<()>, Sender<Result<String, String>>),
    StageAssets(crate::push_cache::StagedAssets, Sender<Result<String, String>>),
    SyncAssets(ProjectAssetPaths, std::sync::Weak<()>, Sender<Result<String, String>>),
    Rewind(u64, Sender<Result<String, String>>),
    /// `POST /seek`: show this recorded state frame, paused, keeping the future.
    Seek(u64, Sender<Result<String, String>>),
    /// Detach or reattach the shell's debug camera. `Err` on runtimes with no
    /// rendered view to override, or for an invalid view.
    Camera(CameraCommand, Sender<Result<String, String>>),
    /// `POST /pick`: what is drawn at a point, or where a controller points.
    /// `Err` on runtimes without the one asked for.
    Pick(PickCommand, Sender<Result<Pick, String>>),
    /// `POST /surface`: resize a hidden session's picture. `Err` where the
    /// size isn't the client's to choose.
    Surface(SurfaceCommand, Sender<Result<String, String>>),
    /// `POST /visitor`: the agent's character comes, moves or leaves. `Err`
    /// where the shell has no picture to draw it in.
    Visitor(VisitorCommand, Sender<Result<String, String>>),
    /// `POST /preview`: draw (or stop drawing) the extrapolation into the
    /// rendered frame. `Err` on runtimes with no rendered view.
    Preview(PreviewCommand, Sender<Result<String, String>>),
    /// Request this display refresh rate in Hz. `Err` when the runtime has no
    /// controllable display or the display does not offer that rate.
    DisplayRefreshRate(f32, Sender<Result<String, String>>),
    /// Embedder transport: take-and-consume the game's queued `ConnCommand`s.
    /// `Err` when the runtime is on the default socket transport, where the
    /// real dispatcher owns that queue.
    NetOutbound(Sender<Result<String, String>>),
    /// Embedder transport: push inbound events into the game. `Err` for the
    /// same reason as [`DebugRequest::NetOutbound`].
    NetDeliver(
        Vec<crate::net::DeliveredEvent>,
        Sender<Result<String, String>>,
    ),
}

impl DebugRequest {
    /// The route that made this request, for a stall's record.
    pub fn route(&self) -> &'static str {
        match self {
            DebugRequest::Capture(..) => "POST /capture",
            DebugRequest::Stream(..) => "GET /stream",
            DebugRequest::State(StateModel::Full, _) => "GET /state",
            DebugRequest::State(StateModel::Omit, _) => "GET /state?model=0",
            DebugRequest::State(StateModel::Fields(_), _) => "GET /state?fields",
            DebugRequest::Scene(..) => "GET /scene",
            DebugRequest::Mirror(..) => "GET /mirror or /scene/summary",
            DebugRequest::Physics(..) => "GET /physics",
            DebugRequest::Ui(..) => "GET /ui",
            DebugRequest::Trace(..) => "GET /trace or /trace/summary",
            DebugRequest::Frames(..) => "GET /frames",
            DebugRequest::Spikes(..) => "GET /spikes",
            DebugRequest::Profile(..) => "POST /profile",
            DebugRequest::InputLog(..) => "GET /input-log",
            DebugRequest::Input(..) => "POST /input",
            DebugRequest::Time(..) => "POST /time",
            DebugRequest::Project(..) => "GET /project",
            DebugRequest::ReloadSource(..) => "POST /reload-source",
            DebugRequest::ReloadProject(..) => "POST /reload-project",
            DebugRequest::LoadProject(..) => "POST /load-project",
            DebugRequest::Reset(..) => "POST /reset",
            DebugRequest::ProjectFileRequests(..) => "GET /project-files",
            DebugRequest::ProjectFileReply(..) => "POST /project-files",
            DebugRequest::ReloadAsset(..) => "POST /reload-asset",
            DebugRequest::StageAssets(..) | DebugRequest::SyncAssets(..) => "POST /sync-assets",
            DebugRequest::Rewind(..) => "POST /rewind",
            DebugRequest::Seek(..) => "POST /seek",
            DebugRequest::Camera(..) => "POST /camera",
            DebugRequest::Pick(..) => "POST /pick",
            DebugRequest::Surface(..) => "POST /surface",
            DebugRequest::Visitor(..) => "POST /visitor",
            DebugRequest::Preview(..) => "POST /preview",
            DebugRequest::DisplayRefreshRate(..) => "POST /display-refresh-rate",
            DebugRequest::NetOutbound(..) => "GET /net/outbound",
            DebugRequest::NetDeliver(..) => "POST /net/deliver",
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use crate::{Key, TrackingPose};
    use serde_json::{json, Value};

    use super::*;

    /// The role a project push declares round-trips through its query string,
    /// and — the point of encoding it at all — the two forms stay DISTINCT
    /// while an absent declaration stays distinguishable from the plain
    /// contract's explicit one.
    #[test]
    fn a_pushed_entry_role_round_trips_through_the_query_string() {
        use crate::functor_lang_producer::EntryRole;
        for role in [
            EntryRole::Module("Server".to_string()),
            EntryRole::Prefix("server".to_string()),
            EntryRole::Prefix(String::new()),
        ] {
            let query = encode_entry_role_query(&role);
            assert_eq!(
                parse_entry_role_query(query.trim_start_matches('?')),
                Ok(Some(role.clone())),
                "{query}"
            );
        }
        // Declaring nothing is NOT declaring the plain contract: a runtime
        // that hears nothing keeps the role it is already running.
        assert_eq!(parse_entry_role_query(""), Ok(None));
        assert_eq!(
            parse_entry_role_query("prefix="),
            Ok(Some(EntryRole::Prefix(String::new())))
        );
    }

    /// `/load-project`'s host session and name split off the role query; a
    /// bad folder, a folder without a session or a bad name is refused.
    #[test]
    fn a_load_declares_its_host_session_and_name_beside_the_role() {
        let session = |id, entry_dir: &str| {
            Some(ProjectSession {
                id,
                entry_dir: entry_dir.to_string(),
            })
        };
        assert_eq!(
            take_load_host("prefix=&session=7&dir=src"),
            Ok((
                LoadHost {
                    staged: false,
                    session: session(7, "src/"),
                    name: None
                },
                "prefix=".to_string()
            ))
        );
        assert_eq!(
            take_load_host("session=7&dir="),
            Ok((
                LoadHost {
                    staged: false,
                    session: session(7, ""),
                    name: None
                },
                String::new()
            ))
        );
        assert_eq!(
            take_load_host("session=7&dir=my%20src/v%C3%A9")
                .map(|(host, _)| host.session.unwrap().entry_dir),
            Ok("my src/vé/".to_string())
        );
        assert_eq!(
            take_load_host("module=Server"),
            Ok((LoadHost::default(), "module=Server".to_string()))
        );
        let named = format!("module=Server&name={}", percent_encode("my game & co/vé"));
        assert_eq!(
            take_load_host(&named),
            Ok((
                LoadHost {
                    staged: false,
                    session: None,
                    name: Some("my game & co/vé".to_string())
                },
                "module=Server".to_string()
            ))
        );
        let long = format!("name={}", "n".repeat(MAX_PROJECT_NAME_BYTES + 1));
        for bad in [
            "session=x",
            "session=1&dir=../up",
            "dir=src",
            "session=1&session=2",
            "session=1&dir=a%2",
            "session=1&dir=%2E%2E",
            "name=a&name=b",
            "name=a%0Ab",
            long.as_str(),
        ] {
            assert!(take_load_host(bad).is_err(), "{bad}");
        }
    }

    /// Each reply status survives the envelope; malformed ones don't decode.
    #[test]
    fn project_file_replies_round_trip() {
        for status in [
            ProjectFileStatus::Bytes {
                version: "12:34".to_string(),
                bytes: vec![1, 2, 3],
            },
            ProjectFileStatus::Current {
                version: "12:34".to_string(),
            },
            ProjectFileStatus::Missing {
                message: "ss2/ isn't mapped".to_string(),
            },
        ] {
            let reply = ProjectFileReply {
                session: 9,
                path: "ss2/mesh/a.bin".to_string(),
                status,
            };
            assert_eq!(
                decode_project_file_reply(encode_project_file_reply(&reply)),
                Ok(reply)
            );
        }
        let mut bad = encode_project_file_reply(&ProjectFileReply {
            session: 9,
            path: "../up.bin".to_string(),
            status: ProjectFileStatus::Missing {
                message: String::new(),
            },
        });
        assert!(decode_project_file_reply(bad.clone()).is_err());
        bad.truncate(6);
        assert!(decode_project_file_reply(bad).is_err());
        assert!(decode_project_file_reply(vec![0, 0]).is_err());
    }

    /// A role that cannot be honored exactly must be REFUSED, never coerced:
    /// silently booting the wrong contract is the failure this whole query
    /// exists to prevent.
    #[test]
    fn a_malformed_pushed_role_is_refused_rather_than_coerced() {
        assert!(parse_entry_role_query("module=Server&prefix=server").is_err());
        assert!(parse_entry_role_query("module=My%20Server").is_err());
        assert!(parse_entry_role_query("prefix=a.b").is_err());
        assert!(parse_entry_role_query("module=A&module=B").is_err());
        assert!(parse_entry_role_query(&format!("module={}", "A".repeat(200))).is_err());
        // The SAME rules the other role carriers apply: a module names a
        // Capitalized block, a prefix is an identifier. A name one seam
        // accepts and another refuses is how a role boots the wrong contract.
        assert!(parse_entry_role_query("module=server").is_err());
        assert!(parse_entry_role_query("prefix=9server").is_err());
        // A typo'd key is refused too — treating it as "declared nothing"
        // would silently keep the previous contract with a 200.
        assert!(parse_entry_role_query("moduel=Client").is_err());
        // The SAME rules the other role carriers apply: a module names a
        // Capitalized block, a prefix is an identifier. A name one seam
        // accepts and another refuses is how a role boots the wrong contract.
        assert!(parse_entry_role_query("module=server").is_err());
        assert!(parse_entry_role_query("prefix=9server").is_err());
        // A typo'd key is refused too — treating it as "declared nothing"
        // would silently keep the previous contract with a 200.
        assert!(parse_entry_role_query("moduel=Client").is_err());
        // Both declared but only one non-empty is unambiguous, not a conflict.
        assert_eq!(
            parse_entry_role_query("module=Server&prefix="),
            Ok(Some(crate::functor_lang_producer::EntryRole::Module(
                "Server".to_string()
            )))
        );
    }

    #[test]
    fn runtime_state_json_preserves_desktop_shape_and_reports_views() {
        let state = RuntimeState {
            frame: 42,
            rendered_frames: 57,
            tts: 1.5,
            pending_steps: 3,
            model_revision: 17,
            pending_net: 2,
            http: Default::default(),
            reload: Default::default(),
            errors: None,
            clock: ClockState {
                paused: true,
                paused_by: Some(PausedBy::Agent),
                recorded: Some(RecordedFrames {
                    oldest: 3,
                    newest: 42,
                }),
                generation: 2,
                program_revision: 1,
            },
            viewport: RuntimeViewport::new(1920, 1080),
            views: vec![RuntimeView::new("main", 1920, 1080)],
            model: json!({ "label": "hello" }),
            model_debug: "Model {\n  label: \"hello\"\n}".into(),
            sim_thread: None,
            pointer: None,
            input: InputSnapshot {
                held_keys: vec![Key::W, Key::Up],
                mouse: crate::MouseSnapshot {
                    x: 10,
                    y: 20,
                    surface_width: 960,
                    surface_height: 540,
                    ..Default::default()
                },
                xr: None,
                ..InputSnapshot::default()
            },
            display_refresh_rate: None,
            instance_uploads: crate::gpu_counters::InstanceUploads {
                count: 1,
                bytes: 52,
            },
            config: None,
            settings: Some(crate::runtime_settings::GameSettings {
                xr: crate::runtime_settings::XrSettings {
                    foveation: Some(crate::runtime_settings::FoveationLevel::Medium),
                    ..Default::default()
                },
            }),
            terrain: crate::gpu_counters::TerrainDraws {
                patches: 2,
                vertices: 8962,
            },
            passthrough: Some(crate::runtime_settings::PassthroughState {
                mode: crate::runtime_settings::PassthroughMode::Composited,
                warning: None,
                camera: None,
            }),
            battery: None,
            skinned: crate::gpu_counters::SkinnedWork {
                draws: 8,
                pose_evals: 4,
            },
            cull: crate::gpu_counters::CullCounts {
                tested: 12,
                culled: 9,
            },
            cells: crate::gpu_counters::CellsCounts {
                walks: 2,
                visible: 5,
                hidden: 3,
                graphs: vec![crate::gpu_counters::CellsWalk {
                    visible: 2,
                    portals: 3,
                    cut: 1,
                    outside: true,
                    everything: false,
                }],
            },
            stages: Some(StageTimings {
                frames: 300,
                sim_ms: 1.5,
                render_ms: 2.25,
                sim_wait_ms: 0.0,
                frame_ms: 11.25,
            }),
            build: Some("pr | 0123abc".into()),
            xr: Some(crate::runtime_settings::XrState {
                depth: crate::runtime_settings::EnvironmentDepthState {
                    mode: crate::runtime_settings::EnvironmentDepthMode::Emulated,
                    width: 1920,
                    height: 1080,
                    frames: 5,
                    warning: None,
                },
                mesh: crate::runtime_settings::FusedMeshState {
                    chunks: 2,
                    triangles: 64,
                    fused_frames: 3,
                    voxel_m: 0.5,
                    colliders: 2,
                    floor_m: None,
                },
                stream: None,
            }),
            audio: Some(crate::audio::AudioCounts {
                played: 2,
                dropped: 1,
                recent: vec!["door.wav".into()],
            }),
            load_status: Some(vec!["LOADING ASSETS".into(), "2 of 6".into()]),
            haptics: Some(crate::haptics::HapticCounts {
                sent: 1,
                dropped: 0,
                recent: vec![crate::haptics::HapticRecord {
                    hand: crate::haptics::Hand::Right,
                    amplitude: 0.5,
                    seconds: 0.25,
                    frame: 9,
                }],
            }),
            frame_stats: None,
            link: None,
            mirror: None,
            invariant: Some(InvariantViolation {
                frame: 40,
                recorded: true,
                message: "`invariant` failed — model: { hp: -1 }".into(),
                gif: None,
            }),
            pointing_at: Some("panel:tasks".into()),
        };

        let actual: Value = serde_json::from_str(&state.to_json()).unwrap();
        assert_eq!(
            actual,
            json!({
                "frame": 42,
                "rendered_frames": 57,
                "tts": 1.5,
                "pending_steps": 3,
                "model_revision": 17,
                "pending_net": 2,
                "http": { "pending": 0, "completed": 0, "failed": 0 },
                "reload": { "in_progress": false },
                "clock": {
                    "paused": true,
                    "paused_by": "agent",
                    "recorded": { "oldest": 3, "newest": 42 },
                    "generation": 2,
                    "program_revision": 1
                },
                "viewport": { "width": 1920, "height": 1080 },
                "views": [{
                    "name": "main",
                    "viewport": { "width": 1920, "height": 1080 }
                }],
                "model": { "label": "hello" },
                "model_debug": "Model {\n  label: \"hello\"\n}",
                "input": {
                    "held_keys": ["W", "Up"],
                    "pressed_keys": [],
                    "released_keys": [],
                    "mouse": {
                        "x": 10,
                        "y": 20,
                        "surface_width": 960,
                        "surface_height": 540,
                        "buttons": { "left": false, "right": false, "middle": false },
                        "pressed": { "left": false, "right": false, "middle": false },
                        "released": { "left": false, "right": false, "middle": false }
                    }
                },
                "instance_uploads": { "count": 1, "bytes": 52 },
                "settings": { "xr": { "foveation": "medium" } },
                "terrain": { "patches": 2, "vertices": 8962 },
                "passthrough": { "mode": "composited" },
                "skinned": { "draws": 8, "pose_evals": 4 },
                "cull": { "tested": 12, "culled": 9 },
                "cells": {
                    "walks": 2, "visible": 5, "hidden": 3,
                    "graphs": [{ "visible": 2, "portals": 3, "cut": 1, "outside": true, "everything": false }]
                },
                "stages": { "frames": 300, "sim_ms": 1.5, "render_ms": 2.25, "sim_wait_ms": 0.0, "frame_ms": 11.25 },
                "build": "pr | 0123abc",
                "xr": {
                    "depth": { "mode": "emulated", "width": 1920, "height": 1080, "frames": 5 },
                    "mesh": {
                        "chunks": 2, "triangles": 64, "fused_frames": 3, "voxel_m": 0.5,
                        "colliders": 2
                    }
                },
                "audio": { "played": 2, "dropped": 1, "recent": ["door.wav"] },
                "load_status": ["LOADING ASSETS", "2 of 6"],
                "haptics": {
                    "sent": 1, "dropped": 0,
                    "recent": [{ "hand": "right", "amplitude": 0.5, "seconds": 0.25, "frame": 9 }]
                },
                "invariant": { "frame": 40, "recorded": true, "message": "`invariant` failed — model: { hp: -1 }" },
                "pointing_at": "panel:tasks"
            })
        );
        assert_eq!(actual["input"]["mouse"]["surface_width"], 960);
        assert_eq!(actual["input"]["mouse"]["surface_height"], 540);
        assert_ne!(
            actual["input"]["mouse"]["surface_width"],
            actual["viewport"]["width"],
            "the logical pointer surface must remain distinct from the framebuffer viewport"
        );
    }

    #[test]
    fn battery_from_android_converts_units_and_drops_unsupported() {
        let raw = AndroidBatteryRaw {
            capacity: 42,
            current_now_ua: -1_234_567,
            current_avg_ua: i32::MIN,
            charge_counter_uah: 2_100_000,
            level: 41,
            scale: 100,
            status: 2,
            plugged: 2,
            voltage_mv: 3_912,
            temperature_dc: 287,
        };
        let state = BatteryState::from_android(raw, 1_000);
        assert_eq!(
            serde_json::to_value(&state).unwrap(),
            json!({
                "level_pct": 42,
                "status": "charging",
                "plugged": true,
                "current_now_ma": -1234,
                "current_avg_ma": null,
                "charge_uah": 2_100_000,
                "voltage_mv": 3_912,
                "temp_c": 28.7,
                "sampled_ms": 1_000
            })
        );

        // No CAPACITY property: fall back to the intent's level/scale.
        let fallback = BatteryState::from_android(
            AndroidBatteryRaw {
                capacity: i32::MIN,
                level: 3,
                scale: 4,
                status: 9,
                plugged: 0,
                ..raw
            },
            0,
        );
        assert_eq!(fallback.level_pct, Some(75));
        assert_eq!(fallback.status, "unknown");
        assert!(!fallback.plugged);
    }

    #[test]
    fn project_asset_binary_round_trips_nested_paths_and_bytes() {
        let body = encode_project_asset("models/ship.glb", &[0, 1, 2, 255]).unwrap();
        assert_eq!(
            decode_project_asset(body).unwrap(),
            ProjectAsset {
                path: "models/ship.glb".into(),
                bytes: vec![0, 1, 2, 255],
            }
        );
    }

    #[test]
    fn project_asset_paths_reject_escaping_or_ambiguous_names() {
        for path in [
            "",
            "/ship.glb",
            "../ship.glb",
            "models/../ship.glb",
            "models//ship.glb",
            "models\\ship.glb",
            "https://example.com/ship.glb",
        ] {
            assert!(
                validate_project_asset_path(path).is_err(),
                "should reject {path:?}"
            );
        }
        assert!(validate_project_asset_path("models/ship.glb").is_ok());
    }

    #[test]
    fn camera_commands_decode_and_reject_unknown_fields() {
        let set = |body: &str| serde_json::from_str::<CameraCommand>(body);
        assert_eq!(
            set(r#"{"type":"set","eye":[0,2,-3],"target":[0,1,0],"fov":60}"#).unwrap(),
            CameraCommand::Set {
                eye: [0.0, 2.0, -3.0],
                target: [0.0, 1.0, 0.0],
                fov: Some(60.0),
            }
        );
        assert_eq!(
            set(r#"{"type":"set","eye":[0,2,-3],"target":[0,1,0]}"#).unwrap(),
            CameraCommand::Set {
                eye: [0.0, 2.0, -3.0],
                target: [0.0, 1.0, 0.0],
                fov: None,
            }
        );
        assert_eq!(set(r#"{"type":"attach"}"#).unwrap(), CameraCommand::Attach);
        assert!(set(r#"{"type":"set","eye":[0,2,-3],"target":[0,1,0],"fov_deg":60}"#).is_err());
    }

    #[test]
    fn mouse_move_accepts_fractional_coordinates() {
        for (body, x, y) in [
            (r#"{"type":"mouse_move","x":10,"y":20}"#, 10, 20),
            (r#"{"type":"mouse_move","x":244.5,"y":177.4}"#, 245, 177),
            (r#"{"type":"mouse_move","x":-0.6,"y":0}"#, -1, 0),
        ] {
            assert_eq!(
                serde_json::from_str::<InputCommand>(body).unwrap(),
                InputCommand::MouseMove { x, y }
            );
        }
        assert!(serde_json::from_str::<InputCommand>(
            r#"{"type":"mouse_move","x":1e12,"y":0}"#
        )
        .is_err());
    }

    #[test]
    fn command_decoding_matches_the_existing_wire_shapes() {
        assert_eq!(
            serde_json::from_str::<InputCommand>(r#"{"type":"key","key":"w","down":true}"#)
                .unwrap(),
            InputCommand::Key {
                key: "w".into(),
                down: true
            }
        );
        assert_eq!(
            serde_json::from_str::<InputCommand>(
                r#"{"type":"ui_event","slot":3,"kind":{"SliderChanged":0.5}}"#
            )
            .unwrap(),
            InputCommand::UiEvent {
                slot: 3,
                kind: UiEventKind::SliderChanged(0.5)
            }
        );
        assert_eq!(
            serde_json::from_str::<InputCommand>(
                r#"{"type":"mouse_button","button":"left","down":true}"#
            )
            .unwrap(),
            InputCommand::MouseButton {
                button: "left".into(),
                down: true
            }
        );
        assert_eq!(
            serde_json::from_str::<TimeCommand>(r#"{"type":"advance","dts":0.016}"#).unwrap(),
            TimeCommand::Advance {
                dts: 0.016,
                frames: 1
            },
            "an advance with no `frames` is still exactly one step"
        );
        assert_eq!(
            serde_json::from_str::<TimeCommand>(r#"{"type":"advance","dts":0.016,"frames":120}"#)
                .unwrap(),
            TimeCommand::Advance {
                dts: 0.016,
                frames: 120
            }
        );
        assert_eq!(
            serde_json::from_str::<TimeCommand>(r#"{"type":"cancel"}"#).unwrap(),
            TimeCommand::Cancel
        );
        // A clock nobody is recorded as pausing reports no cause; one from a
        // runtime before it reads as none.
        let clock = serde_json::to_value(ClockState::default()).unwrap();
        assert_eq!(
            clock,
            json!({ "paused": false, "generation": 0, "program_revision": 0 })
        );
        assert_eq!(
            serde_json::from_value::<ClockState>(clock).unwrap(),
            ClockState::default()
        );
        // `/time`'s body is the command, with or without who sends it.
        let request = |json: &str| serde_json::from_str::<TimeRequest>(json).unwrap();
        assert_eq!(
            request(r#"{"type":"advance","dts":0.016,"frames":2,"by":"agent"}"#),
            TimeRequest {
                command: TimeCommand::Advance {
                    dts: 0.016,
                    frames: 2
                },
                by: Some(PausedBy::Agent),
                input: vec![],
            }
        );
        assert_eq!(
            request(r#"{"type":"advance","dts":0.016,"input":[{"type":"key","key":"W","down":true}]}"#).input,
            [InputCommand::Key {
                key: "W".into(),
                down: true
            }]
        );
        assert_eq!(
            request(r#"{"by":"user","type":"cancel"}"#),
            TimeRequest {
                command: TimeCommand::Cancel,
                by: Some(PausedBy::User),
                input: vec![],
            }
        );
        assert_eq!(
            request(r#"{"type":"set","tts":2}"#),
            TimeRequest {
                command: TimeCommand::Set { tts: 2.0 },
                by: None,
                input: vec![],
            }
        );
        assert!(serde_json::from_str::<TimeRequest>(r#"{"type":"resume","by":"robot"}"#).is_err());
        // A runtime before `by` parses the bare command and ignores it.
        for (json, command) in [
            (r#"{"type":"resume","by":"user"}"#, TimeCommand::Resume),
            (r#"{"type":"set","tts":2,"by":"agent"}"#, TimeCommand::Set { tts: 2.0 }),
        ] {
            assert_eq!(serde_json::from_str::<TimeCommand>(json).unwrap(), command);
        }
        assert_eq!(
            serde_json::from_str::<RewindCommand>(r#"{"frame":42}"#).unwrap(),
            RewindCommand { frame: 42 }
        );
    }

    #[test]
    fn an_xr_command_decodes_a_whole_sample_and_defaults_what_it_omits() {
        let command = serde_json::from_str::<InputCommand>(
            r#"{"type":"xr",
                "head": { "position": [0.0, 0.1, 0.0] },
                "left": { "active": true,
                          "grip": { "position": [-0.3, -0.1, -0.6],
                                    "orientation": [0.0, 0.38, 0.0, 0.92] } },
                "right": { "active": true,
                           "grip": { "position": [-0.05, -0.05, 0.12] },
                           "trigger": 1.0 }}"#,
        )
        .expect("xr command decodes");
        let InputCommand::Xr(sample) = command else {
            panic!("expected an xr command");
        };

        // An omitted `orientation` is IDENTITY, not an all-zero quaternion
        // (which is not a rotation at all).
        assert_eq!(
            sample.head,
            Some(TrackingPose::new([0.0, 0.1, 0.0], [0.0, 0.0, 0.0, 1.0]))
        );
        assert_eq!(
            sample.left.grip,
            Some(TrackingPose::new([-0.3, -0.1, -0.6], [0.0, 0.38, 0.0, 0.92]))
        );
        // Omitted controller fields take their defaults: no `aim` pose, and the
        // left hand's trigger is released even though the right hand's is held.
        assert_eq!(sample.left.aim, None);
        assert_eq!(sample.left.trigger, 0.0);
        assert_eq!(sample.right.trigger, 1.0);
        assert_eq!(sample.right.thumbstick, [0.0, 0.0]);
        assert!(!sample.right.primary_pressed);

        // The minimal body is a fully-default sample: both hands inactive,
        // no head pose — i.e. "XR present, nothing tracked".
        let bare = serde_json::from_str::<InputCommand>(r#"{"type":"xr"}"#).unwrap();
        assert_eq!(bare, InputCommand::Xr(Box::default()));
    }

    /// Every field of an `xr` body is optional, so WITHOUT `deny_unknown_fields`
    /// a typo is not a no-op — it is worse: the command still succeeds and
    /// installs an all-default sample, flipping the game from "no XR device" to
    /// "XR present, nothing tracked" and pinning it there. For a driver an agent
    /// writes blind, that silent success is the expensive failure, so a
    /// misspelling must be a 400 like every other malformed command.
    #[test]
    fn a_misspelled_xr_field_is_rejected_rather_than_silently_defaulted() {
        for body in [
            r#"{"type":"xr","lft":{"active":true}}"#,          // misspelled hand
            r#"{"type":"xr","right":{"triger":1.0}}"#,         // misspelled control
            r#"{"type":"xr","right":{"grip":{"pos":[0.0,0.0,0.0]}}}"#, // misspelled pose field
        ] {
            let err = serde_json::from_str::<InputCommand>(body)
                .expect_err(&format!("{body} must be rejected"));
            assert!(
                err.to_string().contains("unknown field"),
                "{body} rejected for the wrong reason: {err}"
            );
        }

        // The tag itself must NOT count as an unknown field: `Xr` is an
        // internally-tagged NEWTYPE variant, so `type` travels in the same map
        // as the sample's own fields and a naive `deny_unknown_fields` would
        // reject every valid body.
        serde_json::from_str::<InputCommand>(r#"{"type":"xr","right":{"trigger":1.0}}"#)
            .expect("a well-formed body still decodes");
    }

    /// The gamepad command follows the `xr` contract: a partial body defaults
    /// what it omits, a misspelled field is a 400 (same silent-success trap —
    /// an all-default sample would flip a game from "no pad" to "pad present,
    /// nothing held" and pin it there), and the minimal body is a fully
    /// default sample.
    #[test]
    fn a_gamepad_command_decodes_partially_and_rejects_typos() {
        let command = serde_json::from_str::<InputCommand>(
            r#"{"type":"gamepad",
                "left_stick": [-0.5, 1.0],
                "right_trigger": 0.25,
                "south": true,
                "dpad_left": true}"#,
        )
        .expect("gamepad command decodes");
        let InputCommand::Gamepad(sample) = command else {
            panic!("expected a gamepad command");
        };
        assert_eq!(sample.left_stick, [-0.5, 1.0]);
        assert_eq!(sample.right_trigger, 0.25);
        assert!(sample.south);
        assert!(sample.dpad_left);
        // Omitted controls take their defaults.
        assert_eq!(sample.right_stick, [0.0, 0.0]);
        assert_eq!(sample.left_trigger, 0.0);
        assert!(!sample.east);
        assert!(!sample.select);

        let bare = serde_json::from_str::<InputCommand>(r#"{"type":"gamepad"}"#).unwrap();
        assert_eq!(bare, InputCommand::Gamepad(GamepadSnapshot::default()));

        assert_eq!(
            serde_json::from_str::<InputCommand>(r#"{"type":"gamepad_clear"}"#).unwrap(),
            InputCommand::GamepadClear
        );

        for body in [
            r#"{"type":"gamepad","lstick":[0.0,0.0]}"#, // misspelled stick
            r#"{"type":"gamepad","suoth":true}"#,       // misspelled button
        ] {
            let err = serde_json::from_str::<InputCommand>(body)
                .expect_err(&format!("{body} must be rejected"));
            assert!(
                err.to_string().contains("unknown field"),
                "{body} rejected for the wrong reason: {err}"
            );
        }
    }

    #[test]
    fn a_touch_command_decodes_each_phase_and_rejects_unknown_ones() {
        for (phase, expected) in [
            ("begin", TouchPhase::Begin),
            ("move", TouchPhase::Move),
            ("end", TouchPhase::End),
            ("cancel", TouchPhase::Cancel),
        ] {
            let body = format!(r#"{{"type":"touch","phase":"{phase}","id":2,"x":10.5,"y":20}}"#);
            assert_eq!(
                serde_json::from_str::<InputCommand>(&body).unwrap(),
                InputCommand::Touch {
                    phase: expected,
                    id: 2,
                    x: 10.5,
                    y: 20.0
                }
            );
        }
        // An unknown phase is a 400, like every malformed command.
        assert!(
            serde_json::from_str::<InputCommand>(
                r#"{"type":"touch","phase":"start","id":0,"x":0,"y":0}"#
            )
            .is_err()
        );
    }

    #[test]
    fn a_pick_is_a_point_or_a_hand() {
        let pick = |json: &str| serde_json::from_str::<PickCommand>(json);
        assert_eq!(
            pick(r#"{"x":0.5,"y":0.25}"#).unwrap(),
            PickCommand::Point(PickPoint { x: 0.5, y: 0.25, source: false })
        );
        // As an older runtime reads it.
        let point = PickPoint { x: 0.5, y: 0.25, source: false };
        assert_eq!(serde_json::to_string(&point).unwrap(), r#"{"x":0.5,"y":0.25}"#);
        assert_eq!(
            pick(r#"{"hand":"left"}"#).unwrap(),
            PickCommand::Hand(PickHand {
                hand: crate::haptics::Hand::Left
            })
        );
        for bad in [r#"{"x":0.5}"#, r#"{"hand":"up"}"#, r#"{"hand":"left","x":0,"y":0}"#] {
            assert!(pick(bad).unwrap_err().to_string().contains("hand"), "{bad}");
        }
    }

    #[test]
    fn routes_are_unique_complete_and_drive_discovery() {
        let labels: BTreeSet<_> = DEBUG_ROUTES.iter().map(|route| route.label()).collect();
        assert_eq!(labels.len(), DEBUG_ROUTES.len(), "duplicate method/path");

        let expected: BTreeSet<_> = [
            "GET /",
            "POST /capture",
            "GET /stream",
            "GET /state",
            "GET /frames",
            "GET /spikes",
            "POST /profile",
            "GET /input-log",
            "GET /scene",
            "GET /scene/summary",
            "GET /mirror",
            "GET /trace",
            "GET /trace/summary",
            "GET /ui",
            "GET /physics",
            "GET /project",
            "POST /input",
            "POST /time",
            "POST /reload-source",
            "POST /reload-project",
            "POST /load-project",
            "POST /reset",
            "POST /reload-asset",
            "GET /project-files",
            "POST /project-files",
            "POST /push-manifest",
            "POST /clear-push-cache",
            "POST /sync-assets",
            "POST /rewind",
            "POST /seek",
            "POST /preview",
            "POST /camera",
            "POST /pick",
            "POST /surface",
            "POST /visitor",
            "POST /display-refresh-rate",
            "GET /net/outbound",
            "POST /net/deliver",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        assert_eq!(labels, expected);

        let discovery: Value = serde_json::from_str(&discovery_json()).unwrap();
        let endpoints = discovery["endpoints"].as_object().unwrap();
        assert_eq!(endpoints.len(), DEBUG_ROUTES.len());
        for route in DEBUG_ROUTES {
            assert_eq!(
                endpoints[&route.label()],
                Value::String(route.description.into())
            );
        }
    }

    #[test]
    fn stage_window_reports_means_once_full() {
        let mut window = StageWindow::default();
        for _ in 0..StageWindow::FRAMES - 1 {
            window.sim_ns += 2_000_000;
            window.render_ns += 3_000_000;
            window.frame_ns += 11_000_000;
            assert_eq!(window.end_frame(), None);
        }
        window.sim_ns += 2_000_000;
        window.render_ns += 3_000_000;
        window.frame_ns += 11_000_000;
        window.wait_ns += 300_000;
        let timings = window.end_frame().expect("a full window reports");
        assert_eq!(timings.frames, StageWindow::FRAMES);
        assert!((timings.sim_ms - 2.0).abs() < 1e-9);
        assert!((timings.render_ms - 3.0).abs() < 1e-9);
        assert!((timings.sim_wait_ms - 0.001).abs() < 1e-9);
        assert!((timings.frame_ms - 11.0).abs() < 1e-9);
        assert_eq!(window.frames, 0, "the next window starts empty");
    }

    #[test]
    fn discovery_reports_the_protocol_identity_and_version() {
        let discovery: Value = serde_json::from_str(&discovery_json()).unwrap();
        assert_eq!(discovery["service"], DEBUG_PROTOCOL_SERVICE);
        assert_eq!(discovery["protocol_version"], DEBUG_PROTOCOL_VERSION);
    }

    /// The v10 fields are ADDITIVE: a pre-v10 payload (which carries neither)
    /// still deserializes, reading `0` for both. That is exactly why a client
    /// waiting on either must gate on `protocol_version` first — a constant
    /// zero from an old runtime is indistinguishable from real quiescence.
    #[test]
    fn a_pre_v10_state_payload_still_decodes_with_zeroed_v10_fields() {
        let state: RuntimeState = serde_json::from_value(json!({
            "frame": 7,
            "tts": 0.5,
            "pending_steps": 0,
            "viewport": { "width": 8, "height": 8 },
            "views": [],
            "model": null,
            "model_debug": "",
            "input": serde_json::to_value(InputSnapshot::default()).unwrap(),
        }))
        .expect("a pre-v10 /state payload decodes");
        assert_eq!(state.model_revision, 0);
        assert_eq!(state.pending_net, 0);
        // Likewise v29's `rendered_frames`.
        assert_eq!(state.rendered_frames, 0);
    }
}
