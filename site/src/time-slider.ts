// The desktop app's time slider, for a game running in the page: pause, step,
// drag back, and Show path.

import type { LiveGame } from "./live-game.js";

const svg = (paths: string) =>
  `<svg class="i" viewBox="0 0 24 24" aria-hidden="true">${paths}</svg>`;
const PLAY = svg('<path d="M7 4.5v15l12-7.5z"/>');
const PAUSE = svg('<path d="M8 5v14M16 5v14"/>');
const STEP = svg('<path d="M6 5l9 7-9 7zM19 5v14"/>');
const PATH = svg(
  '<circle cx="5" cy="17" r="2.6"/><path d="M8.5 12.5h.01M12 9.2h.01M16 8.6h.01M20 11h.01" stroke-width="3"/>',
);

const FPS = 60;
const HOLD_MS = 500;

export interface TimeSlider {
  attach(game: LiveGame): void;
  /** Put a dot on the slider at the current moment. */
  mark(color: string): void;
  look(on: boolean): void;
  resume(): void;
}

/** `onPlay` runs when the visitor plays on, perhaps from an earlier moment. */
export const mountTimeSlider = (el: HTMLElement, onPlay: () => void): TimeSlider => {
  el.innerHTML = `<button class="btn play"></button>
    <button class="btn step" aria-label="Forward one frame">${STEP}</button>
    <span class="clock"></span>
    <div class="track"><i class="past"></i><i class="soon"></i><span class="dots"></span>
      <input type="range" step="1" aria-label="Go back in time" /><i class="knob"></i></div>
    <button class="btn path" aria-label="Show path" aria-pressed="false" aria-haspopup="dialog" aria-expanded="false" title="Right-click, long press or press Down for options">${PATH}<span>Show path</span></button>
    <div class="path-menu" popover="manual" role="dialog" aria-label="Path options">
      <label><input type="checkbox" name="past" checked />Where it was</label>
      <label><input type="checkbox" name="future" checked />Where it will go</label>
      <label class="length">Length<span></span>
        <input type="range" name="seconds" min="0.5" max="5" step="0.1" value="1.4" /></label>
    </div>`;
  const get = <T extends HTMLElement>(selector: string) => el.querySelector<T>(selector)!;
  const [play, step, path, clock] = [get(".play"), get(".step"), get(".path"), get(".clock")];
  const [past, soon, knob, dots] = [get(".past"), get(".soon"), get(".knob"), get(".dots")];
  const range = get<HTMLInputElement>(".track input");

  let game: LiveGame | null = null;
  let looking = false;
  let marks: { frame: number; color: string }[] = [];
  let drawn = "";

  const menu = get(".path-menu");
  const option = (name: string) => get<HTMLInputElement>(`.path-menu [name=${name}]`);
  const [wasBox, willBox, length] = [option("past"), option("future"), option("seconds")];
  const pathFrames = () => Math.round(Number(length.value) * FPS);

  const look = (on: boolean) => {
    looking = on;
    path.setAttribute("aria-pressed", String(on));
    game?.scrub.setPreview({
      enabled: on,
      seconds: Number(length.value),
      rate: 3,
      mode: 3,
      past: wasBox.checked,
      future: willBox.checked,
    });
  };
  // The game takes a toggle on its next frame. Until then a second one would
  // undo the first, so go by what was asked for.
  let asked: boolean | null = null;
  let waited = 0;
  const isPaused = () => {
    const paused = game?.scrub.paused() ?? false;
    // A seek still on its way can win; then show what the game does.
    if (paused === asked || waited > 20) asked = null;
    return asked ?? paused;
  };
  const toggle = (paused: boolean) => {
    if (!game || isPaused() === paused) return;
    asked = paused;
    waited = 0;
    game.scrub.togglePause();
  };
  // The game also takes a seek on a later frame, and pauses as it does. Playing
  // on waits for that.
  let sought: number | null = null;
  let playNext: (() => void) | null = null;
  const moment = () => sought ?? game?.scrub.frame() ?? 0;
  const arrive = () => {
    if (sought === null || game!.scrub.view().requestedFrame !== null) return;
    sought = null;
    playNext?.();
    playNext = null;
  };
  const pause = () => {
    playNext = null;
    toggle(true);
  };
  const resume = (playing = () => {}) => {
    if (!isPaused()) return;
    dropLater();
    const play = () => {
      toggle(false);
      playing();
    };
    if (sought === null) play();
    else playNext = play;
  };

  // Playing on from an earlier moment drops what was recorded after it.
  const dropLater = () => {
    const now = moment();
    marks = marks.filter(({ frame }) => frame <= now);
  };

  play.onclick = () => {
    if (!isPaused()) return pause();
    resume(onPlay);
  };
  step.onclick = () => {
    if (isPaused()) game?.scrub.step();
    else pause();
  };
  const showPath = () => {
    if (!looking) pause();
    look(true);
  };
  // Set by a long press, whose release must not also press the button.
  let held = false;
  path.onclick = ({ detail }) => {
    // A click from the keyboard has no detail, and always counts.
    const release = held && detail > 0;
    held = false;
    if (release) return;
    if (looking) look(false);
    else showPath();
  };

  const describe = () => {
    // One direction always stays on.
    wasBox.disabled = !willBox.checked;
    willBox.disabled = !wasBox.checked;
    get(".length span").textContent =
      `${Number(length.value).toFixed(1)} s, ${pathFrames()} frames`;
  };
  describe();
  const openMenu = () => {
    if (menu.matches(":popover-open")) return;
    menu.showPopover();
    // Below the bar, clear of the picture, unless the window ends there.
    const button = path.getBoundingClientRect();
    const below = button.bottom + 12;
    const fits = below + menu.offsetHeight < innerHeight;
    const above = Math.max(8, button.top - menu.offsetHeight - 12);
    menu.style.top = `${fits ? below : above}px`;
    menu.style.right = `${Math.max(8, document.documentElement.clientWidth - button.right)}px`;
    path.setAttribute("aria-expanded", "true");
    get(".path-menu input:enabled").focus();
  };
  const closeMenu = () => {
    if (!menu.matches(":popover-open")) return;
    menu.hidePopover();
    path.setAttribute("aria-expanded", "false");
  };
  path.oncontextmenu = (event) => {
    event.preventDefault();
    openMenu();
  };
  // Safari on a phone sends no contextmenu for a long press.
  let holding = 0;
  path.onpointerdown = (event) => {
    held = false;
    if (event.pointerType !== "touch") return;
    holding = window.setTimeout(() => {
      held = true;
      openMenu();
    }, HOLD_MS);
  };
  path.onpointerup = path.onpointercancel = path.onpointerleave = () => clearTimeout(holding);
  menu.oninput = () => {
    describe();
    showPath();
  };
  path.onkeydown = (event) => {
    if (event.key !== "ArrowDown") return;
    event.preventDefault();
    openMenu();
  };
  document.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || !menu.matches(":popover-open")) return;
    event.preventDefault();
    closeMenu();
    path.focus();
  });
  const outside = (target: EventTarget | null) =>
    !menu.contains(target as Node) && !path.contains(target as Node);
  // Tabbing out closes it. A press on the menu's own text has no new focus, and
  // the release of a long press focuses the button.
  const leave = ({ relatedTarget }: FocusEvent) => {
    if (relatedTarget && outside(relatedTarget)) closeMenu();
  };
  menu.addEventListener("focusout", leave);
  path.addEventListener("focusout", leave);
  document.addEventListener("pointerdown", ({ target }) => {
    if (outside(target)) closeMenu();
  });
  // A press in the game's frame isn't seen here, but takes the focus.
  addEventListener("blur", closeMenu);
  addEventListener("resize", closeMenu);
  addEventListener("scroll", closeMenu);
  range.oninput = () => {
    pause();
    sought = Number(range.value);
    game?.scrub.seek(sought);
  };

  // Only on a change: replacing the icon under a held press loses the click.
  let icon: boolean | null = null;
  const drawPlay = (paused: boolean) => {
    if (paused === icon) return;
    icon = paused;
    play.innerHTML = paused ? PLAY : PAUSE;
    play.setAttribute("aria-label", paused ? "Play" : "Pause");
  };
  drawPlay(true);

  const draw = () => {
    requestAnimationFrame(draw);
    // Counted in frames: a slow computer needs longer to take the toggle.
    waited++;
    if (!game) return;
    arrive();
    const [from = 0, to = 0] = Array.from(game.scrub.range());
    const now = game.scrub.frame();
    const paused = isPaused();
    const ahead = looking && willBox.checked ? pathFrames() : 0;
    const key = [from, to, now, paused, ahead, marks.length, marks.at(-1)?.color].join();
    if (key === drawn || to <= from) return;
    drawn = key;
    const end = Math.max(to, now + ahead);
    const at = (frame: number) => `${(100 * (frame - from)) / (end - from)}%`;
    drawPlay(paused);
    clock.textContent = !paused
      ? "Live"
      : to - now > 5
        ? `${((to - now) / 60).toFixed(1)} s ago`
        : "Paused";
    past.style.width = knob.style.left = soon.style.left = at(now);
    soon.style.width = `${(100 * ahead) / (end - from)}%`;
    range.min = String(from);
    range.max = String(end);
    range.value = String(now);
    range.setAttribute("aria-valuetext", clock.textContent!);
    dots.replaceChildren(
      ...marks
        .filter(({ frame }) => frame >= from && frame <= to)
        .map(({ frame, color }) => {
          const dot = document.createElement("i");
          dot.className = "dot";
          dot.style.left = at(frame);
          dot.style.background = color;
          return dot;
        }),
    );
  };

  return {
    attach(next) {
      if (!game) draw();
      game = next;
    },
    mark(color) {
      dropLater();
      const frame = moment();
      marks = [...marks.filter((mark) => mark.frame !== frame), { frame, color }];
    },
    look,
    resume: () => resume(),
  };
};
