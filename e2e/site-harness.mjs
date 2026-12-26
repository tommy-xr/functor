// What a browser test of the site starts with: a fresh build, a server on a port
// of its own, Chromium, and a tally of checks.
import { spawn, spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { chromium } from "@playwright/test";

const ROOT = fileURLToPath(new URL("..", import.meta.url));

/** Open a game from the chooser. */
export const pick = async (page, id) => {
  await page.click("#example-picker");
  await page.click(`#games button[value="${id}"]`);
};

/** The id of the game the page says is open. */
export const picked = (page) => page.$eval("#example-picker", (button) => button.value);

export const startSite = async (port) => {
  const BASE = `http://127.0.0.1:${port}`;
  const answers = () =>
    fetch(BASE).then(
      () => true,
      () => false
    );
  const build = spawnSync("node", ["site/build.mjs"], { cwd: ROOT, stdio: "inherit" });
  if (build.status !== 0) process.exit(build.status ?? 1);
  if (await answers()) {
    console.error(`port ${port} is already in use — kill the process on it first`);
    process.exit(1);
  }
  const server = spawn("node", ["site/serve.mjs", "--port", String(port)], {
    cwd: ROOT,
    stdio: "ignore",
  });
  process.on("exit", () => server.kill());
  for (let i = 0; !(await answers()); i++) {
    if (i > 50) throw new Error("site server never came up");
    await new Promise((r) => setTimeout(r, 200));
  }
  const browser = await chromium.launch();

  /** Did `fn` become true in the page? */
  const comes = (page, fn, arg = null, timeout = 40000) =>
    page.waitForFunction(fn, arg, { timeout }).then(
      () => true,
      () => false
    );

  let failures = 0;
  return {
    BASE,
    browser,
    check(ok, what, detail = "") {
      console.log(`${ok ? "  ok" : "FAIL"}  ${what}${ok ? "" : ` — ${detail}`}`);
      if (!ok) failures += 1;
    },
    comes,
    /** Is the game running? */
    live: (page) => comes(page, () => window.__sandbox?.status().state === "live"),
    async finish() {
      await browser.close();
      console.log(failures ? `${failures} failed` : "all passed");
      process.exit(failures ? 1 : 0);
    },
  };
};
