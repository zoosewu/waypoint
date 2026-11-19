import { describe, expect, it, vi } from "vitest";
import { createContentSaver } from "./contentSaver";

function deferred() {
  let resolve!: () => void;
  const promise = new Promise<void>(done => { resolve = done; });
  return { promise, resolve };
}

describe("content saver", () => {
  it("acknowledges loaded content without writing and persists a later revert", async () => {
    const write = vi.fn().mockResolvedValue(undefined);
    const saver = createContentSaver(write, "loaded");
    await saver.save("loaded");
    expect(write).not.toHaveBeenCalled();
    await saver.save("edited");
    await saver.save("loaded");
    expect(write.mock.calls).toEqual([["edited"], ["loaded"]]);
  });

  it("writes a revert after an ambiguous save failure", async () => {
    const write = vi.fn().mockRejectedValueOnce(new Error("lost acknowledgement")).mockResolvedValue(undefined);
    const saver = createContentSaver(write, "original");
    await expect(saver.save("edited")).rejects.toThrow("lost acknowledgement");
    await saver.save("original");
    expect(write.mock.calls).toEqual([["edited"], ["original"]]);
  });
  it("serializes writes, coalesces intermediate edits, and waits for the newest snapshot", async () => {
    const first = deferred();
    const write = vi.fn().mockImplementationOnce(() => first.promise).mockResolvedValue(undefined);
    const saver = createContentSaver(write);
    const a = saver.save("a");
    saver.save("b");
    const last = saver.save("c");
    expect(write.mock.calls).toEqual([["a"]]);
    first.resolve();
    await Promise.all([a, last]);
    expect(write.mock.calls).toEqual([["a"], ["c"]]);
    await saver.save("c");
    expect(write).toHaveBeenCalledTimes(2);
  });

  it("allows empty content and returning to a previously saved value", async () => {
    const write = vi.fn().mockResolvedValue(undefined);
    const saver = createContentSaver(write);
    await saver.save("");
    await saver.save("body");
    await saver.save("");
    expect(write.mock.calls).toEqual([[""], ["body"], [""]]);
  });

  it("does not lose an edit queued immediately after a deduplicated save", async () => {
    const write = vi.fn().mockResolvedValue(undefined);
    const saver = createContentSaver(write);
    await saver.save("saved");
    const unchanged = saver.save("saved");
    const newest = saver.save("new");
    await Promise.all([unchanged, newest]);
    expect(write.mock.calls).toEqual([["saved"], ["new"]]);
  });

  it("retries a failed snapshot and preserves newer edits", async () => {
    const first = deferred();
    const write = vi.fn().mockImplementationOnce(async () => {
      await first.promise;
      throw new Error("disk full");
    }).mockResolvedValue(undefined);
    const saver = createContentSaver(write);
    const attempt = saver.save("old");
    saver.save("new");
    first.resolve();
    await expect(attempt).rejects.toThrow("disk full");
    await saver.save("new");
    expect(write.mock.calls).toEqual([["old"], ["new"]]);
  });
});
