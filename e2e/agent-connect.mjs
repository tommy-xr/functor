// A coding agent connected to the sandbox, the whole way: requests like the
// ones `functor connect` prints, that command, and the page as
// https://functor.games, whose door to this computer the browser guards.
//
//   npm run test:agent-connect        # needs target/debug/functor, or FUNCTOR_BIN
import { spawn } from "node:child_process";
import { writeFileSync } from "node:fs";
import { BIN, Rpc } from "./mcp-rpc.mjs";
import { pick, startSite } from "./site-harness.mjs";

const SITE = "https://functor.games";
const SHOTS = process.env.SHOTS; // a directory for pictures of the panel
const GAME = `type Model = { steps: float, jumps: float, right: bool, x: float, clicks: float }
let init: Model = { steps: 0.0, jumps: 0.0, right: false, x: 0.0, clicks: 0.0 }
let input = (m: Model, key, isDown): Model =>
  match key with
  | Key.Space => (if isDown then { m with jumps: m.jumps + 1.0 } else m)
  | Key.Right => { m with right: isDown }
  | _ => m
let mouseMove = (m: Model, x: float, y: float): Model => { m with x: x }
let mouseButton = (m: Model, button, isDown): Model =>
  if isDown then { m with clicks: m.clicks + 1.0 } else m
let tick = (m: Model, dt: float, tts: float): Model => { m with steps: m.steps + 1.0 }
let color = Color.rgb(0.1, 0.8, 0.9)
let draw = (m: Model, tts: float) =>
  Frame.create(Camera3D.lookAt(Vec3.make(0.0, 0.0, -4.0), Vec3.make(0.0, 0.0, 0.0)), Scene.cube() |> Scene.emissive(color))
`;

const { BASE, browser, check, comes, live, finish } = await startSite(8141);
const children = [];
const start = (args) => {
  const child = spawn(BIN, args);
  children.push(child);
  return child;
};
process.on("exit", () => children.forEach((child) => child.kill()));

/** A sandbox tab, with the browser's answer to "may it reach this computer?". */
const openTab = async (permission, query = "") => {
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 } });
  await context.route(`${SITE}/**`, async (route) =>
    route.fulfill({ response: await route.fetch({ url: route.request().url().replace(SITE, BASE) }) })
  );
  const page = await context.newPage();
  // Heard before the page's own listeners: see `hold`.
  await page.addInitScript(() =>
    window.addEventListener("message", (event) => {
      if (!window.__held || !/^functor-lang-(set-source-result|preview-ready)$/.test(event.data?.type)) return;
      event.stopImmediatePropagation();
      window.__held.push(event);
    })
  );
  const { targetInfo } = await (await context.newCDPSession(page)).send("Target.getTargetInfo");
  await (await browser.newBrowserCDPSession()).send("Browser.setPermission", {
    permission: { name: "loopback-network" },
    setting: permission,
    origin: SITE,
    browserContextId: targetInfo.browserContextId,
  });
  await page.goto(`${SITE}/sandbox.html?example=my-game${query}`);
  await live(page);
  await page.click(".agent-panel summary");
  await page.click(".agent-panel button");
  const line = await page.textContent(".agent-line");
  return { page, line, pair: line.split(" ").at(-1) };
};
const says = (page, is) =>
  comes(page, (is) => document.querySelector(".agent-status")?.dataset.is === is, is, 15000);
/** `functor connect`, and the address it prints for the agent. */
const connect = async (pair) => {
  const child = start(["connect", pair]);
  let out = "";
  const url = await new Promise((done, fail) => {
    child.stdout.on("data", (chunk) => {
      const found = (out += chunk).match(/http:\/\/127\.0\.0\.1:\d+\/\w+/);
      if (found) done(found[0]);
    });
    child.on("exit", (code) => fail(new Error(`functor connect ended with ${code}`)));
  });
  return { child, url };
};
const shot = (page, name) =>
  SHOTS && page.screenshot({ path: `${SHOTS}/${name}.png`, clip: { x: 0, y: 0, width: 1280, height: 620 } });

