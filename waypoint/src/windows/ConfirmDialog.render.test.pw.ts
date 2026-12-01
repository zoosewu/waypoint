import { test, expect } from '@playwright/test';

test('ConfirmDialog renders both buttons within 220px viewport', async ({ page }) => {
  await page.setViewportSize({ width: 220, height: 500 });
  await page.addInitScript(() => {
    (window as any).__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: 'list' }, currentWebview: { label: 'list', windowLabel: 'list' } },
      invoke: async (command: string) => {
        if (command === 'list_note_summaries') return [{ id: 'x', contextId: null, title: 'Test note' }];
        if (command === 'load_session') return { openContextNotes: [], openGlobalNotes: [] };
        return null;
      },
      transformCallback: () => 0, unregisterCallback: () => {},
    };
  });
  await page.goto('/#view=list');
  await page.locator('[data-note-id="x"]').click({ button: 'right' });
  await page.getByRole('button', { name: '刪除筆記' }).click();
  const cancel = page.locator('.dialog button.cancel');
  const ok = page.locator('.dialog button.danger');
  await expect(cancel).toBeFocused();
  await expect(ok).toBeVisible();
  const cancelBox = await cancel.boundingBox();
  const okBox = await ok.boundingBox();
  expect(cancelBox!.x + cancelBox!.width).toBeLessThanOrEqual(220);
  expect(okBox!.x + okBox!.width).toBeLessThanOrEqual(220);
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toHaveCount(0);
});
