// Input for a game shown as a stream: captured by a click, forwarded until
// released. The rules for a key or button are `game-input.ts`.
import {
  useEffect,
  useRef,
  useState,
  type FocusEvent,
  type KeyboardEvent,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent,
  type RefObject,
} from "react";
import { flushSync } from "react-dom";
import type { GameInput, MouseButton, Pointer } from "./generated/protocol";
import { Held, keyDown, LockedCursor, wireKey } from "./game-input";
import { toSurface, type Rect, type Size } from "./game-view";
import type { Send } from "./socket";

const BUTTONS: Record<number, MouseButton> = { 0: "left", 1: "middle", 2: "right" };

/**
 * The native window locks the pointer itself (WKWebView refuses the Pointer
 * Lock API): it holds the cursor still and sends the mouse's deltas to
 * `window.functorPointer`. A browser uses `requestPointerLock`.
 */
const NATIVE_POINTER = (window as { functorNativePointer?: boolean }).functorNativePointer === true;
const nativePointer = (lock: boolean) =>
  (window as { ipc?: { postMessage(m: string): void } }).ipc?.postMessage(JSON.stringify({ pointer: lock ? "lock" : "unlock" }));

type Point = { x: number; y: number };

/** macOS 26 takes ⌘Esc for its Game Overlay. */
export const RELEASE_KEYS = /Mac|iPhone|iPad/.test(navigator.platform) ? "⌘." : "Meta+Esc";
export const RESIZE_DEBOUNCE_MS = 200;

/**
 * Click-to-capture input. While captured, keys and mouse go to the session
 * (moves and wheel coalesced to one per animation frame), and a
 * captured-mouse game gets the pointer locked, its moves then relative.
 * Releasing (⌘., ⌘Esc, the browser's Esc out of a lock, focus leaving the view
 * or the window, the view going away) lets go of every held key and button
 * on the wire, so nothing sticks.
 */
