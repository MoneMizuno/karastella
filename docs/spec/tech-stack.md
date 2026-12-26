# 技術棧：Qt for Python（PySide6）＋ Rust 核心

> 依據：Qt、cpal、PyO3 的原始碼與文件、授權條文、issue，並以 §6 的驗收 spike 實測。雙重視角（使用者觀點／技術觀點）。

---

## 0. 結論

**使用者觀點**：Qt（Python）**能勝任**毫秒級的標籤插入與替換，也**不會拖慢**歌詞編輯——前提是 Python 只當「膠水」：畫面與按鍵交給 Qt，計時、播放、大量運算交給 Rust 核心。Qt 同時帶來跨平台優勢；少數平台（GNOME Wayland 等）的桌面歌詞有先天限制，發佈前就要公告。

**技術觀點**：
- 標籤插入／替換／平移是 Rust IR 上的整數毫秒運算；批次作業整批在 Rust 內執行、釋放 GIL，Python 端只呼叫。
- 打點精度的真正上限是**音訊輸出延遲與鍵盤硬體**（按鍵行程到 USB 15–60 ms、125 Hz 輪詢 0–8 ms 抖動），不是 Python；固定延遲以**逐裝置校正**消除。
- PySide6 的成本與「**每幀的 Python 呼叫次數**」成正比，不隨文件大小成長（Qt 6.10 實測：Python model 每幀多 1–2 ms）。只要不讓 Python 逐 token、逐取樣、逐格運作，就不會拖慢。

## 1. 元件與版本

| 項目 | 決定 | 理由 |
|---|---|---|
| GUI 綁定 | **PySide6 ≥ 6.10**（目前 6.11.2；Python 3.10–3.14） | LGPL-3.0；6.10 起 Python override 呼叫加速（PYSIDE-2916）；overlay 旗標的回歸在 6.8.3–6.9.1，6.10 起已修 |
| 不採用 | **PyQt6** | GPL-3.0-only 或商業授權，會讓整個發行物成為 GPL 作品 |
| 套件範圍 | 只依賴 **PySide6-Essentials** | Addons 含 Qt Multimedia 與 GPL-only 模組；我們的音訊在 Rust，不需要 Qt Multimedia |
| 核心 | Rust `karastella-core`，以 **PyO3＋maturin（abi3 wheel）** 提供 Python 模組 | PyO3 仍在 1.0 前、改版常有破壞性變更 → **鎖定版本**（目前 0.30.1）；重活用 `Python::detach`（0.26 前名為 `allow_threads`）釋放 GIL |
| 格式外掛 | **WebAssembly 模組，由 Wasmtime 執行**（取代原本的 C ABI；`crates/karastella-plugin-runtime`，Wasmtime 51，只開 `cranelift`、`runtime`、`std`） | 外掛**沒有任何權限**（不給任何匯入），碰不到主程式的記憶體；計算量、記憶體、輸出都有上限（extension-and-abi §2.6）。Apache-2.0 加 LLVM 例外，不會「感染」外掛的授權。代價：程式大約多 15.5 MB。首版在本程式的行程裡執行，作業系統層的第二道防線列在 M6（W-1） |
| 音訊輸出 | **cpal ≥ 0.18.2**（Apache-2.0） | 時間戳已含硬體輸出延遲；有 `StreamTrait::now()`；WASAPI／CoreAudio／PipeWire／PulseAudio／ALSA 皆有後端 |
| 解碼 | **Symphonia（MPL-2.0）**（FFmpeg 不採用；S-3） | 整首解碼成記憶體 PCM（邊解碼邊轉成裝置的取樣率，載入時只留一份：一小時的歌約 1.5 GB）→ 取樣級精準的跳轉、拖曳試聽、循環（編碼延遲與授權見表後） |
| 變速不變調 | Signalsmith Stretch（MIT），**直接綁定**（R-1）：`crates/karastella-stretch`，原始碼 1.4.0（＋signalsmith-linear 0.6.4）放在它的 `vendor/`，用 MinGW 的 g++ 編、C++ 執行期靜態連結 | 可回報延遲、支援 seek。第三方的 Rust 包裝（0.1.3）建置時要 bindgen，不採用。宣告的延遲經 SP1 實測與離線量測可信（§6.2） |
| 取樣率轉換 | **rubato 5.0.1**（MIT／Apache-2.0；R-3） | 音檔與裝置取樣率不同時，開檔時整首預先轉成裝置的取樣率（FFT 同步轉換器，修掉自己的啟動延遲）；三個平台行為一樣，不交給作業系統轉 |
| 測試參考時鐘 | **WASAPI loopback 錄音＋libmpv 的 `audio-pts`，兩個互相印證**（S-4） | **只用在測試**比對時鐘，不隨產品發佈；libmpv 放 `.toolchain/libmpv/` |
| Unicode 版本 | **17.0**（char-classes §2.3）；套件與查表見表後 | 查表由 `cargo xtask unicode` 產生並提交（細節見表後） |

