//! 時間語意（ir-reference §5.1、§5.2）與時間規則（§6.2）。樣本是自造的文字，不是歌詞。

use std::path::PathBuf;

use karastella_core::diag::Diagnostic;
use karastella_core::ir::Document;
use karastella_core::time::{TimeContext, TrackTimes};
use karastella_core::timecheck::check_times;
use karastella_core::validate::check_structure;
use serde_json::{Value, json};

fn doc(v: Value) -> Document {
    serde_json::from_value(v).expect("JSON 形狀正確")
}

/// 一條主軌，行由呼叫端給；next_id 給大一點。
fn main_only(lines: Value) -> Document {
    let d = doc(json!({
        "ir_version": 1, "meta": {},
        "tracks": [ { "id": 1, "role": "main", "lines": lines } ],
        "next_id": 1000
    }));
    assert!(check_structure(&d).is_empty(), "{:?}", check_structure(&d));
    d
}

fn no_audio(d: &Document) -> TimeContext {
    TimeContext::without_audio(d)
}

fn diags(d: &Document) -> Vec<Diagnostic> {
    check_times(d, no_audio(d))
}

fn codes(d: &Document) -> Vec<String> {
    diags(d).into_iter().map(|x| x.code).collect()
}

fn arg(d: &Diagnostic, name: &str) -> i64 {
    match d.args.get(name) {
        Some(karastella_core::diag::ArgValue::Int(v)) => *v,
        other => panic!("缺參數 {name}：{other:?}"),
    }
}

#[test]
fn appendix_d_has_no_time_diagnostics() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/ir/appendix-d.json");
    #[allow(clippy::disallowed_methods)]
    let text = std::fs::read_to_string(path).expect("讀樣本");
    let d = Document::from_json(&text).expect("附錄 D");
    assert!(diags(&d).is_empty(), "{:?}", diags(&d));
}

#[test]
fn effective_time_adds_offset() {
    let mut v = json!({
        "ir_version": 1,
        "meta": { "offset": { "ms": -500, "origin": "lrc" } },
        "tracks": [ { "id": 1, "role": "main", "lines": [
            { "id": 2, "start": 1000, "words": [ { "id": 3, "text": "あ" } ] }
        ] } ],
        "next_id": 4
    });
    let d = doc(v.clone());
    let tt = TrackTimes::new(&d, &d.tracks[0], no_audio(&d));
    assert_eq!(tt.line_start(0), Some(500));
    assert_eq!(
        tt.word_start(0, 0),
        Some(500),
        "第一個單位沒有 start 時取行頭"
    );
    // 偏移讓有效時間變成負的 → 警告（§5.1）
    v["meta"]["offset"]["ms"] = json!(-1500);
    let d = doc(v);
    assert_eq!(codes(&d), vec!["time.effective_negative"]);
}

#[test]
fn word_end_inference_steps_and_cap() {
    let d = main_only(json!([
        { "id": 2, "start": 1000, "end": 9000, "words": [
            { "id": 3, "text": "あ", "start": 1000, "end": 1200 },
            { "id": 4, "text": "い", "start": 1500 },
            { "id": 5, "text": "う" },
            { "id": 6, "text": "え", "start": 2000 }
        ] },
        { "id": 7, "start": 4000, "words": [ { "id": 8, "text": "か", "start": 4000 } ] },
        { "id": 9, "start": 20000, "words": [ { "id": 10, "text": "さ", "start": 20000 } ] }
    ]));
    let tt = TrackTimes::new(&d, &d.tracks[0], no_audio(&d));
    assert_eq!(tt.word_end(0, 0), Some(1200), "1. 明寫的 end");
    assert_eq!(
        tt.word_end(0, 1),
        Some(2000),
        "2. 同一行下一個有有效開始的單位（略過沒有開始的）"
    );
    assert_eq!(tt.word_end(0, 3), Some(9000), "3. 行尾");
    assert_eq!(
        tt.word_end(1, 0),
        Some(9000),
        "4. 下一行的開始比上限晚 → 開始＋上限"
    );
    assert_eq!(tt.word_end(2, 0), Some(25000), "6. 推不出來 → 開始＋上限");
    assert_eq!(tt.line_end(0), Some(9000));
}

#[test]
fn word_end_uses_next_line_and_duration() {
    let mut d = main_only(json!([
        { "id": 2, "start": 1000, "words": [ { "id": 3, "text": "あ", "start": 1000 } ] },
        { "id": 4, "start": 3000, "words": [ { "id": 5, "text": "い", "start": 3000 } ] }
    ]));
    let tt = TrackTimes::new(&d, &d.tracks[0], no_audio(&d));
    assert_eq!(tt.word_end(0, 0), Some(3000), "4. 下一行的開始");
    assert_eq!(tt.word_end(1, 0), Some(8000), "沒有曲長 → 開始＋上限");
    d.meta.length_ms = karastella_core::ir::Ms::new(4500);
    let tt = TrackTimes::new(&d, &d.tracks[0], no_audio(&d));
    assert_eq!(tt.word_end(1, 0), Some(4500), "5. 曲長");
}

