#!/usr/bin/env node
// The burger place's sign, banner and menu (playPlace.fun). Procedural, node
// built-ins only; byte-identical on rerun.
//
//   node examples/liminal-office/playPlace.mjs
import { face, mix, sign, smooth, word, write } from "./signs.mjs";

sign("play-sign.png", 512, 118, [0.72, 0.09, 0.07], [1.0, 0.86, 0.30], word("HAPPY", 256, 26, 11), 8);
sign("play-banner.png", 768, 92, [0.96, 0.90, 0.72], [0.74, 0.12, 0.10], word("HAPPY HAPPY HAPPY", 384, 24, 7.4), 4.6);
// One burger, and what it's called.
const [W, H] = [272, 100];
const name = word("HAPPY", 200, 36, 4.6);
write("play-menu.png", W, H, (x, y, u, v) => {
  let rgb = mix([0.98, 0.88, 0.58], [0.95, 0.72, 0.30], v);
  const dx = Math.abs(x - 70);
  const layer = (y0, y1, half, round, colour) => {
    const d = Math.max(dx - half + round, 0) ** 2 + Math.max(Math.abs(y - (y0 + y1) / 2) - (y1 - y0) / 2 + round, 0) ** 2;
    rgb = mix(rgb, colour, smooth(round + 0.8, round - 0.8, Math.sqrt(d)));
  };
  layer(74, 88, 40, 6, [0.78, 0.48, 0.20]);
  layer(62, 75, 43, 5, [0.30, 0.15, 0.08]);
  layer(57, 63, 45, 2.5, [0.98, 0.74, 0.16]);
  layer(51, 58, 46, 3, [0.36, 0.62, 0.20]);
  if (y < 52) rgb = mix(rgb, [0.84, 0.54, 0.24].map((c) => c * (0.86 + 0.3 * smooth(52, 18, y))), smooth(1.03, 0.98, Math.hypot(dx / 42, (52 - y) / 34)));
  return mix(rgb, [0.62, 0.08, 0.06], smooth(3.8, 2.4, name(x, y))).map((c) => c * face(u, v));
}, true);
