//! 字幕格式 cue 內的多行（formats/README §10.2；authoring-conventions §6.16；§10.12 S-1）。
//!
//! 先看整份：夠多的 cue 的第二行看起來是另一種角色才拆。拆的時候，每個 cue 裡看起來是另一種角色的行
//! 暫時拆成獨立的行（單位在換行處照 ir-reference §8「分割單位」切開，換行前的時間戳留給原文當明寫結束），
//! 當開始相同的候選行參加自動分軌；拆出來卻只得到建議或認不出的行接回原位置——做法是反覆
//! 「拆 → 分析」，每一次只拆上一次有真正去處的行，直到不再改變。

use std::collections::{BTreeMap, BTreeSet};

use super::Meter;
use super::split::Exhausted;
use crate::chars::{self, Class, TextClass};
use crate::formats::read::LineOrigins;
use crate::ir::{Document, Id, Line, LineKind, Reading, Word};

use super::align;
use super::info::is_credit;
use super::text::{line_start, line_text, same_text};

/// 一個 cue 裡要拆出去的行：（原本那一行的識別碼, 行的字的範圍〔純量值，含頭不含尾〕, cue 內的順序）。
pub(crate) type Pick = (Id, (usize, usize), u32);

/// 一行裡要拆出去的一段：（字的範圍, cue 內的順序）。
type LinePick = ((usize, usize), u32);

/// cue 內的一行（照換行切開）：字的範圍與文字。
fn cue_lines(l: &Line) -> Vec<((usize, usize), String)> {
    let text: Vec<char> = line_text(l).chars().collect();
    // 讀音的範圍跨過換行時，那個換行不切
    let mut covered: BTreeSet<usize> = BTreeSet::new();
    let mut off = 0usize;
    for w in &l.words {
        let n = w.text.chars().count();
        for r in &w.readings {
            let span = usize::try_from(r.span.max(1)).unwrap_or(1);
            let from = r.base.map_or(0, |b| b.from as usize);
            let to = if span == 1 {
                r.base.map_or(n, |b| b.to as usize)
            } else {
                n + 1_000_000 // 跨單位：蓋到最後一個單位（下面夾住）
            };
            for p in off + from..(off + to).min(text.len()) {
                covered.insert(p);
            }
        }
        off += n;
    }
    let mut out = Vec::new();
    let mut s = 0usize;
    for (i, &c) in text.iter().enumerate() {
        if c == '\n' && !covered.contains(&i) {
            out.push(((s, i), text[s..i].iter().collect::<String>()));
            s = i + 1;
        }
    }
    out.push(((s, text.len()), text[s..].iter().collect::<String>()));
    // 空的、只有半形空白與 Tab 的段不算
    out.retain(|(_, t)| !t.chars().all(|c| c == ' ' || c == '\t'));
    out
}

fn neutral(text: &str) -> bool {
    chars::text_class(text).0 == TextClass::Neutral
}

/// C 看起來是另一種角色（§10.2 第 2 點）：文字類別和 F 不同、也不是中性；或對 F 對齊成功而且依據 (a) 成立。
///
/// 對齊要配置兩行字數相乘那麼大的表，所以先記帳：一對太大當作不是；總計算量或時間用完回 [`Exhausted`]。
fn other_role(f: &str, c: &str, meter: &mut Meter) -> Result<bool, Exhausted> {
    let (fc, cc) = (chars::text_class(f).0, chars::text_class(c).0);
    if cc != TextClass::Neutral && cc != fc {
        return Ok(true);
    }
    let t = align::target(&[f], &[None]);
    let cand = align::cand(c, &[]);
    if !meter.charge(t.len(), cand.len()) {
        return if meter.exhausted() {
            Err(Exhausted)
        } else {
            Ok(false)
        };
    }
    Ok(align::align(&t, &cand, meter.work_cap()).is_some_and(|a| a.a))
}

