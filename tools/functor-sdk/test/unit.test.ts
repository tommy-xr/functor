import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { dirname, join, relative } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import {
  entryRoleFile,
  findRepoRoot,
  formatCrashOutput,
  parseListeningPort,
  FunctorClient,
  HttpClient,
  resolveEntryArgs,
  stepAll,
  waitFor,
} from "../src/index.js";
import { runtimeFlags } from "../src/server.js";

test("Node can drive the SDK directly from source", {
  skip: !process.features.typescript,
}, async () => {
  // This test runs from dist/test. Import the checkout, bypassing dist/src.
  const source = new URL("../../src/index.ts", import.meta.url);
  const sdk = await import(source.href);
  // Keep the appended /state path in the fragment so fetch reads a fixed response.
  const game = await sdk.FunctorRunner.connect('data:application/json,{"frame":42}#');
  assert.equal((await game.state()).frame, 42);
});

// Pure unit tests — no runtime required, always run.

test("findRepoRoot walks up to the cargo workspace root", () => {
  const root = findRepoRoot(process.cwd());
  assert.ok(root !== undefined, "should find a workspace root from the SDK dir");
  assert.ok(
    existsSync(join(root, "Cargo.toml")),
    "found root should contain Cargo.toml",
  );
});

test("findRepoRoot returns undefined when there's no workspace above", () => {
  assert.equal(findRepoRoot("/"), undefined);
});

// Entry-role resolution, against a REAL manifest on disk: `test/fixtures/
// same-file-roles` is the orbs shape — two roles pointing at ONE game.fun via
// the object form `{ "file": …, "module": … }`. (Compiled tests run from
// dist/test, so the fixture is located relative to this file, not the cwd.)
const sdkDir = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const sameFileRolesDir = join(sdkDir, "test", "fixtures", "same-file-roles");
const sameFileRolesCfg = JSON.parse(
  readFileSync(join(sameFileRolesDir, "functor.json"), "utf8"),
);
const sameFileRolesGame = join(sameFileRolesDir, "game.fun");

test("entryRoleFile reads the object form's file rather than stringifying it", () => {
  // What this pins: the role object is READ, never stringified. The pre-#649
  // SDK resolved `String(entries[k])` — "[object Object]" for the object form,
  // a path no entry can match — so every inline-module (same-file multiplayer)
  // project was unlaunchable. #649 fixed it with no test; this is that test.
  assert.equal(entryRoleFile({ file: "game.fun", module: "Server" }), "game.fun");
  assert.equal(entryRoleFile("server.fun"), "server.fun");
});

test("resolveEntryArgs selects an object-shaped (inline-module) role", () => {
  for (const entry of ["client", "server"]) {
    assert.deepEqual(
      resolveEntryArgs(sameFileRolesCfg, {
        gameDir: sameFileRolesDir,
        gamePath: sameFileRolesGame,
        entry,
      }),
      ["--entry", entry],
      `${entry} should be forwarded as --entry ${entry}`,
    );
  }
  // Paths may be relative to the cwd (launch resolves its own; a direct caller
  // need not) — the comparison normalizes both sides.
  assert.deepEqual(
    resolveEntryArgs(sameFileRolesCfg, {
      gameDir: relative(process.cwd(), sameFileRolesDir),
      gamePath: relative(process.cwd(), sameFileRolesGame),
      entry: "server",
    }),
    ["--entry", "server"],
  );
});

test("resolveEntryArgs refuses to guess between two roles in one file", () => {
  assert.throws(
    () =>
      resolveEntryArgs(sameFileRolesCfg, {
        gameDir: sameFileRolesDir,
        gamePath: sameFileRolesGame,
      }),
    /maps \{client, server\} to the same file .*pass `entry` to name the role/s,
  );
});

test("resolveEntryArgs rejects a role that names a different file", () => {
  assert.throws(
    () =>
      resolveEntryArgs(
        { entries: { client: { file: "client.fun" }, server: "server.fun" } },
        {
          gameDir: "/proj",
          gamePath: "/proj/client.fun",
          entry: "server",
        },
      ),
    /maps entry "server" to "server\.fun"/,
  );
});

