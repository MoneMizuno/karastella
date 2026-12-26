# 擴充框架與格式外掛（WebAssembly）

> 格式外掛的 drop-in 介面與契約（WebAssembly）；設定見 settings.md。
> 對應 M1。雙重視角（使用者觀點／技術觀點）。
> **狀態：已確認**（外掛採用 WebAssembly，權限從零開始給；決定見 §2.11）。§3 的設定 schema 由 settings.md 取代。

---

## 1. 擴充框架（公開的「怎麼掛一種格式」）

**使用者觀點**：除了內建的標準/公認格式，程式留了一個「插槽」——把一個格式外掛丟進 `extensions/` 資料夾，就能多支援一種歌詞格式，不用改主程式。內建不支援的第三方格式，就是用這個插槽支援；程式本身只附範例外掛。

**技術觀點**：
- **載入方式**：啟動時掃 `extensions/`（與設定的搜尋路徑）底下的外掛資料夾，先讀描述檔列出外掛，再於背景讀取外掛的 Wasm 模組並編譯（契約見 §2）。
- **公開倉庫附**：框架介面 + 一個 **範例/模板外掛**（教學用的簡單格式），讓開發者照抄。**不含**其他格式外掛。
- **其他外掛**：自行建置後放進自己的 `extensions/` 即可。
- 外掛宣告（描述檔，§2.2）：`id`、格式的副檔名與讀寫能力、往返等級、API 版本、外掛自己的讀寫選項；`sniff` 由外掛的函式實作（§2.3）。一個外掛可以提供好幾種格式（X-2）。
- **sniff 的分數**（formats/README §7.1–§7.3）：
  - 外掛的 sniff 和內建 reader 收到一樣的原始位元組（檔案開頭最多 65,536 位元組）與副檔名（內建 reader 另外先解碼、切行，formats/README §7.1），回傳 0～1 的內容分數（Wasm 介面上是千分比整數 0～1000，§2.3；框架在實作上一律以千分比整數比較，同分才判得清楚）。
  - 副檔名加分由框架統一加（宣告的副檔名，最多 0.1），外掛自己不加。
  - 內建格式的總分最多 0.9、外掛最多 1：外掛認得自己的特徵（例：特定的標頭）時應回 0.95 以上，才蓋得過內建格式——同分時內建優先，外掛之間照 FormatId。
  - 最高分低於 0.5 就是認不出（`format.unknown`；看起來是需要外掛的格式而沒有已安裝的外掛認得時，另附 `format.plugin_required`，formats/README §7.4）。
- **外掛與核心以 JSON 交換 IR**（ir-reference §11）：
  - 外掛 reader 回傳 `ir.schema.json` 的 `read_output`（{ document, diagnostics? }），核心驗證後才收下；違反 Schema 或結構規則（ir-reference §6.1）就整份拒收並給 `plugin.invalid_output`，不替外掛修補。
  - format_attrs 的 `reading_raw`、`reading_raw_basis` 保留給辨識（authoring-conventions §6.5）：外掛 reader 的輸出有這兩個鍵時，核心剝掉並給 `plugin.reserved_attr`（錯誤；ir-reference §6.3、§9）——format_attrs 的鍵本來不限，這不是結構錯誤，所以不整份拒收。
  - 外掛 writer 的輸入輸出外殼見 §2.5。
- 安全：外掛是 WebAssembly 模組，**沒有任何權限**（不給任何匯入：不能開檔、連網、啟動行程、讀時間或環境變數），碰不到主程式的記憶體；計算量、記憶體、輸出都有上限，出錯只讓那一次呼叫失敗（§2.3、§2.6）。
- **外掛描述檔**（design/dialogs §9）：每個外掛旁有一個描述檔，不必載入外掛（不執行它的程式碼）就能列出名稱、格式、版本；描述檔是外部資料，先驗證格式與大小上限；描述檔的版本與載入時的版本握手不一致就拒載。**停用的外掛不載入**。檔名與欄位見 §2.2。
- **搜尋路徑**：預設 `extensions`（相對於程式資料夾）；可另加位置，但**和工作目錄不能互相包含**（工作目錄是歌詞檔進出的地方，不放可執行的程式碼；sandbox-paths §3.5）；新增時說明外掛在沒有權限的環境裡執行，但它讀到的歌詞內容由它轉換，仍只加你信任的。
- **出錯的處理**：外掛在 Wasm 裡執行，編譯或執行出錯都只讓那一次失敗（§2.6），程式不會因此結束；所以不做「載入中」記號與安全模式（W-1，§2.7）。外掛連續出錯時由斷路器暫停（§2.6），Studio 在「擴充外掛…」標出，桌面歌詞通知一次（design/dialogs §9、design/lyrics-ui §5）。

外掛模組的匯出見 §2.3。

---

## 2. 格式外掛的契約（WebAssembly）

> 外掛採用 WebAssembly（外掛不能一載入就取得使用者帳號的全部權限；權限要從零開始給）。實作在 `crates/karastella-plugin-runtime`；決定見 §2.11（W-1～W-3）與 X-2～X-7（X-1 的輔助行程改成 W-1）。

