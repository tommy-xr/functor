// `examples/lobby` E2E: the client's retry pacing, over real sockets.
//
// The `expect`s in retry.fun and client.fun cover the protocol and the client's
// `update`; this covers the running client: what it really asks for and dials,
// and that a server coming back is found again.
//
//   1. with no server listed, the client asks the master at the backoff's pace
//      and never gives up;
//   2. a listed server that refuses the join is dialed five times, then given up
//      on, and stays so after the master restarts and the server is back;
//   3. Space tries again and joins;
//   4. the server restarts under the client, which finds it again by itself;
//   5. on a stepped clock, the requests it sends for an empty list are exactly
//      0.25, 0.5, 1, 2, 4, 8 and 8 s apart;
//   6. replies to an attempt that already timed out change nothing, while the
//      same replies to the current attempt join.
//
// The last two play the network themselves: a real one is never late on demand.
//
// Run (needs the CLI built; the wasm bundle is not required):
//
//   npm run test:lobby
import assert from "node:assert/strict";
import { createServer } from "node:net";
import { resolve } from "node:path";
import { ROOT, portIsBound, sleep } from "./mcp-rpc.mjs";
import { advance, launch } from "./xr-scenario.mjs";

const GAME_DIR = resolve(ROOT, "examples/lobby");
const DEBUG_PORT = Number(process.env.LOBBY_DEBUG_PORT ?? 8340);
// Baked into the .fun files, so unlike the debug ports these can't be moved.
const MASTER_PORT = 9200;
const SERVER_PORT = 9201;
const running = new Set();

for (const port of [MASTER_PORT, SERVER_PORT]) {
  assert.ok(!(await portIsBound(port)), `port ${port} is already in use: stop what's listening there`);
}

/** A role with its clock running, unless `flags` hand its network to this script. */
const start = async (entry, port, flags = []) => {
  const rt = await launch(GAME_DIR, port, ["--entry", entry, "--headless", ...flags]);
  running.add(rt);
  if (!flags.length) await rt.post("/time", { type: "resume" });
  return rt;
};
const stop = async (rt) => {
  running.delete(rt);
  await rt.kill();
};

const client = async (rt) => {
  const { tts, model: { masterConn, phase, retry } } = await rt.get("/state");
  return {
    tts, master: masterConn.args[0], phase: phase.$ctor,
    retry: retry.phase.$ctor, attempt: retry.attempt, failures: retry.failures,
  };
};

const until = async (what, rt, ready, seconds = 20) => {
  const deadline = Date.now() + seconds * 1000;
  let state;
  while (Date.now() < deadline) {
    state = await client(rt);
    if (ready(state)) {
      console.log(`  ${what}: ${JSON.stringify(state)}`);
      return state;
    }
    await sleep(20);
  }
  throw new Error(`timeout waiting for: ${what}; last ${JSON.stringify(state)}`);
};

const TYPED = "\u0001fun:"; // the frame `Effect.sendMsg` puts before its JSON
const variant = (name, ...args) => TYPED + JSON.stringify({ Variant: [`Protocol.${name}`, args] });

