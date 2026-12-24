// A pier into the sea at night, and a lighthouse on the end of it. The coin
// telescopes along the rail all point back at the land. The board by the gate
// counts what's been seen tonight: no ships, and you. The lamp goes round, but
// each time it stops on the pier. Beyond the tower, steps go down into the
// water, and a boat's tied up with its lantern lit.
//
// One site (kit.fun): what stands still is one model; the beam turns and the
// boat rides. lighthouse.mjs makes its signs and planks. In the park town, where
// there's no sea, its feet are under the ground.

let v = Vec3.make
let c = Color.rgb
let grey = Kit.grey
let box = Kit.box
let sides = [-1.0, 1.0]
let size: Kit.Plot = { w: 20.0, d: 100.0 }
let apron = Kit.apron

// ---- Plan ------------------------------------------------------------------------------------------------

// The yard at its foot, on the land; then the deck, over the beach and out.
let yardDeep = 14.0
let land = -36.0
let yard = Kit.graded({ w: size.w, d: yardDeep }, 4.0) |> List.map((b) => Kit.shift(0.0, 0.0, (yardDeep - size.d) / 2.0, b))
let deck = 0.6
let wide = 5.0
// The sea, as the island's is under its plot (lighthouseTests.fun); and what reaches the bottom.
let sea = -4.0
let bed = 0.0 - IslandLayout.sinkOf.pier
// What the tower stands on, and the tower: its stairs climb round a post inside `inner`.
let rock = { x: 0.0, z: 34.0, r: 6.5 }
let inner = 2.6
let storey = 3.6
let storeys = 5.0
let top = deck + storey * storeys
let round = 16.0
let at = (r: float, y: float, a: float): Vec3.t => Rounds.out(r, y, a) |> Vec3.add(v(rock.x, 0.0, rock.z))
let planks = Asset.texture("pier-planks.png")
let wood = c(0.50, 0.46, 0.40)

// ---- The pier --------------------------------------------------------------------------------------------

let end = rock.z - 5.6
let deckBox = box(0.0, deck - 0.16, (land + end) / 2.0, wide, 0.16, end - land)
let slope = Kit.ramp(v(0.0, apron, land - 2.4), v(0.0, deck, land + 0.02), wide)
let bays = List.range(8.0) |> List.map((k) => land + 4.0 + 8.0 * k)
let piles = bays |> List.concatMap((z) => sides |> List.map((s) => Parks.beam(v(s * 2.6, bed, z), v(s * 2.0, deck - 0.4, z), 0.30, 0.30)))
let railX = wide / 2.0 - 0.06
let rails = List.append(sides |> List.map((s) => Kit.railing(v(s * railX, deck, land), v(s * railX, deck, end))),
  sides |> List.map((s) => Kit.railing(v(s * wide / 2.0, apron, land - 0.2), v(s * (size.w / 2.0 - 0.1), apron, land - 0.2))))
