// The landing page's video of "Connect your agent": Claude Code, in its own
// terminal, changes Flappy Functor on functor.games while the game runs.
//
// The site, the game, the agent and its terminal are real; xterm.js draws what
// Claude Code prints. Staged, and named here: a script plays the game with the
// Space bar, the browser's permission is granted beforehand, the waits
// between the agent's changes run FAST times faster, game and all (and say so),
// the account's plan is blanked out and your user name reads "you".
//
// Every take differs: look at it before you commit it. The script stops
// if it sees your user name, an email address or your plan in the terminal, but
// it can't know everything that is private to you.
//
// Prereqs: Claude Code, signed in; the released `functor` as FUNCTOR_BIN;
// python3 and ffmpeg on PATH; @playwright/test's chromium; a quiet computer.
//
//   FUNCTOR_BIN=… npm run demo:connect-agent   # -> site/media/connect-agent.mp4 (+ .jpg)
import { chromium } from "@playwright/test";
import { spawn, spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { userInfo } from "node:os";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const SITE = "https://functor.games";
const WANT =
  "Make it a snowy night with a big moon, and snow on the gates and the ground. Keep the game running while you work.";
const FAST = 6;
const HEIGHT = 900;
const PAGE = 1000; // wide
const TERMINAL = 600;
const [COLS, ROWS] = [66, 47];
const OUT = resolve(process.argv[2] ?? fileURLToPath(new URL("../media/connect-agent.mp4", import.meta.url)));
const TOOLS =
  "Bash(functor:*),Bash(curl:*),Bash(python3:*),Bash(cat:*),Bash(sleep:*),Bash(ls:*),Bash(sed:*),Bash(diff:*)," +
  "Read,Write,Edit,Grep,WebFetch,TaskStop,TaskOutput";

const functor = process.env.FUNCTOR_BIN;
if (!functor) throw new Error("set FUNCTOR_BIN to the released functor");
const sleep = (ms) => new Promise((done) => setTimeout(done, ms));
// In /tmp, because the terminal shows these paths.
// A take that fails leaves its frames there.
const tmp = mkdtempSync("/tmp/functor-demo-");
const [game, bin, shots] = ["my-game", "bin", "frames"].map((name) => `${tmp}/${name}`);
for (const dir of [game, bin, shots]) mkdirSync(dir);
copyFileSync(functor, `${bin}/functor`);

const browser = await chromium.launch({ args: ["--use-angle=metal", "--enable-gpu"] });
const open = async (width) => (await browser.newContext({ viewport: { width, height: HEIGHT } })).newPage();

// ---- the sandbox

const page = await open(PAGE);
const { targetInfo } = await (await page.context().newCDPSession(page)).send("Target.getTargetInfo");
await (await browser.newBrowserCDPSession()).send("Browser.setPermission", {
  permission: { name: "loopback-network" },
  setting: "granted",
  origin: SITE,
  browserContextId: targetInfo.browserContextId,
});
await page.goto(`${SITE}/sandbox.html?example=pong`); // Flappy Functor
await page.waitForFunction(() => window.__sandbox?.status().state === "live", null, { timeout: 60000 });

/** Plays from inside the page, so that a busy computer can't make it late. */
const play = () =>
  page.evaluate(() => {
    const player = document.getElementById("player").contentWindow;
    const noise = (n) => {
      const s = Math.sin(n * 12.9898 + 4.1) * 43758.5453;
      return s - Math.floor(s);
    };
    // As flappy.fun places its gates.
    const middle = (x) => {
      const i = Math.max(0, Math.ceil((x - 22) / 9));
      return i ? 0.9 + (noise(i) * 2 - 1) * 3.7 : 0.9;
    };
    const press = (type) =>
      player.dispatchEvent(new player.KeyboardEvent(type, { key: " ", code: "Space", bubbles: true, cancelable: true }));
    let last = 0;
    const step = () => {
      const m = player.__state?.()?.model;
      const phase = JSON.stringify(m?.phase ?? "");
      const now = performance.now();
      const flap = /Flying/.test(phase) ? m.y < middle(m.x) - 1.1 && m.vy < 5 : m?.since > 1.2;
      if (m && flap && now - last > 110) {
        last = now;
        press("keydown");
        setTimeout(() => press("keyup"), 25);
      }
      player.requestAnimationFrame(step);
    };
    step();
  });

// ---- the terminal

const terminal = await open(TERMINAL);
await terminal.setContent(`<style>
  body { margin: 0; height: 100vh; box-sizing: border-box; padding: 14px; background: #1b1430; }
  main { height: 100%; overflow: hidden; border: 1px solid #43396a; border-radius: 11px; background: #0c0917; }
  header { display: flex; align-items: center; gap: 8px; height: 32px; padding: 0 13px; background: #2a2345; }
  header i { width: 12px; height: 12px; border-radius: 9px; background: #ff5f57; }
  header i + i { background: #febc2e; }
  header i + i + i { background: #28c840; }
  #screen { padding: 10px 0 0 8px; }
</style><main><header><i></i><i></i><i></i></header><div id="screen"></div></main>`);
const xterm = dirname(createRequire(import.meta.url).resolve("@xterm/xterm/package.json"));
await terminal.addStyleTag({ path: `${xterm}/css/xterm.css` });
await terminal.addScriptTag({ path: `${xterm}/lib/xterm.js` });
await terminal.evaluate(
  ([cols, rows]) => {
    window.tty = new Terminal({ cols, rows, scrollback: 0, fontSize: 14, fontFamily: "Menlo, monospace", theme: { background: "#0c0917" } });
    window.tty.open(document.getElementById("screen"));
    /** The text on the screen. */
    window.shown = () => {
      const { active } = window.tty.buffer;
      const line = (_, i) => active.getLine(active.baseY + i)?.translateToString(true) ?? "";
      return Array.from({ length: rows }, line).join("\n");
    };
  },
  [COLS, ROWS]
);
const screen = () => terminal.evaluate(() => window.shown());
const shows = async (text, tries = 80) => {
  for (let i = 0; i < tries; i++) {
    if (text.test(await screen())) return;
    await sleep(250);
  }
  throw new Error(`the terminal never showed ${text}:\n${await screen()}`);
};

// Runs a program in a terminal of its own, joined to this process's pipes.
const PTY = `
import fcntl, os, pty, select, struct, sys, termios
cwd, cols, rows, *argv = sys.argv[1:]
pid, fd = pty.fork()
if pid == 0:
    os.chdir(cwd)
    os.execvp(argv[0], argv)
fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", int(rows), int(cols), 0, 0))
while True:
    ready, _, _ = select.select([fd, 0], [], [])
    for source, sink in ((fd, 1), (0, fd)):
        if source in ready:
            try: data = os.read(source, 65536)
            except OSError: data = b""
            if not data: sys.exit()
            os.write(sink, data)
`;
const claude = spawnSync("which", ["claude"], { encoding: "utf8" }).stdout.trim();
const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !/^CLAUDE_?CODE/.test(name)));
Object.assign(env, {
  PATH: `${bin}:/usr/local/bin:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin`,
  TERM: "xterm-256color",
  COLORTERM: "truecolor",
});
delete env.TERM_PROGRAM;
const agent = spawn(
  "python3",
  // prettier-ignore
  ["-I", "-c", PTY, game, COLS, ROWS, claude, "--model", "sonnet", "--permission-mode", "auto", "--setting-sources", "project", "--strict-mcp-config", "--allowedTools", TOOLS],
  { env, stdio: ["pipe", "pipe", "inherit"] }
);
process.on("exit", () => agent.kill());
for (const stop of ["SIGINT", "SIGTERM"]) process.on(stop, () => process.exit(1));
const user = userInfo().username;
const PERSONAL = new RegExp([user, "@[\\w-]+\\.\\w+", "Claude ?(Max|Pro|Team|Enterprise)"].join("|"));
let heard = Date.now();
let drawn; // when what it printed last is on the screen, and checked
agent.stdout.on("data", (data) => {
  heard = Date.now();
  const shown = data
    .toString("latin1") // a chunk can end inside a character
    .replace(/\xc2\xb7 Claude (Max|Pro|Team|Enterprise)/g, (plan) => " ".repeat(plan.length - 1))
    .replaceAll(user, "you".padEnd(user.length).slice(0, user.length));
  drawn = terminal
    .evaluate(
      (bytes) =>
        new Promise((done) =>
          window.tty.write(Uint8Array.from(bytes, (c) => c.charCodeAt(0)), () => done(window.shown()))
        ),
      shown
    )
    .then((text) => {
      // A name cut in two by a chunk gets past the replacing above. It can go over two rows.
      const personal = PERSONAL.exec(text) ?? PERSONAL.exec(text.replace(/\n */g, ""));
      if (personal) throw new Error(`the terminal shows something personal: ${personal[0]}`);
    });
});
const type = (keys) => agent.stdin.write(keys);
await shows(/trust this folder/i); // the empty one made above
for (let i = 0; i < 8 && !/❯ Yes, I trust/.test(await screen()); i++) {
  await sleep(900);
  type("\x1b[B");
  await sleep(500);
}
await shows(/❯ Yes, I trust/, 1);
type("\r");
await shows(/Claude Code v/);
await sleep(1500);

