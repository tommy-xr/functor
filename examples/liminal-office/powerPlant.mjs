#!/usr/bin/env node
// The power plant's sign, its water, and what its set shows (powerPlant.fun). Procedural, node built-ins only;
// byte-identical on rerun.
//
//   node examples/liminal-office/powerPlant.mjs
import { clamp, fbm, mix, sign, smooth, word, write } from "./signs.mjs";

sign("plant-sign.png", 384, 132, [0.03, 0.16, 0.24], [0.82, 0.96, 1.0], word("POOL", 192, 24, 14), 8);
// Light through ripples: bright threads where two warped sheets of noise
// cross their middles, blue between. A tile, times what's under it.
write("plant-water.png", 256, 256, (x, y, u, v) => {
  const thread = (seed) => 1 - smooth(0, 0.055, Math.abs(fbm(u, v, 5, seed) - 0.5));
  const lit = clamp(0.75 * thread(151) + 0.55 * thread(152));
  const deep = 0.10 * fbm(u, v, 3, 153);
  return mix([0.44 + deep, 0.70 + deep, 0.82 + deep], [0.86, 1.0, 1.0], lit);
});
// The pool, from the shallow end: its lanes run to a point, over the fuel.
write("plant-set.png", 160, 124, (x, y, u, v) => {
  const far = 0.30;
  const line = v % 0.034 < 0.011 ? 0.86 : 1;
  if (v < far) return [0.05, 0.10, 0.15].map((c) => c * line);
  const depth = (v - far) / (1 - far);
  const across = (u - 0.5) / (0.16 + 0.44 * depth);
  if (Math.abs(across) > 1) return [0.24, 0.32, 0.36].map((c) => c * line);
  if (Math.abs(across) > 0.93) return [0.75, 0.85, 0.88].map((c) => c * line);
  if (Math.abs(Math.abs(across) - 0.33) < 0.03) return Math.floor(9 / (0.25 + depth)) % 2 ? [0.80, 0.16, 0.12] : [0.85, 0.85, 0.80];
  const cell = Math.abs(((across * 6 + 60) % 1) - 0.5) < 0.32 && (5.5 / (0.22 + depth)) % 1 < 0.6;
  return (cell ? [0.42, 0.86, 1.0] : [0.06, 0.26, 0.46]).map((c) => c * line);
}, true);
