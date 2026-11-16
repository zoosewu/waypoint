import { test, expect } from "@playwright/test";

test("context switches preserve global windows and ignore duplicate events", async ({ page }) => {
  await page.addInitScript(() => {
    const state = (window as any).__switchTest = {
      active: "a", calls: [] as { cmd: string; args: any }[],
      callbacks: {} as Record<number, (event: any) => unknown>, listeners: {} as Record<string, number>, nextId: 0,
    };
    (window as any).__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: "list" }, currentWebview: { label: "list", windowLabel: "list" } },
      invoke: async (cmd: string, args: any) => {
        state.calls.push({ cmd, args });
        if (cmd === "get_active_context") return state.active;
        if (cmd === "list_notes") return [];
        if (cmd === "load_session") return { openContextNotes: [`local-${args.contextId}`], openGlobalNotes: ["global"] };
        if (cmd === "plugin:event|listen") { state.listeners[args.event] = args.handler; return 0; }
        return null;
      },
      transformCallback: (fn: (event: any) => unknown) => { const id = ++state.nextId; state.callbacks[id] = fn; return id; },
      unregisterCallback: () => {}, convertFileSrc: (s: string) => s,
    };
  });
  await page.goto("/#view=list");
  await expect.poll(() => page.evaluate(() => Boolean((window as any).__switchTest.listeners["waypoint://active-context-changed"]))).toBe(true);
  await page.evaluate(async () => {
    const state = (window as any).__switchTest;
    state.calls = [];
    state.active = "b";
    await state.callbacks[state.listeners["waypoint://active-context-changed"]]({ payload: "b" });
  });
  const calls = await page.evaluate(() => (window as any).__switchTest.calls as { cmd: string; args: any }[]);
  expect(calls.filter(call => call.cmd === "cmd_close_note_window").map(call => call.args.noteId)).toEqual(["local-a"]);
  expect(calls.filter(call => call.cmd === "cmd_open_note_window").map(call => call.args.noteId)).toEqual(["local-b"]);
  expect(calls.find(call => call.cmd === "save_session")?.args.sess.openGlobalNotes).toEqual(["global"]);
  await page.evaluate(async () => {
    const state = (window as any).__switchTest;
    state.calls = [];
    await state.callbacks[state.listeners["waypoint://active-context-changed"]]({ payload: "b" });
  });
  const duplicateCalls = await page.evaluate(() => (window as any).__switchTest.calls as { cmd: string }[]);
  expect(duplicateCalls.some(call => ["save_session", "cmd_close_note_window", "cmd_open_note_window"].includes(call.cmd))).toBe(false);

  // A stale event for another context must not close/reopen the current windows.
  await page.evaluate(async () => {
    const state = (window as any).__switchTest;
    state.calls = [];
    await state.callbacks[state.listeners["waypoint://active-context-changed"]]({ payload: "c" });
  });
  const staleCalls = await page.evaluate(() => (window as any).__switchTest.calls as { cmd: string }[]);
  expect(staleCalls.some(call => ["cmd_close_note_window", "cmd_open_note_window"].includes(call.cmd))).toBe(false);
});
