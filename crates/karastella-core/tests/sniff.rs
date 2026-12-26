//! 格式偵測（formats/README §7；lrc-family §10、srt §9、webvtt §9、ass §10）。
//! 樣本是自造的文字，不是歌詞。

use karastella_core::encoding::Method;
use karastella_core::formats::FormatId;
use karastella_core::formats::sniff::detect;

fn fmt(text: &str, ext: &str) -> (Option<FormatId>, u32) {
    let d = detect(text.as_bytes(), ext);
    (d.format, d.score)
}

#[test]
fn lrc_family() {
    assert_eq!(
        fmt("[00:01.00]<00:01.00>今日<00:01.50>は<00:02.00>\n", ""),
        (Some(FormatId::A2), 90)
    );
    assert_eq!(
        fmt("[00:01.00]今日は\n[00:02.00]明日\n", ""),
        (Some(FormatId::Simple), 80)
    );
    assert_eq!(
        fmt("[00:01.00]今日は\n[00:02.00]明日\n", "lrc"),
        (Some(FormatId::Simple), 85)
    );
    assert_eq!(
        fmt("[00:01.000]今[00:01.200]日[00:01.500]\n", ""),
        (Some(FormatId::Dot), 85)
    );
    assert_eq!(
        fmt("[00:01:00]今[00:01:20]日[00:01:50]\n", ""),
        (Some(FormatId::Spec), 85)
    );
    assert_eq!(
        fmt("@Title=example\n[00:01:00]今[00:01:20]日\n", ""),
        (Some(FormatId::Spec), 90)
    );
    // 只寫到秒、有 @ 標籤的行頭型 → 仕様書（規則 6）
    assert_eq!(
        fmt("@Title=example\n[00:01]今日\n[00:02]明日\n", ""),
        (Some(FormatId::Spec), 85)
    );
    // 只寫到秒、沒有 @ 標籤 → Simple LRC
    assert_eq!(
        fmt("[00:01]今日\n[00:02]明日\n", ""),
        (Some(FormatId::Simple), 80)
    );
    // .kra 給仕様書加分
    assert_eq!(
        fmt("[00:01:00]今[00:01:20]日\n", "kra"),
        (Some(FormatId::Spec), 90)
    );
}

#[test]
fn others_get_0_3_when_a_rule_decides() {
    let d = detect("[00:01.00]<00:01.00>今<00:01.50>日\n".as_bytes(), "");
    assert_eq!(d.candidates[0], (FormatId::A2, 90));
    assert!(
        d.candidates[1..].iter().all(|(_, s)| *s == 30),
        "{:?}",
        d.candidates
    );
    // 同分照宣告的順序（README §7.3：vtt、ass、srt、a2、dot、spec、simple）
    assert_eq!(
        d.candidates[1..]
            .iter()
            .map(|(f, _)| *f)
            .collect::<Vec<_>>(),
        vec![FormatId::Dot, FormatId::Spec]
    );
    // 副檔名加分後不超過內建的上限 0.9（README §7.2；lrc-family §10：kra → a2 +0.05）
    let k = detect("[00:01.00]<00:01.00>今<00:01.50>日\n".as_bytes(), "kra");
    assert_eq!(k.candidates[0], (FormatId::A2, 90));
}

#[test]
fn subtitles() {
    let srt =
        "1\n00:00:01,000 --> 00:00:02,000\nhello\n\n2\n00:00:03,000 --> 00:00:04,000\nworld\n";
    assert_eq!(fmt(srt, ""), (Some(FormatId::Srt), 90));
    assert_eq!(fmt(srt, "srt"), (Some(FormatId::Srt), 90), "內建的上限 0.9");
    let no_index = "00:00:01,000 --> 00:00:02,000\na\n\n00:00:03,000 --> 00:00:04,000\nb\n";
    assert_eq!(fmt(no_index, ""), (Some(FormatId::Srt), 80));
    let vtt = "WEBVTT\n\n00:01.000 --> 00:02.000\n<00:01.500>x\n";
    assert_eq!(
        fmt(vtt, ""),
        (Some(FormatId::Vtt), 90),
        "沒有小時的時間行也讓 LRC 系列拿 0 分"
    );
    assert_eq!(
        fmt("\nwebvtt extra\n\n00:01.000 --> 00:02.000\nx\n", ""),
        (Some(FormatId::Vtt), 70)
    );
    let ass = "[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    assert_eq!(fmt(ass, ""), (Some(FormatId::Ass), 90));
    let dialogues = "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\nDialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,b\n";
    assert_eq!(fmt(dialogues, ""), (Some(FormatId::Ass), 60));
}

/// 公開的負例：角括號裡只有數字（duration 型的特徵）、沒有 A2 的時間標籤。
#[test]
fn duration_type_is_not_a2_or_simple() {
    let text = "[00:01.00]<100>今<200>日\n[00:02.00]<150>明<150>日\n";
    let d = detect(text.as_bytes(), "lrc");
    assert_eq!(d.format, None);
    let codes: Vec<&str> = d.diagnostics.iter().map(|x| x.code.as_str()).collect();
    assert_eq!(codes, vec!["format.unknown", "format.plugin_required"]);
}

#[test]
fn untimed_text_depends_on_extension() {
    assert_eq!(fmt("今日は\n明日は\n", "txt"), (Some(FormatId::Simple), 50));
    assert_eq!(fmt("今日は\n明日は\n", "md").0, None);
    assert_eq!(fmt("", "lrc").0, None, "空檔認不出");
}

#[test]
fn utf16_vtt_without_bom_stays_utf16() {
    let b: Vec<u8> = "WEBVTT\n\n00:01.000 --> 00:02.000\nhello there\n"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let d = detect(&b, "vtt");
    assert_eq!(d.format, Some(FormatId::Vtt));
    assert_eq!(
        d.encoding.encoding,
        encoding_rs::UTF_16LE,
        "不改判（encoding-detection §3.5）"
    );
}

#[test]
fn shift_jis_vtt_is_read_as_utf8_with_mismatch() {
    let (b, _, _) = encoding_rs::SHIFT_JIS.encode(
        "WEBVTT\n\n00:01.000 --> 00:02.000\n明日の天気はとても良いでしょう。今日は雨でした。\n",
    );
    let d = detect(&b, "vtt");
    assert_eq!(d.format, Some(FormatId::Vtt));
    assert_eq!(
        (d.encoding.encoding, d.encoding.method),
        (encoding_rs::UTF_8, Method::Format)
    );
    let codes: Vec<&str> = d
        .encoding
        .diagnostics
        .iter()
        .map(|x| x.code.as_str())
        .collect();
    assert_eq!(codes, vec!["text.encoding_mismatch"]);
}
