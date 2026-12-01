import { test, expect, type Page } from "@playwright/test";
import { readFileSync } from "node:fs";

async function mockNote(page: Page, failRead = false, contextId: string | null = null, options: { holdRead?: boolean; holdConfig?: boolean; failListen?: boolean; body?: string } = {}) {
  await page.addInitScript(({ failRead, contextId, options }) => {
    const state = (window as any).__saveTest = {
      writes: [] as string[], closed: false, hold: false, fail: false,
      release: null as (() => void) | null,
      callbacks: {} as Record<number, (event: any) => unknown>, listeners: {} as Record<string, number>, nextId: 0,
      targets: {} as Record<string, { kind: string; label?: string }>,
      async emitTarget(event: string, label: string, payload: unknown) {
        const target = this.targets[event];
        if (target?.kind === "Any" || target?.label === label) await this.callbacks[this.listeners[event]]({ payload });
      },
      acks: [] as { requestId: string; error: string | null }[],
      settingsWrites: [] as any[],
      geometryQueries: [] as string[], scale: 2, minimized: false,
      writeContexts: [] as (string | null)[],
      failSettings: false, failRead,
      holdRead: options.holdRead, holdConfig: options.holdConfig, failListen: options.failListen,
      releaseRead: null as (() => void) | null, releaseConfig: null as (() => void) | null,
      readCalls: 0, readyCalls: 0, configValue: true, marks: 0, listenCalls: [] as string[],
      storedSettings: { fontSize: 14, opacity: 1, passthrough: false, windowBounds: null } as any,
    };
    (window as any).__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: "note-x" }, currentWebview: { label: "note-x", windowLabel: "note-x" } },
      invoke: async (cmd: string, args: any) => {
        if (cmd === "plugin:event|listen") {
          state.listenCalls.push(args.event);
          if (args.event === "waypoint://flush-and-save-now" && state.failListen) { state.failListen = false; throw new Error("listener unavailable"); }
          state.listeners[args.event] = args.handler; state.targets[args.event] = args.target; return 0;
        }
        if (cmd === "cmd_note_ready") { state.readyCalls++; return true; }
        if (cmd === "cmd_mark_note_edited") state.marks++;
        if (cmd === "cmd_ack_note_flush") state.acks.push(args);
        if (cmd === "save_note_settings") {
          state.settingsWrites.push(args.settings);
          if (state.failSettings) throw new Error("settings disk full");
          Object.assign(state.storedSettings, args.settings);
          return { ...state.storedSettings };
        }
        if (cmd === "cmd_current_window_bounds") {
          state.geometryQueries.push(cmd);
          if (state.minimized) return null;
          return { x: 240 / state.scale, y: 120 / state.scale, width: 840 / state.scale, height: 600 / state.scale };
        }
        if (cmd === "read_note") {
          state.readCalls++;
          if (state.failRead) throw { Io: "settings JSON is invalid" };
          if (state.holdRead) { state.holdRead = false; await new Promise<void>(resolve => { state.releaseRead = resolve; }); }
          return { id: "x", contextId, title: "Original", content: "# Original\n" + (options.body ?? "body"), settings: { fontSize: 14, opacity: 1, hotkey: null, windowBounds: null, passthrough: false } };
        }
        if (cmd === "save_content") {
          state.writeContexts.push(args.contextId);
          state.writes.push(args.content);
          if (state.fail) throw new Error("disk full");
          if (state.hold) {
            state.hold = false;
            await new Promise<void>(resolve => { state.release = resolve; });
          }
        }
        if (cmd === "cmd_close_note_window") {
          await state.callbacks[state.listeners["waypoint://flush-and-save-now"]]({ payload: { requestId: "close-request", closing: true } });
          const ack = state.acks.at(-1);
          if (ack?.error) throw new Error(ack.error);
          state.closed = true;
        }
        if (cmd === "get_transparent_includes_text") {
          const value = state.configValue;
          if (state.holdConfig) { state.holdConfig = false; await new Promise<void>(resolve => { state.releaseConfig = resolve; }); }
          return value;
        }
        return null;
      },
      transformCallback: (fn: (event: any) => unknown) => { const id = ++state.nextId; state.callbacks[id] = fn; return id; },
      unregisterCallback: () => {}, convertFileSrc: (s: string) => s,
    };
  }, { failRead, contextId, options });
  await page.goto(`/#view=note&noteId=x${contextId ? `&contextId=${encodeURIComponent(contextId)}` : ""}`);
  if (options.holdRead) await expect.poll(() => page.evaluate(() => Boolean((window as any).__saveTest.releaseRead))).toBe(true);
  else if (options.failListen) await expect(page.getByRole("alert")).toContainText("listener unavailable");
  else if (failRead) await expect(page.getByRole("alert")).toContainText("settings JSON is invalid");
  else {
    await expect(page.locator(".note-window")).toHaveAttribute("data-ready", "true");
    await expect(page.locator(".tiptap-editor")).toHaveAttribute("contenteditable", "true");
  }
}

