// The Headset placement (D21, D5, D27), end to end: `functor-app` with the
// device link on loopback, `device-stub` processes playing headsets, and the
// real `functor run vr` pushing to them through their tunnels. No Headset
// choice until one is connected → paired: Headset shows → chosen: the game
// runs there (the stub gets the load, its card names the project) and the
// Game tab says so with the clock read through the tunnel; pause works, the
// Extrapolate switch is not offered → the stub stops: Away with its fix (the
// session pill says away too), the choice kept → it relinks: Running again →
// a second headset: each by name →
// Pane: the headset is sent back to its boot scene (once it is back, if it
// is away) and the game is here
// again, paused on frame 0 (D37). Runs at 1440×900 and 700×900.
// Then Run on (#1138): with no game running the title bar offers Run on
// Quest 3, which runs it there; and an app started on the project with
// that headset paired runs the game on it once it links.
//
//   FUNCTOR_BIN=target/debug/functor npm run test:app-ui
//
// Skips without FUNCTOR_BIN (it runs `functor run vr`). APP_UI_SHOTS=<dir>
// saves stills of each state at both widths.
import { chromium, expect } from "@playwright/test";
import { FUNCTOR, fromView, gameHome, openView, requireBuilt, shot, startServer, stopServer, stub, tempDir, tempProject, watchErrors, watchExternal, watchState } from "./app.mjs";

const PROJECT = "examples/counter";

requireBuilt();
if (!FUNCTOR) {
  console.log("SKIPPED: headset placement — set FUNCTOR_BIN (npm run build:cli:debug)");
  process.exit(0);
}

/** Pairs a stub called `name` to `server`, allowed from `page`'s prompt; it keeps running. */
async function pair(server, page, name, store) {
  const quest = stub(server.link, store, name);
  await quest.line("code ");
  await page.getByTestId("pair-prompt").getByRole("button", { name: "Allow" }).click();
  await quest.line("linked ");
  return quest;
}

