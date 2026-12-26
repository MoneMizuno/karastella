# 專案存檔格式（Karastella Project Format）

> **重要分界**：本工具**不創造新「歌詞」格式**（歌詞一律輸出既有標準/公認格式）。
> 但編輯**專案**的工作狀態需要一個容器——這就是專案格式，**自定義但建在開放標準上、完整文件化、非專有**。
> 對應 M2（編輯器存讀）。雙重視角（使用者觀點／技術觀點）。

---

## 0. 為什麼需要它（與歌詞格式的差別）

**使用者觀點**：歌詞檔（.lrc 等）只存「文字＋時間」；但你編輯時還有一堆**額外狀態**——綁定的音檔、每行的切分布局、讀音、演唱者、設定、復原歷史…這些塞不進歌詞檔。所以需要一個「專案檔」把整個編輯現場存起來，下次原樣打開續編。匯出歌詞時，仍然輸出乾淨的標準 .lrc/.ass…。

**技術觀點**：
- **歌詞格式**＝對外交付（標準/公認，不自創）。
- **專案格式**＝編輯器工作狀態（自定義、開放、可文件化）。
- 兩者解耦：專案可隨時匯出任一歌詞格式；歌詞格式不被專案污染。

---

## 1. 技術選型（建在開放標準上）

| 決策 | 選擇 | 理由 |
|---|---|---|
| 容器 | **zip**（副檔名 `.kstproj`） | 開放標準、跨平台、可打包多檔 |
| 主資料 | **JSON**（`project.json`，附 JSON Schema） | 普及、人類可讀、巢狀 IR 友善、工具齊全 |
| 音檔 | **預設只存參考**（相對路徑＋雜湊＋長度），可選嵌入 | 體積/版權考量；雜湊用於遺失偵測 |
| 原始歌詞 | `source/` 內**無損保留**原匯入檔 | 往返/追溯 |
| 授權 | 規格 **開放文件化**（MIT），無專有鎖定 | 任何人可實作讀寫 |

> 「拿現有開源格式」：本質就是 **zip + JSON**（皆開放標準），不發明二進位專有格式；IR 為純 JSON 可被任何工具解析。

---

## 2. 結構

```
project.kstproj  (zip)
├─ project.json          # 主檔：版本 + meta + IR + 編輯狀態
├─ source/               # 原始匯入歌詞(無損)
│   └─ original.lrc …
├─ audio/  (可選)        # 嵌入音檔(預設不嵌，只在 project.json 存參考)
└─ skins/  (保留)        # 目前不使用：桌面歌詞與 Studio 預覽都不採用專案層（design/lyrics-ui §2）
```

`project.json` 草案：
```jsonc
{
  "format": "karastella-project",
  "format_version": 1,
  "lyric": { /* Document IR（ir_version 1）：meta、singers、tracks→lines→words、source、next_id；Schema 見 spec/ir.schema.json */ },
  "audio": { "path": "../song.flac", "absolute": "（絕對路徑）", "sha256": "…", "duration_ms": 264441, "embedded": false },
  "reading": { "display": "dual_line" },
  "settings": { "output": { "format":"a2" }, "timing": { "stall_autofill_offset_ms":75 } },
  "history": { "enabled": false }   // 復原歷史(可選，預設不存)
}
```