export function useCapture(
  send: Send,
  area: RefObject<HTMLDivElement | null>,
  rect: Rect | null,
  surface: [number, number] | null,
  pointer: Pointer,
  paused: boolean,
) {
  const [captured, setCaptured] = useState(false);
  const [locked, setLocked] = useState(false);
  const live = useRef({ captured, rect, surface, pointer, send });
  live.current = { captured, rect, surface, pointer, send };
  const held = useRef(new Held());
  const pending = useRef<{ move: Point | null; wheel: number; raf: number }>({ move: null, wheel: 0, raf: 0 });
  // The cursor the lock moves, from the press that took it; null unlocked.
  const cursor = useRef<LockedCursor | null>(null);

  // Stable across renders, reading the latest props through `live`.
  const [ops] = useState(() => {
    const input = (input: GameInput) => live.current.send({ type: "input", input });
    // The game's last pointer position: the next lock moves on from it, so
    // a free-look game does not turn by the jump to the new click.
    let last: Point | null = null;
    const flush = () => {
      const p = pending.current;
      cancelAnimationFrame(p.raf);
      p.raf = 0;
      if (p.move) {
        last = p.move;
        input({ type: "mouse_move", ...p.move });
      }
      if (p.wheel) input({ type: "mouse_wheel", delta: p.wheel });
      p.move = null;
      p.wheel = 0;
    };
    const schedule = () => {
      if (!pending.current.raf) pending.current.raf = requestAnimationFrame(flush);
    };
    /** Where `e` lands in the game's surface, through the letterbox. */
    const at = (e: { clientX: number; clientY: number }): Point | null => {
      const { rect, surface } = live.current;
      const el = area.current;
      if (!rect || !surface || !el) return null;
      // `rect` is in the padding box, inside the area's border.
      const box = el.getBoundingClientRect();
      const x = e.clientX - box.left - el.clientLeft;
      const y = e.clientY - box.top - el.clientTop;
      return toSurface(x, y, rect, { w: surface[0], h: surface[1] });
    };
    // Unlocked, the pointer's position; locked, the pointer does not move.
    const queueMove = (e: { clientX: number; clientY: number }) => {
      const point = cursor.current ? null : at(e);
      if (!point) return;
      pending.current.move = point;
      schedule();
    };
    const queueDelta = (dx: number, dy: number) => {
      if (!cursor.current || (!dx && !dy)) return;
      pending.current.move = cursor.current.move(dx, dy);
      schedule();
    };
    // Edges go at once, after the moves queued before them.
    const edges = (inputs: (GameInput | null)[]) => {
      const sent = inputs.filter((i) => i !== null);
      if (sent.length) flush();
      sent.forEach(input);
    };
    const lock = (e: { clientX: number; clientY: number }) => {
      const { pointer, surface } = live.current;
      if (pointer !== "captured") return;
      cursor.current = new LockedCursor(last ?? at(e) ?? { x: (surface?.[0] ?? 0) / 2, y: (surface?.[1] ?? 0) / 2 });
      if (NATIVE_POINTER) {
        nativePointer(true);
        setLocked(true);
        return;
      }
      // Refused (a rejected promise here, `pointerlockerror` in other
      // browsers), moves stay absolute.
      try {
        (area.current?.requestPointerLock() as Promise<void> | undefined)?.catch?.(fallBack);
      } catch {
        fallBack();
      }
    };
    const fallBack = () => {
      cursor.current = null;
      setLocked(false);
    };
    const unlock = () => {
      if (!cursor.current) return;
      cursor.current = null;
      setLocked(false);
      if (NATIVE_POINTER) nativePointer(false);
      else if (document.pointerLockElement === area.current) document.exitPointerLock();
    };
    const release = () => {
      if (!live.current.captured) return;
      flush();
      edges(held.current.releaseAll());
      unlock();
      live.current.captured = false;
      setCaptured(false);
    };
    return { flush, schedule, queueMove, queueDelta, edges, lock, fallBack, release };
  });

  // Let go when the view goes away (tab switch, session stop).
  useEffect(() => ops.release, [ops]);

  useEffect(() => {
    const el = area.current;
    if (!el) return;
    // React's wheel listener is passive; this one may cancel the page scroll.
    const onWheel = (e: WheelEvent) => {
      if (!live.current.captured || !e.deltaY) return;
      e.preventDefault();
      pending.current.wheel -= Math.sign(e.deltaY);
      ops.schedule();
    };
    // On the window, so a button let go outside the view is still released.
    const onMouseUp = (e: MouseEvent) => {
      const button = BUTTONS[e.button];
      if (button) ops.edges([held.current.button(button, false)]);
    };
    // The browser's lock: taken (moves become relative; dropped if the
    // capture ended while it was asked for), or ended by the browser (its
    // Esc, the view moving to another slot): the capture goes on, absolute,
    // while the view keeps focus.
    const onLockChange = () => {
      if (document.pointerLockElement === el) {
        if (cursor.current) setLocked(true);
        else document.exitPointerLock();
      } else if (cursor.current) {
        ops.fallBack();
        setTimeout(() => document.activeElement !== el && ops.release());
      }
    };
    // The native window's lock: deltas, or the window letting go on its own.
    const onNative = (msg: { dx?: number; dy?: number; lost?: boolean }) => {
      if (msg.lost) ops.release();
      else ops.queueDelta(msg.dx ?? 0, msg.dy ?? 0);
    };
    const win = window as { functorPointer?: typeof onNative };
    // A view over another has it meanwhile.
    const under = win.functorPointer;
    win.functorPointer = onNative;
    // Another app taking focus, or the page going away, keeps the view focused
    // but its key-ups never arrive.
    el.addEventListener("wheel", onWheel, { passive: false });
    window.addEventListener("mouseup", onMouseUp);
    window.addEventListener("blur", ops.release);
    window.addEventListener("pagehide", ops.release);
    document.addEventListener("pointerlockchange", onLockChange);
    document.addEventListener("pointerlockerror", ops.fallBack);
    return () => {
      if (win.functorPointer === onNative) {
        if (under) win.functorPointer = under;
        else delete win.functorPointer;
      }
      el.removeEventListener("wheel", onWheel);
      window.removeEventListener("mouseup", onMouseUp);
      window.removeEventListener("blur", ops.release);
      window.removeEventListener("pagehide", ops.release);
      document.removeEventListener("pointerlockchange", onLockChange);
      document.removeEventListener("pointerlockerror", ops.fallBack);
    };
  }, [area, ops]);

  const handlers = {
    // Mouse events, not pointer events: those report only the first button
    // of a chord going down and the last coming up.
    onMouseDown: (e: ReactMouseEvent<HTMLDivElement>) => {
      // Paused, there is nothing to capture for.
      if (paused) return;
      // The click that captures is not forwarded.
      if (!captured) {
        live.current.captured = true;
        setCaptured(true);
        e.currentTarget.focus();
        ops.lock(e);
        return;
      }
      const button = BUTTONS[e.button];
      const press = button ? held.current.button(button, true) : null;
      if (!press) return;
      ops.queueMove(e);
      ops.edges([press]);
    },
    onPointerMove: (e: PointerEvent<HTMLDivElement>) => {
      if (!captured) return;
      if (document.pointerLockElement === e.currentTarget) ops.queueDelta(e.movementX, e.movementY);
      else ops.queueMove(e);
    },
    onKeyDown: (e: KeyboardEvent<HTMLDivElement>) => {
      if (!captured) return;
      const { inputs, release, handled } = keyDown(held.current, e);
      if (handled) {
        // Kept from the app's shortcuts and the browser (Tab, F5, Space).
        e.preventDefault();
        e.stopPropagation();
      }
      if (release) ops.release();
      else ops.edges(inputs);
    },
    onKeyUp: (e: KeyboardEvent<HTMLDivElement>) => {
      const key = wireKey(e.code);
      const up = key ? held.current.key(key, false) : null;
      if (!up) return;
      e.preventDefault();
      ops.edges([up]);
    },
    // Focus moving elsewhere in the page ends the capture; the view moving
    // to another slot (an agent splitting beside it) gets it back first
    // (`GameHost`), so it does not.
    onBlur: (e: FocusEvent<HTMLDivElement>) => {
      const el = e.currentTarget;
      setTimeout(() => {
        if (document.activeElement !== el) ops.release();
      });
    },
    onContextMenu: (e: ReactMouseEvent) => {
      if (captured) e.preventDefault();
    },
  };
  return { captured, locked, release: ops.release, handlers };
}

