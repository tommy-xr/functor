// The landing page: the live game with a conversation about it over its code,
// the loop in stills, and Gyro.

import { Compartment, EditorState, StateEffect, StateField, Transaction } from "@codemirror/state";
import { Decoration, EditorView } from "@codemirror/view";
import { delayWhile, mountGame } from "./live-game.js";
import type { LiveGame } from "./live-game.js";
import { createMiniEditor } from "./mini-editor.js";
import { mountTimeSlider } from "./time-slider.js";

const get = <T extends HTMLElement>(selector: string) => document.querySelector<T>(selector)!;
const small = matchMedia("(max-width: 900px)");
// Phones and reduced motion get a still and a button that starts the game.
const startsAlone = !small.matches && !matchMedia("(prefers-reduced-motion: reduce)").matches;

const YOU = "#5ee6f2";
const AGENT = "#ff3db8";

const element = (tag: string, className = "", text = "") => {
  const el = document.createElement(tag);
  el.className = className;
  el.textContent = text;
  return el;
};

// ---------------------------------------------------------------- first screen

/** One prepared request: Gyro's replies, and the definition of the game it changes. */
interface PreparedRequest {
  ask: string;
  title: string;
  plan: string;
  done: string;
  was: string;
  to: string;
  /** Where the pin goes, in the game's world. */
  spot: Point;
}
type Point = [x: number, y: number, z: number];

const RAMP: PreparedRequest = {
  ask: "Put a ramp here.",
  title: "A ramp before the gap",
  plan: "A ramp right before the edge, so you leave it going up.",
  done: "The ramp is in. Want more air? Change rise to 1.6.",
  was: "let ramps = []",
  to: "let ramps = [\n  { at: -3.2, run: 1.8, rise: 1.2 }]",
  spot: [-1.4, 1, 0.65],
};
const REQUESTS: PreparedRequest[] = [
  RAMP,
  {
    ask: "Put a city on the horizon.",
    title: "A skyline",
    plan: "Towers behind the grid, with some windows lit.",
    done: "There's your skyline.",
    was: "let towers = 0.0",
    to: "let towers = 13.0",
    spot: [6, 0.6, -13],
  },
  {
    ask: "Make it feel like the moon.",
    title: "Less gravity",
    plan: "Less gravity, so it hangs in the air.",
    done: "Gravity is now 5.",
    was: "let gravity = 9.8",
    to: "let gravity = 5.0",
    spot: [4.5, 1, 0.65],
  },
];

// Keys that hide and show the planned ramp (examples/neon-run/game.fun).
const PLAIN = 0;
const PLANNED = 1;
// Keys that set Gyro's mood (moods.fun).
const LISTENING = 1;
const WORKING = 2;
const PLEASED = 3;

const hero = get("#hero");
const stage = get("#stage");
const box = get("#box");
const picture = get("#game");
const talk = get("#talk");
const seat = get("#seat");
const log = get("#log");
const composer = get("#composer");
const point = get("#point");
const target = get<HTMLButtonElement>("#target");
const pin = get("#pin");
const visitor = get("#visitor");
const beam = document.querySelector<SVGElement>("#beam")!;

let game: LiveGame | null = null;
let current = RAMP;
let busy = false;
const setBusy = (now: boolean) => {
  busy = now;
  reset.disabled = now;
};
const kept = new Set<PreparedRequest>();

// Playing on from an earlier moment forgets the outline, so show it again.
let outline = PLAIN;
const plan = (key: number) => {
  outline = key;
  game?.key(key);
};
const time = mountTimeSlider(get("#time"), () => game?.key(outline));