- **格式識別字**：寫一律 `karastella-project`；讀時改名前的 `kotonoha-project` 也認（新版開得了舊檔）。改名前的版本只認舊字，打不開新版存的專案檔（說不是專案檔）。
- **音檔的參照**：`path` 是相對於專案檔所在資料夾的路徑（`/` 分隔），每次寫出時照目的檔的位置重算，跨磁碟代號（或 UNC）時不寫；`absolute` 是絕對路徑，當備援；開專案時照「`path` → `absolute`」找，程式不自己去搜磁碟。`sha256` 與 `duration_ms` 給重新定位時比對（dialogs §3）。`absolute` 在別台主機上時照「別台主機上的位置」（下一條）；不能直接去看的記 `unconfirmed`＝true、寫明原因，等使用者重新定位。看不懂的鍵原樣保留。
- **別台主機上的位置**（`\\主機\共用\…`、`//主機/…`、`\\?\UNC\主機\…`）：專案檔與自動存檔可能是別人給的，裡面可以寫任何位置，而光是查那個檔在不在，Windows 就會連過去並送出登入資訊。只有這兩種直接去看：主機和專案檔自己所在的相同；或使用者在這台電腦上用過那台主機——自己從那裡開過檔、指定過音檔，記在 `state/known-hosts.json`（settings §2；不進備份）。檔案放在哪個資料夾不算數：收到的檔案本來就會先存進自己的資料夾再打開。看不出主機的寫法（`\\.\…`、`\\?\GLOBALROOT\…`）一律不行。用在音檔的 `absolute`、自動存檔的 `origin_path`（不能看時當作 `none`）。
- **schema 與工作狀態的鍵**：`docs/spec/project.schema.json`（照要存檔的穩定型別手寫，核心的測試驗證寫出的專案都通過）`lyric` 以 `$ref` 指 `ir.schema.json`；工作狀態是
  - `work.view`（`hidden`：不顯示的軌 id）、`work.quick_export`
  - `work.last_export`（這個專案上次匯出的選擇：`format`、`options`、`word_time_lost`〔用這種格式不會保留逐字時間，已經問過；`work.quick_export` 也有〕；匯出對話框一開始帶入的第一層，design/dialogs §3.1；選填的鍵，舊版照「看不懂的鍵原樣保留」帶著）
  - `work.suggestions`、`work.recognition`（`version`、`items`、`diagnostics`）
  - `work.singers_by_list`（`true`＝第一位與自動的顏色照演唱者表的順序，不照唱的句數；singer-display V-3；選填的鍵）
  - `work.interlude`（這一首的間奏設定：`gap_ms`＝另外設的門檻、`marks`＝空白行的 `line` 與 `interlude`；選填的鍵，舊版照「看不懂的鍵原樣保留」帶著）
  - 讀音顯示只存在 `reading.display`（`none`、`ruby`、`dual_line`）；原檔存成 `source/original.<副檔名>`。
- `lyric` 就是 IR 文件（ir-reference §11）：曲目資訊（meta）、演唱者表（singers）、行標記（marks）、手動切分標記（`Line.seg_manual`）都在裡面，`project.json` 不另存；切分規則的每首覆寫屬於 `settings`。
- `format_version` 是容器（zip 佈局與頂層欄位）的版本，`lyric.ir_version` 是 IR 的版本，兩者各自演進；開檔時的辨識結果另有自己的版本（§3），三者各自演進。
- `source/` 裡的原檔對應 `lyric.source.stored_as` 與 `sha256`；沒編輯過的檔寫回原格式時直接輸出它（原檔位元組捷徑；`lyric.source.unedited` 記錄讀入後有沒有會改變輸出的改動，ir-reference §9）。
- 慣例的辨識選項不存在專案裡：它和桌面歌詞共用，不開放專案覆寫（ir-reference §9）。

### 2.1 容器的上限與檢查

專案檔是外部資料（可能壞掉，也可能被惡意做大），讀的時候照下面的上限與檢查，**邊解邊數**（不相信 zip 標頭裡寫的大小），超過就停，回 ReadError（robustness-and-safety §4：不 OOM、不卡住）。寫的時候也照同樣的上限，超過就不寫並說明。

| 項目 | 上限 | 超過時 |
|---|---|---|
| 項目數（zip 裡的檔案與資料夾） | 4,096 | `project.too_large`（`what`＝`entries`） |
| `project.json`（解開後） | 64 MB | `project.too_large`（`json_size`） |
| `project.json` 的巢狀深度 | 64 層 | `project.too_large`（`json_depth`） |
| `source/` 裡每一個原檔（解開後） | 32 MB（同 formats/README §5.3 的檔案大小） | `project.too_large`（`entry_size`） |
| `source/` 裡的原檔合計（解開後） | 256 MB；可以暫時關掉（settings §8.16） | `project.too_large`（`total_size`） |
| `audio/` 裡每一個嵌入的音檔（解開後） | 2 GiB | `project.too_large`（`entry_size`） |
| 看不懂的其他檔案（原樣保留，§3）：每一個／合計 | 64 MB／256 MB | `project.too_large`（`entry_size`／`total_size`） |
| 全部解開後的合計 | 4.5 GiB | `project.too_large`（`total_size`） |
| 壓縮比（每個項目，解開後 ÷ 壓縮後；解開後不超過 1 MiB 的不看） | 200 | `project.too_large`（`ratio`）——防 zip bomb；正常的 JSON 壓縮比約 5～20，本程式寫的 `audio/` 不壓縮 |
| 讀檔時間（不含嵌入音訊的串流解出） | 10 秒 | `limit.timeout` |

