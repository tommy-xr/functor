#!/usr/bin/env node
// What's written and drawn at the school (school.fun). Procedural, node
// built-ins only; byte-identical on rerun.
//
//   node examples/liminal-office/school.mjs
import { clamp, fbm, mix, sign, smooth, word, write } from "./signs.mjs";

sign("sch-sign.png", 512, 96, [0.36, 0.12, 0.10], [0.98, 0.95, 0.86], word("SCHOOL", 256, 20, 9), 5.2);
const notice = [word("TERM STARTS", 160, 30, 4.6), word("TODAY", 160, 82, 4.6)];
sign("sch-notice.png", 320, 140, [0.06, 0.07, 0.07], [0.96, 0.95, 0.90], (x, y) => Math.min(...notice.map((d) => d(x, y))), 2.6);
// Lines, set to be written out: neat at the top, less and less so.
const lines = Array.from({ length: 9 }, (_, k) => [word("DO NOT TURN ROUND", 256 + 5 * k * Math.sin(2.1 * k), 14 + 26 * k, 2.4 + 0.12 * k), 0.0022 * k * Math.sin(1.7 * k + 1)]);
write("sch-lines.png", 512, 256, (x, y, u, v) => {
  const dust = 0.035 * fbm(u, v, 3, 211) + 0.05 * smooth(0.55, 0.8, fbm(u, v * 0.5, 2, 212));
  const d = Math.min(...lines.map(([at, tip]) => at(x, y + tip * (x - 256))));
  const chalk = smooth(1.5, 0.5, d) * (0.65 + 0.5 * fbm(u, v, 40, 213));
  return mix([0.06 + dust, 0.15 + dust, 0.12 + dust], [0.90, 0.92, 0.88], clamp(chalk));
}, true);
// Six children drew the same thing. Whoever it is, they're nearer in each.
const seg = (x, y, ax, ay, bx, by) => { const [dx, dy] = [bx - ax, by - ay]; const t = clamp(((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)); return Math.hypot(x - ax - t * dx, y - ay - t * dy); };
for (let k = 0; k < 6; k += 1) {
  const shake = (x, y, s) => [x + 3 * (fbm(x / 96, y / 72, 5, 220 + 7 * k + s) - 0.5), y + 3 * (fbm(x / 96, y / 72, 5, 223 + 7 * k + s) - 0.5)];
  write(`sch-drawn-${k}.png`, 96, 72, (px, py, u, v) => {
    const [x, y] = shake(px, py, 0);
    let rgb = [0.93, 0.92, 0.86];
    const wax = 0.75 + 0.5 * fbm(u, v, 24, 240 + k);
    const lay = (d, w, c) => { rgb = mix(rgb, c, clamp(smooth(w + 0.7, w - 0.7, d) * wax)); };
    lay(Math.abs(y - 56), 3.4, [0.24, 0.56, 0.20]);
    lay(Math.hypot(x - 84, y - 9), 6, [0.96, 0.76, 0.14]);
    // The house: its walls, roof, door.
    for (const [a, b, c, e] of [[14, 32, 14, 54], [14, 54, 42, 54], [42, 54, 42, 32], [14, 32, 42, 32]]) lay(seg(x, y, a, b, c, e), 1.1, [0.16, 0.26, 0.62]);
    for (const [a, b, c, e] of [[11, 33, 28, 18], [28, 18, 45, 33]]) lay(seg(x, y, a, b, c, e), 1.3, [0.74, 0.14, 0.10]);
    lay(Math.max(Math.abs(x - 28) - 3, Math.abs(y - 48) - 6), 0.6, [0.40, 0.22, 0.10]);
    // And whoever it is: long, black, no face; the last's too near to fit.
    const s = [0.16, 0.28, 0.46, 0.76, 1.2, 1.9][k];
    const [cx, foot] = [62 + 1.5 * k - (k === 5 ? 16 : 0), 56 + 7 * s];
    const at = (dx, dy) => [cx + dx * s, foot - dy * s];
    const limb = (a, b, w) => lay(seg(x, y, ...a, ...b), Math.max(0.7, w * s), [0.05, 0.04, 0.06]);
    limb(at(-4, 0), at(0, 22), 1.6); limb(at(4, 0), at(0, 22), 1.6); limb(at(0, 22), at(0, 46), 2.6);
    limb(at(0, 44), at(-11, 18), 1.3); limb(at(0, 44), at(11, 18), 1.3);
    lay(Math.hypot(x - cx, y - (foot - 54 * s)), 6 * s, [0.05, 0.04, 0.06]);
    return rgb;
  }, true);
}
