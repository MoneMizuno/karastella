//! SRT 的 reader（`docs/spec/formats/srt.md` §3～§5；README §10.1）。
//!
//! cue 以時間行切開；只有緊接在時間行前面、只有數字的一行是序號。讀完之後的辨識（S-1 的 cue 內多行）
//! 不在 reader 裡（README §10.2）。

use crate::diag::{Diagnostic, Location, Severity};
use crate::formats::FormatId;
use crate::formats::read::{
    self, Clock, Diags, LineOrigins, ReadError, ReadOptions, ReadOutput, at_src, col_of,
};
use crate::formats::subtitle_time::is_index_line;
use crate::ir::{
    Attrs, Document, IR_VERSION, Id, Line, LineKind, Marks, Meta, Ms, ReadingTiming, Track,
    TrackRole, Word,
};
use crate::lines::{SrcLine, is_blank, trim_ws};

/// 一個時間的寫法細節（§3.2）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TimeForm {
    /// 毫秒（未夾住，可能是負的）。
    pub ms: i64,
    pub negative_sign: bool,
    /// 時的位數；沒有小時時 None。
    pub hour_digits: Option<usize>,
    /// 時的值（沒有小時時 0）。
    pub hour_value: i64,
    pub minute_digits: usize,
    pub second_digits: usize,
    pub minute_value: i64,
    pub second_value: i64,
    /// 小數點與小數的位數；沒有小數時 None。
    pub fraction: Option<(char, usize)>,
    /// 這個時間在行裡的位元組位置。
    pub pos: usize,
}

/// 讀好的時間行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimeLine<'a> {
    pub start: TimeForm,
    pub end: TimeForm,
    /// 結束時間後面的文字（原樣）。
    pub rest: &'a str,
    /// 行首有空白，或 `-->` 兩側不是剛好一個半形空白。
    pub spacing_off: bool,
}

fn is_ws(b: u8) -> bool {
    b == b' ' || b == b'\t'
}

fn digits(b: &[u8], i: &mut usize) -> usize {
    let s = *i;
    while *i < b.len() && b[*i].is_ascii_digit() {
        *i += 1;
    }
    *i - s
}

fn num(s: &[u8]) -> i64 {
    s.iter().fold(0i64, |a, d| {
        a.saturating_mul(10).saturating_add(i64::from(d - b'0'))
    })
}

/// 小數部分的毫秒：照絕對值四捨五入到毫秒（同 lrc-family §3.2）。
fn fraction_ms(d: &[u8]) -> i64 {
    let mut ms = 0i64;
    for k in 0..3 {
        ms = ms * 10 + d.get(k).map_or(0, |x| i64::from(x - b'0'));
    }
    if d.get(3).is_some_and(|x| *x >= b'5') {
        ms += 1;
    }
    ms
}

/// 從 `i` 讀一個時間（§3.2 的外形）。
pub(crate) fn read_time(b: &[u8], i: &mut usize) -> Option<TimeForm> {
    let mut j = *i;
    let mut f = TimeForm {
        pos: j,
        ..TimeForm::default()
    };
    if b.get(j) == Some(&b'-') {
        f.negative_sign = true;
        j += 1;
    }
    let a0 = j;
    let n1 = digits(b, &mut j);
    if n1 == 0 || b.get(j) != Some(&b':') {
        return None;
    }
    let a = &b[a0..j];
    j += 1;
    let b0 = j;
    let n2 = digits(b, &mut j);
    if n2 == 0 {
        return None;
    }
    let bb = &b[b0..j];
    let has_hours = b.get(j) == Some(&b':') && b.get(j + 1).is_some_and(u8::is_ascii_digit);
    let (h, m, s) = if has_hours {
        j += 1;
        let c0 = j;
        digits(b, &mut j);
        (Some(a), bb, &b[c0..j])
    } else {
        (None, a, bb)
    };
    let frac = match b.get(j) {
        Some(&sep @ (b',' | b'.')) => {
            j += 1;
            let d0 = j;
            digits(b, &mut j);
            Some((char::from(sep), &b[d0..j]))
        }
        _ => None,
    };
    if frac.is_none() && !has_hours {
        return None;
    }
    f.hour_digits = h.map(<[u8]>::len);
    f.hour_value = h.map_or(0, num);
    f.minute_digits = m.len();
    f.second_digits = s.len();
    f.minute_value = num(m);
    f.second_value = num(s);
    f.fraction = frac.map(|(c, d)| (c, d.len()));
    let v = h
        .map_or(0, num)
        .saturating_mul(3_600_000)
        .saturating_add(num(m).saturating_mul(60_000))
        .saturating_add(num(s).saturating_mul(1000))
        .saturating_add(frac.map_or(0, |(_, d)| fraction_ms(d)));
    f.ms = if f.negative_sign { -v } else { v };
    *i = j;
    Some(f)
}

