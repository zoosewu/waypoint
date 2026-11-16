import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createSettingsSaver } from "./settingsSaver";

describe("settings saver", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("debounces rapid changes and merges distinct fields with the newest values", async () => {
    const write = vi.fn().mockResolvedValue(undefined);
    const saver = createSettingsSaver(write);
    saver.schedule({ opacity: 0.2 });
    saver.schedule({ fontSize: 18 });
    saver.schedule({ opacity: 0.8 });
    expect(write).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(150);
    expect(write.mock.calls).toEqual([[{ fontSize: 18, opacity: 0.8 }]]);
  });

  it("flushes before the timer and waits for all queued settings in order", async () => {
    let release!: () => void;
    const write = vi.fn().mockImplementationOnce(() => new Promise<void>(resolve => { release = resolve; })).mockResolvedValue(undefined);
    const saver = createSettingsSaver(write);
    saver.schedule({ opacity: 0.2 });
    const first = saver.flush();
    saver.schedule({ opacity: 0.8, fontSize: 20 });
    const last = saver.flush();
    expect(write.mock.calls).toEqual([[{ opacity: 0.2 }]]);
    release();
    await Promise.all([first, last]);
    expect(write.mock.calls).toEqual([[{ opacity: 0.2 }], [{ opacity: 0.8, fontSize: 20 }]]);
  });

  it("preserves failed fields while newer edits replace only matching fields", async () => {
    let reject!: (error: Error) => void;
    const write = vi.fn().mockImplementationOnce(() => new Promise<void>((_, fail) => { reject = fail; })).mockResolvedValue(undefined);
    const saver = createSettingsSaver(write);
    saver.schedule({ opacity: 0.2, fontSize: 20 });
    const first = saver.flush();
    saver.schedule({ fontSize: 22 });
    reject(new Error("disk full"));
    await expect(first).rejects.toThrow("disk full");
    saver.schedule({ opacity: 0.9 });
    await saver.flush();
    expect(write.mock.calls[1]).toEqual([{ opacity: 0.9, fontSize: 22 }]);
  });

  it("cancels delayed writes when the editor is destroyed", async () => {
    const write = vi.fn().mockResolvedValue(undefined);
    const saver = createSettingsSaver(write);
    saver.schedule({ opacity: 0.2 });
    saver.dispose();
    saver.schedule({ fontSize: 20 });
    await saver.flush();
    await vi.runAllTimersAsync();
    expect(write).not.toHaveBeenCalled();
  });
});