test("resolveEntryArgs picks a roles-as-files role by path, and rejects unknown names", () => {
  const cfg = { entries: { client: "client.fun", server: "server.fun" } };
  assert.deepEqual(
    resolveEntryArgs(cfg, { gameDir: "/proj", gamePath: "/proj/server.fun" }),
    ["--entry", "server"],
  );
  assert.throws(
    () =>
      resolveEntryArgs(cfg, {
        gameDir: "/proj",
        gamePath: "/proj/server.fun",
        entry: "referee",
      }),
    /declares entries \{client, server\}.*entry "referee"/s,
  );
});

test("resolveEntryArgs handles single-entry and config-less projects", () => {
  assert.deepEqual(
    resolveEntryArgs(
      { entry: "game.fun" },
      { gameDir: "/proj", gamePath: "/proj/game.fun" },
    ),
    [],
  );
  assert.throws(
    () =>
      resolveEntryArgs(
        { entry: "other.fun" },
        { gameDir: "/proj", gamePath: "/proj/game.fun" },
      ),
    /points at entry "other\.fun"/,
  );
  // No functor.json at all: nothing to select, and a role request is a lie.
  assert.deepEqual(
    resolveEntryArgs(undefined, { gameDir: "/proj", gamePath: "/proj/game.fun" }),
    [],
  );
  assert.throws(
    () =>
      resolveEntryArgs(undefined, {
        gameDir: "/proj",
        gamePath: "/proj/game.fun",
        entry: "server",
      }),
    /declares no `entries` map/,
  );
});

test("formatCrashOutput keeps the panic and its context", () => {
  const lines = ["init", "loading", "ok", "panicked at foo.rs:1", "stack:", "  0: x"];
  const out = formatCrashOutput(lines);
  assert.match(out, /panicked at foo\.rs:1/);
  assert.match(out, /0: x/, "should include lines after the panic");
  assert.match(out, /ok/, "should include a little context before the panic");
});

test("formatCrashOutput falls back to the tail when there's no panic", () => {
  const lines = Array.from({ length: 50 }, (_, i) => `line ${i}`);
  const out = formatCrashOutput(lines);
  assert.match(out, /line 49/, "should include the last line");
  assert.doesNotMatch(out, /line 0\b/, "should drop the earliest lines");
});

test("stepAll advances every client by the same dt, concurrently", async () => {
  const calls: number[] = [];
  const fake = () => ({
    step: async (dt: number) => {
      calls.push(dt);
    },
  });
  const clients = [fake(), fake(), fake()];

  await stepAll(clients, 0.25);

  assert.deepEqual(calls, [0.25, 0.25, 0.25]);
});

test("capture warns when the game is failing, and still returns the picture", async (t) => {
  const warn = t.mock.method(console, "warn", () => {});
  let failing = false;
  const urls: (string | undefined)[] = [];
  let shown: string | undefined;
  const server = createServer((req, res) => {
    urls.push(req.url);
    if (shown) res.setHeader("X-Functor-Frame", shown);
    if (failing) res.setHeader("X-Functor-Step-Error", "draw at game.fun:3:7: no field");
    res.end("png");
  }).listen(0, "127.0.0.1");
  t.after(() => server.close());
  await new Promise((resolve) => server.once("listening", resolve));
  const { port } = server.address() as AddressInfo;
  const client = new FunctorClient(new HttpClient(`http://127.0.0.1:${port}`));

  assert.equal((await client.capture()).toString(), "png");
  assert.equal(warn.mock.callCount(), 0);
  failing = true;
  assert.equal((await client.capture()).toString(), "png");
  assert.deepEqual(warn.mock.calls.map((call) => call.arguments), [
    ["/capture: the game is failing: draw at game.fun:3:7: no field"],
  ]);
  failing = false;
  await assert.rejects(client.capture({ frame: 4 }), /needs debug protocol v70/);
  shown = "3";
  await assert.rejects(client.capture({ frame: 4 }), /did not wait for frame 4/);
  shown = "5";
  await client.capture({ frame: 4 });
  assert.deepEqual(urls, [
    "/capture",
    "/capture",
    "/capture?frame=4",
    "/capture?frame=4",
    "/capture?frame=4",
  ]);
});