// ---- the take

const start = Date.now();
const now = () => (Date.now() - start) / 1000;
const film = async (of, width) => {
  const frames = [];
  const cdp = await of.context().newCDPSession(of);
  cdp.on("Page.screencastFrame", ({ data, sessionId }) => {
    cdp.send("Page.screencastFrameAck", { sessionId }).catch(() => {});
    const at = now();
    if (frames.length && at - frames.at(-1).at < 0.03) return;
    const file = `${shots}/${width}-${frames.length}.jpg`;
    writeFileSync(file, Buffer.from(data, "base64"));
    frames.push({ at, file });
  });
  await cdp.send("Page.startScreencast", { format: "jpeg", quality: 92, maxWidth: width, maxHeight: HEIGHT });
  return { frames, stop: () => cdp.send("Page.stopScreencast") };
};
const films = [await film(page, PAGE), await film(terminal, TERMINAL)];
await sleep(1800);
await page.click(".agent-panel summary");
await sleep(1300);
await page.click(".agent-panel .runtime-target-panel button");
await sleep(1700);
const line = await page.textContent(".agent-line");
process.on("exit", () => spawnSync("pkill", ["-f", `connect ${line.split(" ").at(-1)}`]));
await page.click(".agent-buttons button"); // Copy
await sleep(1300);
type(`\x1b[200~${line}. \x1b[201~`); // pasted
await sleep(900);
for (const letter of WANT) {
  type(letter);
  await sleep(26);
}
await sleep(700);
type("\r");
/** Stretches at real speed: the start, the connection, each change, the end. */
const live = [[0, now() + 2.5]];

