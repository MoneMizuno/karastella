//! 設定的預設值一覽（settings §8 的「預設」欄）：選項畫面顯示「目前的值」時，設定檔裡沒寫的鍵用這裡的值。
//!
//! 只列有固定預設值的鍵；預設是「沒有＝照格式／照來源」的（`subtitle_layout`、`ass_styles`、`ass_karaoke`）、
//! 路徑與裝置（`workdir`、`audio.output_device`）、清單與表格類的工作資料（`audio.calibration`、`[shortcuts]`）不列。
//! 測試保證：把這份預設全部寫進一層設定，[`super::Settings::resolve`] 解出來和什麼都沒設時完全相同（核心用到的鍵
//! 不會和內建預設對不上）。

use super::Value;

fn s(v: &str) -> Value {
    Value::Str(v.to_string())
}

fn list(v: &[&str]) -> Value {
    Value::List(v.iter().map(|x| s(x)).collect())
}

/// （表格, 鍵, 預設值）。
#[must_use]
pub fn defaults() -> Vec<(&'static str, &'static str, Value)> {
    use Value::{Bool, Float, Int};
    vec![
        // §8.1 [general]
        ("general", "ui_language", s("system")),
        ("general", "appearance", s("system")),
        ("general", "text_scale", Int(100)),
        ("general", "autosave_minutes", Int(2)),
        ("general", "startup_workspace", s("tap")),
        // §8.2 [output]
        ("output", "format", s("a2")),
        ("output", "reading_output", s("ruby")),
        ("output", "reading_bracket", Bool(false)),
        ("output", "dual_fold", Bool(false)),
        ("output", "translation", s("inline")),
        ("output", "simultaneous", s("insert")),
        ("output", "singer_prefix", s("keep")),
        ("output", "emphasis_bold", Bool(false)),
        ("output", "offset", s("keep_tag")),
        ("output", "decimals", s("auto")),
        ("output", "decimals_dot", s("auto")),
        ("output", "encoding", s("utf-8")),
        ("output", "bom", s("auto")),
        ("output", "newline", s("lf")),
        ("output", "line_end_guard_space", Bool(false)),
        ("output", "line_trailing_space", s("keep")),
        ("output", "fix_player", Bool(false)),
        ("output", "lang_tags", Bool(false)),
        // §8.3 [conventions]
        ("conventions", "profile", s("default")),
        ("conventions", "recognize_info", Bool(true)),
        (
            "conventions",
            "end_marker_words",
            list(crate::recognize::END_WORDS),
        ),
        (
            "conventions",
            "all_names",
            list(crate::recognize::ALL_NAMES),
        ),
        // 演唱者前綴預設辨識：桌面歌詞與預覽才看得到名牌（ir-reference §12.8）
        ("conventions", "recognize_prefix", Bool(true)),
        ("conventions", "recognize_split", Bool(true)),
        ("conventions", "recognize_position_fill", Bool(true)),
        ("conventions", "recognize_layers", Bool(true)),
        // §8.4 [metadata]
        (
            "metadata",
            "artist_separators",
            list(
                &crate::formats::read::ReadOptions::default()
                    .artist_separators
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
            ),
        ),
        ("metadata", "artist_join_separator", s("、")),
        ("metadata", "credit_label_profile", s("ja")),
        ("metadata", "normalize_enabled", Bool(false)),
        ("metadata", "normalize_colon", s("fullwidth")),
        ("metadata", "normalize_title_case", s("keep")),
        // §8.5 [legacy]
        ("legacy", "space_markers", list(&["◆", "■"])),
        ("legacy", "boundary_marker", s("➡")),
        ("legacy", "strip_on_import", Bool(false)),
        // §8.6 [timing]
        (
            "timing",
            "last_word_cap_ms",
            Int(crate::time::TimeContext::DEFAULT_CAP_MS),
        ),
        ("timing", "stall_untagged_safe_render", Bool(true)),
        ("timing", "stall_include_sokuon", Bool(false)),
        ("timing", "kana_whole_reading", Bool(true)),
        ("timing", "stall_autofill_write", s("off")),
        ("timing", "stall_autofill_offset_ms", Int(75)),
        ("timing", "stall_autofill_detect_gap_ms", Int(200)),
        ("timing", "stall_autofill_include_space", Bool(true)),
        ("timing", "stall_autofill_include_symbol", Bool(true)),
        // §8.8 [editor]、[tap]
        ("editor", "show_whitespace", Bool(true)),
        ("editor", "whitespace_style", s("dot")),
        ("editor", "latin_split", s("word")),
        ("editor", "time_format", s("mmss")),
        ("editor", "follow_playhead", Bool(true)),
        ("editor", "seek_step_ms", Int(3000)),
        ("editor", "seek_step_shift_ms", Int(1000)),
        ("editor", "seek_step_ctrl_ms", Int(10_000)),
        ("editor", "seek_step_alt_ms", Int(500)),
        ("editor", "snap_zero_crossing", Bool(false)),
        ("editor", "drag_audition", Bool(true)),
        ("editor", "snap_beat", Bool(false)),
        ("editor", "timeline_wheel", s("vertical")),
        ("editor", "table_density", s("standard")),
        ("editor", "tap_pad", s("bottom")),
        ("tap", "preroll_s", Float(2.0)),
        ("tap", "word_line_end_stop", Bool(true)),
        ("tap", "gamepad", Bool(true)),
        // §8.10 [logging]
        ("logging", "studio", Bool(true)),
        ("logging", "lyrics", Bool(true)),
        ("logging", "max_mb", Int(10)),
        ("logging", "keep_files", Int(5)),
        // §8.11 [discovery]
        ("discovery", "fuzzy_match", Bool(true)),
        // [fonts]（font-library §3；prefer 沒有預設＝照來源的順序）
        ("fonts", "extra_dirs", Value::List(Vec::new())),
        ("fonts", "disabled", Value::List(Vec::new())),
        // §8.11b [player]
        ("player", "android_focus_loss", s("pause")),
        ("player", "android_focus_transient", s("pause_resume")),
        ("player", "android_focus_duck", s("duck")),
        ("player", "android_call", s("pause")),
        ("player", "android_alarm", s("transient")),
        ("player", "android_unplug_wired", s("pause")),
        ("player", "android_unplug_bt", s("pause")),
        ("player", "android_replug", s("stay")),
        ("player", "safe_area", s("auto")),
        ("player", "loading_style", s("star")),
        // §8.12 [plugins]
        ("plugins", "search_paths", list(&["extensions"])),
        ("plugins", "disabled", Value::List(Vec::new())),
        ("plugins", "call_budget", Int(2000)),
        ("plugins", "sniff_budget", Int(50)),
        ("plugins", "memory_limit_mb", Int(256)),
        // §8.13 [limits]
        ("limits", "file_mb", Int(32)),
        ("limits", "lines", Int(100_000)),
        ("limits", "units", Int(2_000_000)),
        ("limits", "line_kb", Int(64)),
        ("limits", "read_time_ms", Int(2000)),
        ("limits", "diagnostics_per_code", Int(200)),
        ("limits", "split_time_ms", Int(2000)),
        // §8.16 [advanced]
        ("advanced", "unlimited_project_sources", Bool(false)),
    ]
}

#[cfg(test)]
mod tests {
    use super::super::{Layer, Settings, schema};
    use super::*;

    #[test]
    fn writing_the_defaults_resolves_to_the_built_in_settings() {
        let mut layer = Layer::default();
        for (t, k, v) in defaults() {
            layer
                .values
                .insert(vec![t.to_string(), k.to_string()], v.clone());
        }
        assert_eq!(Settings::resolve(&[&layer]), Settings::resolve(&[]));
    }

    #[test]
    fn every_default_names_a_known_key_once() {
        let mut seen = std::collections::BTreeSet::new();
        for (t, k, _) in defaults() {
            assert!(
                schema::KEYS.iter().any(|x| x.table == t && x.name == k),
                "unknown key {t}.{k}"
            );
            assert!(seen.insert((t, k)), "duplicate {t}.{k}");
        }
    }
}