// Project through the game's camera, which is 45° tall.
const EYE: Point = [0.8, 4.6, 9.2];
const LOOK: Point = [0.8, 1.3, 0];
const project = ([x, y, z]: Point): [left: number, top: number] => {
  const [w, h] = [picture.clientWidth, picture.clientHeight];
  const length = Math.hypot(LOOK[1] - EYE[1], LOOK[2] - EYE[2]);
  const [down, away] = [(EYE[1] - LOOK[1]) / length, (EYE[2] - LOOK[2]) / length];
  const [dx, dy, dz] = [x - EYE[0], y - EYE[1], z - EYE[2]];
  const scale = (h * 1.2071) / (-dy * down - dz * away);
  return [w / 2 + scale * dx, h / 2 - scale * (dy * away - dz * down)];
};

const place = () => {
  const [left, top] = project(current.spot);
  for (const at of [pin, target]) {
    at.style.left = `${left}px`;
    at.style.top = `${top}px`;
  }
};

// ---- the code

/** Marks what Gyro wrote; `null` clears it. */
const setWritten = StateEffect.define<{ from: number; to: number } | null>();
const written = StateField.define({
  create: () => Decoration.none,
  update(marks, transaction) {
    let next = marks.map(transaction.changes);
    for (const effect of transaction.effects) {
      if (!effect.is(setWritten)) continue;
      const { doc } = transaction.state;
      const range = effect.value;
      const lines = [];
      if (range) {
        const last = doc.lineAt(range.to).number;
        for (let n = doc.lineAt(range.from).number; n <= last; n++)
          lines.push(Decoration.line({ class: "written" }).range(doc.line(n).from));
      }
      next = Decoration.set(lines);
    }
    return next;
  },
  provide: (field) => EditorView.decorations.from(field),
});

const status = get("#status");
const oops = get("#oops");
const reset = get<HTMLButtonElement>("#reset");
let original = "";
let writing = false;
let pushes = 0;
let typed = 0;

const showStatus = (problem: string) => {
  status.classList.toggle("bad", !!problem);
  status.textContent = problem ? "Last good version running" : "Running";
  oops.hidden = !problem;
  oops.textContent = problem;
};

/** Run what the editor holds. Resolves to what is wrong with it, or "". */
const runCode = async (): Promise<string> => {
  if (!game) return "The game isn't running.";
  clearTimeout(typed);
  const mine = ++pushes;
  const result = await game.push(editor.state.doc.toString());
  const at = result.message.match(/:(\d+):\d+: (.*)/);
  const problem = result.ok ? "" : at ? `Line ${at[1]}: ${at[2]}` : result.message;
  if (mine === pushes) showStatus(problem);
  return problem;
};

// While Gyro types, the visitor can neither edit nor undo.
const locked = new Compartment();
const editor = createMiniEditor({
  parent: get("#editor"),
  onChange: (source) => {
    reset.hidden = source === original;
    if (writing) return;
    clearTimeout(typed);
    typed = window.setTimeout(async () => {
      if (!(await runCode())) time.mark(YOU);
    }, 220);
  },
  extensions: [
    written,
    EditorView.contentAttributes.of({ "aria-label": "game.fun, the running game's code" }),
    // The visitor waits while Gyro types.
    locked.of([]),
  ],
});
/** Change the code as the page, leaving the visitor's own undo history alone. */
const splice = (from: number, to: number, insert: string) =>
  editor.dispatch({
    changes: { from, to, insert },
    annotations: Transaction.addToHistory.of(false),
  });

/** The definition a request changes, however the visitor has edited it since. */
const definition = ({ was }: PreparedRequest) => {
  const name = was.split(" = ")[0];
  const found = editor.state.doc
    .toString()
    .match(
      new RegExp(`^${name.replace(" ", " +")} *(:[^=\\n]*)?=.*(\\n([ \\t]+.*|[\\])}]+$))*`, "m"),
    );
  return found && { from: found.index!, text: found[0] };
};

const lock = (on: boolean) => {
  writing = on;
  clearTimeout(typed);
  if (on) status.textContent = "Gyro is typing";
  editor.dispatch({ effects: locked.reconfigure(on ? EditorState.readOnly.of(true) : []) });
};

