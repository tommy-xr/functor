// Switching what an editor page holds — files, samples, share links — must not
// leave the last thing behind:
//
//   1. undo stays inside the file it belongs to, and Reset can be undone;
//   2. a sample picked with the mouse hands the keyboard to the game;
//   3. picking a sample and going back to the shared project works, and the URL
//      follows, so a reload opens what the page shows;
//   4. a second share link opened in the same tab opens;
//   5. a program that doesn't load says so, and runs once it is fixed;
//   6. Back leaves the sandbox, however many samples were opened in it;
//   7. a sample's edits are there when it is picked again, until Reset;
//   8. a click on a game that needs the mouse says how to give it, and on a
//      phone a finger turns instead;
//   9. a sample that leaves some models out opens with no warning about them.
//
// Run manually (needs the web-runtime wasm bundle):
//
//   wasm-pack build runtime/functor-runtime-web --target=web   # once
//   node e2e/sandbox-switching.mjs
import { decodeShare, encodeShare } from "../site/src/share-link.ts";
import { pick, picked, startSite } from "./site-harness.mjs";

const { BASE, browser, check, comes, live, finish } = await startSite(
  Number(process.env.FUNCTOR_SWITCHING_PORT ?? 8131)
);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const open = async (path) => {
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  await page.goto(`${BASE}/${path}`);
  return page;
};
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

  await pick(page, "platformer");
  check(
    await comes(page, () => window.__sandbox.files().active.includes("platformer")),
    "a picked sample loads"
  );
  await live(page);
  const platformer = await source(page);
  await undo(page, 3);
  check((await source(page)) === platformer, "undo doesn't bring back the last sample");

  // Clicking a game that shows the cursor gives it the keys.
  await pick(page, "flappy");
  check(
    await comes(page, () => window.__sandbox.files().active.includes("flappy")),
    "a game that shows the cursor loads"
  );
  await live(page);
  const flappy = page.frames().find((frame) => frame.url().includes("player.html"));
  await flappy.evaluate(() => {
    // The player takes a game's keys from the page.
    window.addEventListener("keydown", (event) => {
      if (event.defaultPrevented) window.__seen = event.code;
    });
  });
  for (const button of ["left", "right"]) {
    await page.focus("#share");
    await page.click("#player", { button });
    await comes(page, () => document.activeElement?.id === "player", null, 3000);
    await flappy.evaluate(() => (window.__seen = ""));
    await page.keyboard.press("KeyW");
    const seen = await flappy.evaluate(() => window.__seen);
    check(seen === "KeyW", `a ${button} click on the game gives it the keyboard`, seen);
  }

  await pick(page, "asteroids");
  await comes(page, () => window.__sandbox.files().active.includes("asteroids"));
  await live(page);
  const game = page.frames().find((frame) => frame.url().includes("player.html"));
  await game.evaluate(() => {
    window.addEventListener("keydown", (event) => (window.__seen = event.key), true);
  });
  await page.keyboard.press("ArrowDown");
  check(
    (await game.evaluate(() => window.__seen)) === "ArrowDown" &&
      (await picked(page)) === "asteroids",
    "after a pick, the arrows go to the game"
  );
  await type(page, "// kept\n");
  await pick(page, "asteroids");
  await sleep(1500); // time enough to fetch and restart
  check(
    (await game.evaluate(() => window.__seen).catch(() => "")) === "ArrowDown" &&
      (await source(page)).startsWith("// kept"),
    "picking the open game changes nothing"
  );
  // By keyboard: open the chooser, and take the card with the focus.
  await page.focus("#example-picker");
  await page.keyboard.press("Enter");
  check(
    (await page.evaluate(() => document.activeElement.value)) === "asteroids",
    "the chooser opens at the open game"
  );
  await page.keyboard.press("Tab"); // the card after it is Platformer
  await page.keyboard.press("Enter");
  check(
    await comes(page, () => window.__sandbox.files().active.includes("platformer")),
    "a pick by keyboard loads"
  );
  check(
    await page.evaluate(
      () => !document.querySelector("#games").open && document.activeElement.tagName === "IFRAME"
    ),
    "and closes the chooser, with the keys in the game"
  );
  await page.click("#example-picker");
  await page.keyboard.press("Escape");
  check(
    await page.evaluate(() => !document.querySelector("#games").open),
    "Escape closes the chooser"
  );
  await page.click("#example-picker");
  const panel = await page.locator("#games").boundingBox();
  await page.mouse.click(panel.x + 8, panel.y + 200);
  check(
    await page.evaluate(() => document.querySelector("#games").open),
    "a click in its margin doesn't"
  );
  await page.mouse.click(5, 5);
  check(
    await page.evaluate(() => !document.querySelector("#games").open),
    "and one outside it does"
  );
  const pictures = await page.$$eval("#games img", (all) =>
    Promise.all(all.map(({ src }) => fetch(src).then(({ ok }) => ok || src)))
  );
  check(
    pictures.length > 20 && pictures.every((ok) => ok === true),
    "every example has its picture",
    pictures.filter((ok) => ok !== true).join(", ")
  );

  // Edits taken back before a Reset stay gone after it.
  await pick(page, "asteroids");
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
  await pick(page, "platformer");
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
  await pick(page, "platformer");
  await comes(page, () => window.__sandbox.files().active.includes("platformer"));
  check(!page.url().includes("#code="), "picking a sample drops the link from the URL");
  await pick(page, "__inline");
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
  await page.route("**/examples/orbit.fun", async (route) => {
    await sleep(1000);
    await route.continue();
  });
  await pick(page, "orbit");
  await page.click("#share");
  await comes(page, () => window.location.hash.includes("code="));
  await page.reload();
  await comes(page, () => window.__sandbox?.source());
  const orbit = await (await fetch(`${BASE}/examples/orbit.fun`)).text();
  check((await source(page)) === orbit, "Share right after a pick shares the picked sample");

  // Picking yet another sample drops that Share.
  const shared = () => page.evaluate(() => window.location.hash.includes("code="));
  await pick(page, "counter");
  await pick(page, "orbit");
  await page.click("#share");
  await pick(page, "counter");
  await sleep(2500);
  check(!(await shared()), "a pick after Share drops it");

  // So does a sample that can't be fetched: the page still holds the old one.
  await page.route("**/examples/primitives.fun", (route) => route.fulfill({ status: 500 }));
  await pick(page, "primitives");
  await page.click("#share");
  await sleep(1500);
  check(
    (await page.textContent("#share")).includes("can't share"),
    "Share says so when the sample failed to load"
  );
  check(!(await shared()), "Share doesn't pass off the old sample as one that failed to load");
  await page.close();
}

