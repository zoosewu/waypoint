# 專案檢視與效能重構紀錄

日期：2026-11-16。檢視涵蓋前端路由、編輯器、列表／筆記生命週期、Rust 儲存與設定、前景偵測、快捷鍵及視窗管理，並檢查建置、測試與 CI 設定。本文件區分已實作與後續項目；不是完整重寫或全平台實機驗證完成的宣告。

## 已實作

| 問題 | 修改 | 驗證方式 |
| --- | --- | --- |
| 列表、說明、設定靜態匯入筆記編輯器 | 每種視窗各自動態載入；無效路由回到列表 | 渲染測試依 build manifest 確認說明視窗未請求編輯器 JS；測試無效路由 |
| 自動儲存與關閉前寫入可能同時執行 | 單一寫入佇列；等待中的內容只保留最新版本，忽略與已儲存內容相同的快照 | Vitest 控制未完成 promise，驗證順序、合併、空內容與失敗後重試；瀏覽器測試確認關閉等到最新內容寫完 |
| 自動儲存失敗無可見提示 | 顯示失敗訊息，後續成功儲存清除提示 | 瀏覽器模擬寫入失敗與恢復 |
| 改標題重新讀取所有筆記正文／設定 | 使用事件攜帶的新標題更新對應 store；忽略其他 context | 瀏覽器測試驗證標題更新後沒有新增 list_notes 呼叫 |
| 應用程式切換連全域筆記也關閉重建 | 全域筆記保持原視窗，不再關閉或重複 show/raise；保留游標與捲動狀態。區域筆記仍依 context session 還原 | 瀏覽器 mock 驗證 A→B 只關 local-a、開 local-b，全域 session id 保留 |
| 重複／過時的 context 事件引發多餘重建 | 同一 context 直接略過，結束等待後重新確認前景，已回到原 context 則不拆視窗 | 測試重複與過時事件不產生開關窗命令 |
| session 載入等到兩份列表讀完才開始 | 列表與 session 同時讀取 | 既有列表及新切換流程渲染測試 |
| Windows 偵測反覆 OpenProcess 未 CloseHandle | 以標準庫 OwnedHandle 管理生命週期，成功與失敗路徑都釋放 | Windows Rust 編譯、單元測試；尚未做長時間 handle 數量量測 |
| 每 200ms 載入並解析 app.json | watcher 內快取設定，比對檔案路徑、修改時間及長度後才重讀；保留最後有效設定直到新檔案可解析 | Rust 測試涵蓋不存在、更新、無效 JSON、恢復與刪檔 |
| 新建筆記標題只存在回傳物件 | 建立時把標題寫入 Markdown，重啟仍保留 | create/read 回歸測試 |
| 列表重新命名直接覆寫正文 | 共用既有暫存檔 rename 寫入流程 | 儲存與重新命名 Rust 測試 |
| 穿透狀態的前端設定快照過時 | 收到事件同步更新 note.settings，避免之後調整字體／透明度寫回舊狀態 | 既有穿透與設定渲染測試；後續仍需設定欄位層級交易 |
| 測試與實作脫節及 Windows 換行問題 | 路由測試呼叫正式 helper；原始碼檢查正規化 CRLF；環境變數測試共用 mutex；修正測試 getter 型別 | Vitest、cargo test、svelte-check |
| 重複／空白處理 | 移除 StarterKit 已提供的重複 Underline 註冊、空事件 listener；清理儲存 timer 及 body class | 實際 editor 底線操作與無重複 extension 警告測試 |

前端建置仍有約 658 kB 的編輯器 chunk（minified，未 gzip），現在只有筆記視窗需要載入。這是載入依賴的改善，不能當作實測的啟動時間、記憶體或 CPU 降幅。

## 後續重構優先順序

使用者已指定：優先讓切換應用程式更順暢、減少閃爍。

