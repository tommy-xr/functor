import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";

/** The tab an arrow key, Home or End moves to from tab `i` of `n` (the ARIA tabs pattern), wrapping. */
export function tabTarget(key: string, i: number, n: number): number | null {
  return key === "ArrowRight" ? (i + 1) % n
    : key === "ArrowLeft" ? (i - 1 + n) % n
    : key === "Home" ? 0
    : key === "End" ? n - 1
    : null;
}

/** Escape alone: ⌘Esc only lets go of the game, and one that ends an input method's composition is its own. */
export const isEscape = (e: { key: string; metaKey: boolean; isComposing: boolean; keyCode: number }) =>
  e.key === "Escape" && !e.metaKey && !e.isComposing && e.keyCode !== 229;

/** What Escape closes, the last opened first. */
const closers: { close: () => void }[] = [];

window.addEventListener("keydown", (e) => {
  const top = closers.at(-1);
  // A menu, a captured game and a dialog take their own; a search with text clears first.
  if (!isEscape(e) || e.defaultPrevented || !top || document.querySelector("dialog[open], [aria-modal=true]")) return;
  if (e.target instanceof HTMLInputElement && e.target.type === "search" && e.target.value) return;
  e.preventDefault();
  top.close();
});

/**
 * While `open` is truthy, Escape calls `close`, wherever the focus is (WebKit
 * doesn't focus a clicked button). Another truthy `open` counts as opened anew.
 */
export function useEscape(open: unknown, close: () => void) {
  const live = useRef(close);
  live.current = close;
  useEffect(() => {
    if (!open) return;
    const mine = { close: () => live.current() };
    closers.push(mine);
    return () => void closers.splice(closers.indexOf(mine), 1);
  }, [open]);
}

/** Space kept between a menu and the window's edges, in px. */
const MARGIN = 12;

/**
 * Keeps an open menu inside the window below the title bar: moved sideways
 * off an edge, and scrolling when it is taller than the room it opens into.
 */
function fit(wrapper: HTMLElement, pop: HTMLElement) {
  pop.style.maxHeight = pop.style.translate = pop.style.overflowY = "";
  const box = pop.getBoundingClientRect();
  const up = box.bottom <= wrapper.getBoundingClientRect().top + 1;
  // Narrow, the page scrolls and takes the title bar with it.
  const top = Math.max(0, document.querySelector(".titlebar")?.getBoundingClientRect().bottom ?? 0);
  const room = up ? box.bottom - top - MARGIN : innerHeight - box.top - MARGIN;
  // Padding and border count: every element is a border box.
  if (box.height > room) {
    pop.style.maxHeight = `${room}px`;
    pop.style.overflowY = "auto";
  }
  const over = Math.max(0, box.right - (innerWidth - MARGIN));
  const shift = Math.max(MARGIN - box.left, -over);
  if (over > 0 || box.left < MARGIN) pop.style.translate = `${shift}px 0`;
}

/**
 * A button-opened menu's behaviour, for a wrapper holding the button and the
 * `role=menu`: the first item focused on open, closed by a click outside or
 * Escape (back to the button), ArrowUp/Down wrapping through the items.
 */
export function useMenu() {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (!open) return;
    const wrapper = ref.current!;
    const pop = wrapper.querySelector<HTMLElement>("[role=menu], [role=dialog]");
    if (!pop) return;
    const place = () => fit(wrapper, pop);
    place();
    // What it holds can grow while it is open.
    const grown = new ResizeObserver(() => requestAnimationFrame(place));
    grown.observe(pop);
    window.addEventListener("resize", place);
    return () => {
      grown.disconnect();
      window.removeEventListener("resize", place);
    };
  }, [open]);
  useEffect(() => {
    if (!open) return;
    ref.current?.querySelector<HTMLButtonElement>("[role=menuitem]")?.focus();
    const close = (e: MouseEvent) => {
      if (ref.current?.contains(e.target as Node)) return;
      // A field in it saves on blur, which one removed never gets.
      const field = document.activeElement;
      if (field instanceof HTMLElement && ref.current?.contains(field)) field.blur();
      setOpen(false);
    };
    document.addEventListener("mousedown", close);
    return () => document.removeEventListener("mousedown", close);
  }, [open]);
  const close = () => {
    setOpen(false);
    ref.current?.querySelector<HTMLButtonElement>("button")?.focus();
  };
  useEscape(open, close);
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    // Here too, for a menu inside a dialog, which `useEscape` leaves alone.
    if (open && isEscape(e.nativeEvent)) {
      e.preventDefault();
      close();
      return;
    }
    const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
    if (!step) return;
    e.preventDefault();
    const items = [...(ref.current?.querySelectorAll<HTMLButtonElement>("[role=menuitem]") ?? [])];
    const at = items.indexOf(document.activeElement as HTMLButtonElement);
    items[(at + step + items.length) % items.length]?.focus();
  };
  return { open, setOpen, ref, onKeyDown };
}
