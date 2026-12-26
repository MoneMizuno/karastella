use super::*;

fn codes(l: &Loaded) -> Vec<(String, String)> {
    l.diagnostics
        .iter()
        .map(|d| {
            let key = match d.args.get("key") {
                Some(crate::diag::ArgValue::Str(s)) => s.clone(),
                _ => String::new(),
            };
            (d.code.clone(), key)
        })
        .collect()
}

#[test]
fn empty_file_is_all_defaults() {
    let l = parse_global(b"");
    assert_eq!(l.state, FileState::Ok);
    assert!(l.diagnostics.is_empty());
    let s = Settings::resolve(&[&l.layer]);
    assert_eq!(s, Settings::default());
    assert_eq!(s.output.format, "a2");
    assert_eq!(s.last_word_cap_ms, 5000);
    assert_eq!(s.limits, Limits::default());
}

#[test]
fn bom_is_allowed_and_values_are_read() {
    let text = "\u{FEFF}settings_version = 1\n[output]\nformat = \"srt\"\nnewline = \"crlf\"\nbom = \"auto\"\ndecimals = 3\n[timing]\nlast_word_cap_ms = 8000\n[limits]\nlines = 400000\n";
    let l = parse_global(text.as_bytes());
    assert_eq!(l.state, FileState::Ok);
    assert!(l.diagnostics.is_empty(), "{:?}", l.diagnostics);
    let s = Settings::resolve(&[&l.layer]);
    assert_eq!(s.output.format, "srt");
    assert_eq!(s.output.newline, LineEnding::Crlf);
    assert_eq!(s.output.bom, None);
    assert_eq!(s.output.decimals, Decimals::Fixed(3));
    assert_eq!(s.last_word_cap_ms, 8000);
    assert_eq!(s.limits.line_count, 400_000);
}

#[test]
fn damaged_files_use_defaults() {
    let bad = parse_global(b"[output\nformat = 1\n");
    assert_eq!(bad.state, FileState::Corrupt);
    assert_eq!(
        codes(&bad),
        vec![("settings.corrupt".into(), String::new())]
    );
    assert_eq!(
        bad.diagnostics[0].args.get("line"),
        Some(&crate::diag::ArgValue::Int(1))
    );
    let not_utf8 = parse_global(b"a = \"\xff\"\n");
    assert_eq!(not_utf8.state, FileState::Corrupt);
    let big = parse_global(&vec![b'#'; 1024 * 1024 + 1]);
    assert_eq!(big.state, FileState::Corrupt);
    // 重複的鍵也是解析不了
    let dup = parse_global(b"[output]\nformat = \"a2\"\nformat = \"srt\"\n");
    assert_eq!(dup.state, FileState::Corrupt);
}

#[test]
fn unknown_and_invalid_keys() {
    let text = "[output]\nformat = \"lrc\"\nnewline = \"lf\"\ncolour = \"red\"\n[timing]\nlast_word_cap_ms = 500\n[privacy]\ntelemetry = true\n[mystery]\nx = 1\n[limits]\nlines = 10\n";
    let l = parse_global(text.as_bytes());
    assert_eq!(l.state, FileState::Ok);
    let mut got = codes(&l);
    got.sort();
    assert_eq!(
        got,
        vec![
            ("settings.invalid_value".into(), "limits.lines".into()),
            ("settings.invalid_value".into(), "output.format".into()),
            (
                "settings.invalid_value".into(),
                "timing.last_word_cap_ms".into()
            ),
            ("settings.unknown_key".into(), "mystery".into()),
            ("settings.unknown_key".into(), "output.colour".into()),
            ("settings.unknown_key".into(), "privacy.telemetry".into()),
        ]
    );
    // 合格的鍵照常有效，不合的用預設
    let s = Settings::resolve(&[&l.layer]);
    assert_eq!(s.output.format, "a2");
    assert_eq!(s.last_word_cap_ms, 5000);
    assert_eq!(s.limits.line_count, 100_000);
}