test("summaries ask for the projection given", async () => {
  const paths: string[] = [];
  const page = { total: 0, truncated: false, items: [] };
  const http = {
    getJson: async (path: string) => {
      paths.push(path);
      return { nodes: page, invocations: page };
    },
  };
  const client = new FunctorClient(http as unknown as HttpClient);
  assert.equal((await client.sceneSummary()).nodes.total, 0);
  await client.sceneSummary({ kinds: ["cube", "model"], limit: 5 });
  await client.traceSummary({ entries: ["a&b"], fields: [] });
  await client.ui({ kinds: ["button"] });
  await client.physics({ tags: ["tile,3", "ball"], limit: 2 });
  await client.scene();
  assert.deepEqual(paths, [
    "/scene/summary",
    "/scene/summary?kind=cube,model&limit=5",
    "/trace/summary?entry=a%26b",
    "/ui?kind=button",
    "/physics?tag=tile%2C3,ball&limit=2",
    "/scene",
  ]);
});

test("a control ui() lists is one input() takes", async () => {
  const button = { event: "webview_event", slot: 3, kind: "button", enabled: true };
  const sent: unknown[] = [];
  const http = {
    getJson: async () => ({ controls: { total: 1, truncated: false, items: [button] } }),
    postText: async (_path: string, body: unknown) => sent.push(body),
  };
  const client = new FunctorClient(http as unknown as HttpClient);
  const { event, slot } = (await client.ui()).controls.items[0]!;
  await client.input({ type: event, slot, kind: "Clicked" });
  assert.deepEqual(sent, [{ type: "webview_event", slot: 3, kind: "Clicked" }]);
});

test("isKeyDown maps bare digit input to serialized Num key names", async () => {
  const client = new FunctorClient({
    getJson: async () => ({ input: { held_keys: ["Num1"] } }),
  } as unknown as HttpClient);

  assert.equal(await client.isKeyDown("1"), true);
  assert.equal(await client.isKeyDown("2"), false);
});

test("isKeyDown matches two-word key names in any case", async () => {
  const client = new FunctorClient({
    getJson: async () => ({ input: { held_keys: ["LeftBracket", "Tab"] } }),
  } as unknown as HttpClient);

  assert.equal(await client.isKeyDown("leftbracket"), true);
  assert.equal(await client.isKeyDown("LeftBracket"), true);
  assert.equal(await client.isKeyDown("tab"), true);
  assert.equal(await client.isKeyDown("RightBracket"), false);
});

test("waitFor returns once the predicate holds", async () => {
  let n = 0;
  const value = await waitFor(
    async () => ++n,
    (v) => v >= 3,
    { intervalMs: 1 },
  );
  assert.equal(value, 3);
});

test("waitFor retries when poll throws, then resolves", async () => {
  let n = 0;
  const value = await waitFor(
    async () => {
      n++;
      if (n < 3) throw new Error("transient");
      return n;
    },
    (v) => v >= 3,
    { intervalMs: 1 },
  );
  assert.equal(value, 3);
});

test("waitFor surfaces the last poll error on timeout", async () => {
  await assert.rejects(
    waitFor(
      async () => {
        throw new Error("boom");
      },
      () => true,
      { timeoutMs: 20, intervalMs: 5, description: "x" },
    ),
    /timed out after 20ms waiting for x \(last error: Error: boom\)/,
  );
});

test("waitFor throws on timeout with the description", async () => {
  await assert.rejects(
    waitFor(
      async () => false,
      (v) => v === true,
      { timeoutMs: 20, intervalMs: 5, description: "the impossible" },
    ),
    /timed out after 20ms waiting for the impossible/,
  );
});

