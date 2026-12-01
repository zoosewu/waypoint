import { test, expect, type Page } from "@playwright/test";

async function mockSettings(page: Page, options: { hold?: string[]; fail?: string[] } = {}) {
  await page.addInitScript(options => {
    const state = (window as any).__settings = {
      cfg: { hotkey: "Ctrl+Shift+Space", passthroughHotkey: "Ctrl+Shift+Q", passthroughHotkeyRegistered: false, showInTaskbar: true, transparentIncludesText: true },
      calls: [] as { cmd: string; args: any }[],
      hold: options.hold ?? [], fail: options.fail ?? [],
      waiting: [] as { cmd: string; finish: (failed: boolean) => void }[],
      confirmations: 0,
      release(cmd: string, failed = false) {
        const index = this.waiting.findIndex((item: { cmd: string }) => item.cmd === cmd);
        if (index < 0) throw new Error(`No pending ${cmd}`);
        this.waiting.splice(index, 1)[0].finish(failed);
      },
    };
    window.confirm = () => { state.confirmations++; return true; };
    (window as any).__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: "settings" }, currentWebview: { label: "settings", windowLabel: "settings" } },
      transformCallback: () => 0, unregisterCallback: () => {}, convertFileSrc: (s: string) => s,
      invoke(cmd: string, args: any) {
        state.calls.push({ cmd, args });
        const snapshot = { ...state.cfg };
        return new Promise((resolve, reject) => {
          const finish = (failed = false) => {
            const failedIndex = state.fail.indexOf(cmd);
            if (failed || failedIndex >= 0) {
              if (failedIndex >= 0) state.fail.splice(failedIndex, 1);
              reject(new Error("simulated failure")); return;
            }
            if (cmd === "get_app_config") return resolve(snapshot);
            if (cmd === "is_autostart_supported") return resolve(true);
            if (cmd === "get_autostart") return resolve(false);
            if (cmd === "set_hotkey") state.cfg.hotkey = args.hotkey;
            if (cmd === "cmd_set_passthrough_hotkey") state.cfg.passthroughHotkey = args.hotkey;
            if (cmd === "cmd_set_show_in_taskbar") state.cfg.showInTaskbar = args.show;
            if (cmd === "set_transparent_includes_text") state.cfg.transparentIncludesText = args.value;
            resolve(null);
          };
          if (state.hold.includes(cmd)) state.waiting.push({ cmd, finish });
          else finish();
        });
      },
    };
  }, options);
  await page.goto("/#view=settings");
}

const section = (page: Page, title: string) => page.locator("section").filter({ has: page.getByRole("heading", { name: title, exact: true }) });
const calls = (page: Page, cmd: string) => page.evaluate(cmd => (window as any).__settings.calls.filter((item: any) => item.cmd === cmd), cmd);
const release = (page: Page, cmd: string, failed = false) => page.evaluate(({ cmd, failed }) => (window as any).__settings.release(cmd, failed), { cmd, failed });

test("loading locks config controls; optional autostart failure does not block settings and can retry", async ({ page }) => {
  await mockSettings(page, { hold: ["get_app_config"], fail: ["get_autostart"] });
  const main = section(page, "全域快捷鍵");
  await expect(main.locator(".hotkey-capture")).toBeDisabled();
  await expect(section(page, "工作列圖示").getByRole("checkbox")).toBeDisabled();
  await expect(page.getByRole("alert")).toContainText("無法載入開機啟動設定");
  await release(page, "get_app_config");
  await expect(main.locator(".hotkey-capture")).toHaveText("Ctrl+Shift+Space");
  await expect(main.locator(".hotkey-capture")).toBeEnabled();
  await page.getByRole("button", { name: "重試開機啟動設定" }).click();
  await expect(section(page, "開機自動啟動").getByRole("checkbox")).toBeEnabled();
  await expect(page.getByRole("alert")).toHaveCount(0);
});

test("config read failure stays disabled and retries without an unhandled rejection", async ({ page }) => {
  const errors: string[] = []; page.on("pageerror", error => errors.push(error.message));
  await mockSettings(page, { fail: ["get_app_config"] });
  await expect(page.getByRole("alert")).toContainText("無法載入設定");
  await expect(section(page, "工作列圖示").getByRole("checkbox")).toBeDisabled();
  await page.getByRole("button", { name: "重新載入設定" }).click();
  await expect(section(page, "工作列圖示").getByRole("checkbox")).toBeEnabled();
  expect(await calls(page, "get_app_config")).toHaveLength(2);
  expect(errors).toEqual([]);
});

