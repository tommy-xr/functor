// The built site on a port of its own, and a browser to picture it with.
import { chromium } from "@playwright/test";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("../../..", import.meta.url));

export const openSite = async () => {
  // The system picks the port: a fixed one may be another checkout's site.
  const server = spawn("node", ["site/serve.mjs", "--port", "0"], {
    cwd: ROOT,
    stdio: ["ignore", "pipe", "inherit"],
  });
  process.on("exit", () => server.kill());
  const base = await new Promise((resolve, reject) => {
    let said = "";
    server.stdout.on("data", (chunk) => {
      const url = (said += chunk).match(/http:\/\/127\.0\.0\.1:\d+/);
      if (url) resolve(url[0]);
    });
    server.on("exit", () => reject(new Error("the site server stopped")));
  });
  // The GPU where there is one: software WebGL is too slow for some scenes.
  const browser = await chromium.launch({
    args: process.platform === "darwin" ? ["--use-angle=metal", "--enable-gpu"] : [],
  });
  return { base, browser };
};