/** `el`'s content size in CSS pixels, following resizes. */
export function useBoxSize(el: RefObject<HTMLElement | null>): Size | null {
  const [size, setSize] = useState<Size | null>(null);
  useEffect(() => {
    const target = el.current;
    if (!target) return;
    const observer = new ResizeObserver(([entry]) => {
      const { width: w, height: h } = entry!.contentRect;
      // Before this frame is painted, or the picture shows a frame at its old place.
      flushSync(() => setSize((s) => (s?.w === w && s.h === h ? s : { w, h })));
    });
    observer.observe(target);
    return () => observer.disconnect();
  }, [el]);
  return size;
}

/** `value`, first at once and then only after it has held still for `ms`. */
export function useDebounced<T>(value: T, ms: number): T {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    if (settled === null) {
      setSettled(value);
      return;
    }
    const t = setTimeout(() => setSettled(value), ms);
    return () => clearTimeout(t);
    // Only a new value restarts the wait.
  }, [value, ms]);
  return settled;
}

/** Shows `url`'s stream in `img`: set here rather than rendered, so the last one's request is aborted first, and on unmount. */
export function useStream(img: RefObject<HTMLImageElement | null>, url: string | null) {
  useEffect(() => {
    const el = img.current!;
    if (!url) return;
    el.src = url;
    return () => el.removeAttribute("src");
  }, [img, url]);
}
