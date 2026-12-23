// The game filling the window: the picture is as big as the page under the
// title bar, everything else floats over it, opens and closes, and gets out
// of the way while the game has the input. Needs frames: FUNCTOR_APP_GPU=1
// and FUNCTOR_BIN built from this checkout.
//
// APP_UI_SHOTS=<dir> saves each state.
import { chromium, expect } from "@playwright/test";
import { FUNCTOR, ROOT, requireBuilt, shot, startServer, stopServer, tempProject, watchErrors } from "./app.mjs";

requireBuilt();
if (process.env.FUNCTOR_APP_GPU !== "1" || !FUNCTOR) {
  console.log("SKIPPED: game first — set FUNCTOR_APP_GPU=1 and FUNCTOR_BIN to a functor built from this checkout");
  process.exit(0);
}

async function gameFirst(browser, width, height) {
  const server = await startServer(0, { dir: tempProject("examples/primitives"), gpu: true, fakeAgent: `${ROOT}app/ui/e2e/fixtures/chat.jsonl` });
  const page = await browser.newPage({ viewport: { width, height } });
  const errors = watchErrors(page);
  const view = page.getByTestId("game-view");
  const composer = page.getByLabel("Message the agent");
  const explorer = page.getByRole("complementary", { name: "Explorer" });
  const rail = page.getByRole("navigation", { name: "Views" }).getByRole("button", { name: "Explorer" });
  const log = page.getByRole("log", { name: "Conversation" });
  const transport = page.getByRole("group", { name: "Transport" });
  const fold = page.getByRole("button", { name: "Conversation", exact: true });
  /** The view spans the window from the title bar down. */
  const fills = async () => {
    const bar = await page.locator(".titlebar").boundingBox();
    await expect.poll(() => view.boundingBox()).toEqual({ x: 0, y: bar.height, width, height: height - bar.height });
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

    // The drawer opens and closes from the rail, and a reload keeps it.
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

    // A file takes the canvas back, with the rail's view beside it; the game's tab fills the window again.
    await rail.click();
    await explorer.getByRole("button", { name: "game.fun", exact: true }).click();
    await expect(page.locator(".app")).not.toHaveClass(/game-first/);
    await expect(explorer).toBeVisible();
    await page.getByRole("tab", { name: "Game", exact: true }).click();
    await fills();

    // Too narrow to float anything: one column, a rail view always in it.
    await page.setViewportSize({ width: 700, height });
    await expect(page.locator(".app")).not.toHaveClass(/game-first/);
    await expect(explorer).toBeVisible();
    await rail.click();
    await expect(explorer).toBeVisible();
    expect(errors, "console errors").toEqual([]);
    console.log(`ok: game first at ${width}×${height}`);
  } finally {
    await page.close();
    await stopServer(server);
  }
}

const browser = await chromium.launch();
try {
  await Promise.all([gameFirst(browser, 1440, 900), gameFirst(browser, 1000, 720), gameFirst(browser, 800, 560)]);
} finally {
  await browser.close();
}
