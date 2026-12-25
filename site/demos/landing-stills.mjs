// The landing page's stills, rendered by examples/neon-run itself: the loop's
// five pictures and Gyro's portrait. Needs a built site (npm run site:build).
//
//   node site/demos/landing-stills.mjs [out-dir]     # -> site/media/landing/*.jpg
import { chromium } from "@playwright/test";
import { spawn } from "node:child_process";
import { mkdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("../..", import.meta.url));
const OUT = resolve(process.argv[2] ?? join(ROOT, "site/media/landing"));
const PORT = Number(process.env.FUNCTOR_SITE_PORT ?? 8126);
const BASE = `http://127.0.0.1:${PORT}`;
// The landing page's first request (src/landing.ts).
const RAMP = ["let ramps = []", "let ramps = [\n  { at: -3.2, run: 1.8, rise: 1.2 }]"];

mkdirSync(OUT, { recursive: true });
const server = spawn("node", ["site/serve.mjs", "--port", String(PORT)], { cwd: ROOT, stdio: "ignore" });
process.on("exit", () => server.kill());
for (let tries = 0; ; tries++) {
  if (await fetch(BASE).then((r) => r.ok, () => false)) break;
  if (tries > 50) throw new Error("the site server never came up");
  await new Promise((done) => setTimeout(done, 100));
}
// The GPU where there is one: software WebGL takes minutes at this size.
const browser = await chromium.launch({
  args: process.platform === "darwin" ? ["--use-angle=metal", "--enable-gpu"] : [],
});

/** Open a game and hand `film` its controls; frames count from the game's start. */
const scene = async (entry, siblings, viewport, film) => {
  const page = await browser.newPage({ viewport });
  const files = [entry, ...siblings.map((name) => `examples/neon-run/${name}.fun`)];
  const query = new URLSearchParams({ game: entry, scrubber: "hidden", cursor: "visible" });
  for (const file of files) query.append("file", file);
  await page.goto(`${BASE}/player.html?${query}`);
  await page.waitForFunction(() => window.__scrub?.frame() > 0, null, { timeout: 60000 });
  await film({
    shoot: (name) => page.screenshot({ path: join(OUT, `${name}.jpg`), type: "jpeg", quality: 86 }),
    /** Play on to a frame and stop exactly there. */
    playTo: async (frame) => {
      await page.evaluate(() => window.__scrub.paused() && window.__scrub.togglePause());
      await page.waitForFunction((f) => window.__scrub.frame() >= f, frame, { timeout: 60000 });
      await page.evaluate(() => window.__scrub.togglePause());
      await page.waitForFunction(() => window.__scrub.paused());
      await page.evaluate((f) => window.__scrub.seek(f), frame);
      await page.waitForTimeout(600);
    },
    seek: async (frame) => {
      await page.evaluate((f) => window.__scrub.seek(f), frame);
      await page.waitForTimeout(600);
    },
    press: (digit) =>
      page.evaluate(
        (code) =>
          window.__scrub.scheduleKeyInputs([
            { frame: 1, code, isDown: true },
            { frame: 2, code, isDown: false },
          ]),
        34 + digit
      ),
    look: async (enabled) => {
      await page.evaluate(
        (on) => window.__scrub.setPreview({ enabled: on, seconds: 1.4, rate: 3, mode: 3 }),
        enabled
      );
      await page.waitForTimeout(1200);
    },
    edit: async ([from, to]) => {
      const ok = await page.evaluate(
        async ([entry, from, to]) => {
          const source = (await (await fetch(entry)).text()).replace(from, to);
          return new Promise((done) => {
            addEventListener("message", ({ data }) => {
              if (data?.type === "functor-lang-set-source-result") done(data.ok);
            });
            postMessage({ type: "functor-lang-set-source", source, id: 1 }, "*");
          });
        },
        [entry, from, to]
      );
      if (!ok) throw new Error("the ramp edit was rejected");
      await page.waitForTimeout(600);
    },
  });
  await page.close();
};

const GAME = ["examples/neon_run.fun", ["neon", "abyss"], { width: 1440, height: 900 }];
await scene(...GAME, async (game) => {
  await game.playTo(119);
  await game.shoot("fall");
  await game.edit(RAMP);
  await game.seek(66);
  await game.shoot("back");
  await game.look(true);
  await game.shoot("ahead");
  await game.look(false);
  await game.playTo(122);
  await game.shoot("kept");
});
await scene(...GAME, async (game) => {
  await game.playTo(40);
  await game.press(1);
  await game.playTo(66);
  await game.shoot("build");
});
// Shown while the game loads: wider than any screen shows, cropped at the sides.
await scene(GAME[0], GAME[1], { width: 3000, height: 800 }, async (game) => {
  await game.playTo(119);
  await game.shoot("poster");
});
await scene("examples/neon-run/moods.fun", ["neon", "gyro"], { width: 1600, height: 1200 }, async (game) => {
  await game.playTo(40);
  await game.shoot("gyro");
});
await browser.close();
process.exit(0);
