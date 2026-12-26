//! LRC 系列的詞法（`docs/spec/formats/lrc-family.md` §3、§4.1～§4.3）。
//! sniffer 與 reader 共用；這裡只做「切成記號、讀值」，不建 IR。

use crate::lines::{is_blank, trim_ws};

/// 一行的種類（§3.1）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LrcLine<'a> {
    Blank,
    Comment,
    /// `@名稱=值`
    AtTag {
        name: &'a str,
        value: &'a str,
    },
    /// `[名稱:值]`
    IdTag {
        key: &'a str,
        value: &'a str,
    },
    /// 同一行有兩個 ID 標籤：照歌詞行讀，另給 `meta.multiple_tags_in_line`。
    MultipleIdTags,
    Lyric,
}

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic()
}

/// §3.1 的分類。
pub fn classify(line: &str) -> LrcLine<'_> {
    if is_blank(line) {
        return LrcLine::Blank;
    }
    let lead = line.trim_start_matches([' ', '\t']);
    let both = trim_ws(line);
    if lead.starts_with("[#") && both.ends_with(']') {
        return LrcLine::Comment;
    }
    if let Some(rest) = lead.strip_prefix('@') {
        let name_len = rest
            .char_indices()
            .take_while(|(i, c)| {
                if *i == 0 {
                    is_name_start(*c)
                } else {
                    c.is_ascii_alphanumeric() || *c == '_'
                }
            })
            .count();
        if name_len > 0 {
            let after = rest[name_len..].trim_start_matches([' ', '\t']);
            if let Some(value) = after.strip_prefix('=') {
                return LrcLine::AtTag {
                    name: &rest[..name_len],
                    value,
                };
            }
        }
    }
    if let Some(inner) = both.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let key_len = inner
            .char_indices()
            .take_while(|(i, c)| {
                if *i == 0 {
                    is_name_start(*c)
                } else {
                    c.is_ascii_alphanumeric() || *c == '_' || *c == '-'
                }
            })
            .count();
        if key_len > 0 && inner[key_len..].starts_with(':') {
            let value = &inner[key_len + 1..];
            if has_second_id_tag(value) {
                return LrcLine::MultipleIdTags;
            }
            return LrcLine::IdTag {
                key: &inner[..key_len],
                value,
            };
        }
    }
    LrcLine::Lyric
}

/// 值裡有「`]`、可有可無的空白、`[`、名稱、`:`」的片段（§3.1.1 第 4 點）。
fn has_second_id_tag(value: &str) -> bool {
    let b = value.as_bytes();
    for (i, _) in value.match_indices(']') {
        let mut j = i + 1;
        while j < b.len() && (b[j] == b' ' || b[j] == b'\t') {
            j += 1;
        }
        if b.get(j) != Some(&b'[') {
            continue;
        }
        j += 1;
        let s = j;
        while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_' || b[j] == b'-') {
            j += 1;
        }
        if j > s && b[s].is_ascii_alphabetic() && b.get(j) == Some(&b':') {
            return true;
        }
    }
    false
}

/// 括號的種類。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bracket {
    Square,
    Angle,
}

/// 時間的寫法類別（sniffer 用；§10 的「點小數」含逗號小數）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// 有小數（點或逗號）。
    Point,
    /// 冒號寫法 `mm:ss:xx`。
    Colon,
    /// 只寫到秒 `mm:ss`。
    SecondsOnly,
}

/// 讀值時記下的寫法細節（§3.2 的「標準與非標準」用；判斷在 reader）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Form {
    /// 分那一段的位數（不含負號；有小時時是第二段）。
    pub minute_digits: usize,
    /// 秒那一段的位數。
    pub second_digits: usize,
    /// 秒那一段的值（飽和）。
    pub second_value: i64,
    /// 有小數點時，小數點後面的位數（不含負號）。
    pub fraction: Option<usize>,
    /// 用逗號當小數點。
    pub comma: bool,
    /// 括號裡有空白。
    pub spaces: bool,
    /// 有小時（三段、有小數）。
    pub hours: bool,
    /// 有空段（時、分、秒是空的，或小數點後面是空的）。
    pub empty_field: bool,
    /// 用了負號。
    pub negative_sign: bool,
}

