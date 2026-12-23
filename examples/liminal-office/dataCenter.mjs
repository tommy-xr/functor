#!/usr/bin/env node
// The data center's number, and its wallpaper (dataCenter.fun). Procedural, node built-ins only;
// byte-identical on rerun.
//
//   node examples/liminal-office/dataCenter.mjs
import { hash } from "./noise.mjs";
import { mix, sign, word, write } from "./signs.mjs";

sign("data-number.png", 256, 140, [0.02, 0.03, 0.04], [0.82, 0.94, 1.0], word("141", 128, 34, 12), 7);
// 60 cm of striped paper, a sprig in every other stripe and a half drop between.
write("data-paper.png", 256, 256, (x, y) => {
  const stripe = Math.floor(x / 32) % 2;
  const edge = Math.min(x % 32, 31 - (x % 32)) < 2;
  const drop = Math.floor(x / 64) % 2 ? 64 : 0;
  const [u, v] = [Math.abs((x % 32) - 15.5), Math.abs(((y + drop) % 128) - 63.5)];
  const petal = u / 11 + v / 24 < 1 && u / 6 + v / 14 > 0.75;
  const stem = u < 1.5 && v < 34;
  const ground = edge ? [0.66, 0.60, 0.50] : stripe ? [0.88, 0.86, 0.80] : [0.78, 0.75, 0.68];
  const worn = 0.94 + 0.06 * hash(x >> 1, y >> 1, 141);
  return mix(ground, [0.52, 0.50, 0.38], stripe && (petal || stem) ? 0.75 : 0).map((k) => k * worn);
});
