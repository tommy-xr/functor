import { test } from "node:test";
import assert from "node:assert/strict";
import { spotName, toSpot, type Picked } from "./pointing.ts";

const FILES = ["game.fun", "world/hills.fun"];
const site = (file: string, line: number, def: string) => ({ file, line, in: def });
type Found = NonNullable<NonNullable<Picked["source"]>["hit"]>;
const found = (over: Partial<Found> = {}): Found => ({
  shape: "cylinder",
  distance: 10,
  position: [1, 2, 3],
  layer: null,
  source: site("game.fun", 24, "whiteShapes"),
  stack: [site("game.fun", 50, "draw")],
  ...over,
});
const seen = (distance: number): Picked["hit"] => ({ position: [1, 2, 3.01], normal: [0, 1, 0], distance });
const spot = (hit: Picked["hit"], drawn: Found | null) => toSpot({ frame: 7, hit, source: { hit: drawn } }, FILES);

test("a spot is where the picture shows it, and names its code", () => {
  const at = spot(seen(10), found())!;
  assert.deepEqual(at, {
    position: [1, 2, 3.01],
    normal: [0, 1, 0],
    frame: 7,
    code: { shape: "cylinder", within: "whiteShapes", file: "game.fun", line: 24 },
  });
  assert.equal(spotName(at), "Cylinder in whiteShapes");
});

test("what writes no depth is pointed at itself, not what is behind it", () => {
  const sprite = found({ shape: "square", distance: 0, position: [4, 5, 0], layer: 0, source: site("hills.fun", 3, "hill") });
  for (const hit of [null, seen(10)]) {
    const at = spot(hit, sprite)!;
    assert.deepEqual([at.position, at.normal, at.layer, at.code?.file], [[4, 5, 0], null, 0, "world/hills.fun"]);
  }
  assert.deepEqual(spot(seen(20), found())!.position, [1, 2, 3], "glass before a wall");
});

test("a shape the engine draws is the project's call for it", () => {
  const at = spot(seen(10), found({ source: site("PartMR.fun", 90, "body") }))!;
  assert.deepEqual([at.code?.file, at.code?.line], ["game.fun", 50]);
});

test("no code, still a spot; nothing at all, none", () => {
  const at = spot(seen(10), null)!;
  assert.equal(at.code, undefined);
  assert.equal(spotName(at), null);
  assert.equal(spot(null, null), null);
});
