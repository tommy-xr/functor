// Feedback about Functor itself (D49), end to end against the fake agent:
// with functor_repo set, the run's `open_draft_pr` call crosses the real
// tool server to the app, which pushes the feedback branch from the
// checkout's worktree and opens a draft PR; the chat shows its link. The
// app's git reaches a local bare repo for the checkout's GitHub origin
// (GIT_CONFIG_* in its environment) and `gh` is a fake (FUNCTOR_APP_GH), so
// nothing leaves the machine. A second call, from
// the checkout itself, is refused and pushes nothing. Needs FUNCTOR_BIN.
// Runs at 1440×900 and 700×900.
//
// APP_UI_SHOTS=<dir> saves stills of the chat with the PR's card.
import { chmodSync, mkdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { chromium, expect } from "@playwright/test";
import { FUNCTOR, git, requireBuilt, shot, startServer, stopServer, tempDir, tempHome, tempProject, watchErrors, watchExternal } from "./app.mjs";

const ASK = "The voice toast should say which project it changed";
const PR = "https://github.com/test/functor/pull/7";
const PHASE = { timeout: 15_000 };

requireBuilt();
if (!FUNCTOR) {
  console.log("SKIPPED: feedback — set FUNCTOR_BIN (npm run build:cli:debug) for the real tool server");
  process.exit(0);
}

/** A Functor checkout whose origin is GitHub's test/functor, with a
 *  feedback worktree holding one commit; the local bare repo standing in
 *  for that origin; a fake `gh` logging its arguments; and the run that
 *  asks for the PR. */
function checkout() {
  const root = realpathSync(tempDir("functor-app-e2e-feedback-"));
  const repo = join(root, "functor");
  const origin = join(root, "origin.git");
  mkdirSync(join(repo, ".claude/skills/apply-feedback"), { recursive: true });
  writeFileSync(join(repo, ".claude/skills/apply-feedback/SKILL.md"), "# apply-feedback\n");
  git(root, "init", "-q", "--bare", "-b", "main", "origin.git");
  git(repo, "init", "-q", "-b", "main");
  git(repo, "add", "-A");
  git(repo, "commit", "-q", "-m", "init");
  const fake = "https://github.com/test/functor.git";
  git(repo, "remote", "add", "origin", fake);
  git(repo, "push", "-q", origin, "main");
  const worktree = join(repo, ".worktrees/feedback-toast-project");
  git(repo, "worktree", "add", "-q", "-b", "app/feedback-toast-project", ".worktrees/feedback-toast-project");
  writeFileSync(join(worktree, "toast.txt"), "names the project\n");
  git(worktree, "add", "-A");
  git(worktree, "commit", "-q", "-m", "feat(voice): name the project in the toast");
  const gh = join(root, "gh");
  const log = join(root, "gh.log");
  writeFileSync(gh, `#!/bin/sh\nprintf '%s\\n' "$@" > '${log}'\necho ${PR}\n`);
  chmodSync(gh, 0o755);
  const call = (worktree) => ({
    tool: "open_draft_pr",
    arguments: { worktree, title: "feat(voice): name the project in the toast", body: `Asked: ${ASK}` },
  });
  const fixture = join(root, "run.jsonl");
  const reply = `The toast is the engine's, so I made the change in Functor and opened a draft PR: ${PR}. It takes effect once Functor is rebuilt: \`npm run pr -- 7\`.\n\nSpoken: I opened a draft pull request for Functor.`;
  const lines = [
    { ms: 0, event: { type: "started", session: "fake-feedback-1", model: "claude-model" } },
    // With ids, so the refusal's result is marked an error.
    { ms: 200, mcp: { ...call(repo), id: "pr-1" } },
    { ms: 300, mcp: { ...call(worktree), id: "pr-2" } },
    { ms: 400, event: { type: "text", text: reply } },
    { ms: 450, event: { type: "finished", ok: true, summary: "Opened a draft PR for Functor." } },
  ];
  writeFileSync(fixture, lines.map((l) => JSON.stringify(l)).join("\n") + "\n");
  return { repo, origin, fake, worktree, gh, log, fixture };
}

async function feedback(browser, width, height) {
  const c = checkout();
  const home = tempHome();
  writeFileSync(join(home, "functor-repo.json"), JSON.stringify(c.repo));
  Object.assign(process.env, {
    FUNCTOR_APP_GH: c.gh,
    GIT_CONFIG_COUNT: "1",
    GIT_CONFIG_KEY_0: `url.${c.origin}.insteadOf`,
    GIT_CONFIG_VALUE_0: c.fake,
  });
  const server = await startServer(0, { dir: tempProject("examples/counter"), fakeAgent: c.fixture, home });
  const page = await browser.newPage({ viewport: { width, height } });
  const errors = watchErrors(page);
  const external = watchExternal(page);
  try {
    await page.goto(server.url);
    const dock = page.locator(".chat");
    const log = dock.getByRole("log", { name: "Conversation" });
    const input = dock.getByLabel("Message the agent");
    await input.fill(ASK);
    await input.press("Enter");
    await expect(dock.getByTestId("agent-stance")).toHaveText("Done", PHASE);

    // The checkout itself is refused; the worktree's branch is the PR.
    const steps = log.getByTestId("step");
    await expect(steps.filter({ hasText: "Could not open a draft PR for Functor" })).toHaveCount(1);
    await expect(steps.filter({ hasText: "Opened a draft PR for Functor" })).toHaveCount(1);
    const card = log.getByTestId("draft-pr");
    await expect(card).toHaveCount(1);
    await expect(card).toContainText("Draft PR for Functor · app/feedback-toast-project");
    await expect(card.getByRole("link", { name: PR })).toHaveAttribute("href", PR);
    await shot(page, `feedback-pr-${width}`);

    // Pushed, never forced, main untouched; gh asked for a draft on origin's repo.
    const pushed = git(c.origin, "rev-parse", "app/feedback-toast-project").trim();
    expect(pushed).toBe(git(c.worktree, "rev-parse", "HEAD").trim());
    expect(git(c.origin, "log", "--format=%s", "main").trim()).toBe("init");
    const args = readFileSync(c.log, "utf8").trim().split("\n");
    expect(args.slice(0, 9)).toEqual(["pr", "create", "--draft", "--repo", "test/functor", "--base", "main", "--head", "app/feedback-toast-project"]);

    const overflow = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
    expect(overflow, "horizontal overflow (px)").toBeLessThanOrEqual(0);
    expect(errors, "console errors").toEqual([]);
    expect(external, "requests to non-loopback hosts").toEqual([]);
    console.log(`ok: feedback ${width}x${height}`);
  } finally {
    await page.close();
    await stopServer(server);
  }
}

const browser = await chromium.launch();
try {
  await feedback(browser, 1440, 900);
  await feedback(browser, 700, 900);
} catch (e) {
  console.error(`FAIL: ${e.message}`);
  process.exitCode = 1;
} finally {
  await browser.close();
}
