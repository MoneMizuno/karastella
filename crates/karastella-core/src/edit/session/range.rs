//! 範圍選取（studio-ui §1.9「選取與鍵盤」：選取只在同一條軌裡）與作用在範圍上的時間動作
//! （在錨點間自動均分：segmentation-and-tap §4、design/dialogs §8；清除時間）。
//!
//! - 範圍＝錨點（`Selection.anchor`）到目前的站之間的單位，照軌裡的順序（＝歌詞表的列序）；行頭算那一行的第一個
//!   單位、行尾算最後一個單位。錨點和目前的站在同一條軌；換軌的選取（點另一條軌、↑／↓ 移到別的軌）就不是範圍。
//! - Shift＋方向鍵延伸（↑／↓ 只在同一條軌的行之間）、Shift＋點選延伸到那一站、全選＝這條軌的全部行。
//! - **在錨點間自動均分**：範圍裡、以及緊接在範圍前後有存下來的時間的站是錨點（行頭算第一個單位的錨點；範圍前面
//!   最近的、範圍後面第一個——下一個單位、明寫的行尾，或下一行的開始）；兩個錨點之間沒有時間的單位照個數均分。
//!   預設只補沒有時間的（既有的時間標籤不自動更改）；`overwrite` 時範圍裡第一個以外的單位全部重新均分，被覆寫的列出來。
//!   錨點本身逆序（後面的不晚於前面的）的那一段不補。
//! - **清除時間**（範圍）：範圍裡單位的開始與明寫的結束；範圍蓋到一行的第一個單位時連行頭，蓋到最後一個單位時連行尾。

use super::{ChangeSet, Move, Session};
use crate::edit::seg::Loss;
use crate::edit::selection::{Selection, Station};
use crate::ir::{Id, Line, LineKind, Ms};

/// 正規化的範圍：同一條軌、（行索引, 單位索引）從前到後，兩端都含。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelRange {
    pub track: Id,
    pub start: (usize, usize),
    pub end: (usize, usize),
}

/// 範圍裡每一行：（行 id, 第一個與最後一個單位；沒有單位的行是 None）。
pub type RangeLines = Vec<(Id, Option<(usize, usize)>)>;

/// 範圍的時間動作的結果：（軌 id, 改了的行［改之前, 改之後］, 被覆寫或清掉的時間）。
type RangeTimes = (Id, Vec<(Line, Line)>, Vec<Loss>);

/// 清掉一行裡這一段的時間：單位的開始與明寫的結束；蓋到第一個單位連行頭、最後一個單位連行尾；沒有單位的行清行頭與行尾。
fn clear_span(out: &mut Line, span: Option<(usize, usize)>, losses: &mut Vec<Loss>) {
    let Some((lo, hi)) = span else {
        // 沒有單位的行：行頭、行尾
        for (v, end) in [(out.start, false), (out.end, true)] {
            if let Some(value) = v {
                losses.push(Loss {
                    word: out.id,
                    text: String::new(),
                    end,
                    value,
                });
            }
        }
        out.start = None;
        out.end = None;
        return;
    };
    let n = out.words.len();
    if lo == 0 {
        out.start = None;
    }
    if hi + 1 == n {
        out.end = None;
    }
    for w in &mut out.words[lo..=hi.min(n.saturating_sub(1))] {
        w.start = None;
        w.end = None;
    }
}

fn unit_of(line: &Line, st: Station) -> usize {
    match st {
        Station::Unit(i) => i.min(line.words.len().saturating_sub(1)),
        Station::End => line.words.len().saturating_sub(1),
        _ => 0,
    }
}

impl Session {
    /// 目前的範圍；沒有錨點、或錨點就是目前的站時 None。
    #[must_use]
    pub fn range(&self) -> Option<SelRange> {
        self.range_of(&self.selection)
    }

    /// 某個選取的範圍（多段選取的每一段也用它，multisel）。
    pub(super) fn range_of(&self, sel: &Selection) -> Option<SelRange> {
        let (t, l) = sel.line?;
        let (al, ast) = sel.anchor?;
        let (ti, li) = self.locate(t, l)?;
        let ai = self.doc.tracks[ti].lines.iter().position(|x| x.id == al)?;
        let lines = &self.doc.tracks[ti].lines;
        let a = (ai, unit_of(&lines[ai], ast));
        let b = (li, unit_of(&lines[li], sel.station));
        if a == b && (al, ast) == (l, sel.station) {
            return None;
        }
        let (start, end) = if a <= b { (a, b) } else { (b, a) };
        Some(SelRange {
            track: t,
            start,
            end,
        })
    }

