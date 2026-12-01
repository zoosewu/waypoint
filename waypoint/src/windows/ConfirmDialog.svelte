<script lang="ts">
  export let message: string;
  export let confirmText: string = "確認";
  export let cancelText: string = "取消";
  export let onConfirm: () => void;
  export let onCancel: () => void;
  export let busy = false;
  function show(dialog: HTMLDialogElement) {
    dialog.showModal();
    dialog.querySelector<HTMLButtonElement>(".cancel")?.focus();
    function dismissOutside(event: MouseEvent) {
      if (busy || event.target !== dialog) return;
      const bounds = dialog.getBoundingClientRect();
      if (event.clientX < bounds.left || event.clientX >= bounds.right ||
          event.clientY < bounds.top || event.clientY >= bounds.bottom) onCancel();
    }
    dialog.addEventListener("click", dismissOutside);
    return { destroy: () => dialog.removeEventListener("click", dismissOutside) };
  }
</script>

<dialog class="dialog" aria-label={message} use:show on:cancel|preventDefault={() => { if (!busy) onCancel(); }}>
  <p class="msg">{message}</p>
  <button disabled={busy} class="danger" on:click={onConfirm}>{busy ? "處理中…" : confirmText}</button>
  <button disabled={busy} class="cancel" on:click={onCancel}>{cancelText}</button>
</dialog>

<style>
  .dialog::backdrop { background: rgba(0,0,0,.6); }
  .dialog {
    background: var(--bg-primary);
    padding: 12px;
    margin: auto;
    border: 0;
    border-radius: 6px;
    width: calc(100% - 24px);
    max-width: 280px;
    box-sizing: border-box;
  }
  .dialog[open] { display: flex; flex-direction: column; gap: 8px; }
  .msg { font-size: 12px; color: var(--text-primary); margin: 0; }
  .dialog button { width: 100%; padding: 6px; font-size: 12px; }
  .danger { background: var(--accent-danger, #c0392b); color: white; border: none; border-radius: 4px; }
  .cancel { background: var(--bg-tertiary); color: var(--text-primary); border: 1px solid var(--border); border-radius: 4px; }
</style>
