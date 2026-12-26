//! Studio Rust 版的匯出與快速匯出（design/dialogs §3、§3.1、§9.3）。
//! 流程照 Qt 版 `apps/karastella_studio/export.py` 的 `Exporter`，寫出在核心（`Session::write`）：
//! - 預設沿用原檔的寫法（格式、編碼、BOM、換行、偏移…；ir-reference §9），沒編輯過又照原檔的寫法時和原檔位元組一致；
//! - 只寫工作目錄（沙箱；先寫暫存檔再改名）；另存的翻譯檔是主檔名加「.後綴」（lrc-family §7.5）；
//! - 這首記住的設定跟著轉給新檔（dialogs §9.3）；
//! - 快速匯出記住上次的路徑（相對於工作目錄）、格式與選項、修改時間與 SHA-256（專案的工作狀態）。
//!
//! 代碼的句子照 `crate::codes`（和 Qt 版同一份翻譯）。外掛格式照 [`crate::ext`]。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use karastella_core::edit::session::{ExportChoice, Session};
use karastella_core::formats::write::{
    AssKaraoke, AssStyles, Decimals, FileRole, LineEnding, OffsetOutput, PrefixOutput,
    ReadingOutput, SimultaneousOutput, SubtitleLayout, TrackSelect, TrailingSpace,
    TranslationOutput, WriteError, WriteOptions, WriteOutput,
};
use karastella_core::plugins::host::Found;
use karastella_core::settings::Settings;
use serde_json::{Map, Value, json};

/// 內建可寫的格式：（格式 id, 顯示名稱, 副檔名）。和 Qt 版 `BUILTIN` 一樣。
pub use crate::codes::FORMATS as BUILTIN;
/// 可以寫的格式：內建的，後面接外掛的（Qt 版 `format_names`）：（格式 id, 顯示名稱, 副檔名）。
#[must_use]
pub fn formats() -> Vec<(String, String, String)> {
    BUILTIN
        .iter()
        .map(|(id, name, ext)| ((*id).to_string(), (*name).to_string(), (*ext).to_string()))
        .chain(crate::ext::write_formats())
        .collect()
}

pub use crate::codes::format_name;

/// 編碼的選項（Qt 版 `ENCODINGS`）。
pub const ENCODINGS: [&str; 10] = [
    "utf-8",
    "utf-16le",
    "utf-16be",
    "shift_jis",
    "euc-jp",
    "gb18030",
    "gbk",
    "big5",
    "euc-kr",
    "windows-1252",
];
/// 換行的選項：（值, 顯示）。
pub const NEWLINES: [(&str, &str); 3] = [("lf", "LF"), ("crlf", "CRLF"), ("cr", "CR")];
/// 可以把樁寫成暫存標籤的格式（逐字的 LRC）。
pub const STAKE_FORMATS: [&str; 3] = ["a2", "dot", "spec"];

fn t(src: &str) -> String {
    crate::tc("Export", "", src)
}

/// 畫面上改的選項（快速匯出記住的也是這一份；鍵和 Qt 版相同）。沒給的照原檔的寫法與設定。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    pub encoding: Option<String>,
    pub bom: Option<bool>,
    pub newline: Option<String>,
    pub offset: Option<String>,
    pub stake_tags: bool,
    /// 讀音、翻譯、要輸出的軌、小數位數、演唱者前綴、行尾守護空格（值和 Qt 版 `choice` 相同）
    pub reading: Option<String>,
    pub translation: Option<String>,
    pub tracks: Option<String>,
    pub decimals: Option<String>,
    pub prefix: Option<String>,
    pub guard_space: Option<bool>,
    /// 隨格式出現的選項（[`EXTRAS`] 的鍵 → 值；勾選是 "true"／"false"，清單是值的鍵）。沒給的照原檔的寫法與設定
    pub extra: BTreeMap<String, String>,
}

/// 隨格式出現的選項（design/dialogs §3.1、formats/README §8.2；Qt 版 `_extra_options`，暫定 PV-359）：
/// （鍵＝核心 `WriteOptions` 的欄位名, 繁中原文, 清單（空＝勾選）, 放在「內容」組（否則在「格式細節」））。
/// 「寫出語言標記」沒有助記符（26 個字母已用完）。
pub type ExtraDef = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
    bool,
);

pub const EXTRAS: &[ExtraDef] = &[
    (
        "reading_bracket",
        "讀音以括號內嵌（讀不回來）(&H)",
        &[],
        true,
    ),
    ("dual_fold", "雙行冗餘摺疊(&Z)", &[], true),
    (
        "simultaneous",
        "同時歌詞軌(&J)：",
        &[("insert", "插成獨立的行"), ("none", "不輸出")],
        true,
    ),
    (
        "subtitle_layout",
        "翻譯與假名行(&Q)：",
        &[("same", "同一個 cue"), ("separate", "各自一個 cue")],
        true,
    ),
    ("emphasis_bold", "強調輸出成粗體(&E)", &[], true),
    (
        "fix_player",
        "修正播放器無法讀取的寫法（播放器讀到的時間會改變）(&V)",
        &[],
        false,
    ),
    ("lang_tags", "寫出語言標記", &[], false),
    (
        "ass_styles",
        "樣式(&Y)：",
        &[("keep", "沿用原檔"), ("tool", "本工具的樣式組")],
        false,
    ),
    (
        "ass_karaoke",
        "卡拉 OK 效果(&P)：",
        &[
            ("keep", "沿用"),
            ("kf", "全部 kf"),
            ("k", "全部 k"),
            ("ko", "全部 ko"),
        ],
        false,
    ),
    (
        "trailing_space",
        "行尾空白(&W)：",
        &[("keep", "保留"), ("strip", "去掉"), ("add", "加上")],
        false,
    ),
];
/// 選項的說明（滑鼠停著時；Qt 版 `_extra_options` 的工具提示）。
fn extra_tip(key: &str) -> String {
    match key {
        "reading_bracket" => tx(
            "Export",
            "讀音輸出的「ルビ」將改寫為括號；SRT 不支援ルビ，固定採用此寫法。",
        ),
        "dual_fold" => tx(
            "Export",
            "假名行與主行相同的部分不重複寫入（輸出雙行讀音時）。",
        ),
        "emphasis_bold" => tx("Export", "不是每個播放器都認（例：YouTube 不認任何標記）。"),
        "lang_tags" => tx("Export", "每個 cue 包語言標記，瀏覽器靠它選字型。"),
        _ => String::new(),
    }
}

/// 字幕格式。
pub const SUBTITLE_FORMATS: &[&str] = &["srt", "vtt", "ass"];

/// 這個選項在這個格式（與文件）有沒有作用（Qt 版 `_extra_applies`）；不適用的整列不顯示、也不送給核心。
#[must_use]
pub fn extra_applies(key: &str, fmt: &str, has_simultaneous: bool) -> bool {
    match key {
        "dual_fold" => true,
        "simultaneous" => has_simultaneous,
        "reading_bracket" | "subtitle_layout" | "fix_player" | "emphasis_bold" => {
            SUBTITLE_FORMATS.contains(&fmt)
        }
        "lang_tags" => fmt == "vtt",
        "ass_styles" | "ass_karaoke" => fmt == "ass",
        "trailing_space" => LRC_FORMATS.contains(&fmt),
        _ => false,
    }
}

/// 決定隨格式出現的選項能不能改的另外幾項目前的值。
#[derive(Clone, Copy, Debug)]
pub struct Around<'a> {
    pub fmt: &'a str,
    pub reading: &'a str,
    pub translation: &'a str,
    /// 「翻譯與假名行」（`same`／`separate`）
    pub layout: &'a str,
}

impl Around<'_> {
    fn dual(&self) -> bool {
        matches!(self.reading, "dual_line" | "both")
    }

    /// 字幕格式排在同一個 cue：假名行一律摺（formats/README §10.4）。
    fn always_folded(&self) -> bool {
        SUBTITLE_FORMATS.contains(&self.fmt) && self.layout == "same"
    }
}

/// 這一項現在能不能改、以及固定的值（Qt 版 `_sync_extra`）：SRT 的括號內嵌固定勾；雙行冗餘摺疊只在輸出雙行時能改、
/// 同一個 cue 時一律摺；「翻譯與假名行」在行內翻譯或雙行讀音時才有作用。
#[must_use]
pub fn extra_lock(key: &str, a: Around<'_>) -> (bool, Option<&'static str>) {
    match key {
        "reading_bracket" if a.fmt == "srt" => (false, Some("true")),
        "dual_fold" if a.always_folded() => (false, Some("true")),
        "dual_fold" => (a.dual(), None),
        "subtitle_layout" => (a.dual() || a.translation == "inline", None),
        _ => (true, None),
    }
}

/// 這一項在畫面上的名稱（帶助記符）。
fn extra_label(key: &str, zh: &str, a: Around<'_>) -> String {
    let zh = if key == "dual_fold" && a.always_folded() {
        "雙行冗餘摺疊（同一個 cue 時一律摺疊）(&Z)"
    } else {
        zh
    };
    crate::tc("Export", "", zh)
}

/// 清單項目的字（ASS 叫事件）。
fn item_text(key: &str, item: &str, zh: &str, fmt: &str) -> String {
    tx(
        "Export",
        match (key, item, fmt) {
            ("subtitle_layout", "same", "ass") => "同一個事件",
            ("subtitle_layout", "separate", "ass") => "各自一個事件",
            _ => zh,
        },
    )
}

/// 讀音的選項（SRT 沒有ルビ，寫成括號內嵌）。
#[must_use]
pub fn reading_items(fmt: &str) -> Vec<String> {
    READINGS
        .iter()
        .map(|(k, zh)| {
            t(if *k == "ruby" && fmt == "srt" {
                "ルビ（括號內嵌）"
            } else {
                zh
            })
        })
        .collect()
}

/// 小數位數的選項（點毫秒沒有「0」位）。
#[must_use]
pub fn decimals_of_format(fmt: &str) -> Vec<(&'static str, &'static str)> {
    DECIMALS
        .iter()
        .copied()
        .filter(|(k, _)| fmt != "dot" || *k != "0")
        .collect()
}

/// 全曲偏移的選項（偏移標籤照格式的名字）。
#[must_use]
pub fn offset_items(fmt: &str) -> Vec<String> {
    let tag = if fmt == "spec" {
        "@Offset"
    } else {
        "[offset:]"
    };
    vec![
        t("保留為偏移標籤（{0}）").replace("{0}", tag),
        t("換算至時間"),
    ]
}

