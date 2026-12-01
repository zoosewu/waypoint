import { test, expect } from "@playwright/test";

test("title events update only the matching context without rereading note files", async ({ page }) => {
  await page.addInitScript(() => {
    const state = (window as any).__listTest = {
      reads: 0, fullReads: 0, opens: [] as any[], callbacks: {} as Record<number, (event: any) => void>,
      listeners: {} as Record<string, number>, nextId: 0,
    };
    (window as any).__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: "list" }, currentWebview: { label: "list", windowLabel: "list" } },
      invoke: async (cmd: string, args: any) => {
        if (cmd === "get_active_context") return "editor";
        if (cmd === "list_note_summaries") {
          state.reads++;
          return [{ id: args.contextId ? "local" : "global", contextId: args.contextId,
            title: args.contextId ? "Local title" : "Global title" }];
        }
        if (cmd === "list_notes" || cmd === "read_note") { state.fullReads++; throw new Error("list must only use summaries"); }
        if (cmd === "cmd_open_note_window") state.opens.push(args);
        if (cmd === "load_session") return { openContextNotes: [], openGlobalNotes: [] };
        if (cmd === "plugin:event|listen") { state.listeners[args.event] = args.handler; return 0; }
        return null;
      },
      transformCallback: (fn: (event: any) => void) => { const id = ++state.nextId; state.callbacks[id] = fn; return id; },
      unregisterCallback: () => {}, convertFileSrc: (s: string) => s,
    };
  });
  await page.goto("/#view=list");
  await expect(page.getByText("Local title", { exact: true })).toBeVisible();
  await expect.poll(() => page.evaluate(() => Boolean((window as any).__listTest.listeners["waypoint://note-title-changed"]))).toBe(true);
  async function rename(contextId: string | null, noteId: string, title: string) {
    await page.evaluate(payload => {
      const state = (window as any).__listTest;
      state.callbacks[state.listeners["waypoint://note-title-changed"]]({ payload });
    }, { contextId, noteId, title });
  }
  await rename("other", "local", "Wrong context");
  await expect(page.getByText("Local title", { exact: true })).toBeVisible();
  await rename("editor", "local", "Updated local");
  await rename(null, "global", "Updated global");
  await expect(page.getByText("Updated local", { exact: true })).toBeVisible();
  await expect(page.getByText("Updated global", { exact: true })).toBeVisible();
  expect(await page.evaluate(() => (window as any).__listTest.reads)).toBe(2);
  await page.locator('.note-item[data-note-id="local"]').click();
  expect(await page.evaluate(() => (window as any).__listTest.opens)).toEqual([{ noteId: "local", contextId: "editor" }]);
  expect(await page.evaluate(() => (window as any).__listTest.fullReads)).toBe(0);
});
