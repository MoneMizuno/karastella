# 診斷碼與錯誤碼全表

> **狀態：已確認**。本文件把所有 `範圍.名稱` 代碼收成一張表：每個代碼的種類、嚴重度、在哪裡產生、參數、意思與出處，外加翻譯鍵、數量上限與命令列結束碼。
> 依據：ir-reference §2、§4.8、§5、§6.1～§6.4、§7、§9、§11、§12.1～§12.3、附錄 C；ir.schema.json 的 `diagnostic`、`read_output`；
> formats/README §2～§10；formats/lrc-family §3～§7、§9；formats/srt §3、§5、§6、§8；formats/webvtt §3～§6、§8、§11；formats/ass §3～§7、§9、§11.1、§12；
> authoring-conventions §6；metadata-and-info-block §2～§4；robustness-and-safety §2～§8；space-pullback §3～§5；extension-and-abi §1～§3；project-format §2、§3、§5；plugin-ipc §2、§4、§6、§7；overlay-design §3、§6、§8；gui-style §5；
> design/studio-ui §1.3、§1.6、§1.7、§1.9、§2.2、§3.2；design/dialogs §1、§3、§3.1、§3.2、§9、§12；design/lyrics-ui §3.5、§3.6、§5、§8；design/tap-flow §1.2、§7。雙重視角（使用者觀點／技術觀點）。

---

## 0. 這份在講什麼

**使用者觀點**：程式要告訴你「哪裡有問題、為什麼失敗、這次匯出要注意什麼」時，核心不直接寫中文句子，而是給一個固定的代碼（例：`time.negative`）加上幾個參數；介面再照你選的語言把代碼翻成一句話。這份是所有代碼的總表：每個代碼什麼時候出現、嚴不嚴重、會帶哪些數字或名稱、畫面上怎麼寫位置。三種語言的翻譯檔、驗證面板、開檔失敗的說明、匯出對話框的提示、桌面歌詞的記錄，都照這一套說法。

**技術觀點**：ir-reference §7 定了 Diagnostic 的結構，§6.2～§6.4 與各格式分冊定了大部分代碼；但種類、參數、翻譯鍵與上限散在各份文件，還有 33 處對不上（§9）。本份定：代碼的八個種類與傳回方式（§1）、命名規則與範圍（§2）、結構與參數型別（§3）、`.qm` 的鍵與組句（§4）、全表（§5）、`form` 與其他選句參數的值（§6）、提醒的設定鍵（§7）、數量上限（§8）。實作照 §5 與 §6 產生代碼的列舉與翻譯檔，不必再翻各份文件；「什麼情況給這個代碼」的精確條件仍以各格式分冊為準。

---

## 1. 代碼的種類

### 1.1 總覽

| 種類 | 範圍 | 誰產生 | 怎麼傳回 | 畫面上 |
|---|---|---|---|---|
| 診斷（Diagnostic） | §2.2 裡種類是診斷的範圍 | reader（讀檔）、驗證、讀完之後的辨識、讀專案檔、sniffer（偵測）、批次整理曲目資訊 | 各函式結果裡的 diagnostics（例：read 的 { document, diagnostics }） | §1.2 |
| ReadError | `limit.*`、`plugin.invalid_output`、`plugin.read_failed`、`project.bad_container` 等（§5.6） | reader、讀專案檔 | read 與讀專案檔失敗時的回傳值 | Studio「開檔失敗」的讀檔失敗；桌面歌詞的提示 |
| WriteError | `write.*` | writer | write 失敗時的回傳值 | 匯出對話框擋下、逐項列出位置 |
| IoError（新） | `io.*` | 取得位元組、寫出位元組的那一層（沙箱閘門） | 開檔、存檔、匯出等檔案操作失敗時的回傳值 | 「開檔失敗」的讀不到檔案；存檔、匯出就地說明 |
| 會失去的分類 | `loss.*` | writer（規則與模擬讀回） | write 成功時的 losses | 匯出對話框「這個格式會失去…」 |
| 匯出提示（新） | `export.*` | writer、匯出流程 | write 成功時的 notices（D-1） | 匯出對話框的 ⓘ |
| 執行期記錄 | `overlay.*`、`ipc.*`、`skin.*`、`settings.*` 等（§5.11） | 桌面歌詞、播放器通道、樣式包、設定模組、外掛載入、音訊 | 事件 | 系統匣提示、通知、狀態列、記錄檔 |
| 命令列結束碼 | 整數 0～4（§5.12） | CLI | 行程的結束碼 | —（給腳本看） |

- 八種都用同一套 `範圍.名稱`（命令列結束碼除外），都用 §4 的方式查翻譯。
- **診斷永遠不是失敗**：讀檔是全函式（ir-reference §9），內容再壞都只產生診斷。失敗只有 ReadError、WriteError、IoError 三種，它們的結果裡沒有可以用的文件或檔案。

### 1.2 診斷

嚴重度照 ir-reference §7：錯誤（error）＝有內容無法照原樣表示（被夾住、換掉、略過）；警告（warning）＝時間或內容可疑；資訊（info）＝說明；提醒（reminder）＝可關閉的建議（§7）。

| 產生於 | Studio | 桌面歌詞 | CLI |
|---|---|---|---|
| 讀檔 | 開檔後列在驗證面板（robustness-and-safety §6），直到下一次開檔；它們描述的是原檔，編輯不重算。重新開啟專案時，照 ir-reference §4.9 從 `source/` 重讀基準，那一次的讀檔診斷照樣列出（原檔不在時不列） | 寫進記錄檔（可關）；錯誤與警告的數目放進提示「歌詞有 N 個問題」（`overlay.lyrics_problems`） | `convert`、`batch`、`validate` 印出 |
| 驗證 | 驗證面板，平時即時重算；狀態列的診斷計數只數錯誤與警告（studio-ui §1.6） | 只跑 `time.beyond_duration`，只記錄（§5.2） | `validate` 印出 |
| 辨識 | `recognize.suggest_simultaneous`、`recognize.unclassified` 留在驗證面板（studio-ui §1.9）；其他的列在辨識結果與開檔後的提示列（dialogs §9.3、studio-ui §1.7） | 記錄；`recognize.record_unmatched` 另外提示一次（lyrics-ui §5） | 開了 `--recognize` 時印出 |
| 讀專案檔 | 驗證面板；`project.newer_version` 另在標題列與狀態列標「唯讀」並說明（`component` 是 `recognition` 時不唯讀，只說明） | 不讀專案檔 | 不讀專案檔 |
| 偵測 | `format.unknown`：不開「開檔失敗」，改開「以指定方式重新開啟」；`format.plugin_required` 在那裡另外說明並附「擴充外掛…」（dialogs §3） | 不顯示歌詞，提示寫出原因並記錄（lyrics-ui §5） | `detect` 印出 |
| 批次整理 | 批次整理曲目資訊的逐檔預覽 | — | — |

### 1.3 ReadError、WriteError、IoError

- **ReadError**：read 的三種失敗——資源上限、外掛輸出不合規、外掛自己失敗（ir-reference §9、§12.6；formats/README §5.1；extension-and-abi §2.4）——另加讀專案檔時容器本身讀不出（§5.6）。整份失敗、沒有文件可回，不截斷。
- **WriteError**：違反政策的寫出——換算偏移後出現負值、時間超出目標格式的範圍（ir-reference §5.7、§9）——不寫檔，附上所有違反的位置（formats/README §5.4）；另有外掛 writer 自己失敗或輸出不合規（`write.plugin_failed`，沒有位置；extension-and-abi §2.5，ir-reference §12.6）。
- **IoError**（新）：取得位元組、寫出位元組、改名取代時的失敗。ir-reference §9 說「讀寫錯誤發生在取得位元組的那一層，不在 read 裡」，所以它和 ReadError 分開：ReadError＝讀到了位元組、但不能用；IoError＝根本讀不到或寫不進。
  - 開檔：「開檔失敗」對話框的**讀不到檔案**（按鈕：重試／關閉）就是 IoError；**讀檔失敗**（按鈕：指定編碼…／指定格式…／關閉）是 ReadError（dialogs §3；studio-ui §1.7）。
  - 存檔、匯出：寫暫存檔、再改名取代（dialogs §1）；任何一步失敗都是 IoError，原檔不受影響，在對話框就地說明（快速匯出寫在狀態列）。
  - 取得位元組的那一層先看檔案大小：超過讀檔選項的上限時直接回 `limit.file_size`（ReadError），不先讀進記憶體——和 reader 自己檢查的是同一個條件、同一個代碼（formats/README §2 第 1 步）。
- 三種的結構見 §3.2。

### 1.4 會失去的分類

writer 成功時回報「這個格式會失去…」（formats/README §8.3）：每一類有代碼、數量與完整的位置清單（§8）。它不是失敗，也不是診斷；匯出對話框照 §4.2 顯示，批次轉換的結果清單標「有損」。

### 1.5 匯出提示（新）

匯出時要讓你知道、但不是「會失去的資訊」的說明（dialogs §3.1 的「提示（ⓘ）」；formats/README §8.3 最後一點：「一行多個時間會分開寫」不是會失去，是提示）。產生的有兩處：

- **writer**：放在 write 結果的 notices（D-1）。寫出時才算得出的都在這裡——照原文寫了哪些 cue、`@Ruby` 為什麼沒寫、精度有沒有改、寫出後的格式偵測與模擬讀回。
- **匯出流程**：Studio 的匯出、快速匯出、批次轉換與 CLI 在呼叫 writer 前後自己檢查的（檔名的副檔名、這首記住的設定能不能轉到新檔）。

兩處都用 Diagnostic 的結構，嚴重度固定是資訊，範圍是 `export.*`（§5.10）。匯出對話框、快速匯出（狀態列）、批次轉換的結果清單與 CLI 看到同一份。

### 1.6 執行期記錄

長時間執行的部分（桌面歌詞、播放器通道、Studio 與桌面歌詞的本機通道、樣式包、設定模組、記錄檔、外掛載入、音訊）發生的事件。

- **結構**：Diagnostic 的結構，沒有 `at`；嚴重度只用錯誤、警告、資訊。記錄檔另外加上時間，不屬於代碼。
- **去處**：記錄檔（開著時；Studio 與桌面歌詞各自的開關）寫代碼、args 與英文的 `message`；系統匣提示、通知、控制面板與 Studio 的狀態列用 §4 組好的句子；桌面歌詞設定「播放器」頁的「最近的錯誤」只放 `ipc.adapter_log`（lyrics-ui §3.1，每個播放器 100 筆）。
- **哪些事件要有代碼**：子系統回報、要寫進記錄檔，或畫面上要寫出原因的事件。單純顯示狀態的字（播放中、暫停、已停止、已重新載入…）是介面字串（§1.8）。

### 1.7 命令列結束碼

CLI 的行程結束碼，給腳本判斷用（§5.12、D-3）。CLI 印診斷、錯誤、會失去的分類與提示時，一律印代碼與英文的 `message`（§4.3），不在地化。

### 1.8 不是代碼的東西

- **介面字串**：欄位標籤、選項旁的固定註明（例：強調輸出成粗體旁的「不是每個播放器都認」）、狀態列與打點面的狀態（tap-flow §7 的「打點中」「已到曲尾」「尚未校正此輸出裝置」…）、系統匣的一般狀態、介面自己算出的摘要（開檔後提示列的「幾行分到翻譯軌」、批次轉換的「成功 N、失敗 M」）、匯出對話框的「桌面歌詞會找到這個檔」、第一次啟動的說明、確認對話框、對話框欄位的就地驗證（例：時間欄位格式錯誤）。這些照一般的 Qt 翻譯內容（context）翻譯，沒有代碼。
- **同形的鍵**：SourceInfo.options 的鍵、format_attrs 的鍵、設定鍵、QAction ID 也長成 `範圍.名稱`，但不是代碼（§2.5）。

---

## 2. 命名規則

### 2.1 代碼的寫法

- `範圍.名稱`，兩段，照 ir.schema.json 的樣式 `^[a-z][a-z0-9_]*\.[a-z][a-z0-9_]*$`：ASCII 小寫字母開頭，後面是小寫字母、數字與底線。
- **範圍**＝產生它的子系統，或它談的東西（例：`time`、`reading`）；**名稱**＝發生了什麼（例：`negative`、`bad_timing`），不寫怎麼處理。
- **穩定**：公開之後意思不變；要改名就用新代碼，舊代碼列在舊名對照（同 ir-reference §6.3 的「取代的舊名」），拿掉的代碼不再拿來用。
- **完整字串全域唯一**：同一個字串不能是兩個種類，也不能有兩個意思（§2.5 另外規定它不能和任何鍵同名）。
- **一個範圍可以有好幾個種類**（例：`plugin`）：API 從哪裡回傳就知道種類；全表每一列寫明種類。

### 2.2 範圍總表

| 範圍 | 種類 | 負責的文件 |
|---|---|---|
| `time` | 診斷（讀檔、驗證） | ir-reference §2、§5、§6；formats 各分冊；本份 §6.1 |
| `line` | 診斷（讀檔、驗證） | ir-reference §5.6、§6.2；lrc-family §4.5 |
| `track` | 診斷（驗證） | ir-reference §6.2 |
| `reading` | 診斷（讀檔、驗證） | ir-reference §4.7、§4.8、§6.2；lrc-family §6；webvtt §4.2；ass §3.8 |
| `stall` | 診斷（驗證，提醒） | space-pullback §4 |
| `text` | 診斷（讀檔、驗證） | formats/README §3；metadata-and-info-block §4；encoding-detection §6（四個代碼見表後） |
| `meta` | 診斷（讀檔、驗證、批次整理） | lrc-family §5；ass §3.3；metadata-and-info-block §4 |
| `cue` | 診斷（讀檔） | srt、webvtt、ass |
| `vtt` | 診斷（讀檔） | webvtt |
| `ass` | 診斷（讀檔） | ass |
| `recognize` | 診斷（辨識） | authoring-conventions §6；ass §4.1 |
| `struct` | 診斷（讀專案檔） | ir-reference §6.1、§11 |
| `project` | 診斷、ReadError（讀專案檔） | ir-reference §11；project-format |
| `plugin` | ReadError、診斷（讀檔（外掛））、執行期記錄（外掛載入、外掛執行） | ir-reference §6.1、§9；extension-and-abi §1、§2 |
| `diag` | 診斷（讀檔、驗證、讀專案檔） | formats/README §5.2；本份 §8 |
| `format` | 診斷（偵測） | formats/README §7 |
| `limit` | ReadError | formats/README §5.3 |
| `write` | WriteError | formats/README §5.4 |
| `io` | IoError（新） | 本份；sandbox-paths 補齊 |
| `loss` | 會失去的分類 | formats/README §8.3 |
| `export` | 匯出提示（新） | 本份；formats 各分冊 |
| `overlay` | 執行期記錄（桌面歌詞） | lyrics-ui §5；overlay-design |
| `ipc` | 執行期記錄（播放器通道） | plugin-ipc；player-bridge 線路協定 |
| `channel` | 執行期記錄（Studio 與桌面歌詞的本機通道） | lyrics-ui §8；本機通道的規格 |
| `skin` | 執行期記錄（樣式包） | overlay-design §6；lyrics-ui §3.6 |
| `font` | 執行期記錄（字型資料夾與字型管理庫） | design/font-library §2、§3 |
| `settings` | 執行期記錄（設定模組） | lyrics-ui §2、§5；dialogs §3.2、§9.2 |
| `log` | 執行期記錄（記錄檔） | lyrics-ui §5 |
| `audio` | 執行期記錄（音訊） | tech-stack §1～§3；dialogs §3 |
| `ext` | 外掛自訂的診斷 | 各外掛（§2.4） |

