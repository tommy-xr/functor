#!/usr/bin/env node
// The church's signboard and hymn board (church.fun). Procedural, node
// built-ins only; byte-identical on rerun.
//
//   node examples/liminal-office/church.mjs
import { sign, word } from "./signs.mjs";

const board = [word("COME AS", 256, 44, 12), word("YOU ARE", 256, 156, 12)];
sign("church-sign.png", 512, 280, [0.90, 0.88, 0.80], [0.06, 0.06, 0.07], (x, y) => Math.min(...board.map((d) => d(x, y))), 5.0);
const hymns = [word("HYMNS", 128, 22, 6), word("26", 128, 88, 9), word("61", 128, 168, 9), word("16", 128, 248, 9)];
sign("church-hymns.png", 256, 336, [0.10, 0.06, 0.04], [0.86, 0.80, 0.64], (x, y) => Math.min(...hymns.map((d) => d(x, y))), 3.6);
