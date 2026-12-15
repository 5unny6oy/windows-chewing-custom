# Windows Chewing Custom · 新酷音 D2

[下載最新版](https://github.com/5unny6oy/windows-chewing-custom/releases/latest) · [所有版本](https://github.com/5unny6oy/windows-chewing-custom/releases) · [建置說明](BUILD.md)

D2 是 Windows 新酷音的獨立客製版本，讓使用者控制進入文字欄位、離開欄位及按下 Ctrl＋Space 時的輸入模式。

## 原始碼位置

| 目錄 | 用途 |
| --- | --- |
| [d2-764](d2-764) | D2 輸入法核心、焦點與快捷鍵處理、安裝程式 |
| [windows-chewing-preferences](windows-chewing-preferences) | D2 設定介面 |

根目錄的 Cargo 工作區及原有 GitHub Actions 供舊版基準對照使用。要重建 D2，請依照 [BUILD.md](BUILD.md) 使用上表的兩個目錄。各版發布標籤提供對應版本的原始碼。

## D2 26.12.764.1

以 [Windows Chewing TSF v26.12.764](https://github.com/chewing/windows-chewing-tsf/releases/tag/v26.12.764) 為基礎的社群自訂測試版，適用於 Intel／AMD x64 Windows，包含 64 位元及 32 位元輸入法元件。授權採 GPL-3.0-or-later。

## 安裝

下載 **Chewing-D2-26.12.764.1-x64.msi**。這是單一安裝檔，不需額外安裝 A5，也不修改 Windows 共用快捷鍵。使用與原版相同的安裝識別碼，會取代相容的既有版本。請先備份使用者詞庫與設定，儲存工作並關閉使用中的程式。安裝後完整重啟 Chrome 等應用程式。

**自訂 MSI 和 D2 輸入法 DLL 未簽章。** Windows SmartScreen 可能顯示警告。可使用 PowerShell 的 `Get-FileHash .\Chewing-D2-26.12.764.1-x64.msi -Algorithm SHA256` 比對 SHA256SUMS.txt。檔案雜湊可核對下載內容，無法驗證發行者身分。

## 功能與更新

- 從 D2 26.7.5.0 移植「預設不啟動」、「離開輸入框自動關閉」、「僅輸入框啟動」，三項均可獨立設定。
- 在可輸入位置使用 Ctrl＋Space 切換。保留 Chrome 遠端桌面使用的非編輯區快捷鍵放行邏輯。請在操作鍵盤的本機安裝，並在遠端桌面開啟全螢幕與「傳送系統按鍵」。
- 中文模式可用 Ctrl＋字母或標點輸入快捷符號。Ctrl＋Shift 可獨立啟用，Ctrl＋單引號輸出半形雙引號。未設定的字母組合交回應用程式。保留 Ctrl＋數字加詞及向下鍵選字。
- 支援新版 v4 詞庫。如果較新的舊格式詞庫完整涵蓋既有 v4 詞條，且符合備份條件，首次啟用會保留 user_dict.csv.before-D2-764 再補齊。若兩邊各有獨有內容，保留既有 v4，請自行檢查缺少的詞條。

## 測試範圍與限制

- x64、x86 各通過相同的 42 項測試，另已核對 MSI 內 14 個檔案以及兩個 DLL 的 COM 建立、TSF 啟用與停用。
- 本版尚未完成實際安裝升級及 Chrome 遠端實體按鍵驗收。**PUBG 大廳中文輸入仍未解決。**
- 本測試版預設寫入本機焦點、視窗類別、快捷鍵狀態等診斷資料，位置為 `%LOCALAPPDATA%\ChewingTextService\FocusDiagnostics`。分享日誌前請先審閱內容。
- 客製程式碼和建置說明收錄於[版本標籤](https://github.com/5unny6oy/windows-chewing-custom/tree/d2-26.12.764.1)與 Chewing-D2-26.12.764.1-source.zip。上游簽章及贊助不適用於此自訂版。

## Code signing policy

This fork has NOT been approved for SignPath Foundation signing and currently has no signed fork release. The upstream project's signing sponsorship and credentials do not apply to this fork. We intend to apply independently.

- Source maintenance and signing approval: [5unny6oy](https://github.com/5unny6oy).
- Changes must be reviewed before release. Signing, if granted, will use source-built GitHub CI artifacts and manual release approval.
- Both architectures of the TIP DLL inside the installer must be signed before the enclosing MSI.
- No release will claim PUBG compatibility until actual lobby composition and mode switching are tested.

## Privacy

Local user dictionaries, input history, ETW traces, personal screenshots, account credentials and signing keys must not be committed to this repository. Upstream components include update and component-download facilities. Their behavior and defaults must be reviewed before custom releases are published.
