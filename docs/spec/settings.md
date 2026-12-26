# 設定（`karastella.toml`）與記住的紀錄

> **狀態：已確認**（決定見 §10）。取代 extension-and-abi §3 的草案：把各份文件寫著「設定彙整時定」「待補鍵」的設定收成一份。雙重視角（使用者觀點／技術觀點）。
> 依據：sandbox-paths §5（位置）、design/dialogs §9.2（Studio 選項）、design/lyrics-ui §2、§3（桌面歌詞設定）、ir-reference §9（讀寫選項與辨識設定）、formats/README §8.2（寫檔選項完整清單）、encoding-detection §7、§8（記住的編碼、寫出）、extension-and-abi §2（外掛）。標「Y-n」的是 §10 的設計決定。

---

## 1. 範圍

**使用者觀點**：所有「預設值」與「你的偏好」放在一個設定檔 `karastella.toml`；Studio 和桌面歌詞共用它，在畫面上改，不必手寫。另外有幾份程式自己記的東西（例：這首的漢字當作中文、這個檔要用 Big5 開、視窗上次的位置），放在同一個資料夾的獨立檔裡；記住的紀錄可以一鍵清除。

**技術觀點**：
- **設定**（§3～§8）：`karastella.toml`。誰讀：Studio、桌面歌詞；CLI 見 Y-1（不讀，加 `--config` 才讀）。
- **專案層**：Studio 選項裡設成「只用在本專案」的值，存在專案檔的 `settings`（project-format §2；design/dialogs §9.2）。鍵名與 `karastella.toml` 相同，表示法見 §4。
- **記住的紀錄**（§9.1）：依音檔記住的選擇、依歌詞檔「這首記住的設定」、記住的編碼。不在 `karastella.toml`。
- **介面狀態**（§9.2）：工作區配置、對話框與視窗的位置與大小、最近開啟的檔案。程式自己寫、不給人手改，不在 `karastella.toml`。
- **不在這裡的**：專案的工作狀態（project-format）、樣式包本身（`skin.toml`，overlay-design §6）、作業系統對話框自己記的最近位置（design/dialogs §1.1）。

## 2. 位置

- **程式設定資料夾**——沙箱的寫入例外，只有設定模組可寫。位置照 sandbox-paths §5（寫死，不用函式庫的預設值；由核心的一個函式算出，GUI 與桌面歌詞都向核心要）：

