// The landing page: the live game with a conversation about it over its code,
// the loop in stills, and Lop.

import { Compartment, EditorState, Transaction } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { delayWhile, mountGame } from "./live-game.js";
import type { LiveGame } from "./live-game.js";
import { setWritten, written } from "./written-lines.js";
import { createMiniEditor } from "./mini-editor.js";
import type { ProjectFile } from "./protocol.js";
import { encodeShare } from "./share-link.js";
import { mountTimeSlider } from "./time-slider.js";

const get = <T extends HTMLElement>(selector: string) => document.querySelector<T>(selector)!;
// Phones and reduced motion get a still and a button that starts the game.
const phone = matchMedia("(max-width: 900px)");
const calm = matchMedia("(prefers-reduced-motion: reduce)");
const startsAlone = !phone.matches && !calm.matches;

const YOU = "#5ee6f2";
const AGENT = "#ff3db8";

const element = (tag: string, className = "", text = "") => {
  const el = document.createElement(tag);
  el.className = className;
  el.textContent = text;
  return el;
};

// ---------------------------------------------------------------- first screen

/** One prepared request: what Lop says, and the definition of the game it changes. */
interface PreparedRequest {
  ask: string;
  /** What Lop says to bring it up, and to bring it up again after Undo. */
  lead: string;
  again?: string;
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
  lead: "The F keeps falling into the gap. What should I change?",
  again: "The F still falls in, though.",
  plan: "A ramp right before the edge, so you leave it going up.",
  done: "Done. The ramp is in game.fun.",
  was: "let ramps = []",
  to: "let ramps = [\n  { at: -3.2, run: 1.8, rise: 1.2 }]",
  spot: [-1.4, 1, 0.65],
};
const REQUESTS: PreparedRequest[] = [
  RAMP,
  {
    ask: "Put a city on the horizon.",
    lead: "The horizon looks empty.",
    plan: "Towers behind the grid, with some windows lit.",
    done: "Done. Your skyline is in game.fun.",
    was: "let towers = 0.0",
    to: "let towers = 13.0",
    spot: [6, 0.6, -13],
  },
  {
    ask: "Make it feel like the moon.",
    lead: "That jump could hang longer.",
    plan: "Less gravity, so it hangs in the air.",
    done: "Done. Gravity is now 5 in game.fun.",
    was: "let gravity = 9.8",
    to: "let gravity = 5.0",
    spot: [4.5, 1, 0.65],
  },
];

// Keys that hide and show the planned ramp (examples/neon-run/game.fun).
const PLAIN = 0;
const PLANNED = 1;
// Keys that set Lop's mood (moods.fun).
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
const who = get("#who");
const log = get("#log");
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
  pin.style.left = `${left}px`;
  pin.style.top = `${top}px`;
};

// ---- the code

const status = get("#status");
const oops = get("#oops");
const reset = get<HTMLButtonElement>("#reset");
let original = "";
let writing = false;
let pushes = 0;
let typed = 0;
/** Shown while a request waits for the visitor to fix a mistake. */
const blocked = element("p", "theirs", "Fix the mistake in the code first.");

