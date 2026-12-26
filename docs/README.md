# 文件索引

本目錄收錄 Karastella 的規格與設計圖。文件以正體中文撰寫。

## 總覽

- [manual/README.md](manual/README.md)：使用手冊（正體中文、英文、日文）。
- [architecture.md](architecture.md)：組成元件、資料流與主要的設計原則。

## 規格

| 文件 | 內容 |
|---|---|
| [spec/tech-stack.md](spec/tech-stack.md) | 技術棧：元件與版本、音訊時鐘、效能架構、支援矩陣、授權與打包、驗收 spike |
| [spec/glossary.md](spec/glossary.md) | 術語表：各份規格與設計圖用到的名詞的定義 |
| [spec/ir-reference.md](spec/ir-reference.md) | 中間表現（IR）的權威定義：型別、時間語意、驗證與診斷、reader／writer 契約、JSON 序列化 |
| [spec/settings.md](spec/settings.md) | 設定檔：位置、格式、分層、鍵一覽 |
| [spec/formats/README.md](spec/formats/README.md) | 格式的共通規則：解碼、切行、診斷與上限、格式偵測、寫檔選項、會失去的資訊、字幕格式的共通部分 |
| [spec/formats/lrc-family.md](spec/formats/lrc-family.md) | LRC 系列四種寫法（A2、Simple LRC、タイムタグ仕様書、點毫秒）與 `@Ruby` |
| [spec/authoring-conventions.md](spec/authoring-conventions.md) | 慣例：演唱者、聲部、資訊行、結尾標記，與讀檔時的自動分軌規則 |
| [spec/formats/srt.md](spec/formats/srt.md)、[webvtt.md](spec/formats/webvtt.md)、[ass.md](spec/formats/ass.md) | 字幕格式 SRT、WebVTT、ASS |
| [spec/project-format.md](spec/project-format.md) | 專案檔 `.kstproj`：容器、結構、上限與行為 |
| [spec/backup-format.md](spec/backup-format.md) | 備份檔 `.ksbackup`：容器、清單、核對與還原的規則 |
| [spec/extension-and-abi.md](spec/extension-and-abi.md) | 格式外掛（WebAssembly）的契約 |
| [spec/plugin-ipc.md](spec/plugin-ipc.md) | 播放器外掛與桌面歌詞之間的通訊、歌詞探索 |
| [spec/overlay-design.md](spec/overlay-design.md) | 桌面歌詞的顯示：模式、渲染、字型、樣式包 |
| [spec/singer-display.md](spec/singer-display.md) | 演唱者的顯示：名牌、顏色、前綴寫法 |
| [spec/encoding-detection.md](spec/encoding-detection.md) | 歌詞檔的編碼：偵測、解碼、寫出 |
| [spec/char-classes.md](spec/char-classes.md) | 字元分類：切分、附著、停留、比對用的字元範圍 |
| [spec/space-pullback.md](spec/space-pullback.md) | 停留字元（空格、符號、促音）的補完與顯示 |
| [spec/metadata-and-info-block.md](spec/metadata-and-info-block.md) | 曲目資訊與資訊區塊：辨識、正規化、驗證 |
| [spec/robustness-and-safety.md](spec/robustness-and-safety.md) | 健壯性與安全：壞輸入的處理、資源上限、安全呈現 |
| [spec/sandbox-paths.md](spec/sandbox-paths.md) | 沙箱：只寫工作目錄的規則、例外與核心介面 |
| [spec/folder-scan.md](spec/folder-scan.md) | 走訪資料夾：平行讀、記住讀過的、先核對再用 |
| [spec/editor-design.md](spec/editor-design.md) | 編輯器的資料流、面板、打點、匯入匯出 |
| [spec/source-mode.md](spec/source-mode.md) | 原始碼模式：歌詞表與檔案原文之間的即時切換 |
| [spec/segmentation-and-tap.md](spec/segmentation-and-tap.md) | 切分規則、切分布局與快速打點 |
| [spec/reading-annotation.md](spec/reading-annotation.md) | 讀音（ルビ與雙行）的資料模型、顯示與輸出 |
| [spec/gui-style.md](spec/gui-style.md) | 介面準則：原生外觀、選單、右鍵選單、版面、圖示 |
| [spec/diagnostics.md](spec/diagnostics.md) | 診斷碼與錯誤碼全表：種類、嚴重度、參數、翻譯鍵、數量上限、命令列結束碼 |
| [spec/ir.schema.json](spec/ir.schema.json) | 中間表現（IR）的 JSON Schema |
| [spec/project.schema.json](spec/project.schema.json) | 專案檔（`.kstproj`）內 `project.json` 的 JSON Schema |

## 設計圖

| 文件 | 內容 |
|---|---|
| [design/studio-ui.md](design/studio-ui.md) | Studio 主視窗：版面、選單列、右鍵選單覆蓋清單、快捷鍵表 |
| [design/tap-flow.md](design/tap-flow.md) | 打點模式的狀態、蓋章規則、延遲校正、切分編輯 |
| [design/dialogs.md](design/dialogs.md) | Studio 的對話框 |
| [design/lyrics-ui.md](design/lyrics-ui.md) | 桌面歌詞的設定畫面與控制面板 |
| [design/studio-ergonomics.md](design/studio-ergonomics.md) | Studio 的縮放與捲動、預覽的位置與大小 |
| [design/quick-tap.md](design/quick-tap.md) | 快速打點：觸控、鍵盤、手把的全畫面打點介面 |
| [design/time-clipboard.md](design/time-clipboard.md) | 時間的複製貼上與不連續的多段選取 |
| [design/offset-nudge.md](design/offset-nudge.md) | 邊聽邊微調歌詞時間（桌面歌詞與 Android） |
| [design/auto-reading.md](design/auto-reading.md) | 讀音自動推測、我的讀音表、辭典 |
| [design/font-library.md](design/font-library.md) | 字型資料夾與字型管理庫 |
| [design/android-flows.md](design/android-flows.md) | Android 的歌曲來源、授權流程、返回鍵 |
| [design/player.md](design/player.md) | Android 的播放器：控制列、選歌、清單、媒體控制、遙控器 |
| [design/backup-restore.md](design/backup-restore.md) | 備份與還原的畫面與流程（Android） |
| [design/tablet-adaptation.md](design/tablet-adaptation.md) | 平板與觸控的調適、Android 上的 Studio |
| [design/i18n-terms.md](design/i18n-terms.md) | 三語用語、選單助記符、繁中訊息的用語風格 |
| [design/branding.md](design/branding.md) | 產品名稱、官方建置與非官方建置 |

設計圖的線框只表示位置與內容，不代表外觀；實際外觀依平台原生樣式。

文件與程式註解裡的 `PV-<數字>` 是暫定值的編號：先採用、之後以實際使用調整的數值或做法，內容就寫在編號旁邊。

文件裡的 `M0`～`M6` 是開發階段的編號；標為 `M6` 的項目尚未提供。

## 開發與發行

- [process/release.md](process/release.md)：發行流程（Windows）——工具、檢查、版本號與變更紀錄、建置、驗證解壓後的包、雜湊值。
