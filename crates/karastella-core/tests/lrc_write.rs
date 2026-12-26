//! LRC 系列的 writer（lrc-family §7）。樣本是自造的文字，不是歌詞。

use karastella_core::formats::FormatId;
use karastella_core::formats::lrc_read::read;
use karastella_core::formats::lrc_write::write;
use karastella_core::formats::read::ReadOptions;
use karastella_core::formats::write::{
    Decimals, OffsetOutput, ReadingOutput, TrailingSpace, WriteOptions, WriteOutput,
};
use karastella_core::ir::{Document, LineKind, Ms};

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

fn loss_codes(out: &WriteOutput) -> Vec<(&str, usize)> {
    out.losses
        .iter()
        .map(|l| (l.code.as_str(), l.count))
        .collect()
}

/// 清掉歌詞行與檔頭標籤的 raw（README §6 的重新產生往返）。
fn strip_raw(doc: &mut Document) {
    for t in &mut doc.tracks {
        for l in &mut t.lines {
            if l.kind == LineKind::Lyric {
                l.raw = None;
            }
        }
    }
    for t in &mut doc.meta.tags {
        t.raw = None;
    }
    doc.source.as_mut().expect("有來源").unedited = false;
}

/// 主軌每一行：（開始、結束、各單位（文字、開始、結束））。
type Shown = Vec<(
    Option<u32>,
    Option<u32>,
    Vec<(String, Option<u32>, Option<u32>)>,
)>;

fn shown(doc: &Document) -> Shown {
    let ms = |m: Option<Ms>| m.map(|x| x.get());
    doc.tracks[0]
        .lines
        .iter()
        .filter(|l| l.kind == LineKind::Lyric)
        .map(|l| {
            (
                ms(l.start),
                ms(l.end),
                l.words
                    .iter()
                    .map(|w| (w.text.clone(), ms(w.start), ms(w.end)))
                    .collect(),
            )
        })
        .collect()
}

const A2: &str = "[ti:Title]\n[ar:Someone]\n[offset:+100]\n\n\
                  [00:01.00]<00:01.00>漢<00:01.50>字<00:02.00>\n\
                  [00:03.00]今日<00:03.50><00:03.60>は<00:04.00> \n\
                  [00:05.00]untimed words\n\
                  [00:06.00]\n";

#[test]
fn same_format_is_lossless_through_raw_and_shortcut() {
    let doc = rd(FormatId::A2, A2);
    let opts = WriteOptions::from_source(&doc, FormatId::A2);
    let out = wr(&doc, &opts);
    assert_eq!(text(&out), A2, "照 raw 寫回，位元組相同");
    assert!(out.losses.is_empty(), "{:?}", out.losses);
    assert_eq!(out.files[0].ext, "lrc");
    let out = write(&doc, &opts, Some(A2.as_bytes())).expect("寫得出");
    assert_eq!(text(&out), A2, "原檔位元組捷徑");
}

#[test]
fn regenerated_lines_read_back_the_same() {
    for (fmt, src) in [
        (FormatId::A2, A2),
        (
            FormatId::Spec,
            "@Title=T\n[00:01:00][00:01:20]今[00:01:50]日[00:02:00]\n[00:03:00]あ[00:03:40][00:03:50]い\n",
        ),
        (
            FormatId::Dot,
            "[00:01.000]今[00:01.200]日[00:01.500]\n[00:02.000][00:02.100]x[00:02.300]\n",
        ),
        (
            FormatId::Simple,
            "[00:01.00]one\n[00:02.00]two\n\n[00:03.00]\n",
        ),
    ] {
        let doc = rd(fmt, src);
        let mut stripped = doc.clone();
        strip_raw(&mut stripped);
        let out = wr(&stripped, &WriteOptions::from_source(&stripped, fmt));
        let back = rd(fmt, &text(&out));
        assert_eq!(shown(&back), shown(&doc), "{fmt}：\n{}", text(&out));
        assert_eq!(back.meta.title, doc.meta.title);
        assert!(out.losses.is_empty(), "{fmt}: {:?}", out.losses);
    }
}

