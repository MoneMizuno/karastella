//! 辨識結果的還原（design/dialogs §9.3；authoring-conventions §6.15）。
//!
//! - 三份文件：基準 B（reader 的輸出、辨識前）、辨識剛做完的 R0、目前的 C。辨識結果的每一項只記 id。
//! - 每一項碰到的東西：它指到的行（讀入時就有的、被它吃掉的、它新建的），以及曲目資訊層的欄（顯示標題、credits、
//!   演唱者表、檔頭標籤）。碰到同一行或同一欄的項目合成一組，一起還原（連帶還原，PV-50）。附帶的項目（丟的時間、拿掉的
//!   讀音、改成 independent、改錨、原本的配對）跟著它碰到的行；只是提示的項目（整組不分、可能分錯、沒處理完、沒有原文的
//!   假名行）不能還原。
//! - 一組的狀態：碰到的每一行與每一欄，C 和 R0 一樣（行連同它所在的軌）＝辨識的樣子，可以還原；和 B 一樣＝已經還原，
//!   可以重新套用；兩邊都不一樣＝之後被改過，略過。
//! - 還原：碰到的行從 C 拿掉，B 裡有的照 B 放回它在 B 的那條軌——放在「讀入時在它前面、現在在那條軌上的最近一行」後面，
//!   沒有時放在最前面；R0 新建、B 沒有的行就不見了。欄換回 B 的值。辨識新建、還原後空了的軌拿掉。之後照組排好；一個復原步驟。
//! - 重新套用（取消勾選已還原的項目）：同一個做法反過來，換成 R0 的樣子；辨識新建的軌照 R0 的識別碼與設定建回。

use std::collections::{BTreeMap, BTreeSet};

use super::Session;
use crate::edit::groups;
use crate::edit::history::{Step, StepLabel};
use crate::ir::{Document, Id, Line};
use crate::recognize::Item;

/// 一項碰到的東西。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Touch {
    Line(Id),
    /// 行在軌裡的前後（一行多個時間的重排只改順序）：只看兩份都有的行
    Order(Id),
    TitleDisplay,
    Credits,
    Singers,
    Tags,
}

/// 項目的種類：有改動（可以勾）、附帶（跟著碰到的行）、只是提示。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemRole {
    Change,
    Dependent,
    Note,
}

/// 這一項的種類（有改動、附帶、只是提示）。
#[must_use]
pub fn item_role(item: &Item) -> ItemRole {
    match item {
        Item::GroupSkipped { .. }
        | Item::NoRaw { .. }
        | Item::MaybeWrong { .. }
        | Item::Incomplete => ItemRole::Note,
        Item::LostTimes { .. }
        | Item::ReadingsRemoved { .. }
        | Item::MadeIndependent { .. }
        | Item::Reanchored { .. }
        | Item::Repaired { .. } => ItemRole::Dependent,
        _ => ItemRole::Change,
    }
}

fn touches(item: &Item) -> Vec<Touch> {
    use Touch::{Credits, Line as L, Singers, Tags, TitleDisplay};
    match item {
        Item::Moved { line, .. }
        | Item::LostTimes { line, .. }
        | Item::ReadingsRemoved { line, .. }
        | Item::MadeIndependent { line }
        | Item::InfoLine { line }
        | Item::EndMark { line } => vec![L(*line)],
        Item::Reading { line, host, .. } | Item::Unaligned { line, host } => {
            vec![L(*line), L(*host)]
        }
        Item::Reordered { lines } => lines
            .iter()
            .flat_map(|x| [L(*x), Touch::Order(*x)])
            .collect(),
        Item::Reanchored { from, to, .. } => vec![L(*from), L(*to), Tags],
        Item::Repaired { line, from, to } => vec![L(*line), L(*from), L(*to)],
        Item::CueLine { cue, line, .. } => vec![L(*cue), L(*line)],
        Item::LayerCopy { line, copies } => std::iter::once(L(*line))
            .chain(copies.iter().map(|x| L(*x)))
            .collect(),
        Item::TitleDisplay { line } => vec![L(*line), TitleDisplay],
        Item::CreditAdded { line, .. } => vec![L(*line), Credits],
        Item::Prefix { line, .. } | Item::Continued { line, .. } => vec![L(*line), Singers],
        Item::SingerAdded { .. } | Item::SingerReading { .. } => vec![Singers],
        Item::GroupSkipped { .. }
        | Item::NoRaw { .. }
        | Item::MaybeWrong { .. }
        | Item::Incomplete => Vec::new(),
    }
}

