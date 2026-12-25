import { createContext, useCallback, useContext, useEffect, useRef, useState } from "react";
import type { PointedAt, Transport, TransportCall } from "./generated/protocol";
import type { Send } from "./socket";

/** A spot picked in the game: what the agent is told, and where on the picture (0..1, of that `aspect`) its pin goes. */
export type Pin = { at: PointedAt; x: number; y: number; aspect: number };

/** Nothing, its before and after pictures, or both versions played (`Versions`). */
type Comparing = false | "pictures" | "both";

/**
 * Pointing at the game (`POST /pick`): the pins the next message carries,
 * and whether the next click on the picture places one. The game holds still
 * from the first click to the send, so the pins stay on what they mark.
 */
export type Pointing = {
  pins: Pin[];
  picking: boolean;
  /** Null where no composer shares the page to take a pin (a pane in its own window). */
  start: (() => void) | null;
  cancel: () => void;
  add: (pin: Pin) => void;
  remove: (index: number) => void;
  /** What a change shows in the game's place (`ReviewBar`), which holds it still too. */
  comparing: Comparing;
  compare: (on: Comparing) => void;
  /** A message carrying these went: they go, any placed since stay. */
  sent: (pins: Pin[]) => void;
};

export const PointingContext = createContext<Pointing | null>(null);
export const usePointingAt = () => useContext(PointingContext);

/**
 * Holds `session`'s game still while `wanted`, from `hold()` on, and lets it
 * go on after, unless it moved meanwhile. A game the user paused is left
 * alone. `onPlayed`: it plays again though held.
 */
function useHold(session: string | null, transport: Transport | null, wanted: boolean, send: Send, onPlayed: () => void): () => void {
  // The pause this asked for, its own to end: `frame` once the game confirms
  // it, `seek` the last one asked for before it.
  const held = useRef<{ frame: number | null; seek: number } | null>(null);
  // The `seek` its resume went after, until the clock shows it.
  const resuming = useRef<number | null>(null);
  const latest = useRef({ send, onPlayed });
  latest.current = { send, onPlayed };
  const ask = (call: TransportCall) => latest.current.send({ type: "transport", call });
  useEffect(() => {
    held.current = null;
    resuming.current = null;
  }, [session]);
  useEffect(() => {
    // No clock while disconnected: what is held waits for it.
    if (!transport?.clock) return;
    const hold = held.current;
    if (!transport.paused) {
      // Wanted again as it resumed: now there is something to pause.
      const again = resuming.current !== null && wanted;
      resuming.current = null;
      if (again && ask({ type: "pause" })) held.current = { frame: null, seek: transport.seek };
      if (held.current?.frame === null) return;
      // Played meanwhile: a later pause is not ours.
      held.current = null;
      if (wanted) latest.current.onPlayed();
      return;
    }
    // Sought since: the core let that resume drop.
    if (resuming.current !== transport.seek) resuming.current = null;
    if (!hold) return;
    hold.frame ??= transport.frame;
    // Stepped or scrubbed since, or stopped by a scrub: it is where the user put it.
    const behind = transport.recorded !== null && transport.frame < transport.recorded[1];
    if (behind || hold.frame !== transport.frame || hold.seek !== transport.seek) held.current = null;
    else if (!wanted && ask({ type: "let_go", seek: hold.seek })) {
      held.current = null;
      resuming.current = hold.seek;
    }
  }, [transport, wanted]);
  return () => {
    if (transport?.clock && !transport.paused && ask({ type: "pause" })) held.current = { frame: null, seek: transport.seek };
  };
}

/** `session` names the game pointed at: another one drops the pins. `onPinned` runs as one lands; null, none can be placed. */
export function usePointing(session: string | null, transport: Transport | null, send: Send, onPinned: (() => void) | null): Pointing {
  const [pins, setPins] = useState<Pin[]>([]);
  const [picking, setPicking] = useState(false);
  const [comparing, setComparing] = useState<Comparing>(false);
  const cancel = useCallback(() => setPicking(false), []);
  // A moving picture takes no pin, and is what is looked at.
  const played = () => {
    setPicking(false);
    setComparing(false);
  };
  const hold = useHold(session, transport, picking || pins.length > 0 || !!comparing, send, played);
  useEffect(() => {
    setPins([]);
    setPicking(false);
    setComparing(false);
  }, [session]);

  const start = () => {
    if (!transport?.clock) return;
    setPicking(true);
    hold();
  };
  const compare = (on: Comparing) => {
    setComparing(on);
    if (on) hold();
  };
  const add = (pin: Pin) => {
    setPins((p) => [...p, pin]);
    setPicking(false);
    onPinned?.();
  };
  const remove = (index: number) => setPins((p) => p.filter((_, i) => i !== index));
  const sent = useCallback((gone: Pin[]) => setPins((p) => p.filter((pin) => !gone.includes(pin))), []);
  return { pins, picking, start: onPinned && start, cancel, add, remove, comparing, compare, sent };
}

