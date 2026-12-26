//! 編碼樣本（encoding-detection §10）：位元組在這裡產生，不放二進位檔；文字都是自己造的，不是歌詞。
//! 函式名稱開頭的編號對到 §10 的表；音檔內嵌的（016）在 `discovery`，寫出與重開（017～019）在各自的模組。

use encoding_rs::{
    BIG5, EUC_JP, EUC_KR, Encoding, GB18030, GBK, ISO_2022_JP, KOI8_U, SHIFT_JIS, UTF_8, UTF_16BE,
    UTF_16LE, WINDOWS_1250, WINDOWS_1251, WINDOWS_1252,
};
use karastella_core::encoding::{
    Decision, Level, Method, Options, apply_format_rule, decide, decode, leading_bom_diagnostic,
    parse_label,
};
use karastella_core::formats::FormatId;
use karastella_core::formats::sniff::detect;

const JA: &str = "明日の天気はとても良いでしょう。今日は雨でしたが、明日は晴れるそうです。";
const TW: &str = "今天的天氣非常好，我們一起到公園散步，傍晚再回家準備晚餐。";
const CN: &str = "今天的天气非常好，我们一起到公园散步，傍晚再回家准备晚餐。";
const KO: &str =
    "오늘은 날씨가 아주 좋아서 공원으로 산책을 갔습니다. 저녁에는 집에서 밥을 먹었습니다.";
const FR: &str = "Il fait très beau aujourd’hui, nous irons à la forêt après le déjeuner, près de l’étang gelé où l’été dernier un élève a été piqué.";

fn dec(bytes: &[u8]) -> Decision {
    decide(bytes, Options::default())
}

fn codes(d: &Decision) -> Vec<&str> {
    d.diagnostics.iter().map(|x| x.code.as_str()).collect()
}

/// 照編碼寫成位元組（UTF-16 用 [`utf16`]）；樣本的字一定寫得出來。
fn enc(e: &'static Encoding, text: &str) -> Vec<u8> {
    let (b, used, bad) = e.encode(text);
    assert!(!bad && used == e, "{} 寫不出樣本的字", e.name());
    b.into_owned()
}

fn utf16(text: &str, big: bool) -> Vec<u8> {
    text.encode_utf16()
        .flat_map(|u| {
            if big {
                u.to_be_bytes()
            } else {
                u.to_le_bytes()
            }
        })
        .collect()
}

/// 每 10 個字一行，行頭加時間標籤。
fn timed(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    chars
        .chunks(10)
        .enumerate()
        .map(|(i, c)| format!("[00:{:02}.00]{}\n", i % 60, c.iter().collect::<String>()))
        .collect()
}

/// §5.2 的證據門檻：照 0x80 以上的位元組數該是哪一級。
fn level_of(e: &'static Encoding, high: usize) -> Level {
    let multibyte = [SHIFT_JIS, EUC_JP, GBK, GB18030, BIG5, EUC_KR].contains(&e);
    let (enough, medium) = if multibyte { (24, 12) } else { (40, 20) };
    match high {
        n if n >= enough => Level::Likely,
        n if n >= medium => Level::Probable,
        _ => Level::Guess,
    }
}

/// 不變式（§6）：不是「確定」的偵測一定有一條說明用了哪種編碼的診斷。
fn check_invariant(d: &Decision) {
    let uncertain = d.method == Method::Fallback
        || d.method == Method::Detected && d.level != Some(Level::Certain);
    let told = codes(d)
        .iter()
        .any(|c| *c == "text.encoding_guessed" || *c == "text.encoding_uncertain");
    assert_eq!(
        uncertain,
        told,
        "{:?} {:?} {:?}",
        d.method,
        d.level,
        codes(d)
    );
}

#[test]
fn s001_empty_newlines_and_ascii_are_certain() {
    for b in [
        &b""[..],
        b"\n\n\r\n",
        b"[00:01.00]one two three\n[00:02.00]four\n",
        b"1\n00:00:01,000 --> 00:00:02,000\nhello there\n",
    ] {
        let d = dec(b);
        assert_eq!(
            (d.encoding, d.method, d.level, d.bom_len),
            (UTF_8, Method::Detected, Some(Level::Certain), 0)
        );
        assert!(d.diagnostics.is_empty());
    }
}

