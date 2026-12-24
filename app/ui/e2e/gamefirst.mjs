// The game filling the window: the picture is as big as the page under the
// title bar, everything else floats over it, opens and closes, and gets out
// of the way while the game has the input. Needs frames: FUNCTOR_APP_GPU=1
// and FUNCTOR_BIN built from this checkout.
//
// APP_UI_SHOTS=<dir> saves each state.
import { appendFileSync } from "node:fs";
import { chromium, expect } from "@playwright/test";
import { FUNCTOR, ROOT, fromView, gameHome, reopen, requireBuilt, shot, startServer, stopServer, tempProject, watchErrors } from "./app.mjs";

requireBuilt();
if (process.env.FUNCTOR_APP_GPU !== "1" || !FUNCTOR) {
  console.log("SKIPPED: game first — set FUNCTOR_APP_GPU=1 and FUNCTOR_BIN to a functor built from this checkout");
  process.exit(0);
}

/** `pop` is wholly inside the window, below the title bar. */
async function inWindow(page, pop) {
  await expect(pop).toBeVisible();
  const box = await pop.boundingBox();
  const { width, height } = page.viewportSize();
  const bar = await page.locator(".titlebar").boundingBox();
  expect(box.x).toBeGreaterThanOrEqual(0);
  expect(box.x + box.width).toBeLessThanOrEqual(width);
  expect(box.y).toBeGreaterThanOrEqual(Math.max(0, bar.y + bar.height));
  expect(box.y + box.height).toBeLessThanOrEqual(height);
}

