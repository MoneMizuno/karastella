# player-bridge：播放器外掛 IPC 契約 + 四播放器 adapter + 歌詞探索

> 對應 M3/M4。播放器外掛只做「最薄的橋」，解析與渲染全在共用核心/overlay。
> 雙重視角（使用者觀點／技術觀點）。

---

## 1. 整體架構

```
┌ FB2K ┐ ┌ AIMP ┐ ┌ Winamp ┐ ┌ VLC ┐     ← 各播放器(行程內 adapter)
└──┬───┘ └──┬───┘ └───┬────┘ └──┬──┘
   └────────┴─────────┴─────────┘  上報 now-playing + 位置 + 狀態
                    │ IPC (named pipe / local socket)
              ┌─────▼──────────────┐
              │  Karastella Lyrics  │  ← 單一 overlay 行程
              │  (overlay 行程)     │     歌詞探索→core→渲染
              └─────────────────────┘
```

**使用者觀點**：每個播放器裝一個小外掛，它只負責「告訴桌面歌詞：現在放哪首、播到第幾毫秒」。真正找歌詞、解析、畫字都由同一個桌面歌詞程式做，所以四個播放器看起來一模一樣、行為一致。

**技術觀點**：adapter 是寄生在播放器行程內的原生外掛；overlay 是獨立行程；兩者以本機 IPC 溝通。adapter **不碰歌詞檔**（沙箱職責歸 overlay），只送 metadata 與時間。

---

## 2. IPC 傳輸與訊息 schema（凍結 + 版本號）

- 傳輸：Windows 用 **named pipe**（`\\.\pipe\karastella-bridge-<使用者 SID>-<工作階段>`）；Linux 用抽象命名空間的 Unix socket（`karastella-bridge-<uid>`）。兩邊都不走網路，沒有 TCP 備援。
- **Unix socket 的位置**（design/lyrics-ui §10）：Linux 用抽象命名空間（不產生檔案，自己檢查連線者的使用者 ID）；macOS 要不要 socket 檔、Flatpak 版的端點位置、loopback TCP 的連線驗證，都由 SP8 決定——macOS 需要 socket 檔時另列具名例外（目前沙箱例外裡的 socket 檔只有 Studio↔桌面歌詞本機通道那一個）。名稱都要含使用者；Windows 的另含登入工作階段（Linux 的抽象命名空間以使用者 ID 區分，同一位使用者只有一個桌面歌詞）。
- 編碼：JSON line（人類可讀、好除錯）或 MessagePack（效能）；先 JSON。
- 每則訊息含 `v`(協定版本) + `type`。
- **第 1 版線路協定已定稿並凍結**：
  - 雙向管道與重疊 I/O、雙方驗證身分（外掛另驗伺服器的完整性等級）、每則 64 KiB（序列化後）、三種不合規分開處理（只有框幀錯誤連續 32 則才斷線）
  - `hello` 2 秒內必到、`welcome`（外掛不必等）、`ping`（2 秒）、5 秒逾時就斷線、`replay`（重新連上時的重送不算活動）、`subsong`、來源以連線為單位、外掛端的關閉做法。
  - 下表是概要，**欄位與規則以 player-bridge 的實作（`crates/karastella-core` 的 bridge 模組）為準**（例：`position`、`state`、`seek` 的時刻是 `mono_clock_ms`，`state`、`seek` 選填）。

| type | 方向 | 欄位 |
|---|---|---|
| `hello` | adapter→overlay | `v`, `player`(fb2k/aimp/winamp/vlc), `pid` |
| `now_playing` | adapter→overlay | `path`, `title`, `artist`, `album`, `duration_ms`, `tags{}` |
| `position` | adapter→overlay | `pos_ms`, `mono_clock_ms`(本地時鐘戳) |
| `state` | adapter→overlay | `play`/`pause`/`stop` |
| `seek` | adapter→overlay | `pos_ms` |
| `bye` | adapter→overlay | （播放器關閉） |
| `log` | adapter→overlay | 錯誤／警告記錄，由 overlay 經 sandbox 寫入（欄位與長度上限隨線路協定定稿） |
| `welcome` | overlay→adapter | `accepted`、`reason?`、`versions`（取代 `ack`） |
| `ping` | adapter→overlay | 2 秒內沒送過任何訊息就送 |
| `config` | overlay→adapter | 調整上報頻率（第 1 版不送） |

- **協定版本**：`v` 不相容時 overlay 提示升級；adapter 與 overlay 各自獨立可更新。

---

## 3. 位置插值（順暢同步的關鍵）