// --- 5. The visitor's game, reloaded with a program that doesn't parse. -----------------
{
  const page = await open("sandbox.html?example=my-game");
  check(await live(page), "it loads");
  page.on("dialog", (dialog) => dialog.accept());
  await page.click(".file-row >> text=palette.fun");
  await undo(page, 3);
  check(
    await page.evaluate(() => {
      return window.__sandbox.source().includes("let glow");
    }),
    "undo in a newly opened file leaves it alone"
  );
  await page.evaluate(() => window.__sandbox.setSource("let glow =\n"));
  await comes(page, () => window.__sandbox.status().state === "error");
  await page.reload();
  check(
    await comes(page, () => window.__sandbox?.status().state === "error"),
    "a program that doesn't load says so"
  );
  const { message } = await page.evaluate(() => window.__sandbox.status());
  check(message.includes("palette.fun"), "and says where", message);
  await page.click(".statusbar >> text=output");
  await sleep(300);
  const said = await page.evaluate(
    () => document.querySelector("#statusbar").innerText.split("cannot load palette.fun").length - 1
  );
  check(said === 1, "once in the Output panel", `${said} times`);
  await page.evaluate(() => window.__sandbox.setSource("let glow = 0.5\nlet ground = 0.2\n"));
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
  await page.evaluate(() => window.__sandbox.setSource("let glow =\n"));
  await comes(page, () => window.__sandbox.status().state === "error");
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
  await comes(page, () => window.__sandbox);
  await page.evaluate(() => window.__sandbox.setSource("let glow = 0.5\nlet ground = 0.2\n"));
  check(await live(page), "a fix typed while it loads runs too");
  await page.unroute("**/functor_runtime_web_bg.wasm");

  await page.evaluate((url) => (window.location.href = url), await link("linked", "sandbox.html"));
  check(
    await comes(page, () => window.__sandbox?.source().includes("// linked"), null, 8000),
    "a share link opens over it"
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
  const url = await link("slow link", "sandbox.html");
  await slow.goto(url);
  await slow.click("#share");
  await comes(slow, () => window.__sandbox?.source().includes("// slow link"));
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

// --- 6. Samples add no steps to the browser's history. ------------------------
{
  const page = await open("index.html");
  await page.goto(`${BASE}/sandbox.html?example=counter#clients=2`);
  /** Every pane's player is a new page, and the sample it plays runs. */
  const fresh = async (id, act) => {
    await page.evaluate(() => {
      for (const frame of document.querySelectorAll("#player, .mp-pane iframe"))
        if (frame.contentWindow) frame.contentWindow.old = true;
    });
    await act();
    return (await comes(page, (id) =>
      window.__sandbox.files().paths[0].includes(id) &&
      [...document.querySelectorAll("#player, .mp-pane iframe")].every((frame) => !frame.contentWindow.old), id)) &&
      (await live(page));
  };
  const panes = () => page.locator("#player, .mp-pane iframe").count();
  check(await live(page), "a sample loads after another page");
  check(await fresh("netpong", () => pick(page, "netpong")), "a second one does");
  check((await panes()) === 3, "with two clients and a server", String(await panes()));
  check(await fresh("netpong", () => page.click("#reset")), "Reset starts them again");
  check((await panes()) === 3, "all three", String(await panes()));
  check(await fresh("bounce", () => pick(page, "bounce")), "a third sample loads");
  await page.goBack();
  check(new URL(page.url()).pathname.replace("/index.html", "/") === "/", "Back returns to the first page", page.url());
  await page.goForward();
  check((await live(page)) && (await picked(page)) === "bounce", "and Forward to the last sample");
  await page.close();
}

// --- 7. Edits outlast a look at another sample. -------------------------------
{
  const page = await open("sandbox.html?example=counter");
  check(await live(page), "counter loads");
  const original = await source(page);
  const visit = async (id, text) => {
    await pick(page, id);
    return (await comes(page, (id) => window.__sandbox.files().paths[0].includes(id), id)) &&
      (await live(page)) && (text === undefined || (await source(page)) === text);
  };
  await type(page, "// mine\n");
  const mine = await source(page);
  check(await visit("bounce"), "another sample opens");
  check(await visit("counter", mine), "the first still has its edit");
  await page.click("#reset");
  check(await comes(page, (t) => window.__sandbox.source() === t, original), "Reset takes it out");
  check((await visit("bounce")) && (await visit("counter", original)), "for good");

  // Typed while the next sample is still on its way.
  let route;
  await page.route("**/examples/bounce.fun", (held) => (route = held));
  await pick(page, "bounce");
  for (let i = 0; !route && i < 200; i++) await sleep(50);
  if (!route) throw new Error("the page never asked for bounce.fun");
  await type(page, "// late\n");
  const late = await source(page);
  await route.continue();
  await page.unroute("**/examples/bounce.fun");
  check(late.startsWith("// late") && (await comes(page, () => window.__sandbox.files().paths[0].includes("bounce"))), "a slow sample opens");
  check((await live(page)) && (await visit("counter", late)), "what was typed while it loaded is kept");

  // A Reset that can't reach the site changes nothing.
  await page.route("**/examples/counter.fun", (refused) => refused.fulfill({ status: 503 }));
  await page.click("#reset");
  check(await comes(page, () => window.__sandbox.status().state === "error"), "a Reset can fail");
  await page.unroute("**/examples/counter.fun");
  check((await visit("bounce")) && (await visit("counter", late)), "and leaves the edits");
  await page.route("**/examples/counter.fun", (lost) => lost.abort());
  const lost = page.waitForEvent("requestfailed");
  await page.click("#reset");
  await lost;
  await page.unroute("**/examples/counter.fun");
  check((await visit("bounce")) && (await visit("counter", late)), "so does one with no connection");
  let answer;
  await page.route("**/examples/counter.fun", (held) => (answer = held));
  const asked = page.waitForRequest("**/examples/counter.fun");
  await page.click("#reset");
  await asked;
  const left = await visit("bounce");
  const answered = page.waitForResponse("**/examples/counter.fun");
  await answer.continue();
  await (await answered).finished();
  await page.unroute("**/examples/counter.fun");
  await sleep(300);
  const still = await page.evaluate(() => window.__sandbox.files().paths[0].includes("bounce"));
  check(left && still, "a Reset answered late leaves the sample picked since");
  check(await visit("counter", late), "and the edits");
  await page.close();
}

// --- 8. The mouse. ------------------------------------------------------------
{
  const page = await open("sandbox.html?example=shooting-range");
  check(await live(page), "a game for the mouse loads");
  const player = page.frameLocator("#player");
  await player.locator("#mouselook").waitFor();
  await player.locator("#canvas").click();
  check(
    await player.locator("#capture-hint.visible", { hasText: "Press 🖱 mouse" }).waitFor({ timeout: 5000 }).then(() => true, () => false),
    "a click on it says how to give it the mouse"
  );
  await page.close();

  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true });
  const phone = await context.newPage();
  await phone.goto(`${BASE}/sandbox.html?example=shooting-range`);
  check(await live(phone), "it loads on a phone");
  const yaw = () => phone.evaluate(() => document.getElementById("player").contentWindow.__state().model.yaw);
  const before = await yaw();
  const { x, y, width, height } = await phone.locator("#player").boundingBox();
  const touch = await context.newCDPSession(phone);
  const at = (part) => [{ x: x + width * part, y: y + height * 0.5 }];
  await touch.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: at(0.3) });
  for (const part of [0.4, 0.5, 0.6, 0.7]) await touch.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: at(part) });
  await touch.send("Input.dispatchTouchEvent", { type: "touchEnd", touchPoints: [] });
  await sleep(500);
  const after = await yaw();
  check(before - after > 0.4, "dragging a finger turns", `${before} to ${after}`);
  check(await phone.frameLocator("#player").locator("#mouselook").isHidden(), "with no mouse to ask for");
  const two = (part) => [{ ...at(0.5)[0], id: 0 }, { x: x + width * part, y: y + height * 0.7, id: 1 }];
  await touch.send("Input.dispatchTouchEvent", { type: "touchStart", touchPoints: two(0.2) });
  for (const part of [0.4, 0.6, 0.8]) await touch.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: two(part) });
  await sleep(500);
  check((await yaw()) === after, "a second finger doesn't", `${after} to ${await yaw()}`);
  // The page forgets its fingers when it loses the focus.
  await phone.evaluate(() => document.getElementById("player").contentWindow.dispatchEvent(new Event("blur")));
  for (const part of [0.6, 0.7, 0.8])
    await touch.send("Input.dispatchTouchEvent", { type: "touchMove", touchPoints: [{ ...at(part)[0], id: 0 }, two(0.8)[1]] });
  await sleep(500);
  check((await yaw()) === after, "nor does a finger from before a blur", `${after} to ${await yaw()}`);
  await context.close();
}

// --- 9. Models left out. --------------------------------------------------------
{
  const page = await open("sandbox.html?example=night-terrain");
  check(await live(page), "Night forest loads");
  await sleep(1500);
  check((await page.locator(".share-banner-text").count()) === 0, "with no warning");
  const advice = page.locator(".share-banner-text");
  await page.click("#share");
  const warned = await advice.filter({ hasText: "won't travel" }).waitFor({ timeout: 60000 }).then(() => true, () => false);
  check(warned, "until it is shared", await page.textContent("#share"));
  await pick(page, "counter");
  check(await comes(page, () => !document.querySelector(".share-banner-text")?.textContent), "and another sample drops it");
  await page.close();
}

await finish();
