import assert from "node:assert/strict";
import { test } from "node:test";
import { VISIBLE_LINE, moveLine } from "./versions-model.ts";

test("the line stays where it can be taken hold of, past where a label shows", () => {
  assert.equal(moveLine(37.5), 37.5);
  for (const [to, at] of [[-40, 2], [140, 98]]) assert.equal(moveLine(to), at);
  assert.ok(moveLine(-40) < VISIBLE_LINE);
});