async function gameFirst(browser, width, height) {
  const server = await startServer(0, { dir: tempProject("examples/primitives"), gpu: true, fakeAgent: `${ROOT}app/ui/e2e/fixtures/chat.jsonl` });
  const page = await browser.newPage({ viewport: { width, height } });
  const errors = watchErrors(page, { cut: true }); // Own window and back restarts the game.
  const view = page.getByTestId("game-view");
  const composer = page.getByLabel("Message the agent");
  const explorer = page.getByRole("complementary", { name: "Files" });
  const rail = page.getByRole("navigation", { name: "Views" }).getByRole("button", { name: "Files" });
  const log = page.getByRole("log", { name: "Conversation" });
  const transport = page.getByRole("group", { name: "Transport" });
  const fold = page.getByRole("button", { name: "Conversation", exact: true });
  const setup = page.getByRole("button", { name: "Setup", exact: true });
  /** The view spans the window from the title bar down. */
  const fills = async () => {
    const bar = await page.locator(".titlebar").boundingBox();
    await expect.poll(() => view.boundingBox()).toEqual({ x: 0, y: bar.height, width, height: height - bar.height });
    await expect(view.locator("img")).toBeVisible({ timeout: 30_000 });
  };
  /** No two of these overlap, and each is on the page. */
  const apart = async (parts) => {
    const boxes = await Promise.all(parts.map((p) => p.boundingBox()));
    boxes.forEach((a, i) => {
      expect(a.x >= 0 && a.y >= 0 && a.x + a.width <= width && a.y + a.height <= height, `part ${i} on the page`).toBe(true);
      boxes.slice(i + 1).forEach((b, j) => {
        const over = a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height;
        expect(over, `parts ${i} and ${i + 1 + j} overlap`).toBe(false);
      });
    });
  };
  try {
    await page.goto(server.url);
    await expect(transport.getByRole("button", { name: "Play" })).toBeVisible({ timeout: 60_000 });
    await fills();
    await expect(explorer).toHaveCount(0);
    await expect(log).toHaveCount(0);
    await shot(page, `gamefirst-open-${width}`);

    // The drawer opens and closes from the rail, or closes on Escape, and a reload keeps it.
    await rail.click();
    await expect(explorer).toBeVisible();
    await expect(page.locator(".drawer-opening"), "slid in").toHaveCount(0);
    // A menu opened over it closes first, though nothing in it has the focus; ⌘Esc closes neither.
    await setup.click();
    const scope = page.getByRole("dialog", { name: "Instruction scope" });
    await page.evaluate(() => document.activeElement.blur());
    await page.keyboard.press("Meta+Escape");
    await expect(scope).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(scope).toHaveCount(0);
    await expect(explorer).toBeVisible();
    // From inside it, the keyboard goes back to its button.
    await explorer.getByRole("button", { name: "game.fun", exact: true }).focus();
    await page.keyboard.press("Escape");
    await expect(explorer).toHaveCount(0);
    await expect(rail).toBeFocused();
    await rail.click();
    await expect(explorer).toBeVisible();
    expect(new URL(page.url()).hash).toBe("#explorer");
    await fills();

    // A message sent brings up its conversation, which folds away.
    await composer.fill("What is the count?");
    await composer.press("Enter");
    await expect(page.getByTestId("result")).toHaveText("Done", { timeout: 30_000 });
    await apart([page.locator(".rail"), explorer, page.locator(".chat-panel"), page.locator(".composer-wrap"), transport, page.locator(".pane-bar")]);
    await shot(page, `gamefirst-talk-${width}`);
    await fold.click();
    await expect(log).toHaveCount(0);
    // Another message shows it again.
    await composer.fill("And now?");
    await composer.press("Enter");
    await expect(log).toBeVisible();
    await rail.click();
    await expect(explorer).toHaveCount(0);
    expect(new URL(page.url()).hash).toBe("");

    // Pointing, nothing covers the picture but the way out; the message box is back with the spot.
    const point = page.getByRole("button", { name: "Point", exact: true });
    await point.click();
    const layer = await page.getByTestId("point-layer").boundingBox();
    await expect(page.locator(".composer-wrap")).toHaveCSS("opacity", "0");
    await expect(point).toBeInViewport();
    await page.mouse.click(layer.x + layer.width / 2, layer.y + layer.height * 0.9);
    await expect(page.getByTestId("chip-pin")).toHaveCount(1);
    await expect(composer).toBeFocused();
    await expect(page.locator(".composer-wrap")).toHaveCSS("opacity", "1");
    await page.getByRole("button", { name: "Remove spot 1" }).click();

    // Playing, the window is the game's; released, the tools are back.
    await transport.getByRole("button", { name: "Play" }).click();
    await expect(transport.getByRole("button", { name: "Pause" })).toBeVisible();
    await view.click();
    for (const part of [composer, transport, log, page.locator(".rail")]) await expect(part).toBeHidden();
    await shot(page, `gamefirst-playing-${width}`);
    await page.keyboard.press("Meta+Escape");
    for (const part of [composer, transport, log, page.locator(".rail")]) await expect(part).toBeVisible();

    // The View menu is all on the page, over the tools.
    await gameHome(page).click();
    const menu = page.getByRole("menu", { name: "View" });
    await expect(menu.getByRole("menuitem")).toHaveText(["Mini", "Own window", /^Split right/, "Split down", "Pop out"]);
    await inWindow(page, menu);
    await menu.getByRole("menuitem", { name: "Pop out" }).hover();
    await shot(page, `gamefirst-view-${width}`);
    await page.keyboard.press("Escape");

    // A file takes the canvas, with the rail's view beside it. Back to game
    // fills the window again, the panes kept behind it as they were.
    const back = page.getByRole("button", { name: "Back to game" });
    const shown = () => page.locator(".pane-box [role=tab][aria-selected=true]").allTextContents();
    await expect(back).toHaveCount(0);
    await rail.click();
    await explorer.getByRole("button", { name: "game.fun", exact: true }).click();
    await expect(page.locator(".app")).not.toHaveClass(/game-first/);
    await expect(explorer).toBeVisible();
    await explorer.getByRole("button", { name: "Open functor.json to the side" }).click();
    await expect.poll(shown).toEqual(["game.fun", "functor.json"]);
    await expect(back).toBeInViewport();
    await shot(page, `gamefirst-files-${width}`);
    await back.click();
    await fills();
    await expect(back).toHaveCount(0);
    await gameHome(page).click();
    await expect(menu.getByRole("menuitem").first()).toContainText("game.fun, functor.json");
    await shot(page, `gamefirst-behind-${width}`);
    await menu.getByRole("menuitem").first().click();
    await expect.poll(shown).toEqual(["game.fun", "functor.json"]);
    // The shortcut goes both ways, and nothing else reaches the panes behind.
    await page.keyboard.press("Alt+KeyG");
    await fills();
    for (const key of ["Alt+KeyW", "Alt+BracketRight", "Alt+KeyO"]) await page.keyboard.press(key);
    await page.keyboard.press("Alt+KeyG");
    await expect.poll(shown).toEqual(["game.fun", "functor.json"]);
    // Kept across a reload.
    await back.click();
    await fills();
    await reopen(page, server.url);
    await fills();

    // Setup is taller than a small window: inside it, scrolling.
    await setup.click();
    await inWindow(page, page.getByRole("dialog", { name: "Instruction scope" }));
    await shot(page, `gamefirst-setup-${width}`);
    // It grows while open (a refused path's reason): still inside.
    const setupPanel = page.getByRole("dialog", { name: "Instruction scope" });
    await setupPanel.evaluate((el) => el.append(Object.assign(document.createElement("div"), { style: "height: 900px; flex: none" })));
    await expect.poll(() => setupPanel.evaluate((el) => el.scrollHeight > el.clientHeight)).toBe(true);
    await inWindow(page, setupPanel);
    await page.keyboard.press("Escape");

    // From Mini, a split and its own window.
    await fromView(page, "Mini");
    await expect(page.getByTestId("mini")).toBeVisible();
    await expect.poll(shown).toEqual(["game.fun", "functor.json"]);
    await back.click();
    await fills();
    await fromView(page, "Split right");
    await expect.poll(shown).toEqual(["Game", "functor.json"]);
    await expect(page.locator(".pane-box")).toHaveCount(3);
    await back.click();
    await fills();
    await fromView(page, "Own window");
    await expect(page.getByTestId("game-note")).toBeVisible();
    await back.click();
    await expect(page.getByTestId("game-note")).toHaveCount(0);
    await expect(transport.getByRole("button", { name: "Play" })).toBeVisible({ timeout: 60_000 });
    await fills();

    // Too narrow to float anything: one column, a rail view always in it.
    await page.setViewportSize({ width: 700, height });
    await expect(page.locator(".app")).not.toHaveClass(/game-first/);
    await expect(explorer).toBeVisible();
    await rail.click();
    await expect(explorer).toBeVisible();
    await page.getByRole("button", { name: "View", exact: true }).click();
    await inWindow(page, page.getByRole("menu", { name: "View" }));
    await shot(page, `gamefirst-view-700-${height}`);
    await page.keyboard.press("Escape");
    // Scrolled down to the message box, the title bar is off the top.
    await setup.click();
    await inWindow(page, page.getByRole("dialog", { name: "Instruction scope" }));
    expect(errors, "console errors").toEqual([]);
    console.log(`ok: game first at ${width}×${height}`);
  } finally {
    await page.close();
    await stopServer(server);
  }
}

