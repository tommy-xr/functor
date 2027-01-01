import type { HttpClient } from "./client.js";
import type {
  GamepadInputSample,
  GamepadSnapshot,
  InputCommand,
  KeyName,
  MouseButtonName,
  PhysicsOptions,
  PhysicsSummary,
  ProjectAssets,
  ProjectSources,
  RuntimeState,
  Scene,
  SceneSummary,
  SceneSummaryOptions,
  StepUntilOptions,
  WaitForOptions,
  TouchPhaseName,
  TouchSnapshot,
  TraceSummary,
  TraceSummaryOptions,
  UiControls,
  UiOptions,
  XrInputSample,
  XrInputSnapshot,
} from "./types.js";

/** Default per-step delta time (seconds), ~one frame at 60 Hz. */
export const DEFAULT_STEP_DT = 1 / 60;

/** A key name in a comparable form: lower case, a bare digit as its runtime
 * variant (`"0"` -> `"num0"`), so `"leftbracket"` matches `"LeftBracket"`. */
function keyId(key: string): string {
  return (/^[0-9]$/.test(key) ? `Num${key}` : key).toLowerCase();
}

/** A high-level client for a single running game (one debug port).
 *
 * Two ways to use it: **observe** (`state`, `scene`, `capture`) a game that's
 * running on the wall clock, or **drive** it deterministically by pinning the
 * clock (`pause`), injecting input, and advancing a frame at a time (`step`). */
export class FunctorClient {
  protected readonly http: HttpClient;

  constructor(http: HttpClient) {
    this.http = http;
  }

  // --- Observe -------------------------------------------------------------

  /** Current runtime state: frame, game time, viewport, and model (Debug text). */
  state(): Promise<RuntimeState> {
    return this.http.getJson<RuntimeState>("/state");
  }

  /** Current frame description: camera + scene + lights. */
  scene(): Promise<Scene> {
    return this.http.getJson<Scene>("/scene");
  }

  /** Current paused-inspector trace JSON. Its nested value schema is open. */
  trace(): Promise<unknown> {
    return this.http.getJson<unknown>("/trace");
  }

  /** What the current frame draws, bounded: node counts by kind and the first
   * `limit` (default 100) drawn nodes, or those of `kinds`. */
  sceneSummary({ kinds, limit }: SceneSummaryOptions = {}): Promise<SceneSummary> {
    return this.summary("/scene/summary", { kind: kinds, limit });
  }

  /** The physics bodies by tag and the pairs touching now (one of each
   * dynamic), each bounded to `limit` (default 100); with `tags`, those bodies
   * and contacts with one. */
  physics({ tags, limit }: PhysicsOptions = {}): Promise<PhysicsSummary> {
    return this.summary("/physics", { tag: tags, limit });
  }

  /** The controls the game shows in its `ui` and `webview`: the first `limit`
   * (default 100), or those of `kinds`. Use one with
   * `input({ type: event, slot, kind: "Clicked" })`. */
  ui({ kinds, limit }: UiOptions = {}): Promise<UiControls> {
    return this.summary("/ui", { kind: kinds, limit });
  }

  /** The paused frame's entry-point calls, bounded to `limit` (default 100)
   * and, with `entries`, to those entry points. `fields` adds each call's
   * `result` or `bindings`. */
  traceSummary({ entries, fields, limit }: TraceSummaryOptions = {}): Promise<TraceSummary> {
    return this.summary("/trace/summary", { entry: entries, fields, limit });
  }

  private summary<T>(path: string, options: Record<string, readonly string[] | number | undefined>): Promise<T> {
    const query = Object.entries(options)
      .filter(([, value]) => value !== undefined && !(Array.isArray(value) && value.length === 0))
      .map(([key, value]) => `${key}=${[value].flat().map((item) => encodeURIComponent(String(item))).join(",")}`)
      .join("&");
    return this.http.getJson<T>(query ? `${path}?${query}` : path);
  }

  /** Keys the runtime currently considers held (structured, game-agnostic). */
  async heldKeys(): Promise<KeyName[]> {
    return (await this.state()).input.held_keys;
  }

  /** Whether a given key is currently held. Case-insensitive: accepts either the
   * canonical name ("Up") or the lowercase form taken by keyDown/keyUp ("up"). */
  async isKeyDown(key: KeyName): Promise<boolean> {
    const want = keyId(key);
    return (await this.heldKeys()).some((k) => keyId(k) === want);
  }

  /** Latest rig-local XR head/controller snapshot, or undefined on non-XR
   * targets and while XR tracking is unavailable. */
  async xrInput(): Promise<XrInputSnapshot | undefined> {
    return (await this.state()).input.xr;
  }

