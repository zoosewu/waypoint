import type { NoteSettingsPatch } from "./types";

/** Debounce UI settings; serialize writes and preserve every pending field on failure. */
export function createSettingsSaver(write: (patch: NoteSettingsPatch) => Promise<void>) {
  let pending: NoteSettingsPatch | undefined;
  let running: Promise<void> | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let disposed = false;

  function merge(patch: NoteSettingsPatch, restore = false) {
    pending = restore ? { ...patch, ...pending } : { ...pending, ...patch };
  }

  async function drain() {
    while (pending) {
      const patch = pending;
      pending = undefined;
      try { await write(patch); }
      catch (error) {
        if (!disposed) merge(patch, true);
        throw error;
      }
    }
  }

  function start(): Promise<void> {
    running = drain().then(() => {
      running = undefined;
      if (pending) return start();
    }, error => { running = undefined; throw error; });
    return running;
  }

  function flush(): Promise<void> {
    clearTimeout(timer);
    timer = undefined;
    return running ?? (pending ? start() : Promise.resolve());
  }

  return {
    schedule(patch: NoteSettingsPatch) {
      if (disposed) return;
      merge(patch);
      clearTimeout(timer);
      timer = setTimeout(() => { timer = undefined; flush().catch(() => {}); }, 150);
    },
    flush,
    dispose() { disposed = true; clearTimeout(timer); pending = undefined; },
  };
}
