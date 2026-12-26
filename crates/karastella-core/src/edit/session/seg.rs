//! 切分的指令（studio-ui §2.2「切分 ▸」；design/tap-flow §5）。
//!
//! - 先試算（[`Session::seg_plan`]）：算出每一行改之前與改之後、會丟的時間、要不要先給你看
//!   （合併、分割：有丟失或聲部不同時才要；依規則重切：一律先預覽，tap-flow §5.3）。
//! - 再套用（[`Session::seg_commit`]）：只接受最近一次試算、而且文件沒變過（修訂號相同）；整個是一個復原步驟。
//! - 翻譯、羅馬字軌的行不切分（整行一個單位，studio-ui §1.9）。
//! - 原地改字（[`SegAction::EditText`]，tap-flow §6.1）也走這一套：會丟時間或換掉起點字（「保留這個時間」）時先給你看。
//!   翻譯、羅馬字軌的行也能改字（整行一個單位）。
//! - 依規則重切：手動調整過的行（`seg_manual`）預設不動，要一併重切得另外勾選（tap-flow §5.3、IR-12）；
//!   帶讀音而範圍會變的行略過（[`crate::edit::seg`]），兩種都算在略過的行數裡給畫面說明。

use super::Session;
use crate::edit::history::{Step, StepLabel, TrackPatch};
use crate::edit::seg::{self, Loss, Rebuilt, SegRefusal};
use crate::edit::selection::{Selection, Station};
use crate::edit::text::{self, KeepChoice};
use crate::ir::{Id, Line, TrackRole};
use crate::segment::Rules;

/// 分割單位時切讀音（tap-flow §5.2）：`cuts` 是讀音文字裡的純量值位置（每個跨到的分割點一個）；`keep`：共用主行的行裡
/// 後段讀音的第一個假名本來有時間時，true＝改成獨立（預設，不丟）、false＝丟掉（先列出）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadingCut {
    pub cuts: Vec<usize>,
    pub keep: bool,
}

/// 分割對話框的讀音列：選的單位上的一份讀音。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SplitReading {
    pub text: String,
    /// 親文字在這個單位文字裡的範圍（純量值，含頭不含尾；跨到後面單位的讀音到這個單位的結尾）
    pub from: usize,
    pub to: usize,
    /// 有時間的假名的位置（讀音文字裡的純量值）
    pub timed: Vec<usize>,
}

/// 切分的指令。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SegAction {
    /// 合併單位（選一個時與後一個合併）
    Merge,
    /// 與前一單位合併
    MergePrev,
    /// 分割選取的單位：`at` 是這個單位文字裡的位元組位置（一個以上）；`reading`：要切讀音時的讀音分割點
    /// （None＝整份讀音跨兩段，tap-flow §5.2）
    Split {
        at: Vec<usize>,
        reading: Option<ReadingCut>,
    },
    /// 依規則重切本行（`all`＝全曲）；`include_manual`：手動調整過的行也重切
    Reseg { all: bool, include_manual: bool },
    /// 原地改字：選取的行改成 `text`；`drop`：取消了「保留這個時間」的單位 id
    EditText { text: String, drop: Vec<Id> },
    /// 原地改字，而且是刪掉被跨到的單位（[`crate::edit::readings::deletion_cut`]）：那份讀音先照 `cut`（讀音文字裡的
    /// 位置一個、留著）拆開，刪掉的單位那一段讀音丟掉、其餘留在剩下的單位（IR-6）
    EditTextCut {
        text: String,
        drop: Vec<Id>,
        cut: ReadingCut,
    },
    /// 好幾行一起改字（全部取代、取代一處讀音）：（軌 id, 行 id, 新的文字）、讀音的每一處；`drop` 同上
    EditLines {
        edits: Vec<(Id, Id, String)>,
        readings: Vec<super::ReadingEdit>,
        drop: Vec<Id>,
    },
    /// 合併範圍裡的單位（範圍要在同一行）
    MergeRange,
    /// 清除範圍的時間（[`Session::range_times`]）
    ClearRange,
    /// 合併 ん 與拉長的母音、雙母音：範圍裡的每一行（沒有範圍時目前這一行）；只併後一個單位只有一個字、
    /// 照切分規則該併的（[`seg::kana_merge`]）
    KanaMerge,
    /// 在錨點間自動均分；`overwrite`：範圍裡已有的時間也重新均分
    Distribute { overwrite: bool },
}

/// 一行的改動。
#[derive(Clone, Debug, PartialEq)]
pub struct SegChange {
    pub track: Id,
    pub before: Line,
    pub after: Line,
    pub losses: Vec<Loss>,
    /// 合成一個的單位裡聲部或強調不同的：預設留起點字那一個的，用 [`Session::seg_choose`] 改選
    pub attr_choices: Vec<seg::AttrChoice>,
    /// 換掉起點字、預設保留時間的項目（原地改字）
    pub choices: Vec<KeepChoice>,
    /// 親文字被改到、丟掉的讀音（原地改字）
    pub readings_lost: Vec<crate::edit::text::ReadingLoss>,
    /// 取代時改到的讀音
    pub readings_changed: Vec<crate::edit::readings::ReadingChange>,
}

/// 試算的結果。
#[derive(Clone, Debug, PartialEq)]
pub struct SegPlan {
    pub revision: u64,
    /// 復原步驟的名稱：seg_merge、seg_split、seg_reseg
    pub kind: &'static str,
    pub changes: Vec<SegChange>,
    /// 依規則重切略過的行：手動調整過的、帶讀音的
    pub skipped_manual: usize,
    pub skipped_readings: usize,
    /// 要不要先給你看
    pub needs_review: bool,
    pub selection_after: Selection,
    /// 套用後的 next_id
    next_id: Id,
}

impl SegPlan {
    pub fn losses(&self) -> usize {
        self.changes.iter().map(|c| c.losses.len()).sum()
    }
}

/// 不做的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegPlanRefusal {
    ReadOnly,
    NoSelection,
    /// 翻譯、羅馬字軌的行
    NotSegmentable,
    Seg(SegRefusal),
    /// 依規則重切：沒有要改的行
    NothingToDo,
    /// 套用時文件已經變了（或沒有試算）：要重新試算
    Stale,
    /// 合併範圍：範圍跨了好幾行
    RangeAcrossLines,
    /// 自動均分：範圍前面或後面找不到有時間的錨點
    NoAnchor,
}

