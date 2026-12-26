//! 決定編碼與解碼（`docs/spec/encoding-detection.md` §3～§6）。
//!
//! 開檔時對**整份**位元組決定一次（§3.6），sniffer、reader、CLI 共用同一份 [`Decision`]。
//! 偵測不帶任何語言或地區提示（§4.6）。
//! 記住的編碼由呼叫端查好（`edit::open`），當作指定的編碼交進來；音檔內嵌的歌詞在取出時就照容器的宣告處理
//! （`discovery::id3`：標成 Latin-1 的保留原始位元組交給這裡偵測，其他的解成 UTF-8）。
//! 讀檔的計時從 reader 開始算，偵測這一段沒有自己的檢查點（§9.2）。

use encoding_rs::{
    BIG5, DecoderResult, EUC_JP, EUC_KR, Encoding, GB18030, GBK, ISO_2022_JP, SHIFT_JIS, UTF_8,
    UTF_16BE, UTF_16LE,
};

use crate::diag::{Diagnostic, Location, Severity};

/// 決定的方式（§3.1）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Specified,
    Remembered,
    Bom,
    Container,
    Format,
    Detected,
    Fallback,
}

/// 信心級距（§5.2）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Guess,
    Probable,
    Likely,
    Certain,
}

impl Level {
    /// 存進 SourceInfo.encoding_confidence 的值。
    pub fn value(self) -> f64 {
        match self {
            Level::Certain => 1.0,
            Level::Likely => 0.8,
            Level::Probable => 0.5,
            Level::Guess => 0.2,
        }
    }

    /// 診斷 args 用的名稱。
    pub fn name(self) -> &'static str {
        match self {
            Level::Certain => "certain",
            Level::Likely => "likely",
            Level::Probable => "probable",
            Level::Guess => "guess",
        }
    }
}

/// 偵測的依據數字（§3.1，給 CLI `detect` 與記錄）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Evidence {
    pub high_bytes: usize,
    pub utf8_valid_multibyte: usize,
    pub utf8_errors: usize,
    pub zero_even: usize,
    pub zero_odd: usize,
}

/// 編碼決定（§3.1）。
#[derive(Clone, Debug)]
pub struct Decision {
    pub encoding: &'static Encoding,
    pub method: Method,
    /// 只有 Detected、Fallback 有。
    pub level: Option<Level>,
    /// 去掉的 BOM 位元組數（0、2、3）。
    pub bom_len: usize,
    /// 有跑自動偵測時的結果（被蓋過時也留著）。
    pub detected: Option<(&'static Encoding, Level)>,
    /// 其他候選，最多 3 個。
    pub alternatives: Vec<&'static Encoding>,
    pub evidence: Evidence,
    /// §6 的編碼診斷（`text.decode_replaced` 在解碼時另給）。
    pub diagnostics: Vec<Diagnostic>,
}

impl Decision {
    /// SourceInfo.encoding：正式名稱轉小寫（§14 第 1 點）。
    pub fn label(&self) -> String {
        label(self.encoding)
    }

    /// SourceInfo.bom：真的去掉了 BOM 時 true（§14 第 3 點）。
    pub fn bom(&self) -> bool {
        self.bom_len > 0
    }
}

/// 讀檔、寫檔選項收的編碼型別（標籤在邊界解析成它）。
pub use encoding_rs::Encoding as EncodingRef;

/// WHATWG 標籤在邊界解析（§7.7）：不分大小寫、去掉頭尾空白；解析不了、replacement、
/// x-user-defined 都是 None。
pub fn parse_label(v: &str) -> Option<&'static Encoding> {
    Encoding::for_label_no_replacement(v.trim().as_bytes())
        .filter(|e| *e != encoding_rs::X_USER_DEFINED)
}

/// 編碼的 WHATWG 標籤（小寫）。
pub fn label(e: &'static Encoding) -> String {
    e.name().to_ascii_lowercase()
}

