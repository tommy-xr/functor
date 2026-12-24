// The instruction scope (D39), end to end against the fake agent: the
// composer's control shows the project's level; a new task can read less,
// and that level reaches the runner; the project's default is kept across a
// restart; Codex offers only the full level, and says why; the review's
// panel says it always runs isolated; the Functor checkout (functor_repo) is
// refused until it is one, then reaches the runner as a second folder and is
// kept across a restart. Runs at 1440×900 and 700×900.
//
//   npm run test:app-ui
//
// APP_UI_SHOTS=<dir> saves stills of the composer, the open panel (Claude,
// Codex, and a task that keeps its level) and the review's panel, at both
// widths.
import { mkdirSync, realpathSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { chromium, expect } from "@playwright/test";
import { ROOT, gameHome, git, reopen, requireBuilt, shot, startServer, stopServer, tempDir, tempProject, watchErrors, watchExternal, watchState } from "./app.mjs";

const FIXTURE = `${ROOT}app/ui/e2e/fixtures/scope.jsonl`;
const PHASE = { timeout: 10_000 };

requireBuilt();

/** The levels the fake agent was run at, as it logs them, and its folders
 *  (`seen.folders`). Read by whole lines: stderr is unbuffered, so one
 *  logged line can arrive in pieces. */
function setups(server) {
  const seen = [];
  seen.folders = [];
  let rest = "";
  server.child.stderr.on("data", (d) => {
    const lines = (rest + d).split("\n");
    rest = lines.pop();
    for (const line of lines) {
      const m = line.match(/\[fake agent\] setup: (\w+)/);
      if (m) seen.push(m[1]);
      const f = line.match(/\[fake agent\] folders: (.*)$/);
      if (f) seen.folders.push(JSON.parse(f[1]));
    }
  });
  return seen;
}

/** A git checkout carrying the apply-feedback skill, as a Functor one does. */
function functorCheckout() {
  const repo = realpathSync(tempDir("functor-app-e2e-functor-"));
  mkdirSync(join(repo, ".claude/skills/apply-feedback"), { recursive: true });
  writeFileSync(join(repo, ".claude/skills/apply-feedback/SKILL.md"), "# apply-feedback\n");
  git(repo, "init", "-q", "-b", "main");
  return repo;
}

async function scopeView(browser, width, height) {
  const dir = tempProject("examples/counter");
  let server = await startServer(0, { dir, fakeAgent: FIXTURE });
  let seen = setups(server);
  const page = await browser.newPage({ viewport: { width, height } });
  const errors = watchErrors(page);
  const external = watchExternal(page);
  const app = watchState(page);
  const dock = page.locator(".chat");
  const input = dock.getByLabel("Message the agent");
  const toggle = dock.getByRole("button", { name: /^(Setup|Project only|Isolated)$/ });
  const panel = dock.getByRole("dialog", { name: "Setup" });
  const level = (name) => panel.getByRole("radio", { name: new RegExp(`^${name}`) });
  const more = () => panel.getByText("Advanced").click();
  // Disabled when the chat is already on a new task (after a reopen, say).
  const newTask = async () => {
    const button = dock.getByRole("button", { name: "New task", exact: true });
    if (await button.isEnabled()) await button.click();
    await expect(dock.locator("#chat-heading")).toHaveText("New task");
  };
  const ask = async (text) => {
    await input.fill(text);
    await input.press("Enter");
    await expect(dock.getByTestId("agent-stance")).toHaveText("Done", PHASE);
  };
  try {
    await page.goto(server.url);
    await expect(gameHome(page)).toBeVisible();

    // The project's level: all of the user's setup.
    await expect(toggle).toHaveText("Setup");
    await shot(page, `scope-composer-${width}`);
    await toggle.click();
    await expect(level("Yours and the project's")).toBeChecked();
    await page.waitForTimeout(200); // Eased in.
    await shot(page, `scope-panel-${width}`);
    // The rest is a click away.
    const detail = panel.getByText("nor the permission rules and hooks in your user settings");
    await expect(detail).toBeHidden();
    await more();
    await expect(detail).toBeVisible();
    await expect(panel.getByText("a shell command your settings allow is denied")).toBeVisible();
    await shot(page, `scope-advanced-${width}`);

    // A new task reads less, and the runner gets that level.
    await level("Isolated").check();
    await expect(toggle).toHaveText("Isolated");
    await page.keyboard.press("Escape");
    await ask("Where does the count start?");
    await expect.poll(() => seen.at(-1), PHASE).toBe("Isolated");
    // The task keeps it, fixed (its session holds what it read); a new task
    // goes back to the project's.
    await expect(toggle).toHaveText("Isolated");
    await toggle.click();
    await expect(level("Yours and the project's")).toBeDisabled();
    await expect(panel).toContainText("A task keeps the choice it started with");
    await shot(page, `scope-kept-${width}`);
    await page.keyboard.press("Escape");
    await newTask();
    await expect(toggle).toHaveText("Setup");

    // The Functor checkout: refused until it is one, then a run's second folder.
    const checkout = functorCheckout();
    const repoField = panel.getByLabel(/^Functor repo/);
    const reason = panel.locator(".reason");
    await toggle.click();
    await more();
    await expect(repoField).toHaveValue("");
    await repoField.fill(`${checkout}/nope`);
    await repoField.press("Enter");
    await expect(reason).toHaveText(`${checkout}/nope: it does not exist`);
    // Reopened, its reason shows; closed by hand, Advanced stays closed.
    await page.keyboard.press("Escape");
    await toggle.click();
    await expect(reason).toBeVisible();
    await more();
    await level("Isolated").check();
    await level("Yours and the project's").check();
    await expect(reason).toBeHidden();
    await more();
    // Clicking away closes the panel, which saves what was typed.
    await repoField.fill(checkout);
    await page.locator(".titlebar").click();
    await expect(panel).toBeHidden();
    await expect.poll(() => app.state?.functor_repo, PHASE).toBe(checkout);
    await toggle.click();
    await more();
    await expect(repoField).toHaveValue(checkout);
    await expect(reason).toHaveCount(0);
    await shot(page, `scope-functor-${width}`);
    await page.keyboard.press("Escape");
    await ask("Can Ui.row wrap?");
    await expect.poll(() => seen.folders.at(-1)?.at(-1), PHASE).toBe(checkout);
    await expect.poll(() => seen.folders.at(-1)?.length, PHASE).toBe(2);
    await newTask();

    // The project's default, kept across a restart.
    await toggle.click();
    await more();
    await panel.getByLabel("Project default").selectOption("project");
    await expect(level("The project's only")).toBeChecked();
    // Off the page first, so it does not try to reconnect to the stopped app.
    await page.goto("about:blank");
    await stopServer(server);
    server = await startServer(server.port, { dir, fakeAgent: FIXTURE, home: server.home, token: server.token });
    seen = setups(server);
    await reopen(page, server.url);
    await expect(gameHome(page)).toBeVisible();
    await newTask();
    await expect(toggle).toHaveText("Project only");
    await ask("And now?");
    await expect.poll(() => seen.at(-1), PHASE).toBe("Project");
    // The checkout is app-wide and kept too; cleared, runs get one folder.
    await expect.poll(() => seen.folders.at(-1)?.at(-1), PHASE).toBe(checkout);
    await toggle.click();
    await more();
    await expect(repoField).toHaveValue(checkout);
    await repoField.fill("");
    await repoField.press("Enter");
    await expect.poll(() => app.state?.functor_repo, PHASE).toBeNull();
    await page.keyboard.press("Escape");
    await newTask();
    await ask("And without it?");
    await expect.poll(() => seen.folders.at(-1)?.length, PHASE).toBe(1);

    // Codex: only the full level, and why.
    await newTask();
    await dock.getByLabel("Agent", { exact: true }).selectOption("codex");
    await expect(toggle).toHaveText("Setup");
    await toggle.click();
    await expect(level("Yours and the project's")).toBeChecked();
    await expect(level("The project's only")).toBeDisabled();
    await expect(level("Isolated")).toBeDisabled();
    await expect(panel).toContainText("Codex always reads your own instructions and skills");
    await shot(page, `scope-panel-codex-${width}`);
    await page.keyboard.press("Escape");
    await ask("Count?");
    await expect.poll(() => seen.at(-1), PHASE).toBe("UserAndProject");

    // The review's panel: isolated, as a fact.
    await dock.getByRole("button", { name: /^Review (on|off)$/ }).click();
    await dock.getByRole("dialog", { name: "Review settings" }).getByText("Advanced").click();
    await expect(dock.getByRole("dialog", { name: "Review settings" }).getByText("always runs isolated")).toBeVisible();
    await shot(page, `scope-review-${width}`);
    await page.keyboard.press("Escape");

    const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
    expect(overflow, "horizontal overflow (px)").toBeLessThanOrEqual(0);
    expect(errors, "console errors").toEqual([]);
    expect(external, "requests to non-loopback hosts").toEqual([]);
    console.log(`ok: scope ${width}x${height}`);
  } finally {
    await page.close();
    await stopServer(server);
  }
}

const browser = await chromium.launch();
try {
  await scopeView(browser, 1440, 900);
  await scopeView(browser, 700, 900);
} catch (e) {
  console.error(`FAIL: ${e.message}`);
  process.exitCode = 1;
} finally {
  await browser.close();
}
