# 安全性政策｜Security Policy

## 回報安全性問題

發現安全性問題時，請透過本倉庫的 GitHub 私密通報功能（**Security** 分頁 ▸ **Report a vulnerability**）私下回報，請勿在公開的討論或提交說明中揭露細節。

回報時請盡量提供：

- 受影響的元件與版本（Studio、桌面歌詞、命令列工具、播放器外掛、格式外掛的執行環境）。
- 重現步驟與所需的檔案（請使用自行製作的檔案，勿附上受著作權保護的歌詞或音訊）。
- 可能造成的影響。

確認問題後，修正會納入下一個版本，並記載於 [release/CHANGELOG.md](release/CHANGELOG.md)。回報者若同意，會在變更紀錄中致謝。

## 支援的版本

本專案目前為 Alpha 測試階段，僅最新版本會收到安全性修正。

## 範圍

本專案的程式碼與發行物。第三方元件（Qt、Python、Rust 套件、播放器本身等）的問題，請回報給各自的上游專案。

## English

To report a security issue, use this repository's GitHub private vulnerability reporting (**Security** tab ▸ **Report a vulnerability**). Please do not disclose details publicly.

Include the affected component and version, steps to reproduce (with files you made yourself, not copyrighted lyrics or audio), and the possible impact. Fixes ship in the next release and are listed in [release/CHANGELOG.md](release/CHANGELOG.md); reporters are credited if they wish.

The project is in alpha: only the latest version receives security fixes. Issues in third-party components (Qt, Python, Rust crates, the media players) should be reported to their upstream projects.