**使用者觀點**：就算播放器每秒只回報幾次位置，歌詞也要「滑順地」掃光、不卡頓。
**技術觀點**：
- adapter 每 100–250ms 送一次 `position` + 本地單調時鐘戳。
- overlay 在兩次回報間用 `估計位置 = 最近pos + (now_mono - 回報mono) × 速率`（暫停時速率0）插值；收到新 `position` 時平滑校正（避免跳動）。
- `seek`/`state` 立即重置插值基準。
- **逐播放器的預設偏移**：播放器回報的位置和實際放出來的聲音有落差（SP8 錄回聲音量：foobar2000 早 9～10 ms、VLC 早 54～57 ms、AIMP 早約 240 ms），桌面歌詞內建這些值當各播放器的預設偏移，你可以再微調（glossary「播放器預設偏移」）。AIMP 的落差會變（換曲或停止後再播放時 0.5～1 秒、位置只走真實時間的 0.89 倍），VLC 偶爾在第一首開頭那段早約 1.3 秒：M4 另外找更準的位置來源（AIMP 的視覺化回呼時間、VLC 的音訊輸出開始），找不到就在設定畫面寫明這個播放器的同步可能差多少。
- **開始、跳轉、換曲後的第一段**：播放器剛開始輸出時位置會先停一下（foobar2000 最多約 110 ms）；插值以第二則位置為準較穩（SP8）。
- **外掛端的做法**（SP8 驗過）：只會一段一段更新位置的播放器（AIMP、Winamp、VLC），外掛常讀（約 15 ms）、以**值改變的那一刻**當 `mono_clock_ms`；事件（`now_playing`、`state`、`seek`）進佇列時，丟掉在它之前取樣、還沒送出的位置；換曲時短暫的「停止」延後約 150 ms 才報；沒有跳轉事件的播放器以「位置和預期差超過半秒」判斷跳轉。

---

## 4. 歌詞探索（overlay 端，走 sandbox 唯讀）

**使用者觀點**：放哪首歌，就自動找對應歌詞——先找工作目錄裡同名的歌詞（編輯器「快速匯出」寫在這裡，改完馬上看得到），再找音檔同資料夾的同名歌詞、你設定的歌詞資料夾，最後看檔案內嵌歌詞。
**技術觀點**，優先序：

1. **工作目錄**（預設開，可關）：與音檔主檔名相同的 `.lrc`/`.kra`/`.txt`。Studio 與桌面歌詞共用同一個 `[general] workdir`；排第一，才能讓快速匯出的新版本蓋過音檔旁的舊檔（design/studio-ui §2.5）。
2. **Sidecar**：音檔同目錄、同主檔名的 `.lrc`/`.kra`/`.txt`（含 profile 變體）。
3. **設定的歌詞資料夾**：`[discovery].lyric_folders` 內以「檔名 / `artist - title`」比對（可模糊）。
4. **內嵌歌詞**：ID3 `USLT`、FLAC/Vorbis `LYRICS`、foobar 嵌入（M3 讀取；寫回嵌入列 M5）。
5. 命中多個 → 依優先序 + 使用者偏好（系統匣「改選歌詞…」可改選）；找不到 → overlay 容錯（見 overlay §8）。

- **副檔名與比對**：
  - 副檔名＝程式讀得懂的所有格式（`.lrc`、`.kra`、外掛的、`.ass`、`.ssa`、`.vtt`、`.srt`、`.txt`，逐字的在前；第 1、2 層原本寫的 `.lrc`/`.kra`/`.txt` 因此擴大）
  - 完全相符（char-classes §8 的正規化）優先，沒有才模糊比對（去掉括號註記與版本後綴，提示寫「模糊比對」）；歌詞資料夾先建索引、只和索引裡的名稱比（不從標籤拼路徑）；網址、CUE 分軌跳過第 1、2 層
  - 內嵌歌詞另比 `UNSYNCED LYRICS`、`TXXX:LYRICS`，ID3 標成 Latin-1 的 `USLT` 由核心讀原始幀交給編碼偵測，`USLT` 的語言當主軌的語言提示。

- 所有讀取經 `karastella-core::sandbox`（唯讀任意、寫只限工作目錄）。
- 比對正規化：大小寫、全半形、空白、副檔名。
- **子資料夾**：工作目錄只比對最上層的檔案（裡面有批次輸出等子資料夾，往下找會撿到舊的輸出；匯出對話框的「桌面歌詞會找到」提示依此判斷，design/dialogs §3.1）。設定的歌詞資料夾可逐一勾「含子資料夾」（預設不勾；不跟隨捷徑、符號連結與 junction，有數量上限；design/lyrics-ui §3.1）。

---

## 5. 四播放器 adapter 對應（每家取「位置/曲目/tag」的 API）

**使用者觀點**：每個播放器拿資料的方式不同，但都能取得「現在播哪首、第幾毫秒、歌名歌手」。
**技術觀點**：

