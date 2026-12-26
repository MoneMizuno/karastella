//! 時間軸的視圖（studio-ui §1.9、editor-design §2）：軌道（列）與看得到的單位方塊。
//!
//! - 軌道的順序：主歌詞，之後每條顯示中的同時歌詞軌，再來是翻譯與羅馬字軌（照文件裡的順序）。讀音列在
//!   讀音的顯示做好時加上。
//! - 主歌詞與同時歌詞軌一個單位一塊（可以拖曳邊界）；翻譯、羅馬字軌一行一塊
//!   （拖左緣改行頭、右緣改行尾；行頭是借主歌詞的，拖了就有自己的）。
//! - 時間一律是有效時間（ir-reference §5.1），開始與結束照 §5.2 推算（含上限）。推不出開始的單位不畫。
//! - **子列**：同一條軌裡兩行的時間重疊時（含同時開始的行），重疊的行分到不同的子列（studio-ui §1.9）；
//!   照開始時間依序放進最上面一條空著的子列，整首算一次，捲動時不會跳。

use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap};

use crate::ir::{Document, Id, Line, LineKind, Track, TrackRole};
use crate::time::{TimeContext, TimeIndex, TrackTimes};

/// 一條軌道。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lane {
    pub track: Id,
    /// 在 `doc.tracks` 裡的位置（畫面用它查軌名）
    pub index: usize,
    pub role: TrackRole,
    /// 這條軌有幾條子列（至少 1）
    pub sub_rows: usize,
}

/// 一塊方塊。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    /// 第幾條軌道（[`lanes`] 的順序）
    pub lane: usize,
    pub sub: usize,
    pub track: Id,
    pub line: Id,
    /// 第幾個單位；一行一塊（翻譯、羅馬字）時 None
    pub unit: Option<usize>,
    pub start: i64,
    /// 不早於 `start`
    pub end: i64,
    pub text: String,
    /// 開始是自己存的（不是借行頭、借配對的主歌詞行）
    pub own_start: bool,
    /// 結束是明寫的（自己的結束；最後一個單位另含行尾），可以拖
    pub own_end: bool,
    /// 明寫的結束是這個單位自己的（行中的停頓）：拖右緣改它，不是行尾
    pub unit_end: bool,
}

/// 時間軸要顯示哪些軌。
#[derive(Clone, Debug)]
pub struct LaneOptions<'a> {
    /// 「檢視 ▸ 顯示同時歌詞軌／顯示翻譯軌」取消勾選的軌
    pub hidden: &'a BTreeSet<Id>,
    /// 「檢視 ▸ 時間軸 ▸ 顯示軌道」：只在時間軸上收起
    pub simultaneous: bool,
    pub translation: bool,
    pub ctx: TimeContext,
}

fn shown(t: &Track, o: &LaneOptions) -> bool {
    match t.role {
        TrackRole::Main => true,
        TrackRole::Simultaneous => o.simultaneous && !o.hidden.contains(&t.id),
        TrackRole::Translation | TrackRole::Romanization => {
            o.translation && !o.hidden.contains(&t.id)
        }
    }
}

/// 軌道的順序：主軌、同時歌詞軌、翻譯與羅馬字軌。
fn lane_tracks<'d>(doc: &'d Document, o: &LaneOptions) -> Vec<(usize, &'d Track)> {
    let rank = |r: TrackRole| match r {
        TrackRole::Main => 0,
        TrackRole::Simultaneous => 1,
        TrackRole::Translation | TrackRole::Romanization => 2,
    };
    let mut v: Vec<(usize, &Track)> = doc
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| shown(t, o))
        .collect();
    v.sort_by_key(|(i, t)| (rank(t.role), *i));
    v
}

/// 一行的（有效開始, 有效結束, 子列）；畫不出來的行是 None。
type LineRow = Option<(i64, i64, usize)>;

