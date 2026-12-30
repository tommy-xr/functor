// Path evidence (D38): the predicted path before and after a task's change,
// on the review card and the task page, against the fake agent in a
// throwaway copy of examples/platformer with its jump weakened to 8.0.
//
// Without a GPU (CI) sessions run headless, so no paths are taken: a run's
// card shows none. The card and page are then checked on a stored task
// carrying the committed captures: the overlay, its alt text, the larger
// view and its keyboard, the page's pair and a withheld reason, at 1440×900
// and 700×900.
//
// FUNCTOR_APP_GPU=1 (with FUNCTOR_BIN a functor built from this checkout)
// adds the real thing on hidden sessions. The game is driven over its debug
// server with the same inputs on the same steps each time, then paused on
// frame 5, before the jump:
// - 8.0 → 16.0: both paths are taken, match the goldens, and only the new
//   one arcs over the gap; the user's session stays on its frame. Then both
//   are looked at over the game, and the change is kept from there.
// - a comment, 20 s into the game: the paths are the same, so none show; the page says so.
// - a broken baseline the agent fixes: none show; the page says why.
//
//   npm run test:app-ui
//   UPDATE_GOLDENS=1 FUNCTOR_APP_GPU=1 FUNCTOR_BIN=target/release/functor node app/ui/e2e/paths.mjs
//
// APP_UI_SHOTS=<dir> saves stills of the card, the larger view and the page.
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { chromium, expect } from "@playwright/test";
import {
  RELEASE_HINT,
  clock,
  difference,
  FUNCTOR,
  fromView,
  gameHome,
  git,
  openView,
  ROOT,
  requireBuilt,
  setJump,
  shot,
  startServer,
  stopServer,
  storePaths,
  tempProject,
  watchErrors,
  watchState,
} from "./app.mjs";

const GPU = process.env.FUNCTOR_APP_GPU === "1";
const FIXTURES = `${ROOT}app/ui/e2e/fixtures`;
const GOLDEN = `${ROOT}app/ui/e2e/golden`;
// Above the gap (as in transport.mjs): only an arc that clears it passes there.
const ARC = [0.4, 0.17, 0.6, 0.38];
const ASK = "Make the jump clear the gap";

requireBuilt();

/** A committed copy of the platformer whose jump is 8.0 (the example ships 13.0). */
function platformer() {
  const dir = tempProject("examples/platformer");
  setJump(dir, "13.0", "8.0 ");
  git(dir, "commit", "-qam", "weak jump");
  return dir;
}

const post = async (url, path, body) => {
  const r = await fetch(url + path, { method: "POST", body: JSON.stringify(body) });
  if (!r.ok) throw new Error(`POST ${path}: ${r.status} ${await r.text()}`);
};

/** `frames` steps of 1/60 s, landed. */
async function advance(url, frames) {
  await post(url, "/time", { type: "advance", dts: 1 / 60, frames });
  await expect.poll(async () => (await (await fetch(`${url}/state?model=0`)).json()).pending_steps).toBe(0);
}

/**
 * The same run every time: Right held from step 1, a jump on step 11
 * (short of the edge) that falls in at 8.0, Right let go on step 112, long
 * after a 16.0 jump lands; then back to frame 5, before the jump. All of it
 * after `idle` steps, moved a little at the start of them.
 */
async function play(url, idle) {
  const key = (key, down) => post(url, "/input", { type: "key", key, down });
  if (idle) {
    await key("Right", true);
    await advance(url, 15);
    await key("Right", false);
    await advance(url, idle - 15);
  }
  await key("Right", true);
  await advance(url, 10);
  await key("Up", true);
  await advance(url, 1);
  await key("Up", false);
  await advance(url, 100);
  await key("Right", false);
  await advance(url, 10);
  await post(url, "/seek", { frame: idle + 5 });
  await expect.poll(async () => (await clock(url)).frame).toBe(idle + 5);
}

/** Opens the only task's page from the Tasks pane, on its Captures tab (the change waits). */
async function openTask(page) {
  const pane = page.getByRole("complementary", { name: "Tasks" });
  await openView(page, "Tasks");
  await pane.getByTestId("task-row").first().click();
  await page.getByTestId("task-page").getByRole("tab", { name: "Captures" }).click();
}