「解碼」的補充：

- 須處理 MP3／AAC 的編碼延遲（priming）修剪：MP3 由 Symphonia 修；Symphonia 0.6 讀 MP4 不套用 edit list／iTunSMPB，由 `karastella-audio` 的 `mp4_gapless` 補修（SP3）。
- MPL-2.0 是檔案層級的著作傳染：不改它的原始碼，我們的程式仍是 MIT／Apache；cargo-deny 只對 Symphonia 這一族開例外，發佈時附它的授權與原始碼出處

「Unicode 版本」的決定：

- unicode-normalization 0.1.25、unicode-segmentation 1.13.3
- 以及核心自己的查表（Scripts、一般分類、White_Space、寬窄對應、CaseFolding、Unihan 的 kJapanese 與繁簡變體）都是這一版

「Unicode 版本」的理由：

- 查表由 `cargo xtask unicode` 從 UCD 資料檔產生、提交進 git，執行期不讀系統的 Unicode 資料
- 升版是獨立的變更，三者一起換（核心有測試檢查版本一致）
- Unicode License v3

## 2. 音訊時鐘與打點（毫秒級的關鍵）

- **絕不使用 `QMediaPlayer` 當時鐘**（查核確認）：FFmpeg 後端的 `position()` 是每 50 ms 更新一次的快取值，而且是「最後送進 Qt 緩衝區的解碼框」時間，比實際聽到的聲音超前數十毫秒；`setPosition()` 只能對齊到編碼框（MP3 約 26 ms）。Qt 6.11 的 `QAudioSink` 回呼也不帶任何時間戳。
- **時鐘由 Rust 擁有**：每次 cpal 回呼發布 {本批第一個取樣的序號、該批實際播放的時刻、播放速率}；核心以同一個高解析時鐘保留最近幾秒「牆鐘時刻 → 實際聽到的歌曲位置」的對照（含輸出裝置延遲、變速器回報的處理延遲、播放速率、跳轉與 A-B 繞回）。
  - `stamp()` 回傳「呼叫當下加上該輸出裝置的校正量（通常為負，即往前扣）那個時刻，實際聽到的歌曲位置」——校正量是牆鐘毫秒，所以變速時結果約為目前位置 − 延遲 × 速率；繞回、跳轉或停止之後遲到的按鍵也查得到當時的位置。
  - **那個時刻沒有聲音在輸出路徑上（已暫停），`stamp()` 回傳播放頭位置、不扣校正**（design/tap-flow §2.2、§2.4）。
