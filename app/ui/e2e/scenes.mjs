// The Scenes view on a copy of examples/platformer: a moment saved with a key
// held, past what the game's own 15 s timeline holds; started from, the game
// is back in that state, paused, with nothing held, and can be saved again
// from there; renamed, kept over a restart of the app, and deleted. Then on
// examples/pointer-2d, aimed with the mouse, played live and rewound, which
// must land the same however big the replaying window is.
//
//   npm run test:app-ui     # needs FUNCTOR_BIN (npm run build:cli:debug)
//
// All of it needs FUNCTOR_APP_GPU=1; without, the view says scenes need one.
// APP_UI_SHOTS=<dir> saves stills.
import { appendFileSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { chromium, expect } from "@playwright/test";
import { FUNCTOR, openView, requireBuilt, shot, startServer, stopServer, tempProject, watchErrors, watchState } from "./app.mjs";

const GPU = process.env.FUNCTOR_APP_GPU === "1";

requireBuilt();
if (!FUNCTOR) {
  console.log("skip: scenes (FUNCTOR_BIN is not set)");
  process.exit(0);
}

/** The Scenes view on `page`, and its game over the debug server. */
function driver(page) {
  const app = watchState(page);
  const pane = page.getByRole("complementary", { name: "Scenes" });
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
    // What the game view shows on the way, each frame.
    await page.evaluate(() => {
      const seen = (window.arriving = []);
      const look = () => {
        const view = document.querySelector("[data-testid=game-view]");
        const shows = (el) => el?.complete && el.naturalWidth > 0 && el.offsetWidth > 0;
        seen.push({
          picture: !!view && [...view.querySelectorAll("img")].some(shows),
          says: [...(view?.querySelectorAll("[role=status], .game-message") ?? [])].filter((e) => !e.hidden).map((e) => e.textContent).join(),
        });
        window.arrivingRaf = requestAnimationFrame(look);
      };
      look();
    });
    await pane.getByRole("button", { name: `Start from ${name}` }).click();
    await expect.poll(() => app.state.session.id).toBe(before + 1);
    await expect.poll(() => app.state.scenes.opening, { timeout: 60_000 }).toBe(null);
    await expect(page.getByTestId("game-view").getByRole("status")).toHaveText("Paused");
    await expect(page.locator(".game-scene")).toHaveCount(0);
    await expect(page.getByTestId("game-view").locator("img"), "the game's own").toBeVisible();
    const seen = await page.evaluate(() => (cancelAnimationFrame(window.arrivingRaf), window.arriving));
    expect(seen.filter((f) => !f.picture).length, "frames with no picture").toBeLessThan(4);
    expect(seen.map((f) => f.says).filter((s, i, all) => s && s !== all[i - 1])).toEqual(["Paused", "Getting to the scene…", "Paused"]);
    expect(app.state.session.status, app.state.session.status.reason).toMatchObject({ kind: "running" });
    return settled();
  };
  return { app, pane, save, get, post, settled, open };
}