    /// 範圍裡每一行（行 id, 第一個單位, 最後一個單位；沒有單位的行是 None）。
    #[must_use]
    pub fn range_lines(&self) -> Option<(Id, RangeLines)> {
        let r = self.range()?;
        Some((r.track, self.lines_in(&r)?))
    }

    /// 一個範圍裡每一行。
    pub(super) fn lines_in(&self, r: &SelRange) -> Option<RangeLines> {
        let ti = self.doc.tracks.iter().position(|x| x.id == r.track)?;
        let lines = &self.doc.tracks[ti].lines;
        let mut out = Vec::new();
        for (li, l) in lines.iter().enumerate().take(r.end.0 + 1).skip(r.start.0) {
            if l.kind != LineKind::Lyric {
                continue;
            }
            let n = l.words.len();
            let lo = if li == r.start.0 { r.start.1 } else { 0 };
            let hi = if li == r.end.0 {
                r.end.1
            } else {
                n.saturating_sub(1)
            };
            // 沒有單位的行：None（不能先算 n - 1）
            let span = if n == 0 {
                None
            } else {
                Some((lo.min(n - 1), hi.min(n - 1)))
            };
            out.push((l.id, span));
        }
        Some(out)
    }

    /// Shift＋方向鍵：延伸範圍（studio-ui §1.9；只在同一條軌裡）。
    pub fn extend_selection(&mut self, dir: Move) -> ChangeSet {
        let before = self.selection;
        let Some((t, l)) = before.line else {
            return self.move_selection(dir);
        };
        let anchor = before.anchor.unwrap_or((l, before.station));
        let next = match dir {
            Move::Left | Move::Right => {
                self.step_selection(dir);
                self.selection
            }
            Move::Up | Move::Down => {
                let Some((ti, li)) = self.locate(t, l) else {
                    return self.move_selection_noop();
                };
                let lines = &self.doc.tracks[ti].lines;
                let found = if dir == Move::Up {
                    (0..li).rev().find(|&k| lines[k].kind == LineKind::Lyric)
                } else {
                    (li + 1..lines.len()).find(|&k| lines[k].kind == LineKind::Lyric)
                };
                match found {
                    Some(k) => {
                        let n = lines[k].words.len();
                        let st = match before.station {
                            Station::Unit(u) if n > 0 => Station::Unit(u.min(n - 1)),
                            Station::Unit(_) => Station::Head,
                            s => s,
                        };
                        Selection::at(t, lines[k].id, st)
                    }
                    None => before,
                }
            }
        };
        self.selection = if next.line.map(|x| x.0) == Some(t) {
            Selection {
                anchor: Some(anchor),
                ..next
            }
        } else {
            before
        };
        // 延伸到別的段上面：接成一段
        self.join_segments();
        self.change_set(Vec::new(), false)
    }

    /// Shift＋點選：從目前的錨點（沒有時是目前的站）延伸到 `to`；另一條軌時只選那一站。
    pub fn select_to(&mut self, to: Selection) -> ChangeSet {
        let before = self.selection;
        match (before.line, to.line) {
            (Some((t, l)), Some((t2, _))) if t == t2 => {
                let anchor = before.anchor.unwrap_or((l, before.station));
                self.set_selection(to);
                self.selection.anchor = Some(anchor);
            }
            // 換到別條軌：只選那一站，其他段收掉（留著的話，選回原本那一站時會自己回來）
            _ => {
                self.clear_segments();
                self.set_selection(to);
            }
        }
        // 延伸到別的段上面：接成一段
        self.join_segments();
        self.change_set(Vec::new(), false)
    }