test("pending toggles deduplicate per field, other fields stay usable, failure rolls back and retries", async ({ page }) => {
  await mockSettings(page, { hold: ["cmd_set_show_in_taskbar"] });
  const taskbar = section(page, "工作列圖示");
  const toggle = taskbar.getByRole("checkbox");
  await toggle.uncheck();
  await expect(toggle).toBeDisabled();
  await toggle.dispatchEvent("change");
  await section(page, "穿透模式文字透明度").getByRole("checkbox").uncheck();
  expect(await calls(page, "cmd_set_show_in_taskbar")).toHaveLength(1);
  expect(await calls(page, "set_transparent_includes_text")).toHaveLength(1);
  await release(page, "cmd_set_show_in_taskbar", true);
  await expect(toggle).toBeChecked();
  await expect(taskbar.getByRole("alert")).toContainText("設定失敗");
  await toggle.uncheck(); await release(page, "cmd_set_show_in_taskbar");
  await expect(toggle).toBeEnabled(); await expect(toggle).not.toBeChecked();
  await expect(taskbar.getByRole("alert")).toHaveCount(0);
  expect(await calls(page, "plugin:event|emit")).toHaveLength(0);
});

test("transparent and autostart toggles restore confirmed values on failure", async ({ page }) => {
  await mockSettings(page, { fail: ["set_transparent_includes_text", "set_autostart"] });
  const transparent = section(page, "穿透模式文字透明度"), autostart = section(page, "開機自動啟動");
  await transparent.getByRole("checkbox").click();
  await expect(transparent.getByRole("checkbox")).toBeChecked();
  await expect(transparent.getByRole("alert")).toBeVisible();
  await autostart.getByRole("checkbox").click();
  await expect(autostart.getByRole("checkbox")).not.toBeChecked();
  await expect(autostart.getByRole("alert")).toBeVisible();
  await transparent.getByRole("checkbox").uncheck();
  await expect(transparent.getByRole("alert")).toHaveCount(0);
  await expect(autostart.getByRole("alert")).toBeVisible();
});

test("shortcut capture is exclusive; successful passthrough save clears registration warning immediately", async ({ page }) => {
  await mockSettings(page, { hold: ["cmd_set_passthrough_hotkey"] });
  const main = section(page, "全域快捷鍵"), passthrough = section(page, "穿透模式快捷鍵");
  await main.locator(".hotkey-capture").click();
  await passthrough.locator(".hotkey-capture").click();
  await expect(main.locator(".hotkey-capture")).toHaveText("Ctrl+Shift+Space");
  await passthrough.locator(".hotkey-capture").press("Control+Alt+Q");
  await passthrough.getByRole("button", { name: "套用", exact: true }).click();
  await expect(passthrough.locator(".hotkey-capture")).toBeDisabled();
  await expect(main.locator(".hotkey-capture")).toBeEnabled();
  await release(page, "cmd_set_passthrough_hotkey");
  await expect(passthrough.getByRole("status")).toContainText("立即生效");
  await expect(passthrough.getByText("目前的穿透快捷鍵註冊失敗", { exact: false })).toHaveCount(0);
  expect((await calls(page, "cmd_set_passthrough_hotkey"))[0].args.hotkey).toBe("Ctrl+Alt+Q");
  expect(await calls(page, "cmd_restart_app")).toHaveLength(0);
});

test("main shortcut failure retains captured input and retries; restart waits for other writes and reports its own failure", async ({ page }) => {
  await mockSettings(page, { hold: ["set_hotkey", "cmd_set_show_in_taskbar", "get_autostart"], fail: ["cmd_restart_app"] });
  const main = section(page, "全域快捷鍵");
  await main.locator(".hotkey-capture").click(); await main.locator(".hotkey-capture").press("Control+Alt+N");
  await main.getByRole("button", { name: "套用", exact: true }).click();
  await release(page, "set_hotkey", true);
  await expect(main.getByRole("alert")).toContainText("儲存失敗");
  await expect(main.locator(".hotkey-capture")).toHaveText("Ctrl+Alt+N");
  expect(await page.evaluate(() => (window as any).__settings.confirmations)).toBe(0);
  await section(page, "工作列圖示").getByRole("checkbox").uncheck();
  await main.getByRole("button", { name: "套用", exact: true }).click();
  await release(page, "set_hotkey");
  await expect(main.getByText("正在等待設定完成並重新啟動…")).toBeVisible();
  expect(await calls(page, "cmd_restart_app")).toHaveLength(0);
  await release(page, "cmd_set_show_in_taskbar");
  await expect(main.getByRole("alert")).toContainText("設定已儲存，但重新啟動失敗");
  expect(await calls(page, "cmd_restart_app")).toHaveLength(1);
  await expect(main.getByRole("button", { name: "套用", exact: true })).toBeDisabled();
  await main.getByRole("button", { name: "重新啟動", exact: true }).click();
  await expect(main.getByRole("alert")).toHaveCount(0);
  expect(await calls(page, "cmd_restart_app")).toHaveLength(2);
  expect(await calls(page, "set_hotkey")).toHaveLength(2);
});