**使用者觀點**：外掛只做一件事——「檔案內容 → 歌詞資料」與「歌詞資料 → 檔案內容」。外掛是 WebAssembly 程式，在一個**沒有任何權限**的封閉環境裡執行：不能開你的檔案、不能連網、不能啟動別的程式、看不到時間與環境變數，也碰不到 Karastella 自己的記憶體。程式把讀到的內容交給外掛、把外掛交回來的結果檢查過才用；外掛寫壞了、卡住或一直要記憶體，只會讓那一次讀寫失敗，Studio 和桌面歌詞照常運作。一份外掛檔在 Windows、macOS、Linux 都能用。

**技術觀點**：

### 2.1 外掛的組成與載入

- 一個外掛是 `extensions/`（或你加的搜尋路徑）底下的**一個資料夾**，資料夾名稱就是外掛 id（ir-reference §4.9：小寫英數字開頭，可含 `.` `_` `-`，最長 64 字）。**一個外掛可以提供好幾種格式**（X-2），各有格式 id（小寫英數字開頭，可含 `_` `-`，最長 32 字；同一個外掛裡不重複）。FormatId 是 `ext:<外掛 id>:<格式 id>`。資料夾裡有：
  - **描述檔** `karastella-plugin.toml`（§2.2）；
  - **Wasm 模組**：描述檔 `module` 指定的檔名（副檔名 `.wasm`），所有平台共用。
- **只在外掛資料夾裡找**：`module` 只能是單純的檔名（不含 `/`、`\`、`..`、磁碟代號、`:`，結尾是 `.wasm`），否則拒載（`plugin.bad_descriptor`，rule `module`）；外掛資料夾本身、描述檔、模組是連結時不跟（sandbox-paths 的連結規則），拒載（rule `link`）。
- **衝突**：外掛 id 和資料夾名稱不同 → 拒載（rule `id_mismatch`）；同一個 id 出現在兩個搜尋路徑 → 用排前面的，其餘列為「重複而略過」（`plugin.duplicate`）。
- **模組檔的大小**：最多 64 MB（`plugins::MAX_MODULE_BYTES`；超過 → `plugin.load_failed`，`reason`＝`invalid`）。描述檔指定的模組檔不存在或不是一般的檔 → 拒載（rule `module`）。
- **什麼時候載入**：啟動時先讀取描述檔（不執行外掛），接著在一條背景執行緒依序讀模組、編譯、檢查（§2.3）；要 sniff、讀或寫而那個外掛還沒編好時，等它編好（PV-575）。裝了外掛之後，認格式時每個外掛都要用到；等到開第一個檔才編譯的話，畫面會停住幾百毫秒。命令列不在背景編譯，第一次用到時才編。編好的模組留在記憶體裡到程式結束；**不把編好的機器碼存檔再載入**（載入預先編好的機器碼等於信任那個檔，§2.10 第 6 項）。實測編譯一個外掛約 0.05～0.12 秒、每次呼叫約 0.03～0.06 毫秒（spike）。停用的外掛不讀模組。

### 2.2 描述檔 `karastella-plugin.toml`

> 改名（docs/design/branding.md）：描述檔名由 `kotonoha-plugin.toml` 改為 `karastella-plugin.toml`，**只認新名**（不讀舊名）。之前做的外掛把描述檔改名即可，內容不變。

不載入外掛就能讀（design/dialogs §9）。是外部資料：先檢查大小（上限 65,536 位元組）、再照下面的欄位驗證，有任何一條不合就拒載（`plugin.bad_descriptor`，args 加 `rule`）。

```toml
descriptor_version = 1            # 描述檔格式的版本；本程式認得 1
id = "example-format"             # 等於資料夾名稱
name = "Example Format"           # 顯示名稱（外部字串，顯示前照 dialogs §1 的規則處理）
version = "1.2.0"                 # 外掛自己的版本（只顯示，不比較）
api_version = 1                   # 外掛介面的版本；要等於本程式的版本，也要等於模組 koto_api_version() 回的值
license = "MIT"                   # 只顯示（選填）
module = "example.wasm"           # Wasm 模組的檔名（外掛資料夾裡；所有平台共用）

[[formats]]                       # 一種格式一個表；最多 16 種
id = "example"                    # 格式 id；FormatId 是 ext:example-format:example
name = "Example lyrics"
extensions = ["exl"]              # 副檔名（小寫、不含點）；sniff 的副檔名加分照這裡（§1、formats/README §7.2）；寫出時用第一個
read = true
write = true
roundtrip = "semantic"            # 宣告的往返等級：lossless | semantic | lossy（ir-reference §10）
output = "text"                   # text | bytes（X-5；text 時編碼、BOM、換行由本程式做）；預設 text
offset_tag = false                # 這個格式有沒有偏移標籤（沒有時本程式一律先換算偏移，§2.5）；預設 false