    /// 全選：目前這條軌的全部行（沒有選取時是主軌）。
    pub fn select_all_in_track(&mut self) -> ChangeSet {
        let track = self
            .selection
            .line
            .map(|x| x.0)
            .or_else(|| self.doc.main_track().map(|t| t.id));
        let Some(ti) = track.and_then(|t| self.doc.tracks.iter().position(|x| x.id == t)) else {
            return self.move_selection_noop();
        };
        let tr = &self.doc.tracks[ti];
        let lyric: Vec<&Line> = tr
            .lines
            .iter()
            .filter(|l| l.kind == LineKind::Lyric)
            .collect();
        if let (Some(first), Some(last)) = (lyric.first(), lyric.last()) {
            let end = if last.words.is_empty() {
                Station::Head
            } else {
                Station::Unit(last.words.len() - 1)
            };
            self.selection = Selection {
                anchor: Some((first.id, Station::Head)),
                ..Selection::at(tr.id, last.id, end)
            };
            self.clear_segments();
        }
        self.change_set(Vec::new(), false)
    }

    /// 範圍的時間動作：回傳（改了的行 [改之前, 改之後], 被覆寫或清掉的時間）。`distribute`：None＝清除時間；
    /// Some(overwrite)＝自動均分。範圍是 None 時用目前的站那一行（單一的站）。
    pub(super) fn range_times(&self, distribute: Option<bool>) -> Option<RangeTimes> {
        // 多段選取的清除時間：每一段照順序清在同一份副本上（同一行有兩段時兩段都清，中間不動）
        if distribute.is_none()
            && let Some((track, segs)) = self.segment_spans()
        {
            let ti = self.doc.tracks.iter().position(|x| x.id == track)?;
            let lines = &self.doc.tracks[ti].lines;
            let mut after: std::collections::BTreeMap<usize, Line> =
                std::collections::BTreeMap::new();
            let mut losses = Vec::new();
            for (id, span) in segs.iter().flatten() {
                let Some(k) = lines.iter().position(|l| l.id == *id) else {
                    continue;
                };
                let out = after.entry(k).or_insert_with(|| lines[k].clone());
                clear_span(out, *span, &mut losses);
            }
            let changed = after
                .into_iter()
                .map(|(k, a)| (lines[k].clone(), a))
                .filter(|(b, a)| b != a)
                .collect();
            return Some((track, changed, losses));
        }
        let (track, spans) = self.range_lines().or_else(|| {
            let (t, l) = self.selection.line?;
            let (ti, li) = self.locate(t, l)?;
            let line = &self.doc.tracks[ti].lines[li];
            let n = line.words.len();
            let u = unit_of(line, self.selection.station);
            Some((t, vec![(l, (n > 0).then_some((u, u)))]))
        })?;
        let ti = self.doc.tracks.iter().position(|x| x.id == track)?;
        let lines = &self.doc.tracks[ti].lines;
        let idx: Vec<usize> = spans
            .iter()
            .filter_map(|(id, _)| lines.iter().position(|l| l.id == *id))
            .collect();
        let mut after: Vec<Line> = idx.iter().map(|&i| lines[i].clone()).collect();
        let mut losses = Vec::new();
        match distribute {
            None => {
                for (span, out) in spans.iter().map(|x| x.1).zip(after.iter_mut()) {
                    clear_span(out, span, &mut losses);
                }
            }
            Some(overwrite) => {
                // 時間點：範圍裡的每個單位（第一個單位沒有開始時借行頭），照順序
                let mut slots: Vec<(usize, usize)> = Vec::new();
                for (k, (_, span)) in spans.iter().enumerate() {
                    if let Some((lo, hi)) = *span {
                        for u in lo..=hi {
                            slots.push((k, u));
                        }
                    }
                }
                if slots.is_empty() {
                    return None;
                }
                let time_of = |ls: &[Line], (k, u): (usize, usize)| -> Option<Ms> {
                    let l = &ls[k];
                    l.words[u].start.or(if u == 0 { l.start } else { None })
                };
                // 範圍前面的錨點：第一個時間點自己有時間就是它；否則往前找同一行前面的單位、行頭，再往前一行
                let (k0, u0) = slots[0];
                let first_line = idx[k0];
                let before_anchor: Option<Ms> = time_of(&after, slots[0]).or_else(|| {
                    let l = &lines[first_line];
                    (0..u0)
                        .rev()
                        .find_map(|u| l.words[u].start)
                        .or(l.start)
                        .or_else(|| {
                            (0..first_line).rev().find_map(|i| {
                                let p = &lines[i];
                                (p.kind == LineKind::Lyric).then_some(())?;
                                p.end
                                    .or_else(|| p.words.iter().rev().find_map(|w| w.start))
                                    .or(p.start)
                            })
                        })
                });
                // 範圍後面的錨點：同一行下一個單位、明寫的行尾，或下一行的開始
                let (kl, ul) = *slots.last().unwrap_or(&(0, 0));
                let last_line = idx[kl];
                let l = &lines[last_line];
                let after_anchor: Option<Ms> = (ul + 1..l.words.len())
                    .find_map(|u| l.words[u].start)
                    .or(l.end)
                    .or_else(|| {
                        (last_line + 1..lines.len()).find_map(|i| {
                            let n = &lines[i];
                            (n.kind == LineKind::Lyric).then_some(())?;
                            n.start.or_else(|| n.words.iter().find_map(|w| w.start))
                        })
                    });
                // 錨點清單（時間點的位置, 時間）；第一個時間點沒有自己的時間時，前面的錨點放在 -1
                let mut anchors: Vec<(isize, Ms)> = Vec::new();
                let own0 = time_of(&after, slots[0]);
                match (own0, before_anchor) {
                    (Some(v), _) => anchors.push((0, v)),
                    (None, Some(v)) => anchors.push((-1, v)),
                    (None, None) => return Some((track, Vec::new(), Vec::new())),
                }
                if !overwrite {
                    for (p, &s) in slots.iter().enumerate().skip(1) {
                        if let Some(v) = time_of(&after, s) {
                            anchors.push((isize::try_from(p).unwrap_or(0), v));
                        }
                    }
                } else {
                    for &(k, u) in slots.iter().skip(1) {
                        if let Some(v) = after[k].words[u].start {
                            losses.push(Loss {
                                word: after[k].words[u].id,
                                text: after[k].words[u].text.clone(),
                                end: false,
                                value: v,
                            });
                        }
                    }
                }
                let Some(end_v) = after_anchor else {
                    return Some((track, Vec::new(), Vec::new()));
                };
                anchors.push((isize::try_from(slots.len()).unwrap_or(0), end_v));
                for w in anchors.windows(2) {
                    let ((pa, ta), (pb, tb)) = (w[0], w[1]);
                    if tb.get() <= ta.get() || pb - pa < 2 {
                        continue;
                    }
                    let steps = i64::try_from(pb - pa).unwrap_or(1);
                    for p in pa + 1..pb {
                        let Ok(pu) = usize::try_from(p) else { continue };
                        let (k, u) = slots[pu];
                        let v = i64::from(ta.get())
                            + (i64::from(tb.get()) - i64::from(ta.get()))
                                * i64::try_from(p - pa).unwrap_or(0)
                                / steps;
                        let w = &mut after[k].words[u];
                        if overwrite || w.start.is_none() {
                            w.start = u32::try_from(v).ok().and_then(Ms::new);
                        }
                    }
                }
            }
        }
        let changed: Vec<(Line, Line)> = idx
            .iter()
            .zip(after)
            .filter(|(i, a)| lines[**i] != *a)
            .map(|(i, a)| (lines[*i].clone(), a))
            .collect();
        Some((track, changed, losses))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::edit::open::{OpenRequest, open_lyrics};
    use crate::edit::session::SegAction;
    use crate::plugins::host::{Host, NoCalls};
    use crate::segment::Rules;
    use crate::settings::Settings;

    fn session(text: &str) -> Session {
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let opened = open_lyrics(
            &host,
            &Settings::default(),
            &OpenRequest {
                bytes: text.as_bytes().to_vec(),
                ext: "lrc".into(),
                ..OpenRequest::default()
            },
        )
        .unwrap();
        Session::from_opened(opened, text.as_bytes().to_vec())
    }

    fn select(s: &mut Session, k: usize, st: Station) {
        let t = s.document().main_track().unwrap();
        let sel = Selection::at(t.id, t.lines[k].id, st);
        s.select(sel);
    }

    fn starts(s: &Session, k: usize) -> Vec<Option<u32>> {
        s.document().main_track().unwrap().lines[k]
            .words
            .iter()
            .map(|w| w.start.map(Ms::get))
            .collect()
    }

    #[test]
    fn shift_arrows_extend_within_the_track() {
        let mut s = session(
            "[00:01.00]<00:01.00>あ<00:01.20>い<00:01.40>う\n[00:03.00]<00:03.00>え<00:03.20>お\n",
        );
        select(&mut s, 0, Station::Unit(0));
        assert!(s.range().is_none());
        s.extend_selection(Move::Right);
        s.extend_selection(Move::Right);
        let r = s.range().unwrap();
        assert_eq!((r.start, r.end), ((0, 0), (0, 2)));
        // ↓：下一行，同一個單位序號（超出時最後一個）
        s.extend_selection(Move::Down);
        let (_, spans) = s.range_lines().unwrap();
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[1].1, Some((0, 1)));
        // 往回延伸到錨點前面：範圍照前後排
        select(&mut s, 1, Station::Unit(1));
        s.extend_selection(Move::Up);
        let r = s.range().unwrap();
        assert_eq!((r.start, r.end), ((0, 1), (1, 1)));
        // 不按 Shift 移動：範圍取消
        s.move_selection(Move::Left);
        assert!(s.range().is_none());
        // 全選這條軌
        s.select_all_in_track();
        let r = s.range().unwrap();
        assert_eq!((r.start, r.end), ((0, 0), (1, 1)));
    }