test("loads the saved title before editor code arrives and waits for Markdown before enabling input", async ({ page }) => {
  const manifest = JSON.parse(readFileSync(".svelte-kit/output/client/.vite/manifest.json", "utf8"));
  const editor = manifest["src/windows/note/Editor.svelte"].file;
  let release!: () => void;
  const gate = new Promise<void>(resolve => { release = resolve; });
  await page.route(`**/${editor}`, async route => { await gate; await route.continue(); });
  const loading = mockNote(page);
  try {
    await expect(page.locator(".title-input")).toHaveValue("Original");
    await expect(page.locator(".title-input")).toBeDisabled();
    expect(await page.evaluate(() => {
      const state = (window as any).__saveTest;
      return [state.readCalls, state.readyCalls, state.writes.length, state.marks];
    })).toEqual([1, 0, 0, 0]);
  } finally { release(); await loading; }
  await expect(page.locator(".tiptap-editor")).toHaveText("body");
  expect(await page.evaluate(() => (window as any).__saveTest.readCalls)).toBe(1);
});

test("loading a note does not rewrite Markdown or mark it as edited", async ({ page }) => {
  await mockNote(page);
  expect(await page.evaluate(() => (window as any).__saveTest.writes)).toEqual([]);
  expect(await page.evaluate(() => (window as any).__saveTest.marks)).toBe(0);
});

test("serializes a burst of edits once and captures silent document changes on flush", async ({ page }) => {
  await mockNote(page);
  const counts = await page.evaluate(async () => {
    const editor = (window as any).__waypointTiptapEditor;
    const state = (window as any).__saveTest;
    const original = editor.getMarkdown.bind(editor);
    let calls = 0;
    editor.getMarkdown = () => { calls++; return original(); };
    const flush = () => state.emitTarget("waypoint://flush-and-save-now", "note-x", { requestId: "save", closing: false });
    for (let i = 0; i < 20; i++) editor.commands.insertContent("x");
    const afterTyping = calls;
    await flush();
    const afterSave = calls;
    await flush();
    const afterRepeat = calls;
    editor.commands.setContent("<p>latest silent edit</p>", { emitUpdate: false });
    await flush();
    return [afterTyping, afterSave, afterRepeat, calls, state.writes.at(-1)];
  });
  expect(counts).toEqual([0, 1, 1, 2, "# Original\nlatest silent edit"]);
});

test("title-only edits preserve the original Markdown body byte for byte", async ({ page }) => {
  const body = "*  first\n*  second\n\n\n__bold__  \n";
  await mockNote(page, false, null, { body });
  await page.evaluate(() => (window as any).__saveTest.emitTarget("waypoint://flush-and-save-now", "note-x", { requestId: "unchanged", closing: false }));
  expect(await page.evaluate(() => (window as any).__saveTest.writes)).toEqual([]);
  await page.locator(".title-input").fill("New title");
  await expect.poll(() => page.evaluate(() => (window as any).__saveTest.writes.at(-1))).toBe("# New title\n" + body);
});