/// 讀檔選項裡和編碼有關的（§3.2）。
#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    /// 你指定的或記住的編碼（標籤已在邊界解析，§7.7）。
    pub specified: Option<(&'static Encoding, Method)>,
    /// 你指定了格式、而那個格式規定 UTF-8（目前只有 WebVTT，§3.5）。
    pub format_requires_utf8: bool,
}

/// 第 1～5 步（§3.3）。第 6 步（sniffer 決定格式之後）見 [`apply_format_rule`]。
pub fn decide(bytes: &[u8], opts: Options) -> Decision {
    // 1. 指定編碼
    if let Some((enc, method)) = opts.specified {
        let bom_len = match Encoding::for_bom(bytes) {
            Some((b, len)) if b == enc => len,
            _ => 0,
        };
        let mut d = plain(enc, method, bom_len);
        supplement(bytes, &mut d);
        return d;
    }
    // 2. BOM（`FF FE 00 00` 也照 FF FE 算：UTF-32 不支援，§4.3）
    if let Some((enc, len)) = Encoding::for_bom(bytes) {
        let mut d = plain(enc, Method::Bom, len);
        supplement(bytes, &mut d);
        return d;
    }
    // 4. 指定了規定 UTF-8 的格式：先看沒有 BOM 的 UTF-16
    if opts.format_requires_utf8 {
        let ev = evidence(bytes);
        if let Some(enc) = utf16_without_bom(bytes, &ev) {
            return detected_decision(enc, Level::Likely, "utf16_pattern", ev, Vec::new());
        }
        let mut d = plain(UTF_8, Method::Format, 0);
        d.evidence = ev;
        supplement(bytes, &mut d);
        return d;
    }
    // 5. 自動偵測
    detect(bytes)
}

fn plain(enc: &'static Encoding, method: Method, bom_len: usize) -> Decision {
    Decision {
        encoding: enc,
        method,
        level: None,
        bom_len,
        detected: None,
        alternatives: Vec::new(),
        evidence: Evidence::default(),
        diagnostics: Vec::new(),
    }
}

/// 補跑偵測（§3.3 最後一點）：只為了提示，不改採用的編碼。
fn supplement(bytes: &[u8], d: &mut Decision) {
    let rest = &bytes[d.bom_len..];
    let decoded = d
        .encoding
        .decode_without_bom_handling_and_without_replacement(rest);
    let utf16_bom_without_newline = d.method == Method::Bom
        && (d.encoding == UTF_16LE || d.encoding == UTF_16BE)
        && rest.len() >= 64
        && decoded.as_ref().is_some_and(|t| !t.contains(['\n', '\r']));
    if decoded.is_some() && !utf16_bom_without_newline {
        return;
    }
    let other = detect(rest);
    if other.encoding != d.encoding {
        let level = other.level.unwrap_or(Level::Guess);
        d.detected = Some((other.encoding, level));
        d.alternatives = std::iter::once(other.encoding)
            .chain(other.alternatives)
            .filter(|e| *e != d.encoding)
            .take(3)
            .collect();
        d.diagnostics
            .push(mismatch(d.encoding, other.encoding, level));
    }
}

fn at_line1() -> Location {
    Location {
        src_line: Some(1),
        ..Location::default()
    }
}

fn mismatch(adopted: &'static Encoding, detected: &'static Encoding, level: Level) -> Diagnostic {
    Diagnostic::new(
        Severity::Warning,
        "text.encoding_mismatch",
        format!(
            "adopted {} but detection suggests {}",
            adopted.name(),
            detected.name()
        ),
    )
    .arg("encoding", label(adopted))
    .arg("detected", label(detected))
    .arg("level", level.name())
    .at(at_line1())
}

