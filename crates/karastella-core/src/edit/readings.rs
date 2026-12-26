//! 讀音跟著切分與改字走（design/tap-flow §5.1 的「其他跟著走的資料」；ir-reference §4.7、§8「讀音的時間」、§12 IR-6）。
//!
//! - 每份讀音先換成它在整行文字裡蓋到的範圍（純量值索引，[`collect`]）；切法或文字改了之後，照新的單位重新掛上
//!   （[`attach`]）：掛在範圍開頭所在的單位，跨到範圍結尾所在的單位（`span`），親文字範圍照新的單位重算，整個單位剛好
//!   蓋滿時不存 `base`。讀音的文字與逐字時間（segments）不動——逐字時間跟著各自的假名。
//! - **分割**：讀音跨過分割點時預設「整份讀音跨兩段」（不切讀音，tap-flow §5.2 的選項之一）；也可以照你在分割對話框選的
//!   讀音分割點切開（[`cut_across`]）：各段假名的時間跟著假名，切在一段中間時後半沒有時間。共用主行的行裡，後面幾段的
//!   第一個假名本來有時間的話沒有地方放（單位的開始屬於主行）：照你選的改成獨立（預設，不丟）或丟掉（ir-reference §8）。
//! - **合併**（假名行時間共用主行的行）：後一個單位的讀音變成從單位中間開始，它原本隱含的第一段時間（後一個單位的開始）
//!   寫成讀音自己的時間（ir-reference §8）；讀音沒有逐字時間時建一段整份的。
//! - 掛不上的（範圍跨了單位又碰到別的讀音、或原本在單位中間、存了第一段時間的讀音變成從新單位的第一個字開始——那個時間
//!   沒有地方放），回 [`Conflict`]：指令照舊不做並說明。

use crate::ir::{Base, Line, Ms, Reading, ReadingTiming, Segment, Word};

/// 放在整行文字上的一份讀音。
#[derive(Clone, Debug)]
pub struct Placed {
    pub reading: Reading,
    /// 蓋到的範圍（整行文字的純量值索引，含頭不含尾）
    pub from: usize,
    pub to: usize,
    /// 讀音原本從它所屬單位的第一個字開始（第一段的時間是那個單位的開始，不存）
    pub at_unit_start: bool,
    /// 它所屬單位存下來的開始（第一個單位沒有時用行頭）
    pub owner_start: Option<Ms>,
}

/// 掛不上。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Conflict;

/// 讀音的文字換掉幾個字（取代）：哪一個單位的（整行假名是 None）、改前、改後（空的＝整份拿掉）、跟著不見的時間。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadingChange {
    pub unit: Option<usize>,
    pub before: String,
    pub after: String,
    pub times: Vec<Ms>,
}

/// 讀音裡的一處換成別的：第幾份讀音（單位的讀音從 1 起照順序，最後是整行假名）、從第幾個字到第幾個字（純量值）、換成什麼。
pub type ReadingSpot<'a> = (usize, usize, usize, &'a str);

