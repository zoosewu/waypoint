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
  list(context: Context): Promise<NoteSummary[]>;
  loadSession(context: string, includeGlobals: boolean): Promise<Session>;
  suspend(ids: string[], context: Context, preserveSession: boolean, expectedTarget: string): Promise<boolean>;
  restore(id: string, context: Context): Promise<unknown>;
  publish(snapshot: ListSnapshot): void;
  error(error: unknown): void;
  settled(): void;
}

/** One owner for startup, list reactivation, refreshes and foreground changes. */
export function createListController(api: Dependencies) {
  let snapshot: ListSnapshot = { contextId: null, globals: [], notes: [], openGlobals: [], openNotes: [] };
  let initialized = false;
  let suspended = false;
  let restoreRegion = false;
  let regionIncomplete = false;
  let restoreGlobals = false;
  let reload = false;
  let paused = false;
  let disposed = false;
  let revision = 0;
  let pending = false;
  let running: Promise<void> | undefined;
  const closed = new Set<string>();
  const titles = new Map<string, { contextId: Context; title: string }>();
  const renamed = new Map<string, string>();
  let renameRevision = 0;
  const key = (context: Context) => context ?? "_global_only_";
  const publish = () => { if (!disposed && !paused) api.publish({ ...snapshot }); };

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
      titles.clear();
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
          refreshGlobals ? api.list(null) : Promise.resolve(snapshot.globals),
          target ? api.list(target) : Promise.resolve([]),
          restoreGlobals || (target !== null && shouldRestoreRegion)
            ? api.loadSession(key(target), restoreGlobals)
            : undefined,
        ]);
        if (!await targetStillCurrent(target)) continue;
        // Prefetch before hiding editors: a failed read leaves the current view intact.
        if (changing && !suspended) {
          const applied = await api.suspend([...snapshot.openNotes], snapshot.contextId, regionIncomplete, key(target));
          if (applied === false) { pending = true; continue; }
          suspended = true;
          snapshot = { ...snapshot, openNotes: [] };
          if (!await targetStillCurrent(target)) continue;
        }
        const patch = (items: NoteSummary[]) => titles.size === 0 ? items : items.map(note => {
          const title = titles.get(note.id);
          return title && title.contextId === note.contextId ? { ...note, title: title.title } : note;
        });
        snapshot = { ...snapshot, contextId: target, globals: patch(globals), notes: patch(notes) };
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
            if (!disposed && !paused && restored !== false && !closed.has(id)) {
              snapshot = { ...snapshot, openNotes: [...snapshot.openNotes, id] };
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
            if (!disposed && !paused && restored !== false && !closed.has(id)) {
              snapshot = { ...snapshot, openGlobals: [...snapshot.openGlobals, id] };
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
      revision++;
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
      titles.set(note.noteId, note);
      const update = (items: NoteSummary[]) => items.map(item => item.id === note.noteId && item.contextId === note.contextId ? { ...item, title: note.title } : item);
      snapshot = { ...snapshot, globals: update(snapshot.globals), notes: update(snapshot.notes) };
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
      for (const id of noteIds) { closed.add(id); titles.delete(id); }
      const removed = new Set(noteIds);
      snapshot = { ...snapshot,
        notes: snapshot.notes.filter(note => !removed.has(note.id) && (!fresh || note.contextId !== contextId)),
        openNotes: snapshot.openNotes.filter(id => !removed.has(id)),
      };
      publish();
      return request({ reload: true });
    },
    opened(id: string, global: boolean) {
      closed.delete(id);
      const field = global ? "openGlobals" : "openNotes";
      if (!snapshot[field].includes(id)) snapshot = { ...snapshot, [field]: [...snapshot[field], id] };
      publish();
    },
    closed(id: string) {
      closed.add(id);
      snapshot = { ...snapshot, openNotes: snapshot.openNotes.filter(item => item !== id), openGlobals: snapshot.openGlobals.filter(item => item !== id) };
      publish();
    },
    dispose() { disposed = true; revision++; pending = false; },
  };
}
