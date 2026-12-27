// A coding agent connected to the sandbox, the whole way: requests like the
// ones `functor connect` prints, that command, and the page as
// https://functor.games, whose door to this computer the browser guards.
//
//   npm run test:agent-connect        # needs target/debug/functor, or FUNCTOR_BIN
import { spawn } from "node:child_process";
import { writeFileSync } from "node:fs";
import { BIN, Rpc } from "./mcp-rpc.mjs";
import { startSite } from "./site-harness.mjs";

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
  const { targetInfo } = await (await context.newCDPSession(page)).send("Target.getTargetInfo");
  await (await browser.newBrowserCDPSession()).send("Browser.setPermission", {
    permission: { name: "loopback-network" },
    setting: permission,
    origin: SITE,
    browserContextId: targetInfo.browserContextId,
  });
  await page.goto(`${SITE}/sandbox.html?agent&example=my-game${query}`);
  await live(page);
  await page.click(".agent-panel summary");
  await page.click(".agent-panel button");
  const line = await page.textContent(".agent-line");
  return { page, pair: line.split(" ").at(-1) };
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

const { page, pair } = await openTab("granted", "&cursor=visible");
check(await says(page, "waiting"), "with no command running, the page waits");
await shot(page, "agent-waiting");
let { child, url } = await connect(pair);
check(await says(page, "open"), "it connects once the command runs");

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
check((await state()).model.steps === steps, "and the paused game keeps its state");
const after = await picture();
check(after.subarray(1, 4).toString() === "PNG" && !after.equals(cyan), "a paused game's picture shows it");
if (SHOTS) writeFileSync(`${SHOTS}/capture.png`, after);

const refused = await ask("POST", "/files/game.fun", `${pink}let oops = (`);
check(refused.status === 400 && /\d+:\d+/.test(refused.text), "code that doesn't load is refused, with its place", refused.text);
check((await editor()) === pink, "and stays out of the editor");
check(await live(page), "which still says live");
const typed = await ask("POST", "/files/game.fun", pink.replace("m.jumps + 1.0", '"one"'));
check(/game\.fun:5: /.test(typed.text), "a type error comes back with its line", typed.text);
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

// The visitor types too.
await page.click('.file-name[title^="game.fun"]');
await page.click(".cm-content");
await page.keyboard.press("ControlOrMeta+Home");
await page.keyboard.type("// mine\n");
const clash = await ask("POST", "/files/game.fun", GAME);
check(clash.status === 409 && (await editor()).startsWith("// mine"), "a write over what the visitor typed since is refused", clash.text);
const theirs = (await ask("GET", "/files/game.fun")).text;
await ask("POST", "/files/game.fun", `// agent\n${theirs}`);
check((await editor()).startsWith("// agent\n// mine"), "read again, it goes through");
await shot(page, "agent-connected");
await page.click(".cm-content");
await page.keyboard.press("ControlOrMeta+z");
check((await editor()) === theirs, "and one undo takes it out");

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
await page.click(".agent-buttons button:nth-child(2)");
check(await says(page, "waiting"), "a new line lets go of the old one");
check(!(await page.textContent(".agent-line")).includes(pair), "and has a new code");
await page.close();
const gone = await ask("GET", "/state");
check(gone.status === 503, "without a tab the agent is told so", gone.text);

const no = await openTab("denied");
await connect(no.pair);
check(await says(no.page, "refused"), "a browser that says no is told from a command that isn't there");
await shot(no.page, "agent-refused");

await finish();
