<script lang="ts">
  import { parseRouteParams } from "$lib/routing";

  // URL hash 路由：#view=list / #view=help / #view=settings / #view=note&noteId=xxx&contextId=yyy
  // hash 不會被 SvelteKit router 修改，也不依賴 __TAURI_INTERNALS__，跨平台可靠
  const { view, noteId, contextId } = parseRouteParams(window.location.hash);
  // Keep the editor and syntax grammars out of list/help/settings startup.
</script>

{#if view === "note" && noteId}
  {#await import("../windows/NoteWindow.svelte") then module}
    <svelte:component this={module.default} {noteId} {contextId} />
  {:catch}<p role="alert">視窗載入失敗，請重新啟動 Waypoint。</p>{/await}
{:else if view === "help"}
  {#await import("../windows/HelpWindow.svelte") then module}
    <svelte:component this={module.default} />
  {:catch}<p role="alert">視窗載入失敗，請重新啟動 Waypoint。</p>{/await}
{:else if view === "settings"}
  {#await import("../windows/SettingsWindow.svelte") then module}
    <svelte:component this={module.default} />
  {:catch}<p role="alert">視窗載入失敗，請重新啟動 Waypoint。</p>{/await}
{:else}
  {#await import("../windows/ListWindow.svelte") then module}
    <svelte:component this={module.default} />
  {:catch}<p role="alert">視窗載入失敗，請重新啟動 Waypoint。</p>{/await}
{/if}
