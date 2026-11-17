<script lang="ts">
  import { onMount, onDestroy } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import GlobalSection from "./list/GlobalSection.svelte";
  import ContextSection from "./list/ContextSection.svelte";
  import DraggableTitlebar from "./DraggableTitlebar.svelte";
  import { notes as notesApi, context as contextApi, session as sessionApi, windows as windowsApi, diag as diagApi } from "../lib/api";
  import { globalNotes, contextNotes, activeContextId } from "../lib/stores";
  import { errorMessage } from "../lib/errors";

  let currentContextId: string | null = null;
  let openGlobalNoteIds: string[] = [];
  let openContextNoteIds: string[] = [];
  let unlisten: (() => void) | null = null;
  let unlistenShown: (() => void) | null = null;
  let unlistenTitleChanged: (() => void) | null = null;
  let unlistenDeleted: (() => void) | null = null;
  let unlistenContextChanged: (() => void) | null = null;
  let unlistenSessionError: (() => void) | null = null;
  let actionError = "";
  let retryAction: () => Promise<void> = async () => {};

  async function loadContextAndSession(preserveGlobals = false) {
    currentContextId = await contextApi.getActive();
    activeContextId.set(currentContextId);

    const [globals, contexts, sess] = await Promise.all([
      notesApi.list(null),
      currentContextId ? notesApi.list(currentContextId) : Promise.resolve([]),
      sessionApi.load(currentContextId ?? "_global_only_"),
    ]);
    globalNotes.set(globals);
    contextNotes.set(contexts);

    // detector 失敗時 currentContextId=null，仍要記錄/還原全域筆記。
    // 用 "_global_only_" 這個 session key 專存全域筆記列表（reserved 不會跟真實 context 撞）。
    openContextNoteIds = currentContextId ? sess.openContextNotes : [];
    if (!preserveGlobals) openGlobalNoteIds = sess.openGlobalNotes;
    if (currentContextId) {
      for (const nId of sess.openContextNotes) {
        await windowsApi.restoreNote(nId, currentContextId);
      }
    }
    if (!preserveGlobals) {
      for (const nId of sess.openGlobalNotes) {
        await windowsApi.restoreNote(nId, null);
      }
    }
  }

  function handleNoteOpened(noteId: string, isGlobal: boolean) {
    if (isGlobal) {
      if (!openGlobalNoteIds.includes(noteId))
        openGlobalNoteIds = [...openGlobalNoteIds, noteId];
    } else {
      if (!openContextNoteIds.includes(noteId))
        openContextNoteIds = [...openContextNoteIds, noteId];
    }
  }

  function handleNoteClosed(noteId: string, isGlobal: boolean) {
    if (isGlobal) {
      openGlobalNoteIds = openGlobalNoteIds.filter(id => id !== noteId);
    } else {
      openContextNoteIds = openContextNoteIds.filter(id => id !== noteId);
    }
  }

  onMount(async () => {
    await loadContextAndSession();

    unlisten = await listen<{ noteId: string; isGlobal: boolean }>("note-closed", (event) => {
      handleNoteClosed(event.payload.noteId, event.payload.isGlobal);
    });

    unlistenSessionError = await listen<string>("waypoint://session-save-failed", ({ payload }) => {
      actionError = `無法收起：${payload}`;
      retryAction = handleCollapseAll;
    });

    // 當 list 再次被叫出（Rust 端重用既存視窗），重新依當前前景 app 載入 context / session
    unlistenShown = await listen("waypoint://list-shown", async () => {
      await loadContextAndSession();
    });

    // The event contains the title: no need to read every note body from disk.
    unlistenTitleChanged = await listen<{ noteId: string; contextId: string | null; title: string }>("waypoint://note-title-changed", ({ payload }) => {
      const update = (items: typeof $globalNotes) => items.map(note =>
        note.id === payload.noteId ? { ...note, title: payload.title } : note);
      if (payload.contextId === null) globalNotes.update(update);
      else if (payload.contextId === currentContextId) contextNotes.update(update);
    });

    // 筆記刪除 -> 從 openIds 移除（避免 collapseAll 把幽靈 id 寫回 session）並重新載入清單
    unlistenDeleted = await listen<{ noteId: string; contextId: string | null }>(
      "waypoint://note-deleted",
      async (event) => {
        if (event.payload.contextId === null) {
          openGlobalNoteIds = openGlobalNoteIds.filter(id => id !== event.payload.noteId);
        } else {
          openContextNoteIds = openContextNoteIds.filter(id => id !== event.payload.noteId);
        }
        await reloadLists();
      }
    );

    // OS 前景視窗變化 -> 切換 list 顯示的 context（item 8）
    // 不能用 collapseAll：那會把 list 也 hide。
    // 序列化：同時間只跑一個 switching 流程；事件密集時新事件記在 pendingCtx，
    // 等當前流程跑完再處理（消費最新值，避免堆積）。否則多個 listener 並發跑
    // close+reload 會互相覆蓋導致 UI 卡在錯誤的 context。
    let switching = false;
    let pendingCtx: string | null = null;

    async function performContextSwitch() {
      switching = true;
      try {
        while (true) {
          // Rapid A → B → A focus changes need no window teardown.
          if (await contextApi.getActive() === currentContextId) break;
          await sessionApi.save(currentContextId ?? "_global_only_", {
            openContextNotes: currentContextId ? openContextNoteIds : [],
            openGlobalNotes: openGlobalNoteIds,
          });
          await windowsApi.suspendNotes([...openContextNoteIds]);
          openContextNoteIds = [];
          // Global editors keep their webview, selection and scroll position.
          await loadContextAndSession(true);
          diagApi.log("list", `performContextSwitch done currentCtx=${currentContextId} contextNotes=${$contextNotes.length} globalNotes=${$globalNotes.length}`).catch(() => {});
          // 如果途中有新事件進來，再跑一次（最後一個 pending 才反映最新狀態）
          if (pendingCtx === null || pendingCtx === currentContextId) break;
          pendingCtx = null;
        }
        actionError = "";
      } catch (error) {
        actionError = `切換失敗：${errorMessage(error)}`;
        retryAction = performContextSwitch;
      } finally {
        switching = false;
      }
    }

    unlistenContextChanged = await listen<string>("waypoint://active-context-changed", async (event) => {
      diagApi.log("list", `received active-context-changed payload=${event.payload} switching=${switching} currentCtx=${currentContextId}`).catch(() => {});
      if (switching) {
        pendingCtx = event.payload;
        return;
      }
      if (event.payload === currentContextId) return;
      pendingCtx = null;
      await performContextSwitch();
    });
  });

  onDestroy(() => {
    unlisten?.();
    unlistenShown?.();
    unlistenTitleChanged?.();
    unlistenDeleted?.();
    unlistenContextChanged?.();
    unlistenSessionError?.();
  });

  async function handleCollapseAll() {
    try { await windowsApi.collapseAll(); actionError = ""; }
    catch (error) { actionError = `無法收起：${errorMessage(error)}`; retryAction = handleCollapseAll; }
  }

  async function openHelp() {
    const { invoke } = await import("@tauri-apps/api/core");
    invoke("cmd_open_help").catch(() => {});
  }

  function openSettings() {
    windowsApi.openSettings().catch(() => {});
  }

  function minimizeList() { windowsApi.minimizeWindow("list").catch(() => {}); }
  async function quitApp() {
    try { await windowsApi.exitAppWithFlush(); }
    catch (error) {
      actionError = `無法結束：${String(error)}`;
      retryAction = quitApp;
    }
  }

  async function reloadLists() {
    const requestedContext = currentContextId;
    const [globals, contexts] = await Promise.all([
      notesApi.list(null),
      requestedContext ? notesApi.list(requestedContext) : Promise.resolve([]),
    ]);
    if (requestedContext !== currentContextId) return;
    globalNotes.set(globals);
    contextNotes.set(contexts);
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
        on:deleted={() => contextNotes.set([])}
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
