//! 整段平移、比例縮放（design/dialogs §8；studio-ui §2.2「時間標籤」）。
//!
//! - **範圍**：選取（範圍；蓋到一行的第一個單位才動行頭、最後一個單位才動行尾）、本行（選取所在的整行）、全曲。
//! - **會動哪些時間**（勾選）：單位、行頭、行尾、讀音的逐字時間（含假名行的行尾），以及翻譯、羅馬字、同時歌詞軌。
//!   全曲時前四項作用在主軌，後三項作用在那一種軌的全部；選取或本行時，選取在主軌就讓後三項作用在屬於這些主歌詞行的
//!   那幾組（studio-ui §1.9 的組），選取在非主軌就只動選取的行、後三項不作用。其他軌的行整行一起動。
//! - **比例縮放**：固定點是範圍裡最早的時間（不動），其餘照比例離開它；或給「目標結束時間」換算比例。取整數毫秒。
//! - 變成負值、或（有音檔時）超出曲長就擋下；範圍邊界因此出現逆序或零間隔（照驗證的時間規則比改前改後，只列新出現的）
//!   在預覽標出，照樣可以套用。在文件的複本上做完，套用時照修補一步復原（和行的指令一樣）。

use std::collections::BTreeSet;

use super::Session;
use crate::diag::Diagnostic;
use crate::edit::groups::{self, Owner};
use crate::edit::history::{self, Step, StepLabel};
use crate::edit::selection::Selection;
use crate::ir::{Document, Id, Line, LineKind, Ms, TrackRole};
use crate::time::{TimeContext, offset_of};

/// 範圍。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransformScope {
    Selection,
    Line,
    All,
}

/// 怎麼動。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TransformOp {
    /// 位移（毫秒，可以是負的）
    Shift(i64),
    /// 比例（固定點是範圍裡最早的時間）
    Scale(f64),
    /// 縮放到這個結束時間（有效時間）
    ScaleTo(i64),
}

/// 會動哪些時間。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct TransformParts {
    pub units: bool,
    pub heads: bool,
    pub ends: bool,
    pub readings: bool,
    pub translation: bool,
    pub romanization: bool,
    pub simultaneous: bool,
}

impl Default for TransformParts {
    fn default() -> TransformParts {
        TransformParts {
            units: true,
            heads: true,
            ends: true,
            readings: true,
            translation: false,
            romanization: false,
            simultaneous: false,
        }
    }
}

/// 預覽最多列出幾個時間（其餘只算個數）。
pub const TRANSFORM_LIST_MAX: usize = 2_000;

/// 動到的是哪一種時間。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransformWhat {
    Head,
    Unit,
    Reading,
    UnitEnd,
    End,
    /// 假名行的行尾
    ReadingEnd,
}

/// 動到的一個時間（有效時間；預覽列出改前改後）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransformChange {
    pub track: Id,
    pub line: Id,
    pub what: TransformWhat,
    /// 第幾個單位（從 0 起；行頭、行尾、對不齊的整行假名是 None）
    pub word: Option<usize>,
    /// 那個單位的字
    pub text: String,
    pub before: i64,
    pub after: i64,
}

/// 試算的結果。
#[derive(Clone, Debug)]
pub struct TransformPlan {
    pub revision: u64,
    /// time_shift、time_scale
    pub kind: &'static str,
    /// 動到的行數、時間個數
    pub lines: usize,
    pub times: usize,
    /// 範圍裡最早與最晚的時間（有效時間；改之前、改之後）
    pub first: (i64, i64),
    pub last: (i64, i64),
    /// 改了之後新出現的時間問題（逆序、零間隔…；驗證的時間規則）
    pub issues: Vec<Diagnostic>,
    /// 選取在非主軌：其他軌的勾選不作用
    pub other_tracks_off: bool,
    /// 每個時間的改前改後（照畫面的順序、先範圍所在的軌；最多 [`TRANSFORM_LIST_MAX`] 個）
    pub changes: Vec<TransformChange>,
    doc: Document,
}

/// 不做的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransformRefusal {
    ReadOnly,
    NoSelection,
    /// 範圍裡沒有要動的時間
    NothingToMove,
    /// 去掉全曲偏移後變成負值
    Negative,
    /// 超出曲長
    BeyondEnd,
    /// 比例不合理（零、負的，或只有一個時間點時要縮放到目標結束時間）
    BadRatio,
    Stale,
}

