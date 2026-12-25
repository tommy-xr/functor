// Click-to-source in the browser: the sandbox page asks its player iframe what
// is drawn at a point (`__pick`) and gets the .fun code that drew it. Each
// point is found by its colour in the rendered canvas, so the answer is checked
// against real pixels: in 3D, on a 2D layer over it, and through the detached
// camera.
//
//   wasm-pack build runtime/functor-runtime-web --target=web   # once
//   npm run test:pick-web
import { spawn, spawnSync } from "node:child_process";
import { ROOT, expect, launchSoftwareGL, sleep } from "./wasm-harness.mjs";

const PORT = Number(process.env.FUNCTOR_SITE_PORT ?? 8123);
const BASE = `http://127.0.0.1:${PORT}`;
const SOURCE = `let init = 0.0
let tick = (model, dt: float, tts: float) => model
let ball = (x) =>
  Scene.sphere() |> Scene.emissive(Color.rgb(0.0, 1.0, 0.0)) |> Scene.translate(Vec3.make(x, 0.0, 0.0))
let badge = Sprite.square(Color.rgb(1.0, 0.0, 0.0), 2.0) |> Sprite.move(-5.0, 2.0)
let draw = (model, tts: float) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 0.0, -6.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.group([1.5] |> List.map((x) => ball(x))))
    |> Frame.with2D(Camera2D.create(16.0, 9.0), badge)
`;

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
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  const src = Buffer.from(SOURCE).toString("base64url");
  await page.goto(`${BASE}/sandbox.html#src=${src}`);
  await page.waitForFunction(() => window.__sandbox?.status().state === "live");

  // From the sandbox page: the middle of what is drawn in `colour` (0 red,
  // 1 green), picked. Null until enough of it is on screen.
  const pick = (colour) =>
    page.evaluate(async (colour) => {
      const player = [...document.querySelectorAll("iframe")]
        .map((frame) => frame.contentWindow)
        .find((frame) => frame.__pick);
      if (!player) return null;
      const canvas = player.document.getElementById("canvas");
      const copy = document.createElement("canvas");
      [copy.width, copy.height] = [canvas.width, canvas.height];
      const context = copy.getContext("2d");
      // In its frame callback, where its drawing buffer is still there.
      await new Promise((drawn) =>
        player.requestAnimationFrame(() => drawn(context.drawImage(canvas, 0, 0)))
      );
      const { data } = context.getImageData(0, 0, copy.width, copy.height);
      let [count, x, y] = [0, 0, 0];
      for (let i = 0; i < data.length; i += 4) {
        if (data[i + colour] > 200 && data[i + 1 - colour] < 60 && data[i + 2] < 60) {
          count += 1;
          x += (i / 4) % copy.width;
          y += Math.floor(i / 4 / copy.width);
        }
      }
      if (count < 50) return null;
      const box = canvas.getBoundingClientRect();
      const at = [
        box.left + (x / count / copy.width) * box.width,
        box.top + (y / count / copy.height) * box.height,
      ];
      return { at, pick: player.__pick(...at) };
    }, colour);
  const settled = async (colour) => {
    for (let i = 0; i < 100; i++) {
      const found = await pick(colour);
      if (found) return found;
      await sleep(100);
    }
    throw new Error("the drawing never showed up");
  };
  const line = (text) => SOURCE.split("\n").findIndex((l) => l.includes(text)) + 1;

  const ball = await settled(1);
  const hit = ball.pick.source?.hit;
  expect(hit?.shape === "sphere", `the green pixels are the sphere (${JSON.stringify(ball)})`);
  expect(hit?.source.line === line("Scene.sphere()"), "by the line in its helper");
  expect(hit?.stack[0]?.line === line("ball(x)"), "called from draw's list");
  const files = await page.evaluate(() => window.__sandbox.files().paths);
  expect(files.includes(hit?.source.file), `in one of the sandbox's files (${files})`);

  const badge = await settled(0);
  const flat = badge.pick.source?.hit;
  expect(flat?.shape === "square", `the red pixels are the sprite (${JSON.stringify(badge)})`);
  expect(flat?.source.in === "badge", "by its top-level definition");

  // Turned away with the shell's camera, the ball is elsewhere on screen, and
  // where it was is empty.
  const player = page.frames().find((frame) => frame.url().includes("player.html"));
  await player.evaluate(() => window.__scrub.toggleDetached());
  await player.waitForFunction(() => window.__scrub.detached());
  await player.evaluate(() => window.__scrub.lookDetached(60, 0));
  let turned = await settled(1);
  const moved = () => Math.abs(turned.at[0] - ball.at[0]) > 50;
  for (let i = 0; i < 50 && !moved(); i++) {
    await sleep(100);
    turned = await settled(1);
  }
  expect(moved(), "the detached camera moved the ball");
  expect(turned.pick.source?.hit?.shape === "sphere", "and it is picked where it shows");
  const [left, top] = ball.at;
  const empty = await player.evaluate(([x, y]) => window.__pick(x, y), [left, top]);
  expect(empty.hit === null && !empty.error, "not where the game's camera has it");
  const outside = await player.evaluate(() => window.__pick(-5, -5));
  expect(!!outside.error, "a point outside the canvas is an error");

  // ?fixed-time sizes the drawing buffer once, so a resize stretches the
  // picture: the same fraction of it is still the same thing.
  await page.goto(`${BASE}/player.html?game=examples/primitives.fun&fixed-time=0`);
  await page.waitForFunction(() => window.__pick && !window.__pick(1, 1).error);
  const across = () =>
    page.evaluate(() => {
      const canvas = document.getElementById("canvas");
      const { left, top, width, height } = canvas.getBoundingClientRect();
      const { hit } = window.__pick(left + width * 0.2, top + height * 0.7);
      return { hit: hit?.position.map((n) => n.toFixed(3)).join(), shape: width / height };
    });
  const wide = await across();
  await page.setViewportSize({ width: 600, height: 800 });
  const narrow = await across();
  expect(narrow.shape < wide.shape / 1.5, "the canvas changed shape");
  expect(!!wide.hit && wide.hit === narrow.hit, `a stretched picture is picked as drawn (${narrow.hit})`);
} finally {
  await browser.close();
  server.kill();
}
