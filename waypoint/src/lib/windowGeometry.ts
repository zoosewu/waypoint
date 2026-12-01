/** Share in-flight measurements and recapture after native move, resize or scale events. */
export function trackWindowGeometry(measure: () => Promise<boolean>) {
  let revision = 0;
  let measured = -1;
  let sampling = -1;
  let running: Promise<boolean> | undefined;

  async function capture() {
    const requested = revision;
    while (measured < requested) {
      if (!running) {
        sampling = revision;
        running = measure().then(success => {
          if (success) measured = sampling;
          return success;
        }).finally(() => { running = undefined; });
      }
      const attempt = sampling;
      if (!await running && attempt >= requested) return;
    }
  }

  return { invalidate() { revision++; }, capture };
}