/// 仕様書的副檔名（lrc-family §7.10；Qt 版 `_suggest_ext`）：帶入的檔名（`auto`）跟著換；你自己取的照你的，行頭型取成
/// `.kra` 時提示。回傳（換成的檔名, 提示）。
#[must_use]
pub fn suggest_ext(o: &Outcome, path: &str, auto: &str) -> (Option<String>, Option<String>) {
    let Some(want) = (o.format == "spec")
        .then(|| o.out.files.first())
        .flatten()
        .map(|f| f.ext.as_str())
    else {
        return (None, None);
    };
    let p = Path::new(path);
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
    if path == auto {
        let changed = ext != want;
        return (
            changed.then(|| p.with_extension(want).to_string_lossy().into_owned()),
            None,
        );
    }
    if !ext.eq_ignore_ascii_case("kra") || want == "kra" {
        return (None, None);
    }
    let word = |s: &str| karastella_core::diag::ArgValue::Str(format!(".{s}"));
    let args = [
        ("suggested".to_string(), word(want)),
        ("chosen".to_string(), word(ext)),
    ]
    .into_iter()
    .collect();
    (None, Some(code_text("export.extension_mismatch", &args)))
}

/// 對話框上的一列（畫面照它畫；值的鍵照 [`EXTRAS`]）。
#[must_use]
pub fn extra_rows(
    fmt: &str,
    has_simultaneous: bool,
    (reading, translation): (&str, &str),
    values: &BTreeMap<String, String>,
) -> (Vec<crate::ExportExtra>, Vec<crate::ExportExtra>) {
    use slint::{ModelRc, SharedString, VecModel};
    let around = Around {
        fmt,
        reading,
        translation,
        layout: values.get("subtitle_layout").map_or("", String::as_str),
    };
    let (mut content, mut details) = (Vec::new(), Vec::new());
    for (key, zh, items, in_content) in EXTRAS {
        if !extra_applies(key, fmt, has_simultaneous) {
            continue;
        }
        let (enabled, fixed) = extra_lock(key, around);
        let value = fixed
            .map(str::to_string)
            .or_else(|| values.get(*key).cloned())
            .unwrap_or_default();
        let row = crate::ExportExtra {
            key: (*key).into(),
            // 助記符留著：勾選（KCheck）Alt＋字母按下去，下拉前面的標籤（KBuddy）Alt＋字母把焦點移到下拉（PV-502）
            label: extra_label(key, zh, around).into(),
            combo: !items.is_empty(),
            items: ModelRc::new(VecModel::from(
                items
                    .iter()
                    .map(|(k, zh)| SharedString::from(item_text(key, k, zh, fmt)))
                    .collect::<Vec<_>>(),
            )),
            index: i32::try_from(items.iter().position(|(k, _)| *k == value).unwrap_or(0))
                .unwrap_or(0),
            checked: value == "true",
            enabled,
            fixed: fixed.is_some(),
            own: values.get(*key).is_some_and(|v| v == "true"),
            tip: extra_tip(key).into(),
            ..Default::default()
        };
        if *in_content {
            content.push(row);
        } else {
            details.push(row);
        }
    }
    (content, details)
}

/// 外掛格式的一個選項畫成一列（鍵是 `plugin.<鍵>`；標籤是外掛給的，& 照字面顯示）。
#[must_use]
pub fn plugin_row(o: &karastella_core::plugins::host::OptionView) -> crate::ExportExtra {
    use karastella_core::plugins::descriptor::OptionType;
    let base = crate::ExportExtra {
        key: format!("{PLUGIN_KEY}{}", o.key).into(),
        label: o.label.replace('&', "&&").into(),
        enabled: true,
        ..Default::default()
    };
    let int = |n: i64| i32::try_from(n).unwrap_or(if n < 0 { i32::MIN } else { i32::MAX });
    match &o.kind {
        OptionType::Bool { .. } => crate::ExportExtra {
            checked: o.value == "true",
            ..base
        },
        OptionType::Enum { values, .. } => crate::ExportExtra {
            combo: true,
            index: i32::try_from(values.iter().position(|v| *v == o.value).unwrap_or(0))
                .unwrap_or(0),
            items: slint::ModelRc::new(slint::VecModel::from(
                values
                    .iter()
                    .map(slint::SharedString::from)
                    .collect::<Vec<_>>(),
            )),
            ..base
        },
        OptionType::Int { min, max, .. } => crate::ExportExtra {
            number: true,
            value: int(o.value.parse().unwrap_or(0)),
            minimum: int(*min),
            maximum: int(*max),
            ..base
        },
    }
}

/// 外掛選項的列的鍵開頭。
const PLUGIN_KEY: &str = "plugin.";

/// 外掛格式的一列填上記住的值（上次匯出選的）；值不合（外掛換了版本、清單裡沒有或超出範圍）時不動。
fn put_plugin(row: &mut crate::ExportExtra, v: &str) {
    use slint::Model;
    if row.combo {
        if let Some(i) = row.items.iter().position(|x| x == v) {
            row.index = i32::try_from(i).unwrap_or(0);
        }
    } else if row.number {
        if let Some(n) = v
            .parse()
            .ok()
            .filter(|n| (row.minimum..=row.maximum).contains(n))
        {
            row.value = n;
        }
    } else if matches!(v, "true" | "false") {
        row.checked = v == "true";
    }
}

/// 這一列是外掛格式的選項時填上記住的值，回 true。
pub fn fill_plugin(row: &mut crate::ExportExtra, v: &str) -> bool {
    let is = row.key.starts_with(PLUGIN_KEY);
    if is {
        put_plugin(row, v);
    }
    is
}

/// 畫面上改了一列（勾選是 0／1、下拉是第幾項、數字框是值）。
pub fn set_extra(row: &mut crate::ExportExtra, v: i32) {
    if row.combo {
        row.index = v;
    } else if row.number {
        row.value = v;
    } else {
        row.checked = v != 0;
    }
}

/// 另外幾項改了：這一列能不能改、固定的值、名稱重算；有變回 true（Qt 版 `_sync_extra`）。
pub fn relock(row: &mut crate::ExportExtra, a: Around<'_>) -> bool {
    let Some((key, zh, ..)) = EXTRAS.iter().find(|d| d.0 == row.key.as_str()) else {
        return false;
    };
    let (enabled, fixed) = extra_lock(key, a);
    let label = extra_label(key, zh, a);
    // 不再固定：放回你選的
    let own = if row.fixed { row.own } else { row.checked };
    let checked = fixed.map_or(own, |f| f == "true");
    let changed = row.enabled != enabled || row.label != label || row.checked != checked;
    (row.fixed, row.own) = (fixed.is_some(), own);
    row.enabled = enabled;
    row.label = label.into();
    row.checked = checked;
    changed
}

/// 畫面上一列目前的值（勾選 "true"／"false"、清單是值的鍵）。
#[must_use]
pub fn extra_value(row: &crate::ExportExtra) -> Option<(String, String)> {
    if row.key.starts_with(PLUGIN_KEY) {
        use slint::Model;
        let v = if row.combo {
            row.items
                .row_data(usize::try_from(row.index).unwrap_or(0))?
                .to_string()
        } else if row.number {
            row.value.to_string()
        } else {
            row.checked.to_string()
        };
        return Some((row.key.to_string(), v));
    }
    let (_, _, items, _) = EXTRAS.iter().find(|d| d.0 == row.key.as_str())?;
    let v = if items.is_empty() {
        row.checked.to_string()
    } else {
        items
            .get(usize::try_from(row.index).unwrap_or(0))?
            .0
            .to_string()
    };
    Some((row.key.to_string(), v))
}

fn extras_of(o: &WriteOptions) -> BTreeMap<String, String> {
    let b = |x: bool| x.to_string();
    let mut m = BTreeMap::new();
    m.insert("reading_bracket".into(), b(o.reading_bracket));
    m.insert("dual_fold".into(), b(o.dual_fold));
    m.insert(
        "simultaneous".into(),
        match o.simultaneous {
            SimultaneousOutput::Insert => "insert",
            SimultaneousOutput::None => "none",
        }
        .into(),
    );
    m.insert(
        "subtitle_layout".into(),
        match o.subtitle_layout {
            SubtitleLayout::Same => "same",
            SubtitleLayout::Separate => "separate",
        }
        .into(),
    );
    m.insert("emphasis_bold".into(), b(o.emphasis_bold));
    m.insert("fix_player".into(), b(o.fix_player));
    m.insert("lang_tags".into(), b(o.lang_tags));
    m.insert(
        "ass_styles".into(),
        match o.ass_styles {
            AssStyles::Keep => "keep",
            AssStyles::Tool => "tool",
        }
        .into(),
    );
    m.insert(
        "ass_karaoke".into(),
        match o.ass_karaoke {
            AssKaraoke::Keep => "keep",
            AssKaraoke::Kf => "kf",
            AssKaraoke::K => "k",
            AssKaraoke::Ko => "ko",
        }
        .into(),
    );
    m.insert(
        "trailing_space".into(),
        match o.trailing_space {
            TrailingSpace::Keep => "keep",
            TrailingSpace::Strip => "strip",
            TrailingSpace::Add => "add",
        }
        .into(),
    );
    m
}

/// 讀音（Qt 版 export.py 的讀音選單）：（值, 繁中原文）。
pub const READINGS: &[(&str, &str)] = &[
    ("ruby", "ルビ"),
    ("dual_line", "雙行"),
    ("both", "ルビ＋雙行"),
    ("none", "不輸出"),
];
/// 翻譯。
pub const TRANSLATIONS: &[(&str, &str)] = &[
    ("inline", "雙語行內"),
    ("separate", "另存翻譯檔"),
    ("none", "不輸出"),
];
/// 要輸出的翻譯軌、羅馬字軌。
pub const TRACKS: &[(&str, &str)] = &[
    ("auto", "自動（第一條翻譯軌與羅馬字軌）"),
    ("all", "全部的翻譯與羅馬字軌"),
];
/// 小數位數。
pub const DECIMALS: &[(&str, &str)] = &[
    ("auto", "自動"),
    ("0", "0"),
    ("1", "1"),
    ("2", "2"),
    ("3", "3"),
];
/// 演唱者前綴。
pub const PREFIXES: &[(&str, &str)] = &[
    ("keep", "保留原前綴"),
    ("rebuild", "依目前演唱者重建"),
    ("none", "不輸出"),
];
/// 小數位數只在 A2、Simple LRC、點毫秒；行尾守護空格只在 LRC 系列（formats/README §8.2）。
pub const DECIMAL_FORMATS: &[&str] = &["a2", "simple", "dot"];
pub const LRC_FORMATS: &[&str] = &["a2", "spec", "dot", "simple"];
/// 預設組（PV-169）：（名稱, 繁中原文, 格式, [(選項, 值)]）。新文件不預選。
pub type Preset = (
    &'static str,
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
);

