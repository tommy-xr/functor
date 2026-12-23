#!/usr/bin/env node
// The refinery's board (refinery.fun). Procedural, node built-ins only;
// byte-identical on rerun.
//
//   node examples/liminal-office/refinery.mjs
import { sign, word } from "./signs.mjs";

// Under a flare that never goes out.
const rows = [word("NO", 128, 18, 8), word("FLAMES", 128, 74, 6.5)];
sign("refinery-sign.png", 256, 128, [0.72, 0.70, 0.64], [0.50, 0.05, 0.04], (x, y) => Math.min(...rows.map((d) => d(x, y))), 5);
