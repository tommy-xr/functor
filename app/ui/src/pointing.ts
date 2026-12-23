import { createContext, useCallback, useContext, useEffect, useRef, useState } from "react";
import type { PointedAt, Transport } from "./generated/protocol";
import type { Send } from "./socket";

/** A spot picked in the game: what the agent is told, and where on the picture (0..1, of that `aspect`) its pin goes. */
export type Pin = { at: PointedAt; x: number; y: number; aspect: number };

/**
 * Pointing at the game (`POST /pick`): the pins the next message carries,
 * and whether the next click on the picture places one. The game holds still
 * from the first click to the send, so the pins stay on what they mark.
 */
export type Pointing = {
  pins: Pin[];
  picking: boolean;
  start: () => void;
  cancel: () => void;
  add: (pin: Pin) => void;
  remove: (index: number) => void;
  /** A message carrying these went: they go, any placed since stay. */
  sent: (pins: Pin[]) => void;
};

/** Null where no composer shares the page (the game in its own window). */
export const PointingContext = createContext<Pointing | null>(null);
export const usePointingAt = () => useContext(PointingContext);

/** `session` names the game pointed at: another one drops the pins. `onPinned` runs as one lands. */
export function usePointing(session: string | null, transport: Transport | null, send: Send, onPinned: () => void): Pointing {
  const [pins, setPins] = useState<Pin[]>([]);
  const [picking, setPicking] = useState(false);
  // The pause pointing asked for, ours to end; `frame` once the game confirms it.
  const held = useRef<{ frame: number | null } | null>(null);
  // Our resume went, and the clock has not shown it yet.
  const resuming = useRef(false);
  const cancel = useCallback(() => setPicking(false), []);
  useEffect(() => {
    held.current = null;
    resuming.current = false;
    setPins([]);
    setPicking(false);
  }, [session]);
  useEffect(() => {
    // No clock while disconnected: what is held waits for it.
    if (!transport?.clock) return;
    const hold = held.current;
    if (!transport.paused) {
      // Pointed again as it resumed: now there is something to pause.
      const again = resuming.current && picking;
      resuming.current = false;
      if (again && send({ type: "transport", call: { type: "pause" } })) held.current = { frame: null };
      if (held.current?.frame === null) return;
      // Played meanwhile: a later pause is not ours, and a moving picture takes no pin.
      held.current = null;
      setPicking(false);
      return;
    }
    if (!hold) return;
    hold.frame ??= transport.frame;
    // Stepped or scrubbed since: resuming there would drop the recorded future unasked.
    if (hold.frame !== transport.frame) held.current = null;
    else if (!picking && !pins.length && send({ type: "transport", call: { type: "resume" } })) {
      held.current = null;
      resuming.current = true;
    }
  }, [transport, picking, pins.length, send]);

  const start = () => {
    if (!transport?.clock) return;
    setPicking(true);
    if (transport.paused) return;
    if (send({ type: "transport", call: { type: "pause" } })) held.current = { frame: null };
  };
  const add = (pin: Pin) => {
    setPins((p) => [...p, pin]);
    setPicking(false);
    onPinned();
  };
  const remove = (index: number) => setPins((p) => p.filter((_, i) => i !== index));
  const sent = useCallback((gone: Pin[]) => setPins((p) => p.filter((pin) => !gone.includes(pin))), []);
  return { pins, picking, start, cancel, add, remove, sent };
}

/** What is drawn at `x`, `y` (0..1) of the session's picture, or why it can't be pointed at. */
export async function pick(debugUrl: string, x: number, y: number): Promise<Omit<Pin, "aspect"> | string> {
  try {
    const res = await fetch(new URL("/pick", debugUrl), { method: "POST", body: JSON.stringify({ x, y }) });
    if (!res.ok) return `Can't point here: ${await res.text()}`;
    const { frame, hit } = (await res.json()) as { frame: number; hit: { position: PointedAt["position"]; normal: PointedAt["normal"] } | null };
    if (!hit) return "Nothing solid there. Click an object or a surface.";
    return { at: { position: hit.position, normal: hit.normal, frame }, x, y };
  } catch {
    return "The game does not answer.";
  }
}
