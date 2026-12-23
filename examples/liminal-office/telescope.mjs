#!/usr/bin/env node
// The telescope's board (telescope.fun). Procedural, node built-ins only;
// byte-identical on rerun.
//
//   node examples/liminal-office/telescope.mjs
import { sign, word } from "./signs.mjs";

// To whoever comes near.
const rows = [word("SILENCE", 153, 20, 7), word("LISTENING", 153, 78, 4.4)];
sign("telescope-sign.png", 306, 128, [0.70, 0.70, 0.64], [0.06, 0.08, 0.10], (x, y) => Math.min(...rows.map((d) => d(x, y))), 5);
