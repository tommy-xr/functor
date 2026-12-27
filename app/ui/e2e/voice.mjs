// Voice in the chat. A message said in a headset (plan 4.3) shows as
// spoken: a task's stored first message is marked as said in "Quest 3" with
// its capsule (as the device link stores one), and after a restart the chat
// shows where it was said, with what the user was looking at on hover, and
// its task page the request's stage times on one line (the
// link's side is `cargo test -p functor-app --test device_link
// a_spoken_clip`). The composer's mic (D15) records (a tone standing in
// for the microphone), is transcribed by the app (its fake transcriber) and puts
// the words in the draft, unsent; an app without speech-to-text shows no
// mic. With a stub headset worn, the mic records on it (#1142) and says so.
// Runs at 1440×900 and 700×900.
//
//   npm run test:app-ui
//
// APP_UI_SHOTS=<dir> saves the spoken message at both widths.
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { chromium, expect } from "@playwright/test";
import { openView, ROOT, reopen, requireBuilt, shot, startServer, stopServer, stub, tempDir, tempProject, watchErrors, watchState } from "./app.mjs";

const PROJECT = tempProject("examples/counter");
const WAV = `${ROOT}app/functor-stt/fixtures/jump-twice-as-high.wav`;
const FAIL = `${ROOT}app/ui/e2e/fixtures/fail.jsonl`;
const SAID = "Make the ball red";
const CONTEXT = 'at frame 1234 (20.5 s in), pointing at "ball"';
const STAGES = "heard 0.0 s · transcribed 0.2 s · agent started 2.1 s · first reply 5.2 s · done 5.8 s";

requireBuilt();

/** The only stored task's file under `home`. */
function taskFile(home) {
  const projects = join(home, "projects");
  for (const p of readdirSync(projects)) {
    const dir = join(projects, p, "tasks");
    const file = readdirSync(dir).find((f) => f.endsWith(".json"));
    if (file) return join(dir, file);
  }
  throw new Error("no stored task");
}

async function spoken(browser, width, height) {
  let server = await startServer(0, { dir: PROJECT, fakeAgent: FAIL });
  const page = await browser.newPage({ viewport: { width, height } });
  const errors = watchErrors(page);
  const dock = page.locator(".chat");
  try {
    await page.goto(server.url);
    const input = dock.getByLabel("Message the agent");
    await input.fill(SAID);
    await input.press("Enter");
    await expect(dock.locator(".msg-user")).toHaveText([SAID]);
    // Typed: no mark.
    await expect(dock.getByTestId("spoken")).toHaveCount(0);
    await expect(dock.getByTestId("result")).toBeVisible();

    // Off the page first, so it does not try to reconnect to the stopped app.
    await page.goto("about:blank");
    await stopServer(server);
    const file = taskFile(server.home);
    const saved = JSON.parse(readFileSync(file, "utf8"));
    saved.transcript[0].spoken = { headset: "Quest 3", context: CONTEXT };
    const code = { shape: "cube", within: "draw", file: "game.fun", line: 3 };
    saved.transcript[0].points = [{ position: [1, 0, 2], normal: null, frame: 7, code }];
    saved.task.voice = { utterance: 1, start: 1, end: 2, run: 0, line: STAGES };
    writeFileSync(file, JSON.stringify(saved));
    server = await startServer(server.port, { dir: PROJECT, fakeAgent: FAIL, home: server.home, token: server.token });
    await reopen(page, server.url);
    await dock.getByRole("button", { name: "Recent tasks" }).click();
    await dock.getByRole("menu", { name: "Recent tasks" }).getByRole("menuitem", { name: new RegExp(SAID) }).click();

    const said = dock.getByTestId("spoken");
    await expect(said).toHaveText(`Said in Quest 3Pointing at1Cube in draw${SAID}`);
    await expect(said.locator(".spoken-from").first()).toHaveAttribute("title", CONTEXT);
    await shot(page, `voice-spoken-${width}`);

    // Its task page: the stages, on one line.
    await openView(page, "Tasks");
    const tasks = page.getByRole("complementary", { name: "Tasks" });
    await tasks.getByTestId("task-row").filter({ hasText: SAID }).locator(".task-main").click();
    await expect(page.getByTestId("task-page").getByTestId("voice-timing")).toHaveText(`Spoken: ${STAGES}`);
    await shot(page, `voice-stages-${width}`);
    expect(errors).toEqual([]);
  } finally {
    await page.close();
    stopServer(server);
  }
}

