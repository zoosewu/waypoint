import { test, expect, type Page } from "@playwright/test";

async function mockList(page: Page, holdInitial = false, failListen = false) {
  await page.addInitScript(({ holdInitial, failListen }) => {
    const state = (window as any).__listRace = {
      active: "a", globalTitle: "Global title", holdRead: holdInitial ? "a" : null,
      holdRestore: null as string | null, releaseRead: null as (() => void) | null,
      failListen,
      releaseRestore: null as (() => void) | null,
      calls: [] as { cmd: string; args: any }[], nextId: 0,
      callbacks: {} as Record<number, (event: any) => unknown>, listeners: {} as Record<string, number>,
      fire(event: string, payload?: unknown) { return this.callbacks[this.listeners[event]]?.({ payload }); },
    };
    (window as any).__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: "list" }, currentWebview: { label: "list", windowLabel: "list" } },
      invoke: async (cmd: string, args: any) => {
        state.calls.push({ cmd, args });
        if (cmd === "get_active_context") return state.active;
        if (cmd === "list_note_summaries") {
          const value = [{ id: args.contextId ?? "global", contextId: args.contextId, title: args.contextId ? `${args.contextId} title` : state.globalTitle }];
          if (state.holdRead !== null && args.contextId === state.holdRead) {
            state.holdRead = null;
            await new Promise<void>(resolve => { state.releaseRead = resolve; });
          }
          return value;
        }
        if (cmd === "load_session") return { openContextNotes: [`local-${args.contextId}`], openGlobalNotes: ["global"] };
        if (cmd === "cmd_restore_note_window") {
          if (args.noteId === state.holdRestore) {
            state.holdRestore = null;
            await new Promise<void>(resolve => { state.releaseRestore = resolve; });
          }
          return true;
        }
        if (cmd === "cmd_collapse_all") state.fire("waypoint://collapsed");
        if (cmd === "plugin:event|listen") {
          if (args.event === "waypoint://list-shown" && state.failListen) { state.failListen = false; throw new Error("registration failed"); }
          state.listeners[args.event] = args.handler; return args.handler;
        }
        return null;
      },
      transformCallback: (fn: (event: any) => unknown) => { const id = ++state.nextId; state.callbacks[id] = fn; return id; },
      unregisterCallback: () => {}, convertFileSrc: (s: string) => s,
    };
  }, { holdInitial, failListen });
  await page.goto("/#view=list");
  await expect.poll(() => page.evaluate(() => Boolean((window as any).__listRace.listeners["waypoint://active-context-changed"]))).toBe(true);
  if (!holdInitial && !failListen) await expect.poll(() => page.evaluate(() => (window as any).__listRace.calls.some((call: any) => call.cmd === "cmd_restore_note_window" && call.args.noteId === "global"))).toBe(true);
}

test("creating a note across a switch appends it only to the source order", async ({ page }) => {
  await mockList(page);
  await page.evaluate(() => {
    const state = (window as any).__listRace;
    const ipc = (window as any).__TAURI_INTERNALS__;
    const invoke = ipc.invoke;
    ipc.invoke = async (cmd: string, args: any) => {
      if (cmd === "create_note") {
        await new Promise<void>(resolve => { state.releaseCreate = resolve; });
        return { id: "new-a", contextId: args.contextId, title: "New Note" };
      }
      const result = await invoke(cmd, args);
      if (cmd === "list_note_summaries" && args.contextId === "a" && state.releaseCreate) {
        return [...result, { id: "new-a", contextId: "a", title: "New Note" }];
      }
      return result;
    };
  });
  await page.locator(".section").filter({ has: page.locator('[data-note-id="a"]') }).getByRole("button", { name: "+" }).click();
  await page.evaluate(() => {
    const state = (window as any).__listRace;
    state.active = "b";
    state.fire("waypoint://active-context-changed");
  });
  await expect(page.locator('[data-note-id="b"]')).toBeVisible();
  await page.evaluate(() => (window as any).__listRace.releaseCreate());
  await expect.poll(() => page.evaluate(() => (window as any).__listRace.calls
    .filter((call: any) => call.cmd === "set_note_order").map((call: any) => call.args)))
    .toEqual([{ contextId: "a", order: ["a", "new-a"] }]);
  await expect(page.locator('[data-note-id="new-a"]')).toHaveCount(0);
});

