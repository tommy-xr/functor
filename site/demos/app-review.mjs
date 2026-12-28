// Reproducible capture of the app manual's walkthrough GIF: the desktop
// app's end-of-run walkthrough and review, on examples/platformer.
//
// Staged as app-loop.mjs is: a throwaway copy of the platformer with its jump
// weakened to 8.0, and the app's recorded-run seam replaying
// fixtures/jump-walkthrough.jsonl, whose `present` call goes to the run's real
// tool server as an agent's would.
//
// What it records, cropped to the canvas and the chat beside it: the
// walkthrough card on its first step: the changed line of game.fun marked in a pane
// beside the game → Next: the change's diff → Next:
// back to the game → Keep change.
//
// Prereqs: npm run build:app && npm run build:cli, @playwright/test's
// chromium, and ffmpeg on PATH.
//
//   npm run demo:app-review                  # -> site/media/app-review.gif (+ .png)
//   node site/demos/app-review.mjs out.gif   # custom output path
import { chromium } from "@playwright/test";
import {
  ROOT,
  checkFixBuilds,
  gif,
  land,
  outputs,
  platformerCopy,
  record,
  requireBuilt,
  runAndJump,
  saveStill,
  sleep,
  startApp,
  startGame,
  stopServer,
  watchState,
} from "./lib/app.mjs";

const { out, still } = outputs("app-review");
const WIDTH = 1600; // wide enough for the game, the code beside it and the conversation
const HEIGHT = 1100; // tall enough for the walkthrough card and the review card under it
const FPS = 8;

requireBuilt();
checkFixBuilds();
const server = await startApp({ dir: platformerCopy("8.0"), fakeAgent: `${ROOT}site/demos/fixtures/jump-walkthrough.jsonl` });
const browser = await chromium.launch();
try {
  const page = await browser.newPage({ viewport: { width: WIDTH, height: HEIGHT } });
  const app = watchState(page);
  const { view, debugUrl } = await startGame(page, app, server);
  // A jump into the gap, for the app to predict the path from.
  await runAndJump(page, view, debugUrl);
  if (await land(page, debugUrl)) throw new Error("the weakened jump cleared the gap");
  const chat = page.locator(".chat");
  const input = chat.getByLabel("Message the agent");
  await input.fill("The jump falls short. Make it clear the gap.");
  await input.press("Enter");

  // The run ends, and the app draws the path before and after its change.
  await chat.getByTestId("task-status").filter({ hasText: "Ready for review" }).waitFor({ timeout: 30_000 });
  const evidence = () => app.state.tasks[0].evidence?.state.kind;
  for (let i = 0; evidence() !== "shown"; i++) {
    if (i > 180) throw new Error(`no path before and after: ${evidence()}`);
    await sleep(500);
  }
  // Started, the walkthrough's first step opens game.fun beside the game, line 22 marked.
  const card = chat.getByTestId("walkthrough");
  await card.getByRole("button", { name: "Start" }).click();
  await page.getByTestId("code-mark").waitFor();
  await card.evaluate((el) => el.scrollIntoView({ block: "start" }));
  // From the canvas to the page's right edge, below the title bar.
  const canvas = await page.locator(".canvas").boundingBox();
  const [x, y] = [Math.round(canvas.x), Math.round(canvas.y)];
  const clip = { x, y, width: WIDTH - x, height: HEIGHT - y };
  await sleep(500);
  const rec = await record(page);
  await sleep(2200);
  await saveStill(page, still, clip);

  await card.getByRole("button", { name: "Next" }).click();
  await page.getByTestId("diff-view").waitFor();
  await sleep(2600);
  await card.getByRole("button", { name: "Next" }).click();
  await card.locator(".walk-count").filter({ hasText: "Step 3 of 3" }).waitFor();
  await sleep(1500);

  await chat.getByTestId("review-card").getByRole("button", { name: "Keep change" }).click();
  await chat.getByTestId("task-status").filter({ hasText: "Kept" }).waitFor();
  await sleep(800);
  gif(await rec.stop(), out, { fps: FPS, clip, width: 1200 });
} finally {
  await browser.close();
  await stopServer(server);
}
