// Fetch the Khronos OpenXR loader the Quest APK bundles (gitignored; without
// it the app aborts at launch). An existing loader is left alone, so a
// hand-placed one (e.g. Meta's) survives. `npm run build:oculus:apk` runs
// this first; the pin below is the only one (CI builds through that script).
//
// Usage: node scripts/fetch-openxr-loader.mjs

import { copyFile, mkdtemp, rename, rm, stat, writeFile } from "node:fs/promises";
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const VERSION = "1.1.61";
const SHA256 = "7e37e8e748b8b6cd636bf5464c70332a4390a635909de873d77c854d5a1e95bd";
const AAR = `openxr_loader_for_android-${VERSION}.aar`;
const AAR_URL = `https://repo1.maven.org/maven2/org/khronos/openxr/openxr_loader_for_android/${VERSION}/${AAR}`;
const MEMBER = "jni/arm64-v8a/libopenxr_loader.so";

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const libDir = path.join(root, "runtime/functor-runtime-oculus/lib/arm64-v8a");
const dest = path.join(libDir, "libopenxr_loader.so");

if (await stat(dest).catch(() => null)) process.exit(0);

const tmp = await mkdtemp(path.join(os.tmpdir(), "openxr-loader-"));
try {
  const res = await fetch(AAR_URL);
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  const bytes = Buffer.from(await res.arrayBuffer());
  const actual = createHash("sha256").update(bytes).digest("hex");
  if (actual !== SHA256) throw new Error(`sha256 mismatch: expected ${SHA256}, got ${actual}`);
  const aar = path.join(tmp, AAR);
  await writeFile(aar, bytes);
  // System `unzip` (present on macOS and the Linux CI images).
  execFileSync("unzip", ["-q", "-j", aar, MEMBER, "-d", tmp]);
  // Copy beside the target, then rename: an interrupted run leaves no partial loader.
  const staged = path.join(libDir, ".libopenxr_loader.tmp.so");
  await copyFile(path.join(tmp, path.basename(MEMBER)), staged);
  await rename(staged, dest);
  console.log(`fetched OpenXR loader ${VERSION} -> ${path.relative(root, dest)}`);
} catch (e) {
  console.error(`error: could not fetch the OpenXR loader from ${AAR_URL}: ${e.cause?.message ?? e.message}
The APK would abort at launch without it. Place one by hand:
  curl -fLO ${AAR_URL} &&
  echo "${SHA256}  ${AAR}" | shasum -a 256 -c &&
  unzip -j ${AAR} ${MEMBER} -d ${path.relative(process.cwd(), libDir) || "."}`);
  process.exitCode = 1;
} finally {
  await rm(tmp, { recursive: true, force: true });
}