| 平台 | 位置 |
|---|---|
| Windows（安裝版、一般資料夾版） | `%LOCALAPPDATA%\Karastella\`（逐裝置校正值、螢幕位置只屬於這台電腦，不放會漫遊的 `%APPDATA%`） |
| Windows（可攜模式） | 程式資料夾**裡面**的 `settings\` |
| macOS | `~/Library/Application Support/Karastella/` |
| Linux | `$XDG_CONFIG_HOME/karastella/`（沒設時 `~/.config/karastella/`）；Flatpak 版是沙箱給的對應位置 |

- **可攜模式**（只有 Windows 資料夾版）：程式資料夾裡有一個名為 `karastella-portable`（改名前的 `kotonoha-portable` 也認）的**一般檔案**（不是資料夾或連結；內容不看）時成立。那裡不能寫時明確告知（`settings.not_writable`），不默默改存別處。可攜模式下 `workdir` 在程式資料夾所在的磁碟上時存成相對於程式資料夾的路徑（隨身碟換了磁碟代號也找得到），其他時候存絕對路徑。
- **改名後的搬移**（Kotonoha → Karastella；docs/design/branding.md §4；核心 `settings::migrate`）：設定檔名由 `kotonoha.toml` 改為 `karastella.toml`，資料夾名稱照上表改。
  - 程式第一次以新名稱啟動、新的設定資料夾還不存在而舊的（`%LOCALAPPDATA%\Kotonoha\`、`~/Library/Application Support/Kotonoha/`、`~/.config/kotonoha/`）存在時，**整個複製**到新位置（先複製到同層的暫存資料夾、逐檔核對內容後才改名；連結不跟、檔案鎖不複製）。
  - 舊資料夾保留不刪，Studio 在狀態列、桌面歌詞在系統匣提示一次；複製失敗就用新的空白設定開啟並提示原因、不碰舊資料夾。
  - 同一個資料夾裡（可攜模式、開發版）只有舊的 `kotonoha.toml` 時複製一份成 `karastella.toml`（舊的保留），不另外提示。
  - 以下各節的 `kotonoha.toml` 指現在的 `karastella.toml`。
- 資料夾裡的檔：

| 檔 | 內容 | 見 |
|---|---|---|
| `karastella.toml` | 設定 | §3～§8 |
| `karastella.toml.lock` | 寫入設定時的鎖 | §6 |
| `records/audio.json`、`lyrics.json`、`encoding.json`（各有 `.lock`） | 記住的紀錄 | §9.1 |
| `state/ui.json`（有 `.lock`） | 介面狀態 | §9.2 |
| `dictionary/readings.json`（有 `.lock`） | 我的讀音表（讀音自動推測學到與你加的讀音，所有歌共用；寫法比照 §9.1，上限 2 萬筆；PV-462） | design/auto-reading §2.5 |
| `running-studio.json`、`running-lyrics.json` | 「執行中」記號（偵測上次沒正常結束） | design/dialogs §3.2 |
| `state/autosave-pending.json`（有 `.lock`） | 崩潰後復原選了「稍後再決定」的自動存檔清單（路徑與工作階段 id） | design/dialogs §3.2 |
| `state/known-hosts.json`（有 `.lock`） | 使用者在這台電腦上用過的主機名稱（自己從那裡開過檔、指定過音檔；最多 64 台）：檔案裡寫的位置在別台主機上時，用過的才直接去看 | project-format §2 |
| `restore/`（`journal.json` 與換掉的設定檔的複本） | 最近一次還原備份的紀錄：做到一半時退回、「復原上次的還原」用 | backup-format §6.1 |
| `fonts/` | 你加入的字型 | design/font-library §1 |
| `cache/`（`folders.txt`、`songs.txt`、`library.json`） | 走訪過的資料夾與算過的結果，下次不必整個重讀；隨時可以刪 | folder-scan §4 |
| Qt 自己的檔（只有 Linux） | Qt 檔案對話框的設定（`QSettings.setPath`） | sandbox-paths §4 的具名例外 |

- 記錄檔、自動存檔、你的樣式包都在**工作目錄**，不在這裡（sandbox-paths；design/dialogs §3.2）。

## 3. 檔案格式

- TOML 1.0、UTF-8（讀的時候容許開頭的 BOM；寫的時候不加）。大小上限 1 MB，超過當作損壞（`settings.corrupt`）。
- 最上層有 `settings_version = 1`（設定檔格式的版本）。沒有這個鍵當作 1。
- **固定的鍵**是小寫英數字與 `_`；表格分區照 §8。名稱由資料決定的鍵（外掛 id、QAction ID、語言碼、慣例 Profile 名稱）照 TOML 的規則加引號。值的型別、範圍、預設照 §8 的表。

## 4. 分層

- **內建預設 ← 使用者全域（`karastella.toml`）← 專案（專案檔的 `settings`）**，後面的蓋前面的。
- **能被專案覆寫的**：§8 表裡「專案」欄打 ✓ 的鍵——`[output]` 全部、`[timing]` 的補完、`[editor] segment_rules` 與 `latin_split`、`[metadata] artist_join_separator`、`credit_label_profile` 與正規化選項。設計圖寫「每個欄位都可以只用在本專案」（design/dialogs §9.2），本份把例外寫明（§10.1 第 8 項），dialogs §9.2 跟著改：
  - 這台電腦或你個人的偏好：`[general]`、`[editor]` 的顯示、`[tap]`、`[audio]`、`[reminders]`、`[shortcuts]`、`[logging]`、`[legacy]`；
  - 和桌面歌詞共用的（桌面歌詞不採用專案層，design/lyrics-ui §2）：`[conventions]`、`[timing]` 的三個渲染類、`[metadata] artist_separators`、`[discovery]`、`[overlay]`、`[preview]`；
  - 防護與程式碼載入：`[limits]`、`[plugins]`。
- 不能覆寫的欄位，選項畫面不顯示「只用在本專案」的選單。
- **專案檔裡的表示法**：專案檔的 `settings` 是 JSON 物件，照 TOML 的表格巢狀（例：`{ "output": { "format": "srt" }, "timing": { "stall_autofill_offset_ms": 60 } }`）。不能覆寫或不認得的鍵：忽略、保留在專案檔裡不刪，給 `settings.unknown_key`（args 加 `source`＝`project`）。

## 5. 讀取與驗證

設定檔是外部資料（使用者手改、別的版本寫過、損壞）：

- **TOML 解析不了、或超過大小上限**：整份當作沒有、用內建預設執行，給 `settings.corrupt`（錯誤）；**不覆寫壞檔**——這時設定畫面唯讀，寫明原因與檔案位置，可以「改用預設值並把壞檔改名保留」（改名成 `karastella.toml.broken-<日期時間>`，再寫新檔；兩步都經設定模組）。
- **不認得的鍵**（拼錯、較新版本才有的）：保留原樣（寫回時不刪），不影響其他鍵，給 `settings.unknown_key`（資訊，新代碼；args `key`、`source`?）。
- **型別或範圍不合的值**：那一個鍵當作沒有（用下一層或內建預設），給 `settings.invalid_value`（警告，既有代碼）。範圍照 §8 各表；表裡沒寫範圍的整數一律 0～2³¹−1，字串最長 1,024 字，陣列最多 64 個（各鍵另有較小的上限時照它）。
- **`[output] format` 指到不存在或停用的外掛**：照 `a2` 寫，給 `settings.invalid_value`。
- **`settings_version` 比程式新**：照認得的鍵讀，**不寫回**（設定畫面唯讀並寫明「這份設定是較新版本的程式存的」），給 `settings.newer_version`（警告，新代碼）。比程式舊：在記憶體裡照 §7 遷移，你第一次改設定時寫回（§6）。
- 診斷照 diagnostics 的規則顯示：Studio 在狀態列與選項畫面，桌面歌詞照 design/lyrics-ui §5。

## 6. 寫入

- 只有核心的設定模組會寫（design/lyrics-ui §2）：**加鎖 → 重讀 → 只合併這次改動的鍵 → 在同一個資料夾寫暫存檔、`fsync`、再改名取代**（sandbox-paths §3.2）。鎖是 `karastella.toml.lock`（作業系統的檔案鎖；拿不到鎖時等最多 2 秒，再不行就這次不存並告知）。
- **讀的一方**用允許刪除與改名的共用模式開檔（Windows 的 `FILE_SHARE_DELETE`），改名取代才不會撞到別的程式正在讀；改名仍遇到共用違規時重試 3 次（間隔 100 ms），再不行照「寫不進去」處理。
- **保留你手寫的樣子**：沒改到的鍵、註解、順序、空行原樣保留；新增的鍵加在它的表格最後，表格不存在就加在檔尾。
- **你明確設過的值照寫**（即使等於預設；Y-4），按「改回預設」才刪掉那個鍵——這樣以後內建預設改了，你設過的值不會跟著變。
- **遷移後第一次寫入**：整份照遷移結果寫（舊鍵換成新鍵、`settings_version` 更新），註解盡量跟著搬到新鍵的位置。
- **`karastella.toml` 是連結時**（例：dotfiles 的做法）：照沙箱的規則不跟連結寫（sandbox-paths §3.2、§4）；讀照常，寫入時給 `settings.not_writable`，設定畫面寫明「設定檔是連結，程式不寫它；請在連結的目的地手改」。
- 寫完經本機通道送「設定已變更」，另一個程式重讀（design/lyrics-ui §8）；檔案監看只當備援。
- 寫不進去（資料夾唯讀、鎖拿不到、磁碟滿、連結）：這次的變更不存，給 `settings.not_writable`，畫面就地寫明（design/dialogs §9.2）。

## 7. 版本與遷移

- `settings_version` 只在**鍵改名、搬家、意思改變**時遞增；新增鍵不遞增（舊程式照 §5 保留不認得的鍵）。
- 每次遞增在本份附上遷移表（舊鍵 → 新鍵、值怎麼換）；遷移在記憶體裡做，寫回照 §6。首版 1，沒有遷移。

## 8. 鍵一覽

欄位：**型別**；**預設**（含範圍）；**專案**＝能不能被專案覆寫（✓，§4）；**依據**。預設寫「設計時定」的，是設計圖列了這個設定、但還沒給值的（M2、M3 做那個畫面時定，不影響 M1）。

### 8.1 `[general]`（Studio 與桌面歌詞都用）

| 鍵 | 型別 | 預設 | 專案 | 依據 |
|---|---|---|---|---|
| `workdir` | 路徑 | 沒有（第一次啟動時選） | | sandbox-paths；dialogs §3 |
| `ui_language` | `system`｜`zh-Hant-TW`｜`ja`｜`en`｜`ko`（韓文；測試版，PV-118） | `system`（Y-9；韓文的系統對到 `ko`） | | dialogs §9.2；lyrics-ui §2 |
| `appearance` | `system`｜`light`｜`dark` | `system` | | gui-style §2；lyrics-ui §2 |
| `text_scale` | 整數 % | 100（範圍設計時定） | | dialogs §9.2「外觀」 |
| `autosave_minutes` | 整數 | 2（1～60，範圍外用預設） | | dialogs §3.2 |
| `startup_workspace` | 字串（工作區名稱） | 內建的「打點」 | | studio-ui §1.4；dialogs §9.2 |

### 8.2 `[output]`（新文件的寫檔預設；有讀入來源時匯出預設沿用原檔，ir-reference §9、§12 IR-14）

| 鍵 | 型別 | 預設 | 專案 | 依據 |
|---|---|---|---|---|
| `format` | `a2`｜`spec`｜`dot`｜`simple`｜`srt`｜`vtt`｜`ass`｜`ext:<外掛 id>:<格式 id>` | `a2` | ✓ | formats/README |
| `reading_output` | `ruby`｜`dual_line`｜`both`｜`none` | `ruby` | ✓ | ir-reference §9。值只有一個；寫成 SRT、ASS 時的預設是匯出時的對映（formats/README §10.12 S-8、ass §7.5），不是另一個設定值 |
| `reading_bracket` | 布林 | `false`（SRT 固定 `true`） | ✓ | formats/README §10.4 |
| `dual_fold` | 布林 | `false`（預設不省略；Studio 與命令列都是。讀入的雙行檔照原檔，見 ir-reference §9） | ✓ | ir-reference §9 |
| `translation` | `inline`｜`separate`｜`none` | `inline` | ✓ | formats/README §8.2 |
| `subtitle_layout` | `same`｜`separate` | 沒有＝照格式（SRT、WebVTT `same`，ASS `separate`） | ✓ | formats/README §10.3 |
| `simultaneous` | `insert`｜`none` | `insert` | ✓ | formats/README §8.2 |
| `singer_prefix` | `keep`｜`rebuild`｜`none` | `keep` | ✓ | lrc-family §7.6 |
| `emphasis_bold` | 布林 | `false` | ✓ | formats/README §8.2 |
| `offset` | `keep_tag`｜`apply` | `keep_tag` | ✓ | formats/README §8.2 |
| `decimals` | `auto`｜0～3 | `auto` | ✓ | A2、Simple LRC 的小數位數（lrc-family §7.2；ir-reference §9） |
| `decimals_dot` | `auto`｜1～3 | `auto` | ✓ | 點毫秒的小數位數（同上；`auto` 時新文件三位） |
| `encoding` | WHATWG 標籤 | `utf-8` | ✓ | encoding-detection §8.1（取代草案的 `[general] write_encoding`）；寫 WebVTT 時一律 UTF-8 |
| `bom` | `auto`｜布林 | `auto`（Y-2） | ✓ | encoding-detection §8.4 |
| `newline` | `lf`｜`crlf`｜`cr` | `lf`（Y-3） | ✓ | formats/README §8.2（取代草案的 `[general] line_ending`） |
| `line_end_guard_space` | 布林 | `false` | ✓ | authoring-conventions §1 |
| `line_trailing_space` | `keep`｜`add`｜`strip` | `keep` | ✓ | ir-reference §9（草案寫 `preserve`，照程式改成 `keep`） |
| `fix_player` | 布林 | `false` | ✓ | formats/README §10.8 |
| `lang_tags` | 布林 | `false` | ✓ | webvtt §11 VTT-2 |
| `ass_styles` | `keep`｜`tool` | 沒有＝照來源（ASS 來源 `keep`，其他 `tool`） | ✓ | ass §7.2 |
| `ass_karaoke` | `keep`｜`kf`｜`k`｜`ko` | 沒有＝照來源（ASS 來源 `keep`，其他 `kf`） | ✓ | ass §7.4 |

- **要輸出的翻譯軌不是設定**：每次匯出時選（formats/README §8.2「不存設定」；預設第一條翻譯軌，有讀入來源時全部）。
- ASS 本工具樣式組的數值與配色（ass §7.2）首版不開放設定（起始值寫在程式裡）；要調再加 `[output.ass_style]`，列 M5。

### 8.3 `[conventions]`（辨識；和桌面歌詞共用，只有全域值，ir-reference §9）

| 鍵 | 型別 | 預設 | 依據 |
|---|---|---|---|
| `profile` | 字串（慣例 Profile 名稱） | `default` | glossary「慣例 Profile」；dialogs §9.2「慣例」 |
| `recognize_info` | 布林 | `true` | 資訊行、結尾標記、資訊區塊（Y-7；ir-reference §9） |
| `end_marker_words` | 字串陣列（最多 64 個，每個最長 32 字） | `["終わり","おわり","fin","end","完","結束"]` | authoring-conventions §3（取代 `end_marker.words`）；比法見 §1 E-1 |
| `all_names` | 字串陣列（最多 64 個，每個最長 32 字） | `["全員","ぜんいん","全体","全體","みんな","合唱","合","全","All","Everyone","Chorus","Both","모두","다같이","함께"]` | 演唱者前綴裡當「全員」的名字（singer-display §3.6） |
| `recognize_prefix` | 布林 | `true` | ir-reference §9、§12.8；dialogs §9.2 |
| `recognize_split` | 布林 | `true` | authoring-conventions §6 |
| `recognize_layers` | 布林 | `true` | ass §4.1 |
| `recognize_position_fill` | 布林 | `true` | 自動分軌時認不出的行照位置補判（authoring-conventions §6.20） |

- **併掉的鍵**（Y-7）：authoring-conventions §3 的 `end_marker.recognize` 與 metadata-and-info-block §6 的 `recognize_info_block` 都併進 `recognize_info`——資訊行、結尾標記、資訊區塊是同一個辨識步驟（authoring-conventions §6.1 第 2 步；CLI 的 `--recognize info` 也是一個）。開關放在「慣例」頁；「曲目資訊」頁顯示它的狀態並附按鈕跳到「慣例」頁。
- **拿掉的鍵**：`preserve_raw`——無損保留慣例標記是程式的性質（IR 的 raw 與往返規定），不是可以關的設定，留著會讓人以為可以關。
- **搬走的鍵**：`part_style.*`、`emphasis_style` 是顯示樣式，搬到 `[overlay]`（§8.14）；分句的時間上限是資源上限，搬到 `[limits] split_time_ms`（§8.15）。
- **慣例 Profile 的內容**：一個 Profile＝`[conventions]` 裡除了 `profile` 以外的鍵的一組值，存在 `[conventions.profiles."<名稱>"]`（名稱最長 64 字，最多 32 個）。`default` 是內建的、不存檔也不能刪。「另存目前設定」寫一個表、「套用」把那組值寫回 `[conventions]`、匯出的 Profile 檔是只含那一個表的 TOML（design/dialogs §9；匯入照 §5 驗證）。

### 8.4 `[metadata]`

| 鍵 | 型別 | 預設 | 專案 | 依據 |
|---|---|---|---|---|
| `artist_separators` | 字串陣列（最多 16 個，每個最長 16 字） | `[";","；","、","／","/",",","×","&","feat."]` | | metadata-and-info-block §2（讀檔選項，和桌面歌詞共用） |
| `artist_join_separator` | 字串（最長 16 字） | `、` | ✓ | metadata-and-info-block §6 |
| `credit_label_profile` | `ja`（之後再加） | `ja` | ✓ | metadata-and-info-block §6 |
| `normalize_enabled`（保留，沒有作用：正規化只在「批次整理曲目資訊…」做，本身就是要按才做）、`normalize_colon`、`normalize_title_case`（批次整理一開始的選擇） | 照 metadata-and-info-block §3 | 照 metadata-and-info-block §6 | ✓ | M2（正規化是 Studio 的功能）；點號鍵改底線（§10.1 第 4 項） |

### 8.5 `[legacy]`（舊檔的臨時記號；只辨識與清除，工具永不輸出——臨時記號不升格為標準）

| 鍵 | 型別 | 預設 | 依據 |
|---|---|---|---|
| `space_markers` | 字串陣列（最多 8 個，每個 1 字） | `["◆","■"]` | char-classes 的臨時記號（取代草案的 `legacy_space_marker`） |
| `boundary_marker` | 字串（1 字） | `➡` | char-classes |
| `strip_on_import` | 布林 | `false` | 開歌詞檔時清除臨時記號，並在 `boundary_marker` 的位置切開單位（metadata-and-info-block §3） |

### 8.6 `[timing]`（和桌面歌詞共用的三個只有全域值）

| 鍵 | 型別 | 預設 | 專案 | 依據 |
|---|---|---|---|---|
| `last_word_cap_ms` | 整數 | 5000（範圍 1000～60000，§10.1 第 7 項） | | ir-reference §12 IR-5 |
| `stall_untagged_safe_render` | 布林 | `true` | | space-pullback |
| `stall_include_sokuon` | 布林 | `false` | | space-pullback（草案的 `stall_autofill.include_sokuon`；同時管寫入補完與渲染） |
| `kana_whole_reading` | 布林 | `true` | | 打點對象 3、4 遇到還沒分段的讀音，`true`＝整份一站，`false`＝照切分規則切成一拍一拍 |
| `stall_autofill_write` | `off`｜`tap`｜`exit` | `off` | ✓ | space-pullback §7.1（原本是布林、從沒有作用過；舊的布林值當作不合的值、照預設） |
| `stall_autofill_offset_ms` | 整數 | 75（範圍 0～1000） | ✓ | space-pullback；project-format 的例子 |
| `stall_autofill_detect_gap_ms` | 整數 | 200（範圍 0～10000） | ✓ | space-pullback |
| `stall_autofill_include_space` | 布林 | `true` | ✓ | space-pullback |
| `stall_autofill_include_symbol` | 布林 | `true` | ✓ | space-pullback |

- 草案用點號的鍵（`stall_autofill.offset_ms`）在 TOML 是巢狀表；統一改成底線的平鋪鍵，畫面與文件好對照。

### 8.7 `[reminders]`

| 鍵 | 型別 | 預設 | 依據 |
|---|---|---|---|
| 提醒類代碼把 `.` 換成 `_`（例：`reading_unaligned`；例外是既有的 `stall_autofill`） | `ask`｜`never` | `ask` | diagnostics §7 |
| `hint_<提示的名稱>`（對話框裡一般資訊提示的「不再顯示」） | `ask`｜`never` | `ask` | diagnostics §10 D-4 |
| `stall_autofill_intro`（第一次進打點模式時的自動補完說明） | `ask`｜`never` | `ask` | space-pullback §7.1 |

### 8.8 `[editor]`、`[tap]`、`[audio]`（Studio；M2）

| 鍵 | 型別 | 預設 | 專案 | 依據 |
|---|---|---|---|---|
| `editor.show_whitespace` | 布林 | `true` | | editor-design §2.1 |
| `editor.whitespace_style` | `dot`｜`box`｜`underline`｜`none` | `dot` | | editor-design §2.1 |
| `editor.segment_rules` | 表（規則 → 布林）：`sokuon`、`youon`、`small_vowel`、`long_vowel`、`hangul_word`、`hatsuon`、`vowel_long`、`vowel_pair` | 照 segmentation-and-tap §2；`hatsuon`、`vowel_long`、`vowel_pair` 在 Studio 預設開（PV-160） | ✓ | dialogs §9.2 |
| `editor.latin_split` | `word`｜`letter` | `word` | ✓ | segmentation-and-tap §2「拉丁字分詞」 |
| `editor.time_format` | `mmss`｜`seconds` | `mmss` | | studio-ui「時間格式」；dialogs §1 |
| `editor.track_lanes` | 表（讀音、同時歌詞、翻譯 → 布林） | 全部 `true` | | studio-ui §1.9 |
| `editor.seek_step_ms`、`editor.seek_step_shift_ms`、`editor.seek_step_ctrl_ms`、`editor.seek_step_alt_ms` | 整數（毫秒，100～60000） | 3000、1000、10000、500 | | 播放頭倒退／前進（，／．）的步距：不加修飾、Shift、Ctrl、Alt（暫定 PV-142） |
| `editor.drag_audition` | 布林 | `true`（停著時在時間軸拖曳單位的邊界，聽得到那個位置的聲音） | | tap-flow §3.3 |
| `editor.follow_playhead`、`editor.snap_zero_crossing`、`editor.snap_beat` | 布林 | `true`、`false`、`false`（節拍吸附還沒做） | | studio-ui 時間軸選單 |
| `editor.timeline_wheel` | `vertical`｜`horizontal`｜`zoom` | `vertical` | | 時間軸上不加修飾鍵的滾輪；studio-ergonomics §1、§5 |
| `editor.timeline_follow` | `page`｜`center`｜`off` | `page`（沒寫時照舊讀 `editor.follow_playhead`：`true`＝`page`、`false`＝`off`；之後只寫新鍵） | | 跟隨播放頭；studio-ergonomics §1 |
| `editor.tap_pad` | `bottom`｜`toolbar` | `bottom` | | 觸控打點鈕放哪裡：最下面左右兩大塊、控制列一顆大按鈕（打點模式開著時才出現）；tablet-adaptation §2 |
| `editor.table_density` | `compact`｜`standard`｜`loose` | `standard` | | 歌詞表的間距；studio-ergonomics §3 |
| `editor.table_font`、`editor.table_font_size` | 字串、整數（6～72） | 空＝系統預設 | | 歌詞表的字型與基準字級；studio-ergonomics §3 |
| `tap.preroll_s` | 數字 | 2（範圍 0～5） | | tap-flow §2.5、§9 第 2 項 |
| `tap.word_line_end_stop` | 布林 | `true` | | tap-flow §2、§9 第 1 項 |
| `tap.gamepad` | 布林 | `true` | | 使用遊戲手把打點（打點模式與快速打點）；design/quick-tap §3 |
| `tap.gamepad_keys` | 表（動作 → 按鍵名稱的陣列；空陣列＝不指派） | 沒有＝照 quick-tap §3 的預設 | | 只存和預設不同的；認不得的動作與按鍵略過 |
| `tap.gamepad_calibration` | 陣列（手把的編號與名稱、比鍵盤多多少毫秒、抖動、日期；最多 32 筆） | 空 | | quick-tap §3.2 |
| `audio.output_device` | 字串 | 系統預設 | | tech-stack §2 |
| `audio.calibration` | 陣列（裝置、校正量、抖動、量測用的鍵盤、日期；最多 64 筆） | 空 | | tap-flow §4 |

### 8.9 `[shortcuts]`（Studio 的鍵盤快捷鍵；M2）

| 鍵 | 型別 | 預設 | 依據 |
|---|---|---|---|
| `"<QAction ID>"` | 字串陣列（Qt 標準按鍵序列的可攜寫法；空陣列＝不指派） | 沒有＝照 studio-ui 的預設 | studio-ui「鍵盤快捷鍵」；dialogs §9 |
| `tap_keys` | 陣列（實體鍵位：平台的掃描碼與顯示名稱） | 照 tap-flow 的預設 | tap-flow；dialogs §9（打點鍵以實體鍵錄製） |

- 只存和預設不同的指派；衝突在錄製時就擋（dialogs §9），讀到衝突的設定時那幾項回到預設並給 `settings.invalid_value`。

### 8.10 `[logging]`

| 鍵 | 型別 | 預設 | 依據 |
|---|---|---|---|
| `studio` | 布林 | `true`（Y-10） | dialogs §9.2（寫在工作目錄、可關） |
| `lyrics` | 布林 | `true`（Y-10） | lyrics-ui §3.1 |
| `max_mb` | 整數 | 10（範圍 1～100；Y-5） | dialogs §9.2；lyrics-ui §3.1 |
| `keep_files` | 整數 | 5（範圍 1～20；Y-5） | 同上 |

- 記錄檔裡同一個代碼、同樣的 args 連續出現時合併的時間窗是 60 秒，寫在程式裡、不開放設定（diagnostics §8 的「設定彙整時定」；§10.1 第 9 項）。

### 8.11 `[discovery]`（桌面歌詞設定「歌詞探索」改，lyrics-ui §2）

| 鍵 | 型別 | 預設 | 依據 |
|---|---|---|---|
| `order` | 陣列（`workdir`、`sidecar`、`folder`、`embedded`，可省略其中幾個） | 照這個順序全開 | plugin-ipc §4（取代草案的 `prefer`） |
| `lyric_folders` | 陣列（{ `path`, `recursive`：布林，預設 `false` }） | 空；不限個數（掃描也不限檔數與深度） | lyrics-ui §3.1、§13 第 16 項 |
| `fuzzy_match` | 布林 | `true`（比法見 plugin-ipc §4） | plugin-ipc §4 |

### 8.11a `[fonts]`（字型資料夾與字型管理庫；docs/design/font-library.md）

桌面與 Android 同一套鍵；不給專案覆寫。字型風格（明體／黑體／系統字型／自訂）是外觀，放在 `[overlay] font_style`（§8.14 的開放表；預覽的獨立外觀一起抄）。

| 鍵 | 型別 | 預設 | 依據 |
|---|---|---|---|
| `extra_dirs` | 路徑陣列，最多 16 個（相對路徑以設定資料夾為準） | 空 | font-library §1、§3 |
| `disabled` | 字串陣列（字型家族名稱），最多 1000 個、每個 ≤ 200 字 | 空 | font-library §3「停用」 |
| `prefer` | 表格：字型家族名稱 → 來源（`user`、`extra`、`program`、`system`） | 沒寫＝照來源的順序（§1） | font-library §3「改用這一份」 |

### 8.11b `[player]`（Android 的播放器；design/player §5.8、§6.4）

其他平台不用這些鍵，讀到時照樣驗證、寫回時保留。不給專案覆寫。

| 鍵 | 型別 | 預設 | 依據 |
|---|---|---|---|
| `android_focus_loss` | `pause`｜`pause_resume`｜`ignore` | `pause` | 別的 App 開始播 |
| `android_focus_transient` | `pause`｜`pause_resume`｜`ignore` | `pause_resume` | 短暫插播（導航語音、語音助理） |
| `android_focus_duck` | `duck`｜`pause_resume`｜`ignore` | `duck` | 可以壓低音量的插播（通知音） |
| `android_call` | `pause`｜`pause_resume`｜`ignore` | `pause` | 來電、通話中 |
| `android_alarm` | `transient`（同短暫插播）｜`pause` | `transient` | 鬧鐘響起 |
| `android_unplug_wired`、`android_unplug_bt` | `pause`｜`warn`（改從喇叭播，先警告）｜`ignore` | `pause` | 拔掉有線耳機；藍牙斷線 |
| `android_replug` | `stay`｜`resume` | `stay` | 接回耳機或藍牙 |
| `safe_area` | `auto`（電視保留、其他不保留）｜`on`｜`off` | `auto` | 畫面留邊 |
| `loading_style` | `star`｜`sparkles`｜`bar` | `star` | 讀取中的圖案；非官方建置沒有設定時為 `bar`（branding §2） |

### 8.12 `[plugins]`

| 鍵 | 型別 | 預設 | 依據 |
|---|---|---|---|
| `search_paths` | 路徑陣列（最多 16 個） | `["extensions"]`（相對於程式資料夾） | extension-and-abi §1 |
| `disabled` | 外掛 id 陣列 | 空 | extension-and-abi §1 |
| `call_budget` | 整數（單位：百萬 fuel） | 2000（範圍 100～20000） | extension-and-abi §2.6（W-2） |
| `sniff_budget` | 整數（單位：百萬 fuel） | 50（範圍 5～500） | extension-and-abi §2.6（W-2） |
| `memory_limit_mb` | 整數 | 256（範圍 64～1024） | extension-and-abi §2.6（W-3） |
| `options."<FormatId>".read`、`.write` | 表（描述檔宣告的鍵 → 值） | 照描述檔 | extension-and-abi §2.2 |

- `search_paths`：相對路徑以程式資料夾為準，正規化後不得含 `..`；和工作目錄不能互相包含（sandbox-paths §3.5）。加的時候照 extension-and-abi §1 說明「外掛在沒有權限的環境裡執行，但歌詞內容由它轉換，只加你信任的」。
- `call_budget`、`sniff_budget` 是計算量，和機器快慢無關（同一份輸入在每台電腦結果相同）；另有每次呼叫 30 秒的牆鐘保險，是固定值、不是設定鍵（extension-and-abi §2.6；取代原本的 `call_timeout_ms`、`sniff_timeout_ms` 與 1 GB）。

### 8.13 `[privacy]`

| 鍵 | 型別 | 預設 | 依據 |
|---|---|---|---|
| — | | | 無遙測、預設離線是程式的性質，不是設定；選項畫面只說明（dialogs §9.2）。草案的 `telemetry`、`network` 兩個鍵拿掉（Y-8） |

### 8.14 `[overlay]` 與 `[preview]`（桌面歌詞；M3）

照 design/lyrics-ui §3.1 的分頁收成這些表；值在 M3 做設定畫面時照設計圖與 overlay-design 定（設計圖已確認的照它，沒給值的「設計時定」）：

| 表 | 內容 | 已定的值 |
|---|---|---|
| `[overlay]` | 桌面歌詞的一般設定（鍵見表後） | 見表後 |
| `[overlay.singer_colors]` | 演唱者的名字 → `#rrggbb`（你的「名字 → 顏色」表；同一個名字每首歌同一色） | 空表 |
| `[overlay.player_offsets]` | 播放器代號（`hello.player`）→ 毫秒整數（各播放器的預設偏移的微調；只寫你設過的） | 內建：`fb2k` +9、`vlc` +55、`winamp` −2、`aimp` +240（plugin-ipc）；Linux 是 `vlc` +55、`rhythmbox` +7、`elisa` +64 |
| `[overlay.fonts."<角色>"]` | 四個角色的字型欄位；`singer` 只用大小與粗細（細節見表後） | `simultaneous` 沒設的跟著 `main`、size 是 80%（overlay-design §2） |
| `[overlay.script_font_map]` | 文字種或語言 → 字型清單 | 照 overlay-design §3：`ja` → Noto Sans JP、`zh-Hant` → Noto Sans TC、`ko` → Noto Sans KR、`latin` 由你選（沒選時用系統預設） |
| `[overlay.layout]` | `anchor`、`margin`、`max_width`、`wrap`、`line_spacing`、`monitor`、`positions`（各螢幕的位置，依螢幕識別；識別＝「名稱｜型號｜序號」字串，X-11）、`widths`（各螢幕拉過的寬度，像素） | `monitor = ""`＝主螢幕（lyrics-ui §3.1） |
| `[overlay.hotkeys]` | 六個熱鍵與值的寫法（細節見表後） | 全部不指派（lyrics-ui §3.5），只有 `menu` 預設 `"Ctrl+Alt+Shift+L"`（PV-173） |
| `[overlay.state]` | 第一次啟動已顯示過 | `false` |
| `[preview]` | Studio 預覽自己的開關：預覽樣式、顯示翻譯、字級（鍵見表後） | `right`、`follow`、`fit`（放上方時預設完整預覽） |
| `[preview.custom]` | 「獨立設定」的一整組外觀：鍵名同 `[overlay]` 去掉前綴（字型、配色、樣式包、陰影、名牌、行數…；`mode`、位置、播放器偏移、熱鍵、`android_*` 不在這裡）。「從桌面歌詞複製…」把 `[overlay]` 裡和外觀有關的鍵整組抄進來；第一次選「獨立設定」時自動抄一次當起點 | 空表（＝還沒抄過） |