// A lamp every twelve metres, on one side then the other.
let lampPosts = List.range(5.0) |> List.map((k) => ((if Math.mod(k, 2.0) == 0.0 then 1.0 else -1.0) * (railX - 0.16), land + 6.0 + 12.0 * k))
let lampUp = 3.3
// The telescopes, by the rail; each looks south, at the land.
let scopes = List.range(5.0) |> List.concatMap((k) => sides |> List.map((s) => (s * 1.85, land + 11.0 + 11.5 * k)))
let atScopes = (bs: List<Parks.Turned>): List<Parks.Turned> => scopes |> List.concatMap((e) => let (x, z) = e in bs |> List.map((b) => Kit.shift(x, deck, z, b)))
let gate = { x: 3.0, z: land - 2.2, h: 4.2 }
let booth = { x: 6.4, z: -42.0 }
let pierScene: Scene.t = Scene.group([
  Kit.skinned(planks, 2.0, wood, [deckBox, slope]),
  // What holds it up.
  Kit.painted(c(0.13, 0.11, 0.09), List.flatten([
    sides |> List.map((s) => box(s * 1.9, deck - 0.5, (land + end) / 2.0, 0.22, 0.34, end - land)),
    piles, bays |> List.concatMap((z) => [box(0.0, deck - 0.78, z, wide, 0.28, 0.24), Kit.bar(0.14, v(-2.2, sea + 0.4, z), v(2.05, deck - 0.8, z)), Kit.bar(0.14, v(2.2, sea + 0.4, z), v(-2.05, deck - 0.8, z))])])),
  Kit.steel(grey(0.34), rails |> List.concatMap((r) => r.bars)),
  Kit.steel(c(0.10, 0.20, 0.18), lampPosts |> List.concatMap((e) => let (x, z) = e in [box(x, deck, z, 0.10, lampUp, 0.10), box(x, deck, z, 0.24, 0.40, 0.24), box(x, deck + lampUp, z, 0.30, 0.05, 0.30)])),
  Rounds.ballOf(10.0, 6.0) |> Scene.emissive(c(1.0, 0.86, 0.60)) |> Scene.instanced(lampPosts |> List.map((e) => let (x, z) = e in Parks.instanceOf(box(x, deck + lampUp + 0.04, z, 0.42, 0.42, 0.42)))),
  // Each telescope's post, body, two eyepieces and two glasses, and the step to stand on.
  Kit.steel(c(0.16, 0.30, 0.34), atScopes([box(0.0, 0.0, 0.0, 0.34, 0.06, 0.34), box(0.0, 0.0, 0.0, 0.12, 1.10, 0.12), box(0.0, 1.10, 0.0, 0.10, 0.12, 0.30), box(0.0, 1.22, -0.04, 0.40, 0.24, 0.52)])),
  Kit.painted(grey(0.04), atScopes(sides |> List.concatMap((s) => [box(0.10 * s, 1.28, 0.27, 0.08, 0.08, 0.12), box(0.10 * s, 1.27, -0.33, 0.15, 0.15, 0.08)]))),
  Kit.steel(grey(0.5), atScopes([box(0.0, 0.0, 0.50, 0.44, 0.18, 0.30)])),
  Kit.glowing(c(1.0, 0.62, 0.20), atScopes([box(0.0, 1.31, 0.225, 0.05, 0.03, 0.01)])),
  // The gate, its sign, and a ticket booth with its shutter down.
  Kit.steel(c(0.10, 0.20, 0.18), List.append(sides |> List.map((s) => box(gate.x * s, 0.0, gate.z, 0.22, gate.h + 1.5, 0.22)), [box(0.0, gate.h - 0.1, gate.z, 2.0 * gate.x, 0.12, 0.16)])),
  Kit.painted(grey(0.04), [box(0.0, gate.h, gate.z, 2.0 * gate.x - 0.2, 1.5, 0.14)]), Kit.picture(Asset.texture("pier-sign.png"), 0.0, gate.h + 0.78, gate.z - 0.08, 5.4, 1.35),
  Kit.clad(Finishes.clapboard, c(0.52, 0.60, 0.58), [box(booth.x, 0.0, booth.z, 2.4, 2.5, 2.2)]), Kit.painted(c(0.30, 0.08, 0.07), [box(booth.x, 2.5, booth.z, 2.9, 0.16, 2.7)]),
  Kit.steel(grey(0.44), [box(booth.x, 1.0, booth.z - 1.11, 1.7, 1.1, 0.05)]), Kit.painted(c(0.24, 0.20, 0.16), [box(booth.x, 0.94, booth.z - 1.2, 1.9, 0.06, 0.3)]),
  // The tally.
  Kit.painted(c(0.24, 0.16, 0.10), [box(-4.6, 0.0, -41.0, 0.09, 1.1, 0.09), box(-6.0, 0.0, -41.0, 0.09, 1.1, 0.09), box(-5.3, 0.9, -41.0, 1.72, 1.12, 0.08)]), Kit.picture(Asset.texture("pier-tally.png"), -5.3, 1.46, -41.05, 1.6, 1.0)])

