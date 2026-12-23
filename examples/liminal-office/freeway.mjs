#!/usr/bin/env node
// The freeway's sign (freeway.fun). Procedural, node built-ins only;
// byte-identical on rerun.
//
//   node examples/liminal-office/freeway.mjs
import { face, mix, smooth, word, write } from "./signs.mjs";

// Three ways home, none of them near.
const rows = [["HOME", "2"], ["HOME", "14"], ["HOME", "141"]].flatMap(([to, far], k) =>
  [word(to, 118, 34 + 70 * k, 7.5), word(far, 410, 34 + 70 * k, 7.5)]);
write("freeway-sign.png", 512, 256, (x, y, u, v) => {
  const ink = smooth(4.6, 3.2, Math.min(...rows.map((d) => d(x, y))));
  const edge = Math.min(x, y, 512 - x, 256 - y);
  const line = smooth(5, 6, edge) * smooth(11, 10, edge);
  return mix([0.03, 0.27, 0.17], [0.86, 0.88, 0.82], Math.max(ink, line)).map((c) => c * face(u, v));
}, true);
