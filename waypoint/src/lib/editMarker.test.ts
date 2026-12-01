import { expect, it, vi } from "vitest";
import { createEditMarker } from "./editMarker";

it("coalesces typing and selection events until the next focus period", async () => {
  const mark = vi.fn(async () => {});
  const marker = createEditMarker(mark);
  for (let i = 0; i < 100; i++) marker.touch();
  expect(mark).toHaveBeenCalledTimes(1);
  marker.reset(); marker.touch();
  expect(mark).toHaveBeenCalledTimes(2);
  marker.dispose(); marker.reset(); marker.touch();
  expect(mark).toHaveBeenCalledTimes(2);
});

it("retries failures without letting old focus failures invalidate a newer success", async () => {
  let reject!: (error: Error) => void;
  const mark = vi.fn<() => Promise<void>>().mockImplementationOnce(() => new Promise((_done, fail) => { reject = fail; })).mockResolvedValue(undefined);
  const marker = createEditMarker(mark);
  marker.touch(); marker.reset(); marker.touch();
  reject(new Error("old failure")); await Promise.resolve();
  marker.touch();
  expect(mark).toHaveBeenCalledTimes(2);
  mark.mockRejectedValueOnce(new Error("retry"));
  marker.reset(); marker.touch(); await Promise.resolve();
  marker.touch();
  expect(mark).toHaveBeenCalledTimes(4);
});
