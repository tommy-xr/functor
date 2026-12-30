// Answers a connected agent's requests from the running game: the debug
// runtime's HTTP routes (docs/debug-runtime.md), as far as a browser can.
// `functor connect` prints what an agent is told about them.

import type { AgentReply, Answer } from "./agent-link.js";
import { delay } from "./live-game.js";
import type { Scrub } from "./live-game.js";
import { fileName } from "./protocol.js";
import type { ProjectFile } from "./protocol.js";
import { newFileName } from "./my-game.js";

/** The player's own page, as this module uses it. */
type Player = Window & { __scrub?: Scrub; __state?: () => PlayerState };

/** `GET /state`, as the player's page has it. */
interface PlayerState {
  error?: string;
  frame?: number;
  tts?: number;
  errors?: { failing: boolean; last: { message: string }[] };
  clock?: { paused: boolean; recorded?: { oldest: number; newest: number } };
}

/** What an agent can see and do in the sandbox. */
export interface AgentGame {
  player(): Player | null;
  /** The editor's files, entry first: another list for another game. They can be ahead of what runs. */
  files(): ProjectFile[];
  /** Whether files can be added. */
  growable(): boolean;
  /** Whether the game takes the pointer as it is, rather than capturing it. */
  pointer(): boolean;
  /**
   * Run these files, keeping the game's state, and put them in the editor, each
   * as one undoable edit. If they are refused, the code changed meanwhile or
   * the agent is `over`, the visitor's own code runs on.
   */
  run(files: ProjectFile[], over: AbortSignal): Promise<{ ok: boolean; message: string }>;
  /** The type errors in the code. The runtime runs such code anyway. */
  problems(): string[];
  /** Why the visitor sees an error, or "". */
  trouble(): string;
  /** Start over from `init` with the code as it is, and say how that went. */
  restart(): Promise<{ ok: boolean; message: string }>;
}

const KEYS = (
  "unknown a b c d e f g h i j k l m n o p q r s t u v w x y z up down left right space enter escape " +
  "0 1 2 3 4 5 6 7 8 9 tab shift control alt f1 f2 f3 f4 f5 f6 f7 f8 f9 f10 f11 f12 " +
  "minus equal leftbracket rightbracket backslash semicolon quote comma period slash"
).split(" "); // in the order of the runtime's `Key`
const BUTTONS = ["left", "middle", "right"]; // as MouseEvent.button numbers them

const ok = (body: unknown = "ok"): AgentReply =>
  typeof body === "string"
    ? { status: 200, body }
    : { status: 200, body: JSON.stringify(body), type: "application/json" };
const refuse = (status: number, body: string): AgentReply => ({ status, body });

const CHANGED =
  "Your user changed the code after you read it, or opened another game. Read it again and redo your change on top.";