try {
  console.log("▸ no server listed");
  let master = await start("master", DEBUG_PORT);
  let player = await start("client", DEBUG_PORT + 1);
  const first = await until("asking", player, (s) => s.attempt >= 1);
  await sleep(5000);
  const later = await until("5 s later", player, () => true);
  // Waits of 0.25, 0.5, 1, 2 and 4 s: at most five more asks fit in 5 s.
  const asks = later.attempt - first.attempt;
  assert.ok(asks >= 2 && asks <= 5, `${asks} asks in 5 s`);
  assert.equal(later.failures, 0);
  assert.equal(later.retry, "Retry.Waiting");
  await stop(player); // it waits up to 8 s between asks by now; a fresh one starts at 0.25

  console.log("▸ a listed server that refuses");
  // Taking the server's port first leaves it registered with the master but
  // unreachable, and counts the dials.
  let dials = 0;
  const blocker = createServer((socket) => {
    dials += 1;
    socket.on("error", () => {});
    socket.destroy();
  }).unref(); // a failed run must still exit
  await new Promise((done) => blocker.listen(SERVER_PORT, "127.0.0.1", done));
  let server = await start("server", DEBUG_PORT + 2);
  player = await start("client", DEBUG_PORT + 1);
  const { master: oldLink } = await until("gave up", player, (s) => s.retry === "Retry.GivenUp");
  assert.equal(dials, 5);

  await stop(master);
  master = await start("master", DEBUG_PORT);
  await until("master restarted", player, (s) => s.master !== undefined && s.master !== oldLink);
  await sleep(1500);
  const relinked = await until("1.5 s after the master is back", player, () => true);
  assert.equal(relinked.retry, "Retry.GivenUp");
  assert.equal(dials, 5);

  await stop(server);
  await new Promise((done) => blocker.close(done));
  server = await start("server", DEBUG_PORT + 2);
  await sleep(2000);
  const still = await until("2 s after the server is back", player, () => true);
  assert.equal(still.retry, "Retry.GivenUp");

  console.log("▸ Space tries again");
  await player.post("/input", { type: "key", key: "Space", down: true });
  await player.post("/input", { type: "key", key: "Space", down: false });
  await until("playing", player, (s) => s.phase === "Playing");

  console.log("▸ the server restarts");
  await stop(server);
  await until("searching", player, (s) => s.phase === "Discovering");
  server = await start("server", DEBUG_PORT + 2);
  await until("playing", player, (s) => s.phase === "Playing");
  await Promise.all([stop(server), stop(player), stop(master)]);

  console.log("▸ the pace of the requests");
  let late;
  const MASTER = "ws://127.0.0.1:9200/lobby";
  const SERVER = "ws://a/game";
  const deliver = (kind, key, conn, text) => late.post("/net/deliver", [{ kind, key, conn, text }]);
  /** What the client sent and dialed since the last call. */
  const drain = async () =>
    (await late.get("/net/outbound")).map((command) => {
      const [[kind, { key, payload }]] = Object.entries(command);
      if (kind !== "Send") return `${kind} ${key}`;
      // Through JSON, so `1.0` and `1` compare equal.
      return TYPED + JSON.stringify(JSON.parse(Buffer.from(payload).toString().slice(TYPED.length)));
    });
  const ask = (n) => variant("ListServers", { Number: n });
  const servers = (n, ...list) => variant("Servers", { Number: n }, { List: list });
  const listed = (n) => servers(n, { Record: [["name", { Text: "a" }], ["addr", { Text: SERVER }]] });

  const startLinked = async () => {
    late = await start("client", DEBUG_PORT, ["--net-transport", "embedder"]);
    await advance(late, 0.25); // past the frames that ran before the clock was pinned
    await drain();
    await deliver("connected", MASTER, 1);
  };

  await startLinked();
  assert.deepEqual(await drain(), [ask(1)]);
  const TICK = 1 / 64; // exact in binary, so the clock lands on each deadline
  const waits = [0.25, 0.5, 1, 2, 4, 8, 8];
  for (const [i, wait] of waits.entries()) {
    await deliver("message", MASTER, 1, servers(i + 1));
    await advance(late, wait - TICK);
    assert.deepEqual(await drain(), [], `asked again before ${wait} s`);
    await advance(late, TICK);
    assert.deepEqual(await drain(), [ask(i + 2)], `didn't ask again after ${wait} s`);
  }
  console.log(`  asked again after exactly ${waits.join(", ")} s`);
  await stop(late);

  console.log("▸ late replies");
  await startLinked();
  assert.deepEqual(await drain(), [ask(1)]);
  // Attempt 1 times out; after the wait, attempt 2 asks again.
  await advance(late, 5.5);
  await advance(late, 0.3);
  assert.deepEqual(await drain(), [ask(2)]);
  await deliver("message", MASTER, 1, listed(1));
  await advance(late);
  assert.deepEqual(await drain(), []);
  await until("list for attempt 1 dropped", late, (s) => s.phase === "Discovering", 0.1);
  await deliver("message", MASTER, 1, listed(2));
  await advance(late);
  assert.deepEqual(await drain(), [`Connect ${SERVER}`]);
  await deliver("connected", SERVER, 2);
  const join = (n) => variant("Join", { Number: n }, { Text: "newcomer" });
  assert.deepEqual(await drain(), [join(2)]);
  // Attempt 2 times out mid-join; attempt 3 gets as far, then hears 2's welcome.
  await advance(late, 5.5);
  await advance(late, 0.6);
  assert.deepEqual(await drain(), [`CloseKey ${SERVER}`, ask(3)]);
  await deliver("message", MASTER, 1, listed(3));
  await advance(late);
  await deliver("connected", SERVER, 3);
  assert.deepEqual(await drain(), [`Connect ${SERVER}`, join(3)]);
  const welcome = (n) => variant("Welcome", { Number: n }, { Text: "hi" });
  await deliver("message", SERVER, 3, welcome(2));
  await until("welcome for attempt 2 dropped", late, (s) => s.phase === "Joining", 0.1);
  await deliver("message", SERVER, 3, welcome(3));
  await until("welcome for attempt 3 joins", late, (s) => s.phase === "Playing", 0.1);
  console.log("lobby e2e: ok");
} catch (error) {
  for (const rt of running) console.error(`--- runtime log ---\n${rt.log().slice(-3000)}`);
  throw error;
} finally {
  await Promise.all([...running].map(stop));
}
