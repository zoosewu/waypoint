<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { open } from "@tauri-apps/plugin-shell";

  export let about = false;
  const repo = "https://github.com/zoosewu/waypoint";
  const releases = repo + "/releases";
  const portfolio = "https://zoosewu.github.io/apex-code/";
  const platformNames = new Map<string, string>([
    ["windows", "Windows"], ["macos", "macOS"], ["linux", "Linux"],
    ["browser", "瀏覽器"], ["vscode", "VS Code"], ["docker", "Docker"],
  ]);
  type View = {
    revision: number; current: string; latest: string | null; last_check: number;
    auto_check: boolean; skipped: string | null; dismissed: boolean; supported: boolean;
    phase: string; progress: number | null; error: string;
  };
  type Project = { id: string; name: string; tagline?: { "zh-TW"?: string; en?: string };
    platforms?: string[]; thumbnail?: { src?: { "zh-TW"?: string; en?: string } } | null; links?: { repo?: string } };
  let state: View | undefined;
  let projects: Project[] = [];
  let covers: Record<string, string> = {};
  let error = "";
  let active = true;
  function accept(next: View) {
    if (active && next && (!state || next.revision >= state.revision)) state = next;
  }
  async function act(command: string, args?: Record<string, unknown>) {
    error = "";
    try { await invoke(command, args); } catch (e) { if (active) error = String(e); }
  }
  async function browse(url: string) {
    if (!/^https:\/\//.test(url)) return;
    try { await open(url); } catch (e) { error = String(e); }
  }
  function coverUrl(project: Project) {
    return project.thumbnail?.src?.["zh-TW"] ?? project.thumbnail?.src?.en;
  }
  async function loadCover(url: string) {
    if (url in covers) return;
    covers[url] = "";
    try {
      const bytes = await invoke<ArrayBuffer>("project_thumbnail", { url });
      if (active) covers[url] = URL.createObjectURL(new Blob([bytes], { type: "image/jpeg" }));
    } catch { /* Keep the placeholder. */ }
  }
  async function loadProjects() {
    // Show the last known list at once; the second command only reaches the network when it is stale.
    for (const command of ["cached_projects", "refresh_projects"]) {
      try {
        const body = await invoke<{ projects?: Project[] } | null>(command);
        if (!active) return;
        if (!Array.isArray(body?.projects)) continue;
        projects = body.projects.filter(p =>
          typeof p?.id === "string" && p.id !== "waypoint" && typeof p.name === "string" && p.name &&
          typeof p.links?.repo === "string" && p.links.repo.startsWith("https://"));
        for (const url of projects.map(coverUrl)) if (url) void loadCover(url);
      } catch { /* The catalogue is optional when offline. */ }
    }
  }
  onMount(() => {
    let off: (() => void) | undefined;
    async function subscribe() {
      const stop = await listen<View>("waypoint://update", event => accept(event.payload), {target: about ? "settings" : "list"});
      if (!active) { stop(); return; }
      off = stop;
      accept(await invoke<View>("update_view"));
    }
    subscribe().catch(e => { if (active && about) error = String(e); });
    if (about) void loadProjects();
    return () => { active = false; off?.(); Object.values(covers).forEach(url => URL.revokeObjectURL(url)); };
  });
  function checkedAt(seconds: number) {
    const date = new Date(seconds * 1000), today = new Date(), yesterday = new Date();
    yesterday.setDate(today.getDate() - 1);
    const day = date.toDateString() === today.toDateString() ? "今天" : date.toDateString() === yesterday.toDateString() ? "昨天" : date.toLocaleDateString("zh-TW");
    return day + " " + date.toLocaleTimeString("zh-TW", { hour: "2-digit", minute: "2-digit", hour12: false });
  }
  $: series = state?.latest?.split(".").slice(0, 2).join(".");
  $: banner = state?.latest && !state.dismissed && series !== state.skipped &&
    series !== state.current.split(".").slice(0, 2).join(".") && state.phase !== "checking" && state.phase !== "checkFailed";
  $: busy = ["checking", "downloading", "ready", "installing"].includes(state?.phase ?? "");
</script>

{#if about || banner}
  <section class:banner={!about} aria-label={about ? "關於" : "版本更新"}>
    {#if about}
      <h2>關於</h2>
      <header><strong>Waypoint {state?.current ? "v" + state.current : ""}</strong>
        <button disabled={!state || busy} on:click={() => act("check_update")}>檢查更新</button></header>
      <p>依前景應用程式切換的桌面筆記。</p>
    {/if}
    {#if state}
      <div class="actions" aria-live="polite">
        {#if state.phase === "checking"}檢查中…
        {:else if state.phase === "checkFailed"}無法檢查更新 <button on:click={() => act("check_update")}>重試</button>
        {:else if state.phase === "downloading"}
          正在下載 v{state.latest} <progress max="100" value={state.progress ?? undefined}></progress>
          {state.progress === null ? "" : state.progress + "%"} <button on:click={() => act("cancel_update")}>取消</button>
        {:else if state.phase === "ready" || state.phase === "installing"}
          v{state.latest} 已下載，重新啟動後完成更新
          <button class="primary" disabled={state.phase === "installing"} on:click={() => act("install_update")}>立即重新啟動</button>
        {:else if state.phase === "failed"}
          更新失敗：{state.error} <button on:click={() => browse(releases)}>手動下載</button>
        {:else if state.latest}
          有新版本 v{state.latest}
          <button on:click={() => browse(releases)}>版本說明</button>
          {#if !about}<button on:click={() => act("update_preference", {action:"skip"})}>略過此版本</button>{/if}
          <button class="primary" on:click={() => state?.supported ? act("download_update") : browse(releases)}>更新</button>
        {:else if state.last_check}
          已是最新版（上次檢查：{checkedAt(state.last_check)}）
        {:else}尚未檢查更新{/if}
        {#if !about && !busy}<button aria-label="稍後" title="稍後" on:click={() => act("update_preference", {action:"later"})}>✕</button>{/if}
      </div>
      {#if about}
        <label><input type="checkbox" checked={state.auto_check}
          on:change={e => act("update_preference", {action:"auto", enabled:e.currentTarget.checked})}/> 自動檢查更新</label>
      {/if}
    {/if}
    {#if error}<p role="alert">{error}</p>{/if}
    {#if about}
      <nav aria-label="專案連結">
        {#each [["版本說明", releases], ["原始碼", repo], ["回報問題", repo + "/issues"], ["授權 AGPL-3.0", repo + "/blob/HEAD/LICENSE"]] as link}
          <button class="link" on:click={() => browse(link[1])}>{link[0]}</button>
        {/each}
      </nav>
      {#if projects.length}
        <header class="projects-heading"><h2>作者的其他專案</h2>
          <button class="link" on:click={() => browse(portfolio)}>查看全部</button></header>
        <div class="projects">{#each projects as project}
          {@const cover = coverUrl(project)}
          {@const platforms = Array.isArray(project.platforms) ? project.platforms.map(id => platformNames.get(id)).filter(Boolean).join(" · ") : ""}
          <button class="project" on:click={() => browse(project.links!.repo!)}>
            {#if cover}<span class="cover">{#if covers[cover]}<img src={covers[cover]} alt=""/>{/if}</span>{/if}
            <span><strong>{project.name}</strong><small>{project.tagline?.["zh-TW"] ?? project.tagline?.en ?? ""}</small>
              {#if platforms}<small>{platforms}</small>{/if}</span>
          </button>
        {/each}</div>
      {/if}
    {/if}
  </section>
{/if}

<style>
  section { display: grid; gap: 12px; font-size: 13px; color: var(--text-primary); }
  .banner { position: fixed; right: 16px; bottom: 16px; max-width: calc(100% - 32px); box-sizing: border-box; z-index: 3; padding: 10px; background: var(--bg-primary); border: 1px solid var(--border); border-radius: var(--radius); box-shadow: 0 4px 14px #0006; }
  header, .actions, nav { display: flex; align-items: center; flex-wrap: wrap; gap: 6px; }
  header { justify-content: space-between; }
  h2 { font-size: 13px; padding-bottom: 5px; border-bottom: 1px solid var(--border); }
  p, small { color: var(--text-secondary); }
  .primary { background: var(--accent); color: var(--bg-primary); font-weight: bold; }
  .link { padding: 0; background: transparent; color: var(--text-link); border: 0; text-decoration: underline; }
  progress { max-width: 6em; accent-color: var(--accent); }
  .projects { display: grid; gap: 8px; grid-template-columns: repeat(auto-fit, minmax(clamp(50% - 4px, 145px, 100%), 1fr)); }
  .project { display: flex; align-items: center; gap: 6px; text-align: left; min-width: 0; }
  .projects-heading { padding-bottom: 5px; border-bottom: 1px solid var(--border); }
  .projects-heading h2 { padding: 0; border: 0; }
  .project span:not(.cover) { min-width: 0; white-space: normal; overflow-wrap: anywhere; }
  .cover { flex: none; width: 64px; height: 40px; background: var(--bg-tertiary); }
  small { display: block; }
  img { display: block; width: 100%; height: 100%; object-fit: cover; }
</style>
