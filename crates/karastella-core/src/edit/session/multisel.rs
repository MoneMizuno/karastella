//! 不連續的多段選取（studio-ui §1.9；design/time-clipboard.md §4.4）。
//!
//! - **加選**：Ctrl＋點選（[`Session::add_segment`]）把目前的選取（範圍或一站）收進「其他段」、另起一段；點在已選的段裡＝取消那一段。
//! - **Ctrl＋拖曳**（[`Session::drag_segment`]）：一律加一段，起點落在已選的段裡也一樣（按下時取消的那一段放回來）。
//!   仍只在同一條軌：加選別條軌時改成只選那一站。
//! - **重疊的段當場接成一段**（`join_segments`）：同一個單位只在一段裡，平移、縮放不會做兩遍；全部接成一片時就是一般的
//!   範圍，之後刪除、合併、延伸都照那一片。拖曳中每次移動都從按下時的選取重新算，拖回來時原本的段還在。
//! - **哪時候還算多段**：其他段記著「目前這一段是從哪一站起的頭」；之後只是延伸這一段（錨點還是那一站）就保留，
//!   一般的點選或移動（錨點換了）就不再算多段。復原、重做之後回到一段（time-clipboard §4.4 定稿）。
//! - 沒有錨點的一站當作一段：選在行頭或行尾＝那一整行（歌詞表點行號），選在單位上＝那一個單位。
//! - 支援多段的指令自己取 [`Session::segment_spans`]（整段平移、比例縮放、清除時間、複製時間、特殊貼上、標註）；
//!   其他指令照舊只看目前這一段，畫面端照 [`Session::segment_count`] 停用。

use super::range::RangeLines;
use super::{ChangeSet, Session};
use crate::edit::selection::{Selection, Station};
use crate::ir::{Id, LineKind};

/// 剛才 Ctrl＋點選取消掉的段。
#[derive(Clone, Debug)]
pub(super) struct Cancelled {
    /// 點的那一站
    at: Selection,
    /// 取消之前的（目前的選取, 其他段, 其他段的起頭）
    before: State,
    /// 取消之後的選取（之後又動過的話就不放回來）
    after: Selection,
}

/// 目前的選取與其他段（目前的選取, 其他段, 其他段的起頭）。
type State = (Selection, Vec<Selection>, Option<(Id, Station)>);

/// 接起來的一片：蓋到的行，與由哪幾段接成的。
type Joined = (RangeLines, Vec<usize>);

/// 進行中的 Ctrl＋拖曳。
#[derive(Clone, Debug)]
pub(super) struct SegmentDrag {
    /// 從哪一站拖起
    from: (Option<(Id, Id)>, Station),
    /// 按下時的選取
    before: State,
    /// 上一次移動之後的選取：不一樣了就是中間動過別的，不算同一次拖曳
    after: State,
}

impl Session {
    /// 一個選取（範圍或一站）蓋到的行：（軌 id, 每一行的 (行 id, 第一個與最後一個單位)），照軌裡的順序。
    pub(super) fn lines_of(&self, sel: &Selection) -> Option<(Id, RangeLines)> {
        let (t, l) = sel.line?;
        if let Some(r) = self.range_of(sel) {
            return Some((t, self.lines_in(&r)?));
        }
        let (ti, li) = self.locate(t, l)?;
        let line = &self.doc.tracks[ti].lines[li];
        if line.kind != LineKind::Lyric {
            return None;
        }
        let n = line.words.len();
        let span = match sel.station {
            // 超出單位數的（行改短了）：最後一個，不當成整行
            Station::Unit(i) if n > 0 => Some((i.min(n - 1), i.min(n - 1))),
            _ if n > 0 => Some((0, n - 1)),
            _ => None,
        };
        Some((t, vec![(l, span)]))
    }

    /// 目前這一段起頭的那一站（錨點；沒有錨點時是目前的站）。
    fn segment_key(&self) -> Option<(Id, Station)> {
        let (_, l) = self.selection.line?;
        Some(self.selection.anchor.unwrap_or((l, self.selection.station)))
    }

    /// 多段還有效：有其他段、目前這一段還是同一個起頭、全部在同一條軌。
    fn segments_valid(&self) -> bool {
        let Some((t, _)) = self.selection.line else {
            return false;
        };
        !self.extra_segments.is_empty()
            && self.extra_key.is_some()
            && self.extra_key == self.segment_key()
            && self
                .extra_segments
                .iter()
                .all(|s| s.line.is_some_and(|x| x.0 == t))
    }

    /// 選了幾段（不是多段時是 1；沒有選取時是 0）。
    #[must_use]
    pub fn segment_count(&self) -> usize {
        if self.selection.line.is_none() {
            0
        } else if self.segments_valid() {
            self.extra_segments.len() + 1
        } else {
            1
        }
    }

