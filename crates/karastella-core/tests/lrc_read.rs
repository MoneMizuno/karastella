//! LRC 系列的 reader（lrc-family §3～§5）。樣本是自造的文字，不是歌詞。

use std::path::PathBuf;

use karastella_core::diag::{ArgValue, Diagnostic};
use karastella_core::formats::FormatId;
use karastella_core::formats::lrc_read::read;
use karastella_core::formats::read::{Limits, ReadOptions, ReadOutput};
use karastella_core::ir::{CreditRole, Document, Line, LineKind, OffsetOrigin};
use karastella_core::validate::check_structure;

fn rd(format: FormatId, text: &str) -> ReadOutput {
    let out = read(text.as_bytes(), format, &ReadOptions::default()).expect("讀得出");
    let s = check_structure(&out.document);
    assert!(s.is_empty(), "結構錯誤：{s:?}");
    dump(format, text, &out.document);
    out
}

/// 寫到 target/tmp/lrc-read-out，給 JSON Schema 驗證用。
#[allow(clippy::disallowed_methods)] // 測試的輸出，不經產品的沙箱
fn dump(format: FormatId, text: &str, d: &Document) {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("lrc-read-out");
    std::fs::create_dir_all(&dir).expect("建資料夾");
    let h = text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |a, b| {
        (a ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    });
    std::fs::write(
        dir.join(format!("{format}-{h:016x}.json")),
        d.to_json().expect("寫成 JSON"),
    )
    .expect("寫檔");
}

fn lines(out: &ReadOutput) -> &[Line] {
    &out.document.tracks[0].lines
}

fn ms(v: Option<karastella_core::ir::Ms>) -> Option<u32> {
    v.map(|m| m.get())
}

/// 每個單位：（文字、開始、明寫結束）。
fn words(l: &Line) -> Vec<(&str, Option<u32>, Option<u32>)> {
    l.words
        .iter()
        .map(|w| (w.text.as_str(), ms(w.start), ms(w.end)))
        .collect()
}

fn codes(out: &ReadOutput) -> Vec<&str> {
    out.diagnostics.iter().map(|d| d.code.as_str()).collect()
}

fn find<'a>(out: &'a ReadOutput, code: &str) -> Vec<&'a Diagnostic> {
    out.diagnostics.iter().filter(|d| d.code == code).collect()
}

fn forms(out: &ReadOutput) -> Vec<String> {
    find(out, "time.nonstandard_tag")
        .iter()
        .map(|d| match &d.args["form"] {
            ArgValue::Str(s) => s.clone(),
            ArgValue::Int(i) => i.to_string(),
        })
        .collect()
}

#[test]
fn a2_examples_of_section_4_4() {
    let out = rd(
        FormatId::A2,
        "[00:12.00]<00:12.00>漢<00:12.40>字<00:12.90>\n\
         [00:12.00] <00:12.00> Hello <00:12.60> world <00:13.10>\n\
         [00:12.00]明<00:12.40><00:12.50>日\n\
         [00:12.00]今日<00:12.80> \n",
    );
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    let l = lines(&out);
    assert_eq!(l.len(), 4);
    assert_eq!(ms(l[0].start), Some(12_000));
    assert_eq!(
        words(&l[0]),
        [("漢", Some(12_000), None), ("字", Some(12_400), None)]
    );
    assert_eq!(ms(l[0].end), Some(12_900));
    assert_eq!(
        words(&l[1]),
        [
            (" Hello ", Some(12_000), None),
            (" world ", Some(12_600), None)
        ],
        "行首兩個標籤之間的空白不存"
    );
    assert_eq!(
        words(&l[2]),
        [("明", None, Some(12_400)), ("日", Some(12_500), None)]
    );
    assert_eq!(words(&l[3]), [("今日", None, None)]);
    assert_eq!(ms(l[3].end), Some(12_800));
    assert_eq!(l[3].trailing_ws.as_deref(), Some(" "));
    assert_eq!(
        l[0].raw.as_deref(),
        Some("[00:12.00]<00:12.00>漢<00:12.40>字<00:12.90>")
    );
    // seg_manual（§4.7 第 4 點）
    assert_eq!(
        l.iter().map(|x| x.seg_manual).collect::<Vec<_>>(),
        [true, true, true, false]
    );
    // 識別碼：先主軌，再照檔案順序發行與單位的號
    assert_eq!(out.document.tracks[0].id.get(), 1);
    assert_eq!(l[0].id.get(), 2);
    assert_eq!(l[0].words[1].id.get(), 4);
    assert_eq!(l[1].id.get(), 5);
    let src = out.document.source.as_ref().expect("有值");
    assert_eq!(src.format, "a2");
    assert_eq!(src.decimals, Some(2));
    assert!(src.unedited);
    assert_eq!(src.final_newline, Some(true));
}

