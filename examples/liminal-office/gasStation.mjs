#!/usr/bin/env node
// The gas station's textures (gasStation.fun): worn steel and concrete that
// tile, stains that multiply over the ground and walls, and its lit signs.
// Procedural, node built-ins only; byte-identical on rerun.
//
//   node examples/liminal-office/gasStation.mjs
import { hash } from "./noise.mjs";
import { clamp, face, fbm, mix, noughts, runs, sign, smooth, word, write } from "./signs.mjs";

// Painted steel: rust creeping from chips and running down.
write("gas-steel.png", 256, 256, (x, y, u, v) => {
  const rust = clamp(smooth(0.60, 0.74, fbm(u, v, 5, 11)) + 0.5 * runs(u, v, 26, 12) * smooth(0.4, 0.6, fbm(u, v, 3, 13)));
  const k = 0.80 + 0.16 * fbm(u, v, 8, 14);
  return mix([k, k, k], [0.40, 0.23, 0.14], rust);
});
// Poured concrete: blotches, pits, a hairline crack, and the joint round
// each slab (one repeat).
write("gas-concrete.png", 256, 256, (x, y, u, v) => {
  const pit = hash(x | 0, y | 0, 21) > 0.988 ? 0.14 : 0;
  const crack = smooth(0.012, 0, Math.abs(fbm(u, v, 3, 22) - 0.5)) * 0.10;
  const joint = Math.min(x, y, 256 - x, 256 - y) < 2 ? 0.45 : 0;
  const k = 0.62 + 0.36 * fbm(u, v, 4, 23) - Math.max(pit + crack, joint);
  return [k, k * 0.99, k * 0.95];
});
// The canopy's soffit: one panel, dark at its seams.
write("gas-soffit.png", 128, 128, (x, y, u, v) => {
  const seam = Math.min(x, y, 128 - x, 128 - y) < 1;
  const k = seam ? 0.4 : 0.90 + 0.08 * fbm(u, v, 4, 24);
  return [k, k, k * 0.98];
});
// The stains multiply: white leaves what is under them alone.
write("gas-oil.png", 128, 128, (x, y, u, v) => {
  const d = Math.hypot(u - 0.5, v - 0.5) * 2 + 0.7 * (fbm(u, v, 4, 31) - 0.5);
  const k = 0.75 * smooth(0.85, 0.15, d) * smooth(1, 0.8, Math.hypot(u - 0.5, v - 0.5) * 2);
  return [1 - k * 0.96, 1 - k, 1 - k * 0.93];
});
write("gas-shade.png", 64, 64, (x, y, u, v) => {
  const k = 0.8 * smooth(0, 0.8, 1 - Math.max(Math.abs(u - 0.5), Math.abs(v - 0.5)) * 2);
  return [1 - k, 1 - k, 1 - k];
});
write("gas-drip.png", 256, 128, (x, y, u, v) => {
  const k = (0.65 * runs(u, v, 60, 41) + 0.16 * clamp(1 - v)) * clamp(6 * (0.5 - Math.abs(u - 0.5)));
  return [1 - k * 0.9, 1 - k * 0.95, 1 - k];
}, true);

const CREAM = [0.96, 0.92, 0.80];
const RED = [0.70, 0.09, 0.07];
sign("gas-sign.png", 256, 128, RED, CREAM, word("GAS", 128, 28, 12), 8);
sign("gas-mart.png", 512, 64, CREAM, RED, word("MART", 256, 14, 6), 4.2);
// The prices: three grades of the same, and all of them nothing.
{
  const names = ["GAS", "GAS", "GAS"].map((s, k) => word(s, 56, 34 + 104 * k, 3.6));
  const digits = [0, 1, 2].map((k) => noughts(3, 121, 28 + 104 * k, 7.5));
  write("gas-price.png", 256, 320, (x, y, u, v) => {
    const row = Math.min(2, Math.floor(y / 104));
    const panel = x > 108 && x < 248 && y - 104 * row > 8 && y - 104 * row < 98;
    const lamp = smooth(4.6, 3.2, digits[row](x, y));
    const base = panel ? mix([0.03, 0.03, 0.035], [1, 0.36, 0.12], lamp) : mix(CREAM, RED, smooth(3, 1.6, names[row](x, y)));
    return panel ? base : base.map((c) => c * face(u, v));
  }, true);
}
// The fridges along the back wall: lit shelves of the same three bottles.
write("gas-shelves.png", 512, 96, (x, y, u, v) => {
  const [door, shelf] = [Math.floor(x / 64), Math.floor(y / 24)];
  const [dx, sy] = [x % 64, y % 24];
  if (dx < 3 || dx > 61) return [0.10, 0.10, 0.11];
  if (sy > 21) return [0.55, 0.57, 0.58];
  const k = Math.floor((dx - 3) / 6);
  const gone = hash(door * 16 + k, shelf, 61) > 0.86;
  const across = Math.abs(((dx - 3) % 6) - 3);
  const neck = sy < 8;
  if (gone || across > (neck ? 0.9 : 2.3) || sy < 3) return [0.62, 0.68, 0.68].map((c) => c * (0.7 + 0.3 * v));
  const paint = [[0.62, 0.10, 0.08], [0.75, 0.52, 0.10], [0.16, 0.36, 0.20]][(door + shelf) % 3];
  return (sy > 11 && sy < 16 ? [0.86, 0.84, 0.76] : paint).map((c) => c * (1 - 0.12 * across));
}, true);
