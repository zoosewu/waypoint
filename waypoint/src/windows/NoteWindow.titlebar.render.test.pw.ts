import { test, expect, type Page } from '@playwright/test';

async function mockNote(page: Page, contextId: string | null, title: string, body = '', fontSize = 14) {
  await page.addInitScript(({ ctx, t, body, fontSize }) => {
    (window as any).__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: 'note-x' }, currentWebview: { label: 'note-x', windowLabel: 'note-x' } },
      invoke: (cmd: string) => {
        if (cmd === 'read_note') return Promise.resolve({
          id: 'x', contextId: ctx, title: t, content: '# ' + t + '\n' + body,
          settings: { fontSize, opacity: 1, hotkey: null, windowBounds: null, passthrough: false },
        });
        if (cmd === 'get_transparent_includes_text') return Promise.resolve(true);
        if (cmd === 'plugin:event|listen') return Promise.resolve(0);
        return Promise.resolve(null);
      },
      transformCallback: () => 0, unregisterCallback: () => {}, convertFileSrc: (s: string) => s,
    };
  }, { ctx: contextId, t: title, body, fontSize });
}

// Set WAYPOINT_PORTFOLIO_SCREENSHOTS=1 to refresh the published demo images.
for (const [lang, title, body] of [
  ['zh-TW', '海岸步道｜踏查筆記', '## 路線摘要\n沿海岸往北走。經過潮池、沙丘與燈塔，最後沿木棧道折返。\n\n## 三個觀察點\n1. **潮池**：退潮後觀察岩縫裡的小生物。\n2. **沙丘**：記錄迎風面與背風面的植被差異。\n3. **燈塔**：比較兩側海灣的浪向。\n\n## 出發前\n- [x] 準備離線地圖\n- [ ] 查詢當日潮汐\n- [ ] 帶上望遠鏡與速寫本'],
  ['en', 'Coastal trail | Field notes', '## Route overview\nFollow the coast north past the tide pools, dunes and lighthouse. Return along the boardwalk.\n\n## Three observation stops\n1. **Tide pools** — Look for small animals in rock crevices at low tide.\n2. **Dunes** — Compare plants on the windward and sheltered slopes.\n3. **Lighthouse** — Compare the wave direction in the two bays.\n\n## Before setting out\n- [x] Pack an offline map\n- [ ] Check the tide times\n- [ ] Bring binoculars and a sketchbook'],
]) {
  test(`作品集浮動筆記 ${lang}`, async ({ page }) => {
    test.skip(process.env.WAYPOINT_PORTFOLIO_SCREENSHOTS !== '1');
    await page.setViewportSize({ width: 1280, height: 800 });
    await mockNote(page, null, title, body, 24);
    await page.goto('/#view=note&noteId=x');
    await expect(page.locator('.tiptap-editor h2')).toHaveCount(3);
    await expect(page.getByRole('alert')).toHaveCount(0);
    await page.evaluate(() => document.fonts.ready);
    await page.screenshot({ path: `../docs/screenshots/01-floating-note.${lang}.png`, caret: 'hide' });
  });
}

test('全域筆記 titlebar 顯示標題 + GlobeIcon', async ({ page }) => {
  await mockNote(page, null, '1122');
  await page.goto('/#view=note&noteId=x');
  await page.waitForLoadState('networkidle');
  const title = page.locator('.note-title');
  await expect(title).toContainText('1122');
  await expect(title.locator('svg[data-globe-icon]')).toBeVisible();
});

test('區域筆記 titlebar 只顯示標題，無 GlobeIcon、無 dash', async ({ page }) => {
  await mockNote(page, 'edge', '我是誰');
  await page.goto('/#view=note&noteId=x&contextId=edge');
  await page.waitForLoadState('networkidle');
  const title = page.locator('.note-title');
  const text = (await title.textContent())?.trim() ?? '';
  expect(text).toBe('我是誰');
  await expect(title.locator('svg[data-globe-icon]')).toHaveCount(0);
});

test('NoteWindow 不再顯示 .statusbar', async ({ page }) => {
  await mockNote(page, null, 'T');
  await page.goto('/#view=note&noteId=x');
  await page.waitForLoadState('networkidle');
  await expect(page.locator('.statusbar')).toHaveCount(0);
});