#[test]
fn line_kinds_of_section_4_6() {
    let out = rd(
        FormatId::A2,
        "untimed text\n[::]\n[00:30.00]\n\n[# comment ]\n",
    );
    let l = lines(&out);
    assert_eq!(
        l.iter().map(|x| x.kind).collect::<Vec<_>>(),
        [
            LineKind::Lyric,
            LineKind::Passthrough,
            LineKind::Lyric,
            LineKind::Passthrough,
            LineKind::Passthrough
        ]
    );
    assert_eq!(words(&l[0]), [("untimed text", None, None)]);
    assert_eq!(l[1].raw.as_deref(), Some("[::]"));
    assert!(l[2].words.is_empty() && ms(l[2].start) == Some(30_000));
    assert_eq!(codes(&out), ["time.malformed_tag"]);
}

#[test]
fn runs_of_tags_and_extra_tags() {
    // 行中串三個：前一個的結束、多出來、下一個的開始
    let out = rd(
        FormatId::A2,
        "[00:01.00]a<00:01.10><00:01.20><00:01.30>b<00:02.00><00:02.10><00:02.20>\n",
    );
    let l = &lines(&out)[0];
    assert_eq!(
        words(l),
        [("a", None, Some(1_100)), ("b", Some(1_300), Some(2_000))]
    );
    assert_eq!(ms(l.end), Some(2_200));
    let extra = find(&out, "time.extra_tag");
    assert_eq!(extra.len(), 2);
    assert_eq!(extra[0].at.as_ref().expect("有值").src_col, Some(22));
    // a2 沒有行頭：最後一個是第一個單位的開始，前面的多出來
    let out = rd(FormatId::A2, "<00:01.00><00:01.50>x\n");
    let l = &lines(&out)[0];
    assert_eq!(ms(l.start), None);
    assert_eq!(words(l), [("x", Some(1_500), None)]);
    assert_eq!(codes(&out), ["time.extra_tag"]);
}

#[test]
fn spec_and_dot_read_by_position() {
    let out = rd(
        FormatId::Spec,
        "[00:01:00][00:01:20]今[00:01:50]日[00:02:00]\n",
    );
    let l = &lines(&out)[0];
    assert_eq!(ms(l.start), Some(1_000));
    assert_eq!(
        words(l),
        [("今", Some(1_200), None), ("日", Some(1_500), None)]
    );
    assert_eq!(ms(l.end), Some(2_000));
    assert!(out.diagnostics.is_empty(), "{:?}", out.diagnostics);
    // 點毫秒：行首只有一個標籤＝行頭，第一個單位沒有開始
    let out = rd(FormatId::Dot, "[00:01.000]今[00:01.200]日[00:01.500]\n");
    let l = &lines(&out)[0];
    assert_eq!(ms(l.start), Some(1_000));
    assert_eq!(words(l), [("今", None, None), ("日", Some(1_200), None)]);
    assert_eq!(
        out.document.source.as_ref().expect("有值").decimals,
        Some(3)
    );
    // 角括號在 spec、dot 是非標準（bracket），但照位置讀
    let out = rd(FormatId::Dot, "[00:01.000]今<00:01.200>日\n");
    assert_eq!(forms(&out), ["bracket"]);
    assert_eq!(words(&lines(&out)[0])[1].1, Some(1_200));
}

