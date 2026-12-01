import { test, expect } from "@playwright/test";

test("context switches preserve global windows and ignore duplicate events", async ({ page }) => {
  await page.addInitScript(() => {
    const state = (window as any).__switchTest = {
      active: "a", calls: [] as { cmd: string; args: any }[],
      failSuspend: false, failExit: false, failCollapse: false,
      callbacks: {} as Record<number, (event: any) => unknown>, listeners: {} as Record<string, number>, nextId: 0,
    };
    (window as any).__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: "list" }, currentWebview: { label: "list", windowLabel: "list" } },
      invoke: async (cmd: string, args: any) => {
        state.calls.push({ cmd, args });
        if (cmd === "get_active_context") return state.active;
        if (cmd === "cmd_suspend_note_windows" && state.failSuspend) throw new Error("disk full");
        if (cmd === "cmd_exit_app_with_flush" && state.failExit) throw new Error("save timed out");
        if (cmd === "cmd_collapse_all" && state.failCollapse) throw new Error("session read-only");
        if (cmd === "list_note_summaries") return [];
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
  expect(calls.filter(call => call.cmd === "load_session").map(call => call.args)).toEqual([{ contextId: "b", includeGlobals: false }]);
  expect(calls.filter(call => call.cmd === "cmd_suspend_note_windows").map(call => call.args.noteIds)).toEqual([["local-a"]]);
  expect(calls.some(call => call.cmd === "cmd_close_note_window")).toBe(false);
  expect(calls.filter(call => call.cmd === "cmd_restore_note_window").map(call => call.args.noteId)).toEqual(["local-b"]);
  expect(calls.some(call => call.cmd === "save_session")).toBe(false);
  expect(calls.find(call => call.cmd === "cmd_suspend_note_windows")?.args).toMatchObject({ sourceContext: "a", expectedTarget: "b" });
  const betweenWindows = calls.slice(calls.findIndex(call => call.cmd === "cmd_suspend_note_windows") + 1,
    calls.findIndex(call => call.cmd === "cmd_restore_note_window"));
  expect(betweenWindows.filter(call => call.cmd === "get_active_context")).toHaveLength(1);
  await page.evaluate(async () => {
    const state = (window as any).__switchTest;
    state.calls = [];
    await state.callbacks[state.listeners["waypoint://active-context-changed"]]({ payload: "b" });
  });
  const duplicateCalls = await page.evaluate(() => (window as any).__switchTest.calls as { cmd: string }[]);
  expect(duplicateCalls.some(call => ["save_session", "cmd_suspend_note_windows", "cmd_restore_note_window"].includes(call.cmd))).toBe(false);

  // A stale event for another context must not close/reopen the current windows.
  await page.evaluate(async () => {
    const state = (window as any).__switchTest;
    state.calls = [];
    await state.callbacks[state.listeners["waypoint://active-context-changed"]]({ payload: "c" });
  });
  const staleCalls = await page.evaluate(() => (window as any).__switchTest.calls as { cmd: string }[]);
  expect(staleCalls.some(call => ["cmd_suspend_note_windows", "cmd_restore_note_window"].includes(call.cmd))).toBe(false);

  await page.evaluate(async () => {
    const state = (window as any).__switchTest;
    state.calls = [];
    state.active = "d";
    state.failSuspend = true;
    await state.callbacks[state.listeners["waypoint://active-context-changed"]]({ payload: "d" });
  });
  await expect(page.getByRole("alert")).toContainText("disk full");
  expect(await page.evaluate(() => (window as any).__switchTest.calls.some((call: any) => call.cmd === "cmd_restore_note_window"))).toBe(false);
  await page.evaluate(() => { (window as any).__switchTest.failSuspend = false; });
  await page.getByRole("button", { name: "重試", exact: true }).click();
  await expect(page.getByRole("alert")).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => (window as any).__switchTest.calls.some((call: any) => call.cmd === "cmd_restore_note_window" && call.args.noteId === "local-d"))).toBe(true);

  await page.evaluate(() => { (window as any).__switchTest.calls = []; (window as any).__switchTest.failExit = true; });
  await page.getByTitle("結束 Waypoint", { exact: true }).click();
  await expect(page.getByRole("alert")).toContainText("save timed out");
  expect(await page.evaluate(() => (window as any).__switchTest.calls.some((call: any) => call.cmd === "cmd_exit_app"))).toBe(false);

  await page.evaluate(() => { (window as any).__switchTest.calls = []; (window as any).__switchTest.failCollapse = true; });
  await page.getByTitle("收起全部", { exact: true }).click();
  await expect(page.getByRole("alert")).toContainText("session read-only");
  expect(await page.evaluate(() => (window as any).__switchTest.calls.some((call: any) => call.cmd === "save_session"))).toBe(false);
  await page.evaluate(() => { (window as any).__switchTest.failCollapse = false; });
  await page.getByRole("button", { name: "重試", exact: true }).click();
  await expect(page.getByRole("alert")).toHaveCount(0);
});