pub const PRESETS: &[Preset] = &[(
    "three_line",
    "三行式（點毫秒、雙行假名、行內翻譯）",
    "dot",
    &[
        ("decimals", "3"),
        ("reading", "dual_line"),
        ("translation", "inline"),
    ],
)];

/// 這組格式與選項符合哪一個預設組（都不符合時 None；Qt 版 `preset_of`）。
#[must_use]
pub fn preset_of(fmt: &str, choice: &Choice) -> Option<&'static str> {
    let get = |k: &str| match k {
        "decimals" => choice.decimals.as_deref(),
        "reading" => choice.reading.as_deref(),
        "translation" => choice.translation.as_deref(),
        "tracks" => choice.tracks.as_deref(),
        "prefix" => choice.prefix.as_deref(),
        _ => None,
    };
    PRESETS
        .iter()
        .find(|(_, _, f, opts)| *f == fmt && opts.iter().all(|(k, v)| get(k) == Some(*v)))
        .map(|p| p.0)
}

fn reading_of(s: &str) -> Option<ReadingOutput> {
    Some(match s {
        "ruby" => ReadingOutput::Ruby,
        "dual_line" => ReadingOutput::DualLine,
        "both" => ReadingOutput::Both,
        "none" => ReadingOutput::None,
        _ => return None,
    })
}

fn reading_key(r: ReadingOutput) -> &'static str {
    match r {
        ReadingOutput::Ruby => "ruby",
        ReadingOutput::DualLine => "dual_line",
        ReadingOutput::Both => "both",
        ReadingOutput::None => "none",
    }
}

fn translation_of(s: &str) -> Option<TranslationOutput> {
    Some(match s {
        "inline" => TranslationOutput::Inline,
        "separate" => TranslationOutput::Separate,
        "none" => TranslationOutput::None,
        _ => return None,
    })
}

fn translation_key(t: TranslationOutput) -> &'static str {
    match t {
        TranslationOutput::Inline => "inline",
        TranslationOutput::Separate => "separate",
        TranslationOutput::None => "none",
    }
}

/// 「要輸出的軌」的選項（值, 畫面上的字）：自動、全部；有兩條以上的翻譯軌時每一條各一項（dialogs §3.1「翻譯」）。
#[must_use]
pub fn track_items(session: &Session) -> Vec<(String, String)> {
    use karastella_core::ir::TrackRole;
    let mut out: Vec<(String, String)> = TRACKS
        .iter()
        .map(|(k, zh)| ((*k).to_string(), t(zh)))
        .collect();
    let tracks = &session.document().tracks;
    let labels = karastella_core::edit::session::track_labels(tracks);
    let tr: Vec<usize> = (0..tracks.len())
        .filter(|&i| tracks[i].role == TrackRole::Translation)
        .collect();
    if tr.len() > 1 {
        out.extend(tr.into_iter().filter_map(|i| {
            let name = crate::studio_table::track_name(labels.get(i)?);
            Some((
                TrackSelect::One(tracks[i].id).key(),
                t("只有「{0}」與羅馬字軌").replace("{0}", &name),
            ))
        }));
    }
    out
}

fn decimals_of(s: &str) -> Option<Decimals> {
    Some(match s {
        "auto" => Decimals::Auto,
        "0" => Decimals::Fixed(0),
        "1" => Decimals::Fixed(1),
        "2" => Decimals::Fixed(2),
        "3" => Decimals::Fixed(3),
        _ => return None,
    })
}

fn prefix_of(s: &str) -> Option<PrefixOutput> {
    Some(match s {
        "keep" => PrefixOutput::Keep,
        "rebuild" => PrefixOutput::Rebuild,
        "none" => PrefixOutput::None,
        _ => return None,
    })
}

fn prefix_key(p: PrefixOutput) -> &'static str {
    match p {
        PrefixOutput::Keep => "keep",
        PrefixOutput::Rebuild => "rebuild",
        PrefixOutput::None => "none",
    }
}

/// 值有給才轉；不認得時回錯誤。
fn opt<T>(v: Option<&str>, f: fn(&str) -> Option<T>, what: &str) -> Result<Option<T>, String> {
    v.map(|x| f(x).ok_or_else(|| format!("unknown {what} `{x}`")))
        .transpose()
}

impl Choice {
    /// 換成核心的選擇；值不認得時回錯誤。
    pub fn core(&self) -> Result<ExportChoice, String> {
        Ok(ExportChoice {
            offset: match self.offset.as_deref() {
                None => None,
                Some("keep_tag") => Some(OffsetOutput::KeepTag),
                Some("apply") => Some(OffsetOutput::Apply),
                Some(o) => return Err(format!("unknown offset `{o}`")),
            },
            encoding: match self.encoding.as_deref() {
                None => None,
                Some(e) => Some(
                    karastella_core::encoding::parse_label(e)
                        .ok_or_else(|| format!("unknown encoding `{e}`"))?,
                ),
            },
            bom: self.bom,
            newline: match self.newline.as_deref() {
                None => None,
                Some("lf") => Some(LineEnding::Lf),
                Some("crlf") => Some(LineEnding::Crlf),
                Some("cr") => Some(LineEnding::Cr),
                Some(n) => return Err(format!("unknown newline `{n}`")),
            },
            stake_tags: self.stake_tags,
            reading: opt(self.reading.as_deref(), reading_of, "reading")?,
            translation: opt(self.translation.as_deref(), translation_of, "translation")?,
            tracks: opt(self.tracks.as_deref(), TrackSelect::parse, "tracks")?,
            decimals: opt(self.decimals.as_deref(), decimals_of, "decimals")?,
            prefix: opt(self.prefix.as_deref(), prefix_of, "prefix")?,
            guard_space: self.guard_space,
            // 隨格式出現的選項（沒給的照原檔的寫法與設定）
            reading_bracket: self.flag("reading_bracket")?,
            dual_fold: self.flag("dual_fold")?,
            simultaneous: self.word("simultaneous", |s| match s {
                "insert" => Some(SimultaneousOutput::Insert),
                "none" => Some(SimultaneousOutput::None),
                _ => None,
            })?,
            subtitle_layout: self.word("subtitle_layout", |s| match s {
                "same" => Some(SubtitleLayout::Same),
                "separate" => Some(SubtitleLayout::Separate),
                _ => None,
            })?,
            emphasis_bold: self.flag("emphasis_bold")?,
            fix_player: self.flag("fix_player")?,
            lang_tags: self.flag("lang_tags")?,
            trailing_space: self.word("trailing_space", |s| match s {
                "keep" => Some(TrailingSpace::Keep),
                "strip" => Some(TrailingSpace::Strip),
                "add" => Some(TrailingSpace::Add),
                _ => None,
            })?,
            ass_styles: self.word("ass_styles", |s| match s {
                "keep" => Some(AssStyles::Keep),
                "tool" => Some(AssStyles::Tool),
                _ => None,
            })?,
            ass_karaoke: self.word("ass_karaoke", |s| match s {
                "keep" => Some(AssKaraoke::Keep),
                "kf" => Some(AssKaraoke::Kf),
                "k" => Some(AssKaraoke::K),
                "ko" => Some(AssKaraoke::Ko),
                _ => None,
            })?,
            plugin: self
                .extra
                .iter()
                .filter_map(|(k, v)| Some((k.strip_prefix(PLUGIN_KEY)?.to_string(), v.clone())))
                .collect(),
        })
    }

    fn flag(&self, key: &str) -> Result<Option<bool>, String> {
        self.extra
            .get(key)
            .map(|v| match v.as_str() {
                "true" => Ok(true),
                "false" => Ok(false),
                _ => Err(format!("unknown {key} `{v}`")),
            })
            .transpose()
    }

    fn word<T>(&self, key: &str, f: fn(&str) -> Option<T>) -> Result<Option<T>, String> {
        opt(self.extra.get(key).map(String::as_str), f, key)
    }

    /// 快速匯出記住的寫法（JSON；和 Qt 版 `choice` 的鍵相同）。
    #[must_use]
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        if let Some(e) = &self.encoding {
            m.insert("encoding".into(), json!(e));
        }
        if let Some(b) = self.bom {
            m.insert("bom".into(), json!(b));
        }
        if let Some(n) = &self.newline {
            m.insert("newline".into(), json!(n));
        }
        if let Some(o) = &self.offset {
            m.insert("offset".into(), json!(o));
        }
        if self.stake_tags {
            m.insert("stake_tags".into(), json!(true));
        }
        for (k, v) in [
            ("reading", &self.reading),
            ("translation", &self.translation),
            ("tracks", &self.tracks),
            ("decimals", &self.decimals),
            ("prefix", &self.prefix),
        ] {
            if let Some(v) = v {
                m.insert(k.into(), json!(v));
            }
        }
        if let Some(g) = self.guard_space {
            m.insert("guard_space".into(), json!(g));
        }
        // 隨格式出現的選項（和 Qt 版同鍵：勾選是布林、清單是字串）
        for (key, _, items, _) in EXTRAS {
            if let Some(v) = self.extra.get(*key) {
                m.insert(
                    (*key).into(),
                    if items.is_empty() {
                        json!(v == "true")
                    } else {
                        json!(v)
                    },
                );
            }
        }
        // 外掛格式的寫選項：`plugin` 底下 {鍵: 文字}（和 Qt 版同形）
        let plugin: Map<String, Value> = self
            .extra
            .iter()
            .filter_map(|(k, v)| Some((k.strip_prefix(PLUGIN_KEY)?.to_string(), json!(v))))
            .collect();
        if !plugin.is_empty() {
            m.insert("plugin".into(), Value::Object(plugin));
        }
        Value::Object(m)
    }

    #[must_use]
    pub fn from_json(v: &Value) -> Choice {
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
        Choice {
            encoding: s("encoding"),
            bom: v.get("bom").and_then(Value::as_bool),
            newline: s("newline"),
            offset: s("offset"),
            stake_tags: v.get("stake_tags").and_then(Value::as_bool) == Some(true),
            reading: s("reading"),
            translation: s("translation"),
            tracks: s("tracks"),
            decimals: s("decimals"),
            prefix: s("prefix"),
            guard_space: v.get("guard_space").and_then(Value::as_bool),
            extra: EXTRAS
                .iter()
                .filter_map(|(key, ..)| {
                    let x = v.get(*key)?;
                    let s = x
                        .as_bool()
                        .map(|b| b.to_string())
                        .or_else(|| x.as_str().map(str::to_string))?;
                    Some(((*key).to_string(), s))
                })
                .chain(
                    v.get("plugin")
                        .and_then(Value::as_object)
                        .into_iter()
                        .flatten()
                        .filter_map(|(k, x)| {
                            Some((format!("{PLUGIN_KEY}{k}"), x.as_str()?.to_string()))
                        }),
                )
                .collect(),
        }
    }
}