#[test]
fn non_main_line_borrows_from_pair() {
    let d = doc(json!({
        "ir_version": 1, "meta": {},
        "tracks": [
            { "id": 1, "role": "main", "lines": [
                { "id": 2, "start": 1000, "end": 3000, "words": [ { "id": 3, "text": "あ" } ] }
            ] },
            { "id": 4, "role": "translation", "lines": [
                { "id": 5, "pair": 2, "words": [ { "id": 6, "text": "A" } ] }
            ] }
        ],
        "next_id": 7
    }));
    let tt = TrackTimes::new(&d, &d.tracks[1], no_audio(&d));
    assert_eq!(tt.line_start(0), Some(1000));
    assert_eq!(tt.line_end(0), Some(3000));
}

#[test]
fn monotonic_and_zero_gap_with_exceptions() {
    // 行頭＝第一個單位、行尾＝下一行第一個時間：不算 zero_gap
    let ok = main_only(json!([
        { "id": 2, "start": 1000, "end": 2000, "words": [ { "id": 3, "text": "あ", "start": 1000 } ] },
        { "id": 4, "start": 2000, "words": [ { "id": 5, "text": "い", "start": 2000 } ] }
    ]));
    assert!(codes(&ok).is_empty(), "{:?}", codes(&ok));

    // 單位之間的重複標籤 → zero_gap；倒退 → non_monotonic
    let d = main_only(json!([
        { "id": 2, "start": 1000, "words": [
            { "id": 3, "text": "あ", "start": 1000 },
            { "id": 4, "text": "い", "start": 1500 },
            { "id": 5, "text": "う", "start": 1500 },
            { "id": 6, "text": "え", "start": 1400 }
        ] }
    ]));
    let ds = diags(&d);
    let c: Vec<&str> = ds.iter().map(|x| x.code.as_str()).collect();
    assert_eq!(c, vec!["time.zero_gap", "time.non_monotonic"]);
    assert_eq!(arg(&ds[1], "time"), 1400);
    assert_eq!(arg(&ds[1], "prev"), 1500);
}

#[test]
fn head_after_first_word_is_the_only_report() {
    let d = main_only(json!([
        { "id": 2, "start": 1500, "words": [ { "id": 3, "text": "あ", "start": 1000 } ] }
    ]));
    let ds = diags(&d);
    assert_eq!(
        ds.iter().map(|x| x.code.as_str()).collect::<Vec<_>>(),
        vec!["line.head_after_first_word"]
    );
    assert_eq!(arg(&ds[0], "head"), 1500);
    assert_eq!(arg(&ds[0], "first"), 1000);
}

#[test]
fn start_after_end_and_overlap() {
    let d = main_only(json!([
        { "id": 2, "start": 1000, "end": 5000, "words": [ { "id": 3, "text": "あ", "start": 1000, "end": 900 } ] },
        { "id": 4, "start": 3000, "words": [ { "id": 5, "text": "い", "start": 3000 } ] }
    ]));
    let c = codes(&d);
    assert!(c.contains(&"time.start_after_end".to_string()), "{c:?}");
    assert!(c.contains(&"track.overlap".to_string()), "{c:?}");
}

#[test]
fn line_end_over_next_head_is_only_overlap() {
    // 行尾蓋到下一行的開頭、只差在這一處：只報 track.overlap
    let tail = main_only(json!([
        { "id": 2, "start": 1000, "end": 3200, "words": [
            { "id": 3, "text": "あ", "start": 1000 }, { "id": 4, "text": "い", "start": 1500 } ] },
        { "id": 5, "start": 3000, "words": [ { "id": 6, "text": "う", "start": 3000 } ] }
    ]));
    assert_eq!(codes(&tail), vec!["track.overlap"]);

    // 開頭比前一行最後一個單位還早：照舊報 non_monotonic
    let back = main_only(json!([
        { "id": 2, "start": 1000, "end": 3200, "words": [
            { "id": 3, "text": "あ", "start": 1000 }, { "id": 4, "text": "い", "start": 1500 } ] },
        { "id": 5, "start": 1200, "words": [ { "id": 6, "text": "う", "start": 1200 } ] }
    ]));
    let c = codes(&back);
    assert!(c.contains(&"time.non_monotonic".to_string()), "{c:?}");
    assert!(c.contains(&"track.overlap".to_string()), "{c:?}");
}

