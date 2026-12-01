import type { NoteSummary } from "./types";

export function orderAfterDrop(notes: NoteSummary[], sourceId: string, targetId: string): string[] | undefined {
  if (sourceId === targetId) return;
  const order = notes.map(note => note.id);
  const from = order.indexOf(sourceId);
  const to = order.indexOf(targetId);
  if (from < 0 || to < 0) return;
  order.splice(from, 1);
  order.splice(to, 0, sourceId);
  return order;
}