1. **區域筆記視窗重用**：目前區域筆記仍關閉重建。將視窗生命週期統一交給 Rust，分開「顯示中」「被 context 暫藏」「使用者永久關閉」。考慮只快取最近 1–2 組 context，避免所有 WebView 常駐造成記憶體增加。需連同 session snapshot、穿透模式、Alt+F4、刪除／移動及重新啟動測試一起改，不能只把 close 換成 hide。
2. **儲存完成確認**：`ListWindow.performContextSwitch` 仍等固定 200ms；`cmd_exit_app_with_flush` 仍等固定 300ms。新佇列確保單一筆記的明確關閉按鈕會等寫入完成，不能保證整個 app 的固定延遲退出。應增加 flush request id、各筆記完成回報與失敗處理，再取代延遲。Alt+F4 也要有可靠的正文儲存流程。
3. **設定與正文的單一寫入權威**：字體、透明度、幾何與 Rust 穿透流程仍可能整份覆寫 settings；目前固定名稱的暫存檔不適合跨來源同時寫。應改成後端欄位更新與每筆記序列化。`app.json`、session、order 也應共用可靠寫入機制。部分讀檔使用 unwrap_or_default 會隱藏讀取錯誤，需避免把錯誤當空正文保存。
4. **列表只傳摘要**：`list_notes` 目前仍讀取並透過 IPC 傳送每篇正文。新增摘要 DTO（id/context/title），開啟筆記才讀正文。先量測數百篇／大型正文的清單時間與 IPC 大小，再決定是否需要索引、快取或虛擬捲動。
5. **背景偵測與診斷**：Linux 每次輪詢重新建立 X11 連線與 atom 查詢；長期可改為重用連線或原生事件。Windows 則可採 WinEventHook。心跳 log 包含視窗標題且反覆開檔，建議提供診斷模式、限流及保留天數。設定快取的外部修改依賴 mtime/長度；刻意保留兩者不變的修改不會立即被偵測。
6. **狀態與錯誤處理**：onMount 內多次 await 註冊 listener，元件提前銷毀可能留下 listener；list-shown、reload 與切換的並發仍需統一協調。context 重新命名／移動需同步 alias、session、開啟中筆記；目前 ContextSection 的 renamed/aliasSet 事件沒有完整父層處理。檔案路徑參數需驗證只能落在資料目錄內。
7. **測試與 CI**：目前部分測試只檢查字串／原始碼，應逐步換成實際行為測試。增加 check、Vitest、Rust、render 的快速 PR 檢查；保留原生跨平台 E2E。仍有 19 項 Svelte HTML／無障礙警告及 Rust 既有警告。

## 待討論的功能／刪減項目

- 優先增加筆記視窗快取及儲存狀態；搜尋、備份、垃圾桶可列下一階段。
- 確認是否仍需要所有語言的自動語法高亮；可改成常用語言或按需載入，但會影響使用體驗，因此本次保留。
- `@tauri-apps/plugin-opener`、前端 `plugin-shell`、獨立 `extension-strike` 未找到直接使用；Rust shell/notification 也需要核對完整功能與打包依賴後決定移除。本次保留依賴與 lockfile。
- `NoteSettings.hotkey` 是舊資料相容欄位，不直接刪除。歷史設計文件也保留作為行為依據。
- 開機自啟動實作目前僅 Linux 支援；若 Windows/macOS 使用者需要，可另外規劃。

## 驗證與範圍限制

- `cargo test --locked --offline`：86 項通過（Windows）。
- `npm test`：30 項通過。
- `npm run check`：0 errors，19 warnings。
- `npm run build`：成功。
- Playwright Chromium：51 項全部通過，涵蓋既有與新增渲染／儲存／切換測試。
- Node.js 24.11.0 以被 gitignore 排除的 `.tools` 可攜環境執行，未修改系統 Node 安裝；依賴按 lockfile 安裝。
- 未執行 Tauri 原生 WebView2 E2E、Linux/macOS/Steam Deck 實機測試或 release matrix。Chromium mock 不代表原生視窗焦點、DPI、穿透、session 及長時間資源行為已被全平台驗證。
- 尚未全面重寫專案，也未宣稱所有效能問題已消除；以上後續項目需分階段驗證。
