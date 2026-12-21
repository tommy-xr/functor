// The `functor` CLI the e2e and demo scripts drive: `FUNCTOR_BIN` if set (e.g. a
// shared CARGO_TARGET_DIR's build), else this checkout's `target/<profile>/functor`.
// A relative `FUNCTOR_BIN` is made absolute against cwd, so a later `cwd:` can't move it.
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";

export function functorBin(profile = "debug") {
  const bin = process.env.FUNCTOR_BIN;
  return bin ? resolve(bin) : fileURLToPath(new URL(`../target/${profile}/functor`, import.meta.url));
}