/// 一組的狀態。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnitState {
    /// 和辨識剛做完時一樣：可以還原
    Recognized,
    /// 已經還原（和讀入時一樣）：可以重新套用
    Reverted,
    /// 之後被改過：不能還原也不能重新套用
    Edited,
}

/// 一組一起還原的項目。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RevertUnit {
    /// 辨識結果裡的索引（照發生的順序）
    pub items: Vec<usize>,
    pub state: UnitState,
}

impl RevertUnit {
    /// 能還原（C 和 R0 一樣）。
    #[must_use]
    pub fn available(&self) -> bool {
        self.state == UnitState::Recognized
    }
}

/// 還原的試算。
#[derive(Clone, Debug)]
pub struct RevertPlan {
    pub revision: u64,
    /// 會還原的項目（索引）
    pub items: Vec<usize>,
    /// 會重新套用的項目（索引）
    pub reapplied: Vec<usize>,
    /// 選了、但狀態不對（之後被改過，或已經是那個樣子）而略過的項目
    pub skipped: Vec<usize>,
    /// 復原歷史的種類：辨識結果清單的套用是 `recognition_apply`（Studio 照它寫這首記住的設定），一鍵還原是
    /// `recognition_revert`（不寫）
    pub kind: &'static str,
    pub(super) doc: Document,
}

/// 開檔時的辨識結果在不在。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecognitionStatus {
    /// 有，可以逐項還原
    Ready,
    /// 新文件，或專案裡沒有存辨識結果
    None,
    /// 專案裡有，但重跑的辨識和它不同（辨識設定或程式版本改過）、或它的版本看不懂
    Mismatch,
}

/// 做不了的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevertRefusal {
    ReadOnly,
    /// 沒有辨識結果（新文件、或重開專案時對不上）
    NoResult,
    /// 選的項目都不能還原（之後被改過、或只是提示）
    Nothing,
    Stale,
}

fn find(doc: &Document, id: Id) -> Option<(Id, &Line)> {
    doc.tracks
        .iter()
        .find_map(|t| t.lines.iter().find(|l| l.id == id).map(|l| (t.id, l)))
}

/// `id` 在 `doc` 裡那條軌上的前一行與後一行——只數 `other` 的同一條軌上也有的行。
fn neighbors(doc: &Document, other: &Document, id: Id) -> Option<(Option<Id>, Option<Id>)> {
    let t = doc
        .tracks
        .iter()
        .find(|t| t.lines.iter().any(|l| l.id == id))?;
    let there: BTreeSet<Id> = other
        .tracks
        .iter()
        .find(|o| o.id == t.id)
        .map(|o| o.lines.iter().map(|l| l.id).collect())
        .unwrap_or_default();
    let seq: Vec<Id> = t
        .lines
        .iter()
        .map(|l| l.id)
        .filter(|x| *x == id || there.contains(x))
        .collect();
    let i = seq.iter().position(|x| *x == id)?;
    Some((i.checked_sub(1).map(|j| seq[j]), seq.get(i + 1).copied()))
}

fn same(a: &Document, b: &Document, t: Touch) -> bool {
    match t {
        Touch::Line(id) => find(a, id) == find(b, id),
        Touch::Order(id) => neighbors(a, b, id) == neighbors(b, a, id),
        Touch::TitleDisplay => a.meta.title_display == b.meta.title_display,
        Touch::Credits => a.meta.credits == b.meta.credits,
        Touch::Singers => a.singers == b.singers,
        Touch::Tags => a.meta.tags == b.meta.tags,
    }
}

impl Session {
    /// 辨識剛做完的文件與基準（照組排好；有辨識結果時）。
    fn recog_docs(&self) -> Option<(&Document, &Document)> {
        self.recognized.as_ref().map(|(r, b)| (r, b))
    }

    /// 辨識結果的項目分成一組一組（碰到同一行或同一欄的合成一組）；只是提示的項目不在裡面。
    #[must_use]
    pub fn revert_units(&self) -> Vec<RevertUnit> {
        let Some((r0, base)) = self.recog_docs() else {
            return Vec::new();
        };
        units_of(&self.recognition.items, &self.doc, r0, base)
    }

    /// 試算還原：`items` 是辨識結果裡要還原的項目（索引）；連帶的項目一起還原，之後被改過的略過。
    pub fn revert_plan(&mut self, items: &[usize]) -> Result<RevertPlan, RevertRefusal> {
        self.recognition_plan(items, &[])
    }

