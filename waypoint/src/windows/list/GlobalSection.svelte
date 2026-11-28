<script lang="ts">
  import { orderAfterDrop } from "../../lib/noteOrder";
  import type { NoteSummary } from "../../lib/types";
  import NoteItem from "./NoteItem.svelte";
  import { notes as notesApi } from "../../lib/api";
  import { createEventDispatcher } from "svelte";

  import { errorMessage } from "../../lib/errors";

  export let notes: NoteSummary[] = [];

  const dispatch = createEventDispatcher<{
    opened: { noteId: string; contextId: string | null };
    changed: void;
  }>();


  let busy = false;
  let operationError = "";

  async function perform(label: string, operation: () => Promise<void>) {
    if (busy) return;
    busy = true;
    operationError = "";
    try { await operation(); }
    catch (error) { operationError = `${label}失敗：${errorMessage(error)}`; }
    finally { busy = false; }
  }

  async function addNote() {
    await perform("新增筆記", async () => {
      const note = await notesApi.create(null, "New Note");
      const order = notes.map(item => item.id).filter(id => id !== note.id);
      try { await notesApi.setOrder(null, [...order, note.id]); }
      catch (error) { operationError = `筆記已新增，儲存排序失敗：${errorMessage(error)}`; }
      dispatch("changed");
    });
  }

  function handleOpened(e: CustomEvent) {
    dispatch("opened", e.detail);
  }

  async function onDrop(e: CustomEvent<{ sourceId: string; targetId: string }>) {
    if (busy) return;
    const { sourceId, targetId } = e.detail;
    const order = orderAfterDrop(notes, sourceId, targetId);
    if (!order) return;
    await perform("儲存排序", async () => {
      await notesApi.setOrder(null, order);
      dispatch("changed");
    });
  }
</script>

<div class="section">
  <div class="section-header">
    <span class="section-label">🌐 全域筆記</span>
    <button disabled={busy} class="add-btn" on:click={addNote} title="新增全域筆記">+</button>
  </div>
  {#if operationError}<p role="alert">{operationError}</p>{/if}
  {#each notes as note (note.id)}
    <NoteItem
      {note}
      on:opened={handleOpened}
      on:changed={() => dispatch("changed")}
      on:drop={onDrop}
    />
  {/each}
</div>

<style>
  .section { padding: 4px 0; }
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
  }
  .add-btn {
    font-size: 14px;
    color: var(--text-secondary);
    padding: 0 4px;
    line-height: 1;
  }
  .add-btn:hover { color: var(--text-primary); background: none; }
</style>
