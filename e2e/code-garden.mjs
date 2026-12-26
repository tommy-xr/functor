// `examples/code-garden` end to end: an edit regrows the plant it changed, and
// only that one. It takes a running game and a reload, which no inline `expect`
// can reach, so this drives it over `functor mcp`, with the clock paused.
//
// Run (needs the CLI built; the wasm bundle is not required):
//
//   cargo build -p functor-cli --no-default-features
//   node e2e/code-garden.mjs
//
// Set FUNCTOR_BIN when the build uses a shared CARGO_TARGET_DIR.
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { check, failures, ROOT, startMcp } from "./mcp-rpc.mjs";

const GAME_DIR = resolve(ROOT, "examples/code-garden");
const SOURCE = readFileSync(resolve(GAME_DIR, "game.fun"), "utf8");
const FIRST = "  [Stem, Leaf, Stem, Leaf, Stem, Flower(Pink)],\n";

const { proc, rpc } = await startMcp("code-garden");
let session;
/** How far each part of each plant has opened. */
const opened = (model) => model.plants.map((plant) => plant.parts.map((part) => part.open));
/** Reload with `from` replaced, then one step. */
const edit = async (source, from, to) => {
  if (!source.includes(from)) throw new Error(`the file no longer has ${from}`);
  const next = source.replace(from, to);
  await rpc.call("reload_source", { session, source: next });
  const { model } = await rpc.call("step", { session, frames: 1, dts: 1 / 60 });
  return { source: next, model, open: opened(model) };
};
/** Whether each plant has grown a step since, every part of it. */
const grew = (now, was) => now.map((parts, i) => parts.every((open, j) => open >= was[i][j]));

try {
  ({ session } = await rpc.call("launch_game", { dir: GAME_DIR, mode: "headless" }));
  await rpc.call("pause", { session });
  const { model } = await rpc.call("step", { session, frames: 300, dts: 1 / 60 });
  const start = opened(model);
  check(start.length === 6 && start.flat().every((open) => open > 0), "six plants grow");

  // The last word of a plant with a branch just before it.
  const branched = "Right(sprig)]), Flower(Cyan)]";
  const word = await edit(SOURCE, branched, branched.replace("Cyan", "Pink"));
  const [last, ...kept] = word.open[4].toReversed();
  check(last < 0.1, `a changed word starts over (${last})`);
  check(
    kept.toReversed().every((open, i) => open >= start[4][i]),
    "the branches before it stay grown",
  );
  check(
    grew(word.open, start).join() === "true,true,true,true,false,true",
    "the other plants keep growing",
  );
  check(word.model.ripples[0]?.from === 4, "and a ripple starts at it");

  const line = await edit(word.source, "  [Again(6.0", "  [Stem, Bud],\n  [Again(6.0");
  check(line.open.length === 7 && line.open[1][0] < 0.1, "a new line is a seed");
  const others = line.open.filter((_, i) => i !== 1);
  check(grew(others, word.open).every(Boolean), "the plants after it move along, still grown");

  const shared = await edit(line.source, "sprig = [Stem, Flower(Gold)]", "sprig = [Stem, Bud]");
  const same = grew(shared.open, line.open);
  check(
    same.join() === "true,true,true,false,true,false,true",
    `changing sprig regrows just the plants made with it (${same})`,
  );

  const number = await edit(shared.source, "let bend = 34.0", "let bend = 70.0");
  check(grew(number.open, shared.open).every(Boolean), "a number regrows nothing");
  const settled = await rpc.call("step", { session, frames: 240, dts: 1 / 60 });
  check(
    settled.model.plants.every((plant) => Math.abs(plant.spread.at - 70) < 1),
    "and every branch swings over to it",
  );

  const send = (command) => rpc.call("send_input", { session, command });
  const step = async () =>
    (await rpc.call("step", { session, frames: 1, dts: 1 / 60 })).model.ripples.length;
  const click = async () => {
    await send({ type: "mouse_button", button: "left", down: true });
    const ripples = await step();
    await send({ type: "mouse_button", button: "left", down: false });
    return ripples;
  };
  const calm = settled.model.ripples.length;
  await send({ type: "touch", phase: "begin", id: 0, x: 40, y: 40 });
  const tapped = await step();
  await send({ type: "touch", phase: "end", id: 0, x: 40, y: 40 });
  await step();
  check(tapped === calm + 1, "a tap sends a breeze");
  check((await click()) === tapped, "and the click a browser sends after it doesn't");
  await rpc.call("step", { session, frames: 60, dts: 1 / 60 });
  const before = await step();
  check((await click()) === before + 1, "a click by itself does");
} finally {
  if (session) await rpc.call("stop_game", { session }).catch(() => {});
  proc.stdin.end();
  proc.kill();
}

console.log(failures.length ? `\n✗ ${failures.length} failed` : "\n✓ all checks passed");
process.exit(failures.length ? 1 : 0);