const { page, line, pair } = await openTab("granted", "&cursor=visible");
/** What the tag over the game says, or null. */
const tag = () => page.evaluate(() => document.querySelector(".agent-tag")?.innerText.replace(/\s+/g, " ").trim() ?? null);
/** The lines marked as the agent's. */
const marked = () => page.$$eval("#editor .written", (lines) => lines.map((line) => line.textContent));
const guide = await page.evaluate((url) => fetch(url).then((r) => r.text()), line.match(/https:\S+/)[0]);
check(guide.includes("functor connect <code>"), "the page its line names tells an agent what to do", guide.slice(0, 80));
check(await says(page, "waiting"), "with no command running, the page waits");
await shot(page, "agent-waiting");
check((await tag()) === null, "and nothing is over the game");
let { child, url } = await connect(pair);
check(await says(page, "open"), "it connects once the command runs");
check((await tag()) === null, "but the game doesn't say so until the agent does something");

const ask = async (method, path, body) => {
  const answer = await fetch(url + path, { method, body: typeof body === "object" ? JSON.stringify(body) : body });
  return { status: answer.status, text: await answer.text() };
};
const state = async () => JSON.parse((await ask("GET", "/state")).text);
const editor = () => page.evaluate(() => window.__sandbox.source());
const time = (type, frames) => ask("POST", "/time", { type, dts: 1 / 60, frames });
const picture = async () => Buffer.from(await (await fetch(`${url}/capture`, { method: "POST" })).arrayBuffer());

// Changing the code.
check((await ask("POST", "/files/game.fun", GAME)).status === 409, "a write before any read is refused");
check((await ask("GET", "/files/game.fun")).text === (await editor()), "the agent reads what the editor holds");
check(await says(page, "agent"), "the page says that the agent spoke");
const swap = await ask("POST", "/files/game.fun", GAME);
check((await editor()) === GAME, "the agent's code is in the editor", swap.text);
check((await ask("POST", "/reset")).status === 200, "it can start the game over");
check((await state()).model?.jumps === 0, "from the new code's init", JSON.stringify(await state()));
await time("advance", 5);
const steps = (await state()).model.steps;
const pink = GAME.replace("0.1, 0.8, 0.9", "0.9, 0.1, 0.6");
const cyan = await picture();
const changed = await ask("POST", "/files/game.fun", pink);
check(changed.status === 200 && changed.text === "ok", "a good change is ok", changed.text);
const [mark, ...more] = await marked();
check(mark?.includes("let color") && !more.length, "the line it changed is marked, alone", JSON.stringify([mark, ...more]));
check((await tag()) === "Your agent Changed game.fun", "and the game says what it did", String(await tag()));
const under = await page.evaluate(() => {
  const { left, bottom } = document.querySelector(".agent-tag").getBoundingClientRect();
  return document.elementFromPoint(left + 9, bottom - 9)?.id;
});
check(under === "player", "a click on that goes to the game", String(under));
check((await state()).model.steps === steps, "and the paused game keeps its state");
const after = await picture();
check(after.subarray(1, 4).toString() === "PNG" && !after.equals(cyan), "a paused game's picture shows it");
if (SHOTS) writeFileSync(`${SHOTS}/capture.png`, after);

const refused = await ask("POST", "/files/game.fun", `${pink}let oops = (`);
check(refused.status === 400 && /\d+:\d+/.test(refused.text), "code that doesn't load is refused, with its place", refused.text);
check((await editor()) === pink, "and stays out of the editor");
check(await live(page), "which still says live");
const typed = await ask("POST", "/files/game.fun", pink.replace("m.jumps + 1.0", '"one"'));
check(/^game\.fun:5: .*$/.test(typed.text), "a type error comes back with its line", typed.text);
await time("resume");
const failing = await ask("POST", "/files/game.fun", pink.replace("Scene.cube()", "Scene.scale(1.0 / 0.0, Scene.cube())"));
check(/now fails/.test(failing.text), "so does code that fails once it draws", failing.text);
check((await ask("POST", "/files/game.fun", pink)).text === "ok", "and mending it is ok");

