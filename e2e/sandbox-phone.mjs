// The sandbox on a phone: a full-size game with the code one tab away, and
// buttons for the keys a game listens for.
//
// Run manually (needs the web-runtime wasm bundle):
//
//   wasm-pack build runtime/functor-runtime-web --target=web   # once
//   node e2e/sandbox-phone.mjs
import { encodeShare } from "../site/src/share-link.ts";
import { padKeys } from "../site/src/touch-pad.ts";
import { startSite } from "./site-harness.mjs";

const { BASE, browser, check, comes, live, finish } = await startSite(
  Number(process.env.FUNCTOR_PHONE_PORT ?? 8135)
);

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

  if (height > width) {
    await page.tap("#example-picker");
    const games = await box("#games");
    check(
      games.width === width && games.height === height,
      `${name}: the chooser fills the screen`,
      JSON.stringify(games)
    );
    await page.tap('#games [aria-label="Close"]');
  }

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

  await page.goto(`${BASE}/sandbox.html?example=platformer`);
  await live(page);
  const [stage, bar] = [await box("#player"), await box(".mp-chrono")];
  const pads = await Promise.all(["Left", "Right", "Space"].map((key) => box(`[data-key=${key}]`)));
  check(
    pads.every(
      (pad) =>
        pad.x >= 0 &&
        pad.x + pad.width <= width &&
        pad.y + pad.height <= bar.y + 1 &&
        (pad.y >= stage.y + stage.height ||
          pad.x + pad.width <= stage.x + 1 ||
          pad.x >= stage.x + stage.width - 1)
    ) &&
      stage.height >= height * 0.6 &&
      stage.width >= width * 0.5,
    `${name}: the buttons are on screen and off the game`,
    JSON.stringify({ stage, bar, pads })
  );
  await page.click("[data-view=code]");
  check(!(await page.locator(".touch-pad").isVisible()), `${name}: Code has no buttons`);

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
const keysOf = (source, names) =>
  padKeys([source], names).map((keys) => keys.map(({ key }) => key).join(" "));
for (const [source, arrows, others, what] of [
  ["Key.Left Key.Right Key.A Key.B", "Left Right", "A B", "a lone A keeps its button"],
  ["Key.A Key.D Key.W Key.Left", "Left Up Right", "", "WASD is the arrows"],
  ["Key.W Key.S Key.Up Key.Down", "Up Down", "", "so are W and S alone"],
  ["Key.Shift Key.Escape Key.Num1", "", "Escape Num1 Shift", "Shift and Escape count"],
  ['let a = "http://x Key.Q" == s && Key.Space', "", "Space", "text is not code"],
  ["module M {\n  expect f(Key.Q)\n  let g = Key.R\n}", "", "R", "nor is an inner expect"],
  ["match m.touch with | Key.R", "", "R", "a model's own touch field is no touch input"],
  ["(m, s: Input.snapshot) => s.touch Key.R", "", "", "an annotated snapshot's is"],
]) {
  const found = keysOf(source);
  check(found[0] === arrows && found[1] === others, `keys: ${what}`, found.join(" | "));
}
const hidden = keysOf("Key.A Key.D Key.Left Key.Right Key.R Key.Z", { Left: "", R: "" });
check(
  hidden[0] === "Right" && hidden[1] === "Z",
  "keys: an empty name keeps one off the pad",
  hidden.join(" | ")
);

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

  await page.mouse.move(space.x, space.y);
  await page.mouse.down();
  await page.mouse.move(195, 200);
  await page.mouse.up();
  await heard("Space true,Space false"); // let go over the game, off the pad

  await touch("touchStart", 0, left);
  await heard("Left true");
  await page.evaluate(() => window.__sandbox.setSource(`${window.__sandbox.source()}\n`));
  await heard("Left false"); // an edit lets go of held keys
  await touch("touchEnd", 0, left);

  await page.goto(`${BASE}/sandbox.html?example=flappy`);
  await live(page);
  check((await labels()) === "", "touch: a game that reads touches gets no buttons");
  await page.goto(`${BASE}/sandbox.html?example=platformer`);
  await live(page);
  check((await labels()) === "← ↑ → Jump", "touch: a sample names its keys", await labels());
  await page.goto(`${BASE}/sandbox.html?example=neon-run`);
  await live(page);
  check((await labels()) === "Jump", "touch: and leaves out the ones not for players", await labels());
  await page.close();

  const desk = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  await desk.goto(`${BASE}/sandbox.html?example=platformer`);
  await live(desk);
  check(!(await desk.locator(".touch-pad").isVisible()), "touch: a mouse gets no buttons");
  await desk.close();
};

// Two pages at a time: more starve each other of the CPU they draw with.
await Promise.all([fitsPhone(["narrow", 360, 740]), playsByTouch()]);
await Promise.all([fitsPhone(["upright", 390, 844]), fitsPhone(["sideways", 844, 390])]);

await finish();
