# 架構總覽

本文件說明 Karastella 的組成元件、資料流與主要的設計原則。各項的細節見[文件索引](README.md)列出的規格。

## 1. 組成

| 元件 | 位置 | 說明 |
|---|---|---|
| 核心 | `crates/karastella-core` | 中間表現（IR）、各格式的讀寫、轉換、驗證、讀檔時的辨識、沙箱、設定、專案檔、顯示時間軸；不含任何圖形介面 |
| 音訊 | `crates/karastella-audio`、`crates/karastella-stretch` | 解碼、播放、時鐘（打點的時間來源）；變速不變調 |
| 格式外掛執行環境 | `crates/karastella-plugin-runtime` | 載入 WebAssembly 格式外掛；外掛沒有任何權限 |
| 畫面邏輯 | `crates/karastella-view` | 與介面框架無關的桌面歌詞邏輯：對時、換頁、字型表、樣式 |
| 平台薄層 | `crates/karastella-shell` | 作業系統的檔案對話框、單一執行個體、程式之間的本機通道、全域熱鍵等 |
| Python 綁定 | `crates/karastella-py` | 以 PyO3（abi3）把核心提供給圖形介面，模組名稱 `karastella` |
| 命令列工具 | `crates/karastella-cli` | `karastella`：`convert`、`batch`、`validate`、`roundtrip`、`detect`、`plugins` |
| 啟動程式 | `crates/karastella-launcher` | 發行版的啟動程式：限制程式庫的搜尋位置，以隔離模式啟動內建的 Python |
| 編輯器 | `apps/karastella_studio` | Karastella Studio（Qt for Python） |
| 桌面歌詞 | `apps/karastella_lyrics` | Karastella Lyrics（Qt for Python；顯示使用 Qt Quick） |
| 共用的介面模組 | `apps/karastella_qt` | 兩個程式共用的設定、渲染、翻譯等 |
| Slint 版畫面 | `crates/karastella-ui-slint` | 以 Slint 實作的桌面歌詞與編輯器畫面，也是 Android 版的基礎 |
| 播放器外掛 | `adapters/` | foobar2000、AIMP、Winamp、VLC 的外掛與共用的通訊用戶端 |
| 範例格式外掛 | `examples/` | Rust 與 C 各一個，示範格式外掛的寫法 |
| 開發工具 | `xtask/`、`tools/` | `cargo xtask check` 等開發與發行用的任務 |
| 介紹網頁 | `site/` | GitHub Pages 上的介紹網頁：三種語言的文字、樣式與產生工具 |

## 2. 資料流

所有格式都經由中間表現（IR）轉換：N 種讀取器加 M 種寫出器，而不是 N×M 套轉換。

```
歌詞檔 ──（編碼偵測、格式偵測）──> 讀取器 ──> IR ──> 寫出器 ──> 歌詞檔
                                           │
                                           ├─> 驗證（診斷）
                                           ├─> 讀檔時的辨識（資訊行、演唱者前綴、自動分軌…）
                                           ├─> Studio 的編輯
                                           └─> 顯示時間軸 ──> 桌面歌詞、Studio 的預覽
```

- IR 的階層是 `Document → Track → Line → Word`；一個 Word 是一個時間標籤單位，讀音（ルビ與雙行共用一份）掛在 Word 上。時間一律以整數毫秒儲存。權威定義見 [spec/ir-reference.md](spec/ir-reference.md)。
- 讀取器對任何輸入都回傳 IR 與診斷，只有超過資源上限或外掛輸出不合規時才回傳錯誤（[spec/robustness-and-safety.md](spec/robustness-and-safety.md)）。
- 沒有編輯過的檔案，以相同的寫法寫回時與原檔一致。

## 3. 內建格式與擴充

- **內建**：LRC 系列四種寫法（A2、Simple LRC、タイムタグ仕様書、點毫秒，讀音以 `@Ruby` 記載）、SRT、WebVTT、ASS（[spec/formats/](spec/formats/README.md)）。
- **擴充**：其他格式以 WebAssembly 格式外掛提供。外掛沒有任何匯入，因此不能讀寫檔案、不能連線；計算量、記憶體與輸出都有上限（[spec/extension-and-abi.md](spec/extension-and-abi.md)）。

## 4. 執行期的結構

```
播放器（foobar2000／AIMP／Winamp／VLC）
  └─ 播放器外掛 ──（曲目、位置、播放狀態；本機通道）──> 桌面歌詞
                                                     ├─ 歌詞探索：工作目錄 → 同名歌詞檔 → 歌詞資料夾 → 內嵌歌詞
                                                     └─ 核心：讀檔、辨識、顯示時間軸
Studio ──（本機通道）──> 桌面歌詞（例：從 Studio 開啟桌面歌詞）
```

- 播放器外掛只回報「曲目＋位置＋播放狀態」，不連結核心；歌詞的探索、解析與顯示都在桌面歌詞與核心端完成，因此四種播放器的表現一致（[spec/plugin-ipc.md](spec/plugin-ipc.md)）。
- 打點的時間來源是核心的音訊時鐘：按鍵處理的第一個動作就向核心取時間，輸出延遲以逐裝置校正消除。

## 5. 設計原則

- **只寫工作目錄**：所有檔案寫入都經過核心的單一閘門，工作目錄以外一律唯讀；例外只有程式自己的設定資料夾等少數具名項目（[spec/sandbox-paths.md](spec/sandbox-paths.md)）。
- **既有的時間標籤不自動更改**：自動功能只補缺漏的標籤；會改到既有時間的動作一律先預覽、經確認才寫入，並可復原。
- **不創造新的歌詞語法**：只使用既有的標準與公認格式；演唱者、聲部等資訊只寫進本來就支援的格式。專案檔 `.kstproj` 是編輯器的工作狀態，不是歌詞格式（[spec/project-format.md](spec/project-format.md)）。
- **介面採平台原生外觀**：不寫死顏色，可切換「跟隨系統／淺色／深色」；每個可互動的區域都有右鍵選單（[spec/gui-style.md](spec/gui-style.md)）。
- **Python 只負責介面**：逐字元、逐取樣的運算都在 Rust 核心內執行。

## 6. 平台

- Windows 11（x64）為目前的主要平台。
- Android 11 以上（ARM64、ARMv7）：以 `crates/karastella-ui-slint` 建置的單一應用程式，在 Linux 上建置。
- macOS 與 Linux 版開發中。