/// 這一行的單位換過了（多了、少了、換成別的）。
fn units_moved(c: &SegChange) -> bool {
    let ids = |l: &Line| l.words.iter().map(|w| w.id).collect::<Vec<_>>();
    ids(&c.before) != ids(&c.after)
}

/// 有一端（游標或錨點）那一行的單位換過了：範圍記的「第幾個」已經不是原來的字，只留游標（超過單位數時停在最後一個）。
/// 留著的話，刪掉前三個字之後，剩下的字會自動被選起來，再按一次刪除就刪到沒選過的。
fn settle_selection(plan: &mut SegPlan) {
    let mut sel = plan.selection_after;
    let moved = |l: Id| {
        plan.changes
            .iter()
            .find(|c| c.before.id == l && units_moved(c))
    };
    let here = sel.line.and_then(|(_, l)| moved(l));
    if here.is_some() || sel.anchor.is_some_and(|(l, _)| moved(l).is_some()) {
        sel.anchor = None;
    }
    if let (Some(c), Station::Unit(u)) = (here, sel.station) {
        sel.station = match c.after.words.len() {
            0 => Station::Head,
            n => Station::Unit(u.min(n - 1)),
        };
    }
    plan.selection_after = sel;
}

impl Session {
    /// 試算切分的指令（不改文件）；結果留著，給 [`Session::seg_commit`] 套用。
    pub fn seg_plan(
        &mut self,
        action: SegAction,
        rules: &Rules,
    ) -> Result<SegPlan, SegPlanRefusal> {
        let mut plan = self.seg_plan_new(action, rules)?;
        settle_selection(&mut plan);
        // 重算（勾選改了）：選過留哪一種聲部與強調的照舊
        if self.seg_chosen.0 == self.revision {
            for (&w, &k) in &self.seg_chosen.1 {
                choose_attr(&mut plan, w, k);
            }
        }
        self.seg_pending = Some(plan.clone());
        Ok(plan)
    }

    /// 影響預覽裡，合成一個的單位 `word` 改留第 `option` 種聲部與強調（[`seg::AttrChoice`]）；沒有這一項時 false。
    pub fn seg_choose(&mut self, word: Id, option: usize) -> bool {
        let revision = self.revision;
        let Some(plan) = self.seg_pending.as_mut().filter(|p| p.revision == revision) else {
            return false;
        };
        if !choose_attr(plan, word, option) {
            return false;
        }
        if self.seg_chosen.0 != revision {
            self.seg_chosen = (revision, std::collections::BTreeMap::new());
        }
        self.seg_chosen.1.insert(word, option);
        true
    }

    /// 影響預覽按了取消：試算與選過留哪一個的都不留（文件沒變，下一次預覽的單位編號會相同）。
    pub fn seg_forget(&mut self) {
        self.seg_pending = None;
        self.seg_chosen.1.clear();
    }

