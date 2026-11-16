import { test, expect, type Page } from "@playwright/test";

async function mockNote(page: Page) {
  await page.addInitScript(() => {
    const state = (window as any).__saveTest = {
      writes: [] as string[], closed: false, hold: false, fail: false,
      release: null as (() => void) | null,
    };
    (window as any).__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: "note-x" }, currentWebview: { label: "note-x", windowLabel: "note-x" } },
      invoke: async (cmd: string, args: any) => {
        if (cmd === "read_note") return {
          id: "x", contextId: null, title: "Original", content: "# Original\nbody",
          settings: { fontSize: 14, opacity: 1, hotkey: null, windowBounds: null, passthrough: false },
        };
        if (cmd === "save_content") {
          state.writes.push(args.content);
          if (state.fail) throw new Error("disk full");
          if (state.hold) {
            state.hold = false;
            await new Promise<void>(resolve => { state.release = resolve; });
          }
        }
        if (cmd === "cmd_close_note_window") state.closed = true;
        if (cmd === "get_transparent_includes_text") return true;
        return null;
      },
      transformCallback: () => 0, unregisterCallback: () => {}, convertFileSrc: (s: string) => s,
    };
  });
  await page.goto("/#view=note&noteId=x");
  await expect(page.locator(".tiptap-editor")).toBeVisible();
  // Allow the initial editor transaction to settle before exercising writes.
  await page.waitForTimeout(250);
}

test("closing waits for an in-flight save and then persists the newest title", async ({ page }) => {
  await mockNote(page);
  await page.evaluate(() => { (window as any).__saveTest.hold = true; (window as any).__saveTest.writes = []; });
  await page.locator(".title-input").fill("First");
  await expect.poll(() => page.evaluate(() => (window as any).__saveTest.writes.length)).toBe(1);
  await page.locator(".title-input").fill("Latest");
  await page.getByTitle("儲存並關閉", { exact: true }).click();
  expect(await page.evaluate(() => (window as any).__saveTest.closed)).toBe(false);
  expect(await page.evaluate(() => (window as any).__saveTest.writes.length)).toBe(1);
  await page.evaluate(() => (window as any).__saveTest.release());
  await expect.poll(() => page.evaluate(() => (window as any).__saveTest.closed)).toBe(true);
  const writes = await page.evaluate(() => (window as any).__saveTest.writes as string[]);
  expect(writes).toHaveLength(2);
  expect(writes[1]).toContain("# Latest");
  expect(writes[1]).toContain("body");
});

test("save failure stays visible and a later edit retries successfully", async ({ page }) => {
  await mockNote(page);
  await page.evaluate(() => { (window as any).__saveTest.fail = true; });
  await page.locator(".title-input").fill("Unsaved");
  await expect(page.getByRole("alert")).toContainText("儲存失敗");
  await page.evaluate(() => { (window as any).__saveTest.fail = false; });
  await page.locator(".title-input").fill("Recovered");
  await expect(page.getByRole("alert")).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => (window as any).__saveTest.writes.at(-1))).toContain("# Recovered");
});

test("editor keeps underline formatting without duplicate extensions", async ({ page }) => {
  const warnings: string[] = [];
  page.on("console", message => { if (message.type() === "warning") warnings.push(message.text()); });
  await mockNote(page);
  const html = await page.evaluate(() => {
    const editor = (window as any).__waypointTiptapEditor;
    editor.commands.setContent("<p><u>underlined</u></p>");
    return editor.getHTML() as string;
  });
  expect(html).toContain("<u>underlined</u>");
  expect(warnings.some(message => message.includes("Duplicate extension names"))).toBe(false);
});
