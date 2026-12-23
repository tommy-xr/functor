#!/usr/bin/env node
// The poolrooms' signs, ripples, footprints and sky (poolrooms.fun). Procedural,
// node built-ins only; byte-identical on rerun.
//
//   node examples/liminal-office/poolrooms.mjs
import { hash } from "./noise.mjs";
import { clamp, fbm, mix, sign, smooth, word, write } from "./signs.mjs";

sign("pool-running.png", 320, 76, [0.90, 0.93, 0.93], [0.06, 0.30, 0.44], word("NO RUNNING", 160, 20, 6), 3.4);
sign("pool-deep.png", 320, 76, [0.06, 0.22, 0.34], [0.86, 0.97, 1.0], word("DEEP END", 160, 20, 6), 3.4);
// Glazed white tile, twelve by twelve, no two quite level. Repeats.
write("pool-tile.png", 512, 512, (x, y, u, v) => {
  const [i, j] = [Math.floor(u * 12), Math.floor(v * 12)];
  const edge = Math.min(...[u, v].flatMap((k) => [(k * 12) % 1, 1 - ((k * 12) % 1)]));
  const glaze = 0.93 + 0.05 * hash(i, j, 191) + 0.02 * (fbm(u, v, 6, 192) - 0.5);
  const grout = 0.80 + 0.08 * fbm(u, v, 9, 193);
  return mix([grout, grout, grout * 0.97], [glaze, glaze, glaze], smooth(0.025, 0.055, edge)).map((c) => c * (1 - 0.05 * smooth(0.14, 0.05, edge)));
});
// Light through ripples, times what's under it: bright threads, aqua between; and
// the same thrown up on a ceiling, paler. Tiles.
const thread = (u, v, wide, seed) => 1 - smooth(0, wide, Math.abs(fbm(u, v, 4, seed) - 0.5));
write("pool-water.png", 256, 256, (x, y, u, v) => {
  const deep = 0.08 * fbm(u, v, 3, 173);
  return mix([0.60 + deep, 0.85 + deep, 0.89 + deep], [1, 1, 1], clamp(0.8 * thread(u, v, 0.05, 171) + 0.5 * thread(u, v, 0.05, 172)));
});
write("pool-dapple.png", 256, 256, (x, y, u, v) => mix([0.80, 0.88, 0.89], [1, 1, 1], clamp(0.9 * thread(u, v, 0.09, 171) + 0.4 * thread(u, v, 0.07, 172))));
// A wet foot, a left one: heel, sole and toes, on white.
const spots = [[0.50, 0.17, 0.19, 0.13], [0.42, 0.38, 0.12, 0.20], [0.50, 0.66, 0.26, 0.15], [0.74, 0.88, 0.10, 0.07], [0.55, 0.92, 0.07, 0.05], [0.41, 0.90, 0.06, 0.045], [0.29, 0.86, 0.055, 0.04], [0.19, 0.80, 0.05, 0.035]];
write("pool-foot.png", 48, 112, (x, y, u, v) => {
  const wet = Math.max(...spots.map(([cx, cy, rx, ry]) => smooth(1.15, 0.8, Math.hypot((u - cx) / rx, (v - cy) / ry))));
  return mix([1, 1, 1], [0.52, 0.62, 0.64], wet);
}, true);
// Noon, straight up: a few clouds. Lit.
write("pool-sky.png", 256, 256, (x, y, u, v) => {
  const cloud = smooth(0.50, 0.72, fbm(u, v, 3, 181));
  return mix([0.30, 0.62, 0.96], [0.98, 0.99, 1.0], cloud);
});