/// 一條軌每一行的位置與子列數。
fn line_rows(times: &TrackTimes, track: &Track) -> (Vec<LineRow>, usize) {
    let mut spans: Vec<Option<(i64, i64)>> = Vec::with_capacity(track.lines.len());
    for (li, l) in track.lines.iter().enumerate() {
        spans.push(
            drawable(l)
                .then(|| {
                    let s = times.line_start(li)?;
                    let e = times.line_end(li).unwrap_or(s).max(s);
                    Some((s, e))
                })
                .flatten(),
        );
    }
    pack(&spans)
}

/// 照開始時間依序放進最上面一條空著的子列，回傳每一行的位置與子列數。
fn pack(spans: &[Option<(i64, i64)>]) -> (Vec<LineRow>, usize) {
    let mut order: Vec<usize> = (0..spans.len()).filter(|&i| spans[i].is_some()).collect();
    order.sort_by_key(|&i| (spans[i].map_or(0, |s| s.0), i));
    // 還佔著的子列（結束較早的先出來）與空出來的子列。開始時間只會往後，空出來的在被用掉之前一直是空的
    let mut busy: BinaryHeap<Reverse<(i64, usize)>> = BinaryHeap::new();
    let mut free: BTreeSet<usize> = BTreeSet::new();
    let mut rows = 0;
    let mut out = vec![None; spans.len()];
    for i in order {
        let Some((s, e)) = spans[i] else { continue };
        while let Some(&Reverse((end, k))) = busy.peek()
            && end <= s
        {
            busy.pop();
            free.insert(k);
        }
        let sub = free.pop_first().unwrap_or_else(|| {
            rows += 1;
            rows - 1
        });
        // 同時開始的兩行一定分開：要求嚴格晚於前一行的開始（零長度的行也佔一格）
        busy.push(Reverse((e.max(s + 1), sub)));
        out[i] = Some((s, e, sub));
    }
    (out, rows.max(1))
}

fn drawable(l: &Line) -> bool {
    l.kind == LineKind::Lyric && !l.words.is_empty()
}

/// 時間軸的軌道。
pub fn lanes(doc: &Document, o: &LaneOptions) -> Vec<Lane> {
    let by_time = TimeIndex::new(doc);
    lane_tracks(doc, o)
        .into_iter()
        .map(|(index, t)| {
            let times = TrackTimes::new(doc, t, o.ctx).indexed(&by_time);
            Lane {
                track: t.id,
                index,
                role: t.role,
                sub_rows: line_rows(&times, t).1,
            }
        })
        .collect()
}

/// 和 `[t0, t1)` 有交集的方塊（照軌道、行、單位的順序）。
pub fn spans(doc: &Document, t0: i64, t1: i64, o: &LaneOptions) -> Vec<Span> {
    let mut out = Vec::new();
    let by_time = TimeIndex::new(doc);
    for (lane, (_, t)) in lane_tracks(doc, o).into_iter().enumerate() {
        let times = TrackTimes::new(doc, t, o.ctx).indexed(&by_time);
        let (rows, _) = line_rows(&times, t);
        let per_line = matches!(t.role, TrackRole::Translation | TrackRole::Romanization);
        for (li, l) in t.lines.iter().enumerate() {
            let Some((ls, le, sub)) = rows[li] else {
                continue;
            };
            if le.max(ls + 1) <= t0 || ls >= t1 {
                continue;
            }
            if per_line {
                out.push(Span {
                    lane,
                    sub,
                    track: t.id,
                    line: l.id,
                    unit: None,
                    start: ls,
                    end: le,
                    text: l.words.iter().map(|w| w.text.as_str()).collect(),
                    own_start: l.start.is_some() || l.words.iter().any(|w| w.start.is_some()),
                    own_end: l.end.is_some(),
                    unit_end: false,
                });
                continue;
            }
            let last = l.words.len() - 1;
            for (wi, w) in l.words.iter().enumerate() {
                let Some(s) = times.word_start(li, wi) else {
                    continue;
                };
                let e = times.word_end(li, wi).unwrap_or(s).max(s);
                if e.max(s + 1) <= t0 || s >= t1 {
                    continue;
                }
                let next_has_start =
                    (wi + 1..l.words.len()).any(|k| times.word_start(li, k).is_some());
                out.push(Span {
                    lane,
                    sub,
                    track: t.id,
                    line: l.id,
                    unit: Some(wi),
                    start: s,
                    end: e,
                    text: w.text.clone(),
                    own_start: w.start.is_some(),
                    own_end: w.end.is_some() || (wi == last && !next_has_start && l.end.is_some()),
                    unit_end: w.end.is_some(),
                });
            }
        }
    }
    out
}

