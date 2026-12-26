//! `@Ruby` 的讀入（lrc-family §6.1、§6.2）。樣本是自造的文字，不是歌詞。

use karastella_core::diag::ArgValue;
use karastella_core::formats::FormatId;
use karastella_core::formats::lrc_read::read;
use karastella_core::formats::read::{ReadOptions, ReadOutput};
use karastella_core::ir::{Line, Reading};
use karastella_core::validate::check_structure;

fn rd(format: FormatId, text: &str) -> ReadOutput {
    let out = read(text.as_bytes(), format, &ReadOptions::default()).expect("讀得出");
    let s = check_structure(&out.document);
    assert!(s.is_empty(), "結構錯誤：{s:?}");
    out
}

fn line(out: &ReadOutput, i: usize) -> &Line {
    &out.document.tracks[0].lines[i]
}

/// 每個單位的讀音：（單位索引、讀音文字、base、span、各段（文字、開始））。
type Shown = (
    usize,
    String,
    Option<(u32, u32)>,
    u32,
    Vec<(String, Option<u32>)>,
);

fn readings(l: &Line) -> Vec<Shown> {
    let mut out = Vec::new();
    for (i, w) in l.words.iter().enumerate() {
        for r in &w.readings {
            out.push(show(i, r));
        }
    }
    out
}

fn show(i: usize, r: &Reading) -> Shown {
    (
        i,
        r.text.clone(),
        r.base.map(|b| (b.from, b.to)),
        r.span,
        r.segments
            .iter()
            .map(|s| (s.text.clone(), s.start.map(|m| m.get())))
            .collect(),
    )
}

fn codes(out: &ReadOutput) -> Vec<&str> {
    out.diagnostics.iter().map(|d| d.code.as_str()).collect()
}

fn s(x: &str) -> String {
    x.to_string()
}

#[test]
fn whole_unit_span_and_middle() {
    let out = rd(
        FormatId::A2,
        "@Ruby1=漢,かん\n@Ruby2=明日,あした\n@Ruby3=日,ひ\n\
         [00:01.00]<00:01.00>漢<00:01.50>字\n\
         [00:02.00]<00:02.00>明<00:02.30>日<00:02.60>\n\
         [00:03.00]今日は\n",
    );
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    assert_eq!(readings(line(&out, 0)), [(0, s("かん"), None, 1, vec![])]);
    assert_eq!(
        readings(line(&out, 1)),
        [(0, s("あした"), None, 2, vec![])],
        "跨單位：在第一個單位建一份，span 2"
    );
    assert_eq!(
        readings(line(&out, 2)),
        [(0, s("ひ"), Some((1, 2)), 1, vec![])],
        "單位中間"
    );
    // 原字典照原樣留在 tags
    assert_eq!(out.document.meta.tags.len(), 3);
}

#[test]
fn embedded_times_are_relative_to_the_base() {
    let out = rd(
        FormatId::Spec,
        "@Ruby1=漢字,かん[00:00:50]じ\n@Ruby2=日,[00:00:10]ひ\n@Ruby3=今,[00:00:20]い\n\
         [00:01:00]漢字[00:02:00]\n\
         [00:03:00]今日\n",
    );
    assert_eq!(
        readings(line(&out, 0)),
        [(
            0,
            s("かんじ"),
            None,
            1,
            vec![(s("かん"), None), (s("じ"), Some(1_500))]
        )]
    );
    // 單位中間：第一段前面的標籤存成第一段的開始；從第一個字開始：丟掉
    assert_eq!(
        readings(line(&out, 1)),
        [
            (0, s("い"), Some((0, 1)), 1, vec![]),
            (0, s("ひ"), Some((1, 2)), 1, vec![(s("ひ"), Some(3_100))])
        ]
    );
    assert_eq!(codes(&out), ["reading.ruby_time_dropped"]);
}

#[test]
fn cancel_overlap_and_range() {
    let out = rd(
        FormatId::A2,
        "@Ruby1=日,ひ\n@Ruby2=日\n@Ruby3=今日,きょう\n@Ruby4=日は,X\n@Ruby5=今,い\n\
         @Ruby6=は,わ,[00:05.00],[00:06.00]\n\
         [00:01.00]今日は\n[00:05.50]は\n",
    );
    // 1 被 2 取消；4 和 3 重疊（不是落在裡面）→ 警告；5 落在 3 裡面而且比較短 → 不警告
    assert_eq!(
        readings(line(&out, 0)),
        [(0, s("きょう"), Some((0, 2)), 1, vec![])]
    );
    assert_eq!(readings(line(&out, 1)), [(0, s("わ"), None, 1, vec![])]);
    let overlap: Vec<_> = out
        .diagnostics
        .iter()
        .filter(|d| d.code == "reading.ruby_overlap")
        .collect();
    assert_eq!(overlap.len(), 1);
    assert_eq!(overlap[0].args["first"], ArgValue::Int(3));
    assert_eq!(overlap[0].args["second"], ArgValue::Int(4));
    let unused: Vec<&ArgValue> = out
        .diagnostics
        .iter()
        .filter(|d| d.code == "reading.ruby_unused")
        .map(|d| &d.args["number"])
        .collect();
    assert_eq!(
        unused,
        [&ArgValue::Int(1), &ArgValue::Int(4), &ArgValue::Int(5)]
    );
}

#[test]
fn invalid_entries_and_numbering() {
    let out = rd(
        FormatId::A2,
        "@Ruby1=,x\n@Ruby2=a,b,c,d,e\n@Ruby3=a,b,xx\n@Ruby4=a,[00:00.10]\n@Ruby06=a,b\n[00:01.00]a\n",
    );
    let reasons: Vec<&ArgValue> = out
        .diagnostics
        .iter()
        .filter(|d| d.code == "reading.ruby_invalid")
        .map(|d| &d.args["reason"])
        .collect();
    let expect = ["base", "fields", "time", "reading"].map(|x| ArgValue::Str(s(x)));
    assert_eq!(reasons, expect.iter().collect::<Vec<_>>());
    assert!(codes(&out).contains(&"reading.ruby_numbering"));
    assert_eq!(readings(line(&out, 0)), [(0, s("b"), None, 1, vec![])]);
}

#[test]
fn nfc_matching_respects_merges() {
    // 線上是分解的「か＋濁點」；親文字寫成合成的「が」也比得到，「か」不會比到合併的一半
    let out = rd(
        FormatId::A2,
        "@Ruby1=が,ガ\n@Ruby2=か,カ\n[00:01.00]か\u{3099}\n",
    );
    assert_eq!(readings(line(&out, 0)), [(0, s("ガ"), None, 1, vec![])]);
    assert_eq!(codes(&out), ["reading.ruby_unused"]);
}

#[test]
fn base_without_time() {
    let out = rd(
        FormatId::A2,
        "@Ruby1=漢,かん\n@Ruby2=字,じ,[00:00.00]\n漢字\n",
    );
    assert_eq!(
        readings(line(&out, 0)),
        [(0, s("かん"), Some((0, 1)), 1, vec![])],
        "沒寫範圍的照套，不帶逐字時間"
    );
    assert_eq!(
        codes(&out),
        [
            "reading.unresolved_time",
            "reading.ruby_unused",
            "reading.unresolved_time"
        ]
    );
}
