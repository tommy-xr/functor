#!/usr/bin/env node
// What's written at the hospital (hospital.fun). Procedural, node built-ins
// only; byte-identical on rerun.
//
//   node examples/liminal-office/hospital.mjs
import { neon, sign, word } from "./signs.mjs";

sign("hos-sign.png", 640, 100, [0.07, 0.16, 0.30], [0.95, 0.97, 1.0], word("HOSPITAL", 320, 22, 9), 5.4);
sign("hos-emergency.png", 640, 60, [0.62, 0.06, 0.04], [1.0, 0.96, 0.92], word("EMERGENCY", 320, 12, 6), 3.6);
sign("hos-h.png", 128, 128, [0.05, 0.16, 0.42], [0.95, 0.97, 1.0], word("H", 64, 24, 13), 8);
sign("hos-you.png", 96, 42, [0.94, 0.92, 0.86], [0.20, 0.16, 0.30], word("YOU", 48, 9, 4), 2.2);
sign("hos-26.png", 96, 64, [0.86, 0.90, 0.88], [0.06, 0.20, 0.20], word("26", 48, 14, 6), 3.6);
sign("hos-exit.png", 144, 48, [0.03, 0.30, 0.12], [0.85, 1.0, 0.90], word("EXIT", 72, 10, 4.6), 2.8);
neon("hos-next.png", 256, 64, [1.0, 0.16, 0.08], word("NEXT 26", 128, 14, 6), 2.6);
