// The sandbox on a phone: a full-size game with the code one tab away, and
// buttons for the keys a game listens for.
//
// Run manually (needs the web-runtime wasm bundle):
//
//   wasm-pack build runtime/functor-runtime-web --target=web   # once
//   node e2e/sandbox-phone.mjs
import { spawn, spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { chromium } from "@playwright/test";
import { encodeShare } from "../site/src/share-link.ts";

const PORT = Number(process.env.FUNCTOR_PHONE_PORT ?? 8135);
const BASE = `http://127.0.0.1:${PORT}`;
const ROOT = fileURLToPath(new URL("..", import.meta.url));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

let failures = 0;
const check = (ok, what, detail = "") => {
  console.log(`${ok ? "  ok" : "FAIL"}  ${what}${ok ? "" : ` — ${detail}`}`);
  if (!ok) failures += 1;
};

const build = spawnSync("node", ["site/build.mjs"], { cwd: ROOT, stdio: "inherit" });
if (build.status !== 0) process.exit(build.status ?? 1);

if (
  await fetch(BASE).then(
    () => true,
    () => false
  )
) {
  console.error(`port ${PORT} is already in use — kill the process on it first`);
  process.exit(1);
}
const server = spawn("node", ["site/serve.mjs", "--port", String(PORT)], {
  cwd: ROOT,
  stdio: "ignore",
});
process.on("exit", () => server.kill());
for (
  let i = 0;
  !(await fetch(BASE).then(
    () => true,
    () => false
  ));
  i++
) {
  if (i > 50) throw new Error("site server never came up");
  await sleep(200);
}

const browser = await chromium.launch();
/** Did `fn` become true in the page? */
const comes = (page, fn, arg = null, timeout = 40000) =>
  page.waitForFunction(fn, arg, { timeout }).then(
    () => true,
    () => false
  );
const live = (page) => comes(page, () => window.__sandbox?.status().state === "live");

const fitsPhone = async ([name, width, height]) => {
  const page = await browser.newPage({
    viewport: { width, height },
    hasTouch: true,
    isMobile: true,
  });
  // Playwright has no on-screen keyboard: report what one leaves visible.
  await page.addInitScript(() => {
    const real = window.visualViewport.height;
    Object.defineProperty(window.visualViewport, "height", {
      get: () => window.__visible ?? real,
    });
  });
  const box = (selector) => page.locator(selector).boundingBox();
  const keyboard = (visible) =>
    page.evaluate((to) => {
      window.__visible = to;
      window.visualViewport.dispatchEvent(new Event("resize"));
    }, visible);

  await page.goto(`${BASE}/sandbox.html?example=orbit`);
  check(await live(page), `${name}: the game runs`);
  await comes(page, () => getComputedStyle(document.querySelector(".fn-boot")).display === "none");
  const size = await page.evaluate(() => [document.documentElement.scrollWidth, innerWidth]);
  check(size[0] === width && size[1] === width, `${name}: nothing hangs off the side`, `${size}`);
  const game = await box("#player");
  check(
    game.height >= height * 0.72 && game.width >= width * 0.9,
    `${name}: the game gets the screen`,
    JSON.stringify(game)
  );
  check(
    !(await page.locator("#runtime-target").isVisible()) &&
      !(await page.locator("#editor").isVisible()),
    `${name}: no device panel, no code yet`
  );

  await page.click(".nav-burger");
  check(await page.locator(".site-nav").isVisible(), `${name}: the menu opens`);
  await page.mouse.click(40, height / 2);
  check(!(await page.locator(".site-nav").isVisible()), `${name}: a press elsewhere closes it`);

  await page.click("[data-view=code]");
  const [code, small] = [await box("#editor"), await box("#player")];
  check(
    code.width >= width * 0.4 && code.height >= height * 0.35 && small.height >= height * 0.2,
    `${name}: Code shows the editor beside a live game`,
    JSON.stringify({ code, small })
  );
  await page.evaluate(() => {
    window.__sandbox.setSource(`${window.__sandbox.source()}\nlet = `);
  });
  check(
    (await comes(page, () => window.__sandbox.status().state === "error")) &&
      (await page.locator(".mp-pane-err").isVisible()) &&
      !(await page.locator("#status").isVisible()),
    `${name}: a mistake shows under the game`
  );
  await keyboard(height * 0.55);
  check(await page.locator(".mp-pane-err").isVisible(), `${name}: and stays while typing`);
  const typing = await box("#editor");
  check(
    typing.height > height * 0.2 &&
      typing.y + typing.height <= height * 0.55 + 1 &&
      !(await page.locator(".view-tabs").isVisible()),
    `${name}: the code stays above the keyboard`,
    JSON.stringify(typing)
  );
  await keyboard(height);
  check(await page.locator(".view-tabs").isVisible(), `${name}: the tabs come back after typing`);
  await page.click("#reset"); // the mistake has a strip of its own under the game
  await live(page);
  await page.click("[data-view=game]");
  check((await box("#player")).height === game.height, `${name}: Game is full size again`);

  await page.goto(`${BASE}/sandbox.html?example=netpong`);
  await live(page);
  check(
    await comes(
      page,
      () =>
        [...document.querySelectorAll(".mp-cell")].filter((cell) => cell.offsetHeight > 0)
          .length === 1
    ),
    `${name}: a multiplayer game shows one pane`
  );

  await page.route("**/examples/**/*.fun", (route) => route.fulfill({ status: 404 }));
  await page.goto(`${BASE}/sandbox.html?example=platformer`);
  await comes(page, () => window.__sandbox?.status().state === "error");
  await comes(page, () => getComputedStyle(document.querySelector(".fn-boot")).display === "none");
  check(
    await page.evaluate(() => {
      const strip = document.querySelector(".mp-pane-err").getBoundingClientRect();
      const top = document.elementFromPoint(strip.x + 9, strip.y + 9);
      return top?.className === "mp-pane-err" && top.textContent.includes("cannot fetch");
    }),
    `${name}: a sample that can't load says so`
  );
  await page.close();
};

// A program from a link, so its keys can only come from its own source.
const KEYS = `// Key.X in a comment is no key
type Model = { n: float }
let init: Model = { n: 0.0 }
let input = (m: Model, key: Key.t, isDown: bool): Model =>
  let seen = Debug.log("key", (key, isDown)) in
  if key == Key.A || key == Key.Left || key == Key.D || key == Key.Right || key == Key.Space
  then { n: m.n + 1.0 }
  else if key == Key.R then init
  else m
expect input(init, Key.Q, true) == init
expect (
  let once = input(init, Key.Z, true) in
  once == init
)
let tick = (m: Model, dt, tts) => m
let draw = (m: Model, tts) =>
  Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -4.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube())
`;
const playsByTouch = async () => {
  const page = await browser.newPage({
    viewport: { width: 390, height: 844 },
    hasTouch: true,
    isMobile: true,
  });
  await page.addInitScript(() => {
    window.__keys = [];
    window.addEventListener("message", ({ data }) => {
      const key = data?.type === "functor-lang-console" && /key: \((.*)\)/.exec(data.message);
      if (key) window.__keys.push(key[1].replace("Key.", "").replace(", ", " "));
    });
  });
  const files = [{ path: "game.fun", source: KEYS }];
  await page.goto(`${BASE}/sandbox.html${await encodeShare({ files, entry: "game.fun" })}`);
  check(await live(page), "touch: a shared game runs");
  const labels = () =>
    page.evaluate(() =>
      [...document.querySelectorAll(".touch-pad button")]
        .filter((button) => button.offsetWidth)
        .map((button) => button.textContent)
        .join(" ")
    );
  check((await labels()) === "← → R Space", "touch: it has a button per key", await labels());

  const cdp = await page.context().newCDPSession(page);
  const at = async (key) => {
    const { x, y, width, height } = await page.locator(`[data-key="${key}"]`).boundingBox();
    return { x: x + width / 2, y: y + height / 2 };
  };
  const [left, right, space] = [await at("Left"), await at("Right"), await at("Space")];
  const touch = (type, id, point) =>
    cdp.send("Input.dispatchTouchEvent", { type, touchPoints: [{ ...point, id }] });
  const heard = async (keys) => {
    const ok = await comes(page, (want) => window.__keys.join() === want, keys, 5000);
    check(ok, `touch: the game hears ${keys}`, await page.evaluate(() => window.__keys.join()));
    await page.evaluate(() => (window.__keys = []));
  };
  await page.evaluate(() => document.querySelector("#player").contentWindow.focus());
  await touch("touchStart", 0, left);
  await touch("touchStart", 1, space);
  await touch("touchEnd", 1, space);
  await heard("Left true,Space true,Space false"); // ← stays down
  await touch("touchMove", 0, right);
  await heard("Left false,Right true");
  await touch("touchEnd", 0, right);
  await heard("Right false");

  await page.goto(`${BASE}/sandbox.html?example=flappy`);
  await live(page);
  check((await labels()) === "", "touch: a game that reads touches gets no buttons");
  await page.goto(`${BASE}/sandbox.html?example=platformer`);
  await live(page);
  check((await labels()) === "← ↑ → Jump", "touch: a sample names its keys", await labels());
  await page.close();
};

await Promise.all([
  ...[
    ["narrow", 360, 740],
    ["upright", 390, 844],
    ["sideways", 844, 390],
  ].map(fitsPhone),
  playsByTouch(),
]);

await browser.close();
console.log(failures ? `${failures} failed` : "all passed");
process.exit(failures ? 1 : 0);
