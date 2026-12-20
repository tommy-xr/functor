#!/usr/bin/env node
// Print the Functor Lang API surface as audit-ready text: one line per public
// item with its usage count, then every member name that two or more modules
// share, signatures side by side (where divergence shows up).
//
//   node .claude/skills/api-audit/scripts/surface.mjs [--module Scene,Sprite] [--shared-only]

import { spawnSync } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

// Where real callers live. Usage is a text match on `Module.name`, so a call
// through `open Module` is not counted: treat 0 as "check by hand", not "dead".
const USAGE_ROOTS = ["examples", "cli/templates", "site/examples", "functor-prelude/stdlib"];

const args = process.argv.slice(2);
const only = args.includes("--module")
  ? new Set(args[args.indexOf("--module") + 1].split(","))
  : null;
const sharedOnly = args.includes("--shared-only");

const docgen = spawnSync(
  "cargo",
  ["run", "-q", "-p", "functor-docgen", "--", "--format", "json"],
  { encoding: "utf8", maxBuffer: 64 << 20, stdio: ["ignore", "pipe", "inherit"] },
);
if (docgen.status !== 0) process.exit(docgen.status ?? 1);
const modules = JSON.parse(docgen.stdout).modules.filter((m) => !only || only.has(m.name));

function funFiles(dir) {
  let entries;
  try {
    entries = readdirSync(dir, { withFileTypes: true });
  } catch {
    return [];
  }
  return entries.flatMap((e) => {
    const path = join(dir, e.name);
    if (e.isDirectory()) return e.name === "node_modules" || e.name === "dist" ? [] : funFiles(path);
    // The generated asset manifest is not a caller.
    return e.name.endsWith(".fun") && e.name !== "assets.fun" ? [path] : [];
  });
}

const uses = new Map();
for (const file of USAGE_ROOTS.flatMap(funFiles)) {
  for (const [ref] of readFileSync(file, "utf8").matchAll(/\b[A-Z]\w*\.\w+/g)) {
    uses.set(ref, (uses.get(ref) ?? 0) + 1);
  }
}

const signature = (item) => item.declaration.replace(/\s+/g, " ").replace(/^(let|type) \w+ ?[:=]? ?/, "");
const byName = new Map();

for (const m of modules) {
  if (!sharedOnly) console.log(`\n## ${m.name}  (${m.group} / ${m.category})`);
  for (const item of m.items) {
    const n = uses.get(item.qualified_name) ?? 0;
    if (!sharedOnly) {
      console.log(`${String(n).padStart(5)}  ${item.kind === "type" ? "type " : ""}${item.name} : ${signature(item)}`);
    }
    if (item.kind === "value") {
      if (!byName.has(item.name)) byName.set(item.name, []);
      byName.get(item.name).push({ module: m.name, sig: signature(item), n });
    }
  }
}

console.log("\n## Names shared across modules");
for (const [name, defs] of [...byName].sort(([a], [b]) => a.localeCompare(b))) {
  if (defs.length < 2) continue;
  // `!=` marks a name whose signatures differ in shape once the module's own
  // type is normalised — the cheap first filter, not a verdict.
  const shapes = new Set(defs.map((d) => d.sig.replace(new RegExp(`\\b${d.module}\\.t\\b`, "g"), "t")));
  console.log(`\n${name}${shapes.size > 1 ? "  !=" : ""}`);
  for (const d of defs) console.log(`${String(d.n).padStart(5)}  ${d.module}.${name} : ${d.sig}`);
}
