//! 復原與重做。
//!
//! 一步存「改過的行在改之前與改之後的樣子」（照行 id），加上行序有變的軌在改之前與之後的行序（例：沒配對的
//! 同時歌詞行因為開始改變而換組，studio-ui §1.9），以及做之前、做完時的選取（復原回前者、重做回後者；
//! tap-flow §2.3）。`next_id` 不進修補（ir-reference §8：id 永不重複使用）。
//! 上限：依每一步的大小估算，總和超過 256 MB 時丟最舊的；步數另設 100,000 的保險（§2.3）。

use std::collections::VecDeque;

use crate::edit::selection::Selection;
use crate::ir::{Document, Id, Line, Meta, Singer, SourceInfo, Track};
use crate::project::ReadingStakes;

/// 專案檔的 `settings`（JSON 物件，照 TOML 的表格巢狀；settings §4）。
pub type ProjectSettings = serde_json::Map<String, serde_json::Value>;

/// 一條軌上的修補。
#[derive(Clone, Debug, PartialEq)]
pub struct TrackPatch {
    pub track: Id,
    /// （行 id, 改之前, 改之後）
    pub lines: Vec<(Id, Line, Line)>,
    /// 行序有變時：（改之前, 改之後）的行 id 順序（有新增或刪除的行時一定有）
    pub order: Option<(Vec<Id>, Vec<Id>)>,
    /// 這一步新增的行（改之後才有）、刪除的行（改之前才有）
    pub inserted: Vec<Line>,
    pub deleted: Vec<Line>,
}

impl TrackPatch {
    /// 只改內容與行序的修補。
    pub fn changed(
        track: Id,
        lines: Vec<(Id, Line, Line)>,
        order: Option<(Vec<Id>, Vec<Id>)>,
    ) -> TrackPatch {
        TrackPatch {
            track,
            lines,
            order,
            inserted: Vec::new(),
            deleted: Vec::new(),
        }
    }
}

/// 兩份文件之間每條軌的修補（軌清單本身相同時；照行 id 比）。內容沒變的軌不列。
#[must_use]
pub fn diff(before: &Document, after: &Document) -> Vec<TrackPatch> {
    let mut out = Vec::new();
    for b in &after.tracks {
        let Some(a) = before.tracks.iter().find(|t| t.id == b.id) else {
            continue;
        };
        let ids_a: Vec<Id> = a.lines.iter().map(|l| l.id).collect();
        let ids_b: Vec<Id> = b.lines.iter().map(|l| l.id).collect();
        let mut lines = Vec::new();
        let mut inserted = Vec::new();
        for l in &b.lines {
            match a.lines.iter().find(|x| x.id == l.id) {
                Some(old) if old != l => lines.push((l.id, old.clone(), l.clone())),
                Some(_) => {}
                None => inserted.push(l.clone()),
            }
        }
        let deleted: Vec<Line> = a
            .lines
            .iter()
            .filter(|l| !ids_b.contains(&l.id))
            .cloned()
            .collect();
        let order = (ids_a != ids_b).then_some((ids_a, ids_b));
        if !lines.is_empty() || order.is_some() {
            out.push(TrackPatch {
                track: b.id,
                lines,
                order,
                inserted,
                deleted,
            });
        }
    }
    out
}

/// 步驟的名稱要用的資料（畫面照語言組成「設定時間：第 3 行第 2 個單位 → 00:12.800」）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepLabel {
    /// set_time、nudge、clear_time、stamp…
    pub kind: &'static str,
    /// 位置：（軌 id, 行 id, 單位索引或 None＝行頭／整行）
    pub at: Option<(Id, Id, Option<usize>)>,
    /// 新的時間（有效時間）或位移量
    pub value: Option<i64>,
    /// 一次動到幾個單位（大於 1 時畫面寫「N 個單位」）
    pub count: usize,
}