  /** Latest gamepad snapshot, or undefined while no pad is connected (or
   * injected). */
  async gamepadInput(): Promise<GamepadSnapshot | undefined> {
    return (await this.state()).input.gamepad;
  }

  /** Latest touch snapshot, or undefined on targets with no touch input. */
  async touchInput(): Promise<TouchSnapshot | undefined> {
    return (await this.state()).input.touch;
  }

  /** Capture the next rendered frame as PNG bytes; with `frame`, wait for a
   * picture of that game frame or later, numbered as `state().frame`. Rejects
   * after 8 seconds without it. */
  capture({ frame }: { frame?: number } = {}): Promise<Buffer> {
    if (frame === undefined) return this.http.postBinary("/capture");
    return this.http.postBinary(`/capture?frame=${frame}`, undefined, (headers) => {
      // A runtime before protocol v70 ignores `frame` and names none.
      const shown = headers.get("x-functor-frame");
      if (shown === null || !(Number(shown) >= frame)) {
        throw new Error(
          `capture: the runtime did not wait for frame ${frame} (it needs debug protocol v70)`,
        );
      }
    });
  }

  // --- Program lifecycle --------------------------------------------------

  /** Hot-reload one raw Functor Lang entry source, preserving the model. */
  reloadSource(source: string): Promise<string> {
    return this.http.postRawText("/reload-source", source);
  }

  /** Hot-reload a complete sibling-module project, preserving the model. */
  reloadProject(files: ProjectSources): Promise<string> {
    return this.http.postText("/reload-project", files);
  }

  /** Load a complete sibling-module project as a new game, initializing its
   * model from `init`. Use reloadProject for subsequent live edits. */
  loadProject(files: ProjectSources): Promise<string> {
    return this.http.postText("/load-project", files);
  }

  /** Upload one project-relative texture/model/audio asset. Existing decoded
   * render data for the locator is evicted when the bytes changed. */
  reloadAsset(path: string, bytes: Uint8Array): Promise<string> {
    const pathBytes = new TextEncoder().encode(path);
    if (pathBytes.byteLength > 0xffff_ffff) {
      throw new Error("asset path is too long");
    }
    const body = new Uint8Array(4 + pathBytes.byteLength + bytes.byteLength);
    new DataView(body.buffer).setUint32(0, pathBytes.byteLength, false);
    body.set(pathBytes, 4);
    body.set(bytes, 4 + pathBytes.byteLength);
    return this.http.postRawBinary("/reload-asset", body);
  }

  /** Upload the current asset set, then remove uploads absent from its
   * manifest. Files transfer individually so large projects stay bounded by
   * their largest asset rather than total project size. */
  async reloadAssets(files: ProjectAssets): Promise<string> {
    for (const [path, bytes] of files) {
      await this.reloadAsset(path, bytes);
    }
    return this.http.postText(
      "/sync-assets",
      files.map(([path]) => path),
    );
  }

  /** Restore the recorded model and physics state at a frame, as `state().frame` numbers it. */
  rewind(frame: number): Promise<string> {
    return this.http.postText("/rewind", { frame });
  }

  // --- Drive: input --------------------------------------------------------

  /** Inject a raw input command. */
  async input(cmd: InputCommand): Promise<void> {
    await this.http.postText("/input", cmd);
  }

  /** Press or release a key (e.g. "w", "up", "space"). */
  key(key: string, down: boolean): Promise<void> {
    return this.input({ type: "key", key, down });
  }

  keyDown(key: string): Promise<void> {
    return this.key(key, true);
  }

  keyUp(key: string): Promise<void> {
    return this.key(key, false);
  }

  /** Press a key for one deterministic fixed step, then release it even when
   * the step fails. */
  async pressKey(key: string, dts: number = DEFAULT_STEP_DT): Promise<void> {
    let actionError: unknown;
    try {
      await this.keyDown(key);
      await this.stepFrames(1, dts);
    } catch (error) {
      actionError = error;
    }
    try {
      await this.keyUp(key);
    } catch (releaseError) {
      if (actionError !== undefined) {
        throw new Error(
          `${String(actionError)}; best-effort key release also failed: ${String(releaseError)}`,
        );
      }
      throw releaseError;
    }
    if (actionError !== undefined) throw actionError;
  }

  /** Move the mouse cursor to an absolute position. */
  mouseMove(x: number, y: number): Promise<void> {
    return this.input({ type: "mouse_move", x, y });
  }

