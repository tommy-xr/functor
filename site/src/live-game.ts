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
  /** `requestedFrame`: a seek the game hasn't taken yet. */
  view(): { requestedFrame: number | null };
  setPreview(preview: {
    enabled: boolean;
    seconds: number;
    rate: number;
    mode: number;
    past: boolean;
    future: boolean;
  }): void;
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
  /** What the game is failing on, or "". */
  error(): string;
  /** Hide the game's own error panel and report each change to it instead. */
  onError(seen: () => void): void;
  /** Stop drawing while the game is off screen. */
  show(visible: boolean): void;
}

// The runtime's key code for Num0; the other digits follow it.
const NUM0 = 34;
const BOOT_TIMEOUT_MS = 40000;
// Long, because a slow computer still applies the change after we give up.
const PUSH_TIMEOUT_MS = 30000;

export const delay = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));

/**
 * Wait `ms`, or until `over`, not counting time while `stopped`. A hidden tab
 * always stops the game.
 */
export const delayWhile = async (
  ms: number,
  stopped: () => boolean = () => false,
  over: () => boolean = () => false,
) => {
  for (let left = ms; left > 0 && !over();) {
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
    let late = false;
    void delayWhile(BOOT_TIMEOUT_MS).then(() => (late = true));
    const response = await fetch(entry, { signal: AbortSignal.timeout(BOOT_TIMEOUT_MS) });
    if (!response.ok) throw new Error(`${entry}: ${response.status}`);
    source = await response.text();
    while (!((scrubOf()?.frame() ?? 0) > 5)) {
      if (late) throw new Error("the game did not start");
      await delay(80);
    }
  } catch (error) {
    frame.remove();
    throw error;
  }
  const scrub = scrubOf()!;

  let logged = "";
  let onError = () => {};
  let lastId = 0;
  const waiting = new Map<number, (result: SetSourceResult) => void>();
  window.addEventListener("message", (event) => {
    if (event.source !== frame.contentWindow) return;
    const message = asPlayerMessage(event.data);
    // Only a failing draw reaches the engine's panel. The rest it just logs.
    if (
      message?.type === "functor-lang-console" &&
      message.level === "error" &&
      /^\[functor-lang\] .+? error at /.test(message.message)
    ) {
      logged = message.message;
      onError();
    }
    if (message?.type !== "functor-lang-set-source-result" || message.id === undefined) return;
    // The game skips to the newest of several edits, so this answers the older ones too.
    for (const [id, done] of waiting) {
      if (id > message.id) continue;
      if (message.ok) logged = "";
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
            done(reply);
          });
          frame.contentWindow?.postMessage(message, "*");
        }),
        delayWhile(
          PUSH_TIMEOUT_MS,
          () => false,
          () => !waiting.has(id),
        ).then(() => ({
          ok: false,
          message: "The game did not answer.",
        })),
      ]);
    },
    error() {
      const panel = frame.contentDocument?.getElementById("functor-lang-error");
      return panel && panel.style.display !== "none" ? panel.textContent! : logged;
    },
    onError(seen) {
      onError = seen;
      const { head, body } = frame.contentDocument!;
      const style = document.createElement("style");
      style.textContent = "#functor-lang-error { visibility: hidden }";
      head.append(style);
      new MutationObserver((changes) => {
        const panel = body.querySelector("#functor-lang-error");
        if (panel && changes.some(({ target }) => target === panel || target === body)) seen();
      }).observe(body, { childList: true, subtree: true, attributeFilter: ["style"] });
    },
    show(visible) {
      frame.style.display = visible ? "" : "none";
    },
  };
};