/// 一個標籤（§3.2）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tag<'a> {
    pub bracket: Bracket,
    /// 括號裡的原文。
    pub inner: &'a str,
    /// 讀得出時：毫秒（未夾住、可能是負的）與寫法；讀不出時 None。
    pub value: Option<(i64, Shape)>,
    /// 讀得出時的寫法細節（讀不出時是預設值）。
    pub form: Form,
    /// 開括號在這一行的位元組位置。
    pub pos: usize,
}

/// 記號。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token<'a> {
    Tag(Tag<'a>),
    Text(&'a str),
}

/// 切成記號的結果。
#[derive(Clone, Debug, Default)]
pub struct Scan<'a> {
    pub tokens: Vec<Token<'a>>,
    /// 「角括號裡只有 ASCII 數字」的片段數（§10 的 P）。
    pub digit_fragments: usize,
    /// 像壞掉的標籤的文字：開括號的位元組位置（§3.2，`time.tag_like_text`）。
    pub tag_like: Vec<usize>,
}

/// 切成記號（§3.2 的外形、§4.1）。另回傳「角括號裡只有 ASCII 數字」的片段數（§10 的 P）。
pub fn tokenize(line: &str) -> (Vec<Token<'_>>, usize) {
    let s = scan(line);
    (s.tokens, s.digit_fragments)
}

/// 標籤裡可以出現的字：ASCII 數字、`:`、`.`、`,`、`-`、空白（半形空白與 Tab）。
fn tag_char(d: char) -> bool {
    d.is_ascii_digit() || ":.,- \t".contains(d)
}

/// 切成記號，並記下像壞掉的標籤的文字。
pub fn scan(line: &str) -> Scan<'_> {
    let mut out = Scan::default();
    let mut text_start = 0usize;
    let mut i = 0usize;
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    while i < chars.len() {
        let (pos, c) = chars[i];
        let closer = match c {
            '[' => Some(']'),
            '<' => Some('>'),
            _ => None,
        };
        if let Some(close) = closer {
            // 開括號之後 32 個字以內（含收尾括號）找第一個同種類的收尾括號
            let window = &chars[i + 1..chars.len().min(i + 33)];
            let found = window.iter().position(|(_, d)| *d == close);
            if let Some(k) = found {
                let inner_start = pos + c.len_utf8();
                let close_pos = chars[i + 1 + k].0;
                let inner = &line[inner_start..close_pos];
                let shape_ok =
                    inner.chars().all(tag_char) && (inner.is_empty() || inner.contains(':'));
                if c == '<' && !inner.is_empty() && inner.bytes().all(|b| b.is_ascii_digit()) {
                    out.digit_fragments += 1;
                }
                if shape_ok {
                    if text_start < pos {
                        out.tokens.push(Token::Text(&line[text_start..pos]));
                    }
                    let bracket = if c == '[' {
                        Bracket::Square
                    } else {
                        Bracket::Angle
                    };
                    let parsed = parse_time_form(inner);
                    out.tokens.push(Token::Tag(Tag {
                        bracket,
                        inner,
                        value: parsed.map(|(v, sh, _)| (v, sh)),
                        form: parsed.map(|(_, _, f)| f).unwrap_or_default(),
                        pos,
                    }));
                    i += k + 2;
                    text_start = close_pos + close.len_utf8();
                    continue;
                }
            }
            // 開括號後面緊接 ASCII 數字，到下一個收尾括號（或 32 個字）為止有冒號
            if window.first().is_some_and(|(_, d)| d.is_ascii_digit()) {
                let upto = found.unwrap_or(window.len());
                if window[..upto].iter().any(|(_, d)| *d == ':') {
                    out.tag_like.push(pos);
                }
            }
        }
        i += 1;
    }
    if text_start < line.len() {
        out.tokens.push(Token::Text(&line[text_start..]));
    }
    out
}

