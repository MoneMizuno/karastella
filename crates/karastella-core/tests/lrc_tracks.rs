//! LRC 系列寫出非主軌的行與假名行（lrc-family §7.1、§7.4、§7.5）。樣本是自造的文字，不是歌詞。

use karastella_core::formats::FormatId;
use karastella_core::formats::lrc_read::read;
use karastella_core::formats::lrc_write::write;
use karastella_core::formats::read::ReadOptions;
use karastella_core::formats::write::{ReadingOutput, WriteOptions, WriteOutput};
use karastella_core::ir::{Document, Id, Line, Reading, Singer, SingerKind, Track, TrackRole};
use karastella_core::recognize;

fn rd(format: FormatId, text: &str) -> Document {
    read(text.as_bytes(), format, &ReadOptions::default())
        .expect("讀得出")
        .document
}

fn wr(doc: &Document, opts: &WriteOptions) -> WriteOutput {
    write(doc, opts, None).expect("寫得出")
}

fn text(out: &WriteOutput) -> String {
    String::from_utf8(out.files[0].bytes.clone()).expect("UTF-8")
}

fn codes(out: &WriteOutput) -> Vec<(&str, usize)> {
    out.losses
        .iter()
        .map(|l| (l.code.as_str(), l.count))
        .collect()
}

fn id(doc: &mut Document) -> Id {
    let v = doc.next_id;
    doc.next_id = Id::new(v.get() + 1).expect("識別碼");
    v
}

/// 讀進來的一行（只取文字與行頭），搬到新的軌。
fn take(doc: &mut Document, k: usize) -> Line {
    doc.tracks[0].lines.remove(k)
}

#[test]
fn simultaneous_lines_are_inserted_by_time() {
    let mut doc = rd(
        FormatId::Simple,
        "[00:01.00]A\n[00:05.00]B\n[00:09.00]C\n[00:01.00]s1\n[00:05.00]s2\n[00:07.00]s3\ns4\n[00:20.00]s5\n",
    );
    let a = doc.tracks[0].lines[0].id;
    let mut sim: Vec<Line> = (0..5).map(|_| take(&mut doc, 3)).collect();
    sim[0].pair = Some(a);
    // s4 沒有時間：把它變成歌詞行（讀進來是原樣行）
    let wid = id(&mut doc);
    sim[3] = Line {
        kind: karastella_core::ir::LineKind::Lyric,
        words: vec![karastella_core::ir::Word {
            id: wid,
            text: "s4".into(),
            start: None,
            end: None,
            readings: Vec::new(),
            part: None,
            emphasis: false,
            format_attrs: Default::default(),
        }],
        raw: None,
        ..sim[3].clone()
    };
    let tid = id(&mut doc);
    doc.tracks.push(Track {
        id: tid,
        role: TrackRole::Simultaneous,
        name: None,
        lang: None,
        scheme: None,
        default_part: None,
        lines: sim,
    });
    doc.source.as_mut().expect("來源").unedited = false;
    let out = wr(&doc, &WriteOptions::from_source(&doc, FormatId::Simple));
    assert_eq!(
        text(&out),
        "[00:01.00]A\n[00:01.00]s1\n[00:05.00]B\n[00:05.00]s2\n[00:07.00]s3\ns4\n[00:09.00]C\n[00:20.00]s5\n"
    );
    assert!(codes(&out).contains(&("loss.track", 5)));
    // 不輸出時全部列入 loss.track
    let mut o = WriteOptions::from_source(&doc, FormatId::Simple);
    o.simultaneous = karastella_core::formats::write::SimultaneousOutput::None;
    let out = wr(&doc, &o);
    assert_eq!(text(&out), "[00:01.00]A\n[00:05.00]B\n[00:09.00]C\n");
    assert!(codes(&out).contains(&("loss.track", 5)));
}