#[test]
fn repeated_lines_expand_in_time_order() {
    let text = "[ti:t]\n\
                [00:10.00]A\n\
                [00:05.00][00:20.00]R\n\
                [00:15.00]B\n\
                \n\
                [00:30.00]C\n";
    let out = rd(FormatId::Simple, text);
    let l = lines(&out);
    let shown: Vec<(Option<u32>, &str)> = l
        .iter()
        .map(|x| (ms(x.start), x.words.first().map_or("", |w| w.text.as_str())))
        .collect();
    assert_eq!(
        shown,
        [
            (Some(5_000), "R"),
            (Some(10_000), "A"),
            (Some(15_000), "B"),
            (Some(20_000), "R"),
            (None, ""),
            (Some(30_000), "C")
        ],
        "插在不晚於它的最後一個歌詞行之後、原樣行之前；最早的放在第一個歌詞行之前"
    );
    // 展開出來的行不帶 raw，識別碼接在後面
    assert!(l[0].raw.is_none() && l[3].raw.is_none());
    assert!(l[0].id.get() > l[5].words[0].id.get());
    assert!(l[3].id.get() > l[0].id.get());
    let src = out.document.source.as_ref().expect("有值");
    assert_eq!(
        src.options.get("lrc.repeat_lines").map(String::as_str),
        Some("1")
    );
    assert!(codes(&out).is_empty(), "{:?}", out.diagnostics);
    assert_eq!(out.document.next_id.get(), l[3].words[0].id.get() + 1);
}

#[test]
fn dot_blank_line_with_several_times_is_a_repeated_blank_line() {
    // lrc-family §4.2 的例外：點毫秒寫法裡整行只有兩個以上方括號時間、沒有字
    // ＝同一個空白行出現在這些時間；不再照逐字標籤讀（中間的時間報 time.extra_tag 不用）
    let text = "[00:01.000]あ[00:01.500]い[00:02.000]\n\
                [00:02.500][00:05.000][00:08.000]\n\
                [00:03.000]う[00:03.500]え[00:04.000]\n\
                [00:06.000]お[00:06.500]\n\
                [00:09.000][00:10.000] \n";
    let out = rd(FormatId::Dot, text);
    let l = lines(&out);
    let blanks: Vec<Option<u32>> = l
        .iter()
        .filter(|x| x.words.iter().all(|w| w.text.trim().is_empty()))
        .map(|x| ms(x.start))
        .collect();
    assert_eq!(
        blanks,
        [
            Some(2_500),
            Some(5_000),
            Some(8_000),
            Some(9_000),
            Some(10_000)
        ],
        "每個時間一個空白行（兩個時間也展開；行尾的空白不算字）"
    );
    assert!(
        !codes(&out).contains(&"time.extra_tag"),
        "{:?}",
        out.diagnostics
    );
    let src = out.document.source.as_ref().expect("有值");
    assert_eq!(
        src.options.get("lrc.repeat_lines").map(String::as_str),
        Some("2")
    );
    // 有字的行照逐字讀；只有一個時間的空白行照舊是一行
    let one = rd(FormatId::Dot, "[00:01.000]あ[00:01.500]\n[00:02.000]\n");
    let l1 = lines(&one);
    assert_eq!(l1.len(), 2);
    assert_eq!(ms(l1[0].start), Some(1_000), "第一個方括號是行頭");
    assert_eq!(ms(l1[0].end), Some(1_500));
    // spec 不變：仕様書照逐字標籤讀
    let spec = rd(FormatId::Spec, "[00:01:00][00:02:00][00:03:00]\n");
    assert_eq!(lines(&spec).len(), 1);
}

#[test]
fn repeated_line_with_word_times_and_anchor() {
    // 錨在原行上的標籤改錨到拿掉原行之後的前一行
    let text = "[00:01.00]A\n[00:02.00][00:04.00]x<00:02.50>y\n[ar:someone]\n[00:03.00]B\n";
    let out = rd(FormatId::A2, text);
    let l = lines(&out);
    assert_eq!(
        l.iter().map(|x| ms(x.start)).collect::<Vec<_>>(),
        [Some(1_000), Some(2_000), Some(3_000), Some(4_000)]
    );
    assert_eq!(words(&l[1]), [("x", None, None), ("y", Some(2_500), None)]);
    assert_eq!(words(&l[3]), [("x", None, None), ("y", None, None)]);
    assert!(l[1].seg_manual && l[3].seg_manual, "各份都照原本那一行判斷");
    assert_eq!(out.document.meta.tags[0].after_line, Some(l[0].id));
    let w = find(&out, "line.repeat_with_word_times");
    assert_eq!(w.len(), 1);
    assert_eq!(w[0].args["copies"], ArgValue::Int(2));
}