[[formats.options]]               # 這種格式自己的讀寫選項（例：duration 型格式的數字解讀；ir-reference §9 的「外掛的解讀選項」）
key = "unit"                      # 小寫英數字與 _，開頭是字母
for = "read"                      # read | write；同一個 key 可以讀寫各宣告一次
type = "enum"                     # bool | enum | int
values = ["ms", "cs"]             # enum 的值
default = "ms"                    # 型別要和 type 相符；enum 要在 values 裡；int 要在 min～max 裡
# min = 0, max = 100              # int 才有，兩個都必填
label = { zh-Hant-TW = "時間單位", ja = "時間の単位", en = "Time unit" }
```

- **封閉**：欄位與值的範圍都是封閉的，不認得的鍵拒載。`descriptor_version` 大於本程式認得的最大值時拒載（rule `version`）；小於等於時照那一版的欄位讀（之後的版本只新增選填欄位）。`read` 與 `write` 不能都是 `false`；`write = true` 時要有副檔名。
- **上限**（字數以 Unicode 純量值計）：

| 欄位 | 上限 |
|---|---|
| `name`、`label` 的每個值 | 100 字 |
| `version` | 32 字 |
| `license` | 64 字 |
| `module` | 255 字 |
| `formats` | 16 個；`id` 1～32 字，同一個外掛裡不重複 |
| `extensions` | 16 個，每個 1～16 個 `[a-z0-9]` |
| 每種格式的 `options` | 32 個 |
| `key` | 32 字 |
| `values` | 32 個，每個 1～32 個 `[a-z0-9_]` |
| `int` 的 `min`、`max` | −2³¹～2³¹−1，`min` ≤ `max` |

- **`rule` 的值**（diagnostics §6.2）：`size`、`toml`、`unknown_key`、`missing`、`type`、`range`、`version`、`id_mismatch`、`duplicate_format`、`module`、`link`。
- **label 的語言**：鍵和 `[general] ui_language` 的值相同（`zh-Hant-TW`、`ja`、`en`）。沒有目前語言的 label 時用 `en`，再沒有就用 `key`。
- **選項放在介面的哪裡**（X-7）：寫選項在匯出對話框「選項隨格式變化」的那一區（design/dialogs §3.1）；讀選項在「以指定方式重新開啟」選了這個外掛格式時出現；選項「外掛」頁可改兩者的預設值（存在 `[plugins.options."<FormatId>".read]`、`.write]`，settings §8.12）；外掛選項的欄位標籤不帶助記符。CLI 用 `--plugin-option read.<key>=<值>`、`write.<key>=<值>`。

### 2.3 Wasm 模組的介面

外掛是一個 WebAssembly 核心模組（core module，不是 component）。**模組不能有任何匯入**——本程式不提供 WASI，也不提供任何主程式的函式；有匯入就拒載（`plugin.load_failed`，`reason`＝`imports`，細節列出匯入的名稱）。這是「外掛沒有任何權限」的根據：外掛能做的只有計算，和讀寫自己的線性記憶體。

模組要匯出：

| 匯出 | 型別 | 內容 |
|---|---|---|
| `memory` | 線性記憶體 | 主程式放輸入、讀輸出的地方 |
| `koto_api_version` | `() -> i32` | 外掛介面的版本（目前 1） |
| `koto_alloc` | `(len: i32) -> i32` | 配置 `len` 位元組，回傳位置；主程式把輸入寫在那裡 |
| `koto_sniff` | `(fmt, fmt_len, head, head_len, ext, ext_len) -> i32` | 內容分數，千分比 0～1000 |
| `koto_read` | `(fmt, fmt_len, data, data_len, input, input_len) -> i32` | 0＝成功（輸出是 `read_output`）、1＝外掛自己的錯誤（輸出是 `{ "message": "…" }` 或空的） |
| `koto_write` | `(fmt, fmt_len, input, input_len) -> i32` | 同上（輸出是 `write_output`） |
| `koto_output_ptr`、`koto_output_len` | `() -> i32` | 最近一次 `koto_read`、`koto_write` 的輸出位置與長度 |

- `fmt` 是格式 id（不含 `ext:<外掛 id>:`），`ext` 是小寫、不含點的副檔名，都是 UTF-8；`head` 是檔案開頭最多 65,536 位元組；`data` 是整個檔案；`input` 是 `read_input`／`write_input` 的 JSON（UTF-8）。長度都是位元組數，字串不以 NUL 結尾。
- 輸出是 UTF-8 的 JSON、不帶 BOM。
- **握手**：編譯後檢查「沒有匯入」「匯出齊全、型別相符」，再呼叫 `koto_api_version()`：它、描述檔的 `api_version`、本程式的版本三者都相同才能用，否則拒載（`plugin.api_mismatch`，`source`＝`export`、`descriptor`）。
- **外掛在一次呼叫裡可以做任何計算**，但只能用自己的記憶體；它自己的 `unsafe`（例：Rust 的範例讀主程式放進來的輸入）寫錯了，也只會讓這一次呼叫失敗。

### 2.4 讀

- 本程式先照讀檔的資源上限檢查檔案大小（`[limits] file_mb`；robustness-and-safety §4），才交給外掛。
- **`read_input`**（新的 Schema 定義）＝{ `host`, `plugin` }：
  - `host.encoding`：本程式的編碼決定（encoding-detection §3.1）：{ `label`（WHATWG 標籤）、`method`（決定的方式）、`level`?（級距）、`bom_len`（去掉的 BOM 位元組數）}。外掛可以照用（從 `bom_len` 之後照 `label` 解碼），也可以自己解碼（encoding-detection §3.6）。
  - `host.lang_hint`?：語言提示（容器提供時）。
  - `host.artist_separators`：演唱者分隔符（`[metadata] artist_separators`）。
  - `plugin`：這個格式的讀選項，本程式照描述檔補齊預設值（一律是物件，沒有選項時是 `{}`）。
- **`read_output`**（既有，{ document, diagnostics? }）：本程式照 ir.schema.json 與 ir-reference §6.1 驗證，不合就整份拒收（`plugin.invalid_output`）；`reading_raw`、`reading_raw_basis` 剝掉（`plugin.reserved_attr`）。另加：
  - **大小與結構**：JSON 最大 256 MB，超過 → rule `size`；巢狀深度最多 64 層、同一個物件裡重複的鍵 → rule `schema`。
  - **資源上限**：文件的行數、單位數照 `[limits] lines`、`units` 檢查，超過照內建 reader 的 `limit.*`（ReadError）。
  - **診斷數量**：同一個代碼超過 `[limits] diagnostics_per_code` 時照 formats/README §5.2 截斷（`diag.truncated`），不拒收。
  - **SourceInfo 的分工**：
    - 外掛只填 `encoding`、`bom`、`newline`、`final_newline`、`decimals`（沒有就不填），以及 `options` 裡外掛自己記的事實（鍵以 `ext.` 開頭；其他鍵 → rule `source`）。
    - `format`、`sha256`、`file_name`、`stored_as`、`unedited`、`encoding_confidence` 由本程式覆寫（外掛填了也不用，不拒收）。
    - 本程式把這次用的讀選項記成 `options` 的 `plugin.<key>`（寫回時照同一種解讀，ir-reference §4.9）。
  - **編碼**：外掛照用本程式的決定時，編碼診斷（encoding-detection §6）由本程式給；外掛自己解碼時由外掛給，`encoding` 照 encoding-detection §3.6 驗證（rule `encoding`）。
- **全函式**（ir-reference §9）：外掛的 `koto_read` 對任何位元組都要回 0 與 IR＋診斷。回 1、執行出錯、用完計算量或記憶體是外掛自己的失敗（X-3：`plugin.read_failed`，ReadError，args `reason`，§2.6）；回 1 時的訊息只放在詳細資訊。
- **可重現**：同一份位元組、同樣的 `read_input`，結果（含識別碼）要相同（ir-reference §8），「這首記住的設定」才對得回去。每次呼叫都是新的實例（§2.6），外掛沒有辦法依賴先前的呼叫；計算本身仍要可重現（不得自己弄出亂數）。
- **診斷的代碼**：照 diagnostics §2.4——表中的讀檔代碼（嚴重度與選句值照表）與外掛自訂的 `ext.<名稱>`（兩段；不同外掛同名不衝突，畫面上連同外掛名稱顯示）。首版 `ext.*` 只顯示代碼與英文訊息，翻譯檔之後的 `descriptor_version` 再定。不合 → rule `diagnostic`。
- 讀完之後的辨識（自動分軌、前綴等）照常由本程式做，外掛不做。

### 2.5 寫

- **本程式先做的**：
  - 偏移選了「換算進時間」，或描述檔 `offset_tag = false`：本程式先把偏移換算進時間，再交給外掛；出現負值時給 `write.negative_time`（WriteError），不呼叫外掛。
  - 最後一個字的上限、各格式共通的推算照 ir-reference §5.2，本程式把結果放在 `host.last_word_cap_ms` 給外掛自己用（duration 型格式要算長度）。
- **`write_input`**（新的 Schema 定義）＝{ `document`, `host`, `plugin` }：
  - `document`：IR。
  - `host`：和格式無關的寫檔選項，鍵名與值照 settings §8.2：
    - `reading_output`、`reading_bracket`、`dual_fold`、`translation`、`translation_tracks`（這次要輸出的翻譯軌的識別碼陣列；每次匯出選，不存設定）、`simultaneous`、`singer_prefix`、`emphasis_bold`、`offset`（本程式已換算時固定是 `apply`，外掛不再處理偏移）、`last_word_cap_ms`。
    - LRC 系列專用（小數位數、行尾守護空格、行尾空白）與字幕格式專用的選項不給。
    - `output = "text"` 時編碼、BOM、換行也不給（本程式做）；`output = "bytes"` 時加 `encoding`、`bom`、`newline`。
  - `plugin`：這個格式的寫選項，本程式補齊預設值。寫選項和某個讀選項同名時，預設是讀入時記下的 `plugin.<key>`（照同一種解讀寫回）。
- **`write_output`**（新的 Schema 定義），二選一：
  - 成功：{ `files`, `losses`?, `notices`?, `lines`? }
    - `files`：[{ `role`：`main`｜`translation`，`track`?：翻譯檔對應的軌的識別碼，`text`（`output = "text"`）或 `bytes`（`output = "bytes"`，Base64）}]。恰好一個 `main`；`translation` 只在 `host.translation` 是 `separate` 時出現，每條 `translation_tracks` 最多一個。副檔名用描述檔 `extensions` 的第一個，另存的翻譯檔照 lrc-family §7.5 的檔名規則由本程式命名。
    - `text`：UTF-8 字串，換行只用 `\n`（有 `\r` → rule `write_output`）；本程式照寫檔選項做編碼、BOM、換行，寫不出的字列入 `loss.encoding`（和內建格式同一套）。
    - `bytes`：RFC 4648 §4 的標準 Base64，要有補齊的 `=`，不能有空白或換行；解碼失敗 → rule `write_output`。
    - `losses`：[{ `code`, `positions` }]。`code` 是 formats/README §8.3 的 `loss.*` 或 `ext.<名稱>`（diagnostics §2.4）；`positions` 是 IR 位置（新 Schema 定義 `ir_location`：`track`、`line`、`word`、`reading`、`segment`、`tag`，同 diagnostic.at 但不含 `src_*`）。數量（`count`）、排序與去重由本程式做（diagnostics §2.5）。
    - `lines`（選填，W-4；讀回時照順序對，W-5）：主檔每一個寫出的實體行來自 IR 的哪一行、寫成什麼角色——[{ `row`（主檔的第幾個實體行，從 1 起，照 `\n` 切）, `line`（IR 行的識別碼）, `role`：`main`｜`reading`（假名行）｜`translation`｜`romanization` }]，只列歌詞的行。
      - 本程式用它做模擬讀回（formats/README §8.4），和內建格式的 writer 記下的實體行來源同一套比法；沒給時提示讀回沒有核對（`export.readback_unchecked`）。
      - `row` 超出主檔的行數、重複，或 `line` 不在文件裡 → rule `write_output`；數量照 `positions` 的上限。
    - `notices`：Diagnostic 的結構，嚴重度固定 `info`。代碼可以用 `ext.<名稱>`，或本程式的 `export.*` 裡「寫檔」產生的那些（diagnostics §5.10 表中「產生於」是「寫檔」的列）；本程式自己的流程產生的（`export.reopen_*`、`export.readback_*`、`export.record_not_transferred`、`export.extension_mismatch`）不行。同一個代碼在每個輸出檔最多一條（diagnostics §8）；`file` 參數由本程式填。
  - 違反政策：{ `error`：{ `code`：`write.out_of_range`，`positions` } }（X-4）——格式寫不了的時間範圍由外掛判斷、本程式驗證位置後轉成 WriteError。負值已在本程式先擋（上面第一點），外掛不回 `write.negative_time`。
  - 不合規（Schema、上限、代碼）：整份拒收，給 `write.plugin_failed`（WriteError，`reason`＝`invalid_output`，`rule` 同 §2.4；X-3）。
- **上限**：`write_output` 的 JSON 最大 64 MB；每個輸出檔（解碼、編碼後）不超過 `[limits] file_mb`（寫出去要讀得回來）；`positions` 的總數不超過 `[limits] units`；`notices` 最多 256 條。超過 → rule `size`。
- **本程式接著做**（照內建格式的規定）：
  - 寫出後的偵測（README §8.5）：對每個輸出檔跑**完整的** sniffer（所有格式都打分），不是只問外掛自己。
  - 模擬讀回（README §8.4）：用外掛的 read 讀回、跑同一套辨識。外掛在這一步出錯或用完計算量，照「模擬讀回做不完」處理（`export.readback_unchecked`，`stage`＝`incomplete`）。計算量和機器快慢無關（W-2），所以結果仍然只由輸入決定；只有 30 秒的牆鐘保險觸發時例外。
- **原檔位元組捷徑**（ir-reference §9）：讀入來源是同一個外掛格式、SourceInfo.unedited 是 true、本程式的寫檔選項都和讀入時的寫法相同，而且外掛的每個寫選項都等於上面算出的預設時，直接寫原檔位元組，不呼叫外掛。

### 2.6 隔離與上限

- **沒有任何權限**：沒有匯入（§2.3）；外掛的線性記憶體有界限檢查，拿不到主程式的記憶體。執行環境是 Wasmtime（Bytecode Alliance；Apache-2.0 加 LLVM 例外），只開必要的功能（`cranelift`、`runtime`、`std`），**不開編譯快取**（它會寫進使用者資料夾）。
- **每次呼叫都是新的實例**：每次 sniff、read、write 都建新的 `Store` 與實例，呼叫結束整個丟掉。呼叫之間不留狀態，所以結果只由輸入決定（§2.4 的可重現），外掛也不必釋放記憶體。
- **上限**（W-2）：
  - **計算量**：每次呼叫可用的 fuel（Wasmtime 的計算量單位，和機器快慢無關，同一份輸入在每台電腦結果相同）。預設讀寫 20 億、sniff 5,000 萬，`[plugins] call_budget`、`sniff_budget`（單位百萬；範圍見 settings §8.12）。用完 → `reason`＝`timeout`。
  - **時間（保險）**：每次呼叫最多約 30 秒牆鐘時間（epoch interruption，以秒為單位檢查），只防計算量量不到的情況。超過 → `reason`＝`timeout`。
  - **記憶體**：外掛的線性記憶體最多 `[plugins] memory_limit_mb`（W-3，預設 256 MB，範圍 64～1024）；要再多時配置失敗，這一次呼叫就算失敗 → `reason`＝`out_of_memory`（外掛自己吞掉失敗、照樣回來的也一樣）。
  - **載入（編譯）**：模組檔最大 64 MB，只收二進位的 Wasm（不收文字格式）；編譯本身**不受計算量與時間的上限管**（Wasmtime 沒有這種限制），所以刻意做大的模組可能要編很久；它在背景編譯，不影響還沒用到外掛的操作。
  - **呼叫堆疊**：1 MB；無窮遞迴 → `reason`＝`crashed`。
  - **輸出**：`read_output` 最大 256 MB、`write_output` 最大 64 MB；位置或長度超出外掛的記憶體 → `rule`＝`size` 或 `schema`。
- **失敗的對應**（X-3）：
  - 外掛回 1 → `reason`＝`error`（訊息最長 4,096 位元組，在 UTF-8 字元邊界截斷，只放在詳細資訊，不當指令）；執行出錯（存取越界、`unreachable`、堆疊用完）→ `crashed`；計算量或時間用完 → `timeout`；記憶體超過 → `out_of_memory`。
  - 讀是 `plugin.read_failed`（ReadError），寫是 `write.plugin_failed`（WriteError）。
  - sniff 失敗或回超過 1000 → 那一次算 0 分，每次執行每個外掛記一次（`plugin.sniff_failed`）。
- **斷路器**：同一次執行中，同一個外掛連續 3 次 `crashed` 或 `timeout`，這次執行就不再用它（`plugin.suspended`，通知一次）；重新啟動程式或在「擴充外掛…」按「重試」才恢復。批次轉換因此不會一直重試同一個壞外掛。
- **執行緒**：同一個外掛的呼叫可以同時進行（每次呼叫各自一個實例，互不影響）；Wasm 外掛自己沒有執行緒。

### 2.7 外掛在哪裡執行（W-1）

- **在本程式的行程裡執行**（Studio、桌面歌詞、CLI 各自；W-1）。隔離靠 §2.6：外掛沒有權限、碰不到主程式的記憶體、出錯只讓那一次呼叫失敗。
- 編譯與執行外掛都不會讓程式結束，所以不做輔助行程，§1 的「載入中」記號與安全模式也不需要（原本的 `plugin.load_crashed` 拿掉）。萬一執行環境本身出錯（Rust 的 panic），本程式在呼叫外掛的地方攔下，當成那一次 `crashed`。
- **列 M6 再評估**：再加一道作業系統的防線——外掛在獨立的輔助行程 `karastella-plugin-host` 裡執行，輔助行程用作業系統的低權限啟動（Windows：低完整性等級＋Job Object；Linux：Landlock；macOS：禁止寫入的沙箱設定），連 Wasmtime 本身有錯時也改不了你的檔案。代價：每個平台的做法不同，要另外寫平台程式碼（含一小段 `unsafe` 的系統呼叫），多一個行程。

### 2.8 範例外掛與建置的界線

- 公開倉庫附兩個範例，都實作同一個教學用的自造格式（Example lyrics，`.exl`：第一行 `#EXL`，之後每行 `分:秒.百分秒|歌詞`），各有建置方式；`cargo xtask check` 建置兩者，`karastella-plugin-runtime` 的測試對兩者跑完整的偵測、讀、核心驗收、寫：
  - `examples/plugin-rust/`：Rust，編成 `wasm32-unknown-unknown`（`crate-type = ["cdylib"]`，release 用 `panic = "abort"`）；用標準函式庫與 serde_json，編出來仍然沒有任何匯入（125 KB）。
  - `examples/plugin-c/`：C，freestanding（不用 C 標準函式庫），用 wasi-sdk 的 clang 以 `--target=wasm32 -nostdlib` 編成沒有匯入的模組（45 KB）；附小型配置器、JSON 讀取器、JSON 字串跳脫與 UTF-8 檢查。
  - 兩者寫出時都示範完整的回報：`.exl` 裝不下的東西照 formats/README §8.3 列進 `losses`（檔頭標籤、其他軌、逐字時間與單位的切分、單位與行的結束、讀音、捨入、沒有時間的行等，附 IR 位置），100 分以後的時間回 `write.out_of_range`（§2.5 X-4），並給 `lines`（W-4）。`roundtrip` 因此不把列出的部分當成不同（`karastella-cli` 的 `example_plugins_list_what_they_cannot_write` 測試）。
  - 標頭檔與範例用 MIT-0 授權（不必附授權聲明，不影響外掛自己的授權）。