/// 一行裡要動的部分。
#[derive(Clone, Copy, Debug)]
struct Pick {
    lo: usize,
    hi: usize,
    head: bool,
    end: bool,
    units: bool,
    readings: bool,
}

impl Pick {
    fn whole(l: &Line, p: &TransformParts) -> Pick {
        Pick {
            lo: 0,
            hi: l.words.len().saturating_sub(1),
            head: p.heads,
            end: p.ends,
            units: p.units,
            readings: p.readings,
        }
    }

    fn all_of(l: &Line) -> Pick {
        Pick {
            lo: 0,
            hi: l.words.len().saturating_sub(1),
            head: true,
            end: true,
            units: true,
            readings: true,
        }
    }
}

/// 一行裡的一個時間：哪一種、第幾個單位、值。
type TimeSlot<'a> = (TransformWhat, Option<usize>, &'a mut Option<Ms>);

/// 一行裡照 `pick` 選到的每個時間（可變參照；照畫面的順序：行頭、各單位與它的讀音、行尾）。
fn times_mut<'a>(l: &'a mut Line, pick: &Pick) -> Vec<TimeSlot<'a>> {
    use TransformWhat as W;
    let mut out: Vec<TimeSlot<'a>> = Vec::new();
    let n = l.words.len();
    if pick.head {
        out.push((W::Head, None, &mut l.start));
    }
    for (k, w) in l.words.iter_mut().enumerate() {
        if k < pick.lo || k > pick.hi {
            continue;
        }
        if pick.units {
            out.push((W::Unit, Some(k), &mut w.start));
        }
        if pick.readings {
            for r in &mut w.readings {
                for s in &mut r.segments {
                    out.push((W::Reading, Some(k), &mut s.start));
                }
            }
        }
        if pick.units {
            out.push((W::UnitEnd, Some(k), &mut w.end));
        }
    }
    if pick.readings
        && let Some(r) = &mut l.reading_unaligned
    {
        for s in &mut r.segments {
            out.push((W::Reading, None, &mut s.start));
        }
    }
    if pick.end {
        out.push((W::End, None, &mut l.end));
    }
    if pick.readings && (n == 0 || pick.hi + 1 >= n) {
        out.push((W::ReadingEnd, None, &mut l.reading_end));
    }
    out.into_iter().filter(|x| x.2.is_some()).collect()
}

fn issue_key(d: &Diagnostic) -> (String, Option<Id>, Option<Id>, Option<Id>) {
    let at = d.at.as_ref();
    (
        d.code.clone(),
        at.and_then(|a| a.track),
        at.and_then(|a| a.line),
        at.and_then(|a| a.word),
    )
}

impl Session {
    /// 選取或本行的每一段（多段選取一段一份；沒有範圍時就是 `line` 這一行）。
    fn transform_segments(&self, scope: TransformScope, line: Id) -> Vec<super::range::RangeLines> {
        match (scope, self.segment_spans(), self.range_lines()) {
            (TransformScope::Selection, Some((_, segs)), _) => segs,
            (TransformScope::Selection, None, Some((_, spans))) => vec![spans],
            _ => vec![vec![(line, None)]],
        }
    }

    /// 範圍涵蓋的歌詞行（依序）與單位的個數：對話框寫明「第幾行、幾個單位」。選取在哪條軌就是那條軌，全曲是主軌。
    #[must_use]
    pub fn transform_range(&self, scope: TransformScope) -> Option<(Vec<Id>, usize)> {
        let (track, spans): (Id, super::range::RangeLines) = if scope == TransformScope::All {
            let t = self.doc.main_track()?;
            (t.id, t.lines.iter().map(|l| (l.id, None)).collect())
        } else {
            let (t, l) = self.selection.line?;
            let segs = self.transform_segments(scope, l);
            (t, segs.into_iter().flatten().collect())
        };
        let t = self.doc.tracks.iter().find(|x| x.id == track)?;
        let by: std::collections::HashMap<Id, &Line> = t.lines.iter().map(|l| (l.id, l)).collect();
        let mut lines = Vec::new();
        let mut units = 0;
        for (id, span) in spans {
            let Some(l) = by.get(&id).filter(|l| l.kind == LineKind::Lyric) else {
                continue;
            };
            units += match span {
                Some((lo, hi)) => (hi + 1).min(l.words.len()).saturating_sub(lo),
                None => l.words.len(),
            };
            lines.push(id);
        }
        Some((lines, units))
    }

