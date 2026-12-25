import { test } from "node:test";
import assert from "node:assert/strict";
import { lineNow, spotName, toSpot, type Picked } from "./pointing.ts";

const FILES = ["game.fun", "hills.fun"];
const site = (path: string, line: number, def: string) => ({ path, line, in: def });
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
const sprite = (shape: string) => found({ shape, distance: 0, position: [4, 5, 0], layer: 0, source: site("hills.fun", 3, "hill") });
const seen = (distance: number): Picked["hit"] => ({ position: [1, 2, 3.01], normal: [0, 1, 0], distance });
const spot = (hit: Picked["hit"], ...drawn: Found[]) => toSpot({ frame: 7, hit, source: { hit: drawn[0] ?? null, behind: drawn.slice(1) } }, FILES);

test("a spot is what the picture shows there, and names its code", () => {
  const at = spot(seen(10), found())!;
  assert.deepEqual(at, {
    position: [1, 2, 3],
    normal: [0, 1, 0],
    frame: 7,
    code: { shape: "cylinder", within: "whiteShapes", file: "game.fun", line: 24 },
  });
  assert.equal(spotName(at), "Cylinder in whiteShapes");
});

test("what writes no depth is pointed at itself, not what is behind it", () => {
  for (const hit of [null, seen(10), seen(0.04)]) {
    const at = spot(hit, sprite("square"), found())!;
    assert.deepEqual([at.position, at.normal, at.layer, at.code?.file], [[4, 5, 0], null, 0, "hills.fun"]);
  }
  const glass = spot(seen(10.1), found())!;
  assert.deepEqual([glass.position, glass.normal], [[1, 2, 3], null], "glass before a wall");
});

test("a picture over the scene, clear in places, leaves the scene to point at", () => {
  const under = spot(seen(10), sprite("image"), sprite("text"), found())!;
  assert.deepEqual([under.layer, under.code?.shape], [undefined, "cylinder"]);
  assert.equal(spot(null, sprite("image"))!.code?.shape, "image", "all there is");
  // Hidden by something else, or the only code found.
  for (const at of [spot(seen(6), sprite("image"), found())!, spot(seen(6), sprite("image"))!]) {
    assert.deepEqual([at.position, at.code], [[1, 2, 3.01], undefined]);
  }
  // The runtime allows terrain more, drawn coarser far away.
  assert.equal(spot(seen(9), found({ shape: "terrain" }))!.code?.shape, "terrain");
});

test("a shape the engine draws is the project's call for it", () => {
  const at = spot(seen(10), found({ source: site("<prelude>/PartMR.fun", 90, "body") }))!;
  assert.deepEqual([at.code?.file, at.code?.line], ["game.fun", 50]);
  // Not the file of the same name in another folder.
  assert.equal(spot(seen(10), found({ source: site("src/game.fun", 24, "f"), stack: [] }))!.code, undefined);
});

test("no code, still a spot; nothing at all, none", () => {
  const at = spot(seen(10))!;
  assert.equal(at.code, undefined);
  assert.equal(spotName(at), null);
  assert.equal(spot(null), null);
});

test("a line edited away is found by its definition", () => {
  const text = "let sky = 1.0\n\nlet hill = (x) =>\n  let y = x in\n  Sprite.square(y)\n\nmodule Server {\n  let step = (m) =>\n    m\n  let last = 2.0\n}\n";
  assert.equal(lineNow(text, 5, "hill"), 5);
  assert.equal(lineNow(text, 1, "hill"), 3);
  assert.equal(lineNow(text, 9, "hill"), 3);
  assert.equal(lineNow(text, 9, "Server.step"), 9);
  assert.equal(lineNow(text, 10, "Server.step"), 8);
  assert.equal(lineNow(text, 5, "gone"), null);
  // The same name in two modules, and a sibling file's.
  const roles = "module Client {\n  let draw = 1.0\n}\nmodule Server {\n  let draw = 2.0\n}\n";
  assert.equal(lineNow(roles, 2, "Server.draw"), 5);
  assert.equal(lineNow(roles, 5, "Client.draw"), 2);
  assert.equal(lineNow(roles, 5, "draw"), null);
  assert.equal(lineNow(text, 1, "Utils.hill"), 3);
  assert.equal(lineNow("let a = () =>\n  let hill = 1.0 in\n  hill\nlet hill = 2.0\n", 9, "hill"), 4);
});
