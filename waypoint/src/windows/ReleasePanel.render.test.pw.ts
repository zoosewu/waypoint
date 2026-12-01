import { expect, test, type Page } from "@playwright/test";

async function open(page: Page, window: "settings" | "list", latest: string) {
  await page.addInitScript(({ label, latest }) => {
    const callbacks = new Map<number, (e: unknown) => void>();
    let next = 0, updateListener = 0;
    const view = { current: "1.2.3", latest, auto_check: true, supported: true, phase: "idle",
      skipped: "", dismissed: false, last_check: 1, progress: null, revision: 0 };
    (globalThis as any).__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label }, currentWebview: { label, windowLabel: label } },
      transformCallback(fn: (e: unknown) => void) { callbacks.set(++next, fn); return next; },
      unregisterCallback() {},
      async invoke(cmd: string, args: any) {
        if (cmd === "plugin:event|listen" && args.event === "waypoint://update") updateListener = args.handler;
        if (cmd === "update_view") return { ...view };
        if (cmd === "update_preference") {
          if (args.action === "skip") view.skipped = latest.split(".").slice(0, 2).join(".");
          if (args.action === "auto") view.auto_check = args.enabled;
          view.revision++;
          callbacks.get(updateListener)?.({ payload: { ...view } });
        }
        if (cmd === "get_app_config") return {};
        if (cmd === "list_note_summaries") return [];
        return null;
      },
    };
  }, { label: window, latest });
  await page.goto("/#view=" + window);
}

test("浮動更新橫幅的按鈕順序與略過行為", async ({ page }) => {
  await open(page, "list", "1.3.0");
  const banner = page.getByRole("region", { name: "版本更新" });
  await expect(banner.getByRole("button")).toHaveText(["版本說明", "略過此版本", "更新", "✕"]);
  await expect(banner.getByRole("button", { name: "更新", exact: true })).toHaveClass(/\bprimary\b/);
  await expect(banner).toHaveCSS("position", "fixed");
  await banner.getByRole("button", { name: "略過此版本" }).click();
  await expect(banner).toHaveCount(0);
});

test("修補版僅在關於頁顯示，專案 API 離線仍可操作", async ({ page }) => {
  await page.route("**/api/v1/projects.json", route => route.abort());
  await open(page, "list", "1.2.4");
  await expect(page.getByRole("region", { name: "版本更新" })).toHaveCount(0);
  const settings = await page.context().newPage();
  await settings.route("**/api/v1/projects.json", route => route.abort());
  await open(settings, "settings", "1.2.4");
  await settings.getByRole("button", { name: "關於", exact: true }).click();
  const about = settings.getByRole("region", { name: "關於" });
  await expect(about).toContainText("有新版本 v1.2.4");
  await expect(about.getByRole("navigation").getByRole("button")).toHaveText(["版本說明", "原始碼", "回報問題", "授權 AGPL-3.0"]);
  await about.getByRole("checkbox").uncheck();
  await expect(about.getByRole("checkbox")).not.toBeChecked();
  await expect(about.getByRole("heading", { name: "作者的其他專案" })).toHaveCount(0);
});