/// 讀時間行（§3.2）；不合外形時 None。
pub fn parse_time_line(line: &str) -> Option<TimeLine<'_>> {
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() && is_ws(b[i]) {
        i += 1;
    }
    let lead = i;
    let start = read_time(b, &mut i)?;
    let s1 = i;
    while i < b.len() && is_ws(b[i]) {
        i += 1;
    }
    let before_arrow = &b[s1..i];
    if !b[i..].starts_with(b"-->") {
        return None;
    }
    i += 3;
    let s2 = i;
    while i < b.len() && is_ws(b[i]) {
        i += 1;
    }
    let after_arrow = &b[s2..i];
    let end = read_time(b, &mut i)?;
    if i < b.len() && !is_ws(b[i]) {
        return None;
    }
    Some(TimeLine {
        start,
        end,
        rest: &line[i..],
        spacing_off: lead > 0 || before_arrow != b" " || after_arrow != b" ",
    })
}

/// 壞掉的時間行：不合外形、含 `-->`，去掉開頭的空白後以「數字＋`:`」或「`-`＋數字」開頭（§3.2）。
pub fn is_broken_time_line(line: &str) -> bool {
    if !line.contains("-->") || parse_time_line(line).is_some() {
        return false;
    }
    let t = line.trim_start_matches([' ', '\t']).as_bytes();
    let n = t.iter().take_while(|c| c.is_ascii_digit()).count();
    (n > 0 && t.get(n) == Some(&b':'))
        || (t.first() == Some(&b'-') && t.get(1).is_some_and(u8::is_ascii_digit))
}

/// 像時間行、卻沒有箭頭的文字（§3.2）：開頭是時間的外形，同一行後面還有另一個時間的外形。
pub(crate) fn looks_like_time_line(line: &str) -> bool {
    if line.contains("-->") {
        return false;
    }
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() && is_ws(b[i]) {
        i += 1;
    }
    if read_time(b, &mut i).is_none() {
        return false;
    }
    (i..b.len()).any(|k| {
        let mut j = k;
        (k == 0 || !b[k - 1].is_ascii_digit()) && read_time(b, &mut j).is_some()
    })
}

/// 座標：`X1:` `X2:` `Y1:` `Y2:` 四段（§3.2）。是的話回傳正規化的寫法（各段一個半形空白）。
pub fn coordinates(rest: &str) -> Option<String> {
    let parts: Vec<&str> = rest.split([' ', '\t']).filter(|p| !p.is_empty()).collect();
    if parts.len() != 4 || !rest.starts_with([' ', '\t']) {
        return None;
    }
    for (p, key) in parts.iter().zip(["X1:", "X2:", "Y1:", "Y2:"]) {
        let (k, v) = p.split_at_checked(3)?;
        let v = v.strip_prefix('-').unwrap_or(v);
        if !k.eq_ignore_ascii_case(key) || v.is_empty() || !v.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
    }
    Some(parts.join(" "))
}