test("the first code block added to a plain note gets syntax highlighting", async ({ page }) => {
  await mockNote(page);
  await page.evaluate(() => (window as any).__waypointTiptapEditor.commands.setContent(
    '<pre><code class="language-js">const value = 42;</code></pre>'));
  await expect(page.locator(".tiptap-editor pre .hljs-keyword")).toHaveText("const");
});

test("context deletion keeps unrelated notes editable and makes a surviving deleted editor readonly", async ({ page }) => {
  await mockNote(page, false, "editor");
  await page.evaluate(async () => {
    const state = (window as any).__saveTest;
    await state.callbacks[state.listeners["waypoint://context-deleted"]]({ payload: { contextId: "other", noteIds: ["foreign"] } });
  });
  await expect(page.locator(".title-input")).toBeEnabled();
  await page.evaluate(async () => {
    const state = (window as any).__saveTest;
    await state.callbacks[state.listeners["waypoint://context-deleted"]]({ payload: { contextId: "editor", noteIds: ["x"] } });
  });
  await expect(page.locator(".title-input")).toBeDisabled();
  await expect(page.locator(".tiptap-editor")).toHaveAttribute("contenteditable", "false");
  await expect(page.getByRole("alert")).toContainText("此 context 已刪除");
  expect(await page.evaluate(() => (window as any).__saveTest.writes)).toEqual([]);
});

test("unrelated context deletion applies complete redirects and ignores older rename events", async ({ page }) => {
  await mockNote(page, false, "editor");
  await page.evaluate(async () => {
    const state = (window as any).__saveTest;
    await state.callbacks[state.listeners["waypoint://context-deleted"]]({ payload: { contextId: "other", noteIds: [], redirects: { editor: "renamed-editor" }, revision: 2 } });
    await state.callbacks[state.listeners["waypoint://context-renamed"]]({ payload: { oldId: "editor", newId: "obsolete", redirects: { editor: "obsolete" }, revision: 1 } });
  });
  await page.locator(".title-input").fill("Still editable");
  await expect.poll(() => page.evaluate(() => (window as any).__saveTest.writeContexts.at(-1))).toBe("renamed-editor");
});

test("slow appearance reads do not block closing and cannot overwrite a newer setting", async ({ page }) => {
  await mockNote(page, false, null, { holdConfig: true });
  await page.evaluate(async () => {
    const state = (window as any).__saveTest;
    state.configValue = false;
    await state.callbacks[state.listeners["waypoint://config-changed"]]({ payload: null });
  });
  await expect(page.locator(".note-window")).not.toHaveClass(/translucent-text/);
  await page.getByTitle("儲存並關閉", { exact: true }).click();
  await expect.poll(() => page.evaluate(() => (window as any).__saveTest.closed)).toBe(true);
  await page.evaluate(() => (window as any).__saveTest.releaseConfig());
  await expect(page.locator(".note-window")).not.toHaveClass(/translucent-text/);
});

test("failed listener registration is retryable without duplicate reads or subscriptions", async ({ page }) => {
  await mockNote(page, false, null, { failListen: true });
  await expect(page.locator(".title-input")).toBeDisabled();
  expect(await page.evaluate(() => (window as any).__saveTest.readyCalls)).toBe(0);
  await page.getByRole("button", { name: "重試初始化", exact: true }).click();
  await expect(page.locator(".note-window")).toHaveAttribute("data-ready", "true");
  await expect(page.locator(".title-input")).toBeEnabled();
  const state = await page.evaluate(() => ({ reads: (window as any).__saveTest.readCalls, calls: (window as any).__saveTest.listenCalls }));
  expect(state.reads).toBe(1);
  expect(state.calls.filter((event: string) => event === "waypoint://flush-and-save-now")).toHaveLength(2);
  expect(state.calls.filter((event: string) => event === "waypoint://note-close-failed")).toHaveLength(1);
});