- **壓縮方法**：只接受 stored 與 deflate；其他方法 → `project.bad_container`（`reason`＝`unsupported_method`）；加密的項目 → `encrypted`。寫出時用 deflate；`audio/`，以及壓縮比會超過 100 的（1 MiB 以上）用 stored——存出去的一定打得開。
- **路徑**（每個項目的名稱）：要是 UTF-8（zip 的 UTF-8 旗標，或純 ASCII）。拒絕：
  - 絕對路徑、磁碟代號（`C:`）、反斜線；
  - `..` 與 `.` 段、空段；
  - 控制字元；
  - Windows 的保留名稱（`CON`、`NUL`…，sandbox-paths §3.3）；
  - 單段超過 255 位元組或全長超過 1,024 位元組；
  - 不分大小寫（NFC 正規化後）重複的名稱。

  違反任何一條 → `project.bad_container`（`bad_path`，重複的是 `duplicate_name`）。
- **頂層**：認得的是 `project.json`、`source/`、`audio/`、`skins/`（保留）；其他頂層的檔案與資料夾當作「看不懂的檔案」原樣保留、計入上限。
- 解出的東西只放記憶體或經沙箱閘門寫進工作目錄；不解到系統暫存資料夾。
- diagnostics 已同步：`project.too_large` 加選句參數 `what`（上表），`project.bad_container` 加 `reason` 的值 `unsupported_method`、`encrypted`、`bad_path`、`duplicate_name`。

---

## 3. 行為

- **存**：寫入工作目錄（sandbox）；音檔預設不複製、只記參考。
- **讀**：還原 IR＋全部編輯狀態；音檔遺失→以雜湊提示重新定位。
- **匯出**：由 IR 產生任一歌詞格式（A2/LRC/SRT/VTT/ASS…）＋ profile，與專案檔解耦。
- **版本**：`format_version` 或 `lyric.ir_version` 比已知的新 → 唯讀開啟並說明；版本相同但有看不懂的欄位 → 原樣保留，沒改到的東西連同它們寫回，改到的東西上的才丟掉，存檔前列出（ir-reference §11、§12 IR-8）。
- **可攜**：相對路徑為主；可選「打包嵌入音檔」做完整封存：
  - 另存專案時勾「嵌入音訊」，之後直接儲存照樣帶著；另存時不勾就拿掉。換了音檔時，下次存檔改嵌入新的那一個。
  - 只嵌入綁定的那一個音檔（雜湊相同才收），放在 `audio/<檔名>`、不再壓縮；讀不到時先問要不要改存成不含音訊的專案。
  - 開有嵌入音訊的專案時從專案檔播放，不找外面的音檔。
- **本專案覆寫**（design/dialogs §9.2）：選項裡設成「只用在本專案」的值存在 `settings`（例：預設格式、補完 offset、切分規則）；能覆寫的鍵、JSON 的表示法（照 TOML 的表格巢狀）與不能覆寫的鍵怎麼處理見 settings §4。和桌面歌詞共用的渲染類設定（渲染期安全呈現、促音）、辨識設定（`[conventions]`）與最後一個字的上限不開放（ir-reference §5.2、§9）。
- **快速匯出的記憶**（design/dialogs §3）：上次匯出的路徑、時間戳與雜湊存在專案的工作狀態裡；不算未存變更，下次存專案時一併寫入（鍵名在設計階段定義）。
- **檢視狀態與辨識的建議**（design/studio-ui §1.9）：顯示哪些翻譯軌、同時歌詞軌，以及還沒處理的辨識建議（`recognize.suggest_simultaneous`、`recognize.unclassified`），存在專案的工作狀態裡（鍵名在設計階段定義）。
- **開檔時的辨識結果**（design/dialogs §9.3；authoring-conventions §6.15 A-5）：從歌詞檔開檔時辨識做了什麼（辨識結果的每一項）存在專案的工作狀態裡，重新開啟專案也能逐項還原、一鍵還原。
  - **什麼時候有**：只有從歌詞檔開檔（含音檔內嵌歌詞匯入成新專案，design/lyrics-ui §8）時建立；「以指定方式重新開啟」時換成新的；手動「依慣例辨識」不增補、也不取代（被它改到的項目照停用的規則處理，design/dialogs §9.3）。
  - **版本**：這份結果有自己的版本號（從 1 起；專案檔因此有三個版本號——format_version、lyric.ir_version 與這一個——各自演進）。版本比已知的新：不用這份結果（兩個選單項目按了說明原因），專案其他部分照常可以編輯，存檔時把它原樣寫回，給 `project.newer_version`（資訊）——這是 IR-8「較新版本唯讀開啟」的例外：這份結果只用來還原，停用照目前的 IR 判斷，原樣帶著不影響其他部分。版本相同而有看不懂的欄位：照 IR-8（`project.unknown_field`）。
  - **來源**：SourceInfo 的 sha256、格式與編碼，辨識規則、Unihan 與 reader 的版本——用來判斷 unedited（ir-reference §4.9：基準從 `source/` 重讀，reader 的版本不同就當作 false），以及用這份結果寫「這首記住的設定」時，版本和目前的程式不同就提示可能對不回。
  - **讀入時的行序**：整份主軌的行照原檔的順序（一行多個時間展開的份照原行號與標籤順序；字幕格式 cue 內拆出來的行照原檔行號與 cue 內的順序）；放回的規則要用（design/dialogs §9.3）。
  - **每一項**：
    - 分區、目前是套用著還是還原著
    - 它的紀錄鍵（讀入時那一行的文字、去處——自動分軌含欄的文字類別與序號——、出現序號；效果疊層照（那一組共同的文字——拿掉覆寫區塊與振假名語法之後——、去處「改成原樣行的效果疊層」、出現序號）；寫「這首記住的設定」用）
    - 涉及的東西在辨識前與辨識後兩個方向的樣子——行（識別碼、raw、文字、單位與時間、行標記、singers、singer_prefix）、讀音（文字、段與時間、時間模式、reading_end、reading_unaligned，含補進既有讀音的時間）、Meta 欄位與值、辨識新建的軌與演唱者（識別碼、設定、Singer.reading）、錨點與配對——
    - 以及辨識後的樣子的指紋（判斷之後有沒有被改過）
    - 跟著這一項的附帶資料（丟掉的時間、拿掉的讀音、改成 independent 的行、改錨的檔頭標籤、原本的配對）。
  - **字幕格式與 ASS 的兩種項目**：「cue 內的一行分到某條軌或讀音」另存在換行處切開的單位與改當留下的行明寫結束的時間，逐項還原時全部放回；紀錄鍵的文字是那一行自己的文字，不是整個 cue 的（formats/README §10.2）。ASS 的效果疊層一組一項，存那幾層在辨識前後（歌詞行、原樣行）的樣子；它在所有辨識之前跑（formats/ass §4.1）。
  - 鍵名與 Schema 在設計階段定義。逐項還原、一鍵還原本身是編輯，照常算未存變更；這份結果跟著存專案一起寫入，自動存檔也帶著它。
