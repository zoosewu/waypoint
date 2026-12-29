# Waypoint

跨平台浮動筆記。一個快捷鍵叫出筆記列表，按應用程式自動切換不同的筆記集合，邊看筆記邊操作其他軟體。

[![Latest release](https://img.shields.io/github/v/release/zoosewu/waypoint)](https://github.com/zoosewu/waypoint/releases/latest)

## 特色

- **全域快捷鍵**（預設 `Ctrl+Shift+Space`）一鍵叫出列表 / 收起全部，連按多次行為一致
- **自動 Context 切換**：切換到任何 app 都會即時跟著切（不只按快捷鍵時）；切到 Waypoint 自家視窗時保留前一個 context
- **Windows 切換回應**：前景事件喚醒偵測，保留輪詢備援；主動開啟筆記或離開穿透模式後，不再延遲搶回焦點
- **滑鼠穿透模式**（預設 `Ctrl+Shift+Q`）讓筆記變半透明且滑鼠/鍵盤穿過去；穿透時 titlebar 與列表自動隱藏，純內容浮空
- **筆記永遠最上層**、獨立透明度滑桿（titlebar 內）
- **筆記內容支援 Markdown 語法**（# Heading、**bold**、`code` 等），所見即所得即時 render
- **右鍵選單**：在筆記內容上按右鍵即可複製、貼上、調字體大小、刪除筆記（不再有 markdown toolbar，鍵盤快捷鍵仍可用）
- **全域筆記 vs 區域筆記**：全域筆記 titlebar 顯示 🌐 圖示；區域筆記只顯示名稱
- **切換更穩定**：全域筆記保留原視窗，區域筆記有限度快取重用，減少切換 app 時重建；自動還原不搶焦點
- **連續切換保護**：合併列表載入與還原，略過過期 context；讀取失敗保留原視窗，收起後取消待完成的還原
- **Context 調整**：重新命名保留原編輯器與相關紀錄；對應到其他 context 時保留原筆記，設定失敗可修正後重試
- **Context 刪除保護**：先儲存目標筆記，設定寫入失敗時保留編輯視窗；成功後清理相關別名與重啟紀錄，過期要求不會重建舊筆記
- **列表輕量載入**：列表只讀取標題摘要，開啟筆記時才載入完整正文，減少大量筆記時的讀取與傳輸
- **切換時儲存**：只等待要隱藏或移出快取的筆記，期間切回原程式會保留原視窗。退出與重新啟動前會等待所有開啟的筆記完成儲存。
- **啟動關窗保護**：剛開啟的筆記會先完成儲存準備，再處理關窗／切換要求；初始化失敗可重試
- **關窗保護**：筆記的關閉按鈕與原生關窗要求（例如 Alt+F4）先儲存；失敗時保留筆記並恢復編輯，各筆記獨立處理
- **顯示設定獨立保存**：字體、透明度、位置與穿透模式互不覆蓋；設定儲存失敗時可重試
- **設定操作保護**：載入失敗可重試，儲存失敗會還原勾選狀態；穿透快捷鍵立即生效，主快捷鍵重啟前先等其他設定寫入完成
- **載入錯誤可重試**：讀取失敗會顯示原因，可修復檔案後重新載入，或安全關閉視窗
- **重新命名與複製保留最新內容**：開啟中的筆記先儲存待存文字；操作失敗會顯示錯誤，重新命名可保留輸入重試
- **視窗大小／位置即時記憶**：拖曳或縮放後自動寫入，下次開回原位
- **Session 還原**：依實際視窗記錄開啟筆記，分開處理永久關閉與快取暫藏；收起不需列表視窗在場
- **開機自動啟動**：設定中可開啟（Linux desktop entry）
- **跨平台**：Windows、macOS、Linux（x86_64 / aarch64，含 Steam Deck — 無 StatusNotifier 環境會自動 fallback 開列表視窗）
- **資料純檔案**：所有筆記與設定存在 `~/waypoint/`

## 安裝

從 [Releases](https://github.com/zoosewu/waypoint/releases/latest) 下載對應平台檔案：

| 平台 | 檔案 |
|---|---|
| Windows x64 | `Waypoint_*_x64-setup.exe` 或 `_x64_en-US.msi` |
| macOS Universal | `Waypoint_*_universal.dmg` |
| Linux x86_64 | `_amd64.AppImage` / `.deb` / `.rpm` / `_x86_64.flatpak` |
| Linux aarch64 | `_aarch64.AppImage` / `.deb` / `.rpm` / `_aarch64.flatpak` |
| Steam Deck (推薦) | `_x86_64.flatpak`（Desktop Mode：`flatpak install --user ./io.github.i321i.waypoint_x86_64.flatpak`） |

## 基本操作

1. 安裝後啟動，按 `Ctrl+Shift+Space` 叫出列表視窗
2. 點 `+` 新增筆記（區域筆記 = 跟著當前 app；全域筆記 = 任何 app 都顯示）
3. 點筆記開啟視窗，輸入 markdown 即時 render
4. 視窗 titlebar 上的滑桿調透明度；按 `Ctrl+Shift+Q` 全部一起切換滑鼠穿透
5. 在筆記內容上**按右鍵**：複製 / 貼上 / 調字體大小 / 刪除此筆記
6. 右鍵列表筆記可重新命名 / 複製到其他 context / 移動 / 刪除
7. `⇊` 收起全部（保留 session，下次再叫出）；`✕` 關閉單一筆記（永久關閉）

詳細說明見列表視窗右上角 `?` 按鈕。

右鍵點擊區域筆記的分類標題，可調整識別方式、對應到其他 context 或重新命名。

## 開發

```bash
cd waypoint
npm install

# 開發模式
npm run tauri dev

# 前端單元測試
npm test

# 渲染測試（Playwright）
npm run build && npm run test:render

# Rust 單元測試
cd src-tauri && cargo test
```

E2E（WebdriverIO + tauri-driver）：

```bash
# Linux（WebKitGTK，可代理 Steam Deck）— 本機 act
export DOCKER_HOST=tcp://host.docker.internal:2375
act -j e2e-linux

# Windows（WebView2）— GitHub runner，push master 自動跑
```

開發規範與 CI 流程詳見 [CLAUDE.md](CLAUDE.md)。

## 更新

啟動一分鐘後會自動檢查新版本，之後每天檢查一次。列表右下角會提示新的主版或次版；設定的「關於」頁可手動檢查所有版本、查看版本說明或關閉自動檢查。自動檢查時也會更新「關於」頁的「作者的其他專案」，離線時顯示上次的資料。Flatpak 請從 Release 頁面取得對應架構的套件。

## 授權

Waypoint 採 [GNU AGPL-3.0-only](LICENSE) 授權。如需以其他條款使用或散布，例如整合至閉源產品，可透過 [GitHub Issues](https://github.com/zoosewu/waypoint/issues) 聯繫作者取得商業授權。
