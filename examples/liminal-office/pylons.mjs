#!/usr/bin/env node
// The plate on every pylon (pylons.fun). Procedural, node built-ins only;
// byte-identical on rerun.
//
//   node examples/liminal-office/pylons.mjs
import { sign, word } from "./signs.mjs";

// They are all the first.
sign("pylon-plate.png", 128, 96, [0.72, 0.55, 0.08], [0.03, 0.03, 0.03], word("NO 1", 64, 30, 6), 4.2);