const project = JSON.parse((await ask("GET", "/project")).text);
check(project[0][0] === "game.fun" && project[1][0] === "palette.fun", "it reads every file, the entry first");
const two = [["game.fun", pink.replace("Color.rgb(0.9, 0.1, 0.6)", "Paint.main")], project[1], ["paint.fun", "let main = Color.rgb(0.2, 0.9, 0.3)\n"]];
const added = await ask("POST", "/reload-project", two);
const paths = () => page.evaluate(() => window.__sandbox.files().paths.join(" "));
check(added.text === "ok" && (await paths()) === "game.fun palette.fun paint.fun", "it adds a file with the change that needs it", added.text);
check((await page.textContent(".cm-content")).includes("let main") && (await marked()).length === 1, "of several files, the last is shown and marked", JSON.stringify(await marked()));
await page.click('.file-name[title^="game.fun"]');
check((await marked()).join().includes("Paint.main"), "each file keeps its own marks", JSON.stringify(await marked()));
await page.click('.file-name[title="palette.fun"]');
check(!(await marked()).length, "and one it left alone has none", JSON.stringify(await marked()));
await ask("POST", "/files/game.fun", pink);

// Playing.
await time("cancel");
const paused = await state();
await ask("POST", "/input", { type: "key", key: "right", down: true });
await ask("POST", "/input", { type: "key", key: "space", down: true });
const pressed = await time("advance", 10);
const stepped = await state();
check(
  stepped.frame === paused.frame + 10 && stepped.model.right && stepped.model.jumps === paused.model.jumps + 1,
  "keys pressed while paused arrive with the next step", `${pressed.text} ${JSON.stringify(stepped)}`
);
await ask("POST", "/seek", { frame: paused.frame - 2 });
const back = await state();
check(back.frame === paused.frame - 2 && back.model.steps < paused.model.steps, "it goes back to a frame", JSON.stringify(back));
check((await ask("POST", "/seek", { frame: 1e6 })).status === 409, "but not to one that isn't recorded");
await time("resume");
await ask("POST", "/input", { type: "mouse_move", x: 40, y: 30 });
await ask("POST", "/input", { type: "mouse_button", button: "left", down: true });
await ask("POST", "/input", { type: "mouse_button", button: "left", down: false });
await page.waitForTimeout(200);
const clicked = (await state()).model;
check(clicked.x === 40 && clicked.clicks === 1, "the mouse moves and clicks", JSON.stringify(clicked));

// The visitor types too. Each file is only the agent's to write as it last read it.
const type = (path, line) =>
  page.evaluate(([path, line]) => {
    window.__sandbox.openFile(path);
    window.__sandbox.setSource(`${line}\n${window.__sandbox.source()}`);
  }, [path, line]);
const read = (path) => ask("GET", `/files/${path}`);
const palette = (await read("palette.fun")).text;
await type("palette.fun", "// typed");
await read("game.fun");
check((await ask("POST", "/files/palette.fun", palette)).status === 409, "reading one file doesn't let it write over another");
check((await editor()) === `// typed\n${palette}`, "where the visitor's text stays");
check((await ask("POST", "/files/paLette.fun", palette)).status === 400, "a file can't be named like another but for its case");
await page.evaluate(() => window.__sandbox.openFile("game.fun"));

