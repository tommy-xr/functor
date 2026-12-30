// Focused browser coverage for the site's opt-in Vim keybindings (a
// sandbox feature — the demo hero's mini-editor deliberately has none):
//
//   - the standard default does not fetch the Vim chunk;
//   - opting in through the visible control lazy-loads and persists it;
//   - failed loads remain visible and preserve the right preference;
//   - common normal/insert operations work and normal-mode Tab is inert;
//   - the mode segment colors the status strip by mode (background blocks);
//   - the sandbox keeps the active Vim mode while switching files;
//   - the demo hero stays Vim-free even with the preference persisted;
//   - opting back out removes Vim and persists Standard.

import { spawn, spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { chromium } from "@playwright/test";

const PORT = 8134;
const BASE = `http://127.0.0.1:${PORT}`;
const ROOT = fileURLToPath(new URL("..", import.meta.url));
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

let failures = 0;
const check = (name, ok, detail = "") => {
  console.log(`${ok ? "PASS" : "FAIL"}: ${name}${ok || !detail ? "" : ` — ${detail}`}`);
  if (!ok) failures += 1;
};

const built = spawnSync("node", ["site/build.mjs"], { cwd: ROOT, stdio: "inherit" });
if (built.status !== 0) process.exit(built.status ?? 1);

const server = spawn("node", ["site/serve.mjs", "--port", String(PORT)], {
  cwd: ROOT,
  stdio: "ignore",
});
process.on("exit", () => server.kill());
for (let attempt = 0; ; attempt++) {
  try {
    await fetch(BASE);
    break;
  } catch {
    if (attempt > 50) throw new Error("site server never came up");
    await sleep(200);
  }
}

const browser = await chromium.launch();
try {
  // Failure behavior is part of the option's contract too: an explicit failed
  // opt-in reports the problem without stealing keyboard focus, while an
  // automatic restore failure must not erase the user's saved Vim preference.
  const failureContext = await browser.newContext({ viewport: { width: 1280, height: 800 } });
  const failurePage = await failureContext.newPage();
  await failurePage.route("**/assets/sandbox-dist.js", (route) => route.abort("failed"));
  await failurePage.goto(`${BASE}/sandbox.html?example=hero`);
  await failurePage.waitForFunction(() => window.__sandbox);
  await failurePage.click("#editor-keybindings");
  await failurePage.waitForFunction(() => window.__sandbox.keybindings().error);
  check(
    "failed opt-in reports unavailability and keeps button focus",
    (await failurePage.locator("#editor-keybindings").innerText()) === "vim unavailable" &&
      (await failurePage.evaluate(() => document.activeElement?.id)) === "editor-keybindings" &&
      (await failurePage.getAttribute("#editor-keybindings", "aria-live")) === "polite" &&
      (await failurePage.getAttribute("#editor-keybindings", "aria-disabled")) === "true"
  );
  check(
    "explicit failed opt-in persists Standard",
    (await failurePage.evaluate(() => localStorage.getItem("functor-editor-keybindings-v1"))) ===
      "standard"
  );
  await failurePage.evaluate(() =>
    localStorage.setItem("functor-editor-keybindings-v1", "vim")
  );
  await failurePage.reload();
  await failurePage.waitForFunction(
    () => window.__sandbox && window.__sandbox.keybindings().error
  );
  check(
    "restore-time chunk failure preserves the Vim preference",
    (await failurePage.evaluate(() => localStorage.getItem("functor-editor-keybindings-v1"))) ===
      "vim"
  );
  await failurePage.evaluate(() => document.querySelector("#editor-keybindings").click());
  check(
    "unavailable control does not discard the preserved preference",
    (await failurePage.evaluate(() => localStorage.getItem("functor-editor-keybindings-v1"))) ===
      "vim"
  );
  await failureContext.close();

  // A phone-width strip must keep the keys toggle reachable: the mode segment
  // yields (truncates) rather than pushing the control past the viewport.
  const mobileContext = await browser.newContext({ viewport: { width: 390, height: 844 } });
  const mobilePage = await mobileContext.newPage();
  await mobilePage.goto(`${BASE}/sandbox.html?example=hero`);
  await mobilePage.waitForFunction(() => window.__sandbox);
  await mobilePage.click("[data-view=code]");
  await mobilePage.evaluate(() => window.__sandbox.setKeybindings("vim"));
  await mobilePage.waitForFunction(
    () => window.__sandbox.keybindings().mode === "vim" && !window.__sandbox.keybindings().loading
  );
  const mobileToggle = await mobilePage.locator("#editor-keybindings").boundingBox();
  check(
    "mobile strip keeps the keys toggle in the viewport beside the mode segment",
    mobileToggle !== null &&
      mobileToggle.x >= 0 &&
      mobileToggle.x + mobileToggle.width <= 390 &&
      (await mobilePage.locator("#statusbar .statusbar-vim").isVisible()),
    JSON.stringify(mobileToggle)
  );
  await mobileContext.close();

  const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
  const page = await context.newPage();
  const requested = [];
  page.on("request", (request) => requested.push(new URL(request.url()).pathname));

  // Standard is the default and keeps the adapter off the network.
  await page.goto(`${BASE}/sandbox.html?example=hero`);
  await page.waitForFunction(() => window.__sandbox);
  await sleep(100);
  check(
    "sandbox defaults to Standard keybindings",
    (await page.evaluate(() => window.__sandbox.keybindings().mode)) === "standard" &&
      (await page.locator("#editor-keybindings").innerText()) === "standard"
  );
  check(
    "sandbox keeps keybindings in the status bar",
    (await page.locator("#statusbar > .statusbar-strip > #editor-keybindings").count()) === 1 &&
      (await page.locator(".sandbox-controls #editor-keybindings").count()) === 0
  );
  check(
    "sandbox does not fetch Vim before opt-in",
    !requested.includes("/assets/sandbox-dist.js"),
    requested.filter((path) => path.startsWith("/assets/")).join(", ")
  );

  // The visible option owns the transition and advertises its pressed state.
  await page.click("#editor-keybindings");
  await page.waitForFunction(
    () => window.__sandbox.keybindings().mode === "vim" && !window.__sandbox.keybindings().loading
  );
  check("sandbox fetches its lazy Vim chunk after opt-in", requested.includes("/assets/sandbox-dist.js"));
  check(
    "sandbox Vim control reports enabled",
    (await page.getAttribute("#editor-keybindings", "aria-pressed")) === "true" &&
      (await page.locator("#editor-keybindings").innerText()) === "vim"
  );
  check(
    "sandbox shows the Vim mode in the status bar strip",
    (await page.locator("#statusbar .statusbar-vim").innerText()).includes("NORMAL") &&
      (await page.getAttribute("#statusbar .statusbar-vim", "data-vim-mode")) === "normal" &&
      (await page.locator("#editor .cm-vim-panel").count()) === 0
  );
  // The mode block colors the segment's BACKGROUND (airline-style) with the
  // theme's dark ink on top — cyan here in Normal (--cyan).
  const segmentPaint = () =>
    page.locator("#statusbar .statusbar-vim").evaluate((el) => {
      const style = getComputedStyle(el);
      return { background: style.backgroundColor, ink: style.color };
    });
  const normalPaint = await segmentPaint();
  check(
    "Normal mode paints the segment background cyan with dark ink",
    normalPaint.background === "rgb(65, 216, 230)" && normalPaint.ink === "rgb(15, 12, 29)",
    JSON.stringify(normalPaint)
  );
  await page.locator("#editor .cm-content").focus();
  await page.keyboard.press("Escape");
  await page.keyboard.press("i");
  await page.waitForFunction(() =>
    document.querySelector("#statusbar .statusbar-vim")?.textContent?.includes("INSERT")
  );
  check(
    "Insert mode paints the segment background green",
    (await segmentPaint()).background === "rgb(111, 220, 146)"
  );
  await page.keyboard.press("Escape");
  await page.keyboard.press("V");
  await page.waitForFunction(() =>
    document.querySelector("#statusbar .statusbar-vim")?.textContent?.includes("VISUAL LINE")
  );
  check(
    "Visual Line mode paints the segment background pink",
    (await segmentPaint()).background === "rgb(232, 88, 184)"
  );
  await page.keyboard.press("Escape");

  const source = "alpha\nbeta\ngamma\n";
  await page.evaluate((text) => window.__sandbox.setSource(text), source);
  await page.locator("#editor .cm-content").focus();
  await page.keyboard.press("Escape");
  await page.keyboard.press("g");
  await page.keyboard.press("g");
  const beforeTab = await page.evaluate(() => window.__sandbox.source());
  await page.keyboard.press("Tab");
  const afterTab = await page.evaluate(() => window.__sandbox.source());
  check("Tab is inert in Vim normal mode", afterTab === beforeTab, afterTab);

  await page.keyboard.press("j");
  await page.keyboard.press("d");
  await page.keyboard.press("d");
  const afterDelete = await page.evaluate(() => window.__sandbox.source());
  check("Vim normal-mode operator edits the buffer", afterDelete === "alpha\ngamma\n", afterDelete);
  await page.keyboard.press("u");
  check(
    "Vim undo restores the edit",
    (await page.evaluate(() => window.__sandbox.source())) === source
  );
  await page.keyboard.press("g");
  await page.keyboard.press("g");
  await page.keyboard.press("0");
  await page.keyboard.press("i");
  await page.keyboard.type("Z");
  await page.keyboard.press("Escape");
  check(
    "Vim insert mode returns to Normal with Escape",
    (await page.evaluate(() => window.__sandbox.source())).startsWith("Zalpha") &&
      (await page.locator("#statusbar .statusbar-vim").innerText()).includes("NORMAL")
  );

  // Vim handles Escape before CodeMirror's keymaps; confirm autocomplete still
  // closes while that same key returns the adapter to Normal.
  const langReady = await page.evaluate(() => window.__lang.ready);
  check("language intelligence is ready for the Vim completion check", langReady);
  if (langReady) {
    const completionSource = "let init = 0.0\nlet shape = Scene.";
    await page.keyboard.press("i");
    await page.evaluate(
      (text) => window.__sandbox.triggerComplete(text, text.length),
      completionSource
    );
    await page.waitForFunction(
      () => document.querySelectorAll(".cm-tooltip-autocomplete .cm-completionLabel").length > 0
    );
    await page.keyboard.press("Escape");
    await page.waitForFunction(() => !document.querySelector(".cm-tooltip-autocomplete"));
    check(
      "Escape closes completion and returns Vim to Normal",
      (await page.locator("#statusbar .statusbar-vim").innerText()).includes("NORMAL")
    );

    // VSCodeVim's `gh`: summon the hover info (the wasm's type) at the caret;
    // any cursor motion dismisses it.
    await page.evaluate(() =>
      window.__sandbox.setSource(
        'let height = () => Physics.position(Physics.tag("ball")).y\nlet tall = height()'
      )
    );
    // The analysis closes an open hover, so let it land first.
    const marks = page.locator(".cm-inlay", { hasText: /^!$/ });
    await marks.nth(1).waitFor();
    await page.locator("#editor .cm-content").focus();
    await page.keyboard.press("Escape");
    await page.keyboard.press("g");
    await page.keyboard.press("g");
    await page.keyboard.press("0");
    await page.keyboard.press("w");
    await page.keyboard.press("g");
    await page.keyboard.press("h");
    await page.waitForFunction(() => document.querySelector(".cm-hover-type"));
    check(
      "gh shows hover info at the cursor",
      (await page.locator(".cm-hover-type").innerText()).length > 0
    );
    await page.keyboard.press("l");
    await page.waitForFunction(() => !document.querySelector(".cm-hover-type"));
    check("cursor motion dismisses the gh hover", true);

    // `height()`: the name has its read's path, the `(` after its `!` doesn't.
    const gh = async () => {
      await page.keyboard.press("g");
      await page.keyboard.press("h");
      await page.locator(".cm-hover-type").waitFor();
      return page.locator(".cm-hover-type").innerText();
    };
    for (const key of ["j", "$", "h"]) await page.keyboard.press(key);
    const onParen = await gh();
    await page.keyboard.press("h");
    const onName = await gh();
    check(
      "gh shows the path to a read on the marked name, not on the character after it",
      onName.includes("height → Physics.position") && !onParen.includes("reads"),
      JSON.stringify([onName, onParen])
    );
  }

  // Vim is a sandbox feature: even with the preference persisted, the
  // demo hero mounts no control and fetches no adapter chunk — the only
  // hero- assets are the island shell and its (Vim-free) deferred module.
  await page.goto(`${BASE}/demo-hero.html`);
  await page.waitForFunction(() => window.__hero);
  await page.locator(".hero-editor .cm-content").waitFor({ state: "visible" });
  check(
    "hero stays Vim-free with the preference persisted",
    (await page.evaluate(() => window.__hero.keybindings === undefined)) &&
      (await page.locator(".hero-editor .editor-keybindings-toggle").count()) === 0 &&
      !requested.some(
        (path) => path.startsWith("/assets/hero-") && path !== "/assets/hero-hero-app.js"
      )
  );

  // The persisted preference reaches a project of several files. The one editor
  // view survives file switches, so the current modal state should too.
  await page.goto(`${BASE}/sandbox.html?example=my-game`);
  await page.waitForFunction(
    () => window.__sandbox && window.__sandbox.keybindings().mode === "vim" && !window.__sandbox.keybindings().loading
  );
  check("My game inherits the Vim preference", true);
  check(
    "My game keeps keybindings in the status bar",
    (await page.locator("#statusbar > .statusbar-strip > #editor-keybindings").count()) === 1 &&
      (await page.locator(".sandbox-controls #editor-keybindings").count()) === 0
  );
  await page.locator("#editor .cm-content").focus();
  await page.keyboard.press("i");
  await page.waitForFunction(() =>
    document.querySelector("#statusbar .statusbar-vim")?.textContent?.includes("INSERT")
  );
  check(
    "My game colors the Insert mode segment",
    (await page.getAttribute("#statusbar .statusbar-vim", "data-vim-mode")) === "insert"
  );
  await page.evaluate(() => window.__sandbox.openFile("palette.fun"));
  check(
    "a file switch preserves Vim insert mode",
    (await page.locator("#statusbar .statusbar-vim").innerText()).includes("INSERT")
  );
  await page.keyboard.press("Escape");

  // Opting out through the control removes the adapter and updates the
  // shared preference for the next page.
  await page.click("#editor-keybindings");
  await page.waitForFunction(() => window.__sandbox.keybindings().mode === "standard");
  check(
    "the option disables Vim keybindings",
    (await page.getAttribute("#editor-keybindings", "aria-pressed")) === "false" &&
      (await page.locator("#editor-keybindings").innerText()) === "standard" &&
      (await page.locator("#statusbar .statusbar-vim").isHidden())
  );
  check(
    "opting out persists Standard",
    (await page.evaluate(() => localStorage.getItem("functor-editor-keybindings-v1"))) === "standard"
  );

  await context.close();
} finally {
  await browser.close();
  server.kill();
}

if (failures) {
  console.error(`RESULT: FAIL (${failures})`);
  process.exit(1);
}
console.log("RESULT: PASS");
