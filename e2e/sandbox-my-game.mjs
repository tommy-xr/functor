// "My game" in the sandbox: the visitor's own files, kept in their browser, and
// the .zip that any project downloads as.
//   npm run test:sandbox-my-game
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { pick, picked, startSite } from "./site-harness.mjs";

const { BASE, browser, check, comes, live, finish } = await startSite(8138);
const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });

const open = async (query) => {
  const page = await context.newPage();
  await page.goto(`${BASE}/sandbox.html${query}`);
  await live(page);
  return page;
};
const shows = (page) =>
  page.evaluate(() => {
    const { paths, active } = window.__sandbox.files();
    return `${paths.join(" ")} | ${active}`;
  });
const source = (page) => page.evaluate(() => window.__sandbox.source());
const add = (page, text) =>
  page.evaluate(
    (line) => window.__sandbox.setSource(`${window.__sandbox.source()}${line}\n`),
    text
  );
const saved = (page) => page.evaluate(() => localStorage.getItem("functor-ide-project-v1"));
const downloaded = async (page) => {
  const [file] = await Promise.all([page.waitForEvent("download"), page.click("#download")]);
  const zip = await file.path();
  const read = (name) => execFileSync("unzip", ["-p", zip, name]);
  const names = execFileSync("unzip", ["-Z1", zip], { encoding: "utf8" }).trim().split("\n");
  return {
    called: file.suggestedFilename(),
    names,
    read,
    config: JSON.parse(read("functor.json")),
  };
};

let page = await open("?example=my-game");
check((await shows(page)) === "game.fun palette.fun | game.fun", "it starts with a starter");
await page.click('.file-name[title="palette.fun"]');
await page.click('.file-name[title^="game.fun"]');
check((await saved(page)) === null, "looking at it saves nothing");

// Files come and go. The first name is refused, and asked for again.
const names = ["2d.fun", "enemy"];
page.on("dialog", (ask) => (ask.type() === "prompt" ? ask.accept(names.shift()) : ask.accept()));
await page.click("#new-file");
check((await shows(page)) === "game.fun palette.fun enemy.fun | enemy.fun", "+ adds a file");
await add(page, "let speed = 2.0 // mine");
await page.click('[title="Delete palette.fun"]');
check((await shows(page)) === "game.fun enemy.fun | enemy.fun", "× deletes one");
check((await page.locator(".file-delete").count()) === 1, "the entry can't be deleted");
await page.click('.file-name[title^="game.fun"]');
// "live" is what it already said, so wait for the edited game's own words.
await page.evaluate(() => {
  window.addEventListener("message", ({ data }) => {
    if (data?.type === "functor-lang-console" && data.message.includes("mended"))
      window.mended = true;
  });
  const source = window.__sandbox
    .source()
    .replaceAll("Palette.glow", "0.9")
    .replaceAll("Palette.ground", "0.2");
  window.__sandbox.setSource(`${source}let said = Debug.log("mended", 1.0)\n`);
});
check(await comes(page, () => window.mended), "the game runs on");
check(!(await source(page)).includes("Palette.g"), "with nothing left of the deleted file");

await page.reload();
await live(page);
check(
  (await shows(page)) === "game.fun enemy.fun | game.fun",
  "a reload keeps it",
  await shows(page)
);
await page.click('.file-name[title="enemy.fun"]');
check((await source(page)).includes("// mine"), "with its edits");

// Reset runs it again; it takes back no edits.
await page.evaluate(() => (document.querySelector("#player").contentWindow.old = true));
await page.click("#reset");
const restarted = await comes(
  page,
  () =>
    !document.querySelector("#player").contentWindow.old &&
    window.__sandbox.status().state === "live"
);
check(restarted, "reset starts the game over");
check((await source(page)).includes("// mine"), "and keeps the edits");

// A sample is not theirs.
await pick(page, "netpong");
await comes(page, () => window.__sandbox.files().paths.length > 2);
check((await page.locator("#new-file, .file-delete").count()) === 0, "a sample's files are fixed");
const before = await saved(page);
await add(page, "// a sample");
check((await saved(page)) === before, "editing a sample leaves the saved game alone");
const pong = await downloaded(page);
check(
  pong.called === "netpong.zip" &&
    pong.config.entries.server === "server.fun" &&
    pong.read("netpong.fun").includes("// a sample") &&
    pong.names.includes("server.fun"),
  "a sample downloads with its edits and its roles",
  JSON.stringify(pong)
);
await pick(page, "my-game");
await page.click('.file-name[title="enemy.fun"]');
check((await source(page)).includes("// mine"), "going back to it finds the edits");
const mine = await downloaded(page);
check(
  mine.names.join(" ") === "functor.json game.fun enemy.fun" && mine.config.entry === "game.fun",
  "it downloads too",
  JSON.stringify(mine)
);