- 建置的檢查：外掛輸出資料夾裡只能有範例外掛（`cargo xtask check` 的 `public-plugins`）。

### 2.9 新代碼與 Schema 定義

- **diagnostics**：
  - `plugin.load_failed` 的 `reason` 改成 `invalid`（不是合法的 Wasm）、`imports`（有匯入）、`exports`（匯出不齊或型別不對）。
  - `plugin.api_mismatch` 的 `source` 拿掉 `struct`；`plugin.read_failed`／`write.plugin_failed` 的 `reason` 不變；`plugin.bad_descriptor` 的 `rule` 把 `library` 換成 `module`。
  - `plugin.load_crashed` 拿掉（W-1）。
- **ir.schema.json**：`read_input`、`write_input`、`write_output`、`ir_location` 不變。
- **settings** §8.12：`call_timeout_ms`、`sniff_timeout_ms` 換成 `call_budget`、`sniff_budget`（W-2）；`memory_limit_mb` 預設 256、範圍 64～1024（W-3）。
- **formats/README** §8.4：外掛的模擬讀回改用計算量上限，「不計時」的例外改成只剩 30 秒的牆鐘保險（W-2）。
- **design/dialogs** §9、**lyrics-ui** §5：「載入時當掉」的說法改成「外掛連續出錯」；dialogs 的「外掛當掉後的詢問」拿掉（W-1）。
- **sandbox-paths**：外掛完全不經沙箱閘門（它沒有任何 I/O）；記在 §4 的說明裡。