    #[test]
    fn distribute_fills_only_missing_times_between_anchors() {
        // 1.000 有時間、中間兩個沒有、下一個 2.000；行尾 2.500
        let mut s = session("[00:01.00]<00:01.00>あ い う <00:02.00>え<00:02.50>\n");
        // 讀進來時「い」「う」是一個單位（空白附著）：重切成四個
        select(&mut s, 0, Station::Unit(0));
        let p = s
            .seg_plan(
                SegAction::Reseg {
                    all: false,
                    include_manual: true,
                },
                &Rules::default(),
            )
            .unwrap();
        s.seg_commit(p.revision).unwrap();
        assert_eq!(starts(&s, 0), vec![Some(1000), None, None, Some(2000)]);
        select(&mut s, 0, Station::Unit(0));
        s.extend_selection(Move::Right);
        s.extend_selection(Move::Right);
        let plan = s
            .seg_plan(
                SegAction::Distribute { overwrite: false },
                &Rules::default(),
            )
            .unwrap();
        assert!(!plan.needs_review);
        s.seg_commit(plan.revision).unwrap();
        // 1000 → 2000 之間兩個：1333、1666
        assert_eq!(
            starts(&s, 0),
            vec![Some(1000), Some(1333), Some(1666), Some(2000)]
        );
        // 整行重新均分（範圍蓋到最後一個單位）：後面的錨點是行尾 2.500；「え」的 2.000 被覆寫、列出來
        select(&mut s, 0, Station::Unit(0));
        s.extend_selection(Move::Right);
        s.extend_selection(Move::Right);
        s.extend_selection(Move::Right);
        let plan = s
            .seg_plan(SegAction::Distribute { overwrite: true }, &Rules::default())
            .unwrap();
        assert!(plan.needs_review && plan.losses() == 3);
        s.seg_commit(plan.revision).unwrap();
        assert_eq!(
            starts(&s, 0),
            vec![Some(1000), Some(1375), Some(1750), Some(2125)]
        );
        s.undo().unwrap();
        assert_eq!(
            starts(&s, 0),
            vec![Some(1000), Some(1333), Some(1666), Some(2000)]
        );
    }