`text` 範圍裡 encoding-detection §6 的代碼：

- `text.encoding_guessed`
- `text.encoding_uncertain`
- `text.encoding_mismatch`
- `text.leading_bom`

### 2.3 保留的範圍、不能用的範圍

- **保留**（目前沒有代碼，留給之後的文件；別的用途不能用）：`abi`（原本給 C ABI 與外掛 vtable；外掛改成 WebAssembly 後沒有用到，外掛的代碼都在 `plugin.*` 與 `write.plugin_failed`，仍保留不給別的用途）、`segment`（切分規則字元類別表；char-classes 目前沒有代碼）、`encoding`（不用來放編碼的診斷——它們在 `text.*`，encoding-detection §6；保留只為了不讓別的用途佔用）、`tap`（打點；目前打點的提示都是介面字串）、`hint`（D-4 的設定鍵字首，不做代碼）。
- **先定一部分、其餘保留**（只定已經被引用的，其他等那份規格）：`io`（沙箱 path 政策）、`ipc`（player-bridge 線路協定）、`channel`（本機通道）、`skin`（`skin.toml` 的格式）、`plugin` 的外掛載入（C ABI）、`project`（專案檔的完整 Schema）、`audio`（SP1～SP3 與音訊子系統的細部規格）。表中標「暫定」的，那份規格定稿時可以改名、改參數，不算破壞穩定性。
- **不能當代碼的範圍**：`lrc`、`srt`、`subtitle`（只給鍵用，§2.5）；QAction ID 的頂層名稱 `file`、`edit`、`view`、`lyric`、`play`、`tag`、`tools`、`help`（studio-ui §2）；`ext` 只給外掛（§2.4）。

### 2.4 外掛能回傳哪些代碼

外掛 reader 的輸出（ir.schema.json 的 `read_output`）裡的 diagnostics：

1. **本表的讀檔代碼**：§5.1 裡產生於是「讀檔」的代碼（`plugin.reserved_attr` 是核心給的，外掛不能用），嚴重度要和表中相同，選句參數的值要在 §6 裡。
2. **`ext.<名稱>`**：外掛自訂，嚴重度只能是錯誤、警告、資訊（提醒要對應 `[reminders]` 鍵，外掛不能新增）。名稱照 §2.1 的寫法；不同外掛的 `ext.*` 同名不衝突——畫面上一律連同外掛名稱顯示（§4.4）。

- 其他代碼（驗證、辨識、讀專案檔、偵測的診斷，ReadError、WriteError、IoError、會失去的分類、匯出提示、執行期記錄）、提醒類的嚴重度、嚴重度和表中不同、選句值不在 §6 裡：都算輸出不合規，整份拒收，給 `plugin.invalid_output`（`rule`＝`diagnostic`）——照 ir-reference §6.1「外掛的輸出不做修補」。
- 外掛 writer 的 losses 與 notices（extension-and-abi §2.5）：
  - losses 只用 §5.9 的 `loss.*` 或 `ext.*`。
  - notices 是 Diagnostic 的結構、嚴重度固定資訊，用 `ext.*` 或 §5.10 裡產生於「寫檔」的 `export.*`——本程式自己的流程產生的（`export.reopen_*`、`export.readback_*`、`export.record_not_transferred`、`export.extension_mismatch`）不行。
  - 違反就整份拒收，給 `write.plugin_failed`（`reason`＝`invalid_output`，`rule`＝`diagnostic`）。
- 外掛隨附自己的翻譯檔：之後的描述檔版本再定；在那之前，`ext.*` 一律照 §4.4 顯示（首版顯示代碼與英文訊息）。

### 2.5 和同形的鍵怎麼區分

| 名稱 | 放在哪裡 | 是不是代碼 | 翻譯 |
|---|---|---|---|
| 代碼 | Diagnostic.code；ReadError、WriteError、IoError 的 code；losses、notices 的 code；執行期記錄 | 是 | `.qm`（§4.1） |
| SourceInfo.options 的鍵（`lrc.*`、`recognize.*`、`subtitle.*`、`vtt.*`） | IR 的 source.options | 否 | 不直接顯示 |
| format_attrs 的鍵（`srt.*`、`vtt.*`、`ass.*`；保留鍵 `reading_raw`、`reading_raw_basis`） | 行與單位的 format_attrs | 否 | 不直接顯示 |
| 設定鍵（例：`[reminders] reading_unaligned`、`[timing] stall_autofill_offset_ms`） | `karastella.toml` | 否 | 選項頁的標籤是介面字串 |
| QAction ID（例：`tools.validate.*`） | 介面 | 否 | 選單文字是介面字串 |

- **代碼的完整字串不得和任何鍵相同**。長得像、要特別注意的：`cue.bad_timing`（代碼）和 `srt.bad_timing`、`vtt.bad_timing`（format_attrs 的鍵）；`time.player_mismatch`（代碼）和 `subtitle.player_mismatch`（options 的鍵）；`recognize.*` 的代碼和 `recognize.dual_line`、`recognize.dual_fold`、`recognize.translation`、`recognize.subtitle_layout`（options 的鍵）。
- 新增代碼或鍵時，對照本份 §5 與 ir-reference §4.9、formats 各分冊的鍵清單；機器可讀的代碼表（§11）順便檢查。

---

## 3. 結構與 args

### 3.1 Diagnostic

照 ir-reference §7，補上各欄位的用法：

| 欄位 | 型別 | 用法 |
|---|---|---|
| severity | `error`、`warning`、`info`、`reminder` | 照 §5 的表；外掛照 §2.4 |
| code | 字串，`範圍.名稱` | §2 |
| args | { 字串: 字串或整數 } | 照 §5 每個代碼的 args 與 §3.3 的型別；沒有參數時省略（Schema 要求至少一個鍵） |
| at | Location? | 依來源而定（見表後） |
| message | 字串 | 英文、一行（換行與控制字元換成空白），只給 CLI 與記錄檔（§4.3） |

`at` 依診斷的來源：

- **讀檔**：一定有 src_line（編碼的三條指在 src_line 1，encoding-detection §6），指到標籤或時間時另有 src_col，能對到 IR 的另有 line、word，`@Ruby` 的另有 tag（formats/README §5.1；lrc-family §6.2）
- **驗證**：IR 位置
- **辨識**：候選行（`recognize.layer_copy` 是留作歌詞的那一行）
- **讀專案檔**：那個物件還在時的 IR 位置
- **偵測、匯出提示、執行期記錄**：沒有

### 3.2 其他種類的結構

| 種類 | 欄位 |
|---|---|
| ReadError、WriteError、IoError | { code, args?, at?, positions?, message }——at 只有 `limit.line_length` 用（那一行的 src_line）；positions 只有 WriteError 用：所有違反的 IR 位置，照（軌、行、單位）排序（formats/README §5.4） |
| 會失去的分類 | { code, count, positions }——positions 是完整的位置清單，照 formats/README §8.3 排序（軌、行、單位；沒有行位置的照 tags 的索引）；對話框只顯示前 20 個（§8） |
| 匯出提示 | Diagnostic 的結構：severity 固定 `info`、code 是 `export.*`、通常沒有 at |
| 執行期記錄 | Diagnostic 的結構，沒有 at |

### 3.3 args 的型別規則

- **名稱**：`[a-z][a-z0-9_]*`（ASCII 小寫、底線）。同一個名稱在所有代碼裡是同一個型別、同一個意思（例：`count` 一律是次數、`time` 一律是有效時間）。唯一的例外是 `limit`、`expected`、`actual`：意思固定（上限、預期、實際），數值的型別（位元組、次數、長度、整數）依代碼而定，照 §5 每一列寫的型別顯示。選句參數（例：`reason`）的值依代碼而定，列在 §6。
- **值**：字串或整數（ir-reference §7、Schema）。整數一律在 ±(2^53−1) 以內，各語言的 JSON 都能精確表示；**位數沒有上限的編號用字串**（例：`@Ruby` 的編號，lrc-family §6.1「位數再多也不會溢位」）。
- **句中參數與細節參數**：
  - 句中參數：每次都有，用在句子裡。
  - 細節參數：不進句子；只在「可複製的詳細資訊」、工具提示與記錄檔以「名稱 = 值」列出（參數名不翻譯）。其中可以省略的在名稱後面加 `?`。
  - 可以省略的參數一定是細節參數；一個代碼最多一個選句參數。
- **表中的寫法**：`名稱：型別`；細節參數後面加「（細節）」；可以省略的在名稱後面加 `?`；「—」＝沒有參數。

| 型別 | JSON | 畫面上怎麼顯示 | 用在（例） |
|---|---|---|---|
| 次數 | 整數 ≥ 0 | 數字（照語言加千分位）；查翻譯時當 Qt 的 n（§4.2） | `count`、`copies`、`dropped` |
| 整數 | 整數 | 數字 | `id`、`version`、`score` |
| 時間 | 整數毫秒（有效時間，可以是負的） | 照「時間格式」設定（例：`mm:ss.mmm`） | `time`、`prev`、`max` |
| 長度 | 整數毫秒 | 不到 1 分鐘寫秒數，其餘照「時間格式」 | `limit`（`limit.timeout`）、`expected` |
| 位元組 | 整數 | KB、MB | `limit`（`limit.file_size`）、`actual` |
| 編號 | 十進位字串，去掉前導 0（只有 0 時留一個） | 照原樣 | `number`、`first`、`second` |
| 字串 | 字串（外部文字或原文） | PlainText，用「」包起來；控制字元照 dialogs §1 以可見符號顯示 | `key`、`marker`、`skin` |
| 路徑 | 字串 | 照 dialogs §1、lyrics-ui §9.1 的檔名與路徑規則 | `path` |
| 代碼 | 字串（本表的另一個代碼） | 那個代碼的短名（§4.1 的 `#label`） | `code`、`cause` |
| 編碼 | 字串（WHATWG 標籤，小寫；encoding-detection §4.1） | 編碼的顯示名稱（例：「日文（Shift_JIS）」） | `encoding`、`detected` |
| 編碼清單 | 字串（WHATWG 標籤以逗號接起來） | 逐個換成顯示名稱，用頓號接 | `alternatives` |
| 格式 | 字串（FormatId） | 格式的顯示名稱；`ext:<外掛 id>` 顯示外掛的名稱 | `format`、`best` |
| 外掛 | 字串（外掛 id） | 外掛描述檔裡的名稱，找不到就用 id | `plugin` |
| 播放器 | 字串：`fb2k`、`aimp`、`winamp`、`vlc` | 播放器的名稱 | `player` |
| 輸出檔 | 整數（write 的 files 的索引，從 0 起） | 那個輸出檔的檔名 | `file`（`export.*`） |
| JSON 指標 | 字串（RFC 6901） | 照原樣（技術細節） | `pointer` |
| 選句 | 字串，值列在 §6 | 不插進句子，用來選句子（§4.1） | `form`、`reason`、`missing` |
| 列舉 | 字串，值列在表中 | 只在細節裡照原樣顯示 | `op` |

- **`diag.truncated` 的 args**：照 formats/README §5.2 保留 `code`（代碼型，被略過的代碼）與 `dropped`（次數）。args 裡的 `code` 和 Diagnostic 自己的 code 在不同層，不會混淆；畫面上顯示那個代碼的短名，CLI 與記錄檔照原樣印代碼。

### 3.4 位置怎麼顯示

照 studio-ui §1.9 的寫法；驗證面板的位置欄、狀態列、影響預覽、尋找的結果、會失去的位置清單、WriteError 的位置清單都一樣。

| 位置 | 寫法 |
|---|---|
| 主軌的行 | 第 N 行 |
| 其他軌的行 | 〈軌名〉 #K（軌名與 K 照 studio-ui §1.9） |
| 單位 | 行的寫法＋「第 M 個」（例：第 4 行第 2 個） |
| 讀音 | 單位的寫法＋「的讀音」；那個單位有好幾份讀音時「的第 R 份讀音」；指到段時再加「第 S 段」 |
| 檔頭標籤 | 檔頭標籤第 T 個（T＝tags 的索引＋1） |
| 原檔的位置 | 原檔第 L 行；有 src_col 時「原檔第 L 行第 C 字」（C 以純量值計，formats/README §4） |
| 只有軌 | 〈軌名〉 |

- N、K、M、R、S 都從 1 起，照顯示當下的 IR 算（識別碼不變，位置會變）。
- 同時有 IR 位置與原檔位置時：位置欄寫 IR 位置（可以跳至），原檔位置放在工具提示與詳細資訊；那一行已經不在（刪掉、併進讀音）時改寫原檔位置，不能跳至。
- CLI 與記錄檔：有原檔位置時印「行:字」；只有 IR 位置時印軌的序號與行的序號（都從 1 起），不印軌名。CLI 讀檔當下知道每一行的原檔行號（讀檔的行來源），所以只有 IR 位置的診斷與辨識結果的各項，也照那一行的原檔行號印（搬到別的軌、併進讀音的行也一樣）；之後才建、沒有原檔行號的行印軌與行的序號（寫法 `track T #N`）；不印識別碼。

---

## 4. 翻譯與組句

### 4.1 `.qm` 的鍵

所有代碼放在同一個 Qt 翻譯內容（context）`Codes`；代碼全域唯一（§2.1），鍵裡不必再帶種類。

| 鍵 | 內容 | 用在 |
|---|---|---|
| `代碼` | 一句話；句中參數寫成 `{名稱}` | 驗證面板、對話框、提示、通知；會失去的分類的工具提示 |
| `代碼#選句參數=值` | 那個值的一句（例：`time.nonstandard_tag#form=comma`） | 有選句參數的代碼；查不到時退回 `代碼` |
| `代碼#label` | 短名（名詞片語，例：「讀音的逐字時間」） | 篩選清單、`diag.truncated` 裡被略過的代碼、代碼型的參數、會失去的類別名、批次轉換的結果摘要 |

- 每個代碼都要有 `代碼` 與 `代碼#label`；有選句參數的代碼，§6 列的每個值都要有 `代碼#選句參數=值`。三種語言（zh-Hant-TW、ja、en）的 `.ts` 都要齊——列入測試（§11）。
- **抽取**：從機器可讀的代碼表（§11）產生一個 Python 模組，每個鍵一行 `translate("Codes", 鍵)`，`pyside6-lupdate` 才抓得到；句子裡有次數參數的鍵多傳一個 n（`translate("Codes", 鍵, None, 1)`），lupdate 才當成要分單複數的訊息（§4.2）。實作：`cargo xtask i18n` 從本份的 §5、§6 產生 `apps/karastella_qt/codes_table.py`，`cargo xtask check` 比對它是不是最新的。

### 4.2 組句

1. 照代碼（與選句參數的值）查鍵，查不到照 §4.1 退回。
2. 句中的 `{名稱}` 照 §3.3 的型別換成顯示的字。
3. 句子裡有次數參數時，把它當 Qt 的 n 傳進去（英文的單複數；一句最多一個次數拿來當 n，有兩個時用 args 表中的第一個）。
4. 一律以 PlainText 顯示（robustness-and-safety §3）。

- **驗證面板的「訊息」欄**＝組好的句子，不是 `message` 欄位（studio-ui §1.3 的「訊息」照這個意思讀）。
- **會失去的分類**：一列＝`代碼#label` 加數量（「{短名}（{數量} 處）」的樣式是介面字串）；工具提示是 `代碼` 那一句；展開後照 §3.4 列位置。
- **WriteError**：句子，下面照 §3.4 列出全部位置（可以跳至）。
- **Studio 與桌面歌詞用同一句**；各自附加的動作（例：桌面歌詞的「到 Studio 的『工具 ▸ 擴充外掛…』」、Studio 的「擴充外掛…」按鈕）是介面字串，放在句子旁邊。