/// 整份先判斷，回傳每一行可以拆的行（§10.2 第 3、4 點）；不拆時是空的。
pub(crate) fn picks(
    doc: &Document,
    origins: &LineOrigins,
    meter: &mut Meter,
) -> Result<Vec<Pick>, Exhausted> {
    let Some(main) = doc
        .tracks
        .iter()
        .find(|t| t.role == crate::ir::TrackRole::Main)
    else {
        return Ok(Vec::new());
    };
    let mut counted = 0usize;
    let mut other = 0usize;
    let mut out = Vec::new();
    for l in &main.lines {
        if l.kind != LineKind::Lyric || line_start(l).is_none() {
            continue;
        }
        if is_credit(&line_text(l)) {
            continue;
        }
        let lines = cue_lines(l);
        let Some(fi) = lines.iter().position(|(_, t)| !neutral(t)) else {
            continue;
        };
        let f = &lines[fi].1;
        let rest: Vec<usize> = (fi + 1..lines.len())
            .filter(|&k| !neutral(&lines[k].1))
            .collect();
        let Some(&second) = rest.first() else {
            continue;
        };
        let _ = origins;
        if !same_text(f, &lines[second].1) {
            counted += 1;
            if other_role(f, &lines[second].1, meter)? {
                other += 1;
            }
        }
        for k in rest {
            let c = &lines[k].1;
            if !same_text(f, c) && other_role(f, c, meter)? {
                out.push((l.id, lines[k].0, u32::try_from(k).unwrap_or(u32::MAX)));
            }
        }
    }
    if counted >= 3 && other * 10 >= counted * 8 {
        Ok(out)
    } else {
        Ok(Vec::new())
    }
}

/// 單位的起點字、終點字（第一個、最後一個不是標點、符號、空白的字；全是的照第一個、最後一個字，IR-13）。
fn ends_of(text: &str) -> (usize, usize) {
    let ks = chars::classes(text);
    let n = ks.len();
    let first = ks.iter().position(|k| *k != Class::Neutral).unwrap_or(0);
    let last = ks
        .iter()
        .rposition(|k| *k != Class::Neutral)
        .unwrap_or(n.saturating_sub(1));
    (first, last)
}

