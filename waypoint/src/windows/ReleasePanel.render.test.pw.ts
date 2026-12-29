import { expect, test, type Page } from "@playwright/test";

type Catalogue = { cached?: unknown; fresh?: unknown };

async function open(page: Page, window: "settings" | "list", latest: string, catalogue: Catalogue = {}) {
  await page.addInitScript(({ label, latest, catalogue }) => {
    const callbacks = new Map<number, (e: unknown) => void>();
    let next = 0, updateListener = 0;
    const view = { current: "1.2.3", latest, auto_check: true, supported: true, phase: "idle",
      skipped: "", dismissed: false, last_check: 1, progress: null, revision: 0 };
    (globalThis as any).__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label }, currentWebview: { label, windowLabel: label } },
      transformCallback(fn: (e: unknown) => void) { callbacks.set(++next, fn); return next; },
      unregisterCallback() {},
      async invoke(cmd: string, args: any) {
        if (cmd === "plugin:shell|open") (window as any).__openedUrl = args.path;
        if (cmd === "plugin:event|listen" && args.event === "waypoint://update") updateListener = args.handler;
        if (cmd === "cached_projects") return catalogue.cached ?? null;
        if (cmd === "refresh_projects") {
          await new Promise(done => (globalThis as any).__finishRefresh = done);
          return catalogue.fresh ?? catalogue.cached ?? null;
        }
        if (cmd === "project_thumbnail") {
          ((globalThis as any).__thumbnails ??= []).push(args.url);
          await new Promise(done => (globalThis as any).__finishThumbnail = done);
          const canvas = new OffscreenCanvas(320, 200);
          canvas.getContext("2d")!.fillRect(0, 0, 320, 200);
          return (await canvas.convertToBlob({ type: "image/jpeg" })).arrayBuffer();
        }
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
  }, { label: window, latest, catalogue });
  await page.goto("/#view=" + window);
}

test("浮動更新橫幅的按鈕順序與略過行為", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 480 });
  await open(page, "list", "1.3.0");
  const banner = page.getByRole("region", { name: "版本更新" });
  await expect(banner.getByRole("button")).toHaveText(["版本說明", "略過此版本", "更新", "✕"]);
  await expect(banner.getByRole("button", { name: "更新", exact: true })).toHaveClass(/\bprimary\b/);
  await expect(banner).toHaveCSS("position", "fixed");
  const content = page.locator(".list-body");
  const before = await content.boundingBox();
  const box = (await banner.boundingBox())!;
  expect(box.x + box.width).toBe(304);
  expect(box.y + box.height).toBe(464);
  expect(box.x).toBeGreaterThanOrEqual(16);
  await banner.getByRole("button", { name: "略過此版本" }).click();
  await expect(banner).toHaveCount(0);
  expect(await content.boundingBox()).toEqual(before);
});

test("作品集依 API 順序顯示、換行並開啟對應連結", async ({ page }) => {
  const tagline = "示範介紹會隨著卡片寬度自然換行。".repeat(12);
  const card = { id: "demo", name: "Demo", tagline: { "zh-TW": tagline },
    platforms: ["windows", "macos", "linux", "unknown", "browser", "vscode", "docker"],
    screenshots: [{ src: { "zh-TW": "https://example.com/original.png" } }], thumbnail: null, links: { repo: "https://github.com/example/demo" } };
  await page.setViewportSize({ width: 360, height: 600 });
  await open(page, "settings", "1.2.4", { cached: { projects: [
    { ...card, id: "waypoint" }, card, { ...card, id: "second", name: "Second", platforms: [] },
  ] } });
  await page.getByRole("button", { name: "關於", exact: true }).click();
  const cards = page.locator(".project");
  await expect(cards.locator("strong")).toHaveText(["Demo", "Second"]);
  await expect(cards.first()).toContainText("Windows · macOS · Linux · 瀏覽器 · VS Code · Docker");
  const intro = cards.first().locator("small").first();
  await expect(intro).toHaveText(tagline);
  expect(await intro.evaluate(el => {
    const range = document.createRange();
    range.selectNodeContents(el);
    return range.getClientRects().length > 1 && el.scrollWidth <= el.clientWidth && el.scrollHeight <= el.clientHeight;
  })).toBe(true);
  await expect(cards.locator("img, .cover")).toHaveCount(0);
  await cards.first().click();
  expect(await page.evaluate(() => (window as any).__openedUrl)).toBe(card.links.repo);
  await page.getByRole("button", { name: "查看全部" }).click();
  expect(await page.evaluate(() => (window as any).__openedUrl)).toBe("https://zoosewu.github.io/apex-code/");
});

test("修補版僅在關於頁顯示，沒有快取且離線時隱藏作品集", async ({ page }) => {
  await open(page, "list", "1.2.4");
  await expect(page.getByRole("region", { name: "版本更新" })).toHaveCount(0);
  const settings = await page.context().newPage();
  await open(settings, "settings", "1.2.4");
  await settings.getByRole("button", { name: "關於", exact: true }).click();
  const about = settings.getByRole("region", { name: "關於" });
  await settings.waitForFunction(() => (globalThis as any).__finishRefresh);
  await settings.evaluate(() => (globalThis as any).__finishRefresh());
  await expect(about).toContainText("有新版本 v1.2.4");
  await expect(about.getByRole("navigation").getByRole("button")).toHaveText(["版本說明", "原始碼", "回報問題", "授權 AGPL-3.0"]);
  await about.getByRole("checkbox").uncheck();
  await expect(about.getByRole("checkbox")).not.toBeChecked();
  await expect(about.getByRole("heading", { name: "作者的其他專案" })).toHaveCount(0);
});

test("先顯示過期快取，背景更新後換上，小圖載入不移動版面", async ({ page }) => {
  const project = (name: string, version: number) => ({ id: "demo", name, tagline: { "zh-TW": "介紹" },
    platforms: ["windows"], links: { repo: "https://github.com/example/demo" },
    thumbnail: { src: { "zh-TW": `https://example.com/zh.jpg?v=${version}`, en: "https://example.com/en.jpg" } } });
  await open(page, "settings", "1.2.4", { cached: { projects: [project("Old", 1)] }, fresh: { projects: [project("New", 1)] } });
  await page.getByRole("button", { name: "關於", exact: true }).click();
  const card = page.locator(".project");
  await expect(card.locator("strong")).toHaveText("Old");
  await expect(card.locator("img")).toHaveCount(0);
  const before = await card.boundingBox();
  const cover = (await card.locator(".cover").boundingBox())!;
  expect(cover.width / cover.height).toBeCloseTo(1.6);
  await page.evaluate(() => (globalThis as any).__finishThumbnail());
  await expect.poll(() => card.locator("img").evaluateAll(images => images.map(i => (i as HTMLImageElement).naturalWidth))).toEqual([320]);
  expect(await card.boundingBox()).toEqual(before);
  await page.evaluate(() => (globalThis as any).__finishRefresh());
  await expect(card.locator("strong")).toHaveText("New");
  await expect(card.locator("img")).toHaveCount(1);
  expect(await page.evaluate(() => (globalThis as any).__thumbnails)).toEqual(["https://example.com/zh.jpg?v=1"]);
});
