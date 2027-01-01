# Debug runtime

An HTTP control server shared by the desktop and Quest runtimes that lets
an external client — a script, a test, or an LLM — **observe** and **drive** a running
game without a GPU window of its own. It is the runtime arm of Functor's LLM-native
goal: capture frames, query state, control the frame clock, and inject input over a
localhost socket.

On desktop, **`functor develop` starts it by default** on the well-known localhost
port **8077** — so a script or agent can attach to a live develop session without
being told a port:

```sh
./target/debug/functor -d examples/hello develop native
curl -s localhost:8077/ | jq
```

`run` stays opt-in: pass `--debug-port <PORT>` there (or on `develop`, to choose a
different port).

```sh
# the CLI runs the game in-process and interprets the .fun
./target/debug/functor -d examples/hello run native --debug-port 8077
```

If 8077 is already taken — a second `functor develop`, or a stale process —
`develop` logs one line and runs the game **without** a debug server rather than
failing to start; pass `--debug-port <PORT>` for a second session, or `--no-debug`
to skip the listener entirely. An explicit `--debug-port` that can't bind is still
a fatal error (a driver asked for *that* port and is waiting on it).

`--debug-port 0` binds an **OS-assigned free port**; the `[debug-server]
listening on http://…` stderr line always reports the ACTUAL bound port, so
automation parses it instead of assuming the requested one. This is the TS
SDK `launch()` default — parallel sessions can't collide, and the actual port
is on `runner.port`. Hard-code a port only when something external must find
the server at a known address (e.g. `adb forward` on device, or the VS Code
inspector, whose default is 8077 — point it at its own port while a `develop`
session is up).

The server binds **localhost by default** (`127.0.0.1:<PORT>`); `--debug-bind 0.0.0.0`
exposes it to the LAN for remote develop (see `POST /reload-source`) — there is no auth,
so bind wide only on networks where arbitrary game-code pushes are acceptable. That is
why only the *localhost* bind is on by default under `develop`: reaching it already
requires code execution on the machine. A bind is never widened implicitly —
`develop --debug-bind …` starts no server unless `--debug-port` is given too. HTTP
handlers never touch GL; each request is handed to the render loop and fulfilled once
per frame.

On Quest the same protocol is always available on device loopback port 8123.
Forward it over USB, then use the same `curl` or SDK calls:

```sh
adb forward tcp:8123 tcp:8123
curl -s localhost:8123/ | jq
```

The wire surface is intentionally isomorphic. Target differences appear as data:
desktop `/state.views` contains one `main` view, while Quest contains `left` and
`right`; Quest `/capture` is a side-by-side PNG of those two raw eye buffers.
The server answers browser CORS/private-network preflights for a **locally served**
sandbox. Browser origins are accepted only when their host is exactly `localhost`,
`127.0.0.1`, or `[::1]`; hosted sites are rejected so they cannot drive the
unauthenticated developer control port. Close the adb forward and desktop runner
when they are not in use.

The sandbox exposes this as its **device** panel: enter
the runtime URL, choose **push + go live**, and subsequent source edits preserve
the remote model. The sandbox uploads the selected example's declared local
assets before source and finalizes asset deletion only after source is accepted
(your own game there has none). The panel polls `/state` and
displays `/capture`. When
linking Quest on its forwarded `8123`, serve the site on a different loopback
port (for example `npm run site:serve -- --port 8124`). Chromium may show its
one-time local-network-access prompt on the first connection.

## Headless mode

Add `--headless` to run with **no GL window** — the game loop and debug server run
without GLFW/OpenGL, so no display (or GPU) is needed. Ideal for CI, scripted runs,
and LLM-driven control:

```sh
./target/debug/functor -d examples/hello run native --debug-port 8077 --headless
```

`/`, `/state`, `/scene`, `/input`, and `/time` all work (the game's `draw`
produces a pure `Frame`, so `/scene` is real data with no rendering). This is the
runtime expression of the LLM-native principle: drive and observe a game with no
GPU window. Limitations vs. windowed:

- `/capture` and `/stream` are unavailable (no pixels to read back) and return `503`.
- Audio isn't played, and `Audio.playThen` completion messages are **not**
  delivered — don't gate game logic on audio completion when running headless.
- `--capture-frame` is rejected (it needs GL).

## Hidden window mode

If you need **pixels** but not a window, add `--hidden` instead: the GL window is
created but never shown, never takes focus, and never captures the cursor, so a
run doesn't steal input from whoever is at the machine. A hidden window keeps a
valid GL context and framebuffer, so rendering, `/capture`, and `--capture-frame`
work unchanged. Audio is silent — no device is opened — unless `--audio` is
given, but one-shots still count as played and `Effect.playThen` completes after the sound's length. `--capture-frame` implies `--hidden` — a scripted
screenshot run has no reason to grab your mouse. A hidden live session paces
itself to 60 Hz, whatever the display's rate (or to `--display-hz`, so that
simulated rate also runs in real time); `--fixed-time` and `--input-script` runs keep a fixed
16 ms sleep per frame, and `--capture-frame` runs do not sleep.