    /// 試算還原與重新套用：`revert` 是要還原的項目、`reapply` 是要重新套用（取消勾選已還原）的項目（索引）；
    /// 連帶的項目一起，狀態不對的略過。
    pub fn recognition_plan(
        &mut self,
        revert: &[usize],
        reapply: &[usize],
    ) -> Result<RevertPlan, RevertRefusal> {
        self.revert_pending = None;
        if self.read_only().is_some() {
            return Err(RevertRefusal::ReadOnly);
        }
        let (r0, base) = match self.recog_docs() {
            Some((r, b)) => (r.clone(), b.clone()),
            None => return Err(RevertRefusal::NoResult),
        };
        let units = self.revert_units();
        let Swap {
            doc,
            chosen,
            redo,
            skipped,
        } = swap(
            &self.recognition.items,
            &units,
            &self.doc,
            &r0,
            &base,
            revert,
            reapply,
        )
        .ok_or(RevertRefusal::Nothing)?;
        let plan = RevertPlan {
            revision: self.revision,
            items: chosen,
            reapplied: redo,
            skipped,
            kind: "recognition_apply",
            doc,
        };
        self.revert_pending = Some(plan.clone());
        Ok(plan)
    }

    /// 開檔時的辨識結果在不在。
    #[must_use]
    pub fn recognition_status(&self) -> RecognitionStatus {
        if self.recog_docs().is_some() {
            RecognitionStatus::Ready
        } else if self.recognition_record.is_some() {
            RecognitionStatus::Mismatch
        } else {
            RecognitionStatus::None
        }
    }

    /// 還原或重新套用之後，讀入來源的紀錄照結果重算（dialogs §9.3；authoring-conventions §6.1；ir-reference §4.9）：
    /// 自動分軌還有在作用的組時，寫法的紀錄（`recognize.*`）照辨識剛做完的；沒有時照讀入時的。「沒有編輯過」只在每一組都
    /// 回到讀入時的樣子時照讀入時的，否則照辨識剛做完的（之後的其他編輯由匯出時的內容比對再判斷）。
    pub(super) fn recompute_source(&mut self) {
        let Some((r0, base)) = self.recog_docs() else {
            return;
        };
        let units = self.revert_units();
        let items = &self.recognition.items;
        let split_active = units.iter().any(|u| {
            u.state != UnitState::Reverted
                && u.items
                    .iter()
                    .any(|&i| crate::edit::songrecord::family_of_item(&items[i]) == "split")
        });
        let all_back = units.iter().all(|u| u.state == UnitState::Reverted);
        let options = if split_active {
            &r0.source
        } else {
            &base.source
        }
        .as_ref()
        .map(|s| s.options.clone());
        let unedited = if all_back { &base.source } else { &r0.source }
            .as_ref()
            .map(|s| s.unedited);
        if let Some(dst) = self.doc.source.as_mut() {
            if let Some(o) = options {
                dst.options = o;
            }
            if let Some(u) = unedited {
                dst.unedited = u;
            }
        }
    }

    /// 讀入時（辨識前）的文件，照組排好（有辨識結果時；驗收比對用）。
    #[must_use]
    pub fn recognized_baseline(&self) -> Option<&Document> {
        self.recognized.as_ref().map(|(_, b)| b)
    }

    /// 辨識剛做完的文件（逐項顯示用：行的文字與去處）。
    #[must_use]
    pub fn recognized_document(&self) -> Option<&Document> {
        self.recognized.as_ref().map(|(r, _)| r)
    }

    /// 一鍵還原的試算：能還原的全部。
    pub fn revert_all_plan(&mut self) -> Result<RevertPlan, RevertRefusal> {
        if self.recog_docs().is_none() {
            return Err(RevertRefusal::NoResult);
        }
        let all: Vec<usize> = self
            .revert_units()
            .into_iter()
            .filter(RevertUnit::available)
            .flat_map(|u| u.items)
            .collect();
        if all.is_empty() {
            return Err(RevertRefusal::Nothing);
        }
        let mut plan = self.revert_plan(&all)?;
        plan.kind = "recognition_revert";
        if let Some(p) = &mut self.revert_pending {
            p.kind = plan.kind;
        }
        Ok(plan)
    }