/// 試寫的結果。
pub struct Outcome {
    pub format: String,
    pub out: WriteOutput,
    /// 實際用的選項（對話框照它設預設值）
    pub encoding: String,
    pub bom: bool,
    pub newline: &'static str,
    pub offset: &'static str,
    pub reading: &'static str,
    pub translation: &'static str,
    pub tracks: String,
    pub decimals: String,
    pub prefix: &'static str,
    pub guard_space: bool,
    /// 隨格式出現的選項實際用的值（[`EXTRAS`] 的鍵）
    pub extra: BTreeMap<String, String>,
    /// 寫出的和讀入的原檔完全相同（只有一個檔時）
    pub shortcut: bool,
}

/// 這個格式的副檔名（不認得的寫 txt）。
#[must_use]
pub fn ext_of(fmt: &str) -> String {
    formats()
        .into_iter()
        .find(|(id, ..)| id == fmt)
        .map_or_else(|| "txt".to_string(), |(_, _, e)| e)
}

/// 試寫（不寫檔）。擋下時回核心的 `WriteError`（代碼、參數、位置）。
pub fn run(
    session: &Session,
    settings: &Settings,
    fmt: &str,
    choice: &Choice,
) -> Result<Outcome, WriteError> {
    let blocked = |m: String| WriteError {
        code: "write.unsupported".into(),
        args: std::collections::BTreeMap::new(),
        positions: Vec::new(),
        message: m,
    };
    let to = Found::parse(fmt).ok_or_else(|| blocked(format!("unknown format `{fmt}`")))?;
    let c = choice.core().map_err(blocked)?;
    let snap = session.export_snapshot();
    let baseline = snap.baseline.clone();
    let (out, opts) = crate::ext::with_host(|host| snap.write(host, settings, &to, &c))?;
    let shortcut = baseline.is_some_and(|b| out.files.len() == 1 && out.files[0].bytes == b);
    Ok(Outcome {
        format: fmt.to_string(),
        encoding: opts.encoding.name().to_ascii_lowercase(),
        bom: opts.bom,
        newline: match opts.newline {
            LineEnding::Lf => "lf",
            LineEnding::Crlf => "crlf",
            LineEnding::Cr => "cr",
        },
        offset: match opts.offset {
            OffsetOutput::KeepTag => "keep_tag",
            OffsetOutput::Apply => "apply",
        },
        reading: reading_key(opts.reading),
        translation: translation_key(opts.translation),
        tracks: opts.tracks.key(),
        decimals: match opts.decimals {
            Decimals::Auto => "auto".to_string(),
            Decimals::Fixed(n) => n.to_string(),
        },
        prefix: prefix_key(opts.prefix),
        guard_space: opts.guard_space,
        extra: extras_of(&opts),
        out,
        shortcut,
    })
}

/// 音檔的檔名（沒有音檔時 None）。
#[must_use]
pub fn audio_name(session: &Session) -> Option<String> {
    let a = session.audio()?;
    let p = a
        .absolute
        .as_ref()
        .map(|p| p.to_string_lossy().into_owned())
        .or_else(|| a.path.clone())?;
    let name = p.rsplit(['/', '\\']).next().unwrap_or("").to_string();
    (!name.is_empty()).then_some(name)
}

/// 預設檔名＝音檔的主檔名（桌面歌詞照它找歌詞；studio-ui §2.5）；沒有音檔時用原檔名。沒有工作目錄時 None。
#[must_use]
pub fn default_path(
    session: &Session,
    doc_path: Option<&Path>,
    workdir: Option<&Path>,
    fmt: &str,
) -> Option<PathBuf> {
    let stem = match audio_name(session) {
        Some(a) => Path::new(&a)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or(a),
        None => doc_path
            .and_then(Path::file_stem)
            .map_or_else(|| t("未命名"), |s| s.to_string_lossy().into_owned()),
    };
    Some(workdir?.join(format!("{stem}.{}", ext_of(fmt))))
}

/// 另存的翻譯檔：主檔名加「.後綴」。
#[must_use]
pub fn side_name(path: &Path, suffix: Option<&str>, ext: &str) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!("{stem}.{}.{ext}", suffix.unwrap_or("translation")))
}

/// 代碼的一句話（`crate::codes::code_text`；查不到時照 diagnostics §4.4 顯示代碼本身）。
#[must_use]
pub fn code_text(
    code: &str,
    args: &std::collections::BTreeMap<String, karastella_core::diag::ArgValue>,
) -> String {
    crate::codes::code_text(code, args)
}

/// 匯出後的狀態列、批次的清單最多寫幾類失去的資訊。
const LOST_NAMES: usize = 3;
/// 會失去的一類列出幾個位置（formats/README §8.3）。
const LOSS_PLACES: usize = 20;
/// 擋下匯出時列出幾個。
const BLOCKED_PLACES: usize = 200;

/// 位置寫成一行：「第 3 行第 2 個、第 5 行…」；沒列完的寫總數（Qt 版 `places_line`）。
fn places_line(s: &Session, at: &[karastella_core::diag::Location], cap: usize) -> String {
    let names: Vec<String> = at
        .iter()
        .take(cap)
        .map(|x| crate::studio_validation::place_line(&s.place(x), x))
        .filter(|x| !x.is_empty())
        .collect();
    if names.is_empty() {
        return String::new();
    }
    let line = names.join(&crate::tc("LyricsTable", "", "、"));
    if at.len() > cap {
        crate::tf(
            "Export",
            "{0}…（共 {1} 處）",
            &[&line, &at.len().to_string()],
        )
    } else {
        line
    }
}

/// 會失去的與提示（一行一項，會失去的下一行列前幾個位置；Qt 版 `summary`）。`path`＝要寫到的位置：
/// 提示裡寫的檔名照它（還沒有位置時寫「未命名」）。
#[must_use]
pub fn summary(o: &Outcome, s: &Session, path: &str) -> Vec<String> {
    use karastella_core::diag::ArgValue;
    let path = if path.is_empty() {
        let ext = o.out.files.first().map_or("lrc", |f| f.ext.as_str());
        PathBuf::from(format!("{}.{ext}", t("未命名")))
    } else {
        PathBuf::from(path)
    };
    let names: Vec<String> = output_paths(&path, o)
        .iter()
        .filter_map(|p| Some(p.file_name()?.to_string_lossy().into_owned()))
        .collect();
    let mut lines = Vec::new();
    if o.shortcut {
        lines.push(t("未經編輯，且沿用原檔的寫法：寫出的內容與原檔完全相同。"));
    }
    for l in &o.out.losses {
        let mut args = std::collections::BTreeMap::new();
        args.insert(
            "count".to_string(),
            karastella_core::diag::ArgValue::Int(i64::try_from(l.count).unwrap_or(i64::MAX)),
        );
        lines.push(crate::tf(
            "Export",
            "會失去：{0}（{1} 處）",
            &[&code_text(&l.code, &args), &l.count.to_string()],
        ));
        let at = places_line(s, &l.positions, LOSS_PLACES);
        if !at.is_empty() {
            lines.push(format!("　{at}"));
        }
    }
    for n in &o.out.notices {
        let mut args = n.args.clone();
        // 第幾個輸出檔換成它的檔名
        if let Some(ArgValue::Int(i)) = args.get("file")
            && let Some(name) = usize::try_from(*i).ok().and_then(|i| names.get(i))
        {
            args.insert("file".to_string(), ArgValue::Str(name.clone()));
        }
        lines.push(code_text(&n.code, &args));
    }
    lines
}

/// 擋下時的一句話（Qt 版 `blocked_text`）。
#[must_use]
pub fn blocked_text(e: &WriteError) -> String {
    crate::tf(
        "Export",
        "{0}（{1} 處）",
        &[&code_text(&e.code, &e.args), &e.positions.len().to_string()],
    )
}

/// 擋下時摘要寫的（dialogs §3.2）：原因、逐項的位置、怎麼改；以及第一個可以跳過去的位置。
#[must_use]
pub fn blocked_lines(
    e: &WriteError,
    s: &Session,
) -> (String, Option<karastella_core::edit::selection::Selection>) {
    use karastella_core::edit::selection::{Selection, Station};
    let mut lines = vec![format!("{}{}", t("無法匯出："), blocked_text(e))];
    let at = places_line(s, &e.positions, BLOCKED_PLACES);
    if !at.is_empty() {
        lines.push(at);
    }
    lines.push(t(
        "修改這些時間、改用 A2 或點毫秒格式，或將偏移保留為標籤，即可匯出。",
    ));
    let first = e.positions.iter().find_map(|x| {
        let p = s.place(x);
        Some(Selection::at(
            p.track_id?,
            p.line_id?,
            p.word.map_or(Station::Head, Station::Unit),
        ))
    });
    (lines.join("\n"), first)
}

/// 這次會寫出的位置：主檔，之後是另存的翻譯檔。
#[must_use]
pub fn output_paths(path: &Path, o: &Outcome) -> Vec<PathBuf> {
    let place = |(i, f): (usize, &karastella_core::formats::write::OutFile)| {
        if i == 0 || matches!(f.role, FileRole::Main) {
            path.to_path_buf()
        } else {
            side_name(path, f.suffix.as_deref(), &f.ext)
        }
    };
    o.out.files.iter().enumerate().map(place).collect()
}

