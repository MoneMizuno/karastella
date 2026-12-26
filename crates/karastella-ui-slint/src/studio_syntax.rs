//! 原始碼模式的語法上色與時間（spec/source-mode.md §4；Qt 版 `source_syntax.py`，規則逐條相同；PV-350、PV-351）。
//!
//! 使用者觀點：原始碼裡的時間標籤、曲目資訊的標籤、讀音（以 @ 開頭的行）、演唱者前綴用不同的樣子；按住 Ctrl 點一個時間標籤，
//! 播放頭跳到那個時間；播放的時候目前那一行標出來。
//!
//! 技術觀點：
//! - 只看文字本身。LRC 系列看 `[分:秒…]`、`<分:秒…>`；SRT／WebVTT 看「時間 --> 時間」那一行（整個 cue 都算那個時間）；
//!   ASS 看 `Dialogue:` 的開始時間。ASS 的 `\k` 是相對的，不算。
//! - 演唱者前綴只認「行頭的時間標籤後面、16 個字以內、接全形冒號」（半形冒號在英文歌詞裡太常見）。
//! - 這裡算的是標籤上寫的值；跳播放頭時由呼叫的人加上全曲偏移（有效時間＝標籤值＋偏移，ir-reference §3）。
//! - Slint 的文字框只有一種顏色：文字框的字設成透明，同一個位置墊一份上了色的（[`markdown`] 給 `StyledText`）。兩者是同一套排版、
//!   同字型同字級，每個字的位置相同。

use std::fmt::Write as _;
use std::ops::Range;

/// 上色的種類。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Time,
    Meta,
    /// 以 @ 開頭的整行（`@Ruby` 等）
    At,
    Prefix,
}

/// 從 `i` 起有幾個連續的數字（最多 `max` 個）。
fn digits(b: &[u8], i: usize, max: usize) -> usize {
    b.iter()
        .skip(i)
        .take(max)
        .take_while(|c| c.is_ascii_digit())
        .count()
}

fn number(b: &[u8], r: Range<usize>) -> i64 {
    b.get(r)
        .unwrap_or_default()
        .iter()
        .fold(0, |n, c| n * 10 + i64::from(c - b'0'))
}

/// `[分:秒]`、`[分:秒.xx]`、`[分:秒.xxx]`、`[分:秒:xx]`（仕様書，第三段是百分之一秒），`<…>` 同樣：（結尾, 毫秒）。
fn tag_at(b: &[u8], i: usize) -> Option<(usize, i64)> {
    if !matches!(b.get(i), Some(b'[' | b'<')) {
        return None;
    }
    let sec = i + 1 + digits(b, i + 1, 3) + 1;
    if sec == i + 2 || b.get(sec - 1) != Some(&b':') || digits(b, sec, 2) != 2 {
        return None;
    }
    let mut end = sec + 2;
    let mut frac = 0;
    if let Some(sep) = b.get(end).filter(|c| matches!(c, b'.' | b':')) {
        let n = digits(b, end + 1, 3);
        if n > 0 {
            // 冒號：百分之一秒（只看兩位）；點：不足三位補零
            let (keep, unit) = if *sep == b':' { (2, 10) } else { (3, 1) };
            let used = n.min(keep);
            let pad = 10_i64.pow(u32::try_from(keep - used).unwrap_or(0));
            frac = number(b, end + 1..end + 1 + used) * pad * unit;
            end += 1 + n;
        }
    }
    let ms = (number(b, i + 1..sec - 1) * 60 + number(b, sec..sec + 2)) * 1000 + frac;
    matches!(b.get(end), Some(b']' | b'>')).then_some((end + 1, ms))
}

/// SRT／WebVTT 的時間：（時:）分:秒,毫秒。
fn cue_at(b: &[u8], i: usize) -> Option<(usize, i64)> {
    let short = |i: usize| {
        let sec = i + digits(b, i, 2) + 1;
        let ok = sec > i + 1
            && b.get(sec - 1) == Some(&b':')
            && digits(b, sec, 2) == 2
            && matches!(b.get(sec + 2), Some(b',' | b'.'))
            && digits(b, sec + 3, 3) == 3;
        ok.then(|| {
            let whole = number(b, i..sec - 1) * 60 + number(b, sec..sec + 2);
            (sec + 6, whole * 1000 + number(b, sec + 3..sec + 6))
        })
    };
    let h = digits(b, i, 6);
    if h == 0 {
        return None;
    }
    if b.get(i + h) == Some(&b':')
        && let Some((end, ms)) = short(i + h + 1)
    {
        return Some((end, number(b, i..i + h) * 3_600_000 + ms));
    }
    short(i)
}