    /// 試算整段平移或比例縮放。`audio_ms`：音檔的長度（有效時間；沒有音訊時 None，不檢查曲長）。
    #[allow(clippy::too_many_lines)]
    pub fn transform_plan(
        &mut self,
        scope: TransformScope,
        op: TransformOp,
        parts: TransformParts,
        audio_ms: Option<i64>,
    ) -> Result<TransformPlan, TransformRefusal> {
        self.transform_pending = None;
        if self.read_only().is_some() {
            return Err(TransformRefusal::ReadOnly);
        }
        let mut doc = self.doc.clone();
        // 範圍：（軌索引, 行索引, 要動的部分, 第幾段）；多段選取時比例縮放每一段各自以自己最早的時間為固定點
        let mut picks: Vec<(usize, usize, Pick, usize)> = Vec::new();
        let mut main_lines: Option<BTreeSet<usize>> = None;
        // 主軌的行屬於第幾段
        let mut seg_of_line: std::collections::BTreeMap<usize, usize> =
            std::collections::BTreeMap::new();
        let mut other_off = false;
        match scope {
            TransformScope::All => {
                if let Some(ti) = doc.tracks.iter().position(|t| t.role == TrackRole::Main) {
                    for (li, l) in doc.tracks[ti].lines.iter().enumerate() {
                        picks.push((ti, li, Pick::whole(l, &parts), 0));
                    }
                }
                main_lines = None;
            }
            TransformScope::Selection | TransformScope::Line => {
                let (t, l) = self.selection.line.ok_or(TransformRefusal::NoSelection)?;
                let (ti, _) = self.locate(t, l).ok_or(TransformRefusal::NoSelection)?;
                let segs = self.transform_segments(scope, l);
                let mut set = BTreeSet::new();
                for (seg, (lid, span)) in segs
                    .into_iter()
                    .enumerate()
                    .flat_map(|(k, spans)| spans.into_iter().map(move |x| (k, x)))
                {
                    let Some(k) = doc.tracks[ti].lines.iter().position(|x| x.id == lid) else {
                        continue;
                    };
                    let line = &doc.tracks[ti].lines[k];
                    let n = line.words.len();
                    let mut pick = Pick::whole(line, &parts);
                    if scope == TransformScope::Selection
                        && let Some((lo, hi)) = span
                    {
                        pick.lo = lo;
                        pick.hi = hi;
                        pick.head &= lo == 0;
                        pick.end &= hi + 1 == n;
                    }
                    picks.push((ti, k, pick, seg));
                    set.insert(k);
                    seg_of_line.entry(k).or_insert(seg);
                }
                if doc.tracks[ti].role == TrackRole::Main {
                    main_lines = Some(set);
                } else {
                    other_off = true;
                }
            }
        }
        // 其他軌：選取在主軌（或全曲）時，照勾選整行一起動
        if !other_off {
            let main = doc.main_track().cloned();
            for (ti, t) in doc.tracks.iter().enumerate() {
                let on = match t.role {
                    TrackRole::Translation => parts.translation,
                    TrackRole::Romanization => parts.romanization,
                    TrackRole::Simultaneous => parts.simultaneous,
                    TrackRole::Main => false,
                };
                if !on {
                    continue;
                }
                let own = groups::owners(main.as_ref(), t);
                for (li, l) in t.lines.iter().enumerate() {
                    let inside = match (&main_lines, own[li]) {
                        (None, _) => true,
                        (Some(set), Owner::Main(m)) => set.contains(&m),
                        (Some(_), Owner::BeforeFirst) => false,
                    };
                    if inside {
                        let seg = match own[li] {
                            Owner::Main(m) => seg_of_line.get(&m).copied().unwrap_or(0),
                            Owner::BeforeFirst => 0,
                        };
                        picks.push((ti, li, Pick::all_of(l), seg));
                    }
                }
            }
        }
        let offset = offset_of(&doc);
        // 範圍裡的時間（標籤值）
        let mut values: Vec<(u32, usize)> = Vec::new();
        let mut changed_lines = BTreeSet::new();
        for &(ti, li, pick, seg) in &picks {
            let line = &mut doc.tracks[ti].lines[li];
            if line.kind != LineKind::Lyric {
                continue;
            }
            for (_, _, v) in times_mut(line, &pick) {
                values.extend(v.map(|v| (v.get(), seg)));
            }
        }
        if values.is_empty() {
            return Err(TransformRefusal::NothingToMove);
        }
        let segs = values.iter().map(|v| v.1).max().unwrap_or(0) + 1;
        let bound = |k: usize, f: fn(i64, i64) -> i64| {
            values
                .iter()
                .filter(|v| v.1 == k)
                .map(|v| i64::from(v.0))
                .reduce(f)
        };
        let seg_lo: Vec<i64> = (0..segs).map(|k| bound(k, i64::min).unwrap_or(0)).collect();
        let seg_hi: Vec<i64> = (0..segs).map(|k| bound(k, i64::max).unwrap_or(0)).collect();
        let lo = i64::from(values.iter().map(|v| v.0).min().unwrap_or(0));
        let hi = i64::from(values.iter().map(|v| v.0).max().unwrap_or(0));
        // 縮放到結束時間：比例照第一段算，每一段用同一個比例
        let op = match op {
            TransformOp::ScaleTo(end_eff) if segs > 1 => {
                let target = end_eff - offset;
                if seg_hi[0] == seg_lo[0] || target <= seg_lo[0] {
                    return Err(TransformRefusal::BadRatio);
                }
                #[allow(clippy::cast_precision_loss)]
                let r = (target - seg_lo[0]) as f64 / (seg_hi[0] - seg_lo[0]) as f64;
                TransformOp::Scale(r)
            }
            other => other,
        };
        let map = |v: i64, seg: usize| -> Result<i64, TransformRefusal> {
            let (lo, hi) = (seg_lo[seg], seg_hi[seg]);
            Ok(match op {
                TransformOp::Shift(d) => v + d,
                TransformOp::Scale(r) => {
                    if !(r.is_finite() && r > 0.0) {
                        return Err(TransformRefusal::BadRatio);
                    }
                    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
                    let x = lo + (((v - lo) as f64) * r).round() as i64;
                    x
                }
                TransformOp::ScaleTo(end_eff) => {
                    let target = end_eff - offset;
                    if hi == lo || target <= lo {
                        return Err(TransformRefusal::BadRatio);
                    }
                    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
                    let x = lo
                        + (((v - lo) as f64) * ((target - lo) as f64) / ((hi - lo) as f64)).round()
                            as i64;
                    x
                }
            })
        };
        let mut times = 0;
        let mut changes: Vec<TransformChange> = Vec::new();
        for &(ti, li, pick, seg) in &picks {
            let track = doc.tracks[ti].id;
            let line = &mut doc.tracks[ti].lines[li];
            if line.kind != LineKind::Lyric {
                continue;
            }
            let id = line.id;
            let listed = changes.len();
            for (what, word, slot) in times_mut(line, &pick) {
                let Some(old) = *slot else { continue };
                let new = map(i64::from(old.get()), seg)?;
                if new < 0 || new + offset < 0 {
                    return Err(TransformRefusal::Negative);
                }
                // 往後移到音檔長度之外才擋；原本就在外面的（例：還沒動工的段落先排的時間）、往前移的不擋
                // （否則全曲 −100 ms 會被那些時間擋下）
                if audio_ms.is_some_and(|len| new + offset > len && new > i64::from(old.get())) {
                    return Err(TransformRefusal::BeyondEnd);
                }
                let v = u32::try_from(new)
                    .ok()
                    .and_then(Ms::new)
                    .ok_or(TransformRefusal::Negative)?;
                if v != old {
                    *slot = Some(v);
                    times += 1;
                    changed_lines.insert((ti, id));
                    if changes.len() < TRANSFORM_LIST_MAX {
                        changes.push(TransformChange {
                            track,
                            line: id,
                            what,
                            word,
                            text: String::new(),
                            before: i64::from(old.get()) + offset,
                            after: new + offset,
                        });
                    }
                }
            }
            for c in &mut changes[listed..] {
                if let Some(w) = c.word.and_then(|k| line.words.get(k)) {
                    c.text.clone_from(&w.text);
                }
            }
        }
        if times == 0 {
            return Err(TransformRefusal::NothingToMove);
        }
        for &(ti, id) in &changed_lines {
            if let Some(l) = doc.tracks[ti].lines.iter_mut().find(|l| l.id == id) {
                l.raw = None;
            }
        }
        groups::sort_by_groups(&mut doc);
        // 新出現的時間問題
        let ctx = TimeContext {
            audio_ms,
            duration_ms: audio_ms,
            cap_ms: TimeContext::DEFAULT_CAP_MS,
        };
        let before: BTreeSet<_> = crate::timecheck::check_times(&self.doc, ctx)
            .iter()
            .map(issue_key)
            .collect();
        let issues: Vec<Diagnostic> = crate::timecheck::check_times(&doc, ctx)
            .into_iter()
            .filter(|d| !before.contains(&issue_key(d)))
            .collect();
        let plan = TransformPlan {
            revision: self.revision,
            kind: if matches!(op, TransformOp::Shift(_)) {
                "time_shift"
            } else {
                "time_scale"
            },
            lines: changed_lines.len(),
            times,
            first: (lo + offset, map(lo, 0)? + offset),
            last: (hi + offset, map(hi, segs - 1)? + offset),
            issues,
            other_tracks_off: other_off,
            changes,
            doc,
        };
        self.transform_pending = Some(plan.clone());
        Ok(plan)
    }

