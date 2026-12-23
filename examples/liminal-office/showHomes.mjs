#!/usr/bin/env node
// The store's sign, and the one on each lawn (showHomes.fun). Procedural, node
// built-ins only; byte-identical on rerun.
//
//   node examples/liminal-office/showHomes.mjs
import { sign, word } from "./signs.mjs";

sign("homes-sign.png", 512, 128, [0.45, 0.07, 0.05], [1.0, 0.95, 0.84], word("HOMES", 256, 24, 13), 8);
sign("homes-sold.png", 128, 88, [0.55, 0.06, 0.05], [0.90, 0.88, 0.82], word("SOLD", 64, 24, 6.4), 4.4);
