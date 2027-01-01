// The CLI's page (index-functor-lang.html) and the site's player.html take
// input, the webview overlay and the host seams from one module, page-glue.js.
// Runs the same checks on both, in both pointer modes and by touch, and fails if
// a page stops using that module.
//
//   npm run build:cli:debug   # once
//   npm run test:page-glue
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { startSite } from "./site-harness.mjs";
import { ROOT, serveExportedBundle, sleep } from "./wasm-harness.mjs";

const SHOTS = process.env.PAGE_GLUE_SHOTS; // a folder to save pictures in
const FIXTURE = path.join(ROOT, "e2e", "fixtures", "page-glue");
const { BASE, browser, check, finish } = await startSite(
  Number(process.env.FUNCTOR_PAGE_GLUE_PORT ?? 8139)
);

const temp = mkdtempSync(path.join(tmpdir(), "page-glue-"));
const servers = [];
/** Both pages playing the fixture with this pointer policy: [name, url]. */
const pages = async (cursor) => {
  const dir = path.join(temp, cursor);
  cpSync(FIXTURE, dir, { recursive: true });
  writeFileSync(
    path.join(dir, "functor.json"),
    JSON.stringify({
      language: "functor-lang",
      entry: "game.fun",
      cursor: cursor === "visible" ? cursor : undefined, // captured is the default
    })
  );
  const { server, port } = await serveExportedBundle(dir);
  servers.push(server);
  return [
    ["CLI page", `http://127.0.0.1:${port}/`],
    ["player", `${BASE}/player.html?game=page-glue.fun&cursor=${cursor}`],
  ];
};

const open = async (url, options = {}) => {
  const context = await browser.newContext({ viewport: { width: 900, height: 600 }, ...options });
  const page = await context.newPage();
  page.on("pageerror", (error) => check(false, "no page errors", String(error)));
  await page.route("**/page-glue.fun", (route) =>
    route.fulfill({ path: path.join(FIXTURE, "game.fun") })
  );
  // Headless Chromium refuses pointer lock, so act it out.
  await page.addInitScript(() => {
    let locked = null;
    const lock = (element) => {
      locked = element;
      document.dispatchEvent(new Event("pointerlockchange"));
    };
    Object.defineProperty(document, "pointerLockElement", { get: () => locked });
    Element.prototype.requestPointerLock = function () { lock(this); };
    document.exitPointerLock = () => lock(null);
  });
  await page.goto(url);
  await page.waitForFunction(() => window.__state?.().frame > 5, null, { timeout: 40000 });
  return page;
};
const model = (page) => page.evaluate(() => window.__state().model);
/** The model once `ok` holds for it, or as it is after a few seconds. */
const until = async (page, ok) => {
  let now = await model(page);
  for (let i = 0; i < 60 && !ok(now); i++) {
    await sleep(50);
    now = await model(page);
  }
  return now;
};
const expectModel = async (page, ok, what) => {
  const now = await until(page, ok);
  check(ok(now), what, JSON.stringify(now));
};
/** Does the page show this hint? */
const hints = (page, text) =>
  page.locator("#capture-hint.visible", { hasText: text }).waitFor({ timeout: 3000 }).then(
    () => true,
    () => false
  );
/** Where on the page a point of the canvas is. */
const at = async (page, x, y) => {
  const box = await page.locator("#canvas").boundingBox();
  return [box.x + x, box.y + y];
};
const shot = async (page, name) => {
  if (SHOTS) await page.screenshot({ path: path.join(SHOTS, `${name.replaceAll(" ", "-")}.png`) });
};
// In canvas CSS pixels, from the fixture's panel in the top left.
const BUTTON = [60, 25];
const FIELD = [60, 50];
const EMPTY = [700, 450];

