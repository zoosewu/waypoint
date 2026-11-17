import { test, expect, type Page } from "@playwright/test";

async function mockContexts(page: Page) {
  await page.addInitScript(() => {
    const state = (window as any).__contextTest = {
      active: "old", failRename: true, failAlias: true, calls: [] as { cmd: string; args: any }[], next: 0,
      callbacks: {} as Record<number, (event: any) => unknown>, listeners: {} as Record<string, number>,
      fire(event: string, payload?: unknown) { return this.callbacks[this.listeners[event]]?.({ payload }); },
    };
    (window as any).__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: "list" }, currentWebview: { label: "list", windowLabel: "list" } },
      invoke: async (cmd: string, args: any) => {
        state.calls.push({ cmd, args });
        if (cmd === "plugin:event|listen") { state.listeners[args.event] = args.handler; return args.handler; }
        if (cmd === "get_active_context") return state.active;
        if (cmd === "list_contexts") return ["old", "target"];
        if (cmd === "list_note_summaries") return args.contextId ? [{ id: args.contextId === "target" ? "target-note" : "x", contextId: args.contextId, title: args.contextId === "target" ? "Target note" : "Source note" }] : [];
        if (cmd === "load_session") return { openContextNotes: args.contextId === "target" ? ["target-note"] : ["x"], openGlobalNotes: [] };
        if (cmd === "cmd_restore_note_window") return true;
        if (cmd === "rename_context") {
          if (state.failRename) throw { InvalidSettings: "目標 context 已存在" };
          state.active = args.newId;
          void state.fire("waypoint://context-renamed", { oldId: args.oldId, newId: args.newId });
        }
        if (cmd === "set_context_alias") {
          if (state.failAlias) throw { InvalidSettings: "Context 對應不可形成循環" };
          state.active = args.toContext;
          void state.fire("waypoint://context-config-changed");
        }
        return null;
      },
      transformCallback: (fn: (event: any) => unknown) => { const id = ++state.next; state.callbacks[id] = fn; return id; },
      unregisterCallback: () => {}, convertFileSrc: (value: string) => value,
    };
  });
  await page.goto("/#view=list");
  await expect.poll(() => page.evaluate(() => (window as any).__contextTest.calls.some((call: any) => call.cmd === "cmd_restore_note_window"))).toBe(true);
  await page.locator(".section-header").filter({ hasText: "old 筆記" }).click({ button: "right" });
  await expect(page.getByRole("button", { name: "重新命名", exact: true })).toBeEnabled();
}

test("failed context rename preserves input, then renames without rebuilding note windows", async ({ page }) => {
  await mockContexts(page);
  await page.getByRole("button", { name: "重新命名", exact: true }).click();
  const input = page.locator(".context-menu input");
  await input.fill("工作 & Notes");
  await input.press("Enter");
  await expect(page.getByRole("alert")).toContainText("目標 context 已存在");
  await expect(input).toHaveValue("工作 & Notes");
  await expect(input).toBeEnabled();
  await page.evaluate(() => { const state = (window as any).__contextTest; state.failRename = false; state.calls = []; });
  await input.press("Enter");
  await expect(page.locator(".section-header").filter({ hasText: "工作 & Notes 筆記" })).toBeVisible();
  await expect(page.locator('.note-item[data-note-id="x"]')).toContainText("Source note");
  const calls = await page.evaluate(() => (window as any).__contextTest.calls as { cmd: string; args: any }[]);
  expect(calls.filter(call => call.cmd === "rename_context").map(call => call.args)).toEqual([{ oldId: "old", newId: "工作 & Notes" }]);
  expect(calls.some(call => ["cmd_suspend_note_windows", "cmd_close_note_window", "cmd_restore_note_window"].includes(call.cmd))).toBe(false);
});

test("alias errors remain editable and a successful alias refreshes the active context", async ({ page }) => {
  await mockContexts(page);
  await page.getByRole("button", { name: "對應到現有 context...", exact: true }).click();
  await page.locator(".alias-select").selectOption("target");
  await page.getByRole("button", { name: "確認", exact: true }).click();
  await expect(page.getByRole("alert")).toContainText("不可形成循環");
  await expect(page.locator(".alias-select")).toHaveValue("target");
  await page.evaluate(() => { (window as any).__contextTest.failAlias = false; });
  await page.getByRole("button", { name: "確認", exact: true }).click();
  await expect(page.locator(".section-header").filter({ hasText: "target 筆記" })).toBeVisible();
  await expect(page.getByText("Target note", { exact: true })).toBeVisible();
  await expect(page.getByRole("alert")).toHaveCount(0);
});
