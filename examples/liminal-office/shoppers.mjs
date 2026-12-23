#!/usr/bin/env node
// The mall's shop names, posters and map (shoppers.fun). Procedural, node
// built-ins only; byte-identical on rerun.
//
//   node examples/liminal-office/shoppers.mjs
import { mix, neon, sign, smooth, word, write } from "./signs.mjs";

const [pink, teal, ink] = [[0.91, 0.46, 0.67], [0.33, 0.81, 0.75], [0.10, 0.06, 0.12]];
for (const name of ["SKIN", "FACES", "HANDS"]) for (const [colour, ground] of [["pink", pink], ["teal", teal]])
  sign(`mall-${name.toLowerCase()}-${colour}.png`, 512, 41, ground, ink, word(name, 256, 6, 4.9), 4);
// The floor plan, the upper level over the lower (mallLayout.fun's cells; 3 px
// a metre, north up), and a dot in every room of it.
const [W, H] = [256, 384];
const halls = [[0, 10, 26, 32], [26, 10, 56, 32], [56, 10, 76, 32], [0, 45.6, 76, 48]];
const shops = (ats) => ats.flatMap((at) => [[at - 4, 32, at + 4, 42], [at - 4, 42, at + 4, 45.6]]);
const rooms = [[218, [...halls, ...shops([5, 21, 41, 62])]], [368, [...halls, [38, 0, 44, 10], ...shops([13, 33, 49, 70])]]]
  .flatMap(([foot, plan]) => plan.map(([x0, z0, x1, z1]) => [14 + 3 * x0, foot - 3 * z1, 14 + 3 * x1, foot - 3 * z0]));
const title = word("YOU ARE HERE", W / 2, 17, 3);
write("mall-map.png", W, H, (x, y) => {
  let rgb = [0.86, 0.84, 0.76];
  if (y < 50) rgb = mix([0.10, 0.36, 0.36], [0.93, 0.90, 0.84], smooth(2.6, 1.4, title(x, y)));
  rooms.forEach(([x0, y0, x1, y1], k) => {
    if (x < x0 || x > x1 || y < y0 || y > y1) return;
    const edge = Math.min(x - x0, x1 - x, y - y0, y1 - y) < 1.2;
    rgb = edge ? [0.22, 0.22, 0.24] : [[0.93, 0.72, 0.78], [0.70, 0.86, 0.82], [0.92, 0.86, 0.66]][k % 3];
    rgb = mix(rgb, [0.80, 0.08, 0.08], smooth(3.8, 2.8, Math.hypot(x - (x0 + x1) / 2, y - (y0 + y1) / 2)));
  });
  return rgb;
}, true);
// The anchor store's name, in tubes on its door's dark.
neon("mall-you.png", 336, 120, [0.95, 0.86, 0.62], word("YOU", 168, 31, 9.7), 4.4, { over: () => [0.031, 0.031, 0.039] });
// Posters: a head with no face on it, and what it would like of you.
const poster = (name, text, ground, dark) => {
  const [w, h] = [192, 288];
  const skin = [0.88, 0.80, 0.72];
  const letters = word(text, w / 2, 246, 4.4);
  write(name, w, h, (x, y, u, v) => {
    let rgb = mix(ground, dark, smooth(0, 0.85, v));
    const dx = x - w / 2;
    // Head, neck and shoulders, lit from the left.
    const head = Math.hypot(dx / 40, (y - 92) / (y > 92 ? 56 : 48)) - 1;
    const neck = Math.max(Math.abs(dx) - 19 - 0.004 * Math.max(0, y - 150) ** 2, 120 - y) / 40;
    const chest = Math.max(Math.hypot(dx / 84, Math.max(0, 226 - y) / 52) - 1, (y - 232) / 40);
    const d = Math.min(head, neck, chest);
    const shade = 0.74 + 0.26 * smooth(46, -30, dx) - 0.22 * smooth(-0.1, 0.02, d) - 0.18 * smooth(138, 152, y) * smooth(178, 156, y);
    if (y < 232) rgb = mix(rgb, skin.map((c) => c * shade), smooth(0.02, -0.02, d));
    else rgb = mix([0.93, 0.90, 0.84], ink, smooth(3.4, 2.0, letters(x, y)));
    return rgb.map((c) => c * (0.94 + 0.06 * Math.cos(v * Math.PI * 6)));
  }, true);
};
poster("mall-smile.png", "SMILE", [0.96, 0.62, 0.70], [0.62, 0.20, 0.40]);
poster("mall-stay.png", "STAY", [0.62, 0.90, 0.86], [0.10, 0.40, 0.44]);
poster("mall-fit-in.png", "FIT IN", [0.98, 0.84, 0.54], [0.72, 0.36, 0.16]);
