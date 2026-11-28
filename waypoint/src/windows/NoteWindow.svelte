<script lang="ts">
  import { onMount, onDestroy, tick } from "svelte";
  import { emit, listen } from "@tauri-apps/api/event";
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import type Editor from "./note/Editor.svelte";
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
  import { trackWindowGeometry } from "../lib/windowGeometry";
  import { createSubscriptions } from "../lib/subscriptions";
  import { createEditMarker } from "../lib/editMarker";

  export let noteId: string;
  export let contextId: string | null;

  const subscriptions = createSubscriptions();
  const editMarker = createEditMarker(() => passthroughApi.markNoteEdited(noteId));
  const instance = new URLSearchParams(window.location.hash.slice(1)).get("instance") ?? "";
  let ready = false;
  let setupError = "";
  let saveError = "";
  let settingsError = "";
  const settingsSaver = createSettingsSaver(async patch => {
    if (!subscriptions.active()) throw new Error("筆記視窗已關閉。");
    try {
      await notesApi.saveSettings(contextId, noteId, patch);
      if (subscriptions.active()) settingsError = "";
    } catch (error) {
      if (subscriptions.active()) settingsError = `設定儲存失敗：${errorMessage(error)}`;
      throw error;
    }
  });
  let contentSaver: ReturnType<typeof createContentSaver>;
  async function writeContent(content: string) {
    if (!subscriptions.active()) throw new Error("筆記視窗已關閉。");
    try {
      await notesApi.saveContent(contextId, noteId, content);
      if (subscriptions.active()) saveError = "";
    } catch (error) {
      if (subscriptions.active()) saveError = "儲存失敗，請保留視窗並重試。";
      throw error;
    }
  }

  let note: Note | null = null;
  let loadError = "";
  let loading = false;
  let loadTask: Promise<void> = Promise.resolve();
  let initializing: Promise<void> | null = null;
  let title = "";
  let loadedTitle = "";
  let body = "";
  let lastEmittedTitle = "";
  let editorRef: Editor;
  let EditorComponent: typeof Editor;
  let menuOpen = false;
  let menuX = 0;
  let menuY = 0;
  let saveTimeout: ReturnType<typeof setTimeout>;
  let lastSelectionPos: number | null = null;
  let passthrough = false;
  let passthroughRevision = 0;
  let transparentIncludesText = true;
  let configRevision = 0;
  let renameRevision = 0;
  let redirects: Record<string, string> = {};
  let isClosing = false;
  let geometrySaveTimer: ReturnType<typeof setTimeout> | null = null;

  function setClosing(value: boolean) {
    isClosing = value;
    if (value) menuOpen = false;
  }
  function resolveContext(context: string | null) { return context === null ? null : redirects[context] ?? context; }

  function loadNote(): Promise<void> {
    if (!subscriptions.active() || isClosing) return Promise.resolve();
    if (loading) return loadTask;
    loading = true;
    const passRevision = passthroughRevision;
    loadTask = Promise.resolve().then(() => notesApi.read(contextId, noteId)).then(loaded => {
      if (!subscriptions.active()) return;
      if (!loaded) throw new Error("找不到筆記。");
      const parsed = parseTitleContent(loaded.content);
      if (passRevision === passthroughRevision) passthrough = loaded.settings.passthrough ?? false;
      title = parsed.title || loaded.title || "";
      loadedTitle = title;
      contentSaver = createContentSaver(writeContent, loaded.content);
      body = parsed.body;
      lastEmittedTitle = title;
      contextId = resolveContext(loaded.contextId);
      note = { ...loaded, contextId, settings: { ...loaded.settings, passthrough } };
      loadError = "";
    }).catch(error => {
      if (subscriptions.active()) loadError = `無法載入筆記：${errorMessage(error)}`;
    }).finally(() => { if (subscriptions.active()) loading = false; });
    return loadTask;
  }

  async function refreshConfig() {
    if (!subscriptions.active()) return;
    const revision = ++configRevision;
    try {
      const value = await configApi.getTransparentIncludesText();
      if (subscriptions.active() && revision === configRevision) transparentIncludesText = value;
    } catch { /* Retain the last known appearance; content saving remains available. */ }
  }

  const geometry = trackWindowGeometry(async () => {
    if (!subscriptions.active() || !note) return false;
    const win = getCurrentWindow();
    let bounds: WindowBounds;
    try {
      const [pos, size, scale] = await Promise.all([win.outerPosition(), win.innerSize(), win.scaleFactor()]);
      if (!Number.isFinite(scale) || scale <= 0) return false;
      bounds = { x: Math.round(pos.x / scale), y: Math.round(pos.y / scale), width: Math.round(size.width / scale), height: Math.round(size.height / scale) };
    } catch { return false; }
    if (!subscriptions.active() || !note) return false;
    const previous = note.settings.windowBounds;
    if (!previous || previous.x !== bounds.x || previous.y !== bounds.y || previous.width !== bounds.width || previous.height !== bounds.height) {
      settingsSaver.schedule({ windowBounds: bounds });
      note = { ...note, settings: { ...note.settings, windowBounds: bounds } };
    }
    return true;
  });

  async function flushSettings() {
    if (geometrySaveTimer) { clearTimeout(geometrySaveTimer); geometrySaveTimer = null; }
    await geometry.capture();
    await settingsSaver.flush();
  }

  function scheduleGeometrySave() {
    geometry.invalidate();
    if (!subscriptions.active() || !ready || isClosing) return;
    if (geometrySaveTimer) clearTimeout(geometrySaveTimer);
    geometrySaveTimer = setTimeout(() => { flushSettings().catch(() => {}); }, 500);
  }

  function subscribe<T>(event: string, callback: (payload: T) => unknown, target?: string) {
    return subscriptions.add(event, () => listen<T>(event, ({ payload }) => {
      if (subscriptions.active()) return callback(payload);
    }, target ? { target } : undefined));
  }

  type Flush = string | { requestId: string; closing: boolean; title?: string | null };
  async function handleFlush(payload: Flush) {
    const requestId = typeof payload === "string" ? payload : payload.requestId;
    const closing = typeof payload === "object" && payload.closing;
    const requestedTitle = typeof payload === "object" ? payload.title : null;
    if (closing) setClosing(true);
    let error: string | null = null;
    try {
      await loadTask;
      await tick();
      if (!subscriptions.active()) return;
      if (typeof requestedTitle === "string") {
        if (isClosing) throw new Error("筆記正在關閉，請稍後重試。");
        if (!note) throw new Error(loadError || "筆記尚未載入，請稍後重試。");
        clearTimeout(saveTimeout);
        title = requestedTitle;
        await saveContentAndNotify();
      } else { await flushPendingSave(); }
    } catch (cause) {
      error = errorMessage(cause);
      if (subscriptions.active() && closing) setClosing(false);
    }
    if (!subscriptions.active()) return;
    try { if (requestId) await windowsApi.acknowledgeFlush(requestId, error); }
    catch {
      if (!subscriptions.active()) return;
      if (closing) setClosing(false);
      saveError = "儲存回報失敗，請保留視窗並重試。";
    }
  }

  async function registerEvents() {
    const win = getCurrentWindow();
    const configListener = subscribe("waypoint://config-changed", refreshConfig);
    void configListener.then(() => refreshConfig()).catch(() => {});
    await Promise.all([
      subscribe<Flush>("waypoint://flush-and-save-now", handleFlush, `note-${noteId}`),
      subscribe<string>("waypoint://note-close-failed", payload => { setClosing(false); saveError = `無法關閉：${payload}`; }, `note-${noteId}`),
      subscribe<{ contextId: string; noteIds: string[]; redirects?: Record<string, string>; revision?: number }>("waypoint://context-deleted", payload => {
        if (payload.revision !== undefined && payload.revision > renameRevision) {
          renameRevision = payload.revision;
          if (payload.redirects) redirects = payload.redirects;
          contextId = resolveContext(contextId);
          if (note) note = { ...note, contextId };
        }
        if (!payload.noteIds.includes(noteId)) return;
        setClosing(true);
        saveError = "此 context 已刪除，請關閉此筆記視窗。";
      }),
      subscribe<{ oldId: string; newId: string; redirects?: Record<string, string>; revision?: number }>("waypoint://context-renamed", payload => {
        if (payload.revision !== undefined && payload.revision <= renameRevision) return;
        if (payload.revision !== undefined) renameRevision = payload.revision;
        if (payload.redirects) redirects = payload.redirects;
        else {
          redirects = Object.fromEntries(Object.entries(redirects).map(([id, target]) => [id, target === payload.oldId ? payload.newId : target]));
          delete redirects[payload.newId]; redirects[payload.oldId] = payload.newId;
        }
        contextId = resolveContext(contextId);
        if (note) note = { ...note, contextId };
      }),
      subscribe<[string, boolean]>("waypoint://passthrough-changed", ([label, on]) => {
        if (label !== `note-${noteId}`) return;
        passthroughRevision++; passthrough = on;
        if (note) note = { ...note, settings: { ...note.settings, passthrough: on } };
      }),
      configListener,
      subscriptions.add("move", () => win.onMoved(() => { if (subscriptions.active()) scheduleGeometrySave(); })),
      subscriptions.add("resize", () => win.onResized(() => { if (subscriptions.active()) scheduleGeometrySave(); })),
      subscriptions.add("scale", () => win.onScaleChanged(() => { if (subscriptions.active()) scheduleGeometrySave(); })),
      subscribe<string>("waypoint://focus-and-cursor-end", id => {
        if (id !== noteId || !ready || isClosing) return;
        const focus = editorRef?.getEditor()?.commands.focus;
        focus?.(lastSelectionPos ?? "end");
      }),
      subscriptions.add("focus", () => win.onFocusChanged(({ payload: focused }) => {
        if (!subscriptions.active()) return;
        editMarker.reset();
        if (focused && ready && !isClosing) editMarker.touch();
      })),
    ]);
  }

  function initialize(): Promise<void> {
    if (!subscriptions.active()) return Promise.resolve();
    if (initializing) return initializing;
    setupError = "";
    if (!note) void loadNote();
    initializing = (async () => {
      await Promise.all([loadTask, registerEvents(), import("./note/Editor.svelte").then(module => {
        if (subscriptions.active()) EditorComponent = module.default;
      })]);
      await tick();
      if (!subscriptions.active()) return;
      if (await windowsApi.noteReady(instance) === false) throw new Error("視窗已重新建立，請重新開啟筆記。");
      if (subscriptions.active()) ready = true;
    })().catch(error => {
      if (subscriptions.active()) { ready = false; setupError = `無法完成筆記初始化：${errorMessage(error)}`; }
    }).finally(() => { initializing = null; });
    return initializing;
  }

  onMount(() => { document.body.classList.add("note-view"); void initialize(); });
  onDestroy(() => {
    subscriptions.dispose(); editMarker.dispose(); settingsSaver.dispose();
    clearTimeout(saveTimeout);
    if (geometrySaveTimer) clearTimeout(geometrySaveTimer);
    document.body.classList.remove("note-view");
  });

  function scheduleSave() {
    if (!subscriptions.active() || !note || !ready || isClosing) return;
    clearTimeout(saveTimeout);
    saveTimeout = setTimeout(() => { saveContentAndNotify().catch(() => {}); }, 100);
  }
  async function saveContentAndNotify() {
    if (!note) return;
    const savedTitle = title;
    const markdown = editorRef?.getBodyMarkdown() ?? body;
    const content = savedTitle === loadedTitle && markdown === body ? note.content : joinTitleContent(savedTitle, markdown);
    await contentSaver.save(content);
    if (!subscriptions.active()) return;
    saveError = "";
    if (savedTitle !== lastEmittedTitle) {
      lastEmittedTitle = savedTitle;
      await emit("waypoint://note-title-changed", { noteId, contextId, title: savedTitle });
    }
  }
  function handleTitleInput(e: Event) {
    if (!ready || isClosing) return;
    title = (e.target as HTMLInputElement).value;
    scheduleSave(); editMarker.touch();
  }
  function handleContentUpdate() {
    if (!ready || isClosing) return;
    scheduleSave(); editMarker.touch();
  }
  function handleSelectionUpdate(e: CustomEvent<{ from: number; to: number }>) {
    if (!ready || isClosing) return;
    lastSelectionPos = e.detail.from;
    editMarker.touch();
  }
  function handleContextMenu(e: MouseEvent) {
    if (!ready || isClosing) return;
    menuX = e.clientX; menuY = e.clientY; menuOpen = true;
  }
  async function flushPendingSave() {
    await loadTask; await tick();
    if (!subscriptions.active() || !note) return;
    clearTimeout(saveTimeout);
    await saveContentAndNotify();
    if (!subscriptions.active()) return;
    await flushSettings();
    if (subscriptions.active()) saveError = "";
  }
  async function handleDotClick() { await passthroughApi.toggleGlobal().catch(() => {}); }
  async function handleClose() {
    try { await windowsApi.closeNote(noteId, instance || undefined); }
    catch (error) { if (subscriptions.active()) { setClosing(false); saveError = `無法關閉：${errorMessage(error)}`; } }
  }
  async function handleMaximize() { await windowsApi.toggleMaximize(`note-${noteId}`); }
  async function handleCollapseAll() {
    try { await flushPendingSave(); if (subscriptions.active()) await windowsApi.collapseAll(); }
    catch (error) { if (subscriptions.active()) saveError = `無法收起：${errorMessage(error)}`; }
  }
