// The Scenes view on a copy of examples/platformer: a moment saved with a key
// held, past what the game's own 15 s timeline holds; started from, the game
// is back in that state, paused, with nothing held, and can be saved again
// from there; renamed, kept over a restart of the app, and deleted.
//
//   npm run test:app-ui     # needs FUNCTOR_BIN (npm run build:cli:debug)
//
// All of it needs FUNCTOR_APP_GPU=1; without, the view says scenes need one.
// APP_UI_SHOTS=<dir> saves stills.
import { appendFileSync } from "node:fs";
import { join } from "node:path";
import { chromium, expect } from "@playwright/test";
import { FUNCTOR, openView, requireBuilt, shot, startServer, stopServer, tempProject, watchErrors, watchState } from "./app.mjs";

const GPU = process.env.FUNCTOR_APP_GPU === "1";

requireBuilt();
if (!FUNCTOR) {
  console.log("skip: scenes (FUNCTOR_BIN is not set)");
  process.exit(0);
}

async function run(browser, width, height) {
  const dir = tempProject("examples/platformer");
  let server = await startServer(0, { dir, gpu: GPU });
  const page = await browser.newPage({ viewport: { width, height } });
  const app = watchState(page);
  const errors = watchErrors(page, { cut: true });
  const pane = page.getByRole("complementary", { name: "Scenes" });
  const cards = pane.getByRole("listitem");
  const save = pane.getByRole("button", { name: "Save this moment" });
  const url = () => app.state?.session?.status.debug_url;
  const get = async () => (await fetch(`${url()}/state`)).json();
  const post = (path, body) => fetch(`${url()}${path}`, { method: "POST", body: JSON.stringify(body) });
  /** The app sees the game paused where the game itself is; its state there. */
  const settled = async () => {
    let state;
    await expect
      .poll(async () => {
        state = await get();
        return state.clock.paused && app.state.scenes.opening === null;
      })
      .toBe(true);
    return state;
  };
  /** Starts from `name` and waits until the game is there. */
  const open = async (name) => {
    const before = app.state.session.id;
    await pane.getByRole("button", { name: `Start from ${name}` }).click();
    await expect.poll(() => app.state.session.id).toBe(before + 1);
    await expect.poll(() => app.state.scenes.opening, { timeout: 60_000 }).toBe(null);
    expect(app.state.session.status, app.state.session.status.reason).toMatchObject({ kind: "running" });
    return settled();
  };
  try {
    await page.goto(server.url);
    await openView(page, "Scenes");
    await expect(pane.getByTestId("scenes-empty")).toHaveText("No scenes yet. Play to a moment you want to come back to, then save it.");
    await expect(save).toBeEnabled({ timeout: 60_000 });
    await save.click();
    if (!GPU) {
      await expect(pane.getByRole("alert")).toHaveText("Scenes need a GPU, which this app runs without.");
      expect(errors, "console errors").toEqual([]);
      return console.log(`ok  ${width}x${height}, no GPU`);
    }
    await expect(pane.getByRole("alert")).toHaveText("The game has not started: play to the moment first.");

    // Right held through 20 s of play, still held at the moment saved.
    await post("/input", { type: "key", key: "right", down: true });
    await post("/time", { type: "advance", dts: 1 / 60, frames: 1200 });
    await expect.poll(async () => (await get()).frame, { timeout: 60_000 }).toBe(1200);
    const first = await settled();
    expect(first.clock.recorded.oldest, "the game no longer holds the start").toBeGreaterThan(1);
    await save.click();
    await expect(cards).toHaveCount(1);
    await expect(cards.first()).toContainText("Scene 10:20 in, saved just now");
    await expect(pane.getByRole("alert")).toHaveCount(0);

    // Started from, on code edited since: the same state, and nothing held.
    appendFileSync(join(dir, "game.fun"), "\nlet unused = 1.0\n");
    const again = await open("Scene 1");
    expect({ frame: again.frame, model: again.model }).toEqual({ frame: 1200, model: first.model });
    expect(first.input.held_keys).toEqual(["Right"]);
    expect(again.input.held_keys).toEqual([]);

    // Played on from there, that is a scene too.
    await post("/time", { type: "advance", dts: 1 / 60, frames: 60 });
    await expect.poll(async () => (await get()).frame).toBe(1260);
    const second = await settled();
    await save.click();
    await expect(cards).toHaveCount(2);
    await expect(cards.first()).toContainText("Scene 20:21 in");
    const there = await open("Scene 2");
    expect({ frame: there.frame, model: there.model }).toEqual({ frame: 1260, model: second.model });
    const drawn = () => pane.locator("img").evaluateAll((all) => all.map((i) => i.complete && i.naturalWidth > 0));
    await expect.poll(drawn).toEqual([true, true]);

    await pane.getByRole("button", { name: "Rename Scene 1" }).click();
    await pane.getByRole("textbox", { name: "Scene name" }).fill("The far ledge");
    await page.keyboard.press("Enter");
    await expect(pane.getByRole("button", { name: "Start from The far ledge" })).toBeVisible();
    await shot(page, `scenes-${width}`);

    await stopServer(server);
    server = await startServer(0, { dir, gpu: GPU, home: server.home });
    await page.goto("about:blank");
    await page.goto(server.url);
    await openView(page, "Scenes");
    await expect(cards).toHaveCount(2);
    await pane.getByRole("button", { name: "Delete Scene 2" }).click();
    await shot(page, `scenes-delete-${width}`);
    await pane.getByRole("button", { name: "Delete", exact: true }).click();
    await expect(cards).toHaveCount(1);
    await expect(cards.first()).toContainText("The far ledge");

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
