<script lang="ts">
  import { onMount, onDestroy } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import GlobalSection from "./list/GlobalSection.svelte";
  import ContextSection from "./list/ContextSection.svelte";
  import DraggableTitlebar from "./DraggableTitlebar.svelte";
  import { notes as notesApi, context as contextApi, session as sessionApi, windows as windowsApi } from "../lib/api";
  import { globalNotes, contextNotes, activeContextId } from "../lib/stores";
  import { errorMessage } from "../lib/errors";
  import { createListController } from "../lib/listController";
  import { createSubscriptions } from "../lib/subscriptions";

  let currentContextId: string | null = null;
  let openGlobalNoteIds: string[] = [];
  let openContextNoteIds: string[] = [];
  let actionError = "";
  let listenerError = "";
  let retryAction: () => Promise<void> = async () => {};
  const subscriptions = createSubscriptions();
  const controller = createListController({
    getActive: contextApi.getActive,
    list: notesApi.list,
    loadSession: sessionApi.load,
    saveSession: sessionApi.save,
    suspend: windowsApi.suspendNotes,
    restore: windowsApi.restoreNote,
    publish(snapshot) {
      currentContextId = snapshot.contextId;
      activeContextId.set(snapshot.contextId);
      if ($globalNotes !== snapshot.globals) globalNotes.set(snapshot.globals);
      if ($contextNotes !== snapshot.notes) contextNotes.set(snapshot.notes);
      openGlobalNoteIds = snapshot.openGlobals;
      openContextNoteIds = snapshot.openNotes;
    },
    error(error) {
      actionError = `載入／切換失敗：${errorMessage(error)}`;
      retryAction = () => controller.request({ reload: true });
    },
    settled() { actionError = ""; },
  });

  function subscribe<T>(event: string, handler: (payload: T) => unknown) {
    return subscriptions.add(event, () => listen<T>(event, ({ payload }) => {
      if (subscriptions.active()) return handler(payload);
    }));
  }

  async function initialize() {
    try {
      await Promise.all([
        subscribe<{ noteId: string; isGlobal: boolean }>("note-closed", payload => controller.closed(payload.noteId)),
        subscribe<string>("waypoint://session-save-failed", payload => {
          actionError = `無法收起：${payload}`;
          retryAction = handleCollapseAll;
        }),
        subscribe("waypoint://list-shown", () => controller.shown()),
        subscribe("waypoint://collapsed", () => controller.pause()),
        subscribe<{ oldId: string; newId: string; redirects?: Record<string, string>; revision?: number }>("waypoint://context-renamed", payload => controller.renamed(payload.oldId, payload.newId, payload.redirects, payload.revision)),
        subscribe<{ contextId: string; noteIds: string[]; redirects?: Record<string, string>; revision?: number }>("waypoint://context-deleted", payload => controller.contextDeleted(payload.contextId, payload.noteIds, payload.redirects, payload.revision)),
        subscribe("waypoint://context-config-changed", () => controller.request({ reload: true })),
        subscribe<{ noteId: string; contextId: string | null; title: string }>("waypoint://note-title-changed", payload => controller.titleChanged(payload)),
        subscribe<{ noteId: string; contextId: string | null }>("waypoint://note-deleted", payload => {
          controller.closed(payload.noteId);
          return reloadLists();
        }),
        subscribe("waypoint://active-context-changed", () => controller.request()),
      ]);
      listenerError = "";
      await controller.request({ restore: true, reload: true });
    } catch (error) {
      if (!subscriptions.active()) return;
      listenerError = `無法同步視窗狀態：${errorMessage(error)}`;
    }
  }

  onMount(() => { void initialize(); });
  onDestroy(() => { controller.dispose(); subscriptions.dispose(); });

  function handleNoteOpened(noteId: string, isGlobal: boolean) { controller.opened(noteId, isGlobal); }
  function reloadLists() { return controller.request({ reload: true }); }

  async function handleCollapseAll() {
    controller.pause();
    try { await windowsApi.collapseAll(); actionError = ""; }
    catch (error) {
      await controller.shown();
      actionError = `無法收起：${errorMessage(error)}`;
      retryAction = handleCollapseAll;
    }
  }

  async function openHelp() {
    const { invoke } = await import("@tauri-apps/api/core");
    invoke("cmd_open_help").catch(() => {});
  }
  function openSettings() { windowsApi.openSettings().catch(() => {}); }
  function minimizeList() { windowsApi.minimizeWindow("list").catch(() => {}); }
  async function quitApp() {
    controller.pause();
    try { await windowsApi.exitAppWithFlush(); }
    catch (error) {
      await controller.shown();
      actionError = `無法結束：${errorMessage(error)}`;
      retryAction = quitApp;
    }
  }
</script>

<div class="list-window">
  <DraggableTitlebar label="list">
    <div class="titlebar-left" data-tauri-drag-region>
      <span class="app-name" data-tauri-drag-region>WAYPOINT</span>
      <button class="icon-btn" on:click={openHelp} title="使用說明">?</button>
    </div>
    <div class="titlebar-right">
      <button class="icon-btn" on:click={openSettings} title="設定">⚙</button>
      <button class="icon-btn" on:click={handleCollapseAll} title="收起全部">⇊</button>
      <button class="icon-btn" on:click={minimizeList} title="最小化列表">—</button>
      <button class="icon-btn" on:click={quitApp} title="結束 Waypoint">✕</button>
    </div>
  </DraggableTitlebar>

  <div class="list-body">
    {#if listenerError}
      <div role="alert">{listenerError} <button on:click={initialize}>重試</button></div>
    {/if}
    {#if actionError}
      <div role="alert">{actionError} <button on:click={() => retryAction()}>重試</button></div>
    {/if}
    <GlobalSection
      notes={$globalNotes}
      openNoteIds={openGlobalNoteIds}
      on:opened={(e) => handleNoteOpened(e.detail.noteId, e.detail.isGlobal)}
      on:changed={reloadLists}
    />
    <div class="divider"></div>
    {#if currentContextId}
      <ContextSection
        contextId={currentContextId}
        notes={$contextNotes}
        openNoteIds={openContextNoteIds}
        on:opened={(e) => handleNoteOpened(e.detail.noteId, e.detail.isGlobal)}
        on:changed={reloadLists}
      />
    {/if}
  </div>
</div>

<style>
  .list-window {
    display: flex;
    flex-direction: column;
    height: 100vh;
    background: var(--bg-secondary);
    border: 1px solid var(--border);
    border-radius: var(--radius);
  }
  .titlebar-left { display: flex; align-items: center; gap: 8px; }
  .titlebar-right { display: flex; align-items: center; gap: 6px; }
  .app-name { font-size: 11px; font-weight: bold; color: var(--text-primary); letter-spacing: 1px; pointer-events: none; }
  .icon-btn { font-size: 12px; padding: 2px 5px; }
  .list-body { flex: 1; overflow-y: auto; padding: 4px 0; }
</style>