    fn seg_plan_new(
        &mut self,
        action: SegAction,
        rules: &Rules,
    ) -> Result<SegPlan, SegPlanRefusal> {
        self.seg_pending = None;
        if self.read_only().is_some() {
            return Err(SegPlanRefusal::ReadOnly);
        }
        let mut next = self.doc.next_id.get();
        let mut alloc = move || {
            let id = Id::new(next).unwrap_or_else(|| unreachable!());
            next = next.saturating_add(1);
            id
        };
        if let SegAction::ClearRange | SegAction::Distribute { .. } = action {
            let distribute = match action {
                SegAction::Distribute { overwrite } => Some(overwrite),
                _ => None,
            };
            let (track, changed, losses) = self
                .range_times(distribute)
                .ok_or(SegPlanRefusal::NoSelection)?;
            if changed.is_empty() {
                return Err(if distribute.is_some() {
                    SegPlanRefusal::NoAnchor
                } else {
                    SegPlanRefusal::Seg(SegRefusal::Unchanged)
                });
            }
            let mut sel = self.selection;
            sel.anchor = self.selection.anchor;
            let review = distribute == Some(true) && !losses.is_empty();
            let mut changes: Vec<SegChange> = changed
                .into_iter()
                .map(|(before, after)| SegChange {
                    track,
                    before,
                    after,
                    losses: Vec::new(),
                    attr_choices: Vec::new(),
                    choices: Vec::new(),
                    readings_lost: Vec::new(),
                    readings_changed: Vec::new(),
                })
                .collect();
            for l in losses {
                if let Some(c) = changes.iter_mut().find(|c| {
                    c.before.id == l.word || c.before.words.iter().any(|w| w.id == l.word)
                }) {
                    c.losses.push(l);
                }
            }
            let plan = SegPlan {
                revision: self.revision,
                kind: if distribute.is_some() {
                    "distribute"
                } else {
                    "clear_range"
                },
                changes,
                skipped_manual: 0,
                skipped_readings: 0,
                needs_review: review,
                selection_after: sel,
                next_id: self.doc.next_id,
            };
            self.seg_pending = Some(plan.clone());
            return Ok(plan);
        }
        if action == SegAction::MergeRange {
            let r = self
                .range()
                .ok_or(SegPlanRefusal::Seg(SegRefusal::NoUnit))?;
            if r.start.0 != r.end.0 {
                return Err(SegPlanRefusal::RangeAcrossLines);
            }
            let ti = self
                .doc
                .tracks
                .iter()
                .position(|t| t.id == r.track)
                .ok_or(SegPlanRefusal::NoSelection)?;
            let track = &self.doc.tracks[ti];
            if !matches!(track.role, TrackRole::Main | TrackRole::Simultaneous) {
                return Err(SegPlanRefusal::NotSegmentable);
            }
            let line = &track.lines[r.start.0];
            let mut ranges = seg::ranges_of(line);
            let (lo, hi) = (r.start.1, r.end.1);
            if hi <= lo {
                return Err(SegPlanRefusal::Seg(SegRefusal::NoUnit));
            }
            let end = ranges[hi].end;
            ranges[lo].end = end;
            ranges.drain(lo + 1..=hi);
            let mut out = seg::rebuild(line, &ranges, &mut alloc).map_err(SegPlanRefusal::Seg)?;
            out.line.seg_manual = true;
            let review = !out.losses.is_empty() || !out.attr_choices.is_empty();
            let sel = Selection::at(track.id, line.id, Station::Unit(lo));
            let plan = SegPlan {
                revision: self.revision,
                kind: "seg_merge",
                changes: vec![change(track.id, line, out)],
                skipped_manual: 0,
                skipped_readings: 0,
                needs_review: review,
                selection_after: sel,
                next_id: Id::new(alloc().get()).unwrap_or(self.doc.next_id),
            };
            self.seg_pending = Some(plan.clone());
            return Ok(plan);
        }
        if let SegAction::EditLines {
            edits,
            readings,
            drop,
        } = &action
        {
            // 每一行要改的（新的文字, 讀音的每一處）：照歌詞表的順序
            type Todo<'a> = (Option<&'a str>, Vec<crate::edit::readings::ReadingSpot<'a>>);
            let mut todo: std::collections::BTreeMap<(usize, usize), Todo<'_>> =
                std::collections::BTreeMap::new();
            for (t, l, new) in edits {
                let at = self.locate(*t, *l).ok_or(SegPlanRefusal::Stale)?;
                todo.entry(at).or_default().0 = Some(new);
            }
            for e in readings {
                let at = self.locate(e.track, e.line).ok_or(SegPlanRefusal::Stale)?;
                todo.entry(at)
                    .or_default()
                    .1
                    .push((e.nth, e.start, e.end, &e.with));
            }
            let mut order: std::collections::HashMap<(usize, usize), usize> =
                std::collections::HashMap::new();
            for (i, r) in self.rows.iter().enumerate() {
                order.entry((r.track, r.line)).or_insert(i);
            }
            let mut todo: Vec<_> = todo.into_iter().collect();
            todo.sort_by_key(|(at, _)| order.get(at).copied().unwrap_or(usize::MAX));
            let mut changes = Vec::new();
            for ((ti, li), (new, spots)) in todo {
                let track = &self.doc.tracks[ti];
                let segmentable = matches!(track.role, TrackRole::Main | TrackRole::Simultaneous);
                let before = &track.lines[li];
                let mut line = before.clone();
                // 先換讀音、再改字：親文字也被改到的讀音照原地改字的規則處理
                let changed = crate::edit::readings::replace_in_line(&mut line, &spots);
                let edited = match new {
                    Some(new) => text::edit_text(&line, new, rules, segmentable, drop, &mut alloc),
                    None => Err(SegRefusal::Unchanged),
                };
                match edited {
                    Ok(e) => changes.push(SegChange {
                        track: track.id,
                        before: before.clone(),
                        after: e.line,
                        losses: e.losses,
                        attr_choices: e.attr_choices,
                        choices: e.choices,
                        readings_lost: e.readings_lost,
                        readings_changed: changed,
                    }),
                    Err(SegRefusal::Unchanged) if !changed.is_empty() => changes.push(SegChange {
                        track: track.id,
                        before: before.clone(),
                        after: line,
                        losses: Vec::new(),
                        attr_choices: Vec::new(),
                        choices: Vec::new(),
                        readings_lost: Vec::new(),
                        readings_changed: changed,
                    }),
                    Err(SegRefusal::Unchanged) => {}
                    Err(e) => return Err(SegPlanRefusal::Seg(e)),
                }
            }
            if changes.is_empty() {
                return Err(SegPlanRefusal::NothingToDo);
            }
            let mut sel = self.selection;
            if let Some((t, l)) = sel.line
                && let Some(c) = changes.iter().find(|c| c.track == t && c.before.id == l)
                && let Station::Unit(u) = sel.station
            {
                sel.station = match c.after.words.len() {
                    0 => Station::Head,
                    n => Station::Unit(u.min(n - 1)),
                };
            }
            // 只取代一處讀音、沒有丟時間：直接套用
            let one = edits.is_empty() && readings.len() == 1;
            let clean = changes
                .iter()
                .flat_map(|c| &c.readings_changed)
                .all(|r| r.times.is_empty() && !r.after.is_empty());
            let plan = SegPlan {
                revision: self.revision,
                kind: if one {
                    "replace_reading"
                } else {
                    "replace_all"
                },
                changes,
                skipped_manual: 0,
                skipped_readings: 0,
                needs_review: !(one && clean),
                selection_after: sel,
                next_id: Id::new(alloc().get()).unwrap_or(self.doc.next_id),
            };
            self.seg_pending = Some(plan.clone());
            return Ok(plan);
        }
        let mut cut_lost: Vec<crate::edit::text::ReadingLoss> = Vec::new();
        if let SegAction::KanaMerge = action {
            let (tid, lid) = self.selection.line.ok_or(SegPlanRefusal::NoSelection)?;
            let targets: Vec<(Id, Id)> = match self.range_lines() {
                Some((t, ls)) => ls.into_iter().map(|(l, _)| (t, l)).collect(),
                None => vec![(tid, lid)],
            };
            let mut changes = Vec::new();
            let mut readings = 0;
            for (t, l) in targets {
                let Some((ti, li)) = self.locate(t, l) else {
                    continue;
                };
                let line = &self.doc.tracks[ti].lines[li];
                match seg::kana_merge(line, rules, &mut alloc) {
                    Ok(r) => changes.push(change(t, line, r)),
                    Err(SegRefusal::HasReadings) => readings += 1,
                    Err(_) => {}
                }
            }
            if changes.is_empty() {
                return Err(SegPlanRefusal::NothingToDo);
            }
            let mut sel = self.selection;
            sel.anchor = None;
            if matches!(sel.station, Station::Unit(_)) {
                sel.station = Station::Head;
            }
            let plan = SegPlan {
                revision: self.revision,
                kind: "seg_kana_merge",
                changes,
                skipped_manual: 0,
                skipped_readings: readings,
                needs_review: true,
                selection_after: sel,
                next_id: Id::new(alloc().get()).unwrap_or(self.doc.next_id),
            };
            self.seg_pending = Some(plan.clone());
            return Ok(plan);
        }
        let plan = match action {
            SegAction::Reseg {
                all: true,
                include_manual,
            } => {
                let mut changes = Vec::new();
                let (mut manual, mut readings) = (0, 0);
                for t in &self.doc.tracks {
                    if !matches!(t.role, TrackRole::Main | TrackRole::Simultaneous) {
                        continue;
                    }
                    for l in &t.lines {
                        if l.seg_manual && !include_manual {
                            if !l.words.is_empty() {
                                manual += 1;
                            }
                            continue;
                        }
                        match seg::resegment(l, rules, &mut alloc) {
                            Ok(r) => changes.push(change(t.id, l, r)),
                            Err(SegRefusal::HasReadings) => readings += 1,
                            Err(_) => {}
                        }
                    }
                }
                if changes.is_empty() {
                    return Err(SegPlanRefusal::NothingToDo);
                }
                SegPlan {
                    revision: self.revision,
                    kind: "seg_reseg",
                    changes,
                    skipped_manual: manual,
                    skipped_readings: readings,
                    needs_review: true,
                    selection_after: self.selection,
                    next_id: Id::new(alloc().get()).unwrap_or(self.doc.next_id),
                }
            }
            _ => {
                let (t, l) = self.selection.line.ok_or(SegPlanRefusal::NoSelection)?;
                let (ti, li) = self.locate(t, l).ok_or(SegPlanRefusal::NoSelection)?;
                let track = &self.doc.tracks[ti];
                let segmentable = matches!(track.role, TrackRole::Main | TrackRole::Simultaneous);
                if !segmentable
                    && !matches!(
                        action,
                        SegAction::EditText { .. } | SegAction::EditTextCut { .. }
                    )
                {
                    return Err(SegPlanRefusal::NotSegmentable);
                }
                let line = &track.lines[li];
                let unit = match self.selection.station {
                    Station::Unit(i) => Some(i),
                    Station::Head if !line.words.is_empty() => Some(0),
                    _ => None,
                };
                let edit = match &action {
                    SegAction::EditText { text, drop } => Some((text, drop, None)),
                    SegAction::EditTextCut { text, drop, cut } => Some((text, drop, Some(cut))),
                    _ => None,
                };
                if let Some((new, drop, cut)) = edit {
                    // 刪掉被跨到的單位：讀音先在拿掉的與留下的單位之間拆開
                    let mut cut_line = line.clone();
                    let mut cut_lost = Vec::new();
                    if let Some(c) = cut {
                        let (bound, _, _) = crate::edit::readings::deletion_cut(line, new)
                            .ok_or(SegPlanRefusal::Seg(SegRefusal::HasReadings))?;
                        cut_lost =
                            crate::edit::readings::cut_at(&mut cut_line, &[bound], &c.cuts, c.keep)
                                .map_err(|_| SegPlanRefusal::Seg(SegRefusal::HasReadings))?;
                    }
                    let mut e =
                        text::edit_text(&cut_line, new, rules, segmentable, drop, &mut alloc)
                            .map_err(SegPlanRefusal::Seg)?;
                    for (w, t, times) in cut_lost {
                        if !times.is_empty() {
                            e.readings_lost.push(text::ReadingLoss {
                                word: cut_line.words.get(w).map_or(line.id, |x| x.id),
                                text: t,
                                times,
                            });
                        }
                    }
                    let n = e.line.words.len();
                    let mut sel = self.selection;
                    if matches!(sel.station, Station::Unit(_)) {
                        sel.station = match (unit, n) {
                            (_, 0) => Station::Head,
                            (Some(u), n) => Station::Unit(u.min(n - 1)),
                            (None, _) => Station::Unit(0),
                        };
                    }
                    let review = !e.losses.is_empty()
                        || !e.choices.is_empty()
                        || !e.attr_choices.is_empty()
                        || !e.readings_lost.is_empty();
                    let plan = SegPlan {
                        revision: self.revision,
                        kind: "edit_text",
                        changes: vec![SegChange {
                            track: track.id,
                            before: line.clone(),
                            after: e.line,
                            losses: e.losses,
                            attr_choices: e.attr_choices,
                            choices: e.choices,
                            readings_lost: e.readings_lost.clone(),
                            readings_changed: Vec::new(),
                        }],
                        skipped_manual: 0,
                        skipped_readings: 0,
                        needs_review: review,
                        selection_after: sel,
                        next_id: Id::new(alloc().get()).unwrap_or(self.doc.next_id),
                    };
                    self.seg_pending = Some(plan.clone());
                    return Ok(plan);
                }
                let (rebuilt, after_unit) = match &action {
                    SegAction::Merge => {
                        let i = unit.ok_or(SegPlanRefusal::Seg(SegRefusal::NoUnit))?;
                        (seg::merge(line, i, &mut alloc), i)
                    }
                    SegAction::MergePrev => {
                        let i = unit
                            .filter(|&i| i > 0)
                            .ok_or(SegPlanRefusal::Seg(SegRefusal::NoUnit))?;
                        (seg::merge(line, i - 1, &mut alloc), i - 1)
                    }
                    SegAction::Split { at, reading } => {
                        let i = unit.ok_or(SegPlanRefusal::Seg(SegRefusal::NoUnit))?;
                        let mut r = seg::split(line, i, at, &mut alloc);
                        if let (Ok(rb), Some(cut)) = (r.as_mut(), reading) {
                            let last = i + rb.line.words.len() - line.words.len();
                            match crate::edit::readings::cut_across(
                                &mut rb.line,
                                i,
                                last,
                                &cut.cuts,
                                cut.keep,
                            ) {
                                Ok(lost) => {
                                    cut_lost = lost
                                        .into_iter()
                                        .map(|(w, text, times)| crate::edit::text::ReadingLoss {
                                            word: rb.line.words[w].id,
                                            text,
                                            times,
                                        })
                                        .collect();
                                }
                                Err(_) => {
                                    return Err(SegPlanRefusal::Seg(SegRefusal::HasReadings));
                                }
                            }
                        }
                        (r, i)
                    }
                    SegAction::EditText { .. }
                    | SegAction::EditTextCut { .. }
                    | SegAction::EditLines { .. }
                    | SegAction::MergeRange
                    | SegAction::ClearRange
                    | SegAction::KanaMerge
                    | SegAction::Distribute { .. } => unreachable!(),
                    SegAction::Reseg { include_manual, .. } => {
                        if line.seg_manual && !*include_manual {
                            return Err(SegPlanRefusal::NothingToDo);
                        }
                        (seg::resegment(line, rules, &mut alloc), unit.unwrap_or(0))
                    }
                };
                let r = match rebuilt {
                    Ok(r) => r,
                    Err(SegRefusal::Unchanged) if matches!(action, SegAction::Reseg { .. }) => {
                        return Err(SegPlanRefusal::NothingToDo);
                    }
                    Err(e) => return Err(SegPlanRefusal::Seg(e)),
                };
                let n = r.line.words.len();
                let mut sel = self.selection;
                if matches!(sel.station, Station::Unit(_) | Station::Head) && n > 0 {
                    sel.station = Station::Unit(after_unit.min(n - 1));
                }
                let reseg = matches!(action, SegAction::Reseg { .. });
                let review = reseg
                    || !r.losses.is_empty()
                    || !r.attr_choices.is_empty()
                    || !cut_lost.is_empty();
                let kind = match action {
                    SegAction::Merge | SegAction::MergePrev => "seg_merge",
                    SegAction::Split { .. } => "seg_split",
                    SegAction::Reseg { .. } => "seg_reseg",
                    SegAction::EditText { .. } | SegAction::EditTextCut { .. } => "edit_text",
                    SegAction::EditLines { .. }
                    | SegAction::MergeRange
                    | SegAction::ClearRange
                    | SegAction::KanaMerge
                    | SegAction::Distribute { .. } => {
                        unreachable!()
                    }
                };
                SegPlan {
                    revision: self.revision,
                    kind,
                    changes: vec![{
                        let mut c = change(track.id, line, r);
                        c.readings_lost = cut_lost;
                        c
                    }],
                    skipped_manual: 0,
                    skipped_readings: 0,
                    needs_review: review,
                    selection_after: sel,
                    next_id: Id::new(alloc().get()).unwrap_or(self.doc.next_id),
                }
            }
        };
        self.seg_pending = Some(plan.clone());
        Ok(plan)
    }

