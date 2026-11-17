import { test, expect } from "@playwright/test";

test("delete broadcasts do not trigger a second JavaScript close or rewrite", async ({ page }) => {
  await page.addInitScript(() => {
    const state = (window as any).__deleteTest = {
      calls: [] as string[], next: 0, callbacks: {} as Record<number, (event: any) => void>, listeners: {} as Record<string, number>,
      emit(event: string, payload: unknown) { this.callbacks[this.listeners[event]]?.({ payload }); },
    };
    (window as any).__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: "note-x" }, currentWebview: { label: "note-x", windowLabel: "note-x" } },
      invoke: async (cmd: string, args: any) => {
        state.calls.push(cmd);
        if (cmd === "plugin:event|listen") { state.listeners[args.event] = args.handler; return args.handler; }
        if (cmd === "read_note") return { id: "x", contextId: null, title: "Original", content: "# Original\nbody", settings: { fontSize: 14, opacity: 1, passthrough: false, windowBounds: null } };
        if (cmd === "cmd_note_ready") return true;
        if (cmd === "get_transparent_includes_text") return true;
        return null;
      },
      transformCallback: (fn: (event: any) => void) => { const id = ++state.next; state.callbacks[id] = fn; return id; },
      unregisterCallback: () => {}, convertFileSrc: (value: string) => value,
    };
  });
  await page.goto("/#view=note&noteId=x");
  await expect(page.locator(".note-window")).toHaveAttribute("data-ready", "true");
  await page.evaluate(() => {
    const state = (window as any).__deleteTest;
    state.calls = [];
    state.emit("waypoint://note-deleted", { noteId: "other", contextId: null });
    state.emit("waypoint://note-deleted", { noteId: "x", contextId: null });
  });
  await expect(page.locator(".title-input")).toHaveValue("Original");
  const calls = await page.evaluate(() => (window as any).__deleteTest.calls as string[]);
  expect(calls.some(cmd => ["save_content", "cmd_close_note_window", "plugin:window|close"].includes(cmd))).toBe(false);
});