/// 已經存在、而且不是上次快速匯出寫的翻譯檔（`paths` 照 [`output_paths`]；`state` 是記住的那一次）。
#[must_use]
pub fn foreign_sides(paths: &[PathBuf], state: Option<&Value>) -> Vec<String> {
    let mine = |name: &str| {
        state
            .and_then(|s| s.get("side"))
            .and_then(|s| s.get(name))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    paths
        .iter()
        .skip(1)
        .filter(|p| p.exists())
        .filter_map(|p| {
            let name = p.file_name()?.to_string_lossy().into_owned();
            // 讀不到的當作別人的：不默默取代
            file_stamp(p)
                .is_none_or(|(_, sha)| Some(sha) != mine(&name))
                .then_some(name)
        })
        .collect()
}

/// 寫不進去的原因：代碼翻成句子、連同是哪一個檔（代碼與英文細節只進記錄檔）。
fn write_failed(e: &karastella_core::sandbox::IoError) -> String {
    let path = e.path.display().to_string();
    crate::logs::studio(|l| {
        l.event(
            karastella_core::diag::Severity::Warning,
            e.code,
            &e.detail,
            &[("path", &path)],
        );
    });
    let args = std::collections::BTreeMap::from([(
        "path".to_string(),
        karastella_core::diag::ArgValue::Str(path),
    )]);
    code_text(e.code, &args)
}

/// 寫進工作目錄（含另存的翻譯檔）。回傳寫出的路徑與其中原本是連結、寫完變成一般檔案的（sandbox-paths §3.2）。
pub fn write(
    workdir: &Path,
    config_dir: Option<&Path>,
    path: &Path,
    o: &Outcome,
) -> Result<(Vec<PathBuf>, Vec<PathBuf>), String> {
    let files: Vec<(PathBuf, &Vec<u8>)> = output_paths(path, o)
        .into_iter()
        .zip(o.out.files.iter().map(|f| &f.bytes))
        .collect();
    let policy = karastella_core::sandbox::Policy {
        config_dir: config_dir.map(Path::to_path_buf),
        broad_confirmed: true,
        ..karastella_core::sandbox::Policy::default()
    };
    let sandbox =
        karastella_core::sandbox::Sandbox::open(workdir, &policy).map_err(|e| write_failed(&e))?;
    let mut links = Vec::new();
    for (p, b) in &files {
        let note = sandbox.write_atomic(p, b).map_err(|e| write_failed(&e))?;
        if note.replaced_link {
            links.push(p.clone());
        }
    }
    Ok((files.into_iter().map(|(p, _)| p).collect(), links))
}

/// 這首記住的設定複製一份給新檔的鍵（dialogs §9.3；Qt 版 `transfer_records`）。回傳要寫在狀態列的說明（沒有時空字串）。
pub fn transfer_records(
    session: &Session,
    cfg: Option<&karastella_core::sandbox::ConfigDir>,
    path: &Path,
    o: &Outcome,
) -> String {
    use karastella_core::settings::files::{RecordKind, load_records, put_record};
    let (Some(cfg), Some((sha, fmt, enc))) = (cfg, session.source_key()) else {
        return String::new();
    };
    let mut old = Map::new();
    old.insert("sha256".into(), json!(sha));
    old.insert("format".into(), json!(fmt));
    old.insert("encoding".into(), json!(enc));
    let mut record: Map<String, Value> = load_records(cfg, RecordKind::Lyrics)
        .get(&old)
        .map(|e| e.value.clone())
        .unwrap_or_default();
    // 這一首的間奏設定、演唱者的顏色照目前的（singer-display §3.4）
    crate::studio_interlude::follow(&mut record, &session.song_record_for_export().to_value());
    if !crate::studio_interlude::has_content(&record) || o.shortcut {
        return String::new();
    }
    let data = &o.out.files[0].bytes;
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let d = crate::ext::with_host(|host| {
        host.detect(data, &ext, karastella_core::encoding::Options::default())
    });
    let Some(found) = d.format else {
        return t("無法辨識寫出檔案的格式，此曲記住的設定未隨之轉換。");
    };
    let mut new = Map::new();
    new.insert(
        "sha256".into(),
        json!(karastella_core::project::audio::sha256_hex(data, &mut |_| true).unwrap_or_default()),
    );
    new.insert("format".into(), json!(found.as_str()));
    new.insert(
        "encoding".into(),
        json!(d.encoding.encoding.name().to_ascii_lowercase()),
    );
    match put_record(
        cfg,
        RecordKind::Lyrics,
        new,
        record,
        std::time::SystemTime::now(),
    ) {
        Ok(()) => String::new(),
        Err(e) => format!("{e:?}"),
    }
}

/// 比對「之後有沒有被改過」時最多讀多大：寫出的歌詞檔到不了，超過的一定不是上次寫的那一份。
const STAMP_MAX: u64 = 64 * 1024 * 1024;

/// 檔案的修改時間（奈秒）與 SHA-256（快速匯出比對「之後有沒有被改過」）。讀不到、不是一般檔或大過
/// [`STAMP_MAX`] 時 None（當作之後被改過）。
#[must_use]
pub fn file_stamp(path: &Path) -> Option<(u128, String)> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    let bytes = karastella_core::sandbox::read_any(path, STAMP_MAX).ok()?;
    Some((
        mtime,
        karastella_core::project::audio::sha256_hex(&bytes, &mut |_| true)?,
    ))
}

/// 記住這次匯出（快速匯出用；專案的工作狀態，不算未存變更）。在工作目錄外時不記。
/// `paths` 是寫出的檔，第一個是主檔。`lost`＝逐字時間沒有保留，已經問過（[`agreed`]）。
pub fn remember(
    session: &mut Session,
    workdir: &Path,
    paths: &[PathBuf],
    fmt: &str,
    choice: &Choice,
    lost: bool,
) {
    let Some(path) = paths.first() else { return };
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let Ok(rel) = real(path)
        .strip_prefix(real(workdir))
        .map(Path::to_path_buf)
    else {
        return;
    };
    let Some((mtime, sha)) = file_stamp(path) else {
        return;
    };
    let rel = rel.to_string_lossy().replace('\\', "/");
    let mut state = json!({
        "path": rel,
        "format": fmt,
        "options": choice.to_json(),
        "mtime_ns": mtime as u64,
        "sha256": sha,
        "preset": preset_of(fmt, choice),
    });
    let side: Map<String, Value> = paths[1..]
        .iter()
        .filter_map(|p| {
            let name = p.file_name()?.to_string_lossy().into_owned();
            Some((name, json!(file_stamp(p)?.1)))
        })
        .collect();
    if !side.is_empty() {
        state["side"] = Value::Object(side);
    }
    if lost {
        state[LOST] = json!(true);
    }
    session.set_quick_export(Some(state));
}

/// 專案的匯出紀錄裡記「逐字時間沒有保留，已經問過」的鍵。
const LOST: &str = "word_time_lost";

/// 匯出前要先問的（dialogs §3.1）：（有幾處逐字時間不會寫出去, 是不是只有翻譯、羅馬字的）。
///
/// - A2、點毫秒、仕様書寫得了逐字時間，它們列的 `loss.word_time` 只來自行首、行尾的空白單位（時間其實還在檔裡）：不算。
/// - 翻譯、羅馬字行中間的時間寫不出時，`loss.pair_time` 的位置記到單位（lrc-family §7.5）；只有行頭、行尾的不算。
///   這種格式寫得了逐字時間時，另存翻譯檔就留得住；寫不了的（Simple LRC、SRT、外掛格式）建議換格式。
#[must_use]
pub fn word_times_lost(fmt: &str, o: &Outcome) -> (usize, bool) {
    let timed = matches!(fmt, "a2" | "dot" | "spec");
    let of = |code: &str| o.out.losses.iter().find(|l| l.code == code);
    if !timed && let Some(l) = of("loss.word_time") {
        return (l.count, false);
    }
    match of("loss.pair_time") {
        Some(l) if l.positions.iter().any(|p| p.word.is_some()) => {
            (l.count, timed || matches!(fmt, "vtt" | "ass"))
        }
        _ => (0, false),
    }
}

/// 這份歌詞用這種格式匯出、逐字時間不會保留時，已經問過：不再問。
#[must_use]
pub fn agreed(session: &Session, fmt: &str) -> bool {
    [session.last_export(), session.quick_export()]
        .into_iter()
        .flatten()
        .any(|v| {
            v.get("format").and_then(Value::as_str) == Some(fmt)
                && v.get(LOST) == Some(&json!(true))
        })
}

/// 所選的格式不會保留逐字時間：匯出前先問的話（標題, 內容, 按鈕；預設是取消）。`paired`＝只有翻譯、羅馬字的。
#[must_use]
pub fn lost_question(fmt: &str, count: usize, paired: bool) -> (String, String, String) {
    let text = if paired {
        "以「{0}」匯出時，翻譯或羅馬字的逐字時間不會寫入檔案（{1} 行）。\n\n需要保留時，請按「取消」，再將「翻譯」改為「另存翻譯檔」。"
    } else {
        "以「{0}」匯出時，逐字時間不會寫入檔案（{1} 處）。\n\n需要保留逐字時間時，請按「取消」，再將「格式」改為「A2 LRC」。"
    };
    (
        t("逐字時間不會保留"),
        crate::tf("Export", text, &[&format_name(fmt), &count.to_string()]),
        t("仍要匯出(&E)"),
    )
}

/// 快速匯出時同樣的情況：改開「匯出歌詞」，寫在最上面的原因。
#[must_use]
pub fn lost_reason(fmt: &str) -> String {
    crate::tf(
        "Export",
        "以「{0}」匯出時，不會保留逐字時間。",
        &[&format_name(fmt)],
    )
}

/// 記住的匯出選項，每一項都認得、型別都對。
fn well_typed(options: &Value) -> bool {
    let Some(m) = options.as_object() else {
        return options.is_null();
    };
    m.iter().all(|(k, v)| match k.as_str() {
        "bom" | "stake_tags" | "guard_space" => v.is_null() || v.is_boolean(),
        "encoding" | "newline" | "offset" | "reading" | "translation" | "tracks" | "decimals"
        | "prefix" => v.is_null() || v.is_string(),
        "plugin" => {
            v.is_null()
                || v.as_object()
                    .is_some_and(|p| p.values().all(|x| x.is_string() || x.is_null()))
        }
        _ => EXTRAS.iter().any(|x| x.0 == k) && (v.is_null() || v.is_boolean() || v.is_string()),
    })
}

/// 快速匯出要怎麼做。
#[allow(clippy::large_enum_variant)] // 一次匯出只建一個，不值得裝箱
pub enum Quick {
    /// 照上次的直接寫到這裡
    Write(PathBuf, String, Choice),
    /// 改開「匯出歌詞」，附原因
    Dialog(String),
}

