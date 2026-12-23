// The landing page: the live game on the first screen with its three prepared
// requests, the loop in stills, and Gyro.

import { delay, mountGame } from "./live-game.js";
import type { LiveGame } from "./live-game.js";
import { mountTimeSlider } from "./time-slider.js";

const get = <T extends HTMLElement>(selector: string) => document.querySelector<T>(selector)!;
const small = matchMedia("(max-width: 760px)");
// Phones and reduced motion get a still and a button that starts the game.
const startsAlone = !small.matches && !matchMedia("(prefers-reduced-motion: reduce)").matches;

const YOU = "#5ee6f2";
const AGENT = "#ff3db8";

// ---------------------------------------------------------------- first screen

/** One prepared request: Gyro's reply, and the one line of the game it changes. */
interface PreparedRequest {
  ask: string;
  plan: string;
  done: string;
  was: string;
  to: string;
  /** The number key that sends Gyro to the spot. */
  arrive: number;
  /** Where Gyro stands (game.fun's `place`), so its words go under it. */
  gyro: number;
  /** Where the pin goes, in the game's world. */
  spot: [x: number, y: number, z: number];
}

const REQUESTS: PreparedRequest[] = [
  {
    ask: "Put a ramp here.",
    plan: "I'll add a ramp right before the edge. The ball is fast enough to make it.",
    done: "It clears the gap now.",
    was: "let ramps = []",
    to: "let ramps = [{ at: -2.6, run: 1.6, rise: 0.9 }]",
    arrive: 1,
    gyro: -3.5,
    spot: [-1.15, 1, 0.65],
  },
  {
    ask: "Put a city on the horizon.",
    plan: "Thirteen towers behind the grid, with some windows lit.",
    done: "There's your skyline.",
    was: "let towers = 0.0",
    to: "let towers = 13.0",
    arrive: 5,
    gyro: 5.2,
    spot: [4.5, 0.6, -13],
  },
  {
    ask: "Make it feel like the moon.",
    plan: "Less gravity, so the ball hangs in the air.",
    done: "Gravity is about a third of what it was.",
    was: "let gravity = 9.8",
    to: "let gravity = 3.0",
    arrive: 6,
    gyro: 3.6,
    spot: [3.6, 1, 0.65],
  },
];

// Keys that set what Gyro is doing (examples/neon-run/game.fun).
const LEAVE = 0;
const PROPOSE = 2;
const BUILD = 3;
const DONE = 4;

const hero = get("#hero");
const stage = get("#game");
const dock = get("#dock");
const ask = get("#ask");
const more = get("#more");
const point = get("#point");
const target = get<HTMLButtonElement>("#target");
const pin = get("#pin");
const say = get("#say");
const run = get<HTMLButtonElement>("#run");

let game: LiveGame | null = null;
let current: PreparedRequest | null = null;
let busy = false;
let introduced = false;
const kept = new Set<PreparedRequest>();

const time = mountTimeSlider(get("#time"), async () => {
  // Look ahead would draw Gyro many times over, so it steps out first.
  if (current && busy) {
    game?.key(LEAVE);
    await delay(90);
  }
});

// Project through the game's camera: eye (0.4, 3, 8.6), looking at (0.4, 1.9, 0), 45° tall.
const project = ([x, y, z]: PreparedRequest["spot"]): [left: number, top: number] => {
  const [w, h] = [stage.clientWidth, stage.clientHeight];
  const length = Math.hypot(1.1, 8.6);
  const [down, away] = [1.1 / length, 8.6 / length];
  const [dx, dy, dz] = [x - 0.4, y - 3, z - 8.6];
  const scale = (h * 1.2071) / (-dy * down - dz * away);
  return [w / 2 + scale * dx, h / 2 - scale * (dy * away - dz * down)];
};

const place = () => {
  if (!current) return;
  const [left, top] = project(current.spot);
  for (const at of [pin, target]) {
    at.style.left = `${left}px`;
    at.style.top = `${top}px`;
  }
  // Under Gyro, and never behind the request box.
  const height = stage.clientHeight;
  const floor = small.matches ? height : dock.offsetTop - 10;
  const under = project([current.gyro - 1.4, 1, 0.65])[0];
  const room = stage.clientWidth - say.offsetWidth - 12;
  say.style.left = `${Math.max(12, Math.min(under, room))}px`;
  say.style.top = `${Math.min(height * (small.matches ? 0.68 : 0.715), floor - say.offsetHeight)}px`;
};

