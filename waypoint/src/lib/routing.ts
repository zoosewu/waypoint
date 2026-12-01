import type { ViewType } from "./types";

export function parseRouteParams(hash: string) {
  const params = new URLSearchParams(hash.replace(/^[#?]/, ""));
  const requested = params.get("view") ?? "list";
  const noteId = params.get("noteId");
  const valid = ["list", "note", "help", "settings"].includes(requested);
  const view: ViewType = valid && (requested !== "note" || noteId)
    ? requested as ViewType : "list";
  return { view, noteId, contextId: params.get("contextId") };
}