### 4.3 `message`

- 英文，只給 CLI 與記錄檔；GUI 不顯示、不解析（ir-reference §7；robustness-and-safety §6），唯一的例外是 §4.4。
- CLI：一項一行，印位置（§3.4）、嚴重度、代碼與 `message`。記錄檔：時間、嚴重度、代碼、args（JSON）、`message`。兩者都不在地化，回報問題時各語言的人都看得懂。
- 顯示或寫進記錄檔時最多 1,000 字，超過的截斷並加「…」（只影響顯示）。

### 4.4 外掛的代碼查不到翻譯時

- `ext.*`（與任何在 `.qm` 裡查不到的代碼）：顯示「〈外掛名稱〉：{message}」，後面括號附代碼；`message` 當外部字串（PlainText，照 §4.3 截斷）；`message` 是空的只顯示代碼。嚴重度的圖示照常。
- 本表的代碼查不到翻譯是程式錯誤：照同樣的方式顯示（不留空白），並由 §4.1 的測試擋下。

### 4.5 `form` 的格式脈絡（D-2）

決定：`form` 的每個值只有一個、不分格式都成立的意思（§6.1），翻譯寫通用句（例：「小時的位數不是這個格式的標準寫法」）。畫面需要格式名稱時，從這份文件的 SourceInfo.format 取——讀檔的診斷一定和它所屬的文件一起出現；各格式的精確條件在分冊，說明文件可以連過去。

---

## 5. 全表

- **嚴重度**：錯誤、警告、資訊、提醒＝error、warning、info、reminder；不是診斷的種類寫「—」（匯出提示固定是資訊）。
- **產生於**：讀檔、讀檔（外掛）、驗證、辨識、讀專案檔、偵測、批次整理、寫檔、寫檔（模擬讀回）、寫檔（寫出後的偵測）、匯出流程、取得位元組、寫出位元組、桌面歌詞、播放器通道、本機通道、樣式包、設定模組、記錄檔、外掛載入、音訊。
- **暫定**：要等驗收 spike 或之後的規格（§2.3）才能定的；代碼先留著，參數與值到時候可以改。
- **定義出處**：最先定這個代碼（或它的條件）的地方；本份新增或改過的寫「本份」。簡稱：ir＝ir-reference；README、lrc、srt、webvtt、ass＝formats 的各份；AC＝authoring-conventions；metadata＝metadata-and-info-block；robustness＝robustness-and-safety；ext-abi＝extension-and-abi；design 的各份只寫檔名。

### 5.1 讀檔

| 代碼 | 嚴重度 | 產生於 | args | 意思 | 定義出處 |
|---|---|---|---|---|---|
| `time.negative` | 錯誤 | 讀檔 | — | 時間是負的：存 0，原文留在 raw | ir §2、§6.3；lrc §3.2；srt §3.2；webvtt §3.4；ass §3.5 |
| `time.out_of_range` | 錯誤 | 讀檔 | — | 時間超過 IR 的上限（359,999,999 ms）：存上限（`@Ruby` 內嵌的時間也是，每一處一條） | ir §2、§6.3；lrc §3.2、§6.2 第 7 點；srt §3.2 |
| `time.extra_tag` | 錯誤 | 讀檔 | — | 連續的時間標記裡多出來的（連續三個以上的中間、`@Ruby` 內嵌多出來的、WebVTT 多出來的時間戳）：不採用，原文留著 | ir §5.3；lrc §4.3、§6.2 第 7 點；webvtt §4.1、§4.2 |
| `time.malformed_tag` | 錯誤 | 讀檔 | — | 有時間標記的外形，卻讀不出值：照樣佔位置，那裡當作沒有時間 | lrc §3.2；webvtt §3.5 |
| `time.nonstandard_tag` | 資訊 | 讀檔 | form：選句（§6.1） | 讀得出，但不是這個格式的標準寫法；寫出時改成標準寫法 | lrc §3.2；srt §3.2 表二；webvtt §3.4 表二；ass §3.5 表二 |
| `time.player_mismatch` | 警告 | 讀檔 | form：選句（§6.1） | 主流播放器讀不了、或讀法和本工具不同的時間寫法（只有字幕格式；§6.3） | README §10.8；srt §3.2 表一；webvtt §3.4 表一；ass §3.5 表一、§3.7 |
| `time.tag_like_text` | 資訊 | 讀檔 | — | 看起來像壞掉的時間標記或時間行的文字：照文字讀 | lrc §3.2；srt §3.2；webvtt §3.4；本份 §9 第 8 項 |
| `line.repeat_with_word_times` | 警告 | 讀檔 | copies：次數 | 一行多個時間，原本有逐字時間：逐字時間只留給第一份 | ir §5.6；lrc §4.5 |
| `reading.unresolved_time` | 警告 | 讀檔 | number：編號 | `@Ruby` 比到的親文字沒有時間（寫了範圍的不套用；沒寫範圍的照套，但不帶逐字時間） | ir §4.7；lrc §6.2 第 4 點 |
| `reading.ruby_overlap` | 警告 | 讀檔 | first?：編號（細節）；second?：編號（細節） | 兩份ルビ套到同一處：只套優先的那一份 | ir §4.7；lrc §6.2 第 5 點；webvtt §4.2；本份 §9 第 5 項 |
| `reading.ruby_invalid` | 錯誤 | 讀檔 | reason：選句（§6.2） | 這一份ルビ的寫法不成立：不套用，原文照留 | lrc §6.1；webvtt §4.2；ass §3.8 |
| `reading.ruby_numbering` | 警告 | 讀檔 | — | `@Ruby` 的編號不是從 1 連續（整份一次） | lrc §6.1 |
| `reading.ruby_unused` | 資訊 | 讀檔 | number：編號 | 這一條 `@Ruby` 沒有套到任何地方（多半是親文字打錯） | lrc §6.2 第 8 點 |
| `reading.ruby_time_dropped` | 錯誤 | 讀檔 | — | 讀音從單位第一個字開始，第一段的開始存不下：丟掉 | ir §6.1；lrc §6.2 第 7 點；webvtt §4.2；ass §3.8 |
| `text.decode_replaced` | 錯誤 | 讀檔 | count：次數 | 這一行有解不出來的位元組，換成 U+FFFD（每行一條） | README §3.2；本份 §9 第 12 項 |
| `text.encoding_guessed` | 資訊 | 讀檔 | encoding：編碼；basis：選句（§6.2）；level：列舉 `likely`、`probable`（細節） | 編碼是自動偵測猜的，有相當把握（很可能、大概） | encoding-detection §3.4、§5.2、§6 |
| `text.encoding_uncertain` | 警告 | 讀檔 | encoding：編碼；reason：選句（§6.2）；alternatives?：編碼清單（細節） | 編碼是猜的，可能解錯了（信心級距「猜的」，或偵測不出來而照 UTF-8 讀） | encoding-detection §5.2、§6；dialogs §9.1「編碼信心低」 |
| `text.encoding_mismatch` | 警告 | 讀檔 | encoding：編碼；detected：編碼；level：列舉 `certain`、`likely`、`probable`、`guess`（細節） | BOM、音檔標籤宣告或格式規定的編碼，和自動偵測的結果不同 | encoding-detection §3.3、§3.5、§6 |
| `text.leading_bom` | 資訊 | 讀檔 | — | 去掉 BOM 之後文字開頭還有 U+FEFF（照內容讀；簽章類的格式特徵可能因此認不出） | encoding-detection §3.6、§6 |
| `meta.conflicting_offset` | 警告 | 讀檔 | — | 兩族都有讀得出的偏移標籤：採用和檔案格式同一族的 | ir §5.4；lrc §5 |
| `meta.offset_out_of_range` | 錯誤 | 讀檔 | — | 偏移超出 ±86,400,000 ms：存界限值 | ir §2；lrc §5 |
| `meta.offset_invalid` | 警告 | 讀檔 | key：字串 | 偏移標籤的值讀不出整數：不採用 | ir §5.4；lrc §5 |
| `meta.duplicate_tag` | 資訊 | 讀檔 | key：字串 | 同一個檔頭標籤出現第二次以後（`@Ruby` 以編號判斷） | lrc §5、§6.1；ass §3.3 |
| `meta.unknown_tag` | 資訊 | 讀檔 | key：字串 | 認不得的檔頭標籤：照原樣保留 | lrc §5 |
| `meta.multiple_tags_in_line` | 資訊 | 讀檔 | — | 同一行有兩個以上 ID 標籤：整行當沒有時間的文字 | lrc §3.1.1 |
| `cue.bad_timing` | 錯誤 | 讀檔 | missing：選句（§6.2） | 時間讀不出：這一行沒有開始、結束或兩者（SRT、WebVTT 一律兩者） | srt §3.2；webvtt §3.4；ass §3.5；本份 §9 第 6 項 |
| `cue.missing_index` | 資訊 | 讀檔 | — | SRT 的 cue 沒有序號 | srt §3.3 |
| `cue.missing_blank` | 資訊 | 讀檔 | — | cue 前面少了空行 | srt §3.3；webvtt §3.2 |
| `cue.blank_line` | 資訊 | 讀檔 | — | SRT 的 cue 文字裡有空行（多數播放器在那裡就結束 cue） | srt §3.3 |
| `cue.stray_text` | 資訊 | 讀檔 | — | SRT 第一個 cue 之前有文字 | srt §5 |
| `cue.timing_extra` | 資訊 | 讀檔 | — | SRT 結束時間後面有不是座標的文字 | srt §3.2 |
| `vtt.bad_signature` | 錯誤 | 讀檔 | — | 第一行不是 `WEBVTT` 簽章：瀏覽器不讀這個檔；寫出一律寫標準簽章 | webvtt §3.1、§6.1 |
| `vtt.not_utf8` | 警告 | 讀檔 | — | 不是用 UTF-8 解的（瀏覽器一律當 UTF-8） | webvtt §3.1 |
| `vtt.unclosed_tag` | 警告 | 讀檔 | — | 沒有 `>` 的 `<`：照文字讀（瀏覽器會把後面的字當標籤吃掉） | webvtt §3.5 |
| `vtt.late_block` | 警告 | 讀檔 | — | 第一個 cue 之後的 STYLE、REGION：瀏覽器會略過（本份由資訊改成警告） | webvtt §3.2；本份 §9 第 7 項 |
| `vtt.header_line` | 資訊 | 讀檔 | — | 檔頭有簽章以外的行（每行一條） | webvtt §5.1 |
| `vtt.stray_block` | 資訊 | 讀檔 | — | 看不懂的區塊：成為原樣行 | webvtt §3.2 |
| `vtt.duplicate_id` | 資訊 | 讀檔 | — | cue 識別碼重複：寫出只寫第一個 | webvtt §3.3 |
| `vtt.ignored_tag` | 資訊 | 讀檔 | — | 瀏覽器會略過的標籤：留在模板與 raw | webvtt §3.5 |
| `vtt.bad_lang` | 資訊 | 讀檔 | — | `<lang>` 的註記或 `Language:` 的值不合 BCP 47：不當語言 | webvtt §4.4 |
| `ass.bad_format` | 錯誤 | 讀檔 | — | `Format:` 行沒有 Start、End 或 Text：它管到的事件都成原樣行 | ass §3.4 |
| `ass.bad_event` | 錯誤 | 讀檔 | — | 事件的欄位不夠：成原樣行 | ass §3.4 |
| `ass.player_mismatch` | 警告 | 讀檔 | kind：選句（§6.2） | 時間以外、播放器之間讀法不同的寫法 | ass §3.3、§3.6 |
| `ass.k_no_param` | 警告 | 讀檔 | — | `\k` 沒有參數：照渲染器當 1 秒 | ass §3.7 |
| `ass.k_bad_param` | 警告 | 讀檔 | — | `\k` 的參數讀不出數字：當 0 | ass §3.7 |
| `ass.k_negative` | 警告 | 讀檔 | — | `\k` 的參數是負的：照算 | ass §3.7 |
| `ass.unknown_section` | 資訊 | 讀檔 | — | 認不得的區段標頭：不切換區段 | ass §3.2 |
| `ass.missing_script_type` | 資訊 | 讀檔 | — | 沒有 `ScriptType:`（VSFilter 可能讀不到事件） | ass §3.3 |
| `ass.missing_format` | 資訊 | 讀檔 | — | 事件區段沒有 `Format:` 行，或事件在它之前：用標準順序 | ass §3.4 |
| `ass.nonstandard_format` | 資訊 | 讀檔 | — | `Format:` 行不是標準的順序或名稱：照它讀 | ass §3.4 |
| `ass.stray_event` | 資訊 | 讀檔 | — | `[Events]` 以外的事件行：成原樣行 | ass §3.4 |
| `ass.unknown_style` | 資訊 | 讀檔 | — | 事件用了沒有定義的樣式 | ass §3.4 |
| `ass.k_sum` | 資訊 | 讀檔 | — | `\k` 的總和和事件長度不同：不修正 | ass §3.7 |
| `ass.karaoke_template` | 資訊 | 讀檔 | — | 套過卡拉 OK 樣板的檔（一個檔一條） | ass §4.1 |
| `ass.fx_without_source` | 資訊 | 讀檔 | — | 有 `fx` 行、沒有來源行：`fx` 行照一般事件讀 | ass §4.1 |
| `plugin.reserved_attr` | 錯誤 | 讀檔（外掛） | key：字串 | 外掛 reader 的輸出在 format_attrs 裡有保留給辨識的鍵：剝掉，不拒收 | ir §6.1、§9；AC §6.5 |
| `diag.truncated` | 資訊 | 讀檔、驗證、讀專案檔 | code：代碼；dropped：次數 | 同一個代碼超過數量上限，其餘略過（一律排在最後；§8） | README §5.2；本份 §8 |

- **編碼的四條**（`text.encoding_guessed`、`text.encoding_uncertain`、`text.encoding_mismatch`、`text.leading_bom`）在開檔決定編碼時產生（sniffer 與 reader 之前），歸「讀檔」；認不出格式（`format.unknown`）與 `karastella detect` 時照樣附上，不算進偵測的上限（§8）。

### 5.2 驗證

時間類的參數一律是有效時間（ir-reference §5.1：畫面上看到的時間）。