// Sharing puts a copy in the URL. That must not come between them and their game.
await page.click("#share");
await comes(page, () => window.location.hash.includes("code="));
const link = page.url();
await page.reload();
await live(page);
check((await picked(page)) === "my-game", "their own link opens their game");
await page.click("#share");
await comes(page, () => window.location.hash.includes("code="));
await add(page, "// later");
check(
  page.url().endsWith("?example=my-game"),
  "an edit after sharing leaves the old copy",
  page.url()
);
await page.goto("about:blank"); // else only the hash changes
await page.goto(link);
await live(page);
check(
  (await picked(page)) === "__inline" && !(await source(page)).includes("// later"),
  "an older link opens as shared"
);
await add(page, "// theirs");
check(!(await saved(page)).includes("// theirs"), "and never replaces the saved game");

// Two tabs: the older one must not write its copy over newer work.
const other = await open("?example=my-game");
await add(other, "// from the other tab");
await pick(page, "my-game");
check(
  (await source(page)).includes("// from the other tab"),
  "a tab that wasn't showing the game opens the newest",
  await source(page)
);
await add(other, "// and again");
check(
  await comes(page, () => window.__sandbox.source().includes("// and again")),
  "a tab that was showing it catches up"
);
await add(page, "// back here");
const kept = await saved(page);
check(
  ["// from the other tab", "// and again", "// back here"].every((text) => kept.includes(text)),
  "so nothing is lost"
);

// The same files saved again (only the open one differs) change nothing here.
await page.waitForTimeout(1000); // the restart for the other tab's edit is over
await live(page);
await page.evaluate(() => (document.querySelector("#player").contentWindow.old = true));
await other.evaluate(() => {
  const game = JSON.parse(localStorage.getItem("functor-ide-project-v1"));
  game.active = game.files.find(({ path }) => path !== game.active).path;
  localStorage.setItem("functor-ide-project-v1", JSON.stringify(game));
});
await page.waitForTimeout(1500);
check(
  await page.evaluate(() => document.querySelector("#player").contentWindow.old),
  "and a save of the same files doesn't restart it"
);

// A new game replaces the saved one, once they agree.
const own = () => page.$$eval("#games .own b", (names) => names.map((b) => b.textContent).join());
check((await own()).startsWith("My game,New game"), "the chooser offers their game and a new one");
page.removeAllListeners("dialog");
page.once("dialog", (dialog) => dialog.dismiss());
await pick(page, "new-game");
check((await source(page)).includes("// back here"), "a new game asks first");
page.once("dialog", (dialog) => dialog.accept());
await page.click('#games button[value="new-game"]'); // still open
check(!(await source(page)).includes("// back here"), "then starts from the bouncing ball");
check((await picked(page)) === "my-game" && (await live(page)), "and runs as their game");
check(
  await comes(other, () => !window.__sandbox.source().includes("// back here")),
  "in the other tab too"
);
await other.close();
await page.close();

// Their own game may reach a server of theirs; a link's may not.
const ONLINE = `type Msg = | Net(event: Net.NetEvent)
let init = { t: 0.0 }
let tick = (m, dt: float, tts: float) => m
let update = (m, msg: Msg) => m
let subscriptions = (m) => Sub.connect("ws://127.0.0.1:9/game", Net)
let draw = (m, tts: float) =>
  Frame.create(
    Camera3D.lookAt(Vec3.make(0.0, 0.0, -4.0), Vec3.make(0.0, 0.0, 0.0)),
    Scene.cube())
`;
page = await context.newPage();
const sockets = [];
page.on("websocket", (socket) => sockets.push(socket.url()));
await page.goto(`${BASE}/sandbox.html?example=counter`);
await live(page);
await page.evaluate((source) => {
  const files = [{ path: "game.fun", source }];
  localStorage.setItem("functor-ide-project-v1", JSON.stringify({ active: "game.fun", files }));
}, ONLINE);
await page.goto(`${BASE}/sandbox.html?example=my-game`);
await live(page);
await page.waitForTimeout(1000);
check(sockets.includes("ws://127.0.0.1:9/game"), "their game connects to a server", sockets.join());
await add(page, "// shared");
await page.click("#share");
await comes(page, () => window.location.hash.includes("code="));
await page.evaluate(() => localStorage.clear()); // whoever gets the link has no such game
sockets.length = 0;
await page.reload();
await live(page);
await page.waitForTimeout(1500);
check(
  (await picked(page)) === "__inline" && sockets.length === 0,
  "a link's opens no connection",
  sockets.join()
);
await page.close();

page = await open("?example=platformer");
const { names: packed, read } = await downloaded(page);
check(
  packed.includes("ground.png") &&
    read("ground.png").equals(
      readFileSync(new URL("../examples/platformer/ground.png", import.meta.url))
    ),
  "a sample downloads with its pictures",
  packed.join(" ")
);

// A link carries no pictures, but its download does: only into its own folder.
await add(page, 'let sneaky = Asset.texture("../ground.png")');
await page.click("#share");
await comes(page, () => window.location.hash.includes("code="));
await page.reload();
await live(page);
const linked = await downloaded(page);
check(
  linked.called === "shared.zip" &&
    linked.names.includes("hero-atlas.png") &&
    !linked.names.some((name) => name.includes("..")),
  "so does a shared link",
  linked.names.join(" ")
);
await page.close();

await finish();
