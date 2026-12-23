#!/usr/bin/env node
// The hotel's signs, carpet and wallpaper (hotel.fun). Procedural, node
// built-ins only; byte-identical on rerun.
//
//   node examples/liminal-office/hotel.mjs
import { fbm, mix, neon, sign, smooth, word, write } from "./signs.mjs";

neon("hot-sign.png", 512, 128, [1.0, 0.20, 0.16], word("HOTEL", 256, 22, 14), 5.4);
const ready = [word("YOUR ROOM", 160, 24, 6), word("IS READY", 160, 84, 6)];
sign("hot-ready.png", 320, 144, [0.09, 0.07, 0.06], [0.94, 0.84, 0.60], (x, y) => Math.min(...ready.map((d) => d(x, y))), 2.6);
sign("hot-4.png", 96, 96, [0.86, 0.80, 0.66], [0.24, 0.09, 0.08], word("4", 48, 18, 10), 6);
sign("hot-414.png", 96, 48, [0.62, 0.50, 0.26], [0.10, 0.07, 0.05], word("414", 48, 11, 4.4), 2.6);
// A carpet you could lose somebody in: ogees, one inside another. Repeats.
write("hot-carpet.png", 256, 256, (x, y, u, v) => {
  const [a, b] = [Math.cos(2 * Math.PI * 2 * u), Math.cos(2 * Math.PI * 2 * v)];
  const ring = (a + b) / 2 + 0.28 * a * b;
  const pile = 0.9 + 0.2 * fbm(u, v, 48, 251);
  const band = (at, w) => smooth(w + 0.03, w, Math.abs(ring - at));
  let rgb = mix([0.30, 0.05, 0.06], [0.12, 0.04, 0.07], smooth(-0.1, 0.1, ring));
  rgb = mix(rgb, [0.72, 0.42, 0.14], band(0, 0.07));
  rgb = mix(rgb, [0.70, 0.30, 0.10], Math.max(band(0.62, 0.05), band(-0.62, 0.05)));
  return rgb.map((c) => c * pile);
});
// Its wallpaper: stripes, yellowed. Repeats.
write("hot-paper.png", 128, 128, (x, y, u, v) => {
  const s = (u * 6) % 1;
  const rgb = mix([0.74, 0.66, 0.46], [0.60, 0.50, 0.32], smooth(0.06, 0, Math.abs(s - 0.5) - 0.2));
  return mix(rgb, [0.42, 0.22, 0.14], smooth(0.03, 0.01, Math.abs(s - 0.5) - 0.0)).map((c) => c * (0.92 + 0.14 * fbm(u, v, 4, 253)));
});
