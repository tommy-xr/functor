# site/ — functor's website + Functor Lang sandbox

A fully static site: landing page (whose first screen is `examples/neon-run`
interpreted live by the wasm runtime), a hand-authored **manual**, a generated
**API reference**, and a Functor Lang **sandbox**. It pushes edits into the running
game over the postMessage seam the VSCode live-preview panel uses, hot-reloading with the
model preserved.

```sh
wasm-pack build runtime/functor-runtime-web --target=web   # once (or npm run build:cli)
npm run site:build       # bundle editors + copy runtime/examples into site/dist
npm run site:serve       # http://127.0.0.1:8123
npm run test:site        # headless e2e — sandbox (e2e/site-sandbox.mjs)
npm run test:ide         # headless e2e — the set-project seam (e2e/ide-project.mjs)
npm run test:sandbox-project # headless e2e — a project of several files in the sandbox
npm run test:editor-keybindings # headless e2e — opt-in Vim in the sandbox
```

- `player.html` — the runtime host page; the sibling of the CLI dev server's
  `index-functor-lang.html`, but the `.fun` entry comes from `?game=` (one file) or
  `?project=inline` (the sandbox pushes the whole file set by
  postMessage). Input, the webview overlay and the host seams both pages share live
  in `runtime/functor-runtime-web/page-glue.js` (`npm run test:page-glue` checks both).
  The set-source/set-project seam is each page's own: keep it in sync.
- `index.html` / `landing.css` / `src/landing.ts` — the landing page. The game's
  requests and replies are prepared; the edits they push are real. Its stills come
  from `node site/demos/landing-stills.mjs`.
- `demo-hero.html` / `src/hero-app.ts` — an unlinked page with the platformer, its
  code and a recorded jump: `scripts/capture-hero.mjs` records the README GIF there.
- `sandbox.html` / `src/sandbox.tsx` — the example editor: it fetches the
  selected example's whole file set and pushes it as a project
  (`functor-lang-set-project` via `src/project-bridge.ts`, to a
  `player.html?project=inline` preview); a sidebar switches files. Binary assets
  are served by the site and resolved as URLs against `player.html`. "My game"
  is the visitor's own project (`src/my-game.ts`), kept in localStorage; any
  project downloads as a `.zip` the CLI runs.
- `ide.html` — the old IDE's address; it opens the sandbox.
- `src/runtime-target-core.ts` + `src/components/RuntimeTargetPanel.tsx` — the
  external-runtime link in the sandbox (controller and view).
  The first explicit push uses `/load-project` (fresh `init`); later edits use
  `/reload-project` (model preserved), with `/state` telemetry and `/capture`
  shown in the panel. Sandbox examples also upload their declared local assets
  before source, then finalize deletions after source is accepted; binary asset
  management in "My game" remains a follow-up. To link a Quest, keep
  its adb forward on `8123` and serve the site on another loopback port:
  `npm run site:serve -- --port 8124`. The runtime intentionally rejects
  non-loopback browser origins because its code-push API has no authentication.
  Current Chromium may ask once for local-network access when the link starts.
- `src/functor-lang.ts` — the Functor Lang CodeMirror language + synthwave theme,
  used by the sandbox. Its tokenizer is `src/functor-lang-syntax.ts`, which the
  desktop app (`app/ui`) also uses.
- `manual/index.html` — getting started, the game contract, language principles,
  and topic guides. Runnable examples link directly into the sandbox.
- `manual/app/index.html` — the desktop app's manual page, linked from the
  manual's Tooling group. It documents only what is on `main`; its captures are
  `media/app-*`.
- `docs/index.html` / `src/api-reference-html.mjs` / `src/api-docs.ts` — the API
  reference. `site:build` regenerates gitignored `generated/api-reference.json`
  from the embedded prelude and language standard library (each module carries
  its `group`, which the nav and the in-page dividers use), then **prerenders**
  it into the page with
  `src/api-reference-html.mjs`; `src/api-docs.ts` only adds search/filter on top.
  The page is therefore complete without JavaScript — a plain `curl` (or an LLM
  agent) sees every signature. The build also publishes machine-readable mirrors
  at `/docs/api.json`, `/docs/api.md`, and an `/llms.txt` index (llmstxt.org).
  `npm run generate:docs` additionally writes the local `docs/api-reference.md`.
- `docs.html` — compatibility redirect to the manual, preserving old anchors.
- `src/examples.ts` is the single source of truth for the sandbox's example set
  (id, name, section, repo source path). `build.mjs` copies each entry's
  `game.fun` at build time and the sandbox's game chooser is built from the same
  list, so it always matches what ships in the repo. An example without box art
  needs a picture: `npm run demo:chooser-art`.
- Deploy: publish `site/dist` to any static host.