/// 一個復原步驟。
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub label: StepLabel,
    pub patches: Vec<TrackPatch>,
    /// 曲目資訊有變時：（改之前, 改之後）（全曲偏移；畫面整份重排）
    pub meta: Option<Box<(Meta, Meta)>>,
    /// 演唱者表有變時（管理演唱者）：（改之前, 改之後）
    pub singers: Option<Box<(Vec<Singer>, Vec<Singer>)>>,
    /// 軌清單本身有變時（新增、刪除軌、改軌設定、移到軌）：整份軌清單（改之前, 改之後）；有它時不看 `patches`
    pub tracks: Option<Box<(Vec<Track>, Vec<Track>)>>,
    /// 專案覆寫的設定有變時（選項的「只用在本專案」；design/dialogs §9.2）：（改之前, 改之後）
    pub settings: Option<Box<(ProjectSettings, ProjectSettings)>>,
    /// 讀音的樁有變時（還沒分段的讀音打樁、拿掉樁）：整份樁（改之前, 改之後）
    pub stakes: Option<Box<(ReadingStakes, ReadingStakes)>>,
    /// 讀入來源的紀錄有變時（還原或重新套用辨識、依慣例辨識：寫法的選項與「沒有編輯過」跟著變）：（改之前, 改之後）
    pub source: Option<Box<(Option<SourceInfo>, Option<SourceInfo>)>>,
    pub before: Selection,
    pub after: Selection,
}

impl Step {
    /// 估算的大小（位元組）：每一行粗估 200 位元組＋文字長度。
    fn size(&self) -> usize {
        let stakes: usize = self
            .stakes
            .as_ref()
            .map_or(0, |x| (x.0.len() + x.1.len()) * 32);
        let tracks: usize = self.tracks.as_ref().map_or(0, |t| {
            t.0.iter()
                .chain(t.1.iter())
                .flat_map(|t| t.lines.iter())
                .map(|l| 200 + l.words.iter().map(|w| w.text.len() + 64).sum::<usize>())
                .sum()
        });
        tracks
            + stakes
            + self
                .patches
                .iter()
                .flat_map(|p| p.lines.iter())
                .map(|(_, a, b)| {
                    400 + a.words.iter().map(|w| w.text.len() + 64).sum::<usize>()
                        + b.words.iter().map(|w| w.text.len() + 64).sum::<usize>()
                })
                .sum::<usize>()
            + self
                .patches
                .iter()
                .flat_map(|p| p.inserted.iter().chain(p.deleted.iter()))
                .map(|l| 200 + l.words.iter().map(|w| w.text.len() + 64).sum::<usize>())
                .sum::<usize>()
            + self
                .patches
                .iter()
                .filter_map(|p| p.order.as_ref())
                .map(|(a, b)| (a.len() + b.len()) * 4)
                .sum::<usize>()
    }

    fn apply(
        &self,
        doc: &mut Document,
        settings: &mut ProjectSettings,
        stakes: &mut ReadingStakes,
        forward: bool,
    ) {
        if let Some(x) = &self.settings {
            *settings = if forward { x.1.clone() } else { x.0.clone() };
        }
        if let Some(x) = &self.stakes {
            *stakes = if forward { x.1.clone() } else { x.0.clone() };
        }
        if let Some(m) = &self.meta {
            doc.meta = if forward { m.1.clone() } else { m.0.clone() };
        }
        if let Some(x) = &self.singers {
            doc.singers = if forward { x.1.clone() } else { x.0.clone() };
        }
        if let Some(x) = &self.source {
            doc.source = if forward { x.1.clone() } else { x.0.clone() };
        }
        if let Some(t) = &self.tracks {
            doc.tracks = if forward { t.1.clone() } else { t.0.clone() };
            return;
        }
        for p in &self.patches {
            let Some(track) = doc.tracks.iter_mut().find(|t| t.id == p.track) else {
                continue;
            };
            // 新增與刪除：往前做時拿掉刪除的、加上新增的；往回做時相反（位置由下面的行序決定）
            let (gone, back) = if forward {
                (&p.deleted, &p.inserted)
            } else {
                (&p.inserted, &p.deleted)
            };
            if !gone.is_empty() {
                track.lines.retain(|l| !gone.iter().any(|g| g.id == l.id));
            }
            track.lines.extend(back.iter().cloned());
            for (id, before, after) in &p.lines {
                if let Some(l) = track.lines.iter_mut().find(|l| l.id == *id) {
                    *l = if forward {
                        after.clone()
                    } else {
                        before.clone()
                    };
                }
            }
            if let Some((before, after)) = &p.order {
                let want = if forward { after } else { before };
                let mut by_id: Vec<Option<Line>> = track.lines.drain(..).map(Some).collect();
                let mut out = Vec::with_capacity(want.len());
                for id in want {
                    if let Some(slot) = by_id
                        .iter_mut()
                        .find(|l| l.as_ref().is_some_and(|l| l.id == *id))
                    {
                        out.extend(slot.take());
                    }
                }
                // 照理不會有剩下的；有的話照原順序接在後面，不弄丟
                out.extend(by_id.into_iter().flatten());
                track.lines = out;
            }
        }
    }
}