// ---- The tower -------------------------------------------------------------------------------------------

// Each storey a little narrower than the last, red and white by turns. The door's south.
let facet = 2.0 * Math.tan(Math.pi / round)
let outerAt = (k: float): float => 3.75 - 0.18 * k
let doorHead = 2.25
let bearings = Rounds.around(round)
// Some of a ring of wall `r` out, from `y0` to `y1`.
let ringOf = (bearings: List<float>, r: float, y0: float, y1: float): List<Parks.Turned> => Rounds.facing(bearings, rock.x, rock.z, (inner + r) / 2.0, y0, y1, facet * r, r - inner)
let onRock = (b: Parks.Turned): Parks.Turned => Kit.shift(rock.x, 0.0, rock.z, b)
// (The two beside the door are cut back from it, up to its head.)
let jambs = [-1.0, 1.0] |> List.map((s) =>
  Rounds.set(Math.pi + s * 2.0 * Math.pi / round, (inner + outerAt(0.0)) / 2.0, box(s * 0.13, deck - 0.02, 0.0, facet * outerAt(0.0) - 0.26, doorHead + 0.02, outerAt(0.0) - inner)) |> onRock)
let byDoor = (a: float): bool => Math.abs(a - Math.pi) < 2.0 * Math.pi / round + 0.01
// (The last stops under the gallery's floor.)
let storeyOf = (k: float): List<Parks.Turned> =>
  let (y0, y1) = (deck + storey * k, if k == storeys - 1.0 then top - 0.18 else deck + storey * (k + 1.0)) in
  if k > 0.0 then ringOf(bearings, outerAt(k), y0, y1)
  else List.flatten([jambs, ringOf(bearings |> List.filter(byDoor), outerAt(k), deck + doorHead, y1), ringOf(bearings |> List.filter((a) => not byDoor(a)), outerAt(k), deck - 0.02, y1)])
let walls = List.range(storeys) |> List.map((k) => (Math.mod(k, 2.0) == 1.0, storeyOf(k)))
// Its stairs: a storey a turn, from just past the door; the bearing they're at by height `y`.
let foot = Math.pi + 0.75
let climbed = (y: float): float => foot + 2.0 * Math.pi * (y - deck) / storey
let mid = 1.45
let spiral = (y: float): Vec3.t => at(mid, y, climbed(y))
let pieces = 16.0 * storeys
let ramps = List.range(pieces) |> List.map((k) =>
  let (y0, y1) = (deck + (top - deck) * k / pieces, deck + (top - deck) * (k + 1.0) / pieces) in
  let (a, b) = (spiral(y0), spiral(y1)) in
  // Each runs on under the next, as they're wedges to one another.
  Kit.ramp(Vec3.lerp(b, if k == 0.0 then 0.0 else -0.35, a), Vec3.lerp(b, if k == pieces - 1.0 then 1.0 else 1.35, a), 2.0 * (inner - mid)))
let stepsIn = 18.0 * storeys
// (Within a few centimetres of the slope, all along it. The lamp room's floor is the last.)
let treads = List.range(stepsIn - 1.0) |> List.map((k) =>
  let y = deck + (top - deck) * (k + 1.0) / stepsIn in
  Rounds.set(climbed(y) + Math.pi / 18.0, mid + 0.02, box(0.0, y - 0.22, 0.0, 0.94, 0.22, 2.0 * (inner - mid) + 0.04)) |> onRock)