/** The engine's message as a line number and a reason. */
const explain = (message: string) => {
  const at = message.match(/:(\d+):\d+: (.*)/);
  return at ? `Line ${at[1]}: ${at[2]}` : message;
};
const showStatus = (problem: string) => {
  status.classList.toggle("bad", !!problem);
  // Code that loads can still fail as it runs.
  const stopped = / (draw|tick) error /.test(game?.error() ?? "");
  status.textContent = !problem ? "Running" : stopped ? "Stopped" : "Mistake";
  oops.hidden = !problem;
  oops.textContent = problem;
  // The message takes room from the code: keep the line being typed in view.
  if (problem && editor.hasFocus)
    editor.dispatch({ effects: EditorView.scrollIntoView(editor.state.selection.main.head) });
  if (!problem && blocked.isConnected) change(() => blocked.remove());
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

// Until the game runs, and while Lop types, the visitor can neither edit nor
// undo. Nor move the cursor: that would split Lop's typing into two undo steps.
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
  status.textContent = "Typing";
  const began = Date.now();
  splice(from + same, from + text.length, "", began);
  for (let end = same; end < to.length; end += 2) {
    splice(from + end, from + end, to.slice(end, end + 2), began);
    editor.dispatch({ effects: setWritten.of([{ from, to: from + Math.min(end + 2, to.length) }]) });
    if (where === "code") aim(caret(from + end));
    await beat(65);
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
const clearWritten = () => editor.dispatch({ effects: setWritten.of([]) });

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
/** A phone has room for a few lines only: start at the numbers to change. */
const showNumbers = () => {
  const { scrollDOM } = editor;
  scrollDOM.scrollTop =
    phone.matches && scrollDOM.clientHeight < 160
      ? editor.lineBlockAt(Math.max(0, original.indexOf("let speed"))).top
      : 0;
};
// The first code, and the conversation from the start.
reset.onclick = () => {
  kept.clear();
  splice(0, editor.state.doc.length, original);
  showNumbers();
  clearWritten();
  time.look(false);
  feel(LISTENING);
  welcome();
  log.querySelector("button")!.focus({ preventScroll: true });
};

// ---- the conversation

/** Change the thread. What was in it glides to its new place. */
const change = (edit: () => void) => {
  const parts = () => [who, ...log.children];
  const before = new Map(parts().map((part) => [part, part.getBoundingClientRect().top]));
  edit();
  log.scrollTop = log.scrollHeight;
  move();
  if (calm.matches) return;
  for (const part of parts()) {
    for (const going of part.getAnimations()) if (going.id === "glide") going.cancel();
    const from = before.get(part);
    // A reply just sent is already where it was pressed.
    if (from === undefined && part.className === "mine") continue;
    const by = from === undefined ? 14 : from - part.getBoundingClientRect().top;
    if (!by) continue;
    part.animate(
      { transform: [`translateY(${by}px)`, "none"], ...(from === undefined && { opacity: [0, 1] }) },
      { id: "glide", duration: 260, easing: "cubic-bezier(0.2, 0.8, 0.3, 1)" },
    );
  }
};
const say = (text: string) => change(() => log.append(element("p", "theirs", text)));

/** `act` gets `sent`, which turns the pressed reply into a message. */
type Reply = { text: string; act: (sent: () => void) => void; quiet?: boolean; spot?: boolean };
/** Your side of it: one or two replies that wait in the thread to be pressed. */
const choose = (replies: Reply[]) => {
  const focused = log.contains(document.activeElement);
  const row = element("div", "says");
  row.setAttribute("role", "group");
  row.setAttribute("aria-label", "Your reply");
  for (const { text, act, quiet, spot } of replies) {
    const reply = button({ label: text, act: () => act(sent) });
    reply.className = `say${quiet ? " quiet" : ""}${spot ? " spot" : ""}`;
    const sent = () => {
      const had = row.contains(document.activeElement);
      change(() => row.replaceWith(element("p", spot ? "mine spot" : "mine", text)));
      if (had) log.focus({ preventScroll: true });
    };
    row.append(reply);
  }
  change(() => log.append(row));
  if (focused) row.querySelector<HTMLElement>(":last-child")!.focus({ preventScroll: true });
};

type Action = { label: string; primary?: boolean; act: () => void };
const button = ({ label, primary, act }: Action) => {
  const control = element("button", `btn ${primary ? "go" : "line"}`, label);
  control.onclick = act;
  return control;
};

/** On a phone the next thing to look at can be off screen. */
const show = (el: HTMLElement) => el.scrollIntoView({ block: "nearest" });
/** The same while Lop works, unless the visitor has scrolled on. */
const follow = (el: HTMLElement) => {
  const { top, bottom } = stage.getBoundingClientRect();
  const visible = Math.min(bottom, innerHeight) - Math.max(top, 0);
  if (phone.matches && visible > innerHeight / 4) show(el);
};

// ---- Lop, beside the game and going in and out of it

const SIBLINGS = ["neon", "lop"].map((name) => `examples/neon-run/${name}.fun`);
let lopLoading: Promise<LiveGame | null> | null = null;
let visiting: LiveGame | null = null;
let feeling = LISTENING;
/** Sets Lop's mood, for when it loads if it hasn't yet. */
const feel = (key: number) => {
  feeling = key;
  visiting?.key(key);
};
/** Brings the picture of Lop to life. The page works without. */
const loadLop = () =>
  (lopLoading ??= mountGame(visitor, "Lop", "examples/neon-run/visitor.fun", [
    ...SIBLINGS,
    "examples/neon-run/moods.fun",
  ]).then(
    (lop) => {
      visiting = lop;
      visitor.classList.add("live");
      feel(feeling);
      showGames();
      return lop;
    },
    (error) => {
      console.error("landing: Lop did not load", error);
      return null;
    },
  ));

let where: "seat" | "game" | "code" = "seat";
// Lop stands on `x`, `y` of the stage, `tall` pixels high.
let lopAt = { x: 0, y: 0, tall: 0 };
// Its picture is this many times as tall as Lop, whose foot is this far down it.
const MARGIN = 1.5;
const FOOT = 0.86;
const move = () => {
  const room = picture.clientHeight;
  const spots = {
    // All the room the words leave.
    seat: () => {
      const beside = (talk.clientWidth - who.offsetWidth - 10) / 0.92;
      const tall = Math.min(seat.clientHeight - 6, 220, beside);
      const [x, y] = [talk.offsetLeft + tall * 0.38, talk.offsetTop + seat.clientHeight - 6];
      return { x, y, tall };
    },
    // Beside the spot, no bigger than the picture has room for.
    game: () => {
      const [left, top] = project(current.spot);
      const tall = Math.min(150, Math.max(84, room * 0.42));
      const x = Math.min(left + tall * 0.95, box.clientWidth - tall * 0.6);
      return { x: box.offsetLeft + x, y: Math.max(tall + 6, top - tall * 0.2), tall };
    },
    // Right of the line it types.
    code: () => {
      const [left, top] = caret(definition(current)?.from ?? 0);
      const x = Math.min(left + 440, code.offsetLeft + code.clientWidth - 50);
      return { x, y: Math.min(top + 40, stage.clientHeight - 6), tall: 84 };
    },
  };
  lopAt = spots[where]();
  const { x, y, tall } = lopAt;
  const size = tall * MARGIN;
  const [left, top] = [x - size / 2, y - size * FOOT];
  visitor.style.transform = `translate(${left}px, ${top}px) scale(${size / visitor.offsetWidth})`;
  who.style.translate = where === "seat" ? `${tall * 0.92 + 10}px` : "";
};
const go = (to: typeof where) => {
  where = to;
  move();
};
/** Draw Lop's beam to `at`, or put it out. */
const aim = (at: Spot | null) => {
  beam.toggleAttribute("hidden", !at);
  if (!at) return;
  const line = beam.querySelector("line")!;
  const { x, y, tall } = lopAt;
  const ends = { x1: x - tall * 0.36, y1: y - tall * 0.4, x2: at[0], y2: at[1] };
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
  log.scrollTop = log.scrollHeight;
  if (where === "game" && !beam.hasAttribute("hidden")) aimAtGame();
  requestAnimationFrame(() => (visitor.style.transition = ""));
});

// ---- the story

/** Where it starts: what is wrong, and the reply once a game can take it. */
const welcome = () => {
  current = RAMP;
  pin.hidden = true;
  log.replaceChildren(element("p", "theirs", RAMP.lead));
  if (game || startsAlone) offer(RAMP);
};

const offer = (request: PreparedRequest) => {
  current = request;
  pin.hidden = !game;
  pin.classList.add("open");
  pin.dataset.ask = request.ask;
  place();
  choose([{ text: request.ask, spot: true, act: (sent) => void make(request, sent) }]);
  log.querySelector<HTMLButtonElement>(".say")!.disabled = !game;
};
// The ring in the game is the same reply, where it applies.
pin.onclick = () => log.querySelector<HTMLElement>(".say.spot")?.click();

// The story waits while the visitor holds the game paused, and says so.
const held = element("p", "theirs doing", "Paused. Press play and I'll carry on.");
const beat = (ms: number) =>
  delayWhile(ms, () => {
    const paused = game?.scrub.paused() ?? false;
    if (paused !== held.isConnected) change(() => (paused ? log.append(held) : held.remove()));
    return paused;
  });

const make = async (request: PreparedRequest, sent: () => void) => {
  if (!game || busy) return;
  // Before the wait below: the visitor may scroll on during it.
  follow(box);
  setBusy(true);
  setWorking(true); // before anything slow: off screen, the game would stop
  if (await runCode()) {
    setWorking(false);
    setBusy(false);
    change(() => log.lastElementChild!.before(blocked));
    return;
  }
  sent();
  pin.classList.remove("open");
  time.look(false);
  time.resume();
  time.mark(YOU);
  void loadLop();
  feel(WORKING);
  await beat(150);
  // Out of its seat, into the game, to where the comment points.
  go("game");
  await beat(1000);
  say(request.plan);
  aimAtGame();
  // Only the ramp has an outline to show first.
  if (request === RAMP) plan(PLANNED);
  await beat(1700);
  // Then down to the code, to type the change.
  aim(null);
  const doing = element("p", "theirs doing typing", "Editing game.fun");
  change(() => log.append(doing));
  const found = definition(request);
  if (found) showLine(found.from, request);
  follow(code);
  go("code");
  await beat(1000);
  // The visitor may have broken the code since; then leave it alone.
  // Paused during the check, nothing is typed yet, and an edit made then is checked too.
  let broken: string;
  let checked: typeof editor.state.doc;
  do {
    checked = editor.state.doc;
    broken = await runCode();
    await beat(1);
  } while (!checked.eq(editor.state.doc));
  const { problem, before } = broken ? { problem: broken, before: "" } : await write(request);
  await beat(500);
  plan(PLAIN);
  aim(null);
  where = "seat";
  const answer = problem
    ? `I couldn't change it, so the code is as you had it. ${problem}`
    : request.done;
  change(() => doing.replaceWith(element("p", "theirs", answer)));
  setWorking(false);
  setBusy(false);
  if (problem) {
    feel(LISTENING);
    offer(request);
  } else {
    feel(PLEASED);
    time.mark(AGENT);
    pin.hidden = true;
    review(request, before);
  }
  follow(talk);
};

/** Ask whether to keep the change, or swap it for what was there `before`. */
const review = (request: PreparedRequest, before: string) => {
  const finish = (keep: boolean, found = definition(request)) => {
    // The visitor may have taken it out in the code already, or had it there before.
    const now = bare(found?.text ?? "");
    const there = !!found && (now === bare(request.to) || ![before, request.was].map(bare).includes(now));
    if (keep && there) kept.add(request);
    if (!keep && found) {
      splice(found.from, found.from + found.text.length, before);
      void runCode();
      time.mark(AGENT);
    }
    clearWritten();
    feel(LISTENING);
    const out = !keep && bare(before) === bare(request.to) ? "It's as you had it." : "It's out.";
    const word = !found ? "It's no longer in the code." : keep && there ? "Good." : out;
    void next(request, word);
  };
  const answer = (text: string, keep: boolean): Reply => ({
    text,
    quiet: !keep,
    act: (sent) => {
      if (busy) return;
      sent();
      finish(keep);
    },
  });
  choose([answer("Undo", false), answer("Keep it", true)]);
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
const next = async (last: PreparedRequest, word: string) => {
  setBusy(true);
  await delayWhile(500);
  setBusy(false);
  const left = REQUESTS.filter((request) => !kept.has(request));
  const request = left.find((other) => other !== last) ?? left[0];
  if (request) {
    say(`${word} ${request.again ?? request.lead}`);
    offer(request);
  } else {
    say(`${word} That's all I know here. In the sandbox you can change anything.`);
    choose([{ text: "Open my game in the sandbox", act: () => get("#more").click() }]);
  }
  follow(talk);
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

// Games off screen stop drawing, but not while Lop is working on one.
let onScreen = true;
let working = false;
const showGames = () => {
  game?.show(onScreen || working);
  visiting?.show(onScreen || working);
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

const RUN_FIRST = "Not running";
const start = async () => {
  hero.classList.add("loading");
  status.textContent = "Loading";
  game = await startGame(picture, run, "Neon run, a live game", ENTRY, [
    "examples/neon-run/neon.fun",
    "examples/neon-run/abyss.fun",
  ]);
  hero.classList.remove("loading");
  if (!game) {
    status.textContent = RUN_FIRST;
    return;
  }
  time.attach(game);
  game.onError(() => writing || showStatus(explain(game!.error())));
  timeBar.inert = false;
  if (original !== game.source()) showCode(game.source());
  lock(false);
  showStatus("");
  hero.classList.add("live");
  // The reply that waited for the game.
  const waiting = log.querySelector<HTMLButtonElement>(".say");
  if (waiting) {
    waiting.disabled = false;
    pin.hidden = false;
  } else offer(RAMP);
  void loadLop();
  const focused =
    [run, document.body].includes(document.activeElement as HTMLElement) && !startsAlone;
  if (focused) log.querySelector("button")!.focus({ preventScroll: true });
  const { top, bottom } = stage.getBoundingClientRect();
  if (phone.matches && top < innerHeight && bottom > 0)
    box.scrollIntoView({ block: "start" });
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
if (!startsAlone) status.textContent = RUN_FIRST;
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

// ------------------------------------------------------------------------ Lop

const crew = get("#lop-stage");
const crewRun = get<HTMLButtonElement>("#lop-run");
const moods = [...document.querySelectorAll<HTMLButtonElement>("#moods button")];
let lop: LiveGame | null = null;
let mood = 0;
moods.forEach((button, chosen) => {
  button.onclick = () => {
    mood = chosen;
    for (const other of moods) other.setAttribute("aria-pressed", String(other === button));
    lop?.key(mood + 1);
  };
});

const startLop = async () => {
  const live = await startGame(
    crew,
    crewRun,
    "Lop, live",
    "examples/neon-run/moods.fun",
    SIBLINGS,
  );
  if (!live) return;
  lop = live;
  crew.classList.add("live");
  lop.key(mood + 1);
  watch(crew, "200px", live.show);
};
crewRun.onclick = () => void startLop();
if (startsAlone) {
  crewRun.hidden = true;
  let started = false;
  watch(crew, "400px", (near) => {
    if (!near || started) return;
    started = true;
    void startLop();
  });
}

// The video of an agent at work plays while it is in view, unless the visitor stopped it.
const video = get<HTMLVideoElement>("#agent-video");
let inView = false;
let stopped = false;
let film: Promise<unknown> | undefined;
/** Safari may need a host that sends a video in parts. Ours sends it whole: play it from memory. */
const loadFilm = async () => {
  const file = await fetch(video.src);
  if (!file.ok) throw new Error(`${file.status}`);
  const whole = await file.blob();
  // The visitor may have pressed play meanwhile.
  const { currentTime, paused } = video;
  video.src = URL.createObjectURL(whole);
  video.currentTime = currentTime;
  if (!paused) video.play().catch(() => {});
};
video.onpause = () => (stopped = inView && video.paused);
watch(video, "-25% 0px", async (visible) => {
  inView = visible;
  if (!visible) return video.pause();
  await (film ??= loadFilm().catch(() => (film = undefined)));
  if (inView && !calm.matches && !stopped) video.play().catch(() => {}); // the controls are there
});
calm.addEventListener("change", () => calm.matches && video.pause());

// A menu link to a section of this page leaves the phone menu open over it: close it.
for (const link of document.querySelectorAll<HTMLAnchorElement>('.site-nav a[href*="#"]')) {
  link.addEventListener("click", () => {
    get<HTMLInputElement>("#nav-toggle").checked = false;
  });
}

// Test seam for e2e/site-sandbox.mjs.
(window as Window & { __landing?: unknown }).__landing = {
  game: () => game,
  lop: () => lop,
  editor,
};
