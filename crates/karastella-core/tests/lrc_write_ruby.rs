//! `@Ruby` 的寫出（lrc-family §6.3、§6.4）。樣本是自造的文字，不是歌詞。

use karastella_core::formats::FormatId;
use karastella_core::formats::lrc_read::read;
use karastella_core::formats::lrc_write::write;
use karastella_core::formats::read::ReadOptions;
use karastella_core::formats::write::{WriteOptions, WriteOutput};
use karastella_core::ir::{Document, LineKind};

fn rd(format: FormatId, text: &str) -> Document {
    read(text.as_bytes(), format, &ReadOptions::default())
        .expect("讀得出")
        .document
}

fn wr(doc: &Document, format: FormatId) -> WriteOutput {
    write(doc, &WriteOptions::from_source(doc, format), None).expect("寫得出")
}

fn text(out: &WriteOutput) -> String {
    String::from_utf8(out.files[0].bytes.clone()).expect("UTF-8")
}

/// 每一行的讀音：（行、單位、讀音文字、各段的開始）。
fn readings(doc: &Document) -> Vec<(usize, usize, String, Vec<Option<u32>>)> {
    let mut out = Vec::new();
    let lyric = doc.tracks[0]
        .lines
        .iter()
        .filter(|l| l.kind == LineKind::Lyric);
    for (li, l) in lyric.enumerate() {
        for (wi, w) in l.words.iter().enumerate() {
            for r in &w.readings {
                out.push((
                    li,
                    wi,
                    r.text.clone(),
                    r.segments
                        .iter()
                        .map(|s| s.start.map(|m| m.get()))
                        .collect(),
                ));
            }
        }
    }
    out
}

/// 寫出、讀回來，讀音要相同。
fn roundtrip(doc: &Document, format: FormatId) -> String {
    let out = wr(doc, format);
    let back = rd(format, &text(&out));
    assert_eq!(readings(&back), readings(doc), "讀回來\n{}", text(&out));
    assert!(out.losses.is_empty(), "{:?}", out.losses);
    text(&out)
}

#[test]
fn original_dictionary_is_reused() {
    let src = "@Ruby1=漢,かん\n@Ruby2=日,ひ,[00:05.00]\n[00:01.00]<00:01.00>漢<00:01.50>字\n[00:06.00]日\n";
    let doc = rd(FormatId::A2, src);
    assert_eq!(roundtrip(&doc, FormatId::A2), src);
}

#[test]
fn changed_readings_are_regenerated_in_place() {
    let mut doc = rd(
        FormatId::A2,
        "[ti:T]\n@Ruby1=漢,かん\n@Ruby9=無,む\n[00:01.00]漢字\n",
    );
    doc.tracks[0].lines[0].words[0].readings[0].text = "かな".into();
    let out = wr(&doc, FormatId::A2);
    assert_eq!(text(&out), "[ti:T]\n@Ruby1=漢,かな\n[00:01.00]漢字\n");
    // 原字典裡沒套用的條目列入 loss.meta
    let codes: Vec<&str> = out.losses.iter().map(|l| l.code.as_str()).collect();
    assert_eq!(codes, ["loss.meta"]);
}

#[test]
fn embedded_times_follow_the_target_notation() {
    let doc = rd(
        FormatId::A2,
        "@Ruby1=漢字,かん[00:00.50]じ\n[00:01.00]漢字[00:02.00]\n",
    );
    let out = roundtrip(&doc, FormatId::Spec);
    assert!(out.starts_with("@Ruby1=漢字,かん[00:00:50]じ\n"), "{out}");
    let out = roundtrip(&doc, FormatId::Dot);
    assert!(out.starts_with("@Ruby1=漢字,かん[00:00.500]じ\n"), "{out}");
}

#[test]
fn different_readings_at_different_times() {
    let mut doc = rd(
        FormatId::A2,
        "@Ruby1=日,ひ\n[00:01.00]日\n[00:02.00]日\n[00:03.00]日\n",
    );
    doc.tracks[0].lines[1].words[0].readings[0].text = "か".into();
    let out = roundtrip(&doc, FormatId::A2);
    assert!(
        out.starts_with(
            "@Ruby1=日,ひ,[00:01.00],[00:01.00]\n@Ruby2=日,か,[00:02.00],[00:02.00]\n@Ruby3=日,ひ,[00:03.00],[00:03.00]\n"
        ),
        "{out}"
    );
    // 中間那一處沒有讀音：一串一串（兩條）和「全曲一條＋取消一條」一樣多時用前一種
    let mut doc = rd(
        FormatId::A2,
        "@Ruby1=日,ひ\n[00:01.00]日\n[00:02.00]日\n[00:03.00]日\n",
    );
    doc.tracks[0].lines[1].words[0].readings.clear();
    let out = roundtrip(&doc, FormatId::A2);
    assert!(
        out.starts_with("@Ruby1=日,ひ,[00:01.00],[00:01.00]\n@Ruby2=日,ひ,[00:03.00],[00:03.00]\n"),
        "{out}"
    );
}

#[test]
fn new_dictionary_goes_to_the_end_longer_bases_first() {
    let mut doc = rd(FormatId::A2, "[00:01.00]今日\n[00:02.00]日\n");
    let mut lines = doc.tracks[0].lines.clone();
    lines[0].words[0]
        .readings
        .push(karastella_core::ir::Reading {
            text: "きょう".into(),
            base: None,
            span: 1,
            segments: Vec::new(),
        });
    lines[1].words[0]
        .readings
        .push(karastella_core::ir::Reading {
            text: "ひ".into(),
            base: None,
            span: 1,
            segments: Vec::new(),
        });
    for l in &mut lines {
        l.raw = None;
    }
    doc.tracks[0].lines = lines;
    doc.source.as_mut().expect("有來源").unedited = false;
    let out = roundtrip(&doc, FormatId::A2);
    assert_eq!(
        out, "[00:01.00]今日\n[00:02.00]日\n@Ruby1=今日,きょう\n@Ruby2=日,ひ\n",
        "「日」在「今日」裡面那一處不管；長的先編號"
    );
}
