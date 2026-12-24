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
  /** Null where no composer shares the page to take a pin (a pane in its own window). */
  start: (() => void) | null;
  cancel: () => void;
  add: (pin: Pin) => void;
  remove: (index: number) => void;
  /** A change's pictures are looked at in the game's place (`ReviewBar`), which holds it still too. */
  comparing: boolean;
  compare: (on: boolean) => void;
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
  // The pause this asked for, its own to end; `frame` once the game confirms it.
  const held = useRef<{ frame: number | null } | null>(null);
  // Its resume went, and the clock has not shown it yet.
  const resuming = useRef(false);
  const latest = useRef({ send, onPlayed });
  latest.current = { send, onPlayed };
  const ask = (type: "pause" | "resume") => latest.current.send({ type: "transport", call: { type } });
  useEffect(() => {
    held.current = null;
    resuming.current = false;
  }, [session]);
  useEffect(() => {
    // No clock while disconnected: what is held waits for it.
    if (!transport?.clock) return;
    const hold = held.current;
    if (!transport.paused) {
      // Wanted again as it resumed: now there is something to pause.
      const again = resuming.current && wanted;
      resuming.current = false;
      if (again && ask("pause")) held.current = { frame: null };
      if (held.current?.frame === null) return;
      // Played meanwhile: a later pause is not ours.
      held.current = null;
      if (wanted) latest.current.onPlayed();
      return;
    }
    if (!hold) return;
    hold.frame ??= transport.frame;
    // Stepped or scrubbed since, or it stopped on a seek: resuming behind the
    // newest step would drop the recorded future unasked.
    const behind = transport.recorded !== null && transport.frame < transport.recorded[1];
    if (behind || hold.frame !== transport.frame) held.current = null;
    else if (!wanted && ask("resume")) {
      held.current = null;
      resuming.current = true;
    }
  }, [transport, wanted]);
  return () => {
    if (transport?.clock && !transport.paused && ask("pause")) held.current = { frame: null };
  };
}

/** `session` names the game pointed at: another one drops the pins. `onPinned` runs as one lands; null, none can be placed. */
export function usePointing(session: string | null, transport: Transport | null, send: Send, onPinned: (() => void) | null): Pointing {
  const [pins, setPins] = useState<Pin[]>([]);
  const [picking, setPicking] = useState(false);
  const [comparing, setComparing] = useState(false);
  const cancel = useCallback(() => setPicking(false), []);
  // A moving picture takes no pin, and is what is looked at.
  const played = () => {
    setPicking(false);
    setComparing(false);
  };
  const hold = useHold(session, transport, picking || pins.length > 0 || comparing, send, played);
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
  const compare = (on: boolean) => {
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
