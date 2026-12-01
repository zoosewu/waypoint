import { test, expect, type Page } from "@playwright/test";

async function mockList(page: Page) {
  await page.addInitScript(() => {
    const state = (window as any).__operationTest = { failRename: true, renameCalls: 0, contextReads: 0, created: false };
    const note = { id: "x", contextId: null, title: "Original" };
    (window as any).__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: "list" }, currentWebview: { label: "list", windowLabel: "list" } },
      invoke: async (command: string, args: any) => {
        if (command === "get_active_context") return null;
        if (command === "list_note_summaries") return state.created ? [note, { ...note, id: "new", title: "New Note" }] : [note];
        if (command === "load_session") return { openContextNotes: [], openGlobalNotes: [] };
        if (command === "list_contexts") { state.contextReads++; return []; }
        if (command === "create_note") { state.created = true; return { ...note, id: "new", title: "New Note" }; }
        if (command === "set_note_order") throw { Io: "order is read-only" };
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
  expect(await page.evaluate(() => (window as any).__operationTest.contextReads)).toBe(0);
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
  expect(await page.evaluate(() => (window as any).__operationTest.contextReads)).toBe(1);
});

test("a global note is still listed when creation succeeds and ordering fails", async ({ page }) => {
  await mockList(page);
  await page.getByTitle("新增全域筆記").click();
  await expect(page.getByRole("alert")).toContainText("筆記已新增");
  await expect(page.getByRole("alert")).toContainText("order is read-only");
  await expect(page.locator('[data-note-id="new"]')).toHaveCount(1);
  await page.locator('[data-note-id="new"]').dragTo(page.locator('[data-note-id="x"]'));
  await expect(page.getByRole("alert")).toContainText("儲存排序失敗");
  await expect(page.locator(".note-item .title")).toHaveText(["Original", "New Note"]);
});
