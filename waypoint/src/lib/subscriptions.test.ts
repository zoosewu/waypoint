import { expect, it, vi } from "vitest";
import { createSubscriptions } from "./subscriptions";

it("deduplicates registration and cleans up once", async () => {
  const scope = createSubscriptions();
  const cleanup = vi.fn();
  const subscribe = vi.fn(async () => cleanup);
  await Promise.all([scope.add("event", subscribe), scope.add("event", subscribe)]);
  expect(subscribe).toHaveBeenCalledTimes(1);
  scope.dispose(); scope.dispose();
  expect(cleanup).toHaveBeenCalledTimes(1);
  expect(scope.active()).toBe(false);
});

it("releases a listener whose registration finishes after teardown", async () => {
  const scope = createSubscriptions();
  let complete!: (cleanup: () => void) => void;
  const registration = scope.add("late", () => new Promise(resolve => { complete = resolve; }));
  await Promise.resolve();
  scope.dispose();
  const cleanup = vi.fn(); complete(cleanup); await registration;
  expect(cleanup).toHaveBeenCalledTimes(1);
  const subscribe = vi.fn(async () => vi.fn());
  await scope.add("new", subscribe);
  expect(subscribe).not.toHaveBeenCalled();
});

it("allows failed subscriptions to retry without duplicating successful ones", async () => {
  const scope = createSubscriptions();
  const subscribe = vi.fn().mockRejectedValueOnce(new Error("IPC failed")).mockResolvedValue(vi.fn());
  await expect(scope.add("event", subscribe)).rejects.toThrow("IPC failed");
  await scope.add("event", subscribe);
  await scope.add("event", subscribe);
  expect(subscribe).toHaveBeenCalledTimes(2);
  scope.dispose();
});

it("releases remaining listeners when native teardown rejects", async () => {
  const scope = createSubscriptions();
  const remaining = vi.fn();
  await scope.add("gone", async () => async () => { throw new Error("window destroyed"); });
  await scope.add("other", async () => remaining);
  scope.dispose();
  await Promise.resolve();
  expect(remaining).toHaveBeenCalledTimes(1);
});
