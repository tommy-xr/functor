#!/usr/bin/env node
// The gas station's textures (gasStation.fun): worn steel and concrete that
// tile, stains that multiply over the ground and walls, and its lit signs.
// Procedural, node built-ins only; byte-identical on rerun.
//
//   node examples/liminal-office/gasStation.mjs
import { writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { encodePng } from "../../scripts/png.mjs";

const clamp = (v, lo = 0, hi = 1) => Math.max(lo, Math.min(hi, v));
const smooth = (a, b, v) => { const t = clamp((v - a) / (b - a)); return t * t * (3 - 2 * t); };
const hash = (x, y, seed) => {
  let h = Math.imul(x, 374761393) ^ Math.imul(y, 668265263) ^ Math.imul(seed, 2147483647);
  h = Math.imul(h ^ (h >>> 13), 1274126177);
  return ((h ^ (h >>> 16)) >>> 0) / 4294967296;
};
// Value noise over (u, v) in 0..1, `cells` across; repeats at 1.
const noise = (u, v, cells, seed) => {
  const [x, y] = [u * cells, v * cells];
  const [i, j] = [Math.floor(x), Math.floor(y)];
  const [fx, fy] = [smooth(0, 1, x - i), smooth(0, 1, y - j)];
  const at = (a, b) => hash(((a % cells) + cells) % cells, ((b % cells) + cells) % cells, seed);
  const row = (b) => at(i, b) * (1 - fx) + at(i + 1, b) * fx;
  return row(j) * (1 - fy) + row(j + 1) * fy;
};
const fbm = (u, v, cells, seed) => {
  let [sum, k, total] = [0, 1, 0];
  for (let o = 0; o < 5; o += 1) { sum += k * noise(u, v, cells * 2 ** o, seed + o); total += k; k /= 2; }
  return sum / total;
};
// Runs down a surface: each a column that fades from its top, `v` 0..1 down.
const runs = (u, v, count, seed) => {
  let most = 0;
  for (let k = 0; k < count; k += 1) {
    const [x, len, wide] = [hash(k, 1, seed), 0.25 + 0.75 * hash(k, 2, seed), 0.003 + 0.012 * hash(k, 3, seed)];
    const du = Math.abs(((u - x + 1.5) % 1) - 0.5);
    most = Math.max(most, (0.4 + 0.6 * hash(k, 4, seed)) * smooth(wide, 0, du) * clamp(1 - v / len));
  }
  return most;
};

// ---- Letterforms ----------------------------------------------------------------
//
// Round-ended strokes on a 4 × 6 grid, y down: polylines, one per stroke.
const arc = (cx, cy, rx, ry, a0, a1) => Array.from({ length: 13 }, (_, k) => {
  const a = ((a0 + ((a1 - a0) * k) / 12) * Math.PI) / 180;
  return [cx + rx * Math.cos(a), cy + ry * Math.sin(a)];
});
const LETTERS = {
  G: [[...arc(2, 2, 2, 2, -35, -180), ...arc(2, 4, 2, 2, 180, 0), [4, 3.2], [2.4, 3.2]]],
  A: [[[0, 6], [2, 0], [4, 6]], [[0.7, 4.1], [3.3, 4.1]]],
  S: [[...arc(2, 1.5, 1.9, 1.5, -25, -270), ...arc(2, 4.5, 1.9, 1.5, -90, 155)]],
  M: [[[0, 6], [0, 0], [2, 3.6], [4, 0], [4, 6]]],
  R: [[[0, 6], [0, 0], [2.4, 0], ...arc(2.4, 1.6, 1.6, 1.6, -90, 90), [0, 3.2]], [[2.2, 3.2], [4, 6]]],
  T: [[[0, 0], [4, 0]], [[2, 0], [2, 6]]],
  O: [[...arc(2, 2, 2, 2, -180, 0), ...arc(2, 4, 2, 2, 0, 180), [0, 2]]],
  P: [[[0, 6], [0, 0], [2.4, 0], ...arc(2.4, 1.7, 1.6, 1.7, -90, 90), [0, 3.4]]],
  E: [[[4, 0], [0, 0], [0, 6], [4, 6]], [[0, 3], [3.2, 3]]],
  N: [[[0, 6], [0, 0], [4, 6], [4, 0]]],
  I: [[[2, 0], [2, 6]]],
  C: [[...arc(2, 2, 2, 2, -30, -180), ...arc(2, 4, 2, 2, 180, 30)]],
  2: [[...arc(2, 1.9, 1.9, 1.9, -170, 20), [0, 6], [4, 6]]],
  4: [[[3, 6], [3, 0], [0, 4.2], [4, 4.2]]],
  H: [[[0, 0], [0, 6]], [[4, 0], [4, 6]], [[0, 3], [4, 3]]],
  " ": [],
};
// Seven segments, all of a nought but the middle bar.
const NOUGHT = [[[0.4, 0], [3.6, 0]], [[4, 0.4], [4, 2.6]], [[4, 3.4], [4, 5.6]], [[0.4, 6], [3.6, 6]], [[0, 3.4], [0, 5.6]], [[0, 0.4], [0, 2.6]]];
const toSegment = (x, y, [ax, ay], [bx, by]) => {
  const [dx, dy] = [bx - ax, by - ay];
  const t = clamp(((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy || 1));
  return Math.hypot(x - ax - t * dx, y - ay - t * dy);
};
// How far (x, y) is from glyphs set from (left, top), `size` px a unit.
const written = (glyphs, left, top, size) => {
  const strokes = glyphs.flatMap((g, k) => g.map((s) => s.map(([x, y]) => [left + (x + 5.6 * k) * size, top + y * size])));
  return (x, y) => {
    let d = Infinity;
    for (const s of strokes) for (let k = 0; k + 1 < s.length; k += 1) d = Math.min(d, toSegment(x, y, s[k], s[k + 1]));
    return d;
  };
};
const word = (s, cx, top, size) => written([...s].map((ch) => LETTERS[ch]), cx - ((s.length * 5.6 - 1.6) * size) / 2, top, size);
const noughts = (n, left, top, size) => written(Array(n).fill(NOUGHT), left, top, size);

// ---- Pictures --------------------------------------------------------------------

const here = (file) => fileURLToPath(new URL(file, import.meta.url));
// `at(x, y, u, v)` gives sRGB 0..1. A sign (`flip`) is written bottom row
// first: `Scene.quad`'s v runs up.
const write = (name, w, h, at, flip = false) => {
  const pixels = Buffer.alloc(w * h * 3);
  for (let y = 0; y < h; y += 1) for (let x = 0; x < w; x += 1) {
    const rgb = at(x + 0.5, y + 0.5, (x + 0.5) / w, (y + 0.5) / h);
    const o = ((flip ? h - 1 - y : y) * w + x) * 3;
    for (let c = 0; c < 3; c += 1) pixels[o + c] = Math.round(clamp(rgb[c]) * 255);
  }
  const png = encodePng(w, h, 8, 2, pixels);
  writeFileSync(here(name), png);
  console.log(`${name} ${w}×${h} ${png.length} bytes`);
};
const mix = (a, b, t) => a.map((v, k) => v + (b[k] - v) * t);

// Painted steel: rust creeping from chips and running down.
write("gas-steel.png", 256, 256, (x, y, u, v) => {
  const rust = clamp(smooth(0.60, 0.74, fbm(u, v, 5, 11)) + 0.5 * runs(u, v, 26, 12) * smooth(0.4, 0.6, fbm(u, v, 3, 13)));
  const k = 0.80 + 0.16 * fbm(u, v, 8, 14);
  return mix([k, k, k], [0.40, 0.23, 0.14], rust);
});
// Poured concrete: blotches, pits, a hairline crack.
write("gas-concrete.png", 256, 256, (x, y, u, v) => {
  const pit = hash(x | 0, y | 0, 21) > 0.988 ? 0.14 : 0;
  const crack = smooth(0.012, 0, Math.abs(fbm(u, v, 3, 22) - 0.5)) * 0.22;
  const k = 0.62 + 0.36 * fbm(u, v, 4, 23) - pit - crack;
  return [k, k * 0.99, k * 0.95];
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

// A lit plastic face: brighter over its tubes, dirt gathered at the foot.
const face = (u, v) => (0.80 + 0.10 * Math.cos(v * Math.PI * 6)) * (1 - 0.22 * fbm(u, v, 4, 51) - 0.2 * runs(u, v, 24, 52) - 0.15 * smooth(0.8, 1, v));
const sign = (name, w, h, ground, ink, d, weight) => write(name, w, h, (x, y, u, v) =>
  mix(ground, ink, smooth(weight + 0.8, weight - 0.8, d(x, y))).map((c) => c * face(u, v)), true);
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
