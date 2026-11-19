/** One write at a time; edits received during a write replace the pending snapshot. */
export function createContentSaver(write: (content: string) => Promise<void>, initialContent?: string) {
  let pending: string | undefined;
  let saved = initialContent;
  let running: Promise<void> | undefined;

  async function drain() {
    while (pending !== undefined) {
      const content = pending;
      pending = undefined;
      if (content === saved) continue;
      try {
        await write(content);
        saved = content;
      } catch (error) {
        saved = undefined; // A lost reply can follow a completed disk write.
        // Keep the newest edit available for an explicit retry/close.
        if (pending === undefined) pending = content;
        throw error;
      }
    }
  }

  function start(): Promise<void> {
    running = drain().then(() => {
      running = undefined;
      // A caller may enqueue between drain finishing and this continuation.
      if (pending !== undefined) return start();
    }, error => {
      running = undefined;
      throw error;
    });
    return running;
  }

  return {
    save(content: string): Promise<void> {
      pending = content;
      if (!running) return start();
      return running;
    },
  };
}
