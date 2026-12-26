//! 鍵一覽（`docs/spec/settings.md` §8）：每個鍵的型別、範圍與能不能被專案覆寫（§4）。
//!
//! 預設值寫「設計時定」的鍵（介面用的）只檢查型別。

/// 值的種類與範圍。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Bool,
    /// 整數，含兩端。
    Int {
        min: i64,
        max: i64,
    },
    /// 範圍設計時定的整數（只檢查型別，範圍照 §5 的一般上限）。
    IntAny,
    /// 數字（整數或小數），含兩端。
    Num {
        min: f64,
        max: f64,
    },
    Enum(&'static [&'static str]),
    /// `auto` 或範圍內的整數（小數位數）。
    AutoInt {
        min: i64,
        max: i64,
    },
    /// `auto` 或布林（BOM）。
    AutoBool,
    /// 字串，最長幾個字（Unicode 純量值）；`min_chars` 是最短。
    Str {
        min_chars: usize,
        max_chars: usize,
    },
    /// 字串陣列：最多幾個、每個最長幾個字（至少 1 個字）。
    StrList {
        max_items: usize,
        max_chars: usize,
    },
    /// 陣列，每個值都在列舉裡、不重複。
    EnumList(&'static [&'static str]),
    /// WHATWG 編碼標籤（encoding-detection §7.7）。
    Label,
    /// 輸出格式（`a2`…`ass`、`ext:<外掛 id>:<格式 id>`）。
    Format,
    /// 路徑（字串）。
    Path,
    /// 路徑陣列。
    PathList {
        max_items: usize,
    },
    /// 表格：鍵是名稱，值是布林（切分規則、時間軸的軌道）。
    BoolTable,
    /// 任何值（設計時定的結構：校正值、歌詞資料夾、實體鍵位）。
    Any,
}

/// 一個固定的鍵。
#[derive(Clone, Copy, Debug)]
pub struct Key {
    pub table: &'static str,
    pub name: &'static str,
    pub kind: Kind,
    /// 能不能被專案覆寫（§4）。
    pub project: bool,
}

const fn k(table: &'static str, name: &'static str, kind: Kind, project: bool) -> Key {
    Key {
        table,
        name,
        kind,
        project,
    }
}

const B: Kind = Kind::Bool;
const fn int(min: i64, max: i64) -> Kind {
    Kind::Int { min, max }
}
const fn s(max_chars: usize) -> Kind {
    Kind::Str {
        min_chars: 0,
        max_chars,
    }
}
/// 資源上限：內建預設～4 倍（§8.15）。
const fn limit(default: i64) -> Kind {
    Kind::Int {
        min: default,
        max: default * 4,
    }
}

/// 一般的上限（§5：表裡沒寫範圍時）。
pub const MAX_STR: usize = 1024;
pub const MAX_ITEMS: usize = 64;

pub const READING: &[&str] = &["ruby", "dual_line", "both", "none"];
pub const TRANSLATION: &[&str] = &["inline", "separate", "none"];
/// 別的 App 要出聲、來電時怎麼處理（`[player] android_focus_*`、`android_call`）。
const FOCUS: &[&str] = &["pause", "pause_resume", "ignore"];
/// 拔掉耳機、藍牙斷線時怎麼處理。
const UNPLUG: &[&str] = &["pause", "warn", "ignore"];