- **按鍵端**：`keyPressEvent` 的**第一個動作**就呼叫 `stamp()`，其餘介面更新延後處理；**不用 `QKeyEvent.timestamp()`**（Windows 上是 10–16 ms 解析度的訊息時間）。打點專用的焦點區域關閉輸入法、忽略按住連發。
- **避免 Python 造成抖動**：打點中（打點模式＋播放中）`gc.freeze(); gc.disable()`，進入時**不先回收**（播放中回收可能讓緊接著的按鍵晚到）；離開打點中（停止播放則等寬限時間過後）`gc.unfreeze(); gc.enable()` 再回收一次（design/tap-flow §1.3）；打點期間不跑任何 CPU 密集的 Python 執行緒（GIL 預設 5 ms 切換一次），自動存檔延後；波形重繪不佔用打點熱路徑。
- **逐裝置校正**：跟著 800 ms 間隔的滴答聲按 16 下以上，依收鍵窗配對（每下滴答聲前 150 ms 到後 650 ms）；誤差中位數的相反數＝**校正量**（通常為負），MAD＝抖動，顯示給使用者；滴答聲與歌曲走同一條輸出流、同一個時鐘。切換到沒有校正值的輸出裝置（尤其藍牙）時提示重新校正，切回已校正的裝置直接套用（design/tap-flow §4）。
- **±1 ms 精修**不靠即時反應，而是放大波形後拖曳，並可在同一輸出流混入點擊音確認。

## 3. 編輯器效能架構（不讓 Python 拖慢）

- **文件模型在 Rust**：陣列＋區間索引；每次編輯是一個命令，回傳 ChangeSet（變更集：影響的列、時間範圍、選取、診斷差異…）；undo／redo（整段拖曳合併成一步）、增量驗證、批次作業都在 Rust。對 Python 只提供**範圍與批次 API**，以 numpy 陣列零複製回傳。
- **時間軸＝一個自繪的 `QWidget`**，一幀一次 `paintEvent`，只向 Rust 取「看得到的那一段」；每個 token 快取一個 `QStaticText`；波形與 token 方塊等靜態圖層快取成影像磚，播放頭、拖曳殘影、選取框才疊畫並只更新局部區域；縮放由 numpy 陣列重算 x 座標。
  - **不用**每個 token 一個 Python 子類別的 `QGraphicsItem`（每次重繪都要呼叫 Python）。前例：OpenShot 3.5 起改用同樣做法的 PySide 自繪時間軸，4.0 完全移除舊時間軸。
- **波形**：Rust 預先計算多層級 min/max 峰值金字塔；繪製成本只跟畫面像素有關，與歌曲長度無關。
- **歌詞行清單**：薄的 `QAbstractTableModel` 包住 Rust，固定列高、使用完整列舉名稱、範圍更新只發一次 `dataChanged`。
- **60 fps 預覽**：Qt Quick，放在 `QQuickView`／`QQuickWindow`（以 `createWindowContainer` 嵌入或獨立視窗），**不用 `QQuickWidget`**——它會關閉執行緒化繪製迴圈。掃光由繪製執行緒上的 Animator（`UniformAnimator`＋`ShaderEffect` 等）驅動，Python 忙碌或 GC 時仍順暢；Python 只在換行或跳轉時依音訊時鐘重新排程。
- **文字輸入**用 Qt 原生文字元件（三平台的日文輸入法可直接運作）；自繪時間軸只負責計時，關閉輸入法。

## 4. 跨平台與桌面歌詞支援矩陣（發佈前公告）

**發行的支援標示**：

| 平台 | 標示 |
|---|---|
| Windows 11（x64） | **支援** |
| Linux（X11） | **開發中**：測試能跑，播放器外掛的連線、單一執行個體、全域熱鍵與發行包在 M6；完成後才改成「支援」 |
| macOS | **開發中**：沒有發行物；測試只在 Intel 上跑過，Apple Silicon 未驗 |
| Arm（Linux aarch64 等） | **實驗性**：測試能跑，沒有發行物 |
| Windows 10 | **未驗**（PV-117） |

**最低系統版本**：依實際綁定的元件取共同下限；「實測過」只列真的跑過的環境，沒跑過的依元件的官方要求寫、不當成驗過。