test("stepUntil checks immediately, then advances deterministically", async () => {
  let value = 0;
  let pendingSteps = 0;
  let pollsBeforeLanding = 0;
  const calls: Array<{ path: string; body?: unknown }> = [];
  const state = () => ({
    frame: value,
    tts: value / 60,
    pending_steps: pendingSteps,
    viewport: { width: 1, height: 1 },
    views: [],
    model: { value },
    model_debug: String(value),
    input: { held_keys: [], mouse: { x: 0, y: 0 } },
  });
  const http = {
    getJson: async (path: string) => {
      calls.push({ path });
      if (pendingSteps > 0) {
        if (pollsBeforeLanding === 0) {
          pendingSteps = 0;
          value++;
        } else {
          pollsBeforeLanding--;
        }
      }
      return state();
    },
    postText: async (path: string, body: unknown) => {
      calls.push({ path, body });
      if (path === "/time") {
        const advance = body as { frames?: number };
        pendingSteps = advance.frames ?? 1;
        pollsBeforeLanding = 1;
      }
      return "ok";
    },
  } as unknown as HttpClient;
  const client = new FunctorClient(http);

  const settled = await client.stepUntil(
    (current) => (current.model as { value: number }).value >= 2,
    { maxFrames: 3, dts: 0.25, description: "value >= 2" },
  );

  assert.deepEqual(settled.model, { value: 2 });
  assert.deepEqual(
    calls.filter(({ path }) => path === "/time").map(({ body }) => body),
    [
      { type: "advance", dts: 0.25, frames: 1 },
      { type: "advance", dts: 0.25, frames: 1 },
    ],
  );
});

test("stepUntil is bounded and explains exhaustion", async () => {
  const http = {
    getJson: async () => ({
      frame: 0,
      tts: 0,
      pending_steps: 0,
      viewport: { width: 1, height: 1 },
      views: [],
      model: { ready: false },
      model_debug: "",
      input: { held_keys: [], mouse: { x: 0, y: 0 } },
    }),
    postText: async () => "ok",
  } as unknown as HttpClient;
  const client = new FunctorClient(http);

  await assert.rejects(
    client.stepUntil(() => false, {
      maxFrames: 2,
      description: "the game to become ready",
    }),
    /exhausted 2 frames waiting for the game to become ready/,
  );
  await assert.rejects(
    client.stepUntil(() => true, { maxFrames: 10_001 }),
    /between 0 and 10000/,
  );
});

test("step resolves only once its queued step has run", async () => {
  // The runtime can answer one `/state` before it runs the step.
  const pending = [1, 0];
  const polls: string[] = [];
  const http = {
    async postText() {
      return "ok";
    },
    async getJson(path: string) {
      polls.push(path);
      return { pending_steps: pending.shift() };
    },
  } as unknown as HttpClient;

  await new FunctorClient(http).step();
  assert.deepEqual(polls, ["/state?model=0", "/state?model=0"]);
});

test("pressKey always releases the key after a failed step", async () => {
  const calls: unknown[] = [];
  const http = {
    postText: async (path: string, body: unknown) => {
      calls.push({ path, body });
      if (path === "/time") throw new Error("step failed");
      return "ok";
    },
  } as HttpClient;
  const client = new FunctorClient(http);

  await assert.rejects(client.pressKey("space"), /step failed/);
  assert.deepEqual(calls, [
    { path: "/input", body: { type: "key", key: "space", down: true } },
    { path: "/time", body: { type: "advance", dts: 1 / 60, frames: 1 } },
    { path: "/input", body: { type: "key", key: "space", down: false } },
  ]);
});

test("pressKey waits for its queued step before releasing the key", async () => {
  let pendingSteps = 0;
  let stateReads = 0;
  let landed = false;
  const http = {
    postText: async (path: string, body: unknown) => {
      if (path === "/time") {
        pendingSteps = 1;
      }
      if (
        path === "/input" &&
        (body as { down?: boolean }).down === false
      ) {
        assert.equal(landed, true, "release must follow the landed frame");
      }
      return "ok";
    },
    getJson: async () => {
      stateReads++;
      if (stateReads >= 2) {
        pendingSteps = 0;
        landed = true;
      }
      return {
        frame: landed ? 1 : 0,
        tts: 0,
        pending_steps: pendingSteps,
        viewport: { width: 1, height: 1 },
        views: [],
        model: {},
        model_debug: "",
        input: { held_keys: [], mouse: { x: 0, y: 0 } },
      };
    },
  } as unknown as HttpClient;

  await new FunctorClient(http).pressKey("space");
  assert.equal(stateReads, 2);
});

