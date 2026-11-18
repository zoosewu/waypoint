/** One operation per field, independent fields in parallel, no UI callbacks after teardown. */
export function createAsyncOperations<Key extends string>(changed: (pending: ReadonlySet<Key>) => void) {
  let disposed = false;
  const running = new Map<Key, Promise<void>>();
  return {
    active: () => !disposed,
    async waitForOthers(key: Key, ignore: readonly Key[] = []) {
      while (!disposed) {
        const others = [...running].filter(([current]) => current !== key && !ignore.includes(current)).map(([, job]) => job);
        if (!others.length) return;
        await Promise.all(others);
      }
    },
    run<T>(key: Key, work: () => Promise<T>, success: (value: T) => void, failure: (error: unknown) => void): Promise<void> {
      if (disposed) return Promise.resolve();
      const existing = running.get(key);
      if (existing) return existing;
      const job = Promise.resolve().then(async () => {
        if (disposed) return;
        try {
          const result = await work();
          if (!disposed) success(result);
        } catch (error) { if (!disposed) failure(error); }
      }).finally(() => {
        running.delete(key);
        if (!disposed) changed(new Set(running.keys()));
      });
      running.set(key, job);
      changed(new Set(running.keys()));
      return job;
    },
    dispose() { disposed = true; },
  };
}
