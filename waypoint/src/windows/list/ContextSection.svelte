<script lang="ts">
  import type { NoteSummary } from "../../lib/types";
  import NoteItem from "./NoteItem.svelte";
  import ConfirmDialog from "../ConfirmDialog.svelte";
  import { context as contextApi, notes as notesApi } from "../../lib/api";
  import { createEventDispatcher } from "svelte";
  import { errorMessage } from "../../lib/errors";

  export let contextId: string;
  export let notes: NoteSummary[] = [];

  const dispatch = createEventDispatcher();

  let menuContext: string | null = null;
  $: if (menuContext !== null && menuContext !== contextId) closeMenu();
  let menuX = 0;
  let menuY = 0;
  let showAliasInput = false;
  let aliasTarget = "";
  let availableContexts: string[] = [];
  let showRenameInput = false;
  let newContextName = "";
  let showDeleteConfirm = false;
  let deleteContextId = "";
  let busy = false;
  let operationError = "";

  async function perform(label: string, operation: () => Promise<void>) {
    if (busy) return;
    busy = true; operationError = "";
    try { await operation(); }
    catch (error) { operationError = `${label}失敗：${errorMessage(error)}`; showDeleteConfirm = false; }
    finally { busy = false; }
  }

  function showContextMenu(e: MouseEvent) {
    e.preventDefault();
    if (busy) return;
    operationError = "";
    menuX = e.clientX;
    menuY = e.clientY;
    menuContext = contextId;
  }

  function closeMenu() { menuContext = null; showAliasInput = false; showRenameInput = false; aliasTarget = ""; }

  async function chooseAlias() {
    const source = contextId;
    await perform("載入 context", async () => {
      const contexts = await contextApi.listAll();
      if (menuContext !== source || contextId !== source) return;
      availableContexts = contexts.filter(id => id !== source);
      showAliasInput = true;
    });
  }

  async function renameCtx() {
    if (!newContextName.trim() || newContextName === contextId) {
      showRenameInput = false;
      return;
    }
    const source = contextId; const target = newContextName.trim();
    await perform("重新命名", async () => {
      await contextApi.rename(source, target);
      dispatch("changed");
      closeMenu();
    });
  }

  async function setMatchBy(matchBy: "process" | "title") {
    await perform("變更識別方式", async () => {
      await contextApi.setMatchBy(contextId, matchBy);
      dispatch("changed"); closeMenu();
    });
  }

  async function setAlias(target: string) {
    await perform("設定對應", async () => {
      await contextApi.setAlias(contextId, target);
      dispatch("changed"); closeMenu();
    });
  }

  function deleteCtx() {
    deleteContextId = contextId;
    showDeleteConfirm = true;
    closeMenu();
  }

  async function confirmDelete() {
    const source = deleteContextId;
    await perform("刪除 context", async () => {
      await contextApi.delete(source);
      dispatch("deleted", { contextId: source });
      dispatch("changed"); showDeleteConfirm = false;
    });
  }

  async function addNote() {
    await perform("新增筆記", async () => {
      const source = contextId;
      const note = await notesApi.create(source, "New Note");
      try {
        const sourceNotes = contextId === source ? notes : await notesApi.list(source);
        const order = sourceNotes.map(item => item.id).filter(id => id !== note.id);
        await notesApi.setOrder(source, [...order, note.id]);
      } catch (error) {
        operationError = `筆記已新增，儲存排序失敗：${errorMessage(error)}`;
      }
      dispatch("changed");
    });
  }

  function handleOpened(e: CustomEvent) {
    dispatch("opened", e.detail);
  }

  let draggingId: string | null = null;
  function onDragstart(e: CustomEvent<{ noteId: string }>) { draggingId = e.detail.noteId; }
  async function onDrop(e: CustomEvent<{ noteId: string }>) {
    const targetId = e.detail.noteId;
    if (!draggingId || draggingId === targetId) { draggingId = null; return; }
    const srcIdx = notes.findIndex((n) => n.id === draggingId);
    const dstIdx = notes.findIndex((n) => n.id === targetId);
    if (srcIdx < 0 || dstIdx < 0) { draggingId = null; return; }
    const next = notes.slice();
    const [moved] = next.splice(srcIdx, 1);
    next.splice(dstIdx, 0, moved);
    notes = next;
    draggingId = null;
    await notesApi.setOrder(contextId, next.map((n) => n.id));
  }