/// 第 6 步（§3.5）：sniffer 認出的格式規定 UTF-8 時改判。
pub fn apply_format_rule(d: &mut Decision, format_requires_utf8: bool) {
    if !format_requires_utf8 || !matches!(d.method, Method::Detected | Method::Fallback) {
        return;
    }
    if d.encoding == UTF_16LE || d.encoding == UTF_16BE {
        return; // 沒有 BOM 的 UTF-16 不改判，照讀並由 reader 給格式的「不是 UTF-8」診斷
    }
    let level = d.level.unwrap_or(Level::Guess);
    let before = d.encoding;
    d.diagnostics
        .retain(|x| x.code != "text.encoding_guessed" && x.code != "text.encoding_uncertain");
    d.detected = Some((before, level));
    d.encoding = UTF_8;
    d.method = Method::Format;
    d.level = None;
    if before != UTF_8 {
        d.alternatives = std::iter::once(before)
            .chain(d.alternatives.iter().copied())
            .filter(|e| *e != UTF_8)
            .take(3)
            .collect();
        d.diagnostics.push(mismatch(UTF_8, before, level));
    }
}

// ---- 自動偵測（§3.4） ----

fn evidence(bytes: &[u8]) -> Evidence {
    let mut ev = Evidence::default();
    for (i, b) in bytes.iter().enumerate() {
        if *b >= 0x80 {
            ev.high_bytes += 1;
        }
        if *b == 0 {
            if i % 2 == 0 {
                ev.zero_even += 1;
            } else {
                ev.zero_odd += 1;
            }
        }
    }
    ev
}

/// §3.4.1：沒有 BOM 的 UTF-16。
fn utf16_without_bom(bytes: &[u8], ev: &Evidence) -> Option<&'static Encoding> {
    let units = bytes.len() / 2;
    if units < 2 {
        return None;
    }
    let (enc, many, few) = if ev.zero_odd >= ev.zero_even {
        (UTF_16LE, ev.zero_odd, ev.zero_even)
    } else {
        (UTF_16BE, ev.zero_even, ev.zero_odd)
    };
    // 初值：佔碼元數的 20% 以上、而且是另一邊的 4 倍以上（§10 的樣本校正）
    if many * 5 < units || many < few.saturating_mul(4) {
        return None;
    }
    let even_len = units * 2;
    enc.decode_without_bom_handling_and_without_replacement(&bytes[..even_len])
        .map(|_| enc)
}

/// UTF-8 的統計（§3.4.2）：合法多位元組序列數、它們的位元組數、錯誤處數、是不是只有檔尾截斷。
struct Utf8Stats {
    valid: usize,
    valid_bytes: usize,
    errors: usize,
    only_truncated_tail: bool,
}

fn utf8_stats(bytes: &[u8]) -> Utf8Stats {
    let mut s = Utf8Stats {
        valid: 0,
        valid_bytes: 0,
        errors: 0,
        only_truncated_tail: false,
    };
    let mut rest = bytes;
    let count = |chunk: &str, s: &mut Utf8Stats| {
        for c in chunk.chars().filter(|c| c.len_utf8() > 1) {
            s.valid += 1;
            s.valid_bytes += c.len_utf8();
        }
    };
    loop {
        match std::str::from_utf8(rest) {
            Ok(t) => {
                count(t, &mut s);
                break;
            }
            Err(e) => {
                let (good, bad) = rest.split_at(e.valid_up_to());
                count(std::str::from_utf8(good).unwrap_or(""), &mut s);
                s.errors += 1;
                match e.error_len() {
                    None => {
                        s.only_truncated_tail = s.errors == 1;
                        break;
                    }
                    Some(n) => rest = &bad[n..],
                }
            }
        }
    }
    s
}

