// What the roadside sites' texture scripts share: wear, lettering drawn as
// strokes, lit sign faces, and the PNG writer.
import { writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { encodePng } from "../../scripts/png.mjs";
import * as noise from "./noise.mjs";

const { hash } = noise;
// Over (u, v) in 0..1, `cells` across; repeats at 1.
export const fbm = (u, v, cells, seed) => noise.fbm(u, v, 1, cells, seed, 5);

export const clamp = (v, lo = 0, hi = 1) => Math.max(lo, Math.min(hi, v));
export const smooth = (a, b, v) => { const t = clamp((v - a) / (b - a)); return t * t * (3 - 2 * t); };
// Runs down a surface: each a column that fades from its top, `v` 0..1 down.
export const runs = (u, v, count, seed) => {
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
  C: [[...arc(2, 2, 2, 2, -30, -180), ...arc(2, 4, 2, 2, 180, 30)]],
  D: [[[0, 0], [0, 6], [1.6, 6], ...arc(1.6, 3.6, 2.4, 2.4, 90, 0), ...arc(1.6, 2.4, 2.4, 2.4, 0, -90), [0, 0]]],
  E: [[[4, 0], [0, 0], [0, 6], [4, 6]], [[0, 3], [3.2, 3]]],
  F: [[[4, 0], [0, 0], [0, 6]], [[0, 3], [3.2, 3]]],
  G: [[...arc(2, 2, 2, 2, -35, -180), ...arc(2, 4, 2, 2, 180, 0), [4, 3.2], [2.4, 3.2]]],
  H: [[[0, 0], [0, 6]], [[4, 0], [4, 6]], [[0, 3], [4, 3]]],
  I: [[[0, 0], [0, 6]]],
  K: [[[0, 0], [0, 6]], [[4, 0], [0, 3.6]], [[1.3, 2.5], [4, 6]]],
  L: [[[0, 0], [0, 6], [4, 6]]],
  N: [[[0, 6], [0, 0], [4, 6], [4, 0]]],
  O: [[...arc(2, 2, 2, 2, -180, 0), ...arc(2, 4, 2, 2, 0, 180), [0, 2]]],
  A: [[[0, 6], [2, 0], [4, 6]], [[0.7, 4.1], [3.3, 4.1]]],
  S: [[...arc(2, 1.5, 1.9, 1.5, -25, -270), ...arc(2, 4.5, 1.9, 1.5, -90, 155)]],
  M: [[[0, 6], [0, 0], [2, 3.6], [4, 0], [4, 6]]],
  P: [[[0, 6], [0, 0], [2.4, 0], ...arc(2.4, 1.6, 1.6, 1.6, -90, 90), [0, 3.2]]],
  R: [[[0, 6], [0, 0], [2.4, 0], ...arc(2.4, 1.6, 1.6, 1.6, -90, 90), [0, 3.2]], [[2.2, 3.2], [4, 6]]],
  " ": [],
  T: [[[0, 0], [4, 0]], [[2, 0], [2, 6]]],
  U: [[[0, 0], [0, 4], ...arc(2, 4, 2, 2, 180, 0), [4, 0]]],
  V: [[[0, 0], [2, 6], [4, 0]]],
  X: [[[0, 0], [4, 6]], [[4, 0], [0, 6]]],
  Y: [[[0, 0], [2, 2.8], [4, 0]], [[2, 2.8], [2, 6]]],
  1: [[[0, 1.2], [1.3, 0], [1.3, 6]]],
  2: [[...arc(2, 1.8, 1.9, 1.8, -170, 25), [0, 6], [4, 6]]],
  4: [[[3, 6], [3, 0], [0, 4], [4, 4]]],
  6: [[[3.4, 0], [0.5, 3], ...arc(2, 4.1, 1.9, 1.9, -150, 210)]],
};
// Seven segments, all of a nought but the middle bar.
const NOUGHT = [[[0.4, 0], [3.6, 0]], [[4, 0.4], [4, 2.6]], [[4, 3.4], [4, 5.6]], [[0.4, 6], [3.6, 6]], [[0, 3.4], [0, 5.6]], [[0, 0.4], [0, 2.6]]];
export const toSegment = (x, y, [ax, ay], [bx, by]) => {
  const [dx, dy] = [bx - ax, by - ay];
  const t = clamp(((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy || 1));
  return Math.hypot(x - ax - t * dx, y - ay - t * dy);
};
// A glyph's width (a space's is 4), and where each starts, 1.6 between them.
const widthOf = (g) => (g.length ? Math.max(...g.flat().map(([x]) => x)) : 4);
const starts = (glyphs) => glyphs.reduce((xs, g) => [...xs, xs[xs.length - 1] + widthOf(g) + 1.6], [0]);
// How far (x, y) is from glyphs set from (left, top), `size` px a unit.
const written = (glyphs, left, top, size) => {
  const xs = starts(glyphs);
  const strokes = glyphs.flatMap((g, k) => g.map((s) => s.map(([x, y]) => [left + (x + xs[k]) * size, top + y * size])));
  return (x, y) => {
    let d = Infinity;
    for (const s of strokes) for (let k = 0; k + 1 < s.length; k += 1) d = Math.min(d, toSegment(x, y, s[k], s[k + 1]));
    return d;
  };
};
export const word = (s, cx, top, size) => {
  const glyphs = [...s].map((ch) => LETTERS[ch]);
  return written(glyphs, cx - ((starts(glyphs).at(-1) - 1.6) * size) / 2, top, size);
};
export const noughts = (n, left, top, size) => written(Array(n).fill(NOUGHT), left, top, size);

// ---- Pictures --------------------------------------------------------------------

const here = (file) => fileURLToPath(new URL(file, import.meta.url));
// `at(x, y, u, v)` gives sRGB 0..1. A sign (`flip`) is written bottom row
// first: `Scene.quad`'s v runs up.
export const write = (name, w, h, at, flip = false) => {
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
export const mix = (a, b, t) => a.map((v, k) => v + (b[k] - v) * t);

// A lit plastic face: brighter over its tubes, dirt gathered at the foot.
export const face = (u, v) => (0.80 + 0.10 * Math.cos(v * Math.PI * 6)) * (1 - 0.22 * fbm(u, v, 4, 51) - 0.2 * runs(u, v, 24, 52) - 0.15 * smooth(0.8, 1, v));
export const sign = (name, w, h, ground, ink, d, weight) => write(name, w, h, (x, y, u, v) =>
  mix(ground, ink, smooth(weight + 0.8, weight - 0.8, d(x, y))).map((c) => c * face(u, v)), true);
// Neon on a dark board: a white-hot line in its colour's halo, `on` 0..1.
// `over(x, y, rgb)` draws on the board first.
export const neon = (name, w, h, colour, d, weight, { on = 1, over = (x, y, rgb) => rgb } = {}) => write(name, w, h, (x, y) => {
  const halo = on * 0.55 * Math.exp(-Math.max(0, d(x, y) - weight) / (weight * 2.6));
  const tube = smooth(weight + 0.8, weight - 0.8, d(x, y));
  return mix(over(x, y, [0.045, 0.04, 0.06]).map((b, c) => clamp(b + halo * colour[c])), colour.map((c) => 0.12 + on * (0.33 + 0.55 * c)), tube);
}, true);
