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

第六個情境以損壞的筆記設定啟動，確認列表摘要仍能讀取、編輯器顯示錯誤且不覆寫原檔，修復設定後可重新載入並正常保存／關窗。正常與改名情境也檢查摘要 IPC 只包含 id、contextId、title。

第七個情境開啟區域筆記並輸入待存文字，再以空的前端筆記陣列要求暫藏，確認 Rust 仍依來源 context 找到實際視窗、保存內容與 session；接著驗證部分還原時暫藏不會縮減既有開啟意圖。也測試區域筆記的改名、關閉、關閉失敗及重試不會更動或鎖住全域筆記。正常情境測試過期 context 不建立視窗，收起情境確認延遲的全域還原要求不會重新顯示筆記。

第八個情境在區域筆記仍有待存文字時重新命名 context，確認同一個編輯器仍存在、前後輸入保留、舊 context IPC 轉送至新位置、別名與設定／session／排序／重啟快照同步。也驗證原生穿透及位置保存、唯讀 app.json 造成的回復、以及含中文與 `&` 的名稱可關閉後重新開啟。

第九個情境在 CDP 已連線的筆記視窗重新載入前，安裝文件啟動攔截器，暫停 WebView2 原生訊息通道中的 ready IPC；在原生端要求關窗後才放行，確認視窗會等待、原文保持完整，且放行後可正常保存關閉。這項測試不攔截第一次原生導頁，因為 CDP 可能在初始化後才連上。第八個情境另檢查舊視窗的 instance 識別不能關掉重新建立的新視窗。既有案例改等待 DOM 的 `data-ready`，取代固定 500ms 啟動等待。

```powershell
# 在 waypoint 目錄，先建置正式前端與使用內嵌資源的 debug binary
npm run build
cd src-tauri
cargo build --locked --offline --features tauri/custom-protocol --bin waypoint
cd ..
npm run test:native-close
```

第十個情境會顯示兩個屬於測試程序的 Windows Forms 視窗，依序切換原生焦點。確認前景事件實際觸發 context 更新（log 的 `source=event`），同一視窗改標題仍可由輪詢更新、切回筆記保留原 context、收起後繼續更新狀態但停止通知。開啟筆記使用應用程式的 `cmd_open_note_window`，輔助程序只觀察原生 HWND 的 PID／標題，不再由外部程序強制聚焦筆記。主動重開筆記、離開穿透返回區域筆記後，各切回外部視窗並持續查核三秒，涵蓋舊版累積 2.67 秒的重試時程；遺失焦點時會區分 `LOST_TO_WAYPOINT` 與 `LOST_TO_OTHER`。測試也確認一般模式不輸出詳細標題／心跳紀錄；觀察自家焦點時刻意等待超過兩輪備援輪詢，檢查不會誤切。測試期間請讓它完成焦點操作。

第十一個情境操作真正的設定視窗：app.json 唯讀時勾選狀態回復、穿透快捷鍵註冊回復舊鍵且保留待重試輸入；解除唯讀後重試即生效，筆記也收到原生外觀通知。F23 擷取使用 DOM 鍵盤事件（CDP 鍵碼表不支援 F23），註冊結果透過原生快捷鍵 API 驗證。關閉設定視窗後，再從筆記直接呼叫設定 IPC，確認 Rust 仍發出外觀及工作列更新通知，並保留其他設定與未知欄位。

第十二個情境使用可見及隱藏快取的區域筆記，先改名建立舊名稱，再驗證 app.json 唯讀造成刪除失敗時，編輯器實例、待存文字、設定及重啟紀錄均保留。解除唯讀後暫停目標筆記的儲存回報，檢查刪除尚未完成時會拒絕新增、重複刪除與改名；同時讓另一篇全域筆記儲存失敗，確認不阻擋目標刪除。成功後檢查只有目標視窗關閉、別名／重啟紀錄清理、舊名稱與目前名稱的過期正文／排序／session／開窗要求不會重建舊資料，且可明確建立同名 context。此情境只刪除 `.tools/native-close-*` 中的隔離資料。

預設執行全部十五個情境。`WAYPOINT_NATIVE_CASE=restart-batch` 會載入含有已刪除筆記的啟動快照，驗證其餘的全域與區域筆記都能顯示正文。`switch-saves` 計算各筆記在切換時的儲存回報，並驗證移出快取前若寫入失敗，可在原視窗仍可見時重試。`foreground` 使用兩個原生視窗，在筆記儲存回報暫停時切回原程式。`move` 驗證搬移失敗後的編輯與重試。其他有效值為 `context-delete`、`settings`、`startup-close`、`success`、`content-retry`、`settings-retry`、`session`、`rename-copy`、`load-retry`、`suspend-source`、`context-rename`。

可用 `WAYPOINT_BINARY` 指定另一份測試 binary。測試啟動獨立的資料目錄及 WebView2 profile，只向該次啟動的 PID 傳送原生關窗訊息，並在結束時清理自己的程序。資料與 log 留在 repository 的 `.tools/native-close-*`，方便失敗分析。測試會暫時開啟本機 CDP 連接埠，僅供此隔離測試使用。這項測試驗證原生關窗事件，不等同於所有平台的鍵盤 Alt+F4／視窗管理員行為已驗證。

瀏覽器渲染測試若使用既有 preview server，每次重新建置後都應重啟該 server，再執行 `npm run test:render`。舊 SvelteKit preview 程序會保留前次資源 manifest，可能請求已被新建置移除的檔案並結束程序。

## Windows 快取筆記切換量測