type Site = { path: string; line: number; in: string | null };
type Drawn = { shape: string; distance: number; position: PointedAt["position"]; layer: number | null; source: Site | null; stack: Site[] };
/** `POST /pick`'s answer, as far as it is used here. */
export type Picked = {
  frame: number;
  hit: (Pick<PointedAt, "position" | "normal"> & { distance: number }) | null;
  /** `hit`, nearest, then what is `behind` it; or why there is no code. */
  source?: { hit: Drawn | null; behind?: Drawn[]; error?: string };
};

/** The spot a pick found, and the code of the project's `files` that drew it; null for the sky. */
export function toSpot({ frame, hit, source }: Picked, files: readonly string[]): PointedAt | null {
  const found = source?.hit ? [source.hit, ...(source.behind ?? [])] : [];
  // A picture or text over the scene is hit where it is clear too: there, the scene is meant.
  const drawn = hit ? found.find((f) => f.layer === null || !/^(image|text)/.test(f.shape)) : found[0];
  // Found under a picture, it may itself be hidden by something the code isn't known of.
  if (!drawn || (hit && drawn !== found[0] && drawn.distance > hit.distance * 1.02 + 0.05)) {
    return hit && { position: hit.position, normal: hit.normal, frame };
  }
  // A sprite, or glass, is not the surface behind it.
  const same = hit && drawn.layer === null && Math.abs(hit.distance - drawn.distance) < hit.distance * 0.005 + 0.01;
  const spot: PointedAt = { position: drawn.position, normal: same ? hit.normal : null, frame };
  if (drawn.layer !== null) spot.layer = drawn.layer;
  // Drawn by the engine's own code, it is the project's call into that.
  const site = [drawn.source, ...drawn.stack].find((s) => s && files.includes(s.path));
  if (site) spot.code = { shape: drawn.shape, within: site.in, file: site.path, line: site.line };
  return spot;
}

/** Line `line` (from 1) of `text`, or where definition `within` starts if an edit moved it from there; null if that is gone. */
export function lineNow(text: string, line: number, within: string): number | null {
  const lines = text.split("\n");
  const indent = (l: string) => l.length - l.trimStart().length;
  // `Server.step` is `step` in `module Server`; in utils.fun, `Utils.step` is in no module.
  const [name, module = null] = within.split(".").reverse();
  const def = new RegExp(`^\\s*let\\s+${name}\\b`);
  const all = lines.flatMap((l, i) => (def.test(l) ? [i + 1] : []));
  const moduleOf = (start: number) => lines.slice(0, start).reverse().find((l) => /^(module\b|})/.test(l))?.match(/^module\s+(\w+)/)?.[1] ?? null;
  const own = all.filter((s) => moduleOf(s) === module);
  const named = own.length ? own : all.filter((s) => moduleOf(s) === null);
  // Not a local of that name.
  const least = Math.min(...named.map((s) => indent(lines[s - 1])));
  const starts = named.filter((s) => indent(lines[s - 1]) === least);
  const holds = (start: number) => {
    const next = lines.findIndex((l, i) => i >= start && /^\s*(let|type|module|expect|unit|open)\b/.test(l) && indent(l) <= indent(lines[start - 1]));
    return start <= line && (next < 0 ? line <= lines.length : line <= next);
  };
  return starts.some(holds) ? line : (starts[0] ?? null);
}

/** "Cylinder in whiteShapes", or null where its code isn't known. */
export function spotName({ code }: PointedAt): string | null {
  if (!code) return null;
  const shape = code.shape[0].toUpperCase() + code.shape.slice(1);
  return code.within ? `${shape} in ${code.within}` : shape;
}

/** What is drawn at `x`, `y` (0..1) of the session's picture, or why it can't be pointed at. */
export async function pick(debugUrl: string, files: readonly string[], x: number, y: number): Promise<Omit<Pin, "aspect"> | string> {
  try {
    const res = await fetch(new URL("/pick", debugUrl), { method: "POST", body: JSON.stringify({ x, y, source: true }) });
    if (!res.ok) return `Can't point here: ${await res.text()}`;
    const picked = (await res.json()) as Picked;
    const at = toSpot(picked, files);
    if (at) return { at, x, y };
    const why = picked.source?.error;
    return why ? `Can't point here: ${why}` : "Nothing there. Click something the game draws.";
  } catch {
    return "The game does not answer.";
  }
}