- **自動存檔**（design/dialogs §3.2）：寫到工作目錄 `autosave/` 的獨立 `.kstproj`，不覆寫專案檔、不含嵌入音訊（只記參照；音訊只存在專案檔裡時，參照指向原專案檔裡的那一份）。
  - 只有自動存檔帶 `work.autosave`：`session_id`（32 個小寫十六進位字，檔名 `autosave/<session_id>.kstproj`）、`origin`（`none` 從沒存過、`project` 專案檔、`lyrics` 歌詞檔）、`origin_path`（`origin` 不是 `none` 時；絕對路徑；在別台主機上時照 §2「別台主機上的位置」）、`saved_at`（RFC 3339 的 UTC 寫法）。看不懂（缺欄位、id 不對）時當作不是自動存檔。復原後存回專案檔時不帶它。

---

## 4. 與既有的關係
- IR（ir-reference §11、`ir.schema.json`）直接序列化進 `lyric`。
- `lyric.singers`（演唱者表）與 `Word.part` 承接「誰唱/伴唱」（見 authoring-conventions.md，informal，輸出依格式能力）。
- `reading`（顯示方式）、`settings` 各自對應其規格；手動切分標記是 `Line.seg_manual`（segmentation-and-tap.md）。
- 歌詞庫管理（發想 I-32）可索引多個 `.kstproj`。

---

## 5. 測試（缺口防呆）
- [x] 存→讀 還原 IR（含讀音、演唱者、手動切分標記）＋設定 完全一致
- [x] 音檔只存參考；遺失以雜湊提示；可選嵌入
- [x] 匯出標準歌詞格式正確、與專案解耦（不洩漏專案專屬欄位）
- [x] `format_version`／`ir_version` 較新時唯讀開啟；看不懂的欄位照 IR-8 保留與寫回，改到的才丟掉並列出
- [x] 開檔時的辨識結果：只在從歌詞檔開檔時建立、以指定方式重新開啟時換新；存專案後重新開啟，逐項還原、一鍵還原照常（放回的位置、兩個方向的樣子、紀錄鍵）；這份結果的版本較新時不用它、其他照常編輯並原樣寫回；reader 版本不同時 unedited 當作 false；字幕格式 cue 內的一行（切開的單位與改當明寫結束的時間）與 ASS 的效果疊層也照樣存、照樣還原
- [x] 只寫工作目錄(sandbox)；zip 容錯(壞檔不崩潰)