| 平台 | 最低版本 | 由誰決定 | 實測過 |
|---|---|---|---|
| Windows（Qt 版：Studio、桌面歌詞） | Windows 10 1809、x64 | Qt 6.11（Windows 10 1809 起；Python 3.13 是 Windows 8.1 起、Rust 1.99 是 Windows 10 起，都比它低） | Windows 11；Windows 10 未驗（PV-117） |
| Windows（Rust 版） | Windows 10、x64 | Rust 1.99（1.78 起 Windows 目標最低 Windows 10） | Windows 11 |
| macOS | macOS 13 | PySide6 6.10 起、Qt 6.11 | Intel（只跑測試）；Apple Silicon 未驗 |
| Linux | 依 Qt 6.11 官方二進位：glibc 2.34 起（PySide6 輪檔的實際下限在發行前核對，§3 C3） | Qt 6.11 | Ubuntu 24.04（x64）；Debian aarch64（實驗性） |
| Android | Android 11（API 30，`minSdkVersion`）；目標 API 35 | `AndroidManifest.xml` | Android 13～15（含 32 位元）；Android 11、12 未驗 |

- **元件改了，下限跟著變**：升級 Qt、Python、Rust 或改 `minSdkVersion` 時同步這張表。已知的下一個變化：**Qt 6.12 是最後一個支援 Windows 10 的版本**，之後的 Qt 只支援 Windows 11。
- **Android 的 16 KB 記憶體頁**：64 位元的 `.so` 每次建置都檢查（`crates/karastella-ui-slint/android/check_16k.py`，不符就停）。32 位元不受這條規定影響。

下表是各平台桌面歌詞「能做到什麼」的技術矩陣，不是支援標示。

| 平台 | 桌面歌詞 overlay | 做法 |
|---|---|---|
| Windows 11 | ✅ 完整 | Qt 旗標（無框、置頂、工具視窗、不搶焦點、滑鼠穿透）即可 |
| Linux X11 | ✅ 完整 | 同上 |
| macOS 13+ | ✅ 可用；疊在其他 App 全螢幕上為盡力支援 | Qt 旗標加一小段原生設定（非啟用面板、可加入所有桌面空間） |
| Linux Wayland：KDE／Sway／Hyprland／COSMIC／niri 等 | ✅ 原生 | layer-shell（以**同版 Qt** 建置的 LayerShellQt，或 Rust 自繪的 overlay 行程）；只能以「螢幕邊錨點＋邊距」定位 |
| Linux Wayland：GNOME | ⚠ 相容模式 | overlay 行程以 XWayland（`QT_QPA_PLATFORM=xcb`）執行；原生支援日後可做 GNOME Shell 擴充 |
| Flatpak 版 | ⚠ 部分 | Sway 等會對沙箱程式隱藏 layer-shell → 走 X11 相容模式（需 `--socket=x11`） |

- overlay **一定是獨立行程**（Qt 的平台外掛是整個行程共用的，overlay 才能用不同後端而不影響編輯器）——與既有架構一致。
- macOS 12 以下不支援（PySide6 6.10 起最低 macOS 13）。

## 5. 授權與打包

- LGPLv3 義務：附授權全文與顯著聲明、提供 Qt／PySide6 原始碼或書面提供承諾、讓使用者可替換這些程式庫 → **以資料夾形式發佈（onedir）**；`pyside6-deploy` 預設是單一檔，要改用資料夾模式。
- **釋出閘門**（`cargo xtask release` 執行；CI 尚未建立）：打包後掃描，只要出現 GPL-only 的 Qt 模組（Qt 6.11 共 14 個，例如 Virtual Keyboard、Quick 3D、Graphs、Lottie、Qml Compiler 等；Qt Charts 亦為 GPL／商業）或 **QtDesigner**（Essentials 內附，GPL）就**不放行**；同時檢查授權聲明與原始碼提供方式齊備。
  曾見過其他 PySide 工具的發行包意外帶進 Qt Virtual Keyboard，所以這一項一定要在發行物上掃描。
