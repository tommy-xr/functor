#!/usr/bin/env node
// The boot print that goes up walls (fittings.fun). Procedural, node built-ins
// only; byte-identical on rerun.
//
//   node examples/liminal-office/fittings.mjs
import { clamp, fbm, mix, smooth, write } from "./signs.mjs";

// A muddy sole, a right one, its toe at the top, on white: bars across it, a gap
// before the heel, and the mud thin in patches.
write("fit-boot.png", 48, 112, (x, y, u, v) => {
  const lean = 0.05 * Math.cos(3 * v);
  const half = v < 0.62 ? 0.40 * Math.sqrt(clamp(1 - ((v - 0.34) / 0.33) ** 2 * (v < 0.34 ? 1 : 0.35))) : 0.31 * Math.sqrt(clamp(1 - ((v - 0.80) / 0.19) ** 4));
  const edge = smooth(0.0, 0.05, half - Math.abs(u - 0.5 - lean));
  const gap = v > 0.62 && v < 0.66 ? 0 : 1;
  const bars = 0.45 + 0.55 * smooth(-0.35, 0.25, Math.sin(v * 62 + 2.2 * Math.abs(u - 0.5)));
  const mud = edge * gap * bars * (0.45 + 0.55 * smooth(0.36, 0.56, fbm(u, v * 2.3, 6, 611)));
  return mix([1, 1, 1], [0.30, 0.22, 0.15], mud);
}, true);