| 代碼 | 嚴重度 | 產生於 | args | 意思 | 定義出處 |
|---|---|---|---|---|---|
| `time.non_monotonic` | 警告 | 驗證 | time：時間；prev：時間 | 這個時間比同一條序列裡的前一個早（序列見 ir §6.2；同時開始的行重新開始，行尾只蓋到下一行開頭的只報 `track.overlap`——ir §12.5；同一處只報最具體的一條） | ir §6.2 |
| `time.zero_gap` | 警告 | 驗證 | time：時間 | 相鄰兩個時間相同（重複標籤；行頭＝第一個單位、行尾＝下一行第一個時間不算） | ir §6.2；metadata §4 |
| `time.start_after_end` | 警告 | 驗證 | start：時間；end：時間 | 單位或行的開始晚於它明寫的結束 | ir §6.2 |
| `time.effective_negative` | 警告 | 驗證 | time：時間 | 有效時間是負的（渲染當 0） | ir §5.1、§6.2 |
| `time.beyond_duration` | 警告 | 驗證 | time：時間；duration：長度；count：次數 | 有音檔時，有效時間超出曲長。**同一行只報一條**（time＝這一行最早超出的那一個、count＝這一行超出的時間數；若每個時間各報一條，還沒動工的段落先排的時間會讓 200 條上限一下就滿、蓋掉別的問題）。桌面歌詞用播放器送來的 duration_ms 跑這一條，只記錄 | ir §6.2；overlay-design §8；lyrics-ui §5 |
| `line.head_after_first_word` | 警告 | 驗證 | head：時間；first：時間 | 行頭晚於第一個單位 | ir §6.2 |
| `track.overlap` | 資訊 | 驗證 | end：時間；start：時間 | 同一軌相鄰兩行的時間範圍重疊（end 是前一行的有效結束，start 是這一行的有效開始；同時開始的兩行不算，ir §12.5） | ir §6.2 |
| `reading.time_before_base` | 警告 | 驗證 | time：時間；base：時間 | shared 的行上，讀音的逐字時間早於親文字的時間 | ir §6.2 |
| `reading.after_next_tag` | 警告 | 驗證 | time：時間；next：時間 | shared 的行上，讀音的逐字時間晚於親文字之後的下一個時間標記（寫成 `@Ruby` 時會被夾住） | ir §4.7、§6.2、§12.2 第 9 項 |
| `reading.mid_grapheme` | 警告 | 驗證 | — | 讀音的範圍切在字位叢集中間 | ir §6.1 註、§6.2 |
| `reading.unaligned` | 提醒 | 驗證 | — | 這一行有對不上單位的整行假名（快速修正「自動對齊假名」；§7） | ir §4.8、§6.2、§6.4；本份 §9 第 9 項 |
| `stall.untagged` | 提醒 | 驗證 | — | 漏編的停留字元，間隔達到 `[timing] stall_autofill.detect_gap_ms`（§7） | ir §6.2；space-pullback §4、§5 |
| `text.legacy_marker` | 資訊 | 驗證 | marker：字串 | 文字裡有舊檔的肉眼標記（也檢查 `reading_raw`） | ir §6.3；metadata §3、§4 |
| `meta.title_mismatch` | 資訊 | 驗證 | title：字串；display：字串 | 檔頭的標題和資訊區塊的顯示標題不同（兩個都有值才比；本份由辨識改成驗證） | ir §6.3；metadata §2、§4；本份 §9 第 10 項 |
| `meta.missing_artist_album` | 資訊 | 驗證 | missing：選句（§6.2） | 檔案裡沒有演唱者或專輯的標籤（只在讀入來源是 LRC 系列時） | ir §6.3；metadata §4；本份 §11 |

### 5.3 辨識

| 代碼 | 嚴重度 | 產生於 | args | 意思 | 定義出處 |
|---|---|---|---|---|---|
| `recognize.suggest_simultaneous` | 資訊 | 辨識 | reason：選句（§6.2） | 這一行看起來是同時唱的另一段歌詞：建議改成同時歌詞軌，留在主軌 | ir §6.3 註；AC §6.6 第 14 步、§6.7 第 2～5 點；ass §6；studio-ui §1.9 |
| `recognize.unclassified` | 資訊 | 辨識 | reason：選句（§6.2） | 認不出這一行是翻譯、假名還是同時歌詞：留在主軌 | ir §6.3 註；AC §6.7 第 2、3、4、6、8 點；studio-ui §1.9 |
| `recognize.incomplete` | 資訊 | 辨識 | cap：選句（§6.2） | 自動分軌到了上限還沒做完第一輪：這次整首不分 | ir §6.3 註；AC §6.1 |
| `recognize.layer_copy` | 資訊 | 辨識 | count：次數 | ASS 的效果疊層：這一組的其他層改成原樣行（一組一條，at 指留作歌詞的那一行） | ir §6.3；ass §4.1；AC §6.16 |
| `recognize.record_unmatched` | 資訊 | 辨識 | count：次數 | 照這首記住的設定還原時，有幾項對不回來、已略過 | 本份（lyrics-ui §5；studio-ui §1.7；dialogs §9.3） |

### 5.4 讀專案檔

| 代碼 | 嚴重度 | 產生於 | args | 意思 | 定義出處 |
|---|---|---|---|---|---|
| `struct.duplicate_id` | 錯誤 | 讀專案檔 | id：整數；new_id：整數 | 識別碼重複：後出現的重新發號 | ir §6.1 |
| `struct.main_track` | 錯誤 | 讀專案檔 | problem：選句（§6.2） | 主軌不是恰好一條：沒有就補一條空的，多條時第二條起改成同時歌詞軌 | ir §6.1 |
| `struct.dangling_ref` | 錯誤 | 讀專案檔 | ref：選句（§6.2） | 指到不存在或不合規的對象：丟掉那個指向 | ir §6.1 |
| `struct.invalid_reading` | 錯誤 | 讀專案檔 | rule：選句（§6.2） | 讀音不合結構規則：照 ir §6.1 丟掉或縮短 | ir §6.1 |
| `struct.invalid_field` | 錯誤 | 讀專案檔 | field：選句（§6.2） | 欄位出現在不該有的地方：丟掉或改正 | ir §6.1 |
| `struct.invalid_value` | 錯誤 | 讀專案檔 | problem：選句（§6.2）；pointer：JSON 指標（細節） | 看不懂的列舉值、型別錯誤或超出範圍：丟掉或夾住 | ir §11 |
| `project.unknown_field` | 資訊 | 讀專案檔 | pointer：JSON 指標 | 看不懂的欄位：原樣保留；改到的物件上的在存檔前列出 | ir §11；project-format §3 |
| `project.newer_version` | 資訊 | 讀專案檔 | component：選句（§6.2）；version：整數（細節）；supported：整數（細節） | 這一部分是較新版本的程式存的 | ir §11；project-format §3；本份 §9 第 4 項 |

### 5.5 偵測（與批次整理）

| 代碼 | 嚴重度 | 產生於 | args | 意思 | 定義出處 |
|---|---|---|---|---|---|
| `format.unknown` | 錯誤 | 偵測 | best?：格式（細節）；score?：整數（細節） | 認不出格式（最高分低於 0.5）；score 是最高分的百分比 | README §7.3 |
| `format.plugin_required` | 資訊 | 偵測 | — | 看起來是需要擴充外掛的格式，沒有已安裝的外掛認得它（和 `format.unknown` 一起給） | README §7.4 |
| `meta.inconsistent_credit` | 資訊 | 批次整理 | kind：選句（§6.2）；variants：次數 | 同一批檔的製作資訊寫法不一致（variants 是有幾種寫法） | ir §6.3；metadata §4 |

### 5.6 ReadError

| 代碼 | 嚴重度 | 產生於 | args | 意思 | 定義出處 |
|---|---|---|---|---|---|
| `limit.file_size` | — | 讀檔（取得位元組時也可能） | limit：位元組；actual：位元組 | 檔案太大（§1.3） | README §5.3；robustness §4 |
| `limit.line_count` | — | 讀檔 | limit：次數 | 行數超過上限（一行多個時間的每一份算一行） | README §5.3 |
| `limit.unit_count` | — | 讀檔 | limit：次數 | 單位數超過上限 | README §5.3 |
| `limit.line_length` | — | 讀檔 | limit：位元組 | 有一行太長（at 帶那一行的 src_line） | README §5.3 |
| `limit.timeout` | — | 讀檔 | limit：長度 | 讀檔超過時間上限（唯一和機器快慢有關的結果） | README §5.3 |
| `plugin.invalid_output` | — | 讀檔（外掛） | plugin：外掛；rule：選句（§6.2）；pointer?：JSON 指標（細節） | 外掛 reader 的輸出不合規：整份拒收 | ir §6.1、§9；README §5.1；本份 §9 第 1 項 |
| `plugin.read_failed` | — | 讀檔（外掛） | plugin：外掛；reason：選句（§6.2）；message?：字串（細節；外掛自己的說明，不當指令） | 外掛自己讀檔失敗（回錯誤、當掉、逾時、用光記憶體）：這一次讀不出來，程式照常 | ext-abi §2.4、§2.7；ir §12.6 |
| `project.bad_container` | — | 讀專案檔 | reason：選句（§6.2） | 專案檔的容器讀不出（不是 zip、zip 壞掉、沒有 project.json） | 本份（project-format §3、§5） |
| `project.bad_json` | — | 讀專案檔 | reason：選句（§6.2） | project.json 讀不出來，或不是本工具的專案 | 本份（project-format §2、§3） |
| `project.too_large` | — | 讀專案檔 | what：選句（§6.2）；limit：位元組或數量（細節） | 解開後的大小、檔案數、壓縮比或 JSON 深度超過上限（數值與計法：project-format §2.1） | 本份；project-format §2.1 |

### 5.7 WriteError

| 代碼 | 嚴重度 | 產生於 | args | 意思 | 定義出處 |
|---|---|---|---|---|---|
| `write.negative_time` | — | 寫檔 | count：次數 | 換算偏移進時間之後，有時間變成負的（positions 列出全部） | README §5.4、§8.1；ir §9 |
| `write.out_of_range` | — | 寫檔 | count：次數；max：時間 | 有時間超出這個格式寫得出的範圍（照 raw 寫的行不檢查；positions 列出全部；外掛格式由外掛回報、本程式驗證位置，max 可以沒有） | README §5.4；ir §5.7；lrc §7.2；srt §6.2；ext-abi §2.5 |
| `write.plugin_failed` | — | 寫檔（外掛） | plugin：外掛；reason：選句（§6.2）；rule?：選句（§6.2，`reason` 是 `invalid_output` 時）；message?：字串（細節） | 外掛自己寫檔失敗或輸出不合規：不寫檔，程式照常（沒有位置） | ext-abi §2.5、§2.7；ir §12.6 |

### 5.8 IoError

每個 IoError 都有這三個參數：path：路徑（出問題的檔案或資料夾）；op：列舉（細節）——`read`、`write`、`replace`（改名取代）、`delete`、`list`、`create_dir`；os_error?：整數（細節，作業系統的錯誤號碼）。下表的 args 欄寫「共通」。

| 代碼 | 嚴重度 | 產生於 | args | 意思 | 定義出處 |
|---|---|---|---|---|---|
| `io.not_found` | — | 取得位元組 | 共通 | 找不到這個檔案或資料夾 | 本份（dialogs §3「讀不到檔案」） |
| `io.permission_denied` | — | 取得位元組 | 共通 | 沒有權限（作業系統拒絕） | 本份（dialogs §3） |
| `io.locked` | — | 取得位元組 | 共通 | 被別的程式鎖住（改名取代時先短暫重試，仍失敗才回報） | 本份（dialogs §1、§3） |
| `io.sandbox_denied` | — | 寫出位元組 | 共通 | 沙箱拒絕：要寫的位置不在工作目錄內（含 `..` 越界、符號連結解析後在外面） | 本份（m0 §5；robustness §5；dialogs §3） |
| `io.is_directory` | — | 取得位元組 | 共通 | 要的是檔案，這裡是資料夾 | 本份 |
| `io.not_regular_file` | — | 取得位元組 | 共通 | 不是一般檔案（裝置、管道等） | 本份（lyrics-ui §8） |
| `io.invalid_name` | — | 取得位元組 | 共通 | 檔名不合法（保留名稱、不能用的字元） | 本份（dialogs §3「另存專案」） |
| `io.path_too_long` | — | 取得位元組 | 共通 | 路徑太長 | 本份（dialogs §3） |
| `io.disk_full` | — | 寫出位元組 | 共通 | 磁碟空間不夠（暫存檔寫不完，原檔不受影響） | 本份（dialogs §1） |
| `io.read_failed` | — | 取得位元組 | 共通 | 讀取時的其他錯誤（例：外接碟拔掉、網路磁碟中斷） | 本份 |
| `io.write_failed` | — | 寫出位元組 | 共通 | 寫入時的其他錯誤 | 本份 |
| `io.link` | — | 取得位元組 | 共通 | 這個路徑本身是捷徑、符號連結或 junction，不跟隨（只有「不跟隨連結」的讀法會回它：匯入樣式包） | sandbox-paths §2 |
| `io.exists` | — | 寫出位元組 | 共通 | 目標已經存在、這個操作不取代（安裝樣式包時的同名資料夾） | sandbox-paths §3.6 |

### 5.9 會失去的分類

args 都是「—」：每一類只有數量與位置清單（§3.2）。

| 代碼 | 嚴重度 | 產生於 | args | 意思 | 定義出處 |
|---|---|---|---|---|---|
| `loss.word_time` | — | 寫檔 | — | 逐字時間（單位的開始） | README §8.3 |
| `loss.word_end` | — | 寫檔 | — | 單位的明寫結束 | README §8.3 |
| `loss.line_end` | — | 寫檔 | — | 行尾 | README §8.3 |
| `loss.unit_boundary` | — | 寫檔 | — | 沒有時間的單位的切分點（寫出後會併進前一個單位） | README §8.3 |
| `loss.rounding` | — | 寫檔 | — | 精度下降（捨入） | README §8.3；ir §5.5 |
| `loss.rounding_push` | — | 寫檔 | — | 捨入後為了保持順序往後推的時間，或該推卻碰到不能動的時間、留著相撞的時間 | README §8.3；ir §5.5 |
| `loss.encoding` | — | 寫檔 | — | 所選編碼寫不出的字（換成 `?`），或讀取端會換掉的字 | README §8.1、§8.3、§10.11 |
| `loss.reading` | — | 寫檔（規則與模擬讀回） | — | 讀音（含寫成括號內嵌的讀音） | README §8.3、§8.4、§10.4 |
| `loss.reading_time` | — | 寫檔（規則與模擬讀回） | — | 讀音的逐字時間 | README §8.3、§8.4 |
| `loss.reading_clamped` | — | 寫檔 | — | 讀音的逐字時間被夾住（`@Ruby` 內嵌的時間） | README §8.3；ir §4.7 |
| `loss.reading_unaligned` | — | 寫檔（規則與模擬讀回） | — | 對不齊的整行假名 | README §8.3、§8.4 |
| `loss.reading_form` | — | 寫檔 | — | 原假名行的寫法：併進讀音的假名行這次沒照原樣寫，而文字和原檔不同 | README §8.3；lrc §7.4 |
| `loss.reading_span` | — | 寫檔（規則與模擬讀回） | — | 讀音的分法：好幾份讀音讀回來合成一份 | README §8.3、§8.4 |
| `loss.pair_time` | — | 寫檔 | — | 翻譯、羅馬字行自己的時間 | README §8.3；lrc §7.5 |
| `loss.unpaired_line` | — | 寫檔 | — | 沒寫出的翻譯、羅馬字行 | README §8.3；lrc §7.5 |
| `loss.track` | — | 寫檔（規則與模擬讀回） | — | 軌別、角色與配對 | README §8.3、§8.4 |
| `loss.singer` | — | 寫檔 | — | 演唱者 | README §8.3 |
| `loss.part` | — | 寫檔 | — | 聲部 | README §8.3 |
| `loss.emphasis` | — | 寫檔 | — | 強調 | README §8.3 |
| `loss.meta` | — | 寫檔 | — | 檔頭標籤與曲目資訊 | README §8.3；lrc §7.8 |
| `loss.offset_tag` | — | 寫檔 | — | 沒採用的偏移標籤 | README §8.3；ir §5.4 |
| `loss.passthrough` | — | 寫檔 | — | 原樣行（空行、註解、看不懂的行） | README §8.3 |
| `loss.format_attrs` | — | 寫檔 | — | 格式專屬的屬性與行內標記（換格式、模板對不上時） | README §8.3、§10.7 |
| `loss.line_break` | — | 寫檔 | — | 文字裡的換行、字幕格式併掉的空行 | README §8.3、§10.5 |
| `loss.text_as_tag` | — | 寫檔 | — | 文字裡有讀回來會變成標籤或標記的內容 | README §8.3、§10.5 |
| `loss.duration_cap` | — | 寫檔 | — | 字幕格式的結束時間用到「最後一個字的上限」 | README §8.3；ir §5.2 |
| `loss.untimed` | — | 寫檔 | — | 字幕格式寫不出的沒有時間的行 | README §8.3、§10.11 |