#[test]
fn newer_version_is_read_but_flagged() {
    let l = parse_global(b"settings_version = 2\n[output]\nformat = \"ass\"\n");
    assert_eq!(l.state, FileState::Newer);
    assert_eq!(
        codes(&l),
        vec![("settings.newer_version".into(), String::new())]
    );
    assert_eq!(Settings::resolve(&[&l.layer]).output.format, "ass");
}

#[test]
fn value_kinds() {
    let text = r#"
[general]
ui_language = "zh-Hant-TW"
[output]
encoding = "big5"
format = "ext:demo-plugin:one"
[conventions]
end_marker_words = ["おしまい", "終わり"]
[conventions.profiles."我的"]
recognize_prefix = true
[metadata]
artist_separators = ["、", ""]
[legacy]
space_markers = ["◆", "■■"]
[editor]
segment_rules = { kana_small = true, Bad = false }
[tap]
preroll_s = 2.5
[discovery]
order = ["sidecar", "workdir", "sidecar"]
[plugins.options."ext:demo-plugin:one".read]
unit = "cs"
[reminders]
reading_unaligned = "never"
hint_x = "sometimes"
[shortcuts]
"edit.undo" = ["Ctrl+Z"]
[overlay]
mode = "ktv"
anything = { goes = [1, 2] }
"#;
    let l = parse_global(text.as_bytes());
    let mut got = codes(&l);
    got.sort();
    assert_eq!(
        got,
        vec![
            ("settings.invalid_value".into(), "discovery.order".into()),
            (
                "settings.invalid_value".into(),
                "editor.segment_rules".into()
            ),
            (
                "settings.invalid_value".into(),
                "legacy.space_markers".into()
            ),
            (
                "settings.invalid_value".into(),
                "metadata.artist_separators".into()
            ),
            ("settings.invalid_value".into(), "reminders.hint_x".into()),
        ]
    );
    let s = Settings::resolve(&[&l.layer]);
    assert_eq!(s.output.encoding.name(), "Big5");
    assert_eq!(s.output.format, "ext:demo-plugin:one");
    assert_eq!(s.conventions.end_marker_words, vec!["おしまい", "終わり"]);
    assert!(
        l.layer
            .get(&["conventions", "profiles", "我的", "recognize_prefix"])
            .is_some()
    );
    assert_eq!(
        l.layer
            .get(&["plugins", "options", "ext:demo-plugin:one", "read", "unit"]),
        Some(&Value::Str("cs".into()))
    );
    assert!(l.layer.get(&["overlay"]).is_some());
    assert!(l.layer.get(&["shortcuts", "edit.undo"]).is_some());
}

#[test]
fn project_can_only_override_marked_keys() {
    let json = serde_json::json!({
        "output": { "format": "srt", "newline": "crlf" },
        "timing": { "stall_autofill_offset_ms": 60, "last_word_cap_ms": 9000 },
        "conventions": { "recognize_split": false },
        "general": { "ui_language": "ja" },
        "overlay": { "mode": "window" }
    });
    let p = parse_project(&json);
    let mut got = codes(&p);
    got.sort();
    assert_eq!(
        got,
        vec![
            (
                "settings.unknown_key".into(),
                "conventions.recognize_split".into()
            ),
            ("settings.unknown_key".into(), "general.ui_language".into()),
            ("settings.unknown_key".into(), "overlay".into()),
            (
                "settings.unknown_key".into(),
                "timing.last_word_cap_ms".into()
            ),
        ]
    );
    assert!(
        p.diagnostics
            .iter()
            .all(|d| d.args.get("source") == Some(&crate::diag::ArgValue::Str("project".into())))
    );
    let global =
        parse_global(b"[output]\nformat = \"ass\"\nnewline = \"cr\"\nencoding = \"shift_jis\"\n");
    let s = Settings::resolve(&[&global.layer, &p.layer]);
    // 專案蓋全域；專案沒有的照全域
    assert_eq!(s.output.format, "srt");
    assert_eq!(s.output.newline, LineEnding::Crlf);
    assert_eq!(s.output.encoding.name(), "Shift_JIS");
    assert_eq!(s.last_word_cap_ms, 5000);
}