/** Type `to` in place of the request's definition and run it, or put the old one back. */
const write = async (
  request: PreparedRequest,
  to: string,
): Promise<{ problem: string; before: string }> => {
  const found = definition(request);
  if (!found) {
    const name = request.was.split(" = ")[0];
    return { problem: `I can't find ${name} in the code any more.`, before: "" };
  }
  const { from, text } = found;
  let same = 0;
  while (same < Math.min(text.length, to.length) && text[same] === to[same]) same++;
  editor.scrollDOM.scrollTop = Math.max(0, editor.lineBlockAt(from).top - 42);
  lock(true);
  splice(from + same, from + text.length, "");
  for (let end = same; end < to.length; end += 2) {
    splice(from + end, from + end, to.slice(end, end + 2));
    editor.dispatch({ effects: setWritten.of({ from, to: from + Math.min(end + 2, to.length) }) });
    await delayWhile(34);
  }
  const problem = await runCode();
  if (problem) splice(from, from + to.length, text);
  lock(false);
  if (problem) {
    clearWritten();
    void runCode();
  }
  return { problem, before: text };
};
const clearWritten = () => editor.dispatch({ effects: setWritten.of(null) });

const code = get("#code");
const raised = () => stage.classList.contains("raised");
// On a phone the lifted code covers the game and the conversation.
const coverGame = () => {
  for (const el of [box, talk]) el.inert = raised() && small.matches;
};
const raise = (up: boolean) => {
  stage.classList.toggle("raised", up);
  get("#raise").setAttribute("aria-expanded", String(up));
  if (!up && editor.hasFocus) get("#raise").focus({ preventScroll: true });
  coverGame();
  // The conversation has just been made shorter, or taller.
  setTimeout(settleLog, 420);
};
code.querySelector("header")!.onclick = (event) => {
  if (!reset.contains(event.target as Node)) raise(!raised());
};
code.addEventListener("focusin", (event) => {
  if (editor.dom.contains(event.target as Node)) raise(true);
});
// On click, not on press: lowering the code moves the button being pressed.
for (const el of [box, talk]) el.addEventListener("click", () => raise(false));
window.addEventListener("keydown", ({ key }) => {
  if (key === "Escape" && raised()) raise(false);
});
// The first code, and the conversation from the start.
reset.onclick = () => {
  kept.clear();
  splice(0, editor.state.doc.length, original);
  pin.hidden = true;
  time.look(false);
  visiting?.key(LISTENING);
  visitor.classList.remove("in");
  seat.hidden = true;
  go("away");
  welcome();
  if (!small.matches) log.querySelector<HTMLElement>(".btn")!.focus({ preventScroll: true });
};

// ---- the conversation

const settleLog = () => {
  if (log.scrollHeight > log.clientHeight + 2) talk.classList.add("full");
  log.scrollTop = log.scrollHeight;
};
const say = (text: string, name = "") => {
  const line = element("p", "theirs");
  if (name) line.append(element("b", "", name), " ");
  line.append(text);
  log.append(line);
  settleLog();
};

type Action = { label: string; primary?: boolean; act: (() => void) | string };
const button = ({ label, primary, act }: Action) => {
  const control = element(
    typeof act === "string" ? "a" : "button",
    `btn ${primary ? "go" : "line"}`,
    label,
  );
  if (typeof act === "string") (control as HTMLAnchorElement).href = act;
  else control.onclick = act;
  return control;
};

/** Fill the box under the conversation, keeping keyboard focus in it. */
const compose = (text: string, actions: Action[] = [], request = 0) => {
  const focused = composer.contains(document.activeElement);
  const controls = actions.map(button);
  for (const control of controls) control.setAttribute("aria-describedby", "said");
  const line = element("p", request ? "" : "dim", text);
  line.id = "said";
  composer.replaceChildren(
    ...(request ? [element("span", "number", String(request))] : []),
    line,
    ...controls,
  );
  if (focused) (controls.at(-1) ?? composer).focus({ preventScroll: true });
};

// ---- Gyro, coming in from outside