test("context and passthrough events received during loading stay newer than the read response", async ({ page }) => {
  await mockNote(page, false, "old", { holdRead: true });
  await expect.poll(() => page.evaluate(() => Boolean((window as any).__saveTest.listeners["waypoint://context-renamed"]))).toBe(true);
  await page.evaluate(async () => {
    const state = (window as any).__saveTest;
    await state.callbacks[state.listeners["waypoint://context-renamed"]]({ payload: { oldId: "old", newId: "new", redirects: { old: "new" }, revision: 1 } });
    await state.callbacks[state.listeners["waypoint://passthrough-changed"]]({ payload: ["note-x", true] });
    state.releaseRead();
  });
  await expect(page.locator(".note-window")).toHaveAttribute("data-ready", "true");
  await expect(page.locator(".titlebar-buttons")).toHaveCount(0);
  await page.evaluate(async () => {
    const state = (window as any).__saveTest;
    await state.callbacks[state.listeners["waypoint://passthrough-changed"]]({ payload: ["note-x", false] });
  });
  await page.locator(".title-input").fill("After loading");
  await page.getByTitle("儲存並關閉", { exact: true }).click();
  await expect.poll(() => page.evaluate(() => (window as any).__saveTest.closed)).toBe(true);
  expect(await page.evaluate(() => (window as any).__saveTest.writeContexts.every((context: string) => context === "new"))).toBe(true);
});

test("failed note reads show an error and can reload after the file is repaired", async ({ page }) => {
  await mockNote(page, true);
  expect(await page.evaluate(() => (window as any).__saveTest.writes)).toEqual([]);
  await page.evaluate(() => { (window as any).__saveTest.failRead = false; });
  await page.getByRole("button", { name: "重新載入", exact: true }).click();
  await expect(page.locator(".tiptap-editor")).toBeVisible();
  await expect(page.locator(".title-input")).toHaveValue("Original");
  await expect(page.getByRole("alert")).toHaveCount(0);
});

test("context rename keeps the editor instance and saves pending edits into the new context", async ({ page }) => {
  await mockNote(page, false, "old");
  await page.evaluate(async () => {
    const state = (window as any).__saveTest;
    state.writeContexts = [];
    (window as any).__editorBeforeRename = (window as any).__waypointTiptapEditor;
    (window as any).__waypointTiptapEditor.commands.insertContent(" pending before context rename");
    await state.callbacks[state.listeners["waypoint://context-renamed"]]({ payload: { oldId: "middle", newId: "工作 & Notes", redirects: { old: "工作 & Notes", middle: "工作 & Notes" }, revision: 2 } });
    await state.callbacks[state.listeners["waypoint://context-renamed"]]({ payload: { oldId: "old", newId: "middle", redirects: { old: "middle" }, revision: 1 } });
  });
  await page.locator(".title-input").fill("After rename");
  await page.getByTitle("儲存並關閉", { exact: true }).click();
  await expect.poll(() => page.evaluate(() => (window as any).__saveTest.closed)).toBe(true);
  expect(await page.evaluate(() => (window as any).__waypointTiptapEditor === (window as any).__editorBeforeRename)).toBe(true);
  const writes = await page.evaluate(() => ({ contexts: (window as any).__saveTest.writeContexts, latest: (window as any).__saveTest.writes.at(-1) }));
  expect(writes.contexts.length).toBeGreaterThan(0);
  expect(writes.contexts.every((context: string) => context === "工作 & Notes")).toBe(true);
  expect(writes.latest).toContain("pending before context rename");
  expect(writes.latest).toContain("# After rename");
});

