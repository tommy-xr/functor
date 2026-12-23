#!/usr/bin/env node
// What's written at the airport (airport.fun). Procedural, node built-ins
// only; byte-identical on rerun.
//
//   node examples/liminal-office/airport.mjs
import { mix, sign, smooth, word, write } from "./signs.mjs";

sign("air-departures.png", 640, 80, [0.10, 0.16, 0.24], [0.96, 0.97, 1.0], word("DEPARTURES", 320, 19, 7), 4.2);
sign("air-gate.png", 256, 64, [0.93, 0.72, 0.10], [0.06, 0.05, 0.04], word("GATE 1", 128, 14, 6), 3.8);
sign("air-taxi.png", 128, 40, [0.95, 0.80, 0.30], [0.08, 0.06, 0.03], word("TAXI", 64, 8, 4), 2.6);
sign("air-home.png", 192, 64, [0.05, 0.10, 0.20], [0.85, 0.93, 1.0], word("HOME", 96, 14, 6), 3.4);
// The board: eight flights, all to one place. Seven have gone.
const [W, H, ROW, AT] = [896, 320, 34, 38];
const rows = [
  ...["11", "12", "14", "16", "21", "22", "24"].map((n) => [n, "HOME", "GONE"]), ["26", "HOME", "LAST CALL"],
].map((cells) => cells.map((text, k) => word(text, [110, 370, 680][k], 0, 3.1)));
const heads = [["FLIGHT", 110], ["TO", 370], ["STATUS", 680]].map(([t, x]) => word(t, x, 0, 1.9));
write("air-board.png", W, H, (x, y) => {
  const n = Math.floor((y - AT) / ROW);
  const inRow = y - AT - n * ROW;
  if (n < 0 || n > 7) return mix([0.03, 0.035, 0.045], [0.62, 0.66, 0.70], n < 0 ? smooth(1.9, 0.9, Math.min(...heads.map((d) => d(x, y - 14)))) : 0);
  // Each row a strip of flaps, split across the middle.
  const flap = 0.075 + 0.03 * smooth(0, 14, inRow) - 0.05 * smooth(2.2, 0.8, Math.abs(inRow - 16.5)) - 0.06 * smooth(3, 1, Math.min(inRow, ROW - inRow));
  const late = n === 7;
  const ink = smooth(3.0, 1.6, Math.min(...rows[n].map((d) => d(x, inRow - 8)))) * (Math.abs(inRow - 16.5) < 0.8 ? 0.4 : 1);
  return mix([flap, flap, flap * 1.1], late ? [1.0, 0.55, 0.10] : [0.92, 0.90, 0.80], ink);
}, true);