- 各平台：Windows 以資料夾形式＋安裝程式（資料夾版可切可攜模式）；以下為規劃，尚未實作：macOS 以 Briefcase 簽章並公證；Linux 以 Flatpak 為主（KDE runtime＋PySide BaseApp，已含 fcitx5 輸入法外掛），不做 AppImage。Rust 核心以 maturin 產出各平台 wheel 並簽章。

## 6. 驗收 spike（全部通過才定案放行）

每一項是一個 spike 與它的通過門檻：

- **SP1 音訊時鐘**：以 loopback 錄音或 mpv `audio-pts` 為參考：`stamp()` 系統抖動 MAD < 2 ms、p99 < 5 ms（不含鍵盤）
  - 固定偏移可被校正
  - 暫停時 `stamp()` 等於播放頭位置
  - 0.5×、0.75× 變速時與 1.0× 一致（含變速器延遲）
  - 繞回、跳轉、停止後遲到的按鍵查得到當時的位置。
  - Windows 先，再 macOS、Linux（PipeWire）
- **SP2 負載下打點**：GUI 同時捲動波形與重繪時，以程式注入按鍵量測打點延遲 p99 < 5 ms（編輯器的預覽同時掃光時 p99 < 10 ms；見 §6.2）
  - 比較 GC 凍結開與關
  - 以已知正確時間的歌曲實際打點，確認校正後的誤差（含跟拍時提早按的傾向）
  - 批次類工作（批次轉換、批次整理）與打點同時進行時的負載——批次工作在打點中自動暫停，並量測只限制執行緒數是否就夠（design/dialogs §1）
- **SP3 取樣精準跳轉**：跳到任意取樣後，實際輸出起點誤差 ≤ 1 ms，含 MP3／AAC 編碼延遲修剪
- **SP4 編輯效能**：4,000 token：拖曳／縮放／捲動的幀時間 p95 < 16 ms；編輯到重繪 < 16 ms；三平台量測，CI 追蹤
- **SP5 桌面歌詞（含編輯器預覽）**：Windows 透明穿透置頂 60 fps、閒置 CPU < 1%
  - 刻意注入 Python GC 停頓時掃光不掉幀
  - §4 矩陣逐平台實測
  - 編輯器預覽面板（`createWindowContainer` 嵌入可停靠面板）：三平台停靠／浮動／重新停靠後畫面正常，點過預覽後打點鍵仍送到時間軸，快捷鍵、右鍵與 Menu 鍵正常
  - **寫檔稽核**：執行桌面歌詞與 Studio 預覽的主要流程時監看整個行程的寫檔，只准出現在工作目錄、程式設定資料夾與列出的例外（design/lyrics-ui §10）
- **SP6 日文輸入**：三平台原生文字元件可輸入日文（含行內預編輯）
  - Wayland 原生 text-input 與 XWayland 各驗一次
  - 歌詞表與時間軸（指令面）確實關閉輸入法——含選取可編輯項目、焦點切換之後（Qt 清單元件會自行重開輸入法，見 design/studio-ui §1.8）
  - 同時裝中日文輸入法時，快捷鍵不會誤切輸入語言
- **SP7 打包與授權**：在乾淨的 Windows VM 上直接執行**釋出物本身**
  - GPL-only 模組與 QtDesigner 掃描為零
  - 授權聲明齊備
  - **寫檔稽核**同 SP5，涵蓋 Studio 的主要流程
  - **檔案對話框的平台薄層**（design/dialogs §1.1）三平台驗證：掛在正確的父視窗、強制回應、在主執行緒、不重入正在執行的核心呼叫、關閉後焦點回到原處、鍵盤與三語，而且不寫 Qt 的共用設定
  - 平台薄層多出的相依列入授權檢查
  - Flatpak 經 portal 拿回的路徑能正確判斷在不在工作目錄內