### 5.10 匯出提示

嚴重度固定是資訊；每一種在每個輸出檔最多一條（§8）。

| 代碼 | 嚴重度 | 產生於 | args | 意思 | 定義出處 |
|---|---|---|---|---|---|
| `export.repeat_lines_split` | 資訊 | 寫檔 | count：次數 | 原檔的一行多個時間，這次會一份一行分開寫（count 取 `lrc.repeat_lines`；走原檔位元組捷徑時不給） | dialogs §3.1；lrc §4.5 |
| `export.precision_raised` | 資訊 | 寫檔 | — | 有時間寫不進原檔的精度，整份改用這個寫法的標準精度 | lrc §7.2、§12 L-3；dialogs §3.1 |
| `export.extension_mismatch` | 資訊 | 匯出流程 | suggested：字串；chosen：字串 | 檔名的副檔名和建議的不同（目前只有仕様書的行頭型寫成 `.kra`） | lrc §7.10；dialogs §3.1 |
| `export.ruby_skipped` | 資訊 | 寫檔 | reason：選句（§6.2） | 這次不寫 `@Ruby`，讀音列入會失去 | lrc §6.3；dialogs §3.1 |
| `export.line_too_long` | 資訊 | 寫檔 | count：次數；limit：整數 | 有幾行超過這個格式的字數上限，照寫（目前只有仕様書的 1024 字） | lrc §7.8；dialogs §3.1 |
| `export.readback_unchecked` | 資訊 | 寫檔（模擬讀回） | stage?：列舉 `limit`、`incomplete`、`unmatched`（外掛格式讀回的句數和寫出的行數不同，extension-and-abi W-5；細節） | 模擬讀回做不完：讀回來的分軌沒有核對 | README §8.4；dialogs §3.1 |
| `export.readback_split` | 資訊 | 寫檔（模擬讀回） | count：次數 | 寫出前在主軌的幾行，讀回來會被自動分軌分走 | README §8.4；dialogs §3.1 |
| `export.reopen_encoding` | 資訊 | 寫檔（寫出後的偵測） | file：輸出檔；detected：編碼 | 這個輸出檔重開時編碼可能被認成別的，讀出來的字不同（建議改用 UTF-8；沒有 BOM 的 UTF-16 建議加 BOM） | encoding-detection §8.6 |
| `export.utf16_no_bom` | 資訊 | 寫檔 | file：輸出檔 | 寫成沒有 BOM 的 UTF-16：很多播放器認不得 | encoding-detection §8.6 |
| `export.reopen_unknown` | 資訊 | 寫檔（寫出後的偵測） | file：輸出檔 | 這個輸出檔重開時認不出格式，要指定格式 | README §8.5 |
| `export.reopen_other_format` | 資訊 | 寫檔（寫出後的偵測） | file：輸出檔；format：格式 | 這個輸出檔重開時會被認成別的格式，讀出來的內容不同 | README §8.5 |
| `export.record_not_transferred` | 資訊 | 匯出流程 | — | 這首記住的設定沒有轉給新檔（寫出的檔認不出格式） | ir §9；dialogs §3.1、§9.3 |
| `export.player_mismatch_kept` | 資訊 | 寫檔 | count：次數 | 照原檔保留了幾處播放器讀不了的寫法（§6.3；可以勾「修正播放器讀不了的寫法」；原樣行不在修正範圍，不算） | README §10.8；dialogs §3.1；ass §11.1 |
| `export.singer_not_written` | 資訊 | 寫檔 | count：次數 | 寫成 SRT 時有幾行的演唱者沒有寫出，可以改選依目前演唱者重建 | README §10.12 S-4；dialogs §3.1 |
| `export.cr_newline` | 資訊 | 寫檔 | — | 換行選了單獨的 CR：有些讀取端不認 | srt §6.1；ass §7.1 |
| `export.cue_order_kept` | 資訊 | 寫檔 | count：次數 | WebVTT 有幾處沒照開始時間排（照歌詞的順序），瀏覽器會自己排 | webvtt §11 VTT-1 |
| `export.ass_no_bom` | 資訊 | 寫檔 | — | ASS 用 UTF-8 而沒有 BOM：VSFilter 系的播放器不認 | ass §7.1 |
| `export.ass_long_time` | 資訊 | 寫檔 | — | 有 10 小時以上的時間：Aegisub 讀不了 | ass §7.3 |
| `export.ass_fx_stale` | 資訊 | 寫檔 | — | 卡拉 OK 樣板的來源行改過，產生的 fx 行沒有跟著更新 | ass §12 ASS-1 |
| `export.ass_layers_stale` | 資訊 | 寫檔 | count：次數 | 效果疊層當歌詞的那一層改過，有幾個效果層沒有跟著改 | ass §4.1、§12 ASS-4 |
| `export.ass_furigana_visible` | 資訊 | 寫檔 | — | ルビ寫成振假名語法，直接播放會看到這個語法 | ass §7.5、§12 ASS-2 |
| `export.ass_partial_ruby` | 資訊 | 寫檔 | count：次數 | 有幾處讀音只蓋住單位的一部分、又沒有切分的時間，前後的字會瞬間亮起 | ass §7.5 |
| `export.ass_fullwidth_flag` | 資訊 | 寫檔 | count：次數 | 有幾份讀音以全形「＜」開頭：本工具照樣當歌詞，Aegisub 會當排版旗標吃掉 | ass §12 ASS-5 |

### 5.11 執行期記錄

> `ipc.*`、`channel.*` 依線路協定第 1 版（plugin-ipc §2）：心跳 2 秒、逾時 5 秒；`ipc.bad_message` 的 `fault` 對應 §3.2 的三種不合規；之後新增的代碼（例：`discovery.folder_limit`、外掛的使用者不符、顯示的總量超過上限）登錄在這一節。

| 代碼 | 嚴重度 | 產生於 | args | 意思 | 定義出處 |
|---|---|---|---|---|---|
| `overlay.lyrics_not_found` | 資訊 | 桌面歌詞 | — | 找不到這首的歌詞（找過的地方寫在記錄檔的 message） | lyrics-ui §5；plugin-ipc §4 |
| `overlay.reload_failed` | 警告 | 桌面歌詞 | path：路徑；cause：代碼 | 歌詞檔被改寫後重讀失敗，保留舊版（cause 是失敗的代碼，例：`io.locked`） | lyrics-ui §5 |
| `overlay.display_limit` | 警告 | 桌面歌詞 | — | 歌詞超過顯示的上限（整首的組數、單位數或字數）：整首不顯示，提示「歌詞檔超過上限」 | lyrics-ui §5 |
| `overlay.display_failed` | 錯誤 | 桌面歌詞 | — | 建顯示時間軸時出錯（原因寫在 message）：這首不顯示 | overlay-design |
| `overlay.simultaneous_overflow` | 資訊 | 桌面歌詞 | — | 同時歌詞超過預留的列數：多的那幾行不顯示 | overlay-design |
| `overlay.slow_ui` | 資訊 | 桌面歌詞 | what：選句（§6.2）；ms：長度 | 畫面上的一個動作花了超過 200 ms；只寫記錄檔、不提示，用來找選單卡住的原因 | lyrics-ui §5 |
| `overlay.record_unmatched` | 資訊 | 桌面歌詞 | count：次數 | 這首記住的設定有幾項對不回來（程式更新、辨識設定改過之後）：對得回來的照記住的還原，其餘略過 | lyrics-ui §3.7、§5 |
| `discovery.folder_limit` | 警告 | 桌面歌詞 | limit：整數 | 歌詞資料夾裡的檔案超過掃描的上限（合計）：只用掃到的部分。**已不再發出**（歌詞資料夾已無上限；代碼保留不重用） | plugin-ipc §4 |
| `overlay.lyrics_problems` | 資訊 | 桌面歌詞 | count：次數 | 歌詞有幾個問題（讀檔診斷裡錯誤與警告的數目，不含 `text.encoding_*`——編碼另有提示，encoding-detection §7.4；各條另外記錄） | lyrics-ui §5 |
| `overlay.font_missing` | 警告 | 桌面歌詞 | font：字串 | 設定的字型不存在：改用下一個字型或系統預設 | lyrics-ui §5；overlay-design §3 |
| `overlay.glyph_missing` | 警告 | 桌面歌詞 | script：字串；font?：字串（細節） | 字型缺字：改用下一個字型（每種文字記一次） | lyrics-ui §5；overlay-design §3 |
| `overlay.hotkey_failed` | 警告 | 桌面歌詞 | hotkey：字串；reason：選句（§6.2） | 熱鍵註冊失敗（暫定：原因的值等各平台實測） | lyrics-ui §3.5、§5 |
| `ipc.pipe_busy` | 錯誤 | 播放器通道 | — | 播放器通道被其他程式佔用，收不到播放器資訊（暫定：通道的命名與端點等 SP8） | lyrics-ui §5；plugin-ipc §7 |
| `ipc.desktop_unavailable` | 警告 | 播放器通道 | — | 只在 Linux：讀不到桌面環境的播放器資訊（工作階段匯流排連不上或中斷）；每 5 秒重試，外掛來源照常 | plugin-ipc |
| `ipc.version_mismatch` | 警告 | 播放器通道 | player：播放器；side：選句（§6.2）；plugin_version?：整數（細節）；lyrics_version?：整數（細節） | 外掛的協定版本和桌面歌詞不相容（暫定：版本的寫法隨線路協定定） | plugin-ipc §2；lyrics-ui §5 |
| `ipc.timeout` | 警告 | 播放器通道 | player：播放器 | 外掛連線中斷（逾時）：隱藏這個來源的歌詞（暫定：心跳與逾時隨線路協定、SP8 定） | lyrics-ui §5；plugin-ipc §6 |
| `ipc.bad_message` | 警告 | 播放器通道 | player?：播放器（細節）；fault?：列舉 `schema`、`version`、`too_long`（細節） | 收到不合規的訊息，丟棄（暫定：線路協定定稿時補齊） | plugin-ipc §7 |
| `ipc.adapter_log` | 錯誤或警告（照外掛送來的等級） | 播放器通道 | player：播放器 | 播放器外掛送來的錯誤或警告，內容在 message（暫定：欄位隨線路協定定） | plugin-ipc §2、§7；lyrics-ui §3.1 |
| `channel.untrusted_peer` | 錯誤 | 本機通道 | — | 本機通道的另一端不是你本人的行程：不送任何訊息（暫定） | lyrics-ui §8 |
| `channel.bad_message` | 警告 | 本機通道 | — | 收到不合規的訊息，丟棄（暫定） | lyrics-ui §8 |
| `channel.timeout` | 警告 | 本機通道 | app：選句（§6.2） | 另一個程式沒有回應（暫定） | lyrics-ui §8 |
| `channel.launch_failed` | 錯誤 | 本機通道 | app：選句（§6.2） | 另一個程式啟動失敗（暫定） | lyrics-ui §8 |
| `skin.rejected` | 警告 | 樣式包 | skin：字串；reason：選句（§6.2） | 樣式包驗證不過：拒絕匯入或拒載；啟動掃描、熱重載時保留上一個可用的版本 | lyrics-ui §3.6；overlay-design §6；robustness §8 |
| `skin.not_found` | 警告 | 樣式包 | skin：字串 | 目前套用的樣式包找不到：改用內建預設 | lyrics-ui §3.6、§5 |
| `skin.asset_failed` | 警告 | 樣式包 | skin：字串；asset：字串 | 樣式包的字型超過上限或解碼失敗：降級成預設樣式（第 1 版不收圖片） | overlay-design §6 |
| `skin.key_ignored` | 資訊 | 樣式包 | skin：字串；key：字串 | `skin.toml` 裡有不認得的鍵，或只屬於你的設定（螢幕、位置、行為、熱鍵、時間偏移、模式…）：略過，其他照用 | overlay-design §6 |
| `skin.value_ignored` | 資訊 | 樣式包 | skin：字串；key：字串 | `skin.toml` 裡有一個鍵的型別或值域不對：那一個鍵當作沒寫 | overlay-design §6 |
| `skin.file_skipped` | 資訊 | 樣式包 | skin：字串；asset：字串 | 系統雜檔（`Thumbs.db`、`.DS_Store`、`desktop.ini`）：略過、不複製 | overlay-design §6 |
| `skin.file_unused` | 資訊 | 樣式包 | skin：字串；asset：字串 | 樣式包裡有字型檔但 `[skin] fonts` 沒列：照收、不載入 | overlay-design §6 |
| `skin.font_shadowed` | 資訊 | 樣式包 | skin：字串；family：字串 | 樣式包附的字型和已安裝的字型同名：不載入、用已安裝的那一份（和介面用到的字型同名時也不載入） | overlay-design §6 |
| `font.rejected` | 錯誤 | 字型 | path：路徑；reason：選句（§6.2） | 「加入字型…」被拒：檔不是合格的字型、格式不支援、檔太大，或使用者字型資料夾已經滿了 | design/font-library §2、§3 |
| `settings.invalid_value` | 警告 | 設定模組 | key：字串 | 設定檔或記住的編碼紀錄裡有一筆值看不懂（例：解析不了的編碼標籤）：那一筆當作沒有 | encoding-detection §7.3、§7.7 |
| `settings.corrupt` | 錯誤 | 設定模組 | line?：整數（細節）；file?：字串（細節，程式自己記的檔時是它的名稱，例：`records/audio.json`） | 設定檔損壞：用預設值執行，不覆寫壞檔。程式自己記的檔（記住的紀錄、介面狀態、待決清單；settings §9）損壞時當作空的，同樣不覆寫 | lyrics-ui §5；settings §9 |
| `settings.unknown_key` | 資訊 | 設定模組 | key：字串；source?：選句（§6.2） | 設定檔（或專案檔的設定）裡有不認得或不能覆寫的鍵：保留不刪、不使用 | settings §4、§5 |
| `settings.newer_version` | 警告 | 設定模組 | — | 設定檔是較新版本的程式存的：照認得的鍵讀，不寫回（設定畫面唯讀） | settings §5 |
| `settings.not_writable` | 警告 | 設定模組 | — | 設定資料夾不能寫：這次的變更不會存（後果由介面另外寫，例：無法偵測當機） | lyrics-ui §5；dialogs §3.2、§9.2 |
| `settings.workdir_unavailable` | 警告 | 設定模組 | reason：選句（§6.2） | 工作目錄不能用：要寫檔的功能停用 | lyrics-ui §5；dialogs §1 |
| `log.write_failed` | 警告 | 記錄檔 | path：路徑 | 記錄檔寫不進去（錯誤仍留在記憶體） | lyrics-ui §5 |
| `plugin.api_mismatch` | 警告 | 外掛載入 | plugin：外掛；source：選句（§6.2）；expected?：整數（細節）；actual?：整數（細節） | 外掛的 API 版本不符：拒載 | ext-abi §2.3；dialogs §9 |
| `plugin.bad_descriptor` | 警告 | 外掛載入 | path：路徑；rule：選句（§6.2） | 外掛描述檔驗證不過：拒載 | ext-abi §2.1、§2.2；dialogs §9 |
| `plugin.load_failed` | 錯誤 | 外掛載入 | plugin：外掛；reason?：選句（§6.2） | 外掛載入失敗；之後要用這個外掛讀或寫時，也用這個代碼當 ReadError／WriteError（不帶 reason，ext-abi §2.10 第 13 項） | ext-abi §2.1、§2.3 |
| `plugin.duplicate` | 資訊 | 外掛載入 | plugin：外掛；path：路徑 | 同一個外掛 id 出現在兩個搜尋路徑：用排前面的，這一個略過 | ext-abi §2.1 |
| `plugin.sniff_failed` | 資訊 | 外掛執行 | plugin：外掛 | 外掛偵測格式時出錯、用完計算量或回了不合理的分數：這次算 0 分（每次執行每個外掛記一次） | ext-abi §2.6 |
| `plugin.suspended` | 警告 | 外掛執行 | plugin：外掛 | 外掛連續 3 次當掉或逾時：這次執行先不用它（重新啟動程式或在「擴充外掛…」按「重試」才恢復） | ext-abi §2.6；dialogs §9；lyrics-ui §5 |
| `audio.missing` | 警告 | 音訊 | path：路徑 | 專案記的音檔不見了（暫定：音訊子系統的細部規格） | project-format §3；studio-ui §1.7 |
| `audio.decode_failed` | 錯誤 | 音訊 | path：路徑 | 音檔解碼失敗（暫定：SP3） | dialogs §3；studio-ui §1.7 |
| `audio.hash_mismatch` | 警告 | 音訊 | path：路徑 | 選的音檔長度相同、雜湊不同：可能是重新編碼，或是不同版本（暫定） | dialogs §3 |
| `audio.length_mismatch` | 警告 | 音訊 | path：路徑；expected：長度；actual：長度 | 選的音檔長度不同：時間可能對不上（暫定） | dialogs §3 |
| `audio.playback_stopped` | 警告 | 音訊 | reason：選句（§6.2） | 播放被外部停止（暫定：SP1） | tap-flow §1.2、§7 |
| `audio.too_large` | 錯誤 | 音訊 | path：路徑；what：選句（§6.2）；limit：位元組（細節） | 音檔太大或太長：檔案或解開後的取樣超過上限（檔案 2 GiB、解開後 2 GiB） | robustness §4 |
| `audio.output_failed` | 錯誤 | 音訊 | reason：選句（§6.2） | 開不了輸出裝置（暫定） | tech-stack §2 |

