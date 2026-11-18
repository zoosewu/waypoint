import { expect, it, vi } from "vitest";
import { createAsyncOperations } from "./asyncOperations";

function deferred<T>() {
  let resolve!: (value: T) => void, reject!: (error: Error) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

it("deduplicates a pending field while allowing independent operations", async () => {
  const changes = vi.fn();
  const operations = createAsyncOperations<string>(changes);
  const first = deferred<string>();
  const success = vi.fn(), failure = vi.fn(), work = vi.fn(() => first.promise);
  const pending = operations.run("hotkey", work, success, failure);
  expect(operations.run("hotkey", work, success, failure)).toBe(pending);
  await operations.run("taskbar", async () => true, success, failure);
  expect(work).toHaveBeenCalledTimes(1);
  expect(changes.mock.lastCall?.[0]).toEqual(new Set(["hotkey"]));
  first.resolve("captured value"); await pending;
  expect(success.mock.calls).toEqual([[true], ["captured value"]]);
  expect(changes.mock.lastCall?.[0]).toEqual(new Set());
  expect(failure).not.toHaveBeenCalled();
});

it("releases failures so the same field can be retried", async () => {
  const operations = createAsyncOperations<string>(() => {});
  const failure = vi.fn(), success = vi.fn();
  await operations.run("load", async () => { throw new Error("offline"); }, success, failure);
  await operations.run("load", async () => "recovered", success, failure);
  expect(failure).toHaveBeenCalledTimes(1);
  expect(success).toHaveBeenCalledWith("recovered");
});

it("waits for issued settings before restart without waiting for its own operation", async () => {
  const operations = createAsyncOperations<string>(() => {});
  const write = deferred<void>(), read = deferred<void>(), restart = vi.fn(), noop = () => {};
  const reading = operations.run("read", () => read.promise, noop, noop);
  const saving = operations.run("save", () => write.promise, noop, noop);
  const restarting = operations.run("restart", async () => { await operations.waitForOthers("restart", ["read"]); restart(); }, noop, noop);
  await Promise.resolve(); expect(restart).not.toHaveBeenCalled();
  write.resolve(); await Promise.all([saving, restarting]);
  expect(restart).toHaveBeenCalledTimes(1);
  read.resolve(); await reading;
});

it("does not start queued work after teardown", async () => {
  const operations = createAsyncOperations<string>(() => {});
  const work = vi.fn(async () => true), callback = vi.fn();
  const queued = operations.run("save", work, callback, callback);
  operations.dispose(); await queued;
  await operations.run("later", work, callback, callback);
  expect(work).not.toHaveBeenCalled();
  expect(callback).not.toHaveBeenCalled();
});

it("lets issued writes finish without success, failure, or busy callbacks after teardown", async () => {
  const changed = vi.fn(), callback = vi.fn();
  const operations = createAsyncOperations<string>(changed);
  const saved = deferred<string>(), failed = deferred<string>();
  const a = operations.run("a", () => saved.promise, callback, callback);
  const b = operations.run("b", () => failed.promise, callback, callback);
  await Promise.resolve();
  operations.dispose(); changed.mockClear();
  saved.resolve("saved"); failed.reject(new Error("failed"));
  await Promise.all([a, b]);
  expect(callback).not.toHaveBeenCalled();
  expect(changed).not.toHaveBeenCalled();
});
