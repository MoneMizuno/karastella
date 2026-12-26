//! 工具 ▸ 選項…（design/dialogs §9.2；settings §8；Qt 版 `apps/karastella_studio/options.py`）。
//!
//! - 頁與欄位、順序、字照 Qt 版 `pages`（字經 `tr_keys`，助記符拿掉）。畫面只照 [`Options::rows`] 畫，改動交回這裡。
//! - 一開始記下每個欄位顯示的值；確定／套用只寫和那時不同的欄位（明確設過的值即使等於預設也寫，settings Y-4）；
//!   「照格式／照來源」一類是拿掉那個鍵。寫全域經核心的設定模組（`settings::store::save`）；寫入失敗就地寫原因、不關閉。
//! - 「只用在本專案」（dialogs §9.2「範圍」）：能被專案覆寫的欄位有「全域／本專案」的切換（PV-361）；本專案的欄位改的是
//!   工作階段（`Session::set_project_settings`，一步復原、算未存變更）；改回全域時拿掉覆寫。沒有開著文件或文件唯讀時停用。
//! - 設定檔壞了或是較新版本存的、沒有設定資料夾：整個對話框唯讀並寫明原因；壞檔可以「改用預設值並把壞檔改名保留」。

use std::collections::{BTreeMap, BTreeSet};

use karastella_core::sandbox::ConfigDir;
use karastella_core::settings::edit::Change;
use karastella_core::settings::{self, FileState, Loaded, Value as SV, schema, store};
use serde_json::{Value as J, json};

use crate::studio_transform::plain;

fn to(s: &str) -> String {
    crate::tc("Options", "", s)
}

/// 標籤（助記符拿掉）。
/// 欄位的字（照介面語言）：助記符留著，畫面上要不要拿掉由 [`field_of`] 照元件決定
/// （勾選框、按鈕留著——KCheck／KButton 畫面拿掉「&」、Alt＋字母可以按；標籤、說明拿掉）。
fn lab(s: &str) -> String {
    to(s)
}

/// 「照格式／照來源」：拿掉那個鍵（Qt 版 `NONE`）。
const NONE: &str = "__none__";

/// segment.rs 的 Rules::default（`editor.segment_rules` 沒寫的規則；Qt 版 `SEGMENT_RULE_DEFAULTS`）。
pub const SEGMENT_RULE_DEFAULTS: [(&str, bool); 8] = [
    ("sokuon", true),
    ("youon", true),
    ("small_vowel", true),
    ("long_vowel", true),
    ("hangul_word", false),
    ("hatsuon", true),
    ("vowel_long", true),
    ("vowel_pair", true),
];

/// 欄位的種類。
#[derive(Clone, Debug)]
pub enum Kind {
    /// 選項：（值, 顯示文字）；值是字串 `__none__` 時＝拿掉那個鍵
    Enum(Vec<(J, String)>),
    Bool,
    Int {
        min: i64,
        max: i64,
        step: i64,
        suffix: String,
    },
    /// 一行文字
    Str {
        max_chars: usize,
    },
    /// 一行一項
    List {
        max_items: usize,
        max_chars: usize,
    },
    /// 規則 → 勾選（`editor.segment_rules`）
    Rules(Vec<(&'static str, String)>),
}

/// 頁上的一項。
#[derive(Clone, Debug)]
pub enum Item {
    Field {
        key: String,
        label: String,
        kind: Kind,
        note: Option<String>,
    },
    Note(String),
    /// 接在欄位下面的說明（從標籤欄之後開始）
    Hint(String),
    /// 一組的標題
    Title(String),
    /// 接著哪一支手把、它的校正量（顯示＋按鈕；`Ctx::pad`）
    Pad,
    PadDelay,
    /// 按鈕：交給主視窗的指令 ID
    Button {
        label: String,
        command: &'static str,
    },
    /// 前往另一頁
    Goto {
        label: String,
        page: &'static str,
    },
    /// 工作目錄（顯示＋「變更…」＝指令 file.workdir.change）
    Workdir,
    /// 設定存放位置（只顯示）
    Location,
    /// 目前的慣例 Profile（只顯示）
    Profile,
    /// 輸出裝置（只顯示）
    Device,
    /// 辨識資訊區塊現在是開是關（只顯示；開關在「慣例」頁，在那一頁改了這裡跟著變）
    InfoState,
    /// 歌詞探索目前的順序（只顯示；在桌面歌詞設定改）
    DiscoveryOrder,
    /// 只顯示（或可選取）的清單：discovery、plugins、calibration
    Table {
        name: &'static str,
        columns: Vec<String>,
    },
    /// 對話框自己處理的按鈕：reset_reminders（全部重設為「詢問」）、calib_delete（刪除選到的校正值）
    Internal {
        label: String,
        action: &'static str,
    },
}

#[derive(Clone, Debug)]
pub struct Page {
    pub id: &'static str,
    pub title: String,
    pub items: Vec<Item>,
}

/// 開對話框時從主視窗拿的東西。
#[derive(Clone, Debug, Default)]
pub struct Ctx {
    /// 工作目錄（沒有＝還沒選）
    pub workdir: Option<String>,
    /// 程式設定資料夾（沒有＝沒有設定資料夾，整個唯讀）
    pub config_path: Option<String>,
    /// 工作區：（鍵, 顯示名稱）；空的＝只有「打點」
    pub workspaces: Vec<(String, String)>,
    /// 能寫的格式：（id, 顯示名稱）；空的＝內建七種
    pub formats: Vec<(String, String)>,
    /// 主視窗有的指令（沒有的按鈕停用）
    pub commands: Vec<String>,
    /// 目前的輸出裝置（沒有＝還沒載入音訊）
    pub device: Option<String>,
    /// 這台電腦現在有的輸出裝置：（識別碼, 名稱）；校正值的清單寫名稱用
    pub devices: Vec<(String, String)>,
    /// 外掛：（名稱, 版本, 狀態）
    pub plugins: Vec<(String, String, String)>,
    /// 歌詞表能選的字型家族（這台電腦的字型；「編輯」頁的歌詞表字型）
    pub fonts: Vec<String>,
    /// 外掛格式的讀寫選項（描述檔的預設值；extension-and-abi §2.2）
    pub plugin_options: Vec<PluginField>,
    /// 接著的手把：（名稱, 校正量比鍵盤多多少）；沒接時 None
    pub pad: Option<(String, Option<f64>)>,
}

/// 一種外掛格式的一個選項。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginField {
    pub format: String,
    /// 格式的名稱
    pub name: String,
    /// 寫選項（否則是讀選項）
    pub write: bool,
    pub option: karastella_core::plugins::host::OptionView,
}

impl PluginField {
    /// 全部外掛格式的選項。
    #[must_use]
    pub fn all() -> Vec<PluginField> {
        use karastella_core::plugins::descriptor::Direction;
        crate::ext::formats_with_options()
            .into_iter()
            .flat_map(|(format, name)| {
                [Direction::Read, Direction::Write]
                    .into_iter()
                    .flat_map(move |dir| {
                        let (format, name) = (format.clone(), name.clone());
                        crate::ext::options_of(&format, dir, None, None)
                            .into_iter()
                            .map(move |option| PluginField {
                                format: format.clone(),
                                name: name.clone(),
                                write: dir == Direction::Write,
                                option,
                            })
                    })
            })
            .collect()
    }

    /// 設定的鍵（`plugins.options.<FormatId>.read.<鍵>`；FormatId 裡可以有「.」，拆的時候用 [`path_of`]）。
    fn key(&self) -> String {
        let dir = if self.write { "write" } else { "read" };
        format!("{OPTIONS_KEY}{}.{dir}.{}", self.format, self.option.key)
    }

    /// 描述檔的預設值。
    fn default_value(&self) -> J {
        use karastella_core::plugins::descriptor::OptionType;
        match self.option.kind {
            OptionType::Bool { .. } => J::Bool(self.option.value == "true"),
            OptionType::Int { .. } => J::from(self.option.value.parse::<i64>().unwrap_or(0)),
            OptionType::Enum { .. } => J::String(self.option.value.clone()),
        }
    }