    /// 多段時每一段蓋到的行（照軌裡的先後排）；不是多段時 None。
    #[must_use]
    pub fn segment_spans(&self) -> Option<(Id, Vec<RangeLines>)> {
        let (track, mut segs) = self.joined()?;
        Some((track, segs.drain(..).map(|(lines, _)| lines).collect()))
    }

    fn segment_state(&self) -> State {
        (self.selection, self.extra_segments.clone(), self.extra_key)
    }

    /// 重疊的段接成一段；全部接成一片時變成一般的範圍。目前這一段接到哪一片，那一片就是目前這一段。
    pub(super) fn join_segments(&mut self) {
        let Some((track, segs)) = self.joined() else {
            return;
        };
        let all: Vec<Selection> = self
            .extra_segments
            .iter()
            .copied()
            .chain(std::iter::once(self.selection))
            .collect();
        let me = all.len() - 1;
        if segs.len() == all.len() {
            return;
        }
        let mut current = self.selection;
        let mut rest = Vec::new();
        for (lines, members) in segs {
            // 沒有錨點的「行頭」在多段裡代表整行，單獨一段時就只是行頭那一站：不直接沿用，寫成那一行的範圍
            let whole = members.iter().map(|&i| all[i]).find(|s| {
                (s.anchor.is_some() || matches!(s.station, Station::Unit(_)))
                    && self.lines_of(s).is_some_and(|x| x.1 == lines)
            });
            let mine = members.contains(&me);
            // 有一段本來就蓋滿：照那一段（一站就還是一站）；否則從頭到尾，目前這一站在開頭時反過來
            let joined = whole.unwrap_or_else(|| {
                let end = |at: Option<&(Id, Option<(usize, usize)>)>, last: bool| {
                    at.map(|(id, span)| {
                        let st = match span {
                            Some((lo, hi)) => Station::Unit(if last { *hi } else { *lo }),
                            None if last => Station::End,
                            None => Station::Head,
                        };
                        (*id, st)
                    })
                };
                let (a, z) = (end(lines.first(), false), end(lines.last(), true));
                let at_start = mine
                    && a.is_some_and(|(id, st)| {
                        self.selection.line.map(|x| x.1) == Some(id) && self.selection.station == st
                    });
                let (anchor, to) = if at_start { (z, a) } else { (a, z) };
                match to {
                    Some((id, station)) => Selection {
                        line: Some((track, id)),
                        station,
                        anchor: anchor.filter(|x| *x != (id, station)),
                    },
                    None => all[members[0]],
                }
            });
            if mine {
                current = joined;
            } else {
                rest.push(joined);
            }
        }
        self.selection = current;
        self.extra_key = if rest.is_empty() {
            None
        } else {
            self.segment_key()
        };
        self.extra_segments = rest;
    }