const speak = (text: string, code = "") => {
  say.hidden = !text;
  get("#say-text").textContent = text;
  get("#say-code").textContent = code;
  get("#say-code").hidden = !code;
  place();
};

type Action = { label: string; primary?: boolean; act: (() => void) | string };

/** Fill the request box, keeping keyboard focus in it. */
const showAsk = (text: string, actions: Action[] = [], pinned = false) => {
  const focused = ask.contains(document.activeElement);
  const line = document.createElement("p");
  line.className = pinned ? "text pinned" : "text";
  line.textContent = text;
  const controls = actions.map(({ label, primary, act }) => {
    const control = document.createElement(typeof act === "string" ? "a" : "button");
    control.className = `btn ${primary ? "go" : "line"}`;
    control.textContent = label;
    if (typeof act === "string") (control as HTMLAnchorElement).href = act;
    else control.onclick = act;
    return control;
  });
  ask.replaceChildren(line, ...controls);
  if (focused) (controls.at(-1) ?? ask).focus();
};

// The first request is the visitor's to place: press Comment, then click the
// edge of the gap. Gyro only turns up once it has something to do.
const welcome = () => {
  current = REQUESTS[0]!;
  point.hidden = true;
  showAsk("The ball falls into the gap. Tell an agent what to change.", [
    { label: "Comment", primary: true, act: pointing },
  ]);
};

const pointing = () => {
  point.hidden = false;
  place();
  showAsk("Click the edge of the gap", [{ label: "Cancel", act: welcome }]);
  target.focus({ preventScroll: true });
};

point.onclick = (event) => {
  const at = target.getBoundingClientRect();
  const off = Math.hypot(
    event.clientX - (at.left + at.width / 2),
    event.clientY - (at.top + at.height / 2)
  );
  if (event.target !== target && off > at.width * 1.5) {
    showAsk("This demo knows one spot: the ring at the edge", [{ label: "Cancel", act: welcome }]);
    return;
  }
  point.hidden = true;
  offer(REQUESTS[0]!, false);
  ask.querySelector("button")!.focus({ preventScroll: true });
};
window.addEventListener("keydown", ({ key }) => {
  if (key === "Escape" && !point.hidden) welcome();
});

const offer = (request: PreparedRequest, showOthers: boolean) => {
  current = request;
  speak("");
  pin.hidden = false;
  place();
  showAsk(request.ask, [{ label: "Send", primary: true, act: () => void make(request) }], true);
  const others = showOthers ? REQUESTS.filter((other) => other !== request && !kept.has(other)) : [];
  more.replaceChildren(
    ...others.map((other) => {
      const button = document.createElement("button");
      button.textContent = other.ask;
      button.onclick = () => offer(other, true);
      return button;
    })
  );
};

const make = async (request: PreparedRequest) => {
  if (!game || busy) return;
  busy = true;
  more.replaceChildren();
  time.look(false);
  time.resume();
  time.mark(YOU, "You asked");
  showAsk("An agent is on its way");
  game.key(request.arrive);
  await delay(1300);
  if (!introduced) {
    introduced = true;
    speak("Hi, I'm Gyro, the agent on this page. I change the code when you ask.");
    showAsk("Gyro is looking at your comment");
    await delay(3200);
  }
  speak(request.plan);
  // Only the ramp has an outline to propose.
  if (request.arrive === 1) game.key(PROPOSE);
  await delay(2300);
  game.key(BUILD);
  showAsk("Changing the code");
  const diff = `- ${request.was}\n+ ${request.to}`;
  speak("Writing it.", diff);
  await delay(1500);
  const result = await game.push(game.source().replace(request.was, request.to));
  if (!result.ok) {
    speak(`That didn't work: ${result.message}`);
    showAsk("The game is as it was", [
      { label: "Try again", primary: true, act: () => settle(request, false) },
    ]);
    return;
  }
  time.mark(AGENT, "The code changed");
  game.key(DONE);
  pin.hidden = true;
  speak(request.done, diff);
  showAsk("Drag the slider back, or try Look ahead", [
    { label: "Undo", act: () => void undo(request) },
    { label: "Keep it", primary: true, act: () => settle(request, true) },
  ]);
};