/// 照選中的行拆一行：回傳（留下的行, 拆出來的行〔照選的順序〕）。`fresh` 發新的識別碼。
#[allow(clippy::too_many_lines)]
pub(crate) fn split_line(
    l: &Line,
    picks: &[LinePick],
    fragment: &dyn Fn(usize) -> Option<String>,
    fresh: &mut dyn FnMut() -> Id,
) -> (Line, Vec<(Line, u32)>) {
    let chars: Vec<char> = line_text(l).chars().collect();
    let n = chars.len();
    // 每個字的去處：0＝留下，k＋1＝第 k 個選中的行，usize::MAX＝丟掉（拆出去的行前面的換行）
    let mut role = vec![0usize; n];
    for (k, ((s, e), _)) in picks.iter().enumerate() {
        for r in role.iter_mut().take(*e).skip(*s) {
            *r = k + 1;
        }
        if *s > 0 && chars[*s - 1] == '\n' {
            role[*s - 1] = usize::MAX;
        } else if *e < n && chars[*e] == '\n' {
            role[*e] = usize::MAX;
        }
    }
    // 字 → 原本的單位
    let mut word_of = Vec::with_capacity(n);
    let mut word_off = Vec::with_capacity(l.words.len());
    let mut off = 0usize;
    for (wi, w) in l.words.iter().enumerate() {
        word_off.push(off);
        let m = w.text.chars().count();
        word_of.extend(std::iter::repeat_n(wi, m));
        off += m;
    }
    // 照去處切出各段單位
    let mut outs: Vec<Vec<Word>> = vec![Vec::new(); picks.len() + 1];
    // 每一段單位記下：（去處, 原本的單位, 段的字範圍）
    let mut pieces: Vec<(usize, usize, usize, usize)> = Vec::new();
    let mut i = 0usize;
    while i < n {
        let (r, w) = (role[i], word_of[i]);
        let mut j = i + 1;
        while j < n && role[j] == r && word_of[j] == w {
            j += 1;
        }
        if r != usize::MAX {
            pieces.push((r, w, i, j));
        }
        i = j;
    }
    let mut first_piece_of_word: BTreeSet<usize> = BTreeSet::new();
    // 留下的行每一段單位的字範圍（S-9 找換行前的單位用）
    let mut kept_ranges: Vec<(usize, usize)> = Vec::new();
    // 每個單位只算一次（一則字幕可能整則是一個單位、切成幾千段）
    let ends: Vec<(usize, usize)> = l.words.iter().map(|w| ends_of(&w.text)).collect();
    for &(r, w, s, e) in &pieces {
        if r == 0 {
            kept_ranges.push((s, e));
        }
        let word = &l.words[w];
        let ws = word_off[w];
        let (sc, ec) = ends[w];
        let has_start = (s..e).contains(&(ws + sc));
        let has_end = (s..e).contains(&(ws + ec));
        let text: String = chars[s..e].iter().collect();
        // 讀音：範圍整個落在這一段的才帶，位置照段調整
        let readings: Vec<Reading> = word
            .readings
            .iter()
            .filter_map(|rd| {
                if rd.span > 1 {
                    return None;
                }
                let (a, b) = rd.base.map_or((0, word.text.chars().count()), |x| {
                    (x.from as usize, x.to as usize)
                });
                let (pa, pb) = (s - ws, e - ws);
                (pa <= a && b <= pb).then(|| Reading {
                    base: if a == pa && b == pb {
                        None
                    } else {
                        Some(crate::ir::Base {
                            from: u32::try_from(a - pa).unwrap_or(0),
                            to: u32::try_from(b - pa).unwrap_or(0),
                        })
                    },
                    ..rd.clone()
                })
            })
            .collect();
        let id = if r == 0 && first_piece_of_word.insert(w) {
            word.id
        } else {
            fresh()
        };
        outs[r].push(Word {
            id,
            text,
            start: if has_start { word.start } else { None },
            end: if has_end { word.end } else { None },
            readings,
            part: word.part,
            emphasis: word.emphasis,
            format_attrs: word.format_attrs.clone(),
        });
    }
    // S-9：單位以換行開頭、換行後面是拆出來的行時，它的開始改當換行前緊接的那個單位的明寫結束
    for (k, ((s, _), _)) in picks.iter().enumerate() {
        if *s < 2 || chars[*s - 1] != '\n' {
            continue;
        }
        let w = word_of[*s - 1];
        let word = &l.words[w];
        if word_off[w] != *s - 1 || word.start.is_none() || role[*s - 2] != 0 {
            continue;
        }
        let Some(pi) = kept_ranges
            .iter()
            .position(|&(a, b)| a <= *s - 2 && *s - 2 < b)
        else {
            continue;
        };
        let Some(prev) = outs[0].get_mut(pi) else {
            continue;
        };
        if prev.end.is_some() {
            continue;
        }
        prev.end = word.start;
        if let Some(first) = outs[k + 1].first_mut()
            && first.start == word.start
        {
            first.start = None;
        }
    }
    let mut kept = l.clone();
    kept.words = std::mem::take(&mut outs[0]);
    let mut extracted = Vec::new();
    for (k, (_, order)) in picks.iter().enumerate() {
        let mut fa = l.format_attrs.clone();
        fa.retain(|key, _| {
            !(key.ends_with(".markup") || key.ends_with(".bad_timing") || key == "vtt.id")
        });
        let line = Line {
            id: fresh(),
            words: std::mem::take(&mut outs[k + 1]),
            raw: fragment(*order as usize),
            format_attrs: fa,
            pair: None,
            reading_timing: crate::ir::ReadingTiming::Shared,
            reading_end: None,
            reading_unaligned: None,
            trailing_ws: None,
            singer_prefix: None,
            ..l.clone()
        };
        extracted.push((line, *order));
    }
    (kept, extracted)
}