for (const [name, url] of await pages("captured")) {
  // As served: what the CLI embeds, not what the checkout holds.
  const html = await (await fetch(url)).text();
  check(html.includes('from "./page-glue.js"'), `${name} imports page-glue.js`);
  const own = html.match(/functor_lang_(key_event|mouse|touch|ui_|webview|viewer|pick|state)\w*/g);
  check(!own, `${name} has no glue of its own`, own?.[0]);

  const page = await open(url);
  const start = await model(page);
  await page.keyboard.press("w");
  await page.keyboard.press("F2");
  await expectModel(page, (m) => m.keys === 2, `${name}: keys reach the game`);

  await page.mouse.move(...(await at(page, ...EMPTY)));
  await page.mouse.wheel(0, 100);
  await page.mouse.down();
  await page.mouse.up();
  check(await hints(page, "Press 🖱 mouse"), `${name}: a click says how to play with the mouse`);
  await sleep(200);
  const free = await model(page);
  check(
    free.x === start.x && free.left === 0 && free.wheel === 0,
    `${name}: a free mouse isn't the game's`,
    JSON.stringify(free)
  );

  await page.locator("#mouselook").click();
  check(await hints(page, "Press Esc"), `${name}: capturing it says how to get it back`);
  await page.evaluate(() => {
    const move = { movementX: 30, movementY: -10, bubbles: true };
    document.dispatchEvent(new MouseEvent("mousemove", move));
    document.dispatchEvent(new MouseEvent("mousemove", move));
  });
  await expectModel(page, (m) => m.x === 60 && m.y === -20, `${name}: a captured mouse looks around`);
  await page.mouse.move(...(await at(page, ...EMPTY)));
  await page.mouse.down();
  await page.mouse.up();
  await page.mouse.wheel(0, 100);
  await expectModel(page, (m) => m.left === 1 && m.wheel === 1, `${name}: and clicks and scrolls`);
  await page.evaluate(() => document.exitPointerLock());

  await page.mouse.move(...(await at(page, ...BUTTON)));
  await sleep(200);
  await page.mouse.click(...(await at(page, ...BUTTON)));
  await expectModel(page, (m) => m.hits === 1, `${name}: a Ui.button is pressed`);
  const { keys } = await model(page);
  await page.mouse.click(...(await at(page, ...FIELD)));
  await sleep(300);
  await page.keyboard.type("Ada", { delay: 80 });
  await expectModel(page, (m) => m.name === "Ada" && m.keys === keys, `${name}: a Ui.textInput is typed in`);
  const field = page.locator("#webview input");
  await field.click();
  const original = await field.elementHandle();
  await page.keyboard.type("Bob", { delay: 150 });
  await expectModel(page, (m) => m.title === "Bob", `${name}: the field echoes edits`);
  await page.waitForFunction(() =>
    document.querySelector("#webview").shadowRoot.querySelector("input").getAttribute("value") === "Bob");
  check(await original.evaluate(el => el.isConnected && el.getRootNode().activeElement === el),
    `${name}: the same webview input keeps focus through echoes`);
  await page.locator("#webview button", { hasText: "web" }).click();
  await expectModel(
    page,
    (m) => m.title === "Bob" && m.webHits === 1 && m.keys === keys,
    `${name}: the webview's field and button work`
  );
  await shot(page, `${name} disabled`);
  // The browser swallows the first click; the second reaches the runtime.
  const off = page.locator("#webview button", { hasText: "off" });
  await off.click({ force: true });
  await off.evaluate((button) => {
    button.disabled = false;
    button.click();
  });
  await sleep(300);
  check((await model(page)).webHits === 1, `${name}: a disabled webview button is refused`);
  await shot(page, `${name} desktop`);

  {
    // An editor's push is answered by its id.
    const answer = await page.evaluate(
      (source) =>
        new Promise((done) => {
          setTimeout(done, 10000, {});
          window.addEventListener("message", ({ data }) => {
            if (data?.type === "functor-lang-set-source-result") done(data);
          });
          window.postMessage({ type: "functor-lang-set-source", source, id: 7 }, "*");
        }),
      readFileSync(path.join(FIXTURE, "game.fun"), "utf8")
    );
    check(answer.ok && answer.id === 7, `${name}: a pushed edit is answered`, JSON.stringify(answer));
    check((await model(page)).name === "Ada", `${name}: and keeps the game's state`);
  }
  await page.context().close();

  // A phone, where the first finger's drag is the mouse.
  const phone = await open(url, {
    viewport: { width: 390, height: 844 },
    hasTouch: true,
    isMobile: true,
  });
  const cdp = await phone.context().newCDPSession(phone);
  const touch = (type, ...points) =>
    cdp.send("Input.dispatchTouchEvent", {
      type,
      touchPoints: points.map(([x, y], id) => ({ x, y, id })),
    });
  await sleep(300);
  check(await phone.locator("#mouselook").isHidden(), `${name}: a phone has no mouse button`);
  const [x, y] = await at(phone, 200, 600);
  await touch("touchStart", [x, y]);
  await expectModel(phone, (m) => m.fingers === 1, `${name}: a finger reaches the game`);
  await touch("touchMove", [x + 20, y]);
  await touch("touchMove", [x + 50, y]);
  await expectModel(phone, (m) => m.x === 100, `${name}: dragging it looks around`);
  await phone.evaluate(() => window.dispatchEvent(new Event("blur")));
  await expectModel(phone, (m) => m.fingers === 0, `${name}: losing the focus lets go`);
  await touch("touchMove", [x + 90, y]);
  await sleep(300);
  const after = await model(phone);
  check(after.fingers === 0 && after.x === 100, `${name}: for good`, JSON.stringify(after));
  await touch("touchEnd");
  await shot(phone, `${name} mobile`);
  await phone.context().close();
}

