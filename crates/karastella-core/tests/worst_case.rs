//! 刻意難讀的檔（robustness-and-safety §4；formats/README §5.3）：所需時間隨長度成正比、照抄出來的文字有總量上限。
//!
//! 樣本的大小選成「隨長度平方增加的寫法要好幾分鐘、成正比的寫法不到一秒」，忙碌的機器也分得出來；讀檔的時間上限在這裡關掉。

#[allow(dead_code)]
mod common;

use std::time::{Duration, Instant};

use karastella_core::formats::{FormatId, read_as};
use karastella_core::recognize;

/// 切成不超過單行上限（64 KB）的行。
fn lines(unit: &str, bytes: usize) -> String {
    let per = 60_000 / unit.len();
    let mut out = String::with_capacity(bytes + bytes / 50_000);
    while out.len() < bytes {
        out += &unit.repeat(per);
        out.push('\n');
    }
    out
}

/// 讀、辨識；回傳錯誤代碼（讀得出時 None）。
fn read(format: FormatId, text: &str) -> Option<String> {
    let mut r = match read_as(format, text.as_bytes(), &common::read_opts()).expect("內建格式")
    {
        Ok(r) => r,
        Err(e) => return Some(e.code),
    };
    let opts = recognize::Options {
        split: true,
        layers: true,
        ..recognize::Options::default()
    };
    let _ = recognize::run(&mut r.document, &r.origins, &opts);
    None
}

#[test]
fn hard_to_read_files_take_time_in_proportion_to_their_size() {
    const VTT: &str = "WEBVTT\n\n00:01.000 --> 00:02.000\n";
    const SRT: &str = "1\n00:00:01,000 --> 00:00:02,000\n";
    const ASS: &str = "[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    let event = "Dialogue: 0,0:00:01.00,0:00:02.00,D,,0,0,0,,";
    let cue = |k: usize, body: &str| {
        format!(
            "{k}\n00:00:0{k},000 --> 00:00:0{k},900\n{}\n",
            body.repeat(20_000 / body.len())
        )
    };
    let samples: Vec<(&str, FormatId, String)> = vec![
        (
            "標籤一層包一層",
            FormatId::Vtt,
            format!("{VTT}{}{}", lines("<c>", 600_000), lines("あ", 300_000)),
        ),
        (
            "沒有結尾的標籤",
            FormatId::Vtt,
            format!("{VTT}{}", lines("<", 1_500_000)),
        ),
        (
            "一段字幕裡很多讀音",
            FormatId::Vtt,
            format!("{VTT}{}", lines("<ruby>漢<rt>か</rt></ruby>", 1_500_000)),
        ),
        (
            "一段字幕裡很多時間",
            FormatId::Vtt,
            format!("{VTT}{}", lines("<00:01.500>あ", 1_500_000)),
        ),
        (
            "沒有結尾的標籤",
            FormatId::Srt,
            format!("{SRT}{}", lines("<", 3_000_000)),
        ),
        (
            "沒有結尾的大括號",
            FormatId::Srt,
            format!("{SRT}{}", lines("{\\", 3_000_000)),
        ),
        ("沒有結尾的大括號", FormatId::Ass, {
            let line = format!("{event}{}\n", "{".repeat(60_000));
            format!("{ASS}{}", line.repeat(40))
        }),
        (
            "同一行套上很多處讀音",
            FormatId::Spec,
            format!(
                "{}@Ruby1=漢,か\n",
                format!("[00:01:00]{}\n", "漢".repeat(20_000)).repeat(6)
            ),
        ),
        (
            "每一則字幕塞幾千行",
            FormatId::Srt,
            (1..=3).map(|k| cue(k, "：\nあ\n")).collect(),
        ),
        (
            "每一則字幕塞幾千行",
            FormatId::Srt,
            (1..=3).map(|k| cue(k, "花\nは\nな\n")).collect(),
        ),
    ];
    for (name, format, text) in &samples {
        let at = Instant::now();
        let got = read(*format, text);
        let took = at.elapsed();
        assert_eq!(got, None, "{format}：{name}");
        assert!(
            took < Duration::from_secs(60),
            "{format}：{name} 用了 {took:?}"
        );
    }
}

#[test]
fn copied_text_has_a_total_limit() {
    let many_times = format!("{}{}\n", "[00:01.00]".repeat(3_000), "あ".repeat(10_000));
    let long_reading = format!(
        "[00:01:00]{}\n@Ruby1=漢,{}\n",
        "漢".repeat(20_000),
        "か".repeat(15_000)
    );
    let long_voice = format!(
        "WEBVTT\n\n00:01.000 --> 00:59.000\nあ<v {}>\n{}",
        "名".repeat(10_000),
        lines("<00:02.000>い", 200_000)
    );
    for (name, format, text) in [
        ("一行很多個時間", FormatId::Simple, many_times),
        ("很長的讀音套到很多處", FormatId::Spec, long_reading),
        ("很長的演唱者寫在很多個單位", FormatId::Vtt, long_voice),
    ] {
        assert!(text.len() < 400_000, "樣本本身很小");
        assert_eq!(
            read(format, &text).as_deref(),
            Some("limit.file_size"),
            "{format}：{name}"
        );
    }
    // 平常的量不受影響：副歌一行寫八個時間、讀音套到每一句
    let song = format!(
        "{}@Ruby1=漢,かん\n",
        "[00:01:00][00:31:00][01:01:00][01:31:00][02:01:00][02:31:00][03:01:00][03:31:00]漢字と仮名\n".repeat(20)
    );
    assert_eq!(read(FormatId::Spec, &song), None);
}

/// 幾乎都是標點的長行：可讀的字很少，對齊的計算量看起來不大，表卻是兩行字數相乘那麼大（兩萬字乘兩萬字要幾十 GB）。
#[test]
fn long_lines_of_punctuation_do_not_use_up_the_memory() {
    let long = |head: &str| format!("{head}{}\n", "、".repeat(20_000));
    let pair = format!("{}{}", long("花が"), long("はなが"));
    let mut srt = String::new();
    let mut vtt = "WEBVTT\n\n".to_string();
    for k in 1..=4 {
        srt += &format!("{k}\n00:00:0{k},000 --> 00:00:0{k},900\n{pair}\n");
        vtt += &format!("00:0{k}.000 --> 00:0{k}.900\n{pair}\n");
    }
    assert!(srt.len() < 1 << 20);
    assert_eq!(read(FormatId::Srt, &srt), None);
    assert_eq!(read(FormatId::Vtt, &vtt), None);
}
