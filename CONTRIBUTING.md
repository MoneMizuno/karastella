# 參與貢獻｜Contributing

> **目前狀態**：Alpha 測試階段，尚未開放 Issues 與 Pull requests。下列規定適用於開放之後的貢獻，亦可供自行修改時參考。安全性問題可隨時私下回報（見 [SECURITY.md](SECURITY.md)）。

## 授權

除非您另有明確聲明，您為納入本專案而提交的任何貢獻（依 Apache 授權 2.0 版的定義），均依 [MIT 授權](LICENSE-MIT) 或 [Apache 授權 2.0 版](LICENSE-APACHE) 雙重授權釋出，不附加其他條款或條件。

## 內容的規定

- **測試資料只用自行製作的內容**：歌詞、曲名、演唱者、作詞作曲者一律使用合成或虛構的內容，不放入真實歌曲的歌詞或資訊。音訊樣本以程式產生（例如靜音、正弦波）。
- **格式**：本專案只內建標準與公認的歌詞格式。其他格式請以格式外掛（WebAssembly 模組，見 [docs/spec/extension-and-abi.md](docs/spec/extension-and-abi.md)）提供，不納入本專案。
- **既有的時間標籤**：自動功能不得修改既有的時間標籤；自動補完只補缺漏的標籤，且不得造成逆序。
- **介面文字**：繁體中文用正式的技術用語，依 [docs/design/i18n-terms.md](docs/design/i18n-terms.md) 的用語對照。
- **名稱**：散佈修改版時的名稱使用規定，見 [README.md](README.md) 的「名稱使用規定」。

## 開發與檢查

- 建置所需的工具與步驟見 [README.md](README.md) 的「從原始碼建置」與 [docs/process/release.md](docs/process/release.md) §0。
- 提交前請執行 `cargo xtask check`，全部項目通過；變更介面時另執行 `cargo xtask studio-test`。
- 規格與設計文件的索引見 [docs/README.md](docs/README.md)。

## 安全性問題

請勿以公開方式回報，做法見 [SECURITY.md](SECURITY.md)。

## English

**Current status:** the project is in alpha, and issues and pull requests are not open yet. The rules below apply once they are, and are useful if you modify the code for yourself. Security issues can be reported privately at any time (see [SECURITY.md](SECURITY.md)).

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed under the [MIT License](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE), without any additional terms or conditions.

Test data must be made up: no real song lyrics, titles, singers or songwriters, and generated audio only. Only standard and widely used lyrics formats are built in; add other formats as format plug-ins. Automatic features must not change existing time tags. Run `cargo xtask check` before submitting (and `cargo xtask studio-test` for user-interface changes). Report security issues privately as described in [SECURITY.md](SECURITY.md).
