//! ASS 的 Text（`docs/spec/formats/ass.md` §3.6～§3.8、§4.3、§4.4）：覆寫區塊、換行碼、繪圖、
//! 卡拉 OK 標籤與振假名語法，整理成單位（時間是相對於事件開始的毫秒）。

/// 讀的時候的事情：（代碼、Text 裡的位元組位置、選句參數 `form`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub code: &'static str,
    pub pos: usize,
    pub form: Option<&'static str>,
    /// `reading.ruby_invalid` 的 reason。
    pub reason: Option<&'static str>,
}

/// 一份讀音（振假名語法）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ruby {
    pub text: String,
    /// 親文字在單位文字裡的範圍（純量值）。
    pub base: (usize, usize),
    /// 各段：（文字、相對開始）；只有一段時是空的。
    pub segments: Vec<(String, Option<i64>)>,
}

/// 一個單位。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unit {
    pub text: String,
    /// 音節的開始（相對於事件的開始）；第 0 個音節沒有。
    pub start: Option<i64>,
    /// 音節的長度（接續音節也算進去）。
    pub dur: i64,
    /// `\k` 系列的標籤名（`k`、`K`、`kf`、`ko`）。
    pub kind: Option<String>,
    pub ruby: Option<Ruby>,
}

/// 讀好的 Text。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Parsed {
    pub karaoke: bool,
    pub units: Vec<Unit>,
    pub notes: Vec<Note>,
    /// 除了區塊只有繪圖。
    pub drawing_only: bool,
    /// `\k` 系列的長度總和（不含第 0 個音節）。
    pub k_sum: i64,
    /// 原文的音節（第 0 個音節在最前面；模板照角色換 `\k` 用，§7.7）。
    pub syls: Vec<SylSrc>,
    /// 有 `\kt`。
    pub has_kt: bool,
    /// 每個看得到的字（繪圖以外）在 Text 裡的位元組位置。
    pub chars: Vec<usize>,
}

/// 原文的一個音節。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SylSrc {
    /// `\k` 系列的標籤名；第 0 個音節沒有。
    pub kind: Option<String>,
    /// 長度（毫秒）。
    pub dur: i64,
    /// 音節的文字（含振假名語法）。
    pub text: String,
    /// 標籤的位置：（`\` 的位置、參數的開始、參數的結束）。
    pub tag: Option<(usize, usize, usize)>,
}

#[derive(Clone, Debug, Default)]
struct Syl {
    kind: Option<String>,
    start: Option<i64>,
    dur: i64,
    text: String,
    pos: usize,
    tag: Option<(usize, usize, usize)>,
}

fn note(code: &'static str, pos: usize) -> Note {
    Note {
        code,
        pos,
        form: None,
        reason: None,
    }
}

/// `\k` 系列的參數（§3.7）：回傳（毫秒、注意事項）。
fn k_param(raw: &str, pos: usize, notes: &mut Vec<Note>) -> i64 {
    let p = raw.trim();
    if p.is_empty() {
        notes.push(note("ass.k_no_param", pos));
        return 1000;
    }
    let b = p.as_bytes();
    let mut i = usize::from(b.first() == Some(&b'-'));
    let int_start = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let int_end = i;
    let mut frac_end = i;
    if b.get(i) == Some(&b'.') {
        frac_end = i + 1;
        while frac_end < b.len() && b[frac_end].is_ascii_digit() {
            frac_end += 1;
        }
    }
    if int_end == int_start && frac_end <= int_end + 1 {
        notes.push(note("ass.k_bad_param", pos));
        return 0;
    }
    let neg = b.first() == Some(&b'-');
    let whole = p[int_start..int_end].bytes().fold(0i64, |a, d| {
        a.saturating_mul(10).saturating_add(i64::from(d - b'0'))
    });
    let frac = &p[(int_end + 1).min(frac_end)..frac_end];
    let mut ms = whole.saturating_mul(10);
    if !frac.is_empty() {
        // 小數照 libass 算（\k12.5＝125 ms），四捨五入到毫秒
        let mut f = 0i64;
        let mut pow = 1i64;
        for d in frac.bytes().take(6) {
            f = f * 10 + i64::from(d - b'0');
            pow *= 10;
        }
        // f / pow 個百分之一秒 → 毫秒（四捨五入）
        ms = ms.saturating_add((f * 20 + pow) / (2 * pow));
        notes.push(Note {
            code: "time.player_mismatch",
            pos,
            form: Some("k_fraction"),
            reason: None,
        });
    }
    if neg {
        notes.push(note("ass.k_negative", pos));
        -ms
    } else {
        ms
    }
}

