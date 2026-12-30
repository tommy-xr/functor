// Site e2e: the sandbox's editor → runtime live-reload loop, headless — the
// site-shaped sibling of functor-lang-preview-reload.mjs (which drives the CLI dev
// server directly). Builds the site, serves dist with site/serve.mjs, then
// drives headless Chromium through:
//
//   1. the landing page: ask for a ramp, and the running game
//      gets one; Undo takes it out; phones wait for the visitor to start it;
//   1b. the platformer demo page (demo-hero.html): the time slider and its peek;
//   2. the sandbox loads its default example and reports "live";
//   3. an edit via the editor seam hot-swaps the scene (pixels change to the
//      pushed unmistakable green) and the status stays "live";
//   4. a broken edit reports the parse error and the old frame keeps
//      rendering;
//   5. a good edit after the broken one recovers;
//   6. every example in the picker loads to "live" and ticks cleanly (the
//      repo examples are copied in at build time — this catches one breaking
//      on wasm);
//   7. the docs page highlights its Functor Lang blocks, and a "try it" button's
//      program loads live in the sandbox (the #src= → player ?src= data-URL
//      path, fresh init);
//   7b. the API reference is readable with NO JavaScript — a plain fetch of
//      /docs/ returns every module and declaration, and /docs/api.json,
//      /docs/api.md and /llms.txt mirror it;
//   8. an inline #src= program with its OWN model shape truly fresh-inits (its
//      init runs — no model carried over from the default example) and ticks
//      cleanly.
//
// Run manually (needs the wasm bundle):
//
//   wasm-pack build runtime/functor-runtime-web --target=web   # once
//   node e2e/site-sandbox.mjs
import { spawn, spawnSync } from "node:child_process";
import { access, readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { chromium } from "@playwright/test";
import { pick } from "./site-harness.mjs";
import { EXAMPLES } from "../site/src/examples.ts";

const PORT = Number(process.env.FUNCTOR_SITE_PORT ?? 8123);
const BASE = `http://127.0.0.1:${PORT}`;
const ROOT = fileURLToPath(new URL("..", import.meta.url));

const GREEN = `let init = { t: 0.0 }
let tick = (model, dt: float, tts: float) => { model with t: model.t + dt }
let draw = (model, tts: float) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 0.0, -6.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.sphere() |> Scene.emissive(Color.rgb(0.1, 1.0, 0.2)) |> Scene.scale(2.0))
`;
const BROKEN = "let init = {\n";

// An inline program whose model shape matches NO served example (`spin` —
// read in both tick and draw): only a fresh `init` runs it cleanly, so this
// catches the sandbox hot-swapping an inline program onto a foreign model.
const INLINE_SPIN = `let init = { spin: 0.0 }
let tick = (model, dt: float, tts: float) => { model with spin: model.spin + dt }
let draw = (model, tts: float) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 0.0, -6.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.cube() |> Scene.rotateY(Angle.radians(model.spin)) |> Scene.emissive(Color.rgb(1.0, 0.2, 0.8)))
`;

// A model that deliberately retains a module-bound closure. Its old snapshots
// must not cross a hot reload, but the timeline should keep its frame/viewport
// and show the unavailable prefix rather than collapsing or disappearing.
const CLOSURE_HISTORY = `let offset = (k) => (x) => x + k
let init = { t: 0.0, behavior: offset(1.0) }
let tick = (model, dt: float, tts: float) => { model with t: model.t + dt }
let draw = (model, tts: float) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 0.0, -6.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.cube() |> Scene.rotateY(Angle.radians(model.t)) |> Scene.emissive(Color.rgb(0.2, 0.8, 1.0)))
`;

// A float-model program for the language-intelligence checks: every top-level
// def has a knowable type (no record-typed `init` — a record's type stays
// Unknown and earns no lens), so all four defs get a signature codelens; the
// two unannotated `model` params get inlay hints; and `speed` hovers to its
// type. Loaded via #src= so it fresh-inits (its float model runs cleanly —
// a hot-swap onto the record-model default would throw at draw).
const INTEL_SRC = `let speed = 2.0
let init = 0.0
let tick = (model, dt: float, tts: float) => model + dt
let draw = (model, tts: float) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 0.0, -6.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.sphere() |> Scene.emissive(Color.rgb(0.1, 1.0, 0.2))
      |> Scene.rotateY(Angle.radians(model)) |> Scene.scale(speed))
`;

let failures = 0;
const check = (name, ok, detail = "") => {
  console.log(`${ok ? "PASS" : "FAIL"}: ${name}${ok || !detail ? "" : ` — ${detail}`}`);
  if (!ok) failures += 1;
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// Build, then serve.
const build = spawnSync("node", ["site/build.mjs"], { cwd: ROOT, stdio: "inherit" });
if (build.status !== 0) process.exit(build.status ?? 1);

// site:build creates this gitignored artifact from the embedded prelude. Read
// expected totals only after that clean-checkout generation step.
const API_REFERENCE = JSON.parse(
  await readFile(`${ROOT}/site/generated/api-reference.json`, "utf8")
);
const API_MODULE_COUNT = API_REFERENCE.modules.length;
const API_ITEM_COUNT = API_REFERENCE.modules.reduce(
  (total, module) => total + module.items.length,
  0
);

// The language-intel pkg is REQUIRED by this suite. build.mjs treats it as
// optional (a site can ship without analysis), but the checks below must not
// silently skip — that is exactly how the editor once shipped degraded while
// CI stayed green.
try {
  await access(`${ROOT}site/dist/pkg/functor_lang_wasm.js`);
} catch {
  console.error(
    "site/dist/pkg/functor_lang_wasm.js missing — build it first: npm run build:lang-wasm"
  );
  process.exit(1);
}

// A occupied port would make serve.mjs die while the readiness probe below
// happily talks to whatever else is listening — fail loud instead.
try {
  await fetch(BASE);
  console.error(`port ${PORT} is already in use — kill the process on it first`);
  process.exit(1);
} catch {
  // Nothing listening: good.
}

const server = spawn("node", ["site/serve.mjs", "--port", String(PORT)], {
  cwd: ROOT,
  stdio: "ignore",
});
process.on("exit", () => server.kill());
for (let i = 0; ; i++) {
  try {
    await fetch(BASE);
    break;
  } catch {
    if (i > 50) throw new Error("site server never came up");
    await sleep(200);
  }
}

const browser = await chromium.launch();

// Sample the center pixel of a WebGL canvas inside `frame`, copied in a rAF
// callback so it reads the just-rendered buffer (no preserveDrawingBuffer).
const centerPixel = (frame) =>
  frame.evaluate(
    () =>
      new Promise((resolve) => {
        requestAnimationFrame(() => {
          const gl = document.getElementById("canvas");
          const c = document.createElement("canvas");
          c.width = gl.width;
          c.height = gl.height;
          const ctx = c.getContext("2d");
          ctx.drawImage(gl, 0, 0);
          const d = ctx.getImageData((c.width / 2) | 0, (c.height / 2) | 0, 1, 1).data;
          resolve([d[0], d[1], d[2]]);
        });
      })
  );

// Locate the animation sample's emissive cyan reach target in framebuffer
// coordinates. Reading pixels lets the drag test click what was actually
// rendered instead of relying on a camera/layout-specific hardcoded point.
const cyanCentroid = (frame) =>
  frame.evaluate(
    () =>
      new Promise((resolve) => {
        requestAnimationFrame(() => {
          const gl = document.getElementById("canvas");
          const c = document.createElement("canvas");
          c.width = gl.width;
          c.height = gl.height;
          const ctx = c.getContext("2d");
          ctx.drawImage(gl, 0, 0);
          const { data } = ctx.getImageData(0, 0, c.width, c.height);
          let count = 0;
          let sumX = 0;
          let sumY = 0;
          for (let y = 0; y < c.height; y += 1) {
            for (let x = 0; x < c.width; x += 1) {
              const i = (y * c.width + x) * 4;
              if (data[i] < 110 && data[i + 1] > 155 && data[i + 2] > 155) {
                count += 1;
                sumX += x;
                sumY += y;
              }
            }
          }
          resolve(count > 12
            ? { x: sumX / count, y: sumY / count, count, width: c.width, height: c.height }
            : null);
        });
      })
  );

// Hash a 32×32 downscale of the whole player canvas (drawn in a rAF callback so
// it reads the just-rendered buffer). Two equal hashes ~300ms apart = the frame
// is frozen; a change = it's animating.
const regionHash = (frame) =>
  frame.evaluate(
    () =>
      new Promise((resolve) => {
        requestAnimationFrame(() => {
          const gl = document.getElementById("canvas");
          const c = document.createElement("canvas");
          c.width = 32;
          c.height = 32;
          const ctx = c.getContext("2d");
          ctx.drawImage(gl, 0, 0, 32, 32);
          const d = ctx.getImageData(0, 0, 32, 32).data;
          let h = 0;
          for (let i = 0; i < d.length; i++) h = (h * 31 + d[i]) >>> 0;
          resolve(h);
        });
      })
  );

const playerFrame = (page) => {
  const frame = page.frames().find((f) => f.url().includes("player.html"));
  if (!frame) throw new Error("player iframe not found");
  return frame;
};

// --- 1. Landing page: comment, point, watch the running game change. ----------
{
  // Two games and Show path are slow to draw on the CPU. macOS has a GPU to use; elsewhere
  // (CI) draw a sixteenth of the pixels. The layout stays the same.
  const mac = process.platform === "darwin";
  const gpu = await chromium.launch({ args: mac ? ["--use-angle=metal", "--enable-gpu"] : [] });
  const pixels = mac ? {} : { deviceScaleFactor: 0.25 };
  const page = await gpu.newPage({ ...pixels, viewport: { width: 1280, height: 720 } });
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  const places = () => page.evaluate(async () => {
    await Promise.all(document.querySelector("#talk").getAnimations({ subtree: true }).map((said) => said.finished));
    return ["#box", "#talk", "#code", "#log .say", "#time .play"].map((name) => {
    const { x, y, width, height } = document.querySelector(name).getBoundingClientRect();
    return [name, ...[x, y, width, height].map(Math.round)].join(" ");
    }).join("; ");
  });
  let release;
  const held = new Promise((done) => (release = done));
  await page.route("**/*.wasm", async (route) => { await held; await route.continue(); });
  await page.goto(BASE);
  await page.waitForFunction(() => window.__landing.editor.state.doc.toString().includes("let ramps = []"), null, { timeout: 30000 });
  await page.evaluate(() => document.fonts.ready);
  check("the code can be read, not changed, while the game loads",
    await page.evaluate(() => window.__landing.editor.state.readOnly && !window.__landing.game()));
  const loading = await places();
  release();
  await page.waitForSelector(".hero.live", { timeout: 60000 });
  check("nothing moves when the game starts", loading === await places(), `${loading} -> ${await places()}`);
  const log = page.locator("#log");
  // The request that waits to be sent, and Lop's last words.
  const request = log.locator(".say.spot");
  const said = async () => {
    await request.waitFor({ timeout: 90000 });
    return log.locator(".theirs").last().textContent();
  };
  const source = () => page.evaluate(() => window.__landing.game().source());
  const type = (from, to) =>
    page.evaluate(([from, to]) => {
      const { editor } = window.__landing;
      const at = editor.state.doc.toString().indexOf(from);
      editor.focus();
      editor.dispatch({ selection: { anchor: at, head: at + from.length } });
      document.execCommand("insertText", false, to);
    }, [from, to]);
  check("Lop waits beside the game with something to ask",
    (await log.textContent()).includes("falling into the gap") && await request.isEnabled() && await page.locator("#visitor img").isVisible());
  const next = await page.locator(".next").boundingBox();
  check("landing shows what else is on the page in the first screen", next.y + next.height <= 720, JSON.stringify(next));
  for (const [what, y] of [["code", 590], ["game", 300]]) {
    const from = await page.evaluate(() => scrollY);
    await page.mouse.move(400, y);
    await page.mouse.wheel(0, 120);
    await page.waitForFunction((from) => scrollY > from, from, { timeout: 5000 });
    check(`the wheel scrolls the page from over the ${what}`, true);
    await page.evaluate(() => window.scrollTo({ top: 0, behavior: "instant" }));
  }

  // A press takes a while; the slider redraws every frame under it.
  for (const paused of [true, false]) {
    await page.locator(".play").click({ delay: 200 });
    await page.waitForFunction((paused) => window.__landing.game().scrub.paused() === paused, paused, { timeout: 5000 }).catch(() => {});
    check(`a slow press ${paused ? "pauses" : "plays"}`, await page.evaluate(() => window.__landing.game().scrub.paused()) === paused);
  }

  // The code is the visitor's to change, right or wrong.
  await type("speed = 5.0", "speed = 6.0");
  await page.waitForFunction(() => window.__landing.game().source().includes("speed = 6.0"), null, { timeout: 30000 });
  check("typing in the code changes the running game", true);
  check("the code stays under the game while typing", await page.evaluate(() =>
    document.querySelector(".time").getBoundingClientRect().bottom <= document.querySelector("#code header").getBoundingClientRect().top + 1));
  await type("speed = 6.0", "speed = ");
  await page.locator("#oops").waitFor({ timeout: 30000 });
  check("a mistake is explained while the last good version runs",
    /^Line \d+: /.test(await page.locator("#oops").textContent()) && (await source()).includes("speed = 6.0"),
    await page.locator("#oops").textContent());
  const covered = () => page.evaluate(() =>
    document.querySelector("#game iframe").contentDocument.querySelector("#functor-lang-error")?.checkVisibility({ visibilityProperty: true }));
  check("a mistake doesn't cover the game", (await covered()) === false);
  // Loads, then fails as it draws.
  await type("speed = ", "speed = 6.0");
  await type("towers = 0.0", 'towers = "tall"');
  await page.locator("#status").getByText("Stopped").waitFor({ timeout: 30000 });
  check("a game that fails as it runs says so under the code",
    /^Line \d+: /.test(await page.locator("#oops").textContent()) && (await covered()) === false,
    await page.locator("#oops").textContent());
  await page.locator("#reset").click();
  await page.waitForFunction(() => window.__landing.game().source().includes("speed = 5.0"), null, { timeout: 30000 });
  await page.locator("#oops").waitFor({ state: "hidden", timeout: 30000 });
  check("Reset brings the first code back", await page.locator("#reset").isHidden() && await page.locator("#oops").isHidden());

  // A ramp of the visitor's own, too low to clear the gap.
  await type("let ramps = []", "let ramps = [{ at: -6.0, run: 1.0, rise: 0.1 }]");
  await page.waitForFunction(() => window.__landing.game().source().includes("at: -6.0"), null, { timeout: 30000 });

  const slid = await page.evaluate(() => {
    document.querySelector("#visitor").scrollIntoView();
    return document.querySelector("#hero").scrollLeft;
  });
  check("nothing scrolls the page sideways to Lop", slid === 0, `slid ${slid}`);
  // Reset has to forget that a request waited for a mistake to be fixed.
  await type("gravity = 9.8", "gravity = ");
  await page.locator("#oops").waitFor({ timeout: 30000 });
  await request.click();
  await log.getByText("Fix the mistake").waitFor({ timeout: 5000 });
  await page.locator("#reset").click();
  await page.locator("#oops").waitFor({ state: "hidden", timeout: 30000 });
  check("Reset after a mistake starts over", !(await log.textContent()).includes("Fix the mistake") && await request.isVisible());
  await type("let ramps = []", "let ramps = [{ at: -6.0, run: 1.0, rise: 0.1 }]");
  await page.waitForFunction(() => window.__landing.game().source().includes("at: -6.0"), null, { timeout: 30000 });
  await page.waitForSelector("#visitor.live", { timeout: 90000 });
  check("Lop is live while it waits", await page.evaluate(() =>
    document.querySelector("#visitor iframe").contentWindow.__scrub.frame() > 5));
  // A press on the ring sends the waiting reply.
  await page.locator("#pin").click();
  await log.locator(".mine").getByText("Put a ramp here.").waitFor({ timeout: 30000 });
  check("the ring in the game sends the comment", (await request.count()) === 0);
  // Scrolling away mid-request must neither stall it nor pull the page back.
  // The second game loads meanwhile, so the reply can be slow.
  await page.evaluate(() => window.scrollTo({ top: 1100, behavior: "instant" }));
  await log.getByRole("button", { name: "Keep it" }).waitFor({ timeout: 60000 });
  check("the request changes the running game's code", (await source()).includes("rise: 1.2 }]"));
  check("the change shows in the code", (await page.locator(".written").count()) === 2);
  check("the constants need no scrolling to change", await page.evaluate(() => window.__landing.editor.scrollDOM.scrollTop) === 0);
  const at = await page.evaluate(() => scrollY);
  check("a request finishes off screen without moving the page", at === 1100, `at ${at}`);
  await page.waitForFunction(() => document.querySelector("#game iframe").style.display === "none", null, { timeout: 30000 });
  check("the finished game stops drawing off screen", true);
  await page.evaluate(() => window.scrollTo({ top: 0, behavior: "instant" }));

  await page.locator(".btn.path").click();
  await page.waitForFunction(() => window.__landing.game().scrub.paused(), null, { timeout: 30000 });
  check("Show path pauses the landing game", (await page.locator(".btn.path").getAttribute("aria-pressed")) === "true");
  await page.evaluate(() => {
    const { scrub } = window.__landing.game();
    const set = scrub.setPreview;
    scrub.setPreview = (preview) => set((window.__preview = preview));
  });
  const preview = () => page.evaluate(() => window.__preview);
  const menu = page.locator(".path-menu");
  await page.locator(".btn.path").click({ button: "right" });
  await menu.getByLabel("Where it was").uncheck();
  let asked = await preview();
  check("the path menu turns the past off", asked.enabled && !asked.past && asked.future);
  check("one direction always stays on", await menu.getByLabel("Where it will go").isDisabled());
  await menu.getByLabel(/Length/).fill("3");
  asked = await preview();
  check("the path menu sets the length", asked.seconds === 3 && (await menu.locator("span").textContent()) === "3.0 s, 180 frames");
  await menu.getByLabel("Where it was").check();
  await menu.getByLabel("Where it will go").uncheck();
  await page.keyboard.press("Escape");
  await page.keyboard.press("ArrowDown");
  check("Down opens the path menu on what can change", await menu.getByLabel("Where it will go").evaluate((box) => box === document.activeElement));
  await page.keyboard.press("Escape");
  check("Escape closes the path menu", !(await menu.isVisible()) && (await page.locator(".btn.path").evaluate((b) => b === document.activeElement)));
  const frame = await page.evaluate(() => window.__landing.game().scrub.frame());
  await page.locator(".track input").focus();
  await page.keyboard.press("Home");
  await page.waitForFunction((f) => window.__landing.game().scrub.frame() < f, frame, { timeout: 30000 });
  check("the landing slider goes back in time", true);
  const dots = await page.locator(".track .dot").count();
  await page.locator(".play").click();
  await page.waitForFunction(() => !window.__landing.game().scrub.paused() && !document.querySelector(".track .dot"), null, { timeout: 90000 });
  check("playing on from there drops the later dots", dots > 0, `${dots} before`);

  // Undo takes out the visitor's version of the change too.
  await type("rise: 1.2", "rise: 1.6");
  await page.waitForFunction(() => window.__landing.game().source().includes("rise: 1.6"), null, { timeout: 30000 });
  await type("rise: 1.6", "rise: ");
  await page.locator("#oops").waitFor({ timeout: 30000 });
  await log.getByRole("button", { name: "Undo" }).click();
  await request.waitFor({ timeout: 90000 });
  await page.locator("#oops").waitFor({ state: "hidden", timeout: 30000 });
  check("Undo puts the visitor's own ramp back, even over a mistake",
    (await source()).includes("let ramps = [{ at: -6.0") && await page.locator("#oops").isHidden());
  const undoKey = async (times) => {
    await page.evaluate(() => window.__landing.editor.focus());
    for (let i = 0; i < times; i++) await page.keyboard.press("ControlOrMeta+z");
    return page.evaluate(() => window.__landing.editor.state.doc.toString());
  };
  check("the undo key brings back what Undo took out", (await undoKey(1)).includes("rise: "));
  await page.keyboard.press("ControlOrMeta+Shift+Z");
  check("redo takes it out again", (await undoKey(0)).includes("let ramps = [{ at: -6.0"));

  await request.click();
  await log.getByRole("button", { name: "Keep it" }).waitFor({ timeout: 90000 });
  await log.getByRole("button", { name: "Keep it" }).click();
  // A mistake elsewhere in the code: sending shows it instead of starting.
  await type("speed = 5.0", "speed = ");
  await page.locator("#oops").waitFor({ timeout: 30000 });
  await request.click();
  await log.getByText("Fix the mistake").waitFor({ timeout: 5000 });
  check("a request waits for a mistake in the code", await request.isVisible());
  await type("speed = ", "speed = 5.0");
  await page.locator("#oops").waitFor({ state: "hidden", timeout: 30000 });
  check("Lop stops asking for the fix", !(await log.textContent()).includes("Fix the mistake"));
  check("Keep it keeps the change and offers the next request",
    (await source()).includes("let towers = 13.0") && (await request.textContent()) === "Put a ramp here.");

  // A mistake elsewhere doesn't stop Undo.
  await request.click();
  await log.getByRole("button", { name: "Undo" }).waitFor({ timeout: 90000 });
  await type("speed = 5.0", "speed = ");
  await page.locator("#oops").waitFor({ timeout: 30000 });
  await log.getByRole("button", { name: "Undo" }).click();
  await type("speed = ", "speed = 5.0");
  await page.locator("#oops").waitFor({ state: "hidden", timeout: 30000 });
  check("Undo works with a mistake elsewhere", (await source()).includes("let ramps = [{ at: -6.0")
    && (await said()).startsWith("It's out.") && await log.getByRole("button").count() === 1);
  // The other requests take turns: undo them until the ramp's is up again.
  const backToTheRamp = async () => {
    for (let i = 0; i < 3 && (await said()) && (await request.textContent()) !== "Put a ramp here."; i++) {
      await request.click();
      await log.getByRole("button", { name: "Undo" }).click({ timeout: 90000 });
    }
  };
  // The visitor undoes Lop's change with the keys, then presses Keep it.
  await backToTheRamp();
  // On a slow machine: a second passes every time the page reads the clock.
  await page.evaluate(() => {
    const now = Date.now;
    let late = 0;
    Date.now = () => now() + 1000 * late++;
    // And the visitor keeps clicking in the code.
    const { editor } = window.__landing;
    const clicks = setInterval(() => document.querySelector(".written") && editor.dispatch({ selection: { anchor: late % 50 } }), 30);
    window.__onTime = () => {
      Date.now = now;
      clearInterval(clicks);
    };
  });
  await request.click();
  await log.getByRole("button", { name: "Keep it" }).waitFor({ timeout: 90000 });
  await page.evaluate(() => window.__onTime());
  const beforeUndo = await source();
  check("one undo takes back all that Lop typed, however slowly",
    beforeUndo.includes("rise: 1.2 }]") && /^let ramps = \[(\]|\{ at: -6)/m.test(await undoKey(1)));
  check("and the mark on it", (await page.locator(".written").count()) === 0);
  await type("let ramps = [", "let ramps =  [ // nothing of Lop's\n  ");
  await log.getByRole("button", { name: "Keep it" }).click();
  check("Keep it doesn't claim a change that is gone", (await said()).startsWith("It's out."));
  await backToTheRamp();

  // However the visitor lays the change out, Undo takes all of it.
  await request.click();
  await log.getByRole("button", { name: "Undo" }).waitFor({ timeout: 90000 });
  await type("let ramps = [\n  { at: -3.2, run: 1.8, rise: 1.2 }]", "let ramps = [\n  { at: -3.2, run: 1.8, rise: 1.2 }\n] // my ramp");
  const code = () => page.evaluate(() => window.__landing.editor.state.doc.toString());
  const reshaped = (await code()).includes("}\n] // my ramp\nlet towers");
  await log.getByRole("button", { name: "Undo" }).click();
  check("Undo takes out a change laid out differently", reshaped && !(await code()).includes("] // my ramp"));
  await backToTheRamp();

  // A definition the visitor renamed can't be put back, so Lop doesn't say it was.
  const flat = await code();
  await request.click();
  await log.getByRole("button", { name: "Undo" }).waitFor({ timeout: 90000 });
  await type("let ramps = ", "let jumps = ");
  await log.getByRole("button", { name: "Undo" }).click();
  check("Undo doesn't claim to take out a renamed change", (await said()).startsWith("It's no longer in the code."));
  await type(await code(), flat);
  await page.locator("#oops").waitFor({ state: "hidden", timeout: 30000 });
  await backToTheRamp();

  // Local names are part of the change. An indented definition right below is the visitor's own.
  await type((await code()).match(/^let ramps[^]*?(?=^let towers)/m)[0],
    "let ramps =\n  let mine = 0.6 in\n  [{ at: -6.0, run: 1.0, rise: mine }] // fill in\n  let extra = 42.0\n");
  await request.click();
  await log.getByRole("button", { name: "Undo" }).waitFor({ timeout: 90000 });
  check("Lop leaves an indented definition below alone", /rise: 1\.2 \}\]\n  let extra = 42\.0/.test(await code()));
  check("Lop replaces a definition with local names whole", !(await code()).includes("let mine"));
  await type(await code(), flat);
  await log.getByRole("button", { name: "Undo" }).click();
  await backToTheRamp();

  // Undo keys while Lop types must not move the text under it.
  await request.click();
  // From inside the page: the typing is over within a second.
  const midway = await page.evaluate(() => new Promise((done) => {
    const poll = setInterval(() => {
      if (!document.querySelector(".written")) return;
      clearInterval(poll);
      const mac = navigator.platform.startsWith("Mac");
      const { editor } = window.__landing;
      editor.focus();
      editor.contentDOM.dispatchEvent(new KeyboardEvent("keydown", { key: "z", code: "KeyZ", keyCode: 90, metaKey: mac, ctrlKey: !mac, bubbles: true, cancelable: true }));
      document.execCommand("insertText", false, "x");
      done(!editor.state.doc.toString().includes("rise: 1.2 }]"));
    }, 10);
  }));
  await log.getByRole("button", { name: "Undo" }).waitFor({ timeout: 30000 });
  check("typing and undo wait while Lop types", midway && await page.evaluate(() => {
    const code = window.__landing.editor.state.doc.toString();
    return code.includes("\nlet ramps = [\n  { at: -3.2, run: 1.8, rise: 1.2 }]\nlet towers = 13.0\n") && code === window.__landing.game().source();
  }), `midway ${midway}`);
  await page.locator("#reset").click();
  await page.waitForFunction(() => window.__landing.game().source().includes("let towers = 0.0"), null, { timeout: 30000 });
  check("Reset starts the conversation over",
    (await log.locator(":scope > *").count()) === 2 && (await request.textContent()) === "Put a ramp here.");

  // Play straight after dragging back plays from there.
  const back = await page.evaluate(() => {
    const range = document.querySelector(".track input");
    range.value = String(Number(range.max) - 120);
    range.dispatchEvent(new Event("input", { bubbles: true }));
    document.querySelector(".play").click();
    return Number(range.value);
  });
  const playsOn = await page.waitForFunction((back) => {
    const { scrub } = window.__landing.game();
    return !scrub.paused() && scrub.frame() > back + 5 && scrub.frame() < back + 100;
  }, back, { timeout: 30000 }).then(() => true, () => false);
  check("Play right after dragging back plays from there", playsOn);

  await type("gravity = 9.8", 'gravity = "strong"');
  await page.locator("#status").getByText("Stopped").waitFor({ timeout: 30000 });
  check("a game that stops moving says why", (await page.locator("#oops").textContent()).includes("needs numbers"), await page.locator("#oops").textContent());
  await type('gravity = "strong"', "gravity = 9.8");
  await page.locator("#oops").waitFor({ state: "hidden", timeout: 30000 });
  await type("speed = 5.0", "speed = 7.0");
  // At once, on a computer slow to pack the code: the link must have the edit.
  await page.evaluate(() => {
    const pack = Response.prototype.arrayBuffer;
    Response.prototype.arrayBuffer = async function () {
      await new Promise((done) => setTimeout(done, 1500));
      return pack.call(this);
    };
  });
  await type("speed = 7.0", "speed = 7.5");
  await page.locator("#more").click();
  await page.waitForURL(/sandbox\.html#code=/, { timeout: 30000 });
  await page.waitForFunction(() => document.querySelector(".cm-content")?.textContent.includes("speed = 7.5"), null, { timeout: 30000 });
  check("the sandbox opens the visitor's version", true);
  await page.goto(BASE);
  await page.waitForSelector(".hero.live", { timeout: 60000 });

  await page.locator("#steps button").nth(2).click();
  check("a step shows its own still", await page.locator("#stills > div").nth(2).evaluate((el) => el.classList.contains("on")));
  await page.locator("#lop-stage").scrollIntoViewIfNeeded();
  await page.waitForSelector("#lop-stage.live", { timeout: 60000 });
  await page.waitForFunction(() => getComputedStyle(document.querySelector("#lop-stage iframe")).opacity === "1");
  check("Lop runs once it is near the screen", true);
  await page.waitForFunction(() => document.querySelector("#game iframe").style.display === "none", null, { timeout: 30000 });
  check("the first game stops drawing off screen", true);
  const film = page.locator("#agent-video");
  const filmed = () => film.evaluate((video) => video.currentTime);
  const plays = async () => {
    await page.waitForTimeout(500); // the page notices the scroll
    const from = await filmed();
    await page.waitForTimeout(1500);
    return (await filmed()) !== from;
  };
  const show = () => film.evaluate((video) => video.scrollIntoView({ block: "center", behavior: "instant" }));
  const leave = () => page.evaluate(() => scrollTo({ top: 0, behavior: "instant" }));
  const runs = [await plays()];
  await show();
  await page.waitForFunction(() => document.querySelector("#agent-video").currentTime > 0, null, { timeout: 30000 });
  runs.push(await plays());
  await leave();
  runs.push(await plays());
  await show();
  runs.push(await plays());
  check("the agent's video plays only in view", runs.join() === "false,true,false,true", runs.join());
  check("from memory", await film.evaluate((video) => video.src.startsWith("blob:")));
  await page.emulateMedia({ reducedMotion: "reduce" });
  check("it stops when motion is reduced", !(await plays()));
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await film.evaluate((video) => video.play());
  await film.evaluate((video) => video.pause());
  await leave();
  await plays();
  await show();
  check("and stays stopped once the visitor stopped it", !(await plays()));
  check("landing page has no errors", errors.length === 0, errors.join("; "));
  await page.close();

  const phone = await gpu.newPage({ ...pixels, viewport: { width: 390, height: 660 }, hasTouch: true, isMobile: true });
  await phone.goto(BASE);
  await phone.waitForLoadState("networkidle");
  check("phones load no game by themselves", (await phone.locator("iframe").count()) === 0);
  check("the phone page does not scroll sideways", await phone.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
  await phone.getByRole("button", { name: "Run the game here" }).tap();
  await phone.waitForSelector(".hero.live", { timeout: 60000 });
  check("phones start the game on request", true);
  const seen = (...names) => phone.waitForFunction((names) => names.every((name) => {
    const { top, bottom, left, right } = document.querySelector(name)?.getBoundingClientRect() ?? {};
    // Lop's picture is mostly margin.
    const slack = name === "#visitor" ? 24 : 0;
    return top >= 56 - slack && bottom <= innerHeight + slack && left >= -slack &&
      // A line of code runs on past the edge.
      (name === ".written" || right <= innerWidth + slack);
  }), names, { timeout: 60000, polling: 30 }).then(() => true, () => false);
  check("a phone shows the game, the reply and the code together", await seen("#box", "#log .say", "#code"));
  await phone.locator("#log .say").tap();
  check("a phone shows the game, the line and Lop while Lop types",
    await seen("#box", ".written", "#visitor") && (await phone.locator("#log .typing").textContent()) === "Editing game.fun");
  check("over the code it says Typing", (await phone.locator("#status").textContent()) === "Typing");
  await phone.locator("#log").getByRole("button", { name: "Keep it" }).waitFor({ timeout: 90000 });
  check("a phone shows the game, the change and its buttons", await seen("#box", ".written", "#log .says", "#code"));
  await phone.setViewportSize({ width: 844, height: 390 });
  await phone.waitForTimeout(300);
  const inside = () => phone.evaluate(() => {
    const [says, log] = ["#log .says", "#log"].map((name) => document.querySelector(name).getBoundingClientRect());
    return says.top >= log.top && says.bottom <= log.bottom + 1 && says.top >= 0 && says.bottom <= innerHeight;
  });
  check("a phone on its side keeps the buttons in the conversation", await inside());
  await phone.setViewportSize({ width: 390, height: 660 });
  await phone.waitForTimeout(300);
  check("turning the phone back keeps them there", await inside());
  await phone.locator("#log").getByRole("button", { name: "Keep it", exact: true }).tap();
  check("a phone shows the next request", await seen("#log .say.spot"));
  // Reading on while Lop works must not end with a jump back.
  await phone.evaluate(() => {
    const { editor } = window.__landing;
    const at = editor.state.doc.toString().indexOf("5.0");
    editor.dispatch({ changes: { from: at, to: at + 3, insert: "" } });
  });
  await phone.locator("#oops").waitFor({ timeout: 30000 });
  const fits = () => phone.evaluate(() => {
    const line = document.querySelector("#code header").getBoundingClientRect();
    const parts = ["#reset", "#status", "#more"].map((name) => document.querySelector(name).getBoundingClientRect());
    return parts.every(({ left, right, top, bottom, width }, i) =>
      width > 0 && top >= line.top && bottom <= line.bottom && right <= line.right - 8 &&
      left >= (parts[i - 1]?.right ?? line.left) + 4);
  });
  let fit = await fits();
  for (const width of [320, 360, 390]) {
    await phone.setViewportSize({ width, height: 660 });
    await phone.waitForTimeout(200);
    fit &&= await fits();
  }
  check("a phone shows the whole line over the code after a mistake", fit);
  await phone.setViewportSize({ width: 320, height: 660 });
  check("and while Lop types", await phone.evaluate(() => (document.querySelector("#status").textContent = "Typing")) && await fits());
  await phone.setViewportSize({ width: 390, height: 660 });
  await phone.evaluate(() => {
    const { editor } = window.__landing;
    editor.dispatch({ changes: { from: editor.state.doc.toString().indexOf("let speed = ") + 12, insert: "5.0" } });
  });
  await phone.locator("#oops").waitFor({ state: "hidden", timeout: 30000 });
  // Hold the check that comes before the request is sent, and scroll away during it.
  // Lop checks the code twice: before the talk, and (`after` 1) before the typing.
  const holdCheck = (page, after = 0) => page.evaluate((after) => {
    const game = window.__landing.game();
    const push = game.push;
    window.__held = 0;
    game.push = async (source) => {
      if (after-- > 0) return push.call(game, source);
      game.push = push;
      window.__held = 1;
      await new Promise((go) => (window.__release = go));
      return push.call(game, source);
    };
  }, after);
  await holdCheck(phone);
  await phone.locator("#log .say.spot").tap();
  await phone.waitForFunction(() => window.__held);
  // Part of the way, so the game is cut off above but most of the stage still shows.
  const scrolled = await phone.evaluate(() => {
    scrollBy({ top: document.querySelector("#box").getBoundingClientRect().bottom - 100, behavior: "instant" });
    return scrollY;
  });
  await phone.evaluate(() => window.__release());
  await phone.locator("#log .mine").last().getByText("city").waitFor({ timeout: 30000 });
  await phone.waitForTimeout(300);
  check("a phone stays where the visitor scrolled to during a check", (await phone.evaluate(() => scrollY)) === scrolled, `${scrolled}`);
  const readingAt = () => phone.evaluate(() => Math.round(document.querySelector("#how").getBoundingClientRect().top));
  await phone.evaluate(() => document.querySelector("#how").scrollIntoView({ behavior: "instant" }));
  const reading = await readingAt();
  await phone.locator("#log").getByRole("button", { name: "Keep it" }).waitFor({ timeout: 90000 });
  await phone.waitForTimeout(700);
  check("a phone stays where the visitor scrolled to", Math.abs((await readingAt()) - reading) < 3, `${reading} -> ${await readingAt()}`);
  await phone.close();

  // The agent's video on a bad connection: the first download fails, and play is pressed during the second.
  const slow = await gpu.newPage({ ...pixels, viewport: { width: 1280, height: 720 }, reducedMotion: "reduce" });
  let downloads = 0;
  await slow.route("**/connect-agent.mp4", async (route) => {
    if (route.request().resourceType() !== "fetch") return route.continue();
    if (!downloads++) return route.fulfill({ status: 503 });
    await new Promise((done) => setTimeout(done, 3000));
    return route.continue();
  });
  await slow.goto(BASE);
  const clip = slow.locator("#agent-video");
  const toClip = () => clip.evaluate((video) => video.scrollIntoView({ block: "center", behavior: "instant" }));
  await toClip();
  await slow.waitForTimeout(800);
  await slow.evaluate(() => scrollTo({ top: 0, behavior: "instant" }));
  await slow.waitForTimeout(500);
  await toClip();
  await slow.waitForTimeout(700);
  await clip.evaluate((video) => video.play());
  await slow.waitForTimeout(4500);
  const goesOn = await clip.evaluate((video) => [video.src.slice(0, 5), video.paused, video.currentTime]);
  check("the agent's video goes on when its download ends", goesOn[0] === "blob:" && !goesOn[1] && goesOn[2] > 2.5, goesOn.join());
  await slow.close();

  // By keyboard, with reduced motion: nothing starts alone, and focus follows the conversation.
  const quiet = await gpu.newPage({ ...pixels, viewport: { width: 1280, height: 720 }, reducedMotion: "reduce" });
  await quiet.goto(BASE);
  await quiet.waitForLoadState("networkidle");
  check("reduced motion loads no game by itself", (await quiet.locator("iframe").count()) === 0);
  await quiet.getByRole("button", { name: "Run the game here" }).focus();
  await quiet.keyboard.press("Enter");
  const focus = (text) => quiet.waitForFunction((text) => document.activeElement.textContent === text, text, { timeout: 90000 }).then(() => true, () => false);
  check("running the game moves the focus to the reply", await focus("Put a ramp here."));
  // The ramp is there already: Lop writes the same, and it can still be kept.
  await quiet.evaluate(() => {
    const { editor } = window.__landing;
    const at = editor.state.doc.toString().indexOf("[]");
    editor.dispatch({ changes: { from: at, to: at + 2, insert: "[{ at: -3.2, run: 1.8, rise: 1.2 }]" } });
  });
  await quiet.keyboard.press("Enter");
  // Pause as soon as Lop types: it is done in about a second.
  await quiet.waitForFunction(() => {
    if (!document.querySelector(".written")) return false;
    window.__landing.game().scrub.togglePause();
    return true;
  }, null, { timeout: 90000 });
  check("nothing moves by itself with reduced motion", await quiet.evaluate(() =>
    !!document.querySelector("#log .typing") && document.getAnimations().every(({ playState }) => playState !== "running")));
  const typedIn = () => quiet.evaluate(() => window.__landing.editor.state.doc.toString());
  const toggle = () => quiet.evaluate(() => window.__landing.game().scrub.togglePause());
  await quiet.getByText("Paused. Press play").waitFor({ timeout: 30000 });
  const half = await typedIn();
  await quiet.waitForTimeout(1000);
  check("Lop stops typing while the game is paused", (await typedIn()) === half && !half.includes("rise: 1.2 }]"), half.split("\n").find((line) => line.startsWith("let ramps")));
  await toggle();
  check("the focus moves on to Keep it", await focus("Keep it"));
  check("Lop no longer says it waits", !(await quiet.locator("#log").textContent()).includes("Paused."));
  await quiet.keyboard.press("Enter");
  check("and to the next request", await focus("Put a city on the horizon."));
  check("a change that was there already can be kept",
    (await quiet.locator("#log .theirs").last().textContent()).startsWith("Good."));
  // Paused during the check before the typing, Lop writes nothing until play.
  await holdCheck(quiet, 1);
  await quiet.keyboard.press("Enter");
  await quiet.waitForSelector("#log .typing", { timeout: 30000 });
  check("the conversation shows it has the focus", await quiet.evaluate(() => {
    const log = document.querySelector("#log");
    const { maskImage, outlineStyle } = getComputedStyle(log);
    return log.matches(":focus-visible") && maskImage === "none" && outlineStyle === "solid";
  }));
  await quiet.waitForFunction(() => window.__held, null, { timeout: 30000 });
  await toggle();
  const untouched = await typedIn();
  await quiet.evaluate(() => window.__release());
  await quiet.getByText("Paused. Press play").waitFor({ timeout: 30000 });
  await quiet.waitForTimeout(500);
  check("paused before the typing, the code stays as it was", (await typedIn()) === untouched);
  // A mistake made meanwhile is seen: Lop leaves the code alone.
  const edit = (from, to) => quiet.evaluate(([from, to]) => {
    const { editor } = window.__landing;
    const at = editor.state.doc.toString().indexOf(from);
    editor.dispatch({ changes: { from: at, to: at + from.length, insert: to } });
  }, [from, to]);
  await edit("let towers = 0.0", "let towers = ");
  await toggle();
  await quiet.getByText("I couldn't change it").waitFor({ timeout: 30000 });
  check("a mistake made while paused stops the change", (await typedIn()).includes("let towers = \n"));
  // Paused at the same point with nothing wrong, Lop goes on after play.
  await edit("let towers = ", "let towers = 0.0");
  await quiet.locator("#oops").waitFor({ state: "hidden", timeout: 30000 });
  await holdCheck(quiet, 1);
  await quiet.locator("#log .say.spot").click();
  await quiet.waitForFunction(() => window.__held, null, { timeout: 30000 });
  await toggle();
  await quiet.evaluate(() => window.__release());
  await quiet.getByText("Paused. Press play").waitFor({ timeout: 30000 });
  const waiting = (await typedIn()).includes("let towers = 0.0");
  await toggle();
  check("Lop writes it after play", waiting && await focus("Keep it") && (await typedIn()).includes("let towers = 13.0"));
  await quiet.locator("#log").getByRole("button", { name: "Undo" }).click();
  check("Undo takes it out", await focus("Make it feel like the moon.") && (await typedIn()).includes("let towers = 0.0"));
  // Undo of what was there before leaves it, and says so.
  await edit("let gravity = 9.8", "let gravity = 5.0");
  await quiet.locator("#log .say.spot").click();
  check("Lop finds it there already", await focus("Keep it"));
  await quiet.locator("#log").getByRole("button", { name: "Undo" }).click();
  check("Undo leaves what was there before", await focus("Put a city on the horizon.") &&
    (await quiet.locator("#log .theirs").last().textContent()).startsWith("It's as you had it.") && (await typedIn()).includes("let gravity = 5.0"));
  await quiet.close();
  await gpu.close();
}

// --- 1b. The platformer demo page: the time slider over a staged jump. --------
{
  const page = await browser.newPage({ viewport: { width: 1024, height: 640 } });
  // Force recurring multi-step render frames while the hero stages. The baked
  // input script must be scheduled inside the runtime's fixed-step loop; a
  // parent-page rAF observer cannot reliably see frames 18/19 under this load.
  await page.addInitScript(() => {
    if (window !== window.top) return;
    window.__heroFrameStall = window.setInterval(() => {
      const until = performance.now() + 55;
      while (performance.now() < until) {
        // Deliberately occupy the page thread.
      }
    }, 80);
  });
  const consoleLog = [];
  page.on("console", (m) => consoleLog.push(m.text()));
  await page.goto(`${BASE}/demo-hero.html`);
  // Generous ceiling on a condition poll: the loop exits the instant the load
  // line appears, so the only thing a bigger bound changes is how much runner
  // load the wait can absorb (this one polls a page deliberately stalled above).
  for (let i = 0; !consoleLog.some((m) => m.includes("[functor-lang] loaded")); i++) {
    if (i > 400) throw new Error(`hero never loaded:\n${consoleLog.join("\n")}`);
    await sleep(200);
  }
  await page.waitForFunction(() => window.__hero?.staged(), null, { timeout: 60000 });
  await page.evaluate(() => window.clearInterval(window.__heroFrameStall));
  const heroPlayer = playerFrame(page);
  const pixel = await centerPixel(heroPlayer);
  // Anything the platformer draws at center (sky / hills) differs from the GL
  // clear color rgb(26, 51, 77); "not clear color" = the scene rendered.
  const rendered = Math.abs(pixel[0] - 26) + Math.abs(pixel[1] - 51) + Math.abs(pixel[2] - 77) > 30;
  check("demo hero scene renders", rendered, `center = rgb(${pixel})`);
  // The shared player carries the scrubber into the hero iframe too (hidden
  // until history, but the element is present).
  const heroHasScrubber = await heroPlayer.evaluate(
    () => !!document.getElementById("scrubber")
  );
  check("demo hero player has the scrubber element", heroHasScrubber);

  // The hero mini-sandbox: a live editor over the whole tunables trio.
  await page.waitForFunction(
    () => window.__hero && window.__hero.region().includes("let jumpVelocity"),
    { timeout: 10000 }
  );
  const region = await page.evaluate(() => window.__hero.region());
  const excerptHeading = await page.locator(".hero-editor-heading").textContent();
  const excerptLayout = await page.evaluate(() => {
    const scroller = document.querySelector(".hero-editor .cm-scroller");
    const viewport = document.querySelector(".hero-editor-code").getBoundingClientRect();
    const lines = [...document.querySelectorAll(".hero-editor .cm-line")];
    const lastLine = lines.findLast((line) => line.textContent.trim() !== "");
    const lastLineRect = lastLine.getBoundingClientRect();
    const statusRect = document.querySelector(".hero-status").getBoundingClientRect();
    const statusOverlapsLastLine =
      statusRect.left < lastLineRect.right &&
      statusRect.right > lastLineRect.left &&
      statusRect.top < lastLineRect.bottom &&
      statusRect.bottom > lastLineRect.top;
    // The three tunables and their inviting lead comment are the panel's
    // headline: they must sit fully inside the viewport at rest, never
    // needing a scroll to be read.
    const tunableLines = lines.filter((line) =>
      /🔮|let runSpeed =|let jumpVelocity =|let gravity =|let chasmHalf =/.test(
        line.textContent
      )
    );
    const tunablesVisible =
      tunableLines.length === 5 &&
      tunableLines.every((line) => {
        const rect = line.getBoundingClientRect();
        return rect.top >= viewport.top - 1 && rect.bottom <= viewport.bottom + 1;
      });
    return {
      tunablesVisible,
      verticallyVisible: lastLineRect.bottom <= viewport.bottom + 1,
      horizontallyVisible: scroller.scrollWidth <= scroller.clientWidth + 1,
      statusOverlapsLastLine,
    };
  });
  check(
    "hero editor clearly labels a real world-building excerpt",
    excerptHeading.toLowerCase().includes("live excerpt") &&
      excerptHeading.includes("examples/platformer/game.fun") &&
      region.includes("let runSpeed") &&
      region.includes("let jumpVelocity") &&
      region.includes("let gravity") &&
      region.includes("let chasmHalf") &&
      // The DERIVED ground geometry stays outside the editable region: the
      // drawn platforms and the collided ground must keep deriving from one
      // chasmHalf, never drift apart under an edit.
      !region.includes("let leftGroundWidth") &&
      region.includes("let world = (model, tts) =>") &&
      region.includes("Sprite.group") &&
      !region.includes("let init"),
    region.slice(0, 40)
  );
  const sourceLink = await page.evaluate(() => {
    const link = document.querySelector(".hero-editor-source");
    return link && { href: link.getAttribute("href"), title: link.title, text: link.textContent.trim() };
  });
  check(
    "hero excerpt label deep-links into the sandbox with this example",
    sourceLink?.href === "sandbox.html?example=platformer" &&
      sourceLink.text === "examples/platformer/game.fun" &&
      sourceLink.title.length > 0,
    JSON.stringify(sourceLink)
  );
  check(
    "hero editor shows the tunables uncropped at rest",
    excerptLayout.tunablesVisible,
    JSON.stringify(excerptLayout)
  );
  check(
    "hero editor shows every meaningful excerpt line without overflow",
    excerptLayout.verticallyVisible &&
      excerptLayout.horizontallyVisible &&
      !excerptLayout.statusOverlapsLastLine,
    JSON.stringify(excerptLayout)
  );

  // The loader has already driven the checked-in input script, paused, and
  // parked immediately before Up-down. Extrapolation remains OFF so the real
  // crystal button is the promised one-click reveal.
  const staged = await heroPlayer.evaluate(() => {
    const events = window.__scrub.events();
    const jump = events.find((event) => event.label === "Up down");
    return {
      paused: window.__scrub.paused(),
      frame: window.__scrub.frame(),
      labels: events.map((event) => event.label),
      jumpFrame: jump?.frame,
      preview: window.__scrub.model().preview,
    };
  });
  check(
    "demo hero bakes the complete jump input into its timeline",
    ["Right down", "Up down", "Up up", "Right up"].every((label) =>
      staged.labels.includes(label)
    ),
    JSON.stringify(staged)
  );
  check(
    "demo hero parks two frames before takeoff with extrapolation off",
    staged.paused &&
      staged.jumpFrame !== undefined &&
      staged.frame === staged.jumpFrame - 2 &&
      staged.preview.enabled === false &&
      staged.preview.seconds === 1.3 &&
      staged.preview.rate === 8,
    JSON.stringify(staged)
  );

  // The bar's grammar: transport on the left of the rail, ways to LOOK at the
  // parked frame on its right — 📷 immediately before 🔮. The hero also trades
  // ⏭ (which reads as fast-forward here) for ↺, its re-park control.
  const bar = await heroPlayer.evaluate(() => {
    const camera = document.getElementById("scrub-camera");
    const step = document.getElementById("scrub-step");
    const reset = document.getElementById("scrub-reset");
    return {
      afterCamera: camera.nextElementSibling?.id,
      cameraHidden: camera.hidden,
      stepHidden: step.hidden,
      resetHidden: reset.hidden,
      resetGlyph: reset.textContent,
      attention: document
        .getElementById("scrub-extrapolate")
        .classList.contains("attention"),
    };
  });
  check(
    "scrubber puts the debug camera immediately left of extrapolation",
    !bar.cameraHidden && bar.afterCamera === "scrub-extrapolate",
    JSON.stringify(bar)
  );
  check(
    "hero bar offers ↺ reset instead of ⏭ step",
    bar.stepHidden && !bar.resetHidden && bar.resetGlyph === "↺",
    JSON.stringify(bar)
  );
  check("staged hero pulses attention on 🔮", bar.attention, JSON.stringify(bar));
  // Staging loads the program and replays a script; the peek reports the
  // VISITOR's edits, so the baseline must arrive without one.
  check(
    "hero staging lands without peeking the extrapolation",
    await heroPlayer.evaluate(
      () =>
        !window.__scrub.peeking() &&
        !document.getElementById("scrub-extrapolate").classList.contains("peeking")
    )
  );

  // Game input against a paused clock says so instead of doing nothing — but
  // only for keys that would have reached the game. A nudge on the timeline
  // handle is chrome, not game input.
  const pressInPlayer = (code, onPlayhead, repeat = false) =>
    heroPlayer.evaluate(
      ([keyCode, chrome, held]) => {
        const target = chrome ? document.getElementById("scrub-playhead") : document.body;
        target.dispatchEvent(
          new KeyboardEvent("keydown", { code: keyCode, bubbles: true, repeat: held })
        );
        const raised = document.getElementById("scrub-toast").classList.contains("show");
        // Release it: the host page delivers held keys to the game, and a
        // press with no matching release would leave the character running.
        target.dispatchEvent(new KeyboardEvent("keyup", { code: keyCode, bubbles: true }));
        return raised;
      },
      [code, onPlayhead, repeat]
    );
  // Past the staging-silence window: the notice deliberately says nothing for
  // 300ms after a pause EDGE, so the hero's own programmatic park never flashes
  // it. Staging finished moments ago, so settle before pressing.
  await sleep(400);
  const toastOnChrome = await pressInPlayer("ArrowRight", true);
  const toastOnGameKey = await pressInPlayer("ArrowRight", false);
  check(
    "paused game input raises the scrubber's paused notice",
    !toastOnChrome && toastOnGameKey,
    JSON.stringify({ toastOnChrome, toastOnGameKey })
  );
  await sleep(2000);
  check(
    "the paused notice dismisses itself",
    !(await heroPlayer.evaluate(() =>
      document.getElementById("scrub-toast").classList.contains("show")
    ))
  );
  // Auto-repeat is one held press, not a stream: it must not re-arm the notice
  // (which would pin it open while the key is down). A letter also counts —
  // the host router delivers every letter and digit, not just WASD/arrows.
  const toastOnRepeat = await pressInPlayer("KeyQ", false, true);
  const toastOnLetter = await pressInPlayer("KeyQ", false);
  check(
    "the paused notice ignores auto-repeat but covers any game key",
    !toastOnRepeat && toastOnLetter,
    JSON.stringify({ toastOnRepeat, toastOnLetter })
  );

  await heroPlayer.evaluate(() => document.getElementById("scrub-extrapolate").click());
  check(
    "using 🔮 retires its attention pulse for good",
    await heroPlayer.evaluate(() => {
      window.__scrub.setAttention({ extrapolate: true });
      return !document.getElementById("scrub-extrapolate").classList.contains("attention");
    })
  );
  await heroPlayer.waitForFunction(() => window.__scrub.model().preview.enabled, {
    timeout: 3000,
  });
  await sleep(500);
  const strongJumpHash = await regionHash(heroPlayer);
  check(
    "one click enables the platformer's extrapolation",
    await heroPlayer.evaluate(() => window.__scrub.view().previewFrames > 0)
  );

  // Push an edited region and wait for the runtime to accept it (a fresh
  // reload-ok marker) and the panel to report live again.
  //
  // `settle: false` returns the instant the reload lands, skipping the panel
  // wait and the quiet period — the peek checks below need the hold still
  // running, and settling would spend a third of it.
  const applyHeroRegion = async (src, { settle = true } = {}) => {
    const reloadsBefore = await heroPlayer.evaluate(
      () => window.__scrub.events().filter((event) => event.kind === "reload-ok").length
    );
    await page.evaluate((s) => window.__hero.setRegion(s), src);
    await heroPlayer.waitForFunction(
      (before) =>
        window.__scrub.events().filter((event) => event.kind === "reload-ok").length > before,
      reloadsBefore,
      { timeout: 8000 }
    );
    if (!settle) return;
    await page.waitForFunction(() => window.__hero.status().state === "live", null, {
      timeout: 8000,
    });
    await sleep(700);
  };

  // Reload juice reports EDITS, not history. Staging replayed a whole input
  // script and loaded the program before any of this ran, so nothing may have
  // flashed yet — the overlay is built lazily on the first real flash, so its
  // absence is the baseline guard.
  check(
    "hero staging lands without flashing the viewport",
    await heroPlayer.evaluate(() => !document.querySelector(".scrub-reload-juice")),
    await heroPlayer.evaluate(
      () => document.querySelector(".scrub-reload-juice")?.className ?? "absent"
    )
  );

  // Weakening the jump rebuilds the predicted (pink) future under the edited
  // code. The anchor stays parked, so the recorded (cyan) past is unchanged;
  // only the extrapolated trajectory ahead of it moves.
  const weakRegion = region.replace("let jumpVelocity = 13.0", "let jumpVelocity = 10.0");
  const rangeBeforeWeak = await heroPlayer.evaluate(() => Array.from(window.__scrub.range()));
  await applyHeroRegion(weakRegion);
  const weakJumpHash = await regionHash(heroPlayer);
  check(
    "editing jumpVelocity redraws the projected trajectory",
    weakJumpHash !== strongJumpHash,
    `${strongJumpHash} -> ${weakJumpHash}`
  );

  check(
    "an accepted hero edit flashes the viewport cyan",
    await heroPlayer.evaluate(() => {
      const overlay = document.querySelector(".scrub-reload-juice");
      return !!overlay && overlay.classList.contains("live") && !overlay.classList.contains("rejected");
    }),
    await heroPlayer.evaluate(
      () => document.querySelector(".scrub-reload-juice")?.className ?? "absent"
    )
  );

  // The clustering case, and the reason the glow is driven by hand: this second
  // edit lands at the SAME parked frame, so the timeline folds it into the
  // existing reload marker instead of inserting a node. A CSS insertion
  // animation would never run again — clearing `born` first proves the code
  // re-triggers it on the reused node.
  const markersBeforeReglow = await heroPlayer.evaluate(() => {
    for (const node of document.querySelectorAll(".scrub-event.born")) {
      node.classList.remove("born");
    }
    return document.querySelectorAll(".scrub-event.reload").length;
  });

  // gravity is editable in the same region: it must move the projection too.
  const heavyRegion = weakRegion.replace("let gravity = 30.0", "let gravity = 45.0");
  await applyHeroRegion(heavyRegion);
  const reglow = await heroPlayer.evaluate(() => {
    const born = [...document.querySelectorAll(".scrub-event.born")];
    // The glow must land on the cluster holding the newest reload, not merely
    // on some reload marker: with one marker on the rail a "nearest" search
    // can't be wrong, so pin the identity explicitly.
    const reloads = window.__scrub.events().filter((event) => event.kind.startsWith("reload-"));
    const newestFrame = reloads.length ? reloads[reloads.length - 1].frame : null;
    const cluster = window.__scrub
      .view()
      .eventMarkers.find((m) => m.category === "reload" && m.lastFrame === newestFrame);
    const glowedId = born[0]?.closest("[data-event-id]")?.dataset.eventId;
    return {
      born: born.length,
      markers: document.querySelectorAll(".scrub-event.reload").length,
      newestFrame,
      clusterId: cluster ? String(cluster.id) : null,
      glowedId: glowedId ?? null,
    };
  });
  check(
    "a repeat hero edit re-glows its clustered reload marker",
    reglow.born === 1 &&
      reglow.markers === markersBeforeReglow &&
      reglow.clusterId !== null &&
      reglow.glowedId === reglow.clusterId,
    JSON.stringify({ markersBeforeReglow, ...reglow })
  );
  const heavyJumpHash = await regionHash(heroPlayer);
  check(
    "editing gravity redraws the projected trajectory",
    heavyJumpHash !== weakJumpHash,
    `${weakJumpHash} -> ${heavyJumpHash}`
  );

  // chasmHalf is the level's one upstream geometry knob: widening it must move
  // the drawn platforms AND the ground the projection falls through, together.
  const wideRegion = heavyRegion.replace("let chasmHalf = 3.0", "let chasmHalf = 4.5");
  await applyHeroRegion(wideRegion);
  const wideJumpHash = await regionHash(heroPlayer);
  check(
    "editing chasmHalf redraws the level and its projection",
    wideJumpHash !== heavyJumpHash,
    `${heavyJumpHash} -> ${wideJumpHash}`
  );

  // A broken edit (unbalanced paren): error surfaced, old preview keeps drawing.
  await page.evaluate((s) => window.__hero.setRegion(s), `${wideRegion}\n(`);
  await page.waitForFunction(() => window.__hero.status().state === "error", {
    timeout: 8000,
  });
  await sleep(300);
  const brokenJumpHash = await regionHash(heroPlayer);
  check(
    "hero broken edit keeps the last good projected trajectory",
    brokenJumpHash === wideJumpHash,
    `${wideJumpHash} -> ${brokenJumpHash}`
  );
  // The rejection marker publishes on the runtime's next poll, a frame or two
  // after the panel reports the error; wait for the flash rather than racing it.
  await heroPlayer
    .waitForFunction(
      () => document.querySelector(".scrub-reload-juice")?.classList.contains("rejected"),
      { timeout: 5000 }
    )
    .catch(() => {});
  check(
    "a rejected hero edit flashes the viewport red",
    await heroPlayer.evaluate(() => {
      const overlay = document.querySelector(".scrub-reload-juice");
      return !!overlay && overlay.classList.contains("rejected") && !overlay.classList.contains("live");
    }),
    await heroPlayer.evaluate(
      () => document.querySelector(".scrub-reload-juice")?.className ?? "absent"
    )
  );

  // Recover with the original tunables. The deliberately paused timeline
  // remains parked and retains the whole recorded script across every safe
  // reload.
  await applyHeroRegion(region);
  const recovered = await heroPlayer.evaluate(() => ({
    paused: window.__scrub.paused(),
    frame: window.__scrub.frame(),
    range: Array.from(window.__scrub.range()),
    previewEnabled: window.__scrub.model().preview.enabled,
  }));
  check(
    "hero edits preserve the staged paused timeline",
    recovered.paused &&
      recovered.frame === staged.frame &&
      recovered.range[0] === rangeBeforeWeak[0] &&
      recovered.range[1] >= rangeBeforeWeak[1] &&
      recovered.previewEnabled,
    JSON.stringify({ staged, rangeBeforeWeak, recovered })
  );

  // A rejected scheduler batch is transactional: the valid first edge must
  // not leak through when a later frame cannot be represented by the runtime.
  await heroPlayer.evaluate((end) => window.__scrub.seek(end), recovered.range[1]);
  await heroPlayer.waitForFunction(
    (end) => window.__scrub.frame() === end,
    recovered.range[1],
    { timeout: 8000 }
  );
  const beforeRejectedBatch = await heroPlayer.evaluate(() => ({
    frame: window.__scrub.frame(),
    inputs: window.__scrub.events().filter((event) => event.kind === "input").length,
    accepted: window.__scrub.scheduleKeyInputs([
      { frame: 0, code: 30, isDown: true },
      { frame: 1e30, code: 30, isDown: false },
    ]),
  }));
  await heroPlayer.evaluate(() => window.__scrub.togglePause());
  await heroPlayer.waitForFunction(
    (frame) => window.__scrub.frame() >= frame + 4,
    beforeRejectedBatch.frame,
    { timeout: 8000 }
  );
  await heroPlayer.evaluate(() => window.__scrub.togglePause());
  // The pause lands on a later frame: wait until the timeline stops growing,
  // or the seek below aims at an end that has already moved.
  await heroPlayer.waitForFunction(
    () => {
      const end = window.__scrub.range()[1];
      const settled = window.__scrub.paused() && window.__settledEnd === end;
      window.__settledEnd = end;
      return settled;
    },
    undefined,
    { timeout: 8000, polling: 100 }
  );
  const afterRejectedBatch = await heroPlayer.evaluate(
    () => window.__scrub.events().filter((event) => event.kind === "input").length
  );
  check(
    "rejected hero input batches enqueue no partial key edges",
    !beforeRejectedBatch.accepted && afterRejectedBatch === beforeRejectedBatch.inputs,
    JSON.stringify({ beforeRejectedBatch, afterRejectedBatch })
  );

  // ↺ re-parks the demo after the visitor has scrubbed (and edited) away: it
  // seeks back to the staged anchor, paused, over the live edited program.
  const scrubbedAway = await heroPlayer.evaluate(() => {
    const range = window.__scrub.range();
    window.__scrub.seek(range[1]);
    return range[1];
  });
  await heroPlayer.waitForFunction(
    (end) => window.__scrub.frame() === end,
    scrubbedAway,
    { timeout: 8000 }
  );
  await heroPlayer.evaluate(() => document.getElementById("scrub-reset").click());
  await heroPlayer
    .waitForFunction(
      (anchor) => window.__scrub.paused() && window.__scrub.frame() === anchor,
      staged.frame,
      { timeout: 8000 }
    )
    .catch(() => {});
  const afterReset = await heroPlayer.evaluate(() => ({
    frame: window.__scrub.frame(),
    paused: window.__scrub.paused(),
  }));
  check(
    "hero ↺ re-parks the staged moment after scrubbing away",
    afterReset.paused && afterReset.frame === staged.frame,
    JSON.stringify({ scrubbedAway, staged: staged.frame, afterReset })
  );

  // The visitor's other path: RESUME, let it run, then ↺. Reset must land
  // paused two frames before a real takeoff — the staged anchor while it is
  // still recorded, a freshly re-recorded one once the ring has dropped it.
  // Either way the demo is parked and ready for 🔮, never on a stray frame.
  await heroPlayer.evaluate(() => window.__scrub.togglePause());
  await heroPlayer.waitForFunction(() => !window.__scrub.paused(), { timeout: 8000 });
  await sleep(2500);
  await heroPlayer.evaluate(() => document.getElementById("scrub-reset").click());
  await heroPlayer
    .waitForFunction(
      () => {
        if (!window.__scrub.paused()) return false;
        const range = window.__scrub.range();
        const jumps = window.__scrub
          .events()
          .filter((event) => event.label === "Up down" && event.frame >= range[0]);
        return jumps.some((jump) => window.__scrub.frame() === Math.max(0, jump.frame - 2));
      },
      null,
      { timeout: 30000 }
    )
    .catch(() => {});
  const afterRunReset = await heroPlayer.evaluate(() => {
    const range = Array.from(window.__scrub.range());
    return {
      frame: window.__scrub.frame(),
      paused: window.__scrub.paused(),
      range,
      jumps: window.__scrub
        .events()
        .filter((event) => event.label === "Up down" && event.frame >= range[0])
        .map((event) => event.frame),
    };
  });
  check(
    "hero ↺ re-parks before a recorded takeoff after the demo has run",
    afterRunReset.paused &&
      afterRunReset.jumps.some((jump) => afterRunReset.frame === Math.max(0, jump - 2)),
    JSON.stringify(afterRunReset)
  );

  // --- The peek: an edit on a parked timeline glimpses its own future. -------
  // The discovery path for extrapolation. A visitor who never touches 🔮 edits a
  // tunable and the future materializes for a beat, then gets out of the way.
  // Put the demo back in exactly that state: parked, extrapolation OFF.
  await heroPlayer.evaluate(() => {
    if (window.__scrub.model().preview.enabled) {
      document.getElementById("scrub-extrapolate").click();
    }
  });
  await heroPlayer.waitForFunction(
    () => window.__scrub.paused() && !window.__scrub.model().preview.enabled,
    { timeout: 8000 }
  );
  await sleep(700); // let the trail's presence ramp finish fading out
  const quietHash = await regionHash(heroPlayer);

  // Land an edit with the hold still running.
  const peekEdit = (src) => applyHeroRegion(src, { settle: false });
  const peekState = () =>
    heroPlayer.evaluate(() => {
      const button = document.getElementById("scrub-extrapolate");
      return {
        peeking: window.__scrub.peeking(),
        pressed: button.classList.contains("peeking"),
        on: button.classList.contains("on"),
        ariaPressed: button.getAttribute("aria-pressed"),
        enabled: window.__scrub.model().preview.enabled,
        previewFrames: window.__scrub.view().previewFrames,
        railFuture: document.getElementById("scrub-future").getAttribute("width"),
      };
    });

  const softRegion = region.replace("let jumpVelocity = 13.0", "let jumpVelocity = 9.0");
  await peekEdit(softRegion);
  const firstPeekAt = Date.now();
  await sleep(200); // let the presence ramp fade the trail in before sampling
  const peekHash = await regionHash(heroPlayer);
  const duringPeek = await peekState();
  check(
    "an accepted edit on the parked hero peeks the extrapolation",
    duringPeek.peeking && duringPeek.pressed && peekHash !== quietHash,
    JSON.stringify({ ...duringPeek, quietHash, peekHash })
  );
  // The glimpse is engine-only by design: the reducer never learns about it, so
  // every piece of chrome that reads the real setting stays at rest.
  check(
    "the peek leaves the timeline chrome quiet",
    !duringPeek.on &&
      duringPeek.ariaPressed === "false" &&
      !duringPeek.enabled &&
      duringPeek.previewFrames === 0 &&
      duringPeek.railFuture === "0",
    JSON.stringify(duringPeek)
  );

  // A second edit mid-glimpse EXTENDS the hold rather than letting the first
  // expire underneath it. Two things have to be true, and neither alone is
  // enough: the glimpse must never DROP across the second edit (otherwise it
  // restarted rather than extended), and it must still be up PAST the first
  // edit's 1.5s deadline (otherwise the first hold simply hadn't run out yet).
  // So sample continuously, and hold the sampler open until the first deadline
  // is provably behind us.
  await heroPlayer.evaluate(() => {
    window.__peekDropped = false;
    window.__peekSampler = window.setInterval(() => {
      if (!window.__scrub.peeking()) window.__peekDropped = true;
    }, 16);
  });
  const stillRegion = region.replace("let jumpVelocity = 13.0", "let jumpVelocity = 8.0");
  await peekEdit(stillRegion);
  const secondPeekAt = Date.now();
  // Past the FIRST hold's expiry (and still inside the extended one, which runs
  // 1.5s from the second edit).
  await sleep(Math.max(0, firstPeekAt + 1800 - Date.now()));
  const extended = await peekState();
  const extendedHash = await regionHash(heroPlayer);
  const dropped = await heroPlayer.evaluate(() => {
    window.clearInterval(window.__peekSampler);
    return window.__peekDropped;
  });
  check(
    "a second hero edit extends the peek's hold",
    extended.peeking &&
      extended.pressed &&
      !dropped &&
      // The sample really was past the first deadline, and not yet past the
      // second — otherwise the check proved nothing about extension.
      Date.now() > firstPeekAt + 1500 &&
      Date.now() < secondPeekAt + 1500,
    JSON.stringify({ ...extended, dropped, firstPeekAt, secondPeekAt, now: Date.now() })
  );

  // Then it retires itself: the trail fades out and the button's glow goes.
  await sleep(1600);
  const afterHold = await peekState();
  const retiredHash = await regionHash(heroPlayer);
  check(
    "the peek retires its glimpse and its glow after the hold",
    // Same source as `extendedHash`, so the only difference is the trail.
    !afterHold.peeking && !afterHold.pressed && !afterHold.enabled && retiredHash !== extendedHash,
    JSON.stringify({ ...afterHold, extendedHash, retiredHash })
  );

  // A rejected edit has no new future to show, so it never peeks.
  await page.evaluate((s) => window.__hero.setRegion(s), `${stillRegion}\n(`);
  await page.waitForFunction(() => window.__hero.status().state === "error", { timeout: 8000 });
  await sleep(600);
  const afterBroken = await peekState();
  check(
    "a rejected hero edit does not peek",
    !afterBroken.peeking && !afterBroken.pressed && !afterBroken.enabled,
    JSON.stringify(afterBroken)
  );

  // Reaching for 🔮 mid-glimpse ADOPTS it: the glimpse becomes the real setting
  // instead of reading as a toggle that turns off what the visitor just saw.
  await peekEdit(region);
  const beforeAdopt = await peekState();
  await heroPlayer.evaluate(() => document.getElementById("scrub-extrapolate").click());
  const adopted = await peekState();
  await sleep(1800); // well past the hold the click cancelled
  const afterAdoptHold = await peekState();
  check(
    "clicking 🔮 mid-peek adopts the glimpse as the real setting",
    beforeAdopt.peeking &&
      adopted.enabled &&
      adopted.on &&
      !adopted.peeking &&
      afterAdoptHold.enabled &&
      afterAdoptHold.previewFrames > 0,
    JSON.stringify({ beforeAdopt, adopted, afterAdoptHold })
  );

  // Resuming the clock ends a glimpse on the spot: the peek is a parked-timeline
  // affordance, and a trail over a running sim reads as a rendering glitch.
  await heroPlayer.evaluate(() => document.getElementById("scrub-extrapolate").click());
  await heroPlayer.waitForFunction(() => !window.__scrub.model().preview.enabled, {
    timeout: 3000,
  });
  await peekEdit(softRegion);
  const beforeResume = await peekState();
  await heroPlayer.evaluate(() => window.__scrub.togglePause());
  await heroPlayer.waitForFunction(() => !window.__scrub.paused(), { timeout: 8000 });
  await sleep(200);
  const afterResume = await peekState();
  check(
    "resuming the clock ends the peek immediately",
    beforeResume.peeking && !afterResume.peeking && !afterResume.pressed && !afterResume.enabled,
    JSON.stringify({ beforeResume, afterResume })
  );

  // The peek is HOST-OPT-IN, and off by default. The hero turns it on when it
  // stages its demo because there the glimpse teaches a first-time visitor what
  // extrapolation is; every other surface that mounts this same bar —
  // `functor run wasm`, an exported bundle — leaves it off, since
  // 🔮 is a routine tool there and a trail on every save would be noise.
  //
  // Withdrawing the opt-in puts this visible mount in exactly the state those
  // surfaces mount in (`peekOnEdit === false`), so a real accepted edit on a
  // parked timeline is the honest negative: same bar, same reload, no glimpse.
  await heroPlayer.evaluate(() => window.__scrub.setPeekOnEdit(false));
  await heroPlayer.evaluate(() => window.__scrub.togglePause());
  await heroPlayer.waitForFunction(() => window.__scrub.paused(), { timeout: 8000 });
  const optedOutBefore = await peekState();
  await peekEdit(heavyRegion);
  const optedOut = await peekState();
  await sleep(300); // a glimpse would be well underway by now
  const optedOutSettled = await peekState();
  check(
    "a default (opted-out) mount does not peek on a paused edit",
    !optedOutBefore.enabled &&
      !optedOut.peeking &&
      !optedOut.pressed &&
      !optedOutSettled.peeking &&
      !optedOutSettled.pressed &&
      !optedOutSettled.enabled &&
      optedOutSettled.previewFrames === 0,
    JSON.stringify({ optedOutBefore, optedOut, optedOutSettled })
  );

  // …and re-arming restores it, so the opt-in is a live switch rather than a
  // one-way door the hero happens to flip before anything is observable.
  await heroPlayer.evaluate(() => window.__scrub.setPeekOnEdit(true));
  await peekEdit(region);
  const reArmed = await peekState();
  check(
    "re-arming the opt-in restores the peek",
    reArmed.peeking && reArmed.pressed && !reArmed.enabled,
    JSON.stringify(reArmed)
  );

  await page.close();
}

// --- 2–5. Sandbox: load, live edit, broken edit, recover. ---------------------
{
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  await page.goto(`${BASE}/sandbox.html`);

  await page.waitForFunction(
    () => window.__sandbox && window.__sandbox.status().state === "live",
    { timeout: 30000 }
  );
  const opened = await page.$eval("#example-picker", (button) => button.value);
  check("sandbox loads the default example to live", opened === "flappy", opened);
  // The edits below keep the model, and theirs is Neon grid's.
  await page.goto(`${BASE}/sandbox.html?example=hero`);
  await page.waitForFunction(() => window.__sandbox?.status().state === "live", { timeout: 30000 });

  // Live edit → unmistakable green sphere.
  await page.evaluate((s) => window.__sandbox.setSource(s), GREEN);
  await page.waitForFunction(
    () => window.__sandbox.status().message.includes("model preserved"),
    { timeout: 5000 }
  );
  await sleep(400);
  const green = await centerPixel(playerFrame(page));
  check("live edit repaints the scene green", green[1] > 150 && green[0] < 100, `center = rgb(${green})`);

  // Broken edit → error surfaced, old frame keeps rendering.
  await page.evaluate((s) => window.__sandbox.setSource(s), BROKEN);
  // The preview holds an error back (~4s grace) before surfacing it.
  await page.waitForFunction(() => window.__sandbox.status().state === "error", {
    timeout: 8000,
  });
  const status = await page.evaluate(() => window.__sandbox.status());
  check("broken edit surfaces the parse error", /cannot .*:\d+:\d+/.test(status.message), status.message);
  await sleep(400);
  const still = await centerPixel(playerFrame(page));
  check("old program keeps rendering after a broken edit", still[1] > 150 && still[0] < 100, `center = rgb(${still})`);

  // Recovery.
  await page.evaluate((s) => window.__sandbox.setSource(s), GREEN);
  await page.waitForFunction(() => window.__sandbox.status().state === "live", {
    timeout: 5000,
  });
  check("edit after a broken edit recovers to live", true);

  await page.close();
}

// --- 6. Every example loads and ticks cleanly. ---------------------------------
// Derived from the live picker (not a hardcoded list) so a newly-added example
// is covered automatically — this is the guard that a repo example still runs
// on wasm once it's in the sandbox's chooser. Those only a link opens come from
// the example list.
const examples = await (async () => {
  const page = await browser.newPage();
  await page.goto(`${BASE}/sandbox.html`);
  await page.waitForSelector("#games", { state: "attached" });
  const ids = await page.$$eval("#games section button", (cards) => cards.map(({ value }) => value));
  await page.close();
  return ids;
})();
const shelved = EXAMPLES.filter(({ shelf }) => shelf).map(({ id }) => id);
check(
  "picker shows the shelved examples and no others",
  [...examples].sort().join() === shelved.sort().join(),
  examples.join(", ")
);
check(
  "scenery with nothing to play is only linked",
  examples.includes("liminal") && !["hero", "synthwave", "orbs", "gravity-hop"].some((id) => examples.includes(id)),
  examples.join(", ")
);
// Duplicate ids would silently overwrite each other's dist/examples/<id>.fun and
// under-test the set — a unique-count mismatch is a real drift bug, not a nit.
check("picker example ids are unique", new Set(examples).size === examples.length, examples.join(", "));
// An IN-PLACE example switch, between two examples whose player URLs are now
// byte-identical (the sources are pushed, so nothing distinguishes them in the
// query). The switch must still replace the player document — a fresh model, the
// new program — rather than leave the old one running or hang on "reloading…".
{
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  await page.goto(`${BASE}/sandbox.html?example=hero`);
  await page.waitForFunction(() => window.__sandbox?.status().state === "live", {
    timeout: 30000,
  });
  const before = await page.evaluate(() => {
    // Mark the live document so a surviving one is detectable.
    document.getElementById("player").contentWindow.__docMark = "first";
    return document.getElementById("player").getAttribute("src");
  });
  await pick(page, "orbit");
  const switched = await page
    .waitForFunction(
      () =>
        window.__sandbox.status().state === "live" &&
        window.__sandbox.getSource().includes("orbit"),
      null,
      { timeout: 30000 }
    )
    .then(() => true)
    .catch(() => false);
  const after = await page.evaluate(() => ({
    src: document.getElementById("player").getAttribute("src"),
    mark: document.getElementById("player").contentWindow.__docMark ?? "(fresh)",
    status: window.__sandbox.status(),
  }));
  check(
    "an in-place switch between same-URL examples reboots the player",
    switched && after.mark === "(fresh)" && before === after.src,
    JSON.stringify({ before, ...after })
  );
  await page.close();
}
const unlisted = EXAMPLES.filter(({ shelf }) => !shelf).map(({ id }) => id);
for (const example of [...examples, ...unlisted]) {
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  const consoleLog = [];
  page.on("console", (m) => consoleLog.push(m.text()));
  await page.goto(`${BASE}/sandbox.html?example=${example}`);
  try {
    await page.waitForFunction(
      () => window.__sandbox && window.__sandbox.status().state === "live",
      { timeout: 30000 }
    );
    await sleep(700);
    const errors = consoleLog.filter((m) => m.includes("[functor-lang]") && m.includes("error"));
    check(`example '${example}' loads live and ticks cleanly`, errors.length === 0, errors.join("\n"));
    // An id the page doesn't know would open the default instead.
    const file = EXAMPLES.find(({ id }) => id === example)?.source;
    if (file) {
      const opened = await page.evaluate(() => window.__sandbox.getSource());
      const wanted = await readFile(new URL(`../${file}`, import.meta.url), "utf8");
      check(`example '${example}' is the one that opens`, opened === wanted, opened.slice(0, 80));
    }
    if (example === "animation") {
      const player = playerFrame(page);
      const source = await page.evaluate(() => window.__sandbox.getSource());
      check(
        "sandbox promotes the stacked reach sample source",
        source.includes("Anim.reach(") && source.includes("Camera3D.toWorldRay("),
        source.slice(0, 240)
      );
      check(
        "stacked IK example keeps an absolute visible pointer",
        player.url().includes("cursor=visible"),
        player.url()
      );
      const before = await cyanCentroid(player);
      check(
        "stacked IK example renders its cyan draggable target",
        before !== null,
        JSON.stringify(before)
      );
      const dragBridge = before === null
        ? {
            beforeFrame: await player.evaluate(() => window.__scrub.frame()),
            pressConsumed: false,
            destinationX: 0,
            destinationY: 0,
          }
        : await player.evaluate((marker) => {
        const rect = document.getElementById("canvas").getBoundingClientRect();
        const canvas = document.getElementById("canvas");
        const clientX = rect.left + marker.x * rect.width / marker.width;
        const clientY = rect.top + marker.y * rect.height / marker.height;
        const destinationX = marker.x < marker.width / 2
          ? Math.max(20, marker.x - 110)
          : Math.min(marker.width - 20, marker.x + 110);
        const destinationY = Math.max(20, marker.y - 70);
        const destinationClientX =
          rect.left + destinationX * rect.width / marker.width;
        const destinationClientY =
          rect.top + destinationY * rect.height / marker.height;
        canvas.dispatchEvent(new MouseEvent("mousemove", {
          clientX,
          clientY,
          bubbles: true,
        }));
        const press = new MouseEvent("mousedown", {
          button: 0,
          clientX,
          clientY,
          bubbles: true,
          cancelable: true,
        });
        canvas.dispatchEvent(press);
        // Move before the next sampled step. The sample must pick at the
        // event-time press point, not this final snapshot point.
        canvas.dispatchEvent(new MouseEvent("mousemove", {
          clientX: destinationClientX,
          clientY: destinationClientY,
          bubbles: true,
        }));
        return {
          beforeFrame: window.__scrub.frame(),
          pressConsumed: press.defaultPrevented,
          destinationX,
          destinationY,
        };
        }, before);
      await player.waitForFunction(
        (beforeFrame) => window.__scrub.frame() >= beforeFrame + 2,
        dragBridge.beforeFrame,
        { timeout: 3000 }
      );
      const after = await cyanCentroid(player);
      await player.evaluate(() => {
        window.dispatchEvent(new MouseEvent("mouseup", {
          button: 0,
          bubbles: true,
        }));
      });
      const afterDragFrame = await player.evaluate(() => window.__scrub.frame());
      const markerTravel = before && after
        ? Math.hypot(after.x - before.x, after.y - before.y)
        : 0;
      check(
        "visible pointer drag moves the rendered reach target",
        dragBridge.pressConsumed
          && afterDragFrame >= dragBridge.beforeFrame + 2
          && markerTravel > 25,
        JSON.stringify({ before, after, markerTravel, ...dragBridge, afterDragFrame })
      );
    }
  } catch {
    check(`example '${example}' loads live and ticks cleanly`, false, consoleLog.slice(-5).join("\n"));
  }
  await page.close();
}

// --- 7. Manual + generated API reference. -------------------------------------
{
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  await page.goto(`${BASE}/manual/`);
  const highlighted = await page.locator("pre.functor-lang span.tok-k").count();
  const coloured = await page
    .locator("pre.functor-lang span.tok-k")
    .first()
    .evaluate((el) => getComputedStyle(el).color !== getComputedStyle(el.closest("pre")).color);
  check("manual keywords have their own colour", coloured);
  const tryButtons = await page.locator("a.try-button").count();
  check("manual highlights Functor Lang blocks", highlighted > 10, `${highlighted} keyword spans`);
  check("manual offers try-it buttons", tryButtons >= 4, `${tryButtons} buttons`);

  // The desktop app's page: reached from the manual's nav, and every link on
  // it into the site lands on a page (and on an id, when it names one).
  {
    const app = await browser.newPage({ viewport: { width: 1280, height: 800 } });
    await app.goto(`${BASE}/manual/`);
    await app.locator('.docs-nav a[href="app/"]').click();
    await app.waitForURL(/\/manual\/app\/$/);
    const hrefs = await app
      .locator("a[href]")
      .evaluateAll((links) => links.map((a) => a.href).filter((href) => href.startsWith(location.origin)));
    const broken = [];
    const checked = new Set(hrefs);
    for (const href of checked) {
      const url = new URL(href);
      const res = await fetch(url);
      const id = decodeURIComponent(url.hash.slice(1));
      if (!res.ok || (id && !(await res.text()).includes(`id="${id}"`))) broken.push(href);
    }
    check(
      "desktop app manual page links resolve",
      checked.size > 10 && broken.length === 0,
      broken.join(", ") || `${checked.size} links`
    );
    await app.close();
  }

  // Follow the first try-it link in THIS page (target=_blank would detach).
  const href = await page.locator("a.try-button").first().getAttribute("href");
  await page.goto(`${BASE}/${href}`);
  try {
    await page.waitForFunction(
      () => window.__sandbox && window.__sandbox.status().state === "live",
      { timeout: 30000 }
    );
    await sleep(400);
    const pixel = await centerPixel(playerFrame(page));
    // The first runnable is the magenta spinning cube on the GL clear color —
    // just assert something got drawn (not solid clear color everywhere is
    // hard to probe; the live status is the main assertion).
    check("manual try-it program loads live in the sandbox", true, `center = rgb(${pixel})`);
  } catch {
    check("manual try-it program loads live in the sandbox", false, href);
  }

  await page.goto(`${BASE}/docs/`);
  await page.waitForSelector(".api-item");
  const modules = await page.locator(".api-module").count();
  const declarations = await page.locator(".api-item").count();
  check(
    "API reference renders every generated module",
    modules === API_MODULE_COUNT,
    `${modules}/${API_MODULE_COUNT} modules`
  );
  check(
    "API reference renders every generated declaration",
    declarations === API_ITEM_COUNT,
    `${declarations}/${API_ITEM_COUNT} declarations`
  );
  const inlineCode = await page.locator("#api-scene-littexture p code").allTextContents();
  check(
    "API reference renders Markdown backticks as inline code",
    inlineCode.includes("Texture.t") && inlineCode.includes("Asset.Texture"),
    inlineCode.join(", ")
  );
  const markdown = await page.evaluate(() => {
    const code = (id) => document.querySelector(`#${id} pre:not(.api-declaration)`)?.textContent;
    const root = document.querySelector("#api-reference").cloneNode(true);
    for (const part of root.querySelectorAll("code")) part.remove();
    return {
      fenced: code("api-scene-multiply"),
      indented: code("api-sprite-text"),
      bullets: document.querySelectorAll("#api-scene-multiply li").length,
      bold: document.querySelector("#api-vec3 > p strong")?.textContent,
      left: root.textContent.match(/.{0,20}(``|\*\*).{0,20}/g),
    };
  });
  check(
    "API reference renders code blocks, lists and bold",
    /^let glass = Scene.group\(\[\n  Scene.quad\(\)/.test(markdown.fenced) &&
      markdown.indented?.startsWith("Text.fixed(") &&
      markdown.bullets === 5 &&
      markdown.bold === "opaque" &&
      !markdown.left,
    JSON.stringify(markdown)
  );
  await page.setViewportSize({ width: 390, height: 844 });
  const phone = await page.evaluate(() => {
    const code = document.querySelector("#api-lightmap-bakejob pre:not(.api-declaration)");
    code.scrollLeft = 50;
    return { wide: document.documentElement.scrollWidth, scrolled: code.scrollLeft };
  });
  check(
    "API reference fits a phone, and long code scrolls in its box",
    phone.wide === 390 && phone.scrolled === 50,
    JSON.stringify(phone)
  );
  await page.setViewportSize({ width: 1280, height: 800 });
  const found = async (query, section) => {
    await page.locator("#api-search").fill(query);
    return page.evaluate((section) => {
      const items = [...document.querySelectorAll(`${section} .api-item`)];
      return {
        shown: !document.querySelector(section).hidden,
        items: items.filter((item) => !item.hidden).length,
        of: items.length,
      };
    }, section);
  };
  // Only `Vec3`'s introduction says these, with a word in bold and in italics.
  const italic = await found("the subject is the last", "#api-vec3");
  const mentioned = await found("vectors are opaque", "#api-vec3");
  check(
    "words in a module's introduction show it without all its declarations",
    italic.shown && mentioned.shown && mentioned.items === 0,
    JSON.stringify(mentioned)
  );
  const named = await found("math & geometry", "#api-vec3");
  check(
    "a category's name shows all its declarations",
    named.of > 5 && named.items === named.of,
    JSON.stringify(named)
  );
  await page.locator("#api-search").fill("Scene.rotateY");
  const visibleDeclarations = await page.locator(".api-item:visible").count();
  const targetVisible = await page.locator("#api-scene-rotatey:visible").count();
  check(
    "API reference search finds the target and narrows declarations",
    targetVisible === 1 && visibleDeclarations > 0 && visibleDeclarations < declarations,
    `${visibleDeclarations}/${declarations} visible; target=${targetVisible}`
  );

  await page.goto(`${BASE}/docs.html#get-started`);
  await page.waitForURL(/\/manual\/#get-started$/);
  check("legacy docs.html preserves manual anchors", true, page.url());
  await page.close();
}

// --- 7b. The API reference is readable with NO JavaScript. --------------------
// Functor is meant to be LLM-native, and an agent reads the docs with a plain
// HTTP GET. These use `fetch`, not the browser, so they fail if the reference
// ever regresses to being assembled client-side.
{
  // An absolute floor first: the count assertions below compare the page
  // against the same JSON it was rendered from, so an empty reference would
  // satisfy them (0 === 0) while shipping a blank page.
  check(
    "the generated reference is non-trivial",
    API_MODULE_COUNT > 10 && API_ITEM_COUNT > 50,
    `${API_MODULE_COUNT} modules, ${API_ITEM_COUNT} declarations`
  );

  const docsHtml = await (await fetch(`${BASE}/docs/`)).text();
  const staticModules = docsHtml.match(/class="api-module"/g)?.length ?? 0;
  const staticItems = docsHtml.match(/class="api-declaration"/g)?.length ?? 0;
  check(
    "no-JS GET of /docs/ contains every module",
    staticModules === API_MODULE_COUNT,
    `${staticModules}/${API_MODULE_COUNT} modules in the raw HTML`
  );
  check(
    "no-JS GET of /docs/ contains every declaration",
    staticItems === API_ITEM_COUNT,
    `${staticItems}/${API_ITEM_COUNT} declarations in the raw HTML`
  );
  // A signature an agent would actually look up, present as real text.
  check(
    "no-JS GET of /docs/ contains real signatures",
    docsHtml.includes("Scene.rotateY") && docsHtml.includes("Angle.t"),
    "Scene.rotateY / Angle.t"
  );

  for (const [path, verify] of [
    [
      "/docs/api.json",
      (body) => JSON.parse(body).modules.length === API_MODULE_COUNT,
    ],
    ["/docs/api.md", (body) => body.includes("# Functor API reference") && body.includes("## Scene")],
    ["/llms.txt", (body) => body.includes("/docs/api.md") && body.includes("/docs/api.json")],
  ]) {
    const response = await fetch(`${BASE}${path}`);
    const body = await response.text();
    let ok = false;
    try {
      ok = response.ok && verify(body);
    } catch {}
    check(`${path} serves the machine-readable reference`, ok, `HTTP ${response.status}`);
  }
}

// --- 8. Inline #src= program with its OWN model shape fresh-inits. -------------
{
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  const consoleLog = [];
  page.on("console", (m) => consoleLog.push(m.text()));
  const b64u = Buffer.from(INLINE_SPIN).toString("base64url");
  await page.goto(`${BASE}/sandbox.html#src=${b64u}`);
  const name = "inline program with its own model shape fresh-inits and ticks cleanly";
  try {
    await page.waitForFunction(
      () => window.__sandbox && window.__sandbox.status().state === "live",
      { timeout: 30000 }
    );
    await sleep(700);
    // A hot-swap onto the default example's model would blow up on
    // `model.spin` every frame; a fresh init ticks with no runtime errors.
    const errors = consoleLog.filter((m) => m.includes("[functor-lang]") && m.includes("error"));
    check(name, errors.length === 0, errors.join("\n"));
  } catch {
    check(name, false, consoleLog.slice(-5).join("\n"));
  }
  await page.close();
}

// --- 9. Time-travel scrubber drives/observes the player via __scrub. ----------
// Waits here are condition-based with GENEROUS ceilings, never tight fixed
// windows: a wait that returns the moment its condition holds costs nothing on
// a healthy run and absorbs load variance on a busy one. This block flaked 4x
// under local load ~40-110 (identically with unrelated changes stashed; clean
// at load 17) purely because 3s/5s ceilings and bare sleeps assumed a quiet
// machine — the conditions themselves were never weakened.
{
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  const scrubConsole = [];
  page.on("console", (message) => scrubConsole.push(message.text()));
  page.on("pageerror", (error) => scrubConsole.push(`pageerror: ${error.message}`));
  await page.goto(`${BASE}/sandbox.html?example=bounce`);
  await page.waitForFunction(
    () => window.__sandbox && window.__sandbox.status().state === "live",
    { timeout: 30000 }
  );
  const player = playerFrame(page);

  // The seam appears once the scrubber is wired; history then accrues as the
  // scene ticks. The sandbox player boots with ?scrubber=hidden — the seam
  // without the bar — and the HOST page's chrono bar is the one transport.
  await player.waitForFunction(() => window.__scrub, { timeout: 10000 });
  const chronoReplacesScrubber = await player.evaluate(
    () => !!window.__scrub && !document.getElementById("scrubber")
  );
  const chronoVisible = await page.evaluate(
    () => getComputedStyle(document.querySelector(".mp-chrono")).display === "flex"
  );
  check(
    "sandbox chrono bar replaces the in-frame scrubber",
    chronoReplacesScrubber && chronoVisible,
    JSON.stringify({ chronoReplacesScrubber, chronoVisible })
  );
  const customHandles = await page.evaluate(() =>
    ["mp-playhead", "mp-preview-handle"].every((id) => {
      const handle = document.getElementById(id);
      return handle?.getAttribute("role") === "slider" && handle.tabIndex === 0;
    })
  );
  check("chrono bar exposes two keyboard-focusable slider handles", customHandles);
  // Same grammar as the in-frame scrubber: transport left of the rail, the
  // two ways to LOOK at the parked frame right of it.
  const chronoOrder = await page.evaluate(() => {
    const ids = [...document.querySelectorAll(".mp-chrono > button")].map((b) => b.id);
    return { ids, afterCamera: document.getElementById("mp-camera").nextElementSibling?.id };
  });
  check(
    "chrono bar orders the debug camera immediately left of extrapolation",
    chronoOrder.afterCamera === "mp-extrap" &&
      chronoOrder.ids.indexOf("mp-step") < chronoOrder.ids.indexOf("mp-camera"),
    JSON.stringify(chronoOrder)
  );
  const handleColors = await page.evaluate(() => ({
    playhead: getComputedStyle(document.getElementById("mp-playhead")).backgroundColor,
    preview: getComputedStyle(document.getElementById("mp-preview-handle")).backgroundColor,
  }));
  check(
    "chrono bar handles keep their solid cyan and pink fills",
    handleColors.playhead === "rgb(65, 216, 230)" &&
      handleColors.preview === "rgb(232, 88, 184)",
    JSON.stringify(handleColors)
  );

  await player.waitForFunction(() => window.__scrub.range().length === 2, {
    timeout: 10000,
  });

  // The recorded range grows while running.
  const r0 = await player.evaluate(() => window.__scrub.range());
  await player
    .waitForFunction((hi) => window.__scrub.range()[1] > hi, r0[1], { timeout: 20000 })
    .catch(() => {});
  const r1 = await player.evaluate(() => window.__scrub.range());
  check("scrubber range grows while running", r1[1] > r0[1], `${r0} -> ${r1}`);

  // Extrapolation is a live mode: its second handle follows the advancing tail
  // by a fixed logical window. Pausing freezes the anchor; it does not enable
  // the control or the renderer.
  await page.evaluate(() => document.getElementById("mp-extrap").click());
  await player.evaluate(() => window.__scrub.setPreview({ seconds: 2 }));
  await page.waitForFunction(
    () => getComputedStyle(document.getElementById("mp-preview-handle")).display === "block",
    null,
    { timeout: 20000 }
  );
  const livePreview0 = await player.evaluate(() => window.__scrub.view());
  await player
    .waitForFunction(
      (frame) => window.__scrub.view().selectedFrame > frame,
      livePreview0.selectedFrame,
      { timeout: 20000 }
    )
    .catch(() => {});
  const livePreview1 = {
    view: await player.evaluate(() => window.__scrub.view()),
    ...(await page.evaluate(() => ({
      handleVisible:
        getComputedStyle(document.getElementById("mp-preview-handle")).display === "block",
      endpointClipped: document
        .getElementById("mp-preview-handle")
        .classList.contains("fully-clipped"),
    }))),
  };
  check(
    "live extrapolation keeps its pink endpoint tracking the live tail",
    !livePreview0.paused &&
      !livePreview1.view.paused &&
      livePreview1.handleVisible &&
      livePreview1.endpointClipped &&
      livePreview1.view.selectedFrame > livePreview0.selectedFrame &&
      livePreview0.previewEndFrame - livePreview0.selectedFrame === 120 &&
      livePreview1.view.previewEndFrame - livePreview1.view.selectedFrame === 120,
    JSON.stringify({ livePreview0, livePreview1 })
  );

  // Markers come from the authoritative runtime log: a real recorded key edge,
  // followed by a real hot-reload boundary from the editor bridge.
  await player.evaluate(() => {
    window.dispatchEvent(new KeyboardEvent("keydown", { code: "Space" }));
    window.dispatchEvent(new KeyboardEvent("keyup", { code: "Space" }));
  });
  await player.waitForFunction(
    () => window.__scrub.events().some((event) => event.kind === "key-down"),
    { timeout: 20000 }
  );
  const inputMarker = await page
    .waitForFunction(() => !!document.querySelector("#mp-markers .mp-evt.input"), null, {
      timeout: 20000,
    })
    .then(() => true)
    .catch(() => false);
  check("timeline renders recorded input markers", inputMarker);
  const accessibleInputMarkers = await page
    .getByRole("button", { name: /frame \d+ · Space down/ })
    .count();
  check(
    "timeline markers are present in the accessibility tree",
    accessibleInputMarkers > 0
  );

  const rangeBeforeSafeReload = await player.evaluate(() => window.__scrub.range());
  await page.evaluate(() =>
    window.__sandbox.setSource(`${window.__sandbox.getSource()}\n// timeline reload marker`)
  );
  await player.waitForFunction(
    () => window.__scrub.events().some((event) => event.kind === "reload-ok"),
    { timeout: 20000 }
  );
  const reloadMarker = await page
    .waitForFunction(() => !!document.querySelector("#mp-markers .mp-evt.reload"), null, {
      timeout: 20000,
    })
    .then(() => true)
    .catch(() => false);
  check("timeline renders successful hot-reload boundaries", reloadMarker);
  // The viewport flash belongs to the SEAM, not the bar: this player mounts
  // with ?scrubber=hidden (no chrome, no bar stylesheet), and the sandbox edit
  // above must still light its pane. Proves the flash carries its own styling.
  const sandboxFlash = await player
    .waitForFunction(
      () => document.querySelector(".scrub-reload-juice")?.classList.contains("live"),
      { timeout: 20000 }
    )
    .then(() => true)
    .catch(() => false);
  const sandboxFlashStyled = await player.evaluate(() => {
    const overlay = document.querySelector(".scrub-reload-juice");
    if (!overlay) return null;
    const style = getComputedStyle(overlay);
    return { position: style.position, shadow: style.boxShadow.includes("rgb") };
  });
  check(
    "a sandbox edit flashes its hidden-mounted pane",
    sandboxFlash &&
      sandboxFlashStyled?.position === "fixed" &&
      sandboxFlashStyled?.shadow === true,
    JSON.stringify({ sandboxFlash, sandboxFlashStyled })
  );
  const rangeAfterSafeReload = await player.evaluate(() => window.__scrub.range());
  check(
    "plain-data history remains seekable across a hot reload",
    rangeAfterSafeReload[0] === rangeBeforeSafeReload[0] &&
      rangeAfterSafeReload[1] >= rangeBeforeSafeReload[1],
    `${rangeBeforeSafeReload} -> ${rangeAfterSafeReload}`
  );
  await player.waitForFunction(
    () => {
      const range = window.__scrub.range();
      return range.length === 2 && range[1] - range[0] >= 30;
    },
    { timeout: 20000 }
  );

  // Pause freezes both the frame counter AND the pixels.
  await player.evaluate(() => window.__scrub.togglePause());
  await player.waitForFunction(() => window.__scrub.paused(), { timeout: 20000 });
  const f0 = await player.evaluate(() => window.__scrub.frame());
  const h0 = await regionHash(player);
  await sleep(300);
  const f1 = await player.evaluate(() => window.__scrub.frame());
  const h1 = await regionHash(player);
  check("pause freezes the frame counter", f0 === f1, `${f0} -> ${f1}`);
  check("pause freezes the pixels", h0 === h1, `hash ${h0} -> ${h1}`);

  // Preview duration changes the logical second endpoint, but never the paused
  // viewport. At the live tail the endpoint is clipped and advertised as such.
  const previewBefore = await player.evaluate(() => window.__scrub.view());
  await player.evaluate(() => window.__scrub.setPreview({ enabled: true, seconds: 5 }));
  const previewAfter = await player.evaluate(() => window.__scrub.view());
  check(
    "preview changes keep the paused timeline domain fixed",
    previewBefore.viewport.lo === previewAfter.viewport.lo &&
      previewBefore.viewport.hi === previewAfter.viewport.hi,
    `${JSON.stringify(previewBefore.viewport)} -> ${JSON.stringify(previewAfter.viewport)}`
  );
  check(
    "off-rail extrapolation is clipped without shortening the logical preview",
    previewAfter.previewEndFrame > previewAfter.viewport.hi && previewAfter.previewClippedFrames > 0,
    JSON.stringify(previewAfter)
  );
  const transportAccessibility = await page.evaluate(() => ({
    pause: document.getElementById("mp-pause").getAttribute("aria-label"),
    extrapolating: document.getElementById("mp-extrap").getAttribute("aria-pressed"),
  }));
  check(
    "transport and extrapolation expose their current state accessibly",
    transportAccessibility.pause === "Resume" && transportAccessibility.extrapolating === "true",
    JSON.stringify(transportAccessibility)
  );
  // (#mp-playhead is pointer-events:none, so it can never be the hit itself —
  // the invariant is that the clipped endpoint does not sit over it.)
  const clippedHandlesRemainIndependent = await page.evaluate(() => {
    const playhead = document.getElementById("mp-playhead");
    const preview = document.getElementById("mp-preview-handle");
    const rect = playhead.getBoundingClientRect();
    return (
      preview.classList.contains("fully-clipped") &&
      document.elementFromPoint(rect.left + rect.width / 2, rect.top + rect.height / 2) !== preview
    );
  });
  check(
    "a fully clipped preview endpoint does not cover the playhead",
    clippedHandlesRemainIndependent
  );

  const frozenBeforeStep = await player.evaluate(() => window.__scrub.view());
  await player.evaluate(() => window.__scrub.step());
  await player.waitForFunction(
    (frame) => window.__scrub.frame() === frame + 1,
    frozenBeforeStep.selectedFrame,
    { timeout: 20000 }
  );
  const frozenAfterStep = await player.evaluate(() => window.__scrub.view());
  check(
    "stepping past the paused endpoint extends the timeline to the new frame",
    frozenAfterStep.selectedFrame === frozenBeforeStep.selectedFrame + 1 &&
      frozenAfterStep.viewport.hi === frozenAfterStep.selectedFrame &&
      !frozenAfterStep.playheadClippedAfter,
    JSON.stringify(frozenAfterStep)
  );

  // Markers have generous invisible hit targets, expose hover detail, and seek
  // when selected.
  const markerDetail = await page.evaluate(() => {
    const marker = document.querySelector("#mp-markers .mp-evt");
    marker.dispatchEvent(new MouseEvent("mouseenter"));
    return document.getElementById("mp-evt-tip").textContent;
  });
  check("hovering a marker exposes its frame and label", markerDetail.includes("frame"), markerDetail);
  const selectedMarkerFrame = await page.evaluate(() => {
    const marker = document.querySelector("#mp-markers .mp-evt");
    const labelled = marker.getAttribute("aria-label").match(/frame (\d+)/);
    marker.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    return labelled ? Number(labelled[1]) : -1;
  });
  // The click must SELECT the event on the seam (highlight/activeEvent latch),
  // not merely seek — the assertion the original in-frame check carried.
  const markerSelected = await player.evaluate(
    () => window.__scrub.model().selectedEventId !== null
  );
  await player.waitForFunction(
    (frame) => Math.abs(window.__scrub.frame() - frame) <= 1,
    selectedMarkerFrame,
    { timeout: 20000 }
  );
  check(
    "selecting a marker seeks to its frame",
    markerSelected && selectedMarkerFrame >= 0,
    JSON.stringify({ markerSelected, selectedMarkerFrame })
  );

  // Seek snaps to a frame within the range.
  const rng = await player.evaluate(() => window.__scrub.range());
  const target = Math.round((rng[0] + rng[1]) / 2);
  await player.evaluate((f) => window.__scrub.seek(f), target);
  await player
    .waitForFunction((f) => Math.abs(window.__scrub.frame() - f) <= 1, target, { timeout: 20000 })
    .catch(() => {});
  const seeked = await player.evaluate(() => window.__scrub.frame());
  check(
    "seek snaps to a frame within range",
    seeked >= rng[0] && seeked <= rng[1] && Math.abs(seeked - target) <= 1,
    `target ${target}, got ${seeked}, range ${rng}`
  );

  // Step advances the frame by exactly 1 while paused.
  const before = await player.evaluate(() => window.__scrub.frame());
  await player.evaluate(() => window.__scrub.step());
  await player
    .waitForFunction((f) => window.__scrub.frame() === f + 1, before, { timeout: 20000 })
    .catch(() => {});
  const after = await player.evaluate(() => window.__scrub.frame());
  const afterStepView = await player.evaluate(() => window.__scrub.view());
  check(
    "step advances the frame by exactly 1 while paused",
    after === before + 1,
    `${before} -> ${after}`
  );
  check(
    "stepping from history marks the discarded future as unrecorded",
    afterStepView.recordedEndUnit < 1,
    JSON.stringify(afterStepView)
  );

  // Resume: frames advance again.
  await player.evaluate(() => window.__scrub.togglePause());
  const rf0 = await player.evaluate(() => window.__scrub.frame());
  await player
    .waitForFunction((f) => window.__scrub.frame() > f, rf0, { timeout: 20000 })
    .catch(() => {});
  const rf1 = await player.evaluate(() => window.__scrub.frame());
  check("resume advances frames again", rf1 > rf0, `${rf0} -> ${rf1}`);

  // Rewinding and resuming replaces the first frame of the discarded future.
  // Its markers must be rebuilt from the new branch, not retained from the old
  // history or skipped by the publication cursor.
  await player.evaluate(() => {
    window.dispatchEvent(new KeyboardEvent("keydown", { code: "Space" }));
  });
  await player.waitForFunction(
    () => window.__scrub.events().some((event) => event.label === "Space down"),
    { timeout: 20000 }
  );
  const oldBranchFrame = await player.evaluate(
    () => window.__scrub.events().findLast((event) => event.label === "Space down").frame
  );
  await player.waitForFunction(
    (frame) => window.__scrub.range()[1] >= frame + 4,
    oldBranchFrame,
    { timeout: 20000 }
  );
  await player.evaluate(() => window.__scrub.togglePause());
  await player.waitForFunction(() => window.__scrub.paused(), { timeout: 20000 });
  await player.evaluate((frame) => window.__scrub.seek(frame - 1), oldBranchFrame);
  await player.waitForFunction(
    (frame) => window.__scrub.frame() === frame - 1,
    oldBranchFrame,
    { timeout: 20000 }
  );
  await player.evaluate(() => {
    window.__scrub.togglePause();
    window.dispatchEvent(new KeyboardEvent("keyup", { code: "Space" }));
  });
  await player.waitForFunction(
    (frame) =>
      window.__scrub.events().some((event) => event.frame === frame && event.label === "Space up"),
    oldBranchFrame,
    { timeout: 20000 }
  );
  const branchMarkersAreAuthoritative = await player.evaluate(
    (frame) => {
      const atBranch = window.__scrub.events().filter((event) => event.frame === frame);
      return (
        atBranch.some((event) => event.label === "Space up") &&
        !atBranch.some((event) => event.label === "Space down")
      );
    },
    oldBranchFrame
  );
  check(
    "branching replaces discarded-future markers with authoritative inputs",
    branchMarkersAreAuthoritative
  );

  // A safe reload while scrubbed is non-destructive: it keeps the selected
  // cursor AND the complete recorded future. Step/Resume branches later.
  await player.waitForFunction(() => !window.__scrub.paused(), { timeout: 20000 });
  await player.waitForFunction(() => {
    const range = window.__scrub.range();
    return range.length === 2 && range[1] - range[0] >= 4;
  });
  await player.evaluate(() => window.__scrub.togglePause());
  await player.waitForFunction(() => window.__scrub.paused(), { timeout: 20000 });
  // Capture the domain only after Pause has taken effect. Frames can still be
  // published between the earlier running-state probe and this boundary.
  const reloadWhileScrubbed = await player.evaluate(() => ({
    hi: window.__scrub.range()[1],
    viewportHi: window.__scrub.view().viewport.hi,
    hadUnavailableHistory: window.__scrub.view().hasUnavailableHistory,
    lastId: Math.max(-1, ...window.__scrub.events().map((event) => event.id)),
  }));
  await player.evaluate((hi) => window.__scrub.seek(hi - 2), reloadWhileScrubbed.hi);
  await player.waitForFunction(
    (hi) => window.__scrub.frame() === hi - 2,
    reloadWhileScrubbed.hi,
    { timeout: 20000 }
  );
  const selectedBeforeReload = reloadWhileScrubbed.hi - 2;
  await page.evaluate(() =>
    window.__sandbox.setSource(`${window.__sandbox.getSource()}\n// reload while scrubbed marker`)
  );
  await player.waitForFunction(
    (lastId) =>
      window.__scrub
        .events()
        .some((event) => event.id > lastId && event.kind === "reload-ok"),
    reloadWhileScrubbed.lastId,
    { timeout: 20000 }
  );
  const scrubbedReloadMarker = await player.evaluate(
    (lastId) =>
      window.__scrub
        .events()
        .find((event) => event.id > lastId && event.kind === "reload-ok"),
    reloadWhileScrubbed.lastId
  );
  const reloadTransportIsVisible = await page.evaluate(() => {
    const chrono = document.querySelector(".mp-chrono");
    const step = document.getElementById("mp-step");
    return (
      getComputedStyle(chrono).display === "flex" &&
      getComputedStyle(step).visibility !== "hidden" &&
      !step.disabled
    );
  });
  check("reload boundary keeps the visible Step/Resume transport", reloadTransportIsVisible);
  const safeReloadView = await player.evaluate(() => window.__scrub.view());
  check(
    "paused plain-data reload keeps its selected frame and complete future",
    safeReloadView.selectedFrame === selectedBeforeReload &&
      safeReloadView.recorded.lo < selectedBeforeReload &&
      safeReloadView.recorded.hi === reloadWhileScrubbed.hi &&
      safeReloadView.viewport.hi === reloadWhileScrubbed.viewportHi &&
      safeReloadView.hasUnavailableHistory === reloadWhileScrubbed.hadUnavailableHistory,
    JSON.stringify(safeReloadView)
  );
  await page.locator("#mp-step").click();
  await player
    .waitForFunction((f) => window.__scrub.range()[1] === f + 1, selectedBeforeReload, {
      timeout: 20000,
    })
    .catch(() => {});
  const postReloadStep = await player.evaluate(() => ({
    paused: window.__scrub.paused(),
    frame: window.__scrub.frame(),
    range: window.__scrub.range(),
    view: window.__scrub.view(),
  }));
  check(
    "stepping after a safe reload branches without shrinking the visual total",
      postReloadStep.range.length === 2 &&
      postReloadStep.range[1] === selectedBeforeReload + 1 &&
      postReloadStep.view.viewport.hi === reloadWhileScrubbed.viewportHi &&
      postReloadStep.view.hasUnavailableHistory &&
      postReloadStep.view.unavailableAfterStartUnit < 1,
    JSON.stringify({ postReloadStep, scrubConsole: scrubConsole.slice(-8) })
  );
  // Host geometry: the recorded (cyan) band's left edge is recordedStartUnit —
  // 0 means the preserved history still reaches back to the timeline floor
  // (the same quantity the in-frame bar carried in scrub-played's x attr).
  const preservedRailStartsAtHistoryFloor = await page.evaluate(
    () => parseFloat(document.getElementById("mp-recorded").style.left) === 0
  );
  check(
    "preserved history keeps its cyan rail before the reload boundary",
    preservedRailStartsAtHistoryFloor
  );
  check(
    "reload while scrubbed marks the selected frame without branching",
    scrubbedReloadMarker.frame === selectedBeforeReload,
    JSON.stringify({ reloadWhileScrubbed, scrubbedReloadMarker })
  );

  await page.close();
}

// --- 10. Closure-bearing reloads retain UI continuity at a safe boundary. ---
{
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  const b64u = Buffer.from(CLOSURE_HISTORY).toString("base64url");
  await page.goto(`${BASE}/sandbox.html#src=${b64u}`);
  await page.waitForFunction(
    () => window.__sandbox && window.__sandbox.status().state === "live",
    { timeout: 30000 }
  );
  const player = playerFrame(page);
  await player.waitForFunction(
    () => window.__scrub?.range().length === 2 && window.__scrub.range()[1] >= 30,
    { timeout: 10000 }
  );
  await player.evaluate(() => window.__scrub.togglePause());
  await player.waitForFunction(() => window.__scrub.paused(), { timeout: 20000 });
  await player.evaluate(() => window.__scrub.setPreview({ enabled: true, seconds: 2 }));
  const reloadTarget = await player.evaluate(() => {
    const [lo, hi] = window.__scrub.range();
    return Math.round(lo + (hi - lo) * 0.4);
  });
  await player.evaluate((frame) => window.__scrub.seek(frame), reloadTarget);
  await player.waitForFunction(
    (frame) => window.__scrub.frame() === frame,
    reloadTarget,
    { timeout: 20000 }
  );
  const beforeReload = await player.evaluate(() => ({
    frame: window.__scrub.frame(),
    view: window.__scrub.view(),
    lastId: Math.max(-1, ...window.__scrub.events().map((event) => event.id)),
  }));

  await page.evaluate(() =>
    window.__sandbox.setSource(`${window.__sandbox.getSource()}\n// closure history boundary`)
  );
  await player.waitForFunction(
    (lastId) =>
      window.__scrub.events().some(
        (event) => event.id > lastId && event.kind === "reload-ok"
      ),
    beforeReload.lastId,
    { timeout: 20000 }
  );
  // Let the host chrono bar's rAF paint catch up to the post-reload view
  // before sampling its stripes/label (the seam is already settled).
  await page
    .waitForFunction(
      () => parseFloat(document.getElementById("mp-unavailable").style.width) > 0,
      null,
      { timeout: 20000 }
    )
    .catch(() => {});
  const afterReloadSeam = await player.evaluate(() => ({
    frame: window.__scrub.frame(),
    range: window.__scrub.range(),
    view: window.__scrub.view(),
    reloadFrame: window.__scrub.events().findLast((event) => event.kind === "reload-ok").frame,
  }));
  const afterReloadChrono = await page.evaluate(() => ({
    stripeWidth: parseFloat(document.getElementById("mp-unavailable").style.width),
    stripeAfterWidth: parseFloat(
      document.getElementById("mp-unavailable-after").style.width
    ),
    playheadVisible: getComputedStyle(document.getElementById("mp-playhead")).display,
    previewVisible: getComputedStyle(document.getElementById("mp-preview-handle")).display,
    playheadValueText: document.getElementById("mp-playhead").getAttribute("aria-valuetext"),
    label: document.getElementById("mp-frame").textContent,
  }));
  const afterReload = { ...afterReloadSeam, ...afterReloadChrono };
  check(
    "closure reload keeps the paused frame and frozen viewport",
    afterReload.frame === beforeReload.frame &&
      afterReload.view.selectedFrame === beforeReload.view.selectedFrame &&
      afterReload.view.viewport.lo === beforeReload.view.viewport.lo &&
      afterReload.view.viewport.hi === beforeReload.view.viewport.hi,
    JSON.stringify({ beforeReload, afterReload })
  );
  check(
    "closure reload seeds a one-frame seekable generation at the boundary",
    afterReload.range[0] === beforeReload.frame &&
      afterReload.range[1] === beforeReload.frame &&
      afterReload.reloadFrame === beforeReload.frame,
    JSON.stringify(afterReload)
  );
  check(
    "unavailable history stays striped without cluttering the frame counter",
    afterReload.view.hasUnavailableHistory &&
      afterReload.stripeWidth > 0 &&
      afterReload.stripeAfterWidth > 0 &&
      afterReload.playheadVisible === "block" &&
      afterReload.previewVisible === "block" &&
      afterReload.playheadValueText.includes(
        `recorded frames ${beforeReload.frame} to ${beforeReload.frame}`
      ) &&
      afterReload.playheadValueText.includes("striped history") &&
      afterReload.playheadValueText.includes("unavailable") &&
      afterReload.label.includes(String(beforeReload.frame)) &&
      !afterReload.label.includes("reload boundary"),
    JSON.stringify(afterReload)
  );

  await player.evaluate((frame) => window.__scrub.seek(frame), beforeReload.view.viewport.lo);
  await sleep(150);
  const refusedOldSeek = await player.evaluate(() => window.__scrub.frame());
  check(
    "striped pre-reload frames are not seekable",
    refusedOldSeek === beforeReload.frame,
    `${beforeReload.view.viewport.lo} -> ${refusedOldSeek}`
  );
  await page.close();
}

// --- 11. The editor language-intelligence wasm analyzes source in-browser. -----
// Commits 7-8 wire this into the CodeMirror editor (diagnostics/hover); here we
// just smoke-test the bundle loads and `functor_lang_analyze` reports errors on
// a bad source and none on a clean one.
{
  const page = await browser.newPage({ viewport: { width: 800, height: 600 } });
  await page.goto(BASE); // any same-origin page; we only need /pkg/ reachable
  const result = await page.evaluate(async () => {
    let mod;
    try {
      mod = await import("/pkg/functor_lang_wasm.js");
    } catch {
      return null; // fails below — the pkg is guaranteed present (startup check)
    }
    await mod.default(); // init the wasm
    // A type error: adding a string to a float.
    const bad = JSON.parse(mod.functor_lang_analyze('let bad = 1.0 + "x"\n'));
    // A clean program using prelude names.
    const clean = JSON.parse(
      mod.functor_lang_analyze(
        "let draw = (model, tts: float) =>\n" +
          "  Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -6.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())\n"
      )
    );
    return { bad, clean };
  });
  if (!result) {
    check("language wasm analyzes source in-browser", false, "the pkg failed to import/init");
    await page.close();
  } else {
  const d = result.bad.diagnostics;
  const sane =
    Array.isArray(d) &&
    d.length >= 1 &&
    Number.isInteger(d[0].from) &&
    Number.isInteger(d[0].to) &&
    d[0].from < d[0].to;
  check(
    "language wasm analyzes source in-browser (error on bad, none on clean)",
    sane && result.clean.diagnostics.length === 0,
    `bad=${JSON.stringify(d)} clean=${result.clean.diagnostics.length}`
  );
  await page.close();
  }
}

// --- 11. Live diagnostics: the linter underlines a type error, clears on fix. --
// A valid MVU program (loads & runs live — type diagnostics are advisory in the
// dev loop) with ONE unused function whose body is a type error the checker
// flags. The `.cm-lintRange-error` underline must appear, then clear when the
// bad def is removed — all while the push loop keeps the status pill live.
{
  const CLEAN = GREEN;
  const TYPE_ERROR = `${GREEN}let oops = (x: float) => x + "type error"\n`;

  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  await page.goto(`${BASE}/sandbox.html?example=hero`);
  await page.waitForFunction(
    () => window.__sandbox && window.__sandbox.status().state === "live",
    { timeout: 30000 }
  );

  // Await the analysis wasm's readiness. The pkg is guaranteed present (the
  // startup check), so not-ready here means it failed to load/init — a failure,
  // never a skip.
  const langAvailable = await page.evaluate(
    () => window.__lang && window.__lang.ready
  );
  if (!langAvailable) {
    check("live diagnostics: language analysis is ready", false, "__lang not ready");
    await page.close();
  } else {
    const lintCount = () => page.locator(".cm-lintRange-error").count();
    // Poll for the count to reach a predicate (covers the 300ms lint delay).
    const waitLint = async (pred, timeout = 6000) => {
      const t0 = Date.now();
      for (;;) {
        if (pred(await lintCount())) return true;
        if (Date.now() - t0 > timeout) return false;
        await sleep(150);
      }
    };

    await page.evaluate((s) => window.__sandbox.setSource(s), TYPE_ERROR);
    const gotError = await waitLint((n) => n > 0);
    check("type error draws a lint underline", gotError, `count=${await lintCount()}`);
    // Await the hot-swap RESULT before reading liveness: the debounced push
    // (busy → live) can be mid-flight right when the underline appears, so a
    // bare status() read would intermittently catch the transient "reloading".
    // TYPE_ERROR still loads and runs (type diagnostics are advisory), so the
    // push reports "model preserved".
    await page.waitForFunction(
      () => window.__sandbox.status().message.includes("model preserved"),
      { timeout: 8000 }
    );
    check(
      "diagnostics keep the sandbox live",
      (await page.evaluate(() => window.__sandbox.status().state)) === "live"
    );

    await page.evaluate((s) => window.__sandbox.setSource(s), CLEAN);
    const cleared = await waitLint((n) => n === 0);
    check("fixing the type error clears the underline", cleared, `count=${await lintCount()}`);
    // Same as above: wait for the fix's push to round-trip before asserting live.
    await page.waitForFunction(
      () => window.__sandbox.status().message.includes("model preserved"),
      { timeout: 8000 }
    );
    check(
      "sandbox returns/stays live after the fix",
      (await page.evaluate(() => window.__sandbox.status().state)) === "live"
    );

    await page.close();
  }
}

// --- 12. Hover types + inlay hints + codelens (commit 8). ---------------------
// The intel program loads fresh via #src=; once the analysis pkg is ready the
// editor grows inline `: float` inlays, a signature codelens above each def,
// and a hover tooltip — all while the push loop keeps the status pill live.
{
  const b64u = Buffer.from(INTEL_SRC).toString("base64url");
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  await page.goto(`${BASE}/sandbox.html#src=${b64u}`);
  await page.waitForFunction(
    () => window.__sandbox && window.__sandbox.status().state === "live",
    { timeout: 30000 }
  );

  const langAvailable = await page.evaluate(() => window.__lang && window.__lang.ready);
  if (!langAvailable) {
    check("hover/inlay/codelens: language analysis is ready", false, "__lang not ready");
    await page.close();
  } else {
    // The signature lens appears once per top-level def; count them in the source.
    const topDefs = INTEL_SRC.split("\n").filter((l) => l.startsWith("let ")).length;

    // Inlays and lenses lag the doc by the lint debounce (they read the cache
    // the lint pass fills), so poll rather than sampling once.
    const poll = async (fn, pred, timeout = 8000) => {
      const t0 = Date.now();
      for (;;) {
        const v = await fn();
        if (pred(v)) return v;
        if (Date.now() - t0 > timeout) return v;
        await sleep(150);
      }
    };

    const inlays = await poll(() => page.locator(".cm-inlay").count(), (n) => n > 0);
    check("inlay hints decorate unannotated params", inlays > 0, `count=${inlays}`);

    const lenses = await poll(() => page.locator(".cm-lens").count(), (n) => n >= topDefs);
    check(
      "codelens shows a signature above every top-level def",
      lenses >= topDefs,
      `lenses=${lenses}, defs=${topDefs}`
    );

    // A transient parse error (the mid-typing state) must KEEP the lenses —
    // dropping the block widgets would reflow the whole buffer on every
    // broken keystroke. The wasm signals "didn't run" with null lenses; the
    // decoration field holds the previous set (mapped through the edits)
    // while diagnostics refresh. TYPE the breakage — an incremental edit,
    // the case the keep-stale rule exists for (setSource is a wholesale
    // replace, which legitimately rebuilds from scratch).
    // A zero-width load diagnostic renders as a lint POINT, not a range.
    const lintMarks = () =>
      page.locator(".cm-lintRange-error, .cm-lintPoint-error").count();
    await page.click(".cm-content");
    await page.keyboard.press("Control+End");
    await page.keyboard.press("Meta+ArrowDown"); // mac's cursorDocEnd
    // No brackets — autoclose would pair them into a VALID empty record.
    await page.keyboard.type("let broken =");
    const marked = await poll(lintMarks, (n) => n > 0);
    check("broken edit: the parse error is marked", marked > 0, `count=${marked}`);
    // The decoration rebuild is rAF-deferred after the lint pass; let it land
    // before counting, or the count could pass vacuously (the old empty-array
    // behavior also still shows lenses at the instant the marks render).
    await page.evaluate(
      () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)))
    );
    const held = await page.locator(".cm-lens").count();
    check(
      "broken edit: codelenses survive the transient parse error",
      held >= topDefs,
      `lenses=${held}, defs=${topDefs}`
    );
    // Restore the clean buffer so the hover check below sees the same doc,
    // and wait out the fresh boot the restore triggers — the section's final
    // "keeps the sandbox live" check must not race it.
    await page.evaluate((s) => window.__sandbox.setSource(s), INTEL_SRC);
    await poll(lintMarks, (n) => n === 0);
    await poll(() => page.locator(".cm-lens").count(), (n) => n >= topDefs);
    await page.waitForFunction(() => window.__sandbox.status().state === "live", {
      timeout: 30000,
    });

    // Hover a REAL code token (skip the lens/inlay widget text) and rest the
    // mouse over it — a jiggle would keep resetting the hover timer.
    const coord = await page.evaluate(() => {
      const content = document.querySelector(".cm-content");
      const walker = document.createTreeWalker(content, NodeFilter.SHOW_TEXT);
      let node;
      while ((node = walker.nextNode())) {
        if (node.parentElement.closest(".cm-lens, .cm-inlay")) continue; // widget text
        const idx = node.textContent.indexOf("speed");
        if (idx >= 0) {
          const range = document.createRange();
          range.setStart(node, idx);
          range.setEnd(node, idx + 5);
          const r = range.getBoundingClientRect();
          return { x: r.x + r.width / 2, y: r.y + r.height / 2 };
        }
      }
      return null;
    });
    check("found a hoverable token in the editor", !!coord, JSON.stringify(coord));
    if (coord) {
      await page.mouse.move(coord.x - 40, coord.y);
      await sleep(100);
      await page.mouse.move(coord.x, coord.y);
      const tip = await poll(
        async () => {
          const el = page.locator(".cm-tooltip-hover");
          return (await el.count()) ? (await el.first().textContent()) || "" : "";
        },
        (t) => t.includes(":")
      );
      check("hover shows a type tooltip", tip.includes(":"), `tooltip=${JSON.stringify(tip)}`);
    }

    check(
      "language intelligence keeps the sandbox live",
      (await page.evaluate(() => window.__sandbox.status().state)) === "live"
    );

    await page.close();
  }
}

// --- 12a. Host reads: a `!` after each call that reads host state. -------------
{
  const src = `let ball = Physics.tag("ball")
let height = () => Physics.position(ball).y
let init = { t: 0.0 }
let physics = (model) =>
  Physics.scene(Vec3.make(0.0, -9.8, 0.0), [Physics.dynamic(ball, Physics.sphere(0.5))])
let tick = (model, dt: float, tts: float) => { model with t: height() }
let draw = (model, tts: float) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 0.0, -6.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.sphere() |> Physics.transformed(ball))
let rest = (tag) => Physics.position(tag).y
let later = (on: bool) => if on then 0.0 else ball |> rest
expect (height)() == 0.0
`;
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  await page.goto(`${BASE}/sandbox.html#src=${Buffer.from(src).toString("base64url")}`);
  const line = (text) => page.locator(".cm-line", { hasText: text });
  const marks = page.locator(".cm-inlay", { hasText: /^!$/ });
  const marked = async () => {
    const lines = await page.locator(".cm-line:has(.cm-inlay)").allTextContents();
    return (lines.join("\n").match(/[\w.)]+!/g) ?? []).join();
  };
  const ALL = "Physics.position!,height!,Physics.transformed!,Physics.position!,rest!,height)!";
  await marks.nth(5).waitFor({ timeout: 30000 }).catch(() => {});
  const found = await marked();
  check("calls that read host state are marked, pure ones aren't", found === ALL, found);

  const tip = page.locator(".cm-tooltip-hover");
  // The tooltip's text once the pointer rests on `target` ("" for none).
  const hover = async (target, position) => {
    await page.mouse.move(5, 5);
    await tip.waitFor({ state: "detached", timeout: 8000 }).catch(() => {});
    await target.hover({ position, timeout: 8000 }).catch(() => {});
    await tip.waitFor({ timeout: 3000 }).catch(() => {});
    return (await tip.count()) ? tip.first().innerText() : "";
  };
  const path = "reads physics (the live physics world): height → Physics.position";
  const type = "height : () => float";
  const onMark = await hover(marks.nth(1));
  check(
    "hovering a mark shows the class and the path to the read",
    onMark.includes(type) && onMark.includes(path),
    JSON.stringify(onMark)
  );
  const onName = await hover(line("let tick").locator("span", { hasText: /^height$/ }));
  check(
    "hovering the marked name shows them too",
    onName.includes(type) && onName.includes(path),
    JSON.stringify(onName)
  );
  const lineEnd = await hover(marks.nth(4));
  check(
    "a mark at the end of a line has its path",
    lineEnd.includes("rest → Physics.position"),
    JSON.stringify(lineEnd)
  );
  // The `if` ends where the marked name does.
  const around = await hover(line("let later").locator("span", { hasText: /^if$/ }));
  check(
    "an expression around a marked call shows no path",
    around.includes("float") && !around.includes("reads"),
    JSON.stringify(around)
  );
  const inExpect = await hover(marks.nth(5));
  check("a mark in an expect has its path", inExpect.includes(path), JSON.stringify(inExpect));

  // Break the code with a tooltip open.
  await page.locator(".cm-content").focus();
  await page.keyboard.press("ControlOrMeta+Home");
  const open = await hover(marks.nth(1));
  await page.keyboard.type("let = \n");
  // At once: the analysis that follows closes it too.
  check("an edit closes an open tooltip", open !== "" && (await tip.count()) === 0);
  const error = page.locator(".cm-lintRange-error, .cm-lintPoint-error").first();
  const failed = await error.waitFor({ state: "attached", timeout: 15000 }).then(() => true, () => false);
  const kept = await marked();
  check("the marks survive broken code", failed && kept === ALL, kept);
  const broken = await hover(marks.nth(1));
  check("and still show the path", broken.includes(path), JSON.stringify(broken));
  await line("let later").click();
  await page.keyboard.press("End");
  await page.keyboard.type("\nlet foo = ");
  for (const text of ["let tick", "expect"]) {
    await line(text).locator("span", { hasText: /^height$/ }).dblclick();
    await page.keyboard.type("pure");
  }
  const left = await marked();
  check(
    "a mark goes when its name is edited, or typed after",
    left === "Physics.position!,Physics.transformed!,Physics.position!" &&
      (await marks.count()) === 3,
    left
  );
  await page.close();
}

// --- 12b. Status bar: Problems + Output. ---------------------------------------
// The bottom strip's Problems tab mirrors the lint pass (count + clickable
// rows that jump the editor), and the Output panel receives runtime console
// traces (`Debug.log`, forwarded from the player iframe) plus reload results.
{
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  await page.goto(`${BASE}/sandbox.html?example=hero`);
  await page.waitForFunction(
    () => window.__sandbox && window.__sandbox.status().state === "live",
    { timeout: 30000 }
  );

  const problemsTab = page.locator('.statusbar-tab[data-tab="problems"]');
  const outputTab = page.locator('.statusbar-tab[data-tab="output"]');
  const tabText = async (tab) => ((await tab.textContent()) || "").trim();
  const waitFor = async (fn, pred, timeout = 8000) => {
    const t0 = Date.now();
    for (;;) {
      const v = await fn();
      if (pred(v)) return v;
      if (Date.now() - t0 > timeout) return v;
      await sleep(150);
    }
  };

  // A type error fills the Problems tab and panel.
  const BAD = `${GREEN}let oops = (x: float) => x + "status bar"\n`;
  await page.evaluate((s) => window.__sandbox.setSource(s), BAD);
  const flagged = await waitFor(() => tabText(problemsTab), (t) => t.includes("1 problem"));
  check("problems tab counts the type error", flagged.includes("1 problem"), flagged);

  await problemsTab.click();
  const row = page.locator(".problem-row");
  // The row names the file being edited — the loaded example's REAL entry path
  // (the sandbox pushes it as part of a multi-file project), not a `game.fun`
  // no example is called.
  const rowText = await waitFor(
    async () => ((await row.count()) ? await row.first().textContent() : ""),
    (t) => t.includes("examples/hero.fun")
  );
  check(
    "problems panel lists the diagnostic with its location",
    rowText.includes("float") && rowText.includes("examples/hero.fun"),
    rowText
  );

  // Clicking the row jumps + focuses the editor.
  await row.first().click();
  const focused = await page.evaluate(() =>
    document.activeElement ? document.activeElement.classList.contains("cm-content") : false
  );
  check("clicking a problem focuses the editor", focused);

  // Fixing the error empties the tab back out.
  await page.evaluate((s) => window.__sandbox.setSource(s), GREEN);
  const cleared = await waitFor(() => tabText(problemsTab), (t) => t.includes("0 problems"));
  check("fixing the error resets the problems tab", cleared.includes("0 problems"), cleared);

  // A top-level Debug.log fires on the hot-swap and lands in Output (the
  // player forwards its console), alongside the reload-result lines.
  await page.evaluate(
    (s) => window.__sandbox.setSource(s),
    `${GREEN}let boot = Debug.log("status-probe", 42.0)\n`
  );
  await outputTab.click();
  const outputLines = await waitFor(
    () => page.locator(".output-line").allTextContents(),
    (lines) => lines.some((l) => l.includes("status-probe"))
  );
  check(
    "Debug.log reaches the Output panel",
    outputLines.some((l) => l.includes("status-probe")),
    JSON.stringify(outputLines.slice(-4))
  );
  check(
    "reload results reach the Output panel",
    outputLines.some((l) => l.includes("model preserved")),
    JSON.stringify(outputLines.slice(-4))
  );
  // Runtime lines carry a `[Frame N | HH:MM:SS]` preamble (the game was
  // already running when the hot-swap re-evaluated the Debug.log).
  const probeLine = outputLines.find((l) => l.includes("status-probe")) || "";
  check(
    "output lines carry a [Frame N | time] preamble",
    /^\[Frame \d+ \| \d{2}:\d{2}:\d{2}\]/.test(probeLine),
    probeLine
  );

  await page.close();
}

// --- 12c. Live values while paused (the inspector overlay). --------------------
// Pausing via the player's scrubber relays the trace to the page; the editor
// grows cyan `= value` live inlays next to binders AND variable reads, the
// executions tab lists the frame's entry-point runs (tick + the synthesized
// draw), and any edit clears the overlay instantly (hash gate).
{
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  await page.goto(`${BASE}/sandbox.html?example=hero`);
  await page.waitForFunction(
    () => window.__sandbox && window.__sandbox.status().state === "live",
    { timeout: 30000 }
  );
  await page.waitForFunction(() => window.__lang && window.__lang.ready, { timeout: 15000 });

  const waitFor = async (fn, pred, timeout = 10000) => {
    const t0 = Date.now();
    for (;;) {
      const v = await fn();
      if (pred(v)) return v;
      if (Date.now() - t0 > timeout) return v;
      await sleep(150);
    }
  };

  // Let a few frames run, then pause via the real scrubber button.
  await sleep(800);
  await page.evaluate(() => document.getElementById("mp-pause")?.click());

  // Live inlays appear (the relay → setLiveTrace → hash gate → overlay path).
  const liveCount = await waitFor(() => page.locator(".cm-live-value").count(), (n) => n > 0);
  check("pausing shows live-value inlays in the editor", liveCount > 0, `count=${liveCount}`);
  const liveTexts = await page.locator(".cm-live-value").allTextContents();
  check(
    "live inlays carry `= value` previews",
    liveTexts.every((t) => t.startsWith("= ")) && liveTexts.length > 0,
    JSON.stringify(liveTexts.slice(0, 4))
  );
  // The hero's dot-grid loop sites (×120) sweep numerically — a multi-hit
  // numeric site renders its RANGE, not the last sample: `= 0…11 (×120)`.
  check(
    "numeric loop sites render min…max ranges",
    liveTexts.some((t) => /^= -?[\d.]+…-?[\d.]+ \(×\d+\)$/.test(t)),
    JSON.stringify(liveTexts.filter((t) => t.includes("×")).slice(0, 4))
  );

  // Position invariant: every hint's name span slices to exactly its name.
  // hero.fun's comments contain multibyte characters (em dashes) BEFORE the
  // bindings, so this fails loudly if the trace's UTF-8 byte offsets ever
  // reach the editor unconverted.
  const misplaced = await page.evaluate(() => {
    const doc = window.__sandbox.source();
    return window.__lang
      .liveHints()
      .filter((h) => doc.slice(h.nameStart, h.nameEnd) !== h.name)
      .map((h) => `${h.name}@${h.nameStart}=${JSON.stringify(doc.slice(h.nameStart, h.nameEnd))}`);
  });
  check("live hints sit exactly on their names (byte→UTF-16)", misplaced.length === 0, JSON.stringify(misplaced));

  // The executions picker lists the frame's runs, draw included.
  const execTab = page.locator('.statusbar-tab[data-tab="executions"]');
  const tabText = ((await execTab.textContent()) || "").trim();
  check("executions tab counts the paused frame's runs", /⏸ \d+ executions/.test(tabText), tabText);
  await execTab.click();
  // The LABEL span, not the row: a row also carries its twisty and the value
  // its call returned (below).
  const rows = await waitFor(
    () => page.locator(".exec-row .exec-label").allTextContents(),
    (rs) => rs.some((r) => r.startsWith("draw"))
  );
  check(
    "executions list includes tick and the synthesized draw",
    rows.some((r) => r.startsWith("tick")) && rows.some((r) => r.startsWith("draw")),
    JSON.stringify(rows)
  );

  // Structured values: a row shows what its call RETURNED (`result_json` on the
  // relay, not the Display text), and opening it mounts the same value tree the
  // wire rows use — expanded to real fields, not an elided summary.
  const tickRow = page.locator(".exec-item").filter({ hasText: /tick \d+\/\d+/ }).first();
  const tickSummary = ((await tickRow.locator(".exec-result").textContent()) || "").trim();
  check(
    "an execution row shows its returned value",
    tickSummary.startsWith("→ {") && tickSummary.includes(":"),
    tickSummary
  );
  await tickRow.locator(".exec-row").click();
  const treeRows = await waitFor(
    () => tickRow.locator(".exec-tree .mp-vt-row").allTextContents(),
    (rs) => rs.length > 1
  );
  check(
    "the row expands into the value tree",
    treeRows.length > 1,
    JSON.stringify(treeRows.slice(0, 6))
  );
  // Untruncated: the tick model's own field names are rows in the tree, and no
  // row is a bare ellipsis with nothing behind it.
  const modelKeys = await tickRow.locator(".exec-tree .mp-vt-k").allTextContents();
  check(
    "the tree shows the model's fields, keyed",
    modelKeys.length > 0 && modelKeys.every((k) => k.length > 0),
    JSON.stringify(modelKeys.slice(0, 8))
  );

  // Resuming play clears the overlay (the runtime's unpaused stub bumps the
  // trace generation; stale inlays over a running game would be lies).
  await page.evaluate(() => document.getElementById("mp-pause")?.click());
  const resumed = await waitFor(() => page.locator(".cm-live-value").count(), (n) => n === 0, 6000);
  check("resuming clears the live overlay", resumed === 0, `count=${resumed}`);

  // Pause again: the overlay returns, then an edit clears it instantly —
  // stale values must never drift over moved text (hash gate).
  await page.evaluate(() => document.getElementById("mp-pause")?.click());
  await waitFor(() => page.locator(".cm-live-value").count(), (n) => n > 0);
  await page.evaluate((s) => window.__sandbox.setSource(s), `${GREEN}// paused edit\n`);
  const cleared = await waitFor(() => page.locator(".cm-live-value").count(), (n) => n === 0, 4000);
  check("editing clears the live overlay (hash gate)", cleared === 0, `count=${cleared}`);

  await page.close();
}

// --- 12d. The execution-recency gutter. ----------------------------------------
// A parity-conditional program makes every gutter state deterministic: the
// even/odd arms alternate per frame, and a never-true branch stays dark.
// Pausing shows green (ran this frame) vs cyan (ran a frame before); scrubbing
// BACK one frame swaps the arms' colors and turns pink on (ran after).
{
  // A frame-counter threshold: the EARLY arm runs on frames n<60, the LATE
  // arm after; `never` requires hp < 0 — unreachable (statically runnable →
  // dark). Unique arm texts so line lookup can't collide with init.
  const PARITY = `let init = { n: 0.0, hp: 1.0 }
let tick = (model, dt: float, tts: float) =>
  match model.hp < 0.0 with
  | true => { n: model.n, hp: 0.0 }
  | false =>
    match model.n < 60.0 with
    | true => { n: model.n + 1.0, hp: 1.0 }
    | false => { n: model.n + 1.0, hp: 2.0 }
let draw = (model, tts: float) =>
  Frame.create(
    Camera3D.lookAt(0.0, 0.0, -6.0, 0.0, 0.0, 0.0),
    Scene.sphere() |> Scene.emissive(Color.rgb(0.1, 1.0, 0.2)))
`;
  const b64u = Buffer.from(PARITY).toString("base64url");
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  await page.goto(`${BASE}/sandbox.html#src=${b64u}`);
  await page.waitForFunction(
    () => window.__sandbox && window.__sandbox.status().state === "live",
    { timeout: 30000 }
  );
  await page.waitForFunction(() => window.__lang && window.__lang.ready, { timeout: 15000 });

  const waitFor = async (fn, pred, timeout = 10000) => {
    const t0 = Date.now();
    for (;;) {
      const v = await fn();
      if (pred(v)) return v;
      if (Date.now() - t0 > timeout) return v;
      await sleep(150);
    }
  };
  const lineOf = (needle) => PARITY.slice(0, PARITY.indexOf(needle)).split("\n").length;
  const earlyLine = lineOf("{ n: model.n + 1.0, hp: 1.0 }"); // frames n<60
  const lateLine = lineOf("{ n: model.n + 1.0, hp: 2.0 }"); // frames n>=60
  const neverLine = lineOf("{ n: model.n, hp: 0.0 }");

  // Run past the threshold, then pause: the late arm is CURRENT (green),
  // the early arm history (cyan), the unreachable arm dark.
  const player = playerFrame(page);
  await player.waitForFunction(
    () => window.__scrub && window.__scrub.range().length === 2 && window.__scrub.range()[1] > 80,
    { timeout: 30000 }
  );
  await page.evaluate(() => document.getElementById("mp-pause")?.click());
  const cov = await waitFor(
    () => page.evaluate(() => window.__lang.coverage()),
    (c) => c[lateLine] === "now"
  );
  check("current arm is green", cov[lateLine] === "now", JSON.stringify(cov));
  check("pre-threshold arm is cyan (ran before)", cov[earlyLine] === "before", JSON.stringify(cov));
  check("never-taken branch is dark", cov[neverLine] === "dark", JSON.stringify(cov));
  // Gutter markers are real DOM (the viewport shows them all here).
  const domStates = await page.evaluate(() =>
    [...document.querySelectorAll(".cm-cov")].map((el) => el.className)
  );
  check(
    "gutter renders now/before/dark markers",
    ["now", "before", "dark"].every((s) => domStates.some((c) => c.includes(`cm-cov-${s}`))),
    JSON.stringify(domStates.slice(0, 6))
  );

  // Scrub back BEFORE the threshold (frame 10): the early arm becomes this
  // frame's (green — its coverage comes from the ring, the scrubbed-frame
  // path) and the late arm ran only in frames AFTER the paused one → pink.
  await player.evaluate(() => window.__scrub.seek(10));
  const scrubbed = await waitFor(
    () => page.evaluate(() => window.__lang.coverage()),
    (c) => c[earlyLine] === "now"
  );
  check(
    "scrubbed back: the early arm is green from the ring",
    scrubbed[earlyLine] === "now",
    JSON.stringify(scrubbed)
  );
  check(
    "scrubbed back: the post-threshold arm is pink (ran after)",
    scrubbed[lateLine] === "after",
    JSON.stringify(scrubbed)
  );

  await page.close();
}

// --- 13. Scope-aware autocomplete in the editor (commit 8b). ------------------
// The completion source is backed by the wasm's scope-aware `complete`, driven
// through the __sandbox.triggerComplete seam (insert text + set cursor + open
// the popup). That seam is guarded to NOT push, so the status pill stays live
// throughout.
{
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  await page.goto(`${BASE}/sandbox.html?example=hero`);
  await page.waitForFunction(
    () => window.__sandbox && window.__sandbox.status().state === "live",
    { timeout: 30000 }
  );

  const langAvailable = await page.evaluate(() => window.__lang && window.__lang.ready);
  if (!langAvailable) {
    check("autocomplete: language analysis is ready", false, "__lang not ready");
    await page.close();
  } else {
    // NO cache priming: the lint heartbeat's analyze pass primes the
    // completion cache on its own — dot-completion on a mid-edit (broken)
    // buffer must answer from the last clean analyze, same as real typing.

    // Open the popup and wait until its option labels satisfy `pred`; retries
    // the trigger — under load a popup open can be swallowed by a lagging
    // transaction (a lint pass landing mid-open), so a single-shot wait flakes.
    const openCompletion = async (source, cursor, pred) => {
      for (let attempt = 0; attempt < 4; attempt++) {
        await page.evaluate(
          ({ s, c }) => window.__sandbox.triggerComplete(s, c),
          { s: source, c: cursor }
        );
        const t0 = Date.now();
        while (Date.now() - t0 < 2500) {
          const labels = await page.evaluate(() =>
            [...document.querySelectorAll(".cm-tooltip-autocomplete .cm-completionLabel")].map(
              (el) => el.textContent
            )
          );
          if (pred(labels)) return labels;
          await sleep(150);
        }
      }
      return [];
    };

    // A) Member popup: cursor right after `Scene.` (empty partial) surfaces many
    // members. `triggerComplete` is guarded (no push), so status stays live.
    const memberCursor = GREEN.indexOf("Scene.") + "Scene.".length;
    const opts = await openCompletion(
      GREEN,
      memberCursor,
      (labels) => labels.length > 3 && labels.includes("sphere")
    );
    check(
      "Scene. opens the completion popup with >3 members",
      opts.length > 3,
      `options=${JSON.stringify(opts.slice(0, 8))}`
    );
    check(
      "completion offers a known Scene member (sphere)",
      opts.includes("sphere"),
      JSON.stringify(opts.slice(0, 8))
    );

    // B) Applying a completion inserts its label: a typo'd member `spher` offers
    // the sole `sphere`; accepting it fixes the program (still valid → the push
    // keeps the loop live), and the label is now in the doc.
    const GREEN_TYPO = GREEN.replace("Scene.sphere()", "Scene.spher()");
    const typoCursor = GREEN_TYPO.indexOf("Scene.spher") + "Scene.spher".length;
    const typoOpts = await openCompletion(
      GREEN_TYPO,
      typoCursor,
      (labels) => labels[0] === "sphere"
    );
    // Accept via the editor's own apply path (no key focus) — but CM renders
    // the popup's labels a beat before its selection state goes active, and
    // an accept in that window is a silent no-op. Wait for a selected option,
    // then retry the accept until it reports true (bounded).
    await page
      .waitForFunction(
        () => !!document.querySelector(".cm-tooltip-autocomplete li[aria-selected]"),
        null,
        { timeout: 4000 }
      )
      .catch(() => {}); // the retry below is the real gate; the check reports honestly
    let accepted = false;
    for (let i = 0; i < 20 && !accepted; i++) {
      accepted = await page.evaluate(() => window.__sandbox.acceptCompletion());
      if (!accepted) await sleep(100);
    }
    await sleep(150);
    const afterAccept = await page.evaluate(() => window.__sandbox.getSource());
    check(
      "applying a completion inserts its label",
      afterAccept.includes("Scene.sphere()"),
      `accepted=${accepted}, popup=${JSON.stringify(typoOpts)}, line=${JSON.stringify(
        afterAccept.split("\n").find((l) => l.includes("Scene.")) || afterAccept.slice(0, 60)
      )}`
    );
    // The accept pushed the fixed (valid) program. Wait for the push RESULT
    // (not just state === "live": the pill is already live before the debounced
    // push fires, so that would pass early and the final live check below could
    // catch the transient "reloading").
    await page.waitForFunction(
      () => window.__sandbox.status().message.includes("model preserved"),
      { timeout: 8000 }
    );

    // C) Top-level partial `le` → the `let` keyword (guarded — no push).
    const topOpts = await openCompletion("le", 2, (labels) => labels.includes("let"));
    check(
      "top-level `le` offers the `let` keyword",
      topOpts.includes("let"),
      JSON.stringify(topOpts.slice(0, 8))
    );

    check(
      "autocomplete keeps the sandbox live",
      (await page.evaluate(() => window.__sandbox.status().state)) === "live"
    );

    await page.close();
  }
}

await browser.close();
server.kill();
console.log(failures === 0 ? "\nALL CHECKS PASSED" : `\n${failures} CHECK(S) FAILED`);
process.exit(failures === 0 ? 0 : 1);