    fn item(&self) -> Item {
        use karastella_core::plugins::descriptor::OptionType;
        Item::Field {
            key: self.key(),
            // 標籤是外掛給的：& 照字面顯示
            label: self.option.label.replace('&', "&&"),
            kind: match &self.option.kind {
                OptionType::Bool { .. } => Kind::Bool,
                OptionType::Enum { values, .. } => Kind::Enum(
                    values
                        .iter()
                        .map(|v| (J::String(v.clone()), v.clone()))
                        .collect(),
                ),
                OptionType::Int { min, max, .. } => Kind::Int {
                    min: *min,
                    max: *max,
                    step: 1,
                    suffix: String::new(),
                },
            },
            note: None,
        }
    }
}

const OPTIONS_KEY: &str = "plugins.options.";

/// 設定的鍵拆成路徑：`plugins.options` 底下的 FormatId 自己可以有「.」。
fn path_of(key: &str) -> Vec<String> {
    if let Some(rest) = key.strip_prefix(OPTIONS_KEY) {
        let mut tail = rest.rsplitn(3, '.');
        if let (Some(k), Some(dir), Some(format)) = (tail.next(), tail.next(), tail.next()) {
            return ["plugins", "options", format, dir, k]
                .map(str::to_string)
                .to_vec();
        }
    }
    key.split('.').map(str::to_string).collect()
}

/// 「外掛」頁最後：每種外掛格式讀寫選項的預設值，一組一個標題。
fn plugin_items(fields: &[PluginField]) -> Vec<Item> {
    let mut out = Vec::new();
    let mut last: Option<(&str, bool)> = None;
    for f in fields {
        if last != Some((&f.format, f.write)) {
            last = Some((&f.format, f.write));
            let title = if f.write {
                to("{0}：寫出時的預設")
            } else {
                to("{0}：讀取時的預設")
            };
            out.push(Item::Note(title.replace("{0}", &f.name)));
        }
        out.push(f.item());
    }
    out
}

/// 手把按鍵、手把的延遲校正（不在選單上，由主視窗直接開）。
pub const PAD_KEYS: &str = "tap.gamepadKeys";
pub const PAD_CALIBRATE: &str = "tap.gamepadCalibrate";

/// 「打點」頁最後的「遊戲手把」一組（docs/design/quick-tap.md §3；Qt 版 `_custom_gamepad`）。電腦版目前只有 Windows 讀得到手把，
/// 其他系統不列；手機版的手把不必設定。
fn pad_items() -> Vec<Item> {
    if !cfg!(windows) {
        return Vec::new();
    }
    vec![
        Item::Title(to("遊戲手把")),
        field(
            "tap.gamepad",
            "使用遊戲手把打點（打點模式與快速打點）(&G)",
            Kind::Bool,
        ),
        Item::Pad,
        Item::PadDelay,
        Item::Hint(to(
            "手把從按下到程式收到的時間與鍵盤不同，因此分開校正，並依手把的型號記住。",
        )),
    ]
}

/// 讀音自動推測一組的標題（找這一組的開頭也用它）。
fn reading_title() -> String {
    to("讀音自動推測（歌詞 ▸ 讀音 ▸ 自動推測讀音…）：")
}

/// 「編輯」頁最後的讀音自動推測一組（藍圖 bp-auto-reading-options；Qt 版 `_custom_auto_reading`）：標題、辭典、
/// 我的讀音表的筆數與「我的讀音表…」。`count`：（筆數, 壞檔）；沒有設定資料夾＝None（只寫所有歌共用）。
/// 筆數在打開選項時讀（Qt 版在讀音表對話框關掉後重讀；這裡下次打開選項才更新）。
fn reading_items(count: Option<(usize, bool)>) -> Vec<Item> {
    let tail = to(
        "您在預覽中修改過的讀音，或從候選中選取第一個以外的讀音，會記錄於此；在其他歌曲中會排在候選第一位，預設不勾選。",
    );
    let table = match count {
        None => to("我的讀音表：所有歌共用。{0}").replace("{0}", &tail),
        Some((_, true)) => {
            to("「我的讀音表」檔案已毀損，已停止學習與修改。可在「我的讀音表…」中清除。")
        }
        Some((n, false)) => to("我的讀音表：{0} 筆，所有歌共用。{1}")
            .replace("{0}", &crate::studio_readingtable::thousands(n))
            .replace("{1}", &tail),
    };
    vec![
        Item::Note(reading_title()),
        Item::Note(to(
            "辭典：內建（IPADIC 2.7.0）。目前版本僅提供此辭典；日後提供選配辭典時，可在此處選擇。",
        )),
        Item::Note(table),
        Item::Button {
            label: lab("我的讀音表…(&R)"),
            command: "lyric.reading.table",
        },
    ]
}

/// 設定資料夾裡我的讀音表有幾筆（壞檔？）；沒有設定資料夾或開不了＝None。
fn reading_count(config_path: Option<&str>) -> Option<(usize, bool)> {
    let dir = ConfigDir::open(std::path::Path::new(config_path?), false).ok()?;
    let t = karastella_core::autoread::table::load(&dir);
    Some((t.entries.len(), t.corrupt))
}

fn field(key: &str, label: &str, kind: Kind) -> Item {
    Item::Field {
        key: key.to_string(),
        label: lab(label),
        kind,
        note: None,
    }
}

fn noted(key: &str, label: &str, kind: Kind, note: &str) -> Item {
    Item::Field {
        key: key.to_string(),
        label: lab(label),
        kind,
        note: Some(to(note)),
    }
}

fn choices(pairs: &[(J, &str)]) -> Kind {
    Kind::Enum(pairs.iter().map(|(v, t)| (v.clone(), to(t))).collect())
}

fn int(min: i64, max: i64, step: i64, suffix: &str) -> Kind {
    Kind::Int {
        min,
        max,
        step,
        suffix: suffix.to_string(),
    }
}

/// 14 頁（Qt 版 `pages` 同一張表）。
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn pages(ctx: &Ctx) -> Vec<Page> {
    let s = |v: &str| J::String(v.to_string());
    let yes_no_auto = choices(&[
        (s("auto"), "自動"),
        (J::Bool(true), "是"),
        (J::Bool(false), "否"),
    ]);
    let ms = " ms";
    let workspaces: Vec<(J, String)> = if ctx.workspaces.is_empty() {
        vec![(s("tap"), to("打點"))]
    } else {
        ctx.workspaces
            .iter()
            .map(|(k, n)| (s(k), n.clone()))
            .collect()
    };
    let formats: Vec<(J, String)> = if ctx.formats.is_empty() {
        crate::studio_export::formats()
            .into_iter()
            .map(|(id, name, _)| (s(&id), name))
            .collect()
    } else {
        ctx.formats.iter().map(|(k, n)| (s(k), n.clone())).collect()
    };
    let encodings: Vec<(J, String)> = crate::studio_export::ENCODINGS
        .iter()
        .map(|e| (s(e), e.to_uppercase().replace("SHIFT_JIS", "Shift_JIS")))
        .collect();
    vec![
        Page {
            id: "general",
            title: to("一般"),
            items: vec![
                Item::Field {
                    key: "general.ui_language".into(),
                    label: lab("介面語言(&L)："),
                    kind: Kind::Enum(vec![
                        (s("system"), to("跟隨系統")),
                        (s("zh-Hant-TW"), "繁體中文".into()),
                        (s("ja"), "日本語".into()),
                        (s("en"), "English".into()),
                        (s("ko"), "한국어".into()),
                    ]),
                    note: Some(to("重新啟動後生效（與桌面歌詞共用）")),
                },
                Item::Workdir,
                Item::Location,
                field(
                    "general.autosave_minutes",
                    "自動存檔間隔(&V)：",
                    int(1, 60, 1, &to(" 分鐘")),
                ),
                noted(
                    "logging.studio",
                    "寫記錄檔（Studio）(&G)",
                    Kind::Bool,
                    "寫在工作目錄，有大小上限與輪替",
                ),
                Item::Field {
                    key: "general.startup_workspace".into(),
                    label: lab("啟動時的工作區(&S)："),
                    kind: Kind::Enum(workspaces),
                    note: None,
                },
            ],
        },
        Page {
            id: "appearance",
            title: to("外觀"),
            items: vec![
                field(
                    "general.appearance",
                    "外觀(&P)：",
                    choices(&[
                        (s("system"), "跟隨系統"),
                        (s("light"), "淺色"),
                        (s("dark"), "深色"),
                    ]),
                ),
                // 「文字大小」拿掉（PV-56 改寫、和 Qt 版相同：三區各自縮放、記在介面狀態）
                // 預覽與時間軸七項（照藍圖 bp-options-appearance；同 Qt 版 options.py 的同一頁）：
                // 改了按「套用」或「確定」即時套用（主視窗的 written：預覽照設定檔重讀、時間軸的滾輪與跟隨照新值）
                field(
                    "preview.position",
                    "預覽的位置(&R)：",
                    choices(&[
                        (s("right"), "右側"),
                        (s("top"), "上方（橫跨歌詞表與右欄）"),
                        (s("hidden"), "收起"),
                    ]),
                ),
                field(
                    "preview.look",
                    "預覽的外觀(&K)：",
                    choices(&[
                        (s("follow"), "跟隨桌面歌詞"),
                        (s("custom"), "獨立設定"),
                        (s("compact"), "精簡條（目前這一行與下一行）"),
                    ]),
                ),
                Item::Button {
                    label: lab("從桌面歌詞複製外觀(&Y)"),
                    command: "view.preview.look.copy",
                },
                noted(
                    "preview.size",
                    "預覽的大小(&S)：",
                    choices(&[
                        (s("fit"), "符合預覽框"),
                        (s("fixed"), "固定比例"),
                        (s("overlay"), "和桌面歌詞同大"),
                    ]),
                    "預覽上 Ctrl＋滾輪也能調（會切成固定比例）",
                ),
                field(
                    "preview.font_scale",
                    "固定比例(&X)：",
                    int(50, 200, 10, " %"),
                ),
                noted(
                    "editor.timeline_wheel",
                    "時間軸的滾輪（不加修飾鍵）(&W)：",
                    choices(&[
                        (s("vertical"), "上下捲動"),
                        (s("horizontal"), "左右捲動"),
                        (s("zoom"), "縮放時間刻度"),
                    ]),
                    "Shift＋滾輪左右捲動、Ctrl＋滾輪縮放，不受這一項影響",
                ),
                noted(
                    "editor.timeline_follow",
                    "時間軸跟隨播放頭(&F)：",
                    choices(&[
                        (s("page"), "翻頁"),
                        (s("center"), "置中"),
                        (s("off"), "不跟隨"),
                    ]),
                    "手動捲動後暫停跟隨，開始播放或 3 秒未捲動後恢復",
                ),
                Item::Note(to(
                    "亦可直接在畫面上調整：Ctrl＋滾輪縮放游標所在的區域；鍵盤 Ctrl+=／Ctrl+-／Ctrl+0 作用於有焦點的區域。",
                )),
            ],
        },
        Page {
            id: "output",
            title: to("輸出"),
            items: vec![
                // 頁首：這一頁是「慣用輸出設定」
                Item::Note(to(
                    "此頁為「慣用輸出設定」，即匯出時的起點（此專案上次匯出的選擇與原檔的寫法優先）。它不是程式的出廠預設值；若要恢復出廠值，請按左下角的「還原這一頁的預設值」。",
                )),
                Item::Field {
                    key: "output.format".into(),
                    label: lab("新文件的預設格式(&F)："),
                    kind: Kind::Enum(formats),
                    note: None,
                },
                field(
                    "output.reading_output",
                    "讀音輸出(&R)：",
                    choices(&[
                        (s("ruby"), "ルビ"),
                        (s("dual_line"), "雙行（假名行）"),
                        (s("both"), "兩種都寫"),
                        (s("none"), "不寫"),
                    ]),
                ),
                noted(
                    "output.reading_bracket",
                    "字幕格式：讀音以括號內嵌(&K)",
                    Kind::Bool,
                    "SRT 固定開",
                ),
                field("output.dual_fold", "雙行冗餘摺疊(&D)", Kind::Bool),
                field(
                    "output.translation",
                    "翻譯輸出(&T)：",
                    choices(&[
                        (s("inline"), "寫在同一個檔案"),
                        (s("separate"), "另存為一個檔案"),
                        (s("none"), "不寫"),
                    ]),
                ),
                field(
                    "output.subtitle_layout",
                    "字幕格式的翻譯與假名行(&U)：",
                    choices(&[
                        (
                            s(NONE),
                            "依格式（SRT、WebVTT 為同一個 cue；ASS 各為一個事件）",
                        ),
                        (s("same"), "同一個 cue"),
                        (s("separate"), "各自獨立"),
                    ]),
                ),
                field(
                    "output.simultaneous",
                    "同時歌詞軌(&M)：",
                    choices(&[(s("insert"), "寫入"), (s("none"), "不寫")]),
                ),
                field(
                    "output.singer_prefix",
                    "演唱者前綴(&I)：",
                    choices(&[
                        (s("keep"), "保持原樣"),
                        (s("rebuild"), "依演唱者重寫"),
                        (s("none"), "不寫"),
                    ]),
                ),
                field("output.emphasis_bold", "強調輸出成粗體(&B)", Kind::Bool),
                field(
                    "output.offset",
                    "全曲偏移(&O)：",
                    choices(&[(s("keep_tag"), "保留為標籤"), (s("apply"), "換算至時間")]),
                ),
                field(
                    "output.decimals",
                    "小數位數(&C)：",
                    Kind::Enum(vec![
                        (s("auto"), to("自動")),
                        (json!(0), "0".into()),
                        (json!(1), "1".into()),
                        (json!(2), "2".into()),
                        (json!(3), "3".into()),
                    ]),
                ),
                field(
                    "output.decimals_dot",
                    "點毫秒寫法的位數(&H)：",
                    Kind::Enum(vec![
                        (s("auto"), to("自動")),
                        (json!(1), "1".into()),
                        (json!(2), "2".into()),
                        (json!(3), "3".into()),
                    ]),
                ),
                field("output.encoding", "編碼(&E)：", Kind::Enum(encodings)),
                noted(
                    "output.bom",
                    "BOM(&Y)：",
                    yes_no_auto,
                    "自動：ASS 帶、其他不帶",
                ),
                field(
                    "output.newline",
                    "換行(&N)：",
                    Kind::Enum(vec![
                        (s("lf"), "LF".into()),
                        (s("crlf"), "CRLF".into()),
                        (s("cr"), "CR".into()),
                    ]),
                ),
                field(
                    "output.line_end_guard_space",
                    "行尾結尾標籤後加空格(&G)",
                    Kind::Bool,
                ),
                field(
                    "output.line_trailing_space",
                    "行尾空白(&W)：",
                    choices(&[
                        (s("keep"), "保持原樣"),
                        (s("add"), "加上"),
                        (s("strip"), "移除"),
                    ]),
                ),
                field(
                    "output.fix_player",
                    "修正播放器無法讀取的寫法(&P)",
                    Kind::Bool,
                ),
                field("output.lang_tags", "寫出語言標記（WebVTT）(&V)", Kind::Bool),
                field(
                    "output.ass_styles",
                    "ASS 樣式(&S)：",
                    choices(&[
                        (s(NONE), "依來源（ASS 來源保留，其他使用本工具的樣式組）"),
                        (s("keep"), "保留來源的"),
                        (s("tool"), "本工具的樣式組"),
                    ]),
                ),
                field(
                    "output.ass_karaoke",
                    "ASS 卡拉 OK 效果(&L)：",
                    Kind::Enum(vec![
                        (s(NONE), to("依來源（ASS 來源保留，其他使用 kf）")),
                        (s("keep"), to("保留來源的")),
                        (s("kf"), "kf".into()),
                        (s("k"), "k".into()),
                        (s("ko"), "ko".into()),
                    ]),
                ),
                Item::Note(to(
                    "有讀入來源時，匯出預設沿用原檔的寫法；此處為新文件的預設值。",
                )),
            ],
        },
        Page {
            id: "editor",
            title: to("編輯"),
            items: vec![
                // 歌詞表的字型、基準字級與密度（studio-ergonomics §3；Qt 版 `_custom_table_font`；Studio 總覽 #48）
                field(
                    "editor.table_font",
                    "歌詞表的字型(&F)：",
                    Kind::Enum(
                        std::iter::once((J::String(String::new()), to("系統預設")))
                            .chain(ctx.fonts.iter().map(|f| (J::String(f.clone()), f.clone())))
                            .collect(),
                    ),
                ),
                noted(
                    "editor.table_font_size",
                    "歌詞表的基準字級(&G)：",
                    int(6, 72, 1, " pt"),
                    "縮放 100% 時的字級；Ctrl＋滾輪與狀態列的比例依此放大縮小",
                ),
                noted(
                    "editor.table_density",
                    "歌詞表的密度(&E)：",
                    Kind::Enum(vec![
                        (J::String("compact".into()), to("精簡")),
                        (J::String("standard".into()), to("標準")),
                        (J::String("loose".into()), to("寬鬆")),
                    ]),
                    "僅變更間距，不變更字級；長時間打點時建議選擇精簡，可顯示較多行",
                ),
                field("editor.show_whitespace", "空白可視化(&W)", Kind::Bool),
                field(
                    "editor.drag_audition",
                    "停止時在時間軸上拖曳，播放該位置的聲音(&D)",
                    Kind::Bool,
                ),
                field(
                    "editor.seek_step_ms",
                    "倒退／前進（，．）的步距(&J)：",
                    int(100, 60_000, 100, ms),
                ),
                field(
                    "editor.seek_step_shift_ms",
                    "按著 Shift 時(&I)：",
                    int(100, 60_000, 100, ms),
                ),
                field(
                    "editor.seek_step_ctrl_ms",
                    "按著 Ctrl 時(&O)：",
                    int(100, 60_000, 100, ms),
                ),
                field(
                    "editor.seek_step_alt_ms",
                    "按著 Alt 時(&T)：",
                    int(100, 60_000, 100, ms),
                ),
                field(
                    "editor.whitespace_style",
                    "空白的樣式(&S)：",
                    choices(&[
                        (s("dot"), "點"),
                        (s("box"), "方框"),
                        (s("underline"), "底線"),
                        (s("none"), "不畫"),
                    ]),
                ),
                field(
                    "editor.latin_split",
                    "拉丁字分詞(&L)：",
                    choices(&[(s("word"), "以單字為單位"), (s("letter"), "以字母為單位")]),
                ),
                Item::Field {
                    key: "editor.segment_rules".into(),
                    label: to("切分規則（只影響之後新切的行）："),
                    kind: Kind::Rules(
                        [
                            ("sokuon", "促音併入前一個字(&K)"),
                            ("youon", "拗音併入前一個字(&Y)"),
                            ("small_vowel", "小寫母音併入前一個字（外來語）(&V)"),
                            ("long_vowel", "長音併入前一個字(&N)"),
                            ("hatsuon", "撥音（ん）併入前一個字(&M)"),
                            ("vowel_long", "拉長的母音併入前一個字（そう、せい）(&U)"),
                            ("vowel_pair", "雙母音併入前一個字（だい、ない）(&P)"),
                            ("hangul_word", "諺文以空白分詞(&H)"),
                        ]
                        .iter()
                        .map(|(r, t)| (*r, lab(t)))
                        .collect(),
                    ),
                    note: None,
                },
            ]
            .into_iter()
            .chain(reading_items(reading_count(ctx.config_path.as_deref())))
            .collect(),
        },
        Page {
            id: "tap",
            title: to("打點"),
            items: vec![
                // 預捲秒數：Qt 版是步距 0.5 的小數框；這裡用下拉（PV-361）
                Item::Field {
                    key: "tap.preroll_s".into(),
                    label: lab("預捲秒數(&P)："),
                    kind: Kind::Enum(
                        (0..=10)
                            .map(|i| {
                                let v = f64::from(i) * 0.5;
                                (json!(v), format!("{v:.1}{}", to(" 秒")))
                            })
                            .collect(),
                    ),
                    note: None,
                },
                field(
                    "tap.word_line_end_stop",
                    "逐字打點時行尾多一站(&E)",
                    Kind::Bool,
                ),
                noted(
                    "timing.kana_whole_reading",
                    "讀音尚未分段時一份一站(&R)",
                    Kind::Bool,
                    "依全假名或讀音行打點時適用；關閉時依切分規則切成一拍一拍",
                ),
                noted(
                    "editor.tap_pad",
                    "觸控打點鈕(&T)：",
                    choices(&[
                        (s("bottom"), "視窗底部（左右兩塊）"),
                        (s("toolbar"), "控制列（一個大按鈕）"),
                    ]),
                    "僅於打點模式開啟時顯示；顯示與否由「檢視 ▸ 面板 ▸ 打點區」切換",
                ),
                Item::Button {
                    label: lab("打點鍵…(&K)"),
                    command: "tools.shortcuts",
                },
            ]
            .into_iter()
            .chain(pad_items())
            .collect(),
        },
        Page {
            id: "timing",
            title: to("時間與補完"),
            items: vec![
                noted(
                    "timing.stall_autofill_write",
                    "打點時自動補停留字元(&W)：",
                    choices(&[
                        (s("off"), "關（預設）"),
                        (s("tap"), "每蓋一次章即補上剛經過的那一段"),
                        (s("exit"), "離開打點模式時列出，勾選後套用"),
                    ]),
                    "只補上完全沒有時間的空格與標點；您已標記的時間一律不變更",
                ),
                noted(
                    "timing.stall_autofill_offset_ms",
                    "補完的提前量(&O)：",
                    int(0, 1000, 1, ms),
                    "停留字元的時間寫成下一個字的時間往前這麼多",
                ),
                noted(
                    "timing.stall_autofill_detect_gap_ms",
                    "偵測的間隔(&G)：",
                    int(0, 10_000, 1, ms),
                    "前後兩個時間的間隔達到此值，且其間有未標記的停留字元時提醒",
                ),
                noted(
                    "timing.stall_autofill_include_space",
                    "空白也補(&S)",
                    Kind::Bool,
                    "僅影響寫入檔案的補完；顯示時一律處理空白",
                ),
                noted(
                    "timing.stall_autofill_include_symbol",
                    "符號也補(&Y)",
                    Kind::Bool,
                    "僅影響寫入檔案的補完；顯示時一律處理標點與符號",
                ),
                noted(
                    "timing.stall_untagged_safe_render",
                    "渲染期安全呈現(&R)",
                    Kind::Bool,
                    "停留字元未標記時間時，掃光停在前一個字，最後才通過；不變更檔案。與桌面歌詞共用",
                ),
                noted(
                    "timing.stall_include_sokuon",
                    "促音算停留字元(&K)",
                    Kind::Bool,
                    "寫入補完與顯示均依此項；強制補上促音有時不自然。與桌面歌詞共用",
                ),
                noted(
                    "timing.last_word_cap_ms",
                    "最後一個字的上限(&L)：",
                    int(1000, 60_000, 500, ms),
                    "沒有行尾時間的行，最後一個字最多唱這麼久。與桌面歌詞共用",
                ),
            ],
        },
        // 提醒、音訊：第二批（PV-361）
        Page {
            id: "reminders",
            title: to("提醒"),
            // 提醒的欄位照設定檔裡有的（Options::new 補在前面）
            items: vec![Item::Internal {
                label: lab("全部重設為「詢問」(&R)"),
                action: "reset_reminders",
            }],
        },
        Page {
            id: "audio",
            title: to("音訊"),
            items: vec![
                Item::Device,
                Item::Note(to("各裝置的校正值：")),
                Item::Table {
                    name: "calibration",
                    columns: ["裝置", "校正量", "抖動", "量測用的鍵盤", "日期"]
                        .iter()
                        .map(|c| to(c))
                        .collect(),
                },
                Item::Button {
                    label: lab("重測…(&M)"),
                    command: "play.calibrate",
                },
                Item::Internal {
                    label: lab("刪除(&D)"),
                    action: "calib_delete",
                },
            ],
        },
        Page {
            id: "conventions",
            title: to("慣例"),
            items: vec![
                Item::Profile,
                field(
                    "conventions.recognize_info",
                    "辨識資訊行、結尾標記與資訊區塊(&I)",
                    Kind::Bool,
                ),
                field(
                    "conventions.recognize_prefix",
                    "辨識演唱者前綴(&P)",
                    Kind::Bool,
                ),
                field("conventions.recognize_split", "自動分軌(&S)", Kind::Bool),
                field(
                    "conventions.recognize_position_fill",
                    "自動分軌時，依位置補判無法辨識的行(&O)",
                    Kind::Bool,
                ),
                field(
                    "conventions.recognize_layers",
                    "ASS 的效果疊層(&L)",
                    Kind::Bool,
                ),
                Item::Note(to(
                    "辨識選項與桌面歌詞共用，只有全域值。這首記住的設定可在桌面歌詞設定的「一般」頁清除。",
                )),
                field(
                    "legacy.strip_on_import",
                    "開啟歌詞檔時，清除舊檔的臨時記號(&T)",
                    Kind::Bool,
                ),
                Item::Note(to(
                    "臨時記號是舊歌詞檔中用來標示空格或切分位置的符號（預設為 ◆、■、➡）。清除時會在 ➡ 的位置切開單位；可用 Ctrl+Z 復原。",
                )),
                Item::Button {
                    label: lab("在桌面歌詞設定清除…(&Y)"),
                    command: "lyrics.settings.general",
                },
            ],
        },
        Page {
            id: "metadata",
            title: to("曲目資訊"),
            items: vec![
                Item::InfoState,
                Item::Goto {
                    label: lab("前往「慣例」頁(&G)"),
                    page: "conventions",
                },
                Item::Note(to("下列兩項為「批次整理曲目資訊…」的初始選擇。")),
                field(
                    "metadata.normalize_colon",
                    "冒號(&C)：",
                    choices(&[
                        (s("fullwidth"), "全形"),
                        (s("halfwidth"), "半形"),
                        (s("keep"), "保持原樣"),
                    ]),
                ),
                field(
                    "metadata.normalize_title_case",
                    "[ti] 大小寫(&T)：",
                    choices(&[
                        (s("keep"), "保持原樣"),
                        (s("as_display"), "依顯示標題"),
                        (s("lower"), "小寫"),
                        (s("title"), "字首大寫"),
                    ]),
                ),
                field(
                    "metadata.artist_separators",
                    "拆開演唱者用的分隔符（一行一個）(&S)：",
                    Kind::List {
                        max_items: 16,
                        max_chars: 16,
                    },
                ),
                field(
                    "metadata.artist_join_separator",
                    "接起來用的分隔符(&J)：",
                    Kind::Str { max_chars: 16 },
                ),
            ],
        },
        // 歌詞探索、外掛：第二批（PV-361）
        Page {
            id: "discovery",
            title: to("歌詞探索"),
            items: vec![
                Item::DiscoveryOrder,
                Item::Table {
                    name: "discovery",
                    columns: vec![
                        to("順序"),
                        to("資料夾"),
                        crate::tc("LyricsSettings", "", "含子資料夾"),
                    ],
                },
                Item::Button {
                    label: lab("在桌面歌詞設定變更…(&Y)"),
                    command: "lyrics.settings.discovery",
                },
            ],
        },
        Page {
            id: "plugins",
            title: to("外掛"),
            items: [
                Item::Table {
                    name: "plugins",
                    columns: vec![to("名稱"), to("版本"), to("狀態")],
                },
                Item::Button {
                    label: lab("擴充外掛…(&X)"),
                    command: "tools.plugins",
                },
            ]
            .into_iter()
            .chain(plugin_items(&ctx.plugin_options))
            .collect(),
        },
        Page {
            id: "privacy",
            title: to("隱私"),
            items: vec![Item::Note(to(
                "{app} 沒有遙測功能，預設離線，不會上傳任何資料（此頁僅供說明，無法變更）。作業系統的檔案對話框會自行記住最近使用的位置。",
            ))],
        },
        Page {
            id: "lyrics",
            title: to("桌面歌詞"),
            items: vec![
                Item::Note(to(
                    "桌面歌詞的設定位於桌面歌詞的設定畫面（變更會即時套用至桌面歌詞與此處的即時預覽）。",
                )),
                Item::Button {
                    label: lab("開啟桌面歌詞設定…(&Y)"),
                    command: "lyrics.settings",
                },
            ],
        },
    ]
}

// ── 值的轉換（核心的設定值 ↔ JSON）

#[must_use]
pub fn to_json(v: &SV) -> J {
    match v {
        SV::Bool(b) => J::Bool(*b),
        SV::Int(i) => json!(i),
        SV::Float(f) => json!(f),
        SV::Str(s) => J::String(s.clone()),
        SV::List(l) => J::Array(l.iter().map(to_json).collect()),
        SV::Table(t) => J::Object(t.iter().map(|(k, x)| (k.clone(), to_json(x))).collect()),
        SV::Other => J::Null,
    }
}

#[must_use]
pub fn from_json(j: &J) -> Option<SV> {
    Some(match j {
        J::Bool(b) => SV::Bool(*b),
        J::Number(n) => {
            if let Some(i) = n.as_i64() {
                SV::Int(i)
            } else {
                SV::Float(n.as_f64()?)
            }
        }
        J::String(s) => SV::Str(s.clone()),
        J::Array(a) => SV::List(a.iter().map(from_json).collect::<Option<Vec<_>>>()?),
        J::Object(o) => SV::Table(
            o.iter()
                .map(|(k, x)| Some((k.clone(), from_json(x)?)))
                .collect::<Option<BTreeMap<_, _>>>()?,
        ),
        J::Null => return None,
    })
}

/// 數字比對：1 與 1.0 算同一個值（下拉的值是 JSON，設定檔讀進來可能是整數或小數）。
fn same(a: &J, b: &J) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) if a.is_number() && b.is_number() => (x - y).abs() < 1e-9,
        _ => a == b,
    }
}