test("failed event subscriptions show a retry without registering successful listeners twice", async ({ page }) => {
  await mockList(page, false, true);
  await expect(page.getByRole("alert")).toContainText("registration failed");
  await page.getByRole("button", { name: "重試", exact: true }).click();
  await expect(page.locator('.note-item[data-note-id="a"]')).toBeVisible();
  await expect(page.getByRole("alert")).toHaveCount(0);
  const subscriptions = await page.evaluate(() => (window as any).__listRace.calls.filter((call: any) => call.cmd === "plugin:event|listen").map((call: any) => call.args.event));
  expect(subscriptions.filter((event: string) => event === "waypoint://list-shown")).toHaveLength(2);
  expect(subscriptions.filter((event: string) => event === "waypoint://active-context-changed")).toHaveLength(1);
});

test("foreground and list-shown events during startup discard the old context before restoring windows", async ({ page }) => {
  await mockList(page, true);
  await expect.poll(() => page.evaluate(() => Boolean((window as any).__listRace.releaseRead))).toBe(true);
  await page.evaluate(() => {
    const state = (window as any).__listRace;
    state.active = "b";
    void state.fire("waypoint://active-context-changed", "b");
    void state.fire("waypoint://list-shown");
    state.releaseRead();
  });
  await expect(page.locator('.note-item[data-note-id="b"]')).toContainText("b title");
  expect(await page.evaluate(() => (window as any).__listRace.calls.filter((call: any) => call.cmd === "cmd_restore_note_window").map((call: any) => call.args.noteId))).toEqual(["local-b", "global"]);
  await expect(page.locator('.note-item[data-note-id="a"]')).toHaveCount(0);
});

test("a title event stays newer than an in-flight snapshot and a closed note is not restored", async ({ page }) => {
  await mockList(page);
  await page.evaluate(() => {
    const state = (window as any).__listRace;
    state.holdRead = "b"; state.active = "b";
    void state.fire("waypoint://active-context-changed", "b");
  });
  await expect.poll(() => page.evaluate(() => Boolean((window as any).__listRace.releaseRead))).toBe(true);
  await expect(page.locator('.note-item[data-note-id="a"]')).toBeVisible();
  await page.evaluate(() => {
    const state = (window as any).__listRace;
    state.globalTitle = "Latest global";
    state.fire("waypoint://note-title-changed", { noteId: "global", contextId: null, title: state.globalTitle });
    state.fire("note-closed", { noteId: "local-b", isGlobal: false });
    state.releaseRead();
  });
  await expect(page.locator('.note-item[data-note-id="b"]')).toBeVisible();
  await expect(page.locator('.note-item[data-note-id="global"]')).toContainText("Latest global");
  expect(await page.evaluate(() => (window as any).__listRace.calls.some((call: any) => call.cmd === "cmd_restore_note_window" && call.args.noteId === "local-b"))).toBe(false);
});

test("repeated list-shown events during a restore do not restore the same windows twice", async ({ page }) => {
  await mockList(page);
  await page.evaluate(() => {
    const state = (window as any).__listRace;
    state.holdRestore = "local-b"; state.active = "b";
    void state.fire("waypoint://active-context-changed", "b");
  });
  await expect.poll(() => page.evaluate(() => Boolean((window as any).__listRace.releaseRestore))).toBe(true);
  await page.evaluate(async () => {
    const state = (window as any).__listRace;
    void state.fire("waypoint://list-shown");
    const completed = state.fire("waypoint://list-shown");
    state.releaseRestore();
    await completed;
  });
  const restored = await page.evaluate(() => (window as any).__listRace.calls.filter((call: any) => call.cmd === "cmd_restore_note_window").map((call: any) => call.args.noteId));
  expect(restored).toEqual(["local-a", "global", "local-b"]);
});

test("collapse cancels pending loads until the list is explicitly shown again", async ({ page }) => {
  await mockList(page);
  await page.evaluate(() => {
    const state = (window as any).__listRace;
    state.holdRead = "b"; state.active = "b";
    void state.fire("waypoint://active-context-changed", "b");
  });
  await expect.poll(() => page.evaluate(() => Boolean((window as any).__listRace.releaseRead))).toBe(true);
  await page.getByTitle("收起全部", { exact: true }).click();
  await page.evaluate(() => (window as any).__listRace.releaseRead());
  expect(await page.evaluate(() => (window as any).__listRace.calls.some((call: any) => call.cmd === "cmd_restore_note_window" && call.args.noteId === "local-b"))).toBe(false);
  await page.evaluate(async () => { await (window as any).__listRace.fire("waypoint://list-shown"); });
  await expect(page.locator('.note-item[data-note-id="b"]')).toBeVisible();
  expect(await page.evaluate(() => (window as any).__listRace.calls.filter((call: any) => call.cmd === "cmd_restore_note_window" && call.args.noteId === "global"))).toHaveLength(2);
});
