# @functor/sdk

A Playwright-style TypeScript SDK for driving the functor **debug runtime** — the
`--debug-port` HTTP control server on the `functor` runtime (see
[`docs/debug-runtime.md`](../../docs/debug-runtime.md)). It lets a script, test, or
LLM **observe** and **drive** a running game headlessly.

## MCP code runner

`functor mcp` can inject the same game-driving vocabulary into
`run_game_code_unsafe`, so an agent can submit one Playwright-style JavaScript
function instead of making a tool call for every input, step, and observation:

```js
async (game) => {
  await game.pause();
  await game.pressKey("r");

  const settled = await game.stepUntil(
    (state) => state.model.phase === "playing",
    { maxFrames: 120, description: "the game to start" },
  );

  return { frame: settled.frame, phase: settled.model.phase };
}
```

For a submitted program that already returns its important proof, pass
`"include_final_state": false` in the `run_game_code_unsafe` MCP arguments.
The parent still takes its final integrity snapshot, but the text response
contains a compact `final_state_summary` (frame/time, pending steps, held input,
and model JSON byte size) instead of repeating the full `model` and
`model_debug`. The option defaults to `true`, preserving existing callers.

The standalone TypeScript client and injected MCP object both provide
`pressKey`, `uiClick`, and `stepUntil`. The first two package common edge
actions. `stepUntil` accepts an ordinary sync or async predicate, checks current
state, then advances one fixed frame at a time until it matches. That makes
state-dependent waits serializable as part of the submitted program without a
separate plan or predicate schema.

The MCP function is ordinary JavaScript evaluated in a local Node child. It can
use variables, loops, callbacks, assertions, and imports, but the
`run_game_code_unsafe` name is intentional: this is arbitrary local code with
the same operating-system authority as `functor mcp`, not a security sandbox.
The parent kills the direct Node child on timeout, but a subprocess deliberately
started by submitted code can outlive it. Use it only with a trusted MCP client.
The architecture, bounds, cleanup, and hosted-service threat boundary are documented in
[`docs/mcp-unsafe-sdk-code.md`](../../docs/mcp-unsafe-sdk-code.md).

## Run from a checkout

With Node 22.18+, run this from the repository root without installing or
building the SDK. Start a game with `--debug-port 8077` first.

```sh
node --input-type=module <<'JS'
import { FunctorRunner } from "./tools/functor-sdk/src/index.ts";
const game = await FunctorRunner.connect("http://127.0.0.1:8077");
console.log((await game.state()).frame);
JS
```

## Install & build

For the compiled package (Node 20.4+), run

```sh
cd tools/functor-sdk
npm install
npm run build     # tsc -> dist/
```

## Usage

```ts
import { FunctorRunner, stepAll } from "@functor/sdk";

// Launch a game and drive it deterministically. Functor Lang games are run via `functorLangPath`
// (the runner interprets the .fun — nothing to build).
await using game = await FunctorRunner.launch({
  gameDir: "examples/hello",
  functorLangPath: "examples/hello/game.fun",
});

await game.pause();              // pin the clock
await game.keyDown("up");        // inject input
await game.mouseDown("left");    // ...including mouse buttons (held until mouseUp)
await game.step();               // advance exactly one frame
const state = await game.state();// observe the result
const settled = await game.stepUntil(
  (next) => next.model.phase === "playing",
  { maxFrames: 120 },
);
const xr = await game.xrInput();  // rig-local head/controllers on XR targets
const png = await game.capture();// PNG bytes of the frame
// `await using` shuts the runtime down at scope exit.
```

`state.input` is one extensible sampled-input record. It carries held keys,
fixed-step key transitions (`pressed_keys` / `released_keys`), and the last
mouse position with held/pressed/released button sets (`mouse.buttons`,
`mouse.pressed`, `mouse.released`). XR targets add typed rig-local head and
controller state (`game.xrInput()`). Future gamepad and mobile-touch domains
can extend the same record without target-specific clients.