/// 讀音文字裡的幾處換成別的（`spots` 照前後順序、互不重疊）。新的字放在第一個被換到的段，其他段與它們的時間照舊；
/// 整段都被換掉就拿掉、它的時間算丟掉。換完是空的：整份讀音拿掉。
pub fn replace_in_line(line: &mut Line, spots: &[ReadingSpot<'_>]) -> Vec<ReadingChange> {
    let mut out = Vec::new();
    let mut nth = 1;
    let of =
        |n: usize| -> Vec<ReadingSpot<'_>> { spots.iter().filter(|s| s.0 == n).copied().collect() };
    for (i, w) in line.words.iter_mut().enumerate() {
        w.readings.retain_mut(|r| {
            let here = of(nth);
            nth += 1;
            if here.is_empty() {
                return true;
            }
            let before = r.text.clone();
            let times = replace_text(&mut r.text, &mut r.segments, &here);
            if r.text != before {
                out.push(ReadingChange {
                    unit: Some(i),
                    before,
                    after: r.text.clone(),
                    times,
                });
            }
            !r.text.is_empty()
        });
    }
    let here = of(nth);
    if let Some(u) = line.reading_unaligned.as_mut().filter(|_| !here.is_empty()) {
        let before = u.text.clone();
        let times = replace_text(&mut u.text, &mut u.segments, &here);
        if u.text != before {
            out.push(ReadingChange {
                unit: None,
                before,
                after: u.text.clone(),
                times,
            });
        }
        if u.text.is_empty() {
            line.reading_unaligned = None;
        }
    }
    out
}

/// 一份讀音裡的幾處（從後面往前換，前面的位置不受影響）；回傳不見的時間。
fn replace_text(
    text: &mut String,
    segments: &mut Vec<Segment>,
    spots: &[ReadingSpot<'_>],
) -> Vec<Ms> {
    let mut lost = Vec::new();
    for &(_, start, end, with) in spots.iter().rev() {
        if segments.is_empty() {
            let c: Vec<char> = text.chars().collect();
            let (a, b) = (start.min(c.len()), end.clamp(start.min(c.len()), c.len()));
            *text = c[..a].iter().collect::<String>() + with + &c[b..].iter().collect::<String>();
            continue;
        }
        // 第一段沒有自己的時間（就是單位的開始）：它不見時，下一段接著當第一段，也不存時間
        let implied = segments.first().is_some_and(|s| s.start.is_none());
        let (mut at, mut placed) = (0, false);
        segments.retain_mut(|s| {
            let c: Vec<char> = s.text.chars().collect();
            let (a, b) = (at, at + c.len());
            at = b;
            if start >= b || end <= a {
                return true;
            }
            let (lo, hi) = (start.max(a) - a, end.min(b) - a);
            let mut t: String = c[..lo].iter().collect();
            if !placed {
                t.push_str(with);
                placed = true;
            }
            t.extend(&c[hi..]);
            if t.is_empty() {
                lost.extend(s.start);
                return false;
            }
            s.text = t;
            true
        });
        if implied && let Some(first) = segments.first_mut() {
            lost.extend(first.start.take());
        }
        *text = segments.iter().map(|s| s.text.as_str()).collect();
    }
    lost
}

/// 每個單位在整行文字裡的範圍（純量值索引）。
#[must_use]
pub fn unit_spans(words: &[Word]) -> Vec<(usize, usize)> {
    let mut at = 0;
    words
        .iter()
        .map(|w| {
            let n = w.text.chars().count();
            let r = (at, at + n);
            at += n;
            r
        })
        .collect()
}

fn idx(v: u32) -> usize {
    usize::try_from(v).unwrap_or(usize::MAX)
}

/// 一行裡每份讀音放在整行文字上的範圍。
#[must_use]
pub fn collect(line: &Line) -> Vec<Placed> {
    let spans = unit_spans(&line.words);
    let mut out = Vec::new();
    for (k, w) in line.words.iter().enumerate() {
        for r in &w.readings {
            let span = idx(r.span.max(1));
            let last = (k + span - 1).min(spans.len().saturating_sub(1));
            let (from, to) = match r.base {
                Some(b) => (spans[k].0 + idx(b.from), spans[last].0 + idx(b.to)),
                None => (spans[k].0, spans[last].1),
            };
            out.push(Placed {
                reading: r.clone(),
                from,
                to: to.max(from + 1),
                at_unit_start: from == spans[k].0,
                owner_start: w.start.or(if k == 0 { line.start } else { None }),
            });
        }
    }
    out
}

/// 把讀音照新的單位掛回去（`words` 的讀音先清掉）。`timing`：這一行的假名行時間。
pub fn attach(
    words: &mut [Word],
    placed: Vec<Placed>,
    timing: ReadingTiming,
) -> Result<(), Conflict> {
    for w in words.iter_mut() {
        w.readings.clear();
    }
    if placed.is_empty() {
        return Ok(());
    }
    let spans = unit_spans(words);
    // 每個單位被哪幾份讀音蓋到（跨單位的讀音蓋到的單位不能另有讀音，§4.7）
    let mut covered: Vec<usize> = vec![0; words.len()];
    let mut multi: Vec<bool> = vec![false; words.len()];
    let mut out: Vec<(usize, Reading)> = Vec::new();
    for p in placed {
        let a = spans
            .iter()
            .position(|s| s.0 <= p.from && p.from < s.1)
            .ok_or(Conflict)?;
        let b = spans
            .iter()
            .position(|s| s.0 < p.to && p.to <= s.1)
            .ok_or(Conflict)?;
        if b < a {
            return Err(Conflict);
        }
        let mut r = p.reading;
        r.span = u32::try_from(b - a + 1).map_err(|_| Conflict)?;
        let rel_from = p.from - spans[a].0;
        let rel_to = p.to - spans[b].0;
        r.base = if rel_from == 0 && p.to == spans[b].1 {
            None
        } else {
            Some(Base {
                from: u32::try_from(rel_from).map_err(|_| Conflict)?,
                to: u32::try_from(rel_to).map_err(|_| Conflict)?,
            })
        };
        if timing == ReadingTiming::Shared {
            let now_at_start = rel_from == 0;
            match (p.at_unit_start, now_at_start) {
                (true, false) => {
                    // 合併：第一段原本隱含的時間（原本那個單位的開始）寫成讀音自己的時間
                    if let Some(t) = p.owner_start {
                        match r.segments.first_mut() {
                            Some(s) if s.start.is_none() => s.start = Some(t),
                            Some(_) => {}
                            None => {
                                r.segments = vec![Segment {
                                    text: r.text.clone(),
                                    start: Some(t),
                                }];
                            }
                        }
                    }
                }
                // 原本在單位中間、存了第一段時間：新單位的開始屬於主行，沒有地方放
                (false, true) if r.segments.first().is_some_and(|s| s.start.is_some()) => {
                    return Err(Conflict);
                }
                _ => {}
            }
        }
        for k in a..=b {
            covered[k] += 1;
            if b > a {
                multi[k] = true;
            }
        }
        out.push((a, r));
    }
    if (0..words.len()).any(|k| multi[k] && covered[k] > 1) {
        return Err(Conflict);
    }
    for (a, r) in out {
        words[a].readings.push(r);
    }
    Ok(())
}

/// 切讀音時丟掉的時間：（它掛上的單位的位置, 讀音文字, 時間）。
pub type CutLoss = (usize, String, Vec<Ms>);

/// 分割單位時切讀音：`line` 的讀音已經照「整份讀音跨兩段」掛好；`first`..=`last` 是分出來的單位。找出唯一一份跨過
/// 它們之間邊界的讀音，照 `cuts`（讀音文字裡的純量值位置，每個跨到的邊界一個，由小到大）切成各段。`keep`：共用的行裡
/// 後面幾段的第一個假名本來有時間時，true＝把這一行改成獨立（不丟），false＝丟掉（回傳丟掉的）。
pub fn cut_across(
    line: &mut Line,
    first: usize,
    last: usize,
    cuts: &[usize],
    keep: bool,
) -> Result<Vec<CutLoss>, Conflict> {
    let spans = unit_spans(&line.words);
    let bounds: Vec<usize> = (first + 1..=last.min(spans.len().saturating_sub(1)))
        .map(|k| spans[k].0)
        .collect();
    cut_at(line, &bounds, cuts, keep)
}

/// 照指定的邊界（整行文字裡的位置，都是單位的開頭）切開唯一一份跨過它們的讀音（分割單位、分割行共用；IR-6）。
/// 規則同 [`cut_across`]。
pub fn cut_at(
    line: &mut Line,
    bounds: &[usize],
    cuts: &[usize],
    keep: bool,
) -> Result<Vec<CutLoss>, Conflict> {
    let spans = unit_spans(&line.words);
    let first = 0usize;
    let crossing = |p: &Placed| bounds.iter().any(|&b| p.from < b && b < p.to);
    let placed = collect(line);
    if placed.iter().filter(|p| crossing(p)).count() != 1 {
        return Err(Conflict);
    }
    let p = placed
        .iter()
        .find(|p| crossing(p))
        .cloned()
        .ok_or(Conflict)?;
    let inner: Vec<usize> = bounds
        .iter()
        .copied()
        .filter(|&b| p.from < b && b < p.to)
        .collect();
    let chars: Vec<char> = p.reading.text.chars().collect();
    let n = chars.len();
    if cuts.len() != inner.len()
        || cuts.windows(2).any(|w| w[0] >= w[1])
        || cuts.first().is_some_and(|&c| c == 0)
        || cuts.last().is_some_and(|&c| c >= n)
    {
        return Err(Conflict);
    }
    // 原本的段：（在讀音文字裡的開頭, 文字長度, 開始）
    let mut segs: Vec<(usize, usize, Option<Ms>)> = Vec::new();
    let mut at = 0;
    for s in &p.reading.segments {
        let len = s.text.chars().count();
        segs.push((at, len, s.start));
        at += len;
    }
    let pieces = |segs: &[(usize, usize, Option<Ms>)], a: usize, b: usize| -> Vec<Segment> {
        let mut out: Vec<Segment> = Vec::new();
        for &(s0, len, start) in segs {
            let (x, y) = (s0.max(a), (s0 + len).min(b));
            if x >= y {
                continue;
            }
            out.push(Segment {
                text: chars[x..y].iter().collect(),
                start: if x == s0 { start } else { None },
            });
        }
        out
    };
    let shared = line.reading_timing == ReadingTiming::Shared;
    let mut edges = vec![0];
    edges.extend_from_slice(cuts);
    edges.push(n);
    let mut ranges = vec![p.from];
    ranges.extend_from_slice(&inner);
    ranges.push(p.to);
    // 後面幾段的第一個假名本來有時間：沒有地方放
    let stranded = shared
        && (1..edges.len() - 1).any(|j| {
            segs.iter()
                .any(|&(s0, _, st)| s0 == edges[j] && st.is_some())
        });
    let mut timing = line.reading_timing;
    if stranded && keep {
        line.reading_timing = ReadingTiming::Independent;
        crate::recognize::first_times(line, |_, _| true);
        timing = ReadingTiming::Independent;
    }
    let mut placed = collect(line);
    let pi = placed
        .iter()
        .position(|q| q.from == p.from && q.to == p.to && q.reading.text == p.reading.text)
        .ok_or(Conflict)?;
    let orig = placed.remove(pi);
    // 改成獨立後第一段可能已經寫成實際的值：段的開始照改過的那一份
    segs.clear();
    let mut at = 0;
    for s in &orig.reading.segments {
        let len = s.text.chars().count();
        segs.push((at, len, s.start));
        at += len;
    }
    let mut lost: Vec<CutLoss> = Vec::new();
    for j in 0..edges.len() - 1 {
        let mut segments = pieces(&segs, edges[j], edges[j + 1]);
        if j > 0
            && timing == ReadingTiming::Shared
            && let Some(head) = segments.first_mut()
            && let Some(t) = head.start.take()
        {
            let word = spans.iter().position(|s| s.0 == ranges[j]).unwrap_or(first);
            lost.push((
                word,
                chars[edges[j]..edges[j + 1]].iter().collect(),
                vec![t],
            ));
        }
        if segments.iter().all(|s| s.start.is_none()) {
            segments.clear();
        }
        placed.push(Placed {
            reading: Reading {
                text: chars[edges[j]..edges[j + 1]].iter().collect(),
                base: None,
                span: 1,
                segments,
            },
            from: ranges[j],
            to: ranges[j + 1],
            at_unit_start: if j == 0 { orig.at_unit_start } else { true },
            owner_start: if j == 0 { orig.owner_start } else { None },
        });
    }
    placed.sort_by_key(|q| q.from);
    attach(&mut line.words, placed, timing)?;
    Ok(lost)
}

/// 跨過 `bound`（整行文字裡的位置）的那一份讀音：（掛在第幾個單位, 讀音）。
#[must_use]
pub fn crossing(line: &Line, bound: usize) -> Option<(usize, Reading)> {
    let spans = unit_spans(&line.words);
    collect(line)
        .into_iter()
        .find(|p| p.from < bound && bound < p.to)
        .map(|p| {
            let k = spans
                .iter()
                .position(|s| s.0 <= p.from && p.from < s.1)
                .unwrap_or(0);
            (k, p.reading)
        })
}

/// 刪掉被跨到的單位時可以拆開的讀音（IR-6）：`new_text` 剛好是把 `line` 裡連續的整個單位
/// 拿掉、其他字都沒變，而且拿掉的單位在一份跨單位讀音的頭或尾（那份讀音還蓋到別的單位）時，回
/// （讀音的邊界——拿掉的與留下的單位之間在整行文字裡的位置, 那一份讀音, 拿掉的是頭？）。其他情況 None（照舊丟掉並列出）。
#[must_use]
pub fn deletion_cut(line: &Line, new_text: &str) -> Option<(usize, Reading, bool)> {
    let spans = unit_spans(&line.words);
    let old: Vec<char> = line.words.iter().flat_map(|w| w.text.chars()).collect();
    let new: Vec<char> = new_text.chars().collect();
    if new.len() >= old.len() {
        return None;
    }
    let cut = old.len() - new.len();
    // 拿掉的連續範圍：前面相同的字數
    let pre = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    // 從某一個單位的開頭起、剛好是整個單位的範圍才算；前面相同的字裡可能也有拿掉的單位的字（重複字），往前找
    let candidates = (0..spans.len()).filter(|&i| spans[i].0 <= pre);
    for i in candidates.rev() {
        let s = spans[i].0;
        let Some(j) = (i..spans.len()).find(|&j| spans[j].1 - s == cut) else {
            continue;
        };
        let e = spans[j].1;
        if old[..s] != new[..s] || old[e..] != new[s..] {
            continue;
        }
        let placed = collect(line);
        let hit: Vec<&Placed> = placed.iter().filter(|p| p.from < e && s < p.to).collect();
        if hit.len() != 1 {
            return None;
        }
        let p = hit[0];
        return if p.from == s && p.to > e {
            Some((e, p.reading.clone(), true))
        } else if p.to == e && p.from < s {
            Some((s, p.reading.clone(), false))
        } else {
            None
        };
    }
    None
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::ir::Id;

    fn word(id: u32, text: &str, start: Option<u32>) -> Word {
        let mut w = Word::new(Id::new(id).unwrap(), text);
        w.start = start.and_then(Ms::new);
        w
    }

    fn reading(text: &str, base: Option<(u32, u32)>, segs: &[(&str, Option<u32>)]) -> Reading {
        Reading {
            text: text.into(),
            base: base.map(|(from, to)| Base { from, to }),
            span: 1,
            segments: segs
                .iter()
                .map(|(t, s)| Segment {
                    text: (*t).into(),
                    start: s.and_then(Ms::new),
                })
                .collect(),
        }
    }

    #[test]
    fn split_keeps_the_reading_across_both_pieces() {
        // 「漢字」一個單位、讀音「かんじ」整個單位；切成「漢」「字」→ 讀音跨兩段
        let mut l = Line::new(Id::new(1).unwrap());
        let mut w = word(2, "漢字", Some(1000));
        w.readings.push(reading(
            "かんじ",
            None,
            &[("かん", None), ("じ", Some(1300))],
        ));
        l.words = vec![w];
        let placed = collect(&l);
        let mut words = vec![word(2, "漢", Some(1000)), word(3, "字", None)];
        attach(&mut words, placed, ReadingTiming::Shared).unwrap();
        let r = &words[0].readings[0];
        assert_eq!((r.span, r.base), (2, None));
        assert_eq!(r.segments[1].start.map(Ms::get), Some(1300));
        assert!(words[1].readings.is_empty());
    }

    #[test]
    fn merge_writes_the_implicit_first_time() {
        let mut l = Line::new(Id::new(1).unwrap());
        let mut a = word(2, "漢", Some(1000));
        a.readings.push(reading("かん", None, &[]));
        let mut b = word(3, "字", Some(1400));
        b.readings.push(reading("じ", None, &[]));
        l.words = vec![a, b];
        let placed = collect(&l);
        let mut words = vec![word(2, "漢字", Some(1000))];
        attach(&mut words, placed.clone(), ReadingTiming::Shared).unwrap();
        let rs = &words[0].readings;
        assert_eq!(rs.len(), 2);
        assert_eq!(rs[0].base, Some(Base { from: 0, to: 1 }));
        assert!(rs[0].segments.is_empty());
        // 後一份：從單位中間開始，原本隱含的 1.400 寫成自己的時間
        assert_eq!(rs[1].base, Some(Base { from: 1, to: 2 }));
        assert_eq!(rs[1].segments[0].start.map(Ms::get), Some(1400));
        // 假名行獨立：不改
        let mut words = vec![word(2, "漢字", Some(1000))];
        attach(&mut words, placed, ReadingTiming::Independent).unwrap();
        assert!(words[0].readings[1].segments.is_empty());
    }

    #[test]
    fn conflicts_are_refused() {
        // 跨兩個單位的讀音，後一個單位另有讀音
        let mut l = Line::new(Id::new(1).unwrap());
        let mut a = word(2, "漢字", None);
        a.readings.push(reading("かんじ", None, &[]));
        let mut b = word(3, "語", None);
        b.readings.push(reading("ご", None, &[]));
        l.words = vec![a, b];
        let placed = collect(&l);
        // 「漢」「字語」：「かんじ」跨兩段，「字語」又有「ご」
        let mut words = vec![word(2, "漢", None), word(4, "字語", None)];
        assert_eq!(
            attach(&mut words, placed, ReadingTiming::Shared),
            Err(Conflict)
        );
        // 單位中間、存了第一段時間的讀音變成新單位的開頭
        let mut l = Line::new(Id::new(1).unwrap());
        let mut a = word(2, "あ漢", Some(1000));
        a.readings
            .push(reading("かん", Some((1, 2)), &[("かん", Some(1200))]));
        l.words = vec![a];
        let placed = collect(&l);
        let mut words = vec![word(2, "あ", Some(1000)), word(5, "漢", None)];
        assert_eq!(
            attach(&mut words, placed, ReadingTiming::Shared),
            Err(Conflict)
        );
    }

    #[test]
    fn cut_across_splits_the_reading_and_handles_stranded_times() {
        // 「漢字」切成「漢」「字」、讀音「かんじ」照「かん｜じ」切；「じ」在 1.3 秒
        let make = || {
            let mut l = Line::new(Id::new(1).unwrap());
            let mut w = word(2, "漢字", Some(1000));
            w.readings.push(reading(
                "かんじ",
                None,
                &[("かん", None), ("じ", Some(1300))],
            ));
            l.words = vec![w];
            let placed = collect(&l);
            l.words = vec![word(2, "漢", Some(1000)), word(3, "字", None)];
            attach(&mut l.words, placed, ReadingTiming::Shared).unwrap();
            l
        };
        // 共用的行、選改成獨立：不丟，「じ」的時間留著，第一段補寫單位的開始
        let mut l = make();
        let lost = cut_across(&mut l, 0, 1, &[2], true).unwrap();
        assert!(lost.is_empty());
        assert_eq!(l.reading_timing, ReadingTiming::Independent);
        assert_eq!(l.words[0].readings[0].text, "かん");
        assert_eq!(l.words[0].readings[0].segments[0].start, Ms::new(1000));
        assert_eq!(l.words[1].readings[0].text, "じ");
        assert_eq!(l.words[1].readings[0].segments[0].start, Ms::new(1300));
        // 選丟掉：模式不變，丟的列出
        let mut l = make();
        let lost = cut_across(&mut l, 0, 1, &[2], false).unwrap();
        assert_eq!(lost, [(1, "じ".to_string(), vec![Ms::new(1300).unwrap()])]);
        assert_eq!(l.reading_timing, ReadingTiming::Shared);
        assert!(l.words[1].readings[0].segments.is_empty());
        // 切在一段中間（「か｜んじ」）：後半沒有時間，不算丟
        let mut l = make();
        let lost = cut_across(&mut l, 0, 1, &[1], false).unwrap();
        assert!(lost.is_empty());
        assert_eq!(
            (
                l.words[0].readings[0].text.as_str(),
                l.words[1].readings[0].text.as_str()
            ),
            ("か", "んじ")
        );
        // 分割點的個數不合
        let mut l = make();
        assert_eq!(
            cut_across(&mut l, 0, 1, &[1, 2], true).unwrap_err(),
            Conflict
        );
    }
}
