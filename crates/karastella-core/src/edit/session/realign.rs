//! 重新對齊到行（design/dialogs §6、§2；studio-ui §1.9、§2.4）。
//!
//! - 作用在目前軌（選取所在的軌）；主軌上不做。
//! - **同時歌詞軌**：只重新配對有時間的行，不改時間。先清掉有時間的行的配對；沒有時間的行保留原本的配對、算佔用；
//!   在預覽取消勾選的列（`keep`）也保留原配對、算佔用。其餘照開始的先後（相同時照軌裡的順序），逐行配到還沒被佔、時間
//!   重疊最多的主歌詞行：重疊必須大於 0，一樣多時取主軌順序在前的；候選不含沒有單位的行；比重疊用清掉配對之前的有效
//!   開始與有效結束；同一條軌上一行主歌詞最多對到一行。沒有重疊就不配對。之後照組排好。
//! - **翻譯、羅馬字軌**：先照時間、再照行序。
//!   1. 有自己開始時間的行（行頭或第一個單位的時間，照軌裡的順序），配到開始（同樣是自己存的時間）相同、還沒被佔、
//!      有單位的主歌詞行，相同的有好幾行時取主軌順序在前的。
//!   2. 其餘的行照軌裡的順序，配到「前面最近一個已配好的行」所配的主歌詞行之後、「後面最近一個已配好的行」所配的之前，
//!      還沒被佔、有單位的第一行主歌詞；沒有就不配對。
//!   3. 時間一律不動，只有一種例外：自己的開始等於原配對那一行的開始（看起來是照抄主行時間的）、新配對又換了一行時，
//!      整行平移到新配對那一行的開始（行頭、單位的開始與結束一起，間隔不變；新配對那一行沒有自己的開始、或平移後會小於 0
//!      時不平移）。預覽逐列列出，可以取消勾選（那一行連同配對一起保留）。
//!   4. 沒有時間的行、取消勾選的行保留原配對、算佔用；同一條軌上一行主歌詞最多對到一行。
//! - 先試算給你看（每一列是原配對 → 新配對），套用是一個復原步驟。

use std::collections::BTreeSet;

use super::Session;
use crate::edit::groups;
use crate::edit::history::{self, Step, StepLabel};
use crate::ir::{Document, Id, Line, LineKind, TrackRole};
use crate::time::{TimeContext, TimeIndex, TrackTimes};

/// 一行的配對要怎麼改。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Realigned {
    pub line: Id,
    pub text: String,
    pub old: Option<Id>,
    pub new: Option<Id>,
    /// 在預覽取消勾選、保留原配對
    pub kept: bool,
    /// 開始會改（照抄主行時間的翻譯平移到新配對那一行）：（原本的開始, 新的開始），有效時間（和歌詞表上的一樣）
    pub shift: Option<(i64, i64)>,
}

/// 試算的結果。
#[derive(Clone, Debug)]
pub struct RealignPlan {
    pub revision: u64,
    pub track: Id,
    /// 配對會改的行，以及取消勾選而保留的行（照軌裡的順序）
    pub items: Vec<Realigned>,
    doc: Document,
}

impl RealignPlan {
    /// 會改幾行（不含保留的）。
    #[must_use]
    pub fn changed(&self) -> usize {
        self.items.iter().filter(|x| !x.kept).count()
    }
}

/// 做不了的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RealignRefusal {
    ReadOnly,
    NoSelection,
    /// 主軌上不做
    MainTrack,
    /// 沒有要改的配對
    Unchanged,
    Stale,
}

/// 一行裡最早的時間（行頭、單位的開始與結束、行尾）。
fn min_time(l: &Line) -> Option<i64> {
    std::iter::once(l.start)
        .chain(std::iter::once(l.end))
        .chain(l.words.iter().flat_map(|w| [w.start, w.end]))
        .flatten()
        .map(|m| i64::from(m.get()))
        .min()
}