test("xrInput returns the typed optional input domain", async () => {
  const xr = {
    head: {
      position: [0, 0, 0] as [number, number, number],
      orientation: [0, 0, 0, 1] as [number, number, number, number],
    },
    left: {
      active: true,
      grip: null,
      aim: null,
      trigger: 0.5,
      squeeze: 0,
      thumbstick: [0, 1] as [number, number],
      primary_pressed: true,
      secondary_pressed: false,
      thumbstick_pressed: false,
      menu_pressed: false,
    },
    right: {
      active: false,
      grip: null,
      aim: null,
      trigger: 0,
      squeeze: 0,
      thumbstick: [0, 0] as [number, number],
      primary_pressed: false,
      secondary_pressed: false,
      thumbstick_pressed: false,
      menu_pressed: false,
    },
  };
  const http = {
    getJson: async () => ({
      frame: 1,
      tts: 0,
      viewport: { width: 1, height: 1 },
      views: [],
      model: "{}",
      input: { held_keys: [], mouse: { x: 0, y: 0 }, xr },
    }),
  } as unknown as HttpClient;
  const client = new FunctorClient(http);

  assert.deepEqual(await client.xrInput(), xr);
});

test("xr() posts a flat, tagged sample and passes partials through", async () => {
  const calls: Array<{ path: string; body: unknown }> = [];
  const http = {
    postText: async (path: string, body: unknown) => {
      calls.push({ path, body });
      return "ok";
    },
  } as HttpClient;
  const client = new FunctorClient(http);

  // The wire shape is the sample INLINED beside the tag, not nested — and the
  // runtime defaults everything omitted, so a partial hand is legal.
  await client.xr({
    body: { joints: { left_knee: { position: [0, 0.5, 0] } } },
    right: { active: true, grip: { position: [0, 0, 0.12] }, trigger: 1 },
  });

  assert.deepEqual(calls, [
    {
      path: "/input",
      body: {
        type: "xr",
        body: { joints: { left_knee: { position: [0, 0.5, 0] } } },
        right: { active: true, grip: { position: [0, 0, 0.12] }, trigger: 1 },
      },
    },
  ]);
});

test("gamepadInput returns the typed optional input domain", async () => {
  const gamepad = {
    left_stick: [-0.5, 1] as [number, number],
    right_stick: [0, 0] as [number, number],
    left_trigger: 0,
    right_trigger: 0.25,
    south: true,
    east: false,
    west: false,
    north: false,
    left_bumper: false,
    right_bumper: false,
    left_stick_pressed: false,
    right_stick_pressed: false,
    dpad_up: false,
    dpad_down: false,
    dpad_left: true,
    dpad_right: false,
    start: false,
    select: false,
  };
  const http = {
    getJson: async () => ({
      frame: 1,
      tts: 0,
      viewport: { width: 1, height: 1 },
      views: [],
      model: "{}",
      input: { held_keys: [], mouse: { x: 0, y: 0 }, gamepad },
    }),
  } as unknown as HttpClient;
  const client = new FunctorClient(http);

  assert.deepEqual(await client.gamepadInput(), gamepad);
});

test("gamepad() posts a flat, tagged partial sample; gamepadClear() releases it", async () => {
  const calls: Array<{ path: string; body: unknown }> = [];
  const http = {
    postText: async (path: string, body: unknown) => {
      calls.push({ path, body });
      return "ok";
    },
  } as HttpClient;
  const client = new FunctorClient(http);

  await client.gamepad({ left_stick: [-0.5, 1], south: true });
  await client.gamepadClear();

  assert.deepEqual(calls, [
    {
      path: "/input",
      body: { type: "gamepad", left_stick: [-0.5, 1], south: true },
    },
    { path: "/input", body: { type: "gamepad_clear" } },
  ]);
});

test("touchInput returns the typed optional input domain", async () => {
  const touch = {
    touches: [{ id: 0, x: 120, y: 48 }],
    pressed: [],
    released: [{ id: 1, x: 10, y: 10 }],
  };
  const http = {
    getJson: async () => ({
      frame: 1,
      tts: 0,
      viewport: { width: 1, height: 1 },
      views: [],
      model: "{}",
      input: { held_keys: [], mouse: { x: 0, y: 0 }, touch },
    }),
  } as unknown as HttpClient;
  const client = new FunctorClient(http);

  assert.deepEqual(await client.touchInput(), touch);
});

