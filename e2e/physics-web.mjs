// The physics world runs the same on native and on wasm: one game
// (e2e/fixtures/physics-parity) records its bodies step by step on both, and
// the recordings must agree. A hot reload in the page keeps them going.
//
//   npm run build:cli:debug   # once
//   npm run test:physics-web
import { spawn } from "node:child_process";
import { readFileSync, rmSync } from "node:fs";
import net from "node:net";
import path from "node:path";
import { functorBin } from "./functor-bin.mjs";
import { ROOT, expect, launchSoftwareGL, serveExportedBundle, sleep } from "./wasm-harness.mjs";

const DIR = path.join(ROOT, "e2e/fixtures/physics-parity");
const STEPS = 100;
// Metres and metres per second: rapier's trigonometry differs per platform in the last bits.
const CLOSE = 1e-3;

const freePort = () =>
  new Promise((done) => {
    const probe = net.createServer().listen(0, "127.0.0.1", () => {
      const { port } = probe.address();
      probe.close(() => done(port));
    });
  });

async function until(read, what) {
  for (const end = Date.now() + 60_000; Date.now() < end; await sleep(100)) {
    const model = await read().catch(() => null);
    if (model?.step > STEPS) return model;
  }
  throw new Error(`${what} never ran ${STEPS} steps`);
}

async function native() {
  const port = await freePort();
  const game = spawn(functorBin(), ["-d", DIR, "run", "native", "--headless", "--debug-port", String(port)], {
    stdio: "ignore",
  });
  try {
    return await until(async () => (await (await fetch(`http://127.0.0.1:${port}/state`)).json()).model, "native");
  } finally {
    game.kill();
  }
}

async function web() {
  const { server, port } = await serveExportedBundle(DIR);
  const browser = await launchSoftwareGL();
  try {
    const page = await browser.newPage({ viewport: { width: 400, height: 300 } });
    await page.goto(`http://127.0.0.1:${port}/`);
    const model = () => page.evaluate(() => window.__state().model);
    const ran = await until(model, "web");
    // An edit to `draw`: the bodies and the recording carry on.
    const source = readFileSync(path.join(DIR, "game.fun"), "utf8").replace("v(4.0, 4.0, -14.0)", "v(4.0, 6.0, -14.0)");
    await page.evaluate((source) => window.postMessage({ type: "functor-lang-set-source", source }, "*"), source);
    await page.waitForFunction((step) => window.__state().model.step > step + 30, ran.step);
    const after = await page.evaluate(() => window.__state());
    expect(
      after.errors.count === 0 && after.clock.program_revision === 1 && same(after.model.seen, ran.seen),
      "a hot reload keeps the bodies going",
    );
    return ran;
  } finally {
    await browser.close();
    server.close();
  }
}

const numbers = (seen) => [seen.at, seen.forward, seen.velocity].flatMap(({ x, y, z }) => [x, y, z]);
const near = (a, b) => numbers(a).every((n, i) => Math.abs(n - numbers(b)[i]) < CLOSE);
const same = (a, b) => a.length === b.length && a.every((seen, i) => near(seen, b[i]));

try {
  const here = await native();
  const there = await web();
  expect(here.seen.length > 0 && same(here.seen, there.seen), `${here.seen.length} records agree`);
  if (process.exitCode) console.log(JSON.stringify({ here: here.seen, there: there.seen }, null, 1));

  for (const { seen } of [here, there]) {
    const brick = Object.fromEntries(seen.filter(({ tag }) => tag === "brick").map((s) => [s.step, s]));
    // Step 30's `tick` asks for the reset, so step 31's is the first to read it.
    expect(brick[30].at.x < 2 && brick[30].velocity.x > 2.9, "the brick flies until its reset");
    expect(
      [31, 32, 33, 60].every((n) => brick[n].at.x === 8 && brick[n].forward.x > 0.9999 && brick[n].velocity.x === 0),
      "and from then on is on its tee, unturned and only falling",
    );
  }
} finally {
  rmSync(path.join(DIR, "dist"), { recursive: true, force: true });
}