/** Holds back the player's answers to pushes, until `release`. */
const hold = () => page.evaluate(() => (window.__held = []));
const held = async () => check(await comes(page, () => window.__held.length > 0), "(a write is on its way)");
const release = () => page.evaluate(() => {
  const held = window.__held;
  window.__held = null;
  for (const { data, source } of held) window.dispatchEvent(new MessageEvent("message", { data, source }));
});
/** Does the running game come to have this colour in the middle? */
const middle = async () => (await page.evaluate(async () => {
  const win = document.querySelector("#player, iframe").contentWindow;
  const canvas = win.document.getElementById("canvas");
  return new Promise((done) => {
    setTimeout(() => done([0, 0, 0]), 1000); // a restart takes its frames away
    win.requestAnimationFrame(() => {
      const small = Object.assign(document.createElement("canvas"), { width: 3, height: 3 });
      const pen = small.getContext("2d");
      pen.drawImage(canvas, canvas.width / 2 - 1, canvas.height / 2 - 1, 3, 3, 0, 0, 3, 3);
      done([...pen.getImageData(1, 1, 1, 1).data].slice(0, 3));
    });
  });
})).map((part) => part > 128);
const turns = async (color) => {
  for (let i = 0; i < 100; i++, await page.waitForTimeout(100)) if (String(await middle()) === String(color)) return true;
  return false;
};
const PINK = [true, false, true];
const CYAN = [false, true, true];
check(await turns(PINK), "the visitor's game is pink", String(await middle()));
await read("game.fun");
await hold();
let writing = ask("POST", "/files/game.fun", GAME);
await held();
await type("game.fun", "let half = ("); // not done typing
await release();
let written = await writing;
check(written.status === 409, "typing while a write is on its way wins", JSON.stringify(written));
check((await editor()) === `let half = (\n${pink}`, "and stays", await editor());
check(await turns(PINK), "over the code that ran before, not the agent's", String(await middle()));
await page.evaluate((source) => window.__sandbox.setSource(source), pink);
await live(page);
// A refused write straight after typing: what was typed still gets to run.
await page.evaluate((source) => window.__sandbox.setSource(source), GAME);
await read("game.fun");
check((await ask("POST", "/files/game.fun", "let oops = (")).status === 400 && (await turns(CYAN)), "a refused write doesn't hold up what was just typed", String(await middle()));
await page.evaluate((source) => window.__sandbox.setSource(source), pink);
await turns(PINK);
// The same when what they had didn't load either.
await type("game.fun", "let half = (");
await comes(page, () => window.__sandbox.status().state === "error");
await read("game.fun");
await hold();
writing = ask("POST", "/files/game.fun", GAME);
await held();
await type("game.fun", "let more = (");
await release();
check((await writing).status === 409, "typing wins over broken code too");
await page.waitForTimeout(1000);
check(await turns(PINK), "and what ran last runs on", String(await middle()));
await page.evaluate((source) => window.__sandbox.setSource(source), pink);
await live(page);
// The player says that it is ready, then how a later push went. A write sent
// while the game loads must wait for the second.
const said = (count) => comes(page, (count) => window.__held.length >= count, count);
await hold();
await page.click("#reset");
await said(1);
await read("game.fun");
writing = ask("POST", "/files/game.fun", "let oops = (");
await said(2);
await release();
written = await writing;
check(written.status === 400 && (await editor()) === pink, "during a load, code that doesn't load is refused", written.text);
await live(page);
// And what loaded is known, though the visitor typed before it had.
await hold();
await page.click("#reset");
await said(1);
await type("game.fun", "let half = (");
await said(2);
await release();
await read("game.fun");
await hold();
writing = ask("POST", "/files/game.fun", GAME);
await held();
await type("game.fun", "let more = (");
await release();
check((await writing).status === 409 && (await turns(PINK)), "what loaded runs on under broken code", String(await middle()));
await page.evaluate((source) => window.__sandbox.setSource(source), pink);
await live(page);
// A picture that a restart cuts off is refused at once; one that was taken leaves nothing waiting.
await page.evaluate(() => {
  const player = document.getElementById("player").contentWindow;
  window.__waits = new Set();
  for (const [name, step] of [["addEventListener", "add"], ["removeEventListener", "delete"]]) {
    const real = player[name];
    player[name] = (type, heard, options) => {
      if (type === "pagehide") window.__waits[step](heard);
      return real.call(player, type, heard, options);
    };
  }
});
check((await ask("POST", "/capture")).status === 200 && (await page.evaluate(() => window.__waits.size)) === 0, "a picture taken no longer waits for a restart");
await page.evaluate(() => (document.getElementById("player").contentWindow.requestAnimationFrame = () => 0));
const cut = ask("POST", "/capture");
check(await comes(page, () => window.__waits.size === 1), "(a picture is on its way)");
await page.click("#reset");
check((await cut).status === 409, "a picture cut off by a restart is refused", (await cut).text.slice(0, 80));
await live(page);
// Another game is read before it is added to.
await pick(page, "counter");
check(await comes(page, () => window.__sandbox.files().paths[0].includes("counter")), "another game opens");
await live(page);
await read("game.fun");
await pick(page, "my-game");
await live(page);
check((await ask("POST", "/files/extra.fun", "let extra = 1.0")).status === 409, "a game the agent hasn't read takes no new file");
check((await paths()) === "game.fun palette.fun paint.fun", "and has none", await paths());
await read("game.fun");
{
  // More lines than are compared one by one.
  const long = `${await editor()}${"// long\n".repeat(3000)}`;
  await ask("POST", "/files/game.fun", long);
  const other = long.replaceAll("// long", "// other");
  const wrote = await ask("POST", "/files/game.fun", other);
  check(wrote.text === "ok" && (await editor()) === other, "a rewrite of a long file lands whole", wrote.text);
  await ask("POST", "/files/game.fun", pink);
}
// A file the visitor deleted stays deleted.
const all = JSON.parse((await ask("GET", "/project")).text);
page.once("dialog", (ask) => ask.accept());
await page.click('[title="Delete paint.fun"]');
check((await ask("POST", "/reload-project", all)).status === 409, "a file deleted since isn't brought back");
check((await paths()) === "game.fun palette.fun", "and stays deleted", await paths());
await live(page);