在 PowerShell 設定 `$env:WAYPOINT_NATIVE_CASE='foreground'` 與 `$env:WAYPOINT_SWITCH_BENCHMARK='1'`，再執行 `npm run test:native-close`。此模式單獨跑計時案例。兩個外部視窗依標題分到不同 context，各有一篇區域筆記，另有全域筆記和列表開啟。測試暖身 4 次後交替切換 24 次，確認兩篇筆記都沿用原生視窗及編輯器。

計時從要求 Windows 切換前景開始，到觀測到來源筆記隱藏且目的筆記可見為止。`gapMs` 記錄觀測到來源隱藏與目的可見之間的時間差，`largestPollMs` 是該次切換中最大的取樣間隔，包含首次排程。原始樣本位於這次隔離目錄的 `foreground/switch-timings.json`。Windows 可見旗標無法反映螢幕實際呈現的幀數，數毫秒差異應連同取樣間隔及多次執行的變異解讀。

要檢查桌面實際呈現的顏色，將 `WAYPOINT_SWITCH_BENCHMARK` 設為 `pixel`。測試將兩篇筆記放在同一位置，各自加上不同顏色的標記。每次切換先確認中央像素是來源標記，切換後持續取樣至目的標記出現後 100 ms，請保持測試筆記中央可見。結果存於 `foreground/switch-pixels.json`。其中 `gaps` 計算採到第三種顏色的連續區段，`gapMs` 是這些區段的估計總時間，`reversals` 計算目的標記出現後又變色的次數。取樣間隔內的短暫變化可能漏記。

將 `WAYPOINT_SWITCH_BENCHMARK` 設為 `group` 可以測量每組三篇區域筆記。測試在兩組之間切換，確認六個編輯器都持續重用。`sourceHideSpanMs` 從來源第一篇隱藏算到來源整組隱藏，`destinationShowSpanMs` 從目的第一篇可見算到目的整組可見。`gapMs` 涵蓋從來源第一篇隱藏到切換完成的時間，這段期間仍可能有部分筆記可見。

## Windows 新建筆記視窗量測

在 PowerShell 設定 `$env:WAYPOINT_NATIVE_CASE='note-startup'`，執行 `npm run test:native-close`。案例在已啟動的 Waypoint 中逐篇開啟全新 WebView2 視窗，每篇包含 48 個 Markdown 小節。從送出開窗要求起，分別記錄標題出現在 DOM 與正文可編輯的時間，並驗證 48 個標題皆已解析。每輪暖身兩篇，接著量測八篇，結果寫到隔離目錄的 `note-startup/note-startup.json`。應用程式啟動與螢幕實際繪製時間須另行量測。

## Windows 連續輸入量測

設定 `$env:WAYPOINT_NATIVE_CASE='edit-burst'` 後執行 `npm run test:native-close`。測試在一篇含 96 個 Markdown 小節的筆記連續送出 32 次編輯操作，再要求原生層儲存，並讀回檔案確認最後輸入的文字。暖身一輪後保留六輪。隔離目錄中的 `edit-burst/edit-bursts.json` 記錄輸入階段及包含儲存的耗時與 Markdown 轉換次數。

樣本也會記錄從輸入完成到送出正文寫入、寫入 IPC 來回、收到寫入結果到送出確認，以及從確認到整體要求完成的時間。`geometryQueries` 是期間向原生層查詢位置、尺寸及 DPI 的次數。若要定位磁碟等待，可使用 debug build 並設定 `$env:WAYPOINT_PROFILE_CONTENT_WRITES='1'`。該次隔離目錄的 `native.log` 會記錄正文大小，以及準備暫存檔、同步寫入和關閉／重新命名的微秒數。

## 前景偵測診斷

啟動 Waypoint 前設定 `WAYPOINT_FOREGROUND_DIAGNOSTICS=1`，可啟用程序變更與每 30 秒的詳細心跳；其中包含視窗標題。關閉 Waypoint 並移除此環境變數後重新啟動即可恢復一般模式。一般模式只保留 context 變更紀錄，偵測不可用的同類連續訊息每分鐘最多一次；使用標題識別時，context 名稱仍可能來自視窗標題。這個開關只控制背景偵測的詳細紀錄。

使用 `WAYPOINT_SWITCH_BENCHMARK=soak` 可在同一個 Windows 程序內測試兩組各三篇筆記。暖身四次後交替切換 500 次，每 50 次記錄 Waypoint 主程序的控制代碼數、私有記憶體位元組數，以及測試連線觀察到的 WebView 頁數。原始資料寫入隔離目錄的 `foreground/switch-resources.json`。測試會檢查頁數是否穩定，並確認六個編輯器都沿用原實例。記憶體數值不含 WebView2 子程序。

在 `pixel` 模式設定 `WAYPOINT_PIXEL_POSITION` 可指定兩個筆記視窗左上角的實體螢幕座標，例如 `-1150,690`。測試會在移動後及切換完成時核對座標，並輸出兩個 WebView 最後的縮放比例。`firstDestinationMs` 從測試程式開始要求切換焦點，計時至首次採到目的筆記的標記顏色。`largestPollMs` 包含發出焦點要求到第一次取樣的間隔。把這兩個欄位與 `gapMs` 一起看，可以區分等待目的筆記出現的時間與實際採到其他顏色的時間。

設定 `WAYPOINT_NATIVE_CASE=reopen-position` 和 `WAYPOINT_PIXEL_POSITION=x,y`，可在指定位置關閉並重建同一篇筆記三次，核對內容區大小、縮放比例及左上角位置。
