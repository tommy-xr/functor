# `functor mcp` — MCP over the debug runtime

`functor mcp` is an [MCP](https://modelcontextprotocol.io) server: it exposes the
[debug runtime](debug-runtime.md) — launch a game, read its model, pause it,
inject input, step the clock, capture a frame — as standard tools, over stdio
or [loopback HTTP](#serving-over-http).

The capability is not new; the *interface* is. A trusted local MCP agent can
launch or attach to a game, then use `run_game_code_unsafe` to observe, drive,
wait, assert, and return evidence in one ordinary JavaScript function. The
individual tools expose the same lower-level operations for one-off use and
clients without Node.js.

It is a plain HTTP client of the runtimes and lives in the CLI. Its runtime-side
additions are `GET /project` (the read half used by `save_project`) plus the
protocol-v8 `cancel` command that lets bounded stepping or submitted SDK code
abort without leaving queued steps behind. The code runner snapshots input and
restores only the key/button levels touched by an unsuccessful run.

## Registering it

With Claude Code:

```sh
claude mcp add functor -- functor mcp
```

For any other MCP client, the generic stdio-server config shape is:

```jsonc
{
  "mcpServers": {
    "functor": {
      "command": "functor",       // or an absolute path to the binary
      "args": ["mcp"]
    }
  }
}
```

`functor mcp` speaks JSON-RPC on **stdout**, so it takes no `-d` and prints
nothing else there — each game names its own directory when it is launched, and
a launched runtime's own output is captured rather than inherited.

`--attach <url>` (repeatable) registers an already-running debug runtime at
startup, exactly as `connect_game` would, so the game tools work immediately:
`functor mcp --attach http://127.0.0.1:8077`. A URL that answers as something
other than a Functor debug runtime is a startup error naming it. One that does
not answer at all (refused, no answer within 5 s, or a device tunnel's 502–504:
a stopped game, a headset that is away) still gets its session: each tool call
on it fails with why until it answers, then it works. Attached sessions are never
killed on shutdown.

`--no-unsafe-code` leaves out [`run_game_code_unsafe`](#unsafe-sdk-code-in-a-node-child):
it is not listed, and a call to it is refused (`tool not found`); so is
`node_runtime`. A host that
holds its agent to a sandbox passes it, since that tool runs arbitrary Node.js;
the desktop app always does.

## Serving over HTTP

`functor mcp --http <port>` serves the same tools over MCP streamable HTTP,
plus [`app_context`](#app_context), for a host that runs the server as a child
and hands its URL to an agent:

```sh
FUNCTOR_MCP_TOKEN=$(openssl rand -hex 32) functor mcp --http 0 --attach http://127.0.0.1:53498
# stderr: [mcp] listening on http://127.0.0.1:61234/mcp
```

- **Loopback only.** It binds `127.0.0.1`; `0` picks a free port. Exactly one
  `[mcp] listening on <url>` line on stderr gives the real URL; stdout carries
  nothing.
- **Bearer token.** `FUNCTOR_MCP_TOKEN` (visible ASCII) is required — never a
  flag: argv is visible to other local users; starting without it is an error.
  Every request must send `Authorization: Bearer <token>` (the token exact, the
  scheme in any case) or gets `401`. The token is not
  passed on to launched games or the Node code runner.
- **`Host` check.** Requests whose `Host` is not loopback (`localhost`,
  `127.0.0.1`, `::1`) get `403` from `/mcp`, against DNS rebinding.
- **Sessions are shared.** Every MCP connection sees the same game sessions.
- **Common tools load up front.** `app_context`, `get_state`, `step`,
  `resume`, `send_input`, `capture_frame`, `language_guide`, `api_reference`,
  `show_view`, `present`, `task_change` and `report` (each where it is
  served) carry `_meta: {"anthropic/alwaysLoad": true}`, so
  Claude Code offers them without a tool-search turn; other clients ignore it.
- **Lifecycle.** The server stops on SIGINT/SIGTERM (Ctrl-C on Windows) or when
  its **stdin reaches EOF** — the convention for a child, which works on every
  OS: the host must pipe stdin and hold it open, and closes it (or dies) to stop
  the server. An inherited `/dev/null` (`< /dev/null`, a GUI launch, a
  non-interactive background job) therefore stops it at once; a terminal is not
  watched. Shutdown kills launched games; attached ones
  keep running.

### `app_context`

An embedding app tells the agent what its user is looking at by `PUT`ting a
JSON **object** to `/app-context` on the same server (same token; at most
64 KiB, else `413`; a non-object is `400`). Each `PUT` replaces the last. The
`app_context` tool returns `{"context": <that object>}`, or
`{"context": null, "note": "none set: …"}` before any `PUT`. Over stdio, where
nothing can set it, the tool does not exist. The app owns the keys; for example:

```sh
curl -X PUT -H "Authorization: Bearer $FUNCTOR_MCP_TOKEN" \
  -d '{"view": "game", "file": "examples/counter/game.fun", "session": "s1"}' \
  http://127.0.0.1:61234/app-context
```

### View tools (`--app-url`)

`--app-url <url>` (with `--http`) adds `show_view`, `present`,
`list_projects`, `open_project` and `open_draft_pr`, which forward to the embedding app: each call `POST`s a JSON request to `<url>`
with `Authorization: Bearer $FUNCTOR_MCP_APP_TOKEN` (a second secret, from
the environment only, never passed on to launched games or the Node runner)
and returns the app's answer. The URL must be `http://` on loopback. Without
the flag the tools are not listed, over either transport.

| Request (`POST <url>`) | From |
| --- | --- |
| `{"op": "show", "view": <view>}` | `show_view` |
| `{"op": "present", "steps": [{"title", "note"?, "view": <view>}, …], "summary"?, "notes": […], "evidence": [{"ran", "result", "ok"}, …]}` | `present`, 1–8 steps; the rest is the run's report on its change |
| `{"op": "list_projects"}` | `list_projects`: the projects the app can switch to |
| `{"op": "open_project", "path"}` | `open_project`, a path `list_projects` gave. Before forwarding it, the server forgets its attached sessions, cancels connects in flight and refuses their URLs to later connects: once the app switches, its game is another project's, maybe at the same URL. Only an explicit refusal lifts that, so the agent can reconnect |
| `{"op": "draft_pr", "worktree", "title", "body"}` | `open_draft_pr`: the app pushes the `app/feedback-*` branch in `worktree`, a worktree of its `functor_repo`, and opens a draft PR; up to 150 s |

A `<view>` is `{"kind": "file", "path", "lines"?: [first, last]}` (1-based,
inclusive), `{"kind": "changes", "path"?}` or `{"kind": "game"}`; paths are
relative to the project. Malformed input (an unknown field or kind, a bad
line range, a step count outside 1–8) is refused before anything is sent.
The app answers `200` with `{"ok": true|false, "message": "…"}`: `message`
becomes the tool's text, an error when `ok` is false. Any other answer, no
answer within 5 s (150 s for `open_draft_pr`), or no app at all is a tool error.

### Review tools (`--review`)

`--review <brief>` (with `--app-url`; not with `--attach`) serves a
**review**: a separate agent that reads a change and writes the report the
user decides from. Besides `language_guide` and `api_reference` it has no
other tool: nothing that writes project files, runs a game (launching one
can rewrite a stale generated `assets.fun`) or code, or shows views is
listed or callable. Two tools of its own, both loaded up front:

| Tool | What it does |
| --- | --- |
| `task_change` | Returns the brief file as written: the app's account of the change (the request, what the agent did, the files and the diff, the evidence so far). |
| `report` | `POST`s `{"op": "report", "summary", "notes": […], "evidence": [{"ran", "result", "ok"}, …], "steps": [{"title", "note"?, "view"}, …]}` to `--app-url`, answered as the view tools are. `steps` (0–8) are highlights. |

### Reserved tool names

An embedding agent runner may reserve tool names for its own reporting and
approval tools and hide calls to them from its event stream. This server
therefore never exposes `report_status`, `report_evidence`, `report_result`,
`approve` or `merge_pr`; a unit test enforces it.

## The tools

For trusted local coding-agent automation, use `launch_game` or `connect_game`
once and make `run_game_code_unsafe` the default composition surface. One code
call can observe, drive, wait, assert, and return evidence without a long
sequence of MCP round trips. The individual observation and driving tools
remain useful for one-off operations, clients without Node.js, and debugging the
lower-level protocol. Do not expose the unsafe code runner to untrusted callers.

**Sessions.** The server manages N concurrent games at once. A session is a base
URL plus, when the server launched it, the child process. State-changing calls
on one session share an async operation gate: an overlapping call waits for the
active call to finish, then runs without interleaving. This is mutual exclusion,
not a promised FIFO sequencer; relative waiter order is unspecified. Cancellation
while queued stops waiting and prevents the mutation. Once a mutation acquires
the gate, it runs to its operation boundary even if its MCP response is
cancelled. Acquired `step` and submitted-code calls have a 120-second active
deadline that progress does not extend; it is checked between operations and
step polls, while an in-flight request retains its 30-second request timeout.
Direct Node-child shutdown has a separate 2-second bound, and failed-code safety
cleanup has one aggregate 30-second bound, so confirmation may extend the tool
response beyond the active deadline but cannot hold the gate indefinitely. An
owned stop also ends an active step/code run at its next polling boundary before
taking the gate. Before an aborted operation releases the gate, it cancels the
accepted step queue; a code failure snapshots current input and transitions only
SDK-touched key and mouse-button levels that differ from their pre-run baseline.
If either cleanup cannot be confirmed before its bound, the exact URL is
quarantined: every alias rejects further mutations. Stopping an owned session
waits at most 5 seconds to confirm process termination and clears its tombstone
only on success. An unconfirmed termination removes the unusable closing
session records but preserves the URL tombstone. Merely detaching an attached
id cannot prove cleanup; restart both that runtime and this MCP server before
reconnecting. `list_sessions` exposes
session flags plus quarantined URL tombstones with no remaining id; read-only
state/scene/trace calls remain available for diagnosis.
Exact normalized base-URL aliases created by this MCP server share the same
gate, while different exact URLs continue concurrently. `connect_game` reserves
that gate before discovery, so it cannot race stop and insert a dead alias
afterward. Normalization currently removes trailing `/` only, so hostname aliases
such as `localhost` versus `127.0.0.1` are not recognized, and direct HTTP
clients outside this MCP process are not coordinated. Read-only
`get_state`/`get_scene`/`get_trace` calls do not take the gate.

`stop_game` marks closing before it waits for the gate and completes cleanup
after that mark even if its MCP response is cancelled. Stopping an attached
session closes/removes only that id and leaves other aliases valid. Stopping an
owned session closes the owner, every exact-URL alias, and any pending connect;
keeps those closing records through child kill/wait; then removes the group.
New and already-queued mutations on a closing id reject without runtime I/O.

| Tool | What it does |
| --- | --- |
| `launch_game` | Spawn a game as a child on a free port and return its session id. The project comes from `dir` **or** from `files` — the whole project inline (see below). `entry` names the ROLE, for a project whose `functor.json` declares `entries` (`"server"`, `"client"`; default `client`, or the sole entry) — one session per role. `mode` is `hidden` (default) or `headless`. `paused: true` starts the clock paused on frame 0; `tts` also pins it to that time before the call returns (see [Starting paused](#starting-paused)). The response carries `protocol_version`; pass `discovery: true` for the full endpoint index. |
| `connect_game` | Attach to a runtime this server does **not** own (a human's `functor develop` on port 8077, someone else's `--debug-port`, or an adb-forwarded Quest). |
| `app_context` | HTTP only. What the embedding app's user is looking at (view, file, session), as the app last supplied it — or `null` when none is set. See [`app_context`](#app_context). |
| `show_view` / `present` | `--app-url` only. Show the user one view in the embedding app, or a walkthrough of steps. See [View tools](#view-tools---app-url). |
| `list_projects` / `open_project` | `--app-url` only. List the projects the embedding app can switch to; switch it to one when the user asks. See [View tools](#view-tools---app-url). |
| `open_draft_pr` | `--app-url` only. Have the embedding app push a Functor feedback branch and open it as a draft PR. See [View tools](#view-tools---app-url). |
| `task_change` / `report` | `--review` only. Read the change to present; write the decision page's report. See [Review tools](#review-tools---review). |
| `list_sessions` | Every session: id, url, owned/attached, and whether it currently answers. |
| `stop_game` | Kill a launched game and close its exact-URL aliases/pending connects; merely forget one attached id. |

**Observing.**

| Tool | What it does |
| --- | --- |
| `get_state` | `frame`, `tts`, `pending_steps`, `model_revision`, `pending_net`, viewports, sampled `input`, and the model — the structured JSON view (the default read; `model_debug` is the Debug text). `invariant` (`{frame, recorded, message, gif?}`) is the latest settled failure of the game's `invariant` and the frame it was observed in; it paused the clock (`clock.paused_by: "invariant"`) unless the clock was already pinned. A desktop game with a window (`hidden` counts) writes a GIF of the steps up to it, and `gif` is its path once written. See [`/state`](debug-runtime.md) for when it is kept, cleared or dropped. |
| `get_scene` | The camera, scene graph, and lights `draw` produced. Pure data, so it works headlessly. `summary: true`, or `kinds` or `limit`, answers node counts and a bounded list of nodes instead ([shape](debug-runtime.md#bounded-reads-protocol-v71)). |
| `get_ui` | The controls the game shows, in its `ui` and its `webview`: kind, label, whether each is enabled, and the `event` and `slot` that use it with `send_input` ([shape](debug-runtime.md#get-ui-protocol-v72)). Works headlessly. `kinds` and `limit` narrow it. |
| `get_physics` | The physics bodies by the game's tags — kind, pose, velocity, asleep, grounded — and the pairs touching now, one of each dynamic ([shape](debug-runtime.md#get-physics-protocol-v73)). `tags` and `limit` narrow both. |
| `get_trace` | The paused inspector trace: every entry point's binder and variable values for the last real frame. Pause first. `summary: true`, or `entries`, `fields` or `limit`, answers a bounded list of the calls instead. |
| `get_frames` | The last `last` frames' stage times (µs) and counters (`GET /frames`), plus p50/p99/max per stage. |
| `get_spikes` | Frames over the spike threshold, each naming the stage that dominated, with up to 4 frames either side (`GET /spikes`). |
| `profile_functions` | Time per `.fun` function over the next `frames` (default 120), the most time in the function alone first (`POST /profile`). Not while paused. |
| `capture_frame` | A PNG of the next rendered frame, returned as an MCP image block, then text `{frame, label?}`: the game frame shown and your name for it. `frame` waits for that game frame or later (the `frame` `step` returned; fails after 8 seconds without it; calls on a session run one at a time, so `step` first); `label` is kept to letters, digits, `.`, `_` and `-`, at most 64. Plus the error as text while the game is failing. |
| `capture_failure` | How the game's `invariant` failed, for a runtime that wrote no `invariant.gif` (a Quest, an older one) or to include `ui` and `webview` overlays: writes `invariant-<frame>.gif`, the last 120 recorded steps (two seconds at 60 Hz) up to the failure, held and outlined in red, and `invariant-<frame>.png`, the failing frame at full size. Returns `{gif, png, frame, message}` with absolute paths, and the PNG as an image block; `step_error` names the first frame shown in which the game was failing, whose picture may be stale. `dir` defaults to one under the system temp directory. It redraws the recording through `POST /seek`, so nothing is simulated or branched, and leaves the session paused on the frame it showed, without any input sent since that frame. A failure no recorded step holds (`recorded: false`: input while paused, or a failing `init`) is refused before anything changes; `capture_frame` shows it while it is on screen. |
| `wire_log` | Every packet the coordinator routed for a session group, as data: `{seq, frame, at_ms, from, to, conn, kind, size, payload_text}`, with `since` / `limit` / `link` / `direction` filters. Group sessions only. |

**Driving.**

| Tool | What it does |
| --- | --- |
| `pause` | Pin the clock (defaults to the current `tts`), so nothing advances on its own. |
| `step` | Run 1–10,000 `frames` of finite positive `dts` each, **wait for them to land**, and return the fresh state. |
| `step_all` | Step several sessions one round, strictly sequentially, in the order given — the multiplayer lockstep primitive. See [Running a multiplayer session](#running-a-multiplayer-session). |
| `launch_session_group` | Launch every role of a multi-entry project at once, wired to each other by **this process** — no sockets. `paused` / `tts` start every role as `launch_game`'s do. See [The coordinator: this process is the network](#the-coordinator-this-process-is-the-network). |
| `resume` | Follow wall-clock time again. |
| `send_input` | Inject one `POST /input` command verbatim — key, mouse move/wheel/button, `ui_event`, or an `xr` sample. |
| `rewind` | Restore model + physics to a recorded frame, as `get_state` numbers `frame` (it pins the clock first, as `/rewind` requires). |
| `reload_source` / `reload_project` | Hot-reload the entry, or every sibling module, with the live model preserved; fields it lacks are filled from the new `init`. |
| `reset` | Start the game over from its `init`, keeping the code (`POST /reset`): for a model a reload left in a shape the code no longer reads. |
| `node_runtime` | Which Node.js `run_game_code_unsafe` will use: `{command, path, version}`, or an error saying what is wrong with it and how to fix it. Needs no session. Absent under `--no-unsafe-code`. |
| `run_game_code_unsafe` | Run a JavaScript function against an injected game SDK in a local Node child, returning its JSON value, SDK-call trace, logs, captures, and final state. This is deliberately RCE-equivalent; see below. Absent under `--no-unsafe-code`. |

**Authoring.**

| Tool | What it does |
| --- | --- |
| `init_game` | Scaffold a project on disk — the same files `functor init` writes. `template` is any name `functor init --list` prints (default `"3d"`). Never overwrites; its `dir` goes straight into `launch_game`. |
| `save_project` | Write a session's **current** source to a directory, with the `functor.json` it booted with — so a multi-entry (multiplayer) project keeps its roles. The sources come from the RUNTIME (`GET /project`), so they include every wire-only edit. Refuses a directory that already holds a project unless `overwrite`. |

**Learning the language and the API.** Two session-free tools, and they are
different halves: `language_guide` is the LANGUAGE (how to write `.fun` at all),
`api_reference` is the prelude API (what `Scene.cube` takes and returns).

| Tool | What it does |
| --- | --- |
| `language_guide` | The Functor Lang language guide — syntax, semantics, modules, the `init`/`tick`/`draw` game contract, hot-reload rules. No args returns the table of contents plus the quick facts; `section` returns one section's full text. |
| `api_reference` | Search the embedded `.funi` prelude — the same reference `functor docs` renders — by name, qualified path (`Scene.cube`), signature, or doc text. `module` narrows to one module, and lists all of it when `query` is omitted. **No session needed**: it answers before any game is launched. |

`language_guide` exists because Functor Lang is **not** F# or OCaml, and an
agent that guesses from those habits writes parse errors: assignment is `:=`,
pipelines are thread-*last* (`x |> f(a)` is `f(a, x)`), `if/then/else` is only
an expression, and there are no loops and no `<>`. Claude Code agents get this
from the repository's `functor-lang` skill; over MCP, every other client gets
the same text.

It **is** that skill: `.claude/skills/functor-lang/SKILL.md` is embedded in the
binary verbatim and split into sections by its own markdown headings, so there
is no second copy to rot — the skill is already required to track the language
(`CLAUDE.md`), and this surface follows it automatically. Sections are named by
their slugged heading (`syntax-subset`, `semantics-rules-that-will-bite-you`); a
unique fragment (`"game contract"`) resolves too, and an unknown or ambiguous
one comes back as a teaching error naming the candidates. A section runs to the
next heading of **any** level, so a subsection is fetched on its own rather than
inflating its parent — a parent that has any ends with a `Continues in:` line
naming them. Nothing is truncated: the section is the narrowing, exactly as a
`module` listing is for `api_reference`.

```jsonc
language_guide {}                                // TOC + the quick facts
language_guide { "section": "syntax-subset" }    // that section, verbatim
```

API matches come back best-first — the item's own name, then its qualified path,
then its signature, then its prose — capped at 20 per search, with a line
saying so. A `module` listing is never capped: the module is the narrowing.
An unknown module, or a search with neither a query nor a module, answers with
the list of prelude modules rather than an empty result.

Two semantics are worth internalizing, because they are what make the loop
deterministic rather than racy:

- **`step` waits.** `POST /time advance` only *queues* steps. `step` polls until
  `pending_steps` is 0 before returning, so a caller can never read a
  half-landed batch. A batch (`frames > 1`) runs up to 8 ticks per rendered
  frame, so it has proportionally fewer input/network/render points — step one
  at a time when the game must see input or I/O between steps.
- **Order is the semantics for a networked group.** `step_all` steps sessions
  sequentially in the order given — producer → authority → observer — because
  stepping them concurrently makes packet arrival a race. See
  [Running a multiplayer session](#running-a-multiplayer-session).
- **Input is level state.** A key, a held mouse button, and an injected XR sample
  stay in force across steps until released or replaced. That is how a paused
  session is scripted: press, step a few frames, release.

Runtime errors come back as tool errors carrying the runtime's own message — a
`/input` 400 explaining a misspelled field, a `/reload-source` 400 with the
rendered load error, a `/time` 409 naming a `--fixed-time` pin.

`launch_game` and `connect_game` both require **debug protocol v8 or newer**
(`docs/debug-runtime.md`), and say so if the runtime is older. Earlier runtimes
lack at least one guarantee the tools rely on: waited batched steps, structured
model state, running-project reads, or safe queued-step cleanup. This
matters most for a device APK, which versions independently of the CLI — rebuild
it from the same Functor version.

Launched games are killed when the server stops, whether its client closes
stdin or signals it (SIGTERM/Ctrl-C). Attached ones are always left running.

## Unsafe SDK code in a Node child

`run_game_code_unsafe` follows the same model as Playwright's code-running
tools: submit one ordinary JavaScript function, and the server injects a
session-bound `game` object:

```js
async (game) => {
  await game.pause();
  await game.pressKey("3");

  const settled = await game.stepUntil(
    (state) => state.model.enemies.length > 0,
    {
      maxFrames: 120,
      dts: 0.016,
      description: "the first enemy to spawn",
    },
  );

  console.log("spawned", settled.model.enemies.length);
  return {
    frame: settled.frame,
    enemies: settled.model.enemies.length,
  };
}
```

The request puts that function in the `code` string and may set `timeout_ms` up
to 120,000. `include_final_state` defaults to `true`; set it to `false` when
the function already selects its evidence into `return_value`. The parent still
takes the final `/state` snapshot, but returns only a
`final_state_summary`—frame/time, pending steps, held input, and model JSON byte
size—instead of retaining the structured model and `model_debug`. The string is
JavaScript evaluated by Node, not a TypeScript source file, so omit type
annotations. Node.js 20 or newer must be installed; `FUNCTOR_NODE` can point to
a non-default executable. The server checks it once, in the background at
startup, and `node_runtime` reports what it found before any game is launched:

```json
{"command": "node", "path": "/opt/homebrew/Cellar/node/22.20.0/bin/node", "version": "v22.20.0"}
```

If Node is missing, too old or does not start, `node_runtime` and
`run_game_code_unsafe` fail naming the executable (and version) selected and the
fix, before running submitted code or mutating the game; the other tools are
unaffected. A failure is checked again on the next call, so a Node installed
later is picked up; changing `FUNCTOR_NODE` needs a restart.

The injected object mirrors the standalone `@functor/sdk` method surface within
the runner's documented bounds: observation, clock, input, project reload,
asset reload, rewind, and capture methods are available. Its
`stepUntil(predicate, options)` helper checks current state, then advances one
fixed frame at a time until an ordinary sync or async callback returns true. It
defaults to 600 frames, caps `maxFrames` at 10,000, and throws a teaching error
on exhaustion. Its polling is recorded as ONE trace entry (below); pass
`trace: "steps"` to record each `state`/`step` call instead. `waitForState`
polls a running game without advancing it. The child JSON protocol caps one
decoded asset at 8 MiB; standalone SDK binary uploads may be larger.

The child sends each SDK call to the Rust parent over reserved line-delimited
stdout; ordinary stdout writes become captured logs. The parent performs the
existing typed debug-runtime requests while holding the session's operation
gate. The tool returns the function's
JSON-serializable value, captured console logs, a structured trace of the SDK
calls that actually ran, capture metadata plus PNG image blocks, and either the
fresh final state or its compact summary. A `stepUntil` poll appears as one
`"method": "stepUntil"` entry, in call order, whose `polling` object gives the
`reason` (`satisfied`, `exhausted`, `predicate_threw`, or `error`), fixed
`steps` taken, `simulated_s`, underlying `calls`, and `last_seq`; `result`
summarizes the last observed state and `error` explains any non-`satisfied`
end. `calls_executed` still counts every underlying call, and SDK calls the
predicate itself makes are recorded individually. Clients that parse per-step
polling entries should pass `trace: "steps"`. For trusted automation, the trace is
useful validation evidence: loops, branches, and dynamic polling appear as
their concrete calls without inventing a second serialized plan language. It is
not an attestation against hostile submitted code, which already has
RCE-equivalent authority and can deliberately spoof child protocol output.

The `unsafe` suffix is literal. Submitted code is arbitrary local Node code:
it can import modules, access files and environment variables, use the network,
and start processes with the same operating-system authority as
`functor mcp`. The child-process boundary contains a Node crash and lets the
parent kill that direct child on timeout, cancellation, or `stop_game`; **it is
not a security or process-tree sandbox**. A subprocess deliberately started by
submitted code can outlive the Node child. Use this only with MCP clients
already trusted with equivalent developer-machine access. Never expose it to
untrusted network clients. A hosted or multi-tenant service needs a real
container/VM boundary and a narrow, credential-free game proxy.

Execution is ordered but not transactional. Syntax failure happens before code
starts, but a later throw cannot roll back model, physics, UI, or effects from
steps that already landed. On throw, timeout, MCP cancellation, or stop, the
parent kills the direct child, cancels accepted clock work, and restores only
key/mouse-button levels touched through the injected SDK that differ from their
baseline. Direct-child shutdown is bounded to 2 seconds and the whole safety
cleanup to 30 seconds; failed or expired cleanup quarantines the exact runtime
URL under the same rules as a failed `step`.

The complete architecture, limits, threat boundary, and game-jam evaluation are
in [the code-runner note](mcp-unsafe-sdk-code.md).

## `hidden` vs `headless`

`launch_game`'s `mode` chooses which one:

- **`hidden`** (default) creates a real GL context in a window that is never
  shown and never takes focus. Rendering happens, so **`capture_frame` returns
  pixels**. Needs a display/GPU. Audio is silent, but one-shots count as played and
  `Effect.playThen` completes on time.
- **`headless`** creates no GL context at all — no display, no GPU, ideal for CI
  or a remote box. `get_state`, `get_scene`, `send_input`, and `step` all work
  (the game's `draw` is pure data), but there is nothing to read back:
  **`capture_frame` fails** with an explanation. Audio is silent too, so
  `Audio.playThen` completion messages are not delivered.

## Authoring a game with no filesystem

An agent with no filesystem of its own (an MCP client in a chat app, say) can
still go from nothing to a running game to a durable project. `launch_game`
takes `files` — `[path, source]` pairs, the entry `.fun` first — instead of
`dir`:

```jsonc
launch_game { "mode": "headless",
              "files": [["game.fun", "type Model = { n: float }\n\nlet init = …"],
                        ["step.fun", "let amount = 1.0\n"]] }
// → {"session":"s1","dir":"/tmp/functor-mcp-…",…}

get_state     { "session": "s1" }                    // → {"model":{"n":0},…}
reload_source { "session": "s1", "source": "…edited…" }   // model preserved
save_project  { "session": "s1", "dir": "./my-game" }
// → {"dir":"/abs/my-game","files":["game.fun","step.fun","functor.json"]}
```

The server writes the inline files to a scratch directory it owns and launches
them normally, so file-watch hot reload, `reload_source` and `reload_project`
all behave exactly as for a project on disk. That directory is **removed when
the session stops** (or the server shuts down): an inline game has no durable
home until `save_project` gives it one.

`save_project` deliberately does not copy the launch directory. It asks the
runtime for what it is *running* (`GET /project`, debug protocol v5), so a
session edited only over the wire saves the edited source rather than the text
it booted with.

A directory that already holds a project (a `functor.json` or any `.fun` /
`.funi`) is **refused** — nearly every project's entry is named `game.fun`, so
a matching name is no evidence that it is the same project. Pass
`overwrite: true` to replace it; that also **deletes modules the session does
not have**, since `file = module` means a leftover sibling would still load and
the saved copy would not be the program that ran.

The `functor.json` is written only when the directory has none — an existing
manifest is never rewritten — and it is the one the session **booted with**,
verbatim. `/project` reports modules, not project metadata, so a manifest
cannot be reconstructed from it: a multi-entry (multiplayer) project would come
back as `{"entry": "game.fun"}`, a directory that builds green and then runs the
wrong role. A remembered manifest that no longer describes the file set (a
module the session dropped) is REFUSED rather than adjusted. An ATTACHED
session is the one case with no answer — nothing on the wire reports a
runtime's manifest — so it still gets a synthesized single-entry one.

The other direction is `init_game`, which scaffolds the ordinary starter on
disk — `init_game { "dir": "./my-game" }` then
`launch_game { "dir": "./my-game" }`.

## Driving a game deterministically

```jsonc
launch_game { "dir": "examples/counter", "mode": "headless" }
// → {"session":"s1","url":"http://127.0.0.1:53127","port":53127,"owned":true,…}

pause      { "session": "s1" }                       // pin the clock where it is
send_input { "session": "s1",
             "command": {"type":"ui_event","slot":0,"kind":"Clicked"} }
step       { "session": "s1" }                       // one frame, waited for
// → {"frame":9,"tts":0.13,"pending_steps":0,…,"model":{"count":1}}
stop_game  { "session": "s1" }
```

Nothing advanced between the click and the step, and `step` returned only once
the step had actually run — so `model.count` is the click's effect, not a
sample of a still-moving game.

### Starting paused

`pause` after a launch races the game's first ticks, so the model it freezes
depends on timing. `paused: true` launches with the runtime's `--paused`
instead: `init` and its zero-time bootstrap step run, then nothing advances
until `step` or `resume`. Every such launch shows the same frame-0 model, and
`get_state` reports `frame: 0` with `clock.paused_by: "start"`.

```jsonc
launch_game { "dir": "examples/counter", "mode": "headless", "tts": 2.5 }
// → {"session":"s1",…,"paused":true}
get_state   { "session": "s1" }   // → {"frame":0,"tts":2.5,"clock":{"paused":true,"paused_by":"start",…},…}
```

`tts` pins that paused clock to a game time (seconds, 0 or more) before the
launch returns, so the first `step` and every later draw run from it; the
bootstrap step, and any frame drawn before the pin, ran at 0. It
implies `paused` (a running clock would tick before the pin landed), and
`paused: false` with it is an error. `launch_session_group` takes both, for
every role.

## Running a multiplayer session

A multi-entry project (`functor.json` with `entries`, like `examples/orbs`) is
one directory holding several ROLES — often, as in orbs, several inline
`module` blocks of one file. Each role is its own runtime, so it is its own
session: launch one per role and name it with `entry`, since the path cannot
say which role a shared file is being run as.

```jsonc
launch_game { "dir": "examples/orbs", "entry": "server", "mode": "headless" }  // → s1
launch_game { "dir": "examples/orbs", "entry": "client", "mode": "headless" }  // → s2
launch_game { "dir": "examples/orbs", "entry": "client", "mode": "headless" }  // → s3

pause    { "session": "s2" }                     // pin every role's clock
pause    { "session": "s1" }
pause    { "session": "s3" }
step_all { "sessions": ["s2", "s1", "s3"] }      // one lockstep round
```

**The ordering law: step producer → authority → observer.** `step_all` steps the
sessions strictly sequentially in the order given — each session's steps land
fully (`pending_steps` back to 0) before the next session starts, and each
session's already-received network events are drained (`pending_net` back to 0)
before *it* steps — and returns every session's post-step summary in that order.
The order is the semantics, not a convenience: a client's input has to reach the
authority *before* the authority steps, and the authority's broadcast has to
exist *before* an observer steps, or every round lands its work an arbitrary
number of rounds late. **Concurrent stepping is not reproducible**: whether a
packet arrives before or after its receiver's step is a race, so two identical
runs disagree. Sessions are resolved and de-duplicated — by runtime URL, so two
ids aliasing one game are refused — before anything steps, so a typo cannot
leave the group half-advanced; a failure *partway through* means earlier
sessions already advanced, with no rollback. The whole call shares one
120-second deadline.

**What it does not promise.** `step_all` orders the *stepping* and drains what
has already arrived. It is **not a transport barrier**: a packet still on the
wire between two processes is invisible to every process (which is exactly what
`pending_net` says it cannot see), so nothing here can force delivery to happen
within a given round. A game whose correctness depends on that needs its own
convergence check between rounds — poll `get_state` for the game-level fact
("the authority has seated both clients", "the observer's world matches"), the
same way you would wait for any distributed condition.

**Pause freezes the CLOCK, not the network.** A paused role keeps accepting
inbound messages and folding them through `update`, so its model changes while
`frame` and `tts` stand still. Two consequences for a driver:

- `frame` is **not** a version label for a networked model. `model_revision`
  is: it counts every replacement of the model **by game logic** — a tick, an
  injected input, an effect fold, a network delivery — so comparing it against
  an earlier read answers "did anything land" even with the clock stopped.
  (Operations that replace the model *from outside* the game — a hot reload, a
  `load_project`, a `rewind` — deliberately do not count. Those are things the
  driver itself just did, and each returns fresh state to re-baseline from; a
  counter that also moved for them would not distinguish "the network changed
  my model" from "I rewound it".)
- Before snapshotting a baseline, wait for **`pending_net` to reach 0** on
  every role. That is the shell's inbound queue depth; zero means nothing
  already received is still unprocessed. (It cannot see a packet still on the
  wire, so it is a lower bound — pair it with a game-level condition, e.g.
  "the server seated both clients".)

Both fields need debug protocol v10 (`docs/debug-runtime.md`).

**Hot-reload keeps connections.** Reloading the authority with `reload_source`
or `reload_project` preserves the live model *and* the live sockets — connections
are owned by the shell, which does not reload — so clients stay joined across an
edit to the server's rules.

Launch the authority first and let its listener bind before a client dials.
`Sub.connect` is a desired connection: a failed attempt reports `Net.Error` and
retries forever on the deterministic game-time backoff documented by the
prelude, so a boot race recovers rather than leaving the client dead.

`e2e/mcp-step-all.mjs` is the end-to-end proof: it runs the three roles of
`examples/orbs` twice from scratch and asserts the ordered lockstep produces
the identical world trace both times.

## The coordinator: this process is the network

Everything above runs the roles over **real localhost sockets**, which is why
`step_all` cannot promise anything about delivery: the packets are the kernel's.
`launch_session_group` runs the same project the other way round — every role
starts on the **embedder transport** (`--net-transport embedder`,
`docs/debug-runtime.md`), so **no runtime opens a socket at all**. Each one's
`Sub.listen` / `Sub.connect` / `Effect.send` traffic is drained by this server,
routed, and delivered back. The MCP host *is* the network.

```jsonc
launch_session_group { "dir": "examples/orbs",
                       "roles": ["server", "client", "client"],
                       "mode": "headless" }
// → { "group": "g1",
//     "sessions": [ {"session":"s1","label":"server","role":"server", …},
//                   {"session":"s2","label":"client1","role":"client", …},
//                   {"session":"s3","label":"client2","role":"client", …} ],
//     "step_order": ["s1","s2","s3"] }

pause    { "session": "s2" }                          // pin every role
pause    { "session": "s1" }
pause    { "session": "s3" }
step_all { "sessions": ["s2", "s1", "s3"] }           // one lockstep round
wire_log { "group": "g1", "since": 41 }               // …and what crossed in it
```

`roles` is the launch order; repeats are how a group gets two clients. Omit it
for one session per declared entry, with a role named `server` first. Choose the
later `step_all` order by the producer → authority → observer law rather than by
blindly copying launch order. Labels (`server`, `client1`, `client2`) are the
routing identities the wire log reads by.

**Routing (what the coordinator does).** It mirrors the browser coordinator
(`site/src/net-coordinator.ts`) and, through it, `VirtualNet`: a listener
registry keyed by **authority** (`host:port` — so a client's
`ws://127.0.0.1:9101/orbs` matches a server's `127.0.0.1:9101` bind), **one
connection id per pair** shared by both ends, both ends told `connected` under
their own routing key, and **FIFO per session**. A client that dials before its
authority exists waits and connects the moment the listener appears (15 s
grace). A client whose peer is REMOVED from the group (its session stopped) is
re-queued, because a runtime never re-dials on its own; a plain hot RELOAD of
the authority is not that case — the model, and with it the connection ids,
survives, so the group keeps routing straight across it.

**Cadence.** Routing runs on this server's own loop, in two places:

- **continuously in the background** — a round is scheduled every 8 ms, though
  its real period is the round trip to each member (a headless runtime services
  the debug channel once per ~16 ms loop, so a three-role group settles nearer
  50–100 ms) — so a group running live on wall-clock time still moves its
  packets between tool calls;
- **at every session boundary inside a `step_all` round**, with the background
  pump held off for the whole round. So a packet client 1 sends in round *N*
  is delivered — and folded through `update`, since `POST /net/deliver` answers
  only after the fold — before the authority steps.

That second half is what `step_all` could not do over sockets. It is still not
a *barrier*: the group runs freely between rounds, and nothing schedules a
packet into a named step.

**Delivery in v1 is IMMEDIATE and in order** — a perfect, reliable link: the
router never drops or reorders a packet, and a delivery that fails in transit
is re-queued at the front of its queue and retried. The one honest gap is that
`GET /net/outbound` is take-and-consume, so a drain whose RESPONSE is lost
takes those commands with it, and a delivery whose outcome is UNKNOWN (a
timeout) is reported and not retried rather than risked twice — on a reliable
ordered channel, a duplicate is worse than a gap. A session that stops
consuming has its queue bounded and the shed count reported. All of these land
on stderr, which is where this server logs; none of them are silent. Latency, jitter, and step-time scheduling ("departs step
610, deliver at 618") arrive with barrier stepping, which is also what will
give `wire_log`'s `frame` a value; today it is always `null` rather than a
measurement dressed up as a schedule.

**Reading the wire.** `wire_log` returns rows oldest-first:

```jsonc
{ "seq": 42, "frame": null, "at_ms": 8123.44,
  "from": "client1", "to": "server", "conn": 1,
  "kind": "message", "size": 118,
  "payload_text": "\u0001fun:{\"Variant\":[\"Steer\",[…]]}" }
```

`payload_text` is the message **exactly as the receiving runtime sees it**, and
is deliberately **not** decoded server-side: the framing belongs to the game
(`Effect.sendMsg` writes U+0001 + `fun:` + the payload as JSON; plain
`Effect.send` text is unframed), so the reader decodes it. `seq` is the stable
cursor — read the last row's `seq`, run a round, pass it back as `since`, and
you have exactly that round's traffic. `link` narrows to one label
(`"client1"`) or an unordered pair (`"client1:server"`), and `direction`
(`"sent"` / `"received"`) narrows a single label further. A label the group does
not have is an error, not an empty result. Rows share a payload byte budget
spent newest-first, so a chatty protocol's oldest rows come back with
`payload_elided: true` (and `payloads_elided` counted) rather than flooding the
answer — narrow the window or the `link` to read them.

**What reproduces, and what does not.** With immediate in-order delivery and
`step_all`'s boundary pumping, a steady-state round routes the same packets, in
the same direction, every time. Absolute frame numbers do not: a group runs on
wall-clock time between rounds, so how many frames elapse before you pause is
not controlled. Whole-environment reproducibility waits on barrier stepping.

Groups are launched from a **directory** (`dir`), because the roles come from
that project's `functor.json` `entries`; use `launch_game` for an inline
`files` project. Stopping a group's last session retires its coordinator, and
`wire_log` then reports the group as unknown.

`e2e/mcp-session-group.mjs` is the proof: orbs as a group, clients converging
with **nothing ever listening on `127.0.0.1:9101`**, `wire_log` rows that decode
agent-side, `step_all` + `wire_log` composing per round, and a mid-group reload
of the authority.

## Debugging a human's live session

`functor develop` serves the debug runtime on **http://127.0.0.1:8077** by default
(`docs/debug-runtime.md`), so there is no port to relay: the human runs their game,
the agent attaches to the well-known port.

```sh
functor -d examples/counter develop        # the human's window, hot-reloading on save
```

```jsonc
connect_game { "url": "http://127.0.0.1:8077" }
// → {"session":"s1","url":"http://127.0.0.1:8077","owned":false,…}
```

The session is **attached**: `get_state`, `get_scene`, `capture_frame`, `pause`,
`step`, and `send_input` all drive the human's live window, and `stop_game` merely
forgets it. Remember that pausing or injecting input affects what they are looking
at — `resume` when done.

If the human is running two develop sessions, only the first holds 8077 (the second
logs that it is running without a debug server); ask them to start the one you need
with an explicit `--debug-port`.

## Connecting to a Quest

The device runtime serves the same protocol on loopback port 8123. Forward it
over USB, then attach:

```sh
adb forward tcp:8123 tcp:8123
```

```jsonc
connect_game { "url": "http://127.0.0.1:8123" }
```

The session is **attached**, not owned: `stop_game` forgets it and leaves the
headset running. Everything else is identical — `get_state`, `send_input`,
`step`, `reload_project`. `capture_frame` returns the side-by-side PNG of the
two raw eye buffers, and `/state.views` has `left` and `right` rather than
`main`. Injected `xr` samples are rejected on device (Quest resamples live
tracking every frame).

## See also

- [Driving games with agents](https://functor.games/manual/#agents) — the same story as a
  manual section, for readers who arrive from the site rather than the repo.
- [`docs/debug-runtime.md`](debug-runtime.md) — the HTTP surface these tools wrap,
  with the exact request/response shapes.
- `e2e/mcp-server.mjs` — the end-to-end proof, speaking raw JSON-RPC to the server.
- `e2e/mcp-step-all.mjs` — the multiplayer proof over real sockets: three roles
  of `examples/orbs`, stepped in order, run twice, asserted identical.
- `e2e/mcp-session-group.mjs` — the coordinator proof: the same roles wired to
  each other by the MCP process, with zero sockets, and their wire read back.
- `.claude/skills/functor-lang/SKILL.md` — the language guide `language_guide`
  serves, and the file to edit when the language changes.
- [`docs/functor-lang.md`](functor-lang.md) — the language roadmap behind it.
- `tools/functor-sdk` — the typed TypeScript SDK over the same endpoints, for
  scripts rather than agents.