async function headset(browser, width, height) {
  const server = await startServer(0, { dir: tempProject(PROJECT), deviceLink: true });
  const page = await browser.newPage({ viewport: { width, height } });
  const app = watchState(page);
  const errors = watchErrors(page, { cut: true });
  const external = watchExternal(page);
  const control = page.getByRole("group", { name: "Where the game shows" });
  const view = page.getByTestId("game-view");
  const transport = page.getByRole("group", { name: "Transport" });
  const devices = page.getByRole("complementary", { name: "Devices" });
  const card = (name) => devices.getByTestId("device-card").filter({ hasText: name });
  const status = () => app.state?.session?.status;
  const game = () => app.state?.layouts[PROJECT]?.game;
  try {
    await page.goto(server.url);
    // Here, paused on frame 0 (D37); no headset, no Headset choice.
    await expect.poll(() => status()?.kind, { timeout: 60_000 }).toBe("running");
    const offered = page.getByRole("menu", { name: "View" }).getByRole("menuitem");
    await gameHome(page).click();
    await expect(offered.nth(1)).toHaveText("Own window");
    await expect(offered.filter({ hasText: "Quest 3" })).toHaveCount(0);
    await page.keyboard.press("Escape");

    const store = tempDir("functor-stub-");
    let quest = await pair(server, page, "Quest 3", store);
    await gameHome(page).click();
    await expect(offered.filter({ hasText: "Quest 3" })).toBeVisible();
    await shot(page, `headset-offered-${width}`);

    // Chosen: the game runs on the headset, which now owns it.
    const native = app.state.session.id;
    await offered.filter({ hasText: "Quest 3" }).click();
    expect(await quest.line("request POST /load-project")).toContain("name=counter");
    await expect.poll(() => status()?.debug_url).toBe(app.state.devices.list[0].tunnel);
    expect(app.state.session.id).toBeGreaterThan(native);
    await expect(control.getByRole("button", { name: "Headset" })).toHaveAttribute("aria-pressed", "true");
    await expect(view).toContainText("Running on Quest 3");
    await expect(view.getByRole("status")).toHaveText("On the headset");
    await expect(page.getByText("Headset session · running")).toBeVisible();
    await expect(view).toContainText(/Frame \d+ · Playing/);
    await expect(transport).toBeVisible();
    await expect(transport.getByRole("button", { name: /Extrapolate/ })).toHaveCount(0);
    // Its card names the project with the next heartbeat.
    await openView(page, "Devices");
    await expect(card("Quest 3")).toContainText("counter", { timeout: 15_000 });
    await shot(page, `headset-running-${width}`);
    // What the headset says it is loading shows on its card, the session
    // pill and the Game tab; when its card hides, they say it runs again.
    const loading = (lines) => fetch(`${app.state.devices.list[0].tunnel}/stub-loading`, { method: "POST", body: lines.join("\n") });
    await loading(["receiving", "RECEIVING PROJECT", "23.0 of 67.5 MB (34%), 4 of 9 files"]);
    await expect(card("Quest 3")).toContainText("Sending to headset");
    await expect(card("Quest 3")).toContainText("23.0 of 67.5 MB (34%), 4 of 9 files");
    await expect(page.getByText("Headset session · sending 34%")).toBeVisible();
    await expect(view).toContainText("Sending to Quest 3");
    await shot(page, `headset-sending-${width}`);
    await loading(["assets", "LOADING ASSETS", "2 of 6"]);
    await expect(card("Quest 3")).toContainText("Loading assets");
    await expect(page.getByText("Headset session · loading assets")).toBeVisible();
    await shot(page, `headset-loading-assets-${width}`);
    await loading([]);
    await expect(page.getByText("Headset session · running")).toBeVisible();
    await expect(view).toContainText("Running on Quest 3");
    await expect(card("Quest 3")).toContainText("counter");
    await openView(page, "Devices");

    // The transport drives the headset through its tunnel.
    await transport.getByRole("button", { name: "Pause" }).click();
    await quest.line("request POST /time");
    await expect(view).toContainText(/Frame \d+ · Paused/);
    await transport.getByRole("button", { name: "Play" }).click();
    await expect(view).toContainText(/Frame \d+ · Playing/);

    // The link drops: said, with its one fix; the choice is kept.
    await quest.stop();
    await expect(view).toContainText("Quest 3: Away");
    await expect(view).toContainText("Put the headset on and open Functor");
    await expect(view).toContainText("An edit saved meanwhile loads there once it is back.");
    // One state (D27): the session pill says the headset is away, not "running".
    await expect(page.getByText("Headset session · away")).toBeVisible();
    await expect(page.getByText("Headset session · running")).toHaveCount(0);
    await expect(control.getByRole("button", { name: "Headset" })).toHaveAttribute("aria-pressed", "true");
    await expect(transport).toHaveCount(0);
    expect(game().placement).toBe("headset");
    await shot(page, `headset-away-${width}`);

    // It relinks, its app restarted (a new stub): the same session loads
    // the game there again and follows it.
    const session = app.state.session.id;
    quest = stub(server.link, store, "Quest 3");
    await quest.line("linked ");
    expect(await quest.line("request POST /load-project")).toContain("name=counter");
    const project = (name) => app.state?.devices.list.find((d) => d.name === name)?.state.project;
    await expect.poll(() => project("Quest 3"), { timeout: 15_000 }).toBe("counter");
    await expect(view).toContainText("Running on Quest 3");
    await expect(page.getByText("Headset session · running")).toBeVisible();
    await expect(view).toContainText(/Frame \d+ · Playing/);
    expect(app.state.session.id).toBe(session);

    // Two connected: each is a choice by name.
    const pro = await pair(server, page, "Quest Pro", tempDir("functor-stub-"));
    await expect(control.getByRole("button")).toHaveText(["Pane", "Mini", "Own window", "Quest 3", "Quest Pro"]);
    await expect(control.getByRole("button", { name: "Quest 3" })).toHaveAttribute("aria-pressed", "true");
    await shot(page, `headset-two-${width}`);
    await control.getByRole("button", { name: "Quest Pro" }).click();
    await pro.line("request POST /load-project");
    await quest.line("request POST /load-project 2");
    await expect(view).toContainText("Running on Quest Pro");

    // Back here: the headset returns to its boot scene (an empty load), and
    // the game runs on this computer, paused on frame 0.
    await control.getByRole("button", { name: "Pane" }).click();
    await pro.line("request POST /load-project 2");
    await expect.poll(() => status()?.debug_url).not.toBe(app.state.devices.list[1].tunnel);
    await expect.poll(() => status()?.kind, { timeout: 60_000 }).toBe("running");
    await expect(transport.getByRole("button", { name: "Play" })).toBeVisible();
    await expect(view).not.toContainText("headset");
    expect(game().headset).toBeNull();
    // Neither headset runs it now, as their next heartbeats say.
    for (const name of ["Quest 3", "Quest Pro"]) {
      await expect.poll(() => project(name), { timeout: 15_000 }).toBeNull();
    }
    await shot(page, `headset-back-${width}`);

    // Back here while the headset is away: it is stopped there once it is back.
    await fromView(page, "Quest 3");
    await quest.line("request POST /load-project");
    await expect(view).toContainText("Running on Quest 3");
    await quest.stop();
    await expect(view).toContainText("Quest 3: Away");
    await control.getByRole("button", { name: "Pane" }).click();
    await expect.poll(() => status()?.kind, { timeout: 60_000 }).toBe("running");
    quest = stub(server.link, store, "Quest 3");
    await quest.line("linked ");
    await quest.line("request POST /load-project 2");

    expect(errors, "console errors").toEqual([]);
    expect(external, "non-loopback requests from the page").toEqual([]);
    await quest.stop();
    await pro.stop();
  } finally {
    await page.close();
    await stopServer(server);
  }
}