- **SP8 播放器外掛**：四個播放器的 C／C++ 外掛經 IPC 傳位置到 overlay（外掛不連結核心）
  - Flatpak 版桌面歌詞與主機上播放器之間的通道端點（抽象命名空間跟著網路命名空間走，沒有網路權限就互相看不到）
  - 重新連上時外掛重送目前曲目與播放狀態（design/lyrics-ui §5、§6、§10）

### 6.1 Spike 的做法

- **S-1**：**Windows 先，依相依順序**：SP1 音訊時鐘 → SP3 跳轉精度 → SP4 編輯效能 → SP2 負載下打點 → SP5 桌面歌詞 → SP6 日文輸入 → SP7 打包與授權 → SP8 播放器外掛。
  - macOS、Linux 的部分在報告上標「未驗」
- **S-2**：**達標就接著做**：每項交一頁量測報告（數字、方法、重現方式）；未達標、要改技術選型或需要新工具時停下來重新評估
- **S-3**：採用 **cpal 與 Symphonia**；MPL-2.0 只開給 Symphonia 這一族（`deny.toml` 的例外）
- **S-4**：參考時鐘**兩個都用**：WASAPI loopback 錄回自己的輸出，另以 libmpv 的 `audio-pts` 交叉印證（libmpv 只在測試用，放 `.toolchain/libmpv/`）
- **S-5**：Python 用**工作區裡的可攜版**（`.toolchain/python/`，不依賴系統的 Python）；PySide6-Essentials、maturin、numpy 裝進它，pip 快取在 `.toolchain/pip-cache/`
- **S-6**：測試音**先用合成的**（滴答聲、正弦波、已知起點的測試音，程式產生）；需要實際的歌曲時，以唯讀方式複製到不進版本控制的資料夾
- **R-1～R-3**：
  - R-1 變速器直接綁定 Signalsmith Stretch（§1）
  - R-2 MP3／AAC 測試檔用 FFmpeg 8.1 LGPL 可攜版產生（只在測試用，`.toolchain/ffmpeg/`，產品不連結它）
  - R-3 取樣率轉換採用 rubato（§1）
- **T-1**：編輯器的預覽同時掃光時，SP2 的門檻放寬到 p99 < 10 ms；放寬後仍不通過（§6.2），改用 T-2
- **T-2**：**打點中預覽跟著打點跳**：打點模式＋播放時預覽不跑連續掃光，每打一下或換行才更新（design/studio-ui §1.8）
- **H-1**：以實際的歌曲打點做成小工具：音檔＋確認過的逐字 LRC 以唯讀方式複製到不進版本控制的資料夾；報告只寫統計、不寫歌詞
- **H-2**：鍵盤、滑鼠、日文輸入的人工檢查做成測試視窗＋勾選清單；結果存在工作區
- **I-1**：SP7（乾淨的 Windows）在發行打包時驗
- **I-2**：SP8 四個播放器一起做；播放器與 SDK 從官方網站下載、核對 sha256 或數位簽章後解開成可攜版（`.toolchain/players/`、`.toolchain/sdk/`），安裝程式不執行
- **P-1**：**逐播放器的預設偏移**：SP8 量到的落差內建成各播放器的預設值、可微調（plugin-ipc §3）
- **P-2**：VLC 外掛做**原生模組**（plugin-ipc §5）

附註：

- **程式放哪裡**：音訊的解碼、播放與時鐘在 `crates/karastella-audio`（spike 驗的就是正式模組）；量測程式不隨產品發佈。
- **時間基準**：WASAPI 上 cpal 的回呼時間、錄音時間與 `now()` 都是 `QueryPerformanceCounter`，同一個原點，所以播放流與 loopback 錄音流的時間可以直接相減；其他平台的時間來源不同（cpal `StreamInstant` 的說明），需另外核對。