/// ASS 的時間：時:分:秒.百分之一秒。
fn ass_at(b: &[u8], i: usize) -> Option<(usize, i64)> {
    let h = digits(b, i, 6);
    let min = i + h + 1;
    let ok = h > 0
        && b.get(min - 1) == Some(&b':')
        && digits(b, min, 2) == 2
        && b.get(min + 2) == Some(&b':')
        && digits(b, min + 3, 2) == 2
        && b.get(min + 5) == Some(&b'.')
        && digits(b, min + 6, 2) == 2;
    ok.then(|| {
        let whole =
            (number(b, i..i + h) * 60 + number(b, min..min + 2)) * 60 + number(b, min + 3..min + 5);
        (min + 8, whole * 1000 + number(b, min + 6..min + 8) * 10)
    })
}

type At = fn(&[u8], usize) -> Option<(usize, i64)>;

/// 從左到右每一個時間（不重疊）：（範圍, 毫秒）。
fn find_all(b: &[u8], at: At) -> Vec<(Range<usize>, i64)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match at(b, i) {
            Some((end, ms)) => {
                out.push((i..end, ms));
                i = end;
            }
            None => i += 1,
        }
    }
    out
}

fn first_cue(line: &str) -> Option<i64> {
    if !line.contains("-->") {
        return None;
    }
    find_all(line.as_bytes(), cue_at).first().map(|x| x.1)
}

/// 一行裡所有時間的（位元組範圍, 毫秒）。
#[must_use]
pub fn time_spans(line: &str) -> Vec<(Range<usize>, i64)> {
    let b = line.as_bytes();
    if line.starts_with("Dialogue:") {
        let mut v = find_all(b, ass_at);
        v.truncate(2);
        return v;
    }
    if first_cue(line).is_some() {
        return find_all(b, cue_at);
    }
    find_all(b, tag_at)
}

/// 第 `at` 個位元組在哪個時間上：回毫秒；不在時間上回 None。
#[must_use]
pub fn ms_at(line: &str, at: usize) -> Option<i64> {
    time_spans(line)
        .into_iter()
        .find(|(r, _)| r.contains(&at))
        .map(|(_, ms)| ms)
}

/// 行頭連續的時間標籤（中間可以有空白）到哪裡為止。`square`：只認 `[…]`（行的時間；`<…>` 是字的時間）。
fn lead_end(line: &str, square: bool) -> Option<usize> {
    let b = line.as_bytes();
    let mut end = None;
    let mut i = 0;
    loop {
        i += line.get(i..)?.len() - line.get(i..)?.trim_start().len();
        match tag_at(b, i) {
            Some((e, _)) if !square || (b.get(i) == Some(&b'[') && b.get(e - 1) == Some(&b']')) => {
                end = Some(e);
                i = e;
            }
            _ => return end,
        }
    }
}

/// 一行（或一個 cue）的時間：（毫秒, 第一行, 最後一行），行號從 0 起。
pub type Entry = (i64, usize, usize);

/// 每一行（或每一個 cue）的開始時間，照時間排。LRC 一行有好幾個行頭時間時每個都算；SRT／WebVTT 一個 cue 從時間行到下一個空行之前。
#[must_use]
pub fn line_times(text: &str) -> Vec<Entry> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if let Some(ms) = first_cue(line) {
            let rest = lines[i + 1..]
                .iter()
                .take_while(|l| !l.trim().is_empty())
                .count();
            out.push((ms, i, i + rest));
            i += rest + 1;
            continue;
        }
        if let Some(rest) = line.strip_prefix("Dialogue:") {
            // 層,開始,結束,…
            let start = line.len() - rest.len() + rest.find(',').map_or(rest.len(), |k| k + 1);
            if let Some((e, ms)) = ass_at(line.as_bytes(), start)
                && line.as_bytes().get(e) == Some(&b',')
            {
                out.push((ms, i, i));
            }
        } else if let Some(end) = lead_end(line, true) {
            let lead = &line.as_bytes()[..end];
            out.extend(find_all(lead, tag_at).into_iter().map(|(_, ms)| (ms, i, i)));
        }
        i += 1;
    }
    out.sort_by_key(|e| (e.0, e.1));
    out
}

/// `ms` 時正在唱的那一筆（開始時間 ≤ `ms` 的最後一筆）；還沒開始回 None。
#[must_use]
pub fn current(entries: &[Entry], ms: f64) -> Option<Entry> {
    #[allow(clippy::cast_precision_loss)]
    let k = entries.partition_point(|e| e.0 as f64 <= ms);
    k.checked_sub(1).and_then(|k| entries.get(k)).copied()
}