#[test]
fn a2_to_other_forms() {
    let doc = rd(
        FormatId::A2,
        "[ti:T]\n[lr:L]\n[00:01.00]<00:01.00>漢<00:01.50>字<00:02.00>\n",
    );
    let out = wr(&doc, &WriteOptions::new(FormatId::Spec));
    assert_eq!(text(&out), "@Title=T\n[00:01:00]漢[00:01:50]字[00:02:00]\n");
    assert_eq!(loss_codes(&out), [("loss.meta", 1)], "[lr:] 寫成仕様書不寫");
    assert_eq!(out.files[0].ext, "kra", "卡拉 OK 型");
    let out = wr(&doc, &WriteOptions::new(FormatId::Dot));
    assert_eq!(
        text(&out),
        "[ti:T]\n[lr:L]\n[00:01.000]漢[00:01.500]字[00:02.000]\n"
    );
    assert!(out.losses.is_empty());
    let out = wr(&doc, &WriteOptions::new(FormatId::Simple));
    assert_eq!(text(&out), "[ti:T]\n[lr:L]\n[00:01.00]漢字\n");
    assert_eq!(
        loss_codes(&out),
        [
            ("loss.line_end", 1),
            ("loss.unit_boundary", 1),
            ("loss.word_time", 1)
        ]
    );
}

#[test]
fn rounding_and_push() {
    // 點毫秒 → 仕様書（10 ms）：1.001 與 1.004 都捨入成 1.00，後面那個往後推一個單位
    let doc = rd(FormatId::Dot, "[00:01.001]a[00:01.004]b[00:01.020]\n");
    let out = wr(&doc, &WriteOptions::new(FormatId::Spec));
    assert_eq!(text(&out), "[00:01:00]a[00:01:01]b[00:01:02]\n");
    assert_eq!(
        loss_codes(&out),
        [("loss.rounding", 1), ("loss.rounding_push", 1)]
    );
}

#[test]
fn precision_follows_the_source() {
    // 點毫秒寫成 A2：取精細的那個（三位）
    let doc = rd(FormatId::Dot, "[00:01.001]a[00:01.004]b\n");
    let out = wr(&doc, &WriteOptions::new(FormatId::A2));
    assert_eq!(text(&out), "[00:01.001]a<00:01.004>b\n");
    // 指定位數
    let opts = WriteOptions {
        decimals: Decimals::Fixed(1),
        ..WriteOptions::new(FormatId::A2)
    };
    let doc = rd(FormatId::A2, "[00:01.00]a<00:01.40>b\n");
    assert_eq!(text(&wr(&doc, &opts)), "[00:01.0]a<00:01.4>b\n");
    // 只寫到秒的 Simple：時間改成寫不進秒的值 → 整份改用標準精度，給提示
    let mut doc = rd(FormatId::Simple, "[00:01]a\n[00:02]b\n");
    doc.tracks[0].lines[1].start = Ms::new(2_500);
    doc.tracks[0].lines[1].raw = None;
    doc.source.as_mut().expect("有來源").unedited = false;
    let out = wr(&doc, &WriteOptions::from_source(&doc, FormatId::Simple));
    assert_eq!(text(&out), "[00:01.00]a\n[00:02.50]b\n");
    assert_eq!(out.notices[0].code, "export.precision_raised");
}

#[test]
fn offsets() {
    let doc = rd(FormatId::A2, "[offset:+500]\n[00:01.00]a\n");
    let out = wr(&doc, &WriteOptions::new(FormatId::Spec));
    assert_eq!(
        text(&out),
        "@Offset=-500\n[00:01:00]a\n",
        "LRC 的正值是提早"
    );
    let opts = WriteOptions {
        offset: OffsetOutput::Apply,
        ..WriteOptions::new(FormatId::A2)
    };
    assert_eq!(text(&wr(&doc, &opts)), "[00:00.50]a\n");
    let doc = rd(FormatId::A2, "[offset:+2000]\n[00:01.00]a\n");
    let e = write(&doc, &opts, None).expect_err("負的");
    assert_eq!(e.code, "write.negative_time");
    assert_eq!(e.positions.len(), 1);
}