fn all_digits_or_empty(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_digit())
}

/// 小數部分的毫秒：照絕對值四捨五入到毫秒（§3.2）。
fn fraction_ms(digits: &str) -> i64 {
    let mut ms = 0i64;
    let mut it = digits.bytes();
    for _ in 0..3 {
        ms = ms * 10
            + it.next()
                .map_or(0, |d| i64::from(d.saturating_sub(b'0').min(9)));
    }
    if it.next().is_some_and(|d| d >= b'5') {
        ms += 1;
    }
    ms
}

/// 十進位數字串的值（飽和）。只算數字：呼叫端應該先確認全是數字（`all_digits_or_empty`），
/// 萬一不是，非數字的字元略過、不溢位（模糊測試抓到 `d - b'0'` 在 `.` 上溢位）。
fn num(s: &str) -> i64 {
    s.bytes().filter(u8::is_ascii_digit).fold(0i64, |acc, d| {
        acc.saturating_mul(10).saturating_add(i64::from(d - b'0'))
    })
}

/// 秒那一段：整數部分、小數（正負號、數字）、小數點是不是逗號。
struct SecField {
    whole: String,
    frac: Option<(i64, String)>,
    comma: bool,
}

fn split_frac(seg: &str) -> Option<SecField> {
    match seg.find(['.', ',']) {
        Some(p) => {
            let comma = seg.as_bytes()[p] == b',';
            let (whole, frac) = (&seg[..p], &seg[p + 1..]);
            let (fsign, fdigits) = match frac.strip_prefix('-') {
                Some(r) => (-1, r),
                None => (1, frac),
            };
            (all_digits_or_empty(whole) && all_digits_or_empty(fdigits)).then(|| SecField {
                whole: whole.to_string(),
                frac: Some((fsign, fdigits.to_string())),
                comma,
            })
        }
        None => all_digits_or_empty(seg).then(|| SecField {
            whole: seg.to_string(),
            frac: None,
            comma: false,
        }),
    }
}

impl SecField {
    fn note(&self, form: &mut Form) {
        form.second_digits = self.whole.len();
        form.second_value = num(&self.whole);
        form.empty_field |= self.whole.is_empty();
        if let Some((fs, d)) = &self.frac {
            form.fraction = Some(d.len());
            form.comma = self.comma;
            form.negative_sign |= *fs < 0;
            form.empty_field |= d.is_empty();
        }
    }

    fn frac_ms(&self) -> i64 {
        self.frac.as_ref().map_or(0, |(fs, d)| fs * fraction_ms(d))
    }
}

/// 讀值（§3.2）：去掉空白，以 `:` 切段。讀不出時 None。
pub fn parse_time(inner: &str) -> Option<(i64, Shape)> {
    parse_time_form(inner).map(|(v, sh, _)| (v, sh))
}

