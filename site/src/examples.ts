// The single source of truth for the sandbox's example set. Two consumers read
// this one list, so it can't drift:
//   - build.mjs (Node)   uses `id` + `source` to copy the .fun into
//     dist/examples/<id>.fun at build time;
//   - sandbox.tsx (browser) builds the game chooser from it.
// The site e2e's per-example smoke test follows it too.
//
// `source` is a path relative to the repo root. Most entries are a single,
// asset-free .fun (or use absolute CDN assets). A project that needs sibling
// modules or local assets declares explicit sibling/asset
// `{ source, output }` copies; the sandbox loads the complete file list and its
// sidebar can open any of them, with `source` the entry every pane boots at.
// Asset outputs are relative to the site root because browser fetches resolve
// `Asset.*` locators against player.html.
import type { KeyNames } from "./touch-pad.js";

/** A file copied verbatim into the built site at `output` (relative to dist). */
export interface ExampleCopy {
  /** Path relative to the repo root. */
  source: string;
  /** Destination path relative to the site root. */
  output: string;
}

/**
 * Landing-page "box art" metadata for a playable sample. Only the games
 * shortlisted for the gallery carry it; `order` is the carousel's order and
 * must be unique among the entries that declare one.
 *
 * NOTE — the DUAL convention. Several `examples/<id>/game.fun` files carry the
 * same prose as `// gallery:` / `// gallery-controls:` header comments, read by
 * `.claude/skills/game-jam/scripts/build-gallery.mjs` when it builds a jam
 * gallery straight out of project directories. This field is the SITE's copy:
 * the landing page needs prose for samples that have no header (and freedom to
 * tighten a blurb for a card), and build.mjs has no reason to parse `.fun`
 * comments. Nothing enforces that the two agree — if you edit one and the
 * other exists, edit both.
 */
export interface ExampleGallery {
  /** The card's name — the game's own title where it has one. */
  title: string;
  /** One sentence of box-art copy. */
  blurb: string;
  /** Optional "·"-separated control legend. */
  controls?: string;
  /** Position in the carousel (ascending). */
  order: number;
}

/** The game chooser's sections, in order. */
export const SHELVES = ["Games", "Places", "Learn one thing"] as const;

export interface Example {
  id: string;
  /** Its name in the game chooser. */
  label: string;
  /** Without one it isn't in the chooser, and opens only from a link. */
  shelf?: (typeof SHELVES)[number];
  /** A few words under the name. */
  hint: string;
  /** Path relative to the repo root; copied to `examples/<id>.fun`. */
  source: string;
  /** Explicitly disable the default captured game mouse input. */
  mouseCapture?: false;
  /** Keep an absolute system pointer over the game surface. */
  cursor?: "visible";
  /** Sibling .fun modules the project needs (`file = module`). */
  siblings?: ExampleCopy[];
  /** Local binary assets the project's `Asset.*` locators resolve to. */
  assets?: ExampleCopy[];
  /** Extra files copied into the static site, but not uploaded as game assets. */
  siteFiles?: ExampleCopy[];
  /**
   * Marks a sample that declares a server entry point (the functor.json
   * `entries` shape, like examples/orbs) or is otherwise structured for
   * multiple clients — the sandbox shows its CLIENTS control only for those.
   */
  multiplayer?: boolean;
  /**
   * The entry-point binding prefix of the role the sandbox plays, for a
   * same-file-entries sample whose role is declared as
   * `{ "file": …, "prefix": "client" }` (resolving clientInit/clientTick/…).
   * Passed to the player as `?prefix=`. Mutually exclusive with `module`.
   */
  prefix?: string;
  /**
   * The inline entry MODULE of the role the sandbox plays, for a
   * same-file-entries sample whose role is declared as
   * `{ "file": …, "module": "Client" }` (resolving Client.init/Client.tick/…).
   * Passed to the player as `?module=`. Mutually exclusive with `prefix`.
   */
  module?: string;
  /**
   * The sample's SERVER role, as a dist path in its own file list. The pane
   * grid mounts a server pane for every example that declares one — booted
   * from the same project files with this file as the entry — and the host's
   * net coordinator routes the client panes' traffic to it. The editable
   * `source` stays the CLIENT entry.
   *
   * The file must ALSO appear in `siblings` — that is what copies it into the
   * built site and puts it in the fetched project file list; naming a file
   * here that nothing copies would 404 the server pane — UNLESS it is the
   * example's own entry, which is copied and listed already.
   *
   * The server pane derives its params from the client's, so the server
   * ROLE must be stated here rather than inherited: `module` when it is an
   * inline entry module in a shared file (orbs: `{ "file": …, "module":
   * "Server" }`, carried as `?module=`), or `prefix` for the transitional
   * prefixed-binding form (`serverInit`/…, carried as `?prefix=`). At most
   * one of the two.
   */
  server?: { file: string; module?: string; prefix?: string };
  /** What the on-screen buttons call its keys (touch-pad.ts), e.g. `{ Space: "Jump" }`. */
  keyNames?: KeyNames;
  /**
   * Box art for the landing-page games carousel. Its media lives in
   * `site/media/box-art/<id>.{gif,png}`, generated by `npm run demo:box-art`.
   */
  gallery?: ExampleGallery;
}