### 2.10 依原則決定的

| # | 定了什麼 | 理由 |
|---|---|---|
| 1 | 外掛是「位元組 ↔ IR 的 JSON」的純轉換，**不給任何匯入** | 外掛沒有理由碰檔案、網路或時間；不給就不必擔心給錯 |
| 2 | 一個介面版本、不做相容層；之後只新增選填的匯出 | 首版只有範例外掛與自用的外掛 |
| 3 | 描述檔用 TOML、欄位封閉、每個欄位有上限 | 和 `karastella.toml`、`skin.toml` 一致；封閉才能在不執行外掛的情況下完整驗證 |
| 4 | 外掛不做讀完之後的辨識、寫出後的偵測與模擬讀回；偏移的換算與負值檢查也由本程式做 | 這些規則全程式要一致；外掛只管格式本身 |
| 5 | 每次呼叫都是新的實例 | 呼叫之間不留狀態，結果可重現，外掛也不必管記憶體的釋放 |
| 6 | 不快取編好的機器碼，每次執行從 `.wasm` 編譯 | 載入預先編好的機器碼要信任那個檔（Wasmtime 把它標成不安全的操作）；編譯只要約 0.1 秒 |
| 7 | 斷路器：連續 3 次出錯或超時就這次執行不用 | 避免批次轉換時一直重試同一個壞外掛 |
| 8 | 外掛的 SourceInfo 只填檔案的事實，識別類欄位由本程式覆寫 | 「這首記住的設定」與記住的編碼靠這些欄位對回，不能讓外掛填錯 |
| 9 | 模組檔最大 64 MB | 範例外掛 26～100 KB；上限防止讀進異常大的檔 |
| 10 | 外掛照用本程式的編碼決定（SourceInfo.encoding 沒填或和決定相同）時，本程式補上 `encoding`、`encoding_confidence`、沒填的 `bom`，並給編碼的診斷 | 寫回時沿用同一個編碼；和內建格式一致 |
| 11 | 外掛寫出的文字有寫不出的字時，`loss.encoding` 只有字數、沒有位置 | 外掛的文字對不回 IR 的位置；字數仍然照實列出 |
| 12 | 外掛的 `notices` 沒帶 `file` 時，本程式填 0（主檔） | §2.5 要求 `file` 由本程式填；外掛的提示是整次寫出的 |
| 13 | 外掛載不進來時，讀和寫回 `plugin.load_failed`（當成 ReadError／WriteError 的代碼） | 這種情況外掛根本沒有執行，不是 `plugin.read_failed` |
| 14 | 外掛格式在讀完之後的辨識改了文件時，不走原檔位元組捷徑（CLI 比較辨識前後的文件） | 外掛格式的捷徑看不出辨識做了什麼；只有文件完全沒變才寫原檔 |

