// The landing page: the live game with a conversation about it over its code,
// the loop in stills, and Gyro.

import { Compartment, EditorState, StateEffect, StateField, Transaction } from "@codemirror/state";
import { Decoration, EditorView } from "@codemirror/view";
import { delayWhile, mountGame } from "./live-game.js";
import type { LiveGame } from "./live-game.js";
import { createMiniEditor } from "./mini-editor.js";
import type { ProjectFile } from "./protocol.js";
import { encodeShare } from "./share-link.js";
import { mountTimeSlider } from "./time-slider.js";

const get = <T extends HTMLElement>(selector: string) => document.querySelector<T>(selector)!;
// Phones and reduced motion get a still and a button that starts the game.
const phone = matchMedia("(max-width: 900px)");
const startsAlone = !phone.matches && !matchMedia("(prefers-reduced-motion: reduce)").matches;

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
/** Pixels from the stage's top left. */
type Spot = [left: number, top: number];
type Point = [x: number, y: number, z: number];

const RAMP: PreparedRequest = {
  ask: "Put a ramp here.",
  title: "Ramp added",
  plan: "A ramp right before the edge, so you leave it going up.",
  done: "Done. The ramp is in.",
  was: "let ramps = []",
  to: "let ramps = [\n  { at: -3.2, run: 1.8, rise: 1.2 }]",
  spot: [-1.4, 1, 0.65],
};
const REQUESTS: PreparedRequest[] = [
  RAMP,
  {
    ask: "Put a city on the horizon.",
    title: "City added",
    plan: "Towers behind the grid, with some windows lit.",
    done: "Done. There's your skyline.",
    was: "let towers = 0.0",
    to: "let towers = 13.0",
    spot: [6, 0.6, -13],
  },
  {
    ask: "Make it feel like the moon.",
    title: "Less gravity",
    plan: "Less gravity, so it hangs in the air.",
    done: "Done. Gravity is now 5.",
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
const code = get("#code");
const picture = get("#game");
const talk = get("#talk");
const seat = get("#seat");
const doing = get("#doing");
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
const timeBar = get("#time");
const time = mountTimeSlider(timeBar, () => game?.key(outline));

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
// Send waits for the visitor to fix a mistake.
let blocked = false;

/** The engine's message as a line number and a reason. */
const explain = (message: string) => {
  const at = message.match(/:(\d+):\d+: (.*)/);
  return at ? `Line ${at[1]}: ${at[2]}` : message;
};
const showStatus = (problem: string) => {
  status.classList.toggle("bad", !!problem);
  // Code that loads can still fail as it runs.
  const stopped = / (draw|tick) error /.test(game?.error() ?? "");
  status.textContent = !problem ? "Running" : stopped ? "Stopped" : "Last good version running";
  oops.hidden = !problem;
  oops.textContent = problem;
  // The message takes room from the code: keep the line being typed in view.
  if (problem && editor.hasFocus)
    editor.dispatch({ effects: EditorView.scrollIntoView(editor.state.selection.main.head) });
  if (!problem && blocked) offer(current);
};

/** Run what the editor holds. Resolves to what is wrong with it, or "". */
const runCode = async (): Promise<string> => {
  if (!game) return "The game isn't running.";
  clearTimeout(typed);
  const mine = ++pushes;
  const result = await game.push(editor.state.doc.toString());
  const problem = explain(result.ok ? game.error() : result.message);
  if (mine === pushes) {
    showStatus(problem);
  }
  return problem;
};

// Until the game runs, and while Gyro types, the visitor can neither edit nor
// undo. Nor move the cursor: that would split Gyro's typing into two undo steps.
const locked = new Compartment();
const LOCK = [
  EditorState.readOnly.of(true),
  EditorState.transactionFilter.of((change) =>
    change.selection && !change.docChanged ? [] : change,
  ),
];
const editor = createMiniEditor({
  parent: get("#editor"),
  tabIndents: false,
  onChange: (source) => {
    reset.hidden = source === original;
    if (writing) return;
    linking = linkSandbox(source);
    clearTimeout(typed);
    typed = window.setTimeout(async () => {
      if (!(await runCode())) time.mark(YOU);
    }, 220);
  },
  extensions: [
    written,
    EditorView.contentAttributes.of({ "aria-label": "game.fun, the running game's code" }),
    locked.of(LOCK),
  ],
});
/**
 * Change the code as the page. The visitor can undo it like their own typing.
 * Undo joins changes made at about the same time: dating several alike makes
 * them one step, however slowly they run.
 */
const splice = (from: number, to: number, insert: string, dated = Date.now()) =>
  editor.dispatch({ changes: { from, to, insert }, annotations: Transaction.time.of(dated) });

/**
 * The definition a request changes, however the visitor has edited it since. An indented `let`
 * belongs to it only after a `=` or an `in`; otherwise it is the next definition.
 */
const definition = ({ was }: PreparedRequest) => {
  const name = was.split(" = ")[0];
  const found = editor.state.doc
    .toString()
    .match(
      new RegExp(
        `^${name.replace(" ", " +")} *(:[^=\\n]*)?=.*(\\n(?:(?<=^((?!//).)*(=|\\bin)[ \\t]*(//.*)?\\n)|(?![ \\t]*let\\b))([ \\t]+.*|[\\])}].*))*`,
        "m",
      ),
    );
  return found && { from: found.index!, text: found[0] };
};

/** Code without its comments and spacing, except inside strings. */
const bare = (code: string) => code.replace(/("(?:[^"\\]|\\[^])*")|\/\/.*|\s+/g, "$1");

const lock = (on: boolean) => {
  writing = on;
  clearTimeout(typed);
  editor.dispatch({ effects: locked.reconfigure(on ? LOCK : []) });
  if (!on) linking = linkSandbox(editor.state.doc.toString());
};

/** Type the request's change and run it, or put back what was there. */
const write = async (request: PreparedRequest): Promise<{ problem: string; before: string }> => {
  const { to } = request;
  const found = definition(request);
  if (!found) {
    const name = request.was.split(" = ")[0];
    return { problem: `I can't find ${name} in the code any more.`, before: "" };
  }
  const { from, text } = found;
  let same = 0;
  while (same < Math.min(text.length, to.length) && text[same] === to[same]) same++;
  showLine(from, request);
  lock(true);
  status.textContent = "Gyro is typing";
  const began = Date.now();
  splice(from + same, from + text.length, "", began);
  for (let end = same; end < to.length; end += 2) {
    splice(from + end, from + end, to.slice(end, end + 2), began);
    editor.dispatch({ effects: setWritten.of({ from, to: from + Math.min(end + 2, to.length) }) });
    if (where === "code") aim(caret(from + end));
    await delayWhile(65);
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

/** Scroll the code only if the request's change won't fit in view at `from`. */
const showLine = (from: number, { to }: PreparedRequest) => {
  const { top, height } = editor.lineBlockAt(from);
  const view = editor.scrollDOM;
  const above = top + editor.documentPadding.top - view.scrollTop;
  if (above < 0 || above + to.split("\n").length * height > view.clientHeight)
    view.scrollTop = top - view.clientHeight / 3;
};
/** Where the text at `at` is, on the stage. */
const caret = (at: number): Spot => {
  const origin = stage.getBoundingClientRect();
  const found = editor.coordsAtPos(at);
  if (!found) return [code.offsetLeft + 40, code.offsetTop + 60];
  return [found.right - origin.left, (found.top + found.bottom) / 2 - origin.top];
};
/** Where there is room for a few lines only, start at the numbers to change. */
const showNumbers = () => {
  const { scrollDOM } = editor;
  scrollDOM.scrollTop =
    scrollDOM.clientHeight < 130
      ? editor.lineBlockAt(Math.max(0, original.indexOf("let speed"))).top
      : 0;
};
// The first code, and the conversation from the start.
reset.onclick = () => {
  blocked = false;
  kept.clear();
  splice(0, editor.state.doc.length, original);
  showNumbers();
  pin.hidden = true;
  time.look(false);
  visiting?.key(LISTENING);
  visitor.classList.remove("in");
  seat.hidden = true;
  go("away");
  welcome();
  log.querySelector<HTMLElement>(".btn")!.focus({ preventScroll: true });
};

// ---- the conversation

const settleLog = () => {
  log.scrollTop = log.scrollHeight;
};
const say = (text: string, name = "") => {
  const line = element("p", "theirs");
  if (name) line.append(element("b", "", name), " ");
  line.append(text);
  log.append(line);
  settleLog();
};

type Action = { label: string; primary?: boolean; act: () => void };
const button = ({ label, primary, act }: Action) => {
  const control = element("button", `btn ${primary ? "go" : "line"}`, label);
  control.onclick = act;
  return control;
};

/** On a phone the next thing to look at can be off screen. */
const show = (el: HTMLElement) => el.scrollIntoView({ block: "nearest" });
/** The same while Gyro works, unless the visitor has scrolled on. */
const follow = (el: HTMLElement) => {
  const { top, bottom } = stage.getBoundingClientRect();
  const visible = Math.min(bottom, innerHeight) - Math.max(top, 0);
  if (phone.matches && visible > innerHeight / 4) show(el);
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

let where: "away" | "seat" | "game" | "code" = "away";
// Gyro's centre on the stage, and its size: about 137px tall at 1.
let gyroAt = { x: 0, y: 0, size: 1 };
const move = () => {
  const spots = {
    away: () => ({ x: stage.clientWidth + 500, y: 60, size: 1.3 }),
    seat: () => ({ x: talk.offsetLeft + 38, y: talk.offsetTop + 29, size: 0.37 }),
    // Beside the spot, no bigger than the picture has room for.
    game: () => {
      const [left, top] = project(current.spot);
      const size = Math.min(0.95, Math.max(0.5, picture.clientHeight / 330));
      const x = Math.min(Math.max(left + 150 * size, 90 * size), box.clientWidth - 60 * size);
      return { x: box.offsetLeft + x, y: Math.max(82 * size, top - 110 * size), size };
    },
    // Right of the line it types.
    code: () => {
      const [left, top] = caret(definition(current)?.from ?? 0);
      const x = Math.min(left + 440, code.offsetLeft + code.clientWidth - 40);
      return { x, y: Math.min(top, stage.clientHeight - 44), size: 0.56 };
    },
  };
  gyroAt = spots[where]();
  const half = visitor.offsetWidth / 2;
  const { x, y, size } = gyroAt;
  visitor.style.transform = `translate(${x - half}px, ${y - half}px) scale(${size})`;
};
const go = (to: typeof where) => {
  where = to;
  showGames();
  move();
};
/** Draw Gyro's beam to `at`, or put it out. */
const aim = (at: Spot | null) => {
  beam.toggleAttribute("hidden", !at || !visiting);
  if (!at) return;
  const line = beam.querySelector("line")!;
  const ends = { x1: gyroAt.x - 34 * gyroAt.size, y1: gyroAt.y, x2: at[0], y2: at[1] };
  for (const [name, value] of Object.entries(ends)) line.setAttribute(name, String(value));
};
const aimAtGame = () => {
  const [left, top] = project(current.spot);
  aim([box.offsetLeft + left + 24, box.offsetTop + top]);
};
window.addEventListener("resize", () => {
  // At once, not gliding after the page.
  visitor.style.transition = "none";
  place();
  move();
  settleLog();
  if (where === "game" && !beam.hasAttribute("hidden")) aimAtGame();
  requestAnimationFrame(() => (visitor.style.transition = ""));
});

// ---- the story

// The first request is the visitor's to place: press Comment, then click the
// edge of the gap. Gyro only turns up once it has something to do.
const comment = button({
  label: "Comment on the game",
  primary: true,
  act: () => pointing(),
}) as HTMLButtonElement;
/** The game takes no keys while the visitor points, or it would swallow Escape. */
const pointAt = (on: boolean) => {
  point.hidden = !on;
  for (const frame of picture.querySelectorAll("iframe")) frame.inert = on;
};
const EDIT = "Or edit the code yourself";
const RUN_FIRST = "Run the game to change its code";
const welcome = () => {
  current = RAMP;
  pointAt(false);
  log.replaceChildren(
    element("p", "hello", "The F keeps falling into the gap. Show an agent where to put a ramp."),
    comment,
  );
  compose(game ? EDIT : startsAlone ? "Loading the game" : RUN_FIRST);
};

const pointing = () => {
  void loadGyro();
  pointAt(true);
  place();
  comment.remove();
  compose("Pick the edge of the gap", [{ label: "Cancel", act: cancel }]);
  // Under the game on a phone, so this keeps both in view.
  show(phone.matches ? composer : box);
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
  pointAt(false);
  offer(RAMP);
  show(composer);
  composer.querySelector("button")!.focus({ preventScroll: true });
};
window.addEventListener("keydown", ({ key }) => {
  if (key === "Escape" && !point.hidden) cancel();
});

const offer = (request: PreparedRequest) => {
  blocked = false;
  current = request;
  pin.hidden = false;
  place();
  const number = REQUESTS.indexOf(request) + 1;
  compose(request.ask, [{ label: "Send", primary: true, act: () => void make(request) }], number);
};

// The story waits while the visitor holds the game paused, and says so.
const beat = (ms: number) => {
  const line = composer.querySelector("p")!;
  const said = line.textContent!;
  return delayWhile(ms, () => {
    const paused = game?.scrub.paused() ?? false;
    const text = paused ? "Paused. Press play and Gyro carries on" : said;
    if (line.textContent !== text) line.textContent = text;
    return paused;
  });
};

const make = async (request: PreparedRequest) => {
  if (!game || busy) return;
  setBusy(true);
  setWorking(true); // before anything slow: off screen, the game would stop
  show(box);
  if (await runCode()) {
    setWorking(false);
    setBusy(false);
    blocked = true;
    composer.querySelector("p")!.textContent = "Fix the mistake in the code first";
    return;
  }
  time.look(false);
  time.resume();
  time.mark(YOU);
  log.querySelector(".hello")?.remove();
  const mine = element("p", "mine");
  mine.append(element("span", "number", String(REQUESTS.indexOf(request) + 1)), request.ask);
  log.append(mine);
  settleLog();
  compose("Gyro is on its way");
  const focused = composer.contains(document.activeElement);
  const gyro = await loadGyro();
  const first = where === "away";
  // In from outside the page, to where the comment points.
  visitor.classList.add("in");
  seat.hidden = false;
  doing.textContent = "Looking at your comment";
  gyro?.key(WORKING);
  go("game");
  await beat(1000);
  compose("Keep playing while Gyro works");
  say(request.plan, first ? "Hi, I'm Gyro." : "");
  aimAtGame();
  // Only the ramp has an outline to show first.
  if (request === RAMP) plan(PLANNED);
  await beat(first ? 1800 : 1300);
  // Then down to the code, to type the change.
  aim(null);
  doing.textContent = "Editing game.fun";
  const found = definition(request);
  if (found) showLine(found.from, request);
  follow(code);
  go("code");
  await beat(1000);
  // The visitor may have broken the code since; then leave it alone.
  const broken = await runCode();
  const { problem, before } = broken ? { problem: broken, before: "" } : await write(request);
  await delayWhile(500);
  plan(PLAIN);
  aim(null);
  go("seat");
  doing.textContent = problem ? "Stuck" : "Waiting for your answer";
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
    // The visitor may have taken it out in the code already.
    const found = definition(request);
    if (!found || [before, request.was].map(bare).includes(bare(found.text))) keep = false;
    const focused = card.contains(document.activeElement);
    undo.remove();
    keepIt.remove();
    note.textContent = keep ? "Kept" : found ? "Undone" : "No longer in the code";
    if (keep) kept.add(request);
    clearWritten();
    doing.textContent = "Listening";
    void gyroLoading?.then((gyro) => gyro?.key(LISTENING));
    next(request);
    follow(composer);
    if (focused) composer.querySelector<HTMLElement>(".btn")?.focus({ preventScroll: true });
  };
  const undo = button({
    label: "Undo",
    act: () => {
      if (busy) return;
      const found = definition(request);
      if (found) splice(found.from, found.from + found.text.length, before);
      void runCode();
      time.mark(AGENT);
      finish(false);
    },
  });
  const keepIt = button({ label: "Keep it", primary: true, act: () => !busy && finish(true) });
  card.append(text, undo, keepIt);
  log.append(card);
  settleLog();
  // On its side a phone fits the game and the conversation, but not the code.
  follow(innerWidth > innerHeight ? talk : card);
  compose("Drag the slider back, or try Look ahead");
};

/** Point the sandbox link at the visitor's version of the game. */
let links = 0;
let linking = Promise.resolve();
// Packing the code takes a moment. A click meanwhile waits for it.
get("#more").addEventListener("click", (event) => {
  if (event.metaKey || event.ctrlKey || event.shiftKey) return;
  event.preventDefault();
  const open = (seen: Promise<void>): unknown =>
    seen.then(() =>
      seen === linking ? location.assign(get<HTMLAnchorElement>("#more").href) : open(linking),
    );
  void open(linking);
});
let siblings: Promise<ProjectFile[]> | null = null;
const loadSiblings = () =>
  Promise.all(
    ["neon", "abyss"].map(async (name) => {
      const response = await fetch(`examples/neon-run/${name}.fun`);
      if (!response.ok) throw new Error(`${name}.fun: ${response.status}`);
      return { path: `${name}.fun`, source: await response.text() };
    }),
  );
const linkSandbox = async (source: string) => {
  const more = get<HTMLAnchorElement>("#more");
  const mine = ++links;
  let link = "sandbox.html?example=neon-run";
  if (source !== original) {
    try {
      const files = [{ path: "game.fun", source }, ...(await (siblings ??= loadSiblings()))];
      link = `sandbox.html${await encodeShare({ files })}`;
    } catch (error) {
      siblings = null;
      console.error("landing: the sandbox link opens the original game", error);
    }
  }
  if (mine === links) more.href = link;
};

/** Offer a request that isn't in the game yet, or hand over. */
const next = (last: PreparedRequest) => {
  const left = REQUESTS.filter((request) => !kept.has(request));
  const request = left.find((other) => other !== last) ?? left[0];
  if (request) return offer(request);
  compose("Your turn", [
    { label: "Open it in the sandbox", primary: true, act: () => get("#more").click() },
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

const showCode = (source: string) => {
  original = source;
  writing = true;
  editor.dispatch({
    changes: { from: 0, to: editor.state.doc.length, insert: source },
    annotations: Transaction.addToHistory.of(false),
  });
  writing = false;
  showNumbers();
};
const ENTRY = "examples/neon_run.fun";
// The code is there to read while the game loads.
void fetch(ENTRY)
  .then((response) => (response.ok ? response.text() : ""))
  .then(
    (source) => game || showCode(source),
    () => {},
  );

const start = async () => {
  hero.classList.add("loading");
  status.textContent = "Loading";
  game = await startGame(picture, run, "Neon run, a live game", ENTRY, [
    "examples/neon-run/neon.fun",
    "examples/neon-run/abyss.fun",
  ]);
  hero.classList.remove("loading");
  if (!game) {
    status.textContent = "";
    return compose(RUN_FIRST);
  }
  time.attach(game);
  game.onError(() => writing || showStatus(explain(game!.error())));
  timeBar.inert = false;
  if (original !== game.source()) showCode(game.source());
  lock(false);
  showStatus("");
  comment.disabled = false;
  compose(EDIT);
  hero.classList.add("live");
  const focused =
    [run, document.body].includes(document.activeElement as HTMLElement) && !startsAlone;
  if (focused) comment.focus({ preventScroll: true });
  const { top, bottom } = stage.getBoundingClientRect();
  if (phone.matches && top < innerHeight && bottom > 0) show(comment);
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
run.classList.add("run");
run.hidden = startsAlone;
picture.append(run);
welcome();
comment.disabled = true;
timeBar.inert = true;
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