test("another note's targeted close, rename and close failure do not affect this editor", async ({ page }) => {
  await mockNote(page);
  await page.evaluate(async () => {
    const state = (window as any).__saveTest;
    state.writes = [];
    await state.emitTarget("waypoint://flush-and-save-now", "note-other", { requestId: "other", closing: true, title: "Other title" });
  });
  await expect(page.locator(".title-input")).toBeEnabled();
  await expect(page.locator(".title-input")).toHaveValue("Original");
  expect(await page.evaluate(() => (window as any).__saveTest.writes)).toEqual([]);
  expect(await page.evaluate(() => (window as any).__saveTest.acks)).toEqual([]);
  await page.evaluate(async () => {
    const state = (window as any).__saveTest;
    await state.emitTarget("waypoint://flush-and-save-now", "note-x", { requestId: "own", closing: true });
    await state.emitTarget("waypoint://note-close-failed", "note-other", "foreign failure");
  });
  await expect(page.locator(".title-input")).toBeDisabled();
  await expect(page.getByRole("alert")).toHaveCount(0);
  await page.evaluate(async () => (window as any).__saveTest.emitTarget("waypoint://note-close-failed", "note-x", "own failure"));
  await expect(page.locator(".title-input")).toBeEnabled();
  await expect(page.getByRole("alert")).toContainText("own failure");
});

test("unloaded notes reject rename and can close without writing empty content", async ({ page }) => {
  await mockNote(page, true);
  await expect.poll(() => page.evaluate(() => Boolean((window as any).__saveTest.listeners["waypoint://flush-and-save-now"]))).toBe(true);
  await page.evaluate(async () => {
    const state = (window as any).__saveTest;
    await state.callbacks[state.listeners["waypoint://flush-and-save-now"]]({ payload: { requestId: "rename-unloaded", closing: false, title: "Must not overwrite" } });
  });
  expect(await page.evaluate(() => (window as any).__saveTest.acks.at(-1).error)).toContain("settings JSON is invalid");
  await page.getByTitle("關閉筆記", { exact: true }).click();
  await expect.poll(() => page.evaluate(() => (window as any).__saveTest.closed)).toBe(true);
  expect(await page.evaluate(() => (window as any).__saveTest.writes)).toEqual([]);
});

