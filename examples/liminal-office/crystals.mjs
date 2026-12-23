// The skin of crystals.fun's crystals, `crystal.png`: one side of a shaft, its
// root at the bottom row, unlit. Light comes up from the root through cloudy
// green, past the planes it has cracked along, and its edges catch it.
//
//   node examples/liminal-office/crystals.mjs   # checked in; to regenerate
import { clamp, fbm, mix, smooth, write } from "./signs.mjs";
import { hash } from "./noise.mjs";

const [W, H] = [256, 512];
const [dark, deep, green, hot] = [[0.01, 0.05, 0.05], [0.02, 0.2, 0.12], [0.2, 0.68, 0.16], [0.9, 1.0, 0.5]];
// Planes across a side: where on it, how steep, how bright.
const planes = Array.from({ length: 11 }, (_, k) => ({ at: 0.05 + 0.88 * hash(k, 1, 77), tilt: 0.5 * (hash(k, 2, 77) - 0.5), from: hash(k, 3, 77), wide: 0.25 + 0.5 * hash(k, 4, 77), k: 0.3 + 0.7 * hash(k, 5, 77) }));
write("crystal.png", W, H, (x, y, u, v) => {
  const up = 1 - v;
  const cloud = fbm(u, v, 4, 5) - 0.5;
  // Streaks along it, as it grew.
  const grain = fbm(u, v * 0.12, 24, 9) - 0.5;
  let light = 1.02 * Math.exp(-3.1 * up) + 0.16 * smooth(1, 0.4, up) + 0.55 * cloud * smooth(0, 0.25, up) + 0.22 * grain;
  for (const p of planes) {
    const d = up - p.at - p.tilt * (u - 0.5);
    const across = Math.abs(((u - p.from + 1.5) % 1) - 0.5);
    const on = smooth(p.wide / 2, p.wide / 2 - 0.12, across);
    // Bright along the crack, a sheen fading off above it.
    light += p.k * on * (0.34 * smooth(0.006, 0, Math.abs(d)) + (d > 0 ? 0.16 * smooth(0.09, 0, d) : 0));
  }
  const edge = Math.min(u, 1 - u);
  light += 0.42 * smooth(0.035, 0.0, edge) * (0.6 + 0.8 * fbm(u, v, 10, 21));
  const t = clamp(light);
  const c = t < 0.18 ? mix(dark, deep, t / 0.18) : t < 0.55 ? mix(deep, green, (t - 0.18) / 0.37) : mix(green, hot, (t - 0.55) / 0.45);
  // The night's violet on what's dark and high up.
  return mix(c, [0.3, 0.22, 0.44], 0.3 * smooth(0.3, 1, up) * (1 - t));
});