`[overlay]` 的鍵（照用途分組）：

- 顯示：`visible`（系統匣「顯示桌面歌詞」，記住）、`mode`（`ktv`｜`window`）、`opacity`（視窗樣式的背景）、`lines_shown`、`align`、`reading_display`
- 翻譯：`translation_visible`（布林，系統匣「顯示翻譯」切它）、`translation_track`（`auto`＝第一條翻譯軌｜`lang:<語言>`｜`name:<軌名>`）、`translation_fallback`（找不到時 `first`｜`none`）（原本「`none`＝不顯示、系統匣切的就是它」）
- 羅馬字與同時歌詞：`romaji`、`simultaneous`
- 演唱者：`singer_style`（演唱者標示：`plate_color`｜`plate`｜`color`｜`text`）、`singer_single`（只有一位演唱者時也標，布林）、`singer_plates`（多人同唱的名牌：`stack` 各自｜`merged` 合成一個）、`singer_chorus_color`（合唱色 `#rrggbb`）、`singer_palette`（第一位以外依序用的 1～12 色；主要給樣式包設，設定畫面沒有這一欄）（singer-display §4）；製作資訊名牌：`credit_style`（`plate` 名牌式｜`caption` 字幕式｜`text` 照原文，預設 `plate`）
- 前奏與間奏：`intro_countdown_ms`（毫秒，預設 5000，0＝不顯示）、`interlude_gap_ms`（間奏的門檻，毫秒，預設 5000）、`interlude_hint`（`note`｜`position`｜`cheer`｜`slogan`｜`custom`｜`none`，預設 `note`）、`interlude_hint_text`（自訂的提示）
- 掃光、字型與時間：`sweep_easing`、`sweep_colors`、`high_contrast`、`font_scale`、`cjk_default`、`offset_ms`
- 操作與系統匣：`click_through`、`topmost`、`interactive_timeout_s`、`tray_left_click`、`tray_double_click`（系統匣圖示左鍵單擊、連按兩下做什麼：`toggle_visible`｜`panel`｜`menu`｜`interactive`｜`settings`｜`none`）
- 其他：`when_no_lyrics`、`when_player_stopped`、`when_player_closed`、`source`、`skin`、`part_style`、`emphasis_style`
- Linux 的播放器來源：`mpris`（讀桌面環境的播放器資訊，布林，預設 `true`）、`mpris_browsers`（瀏覽器也跟，布林，預設 `false`）；其他平台沒有作用
- Android 的浮動歌詞（其他平台沒有作用；各項的說明在 design/tablet-adaptation §2.1）：`android_floating`（開關）、`android_passthrough`（可以點穿過去）、`android_opacity`（30～100）、`android_in_app`（在 App 裡時顯不顯示）、`android_fps`（30｜60｜120）、`android_follow_apps`（跟隨其他音樂 App 的歌曲）、`android_all_files`（直接讀音樂與歌詞）、`android_keep_awake`（浮動歌詞開著時螢幕保持亮，布林，預設 `true`）、`android_keep_awake_pause_min`（暫停幾分鐘後不再保持，預設 10）、`android_keep_awake_battery`（電量低而且沒在充電時不保持，布林，預設 `false`）、`android_keep_awake_battery_pct`（低於多少算低，預設 15）、`android_lyrics_tree`（授權過的歌詞資料夾，程式自己記）；位置與寬 `android_x`、`android_y`、`android_w`（千分之幾，拖動時程式自己記）

