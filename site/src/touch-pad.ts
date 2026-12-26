// On-screen keys for touch screens. The keys come from the program itself: every
// `Key.*` it names (but F-keys and punctuation) gets a button, so an edited or shared game
// has the right ones.
// A game that reads `snapshot.touch` handles fingers itself and gets none.

import type { ProjectFile } from "./protocol.js";

/** What a sample calls its keys, by `Key` constructor: `{ Space: "Jump" }`. */
export type KeyNames = Record<string, string>;
/** What its arrows send, when not themselves: `{ Up: "W" }`. */
export type ArrowKeys = Partial<Record<"Left" | "Up" | "Down" | "Right", string>>;

interface PadKey {
  key: string;
  /** The `KeyboardEvent.code` player.html listens for. */
  code: string;
  label: string;
}

// WASD is what a game offers beside the arrows; it gets the arrows' buttons.
const ARROWS = [
  { key: "Left", twin: "A", label: "←" },
  { key: "Up", twin: "W", label: "↑" },
  { key: "Down", twin: "S", label: "↓" },
  { key: "Right", twin: "D", label: "→" },
] as const;

const codeOf = (key: string): string => {
  if (/^[A-Z]$/.test(key)) return `Key${key}`;
  if (key.startsWith("Num")) return `Digit${key.slice(3)}`;
  if (/^(Left|Up|Down|Right)$/.test(key)) return `Arrow${key}`;
  if (/^(Shift|Control|Alt)$/.test(key)) return `${key}Left`;
  return key;
};

/** The keys a program listens for: arrows, then the rest with Space last. */
export const padKeys = (
  sources: string[],
  names: KeyNames = {},
  instead: ArrowKeys = {}
): [PadKey[], PadKey[]] => {
  const code = sources
    .join("\n")
    .replace(/"(?:\\.|[^"\\\n])*"|\/\/.*/g, "")
    // An `expect` may press keys the game ignores.
    .replace(/^([ \t]*)expect\b.*(?:\n(?:\1[ \t)].*|[ \t]*$))*/gm, "");
  // The snapshot goes by its usual names, or by its annotation: `s: Input.snapshot`.
  const named = [...code.matchAll(/\b(\w+)\s*:\s*Input\.snapshot\b/g)].map(([, name]) => name);
  const snapshot = ["snap\\w*", "input", ...named].join("|");
  if (new RegExp(`\\b(${snapshot})\\.touch\\b`, "i").test(code)) return [[], []];

  const used = new Set(
    [
      ...code.matchAll(
        /\bKey\.([A-Z]|Num\d|Left|Up|Down|Right|Space|Enter|Shift|Control|Alt|Tab|Escape)\b/g
      ),
    ].map(([, key]) => key)
  );
  // Only a pair steers: A without D is just a letter.
  const both = (a: string, b: string) => used.has(a) && used.has(b);
  const twins = both("A", "D") ? "WASD" : both("W", "S") ? "WS" : "";
  const arrows: PadKey[] = [];
  for (const { key, twin, label } of ARROWS) {
    const twinned = twins.includes(twin) && used.has(twin);
    const send = used.has(key) ? key : twinned ? twin : null;
    if (send) arrows.push({ key, code: codeOf(instead[key] ?? send), label });
    if (twinned) used.delete(twin);
    used.delete(key);
  }
  const others = [...used]
    .sort((a, b) => Number(a === "Space") - Number(b === "Space") || a.localeCompare(b))
    .map((key) => ({ key, code: codeOf(key), label: names[key] ?? key.replace("Num", "") }));
  return [arrows, others];
};

/** Mount the pad in `host`; `target` is the window of the game being played. */
export const mountTouchPad = (host: HTMLElement, target: () => Window | null) => {
  const pad = document.createElement("div");
  pad.className = "touch-pad";
  pad.hidden = true;
  host.append(pad);

  // Which button each finger is on. A thumb can slide from ← to → without lifting.
  const fingers = new Map<number, { button: HTMLElement; game: Window }>();
  const send = (game: Window, type: "keydown" | "keyup", code: string) =>
    game.dispatchEvent(
      new (game as Window & typeof globalThis).KeyboardEvent(type, { code, cancelable: true })
    );
  const move = (id: number, button: HTMLElement | null) => {
    const last = fingers.get(id);
    if (last?.button === button) return;
    fingers.delete(id);
    const shared = (key: HTMLElement) => [...fingers.values()].some((f) => f.button === key);
    if (last && !shared(last.button)) {
      last.button.classList.remove("held");
      send(last.game, "keyup", last.button.dataset.code!);
    }
    const game = button && target();
    if (!button || !game) return;
    if (!shared(button)) {
      button.classList.add("held");
      send(game, "keydown", button.dataset.code!);
    }
    fingers.set(id, { button, game });
  };
  const under = ({ clientX, clientY }: PointerEvent) =>
    document.elementFromPoint(clientX, clientY)?.closest<HTMLElement>(".touch-pad button") ?? null;
  pad.addEventListener("pointerdown", (event) => {
    pad.setPointerCapture(event.pointerId); // so a lift off the pad is heard
    move(event.pointerId, under(event));
  });
  pad.addEventListener("pointermove", (event) => {
    if (event.buttons) move(event.pointerId, under(event));
  });
  pad.addEventListener("pointerup", (event) => move(event.pointerId, null));
  pad.addEventListener("pointercancel", (event) => move(event.pointerId, null));
  // Taking the focus would blur the game, and a blurred game lets go of its keys.
  pad.addEventListener("touchstart", (event) => event.preventDefault(), { passive: false });
  pad.addEventListener("mousedown", (event) => event.preventDefault());
  // A switch or a screen reader clicks without a pointer.
  pad.addEventListener("click", (event) => {
    if (event.detail > 0) return;
    move(-1, (event.target as Element).closest<HTMLElement>("button"));
    setTimeout(() => move(-1, null), 100);
  });

  let shown = "";
  /** Show the keys `files` listen for, named as the sample names them. */
  return (files: ProjectFile[], names?: KeyNames, instead?: ArrowKeys) => {
    for (const id of [...fingers.keys()]) move(id, null);
    const groups = padKeys(
      files.map((file) => file.source),
      names,
      instead
    );
    if (JSON.stringify(groups) === shown) return;
    shown = JSON.stringify(groups);
    pad.replaceChildren(
      ...groups.map((keys) => {
        const group = document.createElement("div");
        for (const { key, code, label } of keys) {
          const button = document.createElement("button");
          button.type = "button";
          button.textContent = label;
          button.dataset.key = key;
          button.dataset.code = code;
          if (/[←↑↓→]/.test(label)) button.setAttribute("aria-label", key);
          group.append(button);
        }
        return group;
      })
    );
    pad.hidden = groups.every((keys) => !keys.length);
  };
};
