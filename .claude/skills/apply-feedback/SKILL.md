---
name: apply-feedback
description: >-
  Decide where a change asked of a Functor app agent run belongs — the user's
  game project, Functor itself, or both — and make it there: the project in
  place, Functor on a branch in a new worktree of the checkout, never main,
  opened as a draft PR.
  Use only in a run the Functor desktop app started whose prompt names a
  Functor checkout (`functor_repo`) and points here.
---

# apply-feedback

The user asked for something while using a game built on Functor, by voice or
by typing. Your working directory is their game project. `functor_repo` (named
in your prompt) is a checkout of Functor itself: the engine, runtime, prelude,
Functor Lang, CLI and the desktop app you are running in. Decide where the
change belongs, then make it there.

## 1. Where it belongs

- **The project** — the game's `.fun` code, assets or `functor.json` can do
  it. Most requests. Edit the project as usual; the game reloads by itself.
- **Functor** — only the engine, prelude, language, CLI or app can do it:
  a missing or broken API, a rendering or runtime bug, the app's or the
  headset panel's own behaviour ("show the agent's conversation, not just
  'working'"). Make it as in step 2.
- **Both** — the user wants it now and the project can get close: make the
  stopgap in the project now, and the proper fix in Functor as in step 2.

When unsure, prefer the project. Read Functor's source in `functor_repo`
freely to decide; reading changes nothing. A project inside `functor_repo`
(one of its examples) is still edited in place; only Functor changes go on
a branch.

## 2. A Functor change

Never edit `functor_repo`'s own working tree or branch: the user may be
working there. Never commit to, push to or merge into `main`. Your shell may
run git only as `git -C <functor_repo> …`; for the worktree add a second
`-C` (`git -C <functor_repo> -C .worktrees/feedback-<slug> …`).

1. A new branch from `origin/main`, in a new worktree under the checkout's
   `.worktrees/` (`<slug>`: 2–4 words of the request, kebab-case; add `-2` if
   taken). Your sandbox writes only in the project and the checkout, never
   under a `.claude/` folder: a skill there that should change too, name it
   in the reply instead.

   ```sh
   git -C <functor_repo> fetch origin main
   git -C <functor_repo> worktree add -b app/feedback-<slug> .worktrees/feedback-<slug> origin/main
   ```

   If the fetch fails (offline, no `origin`), branch from the newest `main`
   there is and say so. If git cannot write the checkout's `.git` ("Operation not permitted": a
   Codex run's sandbox keeps it read-only), stop here: say the Functor change
   needs a Claude task, and what it would be.
2. Make the change in that worktree (`<worktree>` below:
   `<functor_repo>/.worktrees/feedback-<slug>`), following its `CLAUDE.md`.
   Add or update a test that fails without the change.
3. Run the narrowest tests that cover it, on the checkout's warm build (a
   cold Functor build takes many minutes; never build the whole workspace).
   When `CARGO_TARGET_DIR` is set, leave out `--target-dir`:

   ```sh
   cargo test --manifest-path <worktree>/Cargo.toml --target-dir <functor_repo>/target -p <crate> <filter>
   ```

   Name any test you could not run here, and why.
4. Commit on the branch, Conventional Commits style:

   ```sh
   git -C <functor_repo> -C .worktrees/feedback-<slug> add -A
   git -C <functor_repo> -C .worktrees/feedback-<slug> commit -m "fix(<scope>): <what changed>"
   ```

5. Open it as a draft PR: call `mcp__mis__open_draft_pr` with `worktree`
   (`<worktree>`, absolute), a `title` in Conventional Commits style and a
   short `body`: what the user asked, what changed, the tests run. The app
   pushes the branch and opens the PR; never push it yourself. It refuses a
   dirty worktree (commit first) and any branch but `app/feedback-*`. If it
   fails, say why, and that the branch is local.

## 3. The reply

Say where the change went.

- **The project:** as usual.
- **Functor:** what changed, the tests and their results, the draft PR's
  link (else the branch and worktree). Say plainly that it does not change
  the running app, game or headset until Functor is rebuilt or reinstalled,
  and what to run:
  - once the PR's CI build is done: `npm run pr -- <n>` (`--apk` for the
    headset) tries it without building;
  - or in the worktree: engine, runtime, prelude, language or CLI:
    `npm run build:cli`, then restart the game; the desktop app:
    `npm run app`; the headset: `npm run build:oculus:apk`, then install
    the APK (the `vr-device-loop` skill).
- **Both:** the stopgap, live now, then the Functor change as above.

A spoken line, when asked for one, stays short and has no paths or commands:
"I changed your game for now, and opened a draft pull request for Functor
with the real fix; it takes effect once Functor is rebuilt."