  /** Scroll the mouse wheel. */
  mouseWheel(delta: number): Promise<void> {
    return this.input({ type: "mouse_wheel", delta });
  }

  /** Press or release a mouse button.
   *
   * Both an edge and level state, like {@link key}: the `mouseButton` hook
   * fires, and the button stays held in later steps' `sampledInput` until
   * released — so holding one across several `step()`s scripts full-auto fire. */
  mouseButton(button: MouseButtonName, down: boolean): Promise<void> {
    return this.input({ type: "mouse_button", button, down });
  }

  mouseDown(button: MouseButtonName = "left"): Promise<void> {
    return this.mouseButton(button, true);
  }

  mouseUp(button: MouseButtonName = "left"): Promise<void> {
    return this.mouseButton(button, false);
  }

  /** Set the XR sample the next fixed step's `sampledInput` sees — tracked
   * poses, grips, and buttons. On Quest it replaces live tracking.
   *
   * Level state that stays in force until replaced, and a whole-sample
   * replacement: see {@link XrInputSample}. Pair with `step()` for one pose per
   * frame. */
  xr(sample: XrInputSample): Promise<void> {
    return this.input({ type: "xr", ...sample });
  }

  /** Drop an injected XR sample, restoring what the runtime samples on its own
   * — the `--emulate-xr` rig, live tracking on Quest, or no `xr` domain at
   * all. The release half of
   * {@link xr}'s held-key contract. */
  xrClear(): Promise<void> {
    return this.input({ type: "xr_clear" });
  }

  /** Set the gamepad sample the next fixed step's `sampledInput` sees —
   * sticks, triggers, and buttons without a physical pad (desktop runtimes
   * only). The {@link xr} contract: level state until replaced, a whole-sample
   * replacement whose omitted fields take their defaults. */
  gamepad(sample: GamepadInputSample): Promise<void> {
    return this.input({ type: "gamepad", ...sample });
  }

  /** Drop an injected gamepad sample, restoring what the runtime samples on
   * its own — a physically connected pad, or no `gamepad` domain at all. The
   * release half of {@link gamepad}'s held-key contract. */
  gamepadClear(): Promise<void> {
    return this.input({ type: "gamepad_clear" });
  }

  /** Inject one touch-contact transition (phases `begin`/`move`/`end`/
   * `cancel`). Evented like {@link keyDown}, not whole-sample like
   * {@link xr}: each call folds through the same reducer real touch events
   * take, so a scripted tap or drag is recorded and replays identically.
   * End every begun `id` to release the domain's contacts. */
  touch(phase: TouchPhaseName, id: number, x: number, y: number): Promise<void> {
    return this.input({ type: "touch", phase, id, x, y });
  }

  /** Click an interactive UI slot (`Clicked` in the runtime's UI protocol). */
  uiClick(slot: number): Promise<void> {
    return this.input({ type: "ui_event", slot, kind: "Clicked" });
  }

  // --- Drive: clock --------------------------------------------------------

  /** Pin the game clock so it stops advancing (a "pause"). With no argument,
   * pins at the current game time; pass `tts` to pin at a specific time. */
  async pause(tts?: number): Promise<void> {
    const at = tts ?? (await this.state()).tts;
    await this.http.postText("/time", { type: "set", tts: at });
  }

  /** Advance the clock by one step (default ~one 60 Hz frame), then hold —
   * resolving once the step has run. */
  step(dts: number = DEFAULT_STEP_DT): Promise<void> {
    return this.stepFrames(1, dts);
  }

  /** Advance `n` steps, then hold — resolving once all `n` have actually run.
   *
   * Sent as ONE batched `advance` (`frames: n`) rather than `n` round trips;
   * the runtime queues the steps and drains them at up to 8 per rendered
   * frame, so this both costs less and finishes sooner than stepping in a
   * loop. Completion is read from `state.pending_steps` reaching 0, which is
   * exact — no frame-target arithmetic to race.
   *
   * That speed comes from running up to 8 ticks inside ONE rendered frame, so
   * a batch also has ~n/8 of the per-rendered-frame I/O points a loop of
   * {@link step} calls would give it: network delivery, effect results, and
   * rendering happen once per rendered frame, not once per tick. Use `step` in
   * a loop when the game needs to observe input, I/O, or the model between
   * steps; use this to skip ahead. */
  async stepFrames(n: number, dts: number = DEFAULT_STEP_DT): Promise<void> {
    if (n <= 0) return;
    await this.http.postText("/time", { type: "advance", dts, frames: n });
    await waitFor(
      () => this.http.getJson<Pick<RuntimeState, "pending_steps">>("/state?model=0"),
      (s) => s.pending_steps === 0,
      {
        timeoutMs: 1000 + n * 100,
        intervalMs: 5,
        description: `${n} queued clock steps to run`,
      },
    );
  }

