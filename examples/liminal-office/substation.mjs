#!/usr/bin/env node
// The substation's textures (substation.fun): its warning, its gravel, and the
// storm's face (storm.fun). Procedural, node built-ins only; byte-identical on rerun.
//
//   node examples/liminal-office/substation.mjs
import { hash } from "./noise.mjs";
import { clamp, face, fbm, mix, smooth, word, write } from "./signs.mjs";

// Red over white, weathered.
const [danger, keep] = [word("DANGER", 128, 18, 6), word("KEEP OUT", 128, 100, 5)];
write("substation-danger.png", 256, 170, (x, y, u, v) => {
  const red = y < 74;
  const d = red ? danger(x, y) : keep(x, y);
  const ink = smooth(5, 3.6, d);
  const edge = Math.min(x, y, 255 - x, 169 - y) < 4 ? 0.3 : 1;
  return mix(red ? [0.52, 0.06, 0.05] : [0.62, 0.61, 0.56], red ? [0.70, 0.68, 0.62] : [0.05, 0.05, 0.06], ink).map((k) => k * face(u, v) * edge);
}, true);
// Gravel: every pixel the colour of the stone nearest it, dark between two.
const STONES = 26;
write("substation-gravel.png", 256, 256, (x, y, u, v) => {
  const [cx, cy] = [Math.floor(u * STONES), Math.floor(v * STONES)];
  let [near, next, tone] = [9, 9, 0];
  for (let j = -1; j <= 1; j += 1) for (let i = -1; i <= 1; i += 1) {
    const [kx, ky] = [(cx + i + STONES) % STONES, (cy + j + STONES) % STONES];
    const d = Math.hypot(cx + i + hash(kx, ky, 94) - u * STONES, cy + j + hash(kx, ky, 95) - v * STONES);
    if (d < near) [next, near, tone] = [near, d, hash(kx, ky, 96)]; else next = Math.min(next, d);
  }
  const k = (0.42 + 0.44 * tone) * (0.45 + 0.55 * smooth(0.02, 0.28, next - near)) * (0.82 + 0.3 * fbm(u, v, 3, 97));
  return [k, k * 0.98, k * 0.94];
});
// Cloud, nearly black, and what shows through where it tears.
write("storm-cloud.png", 512, 256, (x, y, u, v) => {
  const tear = (cells, seed) => 1 - Math.abs(2 * fbm(u, v, cells, seed) - 1);
  const thin = clamp(smooth(0.90, 1.0, tear(4, 91)) + 0.7 * smooth(0.93, 1.0, tear(9, 92)));
  const haze = smooth(0.35, 0.75, fbm(u, v, 5, 93));
  return mix(mix([0.03, 0.02, 0.07], [0.20, 0.10, 0.38], haze), [0.92, 0.82, 1.0], thin);
});