</script>

<svelte:window on:click={closeMenu} />

<div class="section">
  <div class="section-header" on:contextmenu={showContextMenu}>
    <span class="section-label">{contextId} 筆記</span>
    <button disabled={busy} class="add-btn" on:click|stopPropagation={addNote} title="新增筆記">+</button>
  </div>
  {#each notes as note (note.id)}
    <NoteItem
      {note}
      on:opened={handleOpened}
      on:changed={() => dispatch("changed")}
      on:dragstart={onDragstart}
      on:drop={onDrop}
    />
  {/each}
</div>

{#if operationError && !menuContext}<p role="alert" class="operation-error">{operationError}</p>{/if}

{#if showDeleteConfirm}
  <ConfirmDialog
    message={`刪除 context "${deleteContextId}" 及其所有筆記？`}
    {busy}
    confirmText="刪除"
    cancelText="取消"
    onConfirm={confirmDelete}
    onCancel={() => { showDeleteConfirm = false; }}
  />
{/if}

{#if menuContext}
  <div
    class="context-menu"
    style="left:{menuX}px;top:{menuY}px"
    on:click|stopPropagation={() => {}}
  >
    <button disabled={busy} on:click={() => setMatchBy("process")}>識別方式：程序名稱</button>
    <button disabled={busy} on:click={() => setMatchBy("title")}>識別方式：視窗標題</button>
    <div class="divider" />
    {#if !showAliasInput}
      <button disabled={busy} on:click={chooseAlias}>對應到現有 context...</button>
    {:else}
      <p class="operation-hint">使用目標 context 的筆記，原筆記仍保留。</p>
      <select disabled={busy} class="alias-select" bind:value={aliasTarget}>
        <option value="">選擇 context</option>
        {#each availableContexts as ctx}
          <option value={ctx}>{ctx}</option>
        {/each}
      </select>
      <button disabled={busy} on:click={() => aliasTarget && setAlias(aliasTarget)}>確認</button>
    {/if}
    <div class="divider" />
    {#if !showRenameInput}
      <button disabled={busy} on:click={() => { showRenameInput = true; newContextName = contextId; }}>重新命名</button>
    {:else}
      <input
        disabled={busy}
        class="alias-select"
        bind:value={newContextName}
        placeholder="新名稱"
        on:keydown={e => e.key === 'Enter' && renameCtx()}
      />
      <button disabled={busy} on:click={renameCtx}>確認</button>
    {/if}
    <div class="divider" />
    <button disabled={busy} class="danger" on:click={deleteCtx}>刪除此 context</button>
    {#if operationError}<p role="alert" class="operation-error">{operationError}</p>{/if}
  </div>
{/if}

<style>
  .section { padding: 4px 0; }
  .operation-error, .operation-hint { margin: 4px 8px; font-size: 12px; overflow-wrap: anywhere; max-width: 280px; }
  .operation-error { color: var(--danger); }
  .section-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 3px 10px;
    color: var(--text-secondary);
    font-size: 10px;
    text-transform: uppercase;
    letter-spacing: 1px;
    margin-top: 4px;
    cursor: context-menu;
  }
  .section-header:hover { background: var(--bg-hover); }
  .add-btn { font-size: 14px; color: var(--text-secondary); padding: 0 4px; }
  .context-menu {
    position: fixed;
    background: var(--bg-tertiary);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    z-index: 9999;
    min-width: 180px;
    padding: 4px 0;
    box-shadow: 0 4px 12px rgba(0,0,0,0.4);
  }
  .context-menu button {
    display: block;
    width: 100%;
    text-align: left;
    padding: 5px 12px;
    border-radius: 0;
    color: var(--text-primary);
    font-size: 12px;
  }
  .context-menu button:hover { background: var(--bg-selected); }
  .context-menu .danger { color: var(--danger); }
  .alias-select {
    display: block;
    width: calc(100% - 16px);
    margin: 4px 8px;
    background: var(--bg-primary);
    border: 1px solid var(--border);
    color: var(--text-primary);
    padding: 3px 6px;
    font-size: 12px;
  }
</style>