    /// 套用最近一次還原的試算；一個復原步驟。
    pub fn revert_commit(&mut self, revision: u64) -> Result<super::ChangeSet, RevertRefusal> {
        let plan = self.revert_pending.take().ok_or(RevertRefusal::Stale)?;
        if plan.revision != revision || self.revision != revision {
            return Err(RevertRefusal::Stale);
        }
        let before_tracks = self.doc.tracks.clone();
        let before_meta = self.doc.meta.clone();
        let before_singers = self.doc.singers.clone();
        let before_source = self.doc.source.clone();
        let next = self.doc.next_id;
        self.doc = plan.doc;
        self.doc.next_id = next;
        self.recompute_source();
        self.clear_segments();
        let sel = self.selection_after_revert();
        self.history.push(Step {
            label: StepLabel {
                kind: plan.kind,
                at: None,
                value: None,
                count: plan.items.len() + plan.reapplied.len(),
            },
            patches: Vec::new(),
            meta: (before_meta != self.doc.meta)
                .then(|| Box::new((before_meta, self.doc.meta.clone()))),
            singers: (before_singers != self.doc.singers)
                .then(|| Box::new((before_singers, self.doc.singers.clone()))),
            tracks: Some(Box::new((before_tracks, self.doc.tracks.clone()))),
            settings: None,
            stakes: None,
            source: (before_source != self.doc.source)
                .then(|| Box::new((before_source, self.doc.source.clone()))),
            before: self.selection,
            after: sel,
        });
        self.selection = sel;
        self.revision += 1;
        self.rebuild_rows();
        Ok(self.change_set(Vec::new(), true))
    }

    /// 還原後選取所在的行不在了時，改成主軌的第一行。行裡的單位可能換過了：只留游標，不留範圍。
    pub(super) fn selection_after_revert(&self) -> crate::edit::selection::Selection {
        match self.selection.line {
            Some(_) if let Some(sel) = self.settled(self.selection) => {
                crate::edit::selection::Selection {
                    anchor: None,
                    ..sel
                }
            }
            _ => match self
                .doc
                .main_track()
                .and_then(|m| m.lines.first().map(|l| (m.id, l.id)))
            {
                Some((t, l)) => crate::edit::selection::Selection::at(
                    t,
                    l,
                    crate::edit::selection::Station::Head,
                ),
                None => crate::edit::selection::Selection::default(),
            },
        }
    }

    /// 基準（reader 的輸出、辨識前；測試與檢查用）。
    #[must_use]
    pub fn baseline_document(&self) -> Option<&Document> {
        self.baseline.as_ref().map(|b| &b.read)
    }
}

/// 一條軌的參考行序：`from` 那條軌的行照順序，再把 `other` 同一條軌上、`from` 那條軌沒有的行插在它在 `other` 裡前面最近、
/// 已經排進來的那一行後面（沒有時放在最前面）。一部分項目還原、一部分照辨識的樣子時，軌上同時有兩份的行，要用合起來的
/// 順序找「在它前面的行」。
fn merged_order(ft: &crate::ir::Track, other: &Document) -> Vec<Id> {
    let mut out: Vec<Id> = ft.lines.iter().map(|l| l.id).collect();
    let Some(ot) = other.tracks.iter().find(|t| t.id == ft.id) else {
        return out;
    };
    let mine: BTreeSet<Id> = out.iter().copied().collect();
    for (k, ol) in ot.lines.iter().enumerate() {
        if mine.contains(&ol.id) {
            continue;
        }
        let at = ot.lines[..k]
            .iter()
            .rev()
            .find_map(|p| out.iter().position(|x| *x == p.id))
            .map_or(0, |i| i + 1);
        out.insert(at, ol.id);
    }
    out
}