/** What answers one connection. */
export const answerAgent = (game: AgentGame): Answer => {
  /**
   * Each file as the agent last saw it. It may write only over that: anything
   * else is what the visitor typed since, or a file it never read.
   */
  const seen = new Map<string, string>();
  let last: ProjectFile[] = [];
  const see = (files: ProjectFile[]) => files.forEach(({ path, source }) => seen.set(path, source));
  /** Where the agent left the mouse. */
  let mouse = { clientX: 0, clientY: 0 };

  const state = (): PlayerState => {
    const state = game.player()?.__state?.() ?? { error: "the game is loading" };
    return state.error && game.trouble() ? { error: game.trouble() } : state;
  };

  /** The clock moves on the game's next frame: wait for that. */
  const until = async (done: () => boolean, over: AbortSignal) => {
    while (!done()) {
      over.throwIfAborted();
      await delay(10);
    }
  };
  const pause = async (scrub: Scrub, paused: boolean, over: AbortSignal) => {
    if (scrub.paused() !== paused) scrub.togglePause();
    await until(() => scrub.paused() === paused, over);
  };

  /** "ok", or what is wrong with the code as it runs. */
  const verdict = () => {
    const { error, errors } = state();
    const wrong = [
      ...(error ? [error] : []),
      ...(errors?.failing ? [`Loaded, but the game now fails: ${errors.last.at(-1)?.message}`] : []),
      ...game.problems(),
    ];
    return ok(wrong.join("\n") || "ok");
  };

  const write = async (
    sent: [string, string][],
    did: (what: string) => void,
    over: AbortSignal,
  ): Promise<AgentReply> => {
    const files = game.files().map((file) => ({ ...file }));
    const changed: ProjectFile[] = [];
    if (!seen.size) return refuse(409, "Read the code first, then change it."); // also after another game opened
    for (const [name, text] of sent) {
      const source = text.replace(/\r\n?/g, "\n"); // as the editor keeps it
      const file = files.find(({ path }) => fileName(path) === name);
      if (!file) {
        if (seen.has(name)) return refuse(409, CHANGED); // deleted since
        if (!game.growable())
          return refuse(400, `This game has no ${name}, and a sample's files are fixed. It has ${files.map(({ path }) => fileName(path)).join(", ")}.`);
        const { path, error } = newFileName(name, files);
        if (error || path !== name) return refuse(400, error ?? `Call it ${path}.`);
        const added = { path, source };
        files.push(added);
        changed.push(added);
      } else if (file.source !== source) {
        if (!seen.has(file.path)) return refuse(409, `Read ${name} first, then change it.`);
        if (seen.get(file.path) !== file.source) return refuse(409, CHANGED);
        file.source = source;
        changed.push(file);
      }
    }
    if (!changed.length) return verdict();
    const before = JSON.stringify(game.files());
    const result = await game.run(files, over);
    if (!result.ok) return JSON.stringify(game.files()) === before ? refuse(400, result.message) : refuse(409, CHANGED);
    see(changed);
    did(`Changed ${files.filter((file) => changed.includes(file)).map(({ path }) => fileName(path)).join(", ")}`); // the editor shows the last
    await delay(250); // a few frames, for `draw` to fail in
    return verdict();
  };

  return async ({ method, path: whole, body }, did, over) => {
    const path = whole.split("?")[0]!;
    if (game.files() !== last) seen.clear(); // another game
    last = game.files();
    const player = game.player();
    const scrub = player?.__scrub;
    if (method === "GET") {
      if (path === "/project") {
        seen.clear();
        see(game.files());
        did("Read the code");
        return ok(game.files().map((file) => [fileName(file.path), file.source]));
      }
      if (path.startsWith("/files/")) {
        const file = game.files().find((file) => fileName(file.path) === path.slice(7));
        if (!file) return refuse(404, `There is no ${path.slice(7)}. GET /project has every file.`);
        see([file]);
        did(`Read ${fileName(file.path)}`);
        return ok(file.source);
      }
      if (path === "/state") {
        did("Looked at the game's state");
        // `pending_steps`: every step is over once /time answers.
        return ok({ ...state(), pending_steps: 0 });
      }
      return refuse(404, `The sandbox doesn't answer GET ${path}.`);
    }
    // A tab out of sight doesn't draw, and nothing changes until it does.
    if (document.hidden)
      return refuse(503, "The sandbox tab is out of sight, so the game isn't running. Ask your user to bring it into view.");
    if (path.startsWith("/files/") || path === "/reload-source" || path === "/reload-project") {
      const name = path.startsWith("/files/") ? path.slice(7) : fileName(game.files()[0]!.path);
      return write(path === "/reload-project" ? JSON.parse(body) : [[name, body]], did, over);
    }
    if (path === "/reset") {
      const result = await game.restart();
      if (!result.ok) return refuse(400, result.message);
      did("Started the game over");
      return ok();
    }
    if (!player || !scrub) return refuse(503, "The game is loading. Try again in a second.");
    switch (path) {
      case "/time": {
        const { type, frames = 1, tts } = JSON.parse(body) as { type: string; frames?: number; tts?: number };
        if (type === "resume") {
          await pause(scrub, false, over);
          did("Resumed the game");
          return ok();
        }
        if (type !== "cancel" && type !== "set" && type !== "advance")
          return refuse(400, `Unknown time command ${type}: use cancel (pause), resume or advance.`);
        // `functor mcp` pauses by setting the time that it just read.
        if (type === "set" && Math.abs((tts ?? NaN) - (state().tts ?? NaN)) > 1)
          return refuse(400, "The sandbox can't set the time. Go to a frame with /seek.");
        await pause(scrub, true, over);
        if (type !== "advance") {
          did("Paused the game");
          return ok();
        }
        if (!(frames >= 1 && frames <= 300)) return refuse(400, "Step 1 to 300 frames at a time.");
        for (let left = frames; left > 0; left--) {
          const from = scrub.frame();
          scrub.step();
          await until(() => scrub.frame() !== from, over);
        }
        did(frames === 1 ? "Stepped the game" : `Stepped the game ${frames} frames`);
        return ok();
      }
      case "/rewind":
      case "/seek": {
        const { frame } = JSON.parse(body) as { frame: number };
        const { oldest = 0, newest = 0 } = state().clock?.recorded ?? {};
        if (!(frame >= oldest && frame <= newest))
          return refuse(409, `Frame ${frame} isn't recorded: ${oldest} to ${newest} are.`);
        scrub.seek(frame - 1); // the slider counts from 0
        await until(() => scrub.paused() && state().frame === frame, over);
        did(`Went to frame ${frame}`);
        return ok();
      }
      case "/input": {
        const input = JSON.parse(body) as { type: string; key?: string; down?: boolean; button?: string; x?: number; y?: number };
        if (input.type === "key") {
          const code = KEYS.indexOf(input.key?.toLowerCase() ?? "");
          if (code < 1) return refuse(400, `There is no key ${input.key}. The keys: ${KEYS.slice(1).join(" ")}`);
          if (!scrub.scheduleKeyInputs([{ frame: 0, code, isDown: !!input.down }]))
            return refuse(503, "The game isn't running yet.");
          did(input.down ? `Pressed ${input.key}` : `Let go of ${input.key}`);
          return ok();
        }
        if (input.type !== "mouse_move" && input.type !== "mouse_button")
          return refuse(400, "The sandbox takes key, mouse_move and mouse_button.");
        if (!game.pointer()) return refuse(409, "This game captures the mouse, which only a person can let it do. Use its keys.");
        if (scrub.paused()) return refuse(409, "The mouse works only while the game plays. Resume it first.");
        const canvas = player.document.getElementById("canvas")!;
        const { left, top } = canvas.getBoundingClientRect();
        const { MouseEvent } = player as Window & typeof globalThis;
        const move = input.type === "mouse_move";
        if (move) mouse = { clientX: left + (input.x ?? 0), clientY: top + (input.y ?? 0) };
        const button = move ? 0 : BUTTONS.indexOf(input.button ?? "");
        if (button < 0) return refuse(400, "The buttons are left, middle and right.");
        canvas.dispatchEvent(
          new MouseEvent(move ? "mousemove" : input.down ? "mousedown" : "mouseup", { ...mouse, button, bubbles: true, cancelable: true }),
        );
        did(move ? "Moved the mouse" : input.down ? "Pressed the mouse" : "Let go of the mouse");
        return ok();
      }
      case "/capture": {
        const canvas = player.document.getElementById("canvas") as HTMLCanvasElement;
        // Right after the runtime draws, before the browser clears the buffer.
        const url = await new Promise<string>((done) => {
          const gone = () => done("");
          player.addEventListener("pagehide", gone, { once: true });
          player.requestAnimationFrame(() => {
            player.removeEventListener("pagehide", gone);
            done(canvas.toDataURL("image/png"));
          });
        });
        if (!url) return refuse(409, "The game started over. Ask again.");
        did("Took a picture");
        return { status: 200, base64: url.slice(url.indexOf(",") + 1), type: "image/png" };
      }
      default:
        return refuse(404, `The sandbox doesn't answer ${method} ${path}.`);
    }
  };
};