/// 分句同步的翻譯（自己的時間都和主行的某個時間同值）：重新產生時中間的時間照寫，讀回來仍是翻譯；
/// 有一個時間對不到主行的，照舊只寫行頭、列入會失去，位置在那個單位。
#[test]
fn phrase_synced_translation_keeps_its_times() {
    let doc_of = |second: &str| {
        let mut doc = rd(
            FormatId::A2,
            &format!(
                "[00:01.00]<00:01.00>A<00:01.50>B<00:02.00>C<00:02.50>\n[00:01.00]<00:01.00>tr<{second}>two<00:02.50>\n"
            ),
        );
        let a = doc.tracks[0].lines[0].id;
        let mut tr = take(&mut doc, 1);
        tr.pair = Some(a);
        let tid = id(&mut doc);
        doc.tracks.push(Track {
            id: tid,
            role: TrackRole::Translation,
            name: None,
            lang: None,
            scheme: None,
            default_part: None,
            lines: vec![tr],
        });
        doc.source.as_mut().expect("來源").unedited = false;
        for l in doc.tracks.iter_mut().flat_map(|t| &mut t.lines) {
            l.raw = None;
        }
        doc
    };
    let out_of = |doc: &Document, f: FormatId| {
        let mut o = WriteOptions::from_source(doc, f);
        o.tracks = karastella_core::formats::write::TrackSelect::All;
        wr(doc, &o)
    };
    let synced = doc_of("00:02.00");
    for (f, line) in [
        (
            FormatId::A2,
            "[00:01.00]<00:01.00>tr<00:02.00>two<00:02.50>",
        ),
        (FormatId::Spec, "[00:01:00]tr[00:02:00]two[00:02:50]"),
        (FormatId::Dot, "[00:01.000]tr[00:02.000]two[00:02.500]"),
    ] {
        let out = out_of(&synced, f);
        assert_eq!(text(&out).lines().nth(1), Some(line), "{f:?}");
        assert!(
            !codes(&out).iter().any(|c| c.0 == "loss.pair_time"),
            "{f:?}：{:?}",
            codes(&out)
        );
    }
    // 整行一個單位、只有行尾和主行同值的：行尾照寫
    let mut whole = doc_of("00:02.00");
    let x = &mut whole.tracks[1].lines[0];
    x.words[0].text = "trtwo".into();
    x.words.truncate(1);
    let out = out_of(&whole, FormatId::Dot);
    assert_eq!(
        text(&out).lines().nth(1),
        Some("[00:01.000]trtwo[00:02.500]")
    );
    assert!(!codes(&out).iter().any(|c| c.0 == "loss.pair_time"));
    // 只差 10 毫秒也不算同步：寫不出，位置在第二個單位
    let off = doc_of("00:02.01");
    let out = out_of(&off, FormatId::A2);
    assert_eq!(text(&out).lines().nth(1), Some("[00:01.00]trtwo"));
    let lost = out
        .losses
        .iter()
        .find(|l| l.code == "loss.pair_time")
        .expect("列入會失去");
    assert_eq!(lost.count, 1);
    assert_eq!(
        lost.positions[0].word,
        Some(off.tracks[1].lines[0].words[1].id)
    );
    // WebVTT 的翻譯預設寫在同一個 cue、中間的時間寫不出：位置一樣在那個單位（匯出前要問）
    let mut o = WriteOptions::from_source(&synced, FormatId::Vtt);
    o.tracks = karastella_core::formats::write::TrackSelect::All;
    let vtt = karastella_core::formats::write_as(&synced, &o, None)
        .expect("有 writer")
        .expect("寫得出");
    let lost = vtt
        .losses
        .iter()
        .find(|l| l.code == "loss.pair_time")
        .expect("列入會失去");
    assert_eq!(
        lost.positions[0].word,
        Some(synced.tracks[1].lines[0].words[1].id)
    );
    // Simple LRC 寫不出逐字時間：照舊
    let out = out_of(&synced, FormatId::Simple);
    assert_eq!(text(&out).lines().nth(1), Some("[00:01.00]trtwo"));
    assert!(codes(&out).contains(&("loss.pair_time", 1)));
}

#[test]
fn inline_translation_times_and_unpaired_lines() {
    let mut doc = rd(
        FormatId::A2,
        "[00:01.00]<00:01.00>A<00:01.50>B\n[00:02.00]tr\n[00:03.00]lonely\n",
    );
    let a = doc.tracks[0].lines[0].id;
    let mut tr = vec![take(&mut doc, 1), take(&mut doc, 1)];
    tr[0].pair = Some(a);
    let tid = id(&mut doc);
    doc.tracks.push(Track {
        id: tid,
        role: TrackRole::Translation,
        name: None,
        lang: None,
        scheme: None,
        default_part: None,
        lines: tr,
    });
    doc.source.as_mut().expect("來源").unedited = false;
    let mut o = WriteOptions::from_source(&doc, FormatId::A2);
    o.tracks = karastella_core::formats::write::TrackSelect::All;
    let out = wr(&doc, &o);
    // 翻譯行用 L 寫出的行頭；自己的時間寫不出
    assert_eq!(
        text(&out),
        "[00:01.00]<00:01.00>A<00:01.50>B\n[00:01.00]tr\n"
    );
    let c = codes(&out);
    assert!(c.contains(&("loss.pair_time", 1)), "{c:?}");
    assert!(c.contains(&("loss.unpaired_line", 1)), "{c:?}");
}

