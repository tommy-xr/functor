// Build the Quest APK, then allow plain http in its manifest: a web page
// (`Frame.withWebPage`) from a dev server is http, which Android refuses
// unless the manifest says so, and cargo-apk has no field for it.
//
// Usage: node scripts/build-oculus-apk.mjs [cargo apk build's options, e.g. --release]
// The APK is signed as cargo-apk signs it: by CARGO_APK_DEV_KEYSTORE, or for a
// release build CARGO_APK_RELEASE_KEYSTORE, else by Android's debug key.

import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const options = process.argv.slice(2);
const sdk = process.env.ANDROID_HOME || "/opt/homebrew/share/android-sdk";
const env = {
  ...process.env,
  ANDROID_HOME: sdk,
  ANDROID_NDK_ROOT: process.env.ANDROID_NDK_ROOT || path.join(sdk, "ndk/24.0.8215888"),
  CARGO_TARGET_DIR: path.join(root, "target-android"),
};
const run = (command, args, cwd = root) => execFileSync(command, args, { cwd, env, stdio: ["ignore", "inherit", "inherit"] });

run("cargo", ["apk", "build", "--manifest-path", "runtime/functor-runtime-oculus/Cargo.toml", ...options]);

const release = options.includes("--release") || options.includes("-r");
const dir = path.join(env.CARGO_TARGET_DIR, release ? "release" : "debug", "apk");
const apk = path.join(dir, "functor_runtime_oculus.apk");
const manifest = path.join(dir, "AndroidManifest.xml");
const newest = readdirSync(path.join(sdk, "build-tools")).sort((a, b) => a.localeCompare(b, "en", { numeric: true })).at(-1);
const tool = (name) => path.join(sdk, "build-tools", newest, name);
const target = readFileSync(manifest, "utf8").match(/android:targetSdkVersion="(\d+)"/)[1];

const tmp = mkdtempSync(path.join(os.tmpdir(), "functor-apk-"));
try {
  const xml = readFileSync(manifest, "utf8").replace("<application ", '<application android:usesCleartextTraffic="true" ');
  if (!xml.includes("usesCleartextTraffic")) throw new Error("no <application> in the manifest");
  // aapt takes no other name.
  const source = path.join(tmp, "source", "AndroidManifest.xml");
  mkdirSync(path.dirname(source));
  writeFileSync(source, xml);
  // Compiled in an APK of its own, then put in place of the built one's.
  const compiled = path.join(tmp, "manifest.apk");
  const work = path.join(tmp, "work.apk");
  copyFileSync(apk, work);
  run(tool("aapt"), ["package", "-f", "-M", source, "-I", path.join(sdk, `platforms/android-${target}/android.jar`), "-F", compiled]);
  run("unzip", ["-q", compiled, "AndroidManifest.xml", "-d", tmp]);
  run(tool("aapt"), ["remove", work, "AndroidManifest.xml"]);
  run(tool("aapt"), ["add", work, "AndroidManifest.xml"], tmp);
  const aligned = path.join(tmp, "aligned.apk");
  run(tool("zipalign"), ["-p", "4", work, aligned]);
  const key = `CARGO_APK_${release ? "RELEASE" : "DEV"}_KEYSTORE`;
  const [store, password] = process.env[key]
    ? [process.env[key], `env:${key}_PASSWORD`]
    : [path.join(os.homedir(), ".android/debug.keystore"), "pass:android"];
  run(tool("apksigner"), ["sign", "--ks", store, "--ks-pass", password, "--v4-signing-enabled", "false", aligned]);
  copyFileSync(aligned, apk);
  rmSync(`${apk}.idsig`, { force: true });
} finally {
  rmSync(tmp, { recursive: true, force: true });
}
