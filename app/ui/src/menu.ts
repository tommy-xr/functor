import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";

/** The tab an arrow key, Home or End moves to from tab `i` of `n` (the ARIA tabs pattern), wrapping. */
export function tabTarget(key: string, i: number, n: number): number | null {
  return key === "ArrowRight" ? (i + 1) % n
    : key === "ArrowLeft" ? (i - 1 + n) % n
    : key === "Home" ? 0
    : key === "End" ? n - 1
    : null;
}

/** What Escape closes, the last opened first. */
const closers: { close: () => void }[] = [];

window.addEventListener("keydown", (e) => {
  const top = closers.at(-1);
  // A menu, a captured game and a dialog take their own; a search with text clears first.
  // ⌘Esc only lets go of the game.
  if (e.key !== "Escape" || e.metaKey || e.defaultPrevented || !top || document.querySelector("dialog[open], [aria-modal=true]")) return;
  if (e.target instanceof HTMLInputElement && e.target.type === "search" && e.target.value) return;
  e.preventDefault();
  top.close();
});

/** While `open`, Escape calls `close`, wherever the focus is (WebKit doesn't focus a clicked button). */
export function useEscape(open: boolean, close: () => void) {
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
      if (!ref.current?.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("mousedown", close);
    return () => document.removeEventListener("mousedown", close);
  }, [open]);
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Escape") {
      if (!open) return;
      e.preventDefault();
      setOpen(false);
      ref.current?.querySelector<HTMLButtonElement>("button")?.focus();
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
