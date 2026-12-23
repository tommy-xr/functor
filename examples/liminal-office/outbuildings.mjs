#!/usr/bin/env node
// What's written on the small buildings scattered about the island
// (outbuildings.fun). Procedural, node built-ins only; byte-identical on rerun.
//
//   node examples/liminal-office/outbuildings.mjs
import { face, mix, smooth, word, write } from "./signs.mjs";

// Lit signs: `ink` on `ground`.
for (const [name, text, w, h, k, ground, ink] of [
  ["phone", "PHONE", 192, 40, 3.6, [0.10, 0.22, 0.42], [0.95, 0.97, 1.0]],
  ["photos", "PHOTOS", 256, 56, 5, [0.95, 0.86, 0.66], [0.55, 0.06, 0.08]],
  ["storage", "STORAGE", 320, 48, 4.4, [0.92, 0.90, 0.82], [0.62, 0.22, 0.03]],
]) {
  const letters = word(text, w / 2, (h - 7 * k) / 2 + k / 2, k);
  write(`out-${name}.png`, w, h, (x, y, u, v) => mix(ground, ink, smooth(0.62 * k, 0.4 * k, letters(x, y))).map((c) => 0.9 * c * face(u, v)), true);
}
// Days, in fives, scratched on the boards the chair faces.
write("out-tally.png", 256, 192, (x, y) => {
  let ink = 0;
  for (let row = 0; row < 6; row += 1) for (let n = 0; n < (row === 5 ? 3 : 6); n += 1) {
    const [ox, oy] = [16 + 39 * n + 3 * Math.sin(5 * row + n), 12 + 29 * row + 2 * Math.sin(3 * n + row)];
    for (let k = 0; k < 4; k += 1) {
      const lean = Math.sin(11 * n + 7 * row + 3 * k);
      const on = y > oy + lean && y < oy + 20 + 2 * lean;
      if (on) ink = Math.max(ink, smooth(1.5, 0.6, Math.abs(x - ox - 6 * k - (lean * (y - oy)) / 14)));
    }
    if (x > ox - 5 && x < ox + 23) ink = Math.max(ink, smooth(1.6, 0.6, Math.abs(y - oy - 16 + (x - ox) * 0.6)));
  }
  return mix([1, 1, 1], [0.24, 0.17, 0.12], ink);
}, true);
// Four frames in a strip: the seat, and no one on it.
write("out-strip.png", 40, 160, (x, y) => {
  const [fx, fy] = [x - 20, (y % 40) - 20];
  if (Math.abs(fx) > 15 || Math.abs(fy) > 16) return [0.9, 0.9, 0.86];
  const seat = Math.hypot(fx / 7, (fy - 11) / 2.2) < 1 || (Math.abs(fx) < 1.4 && fy > 11);
  return seat ? [0.10, 0.09, 0.09] : mix([0.42, 0.35, 0.30], [0.24, 0.19, 0.17], 0.5 + 0.5 * Math.sin(1.6 * fx));
}, true);