/** The card and page without a GPU: none from a run, then a stored pair and a stored reason. */
async function stored(browser) {
  const dir = platformer();
  let server = await startServer(0, { dir, fakeAgent: `${FIXTURES}/paths-jump.jsonl` });
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  const errors = watchErrors(page);
  const dock = page.locator(".chat");
  const card = dock.getByTestId("review-card");
  try {
    await page.goto(server.url);
    const input = dock.getByLabel("Message the agent");
    await input.fill(ASK);
    await input.press("Enter");
    await expect(card).toBeVisible({ timeout: 20_000 });
    // Headless sessions draw nothing: no paths are taken.
    await page.waitForTimeout(500);
    await expect(card.getByTestId("paths-card")).toHaveCount(0);
    await expect(card.getByTestId("paths-taking")).toHaveCount(0);

    // The same task, stored with the committed captures.
    // Off the page first, so it does not try to reconnect to the stopped app.
    await page.goto("about:blank");
    await stopServer(server);
    const { file, saved } = storePaths(server.home);
    server = await startServer(server.port, { dir, home: server.home, token: server.token });

    for (const [width, height] of [
      [1440, 900],
      [700, 900],
    ]) {
      await page.setViewportSize({ width, height });
      await page.goto("about:blank");
      await page.goto(server.url);
      const paths = card.getByTestId("paths-card");
      await expect(paths).toBeVisible({ timeout: 20_000 });
      // Both renders, overlaid: the old one faint.
      const imgs = paths.locator("img");
      await expect(imgs).toHaveCount(2);
      await expect(imgs.nth(0)).toHaveAttribute("alt", "Predicted path after the change, from frame 5, replaying the same 121 recorded input steps");
      await expect(imgs.nth(1)).toHaveAttribute("alt", "Predicted path before the change, from frame 5, replaying the same 121 recorded input steps");
      await expect.poll(() => imgs.evaluateAll((els) => els.every((i) => i.complete && i.naturalWidth > 0))).toBe(true);
      expect(await imgs.nth(1).evaluate((i) => getComputedStyle(i).opacity)).toBe("0.3");
      await expect(paths).toContainText("Predicted from frame 5, replaying the same 121 recorded input steps.");
      await expect(paths).toContainText("overlaid");
      const box = await paths.locator(".paths-overlay").boundingBox();
      expect(box.width, "fills the card").toBeGreaterThan(200);
      await paths.scrollIntoViewIfNeeded();
      await shot(page, `paths-card-${width}`);

      // The larger view: side by side, Escape closes and focus returns.
      const open = paths.getByRole("button", { name: /open larger/ });
      // By keyboard (a click keeps the composer's focus, as the chat's buttons do).
      await open.focus();
      await page.keyboard.press("Enter");
      const dialog = page.getByRole("dialog", { name: "Predicted path" });
      await expect(dialog).toBeVisible();
      await expect(dialog.getByRole("img", { name: /^Predicted path before the change/ })).toBeVisible();
      await expect(dialog.getByRole("img", { name: /^Predicted path after the change/ })).toBeVisible();
      await expect(dialog.getByRole("button", { name: "Close" })).toBeFocused();
      expect(await dialog.evaluate((d) => d.matches(":modal")), "modal: the page behind is inert").toBe(true);
      await shot(page, `paths-dialog-${width}`);
      await page.keyboard.press("Escape");
      await expect(dialog).toHaveCount(0);
      await expect(open).toBeFocused();
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "no horizontal scroll").toBe(true);

      // The task page's Captures tab: the pair, side by side.
      await openTask(page);
      const section = page.getByTestId("paths-section");
      await expect(section).toBeVisible();
      await expect(section.getByRole("img")).toHaveCount(2);
      await expect(section).toContainText("Before the change");
      await expect(section).toContainText("After the change");
      await section.scrollIntoViewIfNeeded();
      await shot(page, `paths-page-${width}`);
      await section.getByRole("button", { name: /open larger/ }).click();
      await expect(dialog).toBeVisible();
      await dialog.getByRole("button", { name: "Close" }).click();
      await expect(dialog).toHaveCount(0);
    }

    // The game in a window of its own has the bar, but no message to point for.
    if (FUNCTOR) {
      await page.setViewportSize({ width: 1440, height: 900 });
      await page.goto("about:blank");
      await page.goto(server.url);
      await page.getByRole("button", { name: "Back to game" }).click();
      await expect(page.getByTestId("review-bar")).toBeVisible({ timeout: 20_000 });
      const [win] = await Promise.all([page.waitForEvent("popup"), fromView(page, "Pop out")]);
      await win.getByTestId("review-bar").getByRole("button", { name: "Both", exact: true }).click();
      await expect(win.getByTestId("compare-pictures").locator("img:visible")).toHaveCount(2);
      await expect(win.getByRole("button", { name: "Point", exact: true })).toHaveCount(0);
      await shot(win, "compare-window");
      await win.getByRole("button", { name: "Dock back" }).click();
      await expect.poll(() => win.isClosed()).toBe(true);
    }

    // A reason recorded instead: none on the card, the reason on the page.
    // Off the page first, so it does not try to reconnect to the stopped app.
    await page.goto("about:blank");
    await stopServer(server);
    saved.task.evidence.state = { kind: "withheld", reason: "the old code: the game did not load or replay: error: x" };
    writeFileSync(file, JSON.stringify(saved));
    server = await startServer(server.port, { dir, home: server.home, token: server.token });
    await page.goto(server.url);
    await expect(card).toBeVisible({ timeout: 20_000 });
    await expect(card.getByTestId("paths-card")).toHaveCount(0);
    await openTask(page);
    await expect(page.getByTestId("paths-note")).toHaveText(
      "No predicted path: the old code: the game did not load or replay: error: x.",
    );
    expect(errors, "console errors").toEqual([]);
    console.log("ok: paths (stored)");
  } finally {
    await page.close();
    await stopServer(server);
  }
}