const SIBLINGS = ["neon", "gyro"].map((name) => `examples/neon-run/${name}.fun`);
let gyroLoading: Promise<LiveGame | null> | null = null;
let visiting: LiveGame | null = null;
/** Loads once the visitor starts a comment. The page works without the picture. */
const loadGyro = () =>
  (gyroLoading ??= mountGame(visitor, "Gyro", "examples/neon-run/visitor.fun", [
    ...SIBLINGS,
    "examples/neon-run/moods.fun",
  ]).then(
    (gyro) => {
      visiting = gyro;
      showGames();
      return gyro;
    },
    (error) => {
      console.error("landing: Gyro did not load", error);
      return null;
    },
  ));

let where: "away" | "seat" | "game" = "away";
const move = () => {
  const half = visitor.offsetWidth / 2;
  const to = (x: number, y: number, size: number) => {
    visitor.style.transform = `translate(${x - half}px, ${y - half}px) scale(${size})`;
  };
  const narrow = small.matches;
  if (where === "away") return to(stage.clientWidth + 500, 120, 1);
  if (where === "seat")
    return to(talk.offsetLeft + (narrow ? 42 : 56), talk.offsetTop + (narrow ? 38 : 54), 0.62);
  const [left, top] = project(current.spot);
  const x = Math.min(Math.max(left + 150, 120), box.clientWidth - 70);
  to(
    box.offsetLeft + x,
    Math.max(narrow ? 66 : 110, top - (narrow ? 62 : 120)),
    narrow ? 0.8 : 0.95,
  );
};
const go = (to: typeof where) => {
  where = to;
  showGames();
  move();
};
const aim = (on: boolean) => {
  beam.toggleAttribute("hidden", !on);
  if (!on) return;
  const [left, top] = project(current.spot);
  const from = visitor.getBoundingClientRect();
  const origin = stage.getBoundingClientRect();
  const line = beam.querySelector("line")!;
  const [x1, y1] = [
    from.left - origin.left + from.width * 0.36,
    from.top - origin.top + from.height * 0.52,
  ];
  const [x2, y2] = [box.offsetLeft + left + 26, box.offsetTop + top];
  for (const [name, value] of Object.entries({ x1, y1, x2, y2 }))
    line.setAttribute(name, String(value));
};
window.addEventListener("resize", () => {
  coverGame();
  const aiming = !beam.hasAttribute("hidden");
  aim(false);
  place();
  move();
  if (aiming) setTimeout(() => where === "game" && aim(true), 1150);
});

// ---- the story

// The first request is the visitor's to place: press Comment, then click the
// edge of the gap. Gyro only turns up once it has something to do.
const welcome = () => {
  current = RAMP;
  point.hidden = true;
  talk.classList.remove("full");
  log.replaceChildren(
    element(
      "p",
      "hello",
      "It keeps falling into the gap. Show an agent where, and say what to change.",
    ),
    button({ label: "Comment on the game", primary: true, act: pointing }),
  );
  compose("Or edit the code yourself");
};

const pointing = () => {
  void loadGyro();
  point.hidden = false;
  place();
  log.querySelector(".btn")?.remove();
  compose("Click the edge of the gap", [{ label: "Cancel", act: cancel }]);
  target.focus({ preventScroll: true });
};
const cancel = () => {
  welcome();
  log.querySelector<HTMLElement>(".btn")!.focus({ preventScroll: true });
};

point.onclick = (event) => {
  const at = target.getBoundingClientRect();
  const off = Math.hypot(
    event.clientX - (at.left + at.width / 2),
    event.clientY - (at.top + at.height / 2),
  );
  if (event.target !== target && off > at.width * 1.5) {
    compose("This demo knows one spot: the ring at the edge", [{ label: "Cancel", act: cancel }]);
    return;
  }
  point.hidden = true;
  offer(RAMP);
  composer.querySelector("button")!.focus({ preventScroll: true });
};
window.addEventListener("keydown", ({ key }) => {
  if (key === "Escape" && !point.hidden) cancel();
});