/// 讀值，另回傳寫法細節。
pub fn parse_time_form(inner: &str) -> Option<(i64, Shape, Form)> {
    let s: String = inner.chars().filter(|c| *c != ' ' && *c != '\t').collect();
    if !s.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut form = Form {
        spaces: s.len() != inner.len(),
        ..Form::default()
    };
    let parts: Vec<&str> = s.split(':').collect();
    let (sign, first) = match parts[0].strip_prefix('-') {
        Some(rest) => (-1i64, rest),
        None => (1i64, parts[0]),
    };
    form.negative_sign = sign < 0;
    if !all_digits_or_empty(first) {
        return None;
    }
    match parts.len() {
        2 => {
            let sec = split_frac(parts[1])?;
            form.minute_digits = first.len();
            form.empty_field = first.is_empty();
            sec.note(&mut form);
            let base = num(first)
                .saturating_mul(60_000)
                .saturating_add(num(&sec.whole).saturating_mul(1000));
            let shape = if sec.frac.is_some() {
                Shape::Point
            } else {
                Shape::SecondsOnly
            };
            Some((sign * base.saturating_add(sec.frac_ms()), shape, form))
        }
        3 => {
            if parts[2].contains(['.', ',']) {
                // 時:分:秒.小數
                if !all_digits_or_empty(parts[1]) {
                    return None;
                }
                let sec = split_frac(parts[2])?;
                form.hours = true;
                form.minute_digits = parts[1].len();
                form.empty_field = first.is_empty() || parts[1].is_empty();
                sec.note(&mut form);
                let base = num(first)
                    .saturating_mul(3_600_000)
                    .saturating_add(num(parts[1]).saturating_mul(60_000))
                    .saturating_add(num(&sec.whole).saturating_mul(1000));
                Some((
                    sign * base.saturating_add(sec.frac_ms()),
                    Shape::Point,
                    form,
                ))
            } else {
                // 冒號寫法：不算負號，三段都正好兩位數、秒 00～59
                let ok = sign == 1
                    && [first, parts[1], parts[2]]
                        .iter()
                        .all(|p| p.len() == 2 && all_digits_or_empty(p))
                    && num(parts[1]) <= 59;
                form.minute_digits = 2;
                form.second_digits = 2;
                // 中間那段不是兩位數字時（例：`00:03.5003.00:01`）這個標籤本來就不成立，值記 0
                form.second_value = if all_digits_or_empty(parts[1]) {
                    num(parts[1])
                } else {
                    0
                };
                ok.then(|| {
                    let ms = num(first) * 60_000 + num(parts[1]) * 1000 + num(parts[2]) * 10;
                    (ms, Shape::Colon, form)
                })
            }
        }
        _ => None,
    }
}

/// 一個歌詞行的結構（§4.2、§4.3），給 sniffer 的計數用。
#[derive(Debug, Default)]
pub struct LineShape<'a> {
    /// 行首方括號組（行首區裡、第一個角括號標籤之前的方括號標籤）。
    pub head_square: Vec<Tag<'a>>,
    /// 行首區裡的其他標籤。
    pub head_other: Vec<Tag<'a>>,
    /// 行中串的標籤（兩段文字之間）。
    pub mid: Vec<Tag<'a>>,
    /// 行尾串的標籤（最後一段文字之後）。
    pub end: Vec<Tag<'a>>,
    /// 有不是空白段的文字。
    pub has_text: bool,
}

fn is_ws_text(s: &str) -> bool {
    is_blank(s)
}