    #[test]
    fn clear_range_and_merge_range() {
        let mut s = session("[00:01.00]<00:01.00>あ<00:01.30>い<00:01.60>う<00:02.00>\n");
        select(&mut s, 0, Station::Unit(1));
        s.extend_selection(Move::Right);
        // 合併範圍裡的單位：「い」「う」→ 一個（う的時間丟 → 先給你看）
        let plan = s
            .seg_plan(SegAction::MergeRange, &Rules::default())
            .unwrap();
        assert!(plan.needs_review);
        s.seg_commit(plan.revision).unwrap();
        let texts: Vec<String> = s.document().main_track().unwrap().lines[0]
            .words
            .iter()
            .map(|w| w.text.clone())
            .collect();
        assert_eq!(texts, ["あ", "いう"]);
        // 清除範圍（整行）：連行頭、行尾
        s.select_all_in_track();
        let plan = s
            .seg_plan(SegAction::ClearRange, &Rules::default())
            .unwrap();
        s.seg_commit(plan.revision).unwrap();
        let l = &s.document().main_track().unwrap().lines[0];
        assert!(l.start.is_none() && l.end.is_none() && l.words.iter().all(|w| w.start.is_none()));
        s.undo().unwrap();
        assert!(s.document().main_track().unwrap().lines[0].start.is_some());
    }
}