/// 讀音列的一塊（studio-ui §1.1、§1.9：主軌與同時歌詞軌下面的讀音列）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadingSpan {
    pub track: Id,
    pub line: Id,
    /// 讀音掛在第幾個單位；整行對不齊的假名（`reading_unaligned`）是 None
    pub unit: Option<usize>,
    pub start: i64,
    pub end: i64,
    pub text: String,
    /// 這一塊開頭那一段讀音是照全假名打點的第幾站（點它選到那一段、拖它改那一段的時間）。
    /// 整行對不齊的假名是 None
    pub kana: Option<usize>,
}

/// 和 `[t0, t1)` 有交集的讀音方塊：主軌與顯示中的同時歌詞軌。一份讀音一塊（橫跨它的親文字單位）；讀音段有自己的開始時
/// （假名行時間獨立、或讀進來就有逐字時間）照段切開，每段到下一段的開始為止（最後一段到親文字的結束）。
pub fn reading_spans(doc: &Document, t0: i64, t1: i64, o: &LaneOptions) -> Vec<ReadingSpan> {
    let mut out = Vec::new();
    let by_time = TimeIndex::new(doc);
    for (_, t) in lane_tracks(doc, o) {
        if !matches!(t.role, TrackRole::Main | TrackRole::Simultaneous) {
            continue;
        }
        let times = TrackTimes::new(doc, t, o.ctx).indexed(&by_time);
        let mut push = |line: Id,
                        unit: Option<usize>,
                        start: i64,
                        end: i64,
                        text: String,
                        kana: Option<usize>| {
            let end = end.max(start);
            if end.max(start + 1) > t0 && start < t1 {
                out.push(ReadingSpan {
                    track: t.id,
                    line,
                    unit,
                    start,
                    end,
                    text,
                    kana,
                });
            }
        };
        for (li, l) in t.lines.iter().enumerate() {
            let stops = if l.words.iter().any(|w| !w.readings.is_empty()) {
                crate::edit::actions::kana_stops(l)
            } else {
                Vec::new()
            };
            for (wi, w) in l.words.iter().enumerate() {
                for (ri, r) in w.readings.iter().enumerate() {
                    let last = (wi + r.span.max(1) as usize - 1).min(l.words.len() - 1);
                    let Some(s) = times.word_start(li, wi) else {
                        continue;
                    };
                    let e = times.word_end(li, last).unwrap_or(s);
                    let timed: Vec<(usize, i64)> = r
                        .segments
                        .iter()
                        .enumerate()
                        .filter_map(|(k, seg)| seg.start.map(|x| (k, times.eff(x))))
                        .collect();
                    if timed.is_empty() {
                        let kana = crate::edit::actions::kana_stop_of(&stops, wi, ri, None);
                        push(l.id, Some(wi), s, e, r.text.clone(), kana);
                        continue;
                    }
                    // 有時間的段：每段到下一個有時間的段為止；沒有時間的段併進前一段
                    for (n, &(k, start)) in timed.iter().enumerate() {
                        let (next_k, end) = timed
                            .get(n + 1)
                            .map_or((r.segments.len(), e), |&(k2, x)| (k2, x));
                        let text: String = r.segments[k..next_k]
                            .iter()
                            .map(|x| x.text.as_str())
                            .collect();
                        let kana = crate::edit::actions::kana_stop_of(&stops, wi, ri, Some(k));
                        push(l.id, Some(wi), start, end, text, kana);
                    }
                }
            }
            if let Some(u) = &l.reading_unaligned
                && let (Some(s), Some(e)) = (times.line_start(li), times.line_end(li))
            {
                push(l.id, None, s, e, u.text.clone(), None);
            }
        }
    }
    out
}