async function run(browser, width, height) {
  const dir = tempProject("examples/platformer");
  let server = await startServer(0, { dir, gpu: GPU });
  const page = await browser.newPage({ viewport: { width, height } });
  const errors = watchErrors(page, { cut: true });
  const { app, pane, save, get, post, settled, open } = driver(page);
  const cards = pane.getByRole("listitem");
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

    const key = (key, down) => post("/input", { type: "key", key, down });
    /** Plays on to `frame`, and stops there. */
    const play = async (frame) => {
      await post("/time", { type: "advance", dts: 1 / 60, frames: frame - (await get()).frame });
      await expect.poll(async () => (await get()).frame, { timeout: 60_000 }).toBe(frame);
    };
    // 20 s of play, mid-run at the end: right is still held at the moment saved.
    await key("right", true);
    await play(1180); // Fell in the chasm on the way, and started over.
    await key("right", false);
    await key("right", true);
    await play(1200);
    const first = await settled();
    expect(first.clock.recorded.oldest, "the game no longer holds the start").toBeGreaterThan(1);
    expect(first.model.x, "ran right from the start, -6").toBeGreaterThan(-4);
    await save.click();
    await expect(cards).toHaveCount(1);
    await expect(cards.first()).toContainText("Scene 10:20 in, saved just now");
    await expect(pane.getByRole("alert")).toHaveCount(0);

    // Started from, on code edited since: the same state, and nothing held.
    appendFileSync(join(dir, "game.fun"), "\nlet unused = 1.0\n");
    const again = await open("Scene 1");
    expect({ frame: again.frame, model: again.model }).toEqual({ frame: 1200, model: { ...first.model, rightHeld: false } });
    expect(first.input.held_keys).toEqual(["Right"]);
    expect(again.input.held_keys).toEqual([]);

    // Played on from there, that is a scene too.
    await key("left", true);
    await play(1210);
    await key("left", false);
    await play(1260);
    const second = await settled();
    await save.click();
    await expect(cards).toHaveCount(2);
    await expect(cards.first()).toContainText("Scene 20:21 in");
    const there = await open("Scene 2");
    expect({ frame: there.frame, model: there.model }).toEqual({ frame: 1260, model: second.model });
    // On code that runs slower, the same input leads elsewhere.
    const game = join(dir, "game.fun");
    writeFileSync(game, readFileSync(game, "utf8").replace("let runSpeed = 8.0", "let runSpeed = 5.0"));
    const slower = await open("Scene 1");
    expect(slower.frame).toBe(1200);
    expect(slower.model.x, "not as far, from -6").toBeLessThan(again.model.x - 0.5);
    const drawn = () => pane.locator("img").evaluateAll((all) => all.map((i) => i.complete && i.naturalWidth > 0));
    await expect.poll(drawn).toEqual([true, true]);

    await pane.getByRole("button", { name: "Rename Scene 1" }).click();
    await pane.getByRole("textbox", { name: "Scene name" }).fill("The far ledge");
    await page.keyboard.press("Enter");
    await expect(pane.getByRole("button", { name: "Start from The far ledge" })).toBeVisible();
    await shot(page, `scenes-${width}`);

    await page.goto("about:blank"); // Not left retrying a stopped app.
    await stopServer(server);
    server = await startServer(0, { dir, gpu: GPU, home: server.home });
    await page.goto(server.url);
    await openView(page, "Scenes");
    await expect(cards).toHaveCount(2);
    await pane.getByRole("button", { name: "Delete Scene 2" }).click();
    await shot(page, `scenes-delete-${width}`);
    // Escape answers the question, and leaves the view it is in.
    await page.keyboard.press("Escape");
    await expect(pane.getByRole("button", { name: "Delete", exact: true })).toHaveCount(0);
    await expect(cards).toHaveCount(2);
    await pane.getByRole("button", { name: "Delete Scene 2" }).click();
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

/** Aimed by mouse, live: saved after a rewind, it opens on what was picked. */
async function aimed(browser) {
  const server = await startServer(0, { dir: tempProject("examples/pointer-2d"), gpu: true });
  const page = await browser.newPage({ viewport: { width: 1200, height: 700 } });
  const { app, pane, save, get, post, settled, open } = driver(page);
  try {
    await page.goto(server.url);
    await openView(page, "Scenes");
    await expect(save).toBeEnabled({ timeout: 60_000 });
    await expect.poll(async () => (await get()).input.mouse.surface_width, "sized to the page").not.toBe(800);
    const { surface_width: w, surface_height: h } = (await get()).input.mouse;
    /** Clicks the target `dx` world units right of the camera's centre. */
    const click = async (dx) => {
      await post("/input", { type: "mouse_move", x: Math.round(w / 2 + dx * 1.1 * Math.min(w / 20, h / 12)), y: Math.round(h / 2) });
      for (const down of [true, false]) await post("/input", { type: "mouse_button", button: "left", down });
    };
    const picks = async (index) => expect.poll(async () => (await get()).model.selected).toBe(index);
    await post("/time", { type: "resume" });
    await click(3);
    await picks(1);
    const mid = (await get()).frame;
    await click(-3);
    await picks(0);
    await page.waitForTimeout(1500); // Read by the app before it is rewound away.
    await post("/time", { type: "cancel" });
    await post("/seek", { frame: mid });
    await post("/time", { type: "resume" });
    await expect.poll(async () => (await get()).frame).toBeGreaterThan(mid + 30);
    await post("/time", { type: "cancel" });
    const before = await settled();
    expect(before.model.selected).toBe(1);
    await save.click();
    await expect(pane.getByRole("listitem")).toHaveCount(1);
    const after = await open("Scene 1");
    expect({ frame: after.frame, model: after.model }).toEqual({ frame: before.frame, model: before.model });
    expect(app.state.scenes.error).toBe(null);
    console.log("ok  aimed by mouse");
  } finally {
    await page.close();
    await stopServer(server);
  }
}

/** Every key press is a shot, and heard. */
const SHOTS = `
let init = { shots: 0.0 }
let input = (model, key, isDown) =>
  if isDown then ({ model with shots: model.shots + 1.0 }, Effect.play(Assets.laser)) else model
let tick = (model, dt, tts) => model
let draw = (model, tts) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 2.0, -6.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.cube())
`;

/** Silent on its way to the scene, and heard again once played on from there. */
async function heard(browser) {
  const dir = tempProject("examples/asteroids"); // For its sounds.
  rmSync(join(dir, "font.fun"));
  rmSync(join(dir, "lib.fun"));
  writeFileSync(join(dir, "game.fun"), SHOTS);
  const server = await startServer(0, { dir, gpu: true });
  const page = await browser.newPage({ viewport: { width: 1200, height: 700 } });
  const { pane, save, get, post, settled, open } = driver(page);
  /** Plays on `frames`, firing on the first. */
  const fire = async (frames) => {
    const to = (await get()).frame + frames;
    await post("/input", { type: "key", key: "space", down: true });
    await post("/time", { type: "advance", dts: 1 / 60, frames });
    await expect.poll(async () => (await get()).frame).toBe(to);
    await post("/input", { type: "key", key: "space", down: false });
  };
  try {
    await page.goto(server.url);
    await openView(page, "Scenes");
    await expect(save).toBeEnabled({ timeout: 60_000 });
    await fire(30);
    await fire(30);
    await settled();
    const { played } = (await get()).audio;
    await save.click();
    await expect(pane.getByRole("listitem")).toHaveCount(1);
    const there = await open("Scene 1");
    expect(there.audio).toMatchObject({ played: 0, dropped: 2 });
    await fire(30);
    // Without a sound device, nothing is ever played.
    await expect.poll(async () => (await get()).audio.played).toBe(played ? 1 : 0);
    console.log(played ? "ok  heard again" : "ok  no sound device");
  } finally {
    await page.close();
    await stopServer(server);
  }
}

const browser = await chromium.launch();
try {
  await run(browser, 1440, 900);
  await run(browser, 700, 900);
  if (GPU) await aimed(browser);
  if (GPU) await heard(browser);
} finally {
  await browser.close();
}
