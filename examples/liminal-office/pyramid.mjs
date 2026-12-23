#!/usr/bin/env node
// What lines the corridor in the pyramid (pyramid.fun): carpet, ceiling tiles
// and an exit sign. Procedural, node built-ins only; byte-identical on rerun.
//
//   node examples/liminal-office/pyramid.mjs
import { hash } from "./noise.mjs";
import { clamp, fbm, mix, sign, smooth, word, write } from "./signs.mjs";

// Loop pile in two yellows that were one, worn, with something spilt.
write("pyramid-carpet.png", 128, 128, (x, y, u, v) => {
  const pile = 0.72 + 0.28 * hash(x | 0, y | 0, 81);
  const fleck = hash(x >> 1, y >> 1, 82) > 0.8 ? 1 : 0;
  const spilt = smooth(0.58, 0.70, fbm(u, v, 2, 83));
  return mix([0.74, 0.62, 0.36], [0.50, 0.42, 0.26], clamp(0.55 * fleck + 0.45 * spilt)).map((k) => k * pile);
});
// One 60 cm mineral tile in its grid.
write("pyramid-ceiling.png", 128, 128, (x, y) => {
  const grid = Math.min(x, y, 128 - x, 128 - y) < 3;
  const hole = hash(x >> 1, y >> 1, 84) > 0.86 ? 0.20 : 0;
  const k = grid ? 0.95 : 0.86 - hole;
  return [k, k * 0.99, k * 0.93];
});
sign("pyramid-exit.png", 128, 56, [0.05, 0.30, 0.13], [0.80, 1.0, 0.84], word("EXIT", 64, 10, 6), 4);
