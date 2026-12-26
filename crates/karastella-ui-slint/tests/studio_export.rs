//! Studio Rust 版的匯出流程（`src/studio_export.rs`）：試寫、照原格式寫出和原檔一樣（捷徑）、寫進工作目錄、
//! 記住快速匯出與它的判斷（還沒匯出過、照上次直接寫、檔之後被改過、沒有工作目錄）。
//! 測試用的工作目錄在 target/test-studio-export/（不用系統暫存資料夾）。
// 用到 Windows 才編的模組（桌面歌詞設定、Studio；lib.rs 的說明）
#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::disallowed_methods)]

use std::path::PathBuf;

use karastella_ui_slint::studio_export::{self, Choice, Quick};
use karastella_ui_slint::studio_table;

fn sample() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/formats/a2/016-ruby.lrc")
}

#[test]
fn export_and_quick_export() {
    let wd = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/test-studio-export");
    let _ = std::fs::remove_dir_all(&wd);
    std::fs::create_dir_all(&wd).unwrap();
    let wd = std::fs::canonicalize(&wd).unwrap();
    let mut s = studio_table::open(&sample(), None, None).unwrap();
    let settings = karastella_core::settings::Settings::default();

    // 還沒匯出過、沒有工作目錄：改開對話框
    assert!(matches!(
        studio_export::quick(&s, Some(&wd)),
        Quick::Dialog(_)
    ));
    assert!(matches!(studio_export::quick(&s, None), Quick::Dialog(_)));

    // 照原格式（A2）寫出：和原檔一樣（捷徑）
    let o = studio_export::run(&s, &settings, "a2", &Choice::default()).unwrap();
    assert!(o.shortcut, "沒改過、照原檔的寫法要和原檔一樣");
    assert_eq!(o.out.files[0].bytes, std::fs::read(sample()).unwrap());
    // 預設路徑：沒有音檔時照原檔名、副檔名照格式
    let p = studio_export::default_path(&s, Some(&sample()), Some(&wd), "srt").unwrap();
    assert_eq!(p.file_name().unwrap(), "016-ruby.srt");

    // 寫成 SRT、記住；快速匯出照上次直接寫
    let o = studio_export::run(&s, &settings, "srt", &Choice::default()).unwrap();
    assert!(!o.shortcut);
    assert!(!o.out.losses.is_empty(), "SRT 會失去逐字時間與讀音");
    let paths = studio_export::write(&wd, None, &p, &o).unwrap().0;
    assert_eq!(paths, std::slice::from_ref(&p));
    studio_export::remember(&mut s, &wd, &paths, "srt", &Choice::default(), true);
    match studio_export::quick(&s, Some(&wd)) {
        Quick::Write(q, fmt, _) => {
            assert_eq!(q, p);
            assert_eq!(fmt, "srt");
        }
        Quick::Dialog(r) => panic!("應該照上次直接寫：{r}"),
    }

    // 記住的選項有認不得的鍵、型別不對（手改過、較新的版本存的）：不默默當成沒選，再問一次。沒選的（null）照常
    let kept = s.quick_export().cloned().unwrap();
    let mut with = |k: &str, v: serde_json::Value| {
        let mut state = kept.clone();
        state["options"][k] = v;
        s.set_quick_export(Some(state));
        matches!(studio_export::quick(&s, Some(&wd)), Quick::Write(..))
    };
    use serde_json::json;
    assert!(with("bom", json!(null)) && with("ass_styles", json!("keep")));
    assert!(with("plugin", json!({"speed": "2", "note": null})));
    assert!(!with("trnaslation", json!("none")), "拼錯的鍵");
    assert!(!with("bom", json!("yes")) && !with("tracks", json!(3)));
    assert!(!with("plugin", json!({"speed": 2})));
    s.set_quick_export(Some(kept));

    // 檔之後被改過：改開對話框，原因寫明
    std::fs::write(&p, b"changed").unwrap();
    match studio_export::quick(&s, Some(&wd)) {
        Quick::Dialog(r) => assert!(r.contains("016-ruby.srt"), "{r}"),
        Quick::Write(..) => panic!("檔改過了不該直接寫"),
    }

    // 選項的 JSON 來回一樣（快速匯出記住的寫法）
    let c = Choice {
        encoding: Some("utf-8".into()),
        bom: Some(true),
        newline: Some("crlf".into()),
        offset: Some("apply".into()),
        stake_tags: true,
        reading: Some("dual_line".into()),
        translation: Some("inline".into()),
        tracks: Some("all".into()),
        decimals: Some("3".into()),
        prefix: Some("rebuild".into()),
        guard_space: Some(true),
        // 隨格式出現的選項（勾選與清單各幾個）
        extra: [
            ("dual_fold", "true"),
            ("emphasis_bold", "false"),
            ("ass_karaoke", "ko"),
            ("trailing_space", "strip"),
            ("subtitle_layout", "separate"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect(),
    };
    assert_eq!(Choice::from_json(&c.to_json()), c);
    let core = c.core().unwrap();
    assert_eq!(core.dual_fold, Some(true));
    assert_eq!(core.emphasis_bold, Some(false));
    assert!(core.fix_player.is_none());
    // 認不得的值回錯誤
    let mut bad = c.clone();
    bad.extra.insert("ass_karaoke".into(), "kx".into());
    assert!(bad.core().is_err());
    // 哪個格式出現哪幾項（Qt 版 _extra_applies）；SRT 的括號內嵌固定勾、雙行冗餘摺疊只在輸出雙行時能改
    assert!(studio_export::extra_applies("trailing_space", "a2", false));
    assert!(!studio_export::extra_applies(
        "trailing_space",
        "srt",
        false
    ));
    assert!(studio_export::extra_applies("lang_tags", "vtt", false));
    assert!(!studio_export::extra_applies("lang_tags", "srt", false));
    assert!(!studio_export::extra_applies("simultaneous", "a2", false));
    assert!(studio_export::extra_applies("simultaneous", "a2", true));
    let around = |fmt, reading, translation, layout| studio_export::Around {
        fmt,
        reading,
        translation,
        layout,
    };
    let lock = |key, a| studio_export::extra_lock(key, a);
    assert_eq!(
        lock("reading_bracket", around("srt", "ruby", "separate", "same")),
        (false, Some("true"))
    );
    assert_eq!(
        lock("dual_fold", around("a2", "ruby", "separate", "same")),
        (false, None)
    );
    assert_eq!(
        lock("dual_fold", around("a2", "both", "separate", "same")),
        (true, None)
    );
    // 「翻譯與假名行」的排法只有雙行假名或行內翻譯時才有作用
    assert_eq!(
        lock("subtitle_layout", around("srt", "none", "separate", "same")),
        (false, None)
    );
    assert_eq!(
        lock("subtitle_layout", around("srt", "none", "inline", "same")),
        (true, None)
    );
    // 預設組：點毫秒、三位小數、雙行假名、行內翻譯才算「三行式」
    assert_eq!(studio_export::preset_of("dot", &c), Some("three_line"));
    assert_eq!(studio_export::preset_of("a2", &c), None);
    assert!(
        Choice {
            reading: Some("xx".into()),
            ..Choice::default()
        }
        .core()
        .is_err()
    );
    // Qt 版記的主要輸出（含讀音等新鍵）Rust 版讀得懂
    let qt = serde_json::json!({"encoding": "utf-8", "reading": "none", "decimals": "2", "guard_space": false});
    let back = Choice::from_json(&qt);
    assert_eq!(
        (
            back.reading.as_deref(),
            back.decimals.as_deref(),
            back.guard_space
        ),
        (Some("none"), Some("2"), Some(false))
    );
    assert!(
        Choice {
            newline: Some("xx".into()),
            ..Choice::default()
        }
        .core()
        .is_err()
    );
    // 另存的翻譯檔名
    assert_eq!(
        studio_export::side_name(&p, Some("zh-Hant"), "srt")
            .file_name()
            .unwrap(),
        "016-ruby.zh-Hant.srt"
    );
    let _ = std::fs::remove_dir_all(&wd);
}

#[test]
fn last_export_is_remembered_and_habit_changes_list_what_differs() {
    // （Rust 版）：每次匯出都記這個專案的選擇；「儲存為慣用設定」只列不同的
    let mut s = studio_table::open(&sample(), None, None).unwrap();
    assert!(studio_export::last_of(&s).is_none());
    let choice = Choice {
        newline: Some("crlf".into()),
        stake_tags: true,
        ..Choice::default()
    };
    studio_export::remember_last(&mut s, "srt", &choice, false);
    let (fmt, last) = studio_export::last_of(&s).unwrap();
    assert_eq!(fmt, "srt");
    assert_eq!(last.newline.as_deref(), Some("crlf"));
    assert!(!last.stake_tags, "暫存標籤不記");
    let vals = studio_export::habit_values(None);
    let ch = studio_export::habit_changes(&vals, "srt", &last.flat(), &Default::default());
    let lines: Vec<String> = ch.iter().map(studio_export::change_line).collect();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[0].contains("SRT"), "{lines:?}");
    assert!(lines[1].contains("CRLF"), "{lines:?}");
}

/// 所選的格式不會保留逐字時間（design/dialogs §3.1）：匯出前先問，同一份歌詞、同一種格式問過就不再問。
#[test]
fn losing_word_times_is_asked_once_for_each_format() {
    let mut s = studio_table::open(&sample(), None, None).unwrap();
    let settings = karastella_core::settings::Settings::default();
    let lost = |s: &karastella_core::edit::session::Session, fmt: &str| {
        let o = studio_export::run(s, &settings, fmt, &Choice::default()).unwrap();
        studio_export::word_times_lost(fmt, &o).0
    };
    assert_eq!(lost(&s, "a2"), 0, "A2 保留得住");
    for fmt in ["simple", "srt"] {
        let n = lost(&s, fmt);
        assert!(n > 0 && !studio_export::agreed(&s, fmt), "{fmt}");
        let (_, text, _) = studio_export::lost_question(fmt, n, false);
        assert!(
            text.contains(&n.to_string()) && text.contains("A2 LRC"),
            "{text}"
        );
        // 沒有失去時記的不算問過
        studio_export::remember_last(&mut s, fmt, &Choice::default(), false);
        assert!(!studio_export::agreed(&s, fmt));
        studio_export::remember_last(&mut s, fmt, &Choice::default(), true);
        assert!(studio_export::agreed(&s, fmt));
    }
    assert!(!studio_export::agreed(&s, "simple"), "換了格式要再問");
}

/// LRC 逐字格式列的「逐字時間」只來自空白單位（時間其實還在檔裡）：不問；翻譯行中間的時間寫不出時另外問。
#[test]
fn only_times_that_are_really_lost_are_asked_about() {
    use karastella_core::diag::Location;
    use karastella_core::formats::write::Loss;
    use karastella_core::ir::Id;
    let s = studio_table::open(&sample(), None, None).unwrap();
    let settings = karastella_core::settings::Settings::default();
    let mut o = studio_export::run(&s, &settings, "a2", &Choice::default()).unwrap();
    let mut lost = |fmt: &str, list: &[(&str, usize, bool)]| {
        o.out.losses = list
            .iter()
            .map(|&(code, count, inner)| Loss {
                code: code.into(),
                count,
                positions: vec![Location {
                    word: inner.then(|| Id::new(9).unwrap()),
                    ..Location::default()
                }],
            })
            .collect();
        studio_export::word_times_lost(fmt, &o)
    };
    let (word, line, inner) = (
        ("loss.word_time", 3, true),
        ("loss.pair_time", 2, false),
        ("loss.pair_time", 2, true),
    );
    for fmt in ["a2", "dot", "spec"] {
        assert_eq!(lost(fmt, &[word, line]), (0, false), "{fmt}");
        assert_eq!(lost(fmt, &[word, inner]), (2, true), "{fmt}");
    }
    for fmt in ["simple", "srt", "vtt", "ass", "ext:x:y"] {
        assert_eq!(lost(fmt, &[word, inner]), (3, false), "{fmt}");
        assert_eq!(lost(fmt, &[line]), (0, false), "{fmt}");
        // 只丟翻譯的：這種格式另存出去留得住時建議另存，留不住的建議換格式
        let apart = matches!(fmt, "vtt" | "ass");
        assert_eq!(lost(fmt, &[inner]), (2, apart), "{fmt}");
    }
    let (_, text, _) = studio_export::lost_question("a2", 2, true);
    assert!(text.contains("另存翻譯檔"), "{text}");
}

/// 另存的翻譯檔：已經有同名的檔時先問（design/dialogs §3.1）；上次快速匯出自己寫的那一份不問。
#[test]
fn an_existing_translation_file_is_not_overwritten_silently() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let wd = root.join("target/test-studio-export-side");
    let _ = std::fs::remove_dir_all(&wd);
    std::fs::create_dir_all(&wd).unwrap();
    let wd = std::fs::canonicalize(&wd).unwrap();
    let source = root.join("tests/fixtures/recognize/simple/001-translation.lrc");
    let mut s = studio_table::open(&source, None, None).unwrap();
    let choice = Choice {
        translation: Some("separate".into()),
        ..Choice::default()
    };
    let settings = karastella_core::settings::Settings::default();
    let o = studio_export::run(&s, &settings, "simple", &choice).unwrap();
    let main = wd.join("song.lrc");
    let places = studio_export::output_paths(&main, &o);
    assert_eq!(places.len(), 2, "主檔與翻譯檔");
    assert_eq!(places[0], main);
    let side = places[1]
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert!(studio_export::foreign_sides(&places, s.quick_export()).is_empty());

    // 別人的同名檔：要問
    std::fs::write(&places[1], b"mine").unwrap();
    assert_eq!(
        studio_export::foreign_sides(&places, s.quick_export()),
        std::slice::from_ref(&side)
    );
    // 寫過、記住之後是自己的：不問；之後被改過又要問
    let paths = studio_export::write(&wd, None, &main, &o).unwrap().0;
    assert_eq!(paths, places);
    studio_export::remember(&mut s, &wd, &paths, "simple", &choice, false);
    assert!(studio_export::foreign_sides(&places, s.quick_export()).is_empty());
    std::fs::write(&places[1], b"edited").unwrap();
    assert_eq!(
        studio_export::foreign_sides(&places, s.quick_export()),
        [side]
    );
}
