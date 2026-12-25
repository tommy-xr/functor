# `examples/liminal-office`

Two floors of an empty office block, by night or day: carpeted corridors under
drop ceilings and fluorescent panels, open empty offices (103 and 203 have
windows), a sodium-lit stairwell between the floors, a neon entrance on an
empty apron. `B` turns it into a block of four turned copies around a
crossroads; `G` into grids of 4, 16 and 64; `H` into four towers of 8 to 16
floors, climbed by a dog-leg stair; `C` stands a multiplex cinema on its
parking lot; `P` a two-level mall round a skylit court, and its parking lot;
`U` a suburb of twelve houses; `R` the block with a park and a plaza; `I`
puts the block on a 2 km island. Desktop; Quest is configured (120 Hz, foveation off) but not yet
checked on a headset. Not the web: baked files load with `File.bytes`.

```sh
functor -d examples/liminal-office run native
functor -d examples/liminal-office run native --emulate-xr   # arrows drive the right thumbstick
functor -d examples/liminal-office run vr
functor -d examples/liminal-office test     # layout, stairs, cells, partition, provenance, island; no GPU
npm run test:liminal-office                 # routes, stairs, wall push, hours, cells, island, goldens
npm run test:liminal-mall                   # the mall: lot to gallery, shop to service exit, draws, goldens
npm run test:liminal-house                  # the suburb: porch → stair → bedroom window, the loop road
npm run test:liminal-park                   # the parks: gate → fountain → playground → monolith, draws, the island plaza
npm run test:liminal-debris                 # a blast, a broken window's draft, and both twice for the same poses
```

