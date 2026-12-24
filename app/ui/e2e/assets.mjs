// The Assets view, headless: what a project's `assets.fun` lists, by kind,
// naming one in the message, and a new asset appearing on its own.
// Run by `npm run test:app-ui`; APP_UI_SHOTS=<dir> saves stills.
import { rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { chromium, expect } from "@playwright/test";
import { openView, requireBuilt, shot, startServer, stopServer, tempProject, watchErrors } from "./app.mjs";

requireBuilt();

/** The Assets view's lists, by heading: each asset's name and file. */
const listed = (pane) =>
  pane.locator("section").evaluateAll((all) =>
    Object.fromEntries(
      all.map((s) => [
        s.querySelector("h3").textContent,
        [...s.querySelectorAll("li button")].map((b) => [...b.children].map((c) => c.textContent).join(" ")),
      ]),
    ),
  );

async function run(browser, width, height) {
  const dir = tempProject("examples/lighting");
  const server = await startServer(0, { dir });
  const page = await browser.newPage({ viewport: { width, height } });
  const errors = watchErrors(page);
  const pane = page.getByRole("complementary", { name: "Assets" });
  const composer = page.getByRole("textbox", { name: "Message the agent" });
  try {
    await page.goto(server.url);
    await openView(page, "Assets");
    const before = {
      Models: ["shark shark.glb"],
      Textures: ["bumps_normal bumps-normal.png"],
      Sounds: ["gunshot gunshot.wav", "water_loop water-loop.wav", "wind_loop wind-loop.wav"],
    };
    await expect.poll(() => listed(pane)).toEqual(before);
    await shot(page, `assets-${width}`);

    // Started: its row in the composer has moved what is below it.
    await expect(page.locator(".titlebar [class*='pill-session-']")).not.toContainText("starting");
    await expect(page.getByRole("group", { name: "Transport" }).getByRole("button", { name: "Play" })).toBeVisible();
    // A click names the asset where the message is being written, and typing goes on.
    await composer.fill("play");
    await pane.getByRole("button", { name: /^gunshot/ }).click();
    await page.keyboard.type("twice");
    await expect(composer).toBeFocused();
    // Stacked, the composer is below the list: the click brings it into view.
    await expect(page.locator(".composer-wrap")).toBeInViewport({ ratio: 0.99 });
    await expect(composer).toHaveValue("play Assets.gunshot twice");
    await shot(page, `assets-mention-${width}`);

    // An import while the app is open shows without a click.
    writeFileSync(join(dir, "assets.fun"), 'let xbot = Asset.model("https://cdn.example.com/Xbot.glb")\n');
    await expect.poll(() => listed(pane)).toEqual({ Models: ["xbot https://cdn.example.com/Xbot.glb"] });
    rmSync(join(dir, "assets.fun"));
    await expect(pane.getByTestId("assets-empty")).toHaveText(/^No assets yet\. .* ask the agent to import them\.$/);
    await pane.getByTestId("assets-empty").scrollIntoViewIfNeeded();
    await shot(page, `assets-empty-${width}`);

    // So does a new file in Files; deleted, its tab closes.
    writeFileSync(join(dir, "enemies.fun"), "let count = 3\n");
    await openView(page, "Files");
    await page.getByRole("list", { name: "Files" }).getByRole("button", { name: "enemies.fun", exact: true }).click();
    const tab = page.getByRole("tab", { name: "enemies.fun" });
    await expect(tab).toBeVisible();
    rmSync(join(dir, "enemies.fun"));
    await expect(tab).toHaveCount(0);

    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "no sideways scroll").toBe(true);
    expect(errors, "console errors").toEqual([]);
    console.log(`ok  ${width}x${height}`);
  } finally {
    await page.close();
    await stopServer(server);
  }
}

const browser = await chromium.launch();
try {
  await run(browser, 1440, 900);
  await run(browser, 700, 900);
} finally {
  await browser.close();
}
