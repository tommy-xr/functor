// A running game in an iframe, driven from the page around it: send keys, hot
// reload its entry file, and reach the player's time controls.

import { asPlayerMessage } from "./protocol.js";
import type { SetSource, SetSourceResult } from "./protocol.js";

/** The part of the player's `__scrub` seam a page needs. */
export interface Scrub {
  paused(): boolean;
  togglePause(): void;
  step(): void;
  frame(): number;
  /** Oldest and newest recorded frame; empty before the first one. */
  range(): ArrayLike<number>;
  seek(frame: number): void;
  setPreview(preview: { enabled: boolean; seconds: number; rate: number; mode: number }): void;
  /** `frame` counts from now. */
  scheduleKeyInputs(inputs: { frame: number; code: number; isDown: boolean }[]): boolean;
}

export interface LiveGame {
  scrub: Scrub;
  /** The entry file as it is running now. */
  source(): string;
  /** Press and release a number key. */
  key(...digits: number[]): void;
  /** Hot reload the entry file, keeping the game's state. */
  push(source: string): Promise<{ ok: boolean; message: string }>;
  /** Stop drawing while the game is off screen. */
  show(visible: boolean): void;
}

// The runtime's key code for Num0; the other digits follow it.
const NUM0 = 34;
const BOOT_TIMEOUT_MS = 40000;
// Long, because a slow computer still applies the change after we give up.
const PUSH_TIMEOUT_MS = 30000;

export const delay = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));

/** Wait `ms`, not counting time while `stopped`. A hidden tab always stops the game. */
export const delayWhile = async (ms: number, stopped: () => boolean = () => false) => {
  for (let left = ms; left > 0;) {
    const from = performance.now();
    await delay(Math.min(left, 100));
    if (!document.hidden && !stopped()) left -= performance.now() - from;
  }
};

/** Mounts the game filling `el`, and resolves once it is running. */
export const mountGame = async (
  el: HTMLElement,
  title: string,
  entry: string,
  siblings: string[],
): Promise<LiveGame> => {
  const query = new URLSearchParams({
    game: entry,
    cursor: "visible",
    scrubber: "hidden",
    touch: "passive",
  });
  for (const file of [entry, ...siblings]) query.append("file", file);
  const frame = document.createElement("iframe");
  frame.title = title;
  frame.src = `player.html?${query}`;
  el.append(frame);
  const scrubOf = () => (frame.contentWindow as (Window & { __scrub?: Scrub }) | null)?.__scrub;

  let source = "";
  try {
    const response = await fetch(entry);
    if (!response.ok) throw new Error(`${entry}: ${response.status}`);
    source = await response.text();
    let late = false;
    void delayWhile(BOOT_TIMEOUT_MS).then(() => (late = true));
    while (!((scrubOf()?.frame() ?? 0) > 5)) {
      if (late) throw new Error("the game did not start");
      await delay(80);
    }
  } catch (error) {
    frame.remove();
    throw error;
  }
  const scrub = scrubOf()!;

  let lastId = 0;
  const waiting = new Map<number, (result: SetSourceResult) => void>();
  window.addEventListener("message", (event) => {
    if (event.source !== frame.contentWindow) return;
    const message = asPlayerMessage(event.data);
    if (message?.type !== "functor-lang-set-source-result" || message.id === undefined) return;
    // The game skips to the newest of several edits, so this answers the older ones too.
    for (const [id, done] of waiting) {
      if (id > message.id) continue;
      done(message);
      waiting.delete(id);
    }
  });

  return {
    scrub,
    source: () => source,
    key(...digits) {
      scrub.scheduleKeyInputs(
        digits.flatMap((digit, i) => [
          { frame: 4 * i + 1, code: NUM0 + digit, isDown: true },
          { frame: 4 * i + 3, code: NUM0 + digit, isDown: false },
        ]),
      );
    },
    async push(next) {
      const id = ++lastId;
      const message: SetSource = { type: "functor-lang-set-source", source: next, id };
      return Promise.race([
        new Promise<SetSourceResult>((done) => {
          waiting.set(id, (reply) => {
            // Even a reply that comes too late says what is running.
            if (reply.ok) source = next;
            // The page explains a rejected edit itself.
            else
              frame.contentDocument
                ?.getElementById("functor-lang-error")
                ?.style.setProperty("display", "none");
            done(reply);
          });
          frame.contentWindow?.postMessage(message, "*");
        }),
        delayWhile(PUSH_TIMEOUT_MS).then(() => ({
          ok: false,
          message: "The game did not answer.",
        })),
      ]);
    },
    show(visible) {
      frame.style.display = visible ? "" : "none";
    },
  };
};