fn detected_decision(
    enc: &'static Encoding,
    level: Level,
    basis_or_reason: &str,
    ev: Evidence,
    alternatives: Vec<&'static Encoding>,
) -> Decision {
    let method = if basis_or_reason == "fallback" {
        Method::Fallback
    } else {
        Method::Detected
    };
    let mut d = plain(enc, method, 0);
    d.level = Some(level);
    d.detected = Some((enc, level));
    d.evidence = ev;
    d.alternatives = alternatives;
    match level {
        Level::Certain => {}
        Level::Likely | Level::Probable => d.diagnostics.push(
            Diagnostic::new(
                Severity::Info,
                "text.encoding_guessed",
                format!("encoding guessed as {}", enc.name()),
            )
            .arg("encoding", label(enc))
            .arg("basis", basis_or_reason)
            .arg("level", level.name())
            .at(at_line1()),
        ),
        Level::Guess => {
            let mut x = Diagnostic::new(
                Severity::Warning,
                "text.encoding_uncertain",
                format!("encoding is a guess: {}", enc.name()),
            )
            .arg("encoding", label(enc))
            .arg("reason", basis_or_reason)
            .at(at_line1());
            if !d.alternatives.is_empty() {
                let list: Vec<String> = d.alternatives.iter().map(|e| label(e)).collect();
                x = x.arg("alternatives", list.join(","));
            }
            d.diagnostics.push(x);
        }
    }
    d
}

/// §3.4 的 (a)～(i)。
pub fn detect(bytes: &[u8]) -> Decision {
    let mut ev = evidence(bytes);
    if bytes.is_empty() {
        return detected_decision(UTF_8, Level::Certain, "", ev, Vec::new()); // (a)
    }
    if let Some(enc) = utf16_without_bom(bytes, &ev) {
        return detected_decision(enc, Level::Likely, "utf16_pattern", ev, Vec::new()); // (b)
    }
    let has_esc = bytes.contains(&0x1B);
    if ev.high_bytes == 0 {
        if has_esc {
            let det = feed(bytes);
            let g = det.guess(None, chardetng::Utf8Detection::Deny);
            if g == ISO_2022_JP
                && let Some(text) = clean(g, bytes)
            {
                let level = if has_suspicious(&text) {
                    Level::Guess
                } else {
                    Level::Likely
                };
                let basis = if level == Level::Guess {
                    "suspicious_chars"
                } else {
                    "escape_sequence"
                };
                return detected_decision(g, level, basis, ev, Vec::new()); // (d)
            }
        }
        return detected_decision(UTF_8, Level::Certain, "", ev, Vec::new()); // (c)(e)
    }
    let st = utf8_stats(bytes);
    ev.utf8_valid_multibyte = st.valid;
    ev.utf8_errors = st.errors;
    if st.errors == 0 {
        return detected_decision(UTF_8, Level::Certain, "", ev, Vec::new()); // (f)
    }
    if (st.valid >= 8 && st.valid_bytes * 10 >= ev.high_bytes * 9)
        || (st.only_truncated_tail && st.valid >= 1)
    {
        return detected_decision(UTF_8, Level::Probable, "utf8_lenient", ev, Vec::new()); // (g)
    }
    // (h) chardetng 的猜測，一律再驗證（§3.4.3、§3.4.4）
    let det = feed(bytes);
    let mut g = det.guess(None, chardetng::Utf8Detection::Deny);
    let alternatives = region_guesses(&det, bytes, g);
    let Some(text) = clean(g, bytes) else {
        return detected_decision(UTF_8, Level::Guess, "fallback", ev, alternatives); // (i)
    };
    if g == GBK && !encodable(GBK, &text) {
        g = GB18030; // §4.4
    }
    let (level, reason) = if has_suspicious(&text) {
        (Level::Guess, "suspicious_chars")
    } else {
        let multibyte = [SHIFT_JIS, EUC_JP, GBK, GB18030, BIG5, EUC_KR].contains(&g);
        let (enough, medium) = if multibyte { (24, 12) } else { (40, 20) };
        match ev.high_bytes {
            n if n >= enough => (Level::Likely, "statistics"),
            n if n >= medium => (Level::Probable, "statistics"),
            _ => (Level::Guess, "low_evidence"),
        }
    };
    detected_decision(g, level, reason, ev, alternatives)
}