### 6.2 量測結果（Windows）

> 數字是 Windows 11、預設輸出裝置 44.1 kHz 立體聲、WASAPI 共用模式量的；macOS、Linux 未驗。量測時會從預設輸出裝置播出很小聲的滴答聲，量測前先確認系統安靜。

每一項是一個 spike 的狀態（括號內）與結果：

- **SP1**（✅ 通過）：連續播放、暫停、隨機跳轉、A-B 循環、0.75× 與 0.5× 變速、停止，每一段另有遲到 300 ms 才查的按鍵。
  - 扣掉固定偏移後 **MAD 0.006 ms、p99 0.02 ms**（門檻 2 ms、5 ms）；暫停時全部回傳同一個播放頭、不扣校正。
  - 固定偏移每次開輸出流略有不同（約 1.0～1.4 ms），由逐裝置校正吸收。
  - libmpv 的 `audio-pts` 對同一套參考 MAD 0.023 ms——兩個獨立的實作和參考都對得上。
  - 變速時與原速的偏移差：0.75× 約 −0.4 ms、0.5× 約 −0.6 ms；變速器宣告的延遲在 0.25×～2.0× 都準到 ±0.3 ms。
  - loopback 量的是音訊引擎交給裝置的那一刻，裝置之後（DAC、喇叭、藍牙）的固定延遲由 §2 的逐裝置校正消除
- **SP2**（✅ 通過（以發行的做法——打點中預覽跟著打點跳——p99 0.80 ms））：以 `PostMessage` 對量測視窗送鍵（不是全域鍵盤注入），`keyPressEvent` 第一行就 `stamp()`。
  - 捲動重繪＋GC 凍結 p99 ≤ 1.8 ms。
  - GC 照常時，大量物件下的完整回收讓 p99 到約 70 ms——**GC 凍結有必要**。
  - 批次工作用滿所有核心時 p99 可達 6 ms → 打點中暫停批次工作（design/dialogs §1）。
  - 同一行程裡的 Qt Quick 預覽連續掃光時 p99 約 11 ms（主執行緒每一幀都要和繪製執行緒同步，按鍵最多等約兩幀；一般 60 Hz 螢幕更久）；**打點中不跑動畫、每打一下才更新**時 p99 < 1 ms。
  - 桌面歌詞是獨立行程，不受影響。
  - 實際打點：一首 54 字的打點與先前未校正時編的時間比，差的中位數約 7 ms（量到的是一致性，不是對實際聲音的準度）；Studio 打點前要先做延遲校正（tap-flow §4），否則整首會晚一段反應加輸出延遲
- **SP3**（✅ 通過）：解碼 WAV、MP3、AAC（M4A），以及 48 kHz 經 rubato 轉成 44.1 kHz 的檔，每一聲的位置誤差都是 0（偵測解析度 1 個取樣），長度也一樣。
  - 未補 edit list 時 AAC 整體晚 1024 個取樣（23.22 ms），已由 `mp4_gapless` 補修。
  - 隨機跳轉 30 個不對齊的位置，**實際起點誤差最大 0.013 ms**（門檻 1 ms）
- **SP4**（✅ 通過）：4,000 個合成 token 壓在 5 分鐘裡，時間軸照 §3（512 像素的磚快取、每個 token 一個 `QStaticText`、波形查 Rust 的峰值金字塔）
  - 真的開視窗量：捲動 p95 1.7 ms、縮放 p95 6.4 ms、拖曳 p95 0.8 ms、**編輯到重繪** p95 4.1 ms；每幀花在 Rust 呼叫上平均 ≤ 0.035 ms。
  - 捲動到還沒快取的新磚時 p99 約 19 ms（M2 在畫面之間的空檔預先畫下一塊磚）。
  - 不開視窗（offscreen）的數字只當 CI 追蹤用（該模式沒有日文字型，不能代表文字的成本）