/// 快速匯出（Qt 版 `quick_export` 的判斷）：沒有工作目錄、還沒匯出過、資料夾不見了、檔之後被改過時改開對話框。
#[must_use]
pub fn quick(session: &Session, workdir: Option<&Path>) -> Quick {
    let Some(wd) = workdir else {
        return Quick::Dialog(t("尚未設定工作目錄。"));
    };
    let Some(state) = session.quick_export().cloned() else {
        return Quick::Dialog(t("此文件尚未匯出。"));
    };
    let rel = state.get("path").and_then(Value::as_str).unwrap_or("");
    let path = wd.join(rel);
    if !path.parent().is_some_and(Path::is_dir) {
        return Quick::Dialog(crate::tf("Export", "找不到上次匯出的資料夾：{0}", &[rel]));
    }
    if path.exists() {
        let want = (
            state
                .get("mtime_ns")
                .and_then(Value::as_u64)
                .map(u128::from),
            state
                .get("sha256")
                .and_then(Value::as_str)
                .map(str::to_string),
        );
        let now = file_stamp(&path).map(|(m, s)| (Some(m), Some(s)));
        if now != Some(want) {
            return Quick::Dialog(crate::tf(
                "Export",
                "上次匯出的檔案之後已被修改：{0}",
                &[rel],
            ));
        }
    }
    let fmt = state
        .get("format")
        .and_then(Value::as_str)
        .unwrap_or("a2")
        .to_string();
    let options = state.get("options").unwrap_or(&Value::Null);
    // 手改過、較新的版本存的：不默默當成沒選，請你再選一次
    if !well_typed(options) {
        return Quick::Dialog(String::new());
    }
    let choice = Choice::from_json(options);
    // 指定過只輸出某一條翻譯軌、那條軌之後刪掉了：不默默換成另一條，請你再選一次
    if let Some(TrackSelect::One(id)) = choice.tracks.as_deref().and_then(TrackSelect::parse)
        && !session.document().tracks.iter().any(|t| t.id == id)
    {
        return Quick::Dialog(t("找不到上次選擇要輸出的翻譯軌。"));
    }
    Quick::Write(path, fmt, choice)
}

/// 失去的資訊是哪幾類：「讀音的逐字時間、聲部」；太多時列前幾類與總數（Qt 版 `lost_names`）。
#[must_use]
pub fn lost_names(losses: &[karastella_core::formats::write::Loss]) -> String {
    let names = losses
        .iter()
        .take(LOST_NAMES)
        .map(|l| crate::codes::code_label(&l.code))
        .collect::<Vec<_>>()
        .join(&crate::tc("LyricsTable", "", "、"));
    if losses.len() > LOST_NAMES {
        crate::tf(
            "Export",
            "{0}…，共 {1} 類",
            &[&names, &losses.len().to_string()],
        )
    } else {
        names
    }
}

/// 匯出後的狀態列（Qt 版 `report`）。
#[must_use]
pub fn report(paths: &[PathBuf], o: &Outcome, note: &str, links: &[PathBuf]) -> String {
    let named = |p: &PathBuf| {
        p.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let name = paths.first().map(named).unwrap_or_default();
    let mut text = crate::tf("Export", "已匯出到 {0}", &[&name]);
    // 失去了什麼寫出來（dialogs §3.1；快速匯出不開對話框，只看得到這一行）
    if !o.out.losses.is_empty() {
        text += &crate::tf("Export", "（會失去：{0}）", &[&lost_names(&o.out.losses)]);
    }
    if !note.is_empty() {
        text.push(' ');
        text += note;
    }
    if !links.is_empty() {
        let names: Vec<String> = links.iter().map(named).collect();
        let sep = crate::tc("LyricsTable", "", "、");
        text.push(' ');
        text += &crate::tf(
            "Export",
            "原本是連結，儲存後改為一般檔案：{0}",
            &[&names.join(&sep)],
        );
    }
    text
}

/// 畫面上的字：照介面語言（情境 `Export`），拿掉助記符「(&X)」、選單路徑的 ▸ 不動（Studio 的字型有）。
fn tx(ctx: &str, src: &str) -> String {
    let s = crate::tc(ctx, "", src);
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '(' && it.peek() == Some(&'&') {
            let rest: String = it.clone().take(3).collect();
            if rest.chars().nth(2) == Some(')') {
                it.nth(2);
                continue;
            }
        }
        if c != '&' {
            out.push(c);
        }
    }
    out
}

/// 匯出對話框的欄名、清單、組的標題（不看文件；照介面語言）。Studio 開對話框時與 ui-shots 都用這一份。
pub fn dialog_texts(dlg: &crate::StudioExportDialog) {
    use slint::{ModelRc, SharedString, VecModel};
    let vm = |v: Vec<String>| {
        ModelRc::new(VecModel::from(
            v.into_iter().map(SharedString::from).collect::<Vec<_>>(),
        ))
    };
    // 助記符都留著：按鈕與勾選框（KButton／KCheck）Alt＋字母按下去，欄位前面的標籤（KBuddy）Alt＋字母把焦點移到欄位（PV-502）
    let m = |s: &str| crate::tc("Export", "", s);
    let e = m;
    dlg.set_window_title(e("匯出歌詞").into());
    dlg.set_stake_tip(
        e("沒有時間的單位與讀音的樁將寫成 99:59.99；以 {app} 重新開啟時會辨識為樁。其他播放器會將其視為實際的時間。").into(),
    );
    dlg.set_labels(vm(vec![
        e("格式(&F)："),
        e("檔案(&I)："),
        e("編碼(&C)："),
        m("加 BOM(&M)"),
        e("換行(&N)："),
        e("全曲偏移(&O)："),
        m("把樁寫成暫存標籤（施工中，99:59.99）(&U)"),
        m("瀏覽…(&B)"),
        m("匯出(&X)"),
        tx("Document", "取消"),
        e("讀音(&R)："),
        e("翻譯(&T)："),
        e("要輸出的軌(&K)："),
        e("小數位數(&D)："),
        e("演唱者前綴(&S)："),
        m("行尾結尾標籤後加空格（相容某些外部編輯器）(&G)"),
        e("預設組(&L)："),
        m("設為主要輸出（「匯出」Ctrl+E 寫入此處）(&A)"),
    ]));
    // 組的標題（Rust 版才有的分組）
    dlg.set_groups(vm(vec![
        tx("TapTablet", "輸出"),
        tx("TapTablet", "內容"),
        tx("TapTablet", "格式細節"),
    ]));
    let labels_of = |list: &[(&str, &str)]| {
        vm(list
            .iter()
            .map(|(k, zh)| {
                if k.parse::<u8>().is_ok() {
                    (*zh).to_string()
                } else {
                    e(zh)
                }
            })
            .collect())
    };
    dlg.set_readings(vm(reading_items("a2")));
    dlg.set_translations(labels_of(TRANSLATIONS));
    dlg.set_tracks(labels_of(TRACKS));
    dlg.set_decimals(labels_of(DECIMALS));
    dlg.set_prefixes(labels_of(PREFIXES));
    // 預設組：（不套用）、慣用輸出設定（＝載入選項「輸出」頁的值）、內建的幾組。
    // 選單路徑的「▸」換成「›」：Rust 版畫面的字型常沒有 ▸（同 settings_ui::glyph_safe）
    let g = |s: &str| e(s).replace('▸', "›");
    let mut presets = vec![e("（不套用）"), g("慣用輸出設定（工具 ▸ 選項 ▸ 輸出）")];
    presets.extend(PRESETS.iter().map(|p| e(p.1)));
    dlg.set_presets(vm(presets));
    dlg.set_store_text(crate::studio_transform::plain(e("儲存為慣用設定…")).into());
    dlg.set_layers_note(
        e("預設帶入順序：這個專案上次匯出的選擇 ＞ 原檔的寫法 ＞ 慣用輸出設定。變更只會記在這個專案；若要設為慣用，請按「儲存為慣用設定…」。")
            .into(),
    );
    dlg.set_formats(vm(formats().into_iter().map(|b| b.1).collect()));
    dlg.set_newlines(vm(NEWLINES.iter().map(|n| n.1.to_string()).collect()));
    dlg.set_offsets(vm(offset_items("a2")));
}

// ── 三層起點與慣用輸出設定（Rust 版照藍圖做；邏輯同 Qt 版 export.py）
//
// 對話框一開始帶入第一個有的：①這個專案上次匯出的選擇（`work.last_export`，每次匯出自動記）②原檔的寫法
// ③慣用輸出設定（選項「輸出」頁）。②③由核心算（`run` 的預設）；這裡處理①、預設組的「慣用輸出設定」（載入）、
// 「儲存為慣用設定…」（先列出會改的項目）。

/// 對話框的選項 → 慣用輸出設定的鍵（`[output]`；同 Qt 版 `HABIT_KEYS`）。小數位數另外看格式（點毫秒有自己的鍵）。
pub const HABIT_KEYS: &[(&str, &str)] = &[
    ("reading", "reading_output"),
    ("translation", "translation"),
    ("prefix", "singer_prefix"),
    ("encoding", "encoding"),
    ("bom", "bom"),
    ("newline", "newline"),
    ("offset", "offset"),
    ("guard_space", "line_end_guard_space"),
    ("trailing_space", "line_trailing_space"),
    ("reading_bracket", "reading_bracket"),
    ("dual_fold", "dual_fold"),
    ("simultaneous", "simultaneous"),
    ("subtitle_layout", "subtitle_layout"),
    ("fix_player", "fix_player"),
    ("emphasis_bold", "emphasis_bold"),
    ("lang_tags", "lang_tags"),
    ("ass_styles", "ass_styles"),
    ("ass_karaoke", "ass_karaoke"),
];

/// 對話框的選項在慣用輸出設定裡的鍵（`[output]` 底下的名稱）；不記的（要輸出的軌、暫存標籤）是 None。
#[must_use]
pub fn habit_key(key: &str, fmt: &str) -> Option<&'static str> {
    if key == "decimals" {
        return Some(if fmt == "dot" {
            "decimals_dot"
        } else {
            "decimals"
        });
    }
    HABIT_KEYS.iter().find(|(k, _)| *k == key).map(|(_, s)| *s)
}

/// 算出的讀音預設換到這個格式（dialogs §3.1；同 Qt 版 `map_reading`）：SRT 的ルビ → 不輸出、兩者 → 雙行；
/// ASS 的ルビ、兩者 → 雙行（讀入來源是有振假名語法的 ASS 時照原檔：`computed` 本來就是ルビ或兩者）。
#[must_use]
pub fn map_reading(value: &str, fmt: &str, computed: Option<&str>) -> String {
    match fmt {
        "srt" => match value {
            "ruby" => "none",
            "both" => "dual_line",
            v => v,
        },
        "ass" if matches!(value, "ruby" | "both") && !matches!(computed, Some("ruby" | "both")) => {
            "dual_line"
        }
        _ => value,
    }
    .to_string()
}

impl Choice {
    /// 選項攤平成（鍵 → 值）：勾選是 "true"／"false"、其他照字串（比對與存成慣用設定用；同 Qt 版 `choice` 的鍵）。
    #[must_use]
    pub fn flat(&self) -> BTreeMap<String, String> {
        let mut m: BTreeMap<String, String> = self.extra.clone();
        let mut put = |k: &str, v: Option<String>| {
            if let Some(v) = v {
                m.insert(k.to_string(), v);
            }
        };
        put("encoding", self.encoding.clone());
        put("bom", self.bom.map(|b| b.to_string()));
        put("newline", self.newline.clone());
        put("offset", self.offset.clone());
        put("reading", self.reading.clone());
        put("translation", self.translation.clone());
        put("tracks", self.tracks.clone());
        put("decimals", self.decimals.clone());
        put("prefix", self.prefix.clone());
        put("guard_space", self.guard_space.map(|b| b.to_string()));
        m
    }