/// 整行平移 `d` 毫秒（行頭、行尾、單位的開始與結束；呼叫端先確認不會小於 0）。
fn shift_line(l: &mut Line, d: i64) {
    let mv = |v: &mut Option<crate::ir::Ms>| {
        if let Some(m) = *v
            && let Some(n) = u32::try_from(i64::from(m.get()) + d)
                .ok()
                .and_then(crate::ir::Ms::new)
        {
            *v = Some(n);
        }
    };
    mv(&mut l.start);
    mv(&mut l.end);
    for w in &mut l.words {
        mv(&mut w.start);
        mv(&mut w.end);
    }
}

fn own_start(l: &Line) -> Option<i64> {
    l.start
        .or_else(|| l.words.iter().find_map(|w| w.start))
        .map(|m| i64::from(m.get()))
}

impl Session {
    /// 試算重新對齊 `track`（None＝選取所在的軌，也就是目前軌；「翻譯」面板有焦點時 Studio 給面板選的軌）。
    /// `keep`：在預覽取消勾選的行（保留原配對、算佔用）。
    pub fn realign_plan(
        &mut self,
        track: Option<Id>,
        keep: &[Id],
    ) -> Result<RealignPlan, RealignRefusal> {
        self.realign_pending = None;
        if self.read_only().is_some() {
            return Err(RealignRefusal::ReadOnly);
        }
        let tid = match track {
            Some(t) => t,
            None => self.selection.line.ok_or(RealignRefusal::NoSelection)?.0,
        };
        let ti = self
            .doc
            .tracks
            .iter()
            .position(|t| t.id == tid)
            .ok_or(RealignRefusal::NoSelection)?;
        let track = &self.doc.tracks[ti];
        match track.role {
            TrackRole::Main => return Err(RealignRefusal::MainTrack),
            TrackRole::Translation | TrackRole::Romanization => {
                return self.realign_by_time_and_order(ti, keep);
            }
            TrackRole::Simultaneous => {}
        }
        let main = self.doc.main_track().ok_or(RealignRefusal::MainTrack)?;
        let ctx = TimeContext::without_audio(&self.doc);
        let index = TimeIndex::new(&self.doc);
        let mtimes = TrackTimes::new(&self.doc, main, ctx).indexed(&index);
        let stimes = TrackTimes::new(&self.doc, track, ctx).indexed(&index);
        // 每一行都要和全部的主歌詞行比：主歌詞每一行的開始與結束先算一次
        let spans: Vec<Option<(i64, i64)>> = (0..main.lines.len())
            .map(|i| mtimes.line_start(i).zip(mtimes.line_end(i)))
            .collect();
        let keep: BTreeSet<Id> = keep.iter().copied().collect();
        // 有時間、而且要重配的行；其餘（沒有時間的、取消勾選的）保留原配對、算佔用
        let mut redo: Vec<(i64, usize)> = Vec::new();
        let mut taken: BTreeSet<Id> = BTreeSet::new();
        for (k, l) in track.lines.iter().enumerate() {
            if l.kind != LineKind::Lyric {
                continue;
            }
            match own_start(l) {
                Some(s) if !keep.contains(&l.id) => redo.push((s, k)),
                _ => {
                    if let Some(p) = l.pair {
                        taken.insert(p);
                    }
                }
            }
        }
        redo.sort_unstable();
        let mut new_pair: Vec<Option<Id>> = track.lines.iter().map(|l| l.pair).collect();
        for &(_, k) in &redo {
            let (Some(a), Some(b)) = (stimes.line_start(k), stimes.line_end(k)) else {
                new_pair[k] = None;
                continue;
            };
            let mut best: Option<(i64, Id)> = None;
            for (mi, ml) in main.lines.iter().enumerate() {
                if ml.kind != LineKind::Lyric || ml.words.is_empty() || taken.contains(&ml.id) {
                    continue;
                }
                let Some((ma, mb)) = spans[mi] else {
                    continue;
                };
                let overlap = b.min(mb) - a.max(ma);
                if overlap > 0 && best.is_none_or(|(o, _)| overlap > o) {
                    best = Some((overlap, ml.id));
                }
            }
            new_pair[k] = best.map(|(_, id)| id);
            if let Some((_, id)) = best {
                taken.insert(id);
            }
        }
        let items: Vec<Realigned> = track
            .lines
            .iter()
            .enumerate()
            .filter(|(k, l)| keep.contains(&l.id) || new_pair[*k] != l.pair)
            .map(|(k, l)| Realigned {
                line: l.id,
                text: l.words.iter().map(|w| w.text.as_str()).collect(),
                old: l.pair,
                new: if keep.contains(&l.id) {
                    l.pair
                } else {
                    new_pair[k]
                },
                kept: keep.contains(&l.id),
                shift: None,
            })
            .collect();
        if items.iter().all(|x| x.kept) {
            return Err(RealignRefusal::Unchanged);
        }
        let mut doc = self.doc.clone();
        for (l, p) in doc.tracks[ti].lines.iter_mut().zip(new_pair) {
            l.pair = p;
        }
        groups::sort_by_groups(&mut doc);
        let plan = RealignPlan {
            revision: self.revision,
            track: tid,
            items,
            doc,
        };
        self.realign_pending = Some(plan.clone());
        Ok(plan)
    }