`[overlay]` 已定的值：

- `visible = true`、`mode = "ktv"`、`lines_shown = 2`、`click_through = true`、`cjk_default = "ja"`、`offset_ms = 0`、`font_scale = 100`（lyrics-ui §3.1、overlay-design §1、§2、§3）
- `tray_left_click = "toggle_visible"`、`tray_double_click = "panel"`、`singer_style = "plate_color"`、`singer_single = false`、`singer_plates = "stack"`、合唱色與色盤見 PV-171
- `interactive_timeout_s = 0`（0＝不自動結束；原本是 lyrics-ui §5 提案的 30，閒置自動結束不符合使用習慣，暫定，PV-94）
- `part_style = "dim"`、`emphasis_style = "line"`（標成伴唱、強調的字；authoring-conventions §4）

`[overlay.fonts."<角色>"]` 的內容：

- `main`、`ruby`、`simultaneous`、`translation`：`size`、`weight`、`color`、`outline`、`shadow`、`letter_spacing`
- `singer`（演唱者名牌）：只用 `size`、`weight`（沒設時主歌詞的 0.6 倍、700，PV-174）
- 你的覆寫（沒設的跟著樣式包）

`[overlay.hotkeys]` 的內容：

- `visible`、`interactive`、`adjust_plus10`、`adjust_minus10`、`adjust_reset`（顯示、互動模式、時間微調 ±10 ms、歸零）
- `menu`（叫出桌面歌詞選單；預設 `"Ctrl+Alt+Shift+L"`、空字串＝不要，PV-173）
- 值是 Qt 的 PortableText 按鍵序列字串（例：`"Ctrl+Alt+L"`）

