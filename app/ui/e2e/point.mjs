// Pointing at the game: Point holds it still, a click on the picture places a
// numbered pin and a chip in the composer, and the message sent carries the
// spot's world position and the code that drew it, which Show code opens. A
// 2D game's sprites can be pointed at too. Removing the last pin, Esc or sending lets the game
// go on. Needs frames: FUNCTOR_APP_GPU=1 and FUNCTOR_BIN built from this
// checkout.
//
// APP_UI_SHOTS=<dir> saves the pins and the sent message at both widths.
import { readFileSync, writeFileSync } from "node:fs";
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
    await expect(banner).toHaveText("Nothing there. Click something the game draws.");
    await click(0.5, 0.9);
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
    await click(0.5, 0.9);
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
    await click(0.25, 0.7);
    await expect(pins).toHaveText(["1", "2"]);
    // Named after what drew them.
    await expect(chips).toContainText(["Cylinder in whiteShapes", "Plane in draw"]);
    await composer.fill("Move this over there");
    await shot(page, `point-pins-${width}`);
    await composer.press("Enter");
    const pointed = page.getByTestId("pointed");
    await expect(pointed).toHaveText("Pointing at1Cylinder in whiteShapes2Plane in draw");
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
    const lines = readFileSync(`${ROOT}examples/primitives/game.fun`, "utf8").split("\n");
    const line = (text) => lines.findIndex((l) => l.includes(text)) + 1;
    expect(points.map((p) => `${p.code.file}:${p.code.line}`)).toEqual([`game.fun:${line("Scene.cylinder()")}`, `game.fun:${line("Scene.plane()")}`]);

    // From the sent message, each spot its own line.
    const mark = page.getByTestId("code-mark");
    for (const [name, text] of [["Plane in draw", "Scene.plane()"], ["Cylinder in whiteShapes", "Scene.cylinder()"]]) {
      await pointed.getByRole("button", { name }).click();
      await expect(mark).toHaveAttribute("data-lines", `${line(text)}-${line(text)}`);
      await expect(mark).toBeInViewport();
    }
    await shot(page, `point-code-${width}`);
    expect(errors).toEqual([]);
    console.log(`ok: pointing at ${width}×${height}`);
  } finally {
    await page.close();
    await stopServer(server);
  }
}

/** Pointing at a 2D game, and Show code from the composer. */
async function sprites(browser) {
  const server = await startServer(0, { dir: tempProject("examples/platformer"), gpu: true });
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  try {
    await page.goto(server.url);
    const button = page.getByRole("button", { name: "Point", exact: true });
    await expect(button).toBeVisible({ timeout: 60_000 });
    await button.click();
    const box = await page.getByTestId("point-layer").boundingBox();
    await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
    await expect(page.getByTestId("chip-pin")).toContainText("Square in hill");
    await page.getByLabel("Message the agent").fill("Snow on this hill");
    await page.getByRole("button", { name: "Show code of spot 1" }).click();
    await expect(page.getByTestId("code-mark")).toBeInViewport();
    // The message being written is as it was.
    await expect(page.getByTestId("chip-pin")).toHaveCount(1);
    await expect(page.getByLabel("Message the agent")).toHaveValue("Snow on this hill");
    await shot(page, "point-sprite-code");
    console.log("ok: pointing at a sprite");
  } finally {
    await page.close();
    await stopServer(server);
  }
}

/** What another file draws is that file's code, not its caller's; both files' code shows beside the game. */
async function siblings(browser) {
  const dir = tempProject("examples/primitives");
  writeFileSync(`${dir}/trees.fun`, "// A tree.\n\nlet oak = () =>\n  Scene.cube() |> Scene.scale(2.0)\n");
  writeFileSync(
    `${dir}/game.fun`,
    `let init = 0.0
let tick = (m, dt, tts) => m
let draw = (m, tts) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 0.0, -6.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.group([Trees.oak(), Scene.plane() |> Scene.scale(9.0) |> Scene.translate(Vec3.make(0.0, -1.0, 0.0))]))
`,
  );
  const server = await startServer(0, { dir, gpu: true });
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  try {
    await page.goto(server.url);
    const button = page.getByRole("button", { name: "Point", exact: true });
    await expect(button).toBeVisible({ timeout: 60_000 });
    for (const y of [0.5, 0.65]) {
      await button.click();
      const box = await page.getByTestId("point-layer").boundingBox();
      await page.mouse.click(box.x + box.width * (y === 0.5 ? 0.5 : 0.3), box.y + box.height * y);
    }
    await expect(page.getByTestId("chip-pin")).toContainText(["Cube in Trees.oak", "Plane in draw"]);
    for (const [spot, file, line] of [[1, "trees.fun", 4], [2, "game.fun", 6]]) {
      await page.getByRole("button", { name: `Show code of spot ${spot}` }).click();
      await expect(page.getByRole("region", { name: file }).getByTestId("code-mark")).toHaveAttribute("data-lines", `${line}-${line}`);
      await expect(page.getByTestId("game-view")).toBeInViewport();
    }
    console.log("ok: pointing at two files' shapes");
  } finally {
    await page.close();
    await stopServer(server);
  }
}