#[test]
fn header_tags_to_meta() {
    let text = "[ti:Title A]\n\
                @Title=Title B\n\
                [ar:X、Y feat. Z]\n\
                [al:]\n\
                @Album = Album B\n\
                [lr:L]\n[au:U]\n[length:03:45]\n\
                [offset:+500]\n\
                @Offset=200\n\
                [xx:unknown]\n\
                [ti:again]\n\
                [00:01.00]a\n";
    let out = rd(FormatId::A2, text);
    let m = &out.document.meta;
    assert_eq!(m.title.as_deref(), Some("Title A"), "a2 用 LRC 的鍵");
    assert_eq!(m.artists, ["X", "Y", "Z"]);
    assert_eq!(
        m.album.as_deref(),
        Some("Album B"),
        "同一族是空值才用另一族"
    );
    assert_eq!(m.length_ms.map(|x| x.get()), Some(225_000));
    assert_eq!(m.credits.len(), 2);
    assert_eq!(m.credits[0].role, CreditRole::Lyrics);
    assert_eq!(m.credits[1].label.as_deref(), Some("au"));
    let off = m.offset.as_ref().expect("有值");
    assert_eq!(
        (off.ms.get(), off.origin),
        (-500, OffsetOrigin::Lrc),
        "提早＝負的"
    );
    assert_eq!(off.raw.as_deref(), Some("+500"));
    assert_eq!(m.tags.len(), 12);
    assert_eq!(m.tags[0].after_line, None, "檔頭");
    assert_eq!(
        codes(&out),
        [
            "meta.conflicting_offset",
            "meta.unknown_tag",
            "meta.duplicate_tag"
        ]
    );
    // 仕様書用 @ 標籤；@Offset 正值是延後
    let out = rd(
        FormatId::Spec,
        "[ti:Title A]\n@Title=Title B\n@Offset=+200\n[00:01:00]a\n",
    );
    assert_eq!(out.document.meta.title.as_deref(), Some("Title B"));
    assert_eq!(
        out.document.meta.offset.as_ref().expect("有值").ms.get(),
        200
    );
}

#[test]
fn offset_errors() {
    let out = rd(FormatId::A2, "[offset:1.5]\n[offset:-99999999999]\n");
    assert_eq!(
        codes(&out),
        [
            "meta.offset_invalid",
            "meta.duplicate_tag",
            "meta.offset_out_of_range"
        ]
    );
    assert_eq!(
        out.document.meta.offset.as_ref().expect("有值").ms.get(),
        86_400_000
    );
}

#[test]
fn nonstandard_forms() {
    let out = rd(
        FormatId::A2,
        "[0:01.00]a\n[00:02,50]b\n[00:03.5000]c\n[00:04:00]d\n[01:00:05.00]e\n[00: 06.00]f\n[00:07.]g\n[-00:00.-200]h\n[00:08.00]i[00:09.00]\n[00:70.00]j\n",
    );
    assert_eq!(
        forms(&out),
        [
            "minute_digits",
            "comma",
            "fraction_digits",
            "colon_form",
            "hours",
            "spaces",
            "empty_field",
            "negative_sign",
            "bracket",
            "second_over_59"
        ]
    );
    // 仕様書：行頭型的 mm:ss 是標準；卡拉 OK 型的不是；點小數是 dot_form
    let out = rd(FormatId::Spec, "[00:01]a\n[00:02]b\n");
    assert!(forms(&out).is_empty());
    let out = rd(
        FormatId::Spec,
        "[00:01]a\n[00:02:00]b[00:03:00]\n[00:04.00]c\n",
    );
    assert_eq!(forms(&out), ["seconds_only", "dot_form"]);
    // 仕様書的秒單位、分一位數：讀不出
    let out = rd(FormatId::Spec, "[0:01]a\n");
    assert_eq!(codes(&out), ["time.malformed_tag"]);
    // 負的 → 0；超過上限 → 上限
    let out = rd(FormatId::A2, "[00:00.-200]a\n[6000000:00.00]b\n");
    assert_eq!(codes(&out), ["time.negative", "time.out_of_range"]);
    assert_eq!(ms(lines(&out)[0].start), Some(0));
    assert_eq!(ms(lines(&out)[1].start), Some(359_999_999));
}