`[preview]` 的鍵（studio-ergonomics §2、§5）：

- `position`（`right`｜`top`｜`hidden`）
- `look`（`follow`＝跟隨桌面歌詞｜`custom`＝獨立設定｜`compact`＝精簡條）
- `size`（`fit`＝符合預覽框｜`fixed`＝固定比例｜`overlay`＝和桌面歌詞同大）
- `font_scale`（固定比例時的比例）

會寫進設定檔的寫法：角色樣式的 `size` 是像素、`weight` 100～900、`color`／`outline` 寫 `#RRGGBB`；角色的 `color` 是那個角色的未唱色，已唱色全部共用 `sweep_colors`；熱鍵用上面的短名；`[overlay.layout]` 的 `anchor` 用英文名（`top_left`…`bottom_right`）、拖過的位置存成 `[x, y]`；前奏倒數用毫秒。

### 8.15 `[limits]`（讀檔與辨識的資源上限；robustness-and-safety §4）

| 鍵 | 型別 | 預設 |
|---|---|---|
| `file_mb` | 整數 | 32 |
| `lines` | 整數 | 100000 |
| `units` | 整數 | 2000000 |
| `line_kb` | 整數 | 64 |
| `read_time_ms` | 整數 | 2000（64 KB 以下的檔用十倍，formats/README §5.3） |
| `diagnostics_per_code` | 整數 | 200 |
| `split_time_ms` | 整數 | 2000（自動分軌的時間上限，和讀檔分開計） |