- **SP5**（🟡 自動部分與人工確認通過；不同縮放比例的多螢幕未驗）：歌詞視窗是 `QQuickView`，延伸樣式讀回 TOPMOST、TRANSPARENT、LAYERED、TOOLWINDOW、NOACTIVATE 都在，`WindowFromPoint` 確認點在歌詞上會落到下面的視窗
  - 掃光只用 `XAnimator`，跟著螢幕更新率畫（高更新率的螢幕也跟得上）。
  - **主執行緒刻意卡住時掃光照常**；**閒置 CPU 0%**。
  - Rust 版的桌面歌詞（占全部核心的比例，會隨電腦不同）：沒有來源、暫停、間奏、播放器關掉後都在 0.1% 以內，掃光中約 1%。
    畫面上沒有東西在動時停止逐格重畫，下一個動作前 100 ms 醒來（`SlintHost::rest`，測試 `tests/overlay_rest.rs`）。
    Rust 版 Studio：靜止時約 0.1%，播放中約 4%。
  - 預覽面板停靠、浮動、重新停靠都正常（重新停靠後再 `addDockWidget` 一次）；點過預覽後打點鍵仍送到原本的焦點。
  - 寫檔稽核：使用者資料夾裡沒有任何由它寫入的檔。
  - 預覽的右鍵在 QML 裡用 `MouseArea` 接（`apps/tests/test_preview.py`）
- **SP6**（✅ 通過）：歌詞表比較三種做法：Qt 預設在取得焦點、換格、焦點切換後都會**重新打開**輸入法；做法①（格子不可編輯、F2／Enter 開浮動編輯框）與做法②（重設屬性）都能讓輸入法平時關閉。
  - 做法②在格子可編輯時打點鍵會直接進入編輯，不能用。
  - **定案：歌詞表原地改字用做法①**，編輯框自己吃掉 Enter 與 Esc（studio-ui §1.8）。
  - 日文預編輯、開著日文輸入法時直接打點、快捷鍵不切換輸入語言，都正常
- **SP7**（Windows 在發行打包（M5）時於乾淨的虛擬機驗；macOS、Linux 留 M6）：裝了開發工具的電腦不能當乾淨的環境
- **SP8**（✅ foobar2000、VLC、Winamp、AIMP）：外掛共用一個 C 用戶端：具名管道 `\\.\pipe\karastella-bridge-<使用者 SID>-<工作階段>`，連上後確認伺服器是同一使用者；播放器的回呼只排進佇列、另一條執行緒送出；斷線每秒重試，連上時重送 hello、目前曲目與播放狀態。
  - 和實際聽到的聲音比（loopback 錄音＋條碼式測試音）：**foobar2000 早約 9 ms、VLC 早約 55 ms（第一首開頭可能早約 1.3 秒）、Winamp 約 −2 ms、AIMP 固定早約 240 ms**（AIMP 回報的是送進輸出緩衝的位置）。
  - 內建的預設偏移：`fb2k` +9、`vlc` +55、`winamp` −2、`aimp` +240。
  - AIMP 換曲後頭 1 秒的差異是播放器預設淡入造成的量測假差異，關閉淡入後通過。
  - 寫檔稽核：使用者資料夾與登錄檔沒有新增。
  - 未驗：macOS、Linux、Flatpak 的通道端點

附註：

- 部分輸出裝置每次開聲音輸出流的頭約 0.5 秒（尤其剛從閒置醒來時），`stamp()` 對參考的誤差會到 2～3 ms，之後穩定在 ±0.02 ms；仍在門檻內。
- 啟動輸出流的那一刻，loopback 會回報一次資料不連續（WASAPI 的旗標）；參考以每一聲前後 0.5 秒的封包時刻擬合，不影響結果。
- 測試用的工具與檔案都不隨產品發佈：libmpv（`.toolchain/libmpv/`）、FFmpeg（`.toolchain/ffmpeg/`）。
