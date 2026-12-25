// The desktop app's time slider, for a game running in the page: pause, step,
// drag back, and Look ahead.

import type { LiveGame } from "./live-game.js";

const svg = (paths: string) =>
  `<svg class="i" viewBox="0 0 24 24" aria-hidden="true">${paths}</svg>`;
const PLAY = svg('<path d="M7 4.5v15l12-7.5z"/>');
const PAUSE = svg('<path d="M8 5v14M16 5v14"/>');
const STEP = svg('<path d="M6 5l9 7-9 7zM19 5v14"/>');
const AHEAD = svg(
  '<circle cx="5" cy="17" r="2.6"/><path d="M8.5 12.5h.01M12 9.2h.01M16 8.6h.01M20 11h.01" stroke-width="3"/>',
);

const AHEAD_SECONDS = 1.4;
const AHEAD_FRAMES = AHEAD_SECONDS * 60;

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
    <button class="btn ahead" aria-label="Look ahead" aria-pressed="false">${AHEAD}<span>Look ahead</span></button>`;
  const get = <T extends HTMLElement>(selector: string) => el.querySelector<T>(selector)!;
  const [play, step, ahead, clock] = [get(".play"), get(".step"), get(".ahead"), get(".clock")];
  const [past, soon, knob, dots] = [get(".past"), get(".soon"), get(".knob"), get(".dots")];
  const range = get<HTMLInputElement>("input");

  let game: LiveGame | null = null;
  let looking = false;
  let marks: { frame: number; color: string }[] = [];
  let drawn = "";

  const look = (on: boolean) => {
    looking = on;
    ahead.setAttribute("aria-pressed", String(on));
    game?.scrub.setPreview({ enabled: on, seconds: AHEAD_SECONDS, rate: 3, mode: 3 });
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
  ahead.onclick = () => {
    if (!looking) pause();
    look(!looking);
  };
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
    const key = [from, to, now, paused, looking, marks.length, marks.at(-1)?.color].join();
    if (key === drawn || to <= from) return;
    drawn = key;
    const end = looking ? Math.max(to, now + AHEAD_FRAMES) : to;
    const at = (frame: number) => `${(100 * (frame - from)) / (end - from)}%`;
    drawPlay(paused);
    clock.textContent = !paused
      ? "Live"
      : to - now > 5
        ? `${((to - now) / 60).toFixed(1)} s ago`
        : "Paused";
    past.style.width = knob.style.left = soon.style.left = at(now);
    soon.style.width = looking ? `${(100 * AHEAD_FRAMES) / (end - from)}%` : "0";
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