### 2.11 決定

**設計決定（X-2 採用 B，其餘採用建議）**——改成 Wasm 之後仍然有效的：

| # | 問題 | 決定 |
|---|---|---|
| X-2 | 一個外掛能不能提供好幾種格式 | 可以；FormatId＝`ext:<外掛 id>:<格式 id>` |
| X-3 | 外掛自己失敗的代碼 | `plugin.read_failed`（ReadError）、`write.plugin_failed`（WriteError），原因在 `reason` |
| X-4 | 時間超出外掛格式的範圍 | 外掛在 `write_output` 回 `write.out_of_range` 與位置 |
| X-5 | 外掛寫出文字還是位元組 | 文字（`output = "bytes"` 才給位元組） |
| X-6 | 偵測格式時問不問外掛 | 每次都問所有啟用的外掛（改成行程內執行後成本更低） |
| X-7 | 外掛的讀選項放在哪裡 | 「以指定方式重新開啟」選了外掛格式時出現；選項「外掛」頁改預設 |

X-1（輔助行程）因為改成 Wasm 而改問 W-1。

**設計決定（全部採用建議）**：

| # | 問題 | 決定 | 沒選的做法 |
|---|---|---|---|
| W-1 | Wasm 之外要不要再加作業系統的防線（輔助行程＋低權限） | **首版不加**：外掛已經沒有任何權限、碰不到主程式的記憶體；多一道防線要寫各平台的系統程式碼（含 `unsafe`），本身也是新的出錯點。列 M6 再評估 | 首版就加（連 Wasmtime 本身有錯時也改不了檔案；多一個行程、各平台多一份程式碼） |
| W-2 | 外掛的上限用什麼算 | **計算量為主、時間為保險**：每次呼叫的計算量固定（結果在每台電腦相同），另有 30 秒的牆鐘上限防量不到的情況 | 只用時間（毫秒；結果和機器快慢有關，模擬讀回要例外處理） |
| W-3 | 外掛記憶體上限的預設 | **256 MB**（範圍 64～1024）：歌詞檔小，夠用還有很多餘裕 | 1 GB（原本 C ABI 草案的值） |

