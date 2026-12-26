// vr-lab glove station E2E (station 4): the glove nudged onto the hand
// (`examples/vr-lab/calibrate.fun`), driven by injected XR samples,
// headlessly.
//
//   1. The menu button reaches it from the armory, and leaves it for the grab
//      table. The camera feed is asked for there and nowhere else.
//   2. Each control moves or turns the value on its own axis, by the steps
//      it was held for, and nothing walks or turns the player; the stick
//      clicks switch neither glove nor hand view; the trigger and the grip
//      curl the fingers.
//   3. Each glove is drawn (`/scene`) with its wrist at the adjusted value on
//      its grip, the left mirrored: 0.1 mm, 0.05°.
//   4. `calibration.paste`, put in a copy of `hand.fun`, loads there as the
//      same value.
//   5. X and Y held a second reset it. Reset or adjusted, the
//      other stations' hands draw as they did before the visit.
//
//   cargo build -p functor-cli --no-default-features
//   node e2e/vr-lab-glove.mjs
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ROOT, check, failures } from "./mcp-rpc.mjs";
import { compose, fmt, inverse, len, log, placed, play, qconj, qmul, qrot, quat, rigToWorld, session, sub, turnOf, xyz } from "./xr-scenario.mjs";
import { project, yaw } from "./vr-lab-scenarios.mjs";

const PORT = 8301;
const FEET = { 1: [0, 0, 4], 4: [-4, 0, 0] };
const DEG = 180 / Math.PI;
const wristOf = (state) => ({ position: xyz(state.model.calibration.wrist.position), orientation: quat(state.model.calibration.wrist.orientation) });
const mirrored = ({ position: [x, y, z], orientation: [qx, qy, qz, qw] }) => ({ position: [-x, y, z], orientation: [qx, -qy, -qz, qw] });
// The turn from `a` to `b` about the grip's axes, degrees.
const turned = (a, b) => log(qmul(b.orientation, qconj(a.orientation))).map((c) => c * DEG);
const near = (a, b, tol) => len(sub(a, b)) < tol;
const kids = async (rt) => (await rt.get("/scene")).scene.obj.Group;
// How far a drawn glove's root (`Scene.atPose`: its +Z the hand's -Z) is from
// `root` (rig-local) at `feet`: metres, and degrees.
const off = (node, root, feet) => {
  const m = placed(node);
  const at = len(sub(m[3].slice(0, 3), rigToWorld(root.position, feet)));
  const axis = (col, v) => len(sub(m[col].slice(0, 3), rigToWorld(qrot(root.orientation, v), [0, 0, 0])));
  return [at, Math.max(axis(2, [0, 0, -1]), axis(1, [0, 1, 0])) * DEG];
};

const POSE = {
  right: { to: [0.14, 1.18, -0.42], turn: yaw(20) },
  left: { to: [-0.14, 1.2, -0.38], turn: yaw(-35) },
};
const GRIP = { right: { position: POSE.right.to, orientation: POSE.right.turn }, left: { position: POSE.left.to, orientation: POSE.left.turn } };
const IDLE = { menu: false, stick: [0, 0], secondary: false, primary: false };
const menu = (mark) => [{ frames: 1, left: { menu: true } }, { frames: 3, left: { menu: false }, mark }];
const hold = (frames, side, fields, mark) => [{ frames, [side]: fields }, { frames: 2, [side]: IDLE, mark }];
// Held `n` steps: one nudge, another after 20, then one every 4.
const nudges = (n) => (n <= 20 ? 1 : 2 + Math.floor((n - 21) / 4));