#[test]
fn s002_valid_utf8_is_certain_with_or_without_a_bom() {
    for text in [JA, TW, CN, KO, FR, "[00:01.00]abc é\n"] {
        let d = dec(text.as_bytes());
        assert_eq!((d.encoding, d.level), (UTF_8, Some(Level::Certain)));
        assert!(d.diagnostics.is_empty());
        let mut b = vec![0xEF, 0xBB, 0xBF];
        b.extend_from_slice(text.as_bytes());
        let d = dec(&b);
        assert_eq!(
            (d.encoding, d.method, d.level, d.bom_len),
            (UTF_8, Method::Bom, None, 3)
        );
        assert_eq!(decode(&b, &d, true).text, text);
    }
}

#[test]
fn s003_utf16_with_a_bom_and_the_utf32_mark() {
    for (big, e, mark) in [
        (false, UTF_16LE, [0xFF, 0xFE]),
        (true, UTF_16BE, [0xFE, 0xFF]),
    ] {
        let mut b = mark.to_vec();
        b.extend(utf16(&timed(JA), big));
        let d = dec(&b);
        assert_eq!((d.encoding, d.method, d.bom_len), (e, Method::Bom, 2));
        let out = decode(&b, &d, true);
        assert_eq!((out.text, out.replaced.len()), (timed(JA), 0));
    }
    // UTF-32LE 的 BOM 也照 FF FE 算（不支援 UTF-32，§4.3）
    let d = dec(&[0xFF, 0xFE, 0, 0, b'a', 0, 0, 0]);
    assert_eq!((d.encoding, d.method), (UTF_16LE, Method::Bom));
}

#[test]
fn s004_utf16_without_a_bom() {
    let ascii = "[00:01.00]one\n[00:02.00]two\n".to_string();
    let spaced = timed("今日は　晴れ　明日は　雨　あさっては　くもり");
    for text in [&ascii, &timed(JA), &timed(TW), &spaced] {
        for (big, e) in [(false, UTF_16LE), (true, UTF_16BE)] {
            let mut b = utf16(text, big);
            let d = dec(&b);
            assert_eq!(
                (d.encoding, d.method, d.level),
                (e, Method::Detected, Some(Level::Likely)),
                "{text}"
            );
            assert_eq!(codes(&d), ["text.encoding_guessed"]);
            // 奇數長度：落單的一個位元組不影響判斷
            b.push(b'x');
            assert_eq!(dec(&b).encoding, e);
        }
    }
    // 落單的代理：判斷不成立
    let mut b = utf16(&ascii, false);
    b.extend([0x00, 0xD8, b'a', 0x00]);
    assert_ne!(dec(&b).encoding, UTF_16LE);
    // 幾乎沒有 ASCII：認不出（已知限制，§3.4.1），但一定說明是猜的
    let d = dec(&utf16(JA, false));
    assert_ne!(d.encoding, UTF_16LE);
    check_invariant(&d);
    // 沒有 BOM 的 UTF-32：當成 7 位元文字（已知限制，§4.3）
    let b: Vec<u8> = ascii
        .chars()
        .flat_map(|c| u32::from(c).to_le_bytes())
        .collect();
    assert_eq!(dec(&b).encoding, UTF_8);
}

/// 舊式日中韓 × 長度 × 有沒有時間標籤：級距照證據；十二個字以上認得出是哪一種。
#[test]
fn s005_legacy_cjk_levels_follow_the_evidence() {
    for (e, text) in [
        (SHIFT_JIS, JA),
        (EUC_JP, JA),
        (BIG5, TW),
        (GBK, CN),
        (EUC_KR, KO),
    ] {
        for n in [1, 5, 6, 12, usize::MAX] {
            let part: String = text.chars().take(n).collect();
            for s in [part.clone(), timed(&part)] {
                let b = enc(e, &s);
                let d = dec(&b);
                check_invariant(&d);
                if d.method == Method::Fallback {
                    assert!(n < 12, "{} {n} 個字猜不出來", e.name());
                    continue;
                }
                if codes(&d) == ["text.encoding_uncertain"] {
                    assert_eq!(d.level, Some(Level::Guess));
                } else {
                    assert_eq!(
                        d.level,
                        Some(level_of(d.encoding, d.evidence.high_bytes)),
                        "{} {n} 個字",
                        e.name()
                    );
                }
                if n >= 12 {
                    assert_eq!(d.encoding, e, "{} {n} 個字：{s}", e.name());
                    assert_eq!(decode(&b, &d, true).text, s);
                }
            }
        }
    }
}