fn feed(bytes: &[u8]) -> chardetng::EncodingDetector {
    let mut det = chardetng::EncodingDetector::new(chardetng::Iso2022JpDetection::Allow);
    let mut chunks = bytes.chunks(64 * 1024).peekable();
    while let Some(c) = chunks.next() {
        det.feed(c, chunks.peek().is_none());
    }
    det
}

/// 地區猜測（§3.4.3、§3.8）：只排候選，不影響採用的編碼。
fn region_guesses(
    det: &chardetng::EncodingDetector,
    bytes: &[u8],
    adopted: &'static Encoding,
) -> Vec<&'static Encoding> {
    let mut out: Vec<&'static Encoding> = Vec::new();
    for tld in [&b"jp"[..], b"tw", b"cn", b"kr"] {
        let e = det.guess(Some(tld), chardetng::Utf8Detection::Deny);
        if e != adopted && !out.contains(&e) && clean(e, bytes).is_some() {
            out.push(e);
        }
        if out.len() == 3 {
            break;
        }
    }
    out
}

fn clean(enc: &'static Encoding, bytes: &[u8]) -> Option<String> {
    enc.decode_without_bom_handling_and_without_replacement(bytes)
        .map(|c| c.into_owned())
}

/// 可疑的字：C1 控制字元、私用區（§3.4.4）。
fn has_suspicious(text: &str) -> bool {
    text.chars().any(|c| {
        let u = c as u32;
        (0x80..=0x9F).contains(&u) || (0xE000..=0xF8FF).contains(&u) || u >= 0xF0000
    })
}

fn encodable(enc: &'static Encoding, text: &str) -> bool {
    let mut encoder = enc.new_encoder();
    let mut out = vec![0u8; text.len() * 4 + 16];
    let (res, _, _) = encoder.encode_from_utf8_without_replacement(text, &mut out, true);
    matches!(res, encoding_rs::EncoderResult::InputEmpty)
}

// ---- 解碼（§3.9） ----

/// 解出的文字，與解碼器換成 U+FFFD 的位置（純量值索引，從 0 起算）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoded {
    pub text: String,
    pub replaced: Vec<usize>,
}

/// 照決定的編碼解（不看 BOM 的介面；要去掉的 BOM 已記在 `bom_len`）。
/// `last`＝false 時（sniffer 的取樣），截斷處的半個字不算錯。
pub fn decode(bytes: &[u8], d: &Decision, last: bool) -> Decoded {
    let input = bytes.get(d.bom_len..).unwrap_or(&[]);
    let mut decoder = d.encoding.new_decoder_without_bom_handling();
    let mut text = String::new();
    let mut replaced = Vec::new();
    let mut chars = 0usize;
    let mut pos = 0usize;
    loop {
        let need = decoder
            .max_utf8_buffer_length_without_replacement(input.len() - pos)
            .unwrap_or(input.len() - pos + 16);
        text.reserve(need.max(16));
        let before = text.len();
        let (res, read) =
            decoder.decode_to_string_without_replacement(&input[pos..], &mut text, last);
        pos += read;
        chars += text[before..].chars().count();
        match res {
            DecoderResult::InputEmpty => break,
            DecoderResult::OutputFull => {}
            DecoderResult::Malformed(_, _) => {
                replaced.push(chars);
                text.push('\u{FFFD}');
                chars += 1;
            }
        }
    }
    Decoded { text, replaced }
}

