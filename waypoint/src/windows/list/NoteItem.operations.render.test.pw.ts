import { test, expect, type Page } from "@playwright/test";

async function mockList(page: Page) {
  await page.addInitScript(() => {
    const state = (window as any).__operationTest = { failRename: true, renameCalls: 0 };
    const note = { id: "x", contextId: null, title: "Original", content: "# Original\nbody", settings: {} };
    (window as any).__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: "list" }, currentWebview: { label: "list", windowLabel: "list" } },
      invoke: async (command: string, args: any) => {
        if (command === "get_active_context") return null;
        if (command === "list_notes") return [{ ...note }];
        if (command === "load_session") return { openContextNotes: [], openGlobalNotes: [] };
        if (command === "list_contexts") return [];
        if (command === "rename_note") {
          state.renameCalls++;
          if (state.failRename) throw { Io: "read denied" };
          note.title = args.newTitle;
        }
        if (command === "duplicate_note") throw { Io: "source is unreadable" };
        return null;
      },
      transformCallback: () => 0, unregisterCallback: () => {}, convertFileSrc: (value: string) => value,
    };
  });
  await page.goto("/#view=list");
  await expect(page.locator('.note-item[data-note-id="x"]')).toBeVisible();
}

test("rename failure preserves editable input and can be retried without duplicate requests", async ({ page }) => {
  await mockList(page);
  await page.locator('.note-item[data-note-id="x"]').click({ button: "right" });
  await page.getByRole("button", { name: "重新命名…", exact: true }).click();
  const input = page.locator(".rename-input");
  await input.click();
  await input.fill("Recovered title");
  await input.press("Enter");
  await expect(page.getByRole("alert")).toContainText("read denied");
  await expect(input).toBeEnabled();
  await expect(input).toHaveValue("Recovered title");
  expect(await page.evaluate(() => (window as any).__operationTest.renameCalls)).toBe(1);
  await page.evaluate(() => { (window as any).__operationTest.failRename = false; });
  await input.press("Enter");
  await expect(page.locator(".note-item .title")).toHaveText("Recovered title");
  await expect(page.getByRole("alert")).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).__operationTest.renameCalls)).toBe(2);
});

test("copy errors are visible and do not create a blank copy in the list", async ({ page }) => {
  await mockList(page);
  await page.locator('.note-item[data-note-id="x"]').click({ button: "right" });
  await page.getByRole("button", { name: "複製到 ▸", exact: true }).click();
  await page.getByRole("button", { name: "🌐 全域", exact: true }).click();
  await expect(page.getByRole("alert")).toContainText("source is unreadable");
  await expect(page.locator(".context-menu")).toHaveCount(0);
  await expect(page.locator(".note-item")).toHaveCount(1);
  await expect(page.locator(".note-item .title")).toHaveText("Original");
});