#[test]
fn s006_iso_2022_jp_needs_its_escape_sequences() {
    for s in ["晴れ".to_string(), timed(JA)] {
        let b = enc(ISO_2022_JP, &s);
        let d = dec(&b);
        assert_eq!((d.encoding, d.level), (ISO_2022_JP, Some(Level::Likely)));
        assert_eq!(codes(&d), ["text.encoding_guessed"]);
        assert_eq!(decode(&b, &d, true).text, s);
    }
    // 跳脫序列壞掉、終端機的色碼：7 位元文字
    for b in [&b"[00:01.00]\x1B$X abc\n"[..], b"\x1B[31mred\x1B[0m\n"] {
        let d = dec(b);
        assert_eq!((d.encoding, d.level), (UTF_8, Some(Level::Certain)));
        assert!(d.diagnostics.is_empty());
    }
}

/// 兩種以上的編碼都解得通的短句：不假裝確定，畫面一定有提示。
#[test]
fn s007_ambiguous_text_is_never_called_certain() {
    for b in [
        enc(SHIFT_JIS, "天地人山川"),
        enc(EUC_JP, "天地人山川"),
        enc(BIG5, "天地人山川"),
        enc(GBK, "天地人山川"),
        enc(EUC_JP, "あいうえお"),
        enc(SHIFT_JIS, "ｱｲｳｴｵ"),
        enc(EUC_KR, "大韓民國 서울 漢江"),
    ] {
        let d = dec(&b);
        assert_ne!(d.level, Some(Level::Certain));
        check_invariant(&d);
        // 位元組解得回來：採用的編碼至少解得通（猜不出來的退回 UTF-8，會標出壞在哪裡）
        let out = decode(&b, &d, true);
        assert!(d.method == Method::Fallback || out.replaced.is_empty());
    }
}

#[test]
fn s008_gb18030_only_when_gbk_cannot_write_it_back() {
    let b = enc(GBK, &timed(CN));
    assert_eq!(dec(&b).encoding, GBK);
    // 四位元組的字（GBK 寫不出）
    let b = enc(GB18030, &timed(&format!("{CN}𠀀{CN}")));
    let d = dec(&b);
    assert_eq!(d.encoding, GB18030);
    assert!(decode(&b, &d, true).text.contains('𠀀'));
    // 歐元符號的兩種寫法都解得出
    for euro in [&[0x80][..], &[0xA2, 0xE3]] {
        let mut b = enc(GBK, &timed(CN));
        b.extend_from_slice(euro);
        let d = dec(&b);
        assert!(
            [GBK, GB18030].contains(&d.encoding),
            "{}",
            d.encoding.name()
        );
        assert!(decode(&b, &d, true).text.ends_with('€'));
    }
}

#[test]
fn s009_single_byte_encodings_and_accents_in_utf8() {
    let ru =
        "Сегодня очень хорошая погода, мы вместе пойдём гулять в парк, а вечером вернёмся домой.";
    let cs =
        "Dnes je velmi hezké počasí, půjdeme spolu na procházku do parku a večer se vrátíme domů.";
    for (e, s) in [
        (WINDOWS_1252, FR),
        (WINDOWS_1251, ru),
        (KOI8_U, ru),
        (WINDOWS_1250, cs),
    ] {
        let b = enc(e, s);
        let d = dec(&b);
        assert_eq!(d.encoding, e, "{}", e.name());
        assert_eq!(d.level, Some(level_of(e, d.evidence.high_bytes)));
        assert_eq!(decode(&b, &d, true).text, s);
    }
    // 只有幾個彎引號：證據不夠，說明是猜的
    let d = dec(&enc(WINDOWS_1252, "It’s a “good” day\n"));
    assert_eq!(d.level, Some(Level::Guess));
    assert_eq!(codes(&d), ["text.encoding_uncertain"]);
    // 剛好像兩個拉丁補充字的合法 UTF-8：照 UTF-8
    let d = dec("café é è ü ß\n".as_bytes());
    assert_eq!((d.encoding, d.level), (UTF_8, Some(Level::Certain)));
}

