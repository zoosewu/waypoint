# E2E (tauri-driver + WebdriverIO)

使用 Tauri 官方 E2E 方案：`tauri-driver` 代理 `msedgedriver`（Windows WebView2）
或 `WebKitWebDriver`（Linux），透過 WebDriver 協議驅動 Tauri binary。

## 本機執行（Windows）

```powershell
cd waypoint
npm install
cargo install tauri-driver --locked
npm run build
cd src-tauri
cargo build --release
cd ..
$env:WAYPOINT_BINARY = "$PWD\src-tauri\target\release\waypoint.exe"
npm run test:e2e
```

## CI

`.github/workflows/e2e-windows.yml` 會安裝 tauri-driver 並跑 smoke。

## 為何不是 Playwright CDP

`--remote-debugging-port` 會破壞 Tauri 的 `http://tauri.localhost` asset scheme，
WebView2 導頁失敗。tauri-driver 走 WebDriver 協議，無此問題。

## Windows 原生關窗回歸測試

`npm run test:native-close` 使用真正的 WebView2 與 Windows `WM_CLOSE`，檢查最後輸入的儲存、正文／設定寫入失敗後保留視窗並重試，以及其他設定、舊欄位和未知欄位仍被保留。不需要 tauri-driver/msedgedriver。請先關閉其他 Waypoint 實例，避免 single-instance 插件把測試交給既有程式。

此測試也檢查全域設定並行更新、唯讀設定檔的快捷鍵回復、舊 session 請求不能重新加入已關閉筆記，以及列表不存在時仍能直接收起所有筆記。故障注入前會先等待啟動時的儲存回報，避免測試準備與自動儲存互撞。

第五個情境會在正文尚待自動儲存時重新命名，再輸入文字後立即複製，確認原筆記與副本保留最新正文及新標題。正文故障情境使用唯讀檔案，設定故障情境使用被阻擋的暫存檔路徑；兩者皆驗證解除故障後可重試。

```powershell
# 在 waypoint 目錄，先建置正式前端與使用內嵌資源的 debug binary
npm run build
cd src-tauri
cargo build --locked --offline --features tauri/custom-protocol --bin waypoint
cd ..
npm run test:native-close
```

可用 `WAYPOINT_BINARY` 指定另一份測試 binary。測試啟動獨立的資料目錄及 WebView2 profile，只向該次啟動的 PID 傳送原生關窗訊息，並在結束時清理自己的程序。資料與 log 留在 repository 的 `.tools/native-close-*`，方便失敗分析。測試會暫時開啟本機 CDP 連接埠，僅供此隔離測試使用。這項測試驗證原生關窗事件，不等同於所有平台的鍵盤 Alt+F4／視窗管理員行為已驗證。