    /// 套用最近一次試算（修訂號要相同）；一個復原步驟。
    /// 讀進來已經切好（`seg_manual`）、有單位比 `rules` 粗的行（比規則細的不算）：主軌與同時歌詞軌，照文件順序
    /// （軌 id, 行 id）。打點會照現在的單位停，「依規則重切本行…」可以改成照規則。
    #[must_use]
    pub fn seg_differs(&self, rules: &Rules) -> Vec<(Id, Id)> {
        let mut out = Vec::new();
        for t in &self.doc.tracks {
            if !matches!(t.role, TrackRole::Main | TrackRole::Simultaneous) {
                continue;
            }
            for l in t.lines.iter().filter(|l| l.seg_manual) {
                if seg::differs_from_rules(l, rules) {
                    out.push((t.id, l.id));
                }
            }
        }
        out
    }

    pub fn seg_commit(&mut self, revision: u64) -> Result<super::ChangeSet, SegPlanRefusal> {
        let plan = self.seg_pending.take().ok_or(SegPlanRefusal::Stale)?;
        if plan.revision != revision || self.revision != revision {
            return Err(SegPlanRefusal::Stale);
        }
        let mut patches: Vec<TrackPatch> = Vec::new();
        let mut lines = Vec::new();
        for c in &plan.changes {
            let Some((ti, li)) = self.locate(c.track, c.before.id) else {
                return Err(SegPlanRefusal::Stale);
            };
            self.doc.tracks[ti].lines[li] = c.after.clone();
            lines.push(c.before.id);
            match patches.iter_mut().find(|p| p.track == c.track) {
                Some(p) => p
                    .lines
                    .push((c.before.id, c.before.clone(), c.after.clone())),
                None => patches.push(TrackPatch::changed(
                    c.track,
                    vec![(c.before.id, c.before.clone(), c.after.clone())],
                    None,
                )),
            }
        }
        // 用掉的 id 不再發（ir-reference §8）；沒用到的號碼跳過也沒關係
        if plan.next_id.get() > self.doc.next_id.get() {
            self.doc.next_id = plan.next_id;
        }
        let single = plan.changes.len() == 1;
        let at = if single {
            let c = &plan.changes[0];
            let unit = match plan.selection_after.station {
                Station::Unit(i) if plan.selection_after.line == Some((c.track, c.before.id)) => {
                    Some(i)
                }
                _ => None,
            };
            Some((c.track, c.before.id, unit))
        } else {
            None
        };
        self.history.push(Step {
            label: StepLabel {
                kind: plan.kind,
                at,
                value: None,
                count: plan.changes.len(),
            },
            patches,
            meta: None,
            singers: None,
            tracks: None,
            settings: None,
            stakes: None,
            source: None,
            before: self.selection,
            after: plan.selection_after,
        });
        self.selection = plan.selection_after;
        // 多段選取的其他段也是記第幾個單位
        if plan.changes.iter().any(units_moved) {
            self.clear_segments();
        }
        self.revision += 1;
        self.rebuild_rows();
        Ok(self.change_set(lines, false))
    }