</script>

{#if note}
  <div
    class="note-window"
    data-ready={ready}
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
          disabled={!ready || isClosing}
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
            disabled={!ready || isClosing}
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
        disabled={!ready || isClosing}
        type="text"
        placeholder="標題"
        value={title}
        on:input={handleTitleInput}
      />
    </div>
    {#if setupError}<p role="alert">{setupError} <button on:click={initialize}>重試初始化</button></p>{/if}
    {#if saveError || settingsError}
      <p role="alert">{saveError || settingsError} <button on:click={() => flushPendingSave().catch(() => {})}>重試儲存</button></p>
    {/if}

    <div role="group" class="editor-area" on:contextmenu|preventDefault={handleContextMenu}>
      {#if EditorComponent}
      <svelte:component this={EditorComponent}
        bind:this={editorRef}
        content={body}
        fontSize={note.settings.fontSize}
        editable={ready && !isClosing}
        on:update={handleContentUpdate}
        on:selection={handleSelectionUpdate}
      />
      {/if}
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
  <div class="note-window" data-ready={ready}>
    <DraggableTitlebar label={`note-${noteId}`}>
      <span class="note-title">無法載入筆記</span>
      <button on:click={handleClose} disabled={isClosing} title="關閉筆記">✕</button>
    </DraggableTitlebar>
    <div class="load-error">
      <p role="alert">{loadError}</p>
      {#if setupError}<p role="alert">{setupError} <button on:click={initialize}>重試初始化</button></p>{/if}
      <button on:click={loadNote} disabled={loading || isClosing}>重新載入</button>
    </div>
  </div>
{:else if setupError}
  <div class="note-window" data-ready={ready}>
    <p role="alert" class="load-error">{setupError} <button on:click={initialize}>重試初始化</button></p>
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