    /// 翻譯、羅馬字軌的重新對齊（模組說明的 1～3）。
    fn realign_by_time_and_order(
        &mut self,
        ti: usize,
        keep: &[Id],
    ) -> Result<RealignPlan, RealignRefusal> {
        let main = self.doc.main_track().ok_or(RealignRefusal::MainTrack)?;
        let track = &self.doc.tracks[ti];
        let tid = track.id;
        let keep: BTreeSet<Id> = keep.iter().copied().collect();
        let mains: Vec<(usize, Id, Option<i64>)> = main
            .lines
            .iter()
            .enumerate()
            .filter(|(_, l)| l.kind == LineKind::Lyric && !l.words.is_empty())
            .map(|(i, l)| (i, l.id, own_start(l)))
            .collect();
        let main_start = |id: Id| mains.iter().find(|m| m.1 == id).and_then(|m| m.2);
        let main_pos = |id: Id| main.lines.iter().position(|l| l.id == id);
        let n = track.lines.len();
        let mut new_pair: Vec<Option<Id>> = track.lines.iter().map(|l| l.pair).collect();
        let mut fixed = vec![false; n];
        let mut taken: BTreeSet<Id> = BTreeSet::new();
        // 保留的：沒有時間的行（不是歌詞行的略過）、取消勾選的行
        for (k, l) in track.lines.iter().enumerate() {
            if l.kind != LineKind::Lyric {
                fixed[k] = true;
                continue;
            }
            if keep.contains(&l.id)
                || (own_start(l).is_none() && l.words.iter().all(|w| w.start.is_none()))
            {
                fixed[k] = true;
                if let Some(p) = l.pair {
                    taken.insert(p);
                }
            }
        }
        // 1. 先照時間
        let mut done = fixed.clone();
        for (k, l) in track.lines.iter().enumerate() {
            if done[k] {
                continue;
            }
            let Some(t) = own_start(l) else { continue };
            if let Some(m) = mains
                .iter()
                .find(|m| m.2 == Some(t) && !taken.contains(&m.1))
            {
                new_pair[k] = Some(m.1);
                taken.insert(m.1);
                done[k] = true;
            }
        }
        // 2. 再照行序：填進前後已配好的行之間
        for k in 0..n {
            if done[k] {
                continue;
            }
            let lo = (0..k)
                .rev()
                .filter(|&j| done[j])
                .find_map(|j| new_pair[j].and_then(main_pos));
            let hi = (k + 1..n)
                .filter(|&j| done[j])
                .find_map(|j| new_pair[j].and_then(main_pos));
            let pick = mains.iter().find(|m| {
                lo.is_none_or(|a| m.0 > a) && hi.is_none_or(|b| m.0 < b) && !taken.contains(&m.1)
            });
            new_pair[k] = pick.map(|m| m.1);
            if let Some(m) = pick {
                taken.insert(m.1);
            }
            done[k] = true;
        }
        // 3. 照抄主行時間的行換了配對：平移到新配對那一行的開始
        let off = crate::time::offset_of(&self.doc);
        let mut items: Vec<Realigned> = Vec::new();
        let mut shifts: Vec<(usize, i64)> = Vec::new();
        for (k, l) in track.lines.iter().enumerate() {
            let kept = keep.contains(&l.id);
            let mut shift = None;
            if !kept
                && new_pair[k] != l.pair
                && let (Some(own), Some(old), Some(new)) = (own_start(l), l.pair, new_pair[k])
                && main_start(old) == Some(own)
                && let Some(to) = main_start(new)
                && to != own
                && min_time(l).is_some_and(|m| m + (to - own) >= 0)
            {
                shift = Some((own + off, to + off));
                shifts.push((k, to - own));
            }
            if kept || new_pair[k] != l.pair {
                items.push(Realigned {
                    line: l.id,
                    text: l.words.iter().map(|w| w.text.as_str()).collect(),
                    old: l.pair,
                    new: if kept { l.pair } else { new_pair[k] },
                    kept,
                    shift,
                });
            }
        }
        if items.iter().all(|x| x.kept) {
            return Err(RealignRefusal::Unchanged);
        }
        let mut doc = self.doc.clone();
        for (k, (l, p)) in doc.tracks[ti].lines.iter_mut().zip(new_pair).enumerate() {
            if !keep.contains(&l.id) {
                l.pair = p;
            }
            if let Some(&(_, d)) = shifts.iter().find(|(j, _)| *j == k) {
                shift_line(l, d);
            }
        }
        groups::sort_by_groups(&mut doc);
        let plan = RealignPlan {
            revision: self.revision,
            track: tid,
            items,
            doc,
        };
        self.realign_pending = Some(plan.clone());
        Ok(plan)
    }