/// cue 的原文裡第 k 行的片段（§10.2 第 8 點；srt §4.1、webvtt §4.6）：分隔是換行（SRT 另有 `<br>`、`\N`）。
/// 片段數和 IR 文字照換行切的段數不同時 None。
pub(crate) fn fragments(l: &Line, format: &str) -> Vec<Option<String>> {
    // ASS（formats/ass §4.6）：Text 裡兩個 `\N` 之間的原文（含覆寫區塊）；沒有模板時 Text 就是文字
    if format == "ass" {
        let ir: Vec<String> = line_text(l).split('\n').map(str::to_string).collect();
        let frags: Vec<String> = match l.format_attrs.get("ass.markup") {
            Some(m) => m.split("\\N").map(str::to_string).collect(),
            None => ir.clone(),
        };
        if frags.len() != ir.len() {
            return vec![None; ir.len()];
        }
        return frags.into_iter().map(Some).collect();
    }
    let Some(raw) = &l.raw else {
        return Vec::new();
    };
    // raw 的第一行是時間行
    let Some((_, text)) = raw.split_once('\n') else {
        return Vec::new();
    };
    let mut frags: Vec<String> = Vec::new();
    for line in text.split('\n') {
        if format == "srt" {
            let mut cur = String::new();
            let mut rest = line;
            while !rest.is_empty() {
                let lower = rest.to_ascii_lowercase();
                if rest.starts_with("\\N") {
                    frags.push(std::mem::take(&mut cur));
                    rest = &rest[2..];
                } else if lower.starts_with("<br")
                    && let Some(e) = rest.find('>')
                {
                    frags.push(std::mem::take(&mut cur));
                    rest = &rest[e + 1..];
                } else {
                    let c = rest.chars().next().unwrap_or(' ');
                    cur.push(c);
                    rest = &rest[c.len_utf8()..];
                }
            }
            frags.push(cur);
        } else {
            frags.push(line.to_string());
        }
    }
    let ir: Vec<String> = line_text(l).split('\n').map(str::to_string).collect();
    if frags.len() != ir.len() {
        return vec![None; ir.len()];
    }
    frags.into_iter().map(Some).collect()
}

/// 拆過的文件：拆出來的行（新識別碼 → 原本那一行）。
#[derive(Clone, Debug, Default)]
pub(crate) struct Split {
    /// 拆出來的行 → 原本那一行。
    pub from: BTreeMap<Id, Id>,
    /// （原本那一行, cue 內的順序）→ 拆出來的行。
    pub made: BTreeMap<(Id, u32), Id>,
}

/// 照選中的行拆整份（`origins` 跟著加上拆出來的行：原檔行號照 cue，cue 內的順序照行）。
pub(crate) fn apply_picks(doc: &mut Document, origins: &mut LineOrigins, picks: &[Pick]) -> Split {
    let mut split = Split::default();
    let Some(ti) = doc
        .tracks
        .iter()
        .position(|t| t.role == crate::ir::TrackRole::Main)
    else {
        return split;
    };
    let format = doc
        .source
        .as_ref()
        .map(|s| s.format.clone())
        .unwrap_or_default();
    let mut by_line: BTreeMap<Id, Vec<LinePick>> = BTreeMap::new();
    for (id, range, order) in picks {
        by_line.entry(*id).or_default().push((*range, *order));
    }
    let mut next = doc.next_id.get();
    let mut fresh = || {
        let id = Id::new(next).unwrap_or_else(|| unreachable!());
        next = next.saturating_add(1);
        id
    };
    let old = std::mem::take(&mut doc.tracks[ti].lines);
    let mut lines = Vec::with_capacity(old.len());
    for l in old {
        match by_line.get(&l.id) {
            Some(p) => {
                // 片段照 cue 內的行序（含空的段）：用 IR 文字照換行切的段序
                let frags = fragments(&l, &format);
                // 每一段的範圍 → 第幾段；一則只掃一次
                let mut seg: BTreeMap<(usize, usize), usize> = BTreeMap::new();
                let (mut s, mut n) = (0usize, 0usize);
                for c in line_text(&l).chars() {
                    if c == '\n' {
                        let k = seg.len();
                        seg.insert((s, n), k);
                        s = n + 1;
                    }
                    n += 1;
                }
                let k = seg.len();
                seg.insert((s, n), k);
                let ranges = cue_lines(&l);
                let seg_of = |order: usize| -> Option<String> {
                    let k = *seg.get(&ranges.get(order)?.0)?;
                    frags.get(k).cloned().flatten()
                };
                let (kept, ex) = split_line(&l, p, &seg_of, &mut fresh);
                let src = origins.order.get(&l.id).map_or(u32::MAX, |o| o.0);
                lines.push(kept);
                for (x, order) in ex {
                    origins.order.insert(x.id, (src, order));
                    split.from.insert(x.id, l.id);
                    split.made.insert((l.id, order), x.id);
                    lines.push(x);
                }
            }
            None => lines.push(l),
        }
    }
    doc.tracks[ti].lines = lines;
    doc.next_id = Id::new(next).unwrap_or(doc.next_id);
    split
}
