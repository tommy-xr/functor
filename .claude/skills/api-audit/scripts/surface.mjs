#!/usr/bin/env node
// Print the Functor Lang API surface as audit-ready text: one line per public
// item with its usage count, then every value name that two or more modules
// share, signatures side by side (where divergence shows up).
//
//   node .claude/skills/api-audit/scripts/surface.mjs [--module Scene,Sprite] [--shared-only]

import { spawnSync } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("../../../../", import.meta.url));

// Where real callers live. Usage is a text match on `Module.name` outside `//`
// comments, so a call through `open Module` is not counted: treat 0 as "check
// by hand", not "dead".
const USAGE_ROOTS = ["examples", "cli/templates", "site/examples", "functor-prelude/stdlib"];

const args = process.argv.slice(2);
let only = null;
if (args.includes("--module")) {
  const value = args[args.indexOf("--module") + 1];
  if (!value || value.startsWith("--")) {
    console.error("--module needs a comma-separated list, e.g. --module Scene,Sprite");
    process.exit(2);
  }
  only = new Set(value.split(","));
}
const sharedOnly = args.includes("--shared-only");

const docgen = spawnSync(
  "cargo",
  ["run", "-q", "-p", "functor-docgen", "--", "--format", "json"],
  { cwd: ROOT, encoding: "utf8", maxBuffer: 64 << 20, stdio: ["ignore", "pipe", "inherit"] },
);
if (docgen.status !== 0) process.exit(docgen.status ?? 1);
const all = JSON.parse(docgen.stdout).modules;
const unknown = only && [...only].filter((name) => !all.some((m) => m.name === name));
if (unknown?.length) {
  console.error(`unknown module(s): ${unknown.join(", ")}`);
  process.exit(2);
}
const modules = all.filter((m) => !only || only.has(m.name));

function funFiles(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const path = join(dir, e.name);
    if (e.isDirectory()) return e.name === "node_modules" || e.name === "dist" ? [] : funFiles(path);
    // The generated asset manifest is not a caller.
    return e.name.endsWith(".fun") && e.name !== "assets.fun" ? [path] : [];
  });
}

const uses = new Map();
for (const file of USAGE_ROOTS.flatMap((root) => funFiles(join(ROOT, root)))) {
  const code = readFileSync(file, "utf8").replace(/\/\/.*$/gm, "");
  for (const [ref] of code.matchAll(/\b[A-Z]\w*\.\w+/g)) {
    uses.set(ref, (uses.get(ref) ?? 0) + 1);
  }
}

// `impure[physics]\nlet pose : (tag) => pose` → `(tag) => pose [impure:physics]`;
// an opaque `type t` → `opaque`.
function signature(item) {
  const flat = item.declaration.replace(/\s+/g, " ");
  const impure = flat.match(/^impure\[([^\]]*)\] /);
  const sig = flat.slice(impure ? impure[0].length : 0).replace(/^(let|type) \w+(<[^>]*>)? ?[:=]? ?/, "");
  return (sig || "opaque") + (impure ? ` [impure:${impure[1]}]` : "");
}

// Unit sugar (`90deg`, `45deg * 2.0`) never appears as `Module.name`.
const count = (item) =>
  item.kind.startsWith("unit") ? "    -" : String(uses.get(item.qualified_name) ?? 0).padStart(5);

const byName = new Map();
for (const m of modules) {
  if (!sharedOnly) console.log(`\n## ${m.name}  (${m.group} / ${m.category})`);
  for (const item of m.items) {
    if (!sharedOnly) {
      console.log(`${count(item)}  ${item.kind === "type" ? "type " : ""}${item.name} : ${signature(item)}`);
    }
    if (item.kind === "value") {
      if (!byName.has(item.name)) byName.set(item.name, []);
      byName.get(item.name).push({ module: m.name, sig: signature(item), n: count(item) });
    }
  }
}

console.log("\n## Value names shared across modules");
for (const [name, defs] of [...byName].sort(([a], [b]) => a.localeCompare(b))) {
  if (defs.length < 2) continue;
  // `!=` marks signatures that differ: the cheap first filter, not a verdict.
  const shapes = new Set(defs.map((d) => d.sig.replace(/ \[impure:[^\]]*\]$/, "")));
  console.log(`\n${name}${shapes.size > 1 ? "  !=" : ""}`);
  for (const d of defs) console.log(`${d.n}  ${d.module}.${name} : ${d.sig}`);
}
