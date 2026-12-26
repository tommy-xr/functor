// The game chooser's pictures for examples without box art, shot from the site's
// own player. Needs a built site (npm run site:build).
//
//   npm run demo:chooser-art                          # -> site/media/chooser/*.jpg
//   node site/demos/chooser-art.mjs orbit terrain     # just these
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { EXAMPLES } from "../src/examples.ts";
import { openSite } from "./lib/site.mjs";

const ROOT = fileURLToPath(new URL("../..", import.meta.url));
const OUT = join(ROOT, "site/media/chooser");
/** Seconds of play before the picture; 4 unless named. */
const AFTER = { bounce: 2.5, loading: 15, "night-terrain": 12, terrain: 12, "parts-mr": 8 };

mkdirSync(OUT, { recursive: true });
const wanted = process.argv.slice(2);
const targets = EXAMPLES.filter(({ id, shelf, gallery }) =>
  wanted.length ? wanted.includes(id) : shelf && !gallery
);
const { base, browser } = await openSite();
for (const { id } of targets) {
  const page = await browser.newPage({ viewport: { width: 480, height: 300 } });
  await page.goto(`${base}/sandbox.html?example=${id}`);
  // The game over the whole page: nothing else is in the picture.
  await page.addStyleTag({
    content: "#player { position: fixed; inset: 0; z-index: 999; width: 100vw; height: 100vh }",
  });
  await page.waitForFunction(() => window.__sandbox?.status().state === "live", null, {
    timeout: 60000,
  });
  // Nor the player's own mouse button.
  await page.frames().at(-1).addStyleTag({ content: "#mouselook { display: none }" });
  await page.waitForTimeout((AFTER[id] ?? 4) * 1000);
  await page.screenshot({ path: join(OUT, `${id}.jpg`), type: "jpeg", quality: 80 });
  console.log(`[chooser-art] ${id}`);
  await page.close();
}
await browser.close();
process.exit(0);
