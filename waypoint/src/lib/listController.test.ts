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
    getActive: vi.fn(async () => active),
    list: vi.fn(async (context: string | null): Promise<NoteSummary[]> => [{ id: context ?? "global", contextId: context, title: context ?? "Global" }]),
    loadSession: vi.fn(async (context: string) => ({ openContextNotes: [`local-${context}`], openGlobalNotes: ["global"] })),
    saveSession: vi.fn(async () => {}),
    suspend: vi.fn(async (..._args: unknown[]) => {}),
    restore: vi.fn(async (_id: string, _context: string | null) => true),
    publish: vi.fn((snapshot: ListSnapshot) => { snapshots.push(snapshot); }),
    error: vi.fn(), settled: vi.fn(),
  };
  const controller = createListController(api);
  return { api, controller, snapshots, setActive: (value: string | null) => { active = value; } };
}

describe("list coordination", () => {
  it("coalesces startup requests and never suspends/restores for duplicate foreground events", async () => {
    const { api, controller, setActive } = setup();
    await Promise.all([controller.request({ restore: true }), controller.request(), controller.request()]);
    expect(api.restore.mock.calls).toEqual([["local-a", "a"], ["global", null]]);
    api.restore.mockClear(); api.list.mockClear();
    await controller.request();
    expect(api.restore).not.toHaveBeenCalled();
    expect(api.list).not.toHaveBeenCalled();
    setActive("b"); await controller.request();
    expect(api.suspend).toHaveBeenCalledWith(["local-a"], "a", false);
    expect(api.restore.mock.calls).toEqual([["local-b", "b"]]);
    expect(api.list.mock.calls).toEqual([["b"]]);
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
    api.suspend.mockImplementationOnce(async () => gate.promise);
    setActive("b"); const switching = controller.request();
    await vi.waitFor(() => expect(api.suspend).toHaveBeenCalled());
    setActive("a"); void controller.request(); gate.resolve();
    await switching;
    expect(snapshots.at(-1)?.contextId).toBe("a");
    expect(api.restore.mock.calls.filter(([id]) => id === "local-a")).toHaveLength(2);
    expect(api.restore.mock.calls.some(([id]) => id === "local-b")).toBe(false);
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
    expect(api.saveSession).not.toHaveBeenCalled();
    expect(api.suspend).toHaveBeenCalledWith(["first"], "a", true);
  });
});