#[test]
fn same_start_lines_restart_the_sequence() {
    // 同時開始的行不和前一行比，也不算重疊
    let d = main_only(json!([
        { "id": 2, "start": 1000, "end": 2500, "words": [
            { "id": 3, "text": "あ", "start": 1000 }, { "id": 4, "text": "い", "start": 1500 } ] },
        { "id": 5, "start": 1000, "end": 2400, "words": [
            { "id": 6, "text": "う", "start": 1000 }, { "id": 7, "text": "え", "start": 1600 } ] },
        { "id": 8, "start": 2600, "words": [ { "id": 9, "text": "お", "start": 2600 } ] }
    ]));
    assert!(codes(&d).is_empty(), "{:?}", codes(&d));

    // 行內的倒退照報
    let inner = main_only(json!([
        { "id": 2, "start": 1000, "end": 2500, "words": [ { "id": 3, "text": "あ", "start": 1000 } ] },
        { "id": 4, "start": 1000, "words": [
            { "id": 5, "text": "い", "start": 1000 },
            { "id": 6, "text": "う", "start": 1600 },
            { "id": 7, "text": "え", "start": 1550 } ] }
    ]));
    assert_eq!(codes(&inner), vec!["time.non_monotonic"]);
}

#[test]
fn reading_end_over_next_line_is_not_reverse() {
    // 假名行的行尾（reading_end）蓋到下一行的第一個讀音時間：同 R-2，讀音序列不報 non_monotonic
    let d = main_only(json!([
        { "id": 2, "start": 1000, "end": 2000, "reading_timing": "independent", "reading_end": 2200,
          "words": [ { "id": 3, "text": "漢", "start": 1000, "readings": [
              { "text": "かん", "segments": [ { "text": "か", "start": 1000 }, { "text": "ん", "start": 1300 } ] } ] } ] },
        { "id": 4, "start": 2100, "reading_timing": "independent",
          "words": [ { "id": 5, "text": "字", "start": 2100, "readings": [
              { "text": "じ", "segments": [ { "text": "じ", "start": 2100 } ] } ] } ] }
    ]));
    assert!(codes(&d).is_empty(), "{:?}", codes(&d));
}

#[test]
fn beyond_duration_only_with_audio() {
    let d = main_only(json!([
        { "id": 2, "start": 9000, "words": [ { "id": 3, "text": "あ" } ] }
    ]));
    assert!(codes(&d).is_empty(), "沒有音檔時不跑");
    let with_audio: Vec<String> = check_times(&d, TimeContext::with_audio(8000))
        .into_iter()
        .map(|x| x.code)
        .collect();
    assert_eq!(with_audio, vec!["time.beyond_duration"]);
}

#[test]
fn beyond_duration_is_reported_once_per_line() {
    // 同一行有好幾個時間超出曲長：只報一條，time 是最早超出的那一個、count 是幾個（diagnostics.md）
    let d = main_only(json!([
        { "id": 2, "start": 9000, "words": [
            { "id": 3, "text": "あ" }, { "id": 4, "text": "い", "start": 9500 }, { "id": 5, "text": "う", "start": 9800 } ] },
        { "id": 6, "start": 1000, "words": [ { "id": 7, "text": "え" } ] }
    ]));
    let got = check_times(&d, TimeContext::with_audio(8000));
    let beyond: Vec<&Diagnostic> = got
        .iter()
        .filter(|x| x.code == "time.beyond_duration")
        .collect();
    assert_eq!(beyond.len(), 1, "{got:?}");
    assert_eq!(arg(beyond[0], "time"), 9000);
    assert_eq!(arg(beyond[0], "count"), 3);
}

#[test]
fn reading_times_against_base() {
    let d = main_only(json!([
        { "id": 2, "start": 1000, "words": [
            { "id": 3, "text": "漢字", "start": 1000, "readings": [
                { "text": "かん", "base": { "from": 0, "to": 1 } },
                { "text": "じ", "base": { "from": 1, "to": 2 }, "segments": [ { "text": "じ", "start": 900 } ] }
            ] },
            { "id": 4, "text": "明", "start": 2000, "readings": [
                { "text": "あ", "base": { "from": 0, "to": 1 } }
            ] },
            { "id": 5, "text": "日", "start": 2500, "readings": [
                { "text": "した", "segments": [ { "text": "し" }, { "text": "た", "start": 2700 } ] }
            ] }
        ], "end": 2600 }
    ]));
    let c = codes(&d);
    assert!(c.contains(&"reading.time_before_base".to_string()), "{c:?}");
    assert!(
        c.contains(&"reading.after_next_tag".to_string()),
        "2700 晚於行尾 2600：{c:?}"
    );
}

#[test]
fn mid_grapheme_and_unaligned() {
    // 「か」＋組合用濁點是一個字位叢集；範圍切在中間
    let d = main_only(json!([
        { "id": 2, "start": 1000, "words": [
            { "id": 3, "text": "か\u{3099}き", "start": 1000, "readings": [
                { "text": "x", "base": { "from": 0, "to": 1 } }
            ] }
        ] },
        { "id": 4, "start": 3000, "reading_timing": "independent",
          "reading_unaligned": { "text": "かな" },
          "words": [ { "id": 5, "text": "仮名", "start": 3000 } ] }
    ]));
    let c = codes(&d);
    assert!(c.contains(&"reading.mid_grapheme".to_string()), "{c:?}");
    assert!(c.contains(&"reading.unaligned".to_string()), "{c:?}");
}
