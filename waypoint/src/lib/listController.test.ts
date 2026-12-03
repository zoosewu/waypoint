import { describe, expect, it, vi } from "vitest";
import { createListController, type ListSnapshot } from "./listController";
import type { NoteSummary } from "./types";

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>(done => { resolve = done; });
  return { promise, resolve };
}
function setup() {
  let active: string | null = "a";
  const snapshots: ListSnapshot[] = [];
  const api = {
    open: vi.fn(async (_id: string, _context: string | null) => {}),
    getActive: vi.fn(async () => active),
    list: vi.fn(async (context: string | null): Promise<NoteSummary[]> => [{ id: context ?? "global", contextId: context, title: context ?? "Global" }]),
    loadSession: vi.fn(async (context: string, includeGlobals: boolean) => ({ openContextNotes: [`local-${context}`], openGlobalNotes: includeGlobals ? ["global"] : [] })),
    suspend: vi.fn(async (..._args: unknown[]): Promise<boolean | string> => true),
    restore: vi.fn(async (_id: string, _context: string | null) => true),
    publish: vi.fn((snapshot: ListSnapshot) => { snapshots.push(snapshot); }),
    error: vi.fn(), settled: vi.fn(),
  };
  const controller = createListController(api);
  return { api, controller, snapshots, setActive: (value: string | null) => { active = value; } };
}

