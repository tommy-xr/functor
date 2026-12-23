#!/usr/bin/env node
// The store's sign, its aisles', and what it sells (foodStore.fun).
// Procedural, node built-ins only; byte-identical on rerun.
//
//   node examples/liminal-office/foodStore.mjs
import { sign, word } from "./signs.mjs";

sign("food-sign.png", 512, 160, [0.04, 0.17, 0.09], [1.0, 0.97, 0.86], word("FOOD", 256, 32, 16), 10);
sign("food-aisle.png", 256, 88, [0.05, 0.20, 0.11], [0.92, 0.95, 0.88], word("FOOD", 128, 18, 8.6), 5);
sign("food-pack.png", 128, 176, [0.86, 0.86, 0.82], [0.06, 0.06, 0.07], word("FOOD", 64, 44, 5), 3.6);