// Up the middle, thick enough to keep you where the steps are wide; the lamp's stand; and the lamp.
let post = box(rock.x, deck, rock.z, 0.9, top - deck + 0.9, 0.9)
// (High enough that its beam goes over whoever's out on the gallery.)
let bulb = top + 2.6
let stand = box(rock.x, top + 0.9, rock.z, 0.5, bulb - top - 0.9, 0.5)
let glass = box(rock.x, bulb, rock.z, 1.2, 1.3, 1.2)
// The lamp room's floor: from the top step round to where the stairs below need the height.
let floorTurn = 1.9
let boards = 7.0
let roomFloor = List.range(boards) |> List.map((k) => Rounds.set(foot + floorTurn * (k + 0.5) / boards, mid, box(0.0, top - 0.2, 0.0, 0.98, 0.2, 2.0 * (inner - mid))) |> onRock)
let guard = Kit.railing(at(0.3, top, foot + floorTurn), at(inner, top, foot + floorTurn))
// The way out on to the gallery, off that floor; the wall's low there, all glass above.
let wayOut = bearings |> List.sortBy((a) => Math.abs(Math.mod(a - foot - 1.0 + 3.0 * Math.pi, 2.0 * Math.pi) - Math.pi)) |> List.take(1.0)
let isOut = (a: float): bool => wayOut |> List.any((w) => Math.abs(w - a) < 0.01)
let parapet = ringOf(bearings |> List.filter((a) => not isOut(a)), inner + 0.16, top, top + 0.85)
let gallery = 4.3
let ledge = ringOf(bearings, gallery, top - 0.18, top)
let ringRails = (n: float, r: float, y: float, gone: (float) => bool): List<Kit.Railing> => Rounds.around(n) |> List.filter((a) => not gone(a)) |> List.map((a) => Kit.railing(at(r, y, a - Math.pi / n), at(r, y, a + Math.pi / n)))
let topRails = ringRails(round, gallery - 0.1, top, (_) => false)
let eaves = bulb + 1.8
// Slits up the north side, where the stairs go by: at the feet of whoever's there, `y`.
let slits = List.range(storeys) |> List.map((k) => (deck + storey * (k + 0.4), outerAt(k)))
let leaf = Parks.turned(rock.x + 0.95, rock.z - outerAt(0.0) - 0.42, deck, deck + 2.2, 0.06, 0.9, 0.35)
let towerScene: Scene.t = Scene.group([
  Kit.painted(c(0.84, 0.82, 0.76), Kit.flagged(false, walls) |> List.flatten), Kit.painted(c(0.56, 0.09, 0.07), Kit.flagged(true, walls) |> List.flatten),
  Kit.concrete(grey(0.52), treads), Kit.painted(grey(0.20), [post, stand]), Kit.steel(grey(0.36), guard.bars), Kit.painted(grey(0.26), List.append(roomFloor, ledge)),
  // Brackets under the gallery, its rail, the room's wall and the bars between its panes.
  Kit.painted(grey(0.10), bearings |> List.map((a) => Parks.beam(at(outerAt(4.0) - 0.1, top - 1.0, a), at(gallery - 0.2, top - 0.2, a), 0.12, 0.16))),
  Kit.steel(grey(0.30), topRails |> List.concatMap((r) => r.bars)), Kit.painted(c(0.56, 0.09, 0.07), parapet),
  Kit.painted(grey(0.08), List.append(bearings |> List.map((a) => let (p, q) = (at(inner + 0.08, top, a + Math.pi / round), at(inner + 0.08, eaves, a + Math.pi / round)) in Kit.bar(0.06, p, q)), ringOf(bearings, inner + 0.12, eaves - 0.12, eaves))),
  Kit.covered(Rounds.turned(round, [(3.1, eaves), (3.0, eaves + 0.16), (1.5, eaves + 1.2), (0.35, eaves + 1.7), (0.35, eaves + 2.1), (0.0, eaves + 2.3)]), Kit.paintTexture, 3.0, c(0.40, 0.07, 0.06), Kit.once |> List.map((b) => Kit.shift(rock.x, 0.0, rock.z, b))),
  // The slits, the night in them.
  Kit.glowing(c(0.16, 0.11, 0.24), slits |> List.map((e) => let (y, r) = e in Rounds.set(0.0, (inner + r) / 2.0, box(0.0, y + 0.9, 0.0, 0.22, 0.8, r - inner + 0.03)) |> onRock)),
  // The door, stood open; a coat by it, still wet; and a lamp under the stairs.
  Kit.painted(c(0.10, 0.20, 0.18), [leaf]), Kit.glowing(c(1.0, 0.82, 0.54), [box(0.0, 3.1, 32.6, 0.18, 0.2, 0.18)]), Kit.painted(grey(0.06), [box(0.0, 3.3, 32.6, 0.24, 0.05, 0.24), box(0.0, 3.35, 32.6, 0.03, 0.3, 0.03)]),
  Kit.painted(c(0.62, 0.48, 0.08), [Rounds.set(Math.pi - 0.75, inner - 0.08, box(0.0, deck + 0.75, 0.0, 0.46, 0.95, 0.16)) |> onRock, Rounds.set(Math.pi - 0.75, inner - 0.11, box(0.0, deck + 1.68, 0.0, 0.26, 0.24, 0.22)) |> onRock]),
  // The lamp's glass, on its post.
  Rounds.turned(12.0, [(0.36, 0.0), (0.62, 0.35), (0.70, 0.65), (0.62, 0.95), (0.30, 1.3)]) |> Scene.emissive(c(1.0, 0.95, 0.78)) |> Scene.translate(v(rock.x, bulb, rock.z))])

