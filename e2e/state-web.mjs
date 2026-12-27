// A page reads its player's state (`__state`), playing or paused, and sends
// keys to a paused game's next step.
//
//   wasm-pack build runtime/functor-runtime-web --target=web   # once
//   npm run test:state-web
import { spawn, spawnSync } from "node:child_process";
import { ROOT, expect, launchSoftwareGL, sleep } from "./wasm-harness.mjs";

const PORT = Number(process.env.FUNCTOR_SITE_PORT ?? 8123);
const BASE = `http://127.0.0.1:${PORT}`;
const SOURCE = `type Model = { steps: float, right: bool, presses: float }
let init: Model = { steps: 0.0, right: false, presses: 0.0 }
let input = (m: Model, key, isDown): Model =>
  if key == Key.Right then { m with right: isDown, presses: m.presses + (if isDown then 1.0 else 0.0) } else m
let tick = (m: Model, dt: float, tts: float): Model => { m with steps: m.steps + 1.0 }
let invariant = (m: Model): bool => m.presses < 2.0
let draw = (m: Model, tts: float) =>
  Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -6.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())
`;
const RIGHT = 30; // functor_runtime_common::Key

const build = spawnSync("node", ["site/build.mjs"], { cwd: ROOT, stdio: "inherit" });
if (build.status !== 0) process.exit(build.status ?? 1);
if (await fetch(BASE).then(() => true, () => false)) {
  throw new Error(`port ${PORT} is taken`);
}
const server = spawn("node", ["site/serve.mjs", "--port", String(PORT)], {
  cwd: ROOT,
  stdio: "ignore",
});
const browser = await launchSoftwareGL();
try {
  for (let i = 0; !(await fetch(BASE).then((r) => r.ok, () => false)); i++) {
    if (i > 50) throw new Error("site server never came up");
    await sleep(200);
  }
  const page = await browser.newPage({ viewport: { width: 400, height: 300 } });
  await page.route("**/state-test.fun", (route) => route.fulfill({ body: SOURCE }));
  await page.goto(`${BASE}/player.html?game=state-test.fun`);
  await page.waitForFunction(() => window.__state?.().model?.steps > 5);
  const state = () => page.evaluate(() => window.__state());

  const playing = await state();
  expect(!playing.clock.paused && playing.frame > 0 && playing.tts > 0 && playing.errors.count === 0, `a playing game has its state (${JSON.stringify(playing)})`);

  await page.evaluate(() => window.__scrub.togglePause());
  await page.waitForFunction(() => window.__state().clock.paused);
  const paused = await state();
  await sleep(300);
  expect((await state()).frame === paused.frame, "a paused one stands still");

  // Down for this step and up two later, while paused throughout.
  const step = async () => {
    const { frame } = await state();
    await page.evaluate(() => window.__scrub.step());
    await page.waitForFunction((frame) => window.__state().frame === frame + 1, frame);
    return (await state()).model;
  };
  await page.evaluate((code) => window.__scrub.scheduleKeyInputs([
    { frame: 0, code, isDown: true },
    { frame: 2, code, isDown: false },
  ]), RIGHT);
  await sleep(300);
  expect((await state()).model.presses === 0, "a key waits for the step");
  const held = [await step(), await step(), await step()];
  expect(held.map(({ right }) => right).join() === "true,true,false", `and lands on it (${JSON.stringify(held)})`);
  expect((await state()).model_revision > paused.model_revision, "each a new model");
  expect(held[2].presses === 1 && (await state()).clock.paused, "once, still paused");

  await page.evaluate((frame) => window.__scrub.seek(frame), paused.frame - 3);
  await page.waitForFunction((frame) => window.__state().frame === frame, paused.frame - 2);
  const back = await state();
  expect(back.model.steps === paused.model.steps - 2 && back.model.presses === 0, `going back shows that moment's (${JSON.stringify(back)})`);

  await page.evaluate((code) => {
    window.__scrub.togglePause();
    window.__scrub.scheduleKeyInputs([0, 2, 4, 6].map((frame) => ({ frame, code, isDown: frame % 4 === 0 })));
  }, RIGHT);
  await page.waitForFunction(() => window.__state().invariant);
  const broken = await state();
  expect(broken.clock.paused_by === "invariant" && broken.model.presses === 2, `a broken invariant says it paused (${JSON.stringify(broken)})`);

  // Before the first frame: none ever comes.
  await page.addInitScript(() => (window.requestAnimationFrame = () => 0));
  await page.goto(`${BASE}/player.html?game=state-test.fun&fixed-time=2`);
  const pinned = await page.waitForFunction(() => {
    const state = window.__state?.();
    return state && !state.error && state;
  }, null, { polling: 1 });
  expect((await pinned.jsonValue()).tts === 2, "a pinned time is the state's before the first frame");
} finally {
  await browser.close();
  server.kill();
}