test("touch() posts one tagged transition per call", async () => {
  const calls: Array<{ path: string; body: unknown }> = [];
  const http = {
    postText: async (path: string, body: unknown) => {
      calls.push({ path, body });
      return "ok";
    },
  } as HttpClient;
  const client = new FunctorClient(http);

  await client.touch("begin", 0, 40, 30);
  await client.touch("end", 0, 41, 29);

  assert.deepEqual(calls, [
    { path: "/input", body: { type: "touch", phase: "begin", id: 0, x: 40, y: 30 } },
    { path: "/input", body: { type: "touch", phase: "end", id: 0, x: 41, y: 29 } },
  ]);
});

test("reloadAssets uploads binary envelopes then finalizes the manifest", async () => {
  const calls: Array<{ path: string; body: unknown }> = [];
  const http = {
    postRawBinary: async (path: string, body: Uint8Array) => {
      calls.push({ path, body });
      return "reloaded";
    },
    postText: async (path: string, body: unknown) => {
      calls.push({ path, body });
      return "synced";
    },
  } as HttpClient;
  const client = new FunctorClient(http);

  assert.equal(
    await client.reloadAssets([["textures/grid.png", Uint8Array.of(0, 1, 255)]]),
    "synced",
  );
  assert.equal(calls[0].path, "/reload-asset");
  const envelope = calls[0].body as Uint8Array;
  const pathLength = new DataView(
    envelope.buffer,
    envelope.byteOffset,
    envelope.byteLength,
  ).getUint32(0, false);
  assert.equal(
    new TextDecoder().decode(envelope.slice(4, 4 + pathLength)),
    "textures/grid.png",
  );
  assert.deepEqual([...envelope.slice(4 + pathLength)], [0, 1, 255]);
  assert.deepEqual(calls[1], {
    path: "/sync-assets",
    body: ["textures/grid.png"],
  });
});

test("project load and reload use distinct lifecycle routes", async () => {
  const calls: Array<{ path: string; body: unknown }> = [];
  const http = {
    postText: async (path: string, body: unknown) => {
      calls.push({ path, body });
      return "ok";
    },
  } as HttpClient;
  const client = new FunctorClient(http);
  const files: [string, string][] = [["game.fun", "let init = 0"]];

  await client.loadProject(files);
  await client.reloadProject(files);

  assert.deepEqual(calls, [
    { path: "/load-project", body: files },
    { path: "/reload-project", body: files },
  ]);
});

test("parseListeningPort reads the runtime's listening line, nothing else", () => {
  // IPv4, wildcard, IPv6 (SocketAddr renders v6 bracketed), and a trailing
  // \r (a Windows-piped runtime leaves one after the \n split).
  assert.equal(parseListeningPort("[debug-server] listening on http://127.0.0.1:60641"), 60641);
  assert.equal(parseListeningPort("[debug-server] listening on http://0.0.0.0:8077"), 8077);
  assert.equal(parseListeningPort("[debug-server] listening on http://[::1]:9000"), 9000);
  assert.equal(parseListeningPort("[debug-server] listening on http://127.0.0.1:8096\r"), 8096);
  // Non-matches: chatty runtime lines, the bind-failure line, and a port-less URL.
  assert.equal(parseListeningPort("✓ checked game.fun (+31 modules)"), undefined);
  assert.equal(
    parseListeningPort("[debug-server] failed to bind 127.0.0.1:8096: Address already in use"),
    undefined,
  );
  assert.equal(parseListeningPort("[debug-server] listening on http://127.0.0.1"), undefined);
});

test("runtimeFlags: hidden by default, paused on request, tts implies paused", () => {
  assert.deepEqual(runtimeFlags({}), ["--hidden"]);
  assert.deepEqual(runtimeFlags({ headless: true }), ["--headless"]);
  assert.deepEqual(runtimeFlags({ visible: true }), []);
  assert.deepEqual(runtimeFlags({ headless: true, paused: true }), ["--headless", "--paused"]);
  assert.deepEqual(runtimeFlags({ tts: 2.5 }), ["--hidden", "--paused"]);
  assert.throws(() => runtimeFlags({ tts: 2.5, paused: false }), /needs paused: true/);
  assert.throws(() => runtimeFlags({ headless: true, visible: true }), /mutually exclusive/);
  for (const tts of [-1, 1e40]) {
    assert.throws(() => runtimeFlags({ tts }), /0 or more/);
  }
});