// ---- What it stands on ---------------------------------------------------------------------------------------

let rimRails = ringRails(24.0, rock.r - 0.25, deck, (a) => a < 0.01 || Math.abs(a - Math.pi) < 0.3)
let down = Kit.stairs(v(0.0, sea - 0.8, rock.z + rock.r + 7.2), v(0.0, deck, rock.z + rock.r - 0.15), 1.6, 26.0)
// The boat's rope, to the steps' rail.
let mooring = Kit.bar(0.035, v(0.82, -0.55, rock.z + 8.7), v(2.0, sea + 0.40, rock.z + 8.75))
let rockScene: Scene.t = Scene.group([
  Kit.covered(Rounds.turned(24.0, [(rock.r + 1.2, bed), (rock.r, sea - 1.0), (rock.r, deck - 0.4), (rock.r + 0.15, deck - 0.35), (rock.r + 0.15, deck - 0.015)]), Kit.concreteTexture, 4.5, grey(0.42), Kit.once |> List.map((b) => Kit.shift(rock.x, 0.0, rock.z, b))),
  Kit.steel(grey(0.34), rimRails |> List.concatMap((r) => r.bars)), Kit.painted(c(0.52, 0.44, 0.28), [mooring]), Kit.concrete(grey(0.46), down.treads), Kit.steel(grey(0.30), List.append(down.stringers, down.rails |> List.concatMap((r) => r.bars)))])
let rockSolids = Rounds.standing(rock.x, rock.z, rock.r, deck) |> List.map((b) => { b with y: (deck + bed) / 2.0, h: deck - bed })

// ---- What moves -------------------------------------------------------------------------------------------------

// The lamp's bearing: it stops on the pier, then goes all the way round and stops again.
let watch = { stop: 3.5, turn: 12.0 }
let lampAt = (tts: float): float => Math.pi + 2.0 * Math.pi * Math.smoothstep(watch.stop, watch.stop + watch.turn, Math.mod(tts, watch.stop + watch.turn))
// Its beam, along +z: open rings, wider and fainter the farther out.
let tube = (r0: float, r1: float, z0: float, z1: float): Scene.t =>
  let n = 12.0 in
  let ring = (r: float, z: float): List<Vec3.t> => Rounds.ring(n, (x, y) => v(2.0 * r * x, 2.0 * r * y, z)) in
  // (`Mesh` is z up.)
  Mesh.fromPolygons(Bytes.fromF32le(List.append(ring(r1, z1), ring(r0, z0)) |> List.concatMap((p) => [Vec3.x(p), 0.0 - Vec3.z(p), Vec3.y(p)])), List.range(n) |> List.map((k) => let j = Math.mod(k + 1.0, n) in [k, j, n + j, n + k])) |> Mesh.toScene
