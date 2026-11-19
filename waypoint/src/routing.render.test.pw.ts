import { test, expect } from "@playwright/test";
import { readFileSync } from "node:fs";

test("help startup does not download the note editor", async ({ page }) => {
  const scripts: string[] = [];
  page.on("request", request => {
    if (request.resourceType() === "script") scripts.push(request.url());
  });
  await page.goto("/#view=help");
  await expect(page.getByText("Waypoint — 使用說明")).toBeVisible();
  const manifest = JSON.parse(readFileSync(".svelte-kit/output/client/.vite/manifest.json", "utf8"));
  for (const component of ["src/windows/NoteWindow.svelte", "src/windows/note/Editor.svelte"]) {
    expect(scripts.some(url => url.endsWith(manifest[component].file))).toBe(false);
  }
});

for (const hash of ["#view=invalid", "#view=note"]) {
  test(`incomplete route renders list: ${hash}`, async ({ page }) => {
    await page.goto(`/${hash}`);
    await expect(page.getByText("WAYPOINT", { exact: true })).toBeVisible();
  });
}
