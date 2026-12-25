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

type Site = { file: string | null; line: number; in: string | null };
/** `POST /pick`'s answer, as far as it is used here. */
export type Picked = {
  frame: number;
  hit: Pick<PointedAt, "position" | "normal"> & { distance: number } | null;
  source?: {
    hit: { shape: string; distance: number; position: PointedAt["position"]; layer: number | null; source: Site | null; stack: Site[] } | null;
  };
};

/** The spot a pick found and the code of the project's `files` that drew it; null for the sky. */
export function toSpot({ frame, hit, source }: Picked, files: string[]): PointedAt | null {
  const drawn = source?.hit ?? null;
  // Writing no depth, a 2D layer or a translucent surface is in front of what did.
  const front = drawn && (!hit || drawn.distance < hit.distance * 0.98 - 0.05);
  const at = front ? { position: drawn.position, normal: null } : hit;
  if (!at) return null;
  const spot: PointedAt = { position: at.position, normal: at.normal, frame };
  if (!drawn) return spot;
  if (drawn.layer !== null) spot.layer = drawn.layer;
  // Drawn by the engine's own code, it is the project's call into that.
  for (const site of [drawn.source, ...drawn.stack]) {
    const file = site?.file && files.find((f) => f === site.file || f.endsWith(`/${site.file}`));
    if (site && file) return { ...spot, code: { shape: drawn.shape, within: site.in, file, line: site.line } };
  }
  return spot;
}

/** "Cylinder in whiteShapes", or null where its code isn't known. */
export function spotName({ code }: PointedAt): string | null {
  if (!code) return null;
  const shape = code.shape[0].toUpperCase() + code.shape.slice(1);
  return code.within ? `${shape} in ${code.within}` : shape;
}

/** What is drawn at `x`, `y` (0..1) of the session's picture, or why it can't be pointed at. */
export async function pick(debugUrl: string, files: string[], x: number, y: number): Promise<Omit<Pin, "aspect"> | string> {
  try {
    const res = await fetch(new URL("/pick", debugUrl), { method: "POST", body: JSON.stringify({ x, y, source: true }) });
    if (!res.ok) return `Can't point here: ${await res.text()}`;
    const at = toSpot((await res.json()) as Picked, files);
    return at ? { at, x, y } : "Nothing there. Click something the game draws.";
  } catch {
    return "The game does not answer.";
  }
}