**A paused hidden session renders only when its picture can change.** While
nothing can change it, the last frame waits and answers what arrives — `/state`,
`/capture`, `/stream` and the other reads — without rendering again. A request
that can change it (a step, seek, resume, `/input`, `/camera`, `/surface`, `/visitor`, `/preview`, a
push), `/pick`, and anything else that can (a saved project or asset file, a network or
audio event, a load or the extrapolation's fade still running) renders the
next frame. Project files and network and audio events are checked every
50 ms and before answering a request; asset files and window events every
250 ms. A webview, the
timeline, a fusing room or head tracking keeps the usual 60 Hz.

```sh
./target/debug/functor -d examples/hello run native --debug-port 8077 --hidden
```

## Endpoints

`GET /` returns this list as JSON (discoverability).

### Launch identity (protocol v74)

A launcher can set `FUNCTOR_DEBUG_LAUNCH_ID` to a fresh UUID for each child.
Verify that `GET /` at the reported address returns that `launch_id` before
sending commands. Use the address directly and refuse redirects.

Prefix every subsequent path with `/launch/<id>`, as in
`GET /launch/<id>/state`. A v74 runtime with a different or missing ID rejects
the request before dispatch with 409. Older runtimes reject the unknown path.
An unfinished upload can lose the response when the server stops draining it.
Stop the stale session and launch again. The ID is public. Clients attaching by
address can still use unscoped paths.

### Routes

| Method & path | Purpose |
| --- | --- |
| `POST /capture` | PNG (`image/png`) of the next rendered frame, or with `?frame=N` of game frame N or later — see [below](#post-captureframen--the-picture-of-a-stepped-frame-protocol-v70). The `X-Functor-Frame` response header names the game frame shown (protocol v70). While the game is failing (`/state.errors.failing`) the picture may be stale under its error card, and the `X-Functor-Step-Error` response header says why |
| `GET /stream` | live JPEG frames on one response until the client closes, for an `<img>` (`multipart/x-mixed-replace`) or `fetch` (`?octet=1`) — see below (protocol v36) |
| `GET /state` | runtime state JSON (`?model=0` leaves `model` null, `model_debug` empty and `pointing_at` out, so a frequent poll never serializes the model or runs a game hook; protocol v37): `frame` (the recorded sim steps behind the state shown — 0 before the first, one more per step, the target after `POST /rewind` or `POST /seek`, which take this number; stays 0 under `--fixed-time`, whose zero-dt ticks record nothing; protocol v28), `clock` (`{paused, paused_by?, recorded?: {oldest, newest}, generation, program_revision}`: whether the clock is pinned, who paused it where the request said (v52), the seekable window numbered as `frame`, the history generation `GET /input-log` reports, and successful hot reloads since load — see [`POST /seek`](#post-seek--scrub-without-branching-protocol-v37); protocol v37), `rendered_frames` (frames the shell rendered and submitted since launch — one per buffer swap on desktop, one per `xrEndFrame` with layers on Quest, 0 in `--headless`; it advances while the clock is paused or pinned, so it is the "is it rendering" check — except in a paused hidden session with nothing to change its picture, which renders nothing until something can (see `--hidden`); protocol v29), `tts`, `model_revision` + `pending_net` (protocol v10 — see below), `http` (`{pending, completed, failed}`: `Effect.httpGet`/`httpPost` requests since launch — `pending` went to the transport and has not reached the game, `completed` came back with any HTTP status, `failed` came back as `Net.Failure`; a `pending` that never falls is a request that never answers; protocol v31), `reload` (`{in_progress, shown?, last?: {ok, ms, rendered_frame, first_step_ok?, filled_fields?}}`: pushed hot reloads; `ok` means the code swapped in, `first_step_ok` whether the program's first step after the swap (and any draw before it) raised no error — omitted until that step has run, for a rejected reload, and once a desktop file-watch reload, a `POST /load-project` or a `POST /reset` replaces the pushed program; `filled_fields` names the fields the kept model lacked, added from the new `init` (`["player.eyeY"]`), omitted when none and once another program replaces the pushed one; protocol v35, `first_step_ok` v55), `errors` (`{count, failing, last: [{entry, at, message, frame, count}]}`: the game's step errors since the program loaded — a reload or load starts over — `failing` when the latest step (its draw included), or anything since (an input hook, an arrival), raised one (after a seek or rewind: when the step shown did, or redrawing it does), and the 5 most recently raised distinct errors in the order first raised (raised at the same place is the same error, with its latest `message`), each with what raised it (`tick`, `draw`, `sampledInput`, a handler, or `effects` for an effect-result `update` or tagger, whose `at` is empty), its `path:line:col`, the `frame` of the step that last raised it, and how often; a failing game keeps showing its last good frame, so check `failing` rather than `stages` or `frame`; while it holds, the shell draws the error that began it over the game (desktop: top centre; Quest: where the load status card sits), and the log prints a repeating error once, then its count every 10 s; a reload that left the model without a field the code now reads fails until [`POST /reset`](#post-reset--start-over-from-init-protocol-v58) starts over from `init`; protocol v55), combined/legacy `viewport`, `views` (`main` on desktop; `left` + `right` on Quest, each with `samples`: the MSAA samples per pixel it renders with — protocol v27), `input` (keyboard/mouse held + pressed/released sets and optional typed device domains), `model` (structured JSON — see below), `model_debug` (Rust `Debug` text), `invariant` (`{frame, recorded, message, gif?}`: the latest settled failure of the game's `invariant` hook — not the first — and its report. `frame` is the frame it was observed in, numbered as `frame` so `POST /seek` takes it: the recorded step it happened during, or the frame shown when no step recorded it (a zero-delta bootstrap, `--fixed-time`, input between steps); a failing `init` names frame 0, the bootstrap, which `POST /seek` can't reach. `recorded` is whether a recorded step observed it: when `false`, frame `frame`'s recording predates the failure, and a seek drops the failing model and this report (protocol v57). `gif` is the path, on the runtime's machine, of a GIF of the last 120 recorded steps up to the failure, held on it and outlined in red, over a caption: the part of `invariant` that was false (the first false operand of its `&&`s) with its values, and the model fields that step changed (no caption in a window too short for it). A full-size PNG of the failing frame, without the caption, is beside it (`.png`). The desktop runtime writes one for each recorded failure of a dev run (not `--headless`, `--capture-frame`, `--fixed-time`, `--input-script` or a replay), the first 20 per run, skipping one that lands while another is being written; a rewind, a reload or a window resize in the first second or so ends the recording without a GIF. It redraws the recording off screen, so neither the window nor `frame` moves; the images show what `draw` returns, not `ui` or `webview` overlays. Omitted until written (protocol v59). That frame's model may hold again, since an input can break the model and the same step's `tick` repair it. The failure pauses the clock with `clock.paused_by: "invariant"`; a clock already pinned (paused, stepping, `--fixed-time`) records it without changing `paused_by`, which can stay `"agent"`. Resuming continues, and a model still broken doesn't pause again. A hot reload keeps it while the new program still defines `invariant` and the report was a failing model, so saving over a still-broken model doesn't pause again; a hook that errored or returned a non-bool, or that the edit deleted, is forgotten, and so is any recorded failure when a reload while scrubbed recomputes the history from `init` (one that input caused since the scrub still settles on resume). When an edit makes the live model fail, the next step reports it once, before it runs, unless the model it starts from passes or its failure was already reported: `` `invariant` failed — model: … (exposed by an edit, not a step) ``. A project load or a `POST /reset` clears it. A branch or rewind before its frame drops it and re-arms, so replaying into the failure pauses again; a rewind out of an invariant pause leaves `paused_by: "invariant"` with no `invariant`. Omitted until one; protocol v56), `pointing_at` (the game's `pointingAt(model)` answer for the model shown, e.g. `"panel:tasks"` — what the user points at, by the game's name for it, cut to 256 bytes; evaluated per request, so it is left out under `?model=0`, omitted without the hook or when it answers `None`, and a failing hook (raising, or answering another type) is kept in `errors` (`entry: "pointingAt"`, `frame` the frame shown) without making `failing` true; a voice capsule carries the same answer; protocol v60), `instance_uploads` (`{count, bytes}`: the last rendered frame's `Scene.instanced` instance-buffer uploads — 0 after the first frame for a retained list; protocol v17), `terrain` (`{patches, vertices}`: the last rendered frame's terrain draws, summed over its eye draws — the terrain vertex budget without a GPU profiler; protocol v19), `sim_thread` (where the game logic runs and its scheduling class, e.g. `"pipelined: user-interactive"`; protocol v16), `pointer` (`captured` when the game's own window would capture the mouse for relative free-look — `"mouseCapture"` on, the cursor policy not `visible`, and the game has a mouse hook — `mouseMove`, `mouseWheel` or `mouseButton` — else `visible`, where moves are absolute; desktop only; protocol v45), `config` / `settings` (the game's launch-time `config` value and its latest `settings(model)`, e.g. `{"xr":{"refresh_rate":90}}` / `{"xr":{"foveation":"high"}}`; each omitted when the game defines none; reported on desktop and Quest; protocol v18), `passthrough` (`{mode, warning?}`: how the shell shows the real world behind `Frame.withPassthrough` frames — `composited` on a headset showing its camera feed, `emulated` on desktop's stand-in room, `paused` by `settings`, `unavailable` with the reason; omitted unless `config` requests `Xr.passthrough`; protocol v20), `skinned` (`{draws, pose_evals}`: the last rendered frame's skinned mesh draw calls and pose evaluations, summed over its shadow and eye passes; protocol v22), `cull` (`{tested, culled}`: the last rendered frame's frustum tests and the draws they skipped, summed over its shadow, render-target and eye passes; a hardware-instanced node counts once; `FUNCTOR_CULL=0` turns culling off), `cells` (`{walks, visible, hidden, graphs}`: the last rendered frame's `Scene.cells` portal walks — one per pass per node, with multiview reporting the union of visible cells, summed crossings and cuts, and flags set if either eye sets them — the cells they reached, the `Scene.inCells` subtrees they hid, and per walk in draw order (the first 256) `{visible, portals, cut, outside, everything}`: cells reached, portal crossings, crossings cut by `Cells.withMinPortal`, whether it started outside every cell, and whether it drew everything), `frame_stats` (`{frames, spikes, spike_threshold_us, stages}`: p50/p99/max µs per stage over the frame ring — see [Frame telemetry](#frame-telemetry-get-frames-and-get-spikes-protocol-v30); omitted before the first frame; protocol v30), `stages` (`{frames, sim_ms, render_ms, sim_wait_ms, frame_ms}`: the shell's mean stage cost and wall time between rendered frames over its last completed 300-frame window; omitted until one completes and in `--headless`; protocol v22), `xr` (`{depth: {mode, width, height, frames, warning?}, mesh: {chunks, triangles, fused_frames, voxel_m, colliders, floor_m?}}`: the environment depth behind `Xr.scene` — `device` when a headset depth image arrived this frame, `waiting` before the first, `emulated` for the desktop/web stand-in room (`Frame.withStandInRoom`) rendered as depth, `unavailable` with the reason; `frames` counts images acquired or stand-in passes rendered; `mesh` is the room fused from that depth (`Frame.withFusedRoom`): chunks with surface, their triangles, depth frames fused, the voxel edge in metres, and — for a `Physics.fusedRoom` body — its `colliders` (chunk meshes plus the floor plane) and `floor_m` (the floor plane's height, absent until the floor is seen); omitted unless `config` requests `Xr.scene`; protocol v25), and on Quest `display_refresh_rate` (`current`/`requested`/`available` Hz; protocol v15, omitted on desktop), `battery` (`{level_pct, status, plugged, current_now_ma, current_avg_ma, charge_uah, voltage_mv, temp_c, sampled_ms}` from Android's `BatteryManager`, sampled at most once per second; a field the device doesn't report is `null`; protocol v21, omitted on desktop), `build` (`pr | <sha7>` for a CI-built APK, `dev` for a local one; protocol v23), and `link` (`{paired, linked, pairing, voice}`: the device link to a desktop app — the paired desktop's name, whether the link is up, and a pairing in progress or just ended as the headset's overlay shows it: `{stage: "searching"}`, `{stage: "code", desktop, code, confirmed}`, `{stage: "paired", desktop}` or `{stage: "failed", reason}`; protocol v38 — and `voice`, the push-to-talk toast while it shows: `{stage, transcript}` (`transcript` null until the desktop heard words) with `stage` one of `not_connected`, `allow_microphone`, `microphone_allowed`, `microphone_denied` (protocol v47), `listening` (+ `level`, `seconds_left`), `sending`, `heard`, `working`, `reloaded`, `answered` (+ `text`: the run changed nothing, shown as NO CHANGE; protocol v49), `switched` (+ `text`: the agent switched the project; protocol v53), `failed` (+ `reason`) or `not_sent` (+ `reason`), `waiting` (seconds a sending, heard or working step has been going, from 2 s; protocol v47), and `doing` (while `working`, the agent's step as the toast shows it, e.g. `reading game.fun`; protocol v53); protocol v42); on desktop `audio` (`{played, dropped, recent}`: one-shot sounds since launch — `played` was handed to the output device (or, in a hidden run, played silently), `dropped` didn't (no device, `--headless`, a missing or undecodable file) — and the last 8 sound paths; a seek or rewind restores frames without re-running their effects; omitted on Quest), and `haptics` (`{sent, dropped, recent}`: `Effect.haptic` pulses since launch — `sent` were handed to the controller (counted without one on desktop and `--headless`), `dropped` lost their frame's per-hand arbitration (strongest wins, ties to the longer) or were refused (an unfocused headset session) — and the last 8 sent as `{hand, amplitude, seconds, frame}`; a fork, ghost, seek, rewind or hot reload never adds one; desktop and Quest; protocol v34), and on Quest `load_status` (the lines of the headset's load status card while it shows, heading first — `["WAITING FOR A DESKTOP", …]`, `["CONNECTED", …]`, `["RECEIVING PROJECT", "3 files, 18.4 MB"]`, `["STARTING", "Checking code"]`, `["LOADING ASSETS", "2 of 6"]`, `["RUNNING"]`, `["RELOADING..."]` or `["LOAD FAILED", …the error]`; protocol v50) |
| `GET /scene` | current frame as JSON: `camera` + `scene` + `lights` |
| `GET /scene/summary`, `GET /trace/summary` | [bounded reads](#bounded-reads-protocol-v71) of the two (protocol v71) |
| `GET /mirror` | the frame on screen, the view it was seen from and its clock, compact, for `run native --mirror` — see [below](#get-mirror-and---mirror--draw-another-sessions-frames-protocol-v44) (protocol v44) |
| `GET /frames` | the shell's last `?last=N` frames (default the whole 600-frame ring) as `{stats, frames}` — see [Frame telemetry](#frame-telemetry-get-frames-and-get-spikes-protocol-v30) (protocol v30) |
| `GET /spikes` | frames over the spike threshold, each with the stage that dominated and its neighbours (protocol v30); and `stalls`: the newest 16 frames over 250 ms since launch, each with its dominant stage and `during`, the debug requests served in that frame and the one before, e.g. `["POST /capture"]` (protocol v48) |
| `POST /profile` | `{"frames": 120}`: time per `.fun` function over the next frames, answered once they have run (protocol v69; see below) |
| `GET /ui` | [the controls the game shows](#get-ui-protocol-v72): kind, label, enabled, and the input that uses each (protocol v72) |
| `GET /physics` | [bodies, contacts and recent transitions](#get-physics-protocol-v77) by game tag (protocol v77) |
| `GET /trace` | paused-inspector trace: the last real frame's entry-point invocations plus a synthesized `draw` pass, replayed while paused. Each site (binders AND variable reads, `site`) carries the full `value`, a depth-limited `preview`, and `kind` (primitive/composite — the editor's inline-vs-hover policy); `{ "paused": false, "invocations": [] }` while playing. Each invocation carries its returned value both as text (`result`, `result_preview`) and as STRUCTURE (`result_json`, the same grammar as `/state`'s `model` — so a client can tree it instead of parsing a rendering), under a 1 MiB budget shared by the document's structured results (the `result`/`preview` TEXT is not bounded by it): a value that would exceed the remaining budget is emitted as `{"$truncated": "trace budget"}` with `result_json_truncated: true` on that invocation, and the first refusal spends the rest of the budget. Paused docs also carry `coverage` (per-file span starts with the frame OFFSETS they executed on, over a ±120-frame journal ring — positive offsets appear when scrubbed behind the live head) and `runnable` (the static could-run set) — the recency gutter's data |
| `POST /input` | inject input (see below) |
| `POST /time` | control the frame clock (see below) |
| `POST /reload-source` | swap game logic from the request body (see below) |
| `POST /reload-project` | swap all sibling modules from a JSON array of `[path, source]` pairs, entry first; `?module=`/`?prefix=` declares the same-file entry role |
| `POST /load-project` | start a new sibling-module project from the same body, initializing its model from `init`; takes the same role query, plus `&session=N&dir=src` naming a host that serves files the device lacks (protocol v24) and `&name=` the project's name, which a headset reports over its device link; on a headset an empty array `[]` returns to the boot scene and drops the uploads (protocol v40) |
| `POST /reset` | start the running program over from its `init`, keeping the code — see [below](#post-reset--start-over-from-init-protocol-v58) (protocol v58) |
| `GET /project` | the running program's own `.fun` sources as a JSON array of `[path, source]` pairs, entry first — the read half of the push routes (see below) |
| `POST /reload-asset` | upload one project-relative file (texture/model/audio asset or `File.bytes` data) as a binary path+bytes envelope, whole or in parts (`?upload=&offset=&total=`, protocol v40) |
| `GET /project-files` | files the game asked for that the device lacks: `{session, requests: [{path, have}]}`, `have` = the version it holds; 409 on desktop (protocol v24) |
| `POST /project-files` | answer one request: big-endian u32 header length, JSON header `{session, path, status: "bytes"\|"current"\|"missing", version?, message?}`, then the bytes; 409 for another session or an unrequested path (protocol v24) |
| `POST /push-manifest` | begin a push by content (protocol v51): `{"files": [{"path", "size", "hash"}]}`, `hash` the lowercase hex sha256 of the file. A device with a pushed-file cache (the Quest: 2 GiB under its app storage, least recently used evicted) installs the files it already holds and answers `{"missing": [hash, …]}`; upload only the files with those hashes through `POST /reload-asset`. Each upload the manifest named is kept only if it hashes to the one named (checked and written off the request, so an upload does not wait for it); an interrupted push leaves nothing half-written and its next attempt sends only what did not arrive. A runtime without a cache answers with every hash; a pre-v51 runtime answers 404 — send everything |
| `POST /clear-push-cache` | forget every file the pushed-file cache holds (protocol v51) |
| `POST /sync-assets` | finish a sync from a JSON array of current asset paths; uploaded paths absent from the manifest are removed |
| `POST /camera` | point the shell's debug camera at `{"type":"set","eye":[x,y,z],"target":[x,y,z],"fov":60}` (fov optional), or return to the authored camera with `{"type":"attach"}` — see below (protocol v32) |
| `POST /pick` | what is drawn at `{"x":0.5,"y":0.5}` of the picture: `{frame, hit: {position, normal, distance}}`, `hit` null where nothing is. `{"hand":"right"}` picks where that controller points and adds the code that drew it (protocol v64) — see below (protocol v61) |
| `POST /surface` | resize a hidden session's picture: `{"width":1200,"height":700}` — see below (protocol v62) |
| `POST /visitor` | the agent's character stands on a spot in the game: `{"type":"stand","position":[0,0,3],"normal":[0,1,0],"mood":"focused"}` or `{"type":"leave"}` — see below (protocol v67) |
| `POST /preview` | `{"extrapolate":true}` draws the extrapolation into the rendered frame, as the timeline's Extrapolate switch does; `false` stops it — see below (protocol v39) |
| `GET /input-log` | the recorded sampled input and edge-event `marks` of each retained step from `?from=N` on, numbered as `/state` numbers `frame` — see below (protocol v33; `marks` v37) |
| `POST /rewind` | restore recorded model + physics to `{"frame":42}` — the state `GET /state` reported as frame 42 — and branch from there (pin the clock first) |
| `POST /seek` | show the recorded state `{"frame":42}`, paused, keeping the recorded future; the next step or resume branches from it — see below (protocol v37) |
| `POST /display-refresh-rate` | request a headset display rate, `{"hz":90}`; it must be one of `display_refresh_rate.available`, and `current` moves once the runtime confirms the switch. 400 on desktop (protocol v15) |
| `GET /net/outbound` | **embedder transport only** — take-and-consume the game's queued `ConnCommand`s (see below) |
| `POST /net/deliver` | **embedder transport only** — deliver inbound network events into the game (see below) |

### `model` in `GET /state`

On desktop and Quest (protocol v75), `GET /state?fields=score,lives` reads
only those top-level record fields. Missing names are omitted. A non-record
model gives `null`. Like `?model=0`, this skips `pointingAt` and leaves
`model_debug` empty. Combining `fields` with `model=0` returns HTTP 400.

`model` is the structured view — a total, lossy JSON view of the live model,
and the default thing to read. (`model_debug` is the Rust-`Debug` pretty-print:
the human/eyeball view, strictly more faithful exactly where `model` is lossy —
full depth, construction order — but opaque text; don't parse it. Before
protocol v4, `model` carried that text and there was no structured view — gate
on `GET /`'s `protocol_version` before reading `model` as data.)
Plain data maps structurally
(records as objects, lists as arrays, immutable Maps as a `$map` entry list,
numbers/strings/bools as themselves);
everything else becomes a sigil-keyed object no source-authored record field
can collide with (`$` is not a Functor Lang identifier character — though a record
key that arrived off the network in a typed message can carry one, so treat
the sigils as a strong convention rather than a proof):

```jsonc
{"$map": [["a", 1.0], ["b", 2.0]]}      // Maps, in canonical key order
{"$tuple": [1.0, 2.0]}                 // tuples, kept distinct from lists
{"$ctor": "Playing", "args": [7.0]}    // variants: constructor + positional args
{"$fn": "<fn(dt)>"}                    // closures/callables (their Display form)
{"$host": "SceneNode"}                 // host values: opaque, except these
{"$host": "Vec3", "x": 1.0, "y": 2.0, "z": 3.0}   // four, which add their
{"$host": "Color", "r": 1.0, "g": 0.5, "b": 0.0}  // numbers (protocol v54; an
{"$host": "Angle", "radians": 1.57}               // f32 widens exactly, so 0.1
{"$host": "Duration", "seconds": 0.25}            // reads 0.10000000149011612)
{"$number": "NaN"}                     // NaN/Infinity/-Infinity (JS spellings)
{"$truncated": "max depth"}            // nesting past the bound (120 emitted
                                       // containers — within what stock JSON
                                       // parsers accept)
```

It is a one-way observation format (there is deliberately no parser back),
and it is `null` for producers without a structured model (e.g. `--replay`,
whose `model_debug` still describes the replay position).

### `model_revision` and `pending_net` in `GET /state` (protocol v10)

**Pause freezes the CLOCK, not the network.** `POST /time {"type":"set"}` stops
time advancing; it does not stop the shell's sockets. A paused session keeps
accepting inbound messages and keeps folding them through `update`, so its
model changes while `frame` and `tts` stand perfectly still.

That makes **`frame` not a version label for a networked model** — a driver
that snapshots the model, waits, and compares `frame` to decide whether
anything happened will conclude "nothing did" while the authority has quietly
seated three players. `model_revision` is the label to use instead:

- **`model_revision`** counts how many times the model has been REPLACED by
  game logic since the program loaded — every entry point's return and every
  effect or network fold, counted at the producer's single model assignment.
  Monotone, never reset. Compare it against a previous read to answer "did
  anything land", whether or not the clock moved. Replacing the model from
  *outside* the game does not count — a hot reload (which rebinds it),
  `/load-project`, `/rewind`, a timeline seek — because those are operations
  the driver itself just performed and each answers with fresh state to
  re-baseline from.
- **`pending_net`** is how many inbound network events the shell has accepted
  from its transport but not yet delivered to the game — connection events and
  completed HTTP responses. **Poll until it is 0 to know a session is
  quiescent** before snapshotting a baseline. It cannot see a packet still on
  the wire between two processes, so it is a lower bound on outstanding
  network work: it proves nothing already received is unprocessed, not that
  nothing is coming.

`pending_net` does not see a request still in flight; `http.pending` (v31)
does.

Both are additive, so a pre-v10 runtime simply omits them and they read `0`.
A client that WAITS on either must gate on `GET /`'s `protocol_version` first —
a constant zero from an old runtime is indistinguishable from real quiescence.

### Frame telemetry: `GET /frames` and `GET /spikes` (protocol v30)

The desktop (windowed and `--headless`) and Quest shells keep a ring of their
last 600 frames. Each record carries the frame
numbers (`frame`, `rendered_frame`), the fixed `steps` it ran, and stage times
in µs:

| Field | Stage |
| --- | --- |
| `update_us` | deliveries, `sampledInput`, and subscription `update`s |
| `tick_us` | `tick` |
| `physics_us` | the whole physics phase; `physics_reconcile_us` (declaring the hook's scene into the world) and `physics_step_us` (fixed steps and timeline keyframes) are parts of it |
| `draw_us` | `draw` |
| `sim_us` | all producer work in the frame's snapshot; the stages above are parts of it |
| `sim_wait_us` | the render thread blocked on the sim thread (`--pipelined`) |
| `assets_us` | shell asset driving: preloads and terrain heightmap decodes |
| `render_us` | shell rendering (Quest: both eyes, swapchain waits, `xrEndFrame`) |
| `present_us` | desktop: the buffer swap; Quest: `xrWaitFrame` |
| `frame_us` | the frame's wall time: desktop, its loop iteration through the swap (a hidden or `--fixed-time` run's pacing sleep excluded; `--headless`, the iteration's work); Quest, end of frame to end of frame |

and counters: `instance_uploads`, `upload_bytes` (GPU buffer and texture
bytes), `cull_tested`/`cull_culled`, `bodies_created`/`bodies_removed` (bodies
and fused static compounds the reconcile built and dropped), `bodies`/`colliders`
(the physics world's size), and on Quest `display_periods` (display refreshes
since the previous frame's predicted display time: 1 is on time, 2+ missed one).

`GET /state` carries `frame_stats`: p50/p99/max per stage over the ring, the
spike threshold, and the spike count.

A frame whose `frame_us` exceeds 1.5 display periods (60 Hz on desktop unless
`--display-hz`; the headset's current rate on Quest; `FUNCTOR_SPIKE_MS`
overrides on desktop) is a **spike**. The shell logs one line —
`[functor] spike frame 812: 172.3 ms (physics.reconcile 160.2 ms)` — naming
the disjoint stage that took longest (`physics.other`, `sim.other`, and
`shell.other` are the parent's untimed rest: the physics hook, a hot reload,
untimed shell work), and keeps the
newest 8 in `GET /spikes` with up to 4 frames either side. At most one line
is logged per second; the next notes how many went unlogged.

A frame over 250 ms is a **stall**: the view froze. It always logs —
`STALL frame 2194: 1274.4 ms (sim.other 1260.1 ms) during POST /reload-source` —
naming the debug requests served in that frame and the one before, and
`GET /spikes` keeps the newest 16 in `stalls` for the life of the process, so
one is still there after the spikes around it have cycled out.

Recording costs a few clock reads per stage and one fixed-size copy per frame;
it allocates only on a frame that served a debug request or stalled, so it is
always on. On Android each sim stage is also an
ATrace section (`functor.tick`, `functor.physics.reconcile`, …) that Perfetto
shows under the `app` category.

### Time per function: `POST /profile` (protocol v69)

`GET /frames` says which stage is slow; this says which function. The body is
`{"frames": N}`, 1 to 600 (120 when left out), and the answer comes once those
frames have run:

```jsonc
{"frames": 120, "functions": [
  {"name": "Waves.heightAt", "kind": "function", "at": "waves.fun:12", "calls": 341.0, "self_us": 614.2, "total_us": 681.0},
  {"name": "List.filter", "kind": "builtin", "calls": 94.4, "self_us": 120.3, "total_us": 1344.1}
]}
```

- Every number is a mean per frame; the list starts with the most `self_us`,
  the time in the function but not in what it called. `total_us` includes what
  it called; a recursive call counts once.
- `kind` is `function`, `lambda` (`name` is the definition it is written in),
  `builtin` (`List.map`) or `engine` (`Scene.cube`). `at` is where it is
  defined, `waves.fun:12`, with the column of a lambda's body.
- Timing every call has a cost, which is in `total_us` but nobody's `self_us`, so
  compare functions with each other, not with `GET /frames`.
- What the debug server evaluates meanwhile is timed too (`pointingAt`, for
  `/state`), and so is code that outlived a reload, under whatever is now where it was.
- A game that is paused, or pauses meanwhile, answers 409, and so does a
  recording another one replaces; one whose frames don't come in 25 s ends with 503. A reload starts the count over.

`functor profile [host:port]` prints it as a table (`--sort total`, `--top`,
`--frames`, `--json`). On a headset, `run vr` forwards the port:
`functor profile 127.0.0.1:8123`.

### Bounded reads (protocol v71)

A whole scene or trace can be megabytes. Each has a summary, a projection of it
whose lists all have one shape:

```jsonc
{"total": 812, "truncated": true, "items": [ … ]}
```

- `total` counts every match; `items` are the first of them, in an order that is the
  same on every run. `truncated` says some matches are missing.
- `?limit=` is 1 to 1000 (default 100). A page also ends at 256 KiB of items,
  leaving out the one that would pass it. There is no next page: narrow the filter.
- A filter takes names between commas; write a comma inside one as `%2C`.
- An unknown key, `kind`, field or limit is a `400` that says what is taken. An older
  runtime has no such route: `404`.

`GET /scene/summary?kind=cube,model`

```jsonc
{"rendered_frames": 212, "tts": 3.5,
 "counts": {"cube": 5, "group": 3, "material": 6, "plane": 1},  // every node, wrappers too
 "lights": 2, "render_targets": 0, "sprite_layers": 0,
 "nodes": {"total": 5, "truncated": false, "items": [
   {"path": "scene/0/2/0", "kind": "cube", "position": [0.0, 4.2, 1.0]}, …]}}
```

Nodes come depth-first, the 3D scene before the sprite layers; `path` is the child
indices from the root. Without `kind` they are what draws: shapes, `model`, `terrain`
and `instanced` (with `instances`, its copies, and as `name` the first thing it copies). `name`
is a model's file or label, or a text; over 200 characters it is cut, with `…`. What is inside an
`instanced` or `resident` node or a render target is not listed or counted. The render loop hands over a pointer; the
walk runs on the connection's thread.

`GET /trace/summary?entry=tick,update&fields=result,bindings`

```jsonc
{"paused": true, "frame": 41, "tts": 0.68,
 "invocations": {"total": 1, "truncated": false, "items": [
   {"entry": "tick", "index": 0, "count": 1, "provenance": "tick dt=0.0167", "result_preview": "{ … }"}]}}
```

`frame` counts from 0, as in the whole trace: one less than `/state`'s once a step has run. Calls come in
the order they ran, `draw` last. `fields=result` adds each one's
`result` as structure, and `fields=bindings` its `bindings`, a list of the same shape
and limit: `{name, file, start, site, count, preview}`. Each of the two is held to
64 KiB, and a page's detail to 256 KiB of its own, so it never costs the page its
calls: a `result` without room is `{"$truncated": why}` and `bindings` says
`truncated`, as it does when the recorder itself stopped early. Names, `provenance`
and previews are cut at 200 characters, with `…`. An `entry` that did not run, or does not exist, matches
nothing.

### `GET /ui` (protocol v72)

The controls a game offers, without pixels: those of the last drawn `ui` tree, then
those of the `webview`. A [bounded read](#bounded-reads-protocol-v71), with
`?limit=` and `?kind=button,slider,text_input`.

```jsonc
{"controls": {"total": 5, "truncated": false, "items": [
  {"event": "ui_event", "slot": 2, "kind": "slider", "enabled": true,
   "slider": {"value": 1.0, "min": 0.0, "max": 10.0}},
  {"event": "ui_event", "slot": 4, "kind": "button", "label": "Buy", "enabled": false}, …]}}
```

`event` and `slot` are the `type` and `slot` of the `POST /input` that uses it: a
`button` takes `"Clicked"`, a `slider` `{"SliderChanged": v}`, a `text_input`
`{"TextChanged": s}`. Slots are numbered anew each frame, so read them again after the UI
changes.

- `enabled` is `false` when the event would be refused, as under `Ui.disabled`
  or in a game with no `update`.
- A slider has no `label`: the game writes one beside it, as text.
- In a `webview`, an element with `Attr.onClick` is a `button` and one with
  `Attr.onInput` a `text_input`. `label` is its `aria-label`, text (a
  button's), `title` or `placeholder`. `enabled` is also `false` for a form
  element with the `disabled` attribute or in a `fieldset` with it (but not in its
  first `legend`), and for anything inside one. Its event is refused, unless the same
  `Attr.onClick` or `Attr.onInput` value is also on an enabled element: they share a slot.
- It lists what the game declares, not what is visible: CSS can hide an element, and a
  headset draws neither tree, though both take events there.
- Widgets drawn into a texture (`Frame.withUiTarget`) take no input and are not listed.

### `GET /physics` (protocol v77)

Read the physics world by game tag. `?limit=` bounds each of three
[pages](#bounded-reads-protocol-v71). `?tag=ball,flipper` keeps those bodies
and any pair involving either tag.

```jsonc
{"bodies": {"total": 1, "truncated": false, "items": [
   {"tag": "ball", "kind": "dynamic", "sensor": false, "position": [0, 2, 0],
    "rotation": [0, 0, 0, 1], "velocity": [0, 8, 0], "sleeping": false}]},
 "contacts": {"total": 0, "truncated": false, "items": []},
 "recent": {"total": 2, "truncated": false, "items": [
   {"step": 3, "started": false, "contact": {"a": "ball", "b": "floor", "sensor": false}},
   {"step": 1, "started": true, "contact": {"a": "ball", "b": "floor", "sensor": false,
     "point": [0, -0.025, 0], "normal": [0, -1, 0], "impulse": 0.086}}]},
 "history_evicted": false,
 "unsupported": ["contact details for sensors and pairs without individual solver data",
                 "contacts without a dynamic body"]}
```

- `kind` is `dynamic`, `kinematic`, `fixed` or `character`. A `character` also has
  `grounded`. Bodies are in tag order, contacts by their two tags.
- `contacts` lists pairs touching at the last fixed step. Solids count from just
  before they meet. The strongest solver point supplies the world-space `point`,
  `normal` from `a` to `b`, and normal `impulse` in N·s. Sensors, stops and pairs
  without an attributable solver point omit all three.
- `recent` keeps the latest 64 starts and stops across all tags, newest first.
  `step` counts fixed physics steps from one. Reading leaves the history intact.
  `history_evicted` means older events were dropped before tag filtering.
  `recent.truncated` means the page omitted matching events still in history.
  In-memory world copies keep history. Restoring serialized physics starts it empty.
- **At least one of a pair is `dynamic`.** A character in a fixed sensor or standing
  on a floor produces no contact. Use `grounded` or compare positions.
- A `Physics.compound` body has one pose and one contact per other body, whichever
  parts touch.

### `POST /input`

JSON is tagged by `type`. Unknown keys/shapes return **400** with a message.

```jsonc
{"type":"key","key":"w","down":true}      // key press / release
{"type":"mouse_move","x":10,"y":20}       // absolute cursor position (logical coords; fractions round)
{"type":"mouse_wheel","delta":1}          // scroll
{"type":"mouse_button","button":"left","down":true}            // "left"|"right"|"middle"
{"type":"ui_event","slot":0,"kind":"Clicked"}                  // click widget slot 0
{"type":"ui_event","slot":1,"kind":{"SliderChanged":0.5}}      // drag slider slot 1
{"type":"ui_event","slot":2,"kind":{"TextChanged":"hi"}}       // edit text input slot 2
{"type":"xr","left":{...},"right":{...},"head":{...}}          // set the XR device sample
{"type":"xr_clear"}                                            // drop it again
{"type":"gamepad","left_stick":[0.0,1.0],"south":true}         // set the gamepad sample
{"type":"gamepad_clear"}                                       // drop it again
{"type":"touch","phase":"begin","id":0,"x":10,"y":20}          // one touch transition
```

`key` names are the built-in `Key` module's variants, case-insensitive (`w`,
`up`, `space`, `tab`, `shift`, `control`, `alt`, `f1`…`f12`, `minus`,
`leftbracket`, `quote`, …), with the digit row as `0`–`9` (protocol v45 added
Tab, the modifiers, the function keys and punctuation).

`mouse_button` is both an edge and level state, exactly like `key`: it calls the
game's `mouseButton` hook AND updates the held buttons that later steps'
`sampledInput` sees (`mouse.buttons`), so holding one across several
`/time advance` steps scripts full-auto fire. A release is delivered only if the
game saw the press. Unlike window buttons it ignores cursor capture — a
headless/hidden session has no capture to acquire.

Injected pointer input follows the window's UI routing (docs/ui-interaction.md):
`mouse_move` also moves the pointer the game UI sees (in a `--hidden` window
too), and a left press over a `Ui` widget the UI pass wanted belongs to the
widget — it clicks the button under the pointer, and the game's hooks and
`mouse.pressed` never see it. The same holds over the webview's interactive
elements and the timeline scrubber. So an agent can click UI by coordinates, and
a click on a button no longer leaks into the game below it. The overlays see
one pointer state per rendered frame, so while one is shown, a left edge sent
right after a `mouse_move` or another left edge, and a `mouse_move` right after
a left edge, is answered on the next frame, with every request queued behind it
kept in order. A burst like `move A; down; up; move B; step` can be sent back to
back: it clicks at A, and a press off the UI still reaches that step. A key
sent right after a click that focuses a webview field may still reach the game:
wait a frame (or read `/state`) before typing into it. While the clock is
pinned (paused) the game UI sees no pointer, so an injected left press over a
`Ui` widget reaches the game; one over the webview's interactive elements or
the scrubber still does not.
Once a pointer has been injected, a `--hidden` window keeps it parked there for
the rest of the session (hover shows in captures). `--input-script` replays do
not follow this routing yet: scripted clicks always reach the game.
`ui_event` remains the pixel-free way to drive a widget by slot.

The next fixed step also sees the transition in `pressedKeys`/`releasedKeys` or
`mouse.pressed`/`mouse.released`. Repeating a down command while it is already
held preserves the legacy event-hook call but does not create another sampled
press. A down/up burst before one step can appear in both sampled edge sets;
the held level reports the final state. After that step the edge fields clear,
including under `--fixed-time`, recording/replay, and forward projection.

`ui_event` drives the game's interactive UI widgets without pixels or
hit-testing (docs/ui-interaction.md): `slot` is the widget's index in the
frame's `ui(model)` tree, in construction order over the interactive widgets.
An event for a slot the current view doesn't have is dropped (with a one-line
runtime report), and the endpoint still returns 200 — delivery, not handling,
is what's acknowledged.

#### `{"type":"xr"}` — inject tracked poses

XR is **sampled**, not evented, so this command does not call an entry point: it
sets the XR sample that every following fixed step feeds to `sampledInput`,
through the exact path a headset takes. That means it also lands in the recorded
input log, so a scripted pose sequence replays identically.

The body is a whole [`xr` sample](#sampled-input-in-get-state) — the same shape
`GET /state` reports — and it is **level state**, like a held key: it stays in
force until the next `xr` command replaces it, or `{"type":"xr_clear"}` releases
it (restoring the `--emulate-xr` rig, or no `xr` domain at all). Every field is
optional and takes its default when omitted (hand inactive, no pose, `0.0`, an
**identity** orientation), so name both hands each step rather than relying on a
partial body to merge. An **unknown** field is a 400, not a default — a
misspelled `"triger"` would otherwise succeed and pin the game to a
nothing-tracked sample:

```sh
curl -s -X POST $H/input -d '{
  "type": "xr",
  "head":  { "position": [0.0, 0.0, 0.0] },
  "left":  { "active": true,
             "grip": { "position": [-0.3, -0.1, -0.6],
                       "orientation": [0.0, 0.38, 0.0, 0.92] } },
  "right": { "active": true,
             "grip": { "position": [-0.05, -0.05, 0.12] },
             "trigger": 1.0 }
}'
```

An injected sample **overrides `--emulate-xr`** and supplies the `xr` domain even
without it. That is the point: the mouse/keyboard emulator pins both hands to
`z = -0.55` with identity orientations, so gestures like pulling a hand back
toward your face, or aiming with a rotated grip, are inexpressible there and can
only be driven this way. `held_keys` and `mouse` stay live alongside it.

On Quest the sample replaces live tracking and controllers in what the game
samples (and in `/state`'s `input`), while the headset still renders from its
own eye poses — so a headless device run (`prox_close`) can drive grabs and
triggers. The shell steps the game only while head tracking is valid, so the
headset must see its surroundings. `xr_clear` returns to live tracking.

`{"type":"touch"}` is EVENTED, like `key`, not whole-sample like `xr`: each
command is one contact transition (phases `begin`/`move`/`end`/`cancel`, `id`
a small stable ordinal, `x`/`y` in the mouse's logical coordinates) folded
through the same reducer real platform touch events take — it updates the
held contacts later steps' `sampledInput` sees and records the same
de-duplicated one-step `pressed`/`released` edges, so a scripted tap or drag
replays identically. A begun contact is level state until its `end` (or
`cancel`, which the game sees as a release); there is no separate clear
command — end every begun id.

`{"type":"gamepad"}` is the same contract for the gamepad domain: sampled
level state (no entry point call, recorded, replayable), a whole-sample
replacement whose omitted fields take their defaults (centered sticks,
released triggers/buttons), `deny_unknown_fields`, and `{"type":"gamepad_clear"}`
as the release half — restoring the windowed runtime's GLFW-polled pad, or no
`gamepad` domain at all when none is connected (headless has no GLFW
instance, so clearing there always restores "no pad"). The
body is the snake_case [`gamepad` sample]
(#sampled-input-in-get-state) `GET /state` reports: `left_stick`/`right_stick`
(`[-1..1]`, up-positive Y), `left_trigger`/`right_trigger` (`0..1`), and the
positional booleans `south`/`east`/`west`/`north`, `left_bumper`/`right_bumper`,
`left_stick_pressed`/`right_stick_pressed`, `dpad_up`/`dpad_down`/`dpad_left`/
`dpad_right`, `start`/`select`.

Pair it with `POST /time` to step one frame per pose — and **wait for `frame` to
increment before sending the next pose**. Advances accumulate (one advance is
one stepped frame), but injected input is *level* state, not a queue: it is
applied when the request is serviced, so any steps still queued when the next
pose arrives run against the NEW pose. Waiting is what pins one pose to one
frame:

```sh
for i in $(seq 0 20); do
  before=$(curl -s $H/state | jq .frame)
  curl -s -X POST $H/input -d "$(pose_at $i)" >/dev/null   # your pose generator
  curl -s -X POST $H/time  -d '{"type":"advance","dts":0.016}' >/dev/null
  until [ "$(curl -s $H/state | jq .frame)" -gt "$before" ]; do :; done
done
curl -s $H/state | jq -r .model
```

`e2e/xr-pose-injection.mjs` is the same loop in JavaScript, with assertions.

The device runtime honours it too, so the same loop drives a headset (see the
Quest paragraph above); only `gamepad` and `touch` injection are 400 there.

### `--display-hz` — a simulated display rate

`--display-hz 120` advances the live clock by exactly `1/120` s per rendered
frame instead of wall-clock time, so the fixed-step cadence and a three-parameter
`draw`'s sub-step `alpha` are reproducible (120 Hz alternates alpha 0.5 / 0).
`e2e/interpolation.mjs` uses it to check interpolated poses over `/scene`.
Alpha is 0 whenever the clock is pinned, so a paused or stepped interpolating
game's `/scene` shows the previous step while `/state.model` holds the current
one. The flag conflicts with `--fixed-time` and `--input-script`, which pin the
clock anyway.

### `--input-script` — deterministic offline input

`POST /input` needs a live driver. For a *reproducible* run — a golden still, a
regression capture — use `--input-script <file>` instead: the runner replays the
file against a fixed `--script-dt` per frame, so frame N is always the same sim
state, and `--capture-at-frame N` grabs a byte-identical still every time.

Each non-blank line is one of these two forms; `#` starts a comment:

```text
<frame> <Key|Mouse.Button> <down|up>
<frame> Mouse.Move <x> <y>
```

A control is either a KEY name (`Right`, `Up`, `A`, `Space` — the same
`Key::from_name` spelling `POST /input` uses), a MOUSE BUTTON written with an
explicit `Mouse.` prefix, or the special `Mouse.Move` pointer form:

```
0  Right       down     # hold the right arrow key from frame 0
0  Mouse.Move  400 300  # establish the pointer at a logical point
1  Mouse.Move  560 220  # aim by moving before this frame's tick
4  Mouse.Left  down     # press and hold the left mouse button
28 Mouse.Left  up
```

The `Mouse.` prefix is **required**, and is the whole disambiguation: `Left`,
`Right` and `Middle` are valid *key* names too, so a bare button name would
silently script the arrow key. `Mouse.Left` is also exactly the spelling the
game's `mouseButton` hook receives. Buttons carry the same edge + level
semantics as injected ones — the `mouseButton` hook fires AND `mouse.buttons`
updates for later `sampledInput` steps, so holding one scripts full-auto fire
(`examples/shooting-range/firing.input` is the worked example).
The scripted transition also appears once in `mouse.pressed` or
`mouse.released` on that frame's sampled snapshot.

`Mouse.Move` coordinates are signed **logical points** with a top-left origin,
in exactly the same space as `Input.mouse.x` / `.y` and the debug state's
`input.mouse.surface_width` / `surface_height`. They are not framebuffer
pixels: on a Retina window the logical surface may be 800×600 while `viewport`
is 1600×1200. Motion is delivered before the named frame's `sampledInput` and
`tick`, and the new position is carried into that sampled snapshot and replay
history.

With `--emulate-xr`, the position drives the synthesized controller sample and
does not also invoke the legacy `mouseMove` hook, matching `POST /input`.

Scripts and `POST /input` intentionally preserve negative and out-of-surface
coordinates instead of rejecting them. Native pointer events can report the
same transient values, and clamping only one injection path would make replay
diverge from live input. A mapping API such as `Camera3D.toWorldRay` therefore
continues to return `None` outside the half-open logical surface; drivers can
read the published surface extent and choose or validate an in-range point.

A `Mouse.* up` with no preceding press is a **parse error**, not a silently
dropped line: live playback would suppress it while the forward-step trajectory
preview would replay it, so a stray release is rejected rather than allowed to
make the preview and the real run disagree.

### Sampled input in `GET /state`

`input` is runtime-owned data sampled for one fixed simulation step. Keyboard and
mouse keep their existing event entry points while also exposing deterministic
held and pressed/released sets. Quest adds `xr` while head tracking is valid;
`gamepad` appears while a pad sample is live (a desktop-polled pad or an
injection):

These edge fields were added in debug protocol v6. Against an older runtime,
clients should treat absent edge arrays/button sets as empty.

```jsonc
{
  "held_keys": [],
  "pressed_keys": [],
  "released_keys": [],
  "mouse": {
    "x": 0,
    "y": 0,
    "surface_width": 800,
    "surface_height": 600,
    "buttons": { "left": false, "right": false, "middle": false },
    "pressed": { "left": false, "right": false, "middle": false },
    "released": { "left": false, "right": false, "middle": false }
  },
  "xr": {
    "head": {
      "position": [0.0, 0.0, 0.0],
      "orientation": [0.0, 0.0, 0.0, 1.0]
    },
    "left": {
      "active": true,
      "grip": { "position": [-0.2, -0.3, -0.4], "orientation": [0, 0, 0, 1] },
      "aim": { "position": [-0.2, -0.3, -0.4], "orientation": [0, 0, 0, 1] },
      "trigger": 0.0,
      "squeeze": 0.0,
      "thumbstick": [0.0, 0.0],
      "primary_pressed": false,
      "secondary_pressed": false,
      "thumbstick_pressed": false,
      "menu_pressed": false
    },
    "right": {
      "active": false,
      "grip": null,
      "aim": null,
      "trigger": 0.0,
      "squeeze": 0.0,
      "thumbstick": [0.0, 0.0],
      "primary_pressed": false,
      "secondary_pressed": false,
      "thumbstick_pressed": false,
      "menu_pressed": false
    }
  },
  "gamepad": {
    "left_stick": [0.0, 0.0],
    "right_stick": [0.0, 0.0],
    "left_trigger": 0.0,
    "right_trigger": 0.0,
    "south": false,
    "east": false,
    "west": false,
    "north": false,
    "left_bumper": false,
    "right_bumper": false,
    "left_stick_pressed": false,
    "right_stick_pressed": false,
    "dpad_up": false,
    "dpad_down": false,
    "dpad_left": false,
    "dpad_right": false,
    "start": false,
    "select": false
  },
  "touch": {
    "touches": [{ "id": 0, "x": 120.0, "y": 48.0 }],
    "pressed": [],
    "released": []
  }
}
```

`surface_width` and `surface_height` were added in debug protocol v7. They are
the logical pointer surface in the same coordinate space as `x` and `y`, not
the framebuffer dimensions in top-level `viewport` (which are `0×0` in
headless mode). A client that needs resize-correct pointer mapping must require
v7 or newer rather than infer the logical extent from `viewport`.

Tracked poses use OpenXR's rig-local convention: +X right, +Y up, -Z forward;
quaternions are `[x, y, z, w]`. Head and controller poses are relative to the
same center-eye reference that anchors the authored `Frame.camera`, so a game
can map them through the camera from the same model update without mixing
tracking-space coordinates into portable game state. `active` means an input
source is available for that hand. Grip and aim are independently nullable
because buttons can remain available during a temporary pose-tracking loss.
Analog values are normalized to `0..1`; thumbstick axes to `-1..1`.

Non-XR runtimes omit `xr`, and padless runtimes omit `gamepad` — each domain
is a typed sibling field, present only when its device is live. `gamepad`
carries the pad's held state: sticks as `[x, y]` in `-1..1` with up-positive
Y, triggers in `0..1`, positional face buttons (`south` is the bottom one),
bumpers, stick clicks, dpad, and `start`/`select`. Desktop's windowed runtime
and the web runtime poll the first standard-mapping pad each frame (on
desktop an injected sample wins over the poll); presence is sticky while the
pad is connected, with controls at rest level while the window/document is
unfocused or the clock is pinned. `--headless` has no GLFW instance, so there
injection is the domain's only source. `touch` carries active contacts plus
one-step `pressed`/`released` transition lists (the keyboard contract for
fingers); `Some` with empty lists means a touch surface exists but is idle.
The web runtime supplies the domain from real touch events (capability
declared up front on touch-capable devices); desktop has no touch hardware,
so there debug injection is its only source.
Further devices
should add typed sibling fields rather than target-specific endpoints or
string-keyed capability bags.

### `POST /time` — frame-loop control

```jsonc
{"type":"set","tts":2.0}                    // PAUSE: pin game time to a constant (dts=0)
{"type":"advance","dts":0.016}              // STEP: run exactly one frame with this dt, then hold
{"type":"advance","dts":0.016,"frames":120} // BATCH: queue 120 such steps in one request
{"type":"cancel"}                           // ABORT: drop queued steps, keep current tts, stay paused
{"type":"resume"}                           // RESUME: follow wall-clock again
```

`cancel` was added in debug protocol v8. A client that depends on confirmed
queued-step cleanup must reject older runtimes rather than treating a 404 or an
unknown command as a successful abort. On a running clock it pauses at the
current time, which makes it the pause that needs no `tts` read first.

Any command may carry `"by": "agent" | "user"` (protocol v52): who asks. A
command that pauses records it, and `GET /state` reports it as
`clock.paused_by` while the clock holds (`"start"` for a `--paused` launch,
`"invariant"` when the game's `invariant` began failing — protocol v56;
omitted when nobody was named). `"user"` replaces any cause; `"agent"` and a
command without `by` keep one already recorded. Older runtimes ignore the
field.

`advance.dts` must be finite and positive; invalid values are rejected before
a step is queued, so direct debug clients cannot move simulation time
backwards.

Any command may carry `"input": [‥]` (protocol v65): [`POST /input`](#post-input)
events, delivered in order before it. An answer waits for a frame, so an
`/input` then an `advance` steps every other frame; together they step every
one (a left-button edge while an overlay is shown still takes a frame of its
own, so a click on the overlay's Step acts before the command). On a
paused clock with no steps queued, none runs between them; one that is running,
or working through a batch, may take a step first. A malformed event refuses the whole
request. Otherwise the rest still applies: a 400 means the command did, a 409 (an
invalid `dts` too) refuses only the command, and a 500 is one that got no answer.
Each names the events, counted from 0, that were refused or got no answer; the
others were delivered. Send none of them again: what got no answer may still arrive.

**Advances accumulate.** Each queued step runs exactly once, in order: `n`
advances always run `n` model steps, whenever they arrive relative to a frame.
A single advance is therefore one observable stepped frame — step, read
`/state`, step again.

**`frames` is the batch form** (default `1`), for skipping ahead when you do
*not* need to observe between steps: one round trip instead of `n`, and the
queue drains at up to 8 steps per rendered frame rather than one, so a
600-frame skip costs ~75 rendered frames instead of 600. The clock parks at the
end exactly as a single advance does.

Two things follow from that speed. The response returns when the steps are
*queued*, so poll `GET /state` until **`pending_steps` is 0** to know the batch
has fully landed. And because up to 8 ticks run inside one rendered frame, a
batch has ~`n/8` of the per-rendered-frame I/O points that `n` single advances
would give it — network delivery, effect results, injected input, and rendering
all happen once per rendered frame, not once per tick. Step one at a time when
the game needs to see input or I/O between steps. (Batches are capped at
1,000,000 queued steps; past that the request is a 409.)

`cancel` clears both queued debug steps and fixed-frame catch-up without
rebasing `tts`; the model and clock remain aligned at the last step that
actually landed. It is the safe error/deadline cleanup for a batch an SDK or
submitted-code driver no longer intends to finish.

**`--fixed-time <T>` is not an initial `set`.** It is an *unconditional* capture
pin: every frame is `{dts: 0, tts: T}`, and no clock control — pause, step,
rebase — can move it. That is what makes golden captures byte-identical, so
`/time` does not get to weaken it: `set`, `advance`, and `resume` all return
**409 Conflict** with a message naming the pin while `--fixed-time` is in
effect. To start pinned *and* step, launch WITHOUT `--fixed-time` and
`POST {"type":"set","tts":T}` first.

Because `dt` is 0, state that `tick` accumulates from `dt` (a HUD timer,
physics) never advances: such a game captures its initial state at every `T`.
The runner prints a note saying so. To capture evolved state, script the run
instead — an input script may hold no events:

```sh
printf '# no input\n' > /tmp/none.input
functor -d examples/physics run native \
  --input-script /tmp/none.input \
  --capture-at-frame 119 --capture-frame /tmp/physics-2s.png
```

Frame N is the state after N + 1 steps of `--script-dt` (default 1/60 s), so
frame 119 is 2 s in, identical every run.

**`--paused` is an initial pause.** The clock starts paused on frame 0 (`init`,
its zero-time bootstrap step, then `draw`), with no race against the first
ticks; `resume` or `advance` runs it. The desktop app launches its sessions
this way, and so do MCP's `launch_game` / `launch_session_group` with
`paused: true`. To start at a later time too, `set` it before the first step:
requests are serviced after a frame's step, so the bootstrap has already run
at 0 and the next step runs from the pinned `tts` (MCP's `tts` launch option).

While the clock is pinned (either way), **user keyboard/mouse input from the window is
ignored**, but injected `/input` still applies — so an external driver has deterministic
control.

### `POST /capture?frame=N` — the picture of a stepped frame (protocol v70)

`/time` answers when a step is *queued*, so a plain `/capture` right after it can
show the frame before. Name the frame instead: on a paused clock with no steps
queued, `n` steps from `/state`'s `frame` F end at F + `n`.

```sh
curl -s $H/state?model=0 | jq .frame                                      # 41
curl -s -X POST $H/time -d '{"type":"advance","dts":0.016,"frames":20}'   # ok
curl -s -X POST "$H/capture?frame=61" -D - -o step.png                    # X-Functor-Frame: 61
```

It answers with a picture showing frame N **or later** (a running clock,
or a batch at 8 steps per rendered frame, may pass N), and other requests are
served while it waits. `frame` counts game steps, unlike `rendered_frames`, so N
is known before the step runs and is the same on every run. A rewind, seek, reset
or load answered before the capture is always in the picture.

The picture is read after everything the shell composites: the scene,
post-processing, `ui`, `webview` and the timeline bar. Two things finish on their
own time and are not waited for: a `webview` repaints on a worker, so its change can
land a frame or two late, and assets still loading draw as they do on screen.

| Session | `?frame=N` |
| --- | --- |
| hidden or windowed | waits, at most 8 s, then `504` saying which frame is shown |
| paused | the same; nothing steps it, so queue the step before the capture or during the wait |
| headless | `503` at once: no pixels |
| `--fixed-time` | only `frame=0`: its frame never advances |

### `POST /camera` — a spectator view (protocol v32)

`set` detaches the desktop shell's debug camera (the timeline's **Debug camera**)
at a world-space eye and target, up +Y, keeping the authored clip planes; `fov`
is the vertical field of view in degrees and defaults to the authored one.
`attach` returns to the authored view. It is shell state only: the game's
`draw`, model, recorded input and replay never see it, so a stepped scenario
captures the same simulation from any angle. Unlike the timeline control it
works under `--hidden` and `--emulate-xr` (the request itself never captures
the cursor), and the view ignores an injected or emulated XR head, which is
what makes it a spectator for an XR session: inject poses, step, and
`/capture` the hands from the side. While detached the shell renders as the
timeline's Debug camera does: its diagnostics settings replace a
`--debug-render` launch mode, and they decide whether the game UI shows.
Requests that arrive after a `/camera` are serviced on the next frame, so a
`/capture` sent next always shows the new view.

```sh
curl -s -X POST $H/camera -d '{"type":"set","eye":[2.0,1.8,-1.0],"target":[0.0,1.0,0.6],"fov":55}'
curl -s -X POST $H/capture -o spectator.png
curl -s -X POST $H/camera -d '{"type":"attach"}'
```

An invalid view (eye equal to target, looking straight up or down, a field of
view outside 0–180°) is a 400 and shows the authored view again. So is
`--headless` (nothing is rendered) and the headset, whose view follows the
wearer.

### `POST /pick` — what is drawn at a point (protocol v61)

`x` and `y` run 0..1 from the picture's top left, so a point on a scaled
`/stream` or `/capture` image needs no pixel sizes. The answer is in world space,
seen from the view on screen (the debug camera's, when detached):

```sh
curl -s -X POST $H/pick -d '{"x":0.5,"y":0.6}'
# {"frame":212,"hit":{"position":[0.1,0.0,1.4],"normal":[0.0,1.0,0.0],"distance":6.2}}
```

It reads the next frame's depth, so it finds anything visible, with or without a
physics body, and costs nothing until asked. While the game runs that frame is
later than the image you clicked; pause first for an exact match. `normal` faces
the viewer, and is null where no neighbouring pixel shows a surface. `hit` is
null for the sky and 2D sprites. `Scene.opacity` subtrees and blend materials
write no depth, so the pick goes through them to what is behind; so does UI drawn
over the scene.

Add `"source": true` (protocol v66) for the `.fun` code that drew what is there, in
`source`:

```sh
curl -s -X POST $H/pick -d '{"x":0.5,"y":0.6,"source":true}'
# {"frame":212,"hit":{…},"source":{"hit":{"shape":"plane","source":{"file":"game.fun","line":31,"in":"draw",…},…},"behind":[…],"skipped":[…]}}
```

This runs `draw` once more and holds the picture meanwhile, as a controller's pick does
(below); `source` has the same shape. It sees through the detached camera when there is
one, and finds 2D layers too, as the browser's does (below), where the outer `hit` is
null or the scene behind. `source.error` says why there is no code: the game moved on
(pause first), or what is drawn there can't be traced (grass, a model file that can't
be read).

`400` for a point outside the picture, and without a single rendered view:
`--headless`, side-by-side stereo and the headset (for `x` and `y`).

Or point with a controller (protocol v64). The answer adds the code that drew
what it is on:

```sh
curl -s -X POST $H/pick -d '{"hand":"right"}'
# {"frame":212,"hit":{"position":[0.1,0.5,1.4],"normal":null,"distance":2.1},
#  "source":{"hit":{"shape":"cube","source":{"file":"game.fun","line":31,"in":"draw",…},…},"behind":[…],"skipped":[…]}}
```

The headset uses its real controllers. Desktop needs `--emulate-xr` (both hands
aim; the mouse moves the right one) or an injected `xr` sample (`POST /input`),
which wins over both. It reads no pixels, so it works under `--headless`:

```sh
curl -s -X POST $H/input -d '{"type":"xr","right":{"aim":{"position":[0.2,0.0,0.0]}}}'
curl -s -X POST $H/pick -d '{"hand":"right"}'
```

It runs `draw` once more, decodes the scene's model files again and casts the
controller's ray through them. No new frame shows meanwhile: large models can freeze the
picture for a moment. `distance` is from the controller. A hand or tool the game draws
there can be the hit; the target is then in `behind`, which keeps the nearest four, and
the first thing over 35 cm away if none of those is.
`skipped` names what could not be tested and might be in front. It hits translucent
surfaces too. 2D layers are flat on the screen, so a controller never hits them. Pause first for an exact match, as above. `400` for a hand that isn't
tracked, before the first frame after a load, reload, reset, seek or rewind, and with no
controllers at all.

In the browser there is no route: a page on the same origin as the player, like the
sandbox, calls its `__pick` with a click's `clientX` and `clientY` in the player's page:

```js
const { hit, source, error } = iframe.contentWindow.__pick(x, y);
// source.hit.source: { file: "game.fun", line: 31, col: 5, in: "draw", code: "Scene.cube() |> …" }
```

The answer is `POST /pick`'s for a controller, seen through the detached camera when
there is one. 2D layers are hit too, before the scene they cover: `source.hit.layer`
says which, `position` is then in its camera's units and `distance` is 0. `file` is
the name alone, `game.fun` for the sandbox's `examples/pong/game.fun`; `path` is the
whole one, relative to the project on desktop (`src/game.fun`). One the project
doesn't have is Functor's own (`PartMR.fun`): the `stack` has the project's call. `error`
stands in for the route's `400`. Model files are always in `skipped`, as a browser
keeps no copy to test.

Not told apart: a sprite's image or text is hit where it is transparent, UI and the preview's
ghosts are not hit, and under a detached camera terrain is hit even where it isn't
drawn (it is only drawn in the game camera's view). Terrain lost entirely in
fog is hit too.

`__state()` in the same page is the browser's `GET /state`, playing or paused:

```js
const { frame, tts, model_revision, errors, clock, invariant, model, error } = iframe.contentWindow.__state();
```

After a seek it is the moment on screen. `__scrub.seek(n)` counts from zero, so it shows
`frame` `n + 1`. Keys sent with `__scrub.scheduleKeyInputs([{ frame, code, isDown }])` land on
their step while paused too; `frame` 0 is the next one.

### `POST /surface` — a hidden session's size (protocol v62)

A hidden session starts at 800×600. This gives it the shape of whatever shows
it, so a `/stream` fills its view:

```sh
curl -s -X POST $H/surface -d '{"width":1200,"height":700}'
# 1200x700
```

The size is in points, the space `/input` mouse coordinates are in; `/capture`
and `/stream` pixels are that times the display's scale. It holds from the next
frame, paused or not, and an open `/stream` goes on at the new size. A bigger
picture costs the game more GPU time.

`400` for a side outside 64–4096, a window on screen, a capture or
`--fixed-time` run, `--headless` and the headset.

### `POST /visitor` — the agent's character in the game (protocol v67)

Its character, Lop, comes to stand on a spot, as `POST /pick` answers it: on a floor, out from a
wall, or hanging from a ceiling, facing the player:

```sh
curl -s -X POST $H/visitor -d '{"type":"stand","position":[0,0,3],"normal":[0,1,0],"mood":"focused"}'
curl -s -X POST $H/visitor -d '{"type":"leave"}'
```

`mood` is `curious`, `focused`, `pleased`, `waiting` or `stuck`; `normal` defaults to
up. The body may be up to 4 MiB. `diff` is what the agent is changing, as a unified diff: while `focused`, the start
of its changed lines types itself above and below the character (made-up signs without
one). It stands about a sixth of the view tall, as seen when it was called; another
`stand` at the same position changes only its mood, diff and helpers (and `normal`, if given),
and one elsewhere moves it there. Things nearer the camera hide it, but not a 3D game's sprites, which it
covers. It moves on while the game is paused. Its drawing counts in the frame timings
(`/frames`).

`helpers` (v68; an earlier runtime refuses it) are the moods of the agent's subagents, such as
`["focused","curious"]`: each of the first three has a small character, Stilt, beside Lop. Every
`stand` gives the whole list; without it, they leave.

The shell draws it over the game's picture, in the window, `/stream` and the headset's
two views. The model, input log, replay and `/pick` never have it, and a `/capture` waits
for a frame without it. On the headset it leaves when another project loads.

`stand` is `400` without a rendered 3D view: `--headless`, side-by-side stereo, a 2D game,
a capture run, and a headset that isn't drawing (asleep, or its pose unknown).

### `POST /preview` — the extrapolation (protocol v39)

The timeline's **Extrapolate** switch (🔮, [time travel](time-travel.md)) for a
client that draws its own timeline, such as the desktop app's transport bar.
`{"extrapolate": true}` draws the shown frame's recorded past (cyan) and
predicted future (pink) into every rendered frame — so `/capture` and
`/stream` carry it — with the timeline's defaults: trail and strobe, 2 s each
way. The future is the current code run forward from the shown frame (a seek
included), replaying recorded input where there is some. `false` fades it out
and stops the work. Shell state only, like `/camera`: the model, input log
and replay never see it. The path fades in over 0.28 s of wall-clock time, so
wait that long before a `/capture` (or launch with `--preview-presence 1`).
Once a client has used `/preview`, it rather than `--trajectory`/`--strobe`
decides what is drawn.

Cost: one computation runs the game's step over the future at 1/60 s (120
steps for 2 s) and draws 40 samples of it and 40 of the recorded past. While
paused it is cached, and recomputed when the frame, the code or the history
changes, else every 30 frames; while playing about 10 times a second. Off,
there is none. A 400 under `--headless`
(nothing is rendered) and on the headset.

```sh
curl -s -X POST $H/preview -d '{"extrapolate":true}'
sleep 0.3
curl -s -X POST $H/capture -o future.png
```

### `GET /stream` — live frames (protocol v36)

One long response carrying a JPEG of each rendered frame, for showing a hidden
session in a page. The render loop only reads the framebuffer back (at the
same point as `/capture`), and only for a frame a client asked for;
flipping, scaling and encoding run on the connection's own thread. With no
client connected the stream costs nothing per frame. Desktop only: the
headset and `--headless` answer `503`.

| Parameter | Meaning |
| --- | --- |
| `w`, `h` | fit frames within this size, keeping the aspect ratio; frames are scaled down, never up (default: the framebuffer's size) |
| `q` | JPEG quality, 1–100 (default 80; below 90 chroma is subsampled 4:2:0) |
| `fps` | at most this many frames per second, at least 1 (default: one per rendered frame the client keeps up with) |
| `octet` | `1` serves the same bytes as `application/octet-stream` |

A malformed value is a `400`; unknown parameters are ignored, so an `<img>`
can reconnect with a cache-buster (`&t=…`). A slow client skips frames
rather than queueing them: uncapped, the next frame is read back while the
last one encodes, and one that waited more than 100 ms is skipped. A closed
connection ends the stream and frees its thread within a frame or two of the
next part (within a second while no frame renders).

By default the response is `multipart/x-mixed-replace; boundary=functor-frame`,
which an `<img src=…/stream>` shows natively. WKWebView's `fetch` rejects that
content type, so `?octet=1` sends the identical body as
`application/octet-stream` for a client that parses the parts itself. Each
part is:

```text
--functor-frame
Content-Type: image/jpeg
Content-Length: 98802
X-Rendered-Frame: 1234
X-Capture-Ms: 1762890000123.4

<JPEG bytes>
```

followed by `\r\n`. A multipart part no newer frame follows within 50 ms (or
one `fps` interval) is sent once more, headers unchanged, since a browser
`<img>` shows a part only when the next one arrives.
`X-Rendered-Frame` is the `rendered_frames` that `GET
/state` reports when answered on the frame the image shows; `X-Capture-Ms` is
the readback's Unix time in milliseconds, so a client on the same machine
measures latency as `Date.now() - X-Capture-Ms`. Other requests are served
while a stream is open.

```sh
curl -sN "$H/stream?w=1280&fps=30" -o /dev/null   # or <img src="$H/stream?w=1280">
```

### `GET /mirror` and `--mirror` — draw another session's frames (protocol v44)

`GET /mirror` answers with what a mirror draws: `{rendered_frames, tts,
view, scene}`, where `scene` is the frame on screen (as `/scene`), `tts` the
clock it was drawn at, and `view` the camera it was seen from — on a
headset, the frame's camera composed with the head between the eyes (`null`
while the head is untracked); on desktop, the camera on screen. The shell
only hands over shared pointers, outside the lockstep other requests
take; the compact JSON is written on the connection's thread. `503` before the
first frame, `413` past 8 MiB.

`run native --mirror <url>` runs no game logic: it polls `<url>/mirror`, at
most `--mirror-fps` times a second (default 20), one request at a time, and
draws each frame from its `view` at its `tts` (so render-time animation
matches). It polls only while someone sees it: a visible window, a
`--capture-frame` run, or a `/stream` client of a hidden session (so a
`POST /capture` of an unstreamed hidden mirror shows its last frame).
`--headless` has nothing to draw with and is refused. Input is
ignored; `POST /camera` moves only this session's view. Assets load from
the project directory, so run it in the same project. `/state.mirror`
reports `{source, watched, frames, fps, latency_ms, source_frame,
source_tts, view, error}` (`error` until a poll succeeds again: the source
is unreachable, too old, or its frame is too large). What the source's shell
draws itself is not in the frame: a headset's passthrough feed (the mirror
draws its stand-in room), its fused room mesh, and its link panel and toasts.

```sh
functor -d examples/vr-lab run vr &                     # the game on a headset, forwarded to :8123
functor -d examples/vr-lab run native --mirror http://127.0.0.1:8123
```

### `GET /input-log` — record a session's input (protocol v33)

The recorder's input log, read back: each retained step from state frame
`from` on (default all), with the clock it ran at and the sampled snapshot
its `sampledInput` received — the same shape as `/state`'s `input` (`null`
for a game without `sampledInput`). Step `N` produced the state `/state`
reported as frame `N`. Desktop and Quest serve it alike, so a driver can
record a worn session over `adb forward` and replay it on desktop through
`POST /input` + `/time advance`.

```jsonc
{"generation": 0, "branches": [], "oldest": 1, "newest": 3,
 "steps": [{"frame": 3, "tts": 0.05, "dts": 0.016666668, "input": {"held_keys": [], "xr": {...}, ...},
            "marks": [{"kind": "key-down", "label": "Right down"}],
            "events": [{"Key": {"code": 30, "is_down": true}}]}]}
```

`marks` (protocol v37) are the step's recorded edge events — keys, mouse
buttons, the wheel, the frame's last mouse move, UI and webview events — with
the `kind` and `label` the web timeline shows for them. Sampled snapshots and
touches are not marks. `events` (protocol v41) are all of the step's recorded
events but its snapshot, every mouse move included, as replay data.

`run native --replay-input <file>` replays a saved body under the project
it runs, which may be different code: it starts as `--paused` does, runs each
step at its fixed 1/60 s with its events fed before its tick (as
`--input-script` feeds a frame's) and its recorded `input` given to
`sampledInput` as it was, then pauses on the last step. Its steps are
silent, and looping sounds start once it is played on from there. Each step
must end at its recorded `tts`, or the run exits with an error. It refuses a
log whose first steps are gone, a step that was not one fixed step, and
events it cannot feed yet (touches, UI and webview events). The
desktop app replays a session's log this way under a task's old and new code,
then seeks, extrapolates and captures each (D38).

Retention is the time-travel window (up to 900 steps), so poll with `from` = the
last step you hold + 1; `oldest > from` means steps were lost. A changed
`generation` means history was replaced (a rewind, a project load): steps
from before it may not continue. `branches` (protocol v63) says where, for each
of the latest generations, newest last: the last step it shares with the one
before it, `0` for none. Keep steps up to the lowest of those since your last
read, or none if it lists fewer than you missed. `e2e/xr-fixture.mjs` records and replays this
as XR fixtures.

### `POST /seek` — scrub without branching (protocol v37)

`{"frame": N}` restores the state `GET /state` reported as frame `N` — model,
physics and clock time together, as the timeline's scrubber does — and pauses
there. Unlike `POST /rewind` it keeps the recorded future, so a client can
seek back and forth anywhere in `clock.recorded`. The first step
(`/time advance`) or `/time resume` from a seeked frame branches: the frames
after it are replaced, and `clock.generation` bumps. A frame outside the
window lands on its nearest end (the reply says so); with nothing recorded it
is a 400. Input posted while seeked belongs to the next step, as it does while
paused anywhere; a further seek discards it. A `POST /capture` sent after the
reply shows the seeked frame; `functor mcp`'s `capture_failure` turns the frames
before an `invariant` failure into a GIF this way.

`/state.clock` carries what a timeline bar needs to draw this: `paused`, the
`recorded` window, the `generation` its frames belong to, and
`program_revision`, which counts successful hot reloads (file-watch and pushed
alike). Poll it with `GET /state?model=0`, which skips serializing the model.

### `POST /reload-source` — network hot-reload (Functor Lang)

The body is the raw `.fun` source. The runner validates it and swaps the session with
**the model preserved** — the same semantics as the file-watch reload. A broken push
returns **400** with the rendered load error and keeps the old program running. A field of
the new `init` the kept model lacks is added to it, and to its recorded frames (rules: the
`functor-lang` skill); the reply names it: `` filled `eyeY` from the new `init` ``. Producers
whose logic isn't source-shaped (e.g. the `--replay` producer) also return 400. This is the
remote develop path: run the game on another machine or device
(`--debug-port <P> --debug-bind 0.0.0.0`), then push from the project dir:

```sh
functor -d mygame push <host>:<port>          # push once
functor -d mygame push <host>:<port> --watch  # re-push on every save
```

(`curl --data-binary @game.fun http://<host>:<port>/reload-source` works too.)

`functor run vr` uses `/load-project` for the initial push, so the headset
starts with the project's `init` model. Its watch loop then uses
`/reload-project`, preserving that live model across edits. Both routes carry
all sibling `.fun`/`.funi` modules, with the same file-as-module behavior as
desktop.

#### Declaring a same-file entry role (protocol v9)

A device session has no command line, so a project push declares which
same-file role to boot in the route's **query string** — the same two forms
functor.json and the web page's boot config carry:

```sh
curl -X POST --data-binary @project.json \
  'http://127.0.0.1:8123/load-project?module=Server'   # an inline `module Server { … }`
curl -X POST --data-binary @project.json \
  'http://127.0.0.1:8123/reload-project?prefix=server' # serverInit/serverTick/…
```

The runtime **re-resolves** the role against each pushed program, so an edit
that renames or deletes the block fails with an error naming it and the old
program keeps running — under the role it was already running.

Declaring nothing is not the same as declaring the plain contract: a push with
no role query leaves the role already in force alone (so `functor push` and the
MCP tools need no revision), while `?prefix=` explicitly selects the unprefixed
contract. `functor run vr` always declares, including `?prefix=` for a plain
project. A pre-v9 runtime ignores the query and boots the unprefixed contract;
a role declared twice, or one that is not an identifier, is a **400**.

### `POST /reset` — start over from `init` (protocol v58)

A hot reload keeps the model and fills the record fields it lacks, but an edit
that gives a field another shape, or adds one to the records in a list, can
fail every step (`/state.errors.failing`) until the game starts over.
`POST /reset` (no body) does that without a relaunch, keeping the code:

```sh
curl -X POST http://127.0.0.1:8123/reset
```

It is `/load-project` of the program already running:

- **Model**: `init` again. Unchanged top-level values are reused, as on a hot
  reload, so a heavy decode does not run again.
- **Physics, effects, subscriptions, connections**: the physics world is
  rebuilt from `init`, pending effects and requests are dropped, open
  connections close, a recording microphone is cancelled, and subscription
  timers start over.
- **History**: `tts` and `frame` restart at 0 and the recording is a new
  `clock.generation`, so `/rewind` and `/seek` cannot reach a frame from before
  the reset.
- **Step errors**: cleared, as on a load; `reload.last.first_step_ok` is
  omitted afterwards.
- **Clock**: unlike `/load-project`, a paused clock stays paused (`paused_by`
  kept), so the game waits for the agent's next step. As on a `--paused`
  launch, the first rendered frame still runs one zero-`dt` step to settle
  `init` (a step already queued stands in for it).
- **Code**: the sources the session runs (`GET /project`), so a broken save on
  disk doesn't stop a reset.

A load or reload still in flight refuses it (**400**). One caveat: a top-level
value that reads the physics world is evaluated before the old world goes, as on
`/load-project`. A pre-v56 runtime
answers **404**. `functor mcp` exposes it as the `reset` tool.

### `GET /project` — read the running sources back (protocol v5)

The reply is a JSON array of `[path, source]` pairs, entry first — exactly the
body `/reload-project` accepts, so the two compose:

```sh
curl -s http://127.0.0.1:8123/project | jq -r '.[0][1]' > game.fun
```

After a `/reload-source` or `/reload-project` push, this is the only place the
program's current source exists: the runtime is running text that may never
have been written to a file (an agent authoring over the wire, the browser
sandbox). It reports the PROJECT's own modules — bundled prelude/stdlib modules
are excluded — by file name. A producer whose logic is not source-shaped
(`--replay`) answers **501**, and a pre-v5 runtime answers **404**.

`functor mcp`'s `save_project` tool is built on it (docs/mcp.md).

### The embedder transport (protocol v11)

A runtime started with `--net-transport embedder` opens **no socket**. Its
persistent-connection traffic — everything `Sub.listen`, `Sub.connect`,
`Effect.send` and `Effect.close` produce — stays queued for the debug client,
and inbound events arrive from it. **The client is the network.** The default is
unchanged (`--net-transport sockets`): the runner dispatches to the real
tungstenite host exactly as before, and both endpoints below answer **409**,
because draining there would steal the real dispatcher's commands and
delivering there would inject events no peer sent.

This is the native half of the seam the web runtime already has
(`window.__functorNetTransport = "embedder"`, and the browser coordinator in
`site/src/net-coordinator.ts`). Natively, "the embedder" is whatever process
drives the debug server — for `functor mcp`'s session groups, that is the MCP
host itself (docs/mcp.md).

**`GET /net/outbound`** returns and CONSUMES the queued commands, as the
versioned `ConnCommand` JSON every host consumes (serde's externally-tagged
representation, byte payloads included):

```jsonc
[ {"Listen":  {"key":"127.0.0.1:9101","addr":"127.0.0.1:9101"}},
  {"Connect": {"key":"ws://127.0.0.1:9101/orbs","url":"ws://127.0.0.1:9101/orbs"}},
  {"Send":    {"conn":1,"payload":[102,117,110,58]}},
  {"CloseConn": {"conn":1}},
  {"CloseKey":  {"key":"127.0.0.1:9101"}} ]
```

**`POST /net/deliver`** takes a JSON array of events, the shape mirroring the
four producer push methods one-for-one (`key` is the routing key of the
`connect`/`listen` the event belongs to; a message is TEXT, as a real WebSocket
hands it over):

```jsonc
[ {"kind":"connected",    "key":"ws://127.0.0.1:9101/orbs","conn":1},
  {"kind":"message",      "key":"ws://127.0.0.1:9101/orbs","conn":1,"text":"hi"},
  {"kind":"disconnected", "key":"ws://127.0.0.1:9101/orbs","conn":1},
  {"kind":"error",        "key":"ws://127.0.0.1:9101/orbs","conn":1,"message":"…"} ]
```

The two directions use different shapes on purpose: egress is the already
versioned logic↔shell type, and ingress mirrors the push methods it feeds. A
negative `conn` is a **400** (it would reach the game as `u64::MAX`), and so is
a malformed batch — neither reaches the runtime loop.

Delivery is **synchronous**: each event folds through `update` before the
response, so a `200` means the model has already absorbed the batch. That is
what lets a driver route a packet and then step, and know the step saw it.
`pending_net` therefore stays 0 on this transport — nothing waits in a shell
channel.

HTTP requests (`Effect.httpGet`/`httpPost`) are still sent; `--offline` fails
them unsent instead (`Net.Failure`), as a replay of a run should.

`--net-transport embedder` without `--debug-port` is refused at startup: with no
client there is nothing to drain the queue or deliver into it, so the game's
network would silently be a black hole with an unbounded backlog behind it.

The device runtime answers 409 for both: a Quest session's network is a real
socket to a real peer, with no coordinator behind adb.

### Project asset sync

Source and assets remain separate operations. `POST /reload-asset` carries one
file: a big-endian four-byte UTF-8 path length, that many path bytes, then the
raw asset bytes. Paths are forward-slash, project-relative locators with no
`.`/`..` segments. One file may be up to 256 MB. The envelope may also
arrive in parts, in order (protocol v40):
`POST /reload-asset?upload=<id>&offset=<bytes so far>&total=<envelope bytes>`,
each body the envelope's next bytes; a part at offset 0 starts the upload
(replacing an unfinished one), a part out of order is 409, and the last part
is answered as a whole upload. `functor run vr` sends parts of at most 8 MiB,
so a file fits a device link's 16 MiB frame. After uploading added or
changed files, `POST /sync-assets` receives the complete current path list and
evicts uploads deleted on the host.

`functor run vr` performs this automatically for every project file: models,
textures, sounds, and data that `File.bytes`/`File.exists` read from the
upload cache on the device. (`.gltf` models with external URI dependencies
remain a renderer limitation and are not synchronized.) It scans recursively,
excluding hidden paths, the generated root `dist/` tree, `target/`,
`node_modules/`, and symlinks resolving outside the project, and caps the push
(`--max-file-mb`, default 64; `--max-push-mb`, default 512). The initial sync
finishes before `/load-project`, so top-level `File.bytes` sees the files. The
watch loop fingerprints metadata and reads large bytes only when a file
changes; any synced change also triggers `/reload-project` (model preserved),
so top-level `File.bytes` bindings re-read it.

Files the device lacks (`external` prefixes, which are never pushed, or
anything else not pushed) come from the host on demand (protocol v24). A read
the device can't satisfy fails like a missing file, so `File.exists` is false
for a moment, and is queued; it never blocks the game. `run vr` polls
`GET /project-files` off its watch loop, resolves each path as desktop does
(the project folder, or an `external` mapping to a folder or zip), answers
through `POST /project-files` (whole files, up to about 64 MB per round), then reloads the game
once. A load that failed on a missing file loads again after the fetch. The
device keeps fetched files in app storage (1 GB, least recently used out)
under the host's version (size + mtime, or a zip entry's crc + size), so the
next session confirms them (`current`) instead of resending. Replies from
another `run vr` session are refused (409). When no host has polled in 5 s, a
miss says `functor run vr` isn't connected. `/load-project`'s `dir` makes the
device resolve `File.bytes` from the entry's folder, as desktop does.
Replacing an upload evicts cached model/texture/skybox decodes so the next
frame uses the new bytes. The TypeScript SDK exposes the same flow as
`client.reloadAsset(path, bytes)` and `client.reloadAssets(files)`. It also
distinguishes `client.loadProject(files)` (new `init` model) from
`client.reloadProject(files)` (model preserved).

Sound bytes participate in transport/cache synchronization, but the Quest
shell does not yet have an Android audio-output host. They therefore do not
drive `Sub.assets` or play yet; audio output remains a separate device-runtime
milestone.

## Two workflows

**Observe a human playing.** Leave the clock on wall-clock and poll:

```sh
curl -s localhost:8077/state | jq        # frame, time, model
curl -s localhost:8077/scene | jq .camera
curl -s -X POST localhost:8077/capture -o frame.png
```

**Drive the game (LLM / test plays it).** Pin the clock, act, step, observe — a
deterministic loop:

```sh
H=localhost:8077
curl -s -X POST $H/time  -d '{"type":"set","tts":0}'             # pause
curl -s -X POST $H/input -d '{"type":"key","key":"up","down":true}'
curl -s -X POST $H/time  -d '{"type":"advance","dts":0.016}'      # step one frame
curl -s $H/state | jq .model                                     # see the effect
curl -s -X POST $H/capture -o step.png
```

## Tooling

A typed TypeScript SDK over these endpoints (single-client + a multi-client lockstep
session for simulating multiplayer games) lives in `tools/functor-sdk`. A client can
point at either `http://127.0.0.1:8077` (desktop) or the adb-forwarded
`http://127.0.0.1:8123` (Quest) without changing API calls.

An **MCP server** over the same endpoints ships as `functor mcp` — sessions,
state, scene, capture, input, time, and rewind as standard tools for coding
agents (docs/mcp.md).

## Multiplayer simulation

`functor mcp` can launch every role of a multi-entry project as a session group
on `--net-transport embedder`, making the MCP host process the network with no
sockets open. Use `step_all` for ordered producer → authority → observer rounds,
`wire_log` for the routed packets, and each session's structured `/state` model
for assertions. See [`docs/mcp.md`](mcp.md#running-a-multiplayer-session) for the
socket-backed flow and the hermetic coordinator flow.