/// 碰到的行（`lines`）照 `from` 放回：`from` 的軌照順序、行照順序（前面的先放回，後面的才找得到它）——放在「參考行序
/// （`from` 合上 `other`，[`merged_order`]）裡在它前面、現在在那條軌上的最近一行」後面，沒有時放在最前面；那條軌不在時照
/// `from` 的設定建回（放在 `from` 裡在它前面、現在還在的最近一條軌後面）。碰到的欄換成 `from` 的值。
fn put_back(
    doc: &mut Document,
    from: &Document,
    other: &Document,
    lines: &BTreeSet<Id>,
    keys: &BTreeSet<Touch>,
) {
    for (bi, bt) in from.tracks.iter().enumerate() {
        if !bt.lines.iter().any(|l| lines.contains(&l.id)) {
            continue;
        }
        let order = merged_order(bt, other);
        for bl in &bt.lines {
            if !lines.contains(&bl.id) {
                continue;
            }
            let ti = if let Some(ti) = doc.tracks.iter().position(|t| t.id == bt.id) {
                ti
            } else {
                let mut t = bt.clone();
                t.lines.clear();
                let at = from.tracks[..bi]
                    .iter()
                    .rev()
                    .find_map(|p| doc.tracks.iter().position(|x| x.id == p.id))
                    .map_or(doc.tracks.len(), |i| i + 1);
                doc.tracks.insert(at, t);
                at
            };
            let dst = &mut doc.tracks[ti].lines;
            let k = order.iter().position(|x| *x == bl.id).unwrap_or(0);
            let at = order[..k]
                .iter()
                .rev()
                .find_map(|p| dst.iter().position(|x| x.id == *p))
                .map_or(0, |i| i + 1);
            dst.insert(at, bl.clone());
        }
    }
    // 一行多個時間的重排：兩份都有的行照 `from` 的順序排（佔的位置不變；之後才加的行不動）
    let ordered: BTreeSet<Id> = keys
        .iter()
        .filter_map(|t| match t {
            Touch::Order(id) => Some(*id),
            _ => None,
        })
        .collect();
    if !ordered.is_empty() {
        for ft in &from.tracks {
            if !ft.lines.iter().any(|l| ordered.contains(&l.id)) {
                continue;
            }
            let Some(dt) = doc.tracks.iter_mut().find(|t| t.id == ft.id) else {
                continue;
            };
            let rank: BTreeMap<Id, usize> = ft
                .lines
                .iter()
                .enumerate()
                .map(|(i, l)| (l.id, i))
                .collect();
            let slots: Vec<usize> = dt
                .lines
                .iter()
                .enumerate()
                .filter(|(_, l)| rank.contains_key(&l.id))
                .map(|(i, _)| i)
                .collect();
            let mut picked: Vec<Line> = slots.iter().map(|&i| dt.lines[i].clone()).collect();
            picked.sort_by_key(|l| rank[&l.id]);
            for (&i, l) in slots.iter().zip(picked) {
                dt.lines[i] = l;
            }
        }
    }
    if keys.contains(&Touch::TitleDisplay) {
        doc.meta.title_display.clone_from(&from.meta.title_display);
    }
    if keys.contains(&Touch::Credits) {
        doc.meta.credits.clone_from(&from.meta.credits);
    }
    if keys.contains(&Touch::Singers) {
        doc.singers.clone_from(&from.singers);
    }
    if keys.contains(&Touch::Tags) {
        doc.meta.tags.clone_from(&from.meta.tags);
    }
}