- **範圍是內建預設～它的 4 倍**：只能調高、不能調低（設成 0 或很小會讓每個檔都讀檔失敗），也不能高到讓程式卡死；設定畫面不顯示（進階，手改設定檔）。

### 8.16 `[advanced]`（暫時的進階開關）

| 鍵 | 型別 | 預設 | 作用 |
|---|---|---|---|
| `unlimited_project_sources` | 布林 | `false` | 不檢查專案檔裡原始歌詞檔的合計大小（project-format §2.1 的 256 MB）；每一個檔的上限照舊 |

- 設定畫面不顯示，只能手改設定檔；下次啟動 Studio 時生效。命令列與桌面歌詞不讀這個鍵。
- **會自己關掉**：第一次生效起滿 7 天，或開著的期間累計 3 次沒有正常結束。關掉時把這個鍵從設定檔拿掉，狀態列說明一次。
- 時刻與次數記在 `state/ui.json`；記不進去（設定資料夾不能寫）時不生效。

## 9. 程式自己記的東西（獨立檔）

### 9.1 記住的紀錄

| 檔 | 鍵 | 值 | 上限（Y-6） | 依據 |
|---|---|---|---|---|
| `records/audio.json` | { `path`：正規化後的音檔路徑, `subsong?` } 或沒有檔名時 { `artist`, `title` } | { `lyrics?`：{ `layer`：`workdir`｜`sidecar`｜`folder`｜`embedded`, `path?` }, `cjk?`：`auto`｜`ja`｜`zh-Hant`｜`zh-Hans` }（「改選歌詞…」的選擇、「這首的漢字當作」） | 5,000 筆 | lyrics-ui §3.7 |
| `records/lyrics.json` | { `sha256`, `format`, `encoding` }（交給 reader 的位元組、實際採用的格式與編碼） | 這首記住的設定（見表後） | 5,000 筆 | lyrics-ui §3.7；ir-reference §9；authoring-conventions §6.12 A-3 |
| `records/encoding.json` | { `sha256` } | 編碼（WHATWG 標籤），選了記住格式時另記格式 | 5,000 筆 | encoding-detection §7.3 |

