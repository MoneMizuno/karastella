# 發行流程（Windows）

> 目標：從乾淨的工作區照這份文件一步一步做出發行包；版本號、變更紀錄、雜湊值；驗的是解壓後的包。
> 這份只寫**怎麼做**。

**使用者觀點**：發一版要做的事依序是：準備工具 → 檢查全過 → 定版本號、寫變更紀錄 → 做出可攜版與安裝程式 → 在乾淨的虛擬機上裝起來試 → 記下雜湊值。任何一步不過就停，不往下做。

**技術觀點**：下面每一步都附「看到什麼才算過」。

---

## 0. 工作區與工具

工作區是 git 倉庫的一份副本（以 Git 執行 `git clone`）。工具鏈不在版本控制裡，放在工作區的 `.toolchain/`。

- 工具、字型與辭典從官方來源下載並核對 SHA-256；網址、雜湊與放置位置列在 `tools/sources.json`。
- Rust 與它的套件由 rustup、cargo 取得（雜湊記在 `Cargo.lock`）；Python 套件由 pip 依 `tools/requirements.txt` 的固定版本取得。
- 要自行取得的項目（播放器的 SDK）請自行核對清單上的 SHA-256。

**第一次準備（Windows）**：`tools/bootstrap.ps1` 依序完成下列各項，已經有的不重做，中途停止可以再執行一次。僅寫入工作區，不改系統設定。在 PowerShell 中，於工作區執行：

```powershell
Set-ExecutionPolicy -Scope Process Bypass -Force   # 允許這個視窗執行指令碼，關閉視窗後失效
.\tools\bootstrap.ps1 -For check,release            # 要做安裝程式時加上 distribute
```

工作區必須放在不含空格與中文、且較短的路徑（例如 `C:\src\karastella`）；`bootstrap.ps1` 會先檢查：

- MinGW-w64 的連結程式打不開含有空格或非英文字元的路徑，而工具鏈就放在工作區底下。
- Windows 未開啟長路徑支援時，工作區的路徑最長 60 個字元。

| 步驟 | 內容 |
|---|---|
| Python | 下載獨立版 CPython，解開至 `.toolchain/python/` |
| 工具與來源檔 | `tools/fetch_sources.py`：下載、核對，並解開 MinGW-w64 與 wasi-sdk |
| Rust | 以 `rustup-init` 安裝至 `.toolchain/rustup/`、`.toolchain/cargo/`；版本與元件依 `rust-toolchain.toml` |
| Python 套件 | `tools/requirements.txt` |
| 完整檢查另需的 | `wasm32-unknown-unknown` 編譯目標與 cargo-deny（`-For` 含 `check` 時） |

`-For` 可用的類別：`studio`（預設；Studio 與桌面歌詞）、`check`（完整檢查）、`release`（可攜版；播放器的 SDK 與 Visual Studio Build Tools 要自己取得，清單會列出官方網址與放置位置）、`distribute`（對外散佈：安裝程式的製作工具與 Qt 的原始碼）、`data`（只有字型與辭典）。

**Linux 與 macOS**（Linux 以 Ubuntu 24.04 驗證；macOS 尚未驗證）：