await read("game.fun");
await page.click(".cm-content");
await page.keyboard.press("ControlOrMeta+Home");
await page.keyboard.type("// mine\n");
const clash = await ask("POST", "/files/game.fun", GAME);
check(clash.status === 409 && (await editor()).startsWith("// mine"), "a write over what the visitor typed since is refused", clash.text);
const theirs = (await ask("GET", "/files/game.fun")).text;
const both = `// agent\n${theirs.replace("jumps: 0.0", "jumps: 5.0").replace("  | _ => m\n", "")}`;
const marks = (await marked()).join();
await ask("POST", "/files/game.fun", both);
check((await editor()) === both && both.startsWith("// agent\n// mine"), "read again, it goes through");
const places = (await marked()).map((line) => line.trim().slice(0, 9));
check(places.join() === "// agent,let init:,let mouse", "each place it changed is marked, and where it cut", places.join());
await shot(page, "agent-connected");
await page.click("#editor .written");
await page.keyboard.press("Home");
await page.keyboard.insertText("// above\n");
check((await marked()).length === 3 && !(await marked()).join().includes("above"), "a line pasted above a marked one isn't marked", JSON.stringify(await marked()));
while ((await editor()) !== both) await page.keyboard.press("ControlOrMeta+z");
check((await marked()).length === 3, "undoing one's own typing leaves its marks", JSON.stringify(await marked()));
await page.keyboard.press("Home");
await page.keyboard.press("Shift+ArrowDown");
await page.keyboard.press("Backspace");
const left = (await marked()).length;
await page.keyboard.press("ControlOrMeta+z");
check(left === 2 && (await editor()) === both && (await marked()).length === 3, "a marked line deleted and undone is marked again", `${left}, then ${(await marked()).length}`);
const before = (await marked()).join();
await page.locator("#editor .written").nth(1).click();
await page.keyboard.press("Home");
await page.keyboard.press("Backspace");
const joined = (await marked()).join() !== before;
await page.keyboard.press("ControlOrMeta+z");
check(joined && (await editor()) === both && (await marked()).join() === before, "so is one joined to the line above", JSON.stringify(await marked()));
await page.keyboard.press("ControlOrMeta+z");
check((await editor()) === theirs, "and one undo takes it out");
check((await marked()).join() === marks, "and its marks", JSON.stringify([marks, await marked()]));