**設計決定（採用建議）**：

| # | 問題 | 決定 | 沒選的做法 |
|---|---|---|---|
| W-4 | 外掛格式的模擬讀回（README §8.4）怎麼對應實體行：內建格式的 writer 記下每一行寫出的實體行來自 IR 的哪一行、寫成什麼角色，外掛的 `write_output` 沒有這個 | **A：`write_output` 加選填的 `lines`**（每個寫出的實體行：IR 位置與角色，主行、假名行、行內翻譯或羅馬字）；有給就照內建格式同一套規則比，沒給就提示「讀回來的分軌沒有核對」 | B：不對應實體行，只把讀回來的整份和寫出前的比，比不上的列為「沒有核對」（粗、找不出是哪一行）；C：外掛格式一律不做，只提示 |

W-4。外掛沒給 `lines` 時，外掛格式寫出雙行的假名行或行內的翻譯、羅馬字時，本程式給 `export.readback_unchecked`（`stage`＝`incomplete`），不默默略過。

**W-5（照順序對）**：外掛的 read 不回報每一句來自第幾行，所以讀回時照順序對。

- `lines` 照行號排好，讀回來主軌的歌詞行（原樣行不算）第 1 句對最小的行號、第 2 句對下一個……；句數不同時不猜，給 `export.readback_unchecked`（`stage`＝`unmatched`）。
- 外掛的 read 同名的讀選項照寫出的解讀（同 `roundtrip`）。辨識找出的會失去和外掛自己列的同一類、同一個位置只算一次。
- 契約不變，外掛不用多做事。
- 不採用的方案：B 讀檔結果也加選填的「每一句來自第幾行」（最準，外掛併行、拆行時也對得上，但契約多一個欄位）；C 外掛格式不做讀回核對。