    /// 把（鍵 → 值）蓋上去（[`Choice::flat`] 的反方向；不認得的鍵略過）。
    pub fn overlay(&mut self, m: &BTreeMap<String, String>) {
        for (k, v) in m {
            let s = Some(v.clone());
            match k.as_str() {
                "encoding" => self.encoding = s,
                "bom" => self.bom = Some(v == "true"),
                "newline" => self.newline = s,
                "offset" => self.offset = s,
                "reading" => self.reading = s,
                "translation" => self.translation = s,
                "tracks" => self.tracks = s,
                "decimals" => self.decimals = s,
                "prefix" => self.prefix = s,
                "guard_space" => self.guard_space = Some(v == "true"),
                key if key.starts_with(PLUGIN_KEY) || EXTRAS.iter().any(|d| d.0 == key) => {
                    self.extra.insert(key.to_string(), v.clone());
                }
                _ => {}
            }
        }
    }
}

/// 這個專案上次匯出的選擇（格式、選項）；沒有或寫法不對時 None。
#[must_use]
pub fn last_of(session: &Session) -> Option<(String, Choice)> {
    let v = session.last_export()?;
    let fmt = v.get("format")?.as_str()?;
    if !formats().iter().any(|b| b.0 == fmt) {
        return None;
    }
    let choice = v.get("options").map(Choice::from_json).unwrap_or_default();
    Some((fmt.to_string(), choice))
}

/// 每次匯出都記（第一層；不算未存變更，存專案時一併寫入）。暫存標籤不記（每次都從不勾開始）。
/// `lost`＝逐字時間沒有保留，已經問過（[`agreed`]）。
pub fn remember_last(session: &mut Session, fmt: &str, choice: &Choice, lost: bool) {
    let mut c = choice.clone();
    c.stake_tags = false;
    let mut v = json!({ "format": fmt, "options": c.to_json() });
    if lost {
        v[LOST] = json!(true);
    }
    session.set_last_export(Some(v));
}

/// 上次匯出的選擇用在這個格式（同 Qt 版 `carry_last`）：同一種格式照用；別種格式讀音照樣對映、外掛自己的寫選項不帶。
#[must_use]
pub fn carry_last(
    last_fmt: &str,
    last: &Choice,
    fmt: &str,
    computed_reading: Option<&str>,
) -> BTreeMap<String, String> {
    let mut m = last.flat();
    m.remove("stake_tags");
    if last_fmt != fmt {
        m.retain(|k, _| !k.starts_with(PLUGIN_KEY));
    }
    if last_fmt != fmt
        && let Some(r) = m.get("reading").cloned()
    {
        m.insert("reading".into(), map_reading(&r, fmt, computed_reading));
    }
    m
}

/// 慣用輸出設定（`[output]` 的值；設定檔沒寫的鍵用出廠預設值）。
#[must_use]
pub fn habit_values(
    layer: Option<&karastella_core::settings::Layer>,
) -> BTreeMap<String, karastella_core::settings::Value> {
    let mut m: BTreeMap<String, karastella_core::settings::Value> =
        karastella_core::settings::defaults::defaults()
            .into_iter()
            .filter(|(t, _, _)| *t == "output")
            .map(|(_, k, v)| (k.to_string(), v))
            .collect();
    if let Some(l) = layer {
        for (path, v) in &l.values {
            if path.len() == 2 && path[0] == "output" {
                m.insert(path[1].clone(), v.clone());
            } else if path.len() == 1
                && path[0] == "output"
                && let karastella_core::settings::Value::Table(t) = v
            {
                for (k, x) in t {
                    m.insert(k.clone(), x.clone());
                }
            }
        }
    }
    m
}

fn value_text(v: &karastella_core::settings::Value) -> Option<String> {
    use karastella_core::settings::Value as V;
    match v {
        V::Str(s) => Some(s.clone()),
        V::Bool(b) => Some(b.to_string()),
        V::Int(i) => Some(i.to_string()),
        _ => None,
    }
}

/// 慣用輸出設定換成對話框的選項（照這個格式；同 Qt 版 `habit_options`）。`computed` 是核心算出的預設
/// （「照來源」一類沒寫時用它）。
#[must_use]
pub fn habit_choice(
    vals: &BTreeMap<String, karastella_core::settings::Value>,
    fmt: &str,
    computed: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut o = BTreeMap::new();
    for (key, skey) in HABIT_KEYS {
        let v = vals.get(*skey).and_then(value_text);
        let v = match *key {
            "bom" => Some(match v.as_deref() {
                None | Some("auto") => (fmt == "ass").to_string(),
                Some(x) => (x == "true").to_string(),
            }),
            "subtitle_layout" if v.is_none() => {
                Some(if fmt == "ass" { "separate" } else { "same" }.into())
            }
            "ass_styles" | "ass_karaoke" if v.is_none() => Some(
                computed
                    .get(*key)
                    .cloned()
                    .unwrap_or_else(|| if *key == "ass_styles" { "tool" } else { "kf" }.into()),
            ),
            "reading" => Some(map_reading(
                v.as_deref().unwrap_or("ruby"),
                fmt,
                computed.get("reading").map(String::as_str),
            )),
            _ => v,
        };
        if let Some(v) = v {
            o.insert((*key).to_string(), v);
        }
    }
    let dk = if fmt == "dot" {
        "decimals_dot"
    } else {
        "decimals"
    };
    o.insert(
        "decimals".into(),
        vals.get(dk)
            .and_then(value_text)
            .unwrap_or_else(|| "auto".into()),
    );
    o
}

/// 對話框的值 → 設定檔裡的值（小數位數：「自動」是字串、其他是整數；勾選是布林）。
#[must_use]
pub fn to_setting(key: &str, value: &str) -> karastella_core::settings::Value {
    use karastella_core::settings::Value as V;
    let bool_keys = [
        "bom",
        "guard_space",
        "reading_bracket",
        "dual_fold",
        "fix_player",
        "emphasis_bold",
        "lang_tags",
    ];
    if key == "decimals" {
        return value
            .parse::<i64>()
            .map_or_else(|_| V::Str("auto".into()), V::Int);
    }
    if bool_keys.contains(&key) {
        return V::Bool(value == "true");
    }
    V::Str(value.to_string())
}

/// 「儲存為慣用設定…」會改的一項。
#[derive(Clone, Debug, PartialEq)]
pub struct HabitChange {
    /// `[output]` 底下的鍵
    pub setting: String,
    /// 寫進設定檔的值
    pub value: karastella_core::settings::Value,
    /// 對話框的鍵（"format"＝格式）、原本的值、新的值（給人看的清單用）
    pub key: String,
    pub old: String,
    pub new: String,
}

/// 「儲存為慣用設定…」會改的。只看這個格式用得到的選項（`current` 只含畫面上有的；同 Qt 版 `habit_changes`）。
/// 格式不同時第一項是格式。
#[must_use]
pub fn habit_changes(
    vals: &BTreeMap<String, karastella_core::settings::Value>,
    fmt: &str,
    current: &BTreeMap<String, String>,
    computed: &BTreeMap<String, String>,
) -> Vec<HabitChange> {
    let habit = habit_choice(vals, fmt, computed);
    let mut out = Vec::new();
    let old_fmt = vals.get("format").and_then(value_text).unwrap_or_default();
    if old_fmt != fmt {
        out.push(HabitChange {
            setting: "format".into(),
            value: karastella_core::settings::Value::Str(fmt.into()),
            key: "format".into(),
            old: old_fmt,
            new: fmt.into(),
        });
    }
    for (key, value) in current {
        let Some(skey) = habit_key(key, fmt) else {
            continue;
        };
        let old = habit.get(key).cloned().unwrap_or_default();
        if old == *value {
            continue;
        }
        out.push(HabitChange {
            setting: skey.into(),
            value: to_setting(key, value),
            key: key.clone(),
            old,
            new: value.clone(),
        });
    }
    out
}

/// 預設組下拉裡「慣用輸出設定」那一項的位置（0 是「不套用」；內建的幾組從 2 開始）。
pub const HABIT_PRESET: i32 = 1;

/// 變更清單的一行：「讀音：ルビ → 不輸出」（欄名去掉助記符與冒號；值照畫面上的寫法）。
#[must_use]
pub fn change_line(c: &HabitChange) -> String {
    let plain = |s: &str| {
        crate::studio_transform::plain(tx("Export", s))
            .trim_end_matches(['：', ':'])
            .trim()
            .to_string()
    };
    let label = match c.key.as_str() {
        "format" => plain("格式(&F)："),
        "encoding" => plain("編碼(&C)："),
        "bom" => plain("加 BOM(&M)"),
        "newline" => plain("換行(&N)："),
        "offset" => plain("全曲偏移(&O)："),
        "reading" => plain("讀音(&R)："),
        "translation" => plain("翻譯(&T)："),
        "decimals" => plain("小數位數(&D)："),
        "prefix" => plain("演唱者前綴(&S)："),
        "guard_space" => plain("行尾結尾標籤後加空格（相容某些外部編輯器）(&G)"),
        k => EXTRAS
            .iter()
            .find(|d| d.0 == k)
            .map_or_else(|| k.to_string(), |d| plain(d.1)),
    };
    let text = |v: &str| -> String {
        let pick = |list: &[(&str, &str)]| {
            list.iter().find(|x| x.0 == v).map(|x| {
                if x.0.parse::<u8>().is_ok() {
                    x.1.to_string()
                } else {
                    tx("Export", x.1)
                }
            })
        };
        let found = match c.key.as_str() {
            "format" => formats().into_iter().find(|b| b.0 == v).map(|b| b.1),
            "reading" => pick(READINGS),
            "translation" => pick(TRANSLATIONS),
            "decimals" => pick(DECIMALS),
            "prefix" => pick(PREFIXES),
            "newline" => NEWLINES.iter().find(|n| n.0 == v).map(|n| n.1.to_string()),
            "offset" => Some(tx(
                "Export",
                if v == "apply" {
                    "換算至時間"
                } else {
                    "保留為偏移標籤"
                },
            )),
            "encoding" => Some(v.to_string()),
            k => EXTRAS.iter().find(|d| d.0 == k).and_then(|d| {
                if d.2.is_empty() {
                    None
                } else {
                    d.2.iter().find(|x| x.0 == v).map(|x| tx("Export", x.1))
                }
            }),
        };
        found.unwrap_or_else(|| match v {
            "true" => tx("Export", "勾選"),
            "false" => tx("Export", "不勾選"),
            other => other.to_string(),
        })
    };
    crate::tf(
        "Export",
        "{0}：{1} → {2}",
        &[&label, &text(&c.old), &text(&c.new)],
    )
}