for (const [name, url] of await pages("visible")) {
  const page = await open(url);
  await page.mouse.move(...(await at(page, ...EMPTY)));
  await expectModel(
    page,
    (m) => m.x === EMPTY[0] && m.y === EMPTY[1],
    `${name}, visible: the game follows the pointer`
  );
  await page.mouse.down();
  await page.mouse.up();
  await page.mouse.wheel(0, 100);
  await expectModel(page, (m) => m.left === 1 && m.wheel === 1, `${name}, visible: clicks and scrolls`);
  await page.mouse.move(...(await at(page, ...EMPTY)));
  await page.evaluate(() => {
    for (const type of ["wheel", "contextmenu"])
      window.addEventListener(type, (e) => (window[`__${type}`] = e.defaultPrevented));
  });
  await page.locator("#webview input").click({ button: "right" });
  await page.locator("#webview input").click({ button: "middle" });
  await page.mouse.wheel(0, 100);
  await expectModel(
    page,
    (m) => m.right === 1 && m.middle === 1 && m.wheel === 2,
    `${name}, visible: the webview leaves it right, middle and wheel`
  );
  check(await page.evaluate(() => window.__contextmenu), `${name}, visible: with no context menu`);
  await page.mouse.move(...(await at(page, ...BUTTON)));
  await sleep(200);
  await page.mouse.down();
  await page.mouse.up();
  await expectModel(page, (m) => m.hits === 1, `${name}, visible: a Ui.button is pressed`);
  check((await model(page)).left === 1, `${name}, visible: and that press isn't the game's too`);
  await page.mouse.move(...(await at(page, ...EMPTY)));
  await sleep(200);
  // No frame between the move and the press.
  await page.evaluate(([x, y]) => {
    const canvas = document.getElementById("canvas");
    for (const type of ["mousemove", "mousedown", "mouseup"])
      canvas.dispatchEvent(new MouseEvent(type, { clientX: x, clientY: y, bubbles: true }));
  }, await at(page, ...BUTTON));
  await expectModel(
    page,
    (m) => m.hits === 2 && m.left === 2,
    `${name}, visible: a click quicker than a frame is the button's and the game's`
  );
  // A pen, even one that hovers first.
  const cdp = await page.context().newCDPSession(page);
  const [x, y] = await at(page, ...BUTTON);
  const pen = (type, rest) =>
    cdp.send("Input.dispatchMouseEvent", { type, x, y, pointerType: "pen", ...rest });
  await pen("mouseMoved");
  await sleep(200);
  await pen("mousePressed", { button: "left", buttons: 1, clickCount: 1 });
  await pen("mouseReleased", { button: "left", clickCount: 1 });
  await expectModel(page, (m) => m.hits === 3 && m.left === 3, `${name}, visible: so is a pen's`);

  await page.mouse.click(450, 20, { button: "right" });
  await expectModel(page, (m) => m.right === 2, `${name}, visible: a right click on the scrubber is the game's`);

  await page.mouse.move(...(await at(page, ...FIELD)));
  await sleep(200);
  await page.mouse.click(...(await at(page, ...FIELD)));
  await sleep(200);
  await page.keyboard.type("A");
  await expectModel(page, (m) => m.name === "A", `${name}, visible: a Ui.textInput is typed in`);
  await page.mouse.move(...(await at(page, ...EMPTY)));
  await sleep(200);
  await page.mouse.click(...(await at(page, ...EMPTY)));
  await sleep(200);
  await page.keyboard.press("w");
  await expectModel(page, (m) => m.keys === 1 && m.name === "A", `${name}, visible: a click beside it gives the game the keys`);

  // A stand-in for the runtime's error panel.
  await page.evaluate(() => {
    const panel = document.createElement("div");
    panel.id = "functor-lang-error";
    panel.style.cssText = "position:fixed;top:300px;left:0;width:200px;height:100px;overflow:auto;z-index:99";
    panel.append(Object.assign(document.createElement("p"), { style: "height:900px;pointer-events:none" }));
    document.body.append(panel);
  });
  const { wheel, right } = await model(page);
  await page.mouse.move(100, 350);
  await page.mouse.wheel(0, 100);
  await page.mouse.click(100, 350, { button: "right" });
  await sleep(300);
  const read = await page.evaluate(() => ({
    scrolled: document.getElementById("functor-lang-error").scrollTop,
    menu: !window.__contextmenu,
  }));
  const kept = await model(page);
  check(
    read.scrolled > 0 && read.menu && kept.wheel === wheel && kept.right === right,
    `${name}, visible: the error panel scrolls and has its menu`,
    JSON.stringify([read, kept])
  );
  await page.context().close();

  const phone = await open(url, {
    viewport: { width: 390, height: 844 },
    hasTouch: true,
    isMobile: true,
  });
  await phone.touchscreen.tap(...(await at(phone, ...BUTTON)));
  await expectModel(phone, (m) => m.hits === 1 && m.left === 1, `${name}, visible: a tap is a Ui.button's and the game's`);
  await phone.touchscreen.tap(...(await at(phone, ...BUTTON)));
  await expectModel(phone, (m) => m.hits === 2 && m.left === 2, `${name}, visible: so is a second`);
  await phone.touchscreen.tap(...(await at(phone, 200, 600)));
  await expectModel(phone, (m) => m.left === 3 && m.hits === 2, `${name}, visible: a tap beside it is the game's`);
  await phone.context().close();
}

// A decorative embed (the landing page's games) leaves scrolling to its page.
{
  const page = await open(`${BASE}/player.html?game=page-glue.fun&cursor=visible&touch=passive`, { hasTouch: true });
  await page.mouse.move(...(await at(page, ...EMPTY)));
  await page.evaluate(() =>
    window.addEventListener("wheel", (e) => (window.__scrolls = !e.defaultPrevented))
  );
  await page.mouse.wheel(0, 100);
  await sleep(300);
  check(
    (await page.evaluate(() => window.__scrolls)) && (await model(page)).wheel === 0,
    "a passive embed's wheel scrolls the page"
  );
  const cdp = await page.context().newCDPSession(page);
  const [x, y] = await at(page, ...EMPTY);
  await cdp.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: [{ x, y }] });
  await sleep(300);
  check(
    (await model(page)).fingers === 0 &&
      (await page.locator("#canvas").evaluate((canvas) => canvas.style.touchAction)) === "pan-y",
    "and so does a swipe"
  );
  await page.context().close();
}

for (const server of servers) server.close();
rmSync(temp, { recursive: true });
await finish();