/// 一行文字的行內標記（§3.5）：回傳（拿掉標記後的文字、有沒有標記）。
pub fn strip_markup(line: &str) -> (String, bool) {
    let mut out = String::with_capacity(line.len());
    let mut any = false;
    let mut rest = line;
    // 最後一個 `}` 之後還有幾個位元組：在它後面的 `{\` 都是文字，不必再找到結尾
    let after_brace = line.rfind('}').map_or(line.len(), |k| line.len() - k - 1);
    while let Some(c) = rest.chars().next() {
        let markup = if c == '{' && rest.len() <= after_brace {
            None
        } else {
            markup_len(rest)
        };
        if let Some(n) = markup {
            any = true;
            let tag = &rest[..n];
            if tag.eq_ignore_ascii_case("\\N") || tag.to_ascii_lowercase().starts_with("<br") {
                out.push('\n');
            } else if tag == "\\h" {
                out.push('\u{00A0}');
            }
            rest = &rest[n..];
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    (out, any)
}

/// `s` 開頭是不是一個行內標記；是的話回傳它的位元組長度。
pub(crate) fn markup_len(s: &str) -> Option<usize> {
    if s.starts_with("\\N") || s.starts_with("\\h") {
        return Some(2);
    }
    if s.starts_with("{\\") {
        return s.find('}').map(|k| k + 1);
    }
    if !s.starts_with('<') {
        return None;
    }
    // 標記裡不會有另一個 `<`：先碰到它就不是標記（一長串 `<` 也只各看到下一個為止）
    let close = 1 + s[1..].find(['<', '>'])?;
    if s.as_bytes()[close] == b'<' {
        return None;
    }
    let inner = &s[1..close];
    let lower = inner.to_ascii_lowercase();
    let simple = [
        "b", "i", "u", "s", "/b", "/i", "/u", "/s", "font", "/font", "br", "br/", "br /",
    ];
    if simple.contains(&lower.as_str()) {
        return Some(close + 1);
    }
    if let Some(attrs) = lower.strip_prefix("font")
        && attrs.starts_with([' ', '\t'])
    {
        return Some(close + 1);
    }
    None
}

/// 一個 cue 的各部分（原檔的行號）。
struct Cue {
    /// 序號行（沒有時 None）。
    index: Option<usize>,
    /// 時間行。
    time: usize,
    /// 文字的行（不含尾端的空白行）。
    text: std::ops::Range<usize>,
}

/// 讀 SRT。
pub fn read(bytes: &[u8], opts: &ReadOptions) -> Result<ReadOutput, ReadError> {
    let clock = Clock::start(&opts.limits, bytes.len());
    let mut diags = Diags::new(&opts.limits);
    let src = read::decode(bytes, FormatId::Srt, opts, &mut diags)?;
    let lines = read::split(&src, &opts.limits, true, &mut diags)?;
    clock.check()?;
    let ls: Vec<SrcLine<'_>> = lines.lines.clone();
    // 時間行（含壞掉的）
    let is_time: Vec<bool> = ls
        .iter()
        .map(|l| {
            !is_blank(l.text) && (parse_time_line(l.text).is_some() || is_broken_time_line(l.text))
        })
        .collect();
    let times: Vec<usize> = (0..ls.len()).filter(|&k| is_time[k]).collect();
    let mut cues: Vec<Cue> = Vec::with_capacity(times.len());
    for &k in &times {
        let index = (k > 0 && !is_time[k - 1] && is_index_line(ls[k - 1].text)).then(|| k - 1);
        cues.push(Cue {
            index,
            time: k,
            text: k + 1..k + 1,
        });
    }
    // 文字：到下一個 cue 的開始之前，去掉尾端的空白行
    let begins: Vec<usize> = cues.iter().map(|c| c.index.unwrap_or(c.time)).collect();
    for (n, c) in cues.iter_mut().enumerate() {
        let mut end = begins.get(n + 1).copied().unwrap_or(ls.len());
        while end > c.time + 1 && is_blank(ls[end - 1].text) {
            end -= 1;
        }
        c.text = c.time + 1..end;
    }
    let mut next_id = 2u32;
    let mut id = || {
        let v = Id::new(next_id).unwrap_or_else(|| unreachable!());
        next_id = next_id.saturating_add(1);
        v
    };
    let mut out_lines: Vec<Line> = Vec::new();
    let mut origins = LineOrigins::default();
    let mut player_mismatch = false;
    let mut units = 0usize;
    // 第一個 cue 之前的行：原樣行
    let first = begins.first().copied().unwrap_or(ls.len());
    for l in &ls[..first] {
        if !is_blank(l.text) {
            diags.push(
                Diagnostic::new(
                    Severity::Info,
                    "cue.stray_text",
                    "text before the first cue",
                )
                .at(at_src(l.src_line, None)),
            );
        }
        let mut line = new_line(id(), LineKind::Passthrough);
        line.raw = Some(l.text.to_string());
        out_lines.push(line);
    }
    for (n, c) in cues.iter().enumerate() {
        clock.check()?;
        let tl = &ls[c.time];
        let src_line = tl.src_line;
        if c.index.is_none() {
            diags.push(
                Diagnostic::new(Severity::Info, "cue.missing_index", "cue has no index")
                    .at(at_src(src_line, None)),
            );
        }
        if n > 0 && !is_blank(ls[begins[n] - 1].text) {
            diags.push(
                Diagnostic::new(
                    Severity::Info,
                    "cue.missing_blank",
                    "no blank line before the cue",
                )
                .at(at_src(ls[begins[n]].src_line, None)),
            );
        }
        let text_lines: Vec<&SrcLine<'_>> = ls[c.text.clone()].iter().collect();
        if let Some(b) = text_lines.iter().find(|l| is_blank(l.text)) {
            diags.push(
                Diagnostic::new(
                    Severity::Info,
                    "cue.blank_line",
                    "blank line inside the cue text",
                )
                .at(at_src(b.src_line, None)),
            );
        }
        for l in &text_lines {
            if looks_like_time_line(l.text) {
                diags.push(
                    Diagnostic::new(
                        Severity::Info,
                        "time.tag_like_text",
                        "text looks like a time line without an arrow",
                    )
                    .at(at_src(l.src_line, None)),
                );
            }
        }
        let parsed = parse_time_line(tl.text);
        let lid = id();
        let mut line = new_line(lid, LineKind::Lyric);
        let mut raw = tl.text.to_string();
        for l in &text_lines {
            raw.push('\n');
            raw.push_str(l.text);
        }
        line.raw = Some(raw);
        match &parsed {
            Some(t) => {
                player_mismatch |= time_diags(tl.text, src_line, lid, t, &mut diags);
                line.start = clamp(t.start, tl.text, src_line, lid, &mut diags);
                line.end = clamp(t.end, tl.text, src_line, lid, &mut diags);
                let rest = t.rest;
                if !trim_ws(rest).is_empty() {
                    match coordinates(rest) {
                        Some(c) => {
                            line.format_attrs.insert("srt.timing_extra".into(), c);
                        }
                        None => {
                            line.format_attrs
                                .insert("srt.timing_extra".into(), trim_ws(rest).to_string());
                            diags.push(
                                Diagnostic::new(
                                    Severity::Info,
                                    "cue.timing_extra",
                                    "text after the end time",
                                )
                                .at(at_src(src_line, None)),
                            );
                        }
                    }
                }
            }
            None => {
                diags.push(
                    Diagnostic::new(
                        Severity::Error,
                        "cue.bad_timing",
                        "the time line cannot be read; the cue has no time",
                    )
                    .arg("missing", "both")
                    .at(Location {
                        line: Some(lid),
                        ..at_src(src_line, None)
                    }),
                );
                line.format_attrs
                    .insert("srt.bad_timing".into(), tl.text.to_string());
            }
        }
        // 文字與行內標記
        let mut plain: Vec<String> = Vec::new();
        let mut any_markup = false;
        for l in &text_lines {
            clock.check()?;
            let (p, m) = strip_markup(l.text);
            any_markup |= m;
            plain.push(p);
        }
        let text = plain.join("\n");
        if any_markup {
            let markup: Vec<&str> = text_lines.iter().map(|l| l.text).collect();
            line.format_attrs
                .insert("srt.markup".into(), markup.join("\n"));
        }
        if parsed.is_none() && text_lines.is_empty() {
            // 壞掉的時間行、文字又是空的：原樣行
            line.kind = LineKind::Passthrough;
            line.raw = Some(tl.text.to_string());
            line.format_attrs.clear();
        } else if !text.is_empty() {
            units += 1;
            if units > opts.limits.unit_count {
                return Err(ReadError::unit_count(opts.limits.unit_count));
            }
            line.words.push(new_word(id(), &text));
        }
        if line.kind == LineKind::Lyric {
            origins.order.insert(line.id, (tl.src_line, 0));
        }
        out_lines.push(line);
    }
    let mut source = read::source_info(FormatId::Srt, &src, &lines);
    if player_mismatch {
        source
            .options
            .insert("subtitle.player_mismatch".into(), "on".into());
    }
    let next = next_id;
    let track = Track {
        id: Id::new(1).unwrap_or_else(|| unreachable!()),
        role: TrackRole::Main,
        name: None,
        lang: opts.lang.clone(),
        scheme: None,
        default_part: None,
        lines: out_lines,
    };
    clock.check()?;
    Ok(ReadOutput {
        document: Document {
            ir_version: IR_VERSION,
            meta: Meta::default(),
            singers: Vec::new(),
            tracks: vec![track],
            source: Some(source),
            next_id: Id::new(next).unwrap_or_else(|| unreachable!()),
        },
        diagnostics: diags.finish(),
        origins,
    })
}

/// 負的存 0、超過上限存上限（§3.2）。
fn clamp(t: TimeForm, line: &str, src_line: u32, lid: Id, diags: &mut Diags) -> Option<Ms> {
    let at = Location {
        line: Some(lid),
        ..at_src(src_line, Some(col_of(line, t.pos)))
    };
    if t.ms < 0 {
        diags.push(
            Diagnostic::new(
                Severity::Error,
                "time.negative",
                "negative time stored as 0",
            )
            .at(at),
        );
        return Ms::new(0);
    }
    if t.ms > i64::from(Ms::MAX) {
        diags.push(
            Diagnostic::new(
                Severity::Error,
                "time.out_of_range",
                "time exceeds the IR limit; stored as the limit",
            )
            .at(at),
        );
        return Ms::new(Ms::MAX);
    }
    Ms::new(u32::try_from(t.ms).unwrap_or(Ms::MAX))
}

/// 一種寫法的名稱與判斷。
type Check<'a> = (&'a str, &'a dyn Fn(&TimeForm) -> bool);

/// §3.2 表一、表二：每個時間行最多一條。回傳有沒有給 `time.player_mismatch`。
fn time_diags(line: &str, src_line: u32, lid: Id, t: &TimeLine<'_>, diags: &mut Diags) -> bool {
    let both = [t.start, t.end];
    let first = |f: &dyn Fn(&TimeForm) -> bool| both.iter().find(|x| f(x)).copied();
    let table1: [Check<'_>; 3] = [
        ("no_hours", &|x| x.hour_digits.is_none()),
        ("fraction_digits", &|x| !matches!(x.fraction, Some((_, 3)))),
        ("dot_form", &|x| matches!(x.fraction, Some(('.', _)))),
    ];
    let at = |x: Option<TimeForm>| Location {
        line: Some(lid),
        ..at_src(src_line, Some(x.map_or(1, |x| col_of(line, x.pos))))
    };
    for (form, f) in table1 {
        if let Some(x) = first(f) {
            diags.push(
                Diagnostic::new(
                    Severity::Warning,
                    "time.player_mismatch",
                    "common players cannot read this time, or read it differently",
                )
                .arg("form", form)
                .at(at(Some(x))),
            );
            return true;
        }
    }
    let table2: [Check<'_>; 5] = [
        ("hour_digits", &|x| x.hour_digits != Some(2)),
        ("minute_digits", &|x| x.minute_digits != 2),
        ("second_digits", &|x| x.second_digits != 2),
        ("minute_over_59", &|x| x.minute_value >= 60),
        ("second_over_59", &|x| x.second_value >= 60),
    ];
    let mut form = None;
    for (name, f) in table2 {
        if let Some(x) = first(f) {
            form = Some((name, Some(x)));
            break;
        }
    }
    let trailing_ws = !t.rest.is_empty() && trim_ws(t.rest).is_empty();
    if form.is_none() && (t.spacing_off || trailing_ws) {
        form = Some(("spaces", None));
    }
    if form.is_none()
        && let Some(x) = first(&|x: &TimeForm| x.negative_sign && x.ms >= 0)
    {
        form = Some(("negative_sign", Some(x)));
    }
    if let Some((name, x)) = form {
        diags.push(
            Diagnostic::new(
                Severity::Info,
                "time.nonstandard_tag",
                "time line is not in the standard form",
            )
            .arg("form", name)
            .at(at(x)),
        );
    }
    false
}

fn new_line(id: Id, kind: LineKind) -> Line {
    Line {
        id,
        kind,
        start: None,
        end: None,
        words: Vec::new(),
        singers: Vec::new(),
        singer_prefix: None,
        marks: Marks::default(),
        pair: None,
        reading_timing: ReadingTiming::Shared,
        reading_end: None,
        reading_unaligned: None,
        seg_manual: false,
        trailing_ws: None,
        format_attrs: Attrs::new(),
        raw: None,
    }
}

fn new_word(id: Id, text: &str) -> Word {
    Word {
        id,
        text: text.to_string(),
        start: None,
        end: None,
        readings: Vec::new(),
        part: None,
        emphasis: false,
        format_attrs: Attrs::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_lines() {
        let t = parse_time_line("00:00:01,500 --> 00:00:02,000").expect("讀得出");
        assert_eq!((t.start.ms, t.end.ms, t.spacing_off), (1_500, 2_000, false));
        let t = parse_time_line("01:02,5 --> 01:03.25 X1:1 X2:2 Y1:-3 Y2:4").expect("讀得出");
        assert_eq!((t.start.ms, t.end.ms), (62_500, 63_250));
        assert_eq!(coordinates(t.rest).as_deref(), Some("X1:1 X2:2 Y1:-3 Y2:4"));
        assert!(parse_time_line("00:01 --> 00:02").is_none());
        assert!(is_broken_time_line("00:00:01,000 --> soon"));
        assert!(!is_broken_time_line("hello --> world"));
        assert!(looks_like_time_line("00:00:01,000 -> 00:00:02,000"));
    }

    #[test]
    fn markup() {
        assert_eq!(
            strip_markup("<i>a</i>\\Nb\\hc{\\an8}<font color=\"x\">d</font><xyz>"),
            ("a\nb\u{a0}cd<xyz>".to_string(), true)
        );
        assert_eq!(strip_markup("{\\no end"), ("{\\no end".to_string(), false));
        assert_eq!(strip_markup("&amp; \\n"), ("&amp; \\n".to_string(), false));
    }
}
