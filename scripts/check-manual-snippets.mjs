// Typechecks the manual's Functor Lang snippets so they can't rot: every
// `<pre class="functor-lang …">` marked `runnable` (a full program) or `checked`
// (a self-contained fragment) runs through `functor test` in its own scratch
// project — the build gate plus any `expect`s it carries, under the engine prelude.
// Leave a block unmarked when it is not self-contained or fails on purpose.
//
//   npm run check:manual    # FUNCTOR_BIN overrides target/debug/functor
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { functorBin } from "../e2e/functor-bin.mjs";

const page = fileURLToPath(new URL("../site/manual/index.html", import.meta.url));
const html = readFileSync(page, "utf8");
const bin = functorBin();

const ENTITIES = { lt: "<", gt: ">", amp: "&", quot: '"', "#39": "'", nbsp: " " };
const decode = (s) => s.replace(/&(lt|gt|amp|quot|#39|nbsp);/g, (_, e) => ENTITIES[e]);

// Class tokens in any order, other attributes allowed: `<pre id="x" class="checked functor-lang">`.
const blocks = [...html.matchAll(/<pre\b[^>]*\bclass="([^"]*)"[^>]*>([\s\S]*?)<\/pre>/g)]
  .filter(([, cls]) => {
    const tokens = cls.split(/\s+/);
    return tokens.includes("functor-lang") && (tokens.includes("runnable") || tokens.includes("checked"));
  })
  .map((m) => ({ line: html.slice(0, m.index).split("\n").length, source: decode(m[2]) }));
// A markup change that matches nothing must not pass as "0/0".
if (!blocks.length) {
  console.error("no runnable/checked functor-lang snippets found in site/manual/index.html");
  process.exit(1);
}

const dir = mkdtempSync(join(tmpdir(), "manual-snippet-"));
writeFileSync(join(dir, "functor.json"), '{"language": "functor-lang", "entry": "game.fun"}');
let failed = 0;
try {
  for (const { line, source } of blocks) {
    writeFileSync(join(dir, "game.fun"), source + "\n");
    try {
      execFileSync(bin, ["--quiet", "--no-color", "-d", dir, "test"], { stdio: "pipe" });
    } catch (e) {
      failed++;
      // No output means it never ran (e.g. ENOENT: the CLI isn't built).
      console.error(`✗ site/manual/index.html:${line}\n${e.stdout ?? ""}${e.stderr ?? e.message}`);
    }
  }
} finally {
  rmSync(dir, { recursive: true, force: true });
}
console.log(`${blocks.length - failed}/${blocks.length} manual snippets pass`);
process.exit(failed ? 1 : 0);