/// 全部固定的鍵（§8）。
pub const KEYS: &[Key] = &[
    // §8.1 [general]
    k("general", "workdir", Kind::Path, false),
    k(
        "general",
        "ui_language",
        Kind::Enum(&["system", "zh-Hant-TW", "ja", "en", "ko"]),
        false,
    ),
    k(
        "general",
        "appearance",
        Kind::Enum(&["system", "light", "dark"]),
        false,
    ),
    k("general", "text_scale", Kind::IntAny, false),
    k(
        "general",
        "autosave_minutes",
        Kind::Int { min: 1, max: 60 },
        false,
    ),
    k("general", "startup_workspace", s(64), false),
    // §8.2 [output]
    k("output", "format", Kind::Format, true),
    k("output", "reading_output", Kind::Enum(READING), true),
    k("output", "reading_bracket", B, true),
    k("output", "dual_fold", B, true),
    k("output", "translation", Kind::Enum(TRANSLATION), true),
    k(
        "output",
        "subtitle_layout",
        Kind::Enum(&["same", "separate"]),
        true,
    ),
    k(
        "output",
        "simultaneous",
        Kind::Enum(&["insert", "none"]),
        true,
    ),
    k(
        "output",
        "singer_prefix",
        Kind::Enum(&["keep", "rebuild", "none"]),
        true,
    ),
    k("output", "emphasis_bold", B, true),
    k("output", "offset", Kind::Enum(&["keep_tag", "apply"]), true),
    k("output", "decimals", Kind::AutoInt { min: 0, max: 3 }, true),
    k(
        "output",
        "decimals_dot",
        Kind::AutoInt { min: 1, max: 3 },
        true,
    ),
    k("output", "encoding", Kind::Label, true),
    k("output", "bom", Kind::AutoBool, true),
    k("output", "newline", Kind::Enum(&["lf", "crlf", "cr"]), true),
    k("output", "line_end_guard_space", B, true),
    k(
        "output",
        "line_trailing_space",
        Kind::Enum(&["keep", "add", "strip"]),
        true,
    ),
    k("output", "fix_player", B, true),
    k("output", "lang_tags", B, true),
    k("output", "ass_styles", Kind::Enum(&["keep", "tool"]), true),
    k(
        "output",
        "ass_karaoke",
        Kind::Enum(&["keep", "kf", "k", "ko"]),
        true,
    ),
    // §8.3 [conventions]（profiles 另外處理）
    k("conventions", "profile", s(64), false),
    k("conventions", "recognize_info", B, false),
    k(
        "conventions",
        "end_marker_words",
        Kind::StrList {
            max_items: 64,
            max_chars: 32,
        },
        false,
    ),
    k(
        "conventions",
        "all_names",
        Kind::StrList {
            max_items: 64,
            max_chars: 32,
        },
        false,
    ),
    k("conventions", "recognize_prefix", B, false),
    k("conventions", "recognize_split", B, false),
    k("conventions", "recognize_layers", B, false),
    // 自動分軌的照位置補判（authoring-conventions §6.20；A：預設開）
    k("conventions", "recognize_position_fill", B, false),
    // §8.4 [metadata]
    k(
        "metadata",
        "artist_separators",
        Kind::StrList {
            max_items: 16,
            max_chars: 16,
        },
        false,
    ),
    k("metadata", "artist_join_separator", s(16), true),
    k(
        "metadata",
        "credit_label_profile",
        Kind::Enum(&["ja"]),
        true,
    ),
    k("metadata", "normalize_enabled", B, true),
    k(
        "metadata",
        "normalize_colon",
        Kind::Enum(&["fullwidth", "halfwidth", "keep"]),
        true,
    ),
    k(
        "metadata",
        "normalize_title_case",
        Kind::Enum(&["keep", "as_display", "lower", "title"]),
        true,
    ),
    // §8.5 [legacy]
    k(
        "legacy",
        "space_markers",
        Kind::StrList {
            max_items: 8,
            max_chars: 1,
        },
        false,
    ),
    k(
        "legacy",
        "boundary_marker",
        Kind::Str {
            min_chars: 1,
            max_chars: 1,
        },
        false,
    ),
    k("legacy", "strip_on_import", B, false),
    // §8.6 [timing]
    k("timing", "last_word_cap_ms", int(1000, 60_000), false),
    k("timing", "stall_untagged_safe_render", B, false),
    k("timing", "stall_include_sokuon", B, false),
    k("timing", "kana_whole_reading", B, false),
    k(
        "timing",
        "stall_autofill_write",
        Kind::Enum(&["off", "tap", "exit"]),
        true,
    ),
    k("timing", "stall_autofill_offset_ms", int(0, 1000), true),
    k(
        "timing",
        "stall_autofill_detect_gap_ms",
        int(0, 10_000),
        true,
    ),
    k("timing", "stall_autofill_include_space", B, true),
    k("timing", "stall_autofill_include_symbol", B, true),
    // §8.8 [editor]、[tap]、[audio]
    k("editor", "show_whitespace", B, false),
    k(
        "editor",
        "whitespace_style",
        Kind::Enum(&["dot", "box", "underline", "none"]),
        false,
    ),
    k("editor", "segment_rules", Kind::BoolTable, true),
    k(
        "editor",
        "latin_split",
        Kind::Enum(&["word", "letter"]),
        true,
    ),
    k(
        "editor",
        "time_format",
        Kind::Enum(&["mmss", "seconds"]),
        false,
    ),
    k("editor", "track_lanes", Kind::BoolTable, false),
    k("editor", "follow_playhead", B, false),
    // 人體工學（docs/design/studio-ergonomics.md）：時間軸不加修飾鍵的滾輪、跟隨播放頭三選一（新鍵沒寫時照舊讀
    // follow_playhead）、歌詞表的密度、字型與基準字級（空字串＝系統預設）
    k(
        "editor",
        "timeline_wheel",
        Kind::Enum(&["vertical", "horizontal", "zoom"]),
        false,
    ),
    // 觸控打點鈕放哪裡（docs/design/tablet-adaptation.md §2）
    k(
        "editor",
        "tap_pad",
        Kind::Enum(&["bottom", "toolbar"]),
        false,
    ),
    k(
        "editor",
        "timeline_follow",
        Kind::Enum(&["page", "center", "off"]),
        false,
    ),
    k(
        "editor",
        "table_density",
        Kind::Enum(&["compact", "standard", "loose"]),
        false,
    ),
    k("editor", "table_font", s(MAX_STR), false),
    k("editor", "table_font_size", int(6, 72), false),
    // 播放頭倒退／前進（／．）的步距（毫秒）：不加修飾、Shift、Ctrl、Alt（PV-142）
    k("editor", "seek_step_ms", int(100, 60_000), false),
    k("editor", "seek_step_shift_ms", int(100, 60_000), false),
    k("editor", "seek_step_ctrl_ms", int(100, 60_000), false),
    k("editor", "seek_step_alt_ms", int(100, 60_000), false),
    k("editor", "snap_zero_crossing", B, false),
    k("editor", "snap_beat", B, false),
    // 停著時在時間軸拖曳單位的邊界：聽得到那個位置
    k("editor", "drag_audition", B, false),
    k("tap", "preroll_s", Kind::Num { min: 0.0, max: 5.0 }, false),
    k("tap", "word_line_end_stop", B, false),
    // 遊戲手把打點（quick-tap §3）：用不用、哪個動作用哪幾顆（只存改過的；內容由 pad::PadMap 檢查）、每一支的延遲校正
    k("tap", "gamepad", B, false),
    k("tap", "gamepad_keys", Kind::Any, false),
    k("tap", "gamepad_calibration", Kind::Any, false),
    k("audio", "output_device", s(MAX_STR), false),
    k("audio", "calibration", Kind::Any, false),
    // §8.9 [shortcuts]（QAction ID 另外處理）
    k("shortcuts", "tap_keys", Kind::Any, false),
    // §8.10 [logging]
    k("logging", "studio", B, false),
    k("logging", "lyrics", B, false),
    k("logging", "max_mb", int(1, 100), false),
    k("logging", "keep_files", int(1, 20), false),
    // §8.11 [discovery]
    k(
        "discovery",
        "order",
        Kind::EnumList(&["workdir", "sidecar", "folder", "embedded"]),
        false,
    ),
    k("discovery", "lyric_folders", Kind::Any, false),
    k("discovery", "fuzzy_match", B, false),
    // [fonts]：字型資料夾與字型管理庫（docs/design/font-library.md）。桌面與 Android 同一套鍵，不給專案覆寫
    k(
        "fonts",
        "extra_dirs",
        Kind::PathList { max_items: 16 },
        false,
    ),
    k(
        "fonts",
        "disabled",
        Kind::StrList {
            max_items: 1000,
            max_chars: 200,
        },
        false,
    ),
    // 字型家族 → 來源（user／extra／program／system）：同名時改用哪一份
    k("fonts", "prefer", Kind::Any, false),
    // §8.11b [player]（Android 的播放器；其他平台不用，照樣驗證、保留）
    k("player", "android_focus_loss", Kind::Enum(FOCUS), false),
    k(
        "player",
        "android_focus_transient",
        Kind::Enum(FOCUS),
        false,
    ),
    k(
        "player",
        "android_focus_duck",
        Kind::Enum(&["duck", "pause_resume", "ignore"]),
        false,
    ),
    k("player", "android_call", Kind::Enum(FOCUS), false),
    k(
        "player",
        "android_alarm",
        Kind::Enum(&["transient", "pause"]),
        false,
    ),
    k("player", "android_unplug_wired", Kind::Enum(UNPLUG), false),
    k("player", "android_unplug_bt", Kind::Enum(UNPLUG), false),
    k(
        "player",
        "android_replug",
        Kind::Enum(&["stay", "resume"]),
        false,
    ),
    k(
        "player",
        "safe_area",
        Kind::Enum(&["auto", "on", "off"]),
        false,
    ),
    k(
        "player",
        "loading_style",
        Kind::Enum(&["star", "sparkles", "bar"]),
        false,
    ),
    // §8.12 [plugins]（options 另外處理）
    k(
        "plugins",
        "search_paths",
        Kind::PathList { max_items: 16 },
        false,
    ),
    k(
        "plugins",
        "disabled",
        Kind::StrList {
            max_items: MAX_ITEMS,
            max_chars: 64,
        },
        false,
    ),
    k("plugins", "call_budget", int(100, 20_000), false),
    k("plugins", "sniff_budget", int(5, 500), false),
    k("plugins", "memory_limit_mb", int(64, 1024), false),
    // §8.15 [limits]
    k("limits", "file_mb", limit(32), false),
    k("limits", "lines", limit(100_000), false),
    k("limits", "units", limit(2_000_000), false),
    k("limits", "line_kb", limit(64), false),
    k("limits", "read_time_ms", limit(2000), false),
    k("limits", "diagnostics_per_code", limit(200), false),
    k("limits", "split_time_ms", limit(2000), false),
    // §8.16 [advanced]：畫面上沒有的暫時開關（settings::temporary，過期自動拿掉）
    k("advanced", "unlimited_project_sources", B, false),
];

