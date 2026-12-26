# 產品名稱與品牌

本文規定產品名稱的寫法、出現的位置、官方建置與非官方建置的區分，以及自舊名稱（開發代號「Kotonoha」）移轉時的資料搬移。

- 正式名稱為 **Karastella**；中文名稱「歌籟史黛菈」只與英文並列於 **zh-TW 的標題**，其他語言只使用英文。
- 兩個程式：**Karastella Studio｜歌籟史黛菈・詞光工坊**（編輯器）、**Karastella Lyrics｜歌籟史黛菈・聚光燈**（桌面歌詞）。
- 句子中一律使用英文「Karastella」（zh-TW 亦同）。
- **名稱集中定義於一處，句子使用佔位字串；只有官方建置顯示正式名稱。** 作法與 Firefox（`brand.ftl` 的 `-brand-short-name`）、LibreOffice（`%PRODUCTNAME`）、VS Code（`product.json`）相同。
- 專案檔副檔名為 **`.kstproj`**；舊名稱的 `.ktnproj` 仍可開啟。
- Android 套件 ID 為 `io.github.karastella`（示範版加 `.demo`）。Linux 的桌面識別名稱（`.desktop` 檔名、圖示名稱、視窗的 app id）為 `io.github.karastella.studio`、`io.github.karastella.lyrics`。
- 軟體圖示為「E 星空掃光」（gui-style §8），只有官方建置使用；其他建置預設為「漣漪與筆尖」，另有三套可選（§2）。

## 1. 名稱表

| 用途 | 官方建置 zh-TW | 官方建置 en／ja／ko | 非官方建置（全部語言） |
|---|---|---|---|
| 產品 | Karastella｜歌籟史黛菈 | Karastella | Lyric Studio（非官方建置）※ |
| 編輯器（視窗標題、關於、捷徑） | Karastella Studio｜歌籟史黛菈・詞光工坊 | Karastella Studio | Lyric Studio（非官方建置） |
| 桌面歌詞 | Karastella Lyrics｜歌籟史黛菈・聚光燈 | Karastella Lyrics | Desktop Lyrics（非官方建置） |
| 句子中的名稱（`{app}`） | Karastella | Karastella | Lyric Studio |
| 執行檔、捷徑檔名 | Karastella Studio.exe、Karastella Lyrics.exe、Karastella Lyrics (Rust).exe（各語言相同） | 同左 | 開發版不產生安裝程式；可攜資料夾是 `Lyric-Studio-portable` |

※ 句中提及個別程式時（例如選單「關於 … Studio(&A)」、「… Lyrics 是另一個程式」）使用佔位 `{studio}`、`{lyrics}`，代入「編輯器」「桌面歌詞」兩列的英文名稱，不帶非官方建置的標示（標示只出現在標題）；提及整個產品時使用 `{app}`。如此可避免非官方建置出現「Lyric Studio Studio」之類的重複。

※ 非官方建置使用描述性的一般名詞，不另創品牌；後面固定加「（非官方建置）／(Unofficial build)／(非公式ビルド)／(비공식 빌드)」。

- 標題列只顯示一次雙語：`檔名 — Karastella Studio｜歌籟史黛菈・詞光工坊`；過長而被系統截斷時，截去的是後半（中文），英文名稱一定可見。
- 「關於」對話框、安裝程式的歡迎頁、解除安裝項目依同一張表。

## 2. 官方建置與非官方建置

- 品牌只有一份定義（核心的 `brand` 模組；Python 與 Rust 皆由此取得），內容即上表的兩欄。
- **只有本專案的發行流程**（`cargo xtask release --official`，含安裝程式；Android 的正式版：`android/build.sh` 加 `KARASTELLA_ANDROID_RELEASE=1` 與 `KARASTELLA_ANDROID_OFFICIAL=1`）帶有「官方品牌」旗標，所建置的程式才顯示正式名稱；發行閘門檢查旗標確實存在，且發行物中的名稱確實為正式名稱。
- 其他任何建置（開發版、自原始碼自行建置的版本）預設為非官方建置：顯示中性名稱，「關於」註明「這是從原始碼建置的非官方版本」。
- 圖示同樣分開：非官方建置使用下表的其中一套，建置時以環境變數 `KARASTELLA_ICONS` 指定，沒有指定時為第一套。寫了表中沒有的名稱時，建置會停止並列出可用的名稱。

  | `KARASTELLA_ICONS` | 圖示 | 意象 |
  |---|---|---|
  | `ripple`（預設） | 漣漪與筆尖 | 字落在水面，聲音一圈一圈散開 |
  | `bird` | 摺紙歌鳥 | 一張歌詞摺成會唱歌的鳥 |
  | `shell` | 海螺 | 靠近耳邊，聽得見留在裡面的聲音 |
  | `rings` | 年輪與新芽 | 時間一圈一圈記著，字從中間長出來 |

  每一套都有編輯器、桌面歌詞、專案檔、系統匣與 Android 的圖示，來源在 `assets/icons/<名稱>/`。Android 版讀取中的圖案預設是取自正式圖示的星，非官方建置預設改為掃光條。