async function runOn(browser, width, height) {
  const dir = tempProject(PROJECT);
  let server = await startServer(0, { dir, deviceLink: true });
  const page = await browser.newPage({ viewport: { width, height } });
  const app = watchState(page);
  const errors = watchErrors(page, { cut: true });
  const view = page.getByTestId("game-view");
  const run = page.getByTestId("run-on-headset");
  const status = () => app.state?.session?.status;
  const game = () => app.state?.layouts[PROJECT]?.game;
  const store = tempDir("functor-stub-");
  let quest;
  try {
    await page.goto(server.url);
    await expect.poll(() => status()?.kind, { timeout: 60_000 }).toBe("running");
    // Paired now, it does not take the running game; nothing to offer.
    quest = await pair(server, page, "Quest 3", store);
    await expect(page.getByTestId("headset-pill")).toHaveText("Headset · Connected");
    await expect(run).toHaveCount(0);
    expect(game().placement).toBe("pane");

    // Stopped: the title bar offers it, and it runs there.
    await page.getByRole("button", { name: "Stop game" }).click();
    await expect(run).toHaveText("Run on Quest 3");
    await shot(page, `run-on-offered-${width}`);
    await run.click();
    expect(await quest.line("request POST /load-project")).toContain("name=counter");
    await expect(view).toContainText("Running on Quest 3");
    await expect(run).toHaveCount(0);
    expect(game().placement).toBe("headset");
    await shot(page, `run-on-running-${width}`);

    // Back to a pane, then the app starts again on the project: the paired
    // headset takes the game when it links.
    await page.getByRole("group", { name: "Where the game shows" }).getByRole("button", { name: "Pane" }).click();
    await expect.poll(() => game()?.placement).toBe("pane");
    await quest.stop();
    // Off the page first, so it does not try to reconnect to the stopped app.
    await page.goto("about:blank");
    await stopServer(server);
    server = await startServer(0, { dir, deviceLink: true, home: server.home });
    app.state = null;
    await page.goto(server.url);
    await expect.poll(() => status()?.kind, { timeout: 60_000 }).toBe("running");
    expect(game().placement).toBe("pane");
    quest = stub(server.link, store, "Quest 3");
    await quest.line("linked ");
    expect(await quest.line("request POST /load-project")).toContain("name=counter");
    await expect(view).toContainText("Running on Quest 3");
    expect(game()).toMatchObject({ placement: "headset", headset: app.state.devices.list[0].id });

    expect(errors, "console errors").toEqual([]);
    await quest.stop();
  } finally {
    await page.close();
    await stopServer(server);
  }
}

const browser = await chromium.launch();
try {
  for (const [w, h] of [
    [1440, 900],
    [700, 900],
  ]) {
    await headset(browser, w, h);
    console.log(`ok headset at ${w}×${h}`);
    await runOn(browser, w, h);
    console.log(`ok run on headset at ${w}×${h}`);
  }
} finally {
  await browser.close();
}