let pasted;
let adjusted;
let source;
await session("the glove station", project, PORT, async (rt) => {
  // The hands at the grab table first, as they draw before any visit.
  let m = await play(rt, { station: 1, steps: [{ frames: 5, ...POSE }, { frames: 2, right: IDLE, left: IDLE, mark: "table" }] });
  const before = JSON.stringify((await kids(rt)).slice(4, 8));
  check(m.table.settings.xr.passthrough === false, `no camera feed at the grab table (${JSON.stringify(m.table.settings)})`);
  source = wristOf(m.table);

  const visit = async (rt, steps, onStep) => {
    // `play` rests the hands on its first step: put them back at once.
    return play(rt, { steps: [{ frames: 1, ...POSE }, ...steps] }, onStep);
  };
  m = await visit(rt, [...menu("inventory"), ...menu("armory"), ...menu("glove")]);
  check(m.inventory.model.station === 2 && m.armory.model.station === 3 && m.glove.model.station === 4, "the menu button cycles on to it from the armory");
  check(m.armory.settings.xr.passthrough === false && m.glove.settings.xr.passthrough === true, "it asks for the camera feed, the armory doesn't");
  const scene = await rt.get("/scene");
  check(scene.scene.obj.Group.length === 3, "it draws the panel and the two gloves alone");
  const walk = JSON.stringify(m.glove.model.walk);

  const n = 60;
  const mm = nudges(n) / 1000;
  const deg = nudges(n) * 0.5;
  const CONTROLS = [
    ["left stick right", "left", { stick: [1, 0] }, [mm, 0, 0], [0, 0, 0]],
    ["left stick left", "left", { stick: [-1, 0] }, [-mm, 0, 0], [0, 0, 0]],
    ["left stick forward", "left", { stick: [0, 1] }, [0, 0, -mm], [0, 0, 0]],
    ["left stick back", "left", { stick: [0, -1] }, [0, 0, mm], [0, 0, 0]],
    ["Y", "left", { secondary: true }, [0, mm, 0], [0, 0, 0]],
    ["X", "left", { primary: true }, [0, -mm, 0], [0, 0, 0]],
    ["right stick up", "right", { stick: [0, 1] }, [0, 0, 0], [deg, 0, 0]],
    ["right stick down", "right", { stick: [0, -1] }, [0, 0, 0], [-deg, 0, 0]],
    ["right stick right", "right", { stick: [1, 0] }, [0, 0, 0], [0, -deg, 0]],
    ["right stick left", "right", { stick: [-1, 0] }, [0, 0, 0], [0, deg, 0]],
    ["B", "right", { secondary: true }, [0, 0, 0], [0, 0, -deg]],
    ["A", "right", { primary: true }, [0, 0, 0], [0, 0, deg]],
  ];
  let last = m.glove;
  for (const [name, side, fields, move, turn] of CONTROLS) {
    const { end } = await visit(rt, hold(n, side, fields, "end"));
    const [a, b] = [wristOf(last), wristOf(end)];
    const [d, t] = [sub(b.position, a.position), turned(a, b)];
    const still = JSON.stringify(end.model.walk) === walk;
    check(near(d, move, 1e-6) && near(t, turn, 1e-3) && still, `${name}, ${n} steps: moved ${fmt(d.map((c) => c * 1000))} mm, turned ${fmt(t)}°${still ? "" : ", and the player walked or turned"}`);
    last = end;
  }
  // The pairs cancel: leave it adjusted on several axes.
  ({ end: last } = await visit(rt, [
    ...hold(80, "left", { stick: [1, 0] }), ...hold(50, "left", { secondary: true }), ...hold(90, "right", { stick: [0, 1] }), ...hold(70, "right", { secondary: true }, "end"),
  ]));
  adjusted = wristOf(last);
  pasted = last.model.calibration.paste;
  check(JSON.stringify(last.model.walk) === walk, "the sticks walk and turn nobody there");
  const { end: clicked } = await visit(rt, [{ frames: 2, left: { click: true }, right: { click: true } }, { frames: 2, left: { click: false }, right: { click: false }, mark: "end" }]);
  check(clicked.model.glove.$ctor === last.model.glove.$ctor && clicked.model.handView.$ctor === last.model.handView.$ctor, "the stick clicks switch neither the glove nor the hand view");

  // The trigger redraws one finger, the grip the other three.
  const drawn = async (fields) => {
    await visit(rt, [{ frames: 2, right: { trigger: 0, squeeze: 0, ...fields } }]);
    return JSON.stringify((await kids(rt))[2]).match(/\{"position":[^}]*\}/g);
  };
  const [rest, trigger, grip] = [await drawn({}), await drawn({ trigger: 1 }), await drawn({ squeeze: 1 })];
  const redrawn = (a) => a.filter((x, i) => x !== rest[i]).length;
  check(redrawn(trigger) > 0 && redrawn(grip) === 3 * redrawn(trigger), `the trigger redraws one finger (${redrawn(trigger)} parts), the grip the other three (${redrawn(grip)})`);
  check(redrawn(await drawn({})) === 0, "let go, they return");

  const shift = compose(adjusted, inverse(source));
  const nodes = await kids(rt);
  for (const [side, node, by] of [["left", nodes[1], mirrored(shift)], ["right", nodes[2], shift]]) {
    const [d, a] = off(node, compose(GRIP[side], by), FEET[4]);
    check(d < 1e-4 && a < 0.05, `the ${side} glove is drawn at the adjusted value: off ${(d * 1000).toFixed(4)} mm, ${a.toFixed(4)}°`);
    const [moved] = off(node, GRIP[side], FEET[4]);
    check(moved > 0.01, `  ${(moved * 1000).toFixed(1)} mm from its unadjusted place`);
  }

  // Left adjusted: the grab table's hands draw as before.
  m = await visit(rt, menu("table"));
  check(m.table.model.station === 1 && m.table.settings.xr.passthrough === false, "the menu button leaves for the grab table, the feed off");
  check(JSON.stringify((await kids(rt)).slice(4, 8)) === before, "adjusted, the grab table's hands draw exactly as before");

  // Back: the adjustment kept; a stick held on arriving waits; then reset.
  m = await visit(rt, [{ frames: 1, left: { stick: [1, 0] }, tap: "4" }, { frames: 30, left: {}, mark: "back" }, { frames: 2, left: IDLE }, ...hold(58, "left", { primary: true, secondary: true }, "short"), ...hold(60, "left", { primary: true, secondary: true }, "reset")]);
  check(JSON.stringify(wristOf(m.back)) === JSON.stringify(adjusted), "coming back keeps the value, a stick still pushed on arriving moving nothing");
  check(JSON.stringify(wristOf(m.short)) === JSON.stringify(adjusted), "a shorter hold of X and Y resets nothing");
  check(JSON.stringify(wristOf(m.reset)) === JSON.stringify(source), "held a second, they reset it to the source's value");
});

