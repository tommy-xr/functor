// The visitor's own game, kept in this browser: its files and the open one. Also
// what its file names may be, and the .zip any project downloads as.

import { entryFirst } from "./protocol.js";
import type { ProjectFile } from "./protocol.js";
import { DEFAULT_ENTRY, MODULE_FILE } from "./share-link.js";
import { zipFiles } from "./zip.js";
import type { ZipEntry } from "./zip.js";

export interface Game {
  active: string;
  /** Entry first. */
  files: ProjectFile[];
}

export const GAME_KEY = "functor-ide-project-v1";
/** The program root; every other .fun is a sibling module. */
export const ENTRY = DEFAULT_ENTRY;

// A two-file starter: game.fun draws using constants from palette.fun (a
// sibling module — file = module, so palette.fun is module `Palette`).
const STARTER: Game = {
  active: ENTRY,
  files: [
    {
      path: ENTRY,
      source: `// A ball to start from. Change anything: the game keeps running as you type.
// palette.fun is a second file; what it defines is Palette.something here.
let bounce = 2.0
let speed = 3.0

let init = { t: 0.0 }

let tick = (model, dt: float, tts: float) => { model with t: model.t + dt }

let draw = (model, tts: float) =>
  Frame.createLit(
    Camera3D.lookAt(Vec3.make(0.0, 3.0, -8.0), Vec3.make(0.0, 1.2, 0.0)),
    Scene.group([
      Scene.sphere()
        |> Scene.translate(Vec3.make(0.0, 0.5 + bounce * Math.abs(Math.sin(model.t * speed)), 0.0))
        |> Scene.lit(Color.rgb(0.15, 1.0, Palette.glow)),
      Scene.plane() |> Scene.scale(40.0) |> Scene.lit(Color.rgb(Palette.ground, 0.12, 0.35)),
    ]),
    [
      Light.ambient(Color.rgb(0.35, 0.35, 0.45)),
      Light.directional(Vec3.make(0.5, -1.0, 0.35), Color.rgb(1.0, 0.96, 0.9), 1.0)
        |> Light.castShadows,
    ])
`,
    },
    {
      path: "palette.fun",
      source: `// Colours for game.fun, from 0.0 to 1.0.
let glow = 0.85
let ground = 0.35
`,
    },
  ],
};

/** The saved game, or null if there is none (or it was edited into nonsense). */
const savedGame = (): Game | null => {
  try {
    // Anyone can edit localStorage, so every field is checked.
    const stored = JSON.parse(localStorage.getItem(GAME_KEY)!) as Partial<Game> | null;
    const files = stored?.files;
    if (!Array.isArray(files)) return null;
    const seen = new Set<string>();
    for (const file of files) {
      if (typeof file?.path !== "string" || typeof file.source !== "string") return null;
      if (!MODULE_FILE.test(file.path)) return null;
      seen.add(file.path.toLowerCase());
    }
    if (seen.size !== files.length || !files.some(({ path }) => path === ENTRY)) return null;
    const active = files.some(({ path }) => path === stored!.active) ? stored!.active! : ENTRY;
    return { active, files: entryFirst(files, ENTRY) };
  } catch {
    return null;
  }
};

/** The visitor's game; `saved` is false for the starter they haven't changed. */
export const loadGame = (): Game & { saved: boolean } => {
  const game = savedGame();
  return game ? { ...game, saved: true } : { ...starterGame(), saved: false };
};

export const starterGame = (): Game => structuredClone(STARTER);

/** A full or blocked localStorage must not stop the editing. */
export const saveGame = ({ active, files }: Game) => {
  try {
    localStorage.setItem(GAME_KEY, JSON.stringify({ active, files }));
  } catch {
    /* not kept after this visit */
  }
};

/** What `raw` names as a new file (`enemy` is `enemy.fun`), or why it can't. */
export const newFileName = (
  raw: string,
  files: ProjectFile[]
): { path: string; error?: string } => {
  const path = raw.trim().replace(/(\.fun)?$/, ".fun");
  if (!MODULE_FILE.test(path)) {
    return { path, error: "Use letters, digits and _, starting with a letter, like enemy.fun." };
  }
  if (files.some((file) => file.path.toLowerCase() === path.toLowerCase())) {
    return { path, error: `${path} already exists.` };
  }
  return { path };
};

/** Download a project the CLI runs as it is: `functor -d <dir> run native`. */
export const downloadProject = (name: string, config: object, files: ZipEntry[]) => {
  const manifest = { language: "functor-lang", ...config };
  const url = URL.createObjectURL(
    zipFiles([{ path: "functor.json", source: `${JSON.stringify(manifest, null, 2)}\n` }, ...files])
  );
  const link = document.createElement("a");
  link.href = url;
  link.download = `${name}.zip`;
  link.click();
  setTimeout(() => URL.revokeObjectURL(url), 0); // some browsers drop it if revoked at once
};