/// 演唱者前綴（含冒號）的範圍；沒有回 None。
#[must_use]
pub fn prefix_span(line: &str) -> Option<Range<usize>> {
    let start = lead_end(line, false)?;
    let rest = &line[start..];
    let stop = rest.find(|c: char| c.is_whitespace() || "[]<>:：".contains(c))?;
    let n = rest[..stop].chars().count();
    ((1..=16).contains(&n) && rest[stop..].starts_with('：'))
        .then(|| start..start + stop + '：'.len_utf8())
}

/// 曲目資訊的標籤：`[ti:…]`、`[offset:…]`、`[#:…]`。
fn meta_spans(line: &str) -> Vec<Range<usize>> {
    let b = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(k) = line[i..].find('[').map(|k| i + k) {
        let name = b[k + 1..]
            .iter()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'#'))
            .count();
        let first = b
            .get(k + 1)
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'#');
        let end = line[k..].find(']').map(|e| k + e + 1);
        match end {
            Some(end) if first && b.get(k + 1 + name) == Some(&b':') => {
                out.push(k..end);
                i = end;
            }
            _ => i = k + 1,
        }
    }
    out
}

/// 一行裡要上色的段，由前到後、不重疊（後認的蓋過先認的：曲目資訊 → 時間 → 前綴，同 Qt 版）。
#[must_use]
pub fn spans(line: &str) -> Vec<(Range<usize>, Kind)> {
    if line.starts_with('@') {
        return vec![(0..line.len(), Kind::At)];
    }
    let mut marks: Vec<(Range<usize>, Kind)> = Vec::new();
    let mut put = |r: Range<usize>, kind: Kind| {
        marks.retain(|(x, _)| x.end <= r.start || r.end <= x.start);
        marks.push((r, kind));
    };
    for r in meta_spans(line) {
        put(r, Kind::Meta);
    }
    for (r, _) in time_spans(line) {
        put(r, Kind::Time);
    }
    if let Some(r) = prefix_span(line) {
        put(r, Kind::Prefix);
    }
    marks.sort_by_key(|x| x.0.start);
    marks
}

/// 上色用的顏色（`#rrggbb`；照目前的配色）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Colors {
    pub time: String,
    pub meta: String,
    pub at: String,
}

/// 一段字照原樣放進標記文字：符號全部跳脫；行首的空白換成同寬的不換行空白（標記文字會把它吃掉）。
fn push_plain(out: &mut String, text: &str, line_start: bool) {
    let mut lead = line_start;
    for c in text.chars() {
        match c {
            ' ' if lead => out.push_str("&#160;"),
            '\t' => out.push_str("&#9;"),
            c => {
                lead = false;
                if c.is_ascii_punctuation() {
                    out.push('\\');
                }
                out.push(c);
            }
        }
    }
}

/// 整份原始碼 → 標記文字（`StyledText::from_markdown` 用）：一行一段，空行也佔一行。
#[must_use]
pub fn markdown(text: &str, colors: &Colors) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        if line.trim().is_empty() {
            out.push_str("&#160;");
            continue;
        }
        let mut at = 0;
        for (r, kind) in spans(line) {
            push_plain(&mut out, &line[at..r.start], at == 0);
            let color = match kind {
                Kind::Time => &colors.time,
                Kind::Meta => &colors.meta,
                // 只換顏色、不用斜體粗體（Qt 版有）：字寬可能和文字框不同，游標會對不準
                Kind::At | Kind::Prefix => &colors.at,
            };
            let _ = write!(out, "<font color=\"{color}\">");
            push_plain(&mut out, &line[r.clone()], false);
            out.push_str("</font>");
            at = r.end;
        }
        push_plain(&mut out, &line[at..], at == 0);
    }
    out
}