### 5.12 命令列結束碼

照 D-3 的建議：

| 結束碼 | 意思 | 什麼時候 |
|---|---|---|
| 0 | 成功 | 每個檔都讀到、寫出了；可能有診斷、會失去的資訊與提示。`detect` 認不出格式也是 0（認不出就是它的答案） |
| 1 | 有檔案失敗 | 至少一個檔 IoError、ReadError、WriteError；`convert`、`batch`、`validate`、`roundtrip` 遇到認不出格式（`format.unknown`）也算。`batch` 照樣處理其他檔 |
| 2 | 用法錯誤 | 參數不對、缺參數、認不得的旗標或格式代號、看不懂的編碼標籤（encoding-detection §7.6）；什麼都沒做 |
| 3 | 內部錯誤 | 程式本身出錯（例：攔到的 panic）；印出可以回報的資訊 |
| 4 | 檢查沒通過 | 給了 `--fail-on=error`（或 `warning`）而有那個等級以上的診斷；`roundtrip` 比對不同 |

- 同時符合好幾個時取優先的：3 ＞ 2 ＞ 1 ＞ 4 ＞ 0。

---

## 6. `form` 與其他選句參數的值

### 6.1 時間寫法的 `form`

每個值只有一個意思，而且不分格式都成立；下表的意思就是翻譯的通用句要說的事。「NS」＝`time.nonstandard_tag`（播放器照讀），「PM」＝`time.player_mismatch`（播放器讀不了或讀法不同），「—」＝這個格式不用這個值。各格式「怎樣算」與判定順序仍以分冊為準（lrc §3.2、srt §3.2、webvtt §3.4、ass §3.5、§3.7）。

| 值 | 唯一的意思 | LRC | SRT | WebVTT | ASS |
|---|---|---|---|---|---|
| `minute_digits` | 分的位數不是這個格式的標準寫法 | NS | NS | PM | NS |
| `second_digits` | 秒的位數不是這個格式的標準寫法 | NS | NS | PM | NS |
| `hour_digits` | 小時的位數不是這個格式的標準寫法 | — | NS | NS | NS |
| `minute_over_59` | 分寫了 60 以上（照算） | — | NS | PM | NS |
| `second_over_59` | 秒寫了 60 以上（照算） | NS | NS | PM | NS |
| `fraction_digits` | 小數的位數不是這個格式的標準寫法 | NS | PM | PM | PM |
| `comma` | 用逗號當小數點，這個格式的標準不是逗號 | NS | — | PM | PM |
| `dot_form` | 用點當小數點，這個格式的標準不是點 | NS（只在仕様書） | PM | — | — |
| `no_hours` | 沒有寫小時，這個格式的標準要寫 | — | PM | — | PM |
| `hours` | 寫了小時，這個格式的標準不寫 | NS | — | — | — |
| `seconds_only` | 只寫到秒（沒有小數），不是這個檔的標準寫法 | NS | — | — | — |
| `colon_form` | 用冒號寫法（`mm:ss:xx`），不是這個格式的標準寫法 | NS | — | — | — |
| `empty_field` | 時間裡有空的欄位（當 0） | NS | — | — | — |
| `negative_sign` | 時間寫了負號 | NS | NS | PM | NS |
| `spaces` | 空白不是標準寫法（多了、少了，或用了別種空白字元） | NS | NS | NS | NS |
| `bracket` | 這個位置用了這個格式不用的括號種類 | NS | — | — | — |
| `k_fraction` | `\k` 的長度寫了小數 | — | — | — | PM |

- 盤點列的「同一個值、意思相反或不同」（`hour_digits`、`fraction_digits`、`negative_sign`、`spaces`、`minute_digits`）都改用上表的通用意思：各格式的標準不同，但「不是這個格式的標準寫法」在每一種都成立；`negative_sign` 只說「寫了負號」，結果是不是負的另由 `time.negative` 表示（WebVTT 兩條都給，其他格式結果是負的只給 `time.negative`）。沒有值需要改名。
- 同一個值在不同格式掛在 NS 或 PM（8 個值）不影響意思：「播放器讀不讀得懂」由代碼表示，翻譯鍵也分開（`time.nonstandard_tag#form=…`、`time.player_mismatch#form=…`，§4.1）。

### 6.2 其他選句參數

| 代碼 | 參數 | 值 | 意思 |
|---|---|---|---|
| `ass.player_mismatch` | kind | `key_case` | Script Info 的鍵寫成別的大小寫，libass 不採用這個設定（修正時寫成標準大小寫） |
| `ass.player_mismatch` | kind | `brace_escape` | 區塊外的反斜線加大括號：libass 顯示成括號，本工具與 VSFilter、Aegisub 不當跳脫（修不了） |
| `text.encoding_guessed` | basis | `utf16_pattern` | 位元組的規律像沒有 BOM 的 UTF-16 |
| `text.encoding_guessed` | basis | `statistics` | 照統計猜的舊式編碼 |
| `text.encoding_guessed` | basis | `escape_sequence` | ISO-2022-JP 的跳脫序列 |
| `text.encoding_guessed` | basis | `utf8_lenient` | UTF-8 夾了少量壞位元組（壞的那幾行另有 `text.decode_replaced`） |
| `text.encoding_uncertain` | reason | `low_evidence` | 非 ASCII 的字太少，證據不夠 |
| `text.encoding_uncertain` | reason | `suspicious_chars` | 照猜的編碼解出控制字元或私用區的字 |
| `text.encoding_uncertain` | reason | `fallback` | 猜不出來，照 UTF-8 讀 |
| `reading.ruby_invalid` | reason | `fields` | 欄位超過四欄（LRC） |
| `reading.ruby_invalid` | reason | `base` | 親文字是空的 |
| `reading.ruby_invalid` | reason | `time` | 範圍的開始或結束有字但讀不出時間（LRC） |
| `reading.ruby_invalid` | reason | `reading` | 讀音是空的 |
| `cue.bad_timing` | missing | `both` | 開始與結束都讀不出（SRT、WebVTT 一律是這個值） |
| `cue.bad_timing` | missing | `start` | 開始讀不出，結束照讀（ASS） |
| `cue.bad_timing` | missing | `end` | 結束讀不出，開始照讀（ASS） |
| `meta.missing_artist_album` | missing | `artist` | 沒有演唱者的標籤 |
| `meta.missing_artist_album` | missing | `album` | 沒有專輯的標籤 |
| `meta.missing_artist_album` | missing | `both` | 兩種都沒有 |
| `meta.inconsistent_credit` | kind | `label` | 標籤頭的寫法不一致 |
| `meta.inconsistent_credit` | kind | `colon` | 冒號的寫法不一致 |
| `recognize.suggest_simultaneous` | reason | `word_times` | 有逐字時間，退出翻譯欄（AC §6.6 第 14 步） |
| `recognize.suggest_simultaneous` | reason | `same_class` | 和主行同一種文字、這一組又不缺翻譯；ASS 是同類的樣式（AC §6.7 第 3 點；ass §6） |
| `recognize.suggest_simultaneous` | reason | `same_text` | 和主行文字相同、時間不同，而這一組已經有假名行（AC §6.7 第 4 點） |
| `recognize.suggest_simultaneous` | reason | `duet` | 同一句不同的人唱（AC §6.7 第 5 點） |
| `recognize.unclassified` | reason | `no_column` | 它的欄不成立（整首只有少數幾句有） |
| `recognize.unclassified` | reason | `ambiguous` | 分不出是哪一欄 |
| `recognize.unclassified` | reason | `maybe_translation` | 和主行同類，可能就是這一組缺的翻譯（AC §6.7 第 3 點） |
| `recognize.unclassified` | reason | `other` | 其他（例：都不缺的相同行、沒有缺的中性行） |
| `recognize.incomplete` | cap | `time` | 到了時間上限（Studio 開檔、手動重跑、桌面歌詞） |
| `recognize.incomplete` | cap | `compute` | 到了總計算量上限（CLI、批次轉換、模擬讀回） |
| `struct.main_track` | problem | `missing` | 沒有主軌：補一條空的 |
| `struct.main_track` | problem | `multiple` | 有好幾條主軌：第二條起改成同時歌詞軌 |
| `struct.dangling_ref` | ref | `pair` | 配對指到不存在或不合規的行 |
| `struct.dangling_ref` | ref | `singer` | 演唱者的 id 不在演唱者表裡 |
| `struct.dangling_ref` | ref | `after_line` | 檔頭標籤的錨點指到不存在的行 |
| `struct.invalid_reading` | rule | `segments` | 各段相接不等於讀音文字 |
| `struct.invalid_reading` | rule | `base` | 範圍超出字數，或 from 不小於 to |
| `struct.invalid_reading` | rule | `span` | 跨行、被跨到的範圍裡有別的讀音，或同一個單位的讀音重疊、沒排好 |
| `struct.invalid_reading` | rule | `first_segment` | shared 的行上，從單位第一個字開始的讀音第一段存了開始 |
| `struct.invalid_field` | field | `passthrough` | 原樣行有 id、kind、raw、format_attrs 以外的欄位 |
| `struct.invalid_field` | field | `reading_end` | 不是 independent 的行有 reading_end |
| `struct.invalid_field` | field | `reading_unaligned` | 有 reading_unaligned 的行不是 independent |
| `struct.invalid_field` | field | `scheme` | 羅馬字軌以外的軌有 scheme |
| `struct.invalid_value` | problem | `enum` | 看不懂的列舉值 |
| `struct.invalid_value` | problem | `type` | 型別錯誤 |
| `struct.invalid_value` | problem | `range` | 超出範圍（夾住） |
| `project.newer_version` | component | `container` | 專案檔的容器（format_version）較新：唯讀開啟 |
| `project.newer_version` | component | `ir` | IR（ir_version）較新：唯讀開啟 |
| `project.newer_version` | component | `recognition` | 開檔時的辨識結果較新：只不用這份結果，其他照常編輯、原樣寫回 |
| `plugin.invalid_output` | rule | `schema` | 違反 ir.schema.json |
| `plugin.invalid_output` | rule | `duplicate_id` | 違反 ir §6.1：識別碼 |
| `plugin.invalid_output` | rule | `main_track` | 違反 ir §6.1：主軌 |
| `plugin.invalid_output` | rule | `dangling_ref` | 違反 ir §6.1：指向 |
| `plugin.invalid_output` | rule | `invalid_reading` | 違反 ir §6.1：讀音 |
| `plugin.invalid_output` | rule | `invalid_field` | 違反 ir §6.1：欄位 |
| `plugin.invalid_output` | rule | `encoding` | SourceInfo.encoding 不是看得懂的編碼標籤（encoding-detection §3.6） |
| `plugin.invalid_output` | rule | `diagnostic` | 診斷的代碼、嚴重度或選句值不合 §2.4 |
| `plugin.invalid_output` | rule | `size` | 輸出超過大小、深度或數量的上限（ext-abi §2.4） |
| `plugin.invalid_output` | rule | `source` | SourceInfo.options 有外掛不能寫的鍵（ext-abi §2.4） |
| `plugin.read_failed` | reason | `error` | 外掛自己回了錯誤 |
| `plugin.read_failed` | reason | `crashed` | 外掛當掉 |
| `plugin.read_failed` | reason | `timeout` | 用完計算量，或超過 30 秒的牆鐘保險（ext-abi §2.6） |
| `plugin.read_failed` | reason | `out_of_memory` | 超過記憶體上限 |
| `plugin.read_failed` | reason | `suspended` | 這次執行已暫停使用這個外掛（`plugin.suspended`） |
| `write.plugin_failed` | reason | `error` | 外掛自己回了錯誤 |
| `write.plugin_failed` | reason | `crashed` | 外掛當掉 |
| `write.plugin_failed` | reason | `timeout` | 用完計算量，或超過 30 秒的牆鐘保險（ext-abi §2.6） |
| `write.plugin_failed` | reason | `out_of_memory` | 超過記憶體上限 |
| `write.plugin_failed` | reason | `suspended` | 這次執行已暫停使用這個外掛（`plugin.suspended`） |
| `write.plugin_failed` | reason | `invalid_output` | 輸出不合規（細節在 rule） |
| `write.plugin_failed` | rule | `schema` | 違反 ir.schema.json 的 `write_output` |
| `write.plugin_failed` | rule | `size` | 超過大小或數量的上限（ext-abi §2.5） |
| `write.plugin_failed` | rule | `diagnostic` | losses、notices 的代碼或嚴重度不合 §2.4 |
| `write.plugin_failed` | rule | `write_output` | 違反 ext-abi §2.5 的其他規則（檔案的組合、換行、Base64 解不開、位置對不到） |
| `plugin.api_mismatch` | source | `export` | 不合的是模組的 `koto_api_version` 回的版本 |
| `plugin.api_mismatch` | source | `descriptor` | 不合的是描述檔的版本 |
| `plugin.bad_descriptor` | rule | `size` | 描述檔超過大小上限 |
| `plugin.bad_descriptor` | rule | `toml` | TOML 解析不了 |
| `plugin.bad_descriptor` | rule | `unknown_key` | 有不認得的鍵 |
| `plugin.bad_descriptor` | rule | `missing` | 少了必要的鍵 |
| `plugin.bad_descriptor` | rule | `type` | 型別不合 |
| `plugin.bad_descriptor` | rule | `range` | 值超出範圍或上限 |
| `plugin.bad_descriptor` | rule | `version` | 描述檔的版本比程式新 |
| `plugin.bad_descriptor` | rule | `id_mismatch` | id 和資料夾名稱不同 |
| `plugin.bad_descriptor` | rule | `duplicate_format` | 同一個外掛裡格式 id 重複 |
| `plugin.bad_descriptor` | rule | `module` | 模組的檔名不合（含路徑或不是 `.wasm`），或檔案不存在 |
| `plugin.bad_descriptor` | rule | `link` | 外掛資料夾、描述檔或模組檔是連結 |
| `plugin.load_failed` | reason | `invalid` | 不是合法的 Wasm 模組（編譯不過） |
| `plugin.load_failed` | reason | `imports` | 模組有匯入（外掛不能要任何權限；ext-abi §2.3） |
| `plugin.load_failed` | reason | `exports` | 少了必要的匯出，或型別不對 |
| `settings.unknown_key` | source | `global` | 不認得的鍵在設定檔裡 |
| `settings.unknown_key` | source | `project` | 在專案檔的設定裡（含不能被專案覆寫的鍵） |
| `project.bad_container` | reason | `not_zip` | 不是 zip |
| `project.bad_container` | reason | `corrupt` | zip 壞掉，解不開 |
| `project.bad_container` | reason | `no_project_json` | 沒有 project.json |
| `project.bad_container` | reason | `unsupported_method` | 用了不支援的壓縮方法（只接受 stored、deflate） |
| `project.bad_container` | reason | `encrypted` | 有加密的項目 |
| `project.bad_container` | reason | `bad_path` | 項目的名稱不安全（絕對路徑、`..`、反斜線、保留名稱…） |
| `project.bad_container` | reason | `duplicate_name` | 有不分大小寫重複的名稱 |
| `project.too_large` | what | `entries` | 項目太多 |
| `project.too_large` | what | `json_size` | project.json 太大 |
| `project.too_large` | what | `json_depth` | project.json 巢狀太深 |
| `project.too_large` | what | `entry_size` | 單一項目太大 |
| `project.too_large` | what | `total_size` | 合計太大 |
| `project.too_large` | what | `ratio` | 壓縮比太高 |
| `project.bad_json` | reason | `syntax` | 不是合法的 JSON |
| `project.bad_json` | reason | `not_object` | 最外層不是物件 |
| `project.bad_json` | reason | `not_project` | `format` 不是 `karastella-project`（或改名前的 `kotonoha-project`） |
| `project.bad_json` | reason | `no_lyric` | 沒有 `lyric`，或它不是物件 |
| `export.ruby_skipped` | reason | `entries` | 字典的條目超過 1 萬條 |
| `export.ruby_skipped` | reason | `line_limit` | 寫出後會超過讀檔的行數上限 |
| `export.ruby_skipped` | reason | `verify` | 驗證 8 次仍不一致 |
| `overlay.hotkey_failed` | reason | `in_use` | 被其他程式佔用 |
| `overlay.hotkey_failed` | reason | `unsupported` | 這個平台或桌面不支援全域熱鍵 |
| `overlay.hotkey_failed` | reason | `permission` | 需要系統權限（例：macOS 的「輔助使用」） |
| `overlay.hotkey_failed` | reason | `invalid_key` | 這個按鍵不能當熱鍵（不認得，或沒有修飾鍵） |
| `overlay.hotkey_failed` | reason | `os_error` | 作業系統拒絕（其他原因） |
| `overlay.slow_ui` | what | `menu` | 打開選單 |
| `overlay.slow_ui` | what | `save` | 寫設定 |
| `overlay.slow_ui` | what | `ui_state` | 寫介面狀態 |
| `ipc.version_mismatch` | side | `plugin_older` | 外掛比較舊：請更新外掛 |
| `ipc.version_mismatch` | side | `lyrics_older` | 桌面歌詞比較舊：請更新桌面歌詞 |
| `channel.timeout`、`channel.launch_failed` | app | `studio` | 對方是 Studio |
| `channel.timeout`、`channel.launch_failed` | app | `lyrics` | 對方是桌面歌詞 |
| `skin.rejected` | reason | `not_declarative` | 含 shader、QML 或腳本 |
| `skin.rejected` | reason | `too_large` | 總大小超過上限 |
| `skin.rejected` | reason | `too_many_files` | 檔案數超過上限 |
| `skin.rejected` | reason | `bad_manifest` | `skin.toml` 讀不出或不合格式 |
| `skin.rejected` | reason | `path_escape` | 引用的路徑在樣式包資料夾外 |
| `skin.rejected` | reason | `link` | 含捷徑、符號連結或 junction |
| `skin.rejected` | reason | `too_deep` | 資料夾太深（樣式包資料夾本身是第 0 層，最多到第 3 層） |
| `skin.rejected` | reason | `bad_font` | 字型的結構不對（不是單一的 TrueType／OpenType 字型、表格解不開、沒有家族名） |
| `skin.rejected` | reason | `color_font` | 字型帶 SVG 或 sbix 彩色字表 |
| `skin.rejected` | reason | `case_clash` | 包裡有兩個只差大小寫的檔名 |
| `skin.rejected` | reason | `bad_name` | 名稱不合格（`[skin] name` 是空的、太長或有控制字元；檔名不能用） |
| `skin.rejected` | reason | `unknown_format` | 不認得的格式版本（`[skin] format` 不是 1） |
| `skin.rejected` | reason | `bad_extension` | 有不收的副檔名（例：圖片） |
| `skin.rejected` | reason | `unreadable` | 讀不到（權限、外接碟拔掉之類） |
| `font.rejected` | reason | `bad_font` | 不是合格的字型（表格解不開、沒有字型家族名稱） |
| `font.rejected` | reason | `unsupported` | 不支援的格式（ttf、otf、ttc、otc 以外） |
| `font.rejected` | reason | `too_large` | 檔超過 64 MiB |
| `font.rejected` | reason | `too_many` | 使用者字型資料夾已經有 300 個字型檔 |
| `settings.workdir_unavailable` | reason | `missing` | 不存在（例：外接碟拔掉） |
| `settings.workdir_unavailable` | reason | `read_only` | 唯讀 |
| `audio.playback_stopped` | reason | `device_removed` | 輸出裝置拔除 |
| `audio.playback_stopped` | reason | `stream_error` | 串流錯誤 |
| `audio.playback_stopped` | reason | `system` | 系統中斷音訊 |
| `audio.too_large` | what | `file` | 音檔 |
| `audio.too_large` | what | `pcm` | 解開後的取樣 |
| `audio.output_failed` | reason | `no_device` | 沒有輸出裝置 |
| `audio.output_failed` | reason | `device_not_found` | 選的裝置找不到 |
| `audio.output_failed` | reason | `backend` | 音訊系統回報錯誤 |