/** The agent's character works where the message pointed, shows its edit, has its subagent's beside it, and leaves once the change is kept. */
async function character(browser) {
  const server = await startServer(0, { dir: tempProject("examples/primitives"), gpu: true, fakeAgent: `${ROOT}app/ui/e2e/fixtures/pointed-edit.jsonl` });
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  // Its violet shell, left of where a subagent's stands, and, near the pin, the pink of a removed line (a reload's
  // trail from the red light is pink too): how many pixels of each, and the
  // shell's middle. `beside`: the violet of a subagent's, to the right of it.
  let [x, y] = [0, 0];
  const look = async () => {
    const shot = (await page.getByTestId("game-view").screenshot()).toString("base64");
    return page.evaluate(async ([b64, x, y]) => {
      const bitmap = await createImageBitmap(await (await fetch(`data:image/png;base64,${b64}`)).blob());
      const context = new OffscreenCanvas(bitmap.width, bitmap.height).getContext("2d");
      context.drawImage(bitmap, 0, 0);
      const { data } = context.getImageData(0, 0, bitmap.width, bitmap.height);
      const seen = { shell: 0, removed: 0, beside: 0, x: 0, y: 0 };
      for (let i = 0; i < data.length; i += 4) {
        const [r, g, b] = data.subarray(i, i + 3);
        const [right, down] = [(i / 4) % bitmap.width - x, Math.floor(i / 4 / bitmap.width) - y];
        if (right < 60 && r > 60 && r < 130 && g < 90 && b > 190) {
          seen.shell++;
          seen.x += (i / 4) % bitmap.width;
          seen.y += Math.floor(i / 4 / bitmap.width);
        }
        if (right > 60 && right < 130 && Math.abs(down) < 80 && b > r + 40 && b > g + 70 && r < 150) seen.beside++;
        const near = Math.hypot(right, down) < 170;
        if (near && r > 170 && g < 80 && b > 90 && b < 200) seen.removed++;
      }
      return { ...seen, x: seen.x / seen.shell, y: seen.y / seen.shell };
    }, [shot, x, y]);
  };
  try {
    await page.goto(server.url);
    const button = page.getByRole("button", { name: "Point", exact: true });
    await expect(button).toBeVisible({ timeout: 60_000 });
    await button.click();
    const box = await page.getByTestId("point-layer").boundingBox();
    [x, y] = [box.width * 0.4, box.height * 0.7];
    await page.mouse.click(box.x + x, box.y + y);
    await page.getByLabel("Message the agent").fill("Make these mint");
    const before = await look();
    expect(before.shell).toBe(0);
    expect(before.removed).toBeLessThan(10);
    expect(before.beside).toBeLessThan(10);
    await page.getByLabel("Message the agent").press("Enter");
    await expect.poll(async () => (await look()).shell, { timeout: 60_000 }).toBeGreaterThan(80);
    // The edit is over in 50 ms; its lines stay, circling.
    const lines = () => expect.poll(async () => (await look()).removed, { timeout: 20_000 }).toBeGreaterThan(40);
    await lines();
    await page.waitForTimeout(1500);
    await lines();
    const at = await look();
    await shot(page, "point-character");
    expect(Math.abs(at.x - x), "over the spot").toBeLessThan(40);
    expect(y - at.y, "above it").toBeGreaterThan(0);
    expect(y - at.y, "near it").toBeLessThan(120);
    expect(at.beside, "alone").toBeLessThan(10);
    // The subagent: reading, then between its calls, then done before the agent is.
    const card = page.getByText("subagent: Check the other scenes");
    const reading = page.getByText("reading game.fun");
    await expect(card).toBeVisible({ timeout: 20_000 });
    await expect(reading).toBeVisible({ timeout: 20_000 });
    await expect.poll(async () => (await look()).beside, { timeout: 20_000 }).toBeGreaterThan(200);
    await page.waitForTimeout(1500);
    expect((await look()).beside, "there while it reads").toBeGreaterThan(200);
    await expect(reading).toBeVisible();
    await shot(page, "point-subagent");
    await expect(reading).toHaveCount(0, { timeout: 20_000 });
    await page.waitForTimeout(1500);
    expect((await look()).beside, "there between its calls").toBeGreaterThan(200);
    await expect(card).toHaveCount(0, { timeout: 20_000 });
    await expect.poll(async () => (await look()).beside, { timeout: 20_000 }).toBeLessThan(10);
    const bar = page.getByTestId("review-bar");
    const keep = bar.getByRole("button", { name: "Keep change" });
    await expect(page.getByRole("button", { name: "Stop", exact: true }), "the agent is not done").toBeVisible();
    await expect(keep).toHaveCount(0);
    expect((await look()).shell, "still at work").toBeGreaterThan(80);
    await expect(keep).toBeVisible({ timeout: 60_000 });
    expect((await look()).shell, "waits for the review").toBeGreaterThan(80);
    await keep.click();
    await expect.poll(async () => (await look()).shell, { timeout: 20_000 }).toBe(0);
    console.log("ok: the character works where the message pointed");
  } finally {
    await page.close();
    await stopServer(server);
  }
}

const browser = await chromium.launch();
try {
  await character(browser);
  await siblings(browser);
  await sprites(browser);
  await point(browser, 1440, 900);
  // The panes stack.
  await point(browser, 1200, 750);
  await point(browser, 700, 900);
} finally {
  await browser.close();
}