/**
 * One run on a hidden session: the game played, `idle` steps in, and paused on frame 5 of that,
 * `prepare(dir)` (an edit before asking), then `fixture`'s run; resolves with
 * the task once its paths are settled, the server and the page.
 */
async function run(browser, fixture, prepare = () => {}, idle = 0) {
  const dir = platformer();
  const server = await startServer(0, { dir, gpu: true, fakeAgent: `${FIXTURES}/${fixture}` });
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  const app = watchState(page);
  const errors = watchErrors(page);
  await page.goto(server.url);
  await expect(page.getByRole("group", { name: "Transport" })).toBeVisible({ timeout: 60_000 });
  const debugUrl = app.state.session.status.debug_url;
  await play(debugUrl, idle);
  prepare(dir);
  await page.waitForTimeout(300);
  const log = async () => (await (await fetch(`${debugUrl}/input-log`)).json()).steps.map((s) => [s.frame, s.events]);
  const before = { clock: await clock(debugUrl), log: await log() };
  const input = page.locator(".chat").getByLabel("Message the agent");
  await input.fill(ASK);
  await input.press("Enter");
  await expect(page.locator(".chat").getByTestId("review-card")).toBeVisible({ timeout: 30_000 });
  const ended = Date.now();
  // Pictures arriving leave a question being answered alone.
  const bar = page.getByTestId("review-bar");
  await bar.getByRole("button", { name: "Revert" }).click();
  await expect(bar.getByRole("group", { name: "Confirm revert" })).toBeVisible();
  expect(app.state.tasks[0].evidence?.state.kind, "still being taken").not.toBe("shown");
  const task = () => app.state.tasks.find((t) => t.id === 1);
  await expect.poll(() => task()?.evidence?.state.kind, { timeout: 70_000 }).not.toBe("taking");
  await expect.poll(() => task()?.evidence?.state.kind).toBeTruthy();
  const took = (Date.now() - ended) / 1000;
  await page.waitForTimeout(300);
  await bar.getByRole("group", { name: "Confirm revert" }).getByRole("button", { name: "Cancel" }).click();
  // The user's session: still on its frame, paused, its inputs untouched.
  const after = { clock: await clock(debugUrl), log: await log() };
  expect(after.clock.frame, "the user's frame").toBe(before.clock.frame);
  expect(after.clock.paused, "the user's clock is paused").toBe(true);
  expect(after.log, "the user's recorded inputs").toEqual(before.log);
  expect(errors, "console errors").toEqual([]);
  return { server, page, app, task: task(), took };
}

