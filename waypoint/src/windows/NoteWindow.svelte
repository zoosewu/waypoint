<script lang="ts">
  import { onMount, onDestroy } from "svelte";
  import { emit, listen } from "@tauri-apps/api/event";
  import type { UnlistenFn } from "@tauri-apps/api/event";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import Editor from "./note/Editor.svelte";
  import ContextMenu from "./note/ContextMenu.svelte";
  import TitlebarOpacitySlider from "./note/TitlebarOpacitySlider.svelte";
  import DraggableTitlebar from "./DraggableTitlebar.svelte";
  import GlobeIcon from "./icons/GlobeIcon.svelte";
  import { notes as notesApi, passthrough as passthroughApi, windows as windowsApi, config as configApi } from "../lib/api";
  import type { Note, WindowBounds } from "../lib/types";
  import { parseTitleContent, joinTitleContent } from "../lib/noteFormat";
  import { createContentSaver } from "../lib/contentSaver";
  import { errorMessage } from "../lib/errors";
  import { createSettingsSaver } from "../lib/settingsSaver";

  export let noteId: string;
  export let contextId: string | null;

  let saveError = "";
  let settingsError = "";
  const settingsSaver = createSettingsSaver(async patch => {
    try {
      await notesApi.saveSettings(contextId, noteId, patch);
      settingsError = "";
    } catch (error) {
      settingsError = `設定儲存失敗：${errorMessage(error)}`;
      throw error;
    }
  });
  const contentSaver = createContentSaver(async content => {
    try {
      await notesApi.saveContent(contextId, noteId, content);
      saveError = "";
    } catch (error) {
      saveError = "儲存失敗，請保留視窗並重試。";
      throw error;
    }
  });

  let note: Note | null = null;
  let loadError = "";
  let loading = false;
  let title: string = "";
  let body: string = "";
  let lastEmittedTitle: string = "";
  let editorRef: Editor;
  let menuOpen = false;
  let menuX = 0;
  let menuY = 0;
  let saveTimeout: ReturnType<typeof setTimeout>;
  let lastSelectionPos: number | null = null;
  let passthrough = false;
  let transparentIncludesText = true;
  let unlistenPassthrough: UnlistenFn | null = null;
  let unlistenFlush: UnlistenFn | null = null;
  let unlistenContextRenamed: UnlistenFn | null = null;
  let renameRevision = 0;
  let unlistenCloseFailed: UnlistenFn | null = null;
  let isClosing = false;

  function setClosing(value: boolean) {
    isClosing = value;
    if (value) menuOpen = false;
    editorRef?.getEditor()?.setEditable(!value, false);
  }
  let unlistenDeleted: UnlistenFn | null = null;
  let unlistenConfigChanged: UnlistenFn | null = null;
  let unlistenMove: UnlistenFn | null = null;
  let unlistenResize: UnlistenFn | null = null;
  let unlistenFocusEnd: UnlistenFn | null = null;
  let unlistenWinFocus: UnlistenFn | null = null;
  let geometrySaveTimer: ReturnType<typeof setTimeout> | null = null;
  let saveGeometry: () => Promise<void> = async () => {};

  async function loadNote() {
    if (loading || isClosing) return;
    loading = true;
    try {
      const loaded = await notesApi.read(contextId, noteId);
      if (!loaded) throw new Error("找不到筆記。");
      const parsed = parseTitleContent(loaded.content);
      passthrough = loaded.settings.passthrough ?? false;
      title = parsed.title || loaded.title || "";
      body = parsed.body;
      lastEmittedTitle = title;
      contextId = loaded.contextId;
      note = loaded;
      loadError = "";
    } catch (error) {
      loadError = `無法載入筆記：${errorMessage(error)}`;
    } finally {
      loading = false;
    }
  }

  onMount(async () => {
    // 同步加上 class（不等 await），避免閃爍
    document.body.classList.add('note-view');
    await loadNote();
    unlistenContextRenamed = await listen<{ oldId: string; newId: string; redirects?: Record<string, string>; revision?: number }>("waypoint://context-renamed", ({ payload }) => {
      if (payload.revision !== undefined && payload.revision <= renameRevision) return;
      if (payload.revision !== undefined) renameRevision = payload.revision;
      const target = contextId === null ? null : payload.redirects?.[contextId] ?? (contextId === payload.oldId ? payload.newId : contextId);
      if (target !== contextId) {
        contextId = target;
        if (note) note = { ...note, contextId };
      }
    }).catch(() => null);
    transparentIncludesText = await configApi.getTransparentIncludesText().catch(() => true);
    unlistenConfigChanged = await listen("waypoint://config-changed", async () => {
      transparentIncludesText = await configApi.getTransparentIncludesText().catch(() => true);
    }).catch(() => null);
    unlistenPassthrough = await listen<[string, boolean]>("waypoint://passthrough-changed", (event) => {
      const [label, on] = event.payload;
      if (label === `note-${noteId}`) {
        passthrough = on;
        if (note) note = { ...note, settings: { ...note.settings, passthrough: on } };
      }
    }).catch(() => null);
    // 結束 app 時主程序廣播 flush -> 立即 flushPendingSave
    unlistenCloseFailed = await listen<string>("waypoint://note-close-failed", ({ payload }) => {
      setClosing(false);
      saveError = `無法關閉：${payload}`;
    }, { target: `note-${noteId}` }).catch(() => null);
    unlistenFlush = await listen<string | { requestId: string; closing: boolean; title?: string | null }>("waypoint://flush-and-save-now", async ({ payload }) => {
      const requestId = typeof payload === "string" ? payload : payload.requestId;
      const closing = typeof payload === "object" && payload.closing;
      const requestedTitle = typeof payload === "object" ? payload.title : null;
      if (closing) setClosing(true);
      let error: string | null = null;
      try {
        if (typeof requestedTitle === "string") {
          if (isClosing) throw new Error("筆記正在關閉，請稍後重試。");
          if (!note) throw new Error(loadError || "筆記尚未載入，請稍後重試。");
          clearTimeout(saveTimeout);
          title = requestedTitle;
          captureEditorBody();
          await saveContentAndNotify();
        } else { await flushPendingSave(); }
      }
      catch (cause) { error = errorMessage(cause); if (closing) setClosing(false); }
      try {
        if (requestId) await windowsApi.acknowledgeFlush(requestId, error);
      } catch {
        if (closing) setClosing(false);
        saveError = "儲存回報失敗，請保留視窗並重試。";
      }
    }, { target: `note-${noteId}` }).catch(() => null);
    // 筆記被刪除時（從列表或其他視窗）-> 強制關閉，不 flush/saveContent（檔案已不存在）
    unlistenDeleted = await listen<{ noteId: string; contextId: string | null }>(
      "waypoint://note-deleted",
      async (event) => {
        if (event.payload.noteId !== noteId) return;
        if ((event.payload.contextId ?? null) !== (contextId ?? null)) return;
        await windowsApi.closeNote(noteId);
      }
    ).catch(() => null);
    // 不註冊 onCloseRequested：webview2 + tauri v2 下任何 JS 端攔截都會讓 close 不執行。
    // Alt+F4 的 session 記帳改由 Rust on_window_event 處理（見 lib.rs）。

    // 幾何即時記憶：debounce 500ms 後寫 settings.windowBounds（item 7）
    const win = getCurrentWindow();
    saveGeometry = async () => {
      if (!note) return;
      let bounds: WindowBounds;
      try {
        const [pos, size, scale] = await Promise.all([win.outerPosition(), win.outerSize(), win.scaleFactor()]);
        if (!Number.isFinite(scale) || scale <= 0) return;
        bounds = {
          x: Math.round(pos.x / scale), y: Math.round(pos.y / scale),
          width: Math.round(size.width / scale), height: Math.round(size.height / scale),
        };
      } catch { return; /* Window may already have been destroyed. */ }
      const previous = note.settings.windowBounds;
      if (previous && previous.x === bounds.x && previous.y === bounds.y
        && previous.width === bounds.width && previous.height === bounds.height) return;
      settingsSaver.schedule({ windowBounds: bounds });
      await settingsSaver.flush();
      note = { ...note, settings: { ...note.settings, windowBounds: bounds } };
    };
    const scheduleGeometrySave = () => {
      if (geometrySaveTimer) clearTimeout(geometrySaveTimer);
      geometrySaveTimer = setTimeout(() => { saveGeometry().catch(() => {}); }, 500);
    };
    unlistenMove = await win.onMoved(scheduleGeometrySave).catch(() => null);
    unlistenResize = await win.onResized(scheduleGeometrySave).catch(() => null);

    // 穿透模式關閉時，Rust 端會 emit 帶 last-edited noteId；比對中就 focus 並把游標放回
    // 進入穿透前的最後位置（user 進入穿透前在 3 和 4 中間點過，回來就回到 3 和 4 中間）。
    // 若沒記錄過位置（剛開沒互動過）就 fallback 到末。
    unlistenFocusEnd = await listen<string>("waypoint://focus-and-cursor-end", (event) => {
      if (event.payload !== noteId) return;
      const ed = editorRef?.getEditor();
      if (!ed) return;
      // eslint-disable-next-line @typescript-eslint/no-explicit-any
      const focus = (ed as any).commands?.focus;
      if (lastSelectionPos != null) {
        focus?.(lastSelectionPos);
      } else {
        focus?.("end");
      }
    }).catch(() => null);

    // 視窗取得焦點時也標記為 last-edited（user 用滑鼠點到的筆記應該被當成「最後互動」，
    // 不只是有打字的才算；解穿透時的自動 focus 對象才符合預期）
    unlistenWinFocus = await win.onFocusChanged(({ payload: focused }) => {
      if (focused) {
        passthroughApi.markNoteEdited(noteId).catch(() => {});
      }
    }).catch(() => null);
  });

  onDestroy(() => {
    settingsSaver.dispose();
    clearTimeout(saveTimeout);
    document.body.classList.remove('note-view');
    unlistenConfigChanged?.();
    unlistenPassthrough?.();
    unlistenFlush?.();
    unlistenContextRenamed?.();
    unlistenCloseFailed?.();
    unlistenDeleted?.();
    unlistenMove?.();
    unlistenResize?.();
    unlistenFocusEnd?.();
    unlistenWinFocus?.();
    if (geometrySaveTimer) clearTimeout(geometrySaveTimer);
  });

  async function handleDotClick() {
    await passthroughApi.toggleGlobal().catch(() => {});
  }

  function scheduleSave() {
    if (!note) return;
    clearTimeout(saveTimeout);
    saveTimeout = setTimeout(() => {
      saveContentAndNotify().catch(() => {});
    }, 100);
  }

  async function saveContentAndNotify() {
    const savedTitle = title;
    await contentSaver.save(joinTitleContent(savedTitle, body));
    if (savedTitle !== lastEmittedTitle) {
      lastEmittedTitle = savedTitle;
      await emit("waypoint://note-title-changed", { noteId, contextId, title: savedTitle });
    }
  }

  function handleTitleInput(e: Event) {
    title = (e.target as HTMLInputElement).value;
    scheduleSave();
    handleTitleEdit();
  }

  function handleContentUpdate(e: CustomEvent<{ markdown: string }>) {
    body = e.detail.markdown;
    scheduleSave();
    // 標記本 note 為當前 context 最後編輯 → 穿透模式關閉時自動 focus 這裡
    passthroughApi.markNoteEdited(noteId).catch(() => {});
  }

  function handleSelectionUpdate(e: CustomEvent<{ from: number; to: number }>) {
    // 記住游標位置：穿透模式關閉時，focus-and-cursor-end 會用它把游標放回原處
    lastSelectionPos = e.detail.from;
    // selection 變化也算「互動」 → 標記為 last-edited，含「在某位置點一下」這種沒打字的場景
    passthroughApi.markNoteEdited(noteId).catch(() => {});
  }

  function handleTitleEdit() {
    // title 改動也算編輯 → 標記 last-edited
    passthroughApi.markNoteEdited(noteId).catch(() => {});
  }

  function handleContextMenu(e: MouseEvent) {
    if (isClosing) return;
    menuX = e.clientX;
    menuY = e.clientY;
    menuOpen = true;
  }

  function captureEditorBody() {
    if (editorRef) {
      const ed = editorRef.getEditor();
      // tiptap v3：editor.getMarkdown()（舊版 storage.markdown.getMarkdown 在 v3 是 undefined，會吞掉用戶輸入）
      // eslint-disable-next-line @typescript-eslint/no-explicit-any
      const md = (ed as any)?.getMarkdown?.() ?? null;
      if (md !== null) body = md;
    }
  }

  async function flushPendingSave() {
    if (!note) return;
    clearTimeout(saveTimeout);
    captureEditorBody();
    await saveContentAndNotify();
    // 一併 flush 幾何（debounce 中也立刻寫）
    if (geometrySaveTimer) {
      clearTimeout(geometrySaveTimer);
      geometrySaveTimer = null;
    }
    await saveGeometry();
    await settingsSaver.flush();
    saveError = "";
  }

  async function handleClose() {
    try { await windowsApi.closeNote(noteId); }
    catch (error) {
      setClosing(false);
      saveError = `無法關閉：${errorMessage(error)}`;
    }
  }

  async function handleMaximize() {
    await windowsApi.toggleMaximize(`note-${noteId}`);
  }

  async function handleCollapseAll() {
    try {
      await flushPendingSave();
      await windowsApi.collapseAll();
    } catch (error) { saveError = `無法收起：${errorMessage(error)}`; }
  }

