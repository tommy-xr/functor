#!/usr/bin/env node
// The motel's textures (motel.fun): its neon, its curtains, the one door
// number, the one picture, and the pool. Procedural, node built-ins only;
// byte-identical on rerun.
//
//   node examples/liminal-office/motel.mjs
import { fbm, mix, neon, runs, smooth, word, write } from "./signs.mjs";

neon("motel-sign.png", 384, 128, [1, 0.25, 0.5], word("MOTEL", 192, 28, 12), 4.2);
// VACANCY, its NO dead beside it; then with a bad moment.
{
  const [no, vacancy] = [word("NO", 34, 20, 4), word("VACANCY", 154, 20, 4)];
  for (const [name, on] of [["motel-vacancy.png", 1], ["motel-vacancy-off.png", 0.12]]) {
    neon(name, 256, 64, [0.2, 0.85, 0.95], vacancy, 2, { on, over: (x, y, rgb) => mix(rgb, [0.13, 0.12, 0.15], smooth(2.4, 1.2, no(x, y))) });
  }
}
// A drawn curtain, a lamp behind it: folds, brighter by the lamp.
write("motel-curtain.png", 128, 128, (x, y, u, v) => {
  const fold = 0.72 + 0.28 * Math.sin(u * 75 + 2.5 * fbm(u, v, 3, 61));
  const gap = Math.abs(u - 0.5) < 0.012 ? 1.5 : 1;
  const k = fold * gap * (1.05 - 0.9 * Math.hypot(u - 0.3, v - 0.6));
  return [0.98 * k, 0.70 * k, 0.40 * k];
}, true);
// The number on every door.
{
  const six = word("6", 32, 14, 6);
  write("motel-six.png", 64, 64, (x, y) => mix([0.10, 0.09, 0.09], [0.78, 0.64, 0.36], smooth(4.4, 3.2, six(x, y))), true);
}
// The picture over every bed: this motel, one window lit.
write("motel-picture.png", 128, 96, (x, y, u, v) => {
  const paint = 0.12 * (fbm(u, v, 9, 62) - 0.5);
  const inside = u > 0.06 && u < 0.94 && v > 0.08 && v < 0.92;
  if (!inside) return [0.16, 0.10, 0.06];
  let rgb = mix([0.26, 0.17, 0.36], [0.62, 0.34, 0.36], smooth(0.1, 0.5, v));
  if (v > 0.70) rgb = [0.17, 0.15, 0.20];
  if (v > 0.42 && v <= 0.70 && u > 0.14 && u < 0.86) {
    rgb = v < 0.445 ? [0.75, 0.28, 0.42] : [0.36, 0.22, 0.22];
    const [k, a] = [Math.floor((u - 0.14) / 0.12), ((u - 0.14) / 0.12) % 1];
    for (const [row, top] of [0.465, 0.59].entries()) {
      if (v > top && v < top + 0.10 && a > 0.15 && a < 0.42) rgb = [0.10, 0.22, 0.23];
      if (v > top + 0.01 && v < top + 0.065 && a > 0.52 && a < 0.88) rgb = k === 3 && row === 1 ? [0.98, 0.78, 0.42] : [0.13, 0.12, 0.18];
    }
  }
  return rgb.map((c) => 0.8 * (c + paint));
}, true);
// The pool, lit from under: a web of light on tiles, darker down one end.
write("motel-pool.png", 256, 128, (x, y, u, v) => {
  const web = Math.abs(fbm(u, v, 9, 63) - 0.5) * 2;
  const tile = Math.min(x % 8, y % 8) < 1 ? 0.88 : 1;
  const k = tile * (0.62 + 0.5 * smooth(0.16, 0, web)) * (1 - 0.5 * u);
  const leaf = fbm(u, v, 26, 64) > 0.79 ? 0.35 : 1;
  return [0.10 * k * leaf, 0.72 * k * leaf, 0.86 * k * leaf].map((c, i) => c + 0.12 * k * (i > 0) * smooth(0.06, 0, web));
}, true);
// Grime down the front, from the gallery and the sills.
write("motel-grime.png", 256, 64, (x, y, u, v) => {
  const k = (0.40 * runs(u, v, 34, 65) + 0.22 * smooth(0.5, 0, v)) * smooth(0.95, 0.5, v);
  return [1 - 0.9 * k, 1 - k, 1 - k];
}, true);
