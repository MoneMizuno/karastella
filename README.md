# Karastella｜歌籟史黛菈

Karastella 是逐字（動態）歌詞的編輯與顯示軟體，包含編輯器、桌面歌詞與格式轉換工具。

Karastella is a word-by-word (karaoke-style) lyrics editor, desktop lyrics display and format converter. [English summary](#english)

> **下載與介紹**：<https://karastella.github.io/karastella/>
>
> **開發狀態**：Alpha 測試階段。目前提供 Windows 版與 Android 版；macOS 與 Linux 版開發中。現階段尚未開放 Issues 與 Pull requests；安全性問題請依 [SECURITY.md](SECURITY.md) 私下回報。

## 組成

| 元件 | 說明 |
|---|---|
| **Karastella Studio**（歌籟史黛菈・詞光工坊） | 逐字歌詞編輯器。可依音訊播放逐字打點，並提供切分與修改文字、讀音（ルビ）、翻譯與多軌、各格式匯出等功能。 |
| **Karastella Lyrics**（歌籟史黛菈・聚光燈） | 桌面歌詞。與 foobar2000、AIMP、Winamp、VLC 的播放同步，以透明 KTV 樣式或視窗樣式顯示逐字歌詞。 |
| **Karastella（Android）** | 手機、平板與電視用的應用程式，包含播放器、浮動歌詞、打點與歌詞編輯器。 |
| **`karastella` 命令列工具** | 歌詞檔的格式偵測、轉換、批次轉換與驗證。 |

## 支援的格式

| 格式 | 說明 |
|---|---|
| LRC | 逐字 A2 格式（預設輸出）、タイムタグ仕様書 `[mm:ss:zz]`、毫秒格式、Simple LRC；讀音以 `@Ruby` 標籤記載 |
| SRT、WebVTT、ASS | 字幕格式（ASS 支援 `\k` 逐字標記） |

其他格式可透過格式外掛擴充。格式外掛為 WebAssembly 模組，不具備任何系統權限。

## 系統需求

- Windows 版：Windows 11（64 位元）。Windows 10 不在驗證範圍。桌面歌詞需搭配支援的播放器：foobar2000、AIMP、Winamp 或 VLC。
- Android 版：Android 11 以上的手機、平板與電視（ARM 64 位元或 32 位元）。

## 從原始碼建置

請先安裝 [Git](https://git-scm.com/)，再以 `git clone` 取得原始碼；下載的 zip 可以建置，但無法執行完整檢查。建置所需的工具、字型與辭典放在工作目錄的 `.toolchain/`，不納入版本控制。

**Windows**：在 PowerShell（或 Windows 終端機，不要用 PowerShell ISE）中，於原始碼的資料夾依序執行。檔案取自各專案的官方網站（約 1 GB）；工具、字型與辭典逐一核對 SHA-256，Rust 與 Python 的套件則由 rustup、cargo 與 pip 依固定的版本取得。僅寫入工作目錄，不變更系統設定。

```powershell
Set-ExecutionPolicy -Scope Process Bypass -Force   # 允許這個視窗執行指令碼，關閉視窗後失效
.\tools\bootstrap.ps1
. .\tools\env.ps1
cargo xtask studio
```

完成後執行 `studio.cmd` 開啟 Studio，執行 `lyrics.cmd` 開啟桌面歌詞。

- 原始碼必須放在不含空格與中文、且較短的路徑，例如 `C:\src\karastella`：編譯工具不支援空格與非英文字元；Windows 未開啟長路徑支援時，路徑過長會使工具無法解開。`bootstrap.ps1` 會先檢查。
- 執行完整檢查（`cargo xtask check`）或建置範例外掛（`cargo xtask examples`）前，請執行 `.\tools\bootstrap.ps1 -For check`。
- `cargo xtask studio` 只建置 Studio 與桌面歌詞，**不含播放器外掛**；沒有外掛時，桌面歌詞無法得知播放器播放的歌曲。外掛以 `cargo xtask adapters` 另外建置，需要的工具與可攜版相同（下一項）；可攜版已包含外掛。
- 建置可攜版前，請執行 `.\tools\bootstrap.ps1 -For release`，並依其列出的說明另行取得播放器的 SDK 與 Visual Studio Build Tools 2022（MSVC v143）。
- 需經由代理伺服器連線時，請同時設定 Windows 的代理伺服器與環境變數 `HTTPS_PROXY`。
- 執行過 `bootstrap.ps1` 之後，`.toolchain\python\python.exe -I -B -X utf8 tools\fetch_sources.py --list` 可列出尚缺的項目、官方網址與大小（不連網）。各項的版本、授權與網址列於 `tools/sources.json`。

**Linux 與 macOS**：請依 [docs/process/release.md](docs/process/release.md) §0 準備。Linux 以 Ubuntu 24.04 驗證；macOS 尚未驗證。

```bash
source tools/env.sh                # PowerShell：. .\tools\env.ps1
cargo xtask check                  # 格式、靜態檢查、測試與各項發行條件
cargo xtask examples               # 只建置範例外掛（直接執行 cargo test 之前；讀音推測的測試另需 cargo xtask dict）
cargo xtask studio                 # 建置開發用的 Studio（執行 studio.cmd）
cargo xtask lyrics                 # 建置開發用的桌面歌詞（執行 lyrics.cmd）
cargo xtask release --portable     # 建置完整的可攜版（僅 Windows），輸出至 target/karastella-release/
```

- **缺少任何來源檔或工具時，上列指令會停止並說明缺少的項目，不會建置出功能不完整的程式。** 確定不需要字型與辭典時，`studio` 與 `lyrics` 可加上 `--without-extras`。
- `studio.cmd` 與 `lyrics.cmd` 僅適用於 Windows。Linux 與 macOS 請以 `.toolchain/python/bin/python3 -I -B -X utf8 apps/run_studio.py`（桌面歌詞為 `apps/run_lyrics.py`）執行。
- 所需的磁碟空間（含工具）：`studio` 約 8 GB，可攜版約 15 GB；完整檢查會編譯全部測試，所需更多。
- 編譯 Rust 版介面約需 16 GB 記憶體。記憶體不足時，請以環境變數 `CARGO_BUILD_JOBS` 降低同時編譯的數量。

Android 版在 Linux 上建置，步驟見 [crates/karastella-ui-slint/android/README.md](crates/karastella-ui-slint/android/README.md)。

自行建置的程式為「非官方建置」，功能與官方版本相同，名稱顯示為「Lyric Studio」與「Desktop Lyrics」，並標示「非官方建置」。僅本專案發行流程所建置的版本顯示正式名稱 Karastella。詳細規定請參閱 [docs/design/branding.md](docs/design/branding.md) §2。

## 文件

- [docs/manual/README.md](docs/manual/README.md)：使用手冊（繁體中文、英文、日文）。
- [docs/README.md](docs/README.md)：文件索引（規格與設計圖）。
- [release/CHANGELOG.md](release/CHANGELOG.md)：各版本的變更紀錄。
- [CONTRIBUTING.md](CONTRIBUTING.md)：參與貢獻的授權與規定。
- [SECURITY.md](SECURITY.md)：安全性問題的回報方式。

## 授權

本專案的程式碼依 [MIT 授權](LICENSE-MIT) 或 [Apache 授權 2.0 版](LICENSE-APACHE) 發布，使用者可擇一適用。下列部分另有授權條款：

- `examples/` 的範例外掛：MIT-0（`examples/LICENSE-MIT-0`）。
- `crates/karastella-stretch/vendor/` 的 Signalsmith Stretch 與 Signalsmith Linear：MIT（各目錄附有授權檔）。
- `crates/karastella-core` 中由 Unicode 字元資料庫產生的表格：Unicode License v3（`crates/karastella-core/UNICODE-LICENSE`）。
- 音訊解碼使用的 Symphonia：MPL-2.0（未修改其原始碼）。
- 發行版隨附的字型：SIL Open Font License 1.1。讀音推測的辭典：IPADIC（NAIST-2003）與 JmdictFurigana（CC BY-SA 4.0）。這些檔案不在本倉庫中，由建置流程取得。
- Rust 版介面（`crates/karastella-ui-slint`，Android 版亦使用）所用的 Slint，依 Slint 免版稅授權 2.0 使用。該授權須於程式中署名，且不適用於嵌入式系統；Slint 另提供 GPLv3 與商業授權。自行建置或再散佈這部分時，請確認 Slint 的授權條款。

第三方元件的授權條款收錄於發行版的 `licenses\` 資料夾，彙總於其中的 `THIRD-PARTY-NOTICES.txt`。Qt 與 Qt for Python 依 LGPLv3 使用，並以資料夾形式發佈，使用者可自行替換這些程式庫。

<a href="https://slint.dev"><picture><source media="(prefers-color-scheme: dark)" srcset="assets/slint/MadeWithSlint-logo-dark.svg"><img src="assets/slint/MadeWithSlint-logo-light.svg" alt="#MadeWithSlint" height="48"></picture></a>

本文件與程式中提及的播放器及其他產品名稱，為各自所有人的商標。本專案與這些產品的開發者並無關係，亦未獲其背書。

## 名稱使用規定

「Karastella」「歌籟史黛菈」名稱與本專案的圖示，用於識別本專案的官方版本。程式碼的授權允許使用、修改與散佈程式碼，但不包含名稱的使用權：

- 散佈修改過的版本時，請使用不同的名稱與圖示，以免與官方版本混淆。自行建置的版本已改用中性名稱與另一套圖示（建置時可用 `KARASTELLA_ICONS` 選擇，見 [docs/design/branding.md](docs/design/branding.md) §2）；要使用自己的圖示時，請修改 `assets/icons/ripple/` 的 SVG，再執行 `tools/make_icons.py` 重新產生 Windows 與 Android 的圖示檔。
- 可使用說明性的表述提及本專案，例如「for Karastella」「基於 Karastella」「與 Karastella 相容的外掛」。
- 不得將本專案名稱作為產品名稱的一部分，例如「某某 Karastella」「Karastella 某某版」。
- 從未經修改的原始碼自行建置並供個人使用者，不受上述限制（自行建置的版本本來即顯示非官方名稱）。

## English

Karastella is a word-by-word (karaoke-style) lyrics toolkit:

- **Karastella Studio** — an editor for timing lyrics word by word against the audio, with segmentation, text editing, readings (ruby), translations and multiple tracks, and export to standard formats.
- **Karastella Lyrics** — desktop lyrics synchronized with foobar2000, AIMP, Winamp and VLC, shown as a transparent karaoke overlay or in a window.
- **Karastella for Android** — an app for phones, tablets and TVs (Android 11 or later, ARM) with a player, floating lyrics, tapping and the lyrics editor.
- **`karastella`** — a command-line tool to detect, convert, batch-convert and validate lyrics files.

Supported formats: LRC (A2 word timing, the Japanese time-tag specification `[mm:ss:zz]`, millisecond timestamps and Simple LRC, with `@Ruby` readings), SRT, WebVTT and ASS (`\k` karaoke tags). Other formats can be added through format plug-ins, which are WebAssembly modules without any system permissions.

**Overview and downloads:** <https://karastella.github.io/karastella/en/>

**Status:** alpha. The Windows and Android versions are available; macOS and Linux versions are in development. Issues and pull requests are not open yet; report security issues privately as described in [SECURITY.md](SECURITY.md). The [user manual](docs/manual/README.md) is available in English; the rest of the documentation is written in Traditional Chinese.

### Building from source

On Windows 11 (64-bit), install [Git](https://git-scm.com/) and clone the repository into a short path without spaces or non-English characters, for example `C:\src\karastella`. Then run in PowerShell or Windows Terminal (not PowerShell ISE):

```powershell
Set-ExecutionPolicy -Scope Process Bypass -Force   # this window only
.\tools\bootstrap.ps1                              # tools, fonts and dictionaries (about 1 GB) into .toolchain\
. .\tools\env.ps1
cargo xtask studio
```

Run `studio.cmd` for the editor and `lyrics.cmd` for the desktop lyrics. Nothing outside the repository folder is changed. Allow about 8 GB of disk space and 16 GB of memory. `cargo xtask studio` builds the editor and the desktop lyrics but **not the player plug-ins** the desktop lyrics need; build those with `cargo xtask adapters`, or build the complete portable version with `cargo xtask release --portable` (both need the player SDKs and Visual Studio Build Tools 2022; run `.\tools\bootstrap.ps1 -For release` first and follow its list). A build you make yourself shows the unofficial names "Lyric Studio" and "Desktop Lyrics".

For Linux see [docs/process/release.md](docs/process/release.md) §0, and for Android [crates/karastella-ui-slint/android/README.md](crates/karastella-ui-slint/android/README.md) (both in Traditional Chinese).

### License

The code is available under the [MIT License](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE), at your option, with these exceptions:

- The example plug-ins in `examples/` are MIT-0.
- Signalsmith Stretch and Signalsmith Linear in `crates/karastella-stretch/vendor/` are MIT (license files included).
- The tables in `crates/karastella-core` generated from the Unicode Character Database are under the Unicode License v3 (`crates/karastella-core/UNICODE-LICENSE`).
- Symphonia, used for audio decoding, is under the MPL-2.0 (its source is not modified).
- The fonts shipped with release builds are under the SIL Open Font License 1.1; the dictionaries used to guess readings are IPADIC (NAIST-2003) and JmdictFurigana (CC BY-SA 4.0). These files are not in this repository; the build process fetches them.
- The Rust user interface (`crates/karastella-ui-slint`, also used by the Android version) uses Slint under the Slint Royalty-free License 2.0, which requires attribution in the application and does not cover embedded systems. Slint is also available under GPLv3 or a commercial license; check its terms before you build or redistribute this part.

Release builds include the third-party licenses in the `licenses\` folder, summarized in `THIRD-PARTY-NOTICES.txt` inside it. Qt and Qt for Python are used under the LGPLv3 and shipped as separate files that you can replace.

Player names and other product names mentioned here are trademarks of their respective owners. This project is not affiliated with or endorsed by them.

### Name usage

"Karastella", "歌籟史黛菈" and the project icons identify the official builds of this project. The licenses let you use, modify and redistribute the code, but **not the name**:

- If you redistribute a modified version, give it a different name and icon so nobody mistakes it for an official build. Builds you make yourself already use neutral names and a different set of icons (pick one of four with `KARASTELLA_ICONS` when building; see [docs/design/branding.md](docs/design/branding.md) §2, in Traditional Chinese); to use your own, edit the SVG files in `assets/icons/ripple/` and run `tools/make_icons.py` to regenerate the icon files for Windows and Android.
- You may refer to this project descriptively, e.g. "for Karastella", "based on Karastella", "a plug-in compatible with Karastella".
- Do not use the name as part of your product's name, e.g. "Something Karastella" or "Karastella Something Edition".
- Building unmodified source for your own use is fine (such builds already show the unofficial name).

Copyright © 2026 Karastella Project.