const offer = (request: PreparedRequest) => {
  current = request;
  pin.hidden = false;
  place();
  const number = REQUESTS.indexOf(request) + 1;
  compose(request.ask, [{ label: "Send", primary: true, act: () => void make(request) }], number);
};

// The story waits while the visitor holds the game paused, and says so.
const beat = (ms: number) => {
  const line = composer.querySelector("p")!;
  const doing = line.textContent!;
  return delayWhile(ms, () => {
    const paused = game?.scrub.paused() ?? false;
    const text = paused ? "Paused. Press play and Gyro carries on" : doing;
    if (line.textContent !== text) line.textContent = text;
    return paused;
  });
};

const make = async (request: PreparedRequest) => {
  if (!game || busy) return;
  setBusy(true);
  // The visitor has a mistake to fix first: show it.
  if (await runCode()) {
    setBusy(false);
    return raise(true);
  }
  setWorking(true);
  raise(false);
  time.look(false);
  time.resume();
  time.mark(YOU);
  log.querySelector(".hello")?.remove();
  const mine = element("p", "mine");
  mine.append(element("span", "number", String(REQUESTS.indexOf(request) + 1)), request.ask);
  log.append(mine);
  settleLog();
  compose("Gyro is on its way");
  const gyro = await loadGyro();
  if (where === "away") {
    visitor.classList.add("in");
    seat.hidden = false;
    go("seat");
    await beat(1500);
    say("I'm the agent on this page.", "Hi, I'm Gyro.");
    await beat(1700);
  }
  say(request.plan);
  compose("Gyro is working");
  gyro?.key(WORKING);
  go("game");
  await beat(1150);
  aim(!!gyro);
  // Only the ramp has an outline to show first.
  if (request === RAMP) plan(PLANNED);
  await beat(1600);
  // On a phone the code covers the game, so show it only while it changes.
  // Lifting the code on a phone takes the focus away.
  const focused = composer.contains(document.activeElement);
  if (small.matches) {
    raise(true);
    // Not `beat`: Play is under the code.
    await delayWhile(500);
  }
  // The visitor may have broken the code since; then leave it alone.
  const broken = await runCode();
  const { problem, before } = broken
    ? { problem: broken, before: "" }
    : await write(request, request.to);
  if (small.matches) {
    await delayWhile(900);
    raise(false);
  }
  plan(PLAIN);
  aim(false);
  go("seat");
  setWorking(false);
  setBusy(false);
  if (problem) {
    gyro?.key(LISTENING);
    say(`I couldn't change it, so the code is as you had it. ${problem}`);
    offer(request);
    return;
  }
  gyro?.key(PLEASED);
  time.mark(AGENT);
  pin.hidden = true;
  say(request.done);
  review(request, before);
  if (focused && [document.body, composer].includes(document.activeElement as HTMLElement))
    log.querySelector<HTMLElement>(".change:last-child .go")!.focus({ preventScroll: true });
};

/** The change, to keep or to swap for what was there `before`. */
const review = (request: PreparedRequest, before: string) => {
  const card = element("section", "change");
  const text = element("p", "", request.title);
  const note = element("small", "", "game.fun");
  text.append(note);
  const finish = (keep: boolean) => {
    const focused = card.contains(document.activeElement);
    undo.remove();
    keepIt.remove();
    note.textContent = keep ? "Kept" : "Undone";
    if (keep) kept.add(request);
    clearWritten();
    time.look(false);
    time.resume();
    void gyroLoading?.then((gyro) => gyro?.key(LISTENING));
    next(request);
    if (focused) composer.querySelector<HTMLElement>(".btn")?.focus({ preventScroll: true });
  };
  const undo = button({
    label: "Undo",
    act: async () => {
      if (busy) return;
      setBusy(true);
      setWorking(true);
      note.textContent = "Putting it back";
      const { problem } = await write(request, before);
      setWorking(false);
      setBusy(false);
      if (problem) {
        note.textContent = `That didn't work. ${problem}`;
        return;
      }
      time.mark(AGENT);
      finish(false);
    },
  });
  const keepIt = button({ label: "Keep it", primary: true, act: () => !busy && finish(true) });
  card.append(text, undo, keepIt);
  log.append(card);
  settleLog();
  compose("Drag the slider back, or try Look ahead");
};

