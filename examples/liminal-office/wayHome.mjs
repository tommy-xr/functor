#!/usr/bin/env node
// The signs along the loop and the bus stop's timetable (wayHome.fun).
// Procedural, node built-ins only; byte-identical on rerun.
//
//   node examples/liminal-office/wayHome.mjs
import { face, mix, smooth, word, write } from "./signs.mjs";

const green = [0.03, 0.27, 0.17];
const white = [0.86, 0.88, 0.82];
for (const far of ["2", "6", "14", "26", "61", "120", "240", "610", "2000", "6000"]) {
  const [home, miles] = [word("HOME", 128, 18, 6.2), word(far.replaceAll("0", "O"), 128, 72, 6.2)];
  write(`home-${far}.png`, 256, 128, (x, y, u, v) => {
    const edge = Math.min(x, y, 256 - x, 128 - y);
    const ink = Math.max(smooth(3.9, 2.7, Math.min(home(x, y), miles(x, y))), smooth(3, 4, edge) * smooth(7, 6, edge));
    // It's its own faint light: no lamp behind you is ever on.
    return mix(green, white, ink).map((c) => 0.6 * c * face(u, v));
  }, true);
}
// One row filled in, of twelve.
const [head, time] = [word("HOME", 77, 16, 5), word("2 41", 77, 74, 3)];
write("home-bus.png", 154, 256, (x, y, u, v) => {
  const row = y > 90 && x > 12 && x < 142 ? smooth(1.2, 0.4, Math.abs(((y - 90) % 15) - 7)) * 0.35 : 0;
  const ink = Math.max(smooth(3.2, 2.2, head(x, y)), smooth(1.7, 0.9, time(x, y)), row);
  return mix([0.86, 0.9, 0.88], [0.06, 0.1, 0.16], ink).map((c) => c * face(u, v));
}, true);
