/** Deduplicate registrations and immediately release subscriptions that finish after teardown. */
export function createSubscriptions() {
  type Cleanup = () => void | Promise<void>;
  let disposed = false;
  const registrations = new Map<string, Promise<void>>();
  const cleanups = new Set<Cleanup>();
  function release(cleanup: Cleanup) {
    // Teardown may run after the native window has already disappeared.
    try { void Promise.resolve(cleanup()).catch(() => {}); } catch { /* Release the remaining listeners too. */ }
  }
  return {
    active: () => !disposed,
    add(key: string, subscribe: () => Promise<Cleanup>): Promise<void> {
      if (disposed) return Promise.resolve();
      const existing = registrations.get(key);
      if (existing) return existing;
      const registration = Promise.resolve().then(subscribe).then(cleanup => {
        if (disposed) release(cleanup);
        else cleanups.add(cleanup);
      }, error => { registrations.delete(key); throw error; });
      registrations.set(key, registration);
      return registration;
    },
    dispose() {
      disposed = true;
      for (const cleanup of cleanups) release(cleanup);
      cleanups.clear();
    },
  };
}