test("closing waits for an in-flight save and then persists the newest title", async ({ page }) => {
  await mockNote(page);
  await page.evaluate(() => { (window as any).__saveTest.hold = true; (window as any).__saveTest.writes = []; });
  await page.locator(".title-input").fill("First");
  await expect.poll(() => page.evaluate(() => (window as any).__saveTest.writes.length)).toBe(1);
  await page.locator(".title-input").fill("Latest");
  await page.getByTitle("儲存並關閉", { exact: true }).click();
  expect(await page.evaluate(() => (window as any).__saveTest.closed)).toBe(false);
  expect(await page.evaluate(() => (window as any).__saveTest.writes.length)).toBe(1);
  await expect(page.locator(".title-input")).toBeDisabled();
  await expect(page.locator(".tiptap-editor")).toHaveAttribute("contenteditable", "false");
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

test("flush acknowledgement waits for the outstanding disk write", async ({ page }) => {
  await mockNote(page);
  await page.evaluate(() => { (window as any).__saveTest.hold = true; });
  await page.locator(".title-input").fill("Pending flush");
  await expect.poll(() => page.evaluate(() => Boolean((window as any).__saveTest.release))).toBe(true);
  await page.evaluate(() => {
    const state = (window as any).__saveTest;
    state.flushPromise = state.callbacks[state.listeners["waypoint://flush-and-save-now"]]({ payload: "request-1" });
  });
  expect(await page.evaluate(() => (window as any).__saveTest.acks)).toEqual([]);
  await page.evaluate(async () => {
    const state = (window as any).__saveTest;
    state.release();
    await state.flushPromise;
  });
  expect(await page.evaluate(() => (window as any).__saveTest.acks)).toEqual([{ requestId: "request-1", error: null }]);
});

test("flush failure is acknowledged as an error", async ({ page }) => {
  await mockNote(page);
  await page.evaluate(() => { (window as any).__saveTest.fail = true; });
  await page.locator(".title-input").fill("Unsaved flush");
  await page.evaluate(async () => {
    const state = (window as any).__saveTest;
    await state.callbacks[state.listeners["waypoint://flush-and-save-now"]]({ payload: "failed-request" });
  });
  const acks = await page.evaluate(() => (window as any).__saveTest.acks);
  expect(acks).toEqual([{ requestId: "failed-request", error: expect.stringContaining("disk full") }]);
  await expect(page.getByRole("alert")).toContainText("儲存失敗");
});

test("flush stores logical geometry once and skips unchanged bounds", async ({ page }) => {
  await mockNote(page);
  await page.evaluate(async () => {
    const state = (window as any).__saveTest;
    const flush = state.callbacks[state.listeners["waypoint://flush-and-save-now"]];
    await flush({ payload: "geometry-1" });
    await flush({ payload: "geometry-2" });
  });
  const settings = await page.evaluate(() => (window as any).__saveTest.settingsWrites);
  expect(settings).toHaveLength(1);
  expect(settings[0].windowBounds).toEqual({ x: 120, y: 60, width: 420, height: 300 });
  expect(await page.evaluate(() => (window as any).__saveTest.geometryQueries.length)).toBe(1);
  await page.evaluate(async () => {
    const state = (window as any).__saveTest;
    state.scale = 1;
    state.callbacks[state.listeners["tauri://scale-change"]]({ payload: { scaleFactor: 1 } });
    await state.callbacks[state.listeners["waypoint://flush-and-save-now"]]({ payload: "scale" });
  });
  expect(await page.evaluate(() => (window as any).__saveTest.geometryQueries.length)).toBe(2);
  expect(await page.evaluate(() => (window as any).__saveTest.settingsWrites.at(-1).windowBounds)).toEqual({ x: 240, y: 120, width: 840, height: 600 });
});

test("minimized notes acknowledge saves and retry bounds after restore", async ({ page }) => {
  await mockNote(page);
  const state = await page.evaluate(async () => {
    const s = (window as any).__saveTest;
    const flush = (id: string) => s.callbacks[s.listeners["waypoint://flush-and-save-now"]]({ payload: id });
    await flush("original");
    s.minimized = true;
    s.callbacks[s.listeners["tauri://resize"]]({ payload: { width: 0, height: 0 } });
    await flush("minimized");
    const writesWhileMinimized = s.settingsWrites.length;
    s.minimized = false;
    s.scale = 1;
    await flush("restored");
    return { writesWhileMinimized, error: s.acks[1].error, bounds: s.storedSettings.windowBounds };
  });
  expect(state).toEqual({ writesWhileMinimized: 1, error: null, bounds: { x: 240, y: 120, width: 840, height: 600 } });
});

test("a newer scale event persists its bounds after an older position query fails", async ({ page }) => {
  await mockNote(page);
  await page.clock.install();
  await page.evaluate(() => {
    const ipc = (window as any).__TAURI_INTERNALS__;
    const invoke = ipc.invoke;
    const state = (window as any).__saveTest;
    ipc.invoke = async (cmd: string, args: any) => {
      if (cmd === "cmd_current_window_bounds" && !state.failPosition) {
        return new Promise((_, reject) => { state.failPosition = () => reject(new Error("window moved")); });
      }
      return invoke(cmd, args);
    };
    state.callbacks[state.listeners["tauri://move"]]({ payload: { x: 240, y: 120 } });
  });
  await page.clock.runFor(510);
  await page.evaluate(() => {
    const state = (window as any).__saveTest;
    state.scale = 1;
    state.callbacks[state.listeners["tauri://scale-change"]]({ payload: { scaleFactor: 1 } });
  });
  await page.clock.runFor(510);
  await page.evaluate(() => (window as any).__saveTest.failPosition());
  await expect.poll(() => page.evaluate(() => (window as any).__saveTest.settingsWrites)).toEqual([
    { windowBounds: { x: 240, y: 120, width: 840, height: 600 } },
  ]);
});

test("retry saves the latest bounds when a failed resize is reversed", async ({ page }) => {
  await mockNote(page);
  const result = await page.evaluate(async () => {
    const s = (window as any).__saveTest;
    const flush = (id: string) => s.callbacks[s.listeners["waypoint://flush-and-save-now"]]({ payload: id });
    const scale = (value: number) => {
      s.scale = value;
      s.callbacks[s.listeners["tauri://scale-change"]]({ payload: { scaleFactor: value } });
    };
    await flush("original");
    s.failSettings = true;
    scale(1);
    await flush("failed");
    scale(2);
    s.failSettings = false;
    await flush("retry");
    return { failed: s.acks[1].error, retried: s.acks[2].error, bounds: s.storedSettings.windowBounds };
  });
  expect(result.failed).toContain("disk full");
  expect(result.retried).toBeNull();
  expect(result.bounds).toEqual({ x: 120, y: 60, width: 420, height: 300 });
});

test("native close failure restores editing and preserves the newest title", async ({ page }) => {
  await mockNote(page);
  await page.evaluate(() => { (window as any).__saveTest.fail = true; });
  await page.locator(".title-input").fill("Keep this title");
  await page.getByTitle("儲存並關閉", { exact: true }).click();
  await expect(page.getByRole("alert")).toContainText("無法關閉");
  await expect(page.locator(".title-input")).toBeEnabled();
  await expect(page.locator(".title-input")).toHaveValue("Keep this title");
  await expect(page.locator(".tiptap-editor")).toHaveAttribute("contenteditable", "true");
  expect(await page.evaluate(() => (window as any).__saveTest.closed)).toBe(false);
  await page.evaluate(() => { (window as any).__saveTest.fail = false; });
  await page.getByTitle("儲存並關閉", { exact: true }).click();
  await expect.poll(() => page.evaluate(() => (window as any).__saveTest.closed)).toBe(true);
});

test("native timeout notification unlocks a successfully saved but unclosed editor", async ({ page }) => {
  await mockNote(page);
  await page.evaluate(async () => {
    const state = (window as any).__saveTest;
    await state.callbacks[state.listeners["waypoint://flush-and-save-now"]]({ payload: { requestId: "timeout", closing: true } });
  });
  await expect(page.locator(".title-input")).toBeDisabled();
  await page.evaluate(() => {
    const state = (window as any).__saveTest;
    state.callbacks[state.listeners["waypoint://note-close-failed"]]({ payload: "等待儲存逾時" });
  });
  await expect(page.locator(".title-input")).toBeEnabled();
  await expect(page.locator(".tiptap-editor")).toHaveAttribute("contenteditable", "true");
  await expect(page.getByRole("alert")).toContainText("等待儲存逾時");
});

test("rapid opacity changes flush as a partial update preserving native passthrough", async ({ page }) => {
  await mockNote(page);
  await page.locator(".slider").evaluate((element: HTMLInputElement) => {
    for (const value of [25, 35, 85]) {
      element.value = String(value);
      element.dispatchEvent(new Event("input", { bubbles: true }));
    }
  });
  await page.evaluate(async () => {
    const state = (window as any).__saveTest;
    state.storedSettings.passthrough = true;
    state.callbacks[state.listeners["waypoint://passthrough-changed"]]({ payload: ["note-x", true] });
    await state.callbacks[state.listeners["waypoint://flush-and-save-now"]]({ payload: "partial-settings" });
  });
  const state = await page.evaluate(() => (window as any).__saveTest);
  expect(state.settingsWrites).toHaveLength(1);
  expect(state.settingsWrites[0]).toEqual({ opacity: 0.85, windowBounds: { x: 120, y: 60, width: 420, height: 300 } });
  expect(state.storedSettings.passthrough).toBe(true);
  expect(state.storedSettings.opacity).toBe(0.85);
});

test("settings failure blocks closing and retry preserves the pending opacity", async ({ page }) => {
  await mockNote(page);
  await page.evaluate(() => { (window as any).__saveTest.failSettings = true; });
  await page.locator(".slider").evaluate((element: HTMLInputElement) => {
    element.value = "55";
    element.dispatchEvent(new Event("input", { bubbles: true }));
  });
  await page.getByTitle("儲存並關閉", { exact: true }).click();
  await expect(page.getByRole("alert")).toContainText("settings disk full");
  expect(await page.evaluate(() => (window as any).__saveTest.closed)).toBe(false);
  await expect(page.locator(".title-input")).toBeEnabled();
  await page.evaluate(() => { (window as any).__saveTest.failSettings = false; });
  await page.getByRole("button", { name: "重試儲存", exact: true }).click();
  await expect(page.getByRole("alert")).toHaveCount(0);
  expect(await page.evaluate(() => (window as any).__saveTest.storedSettings.opacity)).toBe(0.55);
});

test("rename request includes pending body edits and later saves keep the new title", async ({ page }) => {
  await mockNote(page);
  await page.locator(".title-input").fill("Old pending title");
  await page.evaluate(async () => {
    const state = (window as any).__saveTest;
    (window as any).__waypointTiptapEditor.commands.insertContent("pending body ");
    await state.callbacks[state.listeners["waypoint://flush-and-save-now"]]({ payload: { requestId: "rename", closing: false, title: "New title" } });
  });
  await expect(page.locator(".title-input")).toHaveValue("New title");
  await page.evaluate(async () => {
    const state = (window as any).__saveTest;
    (window as any).__waypointTiptapEditor.commands.insertContent("after rename ");
    await state.callbacks[state.listeners["waypoint://flush-and-save-now"]]({ payload: "later-flush" });
  });
  const latest = await page.evaluate(() => (window as any).__saveTest.writes.at(-1));
  expect(latest).toContain("# New title");
  expect(latest).toContain("pending body");
  expect(latest).toContain("after rename");
  expect(latest).not.toContain("Old pending title");
});

test("failed rename keeps pending text available for retry", async ({ page }) => {
  await mockNote(page);
  await page.evaluate(async () => {
    const state = (window as any).__saveTest;
    state.fail = true;
    (window as any).__waypointTiptapEditor.commands.insertContent("keep this body ");
    await state.callbacks[state.listeners["waypoint://flush-and-save-now"]]({ payload: { requestId: "failed-rename", closing: false, title: "Retry title" } });
  });
  await expect(page.getByRole("alert")).toContainText("儲存失敗");
  await expect(page.locator(".title-input")).toHaveValue("Retry title");
  await page.evaluate(async () => {
    const state = (window as any).__saveTest;
    state.fail = false;
    await state.callbacks[state.listeners["waypoint://flush-and-save-now"]]({ payload: { requestId: "retry-rename", closing: false, title: "Retry title" } });
  });
  expect(await page.evaluate(() => (window as any).__saveTest.writes.at(-1))).toContain("keep this body");
  expect(await page.evaluate(() => (window as any).__saveTest.acks.at(-1))).toEqual({ requestId: "retry-rename", error: null });
});

test("rename during closing is rejected without changing the title", async ({ page }) => {
  await mockNote(page);
  await page.evaluate(async () => {
    const state = (window as any).__saveTest;
    const flush = state.callbacks[state.listeners["waypoint://flush-and-save-now"]];
    await flush({ payload: { requestId: "close", closing: true } });
    await flush({ payload: { requestId: "too-late", closing: false, title: "Do not apply" } });
  });
  await expect(page.locator(".title-input")).toHaveValue("Original");
  await expect(page.locator(".title-input")).toBeDisabled();
  expect(await page.evaluate(() => (window as any).__saveTest.acks.at(-1).error)).toContain("正在關閉");
});