/**
 * The change over the game itself: its pictures, taken at the view's own
 * shape, in the game's place; the game held while they show, and back when
 * it moves; then kept from there.
 */
async function compare(page, task) {
  const view = page.getByTestId("game-view");
  const bar = page.getByTestId("review-bar");
  const pictures = page.getByTestId("compare-pictures");
  const side = (name) => bar.getByRole("group", { name: "Compare" }).getByRole("button", { name, exact: true });
  const transport = page.getByRole("group", { name: "Transport" });
  await expect(side("Game")).toHaveAttribute("aria-pressed", "true");
  await expect(pictures).toBeHidden();
  await expect
    .poll(() => pictures.locator("img").evaluateAll((els) => els.map((i) => i.complete && i.naturalWidth > 0)), "loaded before they are asked for")
    .toEqual([true, true]);
  await shot(page, "compare-game-1440");

  await transport.getByRole("button", { name: "Play" }).click();
  await expect(transport.getByRole("button", { name: "Pause" })).toBeVisible();
  await side("Before").click();
  await expect(transport.getByRole("button", { name: "Play" }), "the game waits").toBeVisible();
  for (const [name, files] of [
    ["Before", [task.evidence.state.before]],
    ["Both", [task.evidence.state.after, task.evidence.state.before]],
    ["After", [task.evidence.state.after]],
  ]) {
    await side(name).click();
    await expect.poll(() => pictures.locator("img:visible").evaluateAll((els) => els.map((i) => i.naturalWidth > 0 && i.src.split("/").at(-1).split("?")[0]))).toEqual(files);
    await shot(page, `compare-${name.toLowerCase()}-1440`);
  }
  const box = await view.boundingBox();
  const shape = await pictures.locator("img:visible").evaluate((i) => i.naturalWidth / i.naturalHeight);
  expect(Math.abs(shape - box.width / box.height), "the pictures have the game's shape").toBeLessThan(0.01);

  // Escape lets the game go on, wherever the focus is (WebKit gives a clicked button none).
  await page.evaluate(() => document.activeElement.blur());
  await page.keyboard.press("Escape");
  await expect(pictures).toBeHidden();
  await expect(transport.getByRole("button", { name: "Pause" })).toBeVisible();
  // Back and in again before the clock says it went on: still held, still looking.
  await side("Before").click();
  await expect(transport.getByRole("button", { name: "Play" })).toBeVisible();
  await page.evaluate(() => {
    const [game, before] = document.querySelectorAll(".compare-bar .segmented button");
    game.click();
    requestAnimationFrame(() => before.click());
  });
  await page.waitForTimeout(1500);
  await expect(pictures).toBeVisible();
  await expect(transport.getByRole("button", { name: "Play" })).toBeVisible();
  // A dialog's Escape is its own.
  await page.locator(".chat").getByTestId("paths-card").getByRole("button").click();
  await expect(page.getByTestId("paths-dialog")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByTestId("paths-dialog")).toHaveCount(0);
  await expect(pictures).toBeVisible();
  // So is a menu's.
  await gameHome(page).click();
  await expect(page.getByRole("menu", { name: "View" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("menu", { name: "View" })).toHaveCount(0);
  await expect(pictures).toBeVisible();
  // The next one, on the menu's button, is the pictures'.
  await page.keyboard.press("Escape");
  await expect(pictures).toBeHidden();
  await expect(transport.getByRole("button", { name: "Pause" })).toBeVisible();
  await side("Before").click();
  await expect(transport.getByRole("button", { name: "Play" })).toBeVisible();
  // A drawer that leaves the bar no room lets the game go on.
  const files = page.getByRole("navigation", { name: "Views" }).getByRole("button", { name: "Files" });
  await page.setViewportSize({ width: 800, height: 560 });
  await expect(pictures).toBeVisible();
  await files.click();
  await expect(pictures).toBeHidden();
  await expect(transport.getByRole("button", { name: "Pause" })).toBeVisible();
  await files.click();
  await page.setViewportSize({ width: 1440, height: 900 });

  // Play and a step go back too.
  await side("After").click();
  await expect(transport.getByRole("button", { name: "Play" })).toBeVisible();
  await page.waitForTimeout(300);
  await transport.getByRole("button", { name: "Step one frame forward" }).click();
  await expect(pictures).toBeHidden();
  await expect(transport.getByRole("button", { name: "Play" }), "a step leaves it paused").toBeVisible();
  // Paused by the user, it stays so.
  await side("After").click();
  await page.waitForTimeout(300);
  await page.keyboard.press("Escape");
  await expect(pictures).toBeHidden();
  await page.waitForTimeout(500);
  await expect(transport.getByRole("button", { name: "Play" })).toBeVisible();
  await side("Both").click();
  await expect(pictures).toBeVisible();
  // Long enough for a stray clock message to have closed it.
  await page.waitForTimeout(700);
  await expect(pictures).toBeVisible();
  await transport.getByRole("button", { name: "Play" }).click();
  await expect(pictures).toBeHidden();

  // Pointing, too, it is out of the way.
  await page.getByRole("button", { name: "Point", exact: true }).click();
  await expect(page.getByTestId("point-layer")).toBeVisible();
  await expect(side("Game")).toBeHidden();
  await page.keyboard.press("Escape");
  await expect(side("Game")).toBeVisible();

  // Paused, a click would not start play.
  await expect(transport.getByRole("button", { name: "Pause" })).toBeVisible();

  // A pin holds the game too: taking it away leaves the pictures, and closing them lets it go on.
  await expect(transport.getByRole("button", { name: "Pause" })).toBeVisible();
  // The platformer is all sprites, which a pick can't hit: answered here.
  const hit = { position: [0, 0, 0], normal: [0, 1, 0] };
  await page.route("**/pick", (r) => r.fulfill({ json: { frame: 1, hit }, headers: { "access-control-allow-origin": "*" } }));
  await page.getByRole("button", { name: "Point", exact: true }).click();
  await page.getByTestId("point-layer").click({ position: { x: 400, y: 520 } });
  await expect(page.locator(".chip-pin")).toHaveCount(1);
  await side("Both").click();
  await page.locator(".chip-pin button").click();
  await expect(page.locator(".chip-pin")).toHaveCount(0);
  await page.waitForTimeout(500);
  await expect(pictures).toBeVisible();
  await side("Game").click();
  await expect(transport.getByRole("button", { name: "Pause" })).toBeVisible();

  // Scrubbed as Before holds it, the game shows and stays where it was put:
  // before it has even stopped, Before then pressed again at once, let go of
  // before the page knows of the scrub, or dragged from the newest frame.
  for (const how of ["at once", "again", "let go", "from newest"]) {
    const early = how === "at once" || how === "again";
    if (!early) {
      await side("Before").click();
      await expect(transport.getByRole("button", { name: "Play" })).toBeVisible();
      await page.waitForTimeout(300);
    }
    await page.evaluate((how) => {
      const [game, before] = document.querySelectorAll(".compare-bar .segmented button");
      const rail = document.querySelector(".transport-rail");
      const box = rail.getBoundingClientRect();
      rail.setPointerCapture = () => {};
      rail.hasPointerCapture = () => true;
      const at = (type, share) =>
        rail.dispatchEvent(
          new PointerEvent(type, { bubbles: true, button: 0, pointerId: 1, clientX: box.left + box.width * share, clientY: box.top + 4 }),
        );
      if (how === "at once" || how === "again") before.click();
      at("pointerdown", how === "from newest" ? 1 : 0.02);
      if (how === "from newest") at("pointermove", 0.02);
      if (how === "let go") game.click();
      if (how !== "again") return;
      new MutationObserver((_, o) => {
        if (!document.querySelector(".compare-pictures").hidden) return;
        o.disconnect();
        before.click();
      }).observe(document.querySelector(".compare"), { attributes: true, subtree: true });
    }, how);
    await page.waitForTimeout(700);
    if (how !== "again") await expect(pictures).toBeHidden();
    await page.keyboard.press("Escape");
    await expect(pictures).toBeHidden();
    await page.waitForTimeout(700);
    await expect(transport.getByRole("button", { name: "Play" }), `scrubbed ${how}, it stays put`).toBeVisible();
    // One Play is enough, also from the pictures.
    await side("Before").click();
    await page.waitForTimeout(300);
    await transport.getByRole("button", { name: "Play" }).click();
    await expect(pictures).toBeHidden();
    await page.waitForTimeout(500);
    await expect(transport.getByRole("button", { name: "Pause" })).toBeVisible();
  }

  // Playing, the bar is out of the way.
  await view.click({ position: { x: box.width / 2, y: box.height / 2 } });
  await expect(side("Game")).toBeHidden();
  await page.keyboard.press("Meta+Escape");
  await expect(side("Game")).toBeVisible();

  await side("Both").click();
  await bar.getByRole("button", { name: "Revert" }).click();
  await expect(bar.getByRole("group", { name: "Confirm revert" })).toBeVisible();
  await shot(page, "compare-revert-1440");
  await bar.getByRole("button", { name: "Cancel" }).click();
  await bar.getByRole("button", { name: "Keep change" }).click();
  await expect(bar).toHaveCount(0);
  await expect(transport.getByRole("button", { name: "Pause" }), "kept, the game goes on").toBeVisible();
  await expect(page.locator(".chat").getByTestId("review-card")).toHaveCount(0);
}

/**
 * The change played against the code before it: two games from the moment,
 * given the same input on the same steps, over the user's own, which waits.
 */
async function versions(page, app, url) {
  const bar = page.getByTestId("review-bar");
  const view = page.getByTestId("versions");
  const controls = page.getByRole("group", { name: "Both versions" });
  const transport = page.getByRole("group", { name: "Transport" });
  const own = app.state.session.status.debug_url;
  const get = async (url, path) => (await fetch(`${url}${path}`)).json();
  const both = (path) => Promise.all([app.state.compare.state.before, app.state.compare.state.after].map((url) => get(url, path)));
  const started = async () => {
    await expect(view).toHaveClass(/shown/, { timeout: 30_000 });
    await expect(controls.getByRole("button", { name: "Pause both" })).toBeEnabled();
  };
  const before = await clock(own);

  await bar.getByRole("button", { name: "Play both" }).click();
  await expect(bar.getByRole("button", { name: "Play both" })).toHaveAttribute("aria-pressed", "true");
  await expect.poll(() => app.state.compare?.state.kind).toBe("running");
  await started();
  await expect(transport).toBeHidden();
  // Right and a jump, stopped in the air: the new one is higher.
  await view.click({ position: { x: 300, y: 500 } });
  await expect(bar.getByRole("button", { name: "Keep change" })).toBeHidden();
  await page.keyboard.down("ArrowRight");
  await page.waitForTimeout(150);
  await page.keyboard.down("ArrowUp");
  await page.waitForTimeout(200);
  await expect(view.getByRole("status")).toHaveText(RELEASE_HINT);
  await shot(page, "versions-playing-1440");
  await page.keyboard.press("Meta+Escape");
  await controls.getByRole("button", { name: "Pause both" }).click();
  await expect(controls.getByRole("button", { name: "Resume both" })).toBeVisible();
  await page.waitForTimeout(200);
  const [old, now] = await both("/state");
  expect(old.frame, "on the same step").toBe(now.frame);
  expect(old.frame, "played on").toBeGreaterThan(5 + 15);
  expect(now.model.y, "the change shows").toBeGreaterThan(old.model.y);
  await shot(page, "versions-paused-1440");
  const inputs = (log) => log.steps.map((s) => [s.frame, s.events]);
  const [oldLog, newLog] = await both("/input-log");
  expect(inputs(oldLog), "the same input on every step").toEqual(inputs(newLog));
  expect(inputs(oldLog).filter(([f, e]) => f > 5 && e.length).length, "what was typed reached them").toBeGreaterThanOrEqual(2);

  // The line, by keyboard and by hand.
  const line = view.getByRole("slider");
  await line.focus();
  await page.keyboard.press("ArrowLeft");
  await expect(line).toHaveAttribute("aria-valuenow", "48");
  const box = await line.boundingBox();
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down();
  await page.mouse.move(box.x + 250, box.y + 40, { steps: 4 });
  await page.mouse.up();
  expect(Number(await line.getAttribute("aria-valuenow"))).toBeGreaterThan(55);

  // On again: they play, and a click plays them.
  await controls.getByRole("button", { name: "Resume both" }).click();
  await expect(controls.getByRole("button", { name: "Pause both" })).toBeVisible();
  await expect.poll(async () => (await both("/state?model=0"))[1].frame).toBeGreaterThan(now.frame + 30);
  await view.click({ position: { x: 300, y: 500 } });
  await expect(view).toHaveClass(/game-captured/);
  await page.keyboard.press("Meta+Escape");

  // Back to the moment, playing.
  await controls.getByRole("button", { name: "From the start" }).click();
  await expect.poll(async () => (await both("/state?model=0"))[0].frame).toBeLessThan(old.frame);
  // Further on than the games can go back: reopened there.
  const was = app.state.compare.state.before;
  await expect.poll(async () => (await both("/state?model=0"))[0].frame, { timeout: 40_000 }).toBeGreaterThan(5 + 905);
  await controls.getByRole("button", { name: "From the start" }).click();
  await expect.poll(() => app.state.compare.state.before ?? was, { timeout: 30_000 }).not.toBe(was);
  expect((await both("/state?model=0"))[1].frame, "the moment").toBeLessThan(5 + 120);
  await expect(controls.getByRole("button", { name: "Pause both" })).toBeVisible();
  await expect.poll(async () => (await both("/state")).map((s) => s.frame > 5 && s.model.rightHeld), "nobody holds the run's keys").toEqual([false, false]);

  // Another window shows the user's game, and leaves the two playing: its pictures and its going too.
  const other = await page.context().browser().newPage();
  await other.goto(url);
  await expect(other.getByRole("group", { name: "Transport" })).toBeVisible();
  const its = other.getByTestId("review-bar").getByRole("group", { name: "Compare" });
  await its.getByRole("button", { name: "Before" }).click();
  await expect(other.getByTestId("compare-pictures")).toBeVisible();
  await expect(other.getByRole("group", { name: "Transport" })).toBeVisible();
  await its.getByRole("button", { name: "Game" }).click();
  await expect(other.getByTestId("versions")).toHaveCount(0);
  const { id } = app.state.compare;
  await other.close();
  await page.waitForTimeout(300);
  expect(app.state.compare?.id, "still the first window's").toBe(id);
  await controls.getByRole("button", { name: "Pause both" }).click();
  await page.setViewportSize({ width: 700, height: 900 });
  await page.waitForTimeout(500);
  await shot(page, "versions-paused-700");
  await page.setViewportSize({ width: 1440, height: 900 });

  // Left, both are gone and the user's game is where it was.
  const { before: oldUrl, after: newUrl } = app.state.compare.state;
  await page.evaluate(() => document.activeElement.blur());
  await page.keyboard.press("Escape");
  await expect(view).toHaveCount(0);
  await expect(transport).toBeVisible();
  const up = (url) => fetch(`${url}/state?model=0`).then(() => true, () => false);
  await expect.poll(() => Promise.all([oldUrl, newUrl].map(up))).toEqual([false, false]);
  const after = await clock(own);
  expect([after.frame, after.paused]).toEqual([before.frame, before.paused]);

  // A picture chosen meanwhile shows in their place.
  const sides = bar.getByRole("group", { name: "Compare" });
  await bar.getByRole("button", { name: "Play both" }).click();
  await started();
  await sides.getByRole("button", { name: "Before" }).click();
  await expect.poll(() => app.state.compare).toBe(null);
  await page.waitForTimeout(200);
  await expect(sides.getByRole("button", { name: "Before" })).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByTestId("compare-pictures")).toBeVisible();
  await sides.getByRole("button", { name: "Game" }).click();

  // The window playing them gone, so are they.
  const gone = await page.context().browser().newPage();
  await gone.goto(url);
  await gone.getByTestId("review-bar").getByRole("button", { name: "Play both" }).click();
  await expect.poll(() => app.state.compare?.state.kind).toBe("running");
  await gone.close();
  await expect.poll(() => app.state.compare).toBe(null);

  // Mini has no room for it, so it ends.
  await bar.getByRole("button", { name: "Play both" }).click();
  await expect.poll(() => app.state.compare?.state.kind).toBe("starting");
  await shot(page, "versions-starting-1440");
  await fromView(page, "Mini");
  await expect.poll(() => app.state.compare).toBe(null);
  await expect(transport).toBeVisible();
  await page.getByTestId("mini").getByRole("button", { name: "Dock" }).click();
  await expect(bar).toBeVisible();
}

async function gpu(browser) {
  if (!GPU || !FUNCTOR) {
    console.log("SKIPPED: paths on hidden sessions — set FUNCTOR_APP_GPU=1 and FUNCTOR_BIN to a functor built from this checkout");
    return;
  }
  // 8.0 → 16.0: two paths that differ where the new arc clears the gap.
  {
    const { server, page, app, task, took } = await run(browser, "paths-jump.jsonl");
    try {
      expect(task.moment).toEqual({ kind: "taken", frame: 5, steps: 121 });
      expect(task.evidence.state.kind, JSON.stringify(task.evidence.state)).toBe("shown");
      const read = (name) => readFileSync(join(server.home, "evidence", name));
      const [before, after] = [read(task.evidence.state.before), read(task.evidence.state.after)];
      if (process.env.UPDATE_GOLDENS === "1") {
        mkdirSync(GOLDEN, { recursive: true });
        writeFileSync(`${GOLDEN}/paths-before.png`, before);
        writeFileSync(`${GOLDEN}/paths-after.png`, after);
      }
      const arc = await difference(page, before, after, ARC);
      const golden = [
        await difference(page, before, readFileSync(`${GOLDEN}/paths-before.png`)),
        await difference(page, after, readFileSync(`${GOLDEN}/paths-after.png`)),
      ];
      console.log(`paths: taken ${took.toFixed(1)} s after the run, arc ${arc.toFixed(2)}, golden ${golden.map((g) => g.toFixed(3))}`);
      expect(arc, "only the new path arcs over the gap").toBeGreaterThan(2);
      expect(golden[0], "before matches its golden").toBeLessThan(0.5);
      expect(golden[1], "after matches its golden").toBeLessThan(0.5);
      const paths = page.locator(".chat").getByTestId("paths-card");
      await expect(paths).toBeVisible();
      await expect(paths).toContainText("Predicted from frame 5, replaying the same 121 recorded input steps.");
      await shot(page, "paths-run-1440");
      await versions(page, app, server.url);
      await compare(page, task);
    } finally {
      await page.close();
      await stopServer(server);
    }
  }
  // A comment: the paths are the same, so none show. A run longer than the
  // game's own 15 s of input is replayed too.
  {
    const { server, page, task } = await run(browser, "paths-note.jsonl", undefined, 1200);
    try {
      expect(task.moment).toEqual({ kind: "taken", frame: 1205, steps: 1321 });
      expect(task.evidence.state).toEqual({ kind: "same" });
      await expect(page.locator(".chat").getByTestId("paths-card")).toHaveCount(0);
      await openTask(page);
      await expect(page.getByTestId("paths-note")).toContainText("The change moves nothing on the predicted path from frame 1205");
    } finally {
      await page.close();
      await stopServer(server);
    }
  }
  // A broken baseline (saved before asking; the game keeps the last good
  // program), fixed by the agent: none show, and the page says why.
  {
    const { server, page, task } = await run(browser, "paths-fix.jsonl", (dir) => setJump(dir, "8.0 ", "8.0 +"));
    try {
      const state = task.evidence.state;
      expect(state.kind).toBe("withheld");
      expect(state.reason).toMatch(/^the old code: the game did not load or replay: error: \.?\/?game\.fun:\d+/);
      await expect(page.locator(".chat").getByTestId("paths-card")).toHaveCount(0);
      await openTask(page);
      await expect(page.getByTestId("paths-note")).toContainText("No predicted path: the old code: the game did not load or replay");
      await shot(page, "paths-withheld-1440");
    } finally {
      await page.close();
      await stopServer(server);
    }
  }
  console.log("ok: paths (GPU)");
}

const browser = await chromium.launch();
try {
  // First, so UPDATE_GOLDENS writes what the stored check reads.
  await gpu(browser);
  await stored(browser);
} finally {
  await browser.close();
}
