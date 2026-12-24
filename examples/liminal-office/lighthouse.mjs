#!/usr/bin/env node
// The pier's sign, tally and planks (lighthouse.fun). Procedural, node
// built-ins only; byte-identical on rerun.
//
//   node examples/liminal-office/lighthouse.mjs
import { hash } from "./noise.mjs";
import { fbm, mix, neon, sign, smooth, word, write } from "./signs.mjs";

neon("pier-sign.png", 512, 128, [1.0, 0.72, 0.30], word("PIER", 256, 22, 14), 5.4);
const tally = [word("SEEN TONIGHT", 160, 18, 4.6), word("SHIPS O", 160, 76, 6), word("YOU 1", 160, 136, 6)];
sign("pier-tally.png", 320, 200, [0.05, 0.07, 0.06], [0.90, 0.90, 0.84], (x, y) => Math.min(...tally.map((d) => d(x, y))), 2.8);
// Boards laid across, silvered by salt, no two alike. Repeats.
write("pier-planks.png", 256, 256, (x, y, u, v) => {
  const k = Math.floor(v * 12);
  const edge = Math.min((v * 12) % 1, 1 - ((v * 12) % 1));
  const grain = 0.5 * fbm(u, v, 40, 261) + 0.5 * hash(Math.floor(v * 96), k, 262);
  const tone = 0.70 + 0.22 * hash(k, 3, 263) + 0.14 * (grain - 0.5);
  return mix([0.10, 0.09, 0.08], [tone, 0.95 * tone, 0.86 * tone], smooth(0.02, 0.07, edge));
});