let reach = 96.0
let lengths = 4.0
let beamR = (z: float): float => Math.lerp(3.4, (z - 0.6) / reach, 0.5)
let droop = 1.5
let beam: Scene.t = Scene.group(List.range(lengths) |> List.concatMap((k) =>
  let (a, b) = (k / lengths, (k + 1.0) / lengths) in
  let fade = Math.pow(1.0 - (a + b) / 2.0, 1.6) in
  // (One inside another: brightest down the middle.)
  [1.0, 0.72, 0.44] |> List.map((s) => let (z0, z1) = (0.6 + reach * a, 0.6 + reach * b) in tube(s * beamR(z0), s * beamR(z1), z0, z1) |> Scene.additive(c(0.066 * fade, 0.063 * fade, 0.05 * fade)))))
let lens = v(rock.x, bulb + 0.65, rock.z)
// A rowing boat, its bow to the north, a lantern on a pole at its stern.
let berth = { x: 2.3, z: rock.z + rock.r + 3.6 }
let boat: Model.t = Model.fromScene(Scene.group([
  Kit.skinned(planks, 2.0, c(0.34, 0.42, 0.44), [box(0.0, -0.12, -0.05, 1.12, 0.08, 2.74), box(0.0, -0.12, 1.58, 0.56, 0.08, 0.6), box(0.0, -0.10, -1.45, 1.24, 0.52, 0.07), ..sides |> List.concatMap((s) => [
    box(0.58 * s, -0.12, -0.3, 0.06, 0.56, 2.36), Parks.beam(v(0.58 * s, 0.16, 0.85), v(0.04 * s, 0.24, 2.05), 0.06, 0.56)])]),
  Kit.painted(c(0.30, 0.22, 0.14), [box(0.0, 0.20, -0.6, 1.14, 0.05, 0.28), box(0.0, 0.20, 0.5, 1.14, 0.05, 0.28), Parks.beam(v(0.30, 0.30, -1.3), v(0.20, 0.32, 1.1), 0.06, 0.05), Parks.beam(v(-0.28, 0.30, -1.2), v(-0.22, 0.32, 1.2), 0.06, 0.05)]),
  Kit.painted(grey(0.06), [box(0.0, -0.1, -1.38, 0.05, 1.3, 0.05), box(0.0, 1.18, -1.38, 0.22, 0.04, 0.22), box(0.0, 1.46, -1.38, 0.20, 0.06, 0.20)]), Kit.glowing(c(1.0, 0.70, 0.30), [box(0.0, 1.22, -1.38, 0.16, 0.24, 0.16)])]))
let riding = (tts: float): float => sea + 0.10 + 0.05 * Math.sin(0.9 * tts)
let moving = (tts: float): Scene.t => Scene.group([
  beam |> Scene.rotateX(Angle.degrees(droop)) |> Scene.rotateY(Angle.radians(lampAt(tts))) |> Scene.translate(lens),
  Scene.modelOf(boat) |> Scene.rotateZ(Angle.radians(0.03 * Math.sin(0.7 * tts))) |> Scene.rotateY(Angle.radians(0.12 + 0.04 * Math.sin(0.4 * tts))) |> Scene.translate(v(berth.x, riding(tts), berth.z))])

// ---- The site ------------------------------------------------------------------------------------------------------

