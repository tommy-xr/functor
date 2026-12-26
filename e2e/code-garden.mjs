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
/** Reload with `from` replaced, then one step. The plants after it. */
const edit = async (source, from, to) => {
  if (!source.includes(from)) throw new Error(`the file no longer has ${from}`);
  const next = source.replace(from, to);
  await rpc.call("reload_source", { session, source: next });
  const { model } = await rpc.call("step", { session, frames: 1, dts: 1 / 60 });
  return { source: next, model, grown: model.plants.map((plant) => plant.grown) };
};
const since = (now, was) => now.map((grown, i) => grown - was[i]);

try {
  ({ session } = await rpc.call("launch_game", { dir: GAME_DIR, mode: "headless" }));
  await rpc.call("pause", { session });
  const { model } = await rpc.call("step", { session, frames: 300, dts: 1 / 60 });
  const start = model.plants.map((plant) => plant.grown);
  check(start.length === 6 && start.every((grown) => grown > 8), `six plants grow (${start})`);

  const word = await edit(SOURCE, FIRST, FIRST.replace("Flower(Pink)", "Bud"));
  check(
    word.grown[0] > 3 && word.grown[0] < 4,
    `a changed word regrows its plant from there (${word.grown[0]})`,
  );
  check(
    since(word.grown, start).slice(1).every((more) => more > 0 && more < 0.1),
    "the others keep growing",
  );
  check(word.model.ripples.length === 1, "and a ripple starts at it");

  const line = await edit(word.source, "  [Again(6.0", "  [Stem, Bud],\n  [Again(6.0");
  check(line.grown.length === 7 && line.grown[1] < 0.1, "a new line is a seed");
  check(
    line.grown[2] > word.grown[1] && line.grown[6] > word.grown[5],
    "the plants after it move along, still grown",
  );

  const shared = await edit(line.source, "sprig = [Stem, Flower(Gold)]", "sprig = [Stem, Bud]");
  const regrown = since(shared.grown, line.grown).map((more) => more < 0);
  check(
    regrown.join() === "false,false,false,true,false,true,false",
    `changing sprig regrows just the plants made with it (${regrown})`,
  );

  const number = await edit(shared.source, "let bend = 34.0", "let bend = 70.0");
  check(since(number.grown, shared.grown).every((more) => more > 0), "a number regrows nothing");
  const settled = await rpc.call("step", { session, frames: 240, dts: 1 / 60 });
  check(
    settled.model.plants.every((plant) => Math.abs(plant.spread.at - 70) < 1),
    "and every branch swings over to it",
  );
} finally {
  if (session) await rpc.call("stop_game", { session }).catch(() => {});
  proc.stdin.end();
  proc.kill();
}

console.log(failures.length ? `\n✗ ${failures.length} failed` : "\n✓ all checks passed");
process.exit(failures.length ? 1 : 0);