/// 一列在畫面上的位置對到哪一項。
#[derive(Clone, Debug)]
enum RowRef {
    Field(String),
    Rule(String, &'static str),
    Button(&'static str),
    Goto(&'static str),
    Workdir,
    Table(&'static str),
    Internal(&'static str),
    /// 同一列的兩顆按鈕：（交給主視窗的指令, 對話框自己處理的動作）——音訊頁「重測…」「刪除」（Studio 總覽 #51）
    Pair(&'static str, &'static str),
    Other,
}

/// 畫面的一列（對應 `ui/options.slint` 的 `OptionField`）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub kind: i32,
    pub label: String,
    pub text: String,
    pub button: String,
    pub options: Vec<String>,
    pub index: i32,
    pub checked: bool,
    pub value: i32,
    pub minimum: i32,
    pub maximum: i32,
    pub step: i32,
    pub suffix: String,
    pub indent: bool,
    pub enabled: bool,
    pub scope: i32,
    pub scope_enabled: bool,
    /// 清單（kind 10）：欄名、每一列的格
    pub columns: Vec<String>,
    pub table: Vec<Vec<String>>,
}

/// 按了按鈕之後主視窗要做的事。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// 執行主視窗的指令（例：tools.shortcuts、file.workdir.change）
    Command(String),
    None,
}

/// 寫入的結果：要不要關、寫了什麼（主視窗照它做「馬上套用」與通知桌面歌詞）。
#[derive(Debug, Default)]
pub struct Written {
    /// 全域寫了的鍵（點分）
    pub global: Vec<String>,
    /// 本專案改了的鍵（點分）
    pub project: Vec<String>,
}

pub struct Options {
    pub pages: Vec<Page>,
    pub page: usize,
    /// 全域設定（讀檔的結果；沒有設定資料夾＝None）
    loaded: Option<Loaded>,
    defaults: BTreeMap<String, J>,
    /// 這份專案的覆寫（點分 → 值）
    project: BTreeMap<String, J>,
    /// 能被專案覆寫的鍵
    proj_keys: BTreeSet<String>,
    /// 能不能改範圍（有開著、沒唯讀的文件）
    pub proj_allowed: bool,
    /// 鍵 → 目前畫面上的值
    current: BTreeMap<String, J>,
    /// 鍵 → 打開（或上次套用）時顯示的值
    initial: BTreeMap<String, J>,
    /// 從本專案改回全域時顯示的全域值（和它比，Qt 版 `global_shown`）
    global_shown: BTreeMap<String, J>,
    /// 目前是本專案的鍵、打開時是本專案的鍵
    scope: BTreeSet<String>,
    initial_scope: BTreeSet<String>,
    ctx: Ctx,
    /// 這一頁畫面上每一列對到哪一項
    refs: Vec<RowRef>,
    pub message: String,
    /// 唯讀的原因（None＝能寫）
    pub readonly: bool,
    /// 設定檔壞了：可以「改用預設值並把壞檔改名保留」
    pub corrupt: bool,
    /// 各裝置的校正值（`audio.calibration`，整份寫回；Qt 版 `extra`）、改過沒、選到哪一列
    calibration: Vec<J>,
    calibration_changed: bool,
    calibration_sel: Option<usize>,
    /// 按過「還原」的鍵（存的時候從設定檔拿掉）
    reset_keys: BTreeSet<String>,
}

fn dotted_values(l: &settings::Layer) -> BTreeMap<String, J> {
    l.values
        .iter()
        .map(|(k, v)| (k.join("."), to_json(v)))
        .collect()
}

impl Options {
    /// `loaded`：全域設定（沒有設定資料夾＝None）；`project`：這份專案的那一層（沒有開著的文件＝None）；
    /// `proj_allowed`：有開著、沒唯讀的文件。
    #[must_use]
    pub fn new(
        ctx: Ctx,
        loaded: Option<Loaded>,
        project: Option<&settings::Layer>,
        proj_allowed: bool,
    ) -> Options {
        let mut defaults: BTreeMap<String, J> = settings::defaults::defaults()
            .into_iter()
            .map(|(t, k, v)| (format!("{t}.{k}"), to_json(&v)))
            .collect();
        // [preview] 是開放的表、沒有登錄預設：固定比例沒寫時是 100 %（studio_preview::SCALE_DEFAULT）
        defaults
            .entry("preview.font_scale".into())
            .or_insert(json!(crate::studio_preview::SCALE_DEFAULT));
        // 歌詞表的字型、基準字級：核心沒登錄預設（空＝系統預設）；沒設時顯示「系統預設」與 9 pt（＝100%，
        // studio_table::BASE_POINT；Qt 版顯示系統字型的字級、不寫進設定檔）
        defaults
            .entry("editor.table_font".into())
            .or_insert(json!(""));
        defaults
            .entry("editor.table_font_size".into())
            .or_insert(json!(crate::studio_table::BASE_POINT as i64));
        for f in &ctx.plugin_options {
            defaults.insert(f.key(), f.default_value());
        }
        let proj_keys = schema::KEYS
            .iter()
            .filter(|k| k.project)
            .map(|k| format!("{}.{}", k.table, k.name))
            .collect();
        let project = project.map(dotted_values).unwrap_or_default();
        let scope: BTreeSet<String> = project.keys().cloned().collect();
        let mut o = Options {
            pages: pages(&ctx),
            page: 0,
            loaded,
            defaults,
            project,
            proj_keys,
            proj_allowed,
            current: BTreeMap::new(),
            initial: BTreeMap::new(),
            global_shown: BTreeMap::new(),
            initial_scope: scope.clone(),
            scope,
            ctx,
            refs: Vec::new(),
            message: String::new(),
            readonly: false,
            corrupt: false,
            calibration: Vec::new(),
            calibration_changed: false,
            calibration_sel: None,
            reset_keys: BTreeSet::new(),
        };
        o.add_reminders();
        o.calibration = o
            .global_value("audio.calibration")
            .as_array()
            .map(|a| a.iter().filter(|e| e.is_object()).cloned().collect())
            .unwrap_or_default();
        for key in o.keys() {
            let v = o.normalize(&key, o.shown(&key));
            o.current.insert(key.to_string(), v);
        }
        // 打開時「畫面上顯示的值」（Qt 版拿元件的值當初始）：之後只寫和它不同的
        o.initial = o.current.clone();
        o.check_writable();
        if !o.project.is_empty() && o.message.is_empty() {
            o.message =
                to("此專案有 {0} 項僅用於本專案的設定（標示為「本專案」）；變更全域設定不影響這些項目。")
                    .replace("{0}", &o.project.len().to_string());
        }
        o
    }

    /// 提醒頁的欄位：停留字元補完、讀音自動推測＋設定檔裡有的其他提醒（Qt 版 `_custom_reminders`）。
    fn add_reminders(&mut self) {
        let mut names: BTreeSet<String> =
            BTreeSet::from(["stall_autofill".to_string(), "auto_reading".to_string()]);
        if let Some(l) = &self.loaded {
            for k in l.layer.values.keys() {
                if k.len() == 2 && k[0] == "reminders" {
                    names.insert(k[1].clone());
                }
            }
        }
        let s = |v: &str| J::String(v.to_string());
        let fields: Vec<Item> = names
            .into_iter()
            .map(|n| {
                let name = match n.as_str() {
                    "stall_autofill" => to("停留字元補完：沒有時間的停留字元"),
                    // 第一次進打點模式時的說明視窗（space-pullback §7.1）；勾過「不再提醒」才在設定檔裡
                    "stall_autofill_intro" => to("停留字元補完：第一次進入打點模式時的說明"),
                    // 讀音自動推測的提示列（design/auto-reading §2.4）
                    "auto_reading" => to("讀音自動推測：開檔時詢問是否推測"),
                    _ => n.clone(),
                };
                Item::Field {
                    key: format!("reminders.{n}"),
                    label: format!("{name}{}", to("：")),
                    kind: Kind::Enum(vec![(s("ask"), to("詢問")), (s("never"), to("不再顯示"))]),
                    note: None,
                }
            })
            .collect();
        if let Some(p) = self.pages.iter_mut().find(|p| p.id == "reminders") {
            let mut items = fields;
            items.append(&mut p.items);
            p.items = items;
        }
    }

    /// 清單的內容。
    fn table_rows(&self, name: &str) -> Vec<Vec<String>> {
        match name {
            "calibration" => self
                .calibration
                .iter()
                .map(|e| {
                    let ms = |k: &str| {
                        e.get(k).and_then(J::as_f64).map_or_else(
                            || "—".to_string(),
                            |v| {
                                to("{0} ms")
                                    .replace("{0}", &format!("{}", (v * 10.0).round() / 10.0))
                            },
                        )
                    };
                    let text = |k: &str| {
                        e.get(k)
                            .and_then(J::as_str)
                            .filter(|x| !x.is_empty())
                            .unwrap_or("—")
                            .to_string()
                    };
                    // 接著的裝置寫名稱，沒接的只有識別碼
                    let id = e.get("device").and_then(J::as_str).unwrap_or_default();
                    let name = self.ctx.devices.iter().find(|d| d.0 == id);
                    vec![
                        name.map_or(id, |d| d.1.as_str()).to_string(),
                        ms("offset_ms"),
                        ms("jitter_ms"),
                        text("keyboard"),
                        text("date"),
                    ]
                })
                .collect(),
            "discovery" => {
                let v = self.global_value("discovery.lyric_folders");
                let rows: Vec<Vec<String>> = v
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .enumerate()
                            .map(|(i, f)| {
                                let path = f
                                    .get("path")
                                    .and_then(J::as_str)
                                    .or_else(|| f.as_str())
                                    .unwrap_or_default();
                                let deep = f.get("recursive").and_then(J::as_bool) == Some(true);
                                vec![
                                    (i + 1).to_string(),
                                    path.to_string(),
                                    to(if deep { "是" } else { "否" }),
                                ]
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if rows.is_empty() {
                    vec![vec![
                        "—".into(),
                        to("（沒有設定歌詞資料夾）"),
                        String::new(),
                    ]]
                } else {
                    rows
                }
            }
            "plugins" => {
                if self.ctx.plugins.is_empty() {
                    vec![vec![to("（沒有外掛）"), String::new(), String::new()]]
                } else {
                    self.ctx
                        .plugins
                        .iter()
                        .map(|(n, v, s)| vec![n.clone(), v.clone(), s.clone()])
                        .collect()
                }
            }
            _ => Vec::new(),
        }
    }

    /// 清單選到第 k 列（只有校正值的清單能選）。
    pub fn row_selected(&mut self, idx: i32, k: i32) {
        if let Some(RowRef::Table("calibration")) = self.row_ref(idx) {
            self.calibration_sel = usize::try_from(k)
                .ok()
                .filter(|k| *k < self.calibration.len());
        }
    }

    fn keys(&self) -> Vec<String> {
        self.pages
            .iter()
            .flat_map(|p| p.items.iter())
            .filter_map(|it| match it {
                Item::Field { key, .. } => Some(key.clone()),
                _ => None,
            })
            .collect()
    }

    fn kind_of(&self, key: &str) -> Option<&Kind> {
        self.pages
            .iter()
            .flat_map(|p| p.items.iter())
            .find_map(|it| match it {
                Item::Field { key: k, kind, .. } if *k == key => Some(kind),
                _ => None,
            })
    }

    fn check_writable(&mut self) {
        match &self.loaded {
            None => {
                self.message = to("找不到程式設定資料夾：此處的變更不會儲存。");
                self.readonly = true;
            }
            Some(l) if l.state == FileState::Corrupt => {
                self.message = to("設定檔已毀損，無法解析；此處僅供檢視：{0}")
                    .replace("{0}", self.ctx.config_path.as_deref().unwrap_or(""));
                self.readonly = true;
                self.corrupt = true;
            }
            Some(l) if l.state == FileState::Newer => {
                self.message = to("此設定由較新版本的程式儲存，此處為唯讀。");
                self.readonly = true;
            }
            Some(_) => {}
        }
    }

    /// 全域的值（設定檔沒寫時用預設值）。
    fn global_value(&self, key: &str) -> J {
        let from_file = self.loaded.as_ref().and_then(|l| {
            let path = path_of(key);
            let path: Vec<&str> = path.iter().map(String::as_str).collect();
            l.layer.get(&path).map(to_json).or_else(|| {
                // 開放的表（[preview] 等）在設定層裡整張存在表名底下：往下找一層
                match (path.as_slice(), l.layer.get(&path[..1])) {
                    ([_, k], Some(settings::Value::Table(t))) => t.get(*k).map(to_json),
                    _ => None,
                }
            })
        });
        from_file
            .or_else(|| self.defaults.get(key).cloned())
            .unwrap_or(J::Null)
    }

    /// 一開始顯示的值：本專案的欄位是專案的值，其他是全域的值。
    fn shown(&self, key: &str) -> J {
        if self.scope.contains(key)
            && let Some(v) = self.project.get(key)
        {
            return v.clone();
        }
        self.global_value(key)
    }

    /// 畫面上實際會顯示的值（設定檔沒寫、認不得、超出範圍時照畫面的做法換成預設或第一項）。
    fn normalize(&self, key: &str, v: J) -> J {
        match self.kind_of(key) {
            Some(Kind::Enum(ch)) => {
                let cur = if v.is_null() {
                    J::String(NONE.into())
                } else {
                    v
                };
                ch.iter()
                    .find(|(x, _)| same(x, &cur))
                    .or_else(|| {
                        self.defaults
                            .get(key)
                            .and_then(|d| ch.iter().find(|(x, _)| same(x, d)))
                    })
                    .or_else(|| ch.first())
                    .map_or(J::Null, |(x, _)| x.clone())
            }
            Some(Kind::Bool) => J::Bool(v.as_bool().unwrap_or(false)),
            Some(Kind::Int { min, max, .. }) => {
                let d = self.defaults.get(key).and_then(J::as_i64).unwrap_or(*min);
                json!(
                    v.as_i64()
                        .filter(|n| (*min..=*max).contains(n))
                        .unwrap_or(d)
                )
            }
            Some(Kind::Str { .. }) => J::String(v.as_str().unwrap_or_default().to_string()),
            Some(Kind::List { .. }) => J::Array(
                v.as_array()
                    .map(|a| a.iter().filter(|x| x.is_string()).cloned().collect())
                    .unwrap_or_default(),
            ),
            Some(Kind::Rules(_)) => J::Object(rules_of(&v)),
            None => v,
        }
    }

    // ── 畫面

    /// 辨識資訊區塊是開是關的那一句（照畫面上現在的值；Qt 版 `_custom_info_state`）。
    fn info_state(&self) -> String {
        let key = "conventions.recognize_info";
        let v = self
            .current
            .get(key)
            .cloned()
            .unwrap_or_else(|| self.shown(key));
        to(if v == J::Bool(false) {
            "辨識資訊區塊：關（開關在「慣例」頁）"
        } else {
            "辨識資訊區塊：開（開關在「慣例」頁）"
        })
    }

    /// 歌詞探索目前的順序（關著的不列；Qt 版 `_custom_discovery`）。
    fn discovery_order(&self) -> String {
        let names = [
            ("workdir", "工作目錄"),
            ("sidecar", "音檔旁（同名）"),
            ("folder", "歌詞資料夾"),
            ("embedded", "內嵌歌詞"),
        ];
        let v = self.global_value("discovery.order");
        let keys: Vec<&str> = v.as_array().map_or_else(
            || names.iter().map(|n| n.0).collect(),
            |a| a.iter().filter_map(J::as_str).collect(),
        );
        let order: Vec<String> = keys
            .iter()
            .filter_map(|k| names.iter().find(|n| n.0 == *k))
            .map(|n| crate::tc("LyricsSettings", "", n.1))
            .collect();
        to("歌詞探索的順序：{0}").replace(
            "{0}",
            &if order.is_empty() {
                to("（全部關著）")
            } else {
                order.join(" → ")
            },
        )
    }

    /// 這一頁的列（畫面照它畫）。
    pub fn rows(&mut self) -> Vec<Row> {
        let mut rows = Vec::new();
        let mut refs = Vec::new();
        let page = self.pages[self.page].clone();
        for it in &page.items {
            match it {
                Item::Note(_) | Item::Hint(_) | Item::InfoState | Item::DiscoveryOrder => {
                    rows.push(Row {
                        kind: 3,
                        indent: matches!(it, Item::Hint(_)),
                        text: match it {
                            Item::Note(t) | Item::Hint(t) => t.clone(),
                            Item::InfoState => self.info_state(),
                            _ => self.discovery_order(),
                        },
                        enabled: true,
                        ..Row::default()
                    });
                    refs.push(RowRef::Other);
                }
                Item::Button { label, command } => {
                    rows.push(Row {
                        kind: 7,
                        text: label.clone(),
                        enabled: self.ctx.commands.iter().any(|c| c == command),
                        ..Row::default()
                    });
                    refs.push(RowRef::Button(command));
                }
                Item::Title(t) => {
                    rows.push(Row {
                        kind: 9,
                        text: t.clone(),
                        enabled: true,
                        ..Row::default()
                    });
                    refs.push(RowRef::Other);
                }
                Item::Pad => {
                    rows.push(Row {
                        kind: 8,
                        label: to("手把："),
                        text: self.ctx.pad.as_ref().map_or_else(
                            || to("未連接"),
                            |p| to("{0}（已連線）").replace("{0}", &p.0),
                        ),
                        button: lab("手把按鍵…(&Y)"),
                        enabled: self.ctx.commands.iter().any(|c| c == PAD_KEYS),
                        ..Row::default()
                    });
                    refs.push(RowRef::Button(PAD_KEYS));
                }
                Item::PadDelay => {
                    let delay = self.ctx.pad.as_ref().and_then(|p| p.1);
                    rows.push(Row {
                        kind: 8,
                        label: to("手把的延遲校正："),
                        text: delay.map_or_else(
                            || to("尚未校正"),
                            |ms| to("{0} ms").replace("{0}", &crate::calibration::signed(ms)),
                        ),
                        button: lab("校正…(&B)"),
                        enabled: self.ctx.pad.is_some()
                            && !self.readonly
                            && self.ctx.commands.iter().any(|c| c == PAD_CALIBRATE),
                        ..Row::default()
                    });
                    refs.push(RowRef::Button(PAD_CALIBRATE));
                }
                Item::Goto { label, page } => {
                    rows.push(Row {
                        kind: 7,
                        text: label.clone(),
                        enabled: true,
                        ..Row::default()
                    });
                    refs.push(RowRef::Goto(page));
                }
                Item::Workdir => {
                    rows.push(Row {
                        kind: 8,
                        label: to("工作目錄："),
                        text: self
                            .ctx
                            .workdir
                            .clone()
                            .unwrap_or_else(|| to("（尚未選取）")),
                        button: lab("變更…(&W)"),
                        enabled: self.ctx.commands.iter().any(|c| c == "file.workdir.change"),
                        ..Row::default()
                    });
                    refs.push(RowRef::Workdir);
                }
                Item::Profile => {
                    let v = self.global_value("conventions.profile");
                    rows.push(Row {
                        kind: 6,
                        label: to("目前的慣例 Profile："),
                        text: v
                            .as_str()
                            .filter(|x| !x.is_empty())
                            .unwrap_or("default")
                            .to_string(),
                        enabled: true,
                        ..Row::default()
                    });
                    refs.push(RowRef::Other);
                }
                Item::Device => {
                    rows.push(Row {
                        kind: 6,
                        label: to("輸出裝置："),
                        text: self
                            .ctx
                            .device
                            .clone()
                            .unwrap_or_else(|| to("系統預設（載入音訊後顯示實際的裝置）")),
                        enabled: true,
                        ..Row::default()
                    });
                    refs.push(RowRef::Other);
                }
                Item::Table { name, columns } => {
                    let sel = if *name == "calibration" {
                        self.calibration_sel
                            .and_then(|k| i32::try_from(k).ok())
                            .unwrap_or(-1)
                    } else {
                        -1
                    };
                    rows.push(Row {
                        kind: 10,
                        columns: columns.clone(),
                        table: self.table_rows(name),
                        index: sel,
                        enabled: *name == "calibration",
                        ..Row::default()
                    });
                    refs.push(RowRef::Table(name));
                }
                Item::Internal { label, action } => {
                    let on = match *action {
                        "calib_delete" => self.calibration_sel.is_some(),
                        _ => true,
                    };
                    let enabled = on && !self.readonly;
                    // 緊接在指令按鈕後面的「刪除」：和它排在同一列（Qt 版的按鈕列；Studio 總覽 #51）
                    let pair = *action == "calib_delete"
                        && rows
                            .last()
                            .is_some_and(|r: &Row| r.kind == 7 && r.button.is_empty())
                        && matches!(refs.last(), Some(RowRef::Button(_)));
                    if pair {
                        if let (Some(last), Some(RowRef::Button(cmd))) =
                            (rows.last_mut(), refs.last().cloned())
                        {
                            last.button = label.clone();
                            last.checked = enabled;
                            if let Some(r) = refs.last_mut() {
                                *r = RowRef::Pair(cmd, action);
                            }
                        }
                    } else {
                        rows.push(Row {
                            kind: 7,
                            text: label.clone(),
                            enabled,
                            ..Row::default()
                        });
                        refs.push(RowRef::Internal(action));
                    }
                }
                Item::Location => {
                    rows.push(Row {
                        kind: 6,
                        label: to("設定存放位置："),
                        text: self
                            .ctx
                            .config_path
                            .clone()
                            .unwrap_or_else(|| to("（沒有程式設定資料夾）")),
                        enabled: true,
                        ..Row::default()
                    });
                    refs.push(RowRef::Other);
                }
                Item::Field {
                    key,
                    label,
                    kind,
                    note,
                } => {
                    let v = self.current.get(key).cloned().unwrap_or(J::Null);
                    let (scope, scope_enabled) = if self.proj_keys.contains(key) {
                        (
                            if self.scope.contains(key) { 2 } else { 1 },
                            self.proj_allowed,
                        )
                    } else {
                        (0, false)
                    };
                    match kind {
                        Kind::Rules(rules) => {
                            rows.push(Row {
                                kind: 9,
                                text: label.clone(),
                                enabled: true,
                                scope,
                                scope_enabled,
                                ..Row::default()
                            });
                            refs.push(RowRef::Field(key.clone()));
                            for (rule, text) in rules {
                                rows.push(Row {
                                    kind: 1,
                                    label: text.clone(),
                                    checked: rule_value(&v, rule),
                                    indent: true,
                                    enabled: true,
                                    ..Row::default()
                                });
                                refs.push(RowRef::Rule(key.clone(), rule));
                            }
                        }
                        _ => {
                            rows.push(self.field_row(key, label, kind, &v, scope, scope_enabled));
                            refs.push(RowRef::Field(key.clone()));
                        }
                    }
                    if let Some(n) = note {
                        rows.push(Row {
                            kind: 3,
                            text: n.clone(),
                            // 欄位的說明一律從標籤欄之後開始（Qt 版 addRow("", 說明)，勾選框也是）
                            indent: true,
                            enabled: true,
                            ..Row::default()
                        });
                        refs.push(RowRef::Other);
                    }
                }
            }
        }
        self.refs = refs;
        rows
    }

    fn field_row(
        &self,
        key: &str,
        label: &str,
        kind: &Kind,
        v: &J,
        scope: i32,
        scope_enabled: bool,
    ) -> Row {
        let base = Row {
            label: label.to_string(),
            enabled: true,
            scope,
            scope_enabled,
            ..Row::default()
        };
        match kind {
            Kind::Enum(ch) => {
                let cur = if v.is_null() {
                    J::String(NONE.into())
                } else {
                    v.clone()
                };
                // 認不得的值顯示程式實際會用的預設值（Qt 版 `_set`）
                let index = ch
                    .iter()
                    .position(|(x, _)| same(x, &cur))
                    .or_else(|| {
                        self.defaults
                            .get(key)
                            .and_then(|d| ch.iter().position(|(x, _)| same(x, d)))
                    })
                    .unwrap_or(0);
                Row {
                    kind: 0,
                    options: ch.iter().map(|(_, t)| t.clone()).collect(),
                    index: i32::try_from(index).unwrap_or(0),
                    ..base
                }
            }
            Kind::Bool => Row {
                kind: 1,
                checked: v.as_bool().unwrap_or(false),
                ..base
            },
            Kind::Int {
                min,
                max,
                step,
                suffix,
            } => {
                let d = self.defaults.get(key).and_then(J::as_i64).unwrap_or(*min);
                let n = v
                    .as_i64()
                    .filter(|n| (*min..=*max).contains(n))
                    .unwrap_or(d);
                Row {
                    kind: 2,
                    value: i32::try_from(n).unwrap_or(0),
                    minimum: i32::try_from(*min).unwrap_or(0),
                    maximum: i32::try_from(*max).unwrap_or(i32::MAX),
                    step: i32::try_from(*step).unwrap_or(1),
                    suffix: suffix.clone(),
                    ..base
                }
            }
            Kind::Str { .. } => Row {
                kind: 4,
                text: v.as_str().unwrap_or_default().to_string(),
                ..base
            },
            Kind::List { .. } => Row {
                kind: 5,
                text: v
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(J::as_str)
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default(),
                ..base
            },
            Kind::Rules(_) => base,
        }
    }

    /// 換頁。
    pub fn set_page(&mut self, page: usize) {
        if page < self.pages.len() {
            self.page = page;
        }
    }

    /// 照代號換頁（「前往『慣例』頁」、開對話框時指定的頁）。
    pub fn show_page(&mut self, id: &str) {
        if let Some(i) = self.pages.iter().position(|p| p.id == id) {
            self.page = i;
        }
    }

    // ── 改動（畫面上第幾列）

    fn row_ref(&self, idx: i32) -> Option<RowRef> {
        usize::try_from(idx)
            .ok()
            .and_then(|i| self.refs.get(i).cloned())
    }

    pub fn enum_changed(&mut self, idx: i32, index: i32) {
        if let Some(RowRef::Field(key)) = self.row_ref(idx)
            && let Some(Kind::Enum(ch)) = self.kind_of(&key)
            && let Some((v, _)) = usize::try_from(index).ok().and_then(|i| ch.get(i))
        {
            let v = v.clone();
            self.current.insert(key.to_string(), v);
        }
    }

    pub fn bool_changed(&mut self, idx: i32, on: bool) {
        match self.row_ref(idx) {
            Some(RowRef::Field(key)) => {
                self.current.insert(key.to_string(), J::Bool(on));
            }
            Some(RowRef::Rule(key, rule)) => {
                let mut table = rules_of(self.current.get(&key).unwrap_or(&J::Null));
                table.insert(rule.to_string(), J::Bool(on));
                self.current.insert(key.to_string(), J::Object(table));
            }
            _ => {}
        }
    }

    pub fn int_changed(&mut self, idx: i32, v: i32) {
        if let Some(RowRef::Field(key)) = self.row_ref(idx)
            && let Some(Kind::Int { min, max, .. }) = self.kind_of(&key)
        {
            let v = i64::from(v).clamp(*min, *max);
            self.current.insert(key.to_string(), json!(v));
        }
    }

    pub fn text_changed(&mut self, idx: i32, text: &str) {
        let Some(RowRef::Field(key)) = self.row_ref(idx) else {
            return;
        };
        let v = match self.kind_of(&key) {
            Some(Kind::Str { max_chars }) => J::String(text.chars().take(*max_chars).collect()),
            Some(Kind::List {
                max_items,
                max_chars,
            }) => J::Array(
                text.lines()
                    .map(str::trim)
                    .filter(|x| !x.is_empty())
                    .take(*max_items)
                    .map(|x| J::String(x.chars().take(*max_chars).collect()))
                    .collect(),
            ),
            _ => return,
        };
        self.current.insert(key.to_string(), v);
    }

    /// 「全域／本專案」切換：本專案時保留目前畫面上的值；改回全域時顯示全域的值。
    pub fn scope_toggled(&mut self, idx: i32) {
        let Some(RowRef::Field(key)) = self.row_ref(idx) else {
            return;
        };
        if !self.proj_allowed || !self.proj_keys.contains(&key) {
            return;
        }
        if self.scope.contains(&key) {
            self.scope.remove(&key);
            let g = self.normalize(&key, self.global_value(&key));
            self.current.insert(key.to_string(), g.clone());
            self.global_shown.insert(key.to_string(), g);
        } else {
            self.scope.insert(key.to_string());
        }
    }

    /// 按鈕：「前往」直接換頁，其他交給主視窗。
    pub fn button_clicked(&mut self, idx: i32) -> Action {
        match self.row_ref(idx) {
            Some(RowRef::Button(cmd) | RowRef::Pair(cmd, _)) => Action::Command(cmd.to_string()),
            Some(RowRef::Workdir) => Action::Command("file.workdir.change".into()),
            Some(RowRef::Goto(page)) => {
                self.show_page(page);
                Action::None
            }
            Some(RowRef::Internal(action)) => self.internal(action),
            _ => Action::None,
        }
    }

    /// 清單的一列（各欄用 Tab 隔開；右鍵的「複製」）。
    pub fn list_row_text(&mut self, field: i32, row: i32) -> Option<String> {
        let rows = self.rows();
        let f = rows.get(usize::try_from(field).ok()?)?;
        Some(f.table.get(usize::try_from(row).ok()?)?.join("\t"))
    }

    /// 校正紀錄下面那一列按鈕（重測…、刪除）的欄位編號。
    fn measure_row(&mut self) -> Option<i32> {
        self.rows()
            .iter()
            .position(|r| r.kind == 7 && !r.button.is_empty())
            .and_then(|i| i32::try_from(i).ok())
    }

    /// 同一列第二顆按鈕（[`RowRef::Pair`] 的動作）。
    pub fn button2_clicked(&mut self, idx: i32) -> Action {
        match self.row_ref(idx) {
            Some(RowRef::Pair(_, action)) => self.internal(action),
            _ => Action::None,
        }
    }

    /// 對話框自己處理的按鈕。
    fn internal(&mut self, action: &str) -> Action {
        match action {
            "reset_reminders" => {
                // 全部重設為「詢問」（Qt 版 `reset_reminders`：只改畫面，確定才寫）
                for key in self.keys() {
                    if key.starts_with("reminders.") {
                        self.current.insert(key, J::String("ask".into()));
                    }
                }
            }
            "calib_delete" => {
                if let Some(k) = self.calibration_sel.take()
                    && k < self.calibration.len()
                {
                    self.calibration.remove(k);
                    self.calibration_changed = true;
                }
            }
            _ => {}
        }
        Action::None
    }

    // ── 寫入

    /// 全域這邊動過的欄位：點分 → 新值（None＝拿掉）。和打開時顯示的比（Qt 版 `changes`）。
    #[must_use]
    pub fn changes(&self) -> BTreeMap<String, Option<J>> {
        let mut out = BTreeMap::new();
        for key in self.keys() {
            if self.scope.contains(&key) {
                continue;
            }
            let new = self.current.get(&key).cloned().unwrap_or(J::Null);
            // 按過「還原」、現在等於出廠值：從設定檔拿掉那個鍵（不寫出廠值進去）
            if self.reset_keys.contains(&key)
                && same(&new, self.defaults.get(&key).unwrap_or(&J::Null))
            {
                out.insert(key.to_string(), None);
                continue;
            }
            let was = self
                .global_shown
                .get(&key)
                .or_else(|| self.initial.get(&key));
            if was.is_none_or(|w| !same(w, &new)) {
                out.insert(key.to_string(), none_or(new));
            }
        }
        if self.calibration_changed {
            out.insert(
                "audio.calibration".into(),
                Some(J::Array(self.calibration.clone())),
            );
        }
        out
    }

    /// 這份專案的覆寫要改的：點分 → 值（只用在本專案）或 None（改回跟隨全域）。
    #[must_use]
    pub fn project_changes(&self) -> BTreeMap<String, Option<J>> {
        let mut out = BTreeMap::new();
        for key in self.keys() {
            let (now, was) = (self.scope.contains(&key), self.initial_scope.contains(&key));
            if now {
                let new = self.current.get(&key).cloned().unwrap_or(J::Null);
                if !was || self.initial.get(&key).is_none_or(|w| !same(w, &new)) {
                    out.insert(key.to_string(), none_or(new));
                }
            } else if was {
                out.insert(key.to_string(), None);
            }
        }
        out
    }

    /// 全域的改動 → 核心的 `Change`。
    #[must_use]
    pub fn global_change_list(&self) -> Vec<Change> {
        self.changes()
            .into_iter()
            .map(|(k, v)| Change {
                path: path_of(&k),
                value: v.as_ref().and_then(from_json),
            })
            .collect()
    }

    /// 專案的改動 → `Session::set_project_settings` 的參數。
    #[must_use]
    pub fn project_change_list(&self) -> Vec<(String, String, Option<J>)> {
        self.project_changes()
            .into_iter()
            .filter_map(|(k, v)| {
                let (t, n) = k.split_once('.')?;
                Some((t.to_string(), n.to_string(), v))
            })
            .collect()
    }

    /// 寫全域設定（經核心的設定模組）；寫好了之後的比較以新的值為準。失敗時 `message` 寫原因、回 Err。
    ///
    /// # Errors
    /// 設定檔寫不進去、壞了、較新版本存的、值不合（核心的 `SaveError`）。
    pub fn write_global(&mut self, dir: &ConfigDir) -> Result<Vec<String>, String> {
        let list = self.global_change_list();
        if list.is_empty() {
            return Ok(Vec::new());
        }
        if let Err(e) = store::save(dir, &list) {
            let code = e.diagnostic().code;
            self.message = to("設定未能儲存（{0}）。").replace("{0}", &code);
            return Err(code);
        }
        let keys = list.iter().map(|c| c.path.join(".")).collect();
        self.loaded = Some(store::load(dir));
        Ok(keys)
    }

    /// 本專案寫好了（主視窗呼叫 `set_project_settings` 之後）：記下新的那一層。
    pub fn project_written(&mut self, layer: &settings::Layer) {
        self.project = dotted_values(layer);
    }

    /// 寫完：之後的比較以新的值為準（Qt 版 `_remember_initial`），寫「已套用。」。
    /// 這一頁要改回出廠值的鍵：全域的（不是只用在本專案）、目前和出廠值不同的（Qt 版 `_resettable`）。
    #[must_use]
    pub fn resettable(&self, page: usize) -> Vec<String> {
        let Some(p) = self.pages.get(page) else {
            return Vec::new();
        };
        p.items
            .iter()
            .filter_map(|it| match it {
                Item::Field { key, .. } => Some(key.clone()),
                _ => None,
            })
            .filter(|k| !self.scope.contains(k))
            .filter(|k| {
                let cur = self.current.get(k).cloned().unwrap_or(J::Null);
                !same(&cur, self.defaults.get(k).unwrap_or(&J::Null))
            })
            .collect()
    }

    /// 改回出廠值：只改畫面，按「確定」或「套用」才存（存的時候把這些鍵從設定檔拿掉）。
    pub fn reset(&mut self, keys: &[String]) {
        for k in keys {
            match self.defaults.get(k) {
                Some(v) => {
                    self.current.insert(k.clone(), v.clone());
                }
                None => {
                    self.current.remove(k);
                }
            }
            self.reset_keys.insert(k.clone());
        }
    }

    pub fn remember_initial(&mut self) {
        self.reset_keys.clear();
        self.initial = self.current.clone();
        self.initial_scope = self.scope.clone();
        self.global_shown.clear();
        self.calibration_changed = false;
        self.message = to("已套用。");
    }

    /// 寫不進專案（核心擋下）：就地寫原因。
    pub fn project_failed(&mut self, code: &str) {
        self.message = to("無法變更本專案的設定（{0}）。").replace("{0}", code);
    }
}

fn none_or(v: J) -> Option<J> {
    match &v {
        J::String(s) if s == NONE => None,
        J::Null => None,
        _ => Some(v),
    }
}

fn rules_of(v: &J) -> serde_json::Map<String, J> {
    let mut m: serde_json::Map<String, J> = SEGMENT_RULE_DEFAULTS
        .iter()
        .map(|(r, d)| ((*r).to_string(), J::Bool(*d)))
        .collect();
    if let Some(o) = v.as_object() {
        for (k, x) in o {
            m.insert(k.clone(), x.clone());
        }
    }
    m
}

fn rule_value(v: &J, rule: &str) -> bool {
    rules_of(v).get(rule).and_then(J::as_bool).unwrap_or(false)
}

/// 對話框的字（按鈕、範圍）。
#[must_use]
pub fn texts() -> [String; 7] {
    [
        to("選項"),
        to("確定"),
        to("取消"),
        lab("套用(&A)"),
        lab("改用預設值，並將毀損的檔案重新命名保留(&B)"),
        to("全域"),
        to("本專案"),
    ]
}

// ── 視窗（Slint）

/// 開對話框要主視窗給的東西。
pub struct Host {
    /// 程式設定資料夾（沒有＝整個唯讀）
    pub config: Option<std::rc::Rc<ConfigDir>>,
    pub ctx: Ctx,
    /// 這份專案的那一層（沒有開著的文件＝None）
    pub project: Option<settings::Layer>,
    /// 有開著、沒唯讀的文件（「本專案」能不能用）
    pub proj_allowed: bool,
    /// 執行主視窗的指令（打點鍵…、工作目錄的變更…）
    pub command: std::rc::Rc<dyn Fn(&str)>,
    /// 改這份專案的覆寫（`Session::set_project_settings`；一步復原、算未存變更）：回新的那一層，或擋下的代碼
    #[allow(clippy::type_complexity)]
    pub set_project:
        std::rc::Rc<dyn Fn(&[(String, String, Option<J>)]) -> Result<settings::Layer, String>>,
    /// 寫好了之後（馬上套用、通知桌面歌詞、介面語言改了要問重新啟動）
    pub written: std::rc::Rc<dyn Fn(&Written)>,
    /// 主視窗的狀態列
    pub status: std::rc::Rc<dyn Fn(&str)>,
    /// 目前的工作目錄（按「變更…」之後重讀）
    pub workdir: std::rc::Rc<dyn Fn() -> Option<String>>,
    /// 遊戲手把（「打點」頁開著時看有沒有接上）；畫圖用的樣本沒有
    pub quick: Option<std::rc::Rc<crate::studio_quick::Quick>>,
}

/// 開著的選項對話框（主視窗留著它，測試指令照它做）。
pub struct Dialog {
    pub dlg: crate::StudioOptionsDialog,
    pub state: std::rc::Rc<std::cell::RefCell<Options>>,
    host: std::rc::Rc<Host>,
    /// 看著手把（「打點」頁開著時）
    watch: std::cell::RefCell<Option<crate::studio_quick::Watch>>,
}

fn field_of(r: &Row, idx: usize) -> crate::OptionField {
    use slint::{ModelRc, SharedString, VecModel};
    crate::OptionField {
        idx: i32::try_from(idx).unwrap_or(-1),
        kind: r.kind,
        // 助記符留著：勾選框（kind 1）的 label、按鈕（kind 7 的 text、kind 7／8 的 button），以及能拿焦點的欄位
        // （選項 0、整數 2、文字 4、多行 5）前面的標籤（KBuddy，Alt＋字母把焦點移到欄位；PV-502）；其餘是標籤或說明，拿掉
        label: if matches!(r.kind, 0 | 1 | 2 | 4 | 5) {
            r.label.clone().into()
        } else {
            plain(r.label.clone()).into()
        },
        text: if r.kind == 7 {
            r.text.clone().into()
        } else {
            plain(r.text.clone()).into()
        },
        button: if matches!(r.kind, 7 | 8) {
            r.button.clone().into()
        } else {
            plain(r.button.clone()).into()
        },
        options: ModelRc::new(VecModel::from(
            r.options
                .iter()
                .map(|x| SharedString::from(x.as_str()))
                .collect::<Vec<_>>(),
        )),
        index: r.index,
        checked: r.checked,
        value: r.value,
        minimum: r.minimum,
        maximum: r.maximum,
        step: r.step,
        suffix: r.suffix.clone().into(),
        indent: r.indent,
        enabled: r.enabled,
        scope: r.scope,
        scope_enabled: r.scope_enabled,
        columns: ModelRc::new(VecModel::from(
            r.columns
                .iter()
                .map(|x| SharedString::from(x.as_str()))
                .collect::<Vec<_>>(),
        )),
        table: ModelRc::new(VecModel::from(
            r.table
                .iter()
                .map(|row| crate::OptionCells {
                    cells: ModelRc::new(VecModel::from(
                        row.iter()
                            .map(|x| SharedString::from(x.as_str()))
                            .collect::<Vec<_>>(),
                    )),
                })
                .collect::<Vec<_>>(),
        )),
    }
}

impl Options {
    /// 藍圖（只給出圖用）：「外觀」頁照 Qt 版 `pages` 補上即時預覽與時間軸的七項
    /// （預覽的位置、外觀、從桌面歌詞複製外觀、大小、固定比例、時間軸的滾輪、時間軸跟隨播放頭，加最後一句說明；
    /// studio-ergonomics §1、§2、§5 E-2～E-4）。只在出圖時套用；正式的頁在 [`pages`]。
    pub fn blueprint_appearance(&mut self) {
        // 出圖用的樣本沒有主視窗的指令表：這顆按鈕在 Studio 裡是可以按的（已實作），畫成可以按的樣子
        if !self
            .ctx
            .commands
            .iter()
            .any(|c| c == "view.preview.look.copy")
        {
            self.ctx.commands.push("view.preview.look.copy".into());
        }
    }
}

impl Options {
    /// 藍圖（讀音自動推測，docs/design/auto-reading.md §5 第 5 條）：「編輯」頁最後多「讀音自動推測」一組——
    /// 辭典（唯讀，auto-reading §2.6）與「我的讀音表」。只給出圖用。
    pub fn blueprint_reading(&mut self) {
        let Some(page) = self.pages.iter_mut().find(|p| p.id == "editor") else {
            return;
        };
        // 正式頁已經有這一組（reading_items）：換成藍圖的樣本筆數
        let title = reading_title();
        if let Some(k) = page
            .items
            .iter()
            .position(|it| matches!(it, Item::Note(n) if *n == title))
        {
            page.items.truncate(k);
        }
        page.items.extend(reading_items(Some((128, false))));
        if !self.ctx.commands.iter().any(|c| c == "lyric.reading.table") {
            self.ctx.commands.push("lyric.reading.table".into());
        }
    }
}

impl Dialog {
    /// 交給主視窗的指令；回來時工作目錄可能換了，重讀再重畫。
    fn command(&self, id: &str) {
        (self.host.command)(id);
        if id == "file.workdir.change" {
            let now = (self.host.workdir)();
            self.state.borrow_mut().ctx.workdir = now;
            self.refresh();
        }
    }

    /// 按「重測…」量完、存好了：清單換上剛量的那一筆。其他裝置照畫面上的（刪掉、還沒按「確定」的不會跑回來）；
    /// 不換的話，刪過別的再按「確定」會把剛量的蓋掉。
    pub fn calibrated(&self, device: &str) {
        let Some(cd) = self.host.config.as_deref() else {
            return;
        };
        let is_it = |e: &J| e.get("device").and_then(J::as_str) == Some(device);
        let entry = store::load(cd)
            .layer
            .get(&["audio", "calibration"])
            .map(to_json)
            .and_then(|v| v.as_array()?.iter().find(|e| is_it(e)).cloned());
        if let Some(e) = entry {
            let mut st = self.state.borrow_mut();
            st.calibration.retain(|x| !is_it(x));
            st.calibration.push(e);
            st.calibration_sel = None;
        }
        self.refresh();
    }

    /// 藍圖：「外觀」頁補上預覽與時間軸的欄位（見 [`Options::blueprint_appearance`]）。
    pub fn blueprint_appearance(&self) {
        self.state.borrow_mut().blueprint_appearance();
        self.refresh();
    }

    /// 藍圖：「編輯」頁的讀音自動推測（見 [`Options::blueprint_reading`]）；切到「編輯」頁。
    pub fn blueprint_reading(&self) {
        {
            let mut st = self.state.borrow_mut();
            st.blueprint_reading();
            if let Some(i) = st.pages.iter().position(|p| p.id == "editor") {
                st.page = i;
            }
        }
        self.refresh();
    }

    /// 就地重畫（列數沒變時只更新各列的內容，欄位不重建、焦點不跑掉）；列數變了照 [`Self::refresh`]。
    pub fn refresh_in_place(&self) {
        use slint::Model;
        let fields: Vec<_> = {
            let mut st = self.state.borrow_mut();
            let rows = st.rows();
            rows.iter()
                .enumerate()
                .map(|(i, r)| field_of(r, i))
                .collect()
        };
        let cur = self.dlg.get_rows();
        match cur
            .as_any()
            .downcast_ref::<slint::VecModel<crate::OptionField>>()
        {
            Some(m) if m.row_count() == fields.len() => {
                for (k, f) in fields.into_iter().enumerate() {
                    m.set_row_data(k, f);
                }
            }
            _ => self.refresh(),
        }
    }

    /// 接著的手把寫到「打點」頁上。
    fn read_pad(&self) {
        let Some(q) = &self.host.quick else { return };
        let pad = q
            .connected()
            .map(|(id, name)| (crate::studio_quick::pad_name(&name), q.delay_of(&id)));
        self.state.borrow_mut().ctx.pad = pad;
    }

    /// 「打點」頁開著時才看手把有沒有接上（離開那一頁、收起對話框就不讀了）。
    fn watch_pad(self: &std::rc::Rc<Self>) {
        let on = {
            let st = self.state.borrow();
            st.pages.get(st.page).is_some_and(|p| p.id == "tap")
        } && crate::window_stack::is_visible(&self.dlg);
        if on == self.watch.borrow().is_some() {
            return;
        }
        let new = self.host.quick.as_ref().filter(|_| on).map(|q| {
            let me = std::rc::Rc::downgrade(self);
            q.watch(std::rc::Rc::new(move || {
                if let Some(d) = me.upgrade() {
                    d.read_pad();
                    d.refresh_in_place();
                }
            }))
        });
        // 舊的放掉時會回來問要不要讀：先拿出來再放
        let old = self.watch.replace(new);
        drop(old);
        if on {
            self.read_pad();
            self.refresh_in_place();
        }
    }

    /// 收起來。
    fn close(&self) {
        let old = self.watch.replace(None);
        drop(old);
        let _ = crate::window_stack::hide(&self.dlg);
    }

    /// 照目前的狀態重畫（換頁、範圍切換、前往、寫完）。
    pub fn refresh(&self) {
        use slint::{ModelRc, VecModel};
        let mut st = self.state.borrow_mut();
        let rows = st.rows();
        let fields: Vec<_> = rows
            .iter()
            .enumerate()
            .map(|(i, r)| field_of(r, i))
            .collect();
        // 有表格（kind 10）的頁：表格吃掉剩下的高度（options.slint 的 fill）
        self.dlg.set_fill(fields.iter().any(|f| f.kind == 10));
        self.dlg.set_rows(ModelRc::new(VecModel::from(fields)));
        self.dlg.set_page(i32::try_from(st.page).unwrap_or(0));
        self.dlg.set_message(st.message.clone().into());
        self.dlg.set_readonly(st.readonly);
        self.dlg.set_show_reset(st.corrupt);
    }

    /// 確定與套用：先寫全域、再寫本專案。回 true＝都寫好了（或沒有要寫的）。
    pub fn apply(&self) -> bool {
        let host = self.host.clone();
        let mut written = Written::default();
        {
            let mut st = self.state.borrow_mut();
            if st.readonly {
                return false;
            }
            if !st.changes().is_empty() {
                let Some(dir) = host.config.as_deref() else {
                    return false;
                };
                match st.write_global(dir) {
                    Ok(keys) => written.global = keys,
                    Err(_) => {
                        drop(st);
                        self.refresh();
                        return false;
                    }
                }
            }
            let pch = st.project_change_list();
            if !pch.is_empty() {
                match (host.set_project)(&pch) {
                    Ok(layer) => {
                        written.project = pch.iter().map(|(t, n, _)| format!("{t}.{n}")).collect();
                        st.project_written(&layer);
                    }
                    Err(code) if code == "unchanged" => {}
                    Err(code) => {
                        st.project_failed(&code);
                        drop(st);
                        self.refresh();
                        return false;
                    }
                }
            }
            if written.global.is_empty() && written.project.is_empty() {
                return true;
            }
            st.remember_initial();
        }
        (host.written)(&written);
        self.refresh();
        true
    }

    /// 測試指令（`studio --command`，和按畫面同一條路）：
    /// `options.page:<頁代號>`、`options.value:<鍵>=<值>`（選項給第幾項、勾選給 true／false、整數、文字；
    /// 規則寫 `editor.segment_rules.<規則>`）、`options.scope:<鍵>`、`options.button:<指令或頁代號或 workdir>`、
    /// `options.ok`、`options.cancel`、`options.apply`、`options.dump`（印出這一頁）。回 false＝看不懂或找不到。
    pub fn test_command(&self, cmd: &str) -> bool {
        let rest = cmd.strip_prefix("options.").unwrap_or(cmd);
        if let Some(page) = rest.strip_prefix("page:") {
            let i = self.state.borrow().pages.iter().position(|p| p.id == page);
            if let Some(i) = i.and_then(|i| i32::try_from(i).ok()) {
                self.dlg.invoke_page_changed(i);
            }
        } else if let Some(kv) = rest.strip_prefix("value:") {
            let Some((key, v)) = kv.split_once('=') else {
                return false;
            };
            let Some((i, kind)) = self.find(key) else {
                println!("測試：選項找不到 {key}");
                return false;
            };
            match kind {
                0 => self.dlg.invoke_enum_changed(i, v.parse().unwrap_or(0)),
                1 => self.dlg.invoke_bool_changed(i, v == "true"),
                2 => self.dlg.invoke_int_changed(i, v.parse().unwrap_or(0)),
                _ => self
                    .dlg
                    .invoke_text_changed(i, v.replace("\\n", "\n").into()),
            }
        } else if let Some(kv) = rest.strip_prefix("select:") {
            let Some((key, k)) = kv.split_once('=') else {
                return false;
            };
            let Some((i, _)) = self.find(key) else {
                return false;
            };
            self.dlg.invoke_row_selected(i, k.parse().unwrap_or(-1));
        } else if let Some(key) = rest.strip_prefix("scope:") {
            let Some((i, _)) = self.find(key) else {
                return false;
            };
            self.dlg.invoke_scope_toggled(i);
        } else if let Some(key) = rest.strip_prefix("button:") {
            let Some((i, _)) = self.find(key) else {
                return false;
            };
            // 同一列兩顆按鈕（RowRef::Pair）：要的是第二顆就按第二顆（例：音訊頁的「刪除」在「重測…」旁邊）
            let second = matches!(
                self.state.borrow().row_ref(i),
                Some(RowRef::Pair(_, b)) if b == key
            );
            if second {
                self.dlg.invoke_button2_clicked(i);
            } else {
                self.dlg.invoke_button_clicked(i);
            }
        } else {
            match rest {
                "ok" => self.dlg.invoke_ok(),
                "cancel" => self.dlg.invoke_cancel(),
                "apply" => self.dlg.invoke_apply(),
                "dump" => self.dump(),
                _ => return false,
            }
        }
        true
    }

    fn dump(&self) {
        let mut st = self.state.borrow_mut();
        let id = st.pages[st.page].id;
        for r in st.rows() {
            let choice = r
                .options
                .get(usize::try_from(r.index).unwrap_or(0))
                .map_or("", String::as_str);
            let check = match (r.kind, r.checked) {
                (1, true) => "☑",
                (1, false) => "☐",
                _ => "",
            };
            println!(
                "測試：選項 {id}｜{}｜{}｜{}｜{choice}｜{check}｜{}｜範圍 {}",
                r.kind, r.label, r.text, r.value, r.scope
            );
        }
        println!("測試：選項訊息「{}」", st.message);
    }

    /// 這一頁裡某個鍵（或規則 `editor.segment_rules.<規則>`、按鈕的指令、前往的頁）是第幾列、哪一種。
    fn find(&self, key: &str) -> Option<(i32, i32)> {
        let mut st = self.state.borrow_mut();
        let rows = st.rows();
        let i = st.refs.iter().position(|r| match r {
            RowRef::Field(k) => *k == key,
            RowRef::Rule(k, rule) => {
                key.strip_prefix(k).and_then(|x| x.strip_prefix('.')) == Some(*rule)
            }
            RowRef::Button(c) => *c == key,
            RowRef::Goto(p) => *p == key,
            RowRef::Workdir => key == "workdir",
            RowRef::Table(n) | RowRef::Internal(n) => *n == key,
            RowRef::Pair(c, a) => *c == key || *a == key,
            RowRef::Other => false,
        })?;
        Some((i32::try_from(i).ok()?, rows[i].kind))
    }
}

thread_local! {
    /// 還原前的確認框（開著時留著；下次問時換掉）
    static ASK: std::cell::RefCell<Option<crate::StudioTrackDeleteDialog>> = const { std::cell::RefCell::new(None) };
}

/// 還原前先問（Rust 版已有的確認框；預設按鈕是取消）。按「還原」才做 `go`。
fn confirm_reset(title: &str, text: &str, go: impl Fn() + 'static) {
    use slint::ComponentHandle;
    let Ok(q) = crate::StudioTrackDeleteDialog::new() else {
        return;
    };
    q.set_text(crate::TrackDeleteText {
        title: title.into(),
        cancel: to("取消").into(),
    });
    q.set_message(text.into());
    q.set_ok(crate::studio_transform::plain(to("還原(&R)")).into());
    let qw = q.as_weak();
    q.on_remove(move || {
        if let Some(q) = qw.upgrade() {
            let _ = crate::window_stack::hide(&q);
        }
        go();
    });
    let qw = q.as_weak();
    q.on_cancel(move || {
        if let Some(q) = qw.upgrade() {
            let _ = crate::window_stack::hide(&q);
        }
    });
    let _ = crate::window_stack::show(&q);
    crate::raise(q.window());
    ASK.with(|a| *a.borrow_mut() = Some(q));
}

/// 開選項（`page`：一開始顯示哪一頁，例：「切分規則設定…」開 editor、「補完設定…」開 timing）：建好、顯示、拉到最前。
#[must_use]
pub fn open(host: Host, page: Option<&str>) -> Option<std::rc::Rc<Dialog>> {
    use slint::ComponentHandle;
    let loaded = host.config.as_deref().map(store::load);
    let d = build(host, loaded, page)?;
    let me = std::rc::Rc::downgrade(&d);
    crate::window_stack::on_close(&d.dlg, move || {
        if let Some(d) = me.upgrade() {
            d.close();
        }
        slint::CloseRequestResponse::HideWindow
    });
    let _ = crate::window_stack::show(&d.dlg);
    crate::raise(d.dlg.window());
    d.watch_pad();
    {
        let st = d.state.borrow();
        println!("選項：開（{}）", st.pages[st.page].id);
    }
    Some(d)
}

/// 畫圖用的樣本（`cargo xtask ui-shots`）：空的設定（全部是預設值、能寫）、沒有開著的文件；不顯示。
#[must_use]
pub fn sample(page: &str) -> Option<std::rc::Rc<Dialog>> {
    let host = Host {
        config: None,
        ctx: Ctx {
            workdir: Some("D:\\Lyrics".into()),
            config_path: Some("%LOCALAPPDATA%\\Karastella".into()),
            // 「打點」頁：接著一支校正過的手把
            pad: Some(("Xbox Wireless Controller".into(), Some(-18.0))),
            commands: vec![
                "tools.shortcuts".into(),
                PAD_KEYS.into(),
                PAD_CALIBRATE.into(),
            ],
            ..Ctx::default()
        },
        project: None,
        proj_allowed: false,
        command: std::rc::Rc::new(|_c: &str| {}),
        set_project: std::rc::Rc::new(|_c: &[(String, String, Option<J>)]| {
            Err("sample".to_string())
        }),
        written: std::rc::Rc::new(|_w: &Written| {}),
        status: std::rc::Rc::new(|_m: &str| {}),
        workdir: std::rc::Rc::new(|| None),
        quick: None,
    };
    build(host, Some(settings::parse_global(b"")), Some(page))
}

/// 建對話框、接好回呼（不顯示）。`loaded`：全域設定（None＝沒有設定資料夾，整個唯讀）。
#[allow(clippy::too_many_lines)]
fn build(host: Host, loaded: Option<Loaded>, page: Option<&str>) -> Option<std::rc::Rc<Dialog>> {
    use slint::{ModelRc, StandardListViewItem, VecModel};
    use std::cell::RefCell;
    use std::rc::Rc;
    let dlg = crate::StudioOptionsDialog::new().ok()?;
    let mut st = Options::new(
        host.ctx.clone(),
        loaded,
        host.project.as_ref(),
        host.proj_allowed,
    );
    if let Some(p) = page {
        st.show_page(p);
    }
    let [title, ok, cancel, apply, reset, global, project] = texts();
    dlg.set_text(crate::OptionsText {
        title: title.into(),
        ok: ok.into(),
        cancel: cancel.into(),
        apply: apply.into(),
        reset_corrupt: reset.into(),
        global: global.into(),
        project: project.into(),
    });
    dlg.set_pages(ModelRc::new(VecModel::from(
        st.pages
            .iter()
            .map(|p| StandardListViewItem::from(p.title.as_str()))
            .collect::<Vec<_>>(),
    )));
    let d = Rc::new(Dialog {
        dlg,
        state: Rc::new(RefCell::new(st)),
        host: Rc::new(host),
        watch: RefCell::new(None),
    });
    d.refresh();
    let weak = Rc::downgrade(&d);
    // 兩顆還原的確認框之後才回來（拿另一份弱參照）
    let weak_reset = weak.clone();
    let with = move |f: &dyn Fn(&Rc<Dialog>)| {
        if let Some(d) = weak.upgrade() {
            f(&d);
        }
    };
    {
        let w = with.clone();
        d.dlg.on_page_changed(move |i| {
            w(&|d| {
                d.state
                    .borrow_mut()
                    .set_page(usize::try_from(i).unwrap_or(0));
                d.refresh();
                d.watch_pad();
            });
        });
    }
    {
        let w = with.clone();
        d.dlg
            .on_enum_changed(move |i, v| w(&|d| d.state.borrow_mut().enum_changed(i, v)));
    }
    {
        let w = with.clone();
        d.dlg
            .on_bool_changed(move |i, v| w(&|d| d.state.borrow_mut().bool_changed(i, v)));
    }
    {
        let w = with.clone();
        d.dlg.on_int_changed(move |i, v| {
            w(&|d| {
                d.state.borrow_mut().int_changed(i, v);
                // 超出範圍時畫面照夾過的值；就地更新各列（不重建：焦點留在數字欄，連按 ↑／↓ 才有效）
                d.refresh_in_place();
            });
        });
    }
    {
        let w = with.clone();
        d.dlg
            .on_text_changed(move |i, v| w(&|d| d.state.borrow_mut().text_changed(i, &v)));
    }
    {
        let w = with.clone();
        d.dlg.on_row_selected(move |i, k| {
            w(&|d| {
                d.state.borrow_mut().row_selected(i, k);
                d.refresh();
            });
        });
    }
    {
        let w = with.clone();
        d.dlg.on_scope_toggled(move |i| {
            w(&|d| {
                d.state.borrow_mut().scope_toggled(i);
                d.refresh();
            });
        });
    }
    {
        let w = with.clone();
        d.dlg.on_button_clicked(move |i| {
            w(&|d| {
                let act = d.state.borrow_mut().button_clicked(i);
                match act {
                    Action::Command(c) => d.command(&c),
                    // 「前往」換了頁
                    Action::None => {
                        d.refresh();
                        d.watch_pad();
                    }
                }
            });
        });
    }
    {
        let wk = weak_reset.clone();
        d.dlg.on_button2_clicked(move |i| {
            let Some(d) = wk.upgrade() else { return };
            let act = d.state.borrow_mut().button2_clicked(i);
            match act {
                Action::Command(c) => d.command(&c),
                Action::None => d.refresh(),
            }
        });
    }
    // 清單的右鍵選單（D8、D17）
    d.dlg.set_menu_measure(to("重測…(&M)").into());
    d.dlg.set_menu_delete(to("刪除(&D)").into());
    d.dlg.set_menu_copy(to("複製(&C)").into());
    {
        let wk = weak_reset.clone();
        d.dlg.on_list_menu(move |field, row, what| {
            let Some(d) = wk.upgrade() else { return };
            if what == 2 {
                if let Some(text) = d.state.borrow_mut().list_row_text(field, row) {
                    let _ = crate::shell::set_clipboard_text(&text);
                }
                return;
            }
            // 和清單下面的「重測…」「刪除」同一條路
            let act = {
                let mut st = d.state.borrow_mut();
                let Some(i) = st.measure_row() else { return };
                if what == 0 {
                    st.button_clicked(i)
                } else {
                    st.button2_clicked(i)
                }
            };
            match act {
                Action::Command(c) => d.command(&c),
                Action::None => d.refresh(),
            }
        });
    }
    d.dlg.set_empty_text(to("（無資料）").into());
    // 左下角「還原這一頁的預設值」「全部還原…」：都是回到出廠預設值，先問；
    // 只改在畫面上，按「確定」或「套用」才存
    d.dlg.set_reset_page(to("還原這一頁的預設值").into());
    d.dlg.set_reset_all(to("全部還原…").into());
    {
        let wk = weak_reset.clone();
        d.dlg.on_reset_page_clicked(move || {
            let Some(d) = wk.upgrade() else { return };
            let (name, keys) = {
                let st = d.state.borrow();
                let name = st.pages.get(st.page).map(|p| p.title.clone()).unwrap_or_default();
                (name, st.resettable(st.page))
            };
            if keys.is_empty() {
                d.state.borrow_mut().message = to("「{0}」頁已是出廠預設值。").replace("{0}", &name);
                d.refresh();
                return;
            }
            let text = format!(
                "{}\n\n{}",
                to("將「{0}」頁的 {1} 個項目還原為出廠預設值。")
                    .replace("{0}", &name)
                    .replace("{1}", &keys.len().to_string()),
                to("變更會先顯示在畫面上，按「確定」或「套用」後才會儲存；按「取消」則不會變更。其他頁面與「只用在本專案」的設定不受影響。"),
            );
            let wk2 = wk.clone();
            confirm_reset(&to("還原這一頁的預設值"), &text, move || {
                if let Some(d) = wk2.upgrade() {
                    {
                        let mut st = d.state.borrow_mut();
                        st.reset(&keys);
                        st.message = to("「{0}」頁已還原為出廠預設值（尚未儲存：請按「確定」或「套用」）。")
                            .replace("{0}", &name);
                    }
                    d.refresh();
                }
            });
        });
    }
    {
        let wk = weak_reset.clone();
        d.dlg.on_reset_all_clicked(move || {
            let Some(d) = wk.upgrade() else { return };
            let todo: Vec<(String, Vec<String>)> = {
                let st = d.state.borrow();
                (0..st.pages.len())
                    .map(|i| (st.pages[i].title.clone(), st.resettable(i)))
                    .filter(|(_, k)| !k.is_empty())
                    .collect()
            };
            if todo.is_empty() {
                d.state.borrow_mut().message = to("所有頁面都已是出廠預設值。");
                d.refresh();
                return;
            }
            let names: Vec<&str> = todo.iter().map(|(n, _)| n.as_str()).collect();
            let text = format!(
                "{}\n\n{}\n\n{}",
                to("將所有頁面還原為出廠預設值。"),
                to("將變更的頁面：{0}").replace("{0}", &names.join(&to("、"))),
                to("變更會先顯示在畫面上，按「確定」或「套用」後才會儲存；按「取消」則不會變更。工作目錄、校正值、記住的紀錄等非設定欄位不受影響；「只用在本專案」的設定也不受影響。"),
            );
            let wk2 = wk.clone();
            confirm_reset(&to("全部還原"), &text, move || {
                if let Some(d) = wk2.upgrade() {
                    {
                        let mut st = d.state.borrow_mut();
                        for (_, keys) in &todo {
                            st.reset(keys);
                        }
                        st.message = to("已還原為出廠預設值（尚未儲存：請按「確定」或「套用」）。");
                    }
                    d.refresh();
                }
            });
        });
    }
    {
        let w = with.clone();
        d.dlg.on_apply(move || {
            w(&|d| {
                d.apply();
            });
        });
    }
    {
        let w = with.clone();
        d.dlg.on_ok(move || {
            w(&|d| {
                if d.apply() {
                    d.close();
                }
            });
        });
    }
    {
        let w = with.clone();
        d.dlg.on_cancel(move || w(&|d| d.close()));
    }
    {
        let w = with.clone();
        d.dlg.on_reset_corrupt(move || {
            w(&|d| {
                let Some(dir) = d.host.config.as_deref() else {
                    return;
                };
                match store::reset_corrupt(dir, std::time::SystemTime::now()) {
                    Ok(renamed) => {
                        println!("選項：壞掉的設定檔已改名保留：{renamed}");
                        (d.host.status)(&crate::tf(
                            "Options",
                            "毀損的設定檔已重新命名並保留：{0}",
                            &[&renamed],
                        ));
                        d.close();
                    }
                    Err(e) => {
                        d.state.borrow_mut().message =
                            to("無法變更（{0}）。").replace("{0}", &e.diagnostic().code);
                        d.refresh();
                    }
                }
            });
        });
    }
    Some(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> Ctx {
        Ctx {
            workdir: Some("W".into()),
            config_path: Some("C".into()),
            commands: vec!["tools.shortcuts".into(), "file.workdir.change".into()],
            ..Ctx::default()
        }
    }

    fn loaded(text: &str) -> Loaded {
        settings::parse_global(text.as_bytes())
    }

    /// 外掛格式的選項（extension-and-abi §2.2）：外掛頁多出那幾欄，沒設過的顯示描述檔的預設，改了寫進
    /// `[plugins.options."<FormatId>".read]`——FormatId 裡有「.」也拆得對。
    #[test]
    fn plugin_options_have_fields_on_the_plugins_page() {
        use karastella_core::plugins::descriptor::OptionType;
        use karastella_core::plugins::host::OptionView;
        let field = |write: bool, key: &str, kind: OptionType, value: &str| PluginField {
            format: "ext:a.b:one".into(),
            name: "One".into(),
            write,
            option: OptionView {
                key: key.into(),
                label: format!("L&{key}"),
                kind,
                value: value.into(),
            },
        };
        let unit = OptionType::Enum {
            values: vec!["ms".into(), "cs".into()],
            default: "ms".into(),
        };
        let depth = OptionType::Int {
            min: 0,
            max: 9,
            default: 2,
        };
        let ctx = Ctx {
            plugin_options: vec![
                field(false, "unit", unit, "ms"),
                field(true, "depth", depth, "2"),
            ],
            ..ctx()
        };
        let file = "[plugins.options.\"ext:a.b:one\".write]\ndepth = 5\n";
        let mut o = Options::new(ctx, Some(loaded(file)), None, false);
        let i = idx_of(&mut o, "plugins", "L&&unit");
        assert_eq!(
            o.global_value("plugins.options.ext:a.b:one.read.unit"),
            json!("ms")
        );
        assert_eq!(
            o.global_value("plugins.options.ext:a.b:one.write.depth"),
            json!(5)
        );
        o.enum_changed(i, 1);
        let changes = o.global_change_list();
        assert_eq!(changes.len(), 1);
        assert_eq!(
            changes[0].path,
            ["plugins", "options", "ext:a.b:one", "read", "unit"]
        );
        assert_eq!(changes[0].value, Some(settings::Value::Str("cs".into())));
        assert_eq!(path_of("editor.table_font"), ["editor", "table_font"]);
    }

    fn idx_of(o: &mut Options, page: &str, label_part: &str) -> i32 {
        o.show_page(page);
        let rows = o.rows();
        i32::try_from(
            rows.iter()
                .position(|r| r.label.contains(label_part) || r.text.contains(label_part))
                .unwrap_or_else(|| panic!("找不到 {label_part}")),
        )
        .unwrap()
    }

    /// 這一頁的清單（kind 10）是第幾列。
    fn table_idx(o: &mut Options, page: &str) -> i32 {
        o.show_page(page);
        let rows = o.rows();
        i32::try_from(
            rows.iter()
                .position(|r| r.kind == 10)
                .expect("這一頁沒有清單"),
        )
        .unwrap()
    }

    #[test]
    fn every_field_is_a_known_settings_key() {
        let o = Options::new(ctx(), Some(loaded("")), None, false);
        for key in o.keys() {
            let (t, n) = key.split_once('.').unwrap();
            if t == "reminders" || t == "preview" {
                // 提醒、預覽是開放的表（鍵照設定檔裡有的）：核心要收得下
                let c = Change {
                    path: vec![t.into(), n.into()],
                    value: Some(SV::Str("ask".into())),
                };
                assert!(store::valid_change(&c), "{key} 核心不收");
                continue;
            }
            assert!(schema::key(t, n).is_some(), "{key} 不在設定的鍵一覽");
        }
        assert_eq!(o.pages.len(), 14);
    }

    #[test]
    fn labels_have_no_mnemonics() {
        // 只顯示的標籤、說明不帶助記符；勾選框、按鈕的字與能拿焦點的欄位前面的標籤帶著（Alt＋字母按得到）
        let mut o = Options::new(ctx(), Some(loaded("")), None, false);
        for p in 0..o.pages.len() {
            o.set_page(p);
            for (i, r) in o.rows().iter().enumerate() {
                let f = field_of(r, i);
                // 能拿焦點的欄位前面的標籤留著（PV-502）
                if !matches!(f.kind, 0 | 1 | 2 | 4 | 5) {
                    assert!(!f.label.contains('&'), "標籤還有助記符：{}", f.label);
                }
                if f.kind != 7 {
                    assert!(!f.text.contains('&'), "說明還有助記符：{}", f.text);
                }
            }
        }
    }

    #[test]
    fn each_page_uses_each_mnemonic_letter_once() {
        // 欄位標籤也帶字母之後（PV-502），同一頁的字母不重複：重複時 Alt＋字母只移焦點、不按下去（PV-501）
        let letter = |s: &str| -> Option<char> {
            let cs: Vec<char> = s.chars().collect();
            cs.windows(2)
                .find(|w| w[0] == '&' && w[1] != '&')
                .map(|w| w[1].to_ascii_uppercase())
        };
        let mut o = Options::new(ctx(), Some(loaded("")), None, false);
        let mut dups = Vec::new();
        for p in 0..o.pages.len() {
            o.set_page(p);
            let mut seen: std::collections::HashMap<char, String> =
                std::collections::HashMap::new();
            for (i, r) in o.rows().iter().enumerate() {
                let f = field_of(r, i);
                for t in [f.label.as_str(), f.text.as_str(), f.button.as_str()] {
                    if let Some(c) = letter(t)
                        && let Some(prev) = seen.insert(c, t.to_string())
                    {
                        dups.push(format!("第 {p} 頁 {c}：{prev}／{t}"));
                    }
                }
            }
        }
        assert!(dups.is_empty(), "同一頁的字母重複：{dups:#?}");
    }

    #[test]
    fn only_touched_fields_are_written_and_none_removes_the_key() {
        let mut o = Options::new(
            ctx(),
            Some(loaded("[editor]\nseek_step_ms = 3000\n")),
            None,
            false,
        );
        assert!(o.changes().is_empty());
        let i = idx_of(&mut o, "editor", "倒退");
        o.int_changed(i, 4000);
        let b = idx_of(&mut o, "editor", "空白可視化");
        o.bool_changed(b, false);
        let ch = o.changes();
        assert_eq!(ch.len(), 2);
        assert_eq!(ch["editor.seek_step_ms"], Some(json!(4000)));
        assert_eq!(ch["editor.show_whitespace"], Some(J::Bool(false)));
        // 改回原值：不算改動
        o.int_changed(i, 3000);
        assert!(!o.changes().contains_key("editor.seek_step_ms"));
        // 「照格式」＝拿掉那個鍵
        let e = idx_of(&mut o, "output", "字幕格式的翻譯與假名行");
        o.enum_changed(e, 1);
        o.enum_changed(e, 0);
        assert!(!o.changes().contains_key("output.subtitle_layout"));
        o.enum_changed(e, 2);
        assert_eq!(
            o.changes()["output.subtitle_layout"],
            Some(json!("separate"))
        );
    }

    #[test]
    fn segment_rules_are_one_table() {
        let mut o = Options::new(ctx(), Some(loaded("")), None, false);
        let r = idx_of(&mut o, "editor", "撥音");
        o.bool_changed(r, false);
        let v = o.changes()["editor.segment_rules"].clone().unwrap();
        assert_eq!(v["hatsuon"], J::Bool(false));
        assert_eq!(v["sokuon"], J::Bool(true));
        assert_eq!(v.as_object().unwrap().len(), 8);
        // 核心收得下
        assert!(o.global_change_list().iter().all(store::valid_change));
    }

    #[test]
    fn global_changes_are_valid_for_the_core() {
        let mut o = Options::new(ctx(), Some(loaded("")), None, false);
        let i = idx_of(&mut o, "tap", "預捲");
        o.enum_changed(i, 3);
        let l = idx_of(&mut o, "metadata", "拆開演唱者");
        o.text_changed(l, " / \n、\n\n");
        let d = idx_of(&mut o, "output", "小數位數");
        o.enum_changed(d, 3);
        let ch = o.changes();
        assert_eq!(ch["tap.preroll_s"], Some(json!(1.5)));
        assert_eq!(ch["metadata.artist_separators"], Some(json!(["/", "、"])));
        assert_eq!(ch["output.decimals"], Some(json!(2)));
        for c in o.global_change_list() {
            assert!(store::valid_change(&c), "核心不收：{c:?}");
        }
    }

    #[test]
    fn unknown_values_show_the_default_and_are_not_rewritten() {
        let mut o = Options::new(
            ctx(),
            Some(loaded("[general]\nstartup_workspace = \"gone\"\n")),
            None,
            false,
        );
        let i = idx_of(&mut o, "general", "啟動時的工作區");
        let rows = o.rows();
        assert_eq!(rows[usize::try_from(i).unwrap()].index, 0);
        assert!(o.changes().is_empty());
    }

    #[test]
    fn readonly_when_there_is_no_config_or_it_is_broken() {
        let o = Options::new(ctx(), None, None, false);
        assert!(o.readonly && !o.corrupt && !o.message.is_empty());
        let o = Options::new(ctx(), Some(loaded("[[[")), None, false);
        assert!(o.readonly && o.corrupt);
    }

    #[test]
    fn project_scope_goes_to_the_session_and_back() {
        let proj = settings::parse_project(&json!({"output": {"format": "srt"}})).layer;
        let mut o = Options::new(ctx(), Some(loaded("")), Some(&proj), true);
        assert!(o.message.contains('1'));
        let f = idx_of(&mut o, "output", "新文件的預設格式");
        let rows = o.rows();
        let row = &rows[usize::try_from(f).unwrap()];
        assert_eq!((row.scope, row.scope_enabled), (2, true));
        assert_eq!(row.options[usize::try_from(row.index).unwrap()], "SRT");
        // 本專案的欄位改值：只進專案
        o.enum_changed(f, 6);
        assert!(o.changes().is_empty());
        assert_eq!(
            o.project_change_list(),
            vec![("output".into(), "format".into(), Some(json!("ass")))]
        );
        // 改回全域：拿掉覆寫、顯示全域的值；沒再改就不寫全域
        o.scope_toggled(f);
        assert_eq!(
            o.project_change_list(),
            vec![("output".into(), "format".into(), None)]
        );
        assert!(o.changes().is_empty());
        // 不能被專案覆寫的欄位沒有範圍按鈕
        let g = idx_of(&mut o, "general", "自動存檔");
        assert_eq!(o.rows()[usize::try_from(g).unwrap()].scope, 0);
    }

    #[test]
    fn scope_is_disabled_without_an_editable_document() {
        let mut o = Options::new(ctx(), Some(loaded("")), None, false);
        let f = idx_of(&mut o, "output", "讀音輸出");
        let rows = o.rows();
        assert_eq!(
            (
                rows[usize::try_from(f).unwrap()].scope,
                rows[usize::try_from(f).unwrap()].scope_enabled
            ),
            (1, false)
        );
        o.scope_toggled(f);
        assert!(o.project_changes().is_empty());
    }

    #[test]
    fn buttons_and_goto() {
        let mut o = Options::new(ctx(), Some(loaded("")), None, false);
        let b = idx_of(&mut o, "tap", "打點鍵");
        assert_eq!(
            o.button_clicked(b),
            Action::Command("tools.shortcuts".into())
        );
        let g = idx_of(&mut o, "metadata", "前往");
        assert_eq!(o.button_clicked(g), Action::None);
        assert_eq!(o.pages[o.page].id, "conventions");
        let w = idx_of(&mut o, "general", "工作目錄");
        assert_eq!(
            o.button_clicked(w),
            Action::Command("file.workdir.change".into())
        );
    }

    #[test]
    fn reset_page_takes_the_keys_out_of_the_file() {
        // 還原這一頁＝回到出廠預設值，存的時候把鍵拿掉（不寫出廠值進去）
        let mut o = Options::new(
            ctx(),
            Some(loaded(
                "[output]
newline = \"crlf\"
reading_output = \"none\"
",
            )),
            None,
            false,
        );
        o.show_page("output");
        let page = o.page;
        let keys = o.resettable(page);
        assert!(keys.contains(&"output.newline".to_string()), "{keys:?}");
        assert!(
            keys.contains(&"output.reading_output".to_string()),
            "{keys:?}"
        );
        o.reset(&keys);
        assert!(o.resettable(page).is_empty());
        let ch = o.changes();
        assert_eq!(ch["output.newline"], None);
        assert_eq!(ch["output.reading_output"], None);
        // 頁首說明在最上面
        let rows = o.rows();
        assert!(rows[0].text.contains("慣用輸出設定"), "{:?}", rows[0].text);
    }

    #[test]
    fn reminders_list_what_the_file_has_and_reset_all() {
        let mut o = Options::new(
            ctx(),
            Some(loaded(
                "[reminders]\nstall_autofill = \"never\"\nother_hint = \"never\"\n",
            )),
            None,
            false,
        );
        o.show_page("reminders");
        let rows = o.rows();
        let names: Vec<&str> = rows
            .iter()
            .filter(|r| r.kind == 0)
            .map(|r| r.label.as_str())
            .collect();
        // 停留字元補完、讀音自動推測一定有；設定檔裡另外有的照列
        assert_eq!(names.len(), 3, "{names:?}");
        assert!(names.iter().any(|n| n.starts_with("other_hint")));
        assert!(names.iter().any(|n| n.starts_with("讀音自動推測")));
        let r = idx_of(&mut o, "reminders", "全部重設");
        assert_eq!(o.button_clicked(r), Action::None);
        let ch = o.changes();
        assert_eq!(ch["reminders.stall_autofill"], Some(json!("ask")));
        assert_eq!(ch["reminders.other_hint"], Some(json!("ask")));
        assert!(o.global_change_list().iter().all(store::valid_change));
    }

    #[test]
    fn calibration_rows_select_and_delete() {
        let text = "[[audio.calibration]]\ndevice = \"甲\"\noffset_ms = 12.34\njitter_ms = 1.5\n\
                    [[audio.calibration]]\ndevice = \"乙\"\noffset_ms = -3.0\n";
        let mut o = Options::new(ctx(), Some(loaded(text)), None, false);
        let t = table_idx(&mut o, "audio");
        let rows = o.rows();
        let table = &rows[usize::try_from(t).unwrap()];
        assert_eq!(table.kind, 10);
        assert_eq!(table.table.len(), 2);
        assert_eq!(table.table[0][0], "甲");
        assert!(table.table[0][1].contains("12.3"));
        assert_eq!(table.table[1][2], "—");
        // 「刪除」和「重測…」在同一列（第二顆按鈕，能不能按看 checked；Studio 總覽 #51）；沒選到時不能按
        let d = idx_of(&mut o, "audio", "重測");
        let pair = &o.rows()[usize::try_from(d).unwrap()];
        assert!(pair.button.contains("刪除"));
        assert!(!pair.checked);
        o.row_selected(t, 0);
        assert!(o.rows()[usize::try_from(d).unwrap()].checked);
        assert_eq!(o.button2_clicked(d), Action::None);
        let ch = o.changes();
        let left = ch["audio.calibration"].clone().unwrap();
        assert_eq!(left.as_array().unwrap().len(), 1);
        assert_eq!(left[0]["device"], json!("乙"));
        assert!(o.global_change_list().iter().all(store::valid_change));
        // 右鍵：複製那一列、重測與刪除走同一列按鈕
        assert!(o.list_row_text(t, 0).unwrap().starts_with("乙\t"));
        assert_eq!(o.list_row_text(t, 9), None);
        assert_eq!(o.measure_row(), Some(d));
        // 重測交給主視窗
        let m = idx_of(&mut o, "audio", "重測");
        assert_eq!(
            o.button_clicked(m),
            Action::Command("play.calibrate".into())
        );
    }

    #[test]
    fn read_only_lists_and_lyrics_buttons() {
        let mut c = ctx();
        c.plugins = vec![("外掛甲".into(), "1.0".into(), "啟用".into())];
        let text = "[discovery]\nlyric_folders = [{ path = \"D:/歌詞\", recursive = true }]\n";
        let mut o = Options::new(c, Some(loaded(text)), None, false);
        let t = table_idx(&mut o, "discovery");
        let rows = o.rows();
        assert_eq!(
            rows[usize::try_from(t).unwrap()].table,
            vec![vec![
                "1".to_string(),
                "D:/歌詞".to_string(),
                "是".to_string()
            ]]
        );
        assert!(!rows[usize::try_from(t).unwrap()].enabled);
        let p = table_idx(&mut o, "plugins");
        assert_eq!(o.rows()[usize::try_from(p).unwrap()].table[0][0], "外掛甲");
        // 主視窗沒有的指令：按鈕停用
        let b = idx_of(&mut o, "lyrics", "開啟桌面歌詞設定");
        assert!(!o.rows()[usize::try_from(b).unwrap()].enabled);
        let pr = idx_of(&mut o, "conventions", "目前的慣例 Profile");
        assert_eq!(o.rows()[usize::try_from(pr).unwrap()].text, "default");
        // 沒有外掛、沒有資料夾時寫明
        let mut o = Options::new(ctx(), Some(loaded("")), None, false);
        let t = table_idx(&mut o, "discovery");
        assert!(o.rows()[usize::try_from(t).unwrap()].table[0][1].contains("沒有設定歌詞資料夾"));
    }

    #[test]
    fn editor_page_has_the_auto_reading_group() {
        // 設定資料夾開不了（"C" 不存在）：只寫所有歌共用；辭典、按鈕照樣有
        let mut o = Options::new(ctx(), Some(loaded("")), None, false);
        let t = idx_of(&mut o, "editor", "讀音自動推測（");
        let rows = o.rows();
        let k = usize::try_from(t).unwrap();
        assert!(rows[k + 1].text.contains("IPADIC 2.7.0"));
        assert!(rows[k + 2].text.starts_with("我的讀音表：所有歌共用。"));
        // 有筆數時寫筆數（千分位）；壞檔時說明
        let items = reading_items(Some((1234, false)));
        assert!(matches!(&items[2], Item::Note(n) if n.starts_with("我的讀音表：1,234 筆")));
        let items = reading_items(Some((0, true)));
        assert!(matches!(&items[2], Item::Note(n) if n.contains("檔案已毀損")));
        assert!(matches!(
            &items[3],
            Item::Button {
                command: "lyric.reading.table",
                ..
            }
        ));
        // 藍圖：換成樣本筆數、不會出現兩組
        o.blueprint_reading();
        o.show_page("editor");
        let n = o
            .rows()
            .iter()
            .filter(|r| r.text.contains("讀音自動推測（"))
            .count();
        assert_eq!(n, 1);
    }
}