/// 歷史：可以復原的步驟（舊 → 新）與可以重做的步驟。
#[derive(Clone, Debug, Default)]
pub struct History {
    done: VecDeque<Step>,
    undone: Vec<Step>,
    bytes: usize,
    /// 存檔時「做過的步數」（存檔後丟掉的最舊步驟也算進去）；None＝存檔時的狀態已經回不去
    saved_at: Option<u64>,
    /// 做過的步數（復原減一、重做與新步驟加一）
    position: u64,
    /// 因為上限丟掉的最舊步驟數
    dropped: u64,
}

const MAX_BYTES: usize = 256 * 1024 * 1024;
const MAX_STEPS: usize = 100_000;

impl History {
    pub fn new() -> History {
        History {
            saved_at: Some(0),
            ..History::default()
        }
    }

    /// 新的一步（已經套用在文件上）：重做的清單清掉。
    pub fn push(&mut self, step: Step) {
        self.undone.clear();
        if self.saved_at.is_some_and(|s| s > self.position) {
            // 存檔的狀態在被丟掉的重做分支上：回不去了
            self.saved_at = None;
        }
        self.bytes += step.size();
        self.done.push_back(step);
        self.position += 1;
        while (self.bytes > MAX_BYTES || self.done.len() > MAX_STEPS) && self.done.len() > 1 {
            if let Some(old) = self.done.pop_front() {
                self.bytes = self.bytes.saturating_sub(old.size());
                self.dropped += 1;
            }
        }
    }

    /// 檔頭標籤（`@Ruby` 寫在檔尾時最常見）接在後面的那一行，這一步刪掉或併掉了：改接到原本在它前面、還在的那一行，
    /// 都沒有就放檔頭。記在同一步裡，復原時一起回來。
    pub fn settle_tags(&mut self, doc: &mut Document) {
        let lines: std::collections::HashSet<Id> = doc
            .tracks
            .iter()
            .flat_map(|t| t.lines.iter().map(|l| l.id))
            .collect();
        let lost = |a: Id| !lines.contains(&a);
        if !doc.meta.tags.iter().any(|t| t.after_line.is_some_and(lost)) {
            return;
        }
        // 做這一步之前的樣子：看那一行原本在哪裡
        let mut old = doc.clone();
        if let Some(step) = self.done.back() {
            step.apply(
                &mut old,
                &mut ProjectSettings::default(),
                &mut ReadingStakes::default(),
                false,
            );
        }
        for tag in &mut doc.meta.tags {
            let Some(a) = tag.after_line.filter(|a| lost(*a)) else {
                continue;
            };
            tag.after_line = old.tracks.iter().find_map(|t| {
                let at = t.lines.iter().position(|l| l.id == a)?;
                t.lines[..at].iter().rev().map(|l| l.id).find(|x| !lost(*x))
            });
        }
        if let Some(step) = self.done.back_mut() {
            step.meta = Some(Box::new((old.meta, doc.meta.clone())));
        }
    }