- `skin.rejected`、`overlay.hotkey_failed`、`audio.playback_stopped`、`audio.too_large`、`audio.output_failed` 的值是暫定（§5.11）。

### 6.3 播放器讀不了的寫法：哪些代碼算

formats/README §10.8 說這種寫法給 `time.player_mismatch`「或分冊的警告」；統一的清單：

| 代碼 | 算的範圍 | 「修正播放器讀不了的寫法」修什麼 |
|---|---|---|
| `time.player_mismatch` | 全部的 `form` | 寫成標準寫法（`k_fraction` 寫成整數） |
| `ass.player_mismatch` | 只有 `kind`＝`key_case` | 鍵寫成標準的大小寫 |
| `vtt.unclosed_tag` | 全部 | 寫成 `&lt;` |
| `vtt.late_block` | 全部 | 搬到第一個 cue 之前 |

- 讀檔時有清單裡的代碼（在歌詞行上；原樣行不算，ass §11.1），才在 SourceInfo.options 記 `subtitle.player_mismatch`＝`on`。
- `export.player_mismatch_kept` 的 N＝這次照原文、照模板寫出的 cue 裡，清單裡的寫法的處數（formats/README §10.8）。
- `ass.player_mismatch` 的 `brace_escape` 修不了，不算：記了 `on` 或算進 N，會讓你以為勾了選項就修得好。

---

## 7. 提醒與設定鍵

**規則**
- 嚴重度是提醒的代碼，每個對應一個 `[reminders]` 鍵，值 `ask`（預設）或 `never`；`never` 時不再產生（robustness-and-safety §6）。新增提醒類代碼時，同時登錄設定鍵（settings §8.7）。
- **鍵名＝代碼把 `.` 換成 `_`**（例：`reading.unaligned` → `reading_unaligned`）。例外只有既有的 `stall_autofill`（space-pullback §4、§5，settings §8.7），照留。space-pullback §4 寫的 `reminders.stall_autofill` 就是 `[reminders] stall_autofill` 的點號寫法，同一個鍵。
- 驗證面板與「工具 ▸ 驗證」的「此類提醒不再顯示」把那個鍵設成 `never`；「工具 ▸ 重設所有提醒」全部改回 `ask`；選項「提醒」頁逐項改（studio-ui §3.2 S14、dialogs §9.2）。

| 代碼 | 設定鍵 | `ask` 時 | 快速修正 |
|---|---|---|---|
| `stall.untagged` | `[reminders] stall_autofill` | 驗證面板列出；觸發門檻是 `[timing] stall_autofill.detect_gap_ms`（預設 200） | 停留字元補完 ▸ |
| `reading.unaligned` | `[reminders] reading_unaligned` | 驗證面板列出 | 自動對齊假名（加進 S14，§9 第 32 項） |

**三種「可以關掉」的界線**

| 機制 | 對象 | 作用範圍 | 存在哪裡 | 怎麼找回 |
|---|---|---|---|---|
| 提醒 | 嚴重度是提醒的診斷（目前兩個） | 整個程式、所有歌 | `[reminders]`（程式設定資料夾） | 選項「提醒」頁、「重設所有提醒」 |
| 辨識的建議的「略過這一項」 | `recognize.suggest_simultaneous`、`recognize.unclassified`（資訊） | 這個專案的這一項 | 專案的工作狀態（studio-ui §1.9） | 復原；重新辨識 |
| 對話框的「不再顯示」 | 對話框裡的一般資訊提示（介面字串，不是代碼；dialogs §1） | 整個程式 | 照 D-4 | 照 D-4 |

- glossary「提醒」的定義「可關閉的建議類診斷」只指嚴重度是提醒的那兩個；辨識的建議是資訊類，用「略過這一項」，不經 `[reminders]`。
- 時間丟失的確認永遠沒有「不再詢問」（dialogs §1），三種機制都不包括它。

---

## 8. 數量上限

| 種類 | 上限 | 超過時 |
|---|---|---|
| 讀檔的診斷 | 同一個代碼 200 條（讀檔選項的資源上限，可調） | 略過，最後加一條 `diag.truncated`（formats/README §5.2） |
| 驗證的診斷 | 同一個代碼 200 條，每次驗證重算（和讀檔用同一個設定值） | 同上，`diag.truncated` 的產生於是驗證；「修復逆序…」等指令的預覽自己算完整的清單，不受這個上限影響 |
| 讀專案檔的診斷 | 同一個代碼 200 條 | 同上；存檔前列出的看不懂的欄位照物件上保留的算，不受影響 |
| 辨識的診斷 | 不設上限 | —（和辨識結果一項對一項；受行數上限 100,000 限制） |
| 偵測的診斷 | 最多 2 條（編碼的四條另計，§5.1） | — |
| 會失去的分類 | writer 回傳完整的位置清單 | 匯出對話框與 CLI 每類顯示數量與前 20 個位置（dialogs §3.1）；Studio 經 PyO3 取清單時可以只取前 20 個 |
| WriteError 的位置 | 完整清單（formats/README §5.4） | 匯出對話框全部列出、可以跳至 |
| 匯出提示 | 每個代碼在每個輸出檔最多一條（數量寫在 args） | —（總數不超過 `export.*` 的代碼數 × 輸出檔數） |
| 執行期記錄 | 通知與提示照 lyrics-ui §5 的「一次」；記錄檔裡同一個代碼、同樣的 args 連續出現時，60 秒內合併成一條並記次數；「最近的錯誤」每個播放器 100 筆（lyrics-ui §3.1） | 60 秒是定值，不開放設定（settings §8.10） |

- `diag.truncated` 自己不受上限（每個被截斷的代碼一條）；排序一律在最後。
- 驗證與讀專案檔的診斷數量上限沿用 `[limits] diagnostics_per_code`（settings §8.15），不另開鍵。

---

## 9. 不一致的處理

規格各份之間原本說法不同的地方，統一如下：