// The same address in an agent's MCP tools.
const mcp = new Rpc(start(["mcp", "--no-unsafe-code", "--attach", url]));
await mcp.request("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "e2e", version: "0" } });
mcp.notify("notifications/initialized", {});
const tool = (name, args = {}) => mcp.call(name, args);
const { session } = (await tool("list_sessions")).sessions[0];
await tool("pause", { session });
const at = await tool("get_state", { session });
const next = await tool("step", { session, dts: 1 / 60, frames: 3 });
check(next.frame === at.frame + 3, "MCP tools pause and step it", JSON.stringify(next));
await ask("GET", "/project"); // the undo changed it
await tool("reload_source", { session, source: GAME });
check((await editor()) === GAME, "and change its code");
await tool("resume", { session });

await page.evaluate(() => Object.defineProperty(document, "hidden", { value: true, configurable: true }));
const hidden = await ask("POST", "/files/game.fun", pink);
check(hidden.status === 503 && /out of sight/.test(hidden.text), "a tab out of sight says so", hidden.text);
await page.evaluate(() => delete document.hidden);

// Coming and going.
child.kill();
check(await says(page, "lost"), "the page says when the command stops");
({ child, url } = await connect(pair));
check(await says(page, "open"), "and connects again when it is back");
await read("game.fun");
const last = await editor();
await hold();
writing = ask("POST", "/files/game.fun", pink);
await held();
await page.click(".agent-buttons button:nth-child(2)");
check((await says(page, "waiting")) && (await tag()) === null, "a new line lets go of the old one");
check(!(await page.textContent(".agent-line")).includes(pair), "and has a new code");
await release();
check((await writing).status === 503 && (await ask("GET", "/state")).status === 503, "the old agent is told so");
check(await turns(CYAN) && (await editor()) === last, "and what it was writing doesn't land", String(await middle()));

// A saved game that doesn't load can be mended.
await page.evaluate((source) => window.__sandbox.setSource(source), `${GAME}let oops = (`);
await page.waitForTimeout(500);
await page.reload();
check(await comes(page, () => window.__sandbox?.status().state === "error"), "the saved game is broken");
check((await page.evaluate(() => window.__sandbox.files().paths.join(" "))) === "game.fun palette.fun", "and has its files");
await page.click(".agent-panel summary");
await page.click(".agent-panel button");
({ child, url } = await connect((await page.textContent(".agent-line")).split(" ").at(-1)));
await says(page, "open");
const why = await state();
check(/\d+:\d+/.test(why.error), "its state says why", JSON.stringify(why));
await read("game.fun");
check((await ask("POST", "/reset")).status === 400, "starting it over says it can't");
const stuck = await ask("POST", "/files/game.fun", `${GAME}let oops = [`);
check(stuck.status === 400 && /\d+:\d+/.test(stuck.text), "a change that doesn't mend it is refused", stuck.text);
const mended = await ask("POST", "/files/game.fun", GAME);
check(mended.text === "ok" && (await live(page)) && (await editor()) === GAME, "one that does runs", mended.text);
await page.close();

const no = await openTab("denied");
await connect(no.pair);
check(await says(no.page, "refused"), "a browser that says no is told from a command that isn't there");
await shot(no.page, "agent-refused");

// A game with one more control, in windows where the bar is short of room.
{
  const page = await browser.newPage();
  await page.goto(`${BASE}/sandbox.html?example=netpong`);
  await page.waitForSelector("#client-count");
  for (const [width, height] of [[1440, 800], [1440, 320], [1241, 800], [1240, 800], [821, 800], [800, 501], [761, 800]]) {
    await page.setViewportSize({ width, height });
    check((await page.getByRole("combobox", { name: "Clients" }).count()) === 1, `the clients control has a name at ${width} by ${height}`);
    // Each opens while the one before it is open.
    for (const host of ["#agent", "#runtime-target", "#agent"]) {
      await page.click(`${host} summary`);
      const { x, y, width: wide, height: tall } = await page.locator(`${host} .runtime-target-panel`).boundingBox();
      const button = await page.locator(`${host} summary`).boundingBox();
      const alone = (await page.locator(".runtime-target[open]").count()) === 1;
      const fits = x >= 0 && x + wide <= width && y >= button.y + button.height && y + tall <= height;
      check(alone && fits, `${host}'s panel fits under its button at ${width} by ${height}, alone`, JSON.stringify({ alone, x, y, wide, tall }));
    }
    await page.click("#agent summary");
  }
  await page.close();
}

await finish();