- `records/lyrics.json` 的值：
  - 這首不自動分軌、還原了哪幾項（每一項含讀入時那一行的文字）
  - 這一首的間奏門檻 `interlude_gap_ms` 與空白行的標記 `interlude: [{at, interlude}]`（`at`＝空白行的時間；沒有時不寫）
  - 「管理演唱者」設的顏色 `singer_colors`（名字 → `#rrggbb`；和歌詞檔自己寫的一樣時不記）與改過的順序 `singer_order`（名字；沒改過時不寫）
  - 指定每組的角色 `roles: ["main", "kana", …]`（每組第 1、2、3…行是什麼：`main`、`kana`、`translation`、`romanization`、`simultaneous`；開檔時先把開檔時的辨識全部還原、再照它整首重新分軌，套不上時兩步都不做、提示列說明；沒有時不寫，舊的紀錄照舊；PV-167）
- JSON，最上層 `{ "records_version": 1, "entries": [ { "key": {…}, "value": {…}, "used_at": "<RFC 3339 UTC>" } ] }`。
- **上限**：筆數照上表；另外每一筆最大 16 KB（超過的那一筆不記，給 `settings.invalid_value`）、每個檔最大 16 MB。超過筆數或檔案大小時刪 `used_at` 最舊的。`used_at` 解析不了或在未來的，當作最舊。
- 是外部資料：讀的時候驗證，看不懂的那一筆略過（`settings.invalid_value`）；整份看不懂當作空的，不覆寫（同 §5 的壞檔處理）。
- 寫入照 §6，各檔有自己的鎖（`records/<名稱>.json.lock`）；清除在桌面歌詞設定「一般」頁（lyrics-ui §3.1）。

### 9.2 介面狀態 `state/ui.json`

- 內容：
  - 工作區：自己另存的配置與目前的配置（`QMainWindow.saveState()` 的結果以 Base64 存，附版本號；studio-ui「工作區」）；
  - 對話框與視窗的大小與位置，依螢幕識別記（dialogs §1；lyrics-ui §1）；
  - 最近開啟的檔案（最多 20 個；studio-ui「檔案 ▸ 最近開啟」）。
- 程式自己寫，不給人手改；看不懂就整份當作空的（回到內建配置並告知），並照 §5 把壞檔改名保留。大小上限 4 MB。
- 寫入照 §6（鎖 `state/ui.json.lock`），而且只寫這次改了的項目：兩個程式同時開著、各改各的（例如一個記視窗位置、一個記最近開啟）時不會互相蓋掉。清除：Studio「檢視 ▸ 工作區 ▸ 管理…」刪工作區；「檔案 ▸ 最近開啟」清單底下「清除清單」。

## 10. 設計決定

- **Y-1**：CLI 讀不讀 `karastella.toml`（原本 ir-reference §9 與 encoding-detection §7.6、§8.1 寫的是「命令列旗標 ＞ 原檔的寫法 ＞ 設定檔」）
  - **決定**：**不讀**（**這一條改了已確認的規定**，勘誤在 ir-reference §12.6）：同一個指令在每台電腦結果相同（和「CLI 不看記住的編碼、不看這首記住的設定」一致），順序改成「命令列旗標 ＞ 原檔的寫法 ＞ 內建預設」。
    - 外掛：只載入程式資料夾旁的 `extensions`、不看你在 Studio 的停用清單（外掛在本程式的行程裡執行，沒有另外的行程隔離；它沒有任何權限、碰不到主程式的記憶體，計算量與記憶體有上限，壞外掛只讓那一次失敗，見 extension-and-abi §2.6、§2.7），`--no-plugins` 可以全部不載入。
    - 加 `--config <檔>` 時才讀那一份的 `[output]`、`[conventions]`、`[metadata]`、`[timing] last_word_cap_ms`、`[limits]`、`[plugins]`（含搜尋路徑與停用清單）。
    - `karastella plugins` 標明「CLI 看到的外掛」
  - **未採用的做法**：預設讀全域設定、`--no-config` 才不讀（和 Studio 一致，但同一個指令在不同人的電腦結果不同）