/**
 * The dist path of an example's editable entry. The runtime derives the entry
 * MODULE name from the file stem, and stems must be identifiers — so a
 * hyphenated id maps to an underscore filename (`my-game` →
 * `examples/my_game.fun`). Both consumers (build.mjs copies, sandbox.tsx
 * fetches) derive the path through this one helper so they can't drift.
 */
export const exampleEntryPath = (id: string): string =>
  `examples/${encodeURIComponent(id.replace(/-/g, "_"))}.fun`;

export const EXAMPLES: Example[] = [
  {
    id: "hero",
    label: "Neon grid",
    hint: "A pulsing sun over a field of cubes",
    source: "site/examples/hero.fun",
  },
  {
    id: "orbit",
    label: "Orbit",
    shelf: "Learn one thing",
    hint: "A small, moving scene",
    source: "site/examples/orbit.fun",
  },
  // The landing page's game. moods.fun and visitor.fun are Lop alone, for the page.
  {
    id: "neon-run",
    label: "Neon run",
    shelf: "Games",
    hint: "Jump the gap",
    source: "examples/neon-run/game.fun",
    // The landing page's own keys.
    keyNames: { Space: "Jump", Num0: "", Num1: "" },
    siblings: [
      { source: "examples/neon-run/neon.fun", output: "examples/neon-run/neon.fun" },
      { source: "examples/neon-run/abyss.fun", output: "examples/neon-run/abyss.fun" },
    ],
    siteFiles: ["lop", "moods", "visitor"].map((name) => {
      const file = `examples/neon-run/${name}.fun`;
      return { source: file, output: file };
    }),
  },
  // Single-file + a CORS-friendly CDN model (jsDelivr mirror of BabylonJS/Assets),
  // so the rigged character streams and animates in the single-buffer sandbox.
  {
    id: "batteries",
    label: "Animation blend",
    shelf: "Learn one thing",
    hint: "From walking to running",
    source: "site/examples/batteries.fun",
  },
  // The canonical head-look sample, paired with a site-only manifest whose
  // model locator is the same Xbot asset on a CORS-friendly CDN.
  {
    id: "animation",
    label: "Head look",
    shelf: "Learn one thing",
    hint: "Drag the spheres, and the head and hands follow",
    source: "examples/animation/game.fun",
    cursor: "visible",
    siblings: [
      {
        source: "site/examples/animation/assets.fun",
        output: "examples/animation/assets.fun",
      },
    ],
  },
  // The canonical no-clips hand-posing sample and its checked-in SteamVR
  // glove asset.
  {
    id: "glove",
    label: "Hand posing",
    shelf: "Learn one thing",
    hint: "Bend each finger",
    source: "examples/glove/game.fun",
    siblings: [
      {
        source: "examples/glove/assets.fun",
        output: "examples/glove/assets.fun",
      },
    ],
    assets: [
      {
        source: "examples/glove/vr_glove_model.glb",
        output: "vr_glove_model.glb",
      },
      {
        source: "examples/glove/LICENSE.steamvr",
        output: "LICENSE.steamvr",
      },
    ],
  },
  // The stress test: quadtree terrain, four tiled detail maps, instanced grass,
  // a physics heightfield and a walker. Detail maps are absolute Poly Haven
  // URLs because the desktop sample gitignores its fetched copies, so there is
  // nothing in the repo for the build to copy; the heightmap IS checked in.
  {
    id: "terrain",
    label: "Mountains",
    shelf: "Places",
    hint: "Walk across the hills",
    source: "site/examples/terrain.fun",
    assets: [
      { source: "examples/terrain/heightmap.png", output: "heightmap.png" },
    ],
  },
  // The night kata: one camera-mounted spot light, fog, biome-banded detail
  // maps, and seeded instanced props stood on the ground by raycasts. Its
  // assets carry distinct names because every example shares the site root.
  // Only the checked-in assets ship: the fir cards draw the forest, while the
  // fetched Poly Haven meshes (rocks, logs, near trunks) are absent here and
  // render as the empty fallback.
  {
    id: "night-terrain",
    label: "Night forest",
    shelf: "Places",
    hint: "Look around by flashlight",
    source: "examples/night-terrain/game.fun",
    siblings: [
      { source: "examples/night-terrain/assets.fun", output: "examples/night-terrain/assets.fun" },
    ],
    assets: [
      "night-heightmap.png",
      "night-detail-valley.jpg",
      "night-detail-hills.jpg",
      "night-detail-rock.jpg",
      "night-detail-snow.jpg",
      "impostor-fir-a-near.glb",
      "impostor-fir-a-far.glb",
      "impostor-fir-b-near.glb",
      "impostor-fir-b-far.glb",
      "impostor-fir-c-near.glb",
      "impostor-fir-c-far.glb",
    ].map((file) => ({ source: `examples/night-terrain/${file}`, output: file })),
  },
  {
    id: "liminal",
    label: "Liminal",
    shelf: "Places",
    hint: "Sheds that are bigger inside",
    source: "examples/liminal/game.fun",
    keyNames: { Space: "Throw" },
    siblings: ["furniture", "gate", "kit", "room", "shaft", "shed", "tunnel", "warehouse", "yard"].map((name) => ({
      source: `examples/liminal/${name}.fun`,
      output: `examples/liminal/${name}.fun`,
    })),
    assets: ["block", "boards", "carpet", "concrete", "grass", "paper", "roof", "steel", "tile"].map((name) => ({
      source: `examples/liminal/${name}.png`,
      output: `${name}.png`,
    })),
  },
  // A seeded procedural city: every tower and neon sign is one of a handful of
  // `Scene.instanced` draws. The generated skybox faces are checked in.
  {
    id: "neon-city",
    label: "Neon city",
    shelf: "Places",
    hint: "Fly between the towers",
    source: "examples/neon-city/game.fun",
    assets: ["px", "nx", "py", "ny", "pz", "nz"].map((face) => ({
      source: `examples/neon-city/sky_${face}.png`,
      output: `sky_${face}.png`,
    })),
  },
  // Each line of its file is a plant, so any edit shows as something growing.
  {
    id: "code-garden",
    label: "Code garden",
    shelf: "Places",
    hint: "Each line grows a plant",
    source: "examples/code-garden/game.fun",
    // Tapped anywhere, like its functor.json.
    cursor: "visible",
    gallery: {
      title: "Code garden",
      blurb: "Every line is a plant. Change a word and that plant regrows, while the others keep swaying.",
      controls: "Tap or click sends a breeze",
      order: 8,
    },
  },
  {
    id: "counter",
    label: "Counter",
    shelf: "Learn one thing",
    hint: "A button that turns a cube",
    source: "examples/counter/game.fun",
  },
  {
    id: "primitives",
    label: "Shapes and light",
    shelf: "Learn one thing",
    hint: "Boxes, spheres and lamps",
    source: "examples/primitives/game.fun",
  },
  {
    id: "ui",
    label: "Buttons and sliders",
    shelf: "Learn one thing",
    hint: "Controls over a game",
    source: "examples/ui/game.fun",
  },
  {
    id: "inspector",
    label: "Inspector",
    shelf: "Learn one thing",
    hint: "Pause and see every value",
    source: "examples/inspector/game.fun",
  },
  // Named `bounce` (not `physics`): the flat copy makes `file = module`, and a
  // module literally named `Physics` collides with the builtin/prelude namespace.
  {
    id: "bounce",
    label: "Physics",
    shelf: "Learn one thing",
    hint: "Things that fall and roll",
    source: "examples/physics/game.fun",
    keyNames: { Space: "Drop", K: "Kick", R: "Ray" },
  },
  // The minimal multiplayer-mechanics sample in ONE file (banner sections:
  // PROTOCOL / THE WORLD / PRESENTATION / CLIENT / SERVER — the last two the
  // roles' own `module` blocks), so the wire ADT and the authoritative claim
  // resolution are right there in the editable buffer.
  {
    id: "orbs",
    label: "Orbs",
    // The manual teaches from it.
    hint: "Race other players to each orb",
    source: "examples/orbs/game.fun",
    keyNames: { Space: "Claim" },
    multiplayer: true,
    // Both roles are inline MODULES of the ONE editable buffer: the sandbox
    // plays `module Client` (`?module=Client`), and the server pane re-enters
    // the same file at `module Server` (`?module=Server`).
    module: "Client",
    server: { file: exampleEntryPath("orbs"), module: "Server" },
  },
  // The other half of the multiplayer pair: orbs keeps both roles in one
  // buffer, netpong keeps them in separate FILES. So the role is the file
  // here — `server` names server.fun with no module/prefix — and the sandbox
  // edits client.fun. All three of the client entry's siblings must be copied
  // (server.fun is the server pane's OWN entry, and a sibling of the client's):
  // the runtime derives module names from file STEMS, and both roles call the
  // shared renderer as `Game.view`, so a missing game.fun fails every pane with
  // `unknown external 'Game.view'`. They live in a per-example subdirectory so
  // generic stems (`protocol`, `server`, `game`) can't collide with another
  // sample's files.
  {
    id: "netpong",
    label: "Two-player Pong",
    shelf: "Games",
    hint: "A server and up to three screens",
    source: "examples/netpong/client.fun",
    keyNames: { Space: "Autopilot", R: "Rematch" },
    multiplayer: true,
    // Keyboard-only, like the sample's own functor.json.
    mouseCapture: false,
    siblings: [
      { source: "examples/netpong/server.fun", output: "examples/netpong/server.fun" },
      { source: "examples/netpong/protocol.fun", output: "examples/netpong/protocol.fun" },
      { source: "examples/netpong/game.fun", output: "examples/netpong/game.fun" },
    ],
    server: { file: "examples/netpong/server.fun" },
    gallery: {
      title: "Netpong",
      blurb:
        "Authoritative multiplayer Pong — server-owned physics, client prediction, interpolation, and a neon AI attract mode.",
      controls: "W/S or ↑/↓ steer · Space toggles autopilot · R requests a rematch",
      order: 6,
    },
  },
  {
    id: "platformer",
    label: "Platformer",
    shelf: "Games",
    hint: "Run and jump",
    source: "examples/platformer/game.fun",
    keyNames: { Space: "Jump" },
    siblings: [
      { source: "examples/platformer/assets.fun", output: "examples/assets.fun" },
    ],
    assets: [
      { source: "examples/platformer/ground.png", output: "ground.png" },
      { source: "examples/platformer/hero-atlas.png", output: "hero-atlas.png" },
    ],
    siteFiles: [
      // The demo hero replays this exact desktop verification drive behind
      // its boot loader. It is site orchestration, not a runtime game asset.
      { source: "examples/platformer/jump.script", output: "examples/platformer.jump.script" },
    ],
    gallery: {
      title: "Platformer",
      blurb:
        "Run, jump, clear the chasm. The whole simulation forward-steps in tick, so every leap rewinds and replays exactly.",
      controls: "A/D or ←/→ run · W/↑/Space jump",
      order: 5,
    },
  },
  // --- Complete games ---------------------------------------------------
  // Single-file and asset-free (every glyph and block is a primitive), so they
  // need no sibling/asset plumbing; each mirrors its own functor.json input
  // policy below.
  {
    id: "flappy",
    label: "Flappy Functor",
    shelf: "Games",
    hint: "Tap to flap",
    source: "examples/flappy/game.fun",
    // Tapped anywhere, like its functor.json.
    cursor: "visible",
    gallery: {
      title: "Flappy Functor",
      blurb:
        "Flap through the gates over a neon city. Gravity, the flap and the gap are the first lines of the file, so change them mid-flight.",
      controls: "Tap, click or Space flaps",
      order: 0,
    },
  },
  {
    id: "stack",
    label: "Stack",
    shelf: "Games",
    hint: "Drop each block on the last",
    source: "examples/stack/game.fun",
    // Tapped anywhere, like its functor.json.
    cursor: "visible",
    gallery: {
      title: "Stack",
      blurb:
        "Drop each block on the last, and lose what hangs over. The speed, the size and the colours are the first lines of the file.",
      controls: "Tap, click or Space drops the block",
      order: 11,
    },
  },
  {
    id: "gravity-hop",
    label: "Gravity hop",
    // Slingshot is the gravity game in the chooser.
    hint: "Swing from planet to planet",
    source: "examples/gravity-hop/game.fun",
    // Tapped anywhere, like its functor.json.
    cursor: "visible",
  },
  {
    id: "tiny-golf",
    label: "Tiny golf",
    shelf: "Games",
    hint: "Draw a hole with letters",
    source: "examples/tiny-golf/game.fun",
    // Dragged anywhere, like its functor.json.
    cursor: "visible",
    gallery: {
      title: "Tiny golf",
      blurb:
        "Each hole is a few lines of letters: walls, sand, water and arrows that push the ball. Draw your own, and it is there to play as you type.",
      controls: "Drag back and let go to putt",
      order: 13,
    },
  },
  {
    id: "slingshot",
    label: "Slingshot",
    shelf: "Games",
    hint: "Bend a shot round a planet",
    source: "examples/slingshot/game.fun",
    // Dragged anywhere, like its functor.json.
    cursor: "visible",
    gallery: {
      title: "Slingshot",
      blurb:
        "Bend a shot round the planets to knock down the ships. Every level is a short list of planets, ships and rocks, so move one mid-flight and see where the shot goes instead.",
      controls: "Drag back and let go to shoot",
      order: 14,
    },
  },
  {
    id: "sky-jump",
    label: "Sky jump",
    shelf: "Games",
    hint: "Bounce up a tower you write",
    source: "examples/sky-jump/game.fun",
    // Steered by pointing, like its functor.json.
    cursor: "visible",
    gallery: {
      title: "Sky jump",
      blurb:
        "The F bounces by itself and you steer. The tower is one line of words: plain, sliding, spring, crumbly. Rewrite it and climb what you wrote.",
      controls: "Point, touch or left and right keys steer",
      order: 15,
    },
  },
  {
    id: "neon-road",
    label: "Neon road",
    shelf: "Games",
    hint: "Jump the holes in an endless road",
    source: "examples/neon-road/game.fun",
    // Steered by pointing too, like its functor.json.
    cursor: "visible",
    gallery: {
      title: "Neon road",
      blurb:
        "An endless road in the sky, built from pieces you draw with letters: road, holes, blocks, springs and sparks. Draw a new piece and it turns up on the way.",
      controls: "Arrows steer and Space jumps. On a phone, drag and tap",
      order: 18,
    },
  },
  {
    id: "light-bikes",
    label: "Light bikes",
    shelf: "Games",
    hint: "Outride rivals you program",
    source: "examples/light-bikes/game.fun",
    // Tapped anywhere, like its functor.json.
    cursor: "visible",
    gallery: {
      title: "Light bikes",
      blurb:
        "Ride through sparks to grow your wall, and box the rivals in with it. How they think is one short function: make them clever, or careless.",
      controls: "Tap beside your bike, or arrow keys, to turn",
      order: 16,
    },
  },
  {
    id: "run-and-gun",
    label: "Run and gun",
    shelf: "Games",
    hint: "Aim the F's arm and shoot",
    source: "examples/run-and-gun/game.fun",
    // Aimed with the pointer, like its functor.json.
    cursor: "visible",
    gallery: {
      title: "Run and gun",
      blurb:
        "The F's little arm points where it shoots. The level is three lines of letters: type a turret in, or draw yourself a bridge, while you play.",
      controls: "A/D run, W jumps, S drops, the mouse aims and shoots",
      order: 17,
    },
  },
  {
    id: "tetris",
    label: "Tetris",
    shelf: "Games",
    hint: "Stack the falling blocks",
    source: "examples/tetris/game.fun",
    keyNames: { Space: "Drop", R: "Restart", Z: "Turn" },
    gallery: {
      title: "Neon Stack",
      blurb:
        "A deterministic falling-block puzzle: ghost pieces, wall kicks, line-clear flashes, and gravity that keeps rising.",
      controls: "A/D or ←/→ move · W/↑ rotate · S/↓ soft drop · Space hard drop · R restart",
      order: 1,
    },
  },
  {
    id: "breakout",
    label: "Breakout",
    shelf: "Games",
    hint: "Clear the bricks",
    source: "examples/breakout/game.fun",
    keyNames: { Space: "Launch" },
    // Paddle-follows-pointer: an absolute cursor, like its functor.json.
    cursor: "visible",
    gallery: {
      title: "Neon Breakout",
      blurb:
        "A polished, deterministic brick breaker built entirely from sprite primitives — no physics engine, just pure math.",
      controls: "A/D or ←/→ move · pointer steers · Space/click launches",
      order: 3,
    },
  },
  {
    id: "roguelike",
    label: "Roguelike",
    shelf: "Games",
    hint: "Explore the dark, a turn at a time",
    source: "examples/roguelike/game.fun",
    keyNames: { Space: "Wait", R: "Restart" },
    // Keyboard-only, like its functor.json.
    mouseCapture: false,
    gallery: {
      title: "Neon Depths",
      blurb:
        "A deterministic, turn-based roguelike: fog-of-war corridors, pure enemy AI, and no luck the seed didn't hand you.",
      controls: "Arrows or WASD move/attack · Space waits · R restarts",
      order: 2,
    },
  },
  // The arcade clone: three sibling modules and four checked-in CC0 sounds. The
  // ship model is the one asset NOT in the sample dir — `npm run fetch:assets`
  // unzips it from the Kenney "Space Kit" pack and `examples/asteroids`
  // gitignores `*.glb` — so the site keeps its OWN copy of that same CC0 file
  // (19 KB, like examples/glove's checked-in glb) and copies it to the locator
  // the canonical manifest already names. That keeps the generated
  // `assets.fun` unforked: the site uses the sample's own manifest verbatim.
  {
    id: "asteroids",
    label: "Asteroids",
    shelf: "Games",
    hint: "Turn, thrust and fire",
    source: "examples/asteroids/game.fun",
    keyNames: { Space: "Fire", Enter: "Start", M: "Menu", R: "Again" },
    siblings: [
      {
        source: "examples/asteroids/assets.fun",
        output: "examples/asteroids/assets.fun",
      },
      { source: "examples/asteroids/lib.fun", output: "examples/asteroids/lib.fun" },
      { source: "examples/asteroids/font.fun", output: "examples/asteroids/font.fun" },
    ],
    assets: [
      // Kenney "Space Kit" v2.0 `Models/GLTF format/craft_racer.glb` (CC0) —
      // byte-identical to what `fetch:assets` unzips for the desktop sample;
      // provenance in examples/asteroids/ASSETS.md.
      { source: "site/examples/asteroids/ship.glb", output: "ship.glb" },
      { source: "examples/asteroids/laser.ogg", output: "laser.ogg" },
      { source: "examples/asteroids/explosion.ogg", output: "explosion.ogg" },
      { source: "examples/asteroids/ship-explosion.ogg", output: "ship-explosion.ogg" },
      { source: "examples/asteroids/thrust-loop.ogg", output: "thrust-loop.ogg" },
    ],
    gallery: {
      title: "Asteroids",
      blurb:
        "The arcade classic, complete: three waves of splitting rocks, thrust and inertia, lives, score, and CC0 sound.",
      controls: "A/D or ←/→ rotate · W/↑ thrusts · Space fires · Enter starts",
      order: 4,
    },
  },
  // The FPS: captured mouse (the sandbox default, and its functor.json's) so
  // free-look aiming and click-to-shoot work in the player.
  {
    id: "shooting-range",
    label: "Shooting range",
    shelf: "Games",
    hint: "Needs a mouse",
    source: "examples/shooting-range/game.fun",
    keyNames: { Space: "Fire", R: "Reload" },
    siblings: [
      {
        source: "examples/shooting-range/assets.fun",
        output: "examples/shooting-range/assets.fun",
      },
    ],
    assets: [
      { source: "examples/shooting-range/shot.ogg", output: "shot.ogg" },
      { source: "examples/shooting-range/hit.ogg", output: "hit.ogg" },
    ],
    gallery: {
      title: "Shooting Range",
      blurb:
        "A first-person range: hitscan raycasts, a full-auto weapon that climbs under sustained fire, and targets that pop.",
      controls: "Mouse looks · left mouse fires · WASD moves · R reloads",
      order: 7,
    },
  },
  // Single-file, with two tiny checked-in textures (`Texture.file` locators
  // resolved against the site root, so they copy to the root like every other
  // asset).
  {
    id: "synthwave",
    label: "Synthwave",
    hint: "An endless neon road",
    source: "examples/synthwave/game.fun",
    assets: [
      { source: "examples/synthwave/grid-neon.png", output: "grid-neon.png" },
      { source: "examples/synthwave/sky.png", output: "sky.png" },
    ],
  },
  // --- Runtime showcases -------------------------------------------------
  // Single-file, and every model is an absolute Babylon CDN URL — the wasm
  // runtime fetch()es those cross-origin (CORS-permitting), so unlike the
  // local-asset examples this one runs in the single-buffer sandbox.
  {
    id: "loading",
    label: "Loading models",
    shelf: "Learn one thing",
    hint: "Show progress while files arrive",
    source: "examples/loading/game.fun",
  },
  {
    id: "monitor",
    label: "Screens in a scene",
    shelf: "Learn one thing",
    hint: "A camera shown on a monitor",
    source: "examples/monitor/game.fun",
  },
  // Mixed-reality parts viewer. Off a headset it draws the stand-in room;
  // N cycles the parts and P toggles passthrough.
  {
    id: "parts-mr",
    label: "Parts in your room",
    shelf: "Learn one thing",
    hint: "Needs a headset",
    source: "examples/parts-mr/game.fun",
    siblings: [{ source: "examples/parts-mr/parts.fun", output: "examples/parts-mr/parts.fun" }],
  },
];

/**
 * The games carousel, in card order. Every consumer — build.mjs (which emits
 * `dist/examples/gallery.json`) and site/demos/box-art.mjs (which captures the
 * media) — reads THIS, so the set and its order cannot drift between them.
 *
 * Deliberately just a sort, with no validation: this module is in the SANDBOX
 * bundle too (sandbox.tsx imports it), and a module-eval `throw` here would take
 * a page down over a build-data mistake. build.mjs rejects a duplicate `order`
 * instead, where it is a build error.
 */
export const GALLERY: (Example & { gallery: ExampleGallery })[] = EXAMPLES.filter(
  (example): example is Example & { gallery: ExampleGallery } => example.gallery !== undefined
).sort((a, b) => a.gallery.order - b.gallery.order);

/** An example's picture in the chooser: its box art, or one from `npm run demo:chooser-art`. */
export const examplePicture = ({ id, gallery }: Pick<Example, "id" | "gallery">): string =>
  gallery ? `media/box-art/${id}.png` : `media/chooser/${id}.jpg`;