| 播放器 | 外掛型態/散佈 | 位置 | 曲目/tag | 備註 |
|---|---|---|---|---|
| **foobar2000** | component `.fb2k-component`(C++ SDK) | `play_callback` / `playback_control::playback_get_position` | `metadb_handle` 取 tag | 成熟 SDK，首選打通(M3) |
| **AIMP** | plugin `.dll`(AIMP SDK `IAIMPCore`) | player 事件 + 取位置 API | `IAIMPFileInfo` | SDK 完整 |
| **Winamp** | `gen_` 外掛 `.dll` | `IPC_GETOUTPUTTIME` | `IPC_GETPLAYINGTITLE`/`getfileinfo` | 老 API，注意相容 |
| **VLC** | **原生 interface module**（`--extraintf=karastella`；Lua 擴充無法確認伺服器身分） | 播放清單目前輸入的 `time` 變數（約 250 ms 跳一次） | `input_item_Get*`（VLC 配置的字串用 VLC 的 CRT 釋放） | **同時是非 Windows 路徑驗證**；Linux 版是同一份原始碼（`adapters/vlc/`），macOS 另建一份（Q1） |

- 授權：VLC adapter 走 LGPL/GPL 相容；FB2K/AIMP/Winamp 依各自 SDK 條款。
- 各 adapter 為薄殼：偵測曲目變更 → `now_playing`；定時 → `position`；播放狀態 → `state`。

---

## 6. 多來源仲裁

- 多個 adapter 同時連線 → overlay 以**最近一次開始播放（`state` 變成 `play`）或換曲（`now_playing`）的播放器**為作用來源；`position` 不算——播放中的外掛每 100–250 ms 都送一次，算進去的話，兩個播放器同時播放時來源會來回切換。使用者可在設定指定播放器。
- 某 adapter `bye`/逾時 → 從作用來源移除（逾時＝5 秒沒收到任何訊息，斷線並釋出名額）。
  - 換到的來源沒有曲目（或沒有其他來源）時，桌面歌詞清掉前一個來源的歌，照「播放器關閉」顯示（design/lyrics-ui §5）；它開始放歌時照一般換曲處理。
- **重新連上時的重送**帶 `replay:true`，不算活動（桌面歌詞重開時所有外掛同時重連，不會搶走來源）；來源以連線（作業系統回報的 pid）為單位，同名的播放器加序號。
- **重新連上時**，adapter 重送目前曲目與播放狀態（`now_playing`＋`state`），overlay 才能立刻恢復顯示（design/lyrics-ui §5）。

---

## 7. 安全與失敗處理

| 項目 | 處置 |
|---|---|
| adapter 權限 | 只送 metadata+位置，**不讀寫歌詞檔、不寫 log 檔**；自身設定寫到播放器指定的設定位置（各播放器慣例） |
| adapter 內部錯誤 | 回呼例外防護；錯誤交 overlay 記錄（細節見表後） |
| pipe 被佔/overlay 未開 | adapter 靜默重試；不影響播放器 |
| 惡意/異常訊息 | overlay 驗證 schema + 版本，丟棄非法 |
| 路徑外洩 | overlay 端 sandbox 控制檔案存取 |
| 播放器崩潰 | adapter 隨之結束；overlay idle |
| 外掛端卡住或關閉 | 讀寫都用重疊 I/O、每次都有期限；關閉時取消 I/O、最多等 300 ms，等不到就刻意不釋放並釘住模組；每個回呼都包例外防護 |

「adapter 內部錯誤」的處置：

- 回呼例外防護（見 robustness-and-safety.md §3）
- 錯誤以 `log` 訊息交 overlay 記錄，有主控台的播放器（foobar2000、VLC）另外輸出一份
- overlay 未連線時只輸出到主控台（若有），不自行寫檔

---

## 8. 測試（缺口防呆）
- [x] 每家 adapter：曲目切換、暫停/續播、seek、關閉 四情境上報正確
- [x] 位置插值在低回報率下仍順暢、seek 不跳
- [x] 歌詞探索四層優先序命中測試（工作目錄→sidecar→資料夾→內嵌；關閉工作目錄後改從 sidecar 起）
- [x] 多播放器並存仲裁（兩個播放器同時播放數分鐘，來源不來回切換）
- [x] 協定版本不相容提示
- [x] adapter 錯誤經 `log` 訊息送達 overlay 並記錄；overlay 未連線時 adapter 不寫檔、不影響播放器

補充：

- **四個外掛的做法**：Winamp 用輪詢；VLC 是原生 module，只支援 3.0.x；AIMP 照它的事件。
- **`position` 可以帶 `rate`**（播放速率，選填）：速率改變時立刻送；舊版的桌面歌詞收到會略過。
- **各播放器的預設偏移**（毫秒，補回報的位置和實際聽到之間的固定落差）：`fb2k` +9、`vlc` +55、`winamp` −2、`aimp` +240。AIMP 回報的位置固定比聽到的早約 240 ms，跳轉、從頭開始、換曲都一樣。