  /** Show recorded `frame` and pause there; a step or resume plays on from it. */
  async seek(frame: number): Promise<void> {
    await this.http.postText("/seek", { frame });
  }

  /** Resume following the wall clock. */
  async resume(): Promise<void> {
    await this.http.postText("/time", { type: "resume" });
  }

  /** Poll `state()` until `predicate` holds, or throw on timeout. Useful for
   * async conditions like network convergence. */
  waitForState(
    predicate: (state: RuntimeState) => boolean,
    opts?: WaitForOptions,
  ): Promise<RuntimeState> {
    return waitFor(() => this.state(), predicate, opts);
  }

  /** Deterministically advance one fixed frame at a time until `predicate`
   * holds. The current state is checked first, so this can resolve after zero
   * steps. Unlike `waitForState`, the game may remain paused throughout.
   *
   * The predicate is ordinary trusted TypeScript and may be async. This helper
   * is therefore intentionally code-level API, not a serialized plan node. */
  async stepUntil(
    predicate: (state: RuntimeState) => boolean | Promise<boolean>,
    opts: StepUntilOptions = {},
  ): Promise<RuntimeState> {
    const maxFrames = opts.maxFrames ?? 600;
    const dts = opts.dts ?? DEFAULT_STEP_DT;
    if (!Number.isInteger(maxFrames) || maxFrames < 0 || maxFrames > 10_000) {
      throw new Error(
        `stepUntil maxFrames must be an integer between 0 and 10000, got ${maxFrames}`,
      );
    }
    if (!Number.isFinite(dts) || dts <= 0) {
      throw new Error(`stepUntil dts must be a finite positive number, got ${dts}`);
    }

    let state = await this.state();
    if (await predicate(state)) return state;
    for (let frame = 0; frame < maxFrames; frame++) {
      await this.stepFrames(1, dts);
      state = await this.state();
      if (await predicate(state)) return state;
    }
    const what = opts.description ? ` waiting for ${opts.description}` : "";
    throw new Error(`stepUntil exhausted ${maxFrames} frames${what}`);
  }
}

/** Poll `poll()` until `predicate(value)` is true, then return that value;
 * throw if it doesn't happen within the timeout. A throwing `poll()` is treated
 * as "not ready yet" and retried (e.g. a transient `/state` hiccup mid-
 * convergence), with the last error surfaced if the deadline passes. */
export async function waitFor<T>(
  poll: () => Promise<T>,
  predicate: (value: T) => boolean,
  opts: WaitForOptions = {},
): Promise<T> {
  const timeoutMs = opts.timeoutMs ?? 10_000;
  const intervalMs = opts.intervalMs ?? 100;
  const deadline = Date.now() + timeoutMs;
  let lastError: unknown;
  for (;;) {
    try {
      const value = await poll();
      lastError = undefined;
      if (predicate(value)) return value;
    } catch (err) {
      lastError = err;
    }
    const remaining = deadline - Date.now();
    if (remaining <= 0) {
      const what = opts.description ? ` waiting for ${opts.description}` : "";
      const cause = lastError === undefined ? "" : ` (last error: ${lastError})`;
      throw new Error(`waitFor timed out after ${timeoutMs}ms${what}${cause}`);
    }
    await new Promise((r) => setTimeout(r, Math.min(intervalMs, remaining)));
  }
}

/** Advance several clients by one lockstep frame, concurrently.
 *
 * The building block for **multiplayer simulation**: pin every client's clock,
 * then `stepAll` them by the same dt each tick so their simulations stay in
 * sync (the out-of-process analogue of the browser's hosted multiplayer
 * harness).
 *
 * Rejects (via `Promise.all`) if any client's step fails — but the others may
 * already have advanced, so a rejection means the simulation is desynced with
 * no automatic rollback; treat it as terminal for the run.
 *
 * Concurrent stepping is **not reproducible** across runs when the clients
 * talk to each other: whether a client's packet reaches the authority before
 * or after the authority's own step is a race. When the run must repeat
 * exactly, step producer → authority → observer sequentially instead (each
 * step awaited before the next begins) — the ordering law in
 * `docs/mcp.md`, which the MCP `step_all` tool enforces. */
export function stepAll(
  clients: readonly Pick<FunctorClient, "step">[],
  dts: number = DEFAULT_STEP_DT,
): Promise<void[]> {
  return Promise.all(clients.map((c) => c.step(dts)));
}