/// 桌面歌詞找不找得到寫出的這個檔（dialogs §3.1；Qt 版 `Exporter.lyrics_hint`）：和歌詞探索同一套比對，回一句話。
/// `audio`：這個專案的音檔的檔名。
#[must_use]
pub fn lyrics_hint(
    audio: Option<&str>,
    path: &Path,
    workdir: Option<&Path>,
    layer: Option<&karastella_core::settings::Layer>,
) -> String {
    use karastella_core::discovery::{exact_key, ext_rank, fuzzy_key};
    use karastella_core::settings::Value as Conf;
    let Some(audio) = audio.filter(|a| !a.is_empty()) else {
        return t("桌面歌詞依音檔的檔名尋找歌詞：此專案尚無音檔，無法判斷。");
    };
    if workdir.is_none_or(|w| path.parent() != Some(w)) {
        return t("桌面歌詞不會在此處找到它：工作目錄僅搜尋最上層。");
    }
    let ext = path
        .extension()
        .map(|x| x.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if ext_rank(&ext, &crate::ext::read_extensions()).is_none() {
        return t("桌面歌詞不會找到它：這個副檔名不是桌面歌詞讀的歌詞格式。");
    }
    let stem = |p: &Path| {
        p.file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let (song, lyric) = (stem(Path::new(audio)), stem(path));
    if exact_key(&song) != exact_key(&lyric) {
        if fuzzy_key(&song) != fuzzy_key(&lyric) {
            return t("桌面歌詞不會找到它：主檔名和音檔（{0}）不同。").replace("{0}", &song);
        }
        if layer.and_then(|l| l.get(&["discovery", "fuzzy_match"])) == Some(&Conf::Bool(false)) {
            return t("桌面歌詞將找不到此檔案：主檔名僅符合模糊比對，而模糊比對已關閉。");
        }
    }
    // 沒設時的順序：工作目錄排第一
    let rank = match layer.and_then(|l| l.get(&["discovery", "order"])) {
        Some(Conf::List(v)) => v
            .iter()
            .position(|x| matches!(x, Conf::Str(s) if s == "workdir")),
        _ => Some(0),
    };
    match rank {
        None => t("桌面歌詞不會找到它：歌詞探索已停用工作目錄。"),
        Some(0) => t("桌面歌詞播這首（{0}）時會找到它。").replace("{0}", audio),
        Some(n) => {
            t("桌面歌詞會找到它，但工作目錄排在第 {0} 順位：順位較前的來源有舊檔時，將優先使用該檔案。")
                .replace("{0}", &(n + 1).to_string())
        }
    }
}

/// 要取代的檔現在的修改時間（取代前的詢問；Qt 版 `confirm_replace`）：一個檔只寫時間，好幾個時一行一個。
#[must_use]
pub fn replaced_text(paths: &[PathBuf]) -> String {
    let when = |p: &PathBuf| {
        std::fs::metadata(p)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|d| i64::try_from(d.as_secs()).ok())
            .map_or_else(|| "—".to_string(), crate::studio_recovery::local_text)
    };
    let list = match paths {
        [p] => when(p),
        _ => paths
            .iter()
            .map(|p| {
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned());
                format!("\n　{}　{}", name.unwrap_or_default(), when(p))
            })
            .collect(),
    };
    t("現有的檔案：{0}\n本次匯出：現在").replace("{0}", &list)
}

#[cfg(test)]
mod habit_tests {
    use super::*;
    use karastella_core::settings::{Layer, Value};

    #[test]
    fn reading_maps_to_subtitle_formats() {
        assert_eq!(map_reading("ruby", "srt", None), "none");
        assert_eq!(map_reading("both", "srt", None), "dual_line");
        assert_eq!(map_reading("ruby", "ass", None), "dual_line");
        assert_eq!(map_reading("ruby", "ass", Some("ruby")), "ruby");
        assert_eq!(map_reading("ruby", "a2", None), "ruby");
    }

    #[test]
    fn habit_comes_from_defaults_and_the_settings_file() {
        let none = habit_values(None);
        let h = habit_choice(&none, "a2", &BTreeMap::new());
        assert_eq!(h.get("reading").map(String::as_str), Some("ruby"));
        assert_eq!(h.get("bom").map(String::as_str), Some("false"));
        assert_eq!(h.get("decimals").map(String::as_str), Some("auto"));
        let ass = habit_choice(&none, "ass", &BTreeMap::new());
        assert_eq!(ass.get("bom").map(String::as_str), Some("true"));
        let mut l = Layer::default();
        l.values.insert(
            vec!["output".into(), "newline".into()],
            Value::Str("crlf".into()),
        );
        l.values
            .insert(vec!["output".into(), "decimals_dot".into()], Value::Int(3));
        let v = habit_values(Some(&l));
        let h = habit_choice(&v, "dot", &BTreeMap::new());
        assert_eq!(
            (h["newline"].as_str(), h["decimals"].as_str()),
            ("crlf", "3")
        );
    }

    #[test]
    fn changes_list_only_what_differs_and_store_typed_values() {
        let v = habit_values(None);
        let mut cur = BTreeMap::new();
        cur.insert("newline".to_string(), "crlf".to_string());
        cur.insert("reading".to_string(), "none".to_string());
        cur.insert("tracks".to_string(), "all".to_string());
        cur.insert("decimals".to_string(), "2".to_string());
        let ch = habit_changes(&v, "srt", &cur, &BTreeMap::new());
        let keys: Vec<&str> = ch.iter().map(|c| c.setting.as_str()).collect();
        // 格式 a2 → srt；SRT 的讀音預設本來就對映成「不輸出」，一樣就不列；要輸出的軌不記
        assert_eq!(keys, ["format", "decimals", "newline"]);
        assert_eq!(ch[1].value, Value::Int(2));
    }

    #[test]
    fn last_export_carries_over_without_stake_tags() {
        let mut c = Choice {
            reading: Some("both".into()),
            stake_tags: true,
            ..Choice::default()
        };
        c.extra.insert("dual_fold".into(), "true".into());
        let m = carry_last("a2", &c, "srt", None);
        assert_eq!(m.get("reading").map(String::as_str), Some("dual_line"));
        assert!(!m.contains_key("stake_tags"));
        let mut back = Choice::default();
        back.overlay(&m);
        assert_eq!(
            back.extra.get("dual_fold").map(String::as_str),
            Some("true")
        );
    }

    /// 雙行冗餘摺疊：同一個 cue 時固定勾著，換回各自一個時是你原本選的。
    #[test]
    fn a_fixed_choice_gives_back_your_own() {
        let around = |layout| Around {
            fmt: "srt",
            reading: "dual_line",
            translation: "none",
            layout,
        };
        let vals = BTreeMap::from([
            ("subtitle_layout".to_string(), "separate".to_string()),
            ("dual_fold".to_string(), "false".to_string()),
        ]);
        let (c, d) = extra_rows("srt", false, ("dual_line", "none"), &vals);
        let mut r = c
            .into_iter()
            .chain(d)
            .find(|r| r.key == "dual_fold")
            .unwrap();
        assert!(!r.checked && r.enabled);
        assert!(relock(&mut r, around("same")));
        assert!(r.checked && !r.enabled);
        assert!(relock(&mut r, around("separate")));
        assert!(!r.checked && r.enabled);
    }

    /// 外掛格式的寫選項：記住的寫法和 Qt 版同形、讀得回來；換成別種格式時不帶；值不合的不套用。
    #[test]
    fn plugin_options_are_remembered_for_the_same_format() {
        let mut c = Choice::default();
        c.extra.insert("plugin.unit".into(), "cs".into());
        c.extra.insert("dual_fold".into(), "true".into());
        let v = c.to_json();
        assert_eq!(v["plugin"], serde_json::json!({"unit": "cs"}));
        assert_eq!(Choice::from_json(&v), c);
        let same = carry_last("ext:x:one", &c, "ext:x:one", None);
        assert_eq!(same.get("plugin.unit").map(String::as_str), Some("cs"));
        let mut back = Choice::default();
        back.overlay(&same);
        assert_eq!(back.extra, c.extra);
        let other = carry_last("ext:x:one", &c, "a2", None);
        assert!(!other.contains_key("plugin.unit"), "{other:?}");
        assert_eq!(other.get("dual_fold").map(String::as_str), Some("true"));
        let mut row = crate::ExportExtra {
            key: "plugin.depth".into(),
            number: true,
            value: 3,
            minimum: -5,
            maximum: 9,
            ..Default::default()
        };
        assert!(fill_plugin(&mut row, "7"));
        assert_eq!(row.value, 7);
        for bad in ["10", "x", ""] {
            assert!(fill_plugin(&mut row, bad));
            assert_eq!(row.value, 7, "{bad}");
        }
        row.key = "dual_fold".into();
        assert!(!fill_plugin(&mut row, "true"));
    }

    #[test]
    fn the_hint_says_whether_desktop_lyrics_will_find_it() {
        let wd = Path::new("C:/work");
        let hint =
            |audio: Option<&str>, file: &str, layer: Option<&karastella_core::settings::Layer>| {
                lyrics_hint(audio, &wd.join(file), Some(wd), layer)
            };
        let ok = "桌面歌詞播這首（A song.flac）時會找到它。";
        assert_eq!(hint(Some("A song.flac"), "A song.lrc", None), ok);
        assert!(hint(None, "A song.lrc", None).contains("尚無音檔"));
        assert!(hint(Some("A song.flac"), "sub/A song.lrc", None).contains("最上層"));
        assert!(hint(Some("A song.flac"), "A song.docx", None).contains("副檔名"));
        assert!(hint(Some("A song.flac"), "B.lrc", None).contains("A song"));
        use karastella_core::settings::Value as Conf;
        let mut l = karastella_core::settings::Layer::default();
        l.values.insert(
            vec!["discovery".into(), "order".into()],
            Conf::List(vec![
                Conf::Str("sidecar".into()),
                Conf::Str("workdir".into()),
            ]),
        );
        assert!(hint(Some("A song.flac"), "A song.lrc", Some(&l)).contains("第 2 順位"));
        l.values.insert(
            vec!["discovery".into(), "order".into()],
            Conf::List(vec![Conf::Str("sidecar".into())]),
        );
        assert!(hint(Some("A song.flac"), "A song.lrc", Some(&l)).contains("已停用工作目錄"));
    }
}