/** The composer's mic: hidden without speech-to-text; else a click records, the next puts the words in the draft. */
async function mic(browser, width, height) {
  const DRAFT = "Then";
  const HEARD = "make the ball red";
  let server = await startServer(0, { dir: PROJECT, fakeAgent: FAIL });
  const page = await browser.newPage({ viewport: { width, height } });
  // A tone for the microphone: headless Chromium's fake device never answers here.
  await page.addInitScript(() => {
    // about:blank has none.
    if (!navigator.mediaDevices) return;
    navigator.mediaDevices.getUserMedia = async () => {
      const context = new AudioContext();
      const tone = context.createOscillator();
      const out = context.createMediaStreamDestination();
      tone.connect(out);
      tone.start();
      return out.stream;
    };
  });
  const errors = watchErrors(page);
  const dock = page.locator(".chat");
  const speak = dock.getByRole("button", { name: "Speak a message" });
  try {
    await page.goto(server.url);
    await expect(dock.getByLabel("Message the agent")).toBeEnabled();
    // This build has no speech-to-text: no mic, rather than a dead one.
    await expect(speak).toHaveCount(0);
    // Off the page first, so it does not try to reconnect to the stopped app.
    await page.goto("about:blank");
    await stopServer(server);

    process.env.FUNCTOR_APP_FAKE_TRANSCRIPT = HEARD;
    server = await startServer(0, { dir: PROJECT, fakeAgent: FAIL });
    delete process.env.FUNCTOR_APP_FAKE_TRANSCRIPT;
    await page.goto(server.url);
    const input = dock.getByLabel("Message the agent");
    await input.fill(DRAFT);
    await speak.click();
    const done = dock.getByRole("button", { name: "Stop and transcribe" });
    await expect(done).toHaveAttribute("aria-pressed", "true");
    await shot(page, `voice-mic-recording-${width}`);
    await page.waitForTimeout(700);
    await done.click();
    // Added to the draft, never sent.
    await expect(input).toHaveValue(`${DRAFT} ${HEARD}`);
    await expect(speak).toBeEnabled();
    await expect(dock.locator(".msg-user")).toHaveCount(0);
    expect(errors).toEqual([]);
  } finally {
    await page.close();
    stopServer(server);
  }
}

/**
 * The composer's mic on a worn headset (#1142): a stub headset that opens
 * its mic for the desktop is picked by Auto while worn; the words go into
 * the draft, not a request; taken off, this computer's mic; Headset with
 * none worn has no mic to press.
 */
async function headsetMic(browser, width, height) {
  const HEARD = "jump twice as high";
  process.env.FUNCTOR_APP_FAKE_TRANSCRIPT = HEARD;
  const server = await startServer(0, { dir: PROJECT, fakeAgent: FAIL, deviceLink: true });
  delete process.env.FUNCTOR_APP_FAKE_TRANSCRIPT;
  const page = await browser.newPage({ viewport: { width, height } });
  const app = watchState(page);
  const errors = watchErrors(page);
  const dock = page.locator(".chat");
  const devices = page.getByRole("complementary", { name: "Devices" });
  const picker = devices.getByLabel("The composer's microphone");
  const picked = () => picker.evaluate((s) => s.selectedOptions[0].textContent);
  try {
    await page.goto(server.url);
    const input = dock.getByLabel("Message the agent");
    await expect(input).toBeEnabled();
    await openView(page, "Devices");
    // Nothing to pick before a headset is paired.
    await expect(devices).toBeVisible();
    await expect(picker).toHaveCount(0);
    const quest = stub(server.link, tempDir("functor-stub-"), "Quest 3", ["--mic", WAV]);
    await quest.line("code ");
    await page.getByTestId("pair-prompt").getByRole("button", { name: "Allow" }).click();
    await quest.line("linked ");
    // Worn: Auto means its mic, and the composer's mic says so.
    await expect.poll(picked).toBe("Auto · Quest 3");
    await shot(page, `voice-headset-setting-${width}`);
    const speak = dock.getByRole("button", { name: "Speak a message on Quest 3" });
    await expect(speak).toBeEnabled();
    await shot(page, `voice-headset-mic-${width}`);

    await input.fill("Then");
    await speak.click();
    await quest.line("listen start 1");
    const done = dock.getByRole("button", { name: "Stop and transcribe" });
    await expect(done).toHaveAttribute("aria-pressed", "true");
    await shot(page, `voice-headset-recording-${width}`);
    await done.click();
    await quest.line("listen stop 1");
    // Into the draft, unsent; the headset's toast shows the words, then clears.
    await expect(input).toHaveValue(`Then ${HEARD}`);
    await quest.line(`voice 1001 transcribed ${HEARD}`);
    await quest.line("voice 1001 idle");
    await expect(dock.locator(".msg-user")).toHaveCount(0);
    await expect(dock.getByTestId("request")).toHaveCount(0);

    // Taken off: this computer's mic.
    const tunnel = app.state.devices.list[0].tunnel;
    await fetch(`${tunnel}/stub-worn`, { method: "POST", body: "0" });
    await expect.poll(picked).toBe("Auto · This computer");
    await expect(dock.getByRole("button", { name: "Speak a message", exact: true })).toBeEnabled();
    // Headset with none worn: no mic to press, and it says why.
    await picker.selectOption("headset");
    await expect.poll(picked).toBe("Headset · none worn");
    const none = dock.getByRole("button", { name: "Put on a linked headset to use its mic" });
    await expect(none).toBeDisabled();
    await shot(page, `voice-headset-none-${width}`);
    await fetch(`${tunnel}/stub-worn`, { method: "POST", body: "1" });
    await expect.poll(picked).toBe("Headset · Quest 3");
    await picker.selectOption("auto");
    await quest.stop();
    expect(errors).toEqual([]);
  } finally {
    await page.close();
    stopServer(server);
  }
}

const browser = await chromium.launch();
try {
  await spoken(browser, 1440, 900);
  await spoken(browser, 700, 900);
  await mic(browser, 1440, 900);
  await mic(browser, 700, 900);
  await headsetMic(browser, 1440, 900);
  await headsetMic(browser, 700, 900);
  console.log("voice: ok");
} finally {
  await browser.close();
}
