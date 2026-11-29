<script lang="ts">
  let about = false;
  import ReleasePanel from "./ReleasePanel.svelte";
  import { onMount, onDestroy } from "svelte";
  import { config as configApi, windows as windowsApi } from "../lib/api";
  import { createAsyncOperations } from "../lib/asyncOperations";
  import { errorMessage } from "../lib/errors";
  import DraggableTitlebar from "./DraggableTitlebar.svelte";
  import { findConflict } from "../lib/hotkeyConflicts";

  let hotkey = "";
  let hotkeyInput = "";
  let autostartEnabled = false;
  let autostartSupported = false;
  type Operation = "config-load" | "autostart-load" | "hotkey" | "passthrough" | "autostart" | "taskbar" | "transparent" | "restart";
  let pending: ReadonlySet<Operation> = new Set();
  const operations = createAsyncOperations<Operation>(value => { pending = value; });
  let errors: Partial<Record<Operation, string>> = {};
  let notices: Partial<Record<Operation, string>> = {};
  let loaded = false;
  let autostartLoaded = false;
  $: blocked = !loaded || pending.has("restart");
  function clearFeedback(key: Operation) { errors = { ...errors, [key]: "" }; notices = { ...notices, [key]: "" }; }
  function failure(key: Operation, error: unknown, prefix = "設定失敗") { errors = { ...errors, [key]: `${prefix}：${errorMessage(error)}` }; }
  let capturing = false;

  // 穿透快捷鍵
  let passthroughHotkey = "";
  let passthroughHotkeyInput = "";
  let capturingPassthrough = false;

  // 工作列圖示
  let showInTaskbar = true;

  // 透明時文字也透明
  let transparentIncludesText = true;

  // 穿透 hotkey 註冊狀態（false 代表開機時被 OS / 其他 app 搶走）
  let passthroughHotkeyRegistered = true;

  $: hotkeyConflict = findConflict(hotkeyInput);
  $: passthroughConflict = findConflict(passthroughHotkeyInput);

  // 把 KeyboardEvent 轉成 Tauri global shortcut 格式：Ctrl+Shift+Space / Alt+F1 ...
  function formatShortcut(e: KeyboardEvent): string | null {
    const parts: string[] = [];
    if (e.ctrlKey) parts.push("Ctrl");
    if (e.altKey) parts.push("Alt");
    if (e.shiftKey) parts.push("Shift");
    if (e.metaKey) parts.push("Super");

    const key = e.key;
    // 過濾單獨修飾鍵：使用者還在組鍵
    if (["Control", "Shift", "Alt", "Meta"].includes(key)) return null;

    let keyName: string;
    if (key === " ") keyName = "Space";
    else if (key.startsWith("Arrow")) keyName = key.slice(5); // ArrowUp → Up
    else if (key.length === 1) keyName = key.toUpperCase();
    else keyName = key; // F1..F12、Enter、Tab、Escape 等

    parts.push(keyName);
    return parts.join("+");
  }

  function startCapture() {
    if (blocked || pending.has("hotkey")) return;
    if (capturingPassthrough) passthroughHotkeyInput = passthroughHotkey;
    capturingPassthrough = false;
    capturing = true;
    hotkeyInput = "按下快捷鍵…";
  }

  function handleCapture(e: KeyboardEvent) {
    if (!capturing) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.key === "Escape") {
      capturing = false;
      hotkeyInput = hotkey;
      return;
    }
    const combo = formatShortcut(e);
    if (combo) {
      hotkeyInput = combo;
      capturing = false;
    }
  }

  function loadConfig() {
    clearFeedback("config-load");
    return operations.run("config-load", configApi.get, cfg => {
      hotkey = hotkeyInput = cfg.hotkey;
      passthroughHotkey = passthroughHotkeyInput = cfg.passthroughHotkey ?? "";
      showInTaskbar = cfg.showInTaskbar ?? true;
      passthroughHotkeyRegistered = cfg.passthroughHotkeyRegistered ?? true;
      transparentIncludesText = cfg.transparentIncludesText ?? true;
      loaded = true;
    }, error => failure("config-load", error, "無法載入設定"));
  }

  function loadAutostart() {
    clearFeedback("autostart-load");
    return operations.run("autostart-load", async () => {
      const supported = await configApi.isAutostartSupported();
      const enabled = supported && operations.active() ? await configApi.getAutostart() : false;
      return { supported, enabled };
    }, ({ supported, enabled }) => {
      autostartSupported = supported; autostartEnabled = enabled; autostartLoaded = true;
    }, error => failure("autostart-load", error, "無法載入開機啟動設定"));
  }

  onMount(() => { void loadConfig(); void loadAutostart(); });
  onDestroy(() => operations.dispose());

  function restart() {
    if (pending.has("restart")) return;
    clearFeedback("restart");
    return operations.run("restart", async () => {
      await operations.waitForOthers("restart", ["config-load", "autostart-load"]);
      if (operations.active()) await windowsApi.restartApp();
    }, () => {}, error => failure("restart", error, "設定已儲存，但重新啟動失敗"));
  }

  function saveHotkey() {
    const requested = hotkeyInput.trim();
    if (blocked || pending.has("hotkey") || capturing || !requested || requested === hotkey) return;
    clearFeedback("hotkey"); clearFeedback("restart");
    return operations.run("hotkey", () => configApi.setHotkey(requested), () => {
      hotkey = hotkeyInput = requested;
      notices = { ...notices, hotkey: "快捷鍵已儲存，需重新啟動才會生效" };
      if (confirm("快捷鍵需重新啟動才能生效，現在重新啟動 Waypoint？\n（目前開啟的筆記視窗將在重啟後自動還原）")) {
        void restart();
      }
    }, error => failure("hotkey", error, "儲存失敗"));
  }

  function toggleAutostart(event: Event) {
    if (!autostartLoaded || pending.has("autostart") || pending.has("restart")) return;
    const previous = autostartEnabled;
    const requested = (event.target as HTMLInputElement).checked;
    autostartEnabled = requested; clearFeedback("autostart");
    return operations.run("autostart", () => configApi.setAutostart(requested), () => {}, error => { autostartEnabled = previous; failure("autostart", error); });
  }

  function startCapturePassthrough() {
    if (blocked || pending.has("passthrough")) return;
    if (capturing) hotkeyInput = hotkey;
    capturing = false;
    capturingPassthrough = true;
    passthroughHotkeyInput = "按下快捷鍵…";
  }

  function handleCapturePassthrough(e: KeyboardEvent) {
    if (!capturingPassthrough) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.key === "Escape") {
      capturingPassthrough = false;
      passthroughHotkeyInput = passthroughHotkey;
      return;
    }
    const combo = formatShortcut(e);
    if (combo) {
      passthroughHotkeyInput = combo;
      capturingPassthrough = false;
    }
  }

  function toggleShowInTaskbar(event: Event) {
    if (blocked || pending.has("taskbar")) return;
    const previous = showInTaskbar;
    const requested = (event.target as HTMLInputElement).checked;
    showInTaskbar = requested; clearFeedback("taskbar");
    return operations.run("taskbar", () => configApi.setShowInTaskbar(requested), () => {}, error => { showInTaskbar = previous; failure("taskbar", error); });
  }

  function toggleTransparentText(event: Event) {
    if (blocked || pending.has("transparent")) return;
    const previous = transparentIncludesText;
    const requested = (event.target as HTMLInputElement).checked;
    transparentIncludesText = requested; clearFeedback("transparent");
    return operations.run("transparent", () => configApi.setTransparentIncludesText(requested), () => {}, error => { transparentIncludesText = previous; failure("transparent", error); });
  }

  function savePassthroughHotkey() {
    const requested = passthroughHotkeyInput.trim();
    if (blocked || pending.has("passthrough") || capturingPassthrough || !requested || requested === passthroughHotkey) return;
    clearFeedback("passthrough");
    return operations.run("passthrough", () => configApi.setPassthroughHotkey(requested), () => {
      passthroughHotkey = passthroughHotkeyInput = requested;
      passthroughHotkeyRegistered = true;
      notices = { ...notices, passthrough: "穿透快捷鍵已儲存並立即生效" };
    }, error => failure("passthrough", error, "儲存失敗"));
  }