| # | 矛盾 | 處理 |
|---|---|---|
| 1 | `plugin.invalid_output` 列在 ir §6.3 的診斷表，ir §9、README §5.1、§5.3、dialogs §3 卻當讀檔失敗；也沒有 args 寫出是哪個外掛 | 改成 ReadError（§5.6），args：`plugin`、`rule`（選句）、`pointer`（細節）；從 ir §6.3 的診斷表移出（§12） |
| 2 | `form` 同一個值各格式意思不同，Diagnostic 又沒有格式 | 每個值定一個不分格式都成立的意思（§6.1），翻譯寫通用句；需要格式名時照 D-2 |
| 3 | `.diag.json` 不比 args，樣本卻要測每一種 `form` | `.diag.json` 改成也比 args（`message` 照舊不比）；README §9 同步 |
| 4 | `project.newer_version` 兩種情境共用、沒有 args | 加選句參數 `component`：`container`、`ir`（整份唯讀）／`recognition`（只不用辨識結果）；`version`、`supported` 當細節 |
| 5 | `reading.ruby_overlap` 的 args 依格式不同 | `first`、`second` 改成可以省略的細節參數（§3.3）；句子不用它們，LRC 照給、WebVTT 不給，同一句都成立 |
| 6 | `cue.bad_timing` 在 ASS 可能只壞一邊，沒有 args | 加選句參數 `missing`：`both`、`start`、`end`；SRT、WebVTT 一律 `both` |
| 7 | `vtt.late_block` 是資訊，S-6 卻會修它；「N 處」算不算它沒寫 | 改成警告（和同樣會被修的 `vtt.unclosed_tag` 一致，也合 README §10.8「或分冊的警告」）；列進 §6.3 的清單，記 `subtitle.player_mismatch`、算進 N |
| 8 | `time.tag_like_text` 的意思依格式；webvtt §11 稱它「提醒」 | 意思統一成「看起來像壞掉的時間標記或時間行的文字，照文字讀」；webvtt §11 的「提醒」改成「提示（資訊）」——「提醒」是嚴重度的名稱 |
| 9 | `reading.unaligned` 產生於驗證還是辨識 | 只由驗證給：辨識把整行假名放進 reading_unaligned，驗證看到這個欄位就給提醒，不會重複；ir §4.8、AC §6.6 第 5 步的「給」改成「驗證會給」 |
| 10 | `meta.title_mismatch` 在 ir 是辨識，在 metadata 是 validator | 改成驗證：比 Meta.title 與資訊區塊辨識填的顯示標題（title_display），兩個都有值才比；改了標題或按「同步 [ti] 與顯示標題…」之後由驗證重算 |
| 11 | tap-flow §7 把逆序、零間隔標成「錯誤圖示」，代碼卻是警告 | tap-flow §7 改成「警告圖示與底線」；嚴重度不變 |
| 12 | README §3.2 沒寫 `text.decode_replaced` 的 args 名稱 | 定名 `count`（次數）；README §3.2 補上 |
| 13 | ir §9 的 losses 只附前 20 個位置，README §6 的換格式測試要完整清單 | writer 回傳完整的位置清單，對話框與 CLI 只顯示前 20 個（§8）；ir §9 改 |
| 14 | 「結構診斷」同時指常見錯誤（`time.negative` 等）與 `struct.*` | 「結構」只留給 ir §6.1 的結構規則（`struct.*`）；glossary「結構診斷碼」改名「常見錯誤的診斷」，metadata §4 的標題、docs/README 同步 |
| 15 | 「播放器讀不了的寫法」沒有統一的清單 | §6.3 定清單；清單裡的代碼才記 `subtitle.player_mismatch`、才算進 `export.player_mismatch_kept` 的 N；`brace_escape` 修不了、不算 |
| 16 | `time.negative` 和 `write.negative_time` 命名法不同；兩個 `out_of_range` 範圍不同 | 不改名（兩邊都已確認、引用很多）：`time.*` 是讀到超過 IR 上限，`write.*` 是寫出時超過目標格式的範圍；全表的意思欄寫明 |
| 17 | robustness §2 寫 `非單調`，看起來像代碼 | 改寫成 `time.non_monotonic`；glossary、space-pullback 的「非單調」是術語，照留 |
| 18 | 範圍名同時用在代碼與鍵 | 代碼的完整字串不得和任何鍵相同，列出長得像的（§2.5）；`.qm` 只收代碼；新代碼不用 `lrc`、`srt`、`subtitle` 當範圍（§2.3） |
| 19 | 提醒的設定鍵命名沒有規則 | 新鍵＝代碼把 `.` 換成 `_`；`stall_autofill` 是既有的例外，照留；space-pullback §4 的 `reminders.stall_autofill` 就是同一個鍵（§7） |
| 20 | ext-abi §2 的 KotoErr、m0 §5 的 `Err(PermissionDenied)` 是另一套名稱 | m0 §5 改成 `io.sandbox_denied`；KotoErr 改用本表的代碼（`ParseError` 刪除：讀檔只有兩種失敗），ABI 層自己的狀態（參數錯、版本不符）留給第 4 步 |
| 21 | 「讀不到檔案」的代碼沒定 | 新種類 IoError（§1.3、§5.8） |
| 22 | writer 的提示沒有通道也沒有代碼 | 代碼在 §5.10；通道照 D-1 |
| 23 | 多數代碼的 args、ReadError 與 WriteError 的結構沒定 | 結構 §3.2；每個代碼的 args 在 §5 |
| 24 | `.qm` 的鍵與 `form` 的格式資訊沒定 | §4.1、§4.5；D-2 |
| 25 | 外掛能回傳哪些代碼、查不到翻譯怎麼顯示 | §2.4、§4.4 |
| 26 | 執行期的錯誤（桌面歌詞、播放器通道、樣式包、設定檔…）沒有代碼 | §5.11：已被引用的先定下來，其餘保留範圍（§2.3） |
| 27 | 專案檔與音訊的錯誤沒有代碼 | 專案檔：`project.bad_container`、`project.bad_json`（ReadError），`project.too_large`（暫定）；音訊：`audio.*`（暫定） |
| 28 | 批次轉換的「編碼信心低」、擴充外掛的拒載與當掉、選項寫入失敗沒有代碼 | 補上編碼、外掛與設定的代碼（細節見表後） |
| 29 | CLI 的結束碼沒定 | §5.12；D-3 |
| 30 | 驗證的診斷沒有數量上限 | 同一個代碼 200 條，和讀檔用同一個設定；`diag.truncated` 也用在驗證與讀專案檔（§8） |
| 31 | dialogs §3.1 說代碼查翻譯見 editor-design §8，那裡沒寫 | 改成 formats/README §8.3 與本份 §4 |
| 32 | studio-ui S14 的快速修正沒有 `reading.unaligned` | S14 加「自動對齊假名」（studio-ui §3.2 與 .html） |

第 28 項的處理：

- `text.encoding_uncertain`（與 `text.encoding_guessed`、`text.encoding_mismatch`、`text.leading_bom` 由 encoding-detection §6 定，已對齊）
- `plugin.api_mismatch`、`plugin.bad_descriptor`、`plugin.load_failed`（暫定）、`plugin.load_crashed`
- `settings.not_writable`

---

## 10. 設計決定

- **D-1**：writer 要不要有回報「提示」的通道（匯出對話框 ⓘ 那一串：一行多個時間會分開寫、精度改了、`@Ruby` 這次不寫、照原檔保留了播放器讀不了的寫法、讀回來會被分走、會被認成別的格式…）
  - **決定**：要：`write` 回傳 { files, losses, notices }；notices 用 Diagnostic 的結構（嚴重度固定資訊、範圍 `export.*`，§5.10），寫出後的格式偵測與模擬讀回的提示也放這裡；匯出對話框、快速匯出、批次轉換與 CLI 看到同一份。
    - 會改已確認的 ir §9 與 m0 §3 的回傳型別（§12）。代價：writer 多一個輸出；外掛 writer 的外殼也要有這一欄
  - **未採用的做法**：
    - A：不改契約，由匯出對話框自己算。代價：多數提示要 writer 內部才知道的數字（照原文寫了哪些 cue、`@Ruby` 為什麼沒寫、精度有沒有改），對話框得重做一次 writer 的判斷，容易算得不一樣；批次轉換與 CLI 看不到。
    - B：塞進 losses 當特別的分類。代價：不用加欄位，但「會失去」和「說明」混在一起，formats/README §8.3 與 dialogs §3.1 明寫提示不是會失去的資訊
- **D-2**：`form` 的翻譯要不要看格式（同一個值，各格式的標準寫法不同）
  - **決定**：通用句：每個值只有一個不分格式都成立的意思（§6.1，例：「小時的位數不是這個格式的標準寫法」）；畫面要寫格式名時，從文件的 SourceInfo.format 取——讀檔的診斷一定有這份文件。Diagnostic 與 Schema 不改。代價：句子比較抽象，不會寫出「標準是兩位」這種細節（要看說明或分冊）
  - **未採用的做法**：
    - B：讀檔時 args 加 `format`。代價：每條時間診斷多一個重複的參數，外掛也要填；要照格式分句的話，鍵變成（代碼、form、格式）的組合，翻譯量乘上格式數。
    - C：Diagnostic 加 format 欄位。代價：要改 ir §7 與 Schema，外掛的輸出跟著改，其他種類的診斷用不到這一欄
- **D-3**：CLI 的結束碼：有錯誤級的診斷算不算失敗
  - **決定**：不算：0 全部成功（可能有診斷）、1 有檔案讀不到、讀檔失敗或寫檔失敗、2 用法錯誤、3 內部錯誤；另加旗標 `--fail-on=error`（或 `warning`），給了而有那個等級以上的診斷時結束碼是 4（`roundtrip` 比對不同也是 4；§5.12）。代價：多一個旗標；預設下 `validate` 找到錯誤也回 0，CI 要記得加旗標
  - **未採用的做法**：
    - A：有錯誤級的診斷就算失敗（結束碼 1），不加旗標。代價：讀檔是全函式，真實歌詞常有解碼失敗、多出來的標籤，批次轉換會大量回 1，腳本分不出「讀不到」和「讀到了但有錯誤」。
    - B：只有 `validate` 在有錯誤級的診斷時回 1，其他照上面的決定。代價：同一個檔在不同指令的結束碼不同
- **D-4**：對話框裡一般資訊提示的「不再顯示」存在哪裡，「重設所有提醒」管不管它們（dialogs §1 只說可以不再顯示）
  - **決定**：也存在 `[reminders]`，鍵名 `hint_<提示的名稱>`（`ask`、`never`）；選項「提醒」頁在提醒類診斷後面加一小段「對話框的提示」；「重設所有提醒」一起改回 `ask`——要找回被關掉的東西只有一個地方。代價：「提醒」頁混了兩種東西（驗證面板的提醒、對話框的提示）
  - **未採用的做法**：另開 `[hints]`：「提醒」頁只放提醒類診斷，「重設所有提醒」不管對話框的提示，另給一顆「重設對話框的提示」。代價：多一個設定區段與一顆按鈕，要找回被關掉的提示時不容易想到

---

## 11. 依原則決定的事項

- **`plugin.invalid_output` 改成 ReadError**：它是讀檔兩種失敗之一、沒有文件可回（ir §9），不能當診斷；args 帶外掛 id 與違反的規則（§5.6、§6.2），「開檔失敗」寫得出是哪個外掛、哪一條規則。
- **IoError 是獨立的種類**（`io.*`，§5.8）：讀不到檔案和讀到了但不能用分開寫（dialogs §3），也照 ir §9「讀寫錯誤在取得位元組的那一層」。取得位元組的那一層先看檔案大小，超過時直接回 `limit.file_size`。
- **losses 給完整的位置清單**：ir §9 的「附前 20 個位置」和 README §6 的測試（每類的完整清單）矛盾；完整清單才測得了，畫面照舊只顯示前 20 個（§8）。
- **`.diag.json` 也比 args**：不然樣本清單裡「每一種 `form`」測不到。
- **`vtt.late_block` 改成警告**，並定「播放器讀不了的寫法」的清單（§6.3）。
- **產生於的兩處修正**：`meta.title_mismatch` 改成驗證（改了標題要能重算）；`reading.unaligned` 只由驗證給（辨識只放資料）。
- **`project.newer_version` 加選句參數 `component`**，不拆成兩個代碼：意思都是「這一部分是較新版本存的」，後果依部分不同。
- **參數分句中與細節**（§3.3）：可以省略的參數不進句子，同一個代碼在不同格式有沒有某個參數，句子都成立（`reading.ruby_overlap`）。
- **`cue.bad_timing` 加 `missing`**：ASS 可能只壞一邊。
- **驗證類的時間參數用有效時間**：畫面上看到、輸入的都是有效時間（ir §5.1）。
- **外掛自訂代碼用 `ext.*`**（§2.4）：只能用本表的讀檔代碼或 `ext.*`；查不到翻譯時顯示外掛名稱、`message` 與代碼（§4.4）；不合規就整份拒收（ir §6.1 不修補外掛輸出）。外掛隨附翻譯檔留待外掛契約處理；影響小，之後可以放寬。
- **執行期記錄用 Diagnostic 的結構**、沒有 `at`；只有要記錄或要寫原因的事件才有代碼，單純的狀態是介面字串（§1.6、§1.8）。
- **讀檔的診斷列在驗證面板**，描述原檔、編輯不重算；重新開啟專案時從 `source/` 重讀基準，照樣列出（§1.2）。
- **`diag.truncated` 保留 args 名稱 `code`**：它是代碼型的參數，和 Diagnostic 的 code 在不同層；改名要改已確認的 README §5.2，沒有功能上的好處。
- **`time.negative`／`write.negative_time`、兩個 `out_of_range` 不改名**（§9 第 16 項）。
- **「結構」只給 `struct.*`**：glossary「結構診斷碼」改名「常見錯誤的診斷」。
- **`meta.missing_artist_album` 只在讀入來源是 LRC 系列時給**：SRT、WebVTT、ASS 沒有這兩個鍵，給了也補不進去；新文件不知道要寫成哪種格式，也不給（匯出時的 `loss.meta` 另外會列）。
- **新增的診斷**：編碼的四個（`text.encoding_guessed`、`text.encoding_uncertain`、`text.encoding_mismatch`、`text.leading_bom`；條件與級距在 encoding-detection §5、§6）、`recognize.record_unmatched`（桌面歌詞要記錄、提示，Studio 的提示列也用它）。
- **`message` 的規則**：英文、一行、顯示與記錄最多 1,000 字；CLI 與記錄檔一律印代碼與 `message`，不在地化（§4.3）。
- **參數改名**（讓同名參數同型別）：
  - `ass.player_mismatch` 的 `form` 改 `kind`（`form` 只給時間寫法）；`recognize.incomplete` 的 `limit` 改 `cap`；`reading.after_next_tag` 的 `limit` 改 `next`；`skin.asset_failed` 的 `file` 改 `asset`；
  - `project.newer_version` 的 `part` 改 `component`（避免和 IR 的聲部撞名）；`export.readback_unchecked` 的 `reason` 改 `stage`、`ipc.bad_message` 的改 `fault`（列舉不叫 `reason`）。
  - formats/ass §3.3、§3.6 若寫了參數名一併改。
- **機器可讀的代碼表**：§5 與 §6 實作時放一份機器可讀的版本（一列一個代碼：代碼、種類、嚴重度、產生於、參數的名稱與型別、句中或細節、選句的值），Rust 的列舉、`.ts` 的鍵（§4.1）、翻譯齊不齊、代碼和鍵有沒有撞名（§2.5）都從它產生或檢查；放在倉庫的位置照 workspace 佈局。
- **匯出流程的檢查 CLI 也做**：`-o` 的副檔名和 writer 建議的不同時，CLI 一樣印 `export.extension_mismatch`（只印，不改檔名）。
- **每個 `export.*` 在每個輸出檔最多一條**，數量寫在 args（§8）。
- **執行期記錄的合併**：同一個代碼、同樣的 args 連續出現時合併，免得一個一直送錯誤訊息的外掛把記錄檔灌滿（純防禦；數值暫定）。

---

## 12. 和 IR 的關係

ir-reference 依本文件修訂的項目（Schema 依 D-2 不需修改）：

1. **§6.3**：
   - 「完整代碼表」改成指向本份；`plugin.invalid_output` 移出診斷表，寫進註裡和 `limit.*` 並列（ReadError）；`meta.title_mismatch` 的產生於改成驗證；`vtt.late_block` 改成警告。
   - 加 `text.encoding_guessed`、`text.encoding_uncertain`、`text.encoding_mismatch`、`text.leading_bom`、`recognize.record_unmatched`；`diag.truncated` 的產生於加驗證、讀專案檔。
   - 註裡加「ReadError、WriteError、IoError、會失去的分類、匯出提示、執行期記錄的代碼見 diagnostics」。
2. **§6.2**：`reading.unaligned` 只由驗證給；`stall.untagged` 的條件加上 `[timing] stall_autofill.detect_gap_ms`；驗證的診斷數量上限見本份 §8。
3. **§6.4**：設定鍵的命名規則（本份 §7）。
4. **§7**：args 的型別規則、句中與細節參數、位置的顯示指向本份 §3；`message` 是一行的英文。
5. **§9 讀**：「讀寫錯誤發生在取得位元組的那一層」補上它的代碼是 IoError（`io.*`）；外掛輸出不合規的 ReadError 帶 `plugin`、`rule`；ReadError 的結構指向本份 §3.2。
6. **§9 寫**：losses 附完整的位置清單（對話框只顯示前 20 個）；WriteError 帶 positions；照 D-1 回傳 { files, losses, notices }。
7. **§4.8**：「給 `reading.unaligned` 提醒」改成「驗證會給」。
8. **§11**：`project.newer_version` 帶 `component`；容器或 project.json 讀不出時是 ReadError（`project.bad_container`、`project.bad_json`）；`struct.*` 帶選句參數（本份 §6.2）。
9. **附錄 C** 加兩列：`plugin.invalid_output` 是診斷還是失敗 → ReadError；losses 只附前 20 個還是完整清單 → 完整清單（本份 §9 第 1、13 項）。
10. **Schema**：依 D-2 不需修改（`diagnostic` 的 code 樣式、args 的型別都已符合本文件）。外掛 writer 的外殼用 `diagnostic` 表示 notices。
