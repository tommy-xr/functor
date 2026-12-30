// The physics world runs the same on native and on wasm: one game
// (e2e/fixtures/physics-parity) records its bodies step by step on both, and
// the recordings must agree. A hot reload in the page keeps them going.
//
//   npm run build:cli:debug   # once
//   npm run test:physics-web
import { spawn } from "node:child_process";
import { readFileSync, rmSync } from "node:fs";
import path from "node:path";
import { functorBin } from "./functor-bin.mjs";
import { ROOT, expect, launchSoftwareGL, serveExportedBundle, sleep } from "./wasm-harness.mjs";

const DIR = path.join(ROOT, "e2e/fixtures/physics-parity");
// Long enough for the marble to settle at the bottom of its dish.
const STEPS = 360;
// Metres and metres per second: rapier's trigonometry differs per platform in the last bits.
const CLOSE = 1e-3;

async function until(read, what) {
  for (const end = Date.now() + 60_000; Date.now() < end; await sleep(100)) {
    const model = await read().catch(() => null);
    if (model?.step > STEPS) return model;
  }
  throw new Error(`${what} never ran ${STEPS} steps`);
}

async function native() {
  const game = spawn(functorBin(), ["-d", DIR, "run", "native", "--headless", "--debug-port", "0"]);
  let log = "";
  for (const stream of [game.stdout, game.stderr]) stream.on("data", (text) => (log += text));
  try {
    return await until(async () => {
      const at = log.match(/listening on (http:\S+:\d+)/)[1];
      return (await (await fetch(`${at}/state`)).json()).model;
    }, "native");
  } catch (error) {
    throw new Error(`${error.message}\n${log}`);
  } finally {
    game.kill();
  }
}

async function web() {
  const { server, port } = await serveExportedBundle(DIR);
  let browser;
  try {
    browser = await launchSoftwareGL();
    const page = await browser.newPage({ viewport: { width: 400, height: 300 } });
    await page.goto(`http://127.0.0.1:${port}/`);
    const ran = await until(() => page.evaluate(() => window.__state().model), "web");
    // An edit to `draw`: the bodies carry on from where they were.
    const source = readFileSync(path.join(DIR, "game.fun"), "utf8").replace("v(4.0, 4.0, -14.0)", "v(4.0, 6.0, -14.0)");
    await page.evaluate((source) => window.postMessage({ type: "functor-lang-set-source", source }, "*"), source);
    await page.waitForFunction(() => window.__state().clock.program_revision === 1);
    const { step } = await page.evaluate(() => window.__state().model);
    await page.waitForFunction((step) => window.__state().model.step > step + 30, step);
    const after = await page.evaluate(() => window.__state());
    const live = after.model.now;
    // `step` past `ran.step`: the game carried on, it didn't start over.
    // The hammer and the marble had come to rest, which respawned ones haven't yet.
    const rested = live.length === 3 && [1, 2].every((i) => alike(live[i], ran.now[i]));
    expect(after.errors.count === 0 && step >= ran.step && rested && fallen(live[0]), "a hot reload leaves the bodies falling as they were");
    return ran;
  } finally {
    await browser?.close();
    server.close();
  }
}

const numbers = (seen) => [seen.at, seen.forward, seen.up, seen.velocity].flatMap(({ x, y, z }) => [x, y, z]);
const near = (a, b, scale = () => 1) => a.every((n, i) => Math.abs(n - b[i]) < CLOSE * scale(b[i]));
const alike = (a, b) => near(numbers(a), numbers(b), () => 10);
const same = (a, b) =>
  a.length === b.length &&
  a.every((seen, i) => seen.step === b[i].step && seen.tag === b[i].tag && near(numbers(seen), numbers(b[i])));

// Reset by step 30's `tick`, so step 31's is the first to read it: one step
// of free fall from the tee, facing as it did there. Rounding builds up over a
// long fall, so the tolerance here is relative above 1.
const RESET = 30;
const fallen = (seen) => {
  const steps = seen.step - RESET;
  const g = 9.81 / 60;
  // The solver integrates a step in four substeps.
  const y = 5 - ((g / 60) * steps * (steps + 1 / 4)) / 2;
  return steps > 0 && near(numbers(seen), [8, y, 0, 1, 0, 0, 0, 1, 0, 0, -g * steps, 0], (n) => Math.max(1, Math.abs(n)));
};

try {
  const here = await native();
  const there = await web();
  expect(here.seen.length > 0 && same(here.seen, there.seen), `${here.seen.length} records agree`);
  if (process.exitCode) console.log(JSON.stringify({ here: here.seen, there: there.seen }, null, 1));

  for (const { seen, now } of [here, there]) {
    // Lying on the floor on its head: half its 0.2 m thickness up, or a little more.
    expect(now[1].tag === "hammer" && now[1].at.y > 0.05 && now[1].at.y < 0.3, "the hammer lies on the floor");
    const [dish, { x, y, z }] = [now[2].at, now[2].velocity];
    expect(
      now[2].tag === "marble" && near([dish.x, dish.y, dish.z, x, y, z], [0, 0.2, -6, 0, 0, 0], () => 10),
      "the marble rests at the bottom of its dish",
    );
    const brick = Object.fromEntries(seen.filter(({ tag }) => tag === "brick").map((s) => [s.step, s]));
    expect(brick[RESET].at.x < 2 && brick[RESET].velocity.x > 2.9, "the brick flies until its reset");
    expect([31, 32, 33, 60].every((n) => fallen(brick[n])), "and from then on only falls from its tee");
  }
} finally {
  rmSync(path.join(DIR, "dist"), { recursive: true, force: true });
}
