// The `functor` CLI the e2e and demo scripts drive: `FUNCTOR_BIN` if set (e.g. a
// shared CARGO_TARGET_DIR's build), else this checkout's `target/<profile>/functor`.
import { fileURLToPath } from "node:url";

export function functorBin(profile = "debug") {
  return process.env.FUNCTOR_BIN ?? fileURLToPath(new URL(`../target/${profile}/functor`, import.meta.url));
}
