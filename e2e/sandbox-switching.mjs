// Switching what an editor page holds — files, samples, share links — must not
// leave the last thing behind:
//
//   1. undo stays inside the file it belongs to, and Reset can be undone;
//   2. a sample picked with the mouse hands the keyboard to the game;
//   3. picking a sample and going back to the shared project works, and the URL
//      follows, so a reload opens what the page shows;
//   4. a second share link opened in the same tab opens;
//   5. a program that doesn't load says so, and runs once it is fixed.
//
// …and that the sandbox fits a phone: a full-size game, the code one tab away.
//
// Run manually (needs the web-runtime wasm bundle):
//
//   wasm-pack build runtime/functor-runtime-web --target=web   # once
//   node e2e/sandbox-switching.mjs
import { spawn, spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { chromium } from "@playwright/test";
import { decodeShare, encodeShare } from "../site/src/share-link.ts";

const PORT = Number(process.env.FUNCTOR_SWITCHING_PORT ?? 8131);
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
const open = async (path) => {
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  await page.goto(`${BASE}/${path}`);
  return page;
};
/** Did `fn` become true in the page? */
const comes = (page, fn, arg = null, timeout = 40000) =>
  page.waitForFunction(fn, arg, { timeout }).then(
    () => true,
    () => false
  );
const live = (page) =>
  comes(page, () => (window.__sandbox ?? window.__ide)?.status().state === "live");
const holds = (page, text) => comes(page, (t) => window.__sandbox?.source().includes(t), text);
const source = (page) => page.evaluate(() => window.__sandbox.source());
const type = async (page, text) => {
  await page.click(".cm-content");
  await page.keyboard.press("ControlOrMeta+Home");
  await page.keyboard.type(text);
};
const undo = async (page, times = 1) => {
  await page.focus(".cm-content");
  for (let i = 0; i < times; i++) await page.keyboard.press("ControlOrMeta+z");
};

const program = (mark) => `// ${mark}
let init = 0.0
let tick = (model, dt: float, tts: float) => model + dt
let draw = (model, tts: float) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 2.0, -6.0), Vec3.make(0.0, 0.5, 0.0)),
    Scene.sphere() |> Scene.emissive(Color.rgb(0.15, 1.0, 0.85)))
`;
const link = async (mark, page) => {
  const files = [{ path: "game.fun", source: program(mark) }];
  return `${BASE}/${page}${await encodeShare({ files, entry: "game.fun" })}`;
};

// --- 1 and 2. A sample with several files. -----------------------------------
{
  const page = await open("sandbox.html?example=asteroids");
  check(await live(page), "asteroids loads");
  const [entry, sibling] = await page.evaluate(() => window.__sandbox.files().paths);
  const original = await source(page);
  await type(page, "// mine\n");
  const edited = await source(page);
  const row = (path) => page.click(`.file-row >> text="${path.split("/").pop()}"`);

  await row(sibling);
  const other = await source(page);
  await undo(page, 3);
  check((await source(page)) === other, "undo in a newly opened file leaves it alone");
  await row(entry);
  check((await source(page)) === edited, "the edit is still there on return");
  await undo(page, 3);
  check((await source(page)) === original, "and its undo steps are too");

  await type(page, "// again\n");
  await page.click("#reset");
  check(await comes(page, (t) => window.__sandbox.source() === t, original), "Reset resets");
  await undo(page);
  check((await source(page)).startsWith("// again"), "Reset can be undone");
  await row(sibling);
  await page.click("#reset");
  await comes(page, (t) => window.__sandbox.source() === t, original);
  await undo(page);
  check((await source(page)).startsWith("// again"), "also from another file");

  await page.focus("#example-picker");
  await page.locator("#example-picker").dispatchEvent("pointerdown");
  await page.selectOption("#example-picker", "platformer");
  check(
    await comes(page, () => window.__sandbox.files().active.includes("platformer")),
    "a picked sample loads"
  );
  await live(page);
  const platformer = await source(page);
  await undo(page, 3);
  check((await source(page)) === platformer, "undo doesn't bring back the last sample");

  await page.focus("#example-picker");
  await page.locator("#example-picker").dispatchEvent("pointerdown");
  await page.selectOption("#example-picker", "asteroids");
  await comes(page, () => window.__sandbox.files().active.includes("asteroids"));
  await live(page);
  const game = page.frames().find((frame) => frame.url().includes("player.html"));
  await game.evaluate(() => {
    window.addEventListener("keydown", (event) => (window.__seen = event.key), true);
  });
  await page.keyboard.press("ArrowDown");
  check(
    (await game.evaluate(() => window.__seen)) === "ArrowDown" &&
      (await page.inputValue("#example-picker")) === "asteroids",
    "after a pick with the mouse, the arrows go to the game"
  );
  await page.focus("#example-picker");
  await page.keyboard.press("Home");
  await page.selectOption("#example-picker", "platformer");
  check(
    await page.evaluate(() => document.activeElement.id === "example-picker"),
    "a pick by keyboard keeps the picker"
  );

  // Edits taken back before a Reset stay gone after it.
  await page.selectOption("#example-picker", "asteroids");
  await comes(page, () => window.__sandbox.files().active.includes("asteroids"));
  await live(page);
  await row(sibling);
  await type(page, "// sibling\n");
  await undo(page, 3);
  await page.click("#reset");
  await comes(page, (path) => window.__sandbox.files().active === path, entry);
  await row(sibling);
  await page.focus(".cm-content");
  await page.keyboard.press("ControlOrMeta+Shift+Z");
  check(!(await source(page)).includes("// sibling"), "redo doesn't bring back what Reset dropped");

  // With another client selected, that one gets the keyboard.
  await page.evaluate(() => (window.location.hash = "clients=2"));
  await comes(page, () => document.querySelectorAll("iframe").length === 2);
  await page.locator("iframe").nth(1).click();
  await page.focus("#example-picker");
  await page.locator("#example-picker").dispatchEvent("pointerdown");
  await page.selectOption("#example-picker", "platformer");
  check(
    await page.evaluate(() => document.activeElement === document.querySelectorAll("iframe")[1]),
    "with a second client selected, that one gets the keyboard"
  );
  await page.close();
}

// --- 3 and 4. Share links in one tab. ----------------------------------------
{
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  await page.goto(await link("first", "sandbox.html"));
  check(await holds(page, "// first"), "a share link opens");
  await live(page);
  await page.selectOption("#example-picker", "platformer");
  await comes(page, () => window.__sandbox.files().active.includes("platformer"));
  check(!page.url().includes("#code="), "picking a sample drops the link from the URL");
  await page.selectOption("#example-picker", "__inline");
  check(
    await comes(page, () => window.__sandbox.source().includes("// first"), null, 8000),
    "the shared project can be picked again"
  );
  check(!page.url().includes("example="), "and the URL names only the link");
  await page.reload();
  check(
    await comes(page, () => window.__sandbox?.source().includes("// first"), null, 8000),
    "and a reload keeps it"
  );
  // Twice: the first may be a full navigation, the second changes only the hash.
  for (const mark of ["second", "third"]) {
    await page.evaluate((url) => (window.location.href = url), await link(mark, "sandbox.html"));
    check(
      await comes(page, (m) => window.__sandbox?.source().includes(`// ${m}`), mark, 8000),
      `a ${mark} link opens in the same tab`
    );
  }

  await page.goto(`${BASE}/sandbox.html?example=platformer`);
  await live(page);
  await type(page, "// shared edit\n");
  await page.click("#share");
  check(await comes(page, () => window.location.hash.includes("code=")), "Share writes the link");
  // Share and Reset in one breath: the link finishes after the Reset.
  await page.evaluate(() => {
    document.querySelector("#share").click();
    document.querySelector("#reset").click();
  });
  await comes(page, () => !window.__sandbox.source().includes("// shared edit"));
  await page.reload();
  await live(page);
  check(!(await source(page)).includes("// shared edit"), "Reset stays reset after a reload");

  // Share pressed while another sample is still on its way shares that one.
  await page.route("**/examples/hero.fun", async (route) => {
    await sleep(1000);
    await route.continue();
  });
  await page.selectOption("#example-picker", "hero");
  await page.click("#share");
  await comes(page, () => window.location.hash.includes("code="));
  await page.reload();
  await comes(page, () => window.__sandbox?.source());
  const hero = await (await fetch(`${BASE}/examples/hero.fun`)).text();
  check((await source(page)) === hero, "Share right after a pick shares the picked sample");

  // Picking yet another sample drops that Share.
  const shared = () => page.evaluate(() => window.location.hash.includes("code="));
  await page.selectOption("#example-picker", "counter");
  await page.selectOption("#example-picker", "hero");
  await page.click("#share");
  await page.selectOption("#example-picker", "counter");
  await sleep(2500);
  check(!(await shared()), "a pick after Share drops it");

  // So does a sample that can't be fetched: the page still holds the old one.
  await page.route("**/examples/primitives.fun", (route) => route.fulfill({ status: 500 }));
  await page.selectOption("#example-picker", "primitives");
  await page.click("#share");
  await sleep(1500);
  check(
    (await page.textContent("#share")).includes("can't share"),
    "Share says so when the sample failed to load"
  );
  check(!(await shared()), "Share doesn't pass off the old sample as one that failed to load");
  await page.close();
}

// --- 5. The IDE, reloaded with a program that doesn't parse. -----------------
{
  const page = await open("ide.html");
  check(await live(page), "the IDE loads");
  page.on("dialog", (dialog) => dialog.accept());
  await page.click(".file-row >> text=palette.fun");
  await undo(page, 3);
  check(
    await page.evaluate(() => {
      const palette = window.__ide.files().find((file) => file.path === "palette.fun");
      return palette.source.includes("let glow");
    }),
    "undo in a newly opened IDE file leaves it alone"
  );
  await page.evaluate(() => window.__ide.setActiveSource("let glow =\n"));
  await comes(page, () => window.__ide.status().state === "error");
  await page.reload();
  check(
    await comes(page, () => window.__ide?.status().state === "error"),
    "a program that doesn't load says so"
  );
  const { message } = await page.evaluate(() => window.__ide.status());
  check(message.includes("palette.fun"), "and says where", message);
  await page.click(".statusbar >> text=output");
  await sleep(300);
  const said = await page.evaluate(
    () => document.body.innerText.split("cannot load palette.fun").length - 1
  );
  check(said === 1, "once in the Output panel", `${said} times`);
  await page.evaluate(() => window.__ide.setActiveSource("let glow = 0.5\nlet sky = 0.2\n"));
  check(await live(page), "fixing it runs the game");
  const game = page.frames().find((frame) => frame.url().includes("player.html"));
  check(
    await game.evaluate(() => {
      const panel = document.getElementById("functor-lang-error");
      return !panel || panel.style.display === "none";
    }),
    "with no error left over it"
  );

  // The same, with the fix typed while the broken program is still loading.
  await page.evaluate(() => window.__ide.setActiveSource("let glow =\n"));
  await comes(page, () => window.__ide.status().state === "error");
  let asked;
  const loading = new Promise((resolve) => (asked = resolve));
  // The player asks for its runtime once it holds the project: the broken one.
  await page.route("**/functor_runtime_web_bg.wasm", async (route) => {
    asked();
    await sleep(2500);
    await route.continue();
  });
  await page.reload();
  await loading;
  await comes(page, () => window.__ide);
  await page.evaluate(() => window.__ide.setActiveSource("let glow = 0.5\nlet sky = 0.2\n"));
  check(await live(page), "a fix typed while it loads runs too");
  await page.unroute("**/functor_runtime_web_bg.wasm");

  await page.evaluate((url) => (window.location.href = url), await link("linked", "ide.html"));
  check(
    await comes(page, () => window.__ide?.files()[0].source.includes("// linked"), null, 8000),
    "a share link opens in an open IDE"
  );
  await page.close();

  // Share pressed while a link is still being read shares that link's project.
  const slow = await browser.newPage();
  slow.on("dialog", (dialog) => dialog.accept());
  await slow.addInitScript(() => {
    const read = ReadableStreamDefaultReader.prototype.read;
    ReadableStreamDefaultReader.prototype.read = async function () {
      await new Promise((done) => setTimeout(done, 1500));
      return read.call(this);
    };
  });
  const url = await link("slow link", "ide.html");
  await slow.goto(url);
  await slow.click("#share");
  await comes(slow, () => window.__ide?.files()[0].source.includes("// slow link"));
  const shared = await comes(slow, () =>
    /copied|copy/.test(document.querySelector("#share").textContent)
  );
  const carried = await decodeShare(new URL(slow.url()).hash);
  check(
    shared && carried.files[0].source.includes("// slow link"),
    "Share waits for the link being opened"
  );
  await slow.close();
}

for (const [name, width, height] of [
  ["narrow", 360, 740],
  ["upright", 390, 844],
  ["sideways", 844, 390],
]) {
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

  await page.goto(`${BASE}/sandbox.html?example=bounce`);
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
}

await browser.close();
console.log(failures ? `${failures} failed` : "all passed");
process.exit(failures ? 1 : 0);
