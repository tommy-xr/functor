// The game chooser's pictures for examples without box art, shot from the site's
// own player. Needs a built site (npm run site:build).
//
//   npm run demo:chooser-art                          # -> site/media/chooser/*.jpg
//   node site/demos/chooser-art.mjs orbit terrain     # just these
import { chromium } from "@playwright/test";
import { spawn } from "node:child_process";
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { EXAMPLES } from "../src/examples.ts";

const ROOT = fileURLToPath(new URL("../..", import.meta.url));
const OUT = join(ROOT, "site/media/chooser");
const PORT = Number(process.env.FUNCTOR_SITE_PORT ?? 8127);
const BASE = `http://127.0.0.1:${PORT}`;
/** Seconds of play before the picture; 4 unless named. */
const AFTER = { bounce: 2.5, loading: 15, "night-terrain": 12, terrain: 12, "parts-mr": 8 };

mkdirSync(OUT, { recursive: true });
const wanted = process.argv.slice(2);
const targets = EXAMPLES.filter(({ id, gallery }) =>
  wanted.length ? wanted.includes(id) : !gallery
);
const server = spawn("node", ["site/serve.mjs", "--port", String(PORT)], {
  cwd: ROOT,
  stdio: "ignore",
});
process.on("exit", () => server.kill());
for (let tries = 0; ; tries++) {
  if (
    await fetch(BASE).then(
      (r) => r.ok,
      () => false
    )
  )
    break;
  if (tries > 50) throw new Error("the site server never came up");
  await new Promise((done) => setTimeout(done, 100));
}
// The GPU where there is one: software WebGL is too slow for the terrains.
const browser = await chromium.launch({
  args: process.platform === "darwin" ? ["--use-angle=metal", "--enable-gpu"] : [],
});
for (const { id } of targets) {
  const page = await browser.newPage({ viewport: { width: 480, height: 300 } });
  await page.goto(`${BASE}/sandbox.html?example=${id}`);
  // The game over the whole page: nothing else is in the picture.
  await page.addStyleTag({
    content: "#player { position: fixed; inset: 0; z-index: 999; width: 100vw; height: 100vh }",
  });
  await page.waitForFunction(() => window.__sandbox?.status().state === "live", null, {
    timeout: 60000,
  });
  await page.waitForTimeout((AFTER[id] ?? 4) * 1000);
  await page.screenshot({ path: join(OUT, `${id}.jpg`), type: "jpeg", quality: 80 });
  console.log(`[chooser-art] ${id}`);
  await page.close();
}
await browser.close();
process.exit(0);