</script>

{#if note}
  <div
    class="note-window"
    class:translucent-text={transparentIncludesText}
    style="--note-bg-alpha: {note.settings.opacity}"
  >
    {#if !passthrough}
      <DraggableTitlebar label={`note-${noteId}`}>
        <span class="note-title" data-tauri-drag-region>
          {title || "Untitled"}
          {#if contextId === null}<GlobeIcon size={12} />{/if}
        </span>
        <TitlebarOpacitySlider
          disabled={isClosing}
          opacity={note.settings.opacity}
          on:change={(e) => {
            if (!note) return;
            const next = { ...note.settings, opacity: e.detail };
            note = { ...note, settings: next };
            settingsSaver.schedule({ opacity: e.detail });
          }}
        />
        <div class="titlebar-buttons">
          <button
            class="passthrough-dot"
            class:dot-on={!passthrough}
            class:dot-off={passthrough}
            on:click={handleDotClick}
            title={passthrough ? '穿透中（按快捷鍵或 tray 關閉）' : '可互動 — 點此啟用穿透'}
          ></button>
          <button on:click={handleCollapseAll} title="收起全部並儲存">⇊</button>
          <button on:click={handleMaximize} title="最大化／還原">▢</button>
          <button on:click={handleClose} title="儲存並關閉">✕</button>
        </div>
      </DraggableTitlebar>
    {/if}

    <div class="title-row">
      <input
        class="title-input"
        disabled={isClosing}
        type="text"
        placeholder="標題"
        value={title}
        on:input={handleTitleInput}
      />
    </div>
    {#if saveError || settingsError}
      <p role="alert">{saveError || settingsError} <button on:click={() => flushPendingSave().catch(() => {})}>重試儲存</button></p>
    {/if}

    <div class="editor-area" on:contextmenu|preventDefault={handleContextMenu}>
      <Editor
        bind:this={editorRef}
        content={body}
        fontSize={note.settings.fontSize}
        on:update={handleContentUpdate}
        on:selection={handleSelectionUpdate}
      />
      {#if menuOpen}
        <ContextMenu
          editor={editorRef?.getEditor() ?? null}
          fontSize={note.settings.fontSize}
          {noteId}
          {contextId}
          x={menuX}
          y={menuY}
          on:close={() => menuOpen = false}
          on:font-size-change={(e) => {
            if (!note) return;
            const next = { ...note.settings, fontSize: e.detail };
            note = { ...note, settings: next };
            settingsSaver.schedule({ fontSize: e.detail });
          }}
        />
      {/if}
    </div>

  </div>
{:else if loadError}
  <div class="note-window">
    <DraggableTitlebar label={`note-${noteId}`}>
      <span class="note-title">無法載入筆記</span>
      <button on:click={handleClose} disabled={isClosing} title="關閉筆記">✕</button>
    </DraggableTitlebar>
    <div class="load-error">
      <p role="alert">{loadError}</p>
      <button on:click={loadNote} disabled={loading || isClosing}>重新載入</button>
    </div>
  </div>
{/if}

<style>
  :global(body.note-view) {
    background: transparent !important;
  }

  .note-window {
    display: flex;
    flex-direction: column;
    height: 100vh;
    background-color: rgba(30, 30, 30, var(--note-bg-alpha, 1));
    border: 1px solid var(--border);
  }
  .note-window.translucent-text {
    opacity: var(--note-bg-alpha, 1);
  }
  .load-error { padding: 12px; overflow-wrap: anywhere; }
  .note-title {
    font-size: 12px;
    color: var(--text-secondary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    /* 與 .opacity-bar 一起 share titlebar 剩餘寬度，但 title 有 2x 權重；
       太短 title（如 "123"）不會被 slider 擠到只剩 50%。 */
    flex: 2 1 auto;
    min-width: 0;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    pointer-events: none;  /* 讓 mousedown 打到 .titlebar 本體而非 span */
  }
  .titlebar-buttons { display: flex; gap: 6px; flex-shrink: 0; align-items: center; }
  .passthrough-dot {
    width: 14px;
    height: 14px;
    border-radius: 50%;
    border: none;
    padding: 0;
    cursor: pointer;
    flex-shrink: 0;
  }
  .dot-on  { background: #5cb85c; }
  .dot-off { background: #ffb454; box-shadow: 0 0 6px #ffb454; }
  .title-row {
    padding: 8px 12px 4px;
    background: transparent;
    border-bottom: 1px solid var(--border);
    flex-shrink: 0;  /* 防 editor-area flex: 1 把 title-row 擠扁 */
  }
  .title-input {
    width: 100%;
    background: transparent;
    border: none;
    color: var(--text-primary);
    font-size: 16px;
    font-weight: 600;
    /* Linux WebKitGTK / Steam Deck KDE 上 input 高度依然被壓扁（v0.2.32 user 回報
       「title 沒讓文字完全顯示」）。改用：
       - box-sizing: border-box + 顯式 height（不只是 min-height），WebKitGTK 才真的撐到該數字
       - height 32px = font-size 16 × line-height 1.4 + 上下 padding 4px buffer
       - line-height 也提到 24px，不用 unitless 1.4，避免 WebKitGTK 古版本計算錯。 */
    line-height: 24px;
    height: 32px;
    padding: 4px 0;
    box-sizing: border-box;
  }
  .title-input:focus { outline: none; border-bottom: 1px solid var(--accent); }
  .editor-area { display: flex; flex: 1; overflow: hidden; }
  .note-window :global(.editor-wrap) { scrollbar-width: none; }
  .note-window :global(.editor-wrap)::-webkit-scrollbar { width: 0; height: 0; display: none; }
</style>