- **Y-2**：新文件寫 UTF-8 時帶不帶 BOM
  - **決定**：**`auto`**：ASS 帶（VSFilter 系列讀沒有 BOM 的 UTF-8 ASS 會亂碼，現在只是提示 `export.ass_no_bom`），其他不帶
  - **未採用的做法**：一律不帶（照現在）；一律帶（有些 LRC 播放器把 BOM 當成一個字）
- **Y-3**：新文件的換行
  - **決定**：**`lf`**（照現在；Windows 的播放器與記事本都讀得懂）
  - **未採用的做法**：Windows 上用 `crlf`、其他用 `lf`
- **Y-4**：你明確設過、但等於內建預設的值寫不寫進設定檔
  - **決定**：**寫**（§6：以後內建預設改了，你設過的值不跟著變；「改回預設」才刪）
  - **未採用的做法**：只寫和預設不同的（設定檔最短，但預設一改你的值也跟著變）
- **Y-5**：記錄檔的大小與輪替
  - **決定**：**選 B：每個 10 MB、保留 5 個**（Studio、桌面歌詞各自）
  - **未採用的做法**：每個 5 MB、保留 3 個
- **Y-6**：三份紀錄的筆數上限
  - **決定**：**各 5,000 筆**，另外每筆 16 KB、每檔 16 MB（§9.1）
  - **未採用的做法**：各 1,000 筆；不設上限
- **Y-7**：辨識的開關怎麼分
  - **決定**：**一個開關**：`recognize_info` 管資訊行、結尾標記、資訊區塊（併掉 `end_marker.recognize` 與 `recognize_info_block`）；放在「慣例」頁，「曲目資訊」頁只顯示並附按鈕跳過去（design/dialogs §9.2、lyrics-ui §2 跟著改）
  - **未採用的做法**：分開兩個鍵：結尾標記在「慣例」、資訊區塊在「曲目資訊」（照設計圖現在的樣子，但兩個是同一個辨識步驟，CLI 的 `info` 也只有一個）
- **Y-8**：`[privacy]` 的 `telemetry`、`network` 鍵
  - **決定**：**拿掉**（§8.13）
  - **未採用的做法**：留著當唯讀的說明值
- **Y-9**：介面語言的預設
  - **決定**：**跟隨系統**（`system`）：系統是繁體中文（含台灣、香港、澳門）→ `zh-Hant-TW`；日文 → `ja`；韓文 → `ko`；其他（含簡體中文）→ `en`
  - **未採用的做法**：一律 `zh-Hant-TW`（舊草案的寫法）
- **Y-10**：記錄檔預設開不開
  - **決定**：**開**（寫在你的工作目錄、只在本機、可以關；桌面歌詞沒顯示時，有記錄才查得到原因）
  - **未採用的做法**：預設關，要查問題時再開（之前的問題就查不到了）

### 10.1 依原則決定的

| # | 定了什麼 | 理由 |
|---|---|---|
| 1 | 不認得的鍵保留不刪（§5） | 新舊版本共用同一個設定檔時，舊版不會把新版的設定刪掉 |
| 2 | 壞檔不覆寫，先改名保留（§5） | 你手改壞的設定還找得回來 |
| 3 | 寫回時保留你的註解與順序（§6） | 手寫設定檔的人不會被程式整份重排 |
| 4 | 點號的巢狀鍵改成底線的平鋪鍵（§8.4、§8.6） | 草案混用兩種；平鋪鍵在畫面、文件、錯誤訊息裡都好對照 |
| 5 | 草案的 `[general] default_profile`、`write_encoding`、`write_bom`、`line_ending` 搬到 `[output]` 並改名；小數位數分成 `decimals`、`decimals_dot` 兩個鍵 | 寫檔預設集中一處，鍵名照寫檔選項（formats/README §8.2）；兩種寫法的位數範圍不同，一個鍵會互相套錯 |
| 6 | 資源上限只能在內建預設～4 倍之間、不顯示在畫面上（§8.15） | 上限是防護；給進階使用者處理特大檔，但不讓它變成讓程式卡死或什麼都讀不了的開關 |
| 7 | 最後一個字的上限可以設 1～60 秒 | 小於 1 秒時一般的長音也會被截；大於 60 秒失去「上限」的意義 |
| 8 | 只有寫檔、補完、切分、曲目資訊的整理能被專案覆寫（§4） | 語言、外觀、音訊裝置、快捷鍵這類是這台電腦或你個人的；和桌面歌詞共用的不能分專案；上限與外掛是防護 |
| 9 | 記錄檔的合併時間窗固定 60 秒 | 沒有人需要調它；少一個鍵 |
| 10 | 介面狀態（工作區、視窗位置、最近開啟）放 `state/ui.json`，不放 `karastella.toml`；快捷鍵與慣例 Profile 放 `karastella.toml` | 程式自己記的二進位狀態不弄亂你手寫的設定檔；快捷鍵與 Profile 是你的設定，可以手改、可以備份 |
| 11 | 數值、字串、陣列都有範圍或上限（§5、§8） | 設定檔是外部資料；不讓一個手改的值把程式拖垮 |
| 12 | 設定檔是連結時程式不寫它（§6） | 照沙箱「連結出界就拒」；改在畫面上寫明，不默默失敗 |

## 11. 補充規定

- **`[overlay]` 的值的寫法**：
  - `opacity` 是整數 %（20～100）；`skin` 預設 `"builtin:ktv-classic"`；`align` 是 `left`／`center`／`right`／`alternate`（左右交錯）
  - `line_flow` 是 `scroll`（捲動，預設）／`slots`（固定位置輪替）；`lines_shown` 是 2～4（預設 2）
  - `part_style` 是 `dim`（淡化，預設）／`dim_small`（淡化並縮小）／`plain`（不區分）；`emphasis_style` 是 `line`（下方加底線，預設）／`large`（放大）／`plain`（不區分）
  - `sweep_easing` 是 `linear`／`ease`；`high_contrast` 是 `system`／`on`／`off`。
- **角色的陰影**：四個鍵——`shadow`（`#RRGGBB` 或 `""`）、`shadow_alpha`（0～100）、`shadow_dx`、`shadow_dy`（−20～20）。
- **系統色**：顏色欄位另可寫 `system:window`／`system:text`／`system:highlight`；新鍵 `window_background`（視窗樣式的背景色，預設 `system:window`）。
- **播放器預設偏移**：`player_offsets` 的內建值含 `vlc` +55、`winamp` −2（存整個值）。
- **介面狀態**（§9.2）：多一個鍵 `lyrics_window`（視窗樣式依螢幕記住的位置與大小）。
