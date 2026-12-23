// Pointing at the game: Point holds it still, a click on the picture places a
// numbered pin and a chip in the composer, and the message sent carries the
// spot's world position. Removing the last pin, Esc or sending lets the game
// go on. Needs frames: FUNCTOR_APP_GPU=1 and FUNCTOR_BIN built from this
// checkout.
//
// APP_UI_SHOTS=<dir> saves the pins and the sent message at both widths.
import { chromium, expect } from "@playwright/test";
import { FUNCTOR, ROOT, requireBuilt, shot, startServer, stopServer, tempProject, watchErrors } from "./app.mjs";

requireBuilt();
if (process.env.FUNCTOR_APP_GPU !== "1" || !FUNCTOR) {
  console.log("SKIPPED: pointing — set FUNCTOR_APP_GPU=1 and FUNCTOR_BIN to a functor built from this checkout");
  process.exit(0);
}

async function point(browser, width, height) {
  const server = await startServer(0, { dir: tempProject("examples/primitives"), gpu: true, fakeAgent: `${ROOT}app/ui/e2e/fixtures/slow.jsonl` });
  const page = await browser.newPage({ viewport: { width, height } });
  const errors = watchErrors(page);
  const sent = [];
  page.on("websocket", (ws) => ws.on("framesent", ({ payload }) => sent.push(JSON.parse(payload))));
  const transport = page.getByRole("group", { name: "Transport" });
  const playing = () => expect(transport.getByRole("button", { name: "Pause" })).toBeVisible();
  const paused = () => expect(transport.getByRole("button", { name: "Play" })).toBeVisible();
  const button = page.getByRole("button", { name: "Point", exact: true });
  const layer = page.getByTestId("point-layer");
  const pins = page.getByTestId("point-pin");
  const chips = page.getByTestId("chip-pin");
  const composer = page.getByLabel("Message the agent");
  const banner = page.locator(".point-banner");
  const click = async (x, y) => {
    const box = await layer.boundingBox();
    await page.mouse.click(box.x + box.width * x, box.y + box.height * y);
  };
  try {
    await page.goto(server.url);
    await expect(button).toBeVisible({ timeout: 60_000 });
    await transport.getByRole("button", { name: "Play" }).click();
    await playing();

    // Esc: nothing placed, and the game goes on.
    await button.click();
    await paused();
    await expect(banner).toHaveText("Click what you mean. Esc to cancel");
    await shot(page, `point-picking-${width}`);
    await page.keyboard.press("Escape");
    await expect(layer).toHaveCount(0);
    await playing();

    // Point again as the game resumes: that pause is ours to end too.
    for (const ms of [0, 20, 40, 80]) {
      await button.click();
      await paused();
      await button.evaluate((point, ms) => {
        point.click();
        setTimeout(() => point.click(), ms);
      }, ms);
      await page.waitForTimeout(500);
      await expect(layer).toHaveCount(1);
      await page.keyboard.press("Escape");
      await playing();
    }

    // The sky is no spot; the ground is, and the game stays put for it.
    await button.click();
    await paused();
    await click(0.5, 0.01);
    await expect(banner).toHaveText("Nothing solid there. Click an object or a surface.");
    await click(0.5, 0.6);
    await expect(pins).toHaveText(["1"]);
    await expect(chips).toHaveCount(1);
    await expect(composer).toBeFocused();
    await expect(pins).toBeInViewport();
    await paused();

    // Stepped since: the pause is the user's, and the pin's frame is gone.
    await transport.getByRole("button", { name: /step/i }).click();
    await expect(pins).toHaveCount(0);
    await page.getByRole("button", { name: "Remove spot 1" }).click();
    await expect(chips).toHaveCount(0);
    await paused();

    await transport.getByRole("button", { name: "Play" }).click();
    await playing();
    await button.click();
    await paused();
    await click(0.5, 0.6);
    await expect(pins).toHaveText(["1"]);

    // The last pin removed: the game goes on.
    await page.getByRole("button", { name: "Remove spot 1" }).click();
    await expect(pins).toHaveCount(0);
    await playing();

    await button.click();
    await paused();
    await click(0.5, 0.5);
    await expect(pins).toHaveText(["1"]);
    await button.click();
    await click(0.5, 0.6);
    await expect(pins).toHaveText(["1", "2"]);
    await composer.fill("Move this over there");
    await shot(page, `point-pins-${width}`);
    await composer.press("Enter");
    await expect(page.getByTestId("pointed")).toHaveText("Pointing at 2 spots in the game");
    await expect(page.locator(".msg-user")).toContainText("Move this over there");
    await expect(chips).toHaveCount(0);
    await playing();
    await shot(page, `point-sent-${width}`);

    const { points } = sent.find((m) => m.type === "new_task");
    expect(points).toHaveLength(2);
    for (const p of points) {
      expect(p.position.every(Number.isFinite)).toBe(true);
      expect(Math.hypot(...p.normal)).toBeCloseTo(1, 3);
    }
    // The ground faces up.
    expect(points[1].normal[1]).toBeGreaterThan(0.99);
    expect(errors).toEqual([]);
    console.log(`ok: pointing at ${width}×${height}`);
  } finally {
    await page.close();
    await stopServer(server);
  }
}

const browser = await chromium.launch();
try {
  await point(browser, 1440, 900);
  await point(browser, 700, 900);
} finally {
  await browser.close();
}