    /// 套用最近一次試算（修訂號要相同）；一個復原步驟。
    pub fn transform_commit(
        &mut self,
        revision: u64,
    ) -> Result<super::ChangeSet, TransformRefusal> {
        let plan = self
            .transform_pending
            .take()
            .ok_or(TransformRefusal::Stale)?;
        if plan.revision != revision || self.revision != revision {
            return Err(TransformRefusal::Stale);
        }
        let patches = history::diff(&self.doc, &plan.doc);
        let lines: Vec<Id> = patches
            .iter()
            .flat_map(|p| p.lines.iter().map(|x| x.0))
            .collect();
        let reordered = patches.iter().any(|p| p.order.is_some());
        self.doc = plan.doc;
        let sel: Selection = self.selection;
        self.history.push(Step {
            label: StepLabel {
                kind: plan.kind,
                at: None,
                value: Some(i64::try_from(plan.times).unwrap_or(0)),
                count: plan.lines,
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
        Ok(self.change_set(lines, reordered))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::edit::open::{OpenRequest, open_lyrics};
    use crate::edit::selection::Station;
    use crate::edit::session::Move;
    use crate::ir::{Track, Word};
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

    const TEXT: &str = "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n[00:03.00]<00:03.00>う<00:03.50>え<00:04.00>\n";

    fn line_times(s: &Session, k: usize) -> Vec<Option<u32>> {
        let l = &s.document().main_track().unwrap().lines[k];
        let mut v = vec![l.start.map(Ms::get)];
        v.extend(l.words.iter().map(|w| w.start.map(Ms::get)));
        v.push(l.end.map(Ms::get));
        v
    }

    fn select(s: &mut Session, k: usize, st: Station) {
        let t = s.document().main_track().unwrap();
        let sel = Selection::at(t.id, t.lines[k].id, st);
        s.select(sel);
    }

    #[test]
    fn shift_the_whole_song_and_undo() {
        let mut s = session(TEXT);
        let plan = s
            .transform_plan(
                TransformScope::All,
                TransformOp::Shift(250),
                TransformParts::default(),
                None,
            )
            .unwrap();
        assert_eq!((plan.lines, plan.times), (2, 8));
        assert_eq!(plan.first, (1000, 1250));
        s.transform_commit(plan.revision).unwrap();
        assert_eq!(
            line_times(&s, 0),
            vec![Some(1250), Some(1250), Some(1750), Some(2250)]
        );
        s.undo().unwrap();
        assert_eq!(
            line_times(&s, 0),
            vec![Some(1000), Some(1000), Some(1500), Some(2000)]
        );
        assert!(!s.dirty());
        // 變成負值：擋下
        assert_eq!(
            s.transform_plan(
                TransformScope::All,
                TransformOp::Shift(-1500),
                TransformParts::default(),
                None
            )
            .unwrap_err(),
            TransformRefusal::Negative
        );
        // 超出曲長：擋下（沒有音訊時不檢查）
        assert_eq!(
            s.transform_plan(
                TransformScope::All,
                TransformOp::Shift(500),
                TransformParts::default(),
                Some(4200)
            )
            .unwrap_err(),
            TransformRefusal::BeyondEnd
        );
        // 原本就在曲長之外的時間（還沒編好的段落）：往前移不擋
        let p = s
            .transform_plan(
                TransformScope::All,
                TransformOp::Shift(-100),
                TransformParts::default(),
                Some(2500),
            )
            .unwrap();
        assert!(p.times > 0);
    }

    #[test]
    fn selection_moves_only_its_units_and_flags_new_issues() {
        let mut s = session(
            "[00:01.00]<00:01.00>あ<00:01.50>い<00:01.80>う<00:02.00>
[00:03.00]<00:03.00>え<00:04.00>
",
        );
        select(&mut s, 0, Station::Unit(1));
        let plan = s
            .transform_plan(
                TransformScope::Selection,
                TransformOp::Shift(100),
                TransformParts::default(),
                None,
            )
            .unwrap();
        // 沒有範圍時「選取」＝目前這一行（行頭、行尾、三個單位）
        assert_eq!(plan.times, 5);
        // 範圍「い」～「う」：蓋到最後一個單位 → 動「い」「う」與行尾，不動行頭與「あ」；
        // 平移 +1600 → 比第二行的開始還晚（新出現的逆序）
        s.extend_selection(Move::Right);
        let plan = s
            .transform_plan(
                TransformScope::Selection,
                TransformOp::Shift(1600),
                TransformParts::default(),
                None,
            )
            .unwrap();
        assert_eq!(plan.times, 3);
        assert!(!plan.issues.is_empty());
        s.transform_commit(plan.revision).unwrap();
        assert_eq!(
            line_times(&s, 0),
            vec![Some(1000), Some(1000), Some(3100), Some(3400), Some(3600)]
        );
    }

    #[test]
    fn scale_from_the_first_time() {
        let mut s = session(TEXT);
        let plan = s
            .transform_plan(
                TransformScope::All,
                TransformOp::Scale(0.5),
                TransformParts::default(),
                None,
            )
            .unwrap();
        s.transform_commit(plan.revision).unwrap();
        // 固定點 1.000：1.500 → 1.250、2.000 → 1.500、3.000 → 2.000、4.000 → 2.500
        assert_eq!(
            line_times(&s, 0),
            vec![Some(1000), Some(1000), Some(1250), Some(1500)]
        );
        assert_eq!(
            line_times(&s, 1),
            vec![Some(2000), Some(2000), Some(2250), Some(2500)]
        );
        // 縮放到目標結束時間 5.000（最晚的 2.500 → 5.000）
        let plan = s
            .transform_plan(
                TransformScope::All,
                TransformOp::ScaleTo(5000),
                TransformParts::default(),
                None,
            )
            .unwrap();
        assert_eq!(plan.last, (2500, 5000));
        assert_eq!(
            s.transform_plan(
                TransformScope::All,
                TransformOp::Scale(0.0),
                TransformParts::default(),
                None
            )
            .unwrap_err(),
            TransformRefusal::BadRatio
        );
    }

    #[test]
    fn other_tracks_follow_the_groups_when_ticked() {
        let mut s = session(TEXT);
        let main: Vec<Id> = s
            .document()
            .main_track()
            .unwrap()
            .lines
            .iter()
            .map(|l| l.id)
            .collect();
        let id = |n| Id::new(n).unwrap();
        let mut tr = Track::new(id(90), TrackRole::Translation);
        for (k, lid) in [91, 92].into_iter().enumerate() {
            let mut l = Line::new(id(lid));
            l.pair = Some(main[k]);
            l.start = Ms::new(1000 + 2000 * u32::try_from(k).unwrap());
            l.words = vec![Word::new(id(lid + 10), "x")];
            tr.lines.push(l);
        }
        s.doc.tracks.push(tr);
        s.rebuild_rows();
        select(&mut s, 1, Station::Head);
        let mut parts = TransformParts::default();
        // 不勾翻譯：翻譯不動
        let plan = s
            .transform_plan(TransformScope::Line, TransformOp::Shift(100), parts, None)
            .unwrap();
        assert_eq!(plan.lines, 1);
        // 勾翻譯：本行那一組的翻譯行一起動，第一行那一組的不動
        parts.translation = true;
        let plan = s
            .transform_plan(TransformScope::Line, TransformOp::Shift(100), parts, None)
            .unwrap();
        s.transform_commit(plan.revision).unwrap();
        let tr = s.document().tracks.iter().find(|t| t.id == id(90)).unwrap();
        assert_eq!(
            (
                tr.lines[0].start.map(Ms::get),
                tr.lines[1].start.map(Ms::get)
            ),
            (Some(1000), Some(3100))
        );
        // 選取在翻譯軌：其他軌的勾選不作用
        s.select(Selection::at(id(90), id(91), Station::Head));
        let plan = s
            .transform_plan(TransformScope::Line, TransformOp::Shift(100), parts, None)
            .unwrap();
        assert!(plan.other_tracks_off && plan.lines == 1);
    }
}