#[test]
fn out_of_range_for_spec() {
    let doc = rd(FormatId::A2, "[100:00.00]a\n");
    let e = write(&doc, &WriteOptions::new(FormatId::Spec), None).expect_err("超出");
    assert_eq!(e.code, "write.out_of_range");
    let out = wr(&doc, &WriteOptions::new(FormatId::A2));
    assert_eq!(text(&out), "[100:00.00]a\n", "A2 照寫三位的分");
}

#[test]
fn encoding_and_line_endings() {
    let doc = rd(FormatId::A2, "[00:01.00]a한b\n");
    let opts = WriteOptions {
        encoding: encoding_rs::SHIFT_JIS,
        newline: karastella_core::formats::write::LineEnding::Crlf,
        ..WriteOptions::new(FormatId::A2)
    };
    let out = wr(&doc, &opts);
    assert_eq!(out.files[0].bytes, b"[00:01.00]a?b\r\n");
    assert_eq!(loss_codes(&out), [("loss.encoding", 1)]);
}

#[test]
fn trailing_space_and_guard() {
    let doc = rd(FormatId::A2, "[00:01.00]a<00:02.00>\n[00:03.00]b \n");
    let mut stripped = doc.clone();
    strip_raw(&mut stripped);
    let opts = WriteOptions {
        guard_space: true,
        trailing_space: TrailingSpace::Strip,
        ..WriteOptions::new(FormatId::A2)
    };
    assert_eq!(
        text(&wr(&stripped, &opts)),
        "[00:01.00]a<00:02.00> \n[00:03.00]b\n"
    );
    // 選項會改到的行不照 raw
    assert_eq!(
        text(&wr(&doc, &opts)),
        "[00:01.00]a<00:02.00> \n[00:03.00]b\n"
    );
}

#[test]
fn text_that_reads_as_a_tag() {
    let mut doc = rd(FormatId::A2, "[00:01.00]x\n");
    doc.tracks[0].lines[0].words[0].text = "a[1:2]b\nc".into();
    doc.tracks[0].lines[0].raw = None;
    let out = wr(&doc, &WriteOptions::new(FormatId::A2));
    assert_eq!(text(&out), "[00:01.00]a[1:2]b c\n");
    assert_eq!(
        loss_codes(&out),
        [("loss.line_break", 1), ("loss.text_as_tag", 1)]
    );
}

#[test]
fn readings_not_written() {
    let doc = rd(FormatId::A2, "@Ruby1=漢,かん\n[00:01.00]漢字\n");
    let opts = WriteOptions {
        reading: ReadingOutput::None,
        ..WriteOptions::new(FormatId::A2)
    };
    let out = wr(&doc, &opts);
    assert_eq!(
        text(&out),
        "[00:01.00]漢字\n",
        "讀音輸出「不輸出」：不寫 @Ruby"
    );
    assert_eq!(loss_codes(&out), [("loss.reading", 1)]);
}

#[test]
fn header_tags_between_forms() {
    let doc = rd(
        FormatId::Spec,
        "@Title=T\n@EditedBy=E\n[ti:old]\n[00:01:00]a\n@Bgfile=x.png\n",
    );
    let out = wr(&doc, &WriteOptions::new(FormatId::A2));
    assert_eq!(
        text(&out),
        "@EditedBy=E\n[ti:old]\n[00:01.00]a\n@Bgfile=x.png\n",
        "目標那一族已經有 [ti:]：@Title 不寫；仕様書專屬的照原位置"
    );
    assert_eq!(loss_codes(&out), [("loss.meta", 1)]);
}