    /// 試算後不需要給你看就直接套用；需要的話回傳試算結果（畫面開預覽）。
    pub fn seg_apply(
        &mut self,
        action: SegAction,
        rules: &Rules,
    ) -> Result<Result<super::ChangeSet, SegPlan>, SegPlanRefusal> {
        self.seg_chosen.1.clear();
        let plan = self.seg_plan(action, rules)?;
        if plan.needs_review {
            return Ok(Err(plan));
        }
        self.seg_commit(plan.revision).map(Ok)
    }
}

/// 試算好的變更裡，單位 `word` 改留第 `option` 種聲部與強調；沒有這一項時 false。
fn choose_attr(plan: &mut SegPlan, word: Id, option: usize) -> bool {
    for c in &mut plan.changes {
        let Some(a) = c.attr_choices.iter_mut().find(|a| a.word == word) else {
            continue;
        };
        let Some(&(_, part, emphasis)) = a.options.get(option) else {
            return false;
        };
        a.chosen = option;
        if let Some(w) = c.after.words.iter_mut().find(|w| w.id == word) {
            w.part = part;
            w.emphasis = emphasis;
        }
        return true;
    }
    false
}

fn change(track: Id, before: &Line, r: Rebuilt) -> SegChange {
    SegChange {
        track,
        before: before.clone(),
        after: r.line,
        losses: r.losses,
        attr_choices: r.attr_choices,
        choices: Vec::new(),
        readings_lost: Vec::new(),
        readings_changed: Vec::new(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::edit::open::{OpenRequest, open_lyrics};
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

    fn texts(s: &Session, k: usize) -> Vec<String> {
        s.document().main_track().unwrap().lines[k]
            .words
            .iter()
            .map(|w| w.text.clone())
            .collect()
    }

    fn select(s: &mut Session, k: usize, st: Station) {
        let t = s.document().main_track().unwrap();
        let sel = Selection::at(t.id, t.lines[k].id, st);
        s.select(sel);
    }

    /// 聲部不同的兩個單位合併：先給你看、預設留前一個；改選後一個，套用出來就是後一個的（tap-flow §5.1）。
    #[test]
    fn merging_units_lets_you_choose_the_part() {
        use crate::ir::Part;
        let rules = Rules::default();
        let merged = |pick: Option<usize>| {
            let mut s = session("[00:01.00]<00:01.00>あ<00:02.00>い<00:03.00>う<00:04.00>\n");
            let t = s.document().main_track().unwrap();
            let (tid, lid) = (t.id, t.lines[0].id);
            s.doc.tracks[0].lines[0].words[1].part = Some(Part::Backing);
            s.select(Selection::at(tid, lid, Station::Unit(0)));
            let plan = s.seg_apply(SegAction::Merge, &rules).unwrap().unwrap_err();
            assert!(plan.needs_review);
            let c = plan.changes[0].attr_choices[0].clone();
            assert_eq!((c.options.len(), c.chosen), (2, 0));
            if let Some(k) = pick {
                assert!(s.seg_choose(c.word, k));
                assert!(!s.seg_choose(c.word, 9));
                // 重算之後照舊
                let again = s.seg_plan(SegAction::Merge, &rules).unwrap();
                assert_eq!(again.changes[0].attr_choices[0].chosen, k);
            }
            s.seg_commit(plan.revision).unwrap();
            s.document().main_track().unwrap().lines[0].words[0].part
        };
        assert_eq!(merged(None), None);
        assert_eq!(merged(Some(1)), Some(Part::Backing));
        assert_eq!(merged(Some(0)), None);
    }

    /// 預覽按了取消：選過留哪一個的不帶到下一次（文件沒變，單位的編號會相同）。
    #[test]
    fn a_cancelled_preview_forgets_the_choice() {
        use crate::ir::Part;
        let rules = Rules::default();
        let mut s = session("[00:01.00]<00:01.00>あ<00:02.00>い<00:03.00>う<00:04.00>\n");
        s.doc.tracks[0].lines[0].words[1].part = Some(Part::Backing);
        select(&mut s, 0, Station::Unit(0));
        let word = s.seg_plan(SegAction::Merge, &rules).unwrap().changes[0].attr_choices[0].word;
        assert!(s.seg_choose(word, 1));
        s.seg_forget();
        assert!(!s.seg_choose(word, 1), "試算也不留");
        let again = s.seg_plan(SegAction::Merge, &rules).unwrap();
        assert_eq!(again.changes[0].attr_choices[0].chosen, 0);
    }

    #[test]
    fn merge_without_loss_applies_directly_and_undoes() {
        // 沒有逐字時間的行：每行一個單位；先分割再合併
        let mut s = session("[00:01.00]たい\n");
        select(&mut s, 0, Station::Unit(0));
        let r = s.seg_apply(
            SegAction::Split {
                at: vec!["た".len()],
                reading: None,
            },
            &Rules::default(),
        );
        let cs = r.unwrap().unwrap();
        assert_eq!(texts(&s, 0), ["た", "い"]);
        assert_eq!(cs.undo.as_ref().unwrap().kind, "seg_split");
        assert!(cs.dirty && s.document().main_track().unwrap().lines[0].seg_manual);
        // 新的單位 id 用 next_id 發，next_id 前進
        let new_id = s.document().main_track().unwrap().lines[0].words[1].id;
        assert!(new_id.get() < s.document().next_id.get());
        s.seg_apply(SegAction::Merge, &Rules::default())
            .unwrap()
            .unwrap();
        assert_eq!(texts(&s, 0), ["たい"]);
        s.undo().unwrap();
        assert_eq!(texts(&s, 0), ["た", "い"]);
        s.undo().unwrap();
        assert_eq!(texts(&s, 0), ["たい"]);
        assert!(!s.dirty());
        s.redo().unwrap();
        assert_eq!(texts(&s, 0), ["た", "い"]);
    }

    #[test]
    fn merge_with_loss_needs_review_and_rejects_stale_plans() {
        let mut s = session("[00:01.00]<00:01.00>た<00:01.30>い<00:02.00>\n");
        select(&mut s, 0, Station::Unit(1));
        // 與前一單位合併：「い」的 1.30 會丟 → 先給你看
        let plan = match s
            .seg_apply(SegAction::MergePrev, &Rules::default())
            .unwrap()
        {
            Err(p) => p,
            Ok(_) => panic!("要先給你看"),
        };
        assert!(plan.needs_review && plan.losses() == 1);
        assert_eq!(plan.changes[0].losses[0].value.get(), 1300);
        assert_eq!(texts(&s, 0), ["た", "い"]);
        // 文件變了：舊的試算不能套用
        s.apply_time(crate::edit::actions::TimeAction::Nudge {
            station: Station::Unit(1),
            delta: 10,
        })
        .unwrap();
        assert_eq!(
            s.seg_commit(plan.revision).unwrap_err(),
            SegPlanRefusal::Stale
        );
        // 重新試算後套用；選取停在合併後的單位
        select(&mut s, 0, Station::Unit(0));
        let plan = s.seg_plan(SegAction::Merge, &Rules::default()).unwrap();
        assert_eq!(plan.changes[0].losses[0].value.get(), 1310);
        let cs = s.seg_commit(plan.revision).unwrap();
        assert_eq!(texts(&s, 0), ["たい"]);
        assert_eq!(cs.selection.station, Station::Unit(0));
    }

    #[test]
    fn kana_merge_joins_only_moraic_nasals_and_vowel_runs_in_one_character_units() {
        // 已經一字一格（各有時間）的行，只把 ん 與雙母音併進前一拍；被併掉的開始列出；可以復原
        let mut s =
            session("[00:01.00]<00:01.00>も<00:01.30>ん<00:01.60>だ<00:01.90>い<00:02.20>\n");
        select(&mut s, 0, Station::Head);
        let on = Rules {
            hatsuon: true,
            vowel_long: true,
            vowel_pair: true,
            ..Rules::default()
        };
        // 規則關著：沒有要併的
        assert_eq!(
            s.seg_plan(SegAction::KanaMerge, &Rules::default())
                .unwrap_err(),
            SegPlanRefusal::NothingToDo
        );
        let plan = s.seg_plan(SegAction::KanaMerge, &on).unwrap();
        assert!(plan.needs_review);
        assert_eq!(plan.losses(), 2, "ん 與 い 的開始");
        s.seg_commit(plan.revision).unwrap();
        assert_eq!(texts(&s, 0), ["もん", "だい"]);
        let l = &s.document().main_track().unwrap().lines[0];
        assert!(l.seg_manual);
        assert_eq!(
            l.words
                .iter()
                .map(|w| w.start.map(crate::ir::Ms::get))
                .collect::<Vec<_>>(),
            [Some(1_000), Some(1_600)]
        );
        // 再一次：沒有要併的；復原回到一字一格
        assert_eq!(
            s.seg_plan(SegAction::KanaMerge, &on).unwrap_err(),
            SegPlanRefusal::NothingToDo
        );
        s.undo().unwrap();
        assert_eq!(texts(&s, 0), ["も", "ん", "だ", "い"]);
    }

    #[test]
    fn reseg_all_skips_manual_lines_and_previews() {
        // 第一行讀入時就有逐字時間＝手動切好的（IR-12）；第二、三行只有行頭
        let mut s = session(
            "[00:01.00]<00:01.00>なっ<00:01.50>た<00:02.00>\n[00:03.00]なった\n[00:05.00]きゃーあ\n",
        );
        let all = SegAction::Reseg {
            all: true,
            include_manual: false,
        };
        let plan = s.seg_plan(all.clone(), &Rules::default()).unwrap();
        assert!(plan.needs_review && plan.skipped_manual == 1);
        assert_eq!(plan.changes.len(), 2);
        let cs = s.seg_commit(plan.revision).unwrap();
        assert_eq!(texts(&s, 1), ["なっ", "た"]);
        assert_eq!(texts(&s, 2), ["きゃー", "あ"]);
        // 行頭留著（行的欄位不動）
        let l = &s.document().main_track().unwrap().lines[1];
        assert_eq!(l.start.map(crate::ir::Ms::get), Some(3000));
        assert!(!l.seg_manual);
        assert_eq!(cs.undo.unwrap().count, 2);
        // 再重切一次：沒有要改的
        assert_eq!(
            s.seg_plan(all, &Rules::default()).unwrap_err(),
            SegPlanRefusal::NothingToDo
        );
        // 一步復原兩行
        s.undo().unwrap();
        assert_eq!(texts(&s, 1), ["なった"]);
        assert_eq!(texts(&s, 2), ["きゃーあ"]);
    }

    #[test]
    fn edit_text_keeps_a_corrected_start_and_undoes() {
        let mut s = session("[00:01.00]<00:01.00>か<00:01.20>き<00:01.50>\n");
        select(&mut s, 0, Station::Unit(1));
        // 改錯字：保留時間的選項要先給你看
        let edit = |drop: Vec<Id>| SegAction::EditText {
            text: "かぎ".into(),
            drop,
        };
        let plan = match s.seg_apply(edit(Vec::new()), &Rules::default()).unwrap() {
            Err(p) => p,
            Ok(_) => panic!("要先給你看"),
        };
        let c = &plan.changes[0];
        assert_eq!(c.choices.len(), 1);
        assert!(c.choices[0].keep && c.losses.is_empty());
        // 取消勾選再試算：丟一個時間
        let id = c.choices[0].word;
        let plan = s.seg_plan(edit(vec![id]), &Rules::default()).unwrap();
        assert_eq!(plan.losses(), 1);
        // 照預設套用
        let plan = s.seg_plan(edit(Vec::new()), &Rules::default()).unwrap();
        let cs = s.seg_commit(plan.revision).unwrap();
        assert_eq!(texts(&s, 0), ["か", "ぎ"]);
        assert_eq!(cs.undo.unwrap().kind, "edit_text");
        let w = &s.document().main_track().unwrap().lines[0].words[1];
        assert_eq!(w.start.map(crate::ir::Ms::get), Some(1200));
        // 只加字、沒有丟失：直接套用
        let r = s.seg_apply(
            SegAction::EditText {
                text: "かぎく".into(),
                drop: Vec::new(),
            },
            &Rules::default(),
        );
        assert!(r.unwrap().is_ok());
        assert_eq!(texts(&s, 0), ["か", "ぎ", "く"]);
        s.undo().unwrap();
        s.undo().unwrap();
        assert_eq!(texts(&s, 0), ["か", "き"]);
    }

    #[test]
    fn translation_lines_are_not_segmented() {
        use crate::ir::{Track, Word};
        let mut s = session("[00:01.00]あ\n");
        let mut tr = Track::new(Id::new(90).unwrap(), TrackRole::Translation);
        let mut l = Line::new(Id::new(91).unwrap());
        l.words = vec![Word::new(Id::new(92).unwrap(), "ab")];
        tr.lines.push(l);
        s.doc.tracks.push(tr);
        s.rebuild_rows();
        s.select(Selection::at(
            Id::new(90).unwrap(),
            Id::new(91).unwrap(),
            Station::Unit(0),
        ));
        assert_eq!(
            s.seg_plan(
                SegAction::Split {
                    at: vec![1],
                    reading: None,
                },
                &Rules::default(),
            )
            .unwrap_err(),
            SegPlanRefusal::NotSegmentable
        );
        // 改字可以：整行一個單位
        let r = s.seg_apply(
            SegAction::EditText {
                text: "abc".into(),
                drop: Vec::new(),
            },
            &Rules::default(),
        );
        assert!(r.unwrap().is_ok());
        let t = s
            .document()
            .tracks
            .iter()
            .find(|t| t.id == Id::new(90).unwrap())
            .unwrap();
        assert_eq!(t.lines[0].words.len(), 1);
        assert_eq!(t.lines[0].words[0].text, "abc");
    }

    #[test]
    fn split_can_cut_the_reading() {
        // 合成的句子：「漢字」一個單位、讀音「かんじ」，「じ」在 1.3 秒（共用主行）
        let mut s = session("[00:01.00]<00:01.00>漢字<00:01.80>です<00:02.20>\n");
        {
            let w = &mut s.doc.tracks[0].lines[0].words[0];
            w.readings.push(crate::ir::Reading {
                text: "かんじ".into(),
                base: None,
                span: 1,
                segments: vec![
                    crate::ir::Segment {
                        text: "かん".into(),
                        start: None,
                    },
                    crate::ir::Segment {
                        text: "じ".into(),
                        start: crate::ir::Ms::new(1300),
                    },
                ],
            });
            s.rebuild_rows();
        }
        select(&mut s, 0, Station::Unit(0));
        let split = |cut: Option<ReadingCut>| SegAction::Split {
            at: vec!["漢".len()],
            reading: cut,
        };
        // 丟掉：先列出
        let plan = s
            .seg_plan(
                split(Some(ReadingCut {
                    cuts: vec![2],
                    keep: false,
                })),
                &Rules::default(),
            )
            .unwrap();
        assert!(plan.needs_review);
        assert_eq!(plan.changes[0].readings_lost.len(), 1);
        // 改成獨立（預設）：不丟、直接套用
        let plan = s
            .seg_plan(
                split(Some(ReadingCut {
                    cuts: vec![2],
                    keep: true,
                })),
                &Rules::default(),
            )
            .unwrap();
        assert!(!plan.needs_review);
        s.seg_commit(plan.revision).unwrap();
        let l = &s.document().tracks[0].lines[0];
        assert_eq!(l.reading_timing, crate::ir::ReadingTiming::Independent);
        assert_eq!(l.words[0].readings[0].text, "かん");
        assert_eq!(l.words[1].readings[0].text, "じ");
        s.undo().unwrap();
        // 分割點的個數不合：不做、說明
        assert!(matches!(
            s.seg_plan(
                split(Some(ReadingCut {
                    cuts: vec![1, 2],
                    keep: true,
                })),
                &Rules::default(),
            ),
            Err(SegPlanRefusal::Seg(SegRefusal::HasReadings))
        ));
    }

    /// R-2：刪掉被跨到的單位（其他字沒變）時，讀音可以先拆開：刪掉的那一段丟掉、其餘留在剩下的單位。
    #[test]
    fn deleting_a_covered_unit_can_cut_the_reading() {
        // 合成的句子：「東」「京」「へ」三個單位，讀音「とうきょう」蓋住「東京」兩個單位，「きょう」在 1.4 秒
        let mut s = session(
            "[00:01.00]<00:01.00>東<00:01.40>京<00:01.80>へ<00:02.20>
",
        );
        {
            let w = &mut s.doc.tracks[0].lines[0].words[0];
            w.readings.push(crate::ir::Reading {
                text: "とうきょう".into(),
                base: None,
                span: 2,
                segments: vec![
                    crate::ir::Segment {
                        text: "とう".into(),
                        start: None,
                    },
                    crate::ir::Segment {
                        text: "きょう".into(),
                        start: crate::ir::Ms::new(1400),
                    },
                ],
            });
            s.rebuild_rows();
        }
        let line = s.doc.tracks[0].lines[0].clone();
        // 刪掉「京」（讀音的尾）→ 可以拆；刪掉「へ」（讀音沒蓋到）、改字 → 不提供
        let (bound, r, head) = crate::edit::readings::deletion_cut(&line, "東へ").unwrap();
        assert_eq!((bound, r.text.as_str(), head), (1, "とうきょう", false));
        assert!(crate::edit::readings::deletion_cut(&line, "東京").is_none());
        assert!(crate::edit::readings::deletion_cut(&line, "東宮へ").is_none());
        // 刪掉「東」（讀音的頭）→ 也可以拆
        let (bound, _, head) = crate::edit::readings::deletion_cut(&line, "京へ").unwrap();
        assert_eq!((bound, head), (1, true));
        select(&mut s, 0, Station::Unit(1));
        // 照舊（不拆）：整份讀音丟掉並列出
        let plan = s
            .seg_plan(
                SegAction::EditText {
                    text: "東へ".into(),
                    drop: Vec::new(),
                },
                &Rules::default(),
            )
            .unwrap();
        assert_eq!(plan.changes[0].readings_lost.len(), 1);
        // 拆開：讀音「とう｜きょう」，「とう」留在「東」
        let plan = s
            .seg_plan(
                SegAction::EditTextCut {
                    text: "東へ".into(),
                    drop: Vec::new(),
                    cut: ReadingCut {
                        cuts: vec![2],
                        keep: true,
                    },
                },
                &Rules::default(),
            )
            .unwrap();
        let after = &plan.changes[0].after;
        let texts: Vec<&str> = after.words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(texts, ["東", "へ"]);
        assert_eq!(after.words[0].readings.len(), 1);
        assert_eq!(after.words[0].readings[0].text, "とう");
        assert!(after.words[1].readings.is_empty());
        // 丟掉的是「京」那一段（連同 1.4 秒的時間），先給你看
        let lost = &plan.changes[0].readings_lost;
        assert_eq!(lost.len(), 1);
        assert_eq!(lost[0].text, "きょう");
        assert_eq!(lost[0].times, vec![crate::ir::Ms::new(1400).unwrap()]);
        assert!(plan.needs_review);
        s.seg_commit(plan.revision).unwrap();
        assert!(
            crate::validate::check_structure(s.document())
                .iter()
                .all(|d| d.severity != crate::diag::Severity::Error)
        );
        s.undo().unwrap();
        assert_eq!(s.doc.tracks[0].lines[0], line);
        // 條件不合（不是刪掉被跨到的單位）時拒絕
        let bad = s.seg_plan(
            SegAction::EditTextCut {
                text: "東京".into(),
                drop: Vec::new(),
                cut: ReadingCut {
                    cuts: vec![2],
                    keep: true,
                },
            },
            &Rules::default(),
        );
        assert!(bad.is_err());
    }
}