describe("list coordination", () => {
  it("restores only the remaining notes after native shows the first one", async () => {
    const { api, controller, setActive, snapshots } = setup();
    await controller.shown();
    api.restore.mockClear();
    api.loadSession.mockResolvedValue({ openContextNotes: ["one", "two"], openGlobalNotes: [] });
    api.suspend.mockResolvedValueOnce("one");
    setActive("b");
    await controller.request();
    expect(api.restore.mock.calls).toEqual([["two", "b"]]);
    expect(snapshots.at(-1)?.openNotes).toEqual(["one", "two"]);
  });

  it("suspends the intermediate visible note when focus returns before the native reply", async () => {
    const { api, controller, setActive, snapshots } = setup();
    await controller.shown();
    api.suspend.mockImplementationOnce(async () => {
      setActive("a");
      void controller.request();
      return "local-b";
    });
    setActive("b");
    await controller.request();
    expect(api.suspend).toHaveBeenLastCalledWith(["local-b"], "b", true, "a", "local-a");
    expect(snapshots.at(-1)?.openNotes).toEqual(["local-a"]);
  });

  it("honors a close received before the native handoff reply", async () => {
    const { api, controller, setActive, snapshots } = setup();
    await controller.shown();
    api.restore.mockClear();
    api.suspend.mockImplementationOnce(async () => {
      controller.closed("local-b");
      return "local-b";
    });
    setActive("b");
    await controller.request();
    expect(api.restore).not.toHaveBeenCalled();
    expect(snapshots.at(-1)?.openNotes).toEqual([]);
  });

  it("selects a still-open destination note and skips an empty destination", async () => {
    const { api, controller, setActive } = setup();
    await controller.shown();
    controller.closed("closed-b");
    api.loadSession.mockResolvedValue({ openContextNotes: ["closed-b", "open-b"], openGlobalNotes: [] });
    setActive("b");
    await controller.request();
    expect(api.suspend).toHaveBeenLastCalledWith(["local-a"], "a", false, "b", "open-b");
    setActive(null);
    await controller.request();
    expect(api.suspend).toHaveBeenLastCalledWith(["open-b"], "b", false, "_global_only_", undefined);
  });

  it("keeps a closed note closed when its earlier open finishes in another context", async () => {
    const { api, controller, setActive, snapshots } = setup();
    await controller.shown();
    controller.closed("local-a");
    setActive("b");
    await controller.request();
    await controller.open("local-a", "a");
    api.restore.mockClear();
    setActive("a");
    await controller.request();
    expect(api.restore).not.toHaveBeenCalledWith("local-a", "a");
    expect(snapshots.at(-1)?.openNotes).toEqual([]);
  });

  it.each(["close", "collapse"] as const)("ignores a late manual open after %s", async action => {
    const { api, controller, snapshots } = setup();
    await controller.shown();
    const reply = deferred<void>();
    api.open.mockImplementationOnce(() => reply.promise);
    const opening = controller.open("manual", null);
    if (action === "collapse") {
      controller.pause();
      await controller.shown();
    } else {
      controller.closed("manual");
    }
    reply.resolve();
    await opening;
    expect(snapshots.at(-1)?.openGlobals).not.toContain("manual");
    await controller.open("manual", null);
    expect(snapshots.at(-1)?.openGlobals).toContain("manual");
  });

  it("keeps unchanged lists stable across refreshes and publishes reordered notes", async () => {
    const { api, controller, snapshots } = setup();
    const notes = ["first", "second"].map(id => ({ id, contextId: "a", title: id }));
    api.list.mockImplementation(async context => context ? notes.map(note => ({ ...note })) : []);
    await controller.shown();
    const initial = snapshots.at(-1)!;
    await controller.request({ reload: true });
    expect(snapshots.at(-1)!.notes).toBe(initial.notes);
    expect(snapshots.at(-1)!.globals).toBe(initial.globals);
    notes.reverse();
    await controller.request({ reload: true });
    expect(snapshots.at(-1)!.notes.map(note => note.id)).toEqual(["second", "first"]);
    expect(initial.notes.map(note => note.id)).toEqual(["first", "second"]);
  });

  it("keeps late manual opens out of the next context's suspension list", async () => {
    const { api, controller, snapshots, setActive } = setup();
    await controller.shown();
    setActive("b");
    await controller.request();
    api.publish.mockClear();
    await controller.open("manual-a", "a");
    expect(api.publish).not.toHaveBeenCalled();
    setActive("renamed-b");
    await controller.renamed("b", "renamed-b");
    await controller.open("manual-b", "b");
    await controller.open("manual-global", null);
    expect(snapshots.at(-1)?.openGlobals).toContain("manual-global");
    setActive("c");
    await controller.request();
    expect(api.suspend).toHaveBeenLastCalledWith(["local-b", "manual-b"], "renamed-b", false, "c", "local-c");
  });

  it("ignores duplicate close notifications but remembers a close before restoration", async () => {
    const { api, controller, snapshots, setActive } = setup();
    await controller.shown();
    const globals = snapshots.at(-1)!.openGlobals;
    api.publish.mockClear();
    controller.closed("local-a");
    controller.closed("local-a");
    controller.closed("local-b");
    expect(api.publish).toHaveBeenCalledTimes(1);
    expect(snapshots.at(-1)!.openGlobals).toBe(globals);
    expect(snapshots.at(-1)!.openNotes).toEqual([]);
    setActive("b");
    await controller.request();
    expect(api.restore).not.toHaveBeenCalledWith("local-b", "b");
    expect(snapshots.at(-1)!.openGlobals).toBe(globals);
    await controller.open("local-b", "b");
    expect(snapshots.at(-1)!.openNotes).toEqual(["local-b"]);
  });

  it("keeps one open entry when a manual open finishes during restoration", async () => {
    const { api, controller, snapshots } = setup();
    api.restore.mockImplementation(async (id, context) => {
      await controller.open(id, context);
      return true;
    });
    await controller.shown();
    expect(snapshots.at(-1)?.openNotes).toEqual(["local-a"]);
    expect(snapshots.at(-1)?.openGlobals).toEqual(["global"]);
    expect(api.publish).toHaveBeenCalledTimes(3);
    expect(api.settled).toHaveBeenCalledOnce();
    api.publish.mockClear();
    await controller.request({ reload: true });
    expect(api.publish).toHaveBeenCalledOnce();
    expect(api.settled).toHaveBeenCalledTimes(2);
  });

  it("publishes only the list whose visible title actually changed", async () => {
    const { api, controller, snapshots } = setup();
    await controller.shown();
    const initial = snapshots.at(-1)!;
    api.publish.mockClear();
    controller.titleChanged({ noteId: "a", contextId: "b", title: "Elsewhere" });
    controller.titleChanged({ noteId: "global", contextId: null, title: "Global" });
    expect(api.publish).not.toHaveBeenCalled();
    controller.titleChanged({ noteId: "a", contextId: "a", title: "Renamed" });
    expect(api.publish).toHaveBeenCalledTimes(1);
    expect(snapshots.at(-1)!.globals).toBe(initial.globals);
    expect(snapshots.at(-1)!.notes[0].title).toBe("Renamed");
    expect(initial.notes[0].title).toBe("a");
  });

  it("keeps global and incoming regional titles distinct during a switch", async () => {
    const { api, controller, snapshots, setActive } = setup();
    await controller.shown();
    setActive("b");
    const gate = deferred<NoteSummary[]>();
    api.list.mockImplementationOnce(() => gate.promise);
    const loading = controller.request();
    await vi.waitFor(() => expect(api.list).toHaveBeenCalledWith("b"));
    controller.titleChanged({ noteId: "global", contextId: null, title: "Updated global" });
    const globals = snapshots.at(-1)!.globals;
    controller.titleChanged({ noteId: "global", contextId: "b", title: "" });
    gate.resolve([{ id: "global", contextId: "b", title: "Old regional title" }]);
    await loading;
    expect(snapshots.at(-1)!.globals).toBe(globals);
    expect(globals[0].title).toBe("Updated global");
    expect(snapshots.at(-1)!.notes[0].title).toBe("");
  });

  it("loads only the session membership needed by the requested operation", async () => {
    const { api, controller, setActive } = setup();
    await controller.shown();
    expect(api.loadSession.mock.calls).toEqual([["a", true]]);
    api.loadSession.mockClear();
    await controller.request({ reload: true });
    expect(api.loadSession).not.toHaveBeenCalled();
    setActive("b");
    await controller.request();
    expect(api.loadSession.mock.calls).toEqual([["b", false]]);
    api.loadSession.mockClear();
    setActive(null);
    await controller.request();
    expect(api.loadSession).not.toHaveBeenCalled();
    await controller.shown();
    expect(api.loadSession.mock.calls).toEqual([["_global_only_", true]]);
  });
  it("a deletion's complete redirect snapshot preserves unrelated renamed editors", async () => {
    const { api, controller, snapshots, setActive } = setup();
    await controller.request({ restore: true });
    api.restore.mockClear(); api.suspend.mockClear();
    setActive("renamed");
    await controller.contextDeleted("other", [], { a: "renamed" }, 2);
    await controller.renamed("a", "obsolete", { a: "obsolete" }, 1);
    expect(snapshots.at(-1)?.contextId).toBe("renamed");
    expect(snapshots.at(-1)?.openNotes).toEqual(["local-a"]);
    expect(api.restore).not.toHaveBeenCalled();
    expect(api.suspend).not.toHaveBeenCalled();
  });
  it("context deletion cancels an older load and never restores deleted ids from stale session data", async () => {
    const { api, controller, snapshots } = setup();
    await controller.request({ restore: true });
    const older = deferred<NoteSummary[]>();
    api.list.mockImplementationOnce(() => older.promise);
    const refresh = controller.request({ reload: true, restore: true });
    await Promise.resolve(); await Promise.resolve();
    const deletion = controller.contextDeleted("a", ["local-a"], {}, 2);
    await controller.renamed("a", "obsolete", { a: "obsolete" }, 1);
    expect(snapshots.at(-1)?.contextId).toBe("a");
    expect(snapshots.at(-1)?.notes).toEqual([]);
    expect(snapshots.at(-1)?.openNotes).toEqual([]);
    expect(snapshots.at(-1)?.openGlobals).toEqual(["global"]);
    api.restore.mockClear();
    api.list.mockImplementation(async () => []);
    older.resolve([{ id: "local-a", contextId: "a", title: "Deleted" }]);
    await Promise.all([refresh, deletion]);
    expect(snapshots.at(-1)?.notes).toEqual([]);
    expect(api.restore.mock.calls).not.toContainEqual(["local-a", "a"]);
  });
  it("out-of-order rename notifications apply the newest complete redirect map", async () => {
    const { api, controller, setActive, snapshots } = setup();
    await controller.request({ restore: true });
    api.suspend.mockClear(); api.restore.mockClear();
    api.list.mockImplementation(async context => [{ id: "a", contextId: context, title: "Original" }]);
    setActive("c");
    await controller.renamed("b", "c", { a: "c", b: "c" }, 2);
    await controller.renamed("a", "b", { a: "b" }, 1);
    controller.titleChanged({ noteId: "a", contextId: "a", title: "Latest" });
    expect(snapshots.at(-1)?.contextId).toBe("c");
    expect(snapshots.at(-1)?.notes[0].title).toBe("Latest");
    expect(api.suspend).not.toHaveBeenCalled();
    expect(api.restore).not.toHaveBeenCalled();
  });
  it("context renames keep open windows and translate delayed title events", async () => {
    const { api, controller, setActive, snapshots } = setup();
    await controller.request({ restore: true });
    api.restore.mockClear(); api.suspend.mockClear();
    api.list.mockImplementation(async context => [{ id: context ? "a" : "global", contextId: context, title: "Original" }]);
    setActive("renamed");
    await controller.renamed("a", "renamed");
    expect(snapshots.at(-1)?.contextId).toBe("renamed");
    expect(snapshots.at(-1)?.openNotes).toEqual(["local-a"]);
    expect(api.restore).not.toHaveBeenCalled();
    expect(api.suspend).not.toHaveBeenCalled();
    controller.titleChanged({ noteId: "a", contextId: "a", title: "Latest" });
    expect(snapshots.at(-1)?.notes[0]).toEqual({ id: "a", contextId: "renamed", title: "Latest" });
  });
  it("coalesces startup requests and never suspends/restores for duplicate foreground events", async () => {
    const { api, controller, setActive } = setup();
    await Promise.all([controller.request({ restore: true }), controller.request(), controller.request()]);
    expect(api.restore.mock.calls).toEqual([["local-a", "a"], ["global", null]]);
    api.restore.mockClear(); api.list.mockClear();
    await controller.request();
    expect(api.restore).not.toHaveBeenCalled();
    expect(api.list).not.toHaveBeenCalled();
    setActive("b"); await controller.request();
    expect(api.suspend).toHaveBeenCalledWith(["local-a"], "a", false, "b", "local-b");
    expect(api.restore.mock.calls).toEqual([["local-b", "b"]]);
    expect(api.list.mock.calls).toEqual([["b"]]);
    const suspendedAt = api.suspend.mock.invocationCallOrder[0];
    const restoredAt = api.restore.mock.invocationCallOrder[0];
    expect(api.getActive.mock.invocationCallOrder.filter(n => n > suspendedAt && n < restoredAt)).toHaveLength(1);
  });

  it("discards an old read on A → B → A without hiding A or publishing B", async () => {
    const { api, controller, setActive, snapshots } = setup();
    await controller.request({ restore: true });
    const gate = deferred<NoteSummary[]>();
    api.list.mockImplementation(async context => context === "b" ? gate.promise : []);
    setActive("b"); const switching = controller.request();
    await vi.waitFor(() => expect(api.list).toHaveBeenCalledWith("b"));
    setActive("a"); void controller.request();
    gate.resolve([{ id: "stale", contextId: "b", title: "Must not appear" }]);
    await switching;
    expect(api.suspend).not.toHaveBeenCalled();
    expect(snapshots.some(snapshot => snapshot.contextId === "b")).toBe(false);
  });

  it("keeps current editors visible if prefetch fails and allows retry", async () => {
    const { api, controller, setActive, snapshots } = setup();
    await controller.request({ restore: true });
    setActive("b");
    api.list.mockRejectedValueOnce(new Error("read failed"));
    await controller.request();
    expect(api.suspend).not.toHaveBeenCalled();
    expect(snapshots.at(-1)?.contextId).toBe("a");
    expect(api.error).toHaveBeenCalledWith(expect.objectContaining({ message: "read failed" }));
    await controller.request({ reload: true });
    expect(snapshots.at(-1)?.contextId).toBe("b");
  });

  it("uses the latest target after suspension, including a return to the previous context", async () => {
    const { api, controller, setActive, snapshots } = setup();
    await controller.request({ restore: true });
    const gate = deferred<void>();
    api.suspend.mockImplementationOnce(async () => { await gate.promise; return true; });
    setActive("b"); const switching = controller.request();
    await vi.waitFor(() => expect(api.suspend).toHaveBeenCalled());
    setActive("a"); void controller.request(); gate.resolve();
    await switching;
    expect(snapshots.at(-1)?.contextId).toBe("a");
    expect(api.restore.mock.calls.filter(([id]) => id === "local-a")).toHaveLength(2);
    expect(api.restore.mock.calls.some(([id]) => id === "local-b")).toBe(false);
  });

  it("keeps A's editor when native cancels an obsolete switch before hiding it", async () => {
    const { api, controller, setActive, snapshots } = setup();
    await controller.request({ restore: true });
    api.restore.mockClear();
    api.suspend.mockImplementationOnce(async () => { setActive("a"); return false; });
    setActive("b");
    await controller.request();
    expect(api.restore).not.toHaveBeenCalled();
    expect(snapshots.at(-1)?.openNotes).toEqual(["local-a"]);
  });

  it.each(["local-a", "global"])("restores %s again when its old reply arrives after collapse and reopen", async (delayedId) => {
    const { api, controller, snapshots } = setup();
    const reply = deferred<boolean>();
    const started = deferred<void>();
    api.restore.mockImplementation(async id => {
      if (id !== delayedId) return true;
      started.resolve();
      return reply.promise;
    });
    const initial = controller.shown();
    await started.promise;
    controller.pause();
    const reopened = controller.shown();
    reply.resolve(true);
    await Promise.all([initial, reopened]);
    expect(api.restore.mock.calls.filter(([id]) => id === delayedId)).toHaveLength(2);
    expect(snapshots.at(-1)?.openNotes).toEqual(["local-a"]);
    expect(snapshots.at(-1)?.openGlobals).toEqual(["global"]);
  });

  it("prevents late restores and publishes after collapse or component teardown", async () => {
    for (const stop of ["pause", "dispose"] as const) {
      const { api, controller } = setup();
      const gate = deferred<NoteSummary[]>();
      api.list.mockImplementationOnce(async () => gate.promise);
      const loading = controller.request({ restore: true });
      await vi.waitFor(() => expect(api.list).toHaveBeenCalled());
      controller[stop](); gate.resolve([]); await loading;
      expect(api.restore).not.toHaveBeenCalled();
      expect(api.publish).not.toHaveBeenCalled();
      if (stop === "pause") {
        await controller.shown();
        expect(api.restore).toHaveBeenCalledWith("global", null);
      }
    }
  });

  it("retains newer title events and excludes notes permanently closed during a read", async () => {
    const { api, controller, snapshots } = setup();
    const gate = deferred<NoteSummary[]>();
    api.list.mockImplementationOnce(async () => gate.promise);
    const loading = controller.request({ restore: true });
    await vi.waitFor(() => expect(api.list).toHaveBeenCalled());
    controller.titleChanged({ noteId: "global", contextId: null, title: "Latest title" });
    controller.closed("local-a");
    gate.resolve([{ id: "global", contextId: null, title: "Old title" }]); await loading;
    expect(snapshots.at(-1)?.globals[0].title).toBe("Latest title");
    expect(api.restore.mock.calls).toEqual([["global", null]]);
  });

  it("retries only unfinished restores and preserves session intent when leaving a partial restore", async () => {
    const { api, controller, setActive } = setup();
    api.loadSession.mockResolvedValue({ openContextNotes: ["first", "second"], openGlobalNotes: [] });
    api.restore.mockImplementation(async id => { if (id === "second") throw new Error("window creation failed"); return true; });
    await controller.request({ restore: true });
    await controller.request({ reload: true });
    expect(api.restore.mock.calls.filter(([id]) => id === "first")).toHaveLength(1);
    setActive("b"); await controller.request();
    expect(api.suspend).toHaveBeenCalledWith(["first"], "a", true, "b", "first");
  });
});