</script>

<div class="settings-window">
  <DraggableTitlebar label="settings">
    <span class="title">Waypoint — 設定</span>
    <button class="close-btn" on:click={() => windowsApi.closeWindow("settings").catch(() => {})}>✕</button>
  </DraggableTitlebar>

  <div class="settings-layout">
  <nav class="pages" aria-label="設定頁面">
    <button aria-pressed={!about} on:click={() => about = false}>一般</button>
    <button aria-pressed={about} on:click={() => about = true}>關於</button>
  </nav>
  <div class="content">
    {#if about}<ReleasePanel about />{:else}
    {#if !loaded && !errors["config-load"]}<p role="status">載入設定中…</p>{/if}
    {#if errors["config-load"]}
      <div role="alert">{errors["config-load"]} <button disabled={pending.has("config-load")} on:click={loadConfig}>重新載入設定</button></div>
    {/if}
    {#if errors["autostart-load"]}
      <div role="alert">{errors["autostart-load"]} <button disabled={pending.has("autostart-load") || pending.has("restart")} on:click={loadAutostart}>重試開機啟動設定</button></div>
    {/if}
    <section>
      <h2>全域快捷鍵</h2>
      <p class="desc">按下快捷鍵開啟／收起 Waypoint 列表</p>
      <div class="row">
        <button
          type="button"
          class="hotkey-capture"
          class:capturing
          disabled={blocked || pending.has("hotkey")}
          on:click={startCapture}
          on:keydown={handleCapture}
          title="點擊後按下要設定的快捷鍵"
        >
          {hotkeyInput || "點擊後按下快捷鍵"}
        </button>
        <button on:click={saveHotkey} disabled={blocked || pending.has("hotkey") || !hotkeyInput.trim() || hotkeyInput === hotkey || capturing}>
          {pending.has("hotkey") ? "儲存中…" : "套用"}
        </button>
      </div>
      <p class="hint">點擊左側框後按下鍵盤組合鍵（Esc 取消）；範例：Ctrl+Shift+Space、Alt+F1</p>
      {#if hotkeyConflict}
        <p class="conflict">⚠ 與 {hotkeyConflict.app} 衝突（{hotkeyConflict.description}），可能無法註冊</p>
      {/if}
      {#if errors.hotkey}<p class="message" role="alert">{errors.hotkey}</p>{/if}
      {#if notices.hotkey}
        <p class="message" role="status">{notices.hotkey}</p>
        <button disabled={pending.has("restart") || pending.has("hotkey")} on:click={restart}>重新啟動</button>
      {/if}
      {#if errors.restart}<p class="message" role="alert">{errors.restart}</p>{/if}
      {#if pending.has("restart")}<p role="status">正在等待設定完成並重新啟動…</p>{/if}
    </section>

    {#if autostartSupported}
      <section>
        <h2>開機自動啟動</h2>
        <p class="desc">系統開機後自動在背景啟動 Waypoint</p>
        <div class="row">
          <label class="toggle">
            <input
              type="checkbox"
              disabled={!autostartLoaded || pending.has("autostart") || pending.has("restart")}
              checked={autostartEnabled}
              on:change={toggleAutostart}
            />
            <span class="toggle-label">
              {autostartEnabled ? "已啟用" : "已停用"}
            </span>
          </label>
        </div>
        {#if errors.autostart}<p class="message" role="alert">{errors.autostart}</p>{/if}
      </section>
    {/if}

    <section>
      <h2>穿透模式快捷鍵</h2>
      <p class="desc">按下後切換所有筆記穿透狀態</p>
      <div class="row">
        <button
          type="button"
          class="hotkey-capture"
          class:capturing={capturingPassthrough}
          disabled={blocked || pending.has("passthrough")}
          on:click={startCapturePassthrough}
          on:keydown={handleCapturePassthrough}
          title="點擊後按下要設定的快捷鍵"
        >
          {passthroughHotkeyInput || "點擊後按下快捷鍵"}
        </button>
        <button on:click={savePassthroughHotkey} disabled={blocked || pending.has("passthrough") || !passthroughHotkeyInput.trim() || passthroughHotkeyInput === passthroughHotkey || capturingPassthrough}>
          {pending.has("passthrough") ? "儲存中…" : "套用"}
        </button>
      </div>
      <p class="hint">點擊左側框後按下鍵盤組合鍵（Esc 取消）；預設：Ctrl+Shift+Q</p>
      {#if passthroughConflict}
        <p class="conflict">⚠ 與 {passthroughConflict.app} 衝突（{passthroughConflict.description}），可能無法註冊</p>
      {/if}
      {#if !passthroughHotkeyRegistered}
        <p class="conflict">⚠ 目前的穿透快捷鍵註冊失敗（被其他軟體佔用），請改用其他組合後套用</p>
      {/if}
      {#if errors.passthrough}<p class="message" role="alert">{errors.passthrough}</p>{/if}
      {#if notices.passthrough}<p class="message" role="status">{notices.passthrough}</p>{/if}
    </section>

    <section>
      <h2>工作列圖示</h2>
      <p class="desc">有筆記視窗開啟時在工作列顯示圖示</p>
      <div class="row">
        <label class="toggle">
          <input
            type="checkbox"
            checked={showInTaskbar}
            disabled={blocked || pending.has("taskbar")}
            on:change={toggleShowInTaskbar}
          />
          <span class="toggle-label">
            {showInTaskbar ? "已啟用" : "已停用"}
          </span>
        </label>
      </div>
      {#if errors.taskbar}<p class="message" role="alert">{errors.taskbar}</p>{/if}
    </section>

    <section>
      <h2>穿透模式文字透明度</h2>
      <p class="desc">穿透模式時筆記文字是否也跟著透明</p>
      <div class="row">
        <label class="toggle">
          <input
            type="checkbox"
            data-testid="transparent-includes-text"
            checked={transparentIncludesText}
            disabled={blocked || pending.has("transparent")}
            on:change={toggleTransparentText}
          />
          <span class="toggle-label">
            {transparentIncludesText ? "文字也透明" : "文字保持清楚可讀"}
          </span>
        </label>
      </div>
      {#if errors.transparent}<p class="message" role="alert">{errors.transparent}</p>{/if}
    </section>

    {/if}
  </div>
  </div>
</div>

<style>
  .settings-layout { display: flex; min-height: 0; flex: 1; }
  .pages { display: flex; flex-direction: column; gap: 4px; padding: 8px; border-right: 1px solid var(--border); }
  .pages [aria-pressed="true"] { color: var(--text-link); background: var(--bg-selected); }
  .settings-window {
    display: flex;
    flex-direction: column;
    height: 100vh;
    background: var(--bg-primary);
  }
  .title { font-size: 12px; font-weight: bold; color: var(--text-primary); pointer-events: none; }
  .close-btn { font-size: 12px; padding: 2px 6px; }
  .content {
    flex: 1;
    overflow-y: auto;
    padding: 20px 24px;
    display: flex;
    flex-direction: column;
    gap: 24px;
  }
  section { display: flex; flex-direction: column; gap: 8px; }
  h2 {
    font-size: 13px;
    color: var(--text-primary);
    border-bottom: 1px solid var(--border);
    padding-bottom: 4px;
  }
  .desc { font-size: 12px; color: var(--text-secondary); }
  .row { display: flex; align-items: center; gap: 8px; }
  .hotkey-capture {
    flex: 1;
    font-size: 13px;
    padding: 6px 10px;
    background: var(--bg-tertiary);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    color: var(--text-primary);
    text-align: left;
    cursor: pointer;
  }
  .hotkey-capture:hover { border-color: var(--accent); }
  .hotkey-capture.capturing {
    border-color: var(--accent);
    color: var(--text-link);
    background: var(--bg-selected);
  }
  .hint { font-size: 11px; color: var(--text-secondary); opacity: 0.7; }
  .toggle { display: flex; align-items: center; gap: 8px; cursor: pointer; }
  .toggle input[type="checkbox"] { width: 16px; height: 16px; cursor: pointer; accent-color: var(--accent); }
  .toggle-label { font-size: 13px; color: var(--text-primary); }
  .message { font-size: 12px; color: var(--accent); }
  .conflict { font-size: 11px; color: #ff9966; }
</style>