#[test]
fn s010_damaged_utf8_stays_utf8_while_enough_is_valid() {
    let lenient = |b: &[u8]| {
        let d = dec(b);
        check_invariant(&d);
        (d.encoding, d.level) == (UTF_8, Some(Level::Probable))
    };
    // 檔尾截斷：只有一個合法的字也算
    let b = "[00:01.00]あい".as_bytes();
    assert!(lenient(&b[..b.len() - 1]));
    let long = timed(&JA.repeat(4));
    assert!(lenient(&long.as_bytes()[..long.trim_end().len() - 1]));
    // 混進一兩個別的編碼的字
    let mut b = long.clone().into_bytes();
    b.extend(enc(SHIFT_JIS, "晴"));
    b.extend(b"\n");
    assert!(lenient(&b));
    let d = dec(&b);
    let out = decode(&b, &d, true);
    assert!(!out.replaced.is_empty() && out.text.starts_with(&long));
    // 壞位元組的比例：5% 仍照 UTF-8，三成就不是
    let damaged = |every: usize| {
        let mut b = Vec::new();
        for (i, c) in JA.repeat(4).chars().enumerate() {
            b.extend(c.to_string().as_bytes());
            if i % every == 0 {
                b.push(0xFF);
            }
        }
        b
    };
    assert!(lenient(&damaged(7)));
    assert!(!lenient(&damaged(1)));
    // 合法的字不到 8 個、又不是檔尾截斷：不照容錯算
    let mut b = "あいう".as_bytes().to_vec();
    b.push(0xFF);
    b.extend("え".as_bytes());
    assert!(!lenient(&b));
}

#[test]
fn s011_fallback_and_suspicious_characters() {
    // 沒有規律的高位元組：不管採用哪一種，都說明是猜的或照證據給級距
    let mut x = 0x2545_F491_4F6C_DD1D_u64;
    for _ in 0..64 {
        let b: Vec<u8> = (0..64)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 32) as u8 | 0x80
            })
            .collect();
        let d = dec(&b);
        check_invariant(&d);
        let out = decode(&b, &d, true);
        let odd = out
            .text
            .chars()
            .any(|c| ('\u{80}'..='\u{9F}').contains(&c) || ('\u{E000}'..='\u{F8FF}').contains(&c));
        if d.method == Method::Fallback {
            assert_eq!((d.encoding, d.level), (UTF_8, Some(Level::Guess)));
        } else if odd {
            // 解得出私用區、控制字元：級距降成「猜的」
            assert_eq!(d.level, Some(Level::Guess), "{}", d.encoding.name());
        }
    }
}

#[test]
fn s012_byte_order_marks() {
    let marked = |mark: &[u8], rest: &[u8]| [mark, rest].concat();
    const M8: &[u8] = &[0xEF, 0xBB, 0xBF];
    const M16: &[u8] = &[0xFF, 0xFE];
    let specified = |e| Options {
        specified: Some((e, Method::Specified)),
        ..Options::default()
    };
    // 指定的和 BOM 一致：去掉；不一致：當內容
    let b = marked(M8, JA.as_bytes());
    let d = decide(&b, specified(UTF_8));
    assert_eq!((d.method, d.bom_len), (Method::Specified, 3));
    let d = decide(&b, specified(SHIFT_JIS));
    assert_eq!((d.encoding, d.bom_len), (SHIFT_JIS, 0));
    // 兩個 BOM：去掉一個，剩下的是內容，並說明
    let d = dec(&marked(M8, &marked(M8, b"[00:01.00]a\n")));
    let b2 = marked(M8, &marked(M8, b"[00:01.00]a\n"));
    let text = decode(&b2, &d, true).text;
    assert!(text.starts_with('\u{FEFF}'));
    assert_eq!(
        leading_bom_diagnostic(&text).map(|x| x.code),
        Some("text.leading_bom".into())
    );
    assert!(leading_bom_diagnostic("[00:01.00]a").is_none());
    // BOM 後面其實是別的編碼：照 BOM 讀，提示偵測到的是什麼
    let d = dec(&marked(M8, &enc(SHIFT_JIS, &timed(JA))));
    assert_eq!((d.encoding, d.method), (UTF_8, Method::Bom));
    assert_eq!(codes(&d), ["text.encoding_mismatch"]);
    assert_eq!(d.alternatives.first(), Some(&SHIFT_JIS));
    let d = dec(&marked(M16, &enc(SHIFT_JIS, &timed(JA))));
    assert_eq!((d.encoding, d.method), (UTF_16LE, Method::Bom));
    assert_eq!(codes(&d), ["text.encoding_mismatch"]);
    // 只有 BOM：沒有內容可以比，不提示
    for m in [M8, M16] {
        let d = dec(m);
        assert_eq!(d.method, Method::Bom);
        assert!(d.diagnostics.is_empty());
    }
}

