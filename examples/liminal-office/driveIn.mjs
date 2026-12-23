#!/usr/bin/env node
// The drive-in's textures (driveIn.fun): its blank screen, and its signs.
// Procedural, node built-ins only; byte-identical on rerun.
//
//   node examples/liminal-office/driveIn.mjs
import { hash } from "./noise.mjs";
import { clamp, face, fbm, mix, runs, smooth, word, write } from "./signs.mjs";

// The screen, lit by nothing in particular: 14 × 7 sheets, a few aged apart
// from the rest, one gone; streaks from the top; dimmer to its corners.
write("drive-screen.png", 512, 256, (x, y, u, v) => {
  const [i, j] = [Math.floor(u * 14), Math.floor(v * 7)];
  const sheet = i === 9 && j === 4 ? 0.62 : 1 - 0.10 * hash(i, j, 91) ** 4;
  const seam = Math.min((u * 14) % 1, 1 - ((u * 14) % 1)) * 36 < 0.7 || Math.min((v * 7) % 1, 1 - ((v * 7) % 1)) * 36 < 0.7 ? 0.95 : 1;
  const k = 0.95 * sheet * seam * (1 - 0.35 * runs(u, v, 60, 92)) * (1 - 0.07 * fbm(u, v, 4, 93)) * (1 - 0.45 * ((u - 0.5) ** 2 + (v - 0.5) ** 2));
  return [k * 0.93, k * 0.97, k];
}, true);

// Neon on a dark board: a white-hot line in its colour's halo.
const neon = (name, w, h, colour, d, weight) => write(name, w, h, (x, y) => {
  const halo = 0.55 * Math.exp(-Math.max(0, d(x, y) - weight) / (weight * 2.6));
  const tube = smooth(weight + 0.8, weight - 0.8, d(x, y));
  return mix([0.045, 0.04, 0.06].map((b, c) => clamp(b + halo * colour[c])), colour.map((c) => 0.45 + 0.55 * c), tube);
}, true);
neon("drive-starlite.png", 512, 128, [1, 0.25, 0.55], word("STARLITE", 256, 30, 11), 3.4);
neon("drive-snacks.png", 256, 64, [1, 0.62, 0.22], word("SNACKS", 128, 16, 5.4), 2);

// The marquee, one letter short.
{
  const rows = ["TONIGHT", "TONIGHT", "TON GHT"].map((s, k) => word(s, 128, 12 + 34 * k, 3.9));
  write("drive-marquee.png", 256, 112, (x, y, u, v) => {
    const ink = smooth(2.4, 1.2, Math.min(...rows.map((d) => d(x, y))));
    const rail = [9, 43, 77].some((r) => Math.abs(y - r) < 0.8 || Math.abs(y - r - 29) < 0.8) ? 0.8 : 1;
    return mix([0.94 * rail, 0.90 * rail, 0.78 * rail], [0.06, 0.05, 0.07], ink).map((c) => c * face(u, v));
  }, true);
}
