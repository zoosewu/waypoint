// The native foreground suite exercises OS focus changes. This smoke test sends
// a notification without changing the active context and checks the list window.
import assert from "node:assert/strict";

describe("前景情境通知", () => {
  it("收到通知後，列表原生視窗與標題仍然可見", async () => {
    const heading = await $(".app-name");
    await heading.waitForDisplayed({ timeout: 20_000 });
    assert.equal(await heading.getText(), "WAYPOINT");

    const result = await browser.executeAsync(done => {
      const { invoke } = window.__TAURI_INTERNALS__;
      (async () => {
        const active = await invoke("get_active_context");
        await invoke("plugin:event|emit", {
          event: "waypoint://active-context-changed",
          payload: active,
        });
        return invoke("plugin:window|is_visible", { label: "list" });
      })().then(visible => done({ visible }), error => done({ error: String(error) }));
    });

    assert.ok(!result.error, result.error);
    assert.equal(result.visible, true, "列表原生視窗應仍可見");
    assert.ok(await heading.isDisplayed(), "列表標題應仍可見");
  });
});