#[test]
fn edited_reading_is_listed_as_reading_form() {
    let mut r = read(
        "[00:01.00]海を見る\n[00:01.00]うみをみる\n[00:04.00]山に登る\n[00:04.00]やまにのぼる\n[00:07.00]空が青い\n[00:07.00]そらがあおい\n"
            .as_bytes(),
        FormatId::Simple,
        &ReadOptions::default(),
    )
    .expect("讀得出");
    let opts = recognize::Options {
        split: true,
        ..recognize::Options::default()
    };
    recognize::run(&mut r.document, &r.origins, &opts);
    let mut doc = r.document;
    let o = WriteOptions::from_source(&doc, FormatId::Simple);
    assert_eq!(o.reading, ReadingOutput::DualLine);
    // 沒改：照 reading_raw 原樣寫，沒有 loss.reading_form
    let out = wr(&doc, &o);
    assert!(!codes(&out).iter().any(|c| c.0 == "loss.reading_form"));
    // 改了第一行的讀音：指紋不同，照讀音重寫，文字和原檔不同 → loss.reading_form
    let w = &mut doc.tracks[0].lines[0].words[0];
    w.readings[0] = Reading {
        text: "うーみ".into(),
        ..w.readings[0].clone()
    };
    let out = wr(&doc, &o);
    assert!(
        text(&out).contains("[00:01.00]うーみをみる\n"),
        "{}",
        text(&out)
    );
    assert!(codes(&out).contains(&("loss.reading_form", 1)));
    // 只輸出ルビ時也比
    let mut ruby = o;
    ruby.reading = ReadingOutput::Ruby;
    let out = wr(&doc, &ruby);
    assert!(codes(&out).contains(&("loss.reading_form", 1)));
}

#[test]
fn kana_line_prefix_uses_singer_readings() {
    let mut doc = rd(FormatId::A2, "[00:01.00]漢字\n");
    let sid = id(&mut doc);
    doc.singers.push(Singer {
        id: sid,
        name: "A".into(),
        reading: Some("えー".into()),
        color: None,
        kind: SingerKind::Person,
    });
    let l = &mut doc.tracks[0].lines[0];
    l.singers = vec![sid];
    l.singer_prefix = Some("A：".into());
    l.raw = None;
    l.words[0].readings.push(Reading {
        text: "かんじ".into(),
        base: None,
        span: 1,
        segments: Vec::new(),
    });
    doc.source.as_mut().expect("來源").unedited = false;
    let mut o = WriteOptions::from_source(&doc, FormatId::A2);
    o.reading = ReadingOutput::DualLine;
    let out = wr(&doc, &o);
    assert_eq!(text(&out), "[00:01.00]A：漢字\n[00:01.00]えー：かんじ\n");
}

/// 雙行冗餘摺疊：字和主行一樣、但前綴是演唱者的讀音時不算相同，假名行照寫（否則演唱者的讀音會不見）。
#[test]
fn fold_keeps_kana_line_when_prefix_reading_differs() {
    let mut doc = rd(FormatId::A2, "[00:01.00]らららー\n");
    let sid = id(&mut doc);
    doc.singers.push(Singer {
        id: sid,
        name: "全員".into(),
        reading: Some("ぜんいん".into()),
        color: None,
        kind: SingerKind::All,
    });
    let l = &mut doc.tracks[0].lines[0];
    l.singers = vec![sid];
    l.singer_prefix = Some("全員：".into());
    l.raw = None;
    doc.source.as_mut().expect("來源").unedited = false;
    let mut o = WriteOptions::from_source(&doc, FormatId::A2);
    o.reading = ReadingOutput::DualLine;
    o.dual_fold = true;
    let out = wr(&doc, &o);
    assert_eq!(
        text(&out),
        "[00:01.00]全員：らららー\n[00:01.00]ぜんいん：らららー\n"
    );
    // 演唱者沒有讀音（前綴相同）時照舊摺
    doc.singers[0].reading = None;
    let out = wr(&doc, &o);
    assert_eq!(text(&out), "[00:01.00]全員：らららー\n");
    // 摺疊關：照寫
    o.dual_fold = false;
    let out = wr(&doc, &o);
    assert_eq!(
        text(&out),
        "[00:01.00]全員：らららー\n[00:01.00]全員：らららー\n"
    );
}