The wire types (`RuntimeState`, `InputSnapshot`, `InputCommand`, …) are generated
from the runtime's Rust structs into `src/generated/protocol.ts`, so they
describe the current runtime; an older runtime may omit newer fields (gate on
`GET /`'s `protocol_version`). After changing a wire struct, regenerate with
`UPDATE_TS=1 cargo test -p functor_runtime_common --features ts ts_bindings`.

`FunctorRunner.connect(url)` attaches to an already-running runtime instead of
spawning one (and won't kill it on dispose).

Project assets can be pushed from Node or a loopback-hosted browser without
target-specific APIs:

```ts
const quest = await FunctorRunner.connect("http://127.0.0.1:8123");
await quest.reloadAssets([
  ["models/Xbot.glb", new Uint8Array(await modelFile.arrayBuffer())],
  ["textures/grid.png", new Uint8Array(await textureFile.arrayBuffer())],
]);
await quest.loadProject([
  ["game.fun", gameSource],
  ["assets.fun", assetManifestSource],
]);
```

Files upload individually, then one manifest removes stale uploads. Upload the
initial asset set before `loadProject` so `init` and the first frame see it
resident. The same calls work against desktop and the adb-forwarded Quest runtime.
`loadProject` initializes a new game from `init`; use `reloadProject` for later
source edits that should preserve the live model.

By default the runner is launched with `--hidden`: the GL window is never shown
and never steals focus or the cursor, but keeps its GL context, so `capture()`
works. Pass `visible: true` to show the window (e.g. to watch a script drive the
game), or `headless: true` to launch with no GL window at all (`--headless`) — no
display needed, ideal for CI. Headless, `state()`, `scene()`, `input()`, and the
clock controls all work; `capture()` is unavailable (it returns a 503 — there are
no pixels).

### Observe vs. drive

- **Observe a human playing:** leave the clock alone and poll `state()`,
  `scene()`, `capture()`.
- **Drive it:** `pause()` → `keyDown`/`mouseMove` → `step()` → `state()`. Pinned
  time ignores window input but honors injected input, so it's deterministic.

## Multiplayer simulation

Launch N runners — each gets its own OS-assigned debug port (the `launch()`
default; read it from `runner.port`) — networked via `Sub.connect`/`Sub.listen`,
and drive them together — the out-of-process counterpart to the in-process
browser-hosted multiplayer panes. `waitFor(poll, predicate, opts)` (and the
`client.waitForState(predicate, opts)` shorthand) polls until an async condition
holds, e.g. network convergence; `stepAll(clients, dt)` advances every client by
one lockstep frame.

`test/multiplayer.e2e.test.ts` does exactly this end-to-end: it launches one
server + two client runners (`examples/orbs`, a multi-entry project) and waits
until the server seats 2 clients and each client converges on a 2-ship world.
Orbs' two roles are inline modules of ONE `game.fun`, so the role is named with
`entry` (the CLI's `--entry`) rather than inferred from the path.

```ts
const launch = (entry: "client" | "server") =>
  FunctorRunner.launch({
    gameDir: "examples/orbs",
    functorLangPath: "examples/orbs/game.fun",
    entry,
  });
await using a = await launch("server");
await using b = await launch("client");
await Promise.all([a.pause(), b.pause()]);
for (let frame = 0; frame < 600; frame++) {
  await a.keyDown("up");        // per-client input
  await stepAll([a, b]);        // both advance one frame together
}
```

## Tests

```sh
npm test          # unit tests only (no runtime needed)
npm run test:e2e  # FUNCTOR_E2E=1 — launches a real functor runtime
```

The e2e tests require the `functor` binary to be built, and a display to open
the GL window. The games are Functor Lang sources (`examples/*`) interpreted in place, so
there is no per-game build step:

```sh
cargo build --bin functor
```

(The games driven by the tests are `examples/hello` — the held-input
test — and `examples/orbs` (its `client` / `server` entries) — the
multiplayer test. A `build` step is optional: `functor -d <dir> build native`
just typechecks the `.fun`.)

The headline e2e (`held-input.e2e.test.ts`) is the durable guard for the
input→state→step loop: inject `up`, step a frame, assert the model's `held.up`
flips true (and back on release), then capture a valid PNG.
