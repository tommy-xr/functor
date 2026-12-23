#!/usr/bin/env node
// The needle's board (needle.fun). Procedural, node built-ins only;
// byte-identical on rerun.
//
//   node examples/liminal-office/needle.mjs
import { sign, word } from "./signs.mjs";

// Over the way up.
const rows = [word("NOTHING", 200, 14, 6.4), word("TO SEE", 200, 66, 6.4)];
sign("needle-sign.png", 400, 112, [0.86, 0.80, 0.66], [0.30, 0.07, 0.06], (x, y) => Math.min(...rows.map((d) => d(x, y))), 5);