- 自行建置的可攜版（`cargo xtask release --portable`）**功能與官方的可攜版相同**，只有名稱與圖示不同：執行檔為 `Lyric Studio.exe`、`Desktop Lyrics.exe`，修復捷徑時使用自己的名稱，不更動正式版的捷徑。安裝程式只供官方建置使用（其登錄項目屬於正式版）。
- README 載明名稱使用規範：修改後再散佈必須更換名稱；可以寫「for Karastella」「基於 Karastella」，不可以稱為「某某 Karastella」（寫法參照 LibreOffice 的商標政策）。

## 3. 名稱出現的位置

| 位置 | 舊名稱 | 現行（官方建置） | 備註 |
|---|---|---|---|
| Studio 視窗標題 | `檔名 — Kotonoha Studio` | `檔名 — Karastella Studio｜歌籟史黛菈・詞光工坊`（zh-TW） | 其他語言只有英文 |
| 說明 ▸ 關於 | 一行「Kotonoha Studio（開發版）＋核心版本」 | 見 §5 | 選單項「關於 Karastella Studio(&A)」 |
| 桌面歌詞的系統匣提示、控制面板標題 | Kotonoha Lyrics | Karastella Lyrics｜歌籟史黛菈・聚光燈 | |
| 第一次啟動的說明 | 歡迎使用桌面歌詞 | 不變（句中名稱使用佔位） | |
| 介面句子 | 寫死「Kotonoha」 | 佔位 `{app}` | 四種語言的譯文同樣使用佔位 |
| 開始選單、桌面捷徑 | Kotonoha Studio.lnk、Kotonoha Lyrics.lnk | Karastella Studio.lnk、Karastella Lyrics.lnk | 更新時移除舊捷徑 |
| 工作列身分 | Karastella.Studio、Karastella.Lyrics | Karastella.Studio、Karastella.Lyrics | 舊的釘選須重新釘選一次 |
| 安裝程式 | Kotonoha、Kotonoha project、Programs\Kotonoha | Karastella、Karastella Project、Programs\Karastella | **AppId 不變**（覆蓋安裝時可辨識為同一套軟體）；舊資料夾於更新時移除 |
| 設定資料夾 | %LOCALAPPDATA%\Kotonoha\kotonoha.toml | %LOCALAPPDATA%\Karastella\karastella.toml | 依 §4 自動搬移 |
| 專案檔 | .ktnproj | .kstproj | 舊副檔名仍可開啟；存檔一律使用新的；檔案關聯兩者皆登記 |
| 播放器外掛 | foobar2000 的元件名稱，AIMP、Winamp、VLC 的外掛名稱「Kotonoha」 | 「Karastella」 | 外掛檔名亦同；安裝時移除舊外掛，避免新舊兩者同時載入 |
| Android | 「Kotonoha」「Kotonoha 常亮」 | 「Karastella」「Karastella 常亮」 | 舊 App 須自行解除安裝；開發版顯示「Lyric Studio（非官方建置）」「Lyric Studio 常亮」 |
| README、LICENSE | Kotonoha project | Karastella Project | 附名稱使用規範 |
| 隱私說明（四種語言） | 寫死「Kotonoha」 | 佔位 `{app}`、`{studio}`、`{lyrics}` | 程式內顯示時照建置代入；發行物 `licenses\` 的那一份代入正式名稱 |

## 4. 舊資料的搬移

- 第一次啟動新版時，若新的設定資料夾不存在而舊的存在：**整個複製**到新位置，驗證（檔案數與雜湊）後才開始使用新的；舊資料夾**保留不刪除**。狀態列提示一次：「已將設定從舊的位置複製到新的位置。舊的資料夾仍保留：{0}」。
- 複製失敗時：以新的空白設定開啟，並提示原因；不更動舊資料夾。
- 播放器與桌面歌詞之間的通道名稱已變更：新版外掛只連線新版桌面歌詞；安裝程式一次更換兩端，不留新舊混用。

## 5. 「關於」對話框

```
┌ 關於 Karastella Studio ────────────────────────────┐
│ [圖示]  Karastella Studio                            │
│         歌籟史黛菈・詞光工坊          ← 只有 zh-TW     │
│         版本 0.1.0-alpha.N                            │
│         官方建置                     ← 或「非官方建置：從原始碼建置的版本」│
│                                                     │
│  動態歌詞編輯器。MIT／Apache-2.0。                    │
│  第三方授權…    隱私說明…                [ 確定 ]     │
└─────────────────────────────────────────────────────┘
```

「關於」不顯示打包流程的建置號：程式取不到，發行序號（`alpha.N`）已足以分辨版本；從原始碼建置的版本另標「開發版」。

**桌面歌詞的「關於」**：使用同一個對話框，名稱與圖示換成桌面歌詞的（zh-TW 官方建置的第二行為「歌籟史黛菈・聚光燈」），說明為「播放器播放時，將逐字歌詞顯示於桌面」。入口有二：

1. 系統匣與桌面歌詞的右鍵選單「關於 Karastella Lyrics(&A)」，位於「設定…」下方；選單文字與 Studio 的「關於」相同，不加「…」（PV-492）。
2. 桌面歌詞設定的最後一頁「關於」。