// The value pasted into a copy of the game: the round trip.
const dir = mkdtempSync(join(tmpdir(), "vr-lab-glove-"));
try {
  const copy = join(dir, "vr-lab");
  cpSync(join(ROOT, project), copy, { recursive: true, filter: (p) => !p.includes("/golden") && !p.includes("/dist") });
  const file = join(copy, "hand.fun");
  const text = readFileSync(file, "utf8");
  const next = text.replace(/(let wristOnGrip: Input\.pose =\n).*\n/, (_, head) => `${head}  ${pasted}\n`);
  check(next !== text && !!pasted, `pasted: ${pasted}`);
  writeFileSync(file, next);
  await session("the pasted value", copy, PORT, async (rt) => {
    const w = wristOf(await rt.get("/state"));
    const d = len(sub(w.position, adjusted.position));
    const a = turnOf(w.orientation, adjusted.orientation) * DEG;
    check(d < 1e-6 && a < 0.002, `the pasted source evaluates to the value it was read from: off ${(d * 1000).toFixed(5)} mm, ${a.toFixed(5)}°`);
  });
} finally {
  rmSync(dir, { recursive: true, force: true });
}

if (failures.length) {
  console.error(`\n${failures.length} FAILED:\n${failures.map((f) => `  - ${f}`).join("\n")}`);
  process.exit(1);
}
console.log("\nvr-lab glove e2e: all checks passed");