/// 去掉 BOM 之後文字開頭還有 U+FEFF 時的診斷（§3.6、§6）。
pub fn leading_bom_diagnostic(text: &str) -> Option<Diagnostic> {
    text.starts_with('\u{FEFF}').then(|| {
        Diagnostic::new(
            Severity::Info,
            "text.leading_bom",
            "text starts with U+FEFF after the BOM",
        )
        .at(Location {
            src_line: Some(1),
            src_col: Some(1),
            ..Location::default()
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dec(bytes: &[u8]) -> Decision {
        decide(bytes, Options::default())
    }

    #[test]
    fn empty_ascii_and_utf8_are_certain() {
        for b in [&b""[..], b"[00:01.00]abc\n", "[00:01.00]漢字\n".as_bytes()] {
            let d = dec(b);
            assert_eq!(d.encoding, UTF_8);
            assert_eq!(d.level, Some(Level::Certain));
            assert!(d.diagnostics.is_empty());
        }
    }

    #[test]
    fn bom_wins_and_is_stripped() {
        let mut b = vec![0xEF, 0xBB, 0xBF];
        b.extend_from_slice("あ".as_bytes());
        let d = dec(&b);
        assert_eq!((d.encoding, d.method, d.bom_len), (UTF_8, Method::Bom, 3));
        assert_eq!(decode(&b, &d, true).text, "あ");
    }

    #[test]
    fn utf16le_without_bom() {
        let b: Vec<u8> = "[00:01.00]text\n[00:02.00]more\n"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let d = dec(&b);
        assert_eq!((d.encoding, d.level), (UTF_16LE, Some(Level::Likely)));
        assert_eq!(d.diagnostics[0].code, "text.encoding_guessed");
    }

    #[test]
    fn shift_jis_is_detected() {
        let (b, _, _) = SHIFT_JIS.encode(
            "[00:01.00]明日の天気はとても良いでしょう。今日は雨でしたが、明日は晴れるそうです。\n",
        );
        let d = dec(&b);
        assert_eq!(d.encoding, SHIFT_JIS);
        assert!(
            matches!(d.level, Some(Level::Likely | Level::Probable)),
            "{:?}",
            d.level
        );
    }

    #[test]
    fn utf8_with_one_bad_byte_is_lenient() {
        let mut b = "[00:01.00]日本語の歌詞の行です。もう少し長く書きます。\n"
            .as_bytes()
            .to_vec();
        b.push(0xFF);
        let d = dec(&b);
        assert_eq!((d.encoding, d.level), (UTF_8, Some(Level::Probable)));
        let out = decode(&b, &d, true);
        assert_eq!(out.replaced.len(), 1);
        assert!(out.text.ends_with('\u{FFFD}'));
    }

    #[test]
    fn format_rule_changes_shift_jis_vtt_to_utf8_with_mismatch() {
        let (b, _, _) = SHIFT_JIS.encode(
            "WEBVTT\n\n00:01.000 --> 00:02.000\n明日の天気はとても良いでしょう。今日は雨でした。\n",
        );
        let mut d = dec(&b);
        assert_eq!(d.encoding, SHIFT_JIS);
        apply_format_rule(&mut d, true);
        assert_eq!((d.encoding, d.method), (UTF_8, Method::Format));
        let codes: Vec<&str> = d.diagnostics.iter().map(|x| x.code.as_str()).collect();
        assert_eq!(codes, vec!["text.encoding_mismatch"]);
    }

    #[test]
    fn specified_encoding_keeps_mismatched_bom_as_content() {
        let mut b = vec![0xEF, 0xBB, 0xBF];
        b.extend_from_slice(b"abc");
        let d = decide(
            &b,
            Options {
                specified: Some((encoding_rs::WINDOWS_1252, Method::Specified)),
                ..Options::default()
            },
        );
        assert_eq!(d.bom_len, 0);
        assert!(decode(&b, &d, true).text.starts_with('\u{EF}'));
    }

    #[test]
    fn streaming_sample_does_not_count_truncated_char() {
        let b = "あい".as_bytes();
        let d = dec(b);
        let out = decode(&b[..4], &d, false);
        assert!(out.replaced.is_empty());
        assert_eq!(out.text, "あ");
    }
}