#[test]
fn new_document_options_follow_settings() {
    let s = Settings::default();
    // Y-2：BOM 自動——ASS 帶、其他不帶
    assert!(s.new_document_options(FormatId::Ass).bom);
    assert!(!s.new_document_options(FormatId::A2).bom);
    // S-8、ASS-2 的對映
    assert_eq!(
        s.new_document_options(FormatId::Srt).reading,
        ReadingOutput::None
    );
    assert_eq!(
        s.new_document_options(FormatId::Ass).reading,
        ReadingOutput::DualLine
    );
    let l = parse_global(
        b"[output]\ndecimals = 0\ndecimals_dot = 2\nencoding = \"utf-16le\"\nbom = false\n[timing]\nlast_word_cap_ms = 3000\n",
    );
    let s = Settings::resolve(&[&l.layer]);
    assert_eq!(
        s.new_document_options(FormatId::A2).decimals,
        Decimals::Fixed(0)
    );
    assert_eq!(
        s.new_document_options(FormatId::Dot).decimals,
        Decimals::Fixed(2)
    );
    // WebVTT 一律 UTF-8
    assert_eq!(
        s.new_document_options(FormatId::Vtt).encoding.name(),
        "UTF-8"
    );
    assert!(!s.new_document_options(FormatId::Ass).bom);
    assert_eq!(s.new_document_options(FormatId::Srt).last_word_cap_ms, 3000);
}

#[test]
fn builtin_defaults_match_write_options_new() {
    // 沒有設定時，新文件的預設和 WriteOptions::new 只差在 Y-2 的 BOM，與雙行冗餘摺疊
    // （設定的預設不摺——預設不省略；內建的預設照舊摺，命令列與照原檔寫回不變）
    for f in FormatId::ORDER {
        let mut a = Settings::default().new_document_options(f);
        let b = WriteOptions::new(f);
        if f == FormatId::Ass {
            assert!(a.bom);
            a.bom = false;
        }
        assert!(!a.dual_fold && b.dual_fold, "{f:?}");
        a.dual_fold = true;
        assert_eq!(a, b, "{f:?}");
    }
}

#[test]
fn recognize_and_read_options() {
    let l = parse_global(
        "[conventions]\nrecognize_split = false\nend_marker_words = [\"おしまい\"]\n[metadata]\nartist_separators = [\"/\"]\n[limits]\nfile_mb = 64\n".as_bytes(),
    );
    let s = Settings::resolve(&[&l.layer]);
    let r = s.recognize_options();
    // 演唱者前綴 預設開（ir-reference §12.8）
    assert!(r.info && !r.split && r.layers && r.prefix);
    assert_eq!(r.end_words, Some(vec!["おしまい".to_string()]));
    let ro = s.read_options();
    assert_eq!(ro.artist_separators, vec!["/"]);
    assert_eq!(ro.limits.file_bytes, 64 * 1024 * 1024);
}

/// 能不能「只用在本專案」照 settings.md §8 的「專案」欄（✓）；`k()` 的最後一個參數是這個，不是預設值。
#[test]
fn project_scope_matches_the_spec_table() {
    let md = include_str!("../../../../docs/spec/settings.md");
    let body = md
        .split_once("## 8. 鍵一覽")
        .and_then(|(_, r)| r.split_once("\n## 9."))
        .map(|(b, _)| b)
        .expect("settings.md 第 8 節");
    let (mut table, mut seen) = (String::new(), 0);
    for line in body.lines() {
        if line.starts_with("### ") {
            table = line
                .split_once("`[")
                .and_then(|(_, r)| r.split_once(']'))
                .map(|(t, _)| t.to_string())
                .unwrap_or_default();
            continue;
        }
        let cols: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
        if !line.starts_with("| `") || cols.len() < 4 {
            continue;
        }
        for name in cols[0].split('`').skip(1).step_by(2) {
            let (t, n) = name.split_once('.').unwrap_or((table.as_str(), name));
            if let Some(k) = schema::KEYS.iter().find(|k| k.table == t && k.name == n) {
                assert_eq!(k.project, cols[3].contains('✓'), "{t}.{n}");
                seen += 1;
            }
        }
    }
    assert!(seen >= 80, "只對到 {seen} 個鍵");
}
