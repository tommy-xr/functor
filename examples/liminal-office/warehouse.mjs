#!/usr/bin/env node
// The removals warehouse's sign, the stencils on its crates, and the shape cut
// in the last one's padding (warehouse.fun). The stencils and the shape are
// multiplied in: white leaves what's under them. Procedural, node built-ins
// only; byte-identical on rerun.
//
//   node examples/liminal-office/warehouse.mjs
import { fbm, sign, smooth, word, write, toSegment } from "./signs.mjs";

sign("ware-sign.png", 640, 112, [0.10, 0.13, 0.17], [0.92, 0.86, 0.66], word("REMOVALS", 320, 22, 11), 7);
for (const [k, name] of ["KITCHEN", "NURSERY", "ATTIC", "HALL", "YOU"].entries()) {
  const letters = word(name, 128, 18, name.length > 5 ? 5.2 : 6.4);
  write(`ware-${name.toLowerCase()}.png`, 256, 80, (x, y, u, v) => {
    // Sprayed through a stencil: bridges across the strokes, thin in places.
    const ink = smooth(5.4, 3.6, letters(x, y)) * (0.62 + 0.38 * smooth(0.36, 0.56, fbm(u, v * 0.31, 14, 301 + k)));
    return [0.10, 0.09, 0.10].map((c) => 1 - ink * (1 - c));
  }, true);
}
// Somebody's outline, standing: a head, shoulders, arms at the sides.
const blob = (x, y, cx, cy, rx, ry) => Math.hypot((x - cx) / rx, (y - cy) / ry) - 1;
const limb = (x, y, ax, ay, bx, by, r) => toSegment(x, y, [ax, ay], [bx, by]) / r - 1;
write("ware-form.png", 160, 400, (x0, y) => {
  const x = Math.abs(x0 - 80);
  const d = Math.min(blob(x, y, 0, 52, 21, 28), limb(x, y, 0, 78, 0, 100, 11), limb(x, y, 24, 112, 0, 118, 17), limb(x, y, 14, 125, 9, 205, 24),
    limb(x, y, 41, 116, 47, 214, 10), limb(x, y, 14, 210, 13, 368, 15));
  const deep = smooth(0.05, -0.12, d);
  return [0.14, 0.10, 0.10].map((c) => (1 - deep * (1 - c)) * (1 - 0.35 * smooth(0.5, 0, d) * (1 - deep)));
}, true);