- 系統套件（Ubuntu）：`sudo apt install build-essential pkg-config git curl unzip clang patchelf python3-venv libasound2-dev libfontconfig1-dev libxkbcommon-x11-0 libxcb-cursor0 libegl1 libgl1 libarchive-tools`
- Rust：以 [rustup](https://rustup.rs/) 安裝，版本與元件依 `rust-toolchain.toml` 自動取得。
- Python 3.12 以上：在工作區執行 `python3 -m venv .toolchain/python`，再執行 `.toolchain/python/bin/python3 -m pip install -r tools/requirements.txt`。
- 字型與辭典的來源檔：`python3 -I -B tools/fetch_sources.py --for data`。
- 播放器外掛（Linux 只有 VLC 3.0.x；`cargo xtask studio` 不會建）：`sudo apt install libvlccore-dev`，再執行 `cargo xtask adapters vlc`，產生 `target/adapters/vlc/libkarastella_plugin.so`。其他播放器經由桌面環境的播放器資訊（MPRIS）取得，不需外掛。
- 完整檢查另需：`rustup target add wasm32-unknown-unknown`、`cargo install cargo-deny --version 0.20.2 --locked`，以及 [wasi-sdk 34.0](https://github.com/WebAssembly/wasi-sdk/releases/tag/wasi-sdk-34)，解開至 `.toolchain/` 底下（資料夾名稱以 `wasi-sdk-` 開頭）。

各項的版本與用途：

| 工具 | 位置 | 用在 |
|---|---|---|
| Rust 1.99.0（gnu，版本照 `rust-toolchain.toml`） | `.toolchain/rustup/`、`.toolchain/cargo/`（`rustup-init.exe` 在 `downloads/`） | 核心、CLI、啟動程式、綁定 |
| MinGW-w64（WinLibs GCC 16.2.0 UCRT） | `.toolchain/mingw/` | gnu 工具鏈的連結、`windres`、VLC 外掛、外掛用戶端的測試 DLL |
| 可攜 Python 3.13.18＋`tools/requirements.txt` 的套件（PySide6-Essentials 6.11.2、maturin、pytest、pytest-qt、ruff、numpy） | `.toolchain/python/`（pip 快取 `.toolchain/pip-cache/`） | 綁定的建置、畫面測試、`tools/release.py` |
| CPython 3.13.18 獨立版（`install_only_stripped`） | `.toolchain/downloads/cpython-3.13.18+<建置標記>-…tar.gz` | 發行物的執行環境 |
| Qt 與 Qt for Python 的原始碼（qtbase、qtdeclarative、qttranslations、pyside-setup 6.11.2；官方下載站） | `.toolchain/downloads/qt-src-6.11.2/` | 發行資料夾的 `source/qt-<版本>/`（散佈時才需要） |
| 授權全文：CPython 與 Qt 內含的元件、LGPLv3／GPLv3 | 已在倉庫裡（`tools/licenses/cpython/`、`qt/`、`gnu/`），不必另外取得 | `licenses\` |
| Unicode 17.0.0 資料 | `.toolchain/downloads/ucd-17.0.0/` | `cargo xtask unicode`（查表已提交，重產時才要） |
| wasi-sdk 34.0 | `.toolchain/wasi-sdk-34.0-x86_64-windows/` | C 的範例外掛 |
| Inno Setup 6.7.4 | `.toolchain/innosetup/`（以 `-For distribute` 下載後，執行 `.toolchain\downloads\innosetup-6.7.4.exe /PORTABLE=1 /VERYSILENT /CURRENTUSER /NOICONS /DIR=<工作區>\.toolchain\innosetup`） | 安裝程式 |
| 播放器的 SDK | `.toolchain/sdk/{foobar2000,winamp,vlc,aimp}/` | 播放器外掛 |
| 播放器可攜版 | `.toolchain/players/`（VLC 外掛連結它的 `libvlccore.dll`） | 外掛的建置與端對端 |
| Visual Studio Build Tools 2022（MSVC v143）；較新的版本要另外勾選 v143 的個別元件 | 系統已裝的（唯讀） | foobar2000（x64＋x86）、Winamp、AIMP 的外掛 |
| cargo-deny 與公告資料庫 | `.toolchain/cargo/` | 相依檢查 |
| `wasm32-unknown-unknown` 編譯目標 | 上面那份 Rust（`rustup target add wasm32-unknown-unknown`） | Rust 的範例外掛 |
| IPADIC 2.7.0、JmdictFurigana 2.3.1 | `.toolchain/downloads/` | `cargo xtask dict`（讀音自動推測的辭典；check 第一次會建） |
| 字型包的字型：尙古 1.028、源樣 2.100、思源宋體 2.003R、思源黑體 2.005R | `.toolchain/downloads/` | `tools/fontpack.py`（發行用的字型包） |
| 7-Zip（選用；建 Winamp 外掛時需要） | 系統已裝的（唯讀） | 解開字型的 `.7z`（沒有時使用 Windows 內建的 `tar`，或 Linux、macOS 的 `bsdtar`）；解開 Winamp SDK 的安裝檔（內建的 `tar` 解不開） |

表裡的 `<建置標記>` 是上游發行頁上那一次建置的標記，照下載到的檔名。

**來源檔的下載**：由 `tools/fetch_sources.py` 進行，雜湊不同時停止，不會使用；需要先同意對方條款的項目只列出取得方式。查看還缺哪些（不連網）：

- Windows：`.toolchain\python\python.exe -I -B -X utf8 tools\fetch_sources.py --list`（執行過 `bootstrap.ps1` 之後）
- Linux 與 macOS：`python3 -I -B tools/fetch_sources.py --list --for data`

經由代理伺服器連線時，請同時設定系統的代理伺服器與環境變數 `HTTPS_PROXY`；也可以自行下載後放到清單上的位置，再執行一次。

**更換版本時**：

- `tools/sources.json` 的網址、雜湊、大小與放置位置（含版本的資料夾）一併更換。已經解開的工具資料夾要先刪除，再執行 `tools/bootstrap.ps1`（沒有刪除時會停下來說明）。
- CPython：從同一版完整發行檔（`pgo-full`）的 `python/licenses/` 取出 Windows 版用到的授權檔，放進 `tools/licenses/cpython/`。
- Qt：下載新版的原始碼後執行 `tools/qt_licenses.py`，重新產生 `tools/licenses/qt/`。

開發環境：Git Bash 用 `source tools/env.sh`，PowerShell 用 `. .\tools\env.ps1`（只對目前的 shell 生效，不改系統設定）。

**額外的掃描規則（選用）**：

- 環境變數 `KARASTELLA_SCAN_PATTERNS` 指向一個規則檔（每行一條不分大小寫的正規表示式，`#` 開頭是註解）時，`cargo xtask check` 的內容掃描與發行的內容檢查都會加上這些規則。
- 設了但找不到那個檔時，發行停下來、不產出。
- 沒設時只用通用規則，外加執行時自動取得的本機使用者路徑。官方建置（`--official`）一定要設定，沒有設定時停止。

---

## 1. 檢查全過

```bash
source tools/env.sh
cargo xtask check          # 結果表全部 ✓
cargo xtask studio-test    # 畫面測試全過（和 check 分開跑）
```

**過**：`cargo xtask check` 的結果表全部是 ✓；`studio-test` 0 失敗。`git status` 乾淨。

## 2. 版本號與變更紀錄

- 版本號：執行檔的四段數字 `0.1.0.<序號>`、顯示的 `0.1.0-alpha.<序號>`。序號每發一次加 1（`target/karastella-release/` 裡已有的安裝程式檔名看得到上一次用到哪裡）。
- `release/CHANGELOG.md`：在最上面加這一版的段落（日期、序號、使用者看得到的改變）；發行時變成發行物裡的 `CHANGELOG.txt`。
- 提交這兩項的變更（照常先跑第 1 步）。

## 3. 做出發行物

```bash
cargo xtask release --official --portable --serial <序號>   # 可攜版：target/karastella-release/Karastella-portable/
cargo xtask release --official --serial <序號>              # 安裝版資料夾＋安裝程式
```

`--official` 只給本專案的發行流程使用（design/branding.md §2）。**自行建置**時不加：

```bash
cargo xtask release --portable   # target/karastella-release/Lyric-Studio-portable/
```

- 放進去的東西與官方的可攜版相同，經過同一套閘門；只有名稱與圖示不同（非官方建置）。圖示有四套可選：建置前設定環境變數 `KARASTELLA_ICONS`（`ripple`、`bird`、`shell`、`rings`；沒有設定時為 `ripple`，見 [branding.md](../design/branding.md) §2）。
- 缺任何一項來源檔或工具（§0）時停下來說明，不會產出少了功能的資料夾。
- 沒有安裝程式：安裝程式的登錄項目屬於正式版。

`cargo xtask release` 依序：建播放器外掛（foobar2000 x64＋x86、Winamp x86、VLC x64、AIMP x64）→ 換掉路徑、去掉符號的 release 建置（啟動程式、CLI；Rust 版桌面歌詞另建一次，不含 Studio）→ 綁定的 wheel → `tools/release.py` 排資料夾、冒煙測試、閘門 →（安裝版）Inno Setup 編安裝程式。**只編譯，不在開發機上執行安裝程式**。

**過**：最後一行是 `✓ 發行資料夾 …：<n> 個檔、<m> MB；閘門全過（報告 …report.json）`；報告裡 `gate` 的逐檔核對、GPL 名單、不得出現的東西、隱私掃描都是 0；安裝版另有 `target/karastella-release/Karastella-Setup-0.1.0-alpha.<序號>.exe`。

**使用手冊**：`tools/release.py` 由 `docs/manual/` 產生 `manual\`（一種語言一個離線網頁）與第 2 章的示範檔（`manual\sample\`，由 `tools/manual/sample.py` 產生，全部自製）。非官方建置的手冊使用中性名稱。手冊提到的選單、快捷鍵與介面文字由 `apps/tests/test_manual.py` 核對；快捷鍵有變更時，設環境變數 `KARASTELLA_UPDATE_MANUAL=1` 執行該測試，即可更新快捷鍵那一章。

**不帶建置的時刻**：執行檔的標頭不寫連結時刻，也不帶建置時的提交編號；發行資料夾中每個檔的修改時間相同（環境變數 `SOURCE_DATE_EPOCH`，未設定時為 1980-01-01）。閘門會檢查，不符時停止。同樣的原始碼因此產出同樣的執行檔。

**發行資料夾另附原始碼**：官方建置的最後一步在 `target/karastella-release/`（安裝程式與可攜版的上一層）附上 Qt 與 Qt for Python 的原始碼壓縮檔（`source/qt-<版本>/`：qtbase、qtdeclarative、qttranslations、pyside-setup，和隨附的版本相同，各附 `.sha256`），以及最上層的 `SOURCE.txt`（說明各壓縮檔對應哪些隨附的檔）；缺檔、雜湊或版本不同就停。自行建置的版本要散佈給別人時加 `--sources`，並先以 `tools\bootstrap.ps1 -For distribute` 下載。LGPL-3.0 引用 GPLv3 §6：散佈者要自己確保原始碼在需要的期間內取得得到，只指向官方下載站不夠。`licenses\SOURCE.txt`（程式資料夾裡）列出同一組原始碼的官方網址。

### 3.1 Android 安裝檔與 Slint 後端的修改

Android 安裝檔由 `crates/karastella-ui-slint/android/build.sh` 建，需要的工具與步驟見同一個資料夾的 `README.md`。

- **公開原始碼建出來的版本和官方版功能相同**：對 Slint Android 後端（`i-slint-backend-android-activity`）的修改以本專案自己寫的內容公開在 `android/slint-backend/`，不含 Slint 的原始碼；`build.sh` 每次從 cargo 下載的上游原始碼做出改好的一份再套上。改了什麼、升級 Slint 時怎麼重做，見該資料夾的 `README.md`。
- 上游的版本或檔案和修改預期的不同時，建置停止，不改用沒有修改過的後端；`cargo xtask check` 也會先查出來。
- 字型包與辭典沒有指定時，建置停止並說明原因；正式版（`KARASTELLA_ANDROID_RELEASE=1`）兩項都一定要附。
- 名稱與簽章依 [branding.md](../design/branding.md) §2：其他人建出來的版本顯示「非官方建置」。

---

## 4. 驗解壓後的包（不是開發樹）

1. 可攜版：把 `Karastella-portable` 整個壓成 zip，**解壓到另一個資料夾**，雙擊 `Karastella Studio.exe`：主視窗出現、第一次啟動的「選擇工作目錄」照設計出現；設定只寫在發行資料夾裡。
2. 安裝程式：在乾淨的虛擬機（Windows 11 評估版）上照這些情境做——一般使用者安裝、開 Studio 開檔編輯存檔匯出、桌面歌詞跟 foobar2000 同步、外掛頁、覆蓋安裝、解除安裝；並稽核寫檔（只寫在安裝資料夾與使用者自己的設定資料夾）。
   - 外掛頁要包含這一種：VLC 裝在 Program Files、以系統管理員權限安裝外掛，裝完之後 VLC 認得到外掛（外掛快取有重建）。
3. Android 版：把核心的 `skins` 測試建成 `aarch64-linux-android` 的執行檔，放到實機上跑（`KARASTELLA_TEST_TMPDIR` 指到裝置的暫存資料夾），全過才算——「不跟隨連結」的保護靠各平台的常數，只建置成功看不出錯。
4. 失敗就回第 1 步修，序號照加（不重用）。

## 5. 雜湊值與紀錄

- 收齊下載頁的檔案：`.toolchain\python\python.exe -I -B -X utf8 tools\release_assets.py 0.1.0-alpha.<序號>`，輸出至 `target/karastella-release/assets-<版本>/`：安裝程式、可攜版的壓縮檔、Qt 的原始碼、`SHA256SUMS.txt`。一併發行 Android 版時加上 `--apk <安裝檔>`：先核對套件名稱、版本、正式名稱、兩種處理器、簽章，以及不帶建置機器的路徑與日期。簽章本身另以 Android SDK 的 `apksigner verify --print-certs <安裝檔>` 驗證。壓縮檔完成後會逐檔核對內容。
- 更新介紹網頁：`.toolchain\python\python.exe -I -B -X utf8 site\build.py --assets <上一步的輸出>`，輸出至 `target/site/`，下載連結、檔案大小與 SHA-256 照這一次發行的檔案。放在公開倉庫的 `gh-pages` 分支（最上層有 `.nojekyll`，不經過 Actions 與 Jekyll）。發行頁的檔案先放好，再更新網頁。
- `SHA256SUMS.txt` 的內容寫在發行說明與 `release/CHANGELOG.md` 這一版的段落。
- 驗收量測的總表與驗收報告更新到這一版。
- **相依的變化**：`cargo xtask deps`（省略 `--since` 時和上一次發行比：有建置紀錄時取其中最後一個「建置自提交」，沒有時取最近的 git 標籤），列出三份 Cargo.lock 的套件數、新增（直接依賴與間接依賴分開）、移除、升降版。**新增的直接依賴每個在 CHANGELOG 這一版的段落寫一句為什麼要它**；間接依賴一下子多很多時，看是哪個直接依賴帶進來的、有沒有不開預設功能就能省掉的。
- **建置原料包**：`cargo xtask materials --with-downloads --verify`，產生 `target/build-materials/Karastella-materials-v<版本>-<提交>/`：
  - 全部 Rust 套件的原始碼（`cargo vendor`）、三份 Cargo.lock、工具鏈與 Python 套件與 Android 建置工具的版本與雜湊（`materials.json`）、`.toolchain/downloads/` 的原始檔（虛擬機映像除外）
  - 並用這份原始碼離線解析相依圖、離線編一次 `karastella-core`。
  - **過**：最後一行 `✓ 建置原料包：…`、工作樹是乾淨的（清單的 `working_tree_dirty` 是 false）。整個資料夾和發行物一起歸檔。

---

## 6. 乾淨工作區的重現（這份文件本身的驗證）

在 `target/` 底下另做一份 `git clone`（只含提交的內容），`.toolchain/` 用目錄連結指到現有的那一份（工具一樣，只換掉原始碼與建置產物），照第 1～3 步做一次，比對兩邊的發行資料夾：檔案清單相同、閘門全過。

執行檔不含建置的時刻與提交編號（§3），同樣的原始碼與工具應產出同樣的檔。逐檔比對時若有不同，先確認原本的工作區沒有沿用舊的建置快取。**正式發行一律用乾淨的副本建置**。

---

## 7. 還沒到的步驟

以下這一項只在決定發行 Android 版時執行一次。

**決定發行 Android 版時：產生發行用的簽章金鑰**

- 手機以簽章辨認「同一個作者的更新」；金鑰遺失後無法再更新同一個 App，使用者只能移除重裝。
- 金鑰放在發行者指定的位置，另外加密備份兩份；密碼只由發行者保管，不寫進任何檔案。
- 平常建置測試用 APK 的金鑰不用在發行版。
