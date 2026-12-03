import type { NoteSummary, Session } from "./types";

type Context = string | null;
export interface ListSnapshot {
  contextId: Context;
  globals: NoteSummary[];
  notes: NoteSummary[];
  openGlobals: string[];
  openNotes: string[];
}
interface Dependencies {
  getActive(): Promise<Context>;
  open(id: string, context: Context): Promise<void>;
  list(context: Context): Promise<NoteSummary[]>;
  loadSession(context: string, includeGlobals: boolean): Promise<Session>;
  suspend(ids: string[], context: Context, preserveSession: boolean, expectedTarget: string, incomingNote?: string): Promise<boolean | string>;
  restore(id: string, context: Context): Promise<unknown>;
  publish(snapshot: ListSnapshot): void;
  error(error: unknown): void;
  settled(): void;
}

function reuseUnchangedList(previous: NoteSummary[], incoming: NoteSummary[]) {
  if (previous.length !== incoming.length) return incoming;
  return incoming.every((note, index) => {
    const old = previous[index];
    return old.id === note.id && old.contextId === note.contextId && old.title === note.title;
  }) ? previous : incoming;
}

/** One owner for startup, list reactivation, refreshes and foreground changes. */
export function createListController(api: Dependencies) {
  let snapshot: ListSnapshot = { contextId: null, globals: [], notes: [], openGlobals: [], openNotes: [] };
  let initialized = false;
  let suspended = false;
  // Native may show the first destination note before a newer request wins.
  let handoff: { context: string; id: string } | undefined;
  let restoreRegion = false;
  let regionIncomplete = false;
  let restoreGlobals = false;
  let reload = false;
  let paused = false;
  let disposed = false;
  let revision = 0;
  let lastPauseRevision = 0;
  let pending = false;
  let running: Promise<void> | undefined;
  const closed = new Set<string>();
  const pendingOpens = new Map<string, symbol>();
  let pendingTitles: Map<Context, Map<string, string>> | undefined;
  const renamed = new Map<string, string>();
  let renameRevision = 0;
  const key = (context: Context) => context ?? "_global_only_";
  let lastPublished: ListSnapshot | undefined;
  function publish() {
    if (disposed || paused || snapshot === lastPublished) return;
    lastPublished = snapshot;
    api.publish({ ...snapshot });
  }

  function recordOpen(id: string, field: "openNotes" | "openGlobals") {
    if (!snapshot[field].includes(id)) snapshot = { ...snapshot, [field]: [...snapshot[field], id] };
  }

  function request(options: { reload?: boolean; restore?: boolean } = {}): Promise<void> {
    if (disposed || paused) return Promise.resolve();
    reload ||= options.reload ?? false;
    restoreGlobals ||= options.restore ?? false;
    restoreRegion ||= options.restore ?? false;
    revision++;
    pending = true;
    return running ?? start();
  }

  function start(): Promise<void> {
    running = Promise.resolve().then(drain).then(() => {
      running = undefined;
      if (pending && !paused && !disposed) return start();
    });
    return running;
  }

  async function drain() {
    while (pending && !disposed && !paused) {
      pending = false;
      const version = revision;
      const current = () => !disposed && !paused && revision === version;
      // Events received during this read override its older disk snapshot.
      pendingTitles = new Map();
      async function targetStillCurrent(target: Context) {
        if (!current()) return false;
        const active = await api.getActive();
        if (!current()) return false;
        if (active === target) return true;
        pending = true;
        revision++;
        return false;
      }
      try {
        const target = await api.getActive();
        if (!current()) continue;
        const changing = initialized && target !== snapshot.contextId;
        if (initialized && !changing && !reload && !restoreGlobals && !restoreRegion && !suspended) continue;
        const refreshGlobals = !initialized || reload || restoreGlobals;
        const shouldRestoreRegion = !initialized || changing || suspended || restoreRegion;
        const [globals, notes, session] = await Promise.all([
          refreshGlobals ? api.list(null) : undefined,
          target ? api.list(target) : Promise.resolve([]),
          restoreGlobals || (target !== null && shouldRestoreRegion)
            ? api.loadSession(key(target), restoreGlobals)
            : undefined,
        ]);
        if (!await targetStillCurrent(target)) continue;
        // Prefetch before hiding editors: a failed read leaves the current view intact.
        const source = handoff ? renamed.get(handoff.context) ?? handoff.context : snapshot.contextId;
        if (handoff ? source !== target : changing && !suspended) {
          const incoming = target ? session?.openContextNotes.find(id => !closed.has(id)) : undefined;
          const sourceNotes = handoff ? [handoff.id] : [...snapshot.openNotes];
          const applied = await api.suspend(sourceNotes, source, handoff !== undefined || regionIncomplete, key(target), incoming);
          if (applied === false) { pending = true; continue; }
          if (disposed || version <= lastPauseRevision) continue;
          handoff = typeof applied === "string" && target !== null ? { context: target, id: applied } : undefined;
          suspended = true;
          snapshot = { ...snapshot, openNotes: [] };
          if (!await targetStillCurrent(target)) continue;
        }
        const patch = (items: NoteSummary[], context: Context) => {
          const titles = pendingTitles?.get(context);
          if (!titles?.size) return items;
          let result = items;
          items.forEach((item, index) => {
            const title = titles.get(item.id);
            if (title === undefined || title === item.title) return;
            if (result === items) result = items.slice();
            result[index] = { ...item, title };
          });
          return result;
        };
        const nextNotes = patch(notes, target);
        snapshot = {
          ...snapshot,
          contextId: target,
          globals: globals ? reuseUnchangedList(snapshot.globals, patch(globals, null)) : snapshot.globals,
          notes: changing ? nextNotes : reuseUnchangedList(snapshot.notes, nextNotes),
        };
        if (handoff && !closed.has(handoff.id)) recordOpen(handoff.id, "openNotes");
        handoff = undefined;
        pendingTitles = undefined;
        initialized = true;
        suspended = false;
        reload = false;
        restoreRegion = shouldRestoreRegion;
        publish();
        if (restoreRegion) {
          regionIncomplete = true;
          for (const id of target ? session?.openContextNotes ?? [] : []) {
            if (!current()) break;
            if (closed.has(id) || snapshot.openNotes.includes(id)) continue;
            // Native restore validates the active context before and after showing the window.
            const restored = await api.restore(id, target);
            if (restored === false && !await targetStillCurrent(target)) break;
            // Track completed restores even when a newer foreground event arrived:
            // the next switch must suspend these windows too.
            if (!disposed && version > lastPauseRevision && restored !== false && !closed.has(id)) {
              recordOpen(id, "openNotes");
            }
          }
          if (!current()) continue;
          restoreRegion = false;
          regionIncomplete = false;
        }
        if (restoreGlobals) {
          for (const id of session?.openGlobalNotes ?? []) {
            if (!current()) break;
            if (closed.has(id) || snapshot.openGlobals.includes(id)) continue;
            const restored = await api.restore(id, null);
            if (!disposed && version > lastPauseRevision && restored !== false && !closed.has(id)) {
              recordOpen(id, "openGlobals");
            }
          }
          if (!current()) continue;
          restoreGlobals = false;
        }
        if (!await targetStillCurrent(target)) continue;
        publish();
        api.settled();
      } catch (error) {
        // A newer request owns the next result and its error state.
        if (current()) { publish(); api.error(error); }
      } finally {
        pendingTitles = undefined;
      }
    }
  }

  return {
    request,
    shown() {
      if (paused) {
        snapshot = { ...snapshot, openGlobals: [], openNotes: [] };
        suspended = true;
      }
      paused = false;
      return request({ restore: true, reload: true });
    },
    pause() {
      paused = true;
      pendingOpens.clear();
      handoff = undefined;
      revision++;
      lastPauseRevision = revision;
      pending = false;
    },
    renamed(oldId: string, newId: string, redirects?: Record<string, string>, revision?: number) {
      if (revision !== undefined && revision <= renameRevision) return Promise.resolve();
      if (revision !== undefined) renameRevision = revision;
      if (redirects) {
        renamed.clear();
        for (const [id, target] of Object.entries(redirects)) renamed.set(id, target);
      } else {
        for (const [id, target] of renamed) { if (target === oldId) renamed.set(id, newId); }
        renamed.delete(newId); renamed.set(oldId, newId);
      }
      snapshot = {
        ...snapshot,
        contextId: snapshot.contextId === null ? null : renamed.get(snapshot.contextId) ?? snapshot.contextId,
        notes: snapshot.notes.map(note => note.contextId && renamed.has(note.contextId) ? { ...note, contextId: renamed.get(note.contextId)! } : note),
      };
      publish();
      return request({ reload: true });
    },
    titleChanged(note: { noteId: string; contextId: Context; title: string }) {
      if (note.contextId !== null) note = { ...note, contextId: renamed.get(note.contextId) ?? note.contextId };
      if (pendingTitles) {
        let titles = pendingTitles.get(note.contextId);
        if (!titles) {
          titles = new Map();
          pendingTitles.set(note.contextId, titles);
        }
        titles.set(note.noteId, note.title);
      }
      if (note.contextId !== null && note.contextId !== snapshot.contextId) return;
      const field = note.contextId === null ? "globals" : "notes";
      const items = snapshot[field];
      const index = items.findIndex(item => item.id === note.noteId);
      if (index < 0 || items[index].title === note.title) return;
      const updated = items.slice();
      updated[index] = { ...items[index], title: note.title };
      snapshot = { ...snapshot, [field]: updated };
      publish();
    },
    contextDeleted(contextId: string, noteIds: string[], redirects?: Record<string, string>, eventRevision?: number) {
      const fresh = eventRevision === undefined || eventRevision >= renameRevision;
      if (fresh) {
        if (eventRevision !== undefined) renameRevision = eventRevision;
        if (redirects) {
          renamed.clear(); for (const [id, target] of Object.entries(redirects)) renamed.set(id, target);
          snapshot = { ...snapshot,
            contextId: snapshot.contextId === null ? null : renamed.get(snapshot.contextId) ?? snapshot.contextId,
            notes: snapshot.notes.map(note => note.contextId && renamed.has(note.contextId) ? { ...note, contextId: renamed.get(note.contextId)! } : note),
          };
        }
      }
      for (const id of noteIds) { pendingOpens.delete(id); closed.add(id); pendingTitles?.get(contextId)?.delete(id); }
      const removed = new Set(noteIds);
      snapshot = { ...snapshot,
        notes: snapshot.notes.filter(note => !removed.has(note.id) && (!fresh || note.contextId !== contextId)),
        openNotes: snapshot.openNotes.filter(id => !removed.has(id)),
      };
      publish();
      return request({ reload: true });
    },
    async open(id: string, context: Context) {
      if (disposed || paused) return;
      const request = Symbol();
      pendingOpens.set(id, request);
      try {
        await api.open(id, context);
        if (pendingOpens.get(id) !== request) return;
      } finally {
        if (pendingOpens.get(id) === request) pendingOpens.delete(id);
      }
      if (context !== null && (renamed.get(context) ?? context) !== snapshot.contextId) return;
      closed.delete(id);
      recordOpen(id, context === null ? "openGlobals" : "openNotes");
      publish();
    },
    closed(id: string) {
      pendingOpens.delete(id);
      closed.add(id);
      const regional = snapshot.openNotes.includes(id);
      const global = snapshot.openGlobals.includes(id);
      if (!regional && !global) return;
      snapshot = {
        ...snapshot,
        openNotes: regional ? snapshot.openNotes.filter(item => item !== id) : snapshot.openNotes,
        openGlobals: global ? snapshot.openGlobals.filter(item => item !== id) : snapshot.openGlobals,
      };
      publish();
    },
    dispose() { pendingOpens.clear(); disposed = true; revision++; pending = false; },
  };
}
