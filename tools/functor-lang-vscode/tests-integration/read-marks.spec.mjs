// E2E: the editor marks each call that reads host state with a `!`, with the
// class and the path to the read on hover.
import path from "node:path";
import { fileURLToPath } from "node:url";

import { test, expect, openFile } from "./baseTest.mjs";

test.use({
  projectDir: path.join(path.dirname(fileURLToPath(import.meta.url)), "reads"),
});

test("calls that read host state are marked", async ({ workbox }) => {
  await openFile(workbox, "game.fun");
  const editor = workbox.locator(".monaco-editor").first();
  const line = (text) => editor.locator(".view-line").filter({ hasText: text }).first();
  await workbox.screenshot({ path: test.info().outputPath("opened.png") });

  for (const marked of [
    'World.load!("level.bin")', // file, in a sibling module
    "Physics.position!(player)", // physics, directly
    "height!() < 1.0", // through a helper
    "grounded!()", // through two
    'Ui.button!("Jump", Jump)', // ui
  ]) {
    await expect(line(marked)).toBeVisible({ timeout: 30_000 });
  }
  // Pure calls and effects aren't.
  for (const plain of ['Physics.tag("player")', "Physics.applyImpulse(player"]) {
    await expect(line(plain)).toBeVisible();
  }
  await workbox.screenshot({ path: test.info().outputPath("marks.png") });

  // Hover the mark after `grounded`.
  await line("grounded!()").getByText("!", { exact: true }).first().hover();
  const hover = workbox.locator(".monaco-hover").filter({ hasText: "reads physics" }).first();
  await expect(hover).toContainText(
    "reads physics (the live physics world): grounded → height → Physics.position"
  );
  await workbox.screenshot({ path: test.info().outputPath("hover.png") });

  // Once `height` reads nothing, its callers lose their marks.
  await line("let height").click();
  await workbox.keyboard.press("Home");
  await workbox.keyboard.press("Shift+End");
  await workbox.keyboard.type("let height = () => 0.5");
  await expect(line("height() < 1.0")).toBeVisible({ timeout: 15_000 });
  await expect(line("if grounded()")).toBeVisible();
  await expect(line('World.load!("level.bin")')).toBeVisible();
});