/** Offer a request that isn't in the game yet, or hand over. */
const next = (last: PreparedRequest) => {
  const left = REQUESTS.filter((request) => !kept.has(request));
  const request = left.find((other) => other !== last) ?? left[0];
  if (request) return offer(request);
  compose("Your turn", [
    { label: "Open the sandbox", primary: true, act: "sandbox.html?example=neon-run" },
  ]);
};

/** Run a game in `el`; if it fails, `button` offers another try. */
const startGame = async (
  el: HTMLElement,
  button: HTMLButtonElement,
  title: string,
  entry: string,
  siblings: string[],
): Promise<LiveGame | null> => {
  const label = (button.dataset.label ??= button.textContent!);
  button.disabled = true;
  button.textContent = "Loading";
  try {
    const live = await mountGame(el, title, entry, siblings);
    button.hidden = true;
    return live;
  } catch (error) {
    console.error(`landing: ${title} did not start`, error);
    button.disabled = false;
    button.hidden = false;
    button.textContent = `It didn't start. ${label}`;
    return null;
  }
};

const watch = (el: HTMLElement, margin: string, seen: (visible: boolean) => void) =>
  new IntersectionObserver(([entry]) => seen(entry!.isIntersecting), {
    rootMargin: margin,
  }).observe(el);

// Games off screen stop drawing, but not while Gyro is working on one.
let onScreen = true;
let working = false;
const showGames = () => {
  game?.show(onScreen || working);
  visiting?.show((onScreen || working) && where !== "away");
};
const setWorking = (now: boolean) => {
  working = now;
  showGames();
};

const start = async () => {
  game = await startGame(picture, run, "Neon run, a live game", "examples/neon_run.fun", [
    "examples/neon-run/neon.fun",
    "examples/neon-run/abyss.fun",
  ]);
  if (!game) return compose("The page works without it");
  time.attach(game);
  original = game.source();
  writing = true;
  splice(0, 0, original);
  writing = false;
  showStatus("");
  hero.classList.add("live");
  const focused =
    [run, document.body].includes(document.activeElement as HTMLElement) && !startsAlone;
  welcome();
  if (focused) log.querySelector<HTMLElement>(".btn")!.focus({ preventScroll: true });
  watch(stage, "200px", (visible) => {
    onScreen = visible;
    showGames();
  });
};
const run = button({
  label: "Run the game here",
  primary: true,
  act: () => void start(),
}) as HTMLButtonElement;
log.append(run);
compose(startsAlone ? "Loading the game" : "Then change it, by asking or by typing");
visitor.style.transition = "none";
move();
requestAnimationFrame(() => requestAnimationFrame(() => (visitor.style.transition = "")));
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
  const live = await startGame(
    crew,
    crewRun,
    "Gyro, live",
    "examples/neon-run/moods.fun",
    SIBLINGS,
  );
  if (!live) return;
  gyro = live;
  crew.classList.add("live");
  gyro.key(mood + 1);
  watch(crew, "200px", live.show);
};
crewRun.onclick = () => void startGyro();
if (startsAlone) {
  crewRun.hidden = true;
  let started = false;
  watch(crew, "400px", (near) => {
    if (!near || started) return;
    started = true;
    void startGyro();
  });
}

// A menu link to a section of this page leaves the phone menu open over it: close it.
for (const link of document.querySelectorAll<HTMLAnchorElement>('.site-nav a[href*="#"]')) {
  link.addEventListener("click", () => {
    get<HTMLInputElement>("#nav-toggle").checked = false;
  });
}

// Test seam for e2e/site-sandbox.mjs.
(window as Window & { __landing?: unknown }).__landing = {
  game: () => game,
  gyro: () => gyro,
  editor,
};