#[test]
fn s013_labels() {
    assert_eq!(parse_label("utf-16"), Some(UTF_16LE));
    assert_eq!(parse_label("latin1"), Some(WINDOWS_1252));
    assert_eq!(parse_label("  Shift_JIS\t"), Some(SHIFT_JIS));
    for bad in [
        "",
        "no-such",
        "replacement",
        "iso-2022-kr",
        "x-user-defined",
    ] {
        assert_eq!(parse_label(bad), None, "{bad}");
    }
}

#[test]
fn s014_formats_that_require_utf8() {
    let cue = format!("WEBVTT\n\n00:01.000 --> 00:02.000\n{JA}\n");
    // 舊式編碼：改判成 UTF-8，提示原本偵測到的
    for (e, broken) in [(SHIFT_JIS, true), (ISO_2022_JP, false)] {
        let b = enc(e, &cue);
        let d = detect(&b, "vtt");
        assert_eq!(d.format, Some(FormatId::Vtt), "{}", e.name());
        let d = d.encoding;
        assert_eq!(
            (d.encoding, d.method, d.level),
            (UTF_8, Method::Format, None)
        );
        assert_eq!(codes(&d), ["text.encoding_mismatch"]);
        assert_eq!(d.alternatives.first(), Some(&e));
        assert_eq!(!decode(&b, &d, true).replaced.is_empty(), broken);
    }
    // UTF-16：不改判（有沒有 BOM 都照讀）
    let plain = utf16(&cue, false);
    let with_mark = [&[0xFF, 0xFE][..], &plain].concat();
    for (b, m) in [(&plain, Method::Detected), (&with_mark, Method::Bom)] {
        let d = detect(b, "vtt");
        assert_eq!(d.format, Some(FormatId::Vtt));
        assert_eq!((d.encoding.encoding, d.encoding.method), (UTF_16LE, m));
    }
    // 指定了格式：先看沒有 BOM 的 UTF-16，再照格式的規定；解出來有錯時補一條提示
    let opts = Options {
        format_requires_utf8: true,
        ..Options::default()
    };
    assert_eq!(decide(&plain, opts).encoding, UTF_16LE);
    let d = decide(&enc(SHIFT_JIS, &cue), opts);
    assert_eq!((d.encoding, d.method), (UTF_8, Method::Format));
    assert_eq!(codes(&d), ["text.encoding_mismatch"]);
    // 你指定的編碼不受格式規定影響
    let mut d = decide(
        &enc(SHIFT_JIS, &cue),
        Options {
            specified: Some((SHIFT_JIS, Method::Specified)),
            ..Options::default()
        },
    );
    apply_format_rule(&mut d, true);
    assert_eq!((d.encoding, d.method), (SHIFT_JIS, Method::Specified));
}

#[test]
fn s015_text_after_a_long_ascii_head() {
    // 大段內嵌字型的 ASS：前 64 KB 全是 ASCII
    let mut b = b"[Script Info]\nScriptType: v4.00+\n\n[Fonts]\nfontname: a.ttf\n".to_vec();
    while b.len() < 80 * 1024 {
        b.extend_from_slice(&[b'!'; 80]);
        b.push(b'\n');
    }
    b.extend(enc(
        SHIFT_JIS,
        &format!("\n[Events]\nFormat: Layer, Start, End, Style, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,{JA}\n"),
    ));
    let d = dec(&b);
    assert_eq!((d.encoding, d.level), (SHIFT_JIS, Some(Level::Likely)));
    // 取樣切在一個字的中間：不算錯
    let whole = enc(SHIFT_JIS, JA);
    let d = dec(&whole);
    for n in 0..whole.len() {
        let out = decode(&whole[..n], &d, false);
        assert!(out.replaced.is_empty() && JA.starts_with(&out.text), "{n}");
    }
}

#[test]
fn s020_the_same_bytes_always_give_the_same_decision() {
    for b in [
        enc(SHIFT_JIS, &timed(JA)),
        enc(BIG5, "天地人"),
        enc(EUC_KR, KO),
        utf16(&timed(TW), true),
        vec![0xFF; 40],
    ] {
        let (a, c) = (dec(&b), dec(&b));
        assert_eq!(
            (a.encoding, a.method, a.level, a.bom_len, a.evidence),
            (c.encoding, c.method, c.level, c.bom_len, c.evidence)
        );
        assert_eq!(
            (a.alternatives, a.diagnostics),
            (c.alternatives, c.diagnostics)
        );
        // sniffer 用同一份決定
        assert_eq!(detect(&b, "lrc").encoding.encoding, c.encoding);
    }
}