/// 讀 Text。`wrap2`：檔頭的 `WrapStyle` 是 2。
pub fn parse(text: &str, wrap2: bool) -> Parsed {
    let mut out = Parsed::default();
    let mut syls: Vec<Syl> = vec![Syl::default()];
    let mut cursor = 0i64;
    let mut drawing = false;
    let mut q2 = false;
    let mut pending_kt = false;
    let mut any_text = false;
    let mut any_drawing = false;
    let b = text.as_bytes();
    let mut i = 0usize;
    let push_char =
        |syls: &mut Vec<Syl>, pending_kt: &mut bool, cursor: i64, c: char, pos: usize| {
            if *pending_kt {
                syls.push(Syl {
                    kind: None,
                    start: Some(cursor),
                    dur: 0,
                    text: String::new(),
                    pos,
                    tag: None,
                });
                *pending_kt = false;
            }
            if let Some(s) = syls.last_mut() {
                s.text.push(c);
            }
        };
    // 最後一個 `}`：在它後面的 `{` 都是文字，不必再找到結尾
    let last_close = text.rfind('}').unwrap_or(0);
    while i < text.len() {
        let c = text[i..].chars().next().unwrap_or('\u{FFFD}');
        if c == '{'
            && i < last_close
            && let Some(close) = text[i + 1..].find('}')
        {
            let content = &text[i + 1..i + 1 + close];
            let base = i + 1;
            let mut off = 0usize;
            for (k, part) in content.split('\\').enumerate() {
                let pos = base + off;
                off += part.len() + 1;
                if k == 0 {
                    continue; // 區塊裡 `\` 之前的文字是註解
                }
                let tag_pos = pos - 1;
                let name = ["kf", "K", "ko", "kt", "k"]
                    .iter()
                    .find(|n| part.starts_with(**n))
                    .copied();
                if let Some(name) = name {
                    let ms = k_param(&part[name.len()..], tag_pos, &mut out.notes);
                    out.karaoke |= name != "kt";
                    out.has_kt |= name == "kt";
                    if name == "kt" {
                        cursor = ms;
                        pending_kt = true;
                        continue;
                    }
                    out.k_sum = out.k_sum.saturating_add(ms);
                    syls.push(Syl {
                        kind: Some(name.to_string()),
                        start: Some(cursor),
                        dur: ms,
                        text: String::new(),
                        pos: tag_pos,
                        tag: Some((tag_pos, pos + name.len(), pos + part.len())),
                    });
                    cursor = cursor.saturating_add(ms);
                    pending_kt = false;
                } else if let Some(rest) = part.strip_prefix('p')
                    && !rest.is_empty()
                    && rest.trim().bytes().all(|d| d.is_ascii_digit())
                {
                    drawing = rest.trim().parse::<u32>().unwrap_or(0) >= 1;
                } else if let Some(rest) = part.strip_prefix('q')
                    && rest.trim().bytes().all(|d| d.is_ascii_digit())
                {
                    q2 = rest.trim() == "2";
                }
            }
            i += close + 2;
            continue;
        }
        if c == '\\' {
            let next = b.get(i + 1).copied();
            let mapped = match next {
                Some(b'N') => Some('\n'),
                Some(b'h') => Some('\u{00A0}'),
                Some(b'n') => Some(if wrap2 || q2 { '\n' } else { ' ' }),
                Some(b'{' | b'}') => {
                    out.notes.push(Note {
                        code: "ass.player_mismatch",
                        pos: i,
                        form: Some("brace_escape"),
                        reason: None,
                    });
                    None
                }
                _ => None,
            };
            if let Some(m) = mapped {
                if drawing {
                    any_drawing = true;
                } else {
                    any_text = true;
                    out.chars.push(i);
                    push_char(&mut syls, &mut pending_kt, cursor, m, i);
                }
                i += 2;
                continue;
            }
        }
        if drawing {
            any_drawing = true;
        } else {
            any_text = true;
            out.chars.push(i);
            push_char(&mut syls, &mut pending_kt, cursor, c, i);
        }
        i += c.len_utf8();
    }
    out.drawing_only = any_drawing && !any_text;
    out.syls = syls
        .iter()
        .map(|x| SylSrc {
            kind: x.kind.clone(),
            dur: x.dur,
            text: x.text.clone(),
            tag: x.tag,
        })
        .collect();
    if !out.karaoke {
        let t: String = syls.iter().map(|s| s.text.as_str()).collect();
        if !t.is_empty() {
            out.units.push(Unit {
                text: t,
                start: None,
                dur: 0,
                kind: None,
                ruby: None,
            });
        }
        return out;
    }
    // 卡拉 OK 行：每個有文字的音節是一個單位；振假名語法（§3.8）
    for s in syls {
        let (bar, after) = match s.text.find(['|', '｜']) {
            Some(p) => {
                let len = s.text[p..].chars().next().map_or(1, char::len_utf8);
                (Some(p), &s.text[p + len..])
            }
            None => (None, ""),
        };
        let base_part = bar.map_or(s.text.as_str(), |p| &s.text[..p]);
        let base_trim = base_part.trim_matches([' ', '\t']);
        let reading = after.trim_start_matches(['!', '<', '！']);
        // 接續音節
        if (base_trim == "#" || base_trim == "＃")
            && let Some(prev) = out.units.last_mut()
        {
            prev.dur = prev.dur.saturating_add(s.dur);
            if !reading.is_empty() {
                match &mut prev.ruby {
                    Some(r) => {
                        if r.segments.is_empty() {
                            r.segments.push((r.text.clone(), None));
                        }
                        r.segments.push((reading.to_string(), s.start));
                        r.text.push_str(reading);
                    }
                    None => {
                        if s.start != prev.start {
                            out.notes.push(note("reading.ruby_time_dropped", s.pos));
                        }
                        let n = prev.text.chars().count();
                        prev.ruby = Some(Ruby {
                            text: reading.to_string(),
                            base: (0, n),
                            segments: Vec::new(),
                        });
                    }
                }
            }
            continue;
        }
        if s.text.is_empty() {
            continue; // 空檔音節
        }
        let mut unit = Unit {
            text: s.text.clone(),
            start: s.start,
            dur: s.dur,
            kind: s.kind.clone(),
            ruby: None,
        };
        if bar.is_some() {
            if base_trim.is_empty() {
                out.notes.push(Note {
                    code: "reading.ruby_invalid",
                    pos: s.pos,
                    form: None,
                    reason: Some("base"),
                });
            } else if reading.is_empty() {
                out.notes.push(Note {
                    code: "reading.ruby_invalid",
                    pos: s.pos,
                    form: None,
                    reason: Some("reading"),
                });
                unit.text = base_part.to_string();
            } else {
                unit.text = base_part.to_string();
                let lead = base_part.chars().count()
                    - base_part.trim_start_matches([' ', '\t']).chars().count();
                let n = base_trim.chars().count();
                unit.ruby = Some(Ruby {
                    text: reading.to_string(),
                    base: (lead, lead + n),
                    segments: Vec::new(),
                });
            }
        }
        if unit.text.is_empty() {
            continue;
        }
        out.units.push(unit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn karaoke_and_escapes() {
        let p = parse("{\\an8}a{\\k50}漢{\\kf30}{\\k20}字\\Nx", false);
        assert!(p.karaoke);
        let u: Vec<(String, Option<i64>, i64)> = p
            .units
            .iter()
            .map(|u| (u.text.clone(), u.start, u.dur))
            .collect();
        assert_eq!(
            u,
            vec![
                ("a".into(), None, 0),
                ("漢".into(), Some(0), 500),
                ("字\nx".into(), Some(800), 200)
            ]
        );
        let p = parse("plain {comment}text\\h\\n", false);
        assert_eq!(p.units[0].text, "plain text\u{a0} ");
        let p = parse("{\\p1}m 0 0 l 10 10{\\p0}", false);
        assert!(p.drawing_only);
    }

    #[test]
    fn k_params_and_kt() {
        let p = parse("{\\k}a{\\k12.5}b{\\k-10}c{\\kabc}d{\\kt100}e", false);
        let codes: Vec<&str> = p.notes.iter().map(|n| n.code).collect();
        assert_eq!(
            codes,
            vec![
                "ass.k_no_param",
                "time.player_mismatch",
                "ass.k_negative",
                "ass.k_bad_param"
            ]
        );
        let starts: Vec<Option<i64>> = p.units.iter().map(|u| u.start).collect();
        assert_eq!(
            starts,
            vec![Some(0), Some(1000), Some(1125), Some(1025), Some(1000)]
        );
    }

    #[test]
    fn furigana() {
        let p = parse("{\\k50}漢字|かん{\\k30}#|じ{\\k20}＜|あ{\\k10}|x", false);
        assert_eq!(p.units[0].text, "漢字");
        let r = p.units[0].ruby.clone().expect("讀音");
        assert_eq!(r.text, "かんじ");
        assert_eq!(
            r.segments,
            vec![("かん".into(), None), ("じ".into(), Some(500))]
        );
        assert_eq!(p.units[0].dur, 800);
        assert_eq!(
            p.units[1].ruby.as_ref().map(|r| r.text.as_str()),
            Some("あ")
        );
        assert_eq!(p.units[1].text, "＜");
        assert_eq!(p.notes[0].reason, Some("base"));
    }
}