const undo = async (request: PreparedRequest) => {
  if (!game || !busy) return;
  showAsk("Putting it back");
  const result = await game.push(game.source().replace(request.to, request.was));
  if (result.ok) time.mark(AGENT, "Put back");
  settle(request, !result.ok);
};

/** Gyro leaves, and the next request is offered. */
const settle = (request: PreparedRequest, keep: boolean) => {
  if (!busy) return;
  busy = false;
  if (keep) kept.add(request);
  time.look(false);
  time.resume();
  game?.key(LEAVE);
  speak("");
  const left = REQUESTS.filter((other) => !kept.has(other));
  const next = left.find((other) => other !== request) ?? left[0];
  if (next) return offer(next, true);
  current = null;
  pin.hidden = true;
  more.replaceChildren();
  showAsk("Your turn. This game is open in the sandbox.", [
    { label: "Open the sandbox", primary: true, act: "sandbox.html?example=neon-run" },
  ]);
};

/** Draw a game only while it is on screen. */
const showWhenVisible = (el: HTMLElement, live: LiveGame) =>
  new IntersectionObserver(([entry]) => live.show(entry!.isIntersecting), {
    rootMargin: "200px",
  }).observe(el);

const start = async () => {
  run.disabled = true;
  run.textContent = "Loading the game";
  try {
    game = await mountGame(stage, "Neon run, a live game", "examples/neon_run.fun", [
      "examples/neon-run/neon.fun",
      "examples/neon-run/gyro.fun",
    ]);
  } catch (error) {
    console.error("landing: the game did not start", error);
    run.disabled = false;
    run.textContent = "The game didn't start. Try again";
    return;
  }
  time.attach(game);
  hero.classList.add("live");
  welcome();
  showWhenVisible(stage, game);
};
run.onclick = () => void start();
window.addEventListener("resize", place);
if (startsAlone) void start();

// ------------------------------------------------------------- the loop, in stills

const steps = [...document.querySelectorAll<HTMLElement>("#steps li")];
const stills = [...document.querySelectorAll<HTMLElement>("#stills > div")];
steps.forEach((step, chosen) => {
  step.querySelector("button")!.onclick = () => {
    steps.forEach((other, i) => {
      other.classList.toggle("on", i === chosen);
      other.querySelector("button")!.setAttribute("aria-expanded", String(i === chosen));
      stills[i]!.classList.toggle("on", i === chosen);
    });
  };
});

// ------------------------------------------------------------------------ Gyro

const crew = get("#gyro-stage");
const crewRun = get<HTMLButtonElement>("#gyro-run");
const moods = [...document.querySelectorAll<HTMLButtonElement>("#moods button")];
let gyro: LiveGame | null = null;
let mood = 0;
moods.forEach((button, chosen) => {
  button.onclick = () => {
    mood = chosen;
    for (const other of moods) other.setAttribute("aria-pressed", String(other === button));
    gyro?.key(mood + 1);
  };
});

const startGyro = async () => {
  crewRun.disabled = true;
  try {
    gyro = await mountGame(crew, "Gyro, live", "examples/neon-run/moods.fun", [
      "examples/neon-run/neon.fun",
      "examples/neon-run/gyro.fun",
    ]);
  } catch (error) {
    console.error("landing: Gyro did not start", error);
    crewRun.disabled = false;
    return;
  }
  crew.classList.add("live");
  crewRun.hidden = true;
  gyro.key(mood + 1);
  showWhenVisible(crew, gyro);
};
crewRun.onclick = () => void startGyro();
if (startsAlone) {
  crewRun.hidden = true;
  const near = new IntersectionObserver(
    ([entry]) => {
      if (!entry!.isIntersecting) return;
      near.disconnect();
      void startGyro();
    },
    { rootMargin: "400px" }
  );
  near.observe(crew);
}

// A menu link to a section of this page leaves the phone menu open over it: close it.
for (const link of document.querySelectorAll<HTMLAnchorElement>('.site-nav a[href*="#"]')) {
  link.addEventListener("click", () => {
    get<HTMLInputElement>("#nav-toggle").checked = false;
  });
}

// Test seam for e2e/site-sandbox.mjs.
(window as Window & { __landing?: unknown }).__landing = { game: () => game, gyro: () => gyro };