/// 把記號分成行首區、行中串、行尾串。
pub fn line_shape<'a>(tokens: &[Token<'a>]) -> LineShape<'a> {
    let mut shape = LineShape::default();
    // 行首區：到第一段不是空白段的文字之前
    let first_text = tokens
        .iter()
        .position(|t| matches!(t, Token::Text(s) if !is_ws_text(s)));
    let head_end = first_text.unwrap_or(tokens.len());
    let mut seen_angle = false;
    for t in &tokens[..head_end] {
        if let Token::Tag(tag) = t {
            if tag.bracket == Bracket::Angle {
                seen_angle = true;
            }
            if tag.bracket == Bracket::Square && !seen_angle {
                shape.head_square.push(*tag);
            } else {
                shape.head_other.push(*tag);
            }
        }
    }
    let Some(first) = first_text else {
        return shape;
    };
    shape.has_text = true;
    // 行尾：最後一個標籤之後只剩空白時，那段空白是 trailing_ws，不算文字（§4.1）
    let rest = &tokens[first..];
    let mut last_text = None;
    for (k, t) in rest.iter().enumerate() {
        if let Token::Text(s) = t {
            let trailing_ws = k == rest.len() - 1
                && is_ws_text(s)
                && k > 0
                && matches!(rest[k - 1], Token::Tag(_));
            if !trailing_ws {
                last_text = Some(k);
            }
        }
    }
    let last_text = last_text.unwrap_or(0);
    for (k, t) in rest.iter().enumerate() {
        if let Token::Tag(tag) = t {
            if k > last_text {
                shape.end.push(*tag);
            } else {
                shape.mid.push(*tag);
            }
        }
    }
    shape
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_lines() {
        assert_eq!(classify("  \t"), LrcLine::Blank);
        assert_eq!(classify(" [# note ] "), LrcLine::Comment);
        assert_eq!(
            classify("@Title = x"),
            LrcLine::AtTag {
                name: "Title",
                value: " x"
            }
        );
        assert_eq!(classify("@Title"), LrcLine::Lyric);
        assert_eq!(
            classify("[ti:A]B]"),
            LrcLine::IdTag {
                key: "ti",
                value: "A]B"
            }
        );
        assert_eq!(classify("[ar:X] [al:Y]"), LrcLine::MultipleIdTags);
        assert_eq!(classify("[00:12.00]x"), LrcLine::Lyric);
    }

    #[test]
    fn time_values() {
        assert_eq!(parse_time("00:12.34"), Some((12_340, Shape::Point)));
        assert_eq!(parse_time("00:12.1235"), Some((12_124, Shape::Point)));
        assert_eq!(parse_time("00:05."), Some((5_000, Shape::Point)));
        assert_eq!(parse_time("01:.234"), Some((60_234, Shape::Point)));
        assert_eq!(parse_time("00:12"), Some((12_000, Shape::SecondsOnly)));
        assert_eq!(parse_time("00:12:34"), Some((12_340, Shape::Colon)));
        assert_eq!(parse_time("0:12:34"), None, "冒號寫法要兩位數");
        assert_eq!(parse_time("1:02:03.5"), Some((3_723_500, Shape::Point)));
        assert_eq!(parse_time("00:00.-200"), Some((-200, Shape::Point)));
        assert_eq!(parse_time("-00:00.-200"), Some((200, Shape::Point)));
        assert_eq!(parse_time("::"), None);
        assert_eq!(parse_time(""), None);
        assert_eq!(parse_time("00:1-2.00"), None);
    }

    #[test]
    fn tokens_and_shape() {
        let (t, p) = tokenize("[00:12.00]<00:12.00>漢<00:12.40>字<00:12.90> ");
        assert_eq!(p, 0);
        let s = line_shape(&t);
        assert_eq!(s.head_square.len(), 1);
        assert_eq!(s.head_other.len(), 1);
        assert_eq!(s.mid.len(), 1);
        assert_eq!(s.end.len(), 1, "行尾的空白是 trailing_ws，不算文字");
        let (t, p) = tokenize("[12]<3>text<123>");
        assert!(
            t.iter().all(|x| matches!(x, Token::Text(_))),
            "沒有冒號的是文字"
        );
        assert_eq!(p, 2, "<3> 與 <123> 都是只有數字的片段");
        let (t, _) = tokenize("[a[00:12.34]x");
        assert!(matches!(t[1], Token::Tag(_)));
        let (t, _) = tokenize("[00:12.\t34]x");
        assert!(matches!(t[0], Token::Tag(_)), "Tab 也是空白");
    }

    #[test]
    fn tag_like_text() {
        assert_eq!(scan("a<00:12.4").tag_like, vec![1]);
        assert_eq!(scan("[00:1x2.00]b").tag_like, vec![0]);
        assert!(scan("[12]<3>[ar:x]").tag_like.is_empty());
        assert!(scan("[00:12.00]x").tag_like.is_empty());
    }

    #[test]
    fn forms() {
        let f = |s: &str| parse_time_form(s).map(|x| x.2);
        let a = f("0:12,5").expect("有值");
        assert_eq!(
            (a.minute_digits, a.second_digits, a.fraction, a.comma),
            (1, 2, Some(1), true)
        );
        let b = f("01:02:03.5").expect("有值");
        assert!(b.hours && b.minute_digits == 2);
        assert!(f("00:05.").expect("有值").empty_field);
        assert!(f("-00:00.-200").expect("有值").negative_sign);
        assert!(f(" 00:01.00").expect("有值").spaces);
    }
}