const code = () => page.evaluate(() => window.__sandbox.source());
let last = await code();
let changes = 0;
let linked = 0;
let calm = 0;
while (calm < 12) {
  await sleep(250);
  if (now() > 420) throw new Error(`the agent never finished:\n${await screen()}`);
  const text = await screen();
  if (!linked && (await page.locator('.agent-status:is([data-is="open"], [data-is="agent"])').count())) {
    linked = now();
    live.push([linked - 0.5, linked + 4]);
    void (async () => {
      await sleep(2600);
      await page.click(".agent-panel summary");
      await sleep(400);
      await page.locator("#player").click({ position: { x: 300, y: 500 } });
      await play();
    })();
  }
  const source = await code();
  if (source !== last) {
    last = source;
    changes++;
    live.push([now() - 1.5, now() + 3.5]);
    console.log(`${now().toFixed(1)} s: the agent changed the code`);
  }
  calm = changes && !/esc to interrupt/.test(text) && Date.now() - heard > 500 ? calm + 1 : 0;
}
const done = now() - 4.5;
await sleep(4000);
const end = now();
live.push([done, end]);
for (const { stop } of films) await stop();
agent.stdout.removeAllListeners("data"); // its goodbye
agent.kill();
await drawn;
await terminal.setContent(
  `<body style="margin:0;font:13px -apple-system,sans-serif;color:#f2b05e;background:#2a2345"><p id="fast" style="display:inline-block;margin:0">Sped up ${FAST} times</p>`
);
await terminal.locator("#fast").screenshot({ path: `${shots}/fast.png` });
await browser.close();

// ---- the cut

const near = (t) => live.some(([from, to]) => t >= from && t < to);
/** Where each moment of the take lands in the video, in steps of 1/50 s. */
const lands = [0];
const quick = [];
for (let i = 0; i / 50 < end; i++) {
  const fast = !near(i / 50);
  lands.push(lands[i] + 1 / 50 / (fast ? FAST : 1));
  if (!fast) continue;
  if (quick.at(-1)?.[1] === lands[i]) quick.at(-1)[1] = lands[i + 1];
  else quick.push([lands[i], lands[i + 1]]);
}
const at = (t) => lands[Math.min(lands.length - 1, Math.round(t * 50))];
const lists = films.map(({ frames }, n) => {
  const entry = ({ file, at: from }, i) =>
    `file '${file}'\nduration ${(at(frames[i + 1]?.at ?? end) - (i ? at(from) : 0)).toFixed(4)}\n`;
  writeFileSync(`${shots}/${n}.txt`, frames.map(entry).join("") + `file '${frames.at(-1).file}'\n`);
  return ["-f", "concat", "-safe", "0", "-i", `${shots}/${n}.txt`];
});
const label = quick.map(([from, to]) => `between(t,${from.toFixed(2)},${to.toFixed(2)})`).join("+") || "0";
const cut = (args) => {
  const { status } = spawnSync("ffmpeg", ["-v", "error", "-y", ...args], { stdio: "inherit" });
  if (status !== 0) throw new Error("ffmpeg failed");
};
cut([
  ...lists.flat(),
  ...["-i", `${shots}/fast.png`, "-filter_complex"],
  `[0]fps=30[a];[1]fps=30[b];[a][b]hstack=shortest=1[s];[s][2]overlay=W-w-28:23:enable='${label}'`,
  ...["-c:v", "libx264", "-preset", "slow", "-crf", "23", "-pix_fmt", "yuv420p", "-movflags", "+faststart", OUT],
]);
// The still: take another moment by hand if a gate covers the score.
cut(["-sseof", "-0.5", "-i", OUT, "-frames:v", "1", "-q:v", "4", OUT.replace(/mp4$/, "jpg")]);
console.log(`${OUT}: ${changes} change(s), ${end.toFixed(0)} s in ${at(end).toFixed(0)} s`);
rmSync(tmp, { recursive: true, force: true });
process.exit(0);