/** A change that is ready leaves the game in full view, the way to its code and to keep it over it. */
async function ready(browser) {
  const dir = tempProject("examples/counter");
  const server = await startServer(0, { dir, gpu: true, fakeAgent: `${ROOT}app/ui/e2e/fixtures/decision-hard.jsonl` });
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  const errors = watchErrors(page);
  const bar = page.getByTestId("review-bar");
  try {
    await page.goto(server.url);
    const composer = page.getByLabel("Message the agent");
    await composer.fill("Count by two");
    await composer.press("Enter");
    await expect(page.getByTestId("task-status")).toHaveText("Ready for review", { timeout: 30_000 });
    await expect(page.getByTestId("walkthrough").locator(".walk-count")).toHaveText("3 steps");
    await expect(page.locator(".app")).toHaveClass(/game-first/);
    await expect(bar.getByRole("button", { name: "Keep change" })).toBeVisible();
    await shot(page, "gamefirst-ready");
    await bar.getByRole("button", { name: "Show code" }).click();
    await expect(page.getByTestId("game-view")).toBeVisible();
    await expect(page.getByTestId("diff-view")).toContainText("count: m.count + 2.0");
    // In a pane, the bar is clear of Point.
    const [over, point] = [await bar.locator(".compare-bar").boundingBox(), await page.getByRole("button", { name: "Point", exact: true }).boundingBox()];
    expect(over.y).toBeGreaterThanOrEqual(point.y + point.height);
    await shot(page, "gamefirst-ready-code");
    await page.getByRole("button", { name: "Back to game" }).click();
    // An edit since is measured as Revert asks, and leaves its question open.
    appendFileSync(`${dir}/game.fun`, "// mine\n");
    await bar.getByRole("button", { name: "Revert" }).click();
    const question = bar.getByRole("group", { name: "Confirm revert" });
    await expect(page.getByTestId("review-card")).toContainText("+3");
    await expect(question).toBeVisible();
    await question.getByRole("button", { name: "Cancel" }).click();
    await bar.getByRole("button", { name: "Keep change" }).click();
    await expect(bar).toHaveCount(0);
    expect(errors, "console errors").toEqual([]);
    console.log("ok: a change that is ready leaves the game in full view");
  } finally {
    await page.close();
    await stopServer(server);
  }
}

const browser = await chromium.launch();
try {
  await ready(browser);
  await Promise.all([gameFirst(browser, 1440, 900), gameFirst(browser, 1000, 720), gameFirst(browser, 800, 560)]);
} finally {
  await browser.close();
}