    /// 改最後一步「做完時」的選取（蓋章之後游標前進到下一站；重做時回到那裡，tap-flow §2.3）。
    pub fn set_last_after(&mut self, sel: crate::edit::selection::Selection) {
        if let Some(s) = self.done.back_mut() {
            s.after = sel;
        }
    }

    /// 最後兩步併成一步（邊打點邊切：「切開」與「蓋章」算同一步）：只併行的修補（兩步都沒有
    /// 曲目資訊、演唱者、軌清單、設定的變更時）；標籤用最後一步的，選取從前一步的改之前到最後一步的改之後。
    /// 併不了（不到兩步、有行以外的變更、行序變了）時不動，回 false。
    pub fn merge_last_two(&mut self) -> bool {
        let n = self.done.len();
        if n < 2 {
            return false;
        }
        let simple = |s: &Step| {
            s.meta.is_none()
                && s.singers.is_none()
                && s.tracks.is_none()
                && s.settings.is_none()
                && s.source.is_none()
                && s.patches
                    .iter()
                    .all(|p| p.order.is_none() && p.inserted.is_empty() && p.deleted.is_empty())
        };
        if !simple(&self.done[n - 1]) || !simple(&self.done[n - 2]) {
            return false;
        }
        let Some(mut last) = self.done.pop_back() else {
            return false;
        };
        let last_stakes = last.stakes.take();
        let Some(first) = self.done.back_mut() else {
            self.done.push_back(last);
            return false;
        };
        self.bytes = self.bytes.saturating_sub(first.size() + last.size());
        for lp in last.patches {
            match first.patches.iter_mut().find(|p| p.track == lp.track) {
                Some(fp) => {
                    for (id, b, a) in lp.lines {
                        match fp.lines.iter_mut().find(|x| x.0 == id) {
                            Some(x) => x.2 = a,
                            None => fp.lines.push((id, b, a)),
                        }
                    }
                }
                None => first.patches.push(lp),
            }
        }
        // 讀音的樁（邊打樁邊蓋）：前一步的改之前＋最後一步的改之後
        first.stakes = match (first.stakes.take(), last_stakes) {
            (Some(a), Some(b)) => Some(Box::new((a.0, b.1))),
            (a, b) => a.or(b),
        };
        first.label = last.label;
        first.after = last.after;
        self.bytes += first.size();
        true
    }

    /// 改最後一步（打點時自動補的停留字元併進那一下；space-pullback §7.1 P-2）；大小重算。
    pub fn amend_last(&mut self, f: impl FnOnce(&mut Step)) {
        if let Some(s) = self.done.back_mut() {
            self.bytes = self.bytes.saturating_sub(s.size());
            f(s);
            self.bytes += s.size();
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.done.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    pub fn undo_label(&self) -> Option<&StepLabel> {
        self.done.back().map(|s| &s.label)
    }

    pub fn redo_label(&self) -> Option<&StepLabel> {
        self.undone.last().map(|s| &s.label)
    }

    /// 復原一步：回傳那一步（給變更集），沒有可復原的時 None。
    pub fn undo(
        &mut self,
        doc: &mut Document,
        settings: &mut ProjectSettings,
        stakes: &mut ReadingStakes,
    ) -> Option<&Step> {
        let step = self.done.pop_back()?;
        step.apply(doc, settings, stakes, false);
        self.bytes = self.bytes.saturating_sub(step.size());
        self.position -= 1;
        self.undone.push(step);
        self.undone.last()
    }

    /// 重做一步。
    pub fn redo(
        &mut self,
        doc: &mut Document,
        settings: &mut ProjectSettings,
        stakes: &mut ReadingStakes,
    ) -> Option<&Step> {
        let step = self.undone.pop()?;
        step.apply(doc, settings, stakes, true);
        self.bytes += step.size();
        self.position += 1;
        self.done.push_back(step);
        self.done.back()
    }

    pub fn mark_saved(&mut self) {
        self.saved_at = Some(self.position);
    }

    /// 和存檔時（或開檔時）的狀態不同。
    pub fn dirty(&self) -> bool {
        self.saved_at != Some(self.position)
    }
}
