#!/usr/bin/env node
// The door works' sign (doorWorks.fun). Procedural, node built-ins only;
// byte-identical on rerun.
//
//   node examples/liminal-office/doorWorks.mjs
import { sign, word } from "./signs.mjs";

sign("doors-sign.png", 512, 128, [0.06, 0.13, 0.11], [1.0, 0.90, 0.66], word("DOORS", 256, 24, 13), 8);