#[test]
fn text_level_diagnostics() {
    let out = rd(FormatId::A2, "[00:01.00]a<00:01.5\n[ar:x][al:y]\n");
    assert_eq!(
        codes(&out),
        ["time.tag_like_text", "meta.multiple_tags_in_line"]
    );
    assert_eq!(
        find(&out, "time.tag_like_text")[0]
            .at
            .as_ref()
            .expect("有值")
            .src_col,
        Some(12)
    );
    assert_eq!(words(&lines(&out)[1]), [("[ar:x][al:y]", None, None)]);
}

#[test]
fn precision_and_spacing_facts() {
    let out = rd(FormatId::Simple, "[00:01]a \n[00:02]b \n");
    let o = &out.document.source.as_ref().expect("有值").options;
    assert_eq!(o.get("lrc.precision").map(String::as_str), Some("s"));
    assert_eq!(o.get("lrc.trailing_space").map(String::as_str), Some("add"));
    assert_eq!(out.document.source.as_ref().expect("有值").decimals, None);
    let out = rd(
        FormatId::A2,
        "[00:01.00]a<00:02.00> \n[00:03.00]b<00:04.000>\t\n",
    );
    let s = out.document.source.as_ref().expect("有值");
    assert_eq!(
        s.options.get("lrc.guard_space").map(String::as_str),
        Some("on")
    );
    assert_eq!(s.decimals, Some(3));
    assert!(!s.options.contains_key("lrc.precision"));
}

#[test]
fn limits_and_language_hint() {
    let opts = ReadOptions {
        limits: Limits {
            line_count: 3,
            ..Limits::default()
        },
        lang: Some("ja".into()),
        ..ReadOptions::default()
    };
    // 展開出來的每一份算一行
    let e = read(
        "[00:01.00][00:02.00][00:03.00][00:04.00]a\n".as_bytes(),
        FormatId::A2,
        &opts,
    )
    .expect_err("要失敗");
    assert_eq!(e.code, "limit.line_count");
    let out = read("[00:01.00]a\n".as_bytes(), FormatId::A2, &opts).expect("有值");
    assert_eq!(out.document.tracks[0].lang.as_deref(), Some("ja"));
}

#[test]
fn garbage_never_panics() {
    // 健壯性：各種壞輸入都回傳 IR（不 panic），結構正確
    let samples: [&[u8]; 8] = [
        b"",
        b"[",
        b"<<<<]]]]::::",
        b"[00:01.00][00:01.00]\n[00:01.00][00:01.00]\n",
        b"[\xff\xfe:00.00]\xff\n",
        b"@=x\n@a=\n[a:]\n[:b]\n",
        b"[99999999999999999999:99.999999]x<--:-->y\n",
        b"\r\r\n\n[00:01.00]\r",
    ];
    for s in samples {
        let out = read(s, FormatId::A2, &ReadOptions::default()).expect("讀得出");
        assert!(check_structure(&out.document).is_empty());
        let out = read(s, FormatId::Spec, &ReadOptions::default()).expect("讀得出");
        assert!(check_structure(&out.document).is_empty());
    }
}

/// 交給辨識的行來源（authoring-conventions §6.1）：展開的各份用原本那一行的行號、照標籤的順序。
#[test]
fn line_origins() {
    let out = rd(
        FormatId::A2,
        "[ti:x]\n[00:05.00][00:01.00]a\n[00:03.00]b\n\n",
    );
    let lines = &out.document.tracks[0].lines;
    let by_text = |t: &str| -> Vec<&Line> {
        lines
            .iter()
            .filter(|l| l.words.first().is_some_and(|w| w.text == t))
            .collect()
    };
    let a = by_text("a");
    let b = by_text("b");
    assert_eq!(a.len(), 2);
    let o = &out.origins;
    // 第一份是第一個標籤（5 秒），第二份是 1 秒
    let mut got: Vec<(u32, u32)> = a.iter().map(|l| o.order[&l.id]).collect();
    got.sort_unstable();
    assert_eq!(got, vec![(2, 0), (2, 1)]);
    assert!(a.iter().all(|l| o.expanded.contains(&l.id)));
    assert_eq!(o.order[&b[0].id], (3, 0));
    assert!(!o.expanded.contains(&b[0].id));
    // 原樣行（空行）也有行號，但不算展開
    assert_eq!(o.expanded.len(), 2);
}