    /// 套用最近一次重新對齊的試算；一個復原步驟。
    pub fn realign_commit(&mut self, revision: u64) -> Result<super::ChangeSet, RealignRefusal> {
        let plan = self.realign_pending.take().ok_or(RealignRefusal::Stale)?;
        if plan.revision != revision || self.revision != revision {
            return Err(RealignRefusal::Stale);
        }
        let patches = history::diff(&self.doc, &plan.doc);
        let lines: Vec<Id> = patches
            .iter()
            .flat_map(|p| p.lines.iter().map(|x| x.0))
            .collect();
        let count = plan.changed();
        self.doc = plan.doc;
        let sel = self.selection;
        self.history.push(Step {
            label: StepLabel {
                kind: "realign",
                at: None,
                value: None,
                count,
            },
            patches,
            meta: None,
            singers: None,
            tracks: None,
            settings: None,
            stakes: None,
            source: None,
            before: sel,
            after: sel,
        });
        self.revision += 1;
        self.rebuild_rows();
        Ok(self.change_set(lines, true))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::edit::open::{OpenRequest, open_lyrics};
    use crate::edit::selection::{Selection, Station};
    use crate::edit::session::TrackSpec;
    use crate::ir::{Ms, Word};
    use crate::plugins::host::{Host, NoCalls};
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

    fn add_track(s: &mut Session, role: TrackRole) -> Id {
        s.add_track(&TrackSpec {
            role,
            name: None,
            lang: None,
            scheme: None,
            default_part: None,
            order: None,
        })
        .unwrap()
        .0
    }

    fn add_line(
        s: &mut Session,
        track: Id,
        pair: Option<Id>,
        start: Option<u32>,
        end: Option<u32>,
    ) -> Id {
        let id = s.doc.next_id;
        s.doc.next_id = Id::new(id.get() + 2).unwrap();
        let mut l = Line::new(id);
        let mut w = Word::new(Id::new(id.get() + 1).unwrap(), "x");
        w.start = start.and_then(Ms::new);
        w.end = end.and_then(Ms::new);
        l.words = vec![w];
        l.pair = pair;
        l.start = start.and_then(Ms::new);
        s.doc
            .tracks
            .iter_mut()
            .find(|t| t.id == track)
            .unwrap()
            .lines
            .push(l);
        groups::sort_by_groups(&mut s.doc);
        s.rebuild_rows();
        id
    }

    fn pair_of(s: &Session, line: Id) -> Option<Id> {
        s.document()
            .tracks
            .iter()
            .flat_map(|t| t.lines.iter())
            .find(|l| l.id == line)
            .unwrap()
            .pair
    }

    // 主歌詞 あ 1.0～2.0、い 2.0～3.0、空行 3.0、う 4.0～5.0（都有結束的標籤）
    const TEXT: &str = "[00:01.00]<00:01.00>あ<00:02.00>\n[00:02.00]<00:02.00>い<00:03.00>\n[00:03.00]\n[00:04.00]<00:04.00>う<00:05.00>\n";

    fn main_ids(s: &Session) -> Vec<Id> {
        s.document()
            .main_track()
            .unwrap()
            .lines
            .iter()
            .map(|l| l.id)
            .collect()
    }

    #[test]
    fn simultaneous_lines_are_repaired_by_overlap_and_undo() {
        let mut s = session(TEXT);
        let m = main_ids(&s);
        let sim = add_track(&mut s, TrackRole::Simultaneous);
        // x：1.5～2.5、原本配到う——它比う早結束，照 ir-reference §5.2 借用う的結束，清掉配對之前的範圍是 1.5～5.0；
        // y：1.6～2.6、沒配對；z：3.1～3.9、配到あ（あ比它早結束，不借）只和空行重疊；u：沒有時間、配到う（保留、算佔用）
        let x = add_line(&mut s, sim, Some(m[3]), Some(1500), Some(2500));
        let y = add_line(&mut s, sim, None, Some(1600), Some(2600));
        let z = add_line(&mut s, sim, Some(m[0]), Some(3100), Some(3900));
        let u = add_line(&mut s, sim, Some(m[3]), None, None);
        s.select(Selection::at(sim, x, Station::Head));
        let plan = s.realign_plan(None, &[]).unwrap();
        let got: BTreeSet<(Id, Option<Id>, Option<Id>)> =
            plan.items.iter().map(|i| (i.line, i.old, i.new)).collect();
        // x 先挑（開始最早）：あ 0.5、い 1.0（う被 u 佔了）→ い；y：あ 0.4、い被佔 → あ；z → 不配對；u 不在清單裡
        let want: BTreeSet<_> = [
            (x, Some(m[3]), Some(m[1])),
            (y, None, Some(m[0])),
            (z, Some(m[0]), None),
        ]
        .into_iter()
        .collect();
        assert_eq!(got, want);
        // 清單照軌裡的順序
        let order: Vec<Id> = plan.items.iter().map(|i| i.line).collect();
        let track: Vec<Id> = s.document().tracks[1]
            .lines
            .iter()
            .map(|l| l.id)
            .filter(|id| order.contains(id))
            .collect();
        assert_eq!(order, track);
        assert_eq!(plan.changed(), 3);
        s.realign_commit(plan.revision).unwrap();
        assert_eq!(
            [
                pair_of(&s, x),
                pair_of(&s, y),
                pair_of(&s, z),
                pair_of(&s, u)
            ],
            [Some(m[1]), Some(m[0]), None, Some(m[3])]
        );
        // 時間不動
        let line = s.document().tracks[1]
            .lines
            .iter()
            .find(|l| l.id == x)
            .unwrap();
        assert_eq!(line.start, Ms::new(1500));
        assert_eq!(line.words[0].end, Ms::new(2500));
        // 一步復原
        s.undo().unwrap();
        assert_eq!(pair_of(&s, x), Some(m[3]));
        assert_eq!(pair_of(&s, y), None);
        assert_eq!(pair_of(&s, z), Some(m[0]));
    }

    #[test]
    fn unchecked_rows_keep_their_pair_and_count_as_taken() {
        let mut s = session(TEXT);
        let m = main_ids(&s);
        let sim = add_track(&mut s, TrackRole::Simultaneous);
        let x = add_line(&mut s, sim, Some(m[3]), Some(1500), Some(2500));
        let y = add_line(&mut s, sim, None, Some(1600), Some(2600));
        s.select(Selection::at(sim, x, Station::Head));
        // 取消勾選 x：x 留著配う（列在清單裡、算保留）；y：あ 0.4、い 0.6 → い
        let plan = s.realign_plan(None, &[x]).unwrap();
        let got: BTreeSet<(Id, Option<Id>, bool)> =
            plan.items.iter().map(|i| (i.line, i.new, i.kept)).collect();
        let want: BTreeSet<_> = [(x, Some(m[3]), true), (y, Some(m[1]), false)]
            .into_iter()
            .collect();
        assert_eq!(got, want);
        assert_eq!(plan.changed(), 1);
        // 取消勾選的列佔著主歌詞行：a 留著配い時，b 配到あ
        let mut s2 = session(TEXT);
        let m2 = main_ids(&s2);
        let sim2 = add_track(&mut s2, TrackRole::Simultaneous);
        let a = add_line(&mut s2, sim2, Some(m2[1]), Some(1500), Some(2500));
        let b = add_line(&mut s2, sim2, None, Some(1500), Some(1900));
        s2.select(Selection::at(sim2, a, Station::Head));
        let plan = s2.realign_plan(None, &[a]).unwrap();
        assert_eq!(
            plan.items.iter().find(|i| i.line == b).unwrap().new,
            Some(m2[0])
        );
        // 只剩保留的列：沒有要改的
        let mut s3 = session(TEXT);
        let m3 = main_ids(&s3);
        let sim3 = add_track(&mut s3, TrackRole::Simultaneous);
        let c = add_line(&mut s3, sim3, Some(m3[3]), Some(1500), Some(2500));
        s3.select(Selection::at(sim3, c, Station::Head));
        assert_eq!(
            s3.realign_plan(None, &[c]).unwrap_err(),
            RealignRefusal::Unchanged
        );
    }

    #[test]
    fn simultaneous_starts_go_in_track_order() {
        let mut s = session(TEXT);
        let m = main_ids(&s);
        let sim = add_track(&mut s, TrackRole::Simultaneous);
        // a、b 都 1.5 開始；b 沒配對，在あ那一組、排在 a（配到い）前面 → b 先挑あ，a 留在い（不在清單裡）
        let a = add_line(&mut s, sim, Some(m[1]), Some(1500), Some(2500));
        let b = add_line(&mut s, sim, None, Some(1500), Some(1900));
        assert_eq!(s.document().tracks[1].lines[0].id, b);
        s.select(Selection::at(sim, a, Station::Head));
        let plan = s.realign_plan(None, &[]).unwrap();
        let got: Vec<(Id, Option<Id>)> = plan.items.iter().map(|i| (i.line, i.new)).collect();
        assert_eq!(got, [(b, Some(m[0]))]);
    }

    #[test]
    fn refusals_on_main_and_translation_tracks() {
        let mut s = session(TEXT);
        let m = main_ids(&s);
        let main = s.document().tracks[0].id;
        s.select(Selection::at(main, m[0], Station::Head));
        assert_eq!(
            s.realign_plan(None, &[]).unwrap_err(),
            RealignRefusal::MainTrack
        );
        let tr = add_track(&mut s, TrackRole::Translation);
        let t = add_line(&mut s, tr, Some(m[0]), None, None);
        s.select(Selection::at(tr, t, Station::Head));
        let rev = s.revision;
        // 翻譯軌只有一行沒有時間的行（保留原配對）：沒有要改的
        assert_eq!(
            s.realign_plan(None, &[]).unwrap_err(),
            RealignRefusal::Unchanged
        );
        s.select(Selection::default());
        assert_eq!(
            s.realign_plan(None, &[]).unwrap_err(),
            RealignRefusal::NoSelection
        );
        // 試算失敗不改文件
        assert_eq!(s.revision, rev);
        assert_eq!(s.realign_commit(rev).unwrap_err(), RealignRefusal::Stale);
    }

    /// 翻譯軌：先照時間、再照行序；沒有時間的行保留；一步復原。
    #[test]
    #[allow(clippy::type_complexity)]
    fn translation_lines_pair_by_time_then_order() {
        // 主歌詞：あ 1.0、い 2.0、空行 3.0、う 4.0
        let mut s = session(TEXT);
        let m = main_ids(&s);
        let tr = add_track(&mut s, TrackRole::Translation);
        // p：1.0、沒配對 → 照時間配あ；r：2.5、沒配對 → 照行序填在あ與う之間 → い；
        // q：沒有自己的時間、原本配う（保留、算佔用）；w：9.0、沒配對 → 後面沒有還沒被佔的行 → 不配對（不在清單裡）
        let p = add_line(&mut s, tr, None, Some(1000), None);
        let r = add_line(&mut s, tr, None, Some(2500), None);
        let q = add_line(&mut s, tr, Some(m[3]), None, None);
        let w = add_line(&mut s, tr, None, Some(9000), None);
        s.select(Selection::at(tr, p, Station::Head));
        let plan = s.realign_plan(None, &[]).unwrap();
        let got: Vec<(Id, Option<Id>, Option<Id>, Option<(i64, i64)>)> = plan
            .items
            .iter()
            .map(|i| (i.line, i.old, i.new, i.shift))
            .collect();
        assert_eq!(
            got,
            vec![(p, None, Some(m[0]), None), (r, None, Some(m[1]), None)]
        );
        s.realign_commit(plan.revision).unwrap();
        assert_eq!(
            [
                pair_of(&s, p),
                pair_of(&s, r),
                pair_of(&s, q),
                pair_of(&s, w)
            ],
            [Some(m[0]), Some(m[1]), Some(m[3]), None]
        );
        s.undo().unwrap();
        assert_eq!([pair_of(&s, p), pair_of(&s, r)], [None, None]);
    }

    /// 有全曲偏移時，預覽寫的開始和歌詞表上看到的一樣（有效時間）。
    #[test]
    fn shifts_are_shown_with_the_song_offset() {
        let mut s = session(&format!("[offset:500]\n{TEXT}"));
        let off = crate::time::offset_of(s.document());
        assert_ne!(off, 0);
        let m = main_ids(&s);
        let tr = add_track(&mut s, TrackRole::Translation);
        let x = add_line(&mut s, tr, Some(m[0]), Some(1000), Some(1800));
        add_line(&mut s, tr, Some(m[1]), None, None);
        let z = add_line(&mut s, tr, Some(m[1]), Some(2000), Some(2600));
        s.select(Selection::at(tr, x, Station::Head));
        let plan = s.realign_plan(None, &[]).unwrap();
        let zi = plan.items.iter().find(|i| i.line == z).unwrap();
        assert_eq!(zi.shift, Some((2000 + off, 4000 + off)));
    }

    #[test]
    fn copied_starts_follow_the_new_pair() {
        let mut s = session(TEXT);
        let m = main_ids(&s);
        let tr = add_track(&mut s, TrackRole::Translation);
        // x：開始 1.0、配あ（照抄あ）；y：開始 1.0、配い——y 和 x 都是 1.0：x 先照時間拿走あ；
        // y 照行序 → い（原配對就是い，不變）。再讓 z：開始 2.0（照抄い）、原配い，但い被 y 佔了 → 照行序找下一行う → 平移到 4.0
        let x = add_line(&mut s, tr, Some(m[0]), Some(1000), Some(1800));
        let y = add_line(&mut s, tr, Some(m[1]), None, None);
        let z = add_line(&mut s, tr, Some(m[1]), Some(2000), Some(2600));
        s.select(Selection::at(tr, x, Station::Head));
        let plan = s.realign_plan(None, &[]).unwrap();
        let zi = plan.items.iter().find(|i| i.line == z).unwrap();
        assert_eq!(
            (zi.old, zi.new, zi.shift),
            (Some(m[1]), Some(m[3]), Some((2000, 4000)))
        );
        assert!(plan.items.iter().all(|i| i.line != x && i.line != y));
        s.realign_commit(plan.revision).unwrap();
        let line = s
            .document()
            .tracks
            .iter()
            .flat_map(|t| t.lines.iter())
            .find(|l| l.id == z)
            .unwrap()
            .clone();
        // 整行平移：行頭 4.0、單位 4.0～4.6（間隔不變）
        assert_eq!(line.start.map(|v| v.get()), Some(4000));
        assert_eq!(
            (
                line.words[0].start.map(|v| v.get()),
                line.words[0].end.map(|v| v.get())
            ),
            (Some(4000), Some(4600))
        );
        // 取消勾選：那一行連同時間保留
        s.undo().unwrap();
        let plan = s.realign_plan(None, &[z]).unwrap_err();
        assert_eq!(plan, RealignRefusal::Unchanged);
    }
}