let still: Model.t = Model.fromScene(Scene.group([pierScene, towerScene, rockScene]))
let marks: Scene.t = Kit.clad(Finishes.asphalt, grey(0.36), yard)
let solids: List<Parks.Turned> = List.flatten([yard, [deckBox, slope], rails |> List.map((r) => r.solid), rockSolids, rimRails |> List.map((r) => r.solid), [down.ramp], down.rails |> List.map((r) => r.solid),
  walls |> List.concatMap((e) => let (_, bs) = e in bs), ramps, [post, glass, leaf, guard.solid], piles, roomFloor, parapet, ledge, topRails |> List.map((r) => r.solid),
  lampPosts |> List.map((e) => let (x, z) = e in box(x, deck, z, 0.24, lampUp, 0.24)), atScopes([box(0.0, 0.0, 0.0, 0.42, 1.48, 0.60)]),
  sides |> List.map((s) => box(gate.x * s, 0.0, gate.z, 0.22, gate.h, 0.22)), [box(booth.x, 0.0, booth.z, 2.4, 2.5, 2.2), box(-5.3, 0.0, -41.0, 1.72, 2.0, 0.12)]])
// The first is under its roof: island.mjs keeps it off the grass.
let indoors = 1.0
let lights: List<Kit.Lamp> = [
  { x: 0.0, y: 3.2, z: 32.6, r: 1.0, g: 0.86, b: 0.62, intensity: 1.0, range: 5.5 },
  { x: 0.0, y: 4.0, z: -30.0, r: 1.0, g: 0.84, b: 0.58, intensity: 1.4, range: 17.0 },
  { x: 0.0, y: 4.0, z: -6.0, r: 1.0, g: 0.84, b: 0.58, intensity: 1.4, range: 17.0 },
  { x: 0.0, y: 4.0, z: 18.0, r: 1.0, g: 0.84, b: 0.58, intensity: 1.4, range: 17.0 },
]
// How squarely the lamp's on someone at `eye`, 0 to 1; and what that throws on what's round them.
let caught = (tts: float, eye: Vec3.t): float =>
  let off = Math.mod(lampAt(tts) - Math.atan2(Vec3.x(eye) - rock.x, Vec3.z(eye) - rock.z) + 5.0 * Math.pi, 2.0 * Math.pi) - Math.pi in
  1.0 - Math.smoothstep(0.03, 0.22, Math.abs(off))
let live = (tts: float, eye: Vec3.t): List<Kit.Lamp> =>
  let (dx, dz) = (rock.x - Vec3.x(eye), rock.z - Vec3.z(eye)) in
  let out = Math.hypot(dx, dz) in
  // On the stairs, a lamp a little above you, up the middle; at the top, the lamp itself.
  // Outside, that; and round the back, the boat's lantern. Each fades as you go through the door.
  let up = Vec3.y(eye) > top in
  let (within, without) = if up then (1.0, 0.0) else (1.0 - Math.smoothstep(inner, outerAt(0.0), out), Math.smoothstep(outerAt(0.0), outerAt(0.0) + 2.0, out)) in
  [{ x: rock.x, y: Math.min(Vec3.y(lens), Vec3.y(eye) + 1.4), z: rock.z, r: 1.0, g: 0.86, b: 0.62, intensity: 0.8 * within, range: 7.0 },
    { x: berth.x, y: sea + 1.6, z: berth.z - 1.4, r: 1.0, g: 0.72, b: 0.36, intensity: 1.6 * without * Math.clamp(0.0, 1.0, 0.0 - dz / 3.0), range: 11.0 },
    { x: Vec3.x(eye) + 5.0 * dx / out, y: Vec3.y(eye) + 3.5, z: Vec3.z(eye) + 5.0 * dz / out, r: 1.0, g: 0.96, b: 0.82, intensity: 2.4 * without * caught(tts, eye), range: 16.0 }] |> List.filter((l) => l.intensity > 0.0)
let kind: Kit.Kind = { size: size, still: still, marks: marks, moving: moving, solids: solids, lights: lights, live: live, view: (-1.2, -48.6, 0.03, 0.14) }