/// 有時間的範圍（最早的開始、最晚的結束）：沒有音檔時「整首符合視窗」用。
pub fn extent(doc: &Document, o: &LaneOptions) -> Option<(i64, i64)> {
    let mut lo: Option<i64> = None;
    let mut hi: Option<i64> = None;
    let by_time = TimeIndex::new(doc);
    for (_, t) in lane_tracks(doc, o) {
        let times = TrackTimes::new(doc, t, o.ctx).indexed(&by_time);
        for (s, e, _) in line_rows(&times, t).0.into_iter().flatten() {
            lo = Some(lo.map_or(s, |v| v.min(s)));
            hi = Some(hi.map_or(e, |v| v.max(e)));
        }
    }
    lo.zip(hi)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::formats::read::ReadOptions;
    use crate::formats::{FormatId, lrc_read};

    fn doc(text: &str) -> Document {
        lrc_read::read(text.as_bytes(), FormatId::A2, &ReadOptions::default())
            .unwrap()
            .document
    }

    fn opts(hidden: &BTreeSet<Id>) -> LaneOptions<'_> {
        LaneOptions {
            hidden,
            simultaneous: true,
            translation: true,
            ctx: TimeContext::with_audio(60_000),
        }
    }

    #[test]
    fn reading_spans_cover_the_base_units_and_split_timed_segments() {
        use crate::ir::{Ms, Reading, Segment};
        let mut d = doc("[00:01.00]<00:01.00>漢<00:01.50>字<00:02.00>
");
        let words = &mut d.tracks[0].lines[0].words;
        words[0].readings = vec![Reading {
            text: "かん".into(),
            base: None,
            span: 1,
            segments: vec![
                Segment {
                    text: "か".into(),
                    start: Ms::new(1000),
                },
                Segment {
                    text: "ん".into(),
                    start: Ms::new(1200),
                },
            ],
        }];
        words[1].readings = vec![Reading {
            text: "じ".into(),
            base: None,
            span: 1,
            segments: Vec::new(),
        }];
        let h = BTreeSet::new();
        let got: Vec<_> = reading_spans(&d, 0, 60_000, &opts(&h))
            .into_iter()
            .map(|x| (x.unit, x.start, x.end, x.text, x.kana))
            .collect();
        // 站序：か＝0、ん＝1、じ＝2（照全假名打點的站）
        assert_eq!(
            got,
            vec![
                (Some(0), 1000, 1200, "か".to_string(), Some(0)),
                (Some(0), 1200, 1500, "ん".to_string(), Some(1)),
                (Some(1), 1500, 2000, "じ".to_string(), Some(2)),
            ]
        );
        assert!(reading_spans(&d, 2500, 3000, &opts(&h)).is_empty());
    }

    #[test]
    fn units_get_effective_times_and_edges() {
        let d = doc("[00:01.00]<00:01.00>a<00:01.50>b<00:02.00>\n[00:03.00]c\n");
        let h = BTreeSet::new();
        let s = spans(&d, 0, 60_000, &opts(&h));
        let got: Vec<(Option<usize>, i64, i64, bool, bool)> = s
            .iter()
            .map(|x| (x.unit, x.start, x.end, x.own_start, x.own_end))
            .collect();
        // 第二行只有行頭：單位借行頭、結束推到曲長並套上限（5 秒）
        assert_eq!(
            got,
            vec![
                (Some(0), 1000, 1500, true, false),
                (Some(1), 1500, 2000, true, true),
                (Some(0), 3000, 8000, false, false),
            ]
        );
        assert_eq!(extent(&d, &opts(&h)), Some((1000, 8000)));
        // 只取看得到的
        let s = spans(&d, 1600, 2500, &opts(&h));
        assert_eq!(s.iter().map(|x| x.unit).collect::<Vec<_>>(), vec![Some(1)]);
    }

    /// 行中的停頓：單位有自己的結束，右緣拖的是它；最後一個單位沒有自己的結束時，右緣是行尾。
    #[test]
    fn a_unit_with_its_own_end_says_so() {
        let mut d = doc("[00:01.00]<00:01.00>a<00:02.00>b<00:03.00>\n");
        d.tracks[0].lines[0].words[0].end = crate::ir::Ms::new(1500);
        let h = BTreeSet::new();
        let got: Vec<_> = spans(&d, 0, 60_000, &opts(&h))
            .iter()
            .map(|x| (x.unit, x.end, x.own_end, x.unit_end))
            .collect();
        assert_eq!(
            got,
            [(Some(0), 1500, true, true), (Some(1), 3000, true, false)]
        );
    }

    #[test]
    fn overlapping_lines_go_to_sub_rows() {
        // 同時開始的兩行，和一行晚開始但蓋到前一行的
        let d = doc(
            "[00:01.00]<00:01.00>a<00:03.00>\n[00:01.00]<00:01.00>b<00:02.00>\n[00:02.50]<00:02.50>c<00:04.00>\n[00:05.00]<00:05.00>d<00:06.00>\n",
        );
        let h = BTreeSet::new();
        let l = lanes(&d, &opts(&h));
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].sub_rows, 2);
        let s = spans(&d, 0, 60_000, &opts(&h));
        let subs: Vec<(String, usize)> = s.iter().map(|x| (x.text.clone(), x.sub)).collect();
        assert_eq!(
            subs,
            vec![
                ("a".into(), 0),
                ("b".into(), 1),
                ("c".into(), 1),
                ("d".into(), 0)
            ]
        );
    }

    #[test]
    fn hidden_and_collapsed_tracks_are_left_out() {
        let mut d = doc("[00:01.00]<00:01.00>a<00:02.00>\n");
        let main = d.tracks[0].clone();
        let mut sim = main.clone();
        sim.id = Id::new(900).unwrap();
        sim.role = TrackRole::Simultaneous;
        let mut tr = main.clone();
        tr.id = Id::new(901).unwrap();
        tr.role = TrackRole::Translation;
        // 翻譯排在文件的前面，軌道仍然照種類排
        d.tracks = vec![main, tr, sim];
        let h = BTreeSet::new();
        let roles = |o: &LaneOptions| lanes(&d, o).iter().map(|l| l.role).collect::<Vec<_>>();
        assert_eq!(
            roles(&opts(&h)),
            vec![
                TrackRole::Main,
                TrackRole::Simultaneous,
                TrackRole::Translation
            ]
        );
        let hidden: BTreeSet<Id> = [Id::new(900).unwrap()].into();
        assert_eq!(
            roles(&opts(&hidden)),
            vec![TrackRole::Main, TrackRole::Translation]
        );
        let mut o = opts(&h);
        o.translation = false;
        assert_eq!(roles(&o), vec![TrackRole::Main, TrackRole::Simultaneous]);
        // 翻譯一行一塊
        let s = spans(&d, 0, 10_000, &opts(&h));
        assert!(
            s.iter()
                .any(|x| x.lane == 2 && x.unit.is_none() && x.text == "a")
        );
    }

    /// 分子列：和「從最上面一條開始找第一條空著的」逐條找的結果一樣（同時開始、零長度、沒有時間的行都有）。
    #[test]
    fn packing_takes_the_first_free_row() {
        let mut x = 0x9E37_79B9_7F4A_7C15_u64;
        let mut rnd = |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            i64::try_from(x % n).unwrap()
        };
        for round in 0..400 {
            let spans: Vec<Option<(i64, i64)>> = (0..round % 40)
                .map(|_| {
                    let s = rnd(12);
                    (rnd(6) != 0).then(|| (s, s + rnd(7)))
                })
                .collect();
            let mut order: Vec<usize> = (0..spans.len()).filter(|&i| spans[i].is_some()).collect();
            order.sort_by_key(|&i| (spans[i].unwrap().0, i));
            let mut ends: Vec<i64> = Vec::new();
            let mut want: Vec<LineRow> = vec![None; spans.len()];
            for i in order {
                let (s, e) = spans[i].unwrap();
                let k = ends.iter().position(|&end| end <= s).unwrap_or(ends.len());
                if k == ends.len() {
                    ends.push(0);
                }
                ends[k] = e.max(s + 1);
                want[i] = Some((s, e, k));
            }
            assert_eq!(pack(&spans), (want, ends.len().max(1)), "{spans:?}");
        }
    }
}