/// 表格的種類（§8）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Table {
    /// 只有 [`KEYS`] 裡的鍵。
    Fixed,
    /// 結構設計時定（桌面歌詞、Studio 預覽）：整個表都收，只檢查是表格。
    Open,
}

/// 認得的表格（不含另外處理的 profiles、options、reminders、shortcuts 的動態鍵）。
pub fn table(name: &str) -> Option<Table> {
    match name {
        "general" | "output" | "conventions" | "metadata" | "legacy" | "timing" | "reminders"
        | "editor" | "tap" | "audio" | "shortcuts" | "logging" | "discovery" | "fonts"
        | "player" | "plugins" | "privacy" | "limits" | "advanced" => Some(Table::Fixed),
        "overlay" | "preview" => Some(Table::Open),
        _ => None,
    }
}

/// 找固定的鍵。
pub fn key(table: &str, name: &str) -> Option<&'static Key> {
    KEYS.iter().find(|k| k.table == table && k.name == name)
}

/// 慣例 Profile 裡可以放的鍵（`[conventions]` 除了 `profile` 以外的鍵，§8.3）。
pub fn profile_key(name: &str) -> Option<&'static Key> {
    key("conventions", name).filter(|k| k.name != "profile")
}

/// 名稱由資料決定的鍵（提醒代碼、hint、外掛選項的鍵）：小寫英數字與 `_`，字母開頭，最長 64 字。
pub fn is_plain_name(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && s.len() <= 64
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// 外掛 id（ir-reference §4.9）：小寫英數字開頭，可含 `.` `_` `-`，最長 64 字。
pub fn is_plugin_id(s: &str) -> bool {
    let mut chars = s.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && s.len() <= 64
        && chars
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

/// 外掛的格式 id（extension-and-abi §2.1）：小寫英數字開頭，可含 `_` `-`，最長 32 字。
pub fn is_format_id(s: &str) -> bool {
    let mut chars = s.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && s.len() <= 32
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-'))
}

/// 輸出格式（§8.2 `[output] format`）。
pub fn is_format(s: &str) -> bool {
    if matches!(s, "a2" | "spec" | "dot" | "simple" | "srt" | "vtt" | "ass") {
        return true;
    }
    s.strip_prefix("ext:")
        .and_then(|rest| rest.split_once(':'))
        .is_some_and(|(p, f)| is_plugin_id(p) && is_format_id(f))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_unique_and_in_known_tables() {
        for (i, a) in KEYS.iter().enumerate() {
            assert!(table(a.table).is_some(), "{}", a.table);
            assert!(is_plain_name(a.name), "{}", a.name);
            for b in &KEYS[i + 1..] {
                assert!(
                    !(a.table == b.table && a.name == b.name),
                    "重複：{}.{}",
                    a.table,
                    a.name
                );
            }
        }
    }

    #[test]
    fn formats() {
        assert!(is_format("a2"));
        assert!(is_format("ext:example-format:example"));
        assert!(is_format("ext:a.b:c_d"));
        assert!(!is_format("ext:example"));
        assert!(!is_format("ext:a:b:c"));
        assert!(!is_format("ext:A:b"));
        assert!(!is_format("lrc"));
    }

    #[test]
    fn limits_are_default_to_four_times() {
        let Some(Key {
            kind: Kind::Int { min, max },
            ..
        }) = key("limits", "lines")
        else {
            panic!("limits.lines");
        };
        assert_eq!((*min, *max), (100_000, 400_000));
    }
}