/// 辨識結果的項目分成一組一組（碰到同一行或同一欄的合成一組）；只是提示的項目不在裡面。`cur` 是目前的文件、`r0` 是辨識
/// 剛做完的、`base` 是辨識前的（照組排好）。
pub(super) fn units_of(
    items: &[Item],
    cur: &Document,
    r0: &Document,
    base: &Document,
) -> Vec<RevertUnit> {
    // 合併：碰到同一個東西的項目
    let mut parent: Vec<usize> = (0..items.len()).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    let mut owner: BTreeMap<Touch, usize> = BTreeMap::new();
    for (i, it) in items.iter().enumerate() {
        if item_role(it) == ItemRole::Note {
            continue;
        }
        for t in touches(it) {
            match owner.get(&t) {
                Some(&j) => {
                    let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                    parent[a] = b;
                }
                None => {
                    owner.insert(t, i);
                }
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (i, it) in items.iter().enumerate() {
        if item_role(it) != ItemRole::Note {
            groups.entry(root(&mut parent, i)).or_default().push(i);
        }
    }
    let mut out: Vec<RevertUnit> = groups
        .into_values()
        .filter(|g| g.iter().any(|&i| item_role(&items[i]) == ItemRole::Change))
        .map(|g| {
            let keys: Vec<Touch> = g.iter().flat_map(|&i| touches(&items[i])).collect();
            let state = if keys.iter().all(|&t| same(cur, r0, t)) {
                UnitState::Recognized
            } else if keys.iter().all(|&t| same(cur, base, t)) {
                UnitState::Reverted
            } else {
                UnitState::Edited
            };
            RevertUnit { items: g, state }
        })
        .collect();
    out.sort_by_key(|u| u.items[0]);
    out
}

/// 換回的結果。
pub(super) struct Swap {
    pub doc: Document,
    pub chosen: Vec<usize>,
    pub redo: Vec<usize>,
    pub skipped: Vec<usize>,
}

/// 還原（`revert`：狀態是辨識的樣子的組換成 `base`）與重新套用（`reapply`：已還原的組換成 `r0`）；連帶的一起，狀態不對的
/// 略過。都沒有能做的時 None。
pub(super) fn swap(
    items: &[Item],
    units: &[RevertUnit],
    cur: &Document,
    r0: &Document,
    base: &Document,
    revert: &[usize],
    reapply: &[usize],
) -> Option<Swap> {
    let back: BTreeSet<usize> = revert.iter().copied().collect();
    let again: BTreeSet<usize> = reapply.iter().copied().collect();
    let mut chosen: Vec<usize> = Vec::new();
    let mut redo: Vec<usize> = Vec::new();
    let mut skipped: Vec<usize> = Vec::new();
    for u in units {
        let wants_back = u.items.iter().any(|i| back.contains(i));
        let wants_again = u.items.iter().any(|i| again.contains(i));
        match u.state {
            UnitState::Recognized if wants_back => chosen.extend(&u.items),
            UnitState::Reverted if wants_again => redo.extend(&u.items),
            _ => skipped.extend(
                u.items
                    .iter()
                    .filter(|i| back.contains(i) || again.contains(i)),
            ),
        }
    }
    if chosen.is_empty() && redo.is_empty() {
        return None;
    }
    chosen.sort_unstable();
    redo.sort_unstable();
    let all: &[Item] = items;
    let keys_back: BTreeSet<Touch> = chosen.iter().flat_map(|&i| touches(&all[i])).collect();
    let keys_again: BTreeSet<Touch> = redo.iter().flat_map(|&i| touches(&all[i])).collect();
    let mut doc = cur.clone();
    let lines = |keys: &BTreeSet<Touch>| -> BTreeSet<Id> {
        keys.iter()
            .filter_map(|t| match t {
                Touch::Line(id) => Some(*id),
                _ => None,
            })
            .collect()
    };
    let (lb, la) = (lines(&keys_back), lines(&keys_again));
    // 碰到的行先拿掉（兩個方向的組碰到的東西不重疊）
    for t in &mut doc.tracks {
        t.lines
            .retain(|l| !lb.contains(&l.id) && !la.contains(&l.id));
    }
    put_back(&mut doc, base, r0, &lb, &keys_back);
    put_back(&mut doc, r0, base, &la, &keys_again);
    // 辨識新建、還原後空了的軌拿掉
    let base_tracks: BTreeSet<Id> = base.tracks.iter().map(|t| t.id).collect();
    let r0_tracks: BTreeSet<Id> = r0.tracks.iter().map(|t| t.id).collect();
    doc.tracks.retain(|t| {
        !(r0_tracks.contains(&t.id) && !base_tracks.contains(&t.id) && t.lines.is_empty())
    });
    // 配對到這次離開主軌的行（併進讀音的、搬走的、當成圖層的）：跟著改配（那些行可能是辨識之後才加的，不在上面放回的裡面）
    let mut to: BTreeMap<Id, Option<Id>> = BTreeMap::new();
    let mut fresh: BTreeSet<Id> = BTreeSet::new();
    for &i in &redo {
        match &all[i] {
            Item::Reading { line, host, .. } | Item::Unaligned { line, host } => {
                to.insert(*line, Some(*host));
            }
            Item::Moved { line, pair, .. } => {
                to.insert(*line, *pair);
                fresh.insert(*line);
            }
            Item::LayerCopy { line, copies } => {
                to.extend(copies.iter().map(|&c| (c, Some(*line))));
            }
            _ => {}
        }
    }
    if !to.is_empty() {
        crate::recognize::repair_pairs(&mut doc, &to, &fresh);
    }
    groups::sort_by_groups(&mut doc);
    Some(Swap {
        doc,
        chosen,
        redo,
        skipped,
    })
}

/// 這一組在 `a` 和 `b` 之間有沒有不同（碰到的東西有一處不一樣）。
pub(super) fn unit_differs(items: &[Item], unit: &RevertUnit, a: &Document, b: &Document) -> bool {
    unit.items
        .iter()
        .flat_map(|&i| touches(&items[i]))
        .any(|t| !same(a, b, t))
}