/// 每一行的開頭（位元組）。
#[must_use]
pub fn line_starts(text: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LRC: &str =
        "[ti:t]\n[00:01.00]<00:01.00>あ<00:01.50>い\n[00:03:50]う\n[01:02.345][01:10.000]え\n";
    const SRT: &str =
        "1\n00:00:01,000 --> 00:00:02,000\nab\ncd\n\n2\n00:00:03,500 --> 00:00:04,000\nef\n";
    const ASS: &str =
        "[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k50}a{\\k50}b\n";

    #[test]
    fn tag_values_in_every_lrc_spelling() {
        let line = "[00:01.5]<00:01.50>a<00:01.500>b[00:03:50]";
        let ms: Vec<i64> = time_spans(line).iter().map(|x| x.1).collect();
        assert_eq!(ms, [1500, 1500, 1500, 3500]);
        assert_eq!(ms_at(line, 3), Some(1500));
        assert_eq!(ms_at(line, line.find('a').unwrap_or(0)), None);
        // 不是時間的樣子
        for bad in [
            "[1234:00]",
            "[00:1]",
            "[00:01.0000]",
            "[:01]",
            "(00:01)",
            "[00:01",
        ] {
            assert!(time_spans(bad).is_empty(), "{bad}");
        }
    }

    #[test]
    fn line_times_of_lrc_srt_and_ass() {
        assert_eq!(
            line_times(LRC),
            [(1000, 1, 1), (3500, 2, 2), (62345, 3, 3), (70000, 3, 3)]
        );
        // SRT：整個 cue（時間行到空行之前）
        assert_eq!(line_times(SRT), [(1000, 1, 3), (3500, 6, 7)]);
        assert_eq!(line_times(ASS), [(1000, 1, 1)]);
        assert_eq!(ms_at(SRT.split('\n').nth(1).unwrap_or(""), 20), Some(2000));
        // WebVTT 可以不寫時
        assert_eq!(line_times("00:01.000 --> 00:02.000\nab"), [(1000, 0, 1)]);
    }

    #[test]
    fn the_current_line_is_the_last_one_that_has_started() {
        let e = line_times(LRC);
        assert_eq!(current(&e, 500.0), None);
        for (ms, line) in [(1000.0, 1), (3499.0, 1), (3500.0, 2), (99_000.0, 3)] {
            assert_eq!(current(&e, ms).map(|x| x.1), Some(line), "{ms}");
        }
    }

    #[test]
    fn a_singer_prefix_needs_a_full_width_colon_after_the_time() {
        assert_eq!(prefix_span("[00:01.00]ab：cd"), Some(10..15));
        assert_eq!(prefix_span("[00:01.00]<00:01.00>ab：cd"), Some(20..25));
        let long = format!("[00:01.00]{}：x", "a".repeat(17));
        for no in ["[00:01.00]ab: cd", long.as_str(), "ab：cd", "[00:01.00]：x"] {
            assert_eq!(prefix_span(no), None, "{no}");
        }
    }

    #[test]
    fn spans_do_not_overlap_and_the_later_rule_wins() {
        let kinds = |l: &str| -> Vec<(String, Kind)> {
            spans(l)
                .into_iter()
                .map(|(r, k)| (l[r].to_string(), k))
                .collect()
        };
        assert_eq!(
            kinds("[00:01.00]ab：<00:01.50>c"),
            [
                ("[00:01.00]".to_string(), Kind::Time),
                ("ab：".to_string(), Kind::Prefix),
                ("<00:01.50>".to_string(), Kind::Time),
            ]
        );
        assert_eq!(
            kinds("[offset:+100]"),
            [("[offset:+100]".to_string(), Kind::Meta)]
        );
        assert_eq!(kinds("@Ruby1=a,b"), [("@Ruby1=a,b".to_string(), Kind::At)]);
        assert!(kinds("ab cd").is_empty());
    }

    #[test]
    fn every_character_survives_the_markup() {
        let colors = Colors {
            time: "#005fb8".into(),
            meta: "#777777".into(),
            at: "#8764b8".into(),
        };
        // 標記文字裡有意義的寫法都放進來：標題、清單、引言、分隔線、連結、強調、程式碼、反斜線、實體、行首空白
        let text = "[ti:a*b_c]\n# x\n1. y\n- z\n> q\n---\n===\n[a]: b\n**b** `c` \\d &amp; <u>\n\n  lead\n[00:01.00]名（合）：あ i\n@Ruby1=あ,い\n```";
        let md = markdown(text, &colors);
        let styled = slint::StyledText::from_markdown(&md).unwrap_or_else(|e| panic!("{e}：{md}"));
        // 一行一段、字和原文一樣（空行與行首的空白換成同寬的不換行空白）
        let shown = format!("{styled:?}");
        let got: Vec<String> = shown
            .split("text: ")
            .skip(1)
            .map(|s| {
                let mut chars = s.char_indices().skip(1);
                let end = loop {
                    match chars.next() {
                        Some((_, '\\')) => {
                            chars.next();
                        }
                        Some((i, '"')) => break i,
                        Some(_) => {}
                        None => break s.len(),
                    }
                };
                s[1..end]
                    .replace("\\u{a0}", " ")
                    .replace("\\\"", "\"")
                    .replace("\\\\", "\\")
            })
            .collect();
        let want: Vec<String> = text
            .split('\n')
            .map(|l| {
                if l.is_empty() {
                    " ".into()
                } else {
                    l.to_string()
                }
            })
            .collect();
        assert_eq!(got, want, "{md}");
        // 上色的段：曲目資訊、時間、前綴、@ 行
        assert_eq!(shown.matches("Color(").count(), 4, "{shown}");
    }

    #[test]
    fn line_starts_count_the_last_empty_line() {
        assert_eq!(line_starts("ab\nc\n"), [0, 3, 5]);
        assert_eq!(line_starts(""), [0]);
    }
}