---

## 3. `karastella.toml` 設定

設定彙整移到 [settings.md](settings.md)：位置、格式、分層、讀寫與驗證、版本、鍵一覽；外掛相關的鍵在 settings §8.12。原本這裡的草案與待補鍵清單都已收進去，不再保留。

---

## 4. 測試（缺口防呆）
- [x] 範例外掛（Rust 與 C）能被載入、偵測、讀、寫；核心驗收通過（§2.8；`karastella-plugin-runtime` 的 `example_plugin` 測試）
- [x] 有任何匯入的模組拒載；匯出不齊、介面版本不符拒載（§2.3；`limits` 測試）
- [x] 無限迴圈停在計算量上限、無限遞迴停在堆疊上限、一直要記憶體停在記憶體上限，主程式照常；輸出位置越界拒收；呼叫之間不留狀態（§2.6；`limits` 測試）
- [x] 描述檔驗證：大小與每個欄位的上限、封閉欄位、id 和資料夾名稱不同、模組檔名含路徑或不是 `.wasm`、連結（§2.1、§2.2；`plugins::descriptor` 與 `plugin_scan` 測試）
- [x] 外掛的 read_output 不合規整份拒收（Schema、大小、深度、重複的鍵、代碼）；保留鍵剝掉；SourceInfo 的識別類欄位被覆寫（§2.4；`plugins::output` 測試）
- [x] write_output 的驗收（Base64、`\r`、檔案組合、losses 的位置；§2.5；`plugins::write_output` 測試）
- [x] 牆鐘時間的保險（epoch）；斷路器；sniff 失敗算 0 分只記一次；sniff 的計算量另計（§2.6；`limits` 測試）
- [x] 偵測連同外掛一起比、讀、寫（偏移先換算、負值擋下）、外掛選項的預設與檢查、原檔位元組捷徑、寫出後的偵測、失敗的對應、載入失敗（§2.4～§2.6；`karastella-plugin-runtime` 的 `host` 測試、`karastella-cli` 的 `plugins` 測試）
- [x] 外掛格式的模擬讀回（README §8.4；W-4：`write_output` 的 `lines`）
- [x] 同一份輸入讀兩次，IR 與識別碼相同（§2.4 的可重現；兩個範例外掛、另一個 Registry 重新編譯也相同，`karastella-plugin-runtime` 的 `host` 測試）
- [x] `roundtrip` 走外掛格式（`karastella-cli` 的 `plugins` 測試）
- [x] 設定分層覆寫正確（`settings` 與 `settings_store` 測試）
- [x] 外掛輸出只有範例外掛（`cargo xtask check` 的 `public-plugins`：外掛輸出資料夾只有 `examples/` 的範例、每個資料夾只有描述檔與模組；git 不追蹤 Wasm、描述檔只在 `examples/`；放進多餘資料夾的對照組會失敗）