| Input | Action |
| --- | --- |
| mouse (click to capture) | look |
| `W` `A` `S` `D` / arrows | walk, strafe / turn |
| `1` `2` `3` `4` | jump to the entrance, corridor, office, window view |
| `5` `6` `7` `8` | stair foot (looking up), landing (looking down), upstairs corridor, upstairs window |
| `9` `0` | the block: up the street; office 103's window in the copy turned 180° |
| `T` | next hour |
| `N` | midnight ⇄ noon |
| `B` | the office alone ⇄ the block (views 1–8 then jump within the nearest copy) |
| `G` | the next grid: 4, 16, 64 copies (views 9 and 0 stay in it) |
| `H` | the office alone ⇄ the towers (views 1–0 become the towers', below) |
| `C` | the office alone ⇄ the cinema, from its parking lot (views 1–0 become the cinema's, below) |
| `P` | the office alone ⇄ the mall (views 1–0 become the mall's, below) |
| `K` | at most 4 → 1 → 2 interiors at once |
| `O` | overlook: the eye 20 m up, looking down over the roofs (no interiors draw; a view jump ends it) |
| `I` | the flat ground ⇄ the island (with the block; `G` and `H` leave it) |
| `V` | the island's next biome: grass, snow, desert, crystal |
| `L` | flashlight on / off |
| `F` (on release) | break the window nearest the eye (within 12 m): its pane and collider go, a draft blows litter in |
| `E` (on release) | a blast 3 m ahead (short of a wall), at the feet: scatters the debris within 4.5 m |
| `U` | the suburb, from its road (`U` again: back to the office); views 1–8 jump within the nearest house, 9 the road, 0 the magenta stair |
| `R` | the block with a park and a plaza, at the park's gate (`R` again: back to the office); views 1–0 in them (`Parks.views`) |
| `J` | before the next roadside site (the gas station, the drive-in, the motel, the freeway, the refinery, the telescope, the needle, the pyramid, the memorial, the substation, the house tower, the show homes, the door works, the data center, the power plant, the food store, the play place, the airport, the poolrooms, the hospital, the school, the hotel, the pier, the warehouse, on the island the small buildings, the two staircases, the spring, the cave, the church and the shed that goes on, then the power line): the island's when on it, or the park town's; in the crystal biome, a grove first |
| VR on foot | your body follows your head, and stops at walls (`walker.fun`) |
| VR left thumbstick | walk, strafe |
| VR right thumbstick | turn, walk |
| VR `X` / `Y` | next hour / midnight ⇄ noon |
| VR `B` | the office alone ⇄ the block |
| VR `A` | the flat ground ⇄ the island |
| VR right trigger | flashlight on / off, held in the right hand |

## One layout, four consumers

The office is one `Layout` (`layout.fun`'s building kit), the plain data in
`officeLayout.fun`: the footprint, storey and level count, rooms (rects
between wall centre lines, on a level), doors on shared walls, the stair
flight, windows in outside walls, ceiling panels, signs and lamps, and the
street side's window bands and lamps. `building.fun` derives the interior
from a layout, `portals.fun` its cells and `exterior.fun` its street side;
`archetypes.fun` derives each archetype once, at load, and every copy draws
those values:

- **Mesh**: one `Model.staticData` of every cell's faces in cell order: a
  room's inner surfaces, panels, signs and lamps, its half of each door and
  window reveal (split at the wall's centre line; a window's outer half is the
  west yard's), and its share of the stairs, so each face lies in its cell.
- **Bake**: that whole mesh, both floors, is the `night` and `day` bake jobs,
  so light and occlusion cross between rooms and floors. The bake keeps
  triangle order and numbers vertices by first use, and no two faces share a
  vertex, so each cell's vertices are one contiguous run. At load the baked
  mesh is cut into one `Model.static` per cell: a slice of every vertex array
  (UV2 byte for byte) and the cell's triangles rebased onto it. `functor
  test` checks the cut loses and repeats nothing.
- **Cells** (`portals.fun`, not hashed into the bake): one per room, and a
  collar of four street strips around the footprint, 35 m deep (a ring isn't
  convex: the south and north strips run the full width, corners included;
  the apron and the west yard are the south and west strips). Portals on
  doors, on the windows (onto the west strip, so the street sees in), at the
  collar's corners, and at the stair opening: a horizontal portal where the
  stairwell's foot meets its head, the upper floor less the landing. Each
  cell's model is `Scene.inCells` it.
- **Street side** (`exterior.fun`): the window bands, canopy, apron and
  posts are one `Scene.instanced` cube, one draw; the facade's outer half
  and the roof are one per finish (below). The roof sits
  at the top storey's slab; the facade rising 0.9 m past it is the parapet.
  Each band is a hole through the facade with a dark panel 8 cm back in it,
  not a box a few cm in front of it, which z-fought at a distance. The near
  plane is 0.1 m for the same reason (depth precision goes as 1/near). The
  roof has no collider: nothing reaches it.
- **Collision**: `Physics.fixed` boxes along every wall (a storey high, so the
  plenum leaves no gap), a trimesh of the floors and landing. Walls are boxes
  because trimesh faces only block from the front: an inward-facing facade
  would let the capsule walk in from outside. The street (a ground box, the
  lamp posts) sits 3 cm lower. The player is a `Physics.character`.

**Facade kit** (`finishes.fun`, `facade.fun`). Each archetype's walls take a
finish: a tileable texture box-mapped by world position
(`Scene.litWorldTexture`), so texels stay square on boxes of any size and
every box in a finish is one instanced draw, tinted per box. The office
uses precast panels, the towers a curtain wall with spandrel bands, the
cinema stucco over a tiled base, and every main roof a membrane.
`facades.mjs` paints the textures (`facade-*.png`, at most 256²,
the asphalt 512², one trilinear tap). The trim is boxes: a cornice cap, corner and intermediate
piers, string courses and spandrels, the towers' fins, mullions in the
dark bands, a frame round the entrance and a fascia under the canopy, and
rooftop plant: air handlers, vents and dishes placed by noise per archetype,
a stair head house, and a tower's water tank and mast. It stands clear of
every opening (`tests.fun`). Plain trim rides the lit draw, so a street side
draws once plus once per finish it uses (five for the office with its
streetscape, six for the cinema and the mall). Shells keep all of it but the mullions, at the same
per-finish cost for the whole town. Nothing here is baked.

**Streetscape kit** (`streetscape.fun`, `roads.fun`). Every building
stands in a sidewalk ring: paving slabs (a `paving` finish) inside a curb
15 cm over the road, cut back to the road at the entrance and at a kerb
ramp per corner (a tactile pad), where the towns' crosswalks land; the
road gets dashed centre lines. The ground, the suburb's road and the lots
are worn asphalt (hairline cracks, some tarred over), lawns are turf, and
trees and hedges a leaf finish: a tree is a core box with six smaller ones
pushed out round it by its seed, so the crowns along a building or in a park differ. Along the walk:
street trees in grates, hedges
clear of every door and window, planters, benches, bins, bollards, bike
racks, a payphone, a vending machine whose front glows at night, a tenant
directory, suite plaques, pole signs, chain-link, guardrails, and parking
lots (`Streetscape.lotOf`: bays, wheel stops, planted islands, pole
footings, an abandoned cart): the office's side lot and the cinema's, with
a fenced vacant lot beside it. Signs and window dressing are quads of one
atlas (`street-atlas.png`, painted with its 5 × 7 font by
`streetscape.mjs`): the office's bands and the towers' bays show blinds at
random heights, vertical blinds, a taped sheet or FOR LEASE by day, and by
night stay dark but for a few late offices (the office's shells light the
same bands). Placement is fixed per archetype; boxes ride the street
side's draws, the decals one static model (two draws), the road paint one
draw per town (the suburb's frontage three). What you'd bump into has a collider, kept off the e2e's
walks (`functor test` checks); the sidewalk has none, so the feet sink
13 cm into it.

**Parks kit** (`parks.fun`). A park plot, 44 × 36 m: a lawn inside clipped
hedges, curving concrete paths (paving segments along Bézier curves, each run
into the next) from a gate on two sides to a ring round a fountain (still
opaque water in an octagonal rim, or a dry basin with leaves), and on to an
open pavilion and an empty playground (a slide, two still swings and a
climbing frame on rubber mulch); benches facing nothing in particular, park
lamps, bins, a few trees, two signs. A plaza, 30 × 26 m: paving with a border,
a larger fountain whose eight jets and plume are thin unlit boxes stepped by
the clock (six steps a second, a twelve-step cycle), lit teal from over its
water by night; benches round it facing out, trees, planters, lamps. And the
monolith: a dark slab on a sunk plinth, a faint seam of light at its foot,
no label, as streetscape Props so any street side can stand one (it stands
on a park's lawn). Each placement is built once in its own space and turned
and moved as a whole; it draws once per material (a lit instanced cube,
the paving, foliage and turf finishes, the globes, its signs; a plaza's jets), and only near the
player do its solid pieces (benches, bins, posts, hedges, rims, the
playground, the pavilion's posts and rails, the monolith) become colliders.
Paths and paving have none. `functor test` keeps every walk clear and every
piece inside its plot. `R` stands the block with a park west of it and a
plaza at the end of the street south of it, on the block's ground.

**Furniture kit** (`furniture.fun`, `debris.fun`). A few rooms per
building are furnished; most stay empty. A layout's `furniture` lists
pieces (desks, swivel and stacking chairs, a stack of chairs, couches, low
tables, filing cabinets, a reception counter, shelving, a water cooler,
plants, a bed, benches, a kiosk), each a room, a spot, the side it faces
and a `mess` from 0 to 1. Pieces are chunky boxes baked with their room,
so they take its light, occlusion and contact shadows and draw in its
model (one more group: a swatch atlas each archetype paints its own way).
The mess turns and pushes a piece off its spot, tips a chair, pulls out a
drawer, drops a cushion, books or a cooler's bottle, kills a plant; which,
by the noise at the spot, so every copy of an archetype matches. Each
piece is a collider box, kept clear of its room's doors and the e2e's
walks (`functor test`). The office: a waiting area and reception counter
in the lobby, a pod of desks in 102, worse in 202. A tower: its lobby and
each typical floor's south office. The house: the living room and bedroom
2. The mall: a shut kiosk and benches in the lower east hall. The cinema:
a couch and bench in the lobby. Small things (papers, binders, mugs,
cartons, a fallen chair) are strewn unbaked in the furnished rooms, at
most 6 a room, each copy its own: one instanced unlit cube per active
copy, each box tinted to the light the bake gives its spot. Each is a
debris candidate (a tag and a body's box).

**Dynamic debris.** A copy's debris stays in that cube, with no bodies,
until something disturbs it: `E`'s blast reaching its footprint, or `F`
breaking one of its windows. Then, while the copy has colliders, each piece
is a `Physics.dynamic` body (mass and damping by kind: paper drifts, a
carton or a fallen chair barely moves), declared where it was strewn. A
piece more than 2 cm from its rest is loose: it leaves the cube and draws
at its body's pose. The model holds the bodies as plain data
(`model.debris`), read back only while something moves, so `/state` shows
each loose piece's pose and whether it sleeps. A broken window's pane and
collider go (real windows are solid until broken); a `Physics.forceVolume`
blows in through the opening, nearly floating paper, and six pieces of
litter (papers, leaves, a takeaway carton) start just outside it. A copy
that loses its colliders (walking away, in a grid or a shell town) drops
its bodies: its debris is back where it was strewn when it returns, and its
broken windows stay broken (the shells' too).
Untouched, a building costs nothing: every dynamic body is declared every
frame (they can't be memoised), about 10 µs each on the desktop.

## The stairwell

Stair B is one room on each level over the same rect. A straight flight of 18
risers (0.183 m) and 0.3 m treads, 31° and 1.35 m clear, rises east along the
south wall to a landing at the east end; its door opens onto the upstairs
turn. A stepped concrete parapet, a metre above each tread, closes the flight
off from the stair opening. Under the visible steps, the character walks a
smooth ramp through their nosings (a trimesh facing up), so it never hops
step to step. The parapets and the solid under the landing are boxes. Four
sodium lamps, bake only, light it amber.

## Lighting

The panels and lamps exist only in the bake jobs: fixture lights submitted
to the frame would take the 8 forward-light slots. The frame's lights (moon
or sun, ambient, the lobby's spill onto the apron, two street lamps) light the
street and facade; all are `Light.baked`, so the lightmapped interior ignores
them. Nothing casts shadows (a shadow pass draws every hidden room), and there
is no glass (translucent subtrees bypass culling). Panels, signs and lamp
lenses are `unlit` groups.

## The block

`block.fun` places the office as an archetype: built once in its own space,
then drawn as four copies at 0/90/180/270° about a crossroads, 24 m streets
between them, every entrance and window facing a street. Each copy is the
same scene value (the same per-cell `Model.static`s and lightmaps) under its
own translation and yaw, so the GPU holds one office. Per copy:

- **Interior**: drawn only within 30 m of the footprint, kept to 34 m so the
  edge doesn't flicker. `Scene.cells` draws everything when the eye is in no
  cell, so the collar reaches 35 m: the radius plus a metre for the eyes.
  `functor test` checks the collar holds every point of that region, corners
  included; the model's `uncovered` counts ticks where an active copy's cells
  missed the eye (the e2e checks it stays 0).
- **Colliders**: its archetype's walls, floors, ramp and lamp posts as fixed bodies under
  the copy's own tags, each copy one `Physics.memo`.
- **Scene**: one `Scene.memo` per copy, rebuilt when the hour or its
  activation changes.
- **Lights**: every copy has a lobby spill and two street lamps; the frame
  takes the six nearest the eye, which is what fits the 8 forward-light slots
  beside the sun and ambient.

In the block, interiors pop in and out at the radius, through doors and
windows still in view: the linear fade only starts at 35 m (night) or 70 m
(day). Under it lies a ground mist (`Fog.height`): by night thickest at
the street, thinning by e every 3.3 m up, so roofs and towers stand out of it; by day a
haze. It fades into a sky that darkens from the horizon to the zenith
(`Frame.withSkyGradient`). The fog is the whole frame's, so the mist clears to
the haze over the last 6 m to a building, or it would fill the rooms. Upstairs
or on a roof it stays, thinned by the height (`Hours.outInMist`). On ground
below the street, like the shore, it lies on that ground (`Hours.mistBase`).
Each town's `reach` (`hours.fun`'s `Reach`, by night and by day) is where its
fog ends and its far plane: 140 m for the office, the block and the grids.

The one overcast day bake holds at every yaw (it has no sun).

## The grids

`G` repeats the block, a 24 m street apart, to 4, 16 and 64 copies. Copy
ids nest (the first 4 of every grid are the block, the first 16 of 64 the
grid of 16), so an id names the same building, memo key and tags in every
town. What scales with the eye's surroundings, not with the town:

- **Index**: each copy is filed under the 53 m tile holding its footprint's
  middle; `Block.near` reads only the tiles around the eye. Activation,
  colliders, the nearest copy and the lights all query it.
- **Activation**: at most `K` interiors (4 by default; `K` applies in the
  block too, where a capped copy shows its street side). A copy qualifies
  within 30 m, or 34 m if it was on. Over `K`, the eye's own building wins,
  then copies already on (nearest first), then the rest (nearest first). A
  copy that is on is never swapped for a nearer one: within 34 m the eye is
  in its collar and may be looking in through its door or a window, which
  only the renderer's portal walk knows. It goes off past 34 m, or when the
  eye walks into another building and all `K` are taken.
- **Shells**: inactive copies are four `Scene.instanced` cubes for the whole
  town, plus one per finish: massing up to the roof and parapet in the
  archetype's finish, the roof in membrane, the facade kit's trim, canopy,
  apron, window bands (10 cm proud) and lamp posts lit; neon, lamp shades, and the entrance and
  the layout's windows glowing (the lit rooms' colour by night, neutral
  glass by day). An active copy draws its real
  street side and interior instead. Each copy's instances are built once at
  load; a change of the active set only gathers them (and re-uploads them),
  and a change of hour recolours the templates.
- **Colliders**: copies within 12 m of the player (to 16 m once on). A view
  jump makes its target solid before the teleport lands. The office alone
  and the block keep every copy solid.
- **Lights**: the six nearest the eye, from copies within 60 m (the office
  alone and the block still consider every copy).

## The island

`island.mjs` generates a 2 km island: `island.png`, a 16-bit heightmap of
2049² samples a metre apart (2ⁿ + 1, so every terrain LOD vertex lands on a
sample), and `islandLayout.fun`, the constants the game places it with. A
seabed, a beach, and inland a warped low-frequency mask that blends smooth
plains, rolling hills (gradient-noise fBm) and rocky mountains (ridged
multifractal) up to about 220 m. The town sits on calm plains; a ridge
300–450 m to its north rises inside the day fog, so the street sees a peak.
Trees keep to gentle ground below a 110 m treeline (the grade limit already
keeps them under about 55 m). The block's pad is one flat u16 level (the
four copies, the streets and a 6 m apron), with a 16 m smoothstep ramp
around it. Out to 30 m past the pad, the ground stays within 3 m above it,
so the collars (0–8 m over the street) hold the eye through the activation
radius; `functor test` checks it from the layout's recorded range.

```sh
node examples/liminal-office/island.mjs   # rewrites island.png, islandLayout.fun and every map, byte-identical on rerun
node examples/liminal-office/island.mjs --preset alpine   # A/B: rolling (low hills, ~85 m), mixed (default), alpine (~280 m)
node examples/liminal-office/island.mjs --biome snow      # only that biome's maps, to tune its palette
```

Only the default (`mixed`) is checked in, and the e2e's spots stand on it:
rerun without `--preset` before committing. A run takes about 30 s.

`I` swaps the flat ground for `Scene.terrain` and `Physics.heightfield`,
translated so the pad lands where the ground was: the block stands on it
unchanged. A box under the pad holds the walker while the heightmap decodes.
The terrain draws after the buildings (early-Z rejects it behind them) and
the sea plane after the terrain. The fog ends at the far plane, 500 m by day
and 200 m at night, so the renderer skips terrain past it. No grass, no
shadows. The island's Quest budget is 90 Hz with foveation off; not yet
measured on a headset (`config` still requests 120 Hz).

### Colormaps and biomes

The terrain is unlit: `Terrain.colormap` cross-fades a baked day map and
night map by the hour (`1 − daylight`), with four tiled ground materials
near the eye (`Terrain.materials`, gone by 80 m), weighted by a splat map. The
`Terrain.layered` bands show only until the maps stream in. `island.mjs`
paints the maps from what it already computes per sample, 1024² over the
2 km (2 m a texel, one texel per odd sample):

- **Albedo**, from the biome's palette: meadow (broad lusher and drier
  patches, finer mottling), drier on the hills, gravel on moderate slopes,
  scree above the treeline, rock on steep faces, snow from the snow line,
  wet and dry sand at the beach. Dirt rings the pad and follows tracks out
  to the town groves and the south beach; the pad itself is road.
- **Splat**, painted with the albedo: the biome's own ground (meadow, hills,
  lawns), dirt (gravel, scree, tracks, round the pad), rock (steep faces) and
  the town's asphalt (the pad). The plaza has none, nor do snow caps and
  beaches unless the biome's own ground is snow or sand: they show the bare
  colormap.
- **Day**: albedo × (ambient + sun · N·L) × horizon occlusion (8
  directions to ~350 m) × a soft blob under every tree and rock. The sun is
  60° up, so slopes facing away still read under the flashlight.
- **Night**: the same under the moon, plus the street lights: exterior.fun's
  lobby spill and sodium lamps on every copy, with the engine's falloff
  `(1 − d²/r²)²`. `islandLayout.fun` lists them; `functor test` checks them
  against game.fun's lights.

`islandLayout.fun` also records the sun, moon and ambient the maps were
baked with; on the island `Hours.islandOutdoorAt` lights the props and
buildings with those, so they match the ground.

| biome | palette | own ground |
| --- | --- | --- |
| grass (default) | dry meadow, dirt, sand, grey rock and scree, snow on the crest | meadow grass |
| snow | snow, with rock on slopes and dark shingle at the beach | stomped snow |
| desert | cracked hardpan on the flats, rippled sand on the hills, warm gravel and red rock | rippled sand |
| crystal | ash and black rock, glowing in veins and round everything that grows there | rock |

Each pair is 1024² RGB: 0.6–0.7 MB for day, 0.4 MB for night as PNG; the
splat map is RGBA in 16 steps a channel, 0.15 MB.
`island-normal.png` (0.6 MB) is shared. On the GPU a map is 5.3 MiB with
mips, so a biome is 10.7 MiB for its pair, plus its splat map and layers,
plus 4 MiB for the normal map (no mips). 2048² would quarter a texel to 1 m² for 4× the memory (42.7 MiB
for a pair); at 2 m the materials already carry the near ground, so
it isn't worth it yet.

The materials add brightness only, so the colormap keeps its hue. The
asphalt is the streets' own (`facade-asphalt.png`). The others are CC0,
downscaled to 512² (the engine wants a terrain's layers one size):
`detail-grass.jpg` is Poly Haven's
[forrest_ground_01](https://polyhaven.com/a/forrest_ground_01) by Rob Tuytel;
`detail-snow.jpg` is ambientCG's
[Snow006](https://ambientcg.com/view?id=Snow006); `detail-sand.jpg` is
ambientCG's [Ground098](https://ambientcg.com/view?id=Ground098);
`detail-dirt.jpg` is ambientCG's
[Ground067](https://ambientcg.com/view?id=Ground067) and `detail-rock.jpg` its
[Rock032](https://ambientcg.com/view?id=Rock032).

### The flashlight

`L` (or the right trigger in VR) toggles a `Light.spot` held below the eye
(in VR, in the right hand). It is the frame's third light, ahead of the
point lights, so it is the colormap terrain's flashlight
(`Terrain.normalMap` with `island-normal.png`); the nearest-lights selector
gives it one of the six point-light slots. The lamps stay point lights for
the buildings and props.

### Rocks and trees

`island.mjs` also places a few props from the seed, stands them on its own
ground and writes them into `islandLayout.fun`: 112 firs in 16 groves (three
near the town) and 38 rocks of 90 boxes. None stands within 90 m of the
pad's edge (the band and its blend), no tree on the beach, nothing on steep
ground. The generator fails unless the caps hold: at most 10 trees within
40 m of any point, 150 trees and 100 rock boxes in all.

`Island.regroup` splits them from the eye, and again once it moves 4 m (so a
tier changes up to 4 m late): firs within 40 m draw as a three-plane card,
the rest within the fog as a two-plane card, and rocks within 150 m. A rock
is two or three lit cubes turned every way and a third buried. Each tier is one `Scene.instanced` node, so
at most five draws, drawn after the buildings and before the terrain. No
shadows. Trunks and rocks within 15 m of the eye get colliders.

The fir cards are night-terrain's (`impostor-fir-{a,b}-{near,far}.glb`, baked
by its `generate-impostors.mjs` from Poly Haven's CC0 [Fir Sapling
Medium](https://polyhaven.com/a/fir_sapling_medium) by Rob Tuytel and Rico
Cilliers). The copies are byte-identical, so git stores each once. Their
silhouettes are cut in geometry, not with `discard`. night-terrain stands its
fetched trunk-and-branch meshes inside the near card. This example keeps to
checked-in files, so the near card stands alone and looks blocky within a
few metres.

### What grows in the crystal biome

There `crystals.fun` draws the same places (`Island.regroup`'s tiers) with
glowing crystals. A grove of seven is a car they came up through, a dump of
drums, two dead firs and three stands of crystal, by the tree's id; rocks are
clusters of shards. Each kind is one `Model.fromScene`, drawn instanced, with a
fir's or rock's collider sized to it. The crystals are unlit, skinned with
`crystal.png` (`crystals.mjs` paints it: `node crystals.mjs`); `island.mjs` paints their light
into the ground (the palette's `glow`), a little by day and all of it at night, and
two green point lights at each near car and dump do the rest. Out
of town, sparks hang round the eye: three layers, one instanced draw each, built
once a tile and only moved each frame.

### Parks

`island.mjs` places a plaza 50 m off the pad and two parks farther out (one
with the monolith, one with a dry fountain), after the props, so they don't
move: each where the ground under it varies by at most 15 cm (the plaza) or
25 cm, 8 m clear of the tracks (so of the e2e's walk), trees and rocks, its
gate turned to the town. It records each park's highest ground under it and
how far every upright box sinks to reach the lowest; no sample of the
heightmap changes. Paths and paving have no collider, so the feet sink up to
that far into them. It paints the parks' lawns (`lawn` in each biome: snowed
over, watered in the desert) and the plaza's ground into the albedo, and the
parks' lamps into the night map; outside them the maps are unchanged.

### Roadside sites

Each is a `Kit.Kind` (`kit.fun`): one merged model, what blends or moves apart
from it, its solids, lights and view. `roadside.fun` lists where they stand.

`gasStation.fun` builds a lit canopy over four pumps, a shut shop, a price
sign and a turning diamond (`gem.fun`, a power-up), once in its own space. Everything that stands still
merges into one model (`Model.fromScene`), a draw per texture; the stains, the
glass and the diamond draw apart. `driveIn.fun` is a blank, lit screen and four
rows of parked cars (`cars.fun`) facing it, with a marquee and a snack bar by the way in.
`motel.fun` is one room twenty times, on two floors: every door is number 6,
three stand open, and the picture over each bed is of the motel. Stairs lead to
the gallery; the pool is locked. `freeway.fun` is an unfinished deck on piers
that comes from nowhere and stops in mid-air, its closure still blinking. Its
scaffold's stairs climb to it, 8 m up. `refinery.fun` is a maze of pipes under
a rack, a catwalk along it, and columns lit by a flare. The flare's light
flickers, so it is a site's one `live` lamp: `island.mjs` paints its steady part.
`telescope.fun` hangs a giant dish face down over a kerbed pit of light, with a
stand to look in from.
`needle.fun` is a tower with a restaurant still turning at the top, and a lift
still running up its side; its neon is a `live` lamp too, though it holds still,
since it hangs too far over the lamps on the ground to be among the nearest.
`pyramid.fun` has a door too tall for anyone, and an office corridor behind it.
`memorial.fun` is a war memorial whose statue has gone but for its boots, with a
bigger diamond where it stood.
`substation.fun` is a switchyard short of one transformer. A storm (`storm.fun`, the
danger) hangs over its plinth, charges for nine seconds and strikes the masts.
`houseTower.fun` stacks five of the island's own houses, with a sixth upside down over
them. A fire escape climbs to a deck between, 38 m up, over the fog.
`showHomes.fun` is a superstore that sells them: five round an indoor street, each
with its lawn and a SOLD sign, under an office's ceiling, and one that is only studs.
`doorWorks.fun` makes front doors: they hang from two lines that never stop, go in
bare and come out painted, and one more door at the end of the hall has a step and a light.
`dataCenter.fun` is aisles of cabinets; in the middle one, more and more are bedroom
doors, until it is a hallway, with a cabinet sitting up in bed at the end.
`powerPlant.fun` is a reactor hall turned swimming bath: what lights the pool is its fuel.
Beyond the lane ropes and loungers a sofa is drawn up to the controls, its set showing the pool.
`foodStore.fun` sells FOOD. Its shelves, packets and queue of trolleys all grow
as you walk in, to nearly three times their size, up to a fridge you can stand in.
`playPlace.fun` is HAPPY, a burger place. One of its playroom's tubes is your
size: it climbs out onto the roof, to a birthday party with a chair pulled out.
A slide goes back down to the ball pit.
`airport.fun` has one gate, on the north shore. Everyone's shoes and cases are still in line
for it, up the bridge to a plane whose belts are all done up round nobody, but for
one. You leave by the stairs under its tail. The board's flights all go HOME, and
all but one have gone.
`poolrooms.fun` is a white box alone in a field, the one site no road goes to. Inside
it's noon. A stair climbs out of the water into the sky, and comes out on the roof, at
night, among loungers drawn up round the daylight. At the bottom of the deep end a door is
open on a dry bedroom. Wet footprints go from there as far as the stairs out, and don't come back.
`hospital.fun` is staffed and empty. The waiting room's board has got to 26, and there
are lines on the floor to follow. Green goes to room 26: its bed is turned down, twelve
visitors' chairs are drawn up to it, and the monitor is already beating. Yellow goes to
the nursery, where one cot is your size, and red to the theatre, whose gallery is full. The
way out under it has been bricked up.
`school.fun` is ready for term. A hopscotch chalked from the kerb doesn't stop at
the door. In the classroom every chair has its back to the board, and the infants' room
gets smaller towards the far end. In the hall they're set out for the photograph, all but
one, and that's where the hopscotch ends.
`hotel.fun` has your room ready. The lift can't shut for a case in its doors, so it's the
stairs, and every landing is the fourth floor: the same corridor, with the housekeeper's
trolley nearer each time. The fourth time, one door is open.
`lighthouse.fun` is a pier out from the shore, with a lighthouse on its end. The coin
telescopes along the rail all face the land, and the board at the gate counts tonight's
sightings: no ships, and you. You can climb to the lamp. It goes round, but each time it
stops on the pier. In the park town, where there's no sea, its feet are in the ground.
`warehouse.fun` is a removals firm's. One bay is stacked with crates and containers, a
crate swinging on the crane: somebody's whole house, its rooms stencilled on the crates.
A fall of them shuts the aisle, so the way on is round; from the catwalks you look down on
both bays. The other is empty but for the last crate, stood open under a lamp. Its lid says YOU, and its
padding is cut to fit.

`fittings.fun` is what's on the walls of the hospital, the school, the hotel, the
warehouse, the airport, the poolrooms, the motel, the food store, the play place,
the door works, the power plant, the data center and (`mallFittings.fun`) the
mall: outlets, switches, panels, conduit, grilles, ducts. It also has two things
that shouldn't be there, used sparingly: boot prints that go up a wall and over
the ceiling, and gashes. In the hotel the prints have come further along the
ceiling each time you get to four; in the mall they stop over the seat kept for
you; in the door works they go up beside the doors to the lit one at the top. In
the poolrooms a lamp stands lit in the water, its plug lying on the deck. The food
store's sockets grow with its shelves. `fittings.mjs` makes the print.

`roomFittings.fun` puts them in the offices, houses and towers, from their
layouts: a socket or more to each clear length of wall, a switch inside a room's
door, vents and smoke alarms overhead, and conduit up from the offices' stairwell
lamps. They aren't baked. Each room's are one model with a lightmap of its own, a texel a
fitting, holding the light the room's lamps leave there (in the
cinema, an even one), so the flashlight finds them as it does the walls. Upstairs, 207 was put together the other way up: its
sockets are by the ceiling and its vent is in the floor. Between the
towers' lifts the buttons only go down, on every floor. The cinema's are placed by hand; in
auditorium 3 boot prints go up to the screen, and on up it.

`pylons.fun` is no site but a line: pylons, wires and the light that runs down
them, always into a park's monolith. `island.mjs` marches the island's from the
shore; three more cross the ground west of the park town.

One of each site stands by the park town, and `island.mjs` places one of each
after the parks, and paints their lights into the night map. The gas station
goes by the parks' rules; no ground is flat enough for the others, so only
their fronts are level and the rest is retained. Their lights burn at any hour, but
light what is round them only at night. Rebuild their textures (and hand-drawn
lettering) with:

```sh
node examples/liminal-office/gasStation.mjs
node examples/liminal-office/driveIn.mjs
node examples/liminal-office/motel.mjs
node examples/liminal-office/freeway.mjs
node examples/liminal-office/refinery.mjs
node examples/liminal-office/telescope.mjs
node examples/liminal-office/needle.mjs
node examples/liminal-office/pyramid.mjs
node examples/liminal-office/substation.mjs
node examples/liminal-office/showHomes.mjs
node examples/liminal-office/doorWorks.mjs
node examples/liminal-office/dataCenter.mjs
node examples/liminal-office/powerPlant.mjs
node examples/liminal-office/foodStore.mjs
node examples/liminal-office/playPlace.mjs
node examples/liminal-office/airport.mjs
node examples/liminal-office/poolrooms.mjs
node examples/liminal-office/hospital.mjs
node examples/liminal-office/school.mjs
node examples/liminal-office/hotel.mjs
node examples/liminal-office/lighthouse.mjs
node examples/liminal-office/warehouse.mjs
node examples/liminal-office/church.mjs
node examples/liminal-office/fittings.mjs
node examples/liminal-office/pylons.mjs
```

### The roads

A two-lane loop, 4 km round, leaves the town's east side, goes by the gas
station, the motel, the freeway and the pyramid, round the island and in again
from the west. Every site and park has its own way to it, and so has a close
with six driveways and no houses. `islandRoads.mjs` lays them after everything
else is placed: each the cheapest way over the ground (steep costs most)
to a road already there, smoothed, its height eased, and the ground levelled to it.
`island.mjs` fails if that moves the ground under a site, tree or rock, or a road
is over 12% steep; it paints their asphalt into the maps and writes their points
into `islandLayout.fun`. `LOOP` there is the loop's stops. `highways.fun` draws
the asphalt and the lines, a stretch at a time, within 90 m: the maps' paint
takes no light but the flashlight's.

`wayHome.fun` stands lamps along the loop, one every 36 m. Only the three ahead of
you are lit, and only going round from the town's east side; turn back and it's
dark. That's worked out from where you are, so nothing is kept. Ten signs give
the distance HOME, farther each time, a bus stop has one bus on its timetable, and
on one stretch the centre line wanders off the road. Rebuild their textures with
`node examples/liminal-office/wayHome.mjs`.

### The small buildings

Eighteen are scattered round the loop, off its verge or out in the fields:
storage units, one with its door up on somebody's bedroom; phone booths, the
receiver off the hook; a garage with its car's lights on and no house; photo
booths with shoes under the curtain; sheds with a chair facing the wall; pump
houses, chained, lit inside. `outbuildings.fun` builds one model of each kind
(as `kit.fun`'s sites are), `outbuildings.mjs` paints what's written on them, and
`island.mjs` places them last (`SMALLS`), so nothing else moves. `J` goes by them
after the roadside sites.

### The two staircases

`staircases.fun` stands two in the wild that go nowhere. One is out of somebody's
hall, carpeted, in among the firs: its lamp is lit, there's a light on in the
cupboard under it, and a pair of slippers on the landing faces the drop. The
other is concrete, four flights and 12.6 m up off an open hill, to a doormat, a
doorbell and a porch light. You can climb both, and walk off the end.
`island.mjs` places them after the small buildings (`STAIRS`), each climbing the way
the land falls. `J` goes to them after the small buildings.

### Geology

`geology.fun` is what the ground itself has done, or somebody has done with it. A
blue spring, lit from underneath, has laid its banks down in steps inside a ring of
hoodoos; it has a swimming pool's ladder, and there's a towel by it, folded. A cave
bends out of sight and ends at a front door, its light on, seven papers beside the
mat; the mailbox is out by the way in, its flag up. And 22 lots of boulders
stand in the open, most big enough to get behind. Most lie as they fell. Some are stacked,
set out by size, or laid across two others, and two are as tall as you.

The terrain can't be cut, so the spring stands on it, its floor under half a metre
down, and only its colour is deep: 26 rings, pale to nearly black, with the
poolrooms' ripples sliding over them. You can walk up to its lip, and all the way in
to the door. `island.mjs` places them last (`FORMATIONS`, `BOULDERS`), on level open
ground. `J` goes to the spring and the cave after the staircases.

### The church

`church.fun` is a small white country church, upside down and alone on the island:
the roof ploughed into the ground, the red front door, its steps and its mat overhead,
roots and earth still on the foundation. It is built the right way up and turned over
(`over`, `turnOver`). Everything round it is the right way up (the path, a lit
signboard, the graves), but for one headstone, the one with flowers. Plank steps go up
to the vent in the back gable; inside you walk on the vaulted ceiling, the lamps
standing up on their chains, the pews and altar overhead and the candles burning
downwards. One pew is on the floor, facing the altar. `island.mjs` places it last of
all but the shed that goes on (`CHURCHES`), and `J` goes to it after the cave.

### The shed that goes on

`longShed.fun` is a garden shed like the four others, by itself, its door ajar and a light
on. Walk round it: it's a shed. Inside it is forty metres long: boards and a potting
shelf as far as it ought to go, then paper and carpet under the same rafters, a pair of
boots outside every door, and at the end the shed's back wall, its tools on their hooks.

The inside is another space (`Frame.withPortal`) in the same coordinates, and the
doorway joins the two. `game.fun` keeps `indoors`, changing it on the step the eye passes
the opening (`isIn`). The island's ground would come up through the hall's floor, so the
hall's bodies stand 200 m up (`aloft`), and the player's body is up there with them while
indoors; `playerAt` takes that off again for everything else. On your own feet in a headset
it works the same.

### The sky

Pyramids hang upside down over the island (`sky.fun`): eight over the town,
34 m or more above the ground, and 18 mostly larger ones over the rest of
the land. `island.mjs` places them last, each clear of the highest ground
under it, so nothing else moves. Each turns and bobs on its own clock, a pure
function of `tts`. They are a backdrop: no colliders.

They share one mesh (stone and its unlit light, under 5,000 triangles): two
draws for each that shows. Those past the fog aren't drawn.

## The house

A second archetype, in the same kit: `houseLayout.fun`, 10 × 12 m, two
storeys of 2.85 m. Downstairs a porch (an outside room, like the apron), a
hall with a straight flight of 15 risers along its south wall, living room,
dining room, kitchen (back door) and den; upstairs the landing, a corridor
and three bedrooms. Four windows downstairs and two up portal onto the
porch strip and yards, which are the collar's four strips: 14 cells, 46
portals. Lamps light it, bake only, one by the porch door.

- **Palettes** (`housePalettes.fun`): building.fun's materials index for
  index, repainted. `house-ochre` is sepia; `house-magenta` a children's
  wing (magenta carpet stair, pink walls, orange trim and ceiling, a white
  niche). Each is its own archetype and bake: the same mesh, its own
  textures and albedo. 512² per bake, about 1 MB resident each: 4.2 MB for
  both palettes, day and night.
- **Street side** (`houseExterior.fun`): derived from the layout (but
  the blind windows, placed for this plan). Siding up to the eaves
  and on into the gables; a pitched roof (tilted boxes, `Exterior.Slope`)
  with overhangs, rake boards, gutters, downspouts and a chimney; corner
  boards and a block foundation; every window cased, sashed and, on the
  front, shuttered. `blindSpots` adds windows no room has: indoors those
  walls are bare. The magenta house has a light on in an attic nothing
  leads to. A porch with a shingled lean-to, posts, railings and a deck, two
  rocking chairs, the porch light's glow, a picket fence with a gate, a path
  to the road, lawns, a street lamp. Its shell keeps all of that but the
  facade's holes, the shutters' slats and the balusters, and has plainer
  casings and shutters and coarser shingles and gables: half the boxes.
- **The suburb** (`suburb.fun`): twelve houses round a green, three a
  side facing it across a square loop road that every front path meets,
  palettes alternating. Quarter-turn yaws only: a mirrored copy would
  turn its faces inside out. It is a town like the grids (shells, at most
  `K` interiors, nearby colliders and lights).

## Day and night

The model holds an `hour`. `hours.fun` maps it to `daylight` (0 at night, 1
by day; dawn 5–8 h, dusk 17–20 h):

- **Interiors switch** bakes at daylight 0.5 (6:30, 18:30); there is no blend.
  Both bakes unwrap the same mesh, so one set of per-cell `Model.static`s
  draws either: the day set is the night set under `Scene.withLightmap(day)`,
  built once. One vertex upload, two resident lightmaps.
- **Outdoors lerps**: sky (the horizon, which is the fog's colour, night →
  dusk mauve → haze, and a darker zenith), the mist, the fog's near
  end, ambient, moon → sun (colour, intensity, direction), neon and lamp glow. The frame's sun and ambient are `Light.baked` at every hour.

The day bake is the night bake plus overcast daylight through the facade's
openings (the windows of 103 and 203, and the entrance); the panels stay on.
Ambient can't model sky light: its occlusion reaches 1 m, so it would light
windowless rooms too. So each opening gets two grids of shadowed spots outside
it, bake only: a patch of sky above its head aimed at the floor inside, and a
patch of sky-lit ground (a quarter of the sky's light per m²) aimed at the ceiling.
The facade's walls shadow them, so daylight reaches only what an opening
connects to. The bake has no sun: every daylight is placed relative to its
opening, so the bake holds at any yaw of the building. The frame's sun
(`Hours.sunDirection`) lights only the outdoors.

## The towers

`H` stands four towers round the block's crossroads, one per yaw: 8, 16,
12 and 8 floors (`towerLayout.fun`, derived by `tower.fun`). A 24 m square
plan, 3.3 m storeys, round a core that is the same rect on every floor
(`functor test` pins it): a dog-leg stair and a lift lobby (mustard carpet,
a panel grid, three brushed steel doors). The ground floor is a lobby with
the entrance, two side rooms and a back room; each typical floor a ring of
corridors (four convex strips) with two open offices, each with a window,
and four shut doors, a sodium sconce by every door; the roof the stair's
head room, a skylight slot over the well, and a terrace along the parapet.

- **Stairs**: two flights of 9 risers (0.183 m, 0.28 m treads, 33°) round
  a 0.3 m well, a half-landing at the north wall, a landing at each floor's
  door. A flight's steps have a stepped soffit, never below its own floor,
  so the flight below has 2.8 m of headroom; the ground flight
  stands solid on its floor; the top one ends at a balustrade. A middle
  floor's stairwell room is both the head of the flight below and the foot
  of the one above: walls a storey high, no floor but its landing, no
  ceiling. Each face goes to the stairwell room whose storey holds its
  lowest corner.
- **Cells**: floor `k`'s room `j` is cell `8k + j`; a horizontal portal
  (the stairwell less the landing) joins each floor's stairwell to the next.
  Down the well the frustum stays in the well, so only stairwell cells draw.
  The collar strips rise over the tallest tower's roof terrace, which a
  neighbour's eye can stand on.
- **Collision**: per flight, a smooth ramp through each lane's nosings
  and the half-landing (no step bumps), and lane parapets a storey high
  (stacked, they wall off the well). Each floor's colliders are built once,
  in its bake's space, and moved up per floor; the roof adds the terrace,
  its parapet and the plant room.
- **Bakes**: two, shared by every tower. `tower-typical` is one floor
  between the stairwells of the floors below and above (so light crosses the
  shaft), 512²; its floor's cell models are drawn once per floor, moved up,
  the same `Model.static` values (one GPU copy). `tower-ends` is the ground
  and the roof, each beside its neighbouring stairwell, 1024². With both
  hours that is 10.5 MB of lightmaps.
- **Street side**: the kit's facade, roof (open over the stairwell) and
  entrance canopy, plus the plant room and a planter on the roof and a red
  beacon; a window grid on every facade, one mesh (lit at random by night,
  dark glass by day), with holes where the real windows are. Shells draw the
  same grid.

Views in the towers (in the nearest tower): `1` the lobby, `2` a lift
lobby, `3` a corridor, `4` an office window (floor 3), `5` up the well from
floor 1, `6` down the well from floor 6's landing, `7` up a flight, `8`
floor 8's window; `9` the 8-floor tower's terrace facing the taller ones,
`0` the street between them. `node e2e/liminal-tower.mjs` climbs every tower
ground to roof and checks the well's culling.

## The cinema

`C` stands a 60 × 40 m multiplex on its parking lot (`cinemaLayout.fun`'s
data, `cinemaBuilding.fun`'s interior, `cinema.fun`'s unbaked parts), one
tall level. A 30 × 18 m lobby under a black ceiling and a teal soffit ring
with a pink tube: a concession counter under three glowing menu boards, a
ticket desk, poster light boxes. An arch opens onto the numbered corridor,
3.5 m wide and about 42 m long round one bend (two convex cells): purple
walls under an exposed black ceiling, teal and orange-red soffits stepping
on a wave, orange-red columns edged in pink and cyan neon, posters, a lit
number over each of four doors. Screens 1 and 2 are shut doors; 3 and 4 open
onto 14 × 18.5 m auditoria, 8 m tall: a dark screen by the door, twelve
rows of seats rising away from it, aisles down both sides, house lights
on. Auditorium 4 has a playset marooned by its screen and a staff door
into a white-tiled, fluorescent service corridor, which runs round to a
rear exit.

- **Palette** (`paints.fun`): building.fun's mesh pipeline over the
  cinema's own materials. Every sign, poster, menu, lens, tube and the
  screen is a cell of one glow atlas, so a cell draws one group for all of
  them. Unlit looks (the glow atlas, and the black of the ceilings) take
  no light, so their faces stay out of the bake: each cell draws a baked
  model of its lit faces and a plain one of its unlit ones. A cell draws at
  most 7 groups; `node e2e/liminal-cinema.mjs` counts at most 30 static
  draws from any of its views.
- **Cells**: a cell per room, 8 m tall (over the eye at the top of the
  rake), the kit's collar round the footprint. The rake and seats lie in
  their auditorium's cell.
- **The rake**: 12 rows of 1 m, 0.3 m each (17°), from 4.4 m in from the
  screen to the back wall. The character walks a smooth ramp through the
  rows' nosings, as on the stairs; each row of seats is a box collider, so
  only the aisles are walkable.
- **Seats**: not baked. 216 per auditorium, four tinted boxes each, one
  `Scene.instanced` cube (a draw) per auditorium, `Scene.inCells` it,
  unlit.
- **Bake**: `cinema`, one 1024² lightmap per hour at 12 texels/m, 8.4 MB
  for both. The lights: downlights in the ring, the lobby's ceiling, the
  soffits and the auditoria's ceilings, sconces down the auditoria's walls,
  pink and cyan points by the tubes, the menu's glow, the service
  corridor's panels; by day, daylight through the entrance and the rear
  exit.
- **Street side**: the kit's blank facade (9.5 m), a pink band under the
  roofline's cyan, and an 18 m sign tower with cyan tubes up its corners
  and pink bands across it; a parking lot of painted bays and eight sodium
  lamps. Past 34 m it draws as its shell.
- **Front** (`cinemaFront.fun`): a 22 × 4.2 m marquee, its letter boards
  and soffit lit, a cyan strip under its lip and bulbs round its edges
  chasing in three phases at 6 steps a second; a blade sign at the west
  corner, pink-edged, a few bulbs dead; six backlit poster cases under
  glass; a ticket booth with a dark window and a speaker grille; the doors
  set back between tiled cheeks, propped open; a terrazzo forecourt with a
  roped queue, an A-frame and a bin. By day the boards and posters are
  faded paint and the bulbs are out. The signs and posters are one atlas
  (`cinemaFront.mjs` paints it and the terrazzo; every title is made up),
  one static model; the bulbs three instanced draws, recoloured by the
  clock outside the street side's memo; the neon and the pink one draw
  each.

Views in the cinema: `1` the lobby, `2` down the numbered corridor, `3`
auditorium 3 from beside its screen, `4` down its rake from the top row,
`5` up corridor A to the bend, `6` the service corridor, `7` the lobby
toward the entrance, `8` auditorium 4's playset, `9` the parking lot, `0`
the lot's far corner (the shell). `node e2e/liminal-cinema.mjs` walks in
from the lot to the top of auditorium 3's rake and back down.

## The mall

`P` puts a mall and its parking lot on the flat ground (`mallLayout.fun`,
derived by `mallInterior.fun` and `mall.fun`): a two-level concourse 76 ×
22 m, 4.5 m storeys, round a 30 × 22 m atrium court under a space-frame
pyramid skylight 13 m up. 5 m galleries run along the court's long sides
and 4 m bridges across its ends. A food court (fixed tables, drum pendants)
fills the west end; the east end is an anchor store's blank wall with a dark
entrance. Eight shops (8 × 10 m) are open along the north side, four a
level; every other shopfront is a shutter. Behind each open shop, through an
"EMPLOYEES ONLY" door, is a stockroom (steel shelving, cartons, a mop sink),
and behind the stockrooms a 76 m service corridor on each level: 2.2 m wide,
low ceiling, two panels lit in three, a shut door behind every shuttered
bay, and an EXIT at the lower one's east end.

- **Shops**: three fit-outs, empty clothing racks and a counter, a dead
  electronics display (unlit dark screens), and stacked cartons under
  "CLOSING" banners. Each is baked once, in its first bay; every other bay
  with that fit-out draws the same shop and stockroom models moved (the
  towers' trick), so the bake holds three shops whatever the bay count. The
  fit-outs are baked geometry, not unbaked props: they get the bake's
  occlusion and contact shadows for no draws, since they share the cell's
  atlas groups. Bake-only sheets close each home's shopfront and corridor
  door, so a shop bakes in its own light alone and every copy matches.

- **Cells**: the court's void is one box, floor to apex; round it, four
  strips on each level (the lower concourse, the galleries). Open-plan
  neighbours share a portal over their whole face. The balustrades (1.1 m,
  opaque) are geometry inside the galleries. Each open shop is two cells,
  its stockroom's doors offset so the corridor never sees the concourse;
  the corridors are one box a level. 34 cells (the yard outside the exit
  among them) and 2 more collar strips, 118 portals. A walk stops at a
  portal under 6% of the view both ways (`Cells.withMinPortal`), so far
  shops drop out; an unlit dark stand-in 5 cm behind each shop's and
  stockroom's surfaces fills a dropped one's opening (1 draw).
- **Escalators**: a stopped pair, 23 risers at 30°, from the court's floor
  west onto the west bridge, inside the void: cleated treads, balustrade
  panels, solid sides; lane 2 is barred. Collision: a ramp per lane through
  the nosings, boxes along the balustrades.
- **Fountain**: a basin, opaque unlit teal water, a planter island.
- **Bake**: one, `mall`, at 6 texels/m. `bake.mjs` bakes at the kit's 12, so
  `mallInterior.fun` gives the baker the mesh and its lights at half scale
  (light falloff is relative to range, so it lights the same; ambient
  occlusion reaches 2 m) and doubles the baked positions at load. 1024²,
  both hours 8.4 MB, the three shops and the corridors included (59% of the
  atlas). By day, a grid of sky spots under the skylight aims
  down, and the entrance gets the kit's sky and ground patches; no sun, so
  any yaw holds. The skylight's panels are unlit and not baked: sky-blue by
  day, navy by night.
- **Materials**: five groups (floor tiles, ceiling tiles, treads, a lit atlas
  and an unlit one), so a cell draws at most five; from the court a view
  draws at most 80.
- **Street side**: the kit's facade, canopy and neon; the roof open over
  the void, the pyramid's glazing in the window grid's slot (shells draw it
  too); two glazed ridges; the anchor store's box; the lot (asphalt, bay
  lines, wheel stops, 12 lamp posts), instanced with the street side.

- **Shoppers** (`mannequins.fun`, `shoppers.fun`): every one a shop
  mannequin, bare and faceless. They ride down the barred escalator, lean on
  the gallery rails looking into the court, sit one to a food court table but
  for the one kept for you, stand in the fountain, and wait in a crowd, backs
  to you, at the anchor store's dark door, which is named YOU. In each open
  shop one holds out a hand, and the shops are called SKIN, FACES and HANDS.
  Posters say SMILE, STAY and FIT IN; the floor plan by the way in says you
  are in every room of it. They are not in the bake, nor is
  what's on the walls (`mallFittings.fun`): one merged model a cell,
  lit by a lamp to each place they stand (`Shoppers.lamps`), one in the court,
  and four to a service corridor when you're behind the shops. `node examples/liminal-office/shoppers.mjs` draws the signs.

Views in the mall: `1` the lot, `2` the court, `3` the south gallery, `4` the
escalators' foot, `5` down into the court from the north gallery, `6` the
food court, `7` into the electronics shop, `8` down the service corridor,
`9` the far lot, `0` the escalators' head. `node e2e/liminal-mall.mjs` walks
from the lot up the escalator and along the gallery, then through a shop,
its stockroom and the service corridor out of another shop and the exit,
and counts the draws (the concourse's from the corridor: none).

## Rebaking

Each bake lives in `baked/<bake>/`: `office`, `tower-typical`, `tower-ends`,
`cinema`, `mall`, `house-ochre`, `house-magenta`. Editing `layout.fun`,
`building.fun` (which holds the bake jobs and their lights) or an
archetype's `<archetype>Layout.fun` (the cinema's `paints.fun`,
`cinemaLayout.fun` and `cinemaBuilding.fun`; the mall's `mallLayout.fun`
and `mallInterior.fun`; the house's `housePalettes.fun`) makes its
committed bakes stale:

```sh
node examples/liminal-office/bake.mjs           # bake, then write baked/<archetype>/provenance.txt
node examples/liminal-office/bake.mjs --check   # rebake to a temp dir; fail unless byte-identical
```

`baked/office/provenance.txt` records a hash of those three files, the bakes, the
baker's version and its settings; `bake.mjs` refuses to record it if they
change mid-bake. It keeps one `night.mesh.bin`, failing if the day bake's
mesh differs. `provenance.fun` hashes the files again at load: on a mismatch,
or a missing lightmap, the game draws the interior flat-lit with a "stale
bake" banner, and `functor test` fails. The per-cell split derives from the
same hashed files and the baked mesh, so provenance covers it too. The bakes
(12 texels/m, 2 bounces) are byte-identical across runs.
