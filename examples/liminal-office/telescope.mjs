#!/usr/bin/env node
// The telescope's textures (telescope.fun): its dish's face, and its board. Procedural, node built-ins only;
// byte-identical on rerun.
//
//   node examples/liminal-office/telescope.mjs
import { clamp, fbm, mix, runs, sign, smooth, word, write } from "./signs.mjs";

// White paint gone grey in patches, mould in the worst, and streaks run down it.
write("telescope-dish.png", 256, 256, (x, y, u, v) => {
  const k = 0.52 + 0.48 * fbm(u, v, 4, 71) + 0.10 * (fbm(u, v, 24, 72) - 0.5);
  const grime = clamp(smooth(0.52, 0.74, fbm(u, v, 3, 73)) * (0.4 + 0.6 * fbm(u, v, 16, 74)) + 0.5 * runs(u, v, 18, 75) * smooth(0.35, 0.6, fbm(u, v, 4, 76)));
  return mix([k, k, k * 0.97], [0.22, 0.21, 0.17], 0.55 * grime);
});

// To whoever comes near.
const rows = [word("SILENCE", 153, 20, 7), word("LISTENING", 153, 78, 5)];
sign("telescope-sign.png", 306, 128, [0.70, 0.70, 0.64], [0.06, 0.08, 0.10], (x, y) => Math.min(...rows.map((d) => d(x, y))), 5);
