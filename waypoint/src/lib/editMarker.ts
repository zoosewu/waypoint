/** Native last-edited membership only needs one successful update per focus period. */
export function createEditMarker(mark: () => Promise<unknown>) {
  let marked = false;
  let disposed = false;
  let generation = 0;
  return {
    touch() {
      if (disposed || marked) return;
      marked = true;
      const current = generation;
      void mark().catch(() => { if (!disposed && generation === current) marked = false; });
    },
    reset() { marked = false; generation++; },
    dispose() { disposed = true; generation++; },
  };
}