    /// 每一段蓋到的行，重疊的接起來，連同是由哪幾段接成的（其他段照順序，最後是目前這一段）；不是多段時 None。
    fn joined(&self) -> Option<(Id, Vec<Joined>)> {
        if !self.segments_valid() {
            return None;
        }
        let (t, _) = self.selection.line?;
        let ti = self.doc.tracks.iter().position(|x| x.id == t)?;
        let pos = |id: Id| self.doc.tracks[ti].lines.iter().position(|l| l.id == id);
        let mut segs: Vec<((usize, usize), RangeLines, usize)> = self
            .extra_segments
            .iter()
            .chain(std::iter::once(&self.selection))
            .enumerate()
            .filter_map(|(i, s)| Some((i, self.lines_of(s)?.1)))
            .filter(|(_, lines)| !lines.is_empty())
            .filter_map(|(i, lines)| {
                let first = lines[0];
                let k = pos(first.0)?;
                Some(((k, first.1.map_or(0, |s| s.0)), lines, i))
            })
            .collect();
        segs.sort_by_key(|s| s.0);
        // 重疊的接成一段（緊鄰但沒有重疊的還是兩段）
        let mut out: Vec<Joined> = Vec::with_capacity(segs.len());
        for (from, lines, i) in segs {
            let end = out
                .last()
                .and_then(|x| x.0.last())
                .and_then(|(id, span)| Some((pos(*id)?, span.map_or(usize::MAX, |s| s.1))));
            match out.last_mut() {
                Some((last, members)) if end.is_some_and(|e| from <= e) => {
                    members.push(i);
                    for (id, span) in lines {
                        match last.iter_mut().find(|x| x.0 == id) {
                            Some(x) => {
                                x.1 = match (x.1, span) {
                                    (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.max(b.1))),
                                    (a, b) => a.or(b),
                                }
                            }
                            None => last.push((id, span)),
                        }
                    }
                }
                _ => out.push((lines, vec![i])),
            }
        }
        Some((t, out))
    }

    /// 回到一段（復原、重做、單純的點選之後；也給畫面端的 Esc）。
    pub fn clear_segments(&mut self) {
        self.extra_segments.clear();
        self.extra_key = None;
        self.segment_drag = None;
        self.segment_cancelled = None;
    }

    /// 單純的點選、方向鍵把選取從 `before` 換掉了：其他段收掉。留著的話，之後剛好又走到這一段的起頭時，那幾段會自己回來。
    /// 選同一站（畫面重畫時會再選一次）不算換。
    pub(super) fn leave_segments(&mut self, before: Selection) {
        if self.selection != before || !self.segments_valid() {
            self.clear_segments();
        }
    }

    /// 這一站在不在這個選取蓋到的地方裡。
    fn covers(&self, sel: &Selection, at: &Selection) -> bool {
        let (Some((_, al)), Some((_, lines))) = (at.line, self.lines_of(sel)) else {
            return false;
        };
        lines.iter().any(|(id, span)| {
            *id == al
                && match (at.station, span) {
                    (Station::Unit(u), Some((lo, hi))) => (*lo..=*hi).contains(&u),
                    (_, Some((lo, _))) => *lo == 0,
                    (_, None) => true,
                }
        })
    }

    /// Ctrl＋點選：加一段（把目前的選取收進其他段、從 `to` 另起一段），或取消點到的那一段。
    pub fn add_segment(&mut self, to: Selection) -> ChangeSet {
        self.segment_cancelled = None;
        // 又按了一次：之後的拖曳是新的一次，不接著上一次的算（接著算的話，上一次拖出來的那一段會不見）
        self.segment_drag = None;
        let same_track = matches!(
            (self.selection.line, to.line),
            (Some((a, _)), Some((b, _))) if a == b
        );
        if !same_track {
            self.clear_segments();
            self.select(to);
            return self.change_set(Vec::new(), false);
        }
        let valid = self.segments_valid();
        if !valid {
            self.clear_segments();
        }
        let before = self.segment_state();
        // 點在其他段裡：取消那一段
        if let Some(k) = self.extra_segments.iter().position(|s| self.covers(s, &to)) {
            self.extra_segments.remove(k);
            if self.extra_segments.is_empty() {
                self.extra_key = None;
            }
            self.segment_cancelled = Some(Cancelled {
                at: to,
                before,
                after: self.selection,
            });
            return self.change_set(Vec::new(), false);
        }
        // 點在目前這一段裡、而且還有其他段：取消目前這一段，最後一段變成目前的
        if !self.extra_segments.is_empty() && self.covers(&self.selection.clone(), &to) {
            if let Some(last) = self.extra_segments.pop() {
                self.selection = last;
                self.extra_key = if self.extra_segments.is_empty() {
                    None
                } else {
                    self.segment_key()
                };
            }
            self.segment_cancelled = Some(Cancelled {
                at: to,
                before,
                after: self.selection,
            });
            return self.change_set(Vec::new(), false);
        }
        self.start_segment(to);
        self.join_segments();
        self.change_set(Vec::new(), false)
    }

    /// 目前的選取收進其他段，從 `to` 另起一段。
    fn start_segment(&mut self, to: Selection) {
        self.extra_segments.push(self.selection);
        self.set_selection(Selection { anchor: None, ..to });
        self.extra_key = self.segment_key();
    }

    /// Ctrl＋拖曳：從 `from` 拖到 `to` 加一段；拖曳中每次移動都可以再叫。起點落在已選的段裡時也是加一段：
    /// 按下的那一刻 [`Session::add_segment`] 取消掉的放回來，重疊的接成一片。
    /// `fresh`：這是另一次拖曳（時間軸放開時才叫一次）。起點剛好是目前這一段的起頭時也另加一段，不把原本那一段縮短；
    /// 之前取消掉的段是另外按的，不放回來。
    pub fn drag_segment(&mut self, from: Selection, to: Selection, fresh: bool) -> ChangeSet {
        let Some((track, _)) = from.line else {
            return self.change_set(Vec::new(), false);
        };
        let now = self.segment_state();
        let same = self
            .segment_drag
            .take()
            .filter(|d| !fresh && d.from == (from.line, from.station) && d.after == now);
        let cancelled = self.segment_cancelled.take().filter(|c| {
            !fresh
                && (c.at.line, c.at.station) == (from.line, from.station)
                && c.after == self.selection
        });
        // 同一次拖曳：從按下時的選取重新算，拖回來時原本的段才還在
        let before = match (same, cancelled) {
            (Some(d), _) => d.before,
            (None, Some(c)) => c.before,
            (None, None) => now,
        };
        (self.selection, self.extra_segments, self.extra_key) = before.clone();
        let at = Selection {
            anchor: None,
            ..from
        };
        if self.selection.line.map(|x| x.0) != Some(track) {
            self.clear_segments();
            self.select(at);
        } else {
            if !self.segments_valid() {
                self.clear_segments();
            }
            // 就選著 `from` 那一站：延伸它；否則另起一段
            if self.selection != at {
                self.start_segment(from);
            }
        }
        let cs = self.select_to(to);
        self.segment_drag = Some(SegmentDrag {
            from: (from.line, from.station),
            before,
            after: self.segment_state(),
        });
        cs
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::edit::open::{OpenRequest, open_lyrics};
    use crate::edit::session::{SegAction, TransformOp, TransformParts, TransformScope};
    use crate::ir::Ms;
    use crate::plugins::host::{Host, NoCalls};
    use crate::segment::Rules;
    use crate::settings::Settings;

    // 兩段一樣的副歌（第 1、2 行與第 3、4 行），中間沒有別的行
    const TEXT: &str = "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n\
                        [00:03.00]<00:03.00>う<00:03.50>え<00:04.00>\n\
                        [00:10.00]<00:10.00>あ<00:10.50>い<00:11.00>\n\
                        [00:12.00]<00:12.00>う<00:12.50>え<00:13.00>\n";

    fn session() -> Session {
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let opened = open_lyrics(
            &host,
            &Settings::default(),
            &OpenRequest {
                bytes: TEXT.as_bytes().to_vec(),
                ext: "lrc".into(),
                ..OpenRequest::default()
            },
        )
        .unwrap();
        Session::from_opened(opened, TEXT.as_bytes().to_vec())
    }

    fn ids(s: &Session) -> (Id, Vec<Id>) {
        let t = s.doc.main_track().unwrap();
        (t.id, t.lines.iter().map(|l| l.id).collect())
    }

    fn starts(s: &Session, li: usize) -> Vec<Option<u32>> {
        s.doc.main_track().unwrap().lines[li]
            .words
            .iter()
            .map(|w| w.start.map(Ms::get))
            .collect()
    }

    /// 第 1 行（行號）＋ Ctrl＋點選第 3 行（行號）再 Shift＋點選第 4 行行尾：兩段＝第 1 行、第 3～4 行。
    fn two_segments(s: &mut Session) {
        let (t, l) = ids(s);
        s.select(Selection::at(t, l[0], Station::Head));
        s.add_segment(Selection::at(t, l[2], Station::Head));
        s.select_to(Selection::at(t, l[3], Station::End));
    }

    #[test]
    fn ctrl_click_adds_a_segment_and_extending_keeps_it() {
        let mut s = session();
        two_segments(&mut s);
        assert_eq!(s.segment_count(), 2);
        let (_, segs) = s.segment_spans().unwrap();
        let (_, l) = ids(&s);
        assert_eq!(segs[0], vec![(l[0], Some((0, 1)))]);
        assert_eq!(segs[1], vec![(l[2], Some((0, 1))), (l[3], Some((0, 1)))]);
        // 單純點選別的地方：回到一段
        s.select(Selection::at(ids(&s).0, l[1], Station::Unit(0)));
        assert_eq!(s.segment_count(), 1);
        assert!(s.segment_spans().is_none());
    }

    #[test]
    fn ctrl_click_inside_a_segment_removes_it() {
        let mut s = session();
        two_segments(&mut s);
        let (t, l) = ids(&s);
        // 點在第一段（第 1 行）裡：取消它
        s.add_segment(Selection::at(t, l[0], Station::Unit(1)));
        assert_eq!(s.segment_count(), 1);
        assert!(s.segment_spans().is_none());
        // 剩下的是第 3～4 行那一段
        assert_eq!(s.range_lines().unwrap().1.len(), 2);
    }

    /// 各段的（第幾行, 第一個與最後一個單位）；接成一片時就是目前的範圍。
    fn shape(s: &Session) -> Vec<Vec<(usize, (usize, usize))>> {
        let (_, l) = ids(s);
        let segs = match s.segment_spans() {
            Some((_, segs)) => segs,
            None => vec![s.range_lines().unwrap().1],
        };
        assert_eq!(s.segment_count(), segs.len());
        segs.iter()
            .map(|seg| {
                seg.iter()
                    .map(|(id, span)| (l.iter().position(|x| x == id).unwrap(), span.unwrap()))
                    .collect()
            })
            .collect()
    }

    #[test]
    fn ctrl_drag_from_inside_a_segment_adds_and_joins() {
        let mut s = session();
        two_segments(&mut s);
        let (t, l) = ids(&s);
        let at = |li: usize, st| Selection::at(t, l[li], st);
        // 按下時點在第一段（第 1 行）裡：先被取消，拖曳時放回來，新的一段拖到第 2 行、和第一段接成一片
        let from = at(0, Station::Unit(1));
        s.add_segment(from);
        assert_eq!(s.segment_count(), 1);
        s.drag_segment(from, at(1, Station::Unit(0)), false);
        s.drag_segment(from, at(1, Station::Unit(1)), false);
        assert_eq!(
            shape(&s),
            [
                vec![(0, (0, 1)), (1, (0, 1))],
                vec![(2, (0, 1)), (3, (0, 1))]
            ]
        );
        // 平移：接起來的單位只動一次
        let plan = s
            .transform_plan(
                TransformScope::Selection,
                TransformOp::Shift(100),
                TransformParts::default(),
                None,
            )
            .unwrap();
        s.transform_commit(plan.revision).unwrap();
        assert_eq!(starts(&s, 0), [Some(1_100), Some(1_600)]);
        assert_eq!(starts(&s, 1), [Some(3_100), Some(3_600)]);
        assert_eq!(starts(&s, 3), [Some(12_100), Some(12_600)]);
    }

    #[test]
    fn ctrl_drag_without_a_press_first_and_on_the_current_segment() {
        // 時間軸在放開時才算：沒有先按下（add_segment）也一樣加一段
        let mut s = session();
        two_segments(&mut s);
        let (t, l) = ids(&s);
        let at = |li: usize, st| Selection::at(t, l[li], st);
        s.drag_segment(at(1, Station::Unit(0)), at(1, Station::Unit(0)), true);
        assert_eq!(
            shape(&s),
            [
                vec![(0, (0, 1))],
                vec![(1, (0, 0))],
                vec![(2, (0, 1)), (3, (0, 1))]
            ]
        );
        // 起點在目前這一段裡：也是加一段（按下時取消的放回來），範圍還是原本那一片
        let mut s = session();
        two_segments(&mut s);
        let from = at(3, Station::Unit(0));
        s.add_segment(from);
        s.drag_segment(from, at(3, Station::Unit(1)), false);
        assert_eq!(
            shape(&s),
            [vec![(0, (0, 1))], vec![(2, (0, 1)), (3, (0, 1))]]
        );
        // 之前還沒選過別的：就是平常的拖曳選取
        let mut s = session();
        let from = at(0, Station::Unit(0));
        s.select(Selection::default());
        s.add_segment(from);
        s.drag_segment(from, at(1, Station::Unit(1)), false);
        assert_eq!(s.segment_count(), 1);
        assert_eq!(s.range_lines().unwrap().1.len(), 2);
    }

    /// 時間軸：從目前這一段的起頭 Ctrl＋拖曳到比較短的地方，原本選的不會變短；只選著一站時照平常延伸。
    #[test]
    fn a_new_drag_from_the_same_start_keeps_what_was_selected() {
        let mut s = session();
        let (t, l) = ids(&s);
        let at = |li: usize, st| Selection::at(t, l[li], st);
        s.select(at(0, Station::Unit(0)));
        s.select_to(at(1, Station::Unit(1)));
        s.drag_segment(at(0, Station::Unit(0)), at(0, Station::Unit(0)), true);
        assert_eq!(shape(&s), [vec![(0, (0, 1)), (1, (0, 1))]]);
        assert!(s.segment_spans().is_none(), "接成一片：就是一般的範圍");
        s.drag_segment(at(0, Station::Unit(0)), at(2, Station::Unit(0)), true);
        assert_eq!(shape(&s), [vec![(0, (0, 1)), (1, (0, 1)), (2, (0, 0))]]);
        let mut s = session();
        s.select(at(0, Station::Unit(0)));
        s.drag_segment(at(0, Station::Unit(0)), at(0, Station::Unit(1)), true);
        assert_eq!(s.segment_count(), 1);
    }

    /// Ctrl＋點取消了一段，之後在時間軸從同一點另外拖一次：取消的不回來。
    #[test]
    fn a_new_drag_does_not_bring_back_a_removed_segment() {
        let mut s = session();
        two_segments(&mut s);
        let (t, l) = ids(&s);
        let at = |li: usize, st| Selection::at(t, l[li], st);
        s.add_segment(at(0, Station::Unit(0)));
        assert_eq!(shape(&s), [vec![(2, (0, 1)), (3, (0, 1))]]);
        s.drag_segment(at(0, Station::Unit(0)), at(0, Station::Unit(0)), true);
        assert_eq!(
            shape(&s),
            [vec![(0, (0, 0))], vec![(2, (0, 1)), (3, (0, 1))]]
        );
    }

    /// 一行五個字的四行：接成一片之後的刪除、合併、延伸、Ctrl＋點，都照那一片做，不會動到沒選的字。
    #[test]
    fn after_joining_every_command_sees_one_range() {
        let u = Station::Unit;
        let make = || {
            let mut text = String::new();
            for i in 0..4 {
                let at = |k: usize| format!("00:{:02}.{}0", i * 4 + 1 + k / 2, k % 2 * 5);
                text.push_str(&format!("[{}]", at(0)));
                for (k, c) in "あいうえお".chars().enumerate() {
                    text.push_str(&format!("<{}>{c}", at(k)));
                }
                text.push_str(&format!("<{}>\n", at(5)));
            }
            let calls = NoCalls;
            let host = Host::new(std::iter::empty(), &calls);
            let req = OpenRequest {
                bytes: text.clone().into_bytes(),
                ext: "lrc".into(),
                ..OpenRequest::default()
            };
            let opened = open_lyrics(&host, &Settings::default(), &req).unwrap();
            Session::from_opened(opened, text.into_bytes())
        };
        let range = |s: &Session| s.range().map(|r| (r.start, r.end));
        let words = |s: &Session| -> String {
            s.doc.main_track().unwrap().lines[0]
                .words
                .iter()
                .map(|w| w.text.as_str())
                .collect()
        };
        let at = |s: &Session, li: usize, st| {
            let (t, l) = ids(s);
            Selection::at(t, l[li], st)
        };
        // 選前三個、從同一起點再 Ctrl＋拖一次，刪掉前三個：剩下的不會變成選取
        let mut s = make();
        s.select(at(&s, 0, u(0)));
        s.select_to(at(&s, 0, u(2)));
        s.drag_segment(at(&s, 0, u(0)), at(&s, 0, u(0)), true);
        assert_eq!(range(&s), Some(((0, 0), (0, 2))));
        let edit = SegAction::EditText {
            text: "えお".into(),
            drop: vec![],
        };
        if let Err(p) = s.seg_apply(edit, &Rules::default()).unwrap() {
            s.seg_commit(p.revision).unwrap();
        }
        assert_eq!(words(&s), "えお");
        assert!(range(&s).is_none_or(|(a, b)| a == b), "{:?}", range(&s));
        // 只選著一個、再 Ctrl＋點它自己：還是那一個，不會變成範圍
        let mut s = make();
        s.select(at(&s, 0, u(1)));
        s.add_segment(at(&s, 0, u(1)));
        assert_eq!((s.segment_count(), range(&s)), (1, None));
        // 接成一片之後 Shift＋→：從那一片的結尾延伸
        let mut s = make();
        s.select(at(&s, 0, u(0)));
        s.select_to(at(&s, 1, u(1)));
        s.drag_segment(at(&s, 0, u(0)), at(&s, 0, u(0)), true);
        s.extend_selection(crate::edit::session::Move::Right);
        assert_eq!(range(&s), Some(((0, 0), (1, 2))));
        // 分開的兩段接起來、再 Shift＋點更後面：還是一片
        let mut s = make();
        s.select(at(&s, 0, u(0)));
        s.select_to(at(&s, 0, u(1)));
        s.add_segment(at(&s, 2, u(0)));
        s.select_to(at(&s, 0, u(1)));
        assert_eq!((s.segment_count(), range(&s)), (1, Some(((0, 0), (2, 0)))));
        s.select_to(at(&s, 3, u(0)));
        assert_eq!(s.segment_count(), 1);
        // 重疊的地方 Ctrl＋點：點的那個字不再被選取（只剩一段時留著原樣）
        let mut s = make();
        s.select(at(&s, 0, u(0)));
        s.select_to(at(&s, 0, u(3)));
        s.drag_segment(at(&s, 0, u(2)), at(&s, 0, u(4)), true);
        assert_eq!((s.segment_count(), range(&s)), (1, Some(((0, 0), (0, 4)))));
        s.add_segment(at(&s, 2, u(0)));
        assert_eq!(s.segment_count(), 2);
        s.add_segment(at(&s, 0, u(2)));
        assert_eq!(s.segment_count(), 1);
        assert_eq!(s.selection(), at(&s, 2, u(0)));
    }

    /// 從同一個起點連續拖兩次（往後、再往前）：兩次選的都在。Shift＋方向鍵碰到別的段：接成一段。
    #[test]
    fn two_drags_from_one_start_and_shift_arrows_join() {
        let mut s = session();
        let (t, l) = ids(&s);
        let at = |li: usize, u: usize| Selection::at(t, l[li], Station::Unit(u));
        s.select(at(1, 0));
        s.add_segment(at(1, 0));
        s.drag_segment(at(1, 0), at(1, 1), false);
        s.add_segment(at(1, 0));
        s.drag_segment(at(1, 0), at(0, 1), false);
        let r = s.range().map(|r| (r.start, r.end));
        assert_eq!((s.segment_count(), r), (1, Some(((0, 1), (1, 1)))));
        let mut s = session();
        s.select(at(0, 0));
        s.add_segment(at(1, 1));
        s.extend_selection(crate::edit::session::Move::Left);
        assert_eq!(s.segment_count(), 2, "還沒碰到");
        s.extend_selection(crate::edit::session::Move::Up);
        assert_eq!(s.segment_count(), 1);
        assert_eq!(s.range().map(|r| (r.start, r.end)), Some(((0, 0), (1, 1))));
    }

    /// 選了一段再 Ctrl＋點行頭（整行）：變成那一行的範圍，畫得出來、指令也照整行。全選時不留其他段。
    #[test]
    fn a_whole_line_joined_in_is_a_range_and_select_all_is_one_segment() {
        let mut s = session();
        let (t, l) = ids(&s);
        s.select(Selection::at(t, l[1], Station::Unit(0)));
        s.add_segment(Selection::at(t, l[1], Station::Head));
        let r = s.range().map(|r| (r.start, r.end));
        assert_eq!((s.segment_count(), r), (1, Some(((1, 0), (1, 1)))));
        two_segments(&mut s);
        s.select_all_in_track();
        assert_eq!(s.segment_count(), 1);
        assert_eq!(s.range().map(|r| (r.start, r.end)), Some(((0, 0), (3, 1))));
    }

    /// 改字的那一行在範圍的任一端（跨行的範圍、一次改好幾行）：剩下的字不會變成選取。
    #[test]
    fn no_leftover_range_after_the_units_change() {
        let u = Station::Unit;
        let commit = |s: &mut Session, a: SegAction| {
            if let Err(p) = s.seg_apply(a, &Rules::default()).unwrap() {
                s.seg_commit(p.revision).unwrap();
            }
        };
        let mut s = session();
        let (t, l) = ids(&s);
        // 範圍從第 1 行到第 2 行，改第 2 行（游標在那裡）
        s.select(Selection::at(t, l[0], u(1)));
        s.select_to(Selection::at(t, l[1], u(1)));
        commit(
            &mut s,
            SegAction::EditText {
                text: "え".into(),
                drop: vec![],
            },
        );
        assert!(s.range().is_none(), "{:?}", s.selection());
        // 範圍從第 2 行到第 1 行，一次改掉錨點那一行
        let mut s = session();
        s.select(Selection::at(t, l[1], u(1)));
        s.select_to(Selection::at(t, l[0], u(1)));
        commit(
            &mut s,
            SegAction::EditLines {
                edits: vec![(t, l[1], "え".into())],
                readings: vec![],
                drop: vec![],
            },
        );
        assert!(s.range().is_none(), "{:?}", s.selection());
    }

    /// 多段之後單純點別的地方、再點回原本那一站：只有那一站，舊的段不會自己回來。
    #[test]
    fn old_segments_do_not_come_back() {
        let mut s = session();
        let (t, l) = ids(&s);
        let at = |li: usize, u: usize| Selection::at(t, l[li], Station::Unit(u));
        s.select(at(0, 0));
        s.add_segment(at(1, 0));
        assert_eq!(s.segment_count(), 2);
        s.select(at(0, 1));
        s.select(at(1, 0));
        assert_eq!((s.segment_count(), s.segment_spans()), (1, None));
        // 方向鍵走開再走回來也一樣；選同一站（畫面重畫時會再選一次）不動多段
        s.select(at(0, 0));
        s.add_segment(at(1, 0));
        s.select(at(1, 0));
        assert_eq!(s.segment_count(), 2);
        s.move_selection(crate::edit::session::Move::Right);
        s.move_selection(crate::edit::session::Move::Left);
        assert_eq!((s.segment_count(), s.selection()), (1, at(1, 0)));
        // 目前這一段是範圍，方向鍵剛好走到它的起頭那一站：也算換了
        s.select(at(0, 0));
        s.add_segment(at(1, 0));
        s.select_to(at(1, 1));
        assert_eq!(s.segment_count(), 2);
        s.move_selection(crate::edit::session::Move::Left);
        assert_eq!((s.segment_count(), s.selection()), (1, at(1, 0)));
        // Shift＋點選到別條軌、再 Shift＋點回原本那一站：其他段不會回來
        s.select(at(0, 0));
        s.add_segment(at(1, 0));
        let other = {
            let mut line = s.doc.main_track().unwrap().lines[0].clone();
            let id = |n: u32| Id::new(n).unwrap();
            line.id = id(9_001);
            for (k, w) in (9_100..).zip(&mut line.words) {
                w.id = id(k);
            }
            let mut track = s.doc.main_track().unwrap().clone();
            track.id = id(9_000);
            track.role = crate::ir::TrackRole::Simultaneous;
            track.lines = vec![line];
            s.doc.tracks.push(track);
            Selection::at(id(9_000), id(9_001), Station::Unit(0))
        };
        s.select_to(other);
        assert_eq!((s.segment_count(), s.selection()), (1, other));
        s.select_to(at(1, 0));
        assert_eq!((s.segment_count(), s.selection()), (1, at(1, 0)));
    }

    /// 方向鍵走不動時也只留游標：範圍與其他段都收掉，接下來的清除時間不會清到看不出來的地方。
    #[test]
    fn an_arrow_that_cannot_move_still_leaves_only_the_cursor() {
        use crate::edit::session::Move;
        let mut s = session();
        let (t, l) = ids(&s);
        let at = |li: usize, u: usize| Selection::at(t, l[li], Station::Unit(u));
        for (cursor, dir) in [
            (at(0, 0), Move::Left),
            (at(0, 0), Move::Up),
            (at(3, 1), Move::Right),
            (at(3, 1), Move::Down),
        ] {
            s.select(at(1, 0));
            s.add_segment(cursor);
            assert_eq!(s.segment_count(), 2);
            let cs = s.move_selection(dir);
            assert_eq!(
                (s.segment_count(), cs.selection),
                (1, cursor),
                "{dir:?} 多段"
            );
            s.select(at(1, 0));
            s.select_to(cursor);
            assert!(s.selection().anchor.is_some());
            let cs = s.move_selection(dir);
            assert_eq!(
                (cs.selection, s.selection().anchor),
                (cursor, None),
                "{dir:?} 範圍"
            );
        }
    }

    /// 拖曳中蓋到別的段、又拖回來：原本的段還在。
    #[test]
    fn dragging_over_a_segment_and_back_keeps_it() {
        let mut s = session();
        two_segments(&mut s);
        let (t, l) = ids(&s);
        let at = |li: usize, st| Selection::at(t, l[li], st);
        let from = at(1, Station::Unit(0));
        s.drag_segment(from, from, true);
        s.drag_segment(from, at(3, Station::Unit(1)), false);
        assert_eq!(shape(&s).len(), 2);
        s.drag_segment(from, at(1, Station::Unit(1)), false);
        assert_eq!(
            shape(&s),
            [
                vec![(0, (0, 1))],
                vec![(1, (0, 1))],
                vec![(2, (0, 1)), (3, (0, 1))]
            ]
        );
    }

    #[test]
    fn segments_extended_over_each_other_count_once() {
        // Ctrl＋點選第 3 行之後，Shift＋點選延伸回第 1 行：兩段重疊，接成一段
        let mut s = session();
        two_segments(&mut s);
        let (t, l) = ids(&s);
        s.select_to(Selection::at(t, l[0], Station::Unit(0)));
        assert_eq!(shape(&s).len(), 1);
        let plan = s
            .transform_plan(
                TransformScope::Selection,
                TransformOp::Shift(100),
                TransformParts::default(),
                None,
            )
            .unwrap();
        s.transform_commit(plan.revision).unwrap();
        assert_eq!(starts(&s, 0), [Some(1_100), Some(1_600)]);
    }

    #[test]
    fn shift_moves_every_segment_by_the_same_amount() {
        let mut s = session();
        two_segments(&mut s);
        let plan = s
            .transform_plan(
                TransformScope::Selection,
                TransformOp::Shift(100),
                TransformParts::default(),
                None,
            )
            .unwrap();
        s.transform_commit(plan.revision).unwrap();
        assert_eq!(starts(&s, 0), [Some(1_100), Some(1_600)]);
        // 沒選的第 2 行不動
        assert_eq!(starts(&s, 1), [Some(3_000), Some(3_500)]);
        assert_eq!(starts(&s, 2), [Some(10_100), Some(10_600)]);
        assert_eq!(starts(&s, 3), [Some(12_100), Some(12_600)]);
        // 復原之後回到一段
        s.undo().unwrap();
        assert_eq!(s.segment_count(), 1);
    }

    #[test]
    fn scale_keeps_each_segment_start_in_place() {
        // 每一段各自以自己最早的時間為固定點
        let mut s = session();
        two_segments(&mut s);
        let plan = s
            .transform_plan(
                TransformScope::Selection,
                TransformOp::Scale(2.0),
                TransformParts::default(),
                None,
            )
            .unwrap();
        s.transform_commit(plan.revision).unwrap();
        assert_eq!(starts(&s, 0), [Some(1_000), Some(2_000)]);
        assert_eq!(starts(&s, 2), [Some(10_000), Some(11_000)]);
        assert_eq!(starts(&s, 3), [Some(14_000), Some(15_000)]);
    }

    #[test]
    fn clear_times_clears_every_segment_only() {
        let mut s = session();
        two_segments(&mut s);
        let plan = s
            .seg_plan(SegAction::ClearRange, &Rules::default())
            .unwrap();
        s.seg_commit(plan.revision).unwrap();
        assert_eq!(starts(&s, 0), [None, None]);
        assert_eq!(starts(&s, 1), [Some(3_000), Some(3_500)]);
        assert_eq!(starts(&s, 2), [None, None]);
        assert_eq!(starts(&s, 3), [None, None]);
    }

    #[test]
    fn emphasis_marks_every_segment_only() {
        let mut s = session();
        two_segments(&mut s);
        s.toggle_emphasis().unwrap();
        let em = |li: usize| -> Vec<bool> {
            s.doc.main_track().unwrap().lines[li]
                .words
                .iter()
                .map(|w| w.emphasis)
                .collect()
        };
        assert_eq!(em(0), [true, true]);
        assert_eq!(em(1), [false, false]);
        assert_eq!(em(2), [true, true]);
        assert_eq!(em(3), [true, true]);
    }
}
