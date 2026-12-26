//! 依慣例辨識目前歌詞（design/dialogs §9.3；studio-ui §2.2「工具 ▸ 慣例 Profile ▸ 依慣例辨識目前歌詞…」）。
//!
//! - 在目前文件的複本上跑辨識（效果疊層、資訊行與資訊區塊、結尾標記、自動分軌、演唱者前綴，照辨識設定）：自動分軌只分主軌
//!   上的行，既有的翻譯、羅馬字軌當作成立的欄（`existing_columns`）；行來源照目前的行序，所以不做一行多個時間的重排。
//! - 預覽用辨識結果同一種清單（每一組一個勾選，預設全部「套用」）；沒有真的改到東西的組不列。取消勾選的組照還原的規則在複本上
//!   換回目前的樣子（`revert::swap`，基準＝目前的文件、辨識剛做完的＝複本），再整份套用；一個復原步驟。
//! - 不更新開檔時的辨識結果，也不寫這首記住的設定（紀錄只由開檔時的辨識結果改）。
//! - 認不出的成對行（`recognize.unclassified`）逐項選分類（`LineChoice`）：翻譯、羅馬字、同時歌詞——搬到選的軌（或新的軌），
//!   配對照「移到軌」的規則（就是用移到軌的那一段程式）；假名行——照 authoring-conventions §6.5 對齊、不看依據，掛在同一組的
//!   主行（同一條軌上、往前最近、開始相同的歌詞行；PV-55），對不齊時放進主行的對不齊整行假名；主行已經有讀音或假名行時擋下。
//!   和預覽的勾選一起套用，一個復原步驟。
//! - 指定每組的角色（PV-167）：主軌裡同時開始、排在一起的兩行以上算一組（[`Session::role_groups`]），
//!   每組第 1 行固定原文，其他位置照選的角色變成逐行的分類（[`Session::roles_plan`]）；套用的復原步驟是 `recognize_roles`。
//!   指定的角色記進這首記住的設定（`SongRecord::roles`），復原、重做跟著換；開檔時照紀錄整首重新分軌（不進復原、不算未存變更）。

use std::collections::BTreeSet;

use super::Session;
use super::movetrack::{MoveRefusal, MoveTarget};
use super::revert::{RevertUnit, swap, unit_differs, units_of};
use super::tracks::TrackSpec;
use crate::edit::groups;
use crate::edit::history::{Step, StepLabel};
use crate::edit::selection::{Selection, Station};
use crate::edit::songrecord::GroupRole;
use crate::formats::read::LineOrigins;
use crate::ir::{Document, Id, LineKind, TrackRole};
use crate::recognize::{self, Outcome};

/// 做不了的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConventionRefusal {
    ReadOnly,
    /// 辨識沒有找到要改的地方
    Nothing,
    /// 全部取消勾選了
    NoneChosen,
    Stale,
    /// 認不出的那一行選的分類做不了：(那一行, 原因)。原因是 `kana_has_reading`（主行已經有讀音或假名行）、`kana_no_host`
    /// （找不到同一組的主行）、`not_found`（那一行不在了）、`move_failed`（搬不過去）。
    Choice(Id, &'static str),
}

/// 認不出的成對行選的分類。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineChoice {
    /// 搬到這條軌（翻譯、羅馬字、同時歌詞；或新的軌）
    Track(MoveTarget),
    /// 當作假名行，掛在同一組的主行
    Kana,
}

/// 跑完辨識、還沒套用的狀態。
#[derive(Clone, Debug)]
pub(super) struct ConventionRun {
    revision: u64,
    before: Document,
    after: Document,
    outcome: Outcome,
    /// 有改到東西的組
    units: Vec<RevertUnit>,
    /// 最近一次試算的結果（套用的項目、最後的文件）
    plan: Option<(Vec<usize>, Document)>,
    /// 指定每組的角色時：選的角色（套用時記下來）
    roles: Option<Vec<GroupRole>>,
}

/// 指定的角色（這首記住的設定的 `roles`）與它的復原、重做。
#[derive(Clone, Debug, Default)]
pub(super) struct RolesState {
    /// 目前的（空的＝沒有指定）
    pub(super) current: Vec<GroupRole>,
    /// 套用了的步驟：（之前, 之後），和復原歷史裡 `recognize_roles` 的步驟一一對應
    done: Vec<(Vec<GroupRole>, Vec<GroupRole>)>,
    undone: Vec<(Vec<GroupRole>, Vec<GroupRole>)>,
    /// 開檔時照紀錄套用的結果：Some(true) 套上了、Some(false) 套不上；紀錄裡沒有角色時 None
    pub(super) report: Option<bool>,
}

impl RolesState {
    fn commit(&mut self, roles: Vec<GroupRole>) {
        let before = std::mem::replace(&mut self.current, roles.clone());
        self.done.push((before, roles));
        self.undone.clear();
    }

    /// 復原了一個 `recognize_roles` 的步驟。
    pub(super) fn undo(&mut self) {
        if let Some((before, after)) = self.done.pop() {
            self.current.clone_from(&before);
            self.undone.push((before, after));
        }
    }

    /// 重做了一個 `recognize_roles` 的步驟。
    pub(super) fn redo(&mut self) {
        if let Some((before, after)) = self.undone.pop() {
            self.current.clone_from(&after);
            self.done.push((before, after));
        }
    }
}

fn track_role(r: GroupRole) -> TrackRole {
    match r {
        GroupRole::Romanization => TrackRole::Romanization,
        GroupRole::Simultaneous => TrackRole::Simultaneous,
        _ => TrackRole::Translation,
    }
}

/// 試算的結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConventionPlan {
    pub revision: u64,
    /// 會套用的項目（索引）
    pub applied: Vec<usize>,
    /// 取消勾選而不套用的項目
    pub skipped: Vec<usize>,
}

impl Session {
    /// 在目前文件的複本上跑辨識（`opts` 是辨識設定；這裡另外打開 `existing_columns`）。沒有要改的時候回 `Nothing`。
    pub fn convention_run(&mut self, opts: &recognize::Options) -> Result<(), ConventionRefusal> {
        self.convention = None;
        if self.read_only().is_some() {
            return Err(ConventionRefusal::ReadOnly);
        }
        let mut before = self.doc.clone();
        groups::sort_by_groups(&mut before);
        // 行來源照目前的行序（主軌）：不做一行多個時間的重排
        let mut origins = LineOrigins::default();
        if let Some(m) = before.main_track() {
            for (i, l) in m.lines.iter().enumerate() {
                origins
                    .order
                    .insert(l.id, (u32::try_from(i).unwrap_or(u32::MAX), 0));
            }
        }
        let mut after = before.clone();
        let mut o = opts.clone();
        o.existing_columns = true;
        let outcome = recognize::run(&mut after, &origins, &o);
        groups::sort_by_groups(&mut after);
        let units: Vec<RevertUnit> = units_of(&outcome.items, &after, &after, &before)
            .into_iter()
            .filter(|u| unit_differs(&outcome.items, u, &after, &before))
            .collect();
        let unclassified = outcome
            .diagnostics
            .iter()
            .any(|d| d.code == "recognize.unclassified");
        if units.is_empty() && !unclassified {
            return Err(ConventionRefusal::Nothing);
        }
        self.convention = Some(ConventionRun {
            revision: self.revision,
            before,
            after,
            outcome,
            units,
            plan: None,
            roles: None,
        });
        Ok(())
    }

    /// 指定每組的角色：不跑辨識，用目前的文件準備一份試算——之後只套逐行選的分類
    /// （[`Session::convention_plan_with`] 的 `choices`），套用照樣是一個復原步驟。
    pub fn convention_manual(&mut self) -> Result<(), ConventionRefusal> {
        self.convention = None;
        if self.read_only().is_some() {
            return Err(ConventionRefusal::ReadOnly);
        }
        let mut before = self.doc.clone();
        groups::sort_by_groups(&mut before);
        self.convention = Some(ConventionRun {
            revision: self.revision,
            after: before.clone(),
            before,
            outcome: Outcome::default(),
            units: Vec::new(),
            plan: None,
            roles: None,
        });
        Ok(())
    }

    /// 指定每組的角色用的組：主軌裡同時開始（行頭相同）、排在一起的兩行以上，照行序；每組是行的識別碼。
    #[must_use]
    pub fn role_groups(&self) -> Vec<Vec<Id>> {
        let Some(m) = self.doc.main_track() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut cur: Vec<&crate::ir::Line> = Vec::new();
        for l in &m.lines {
            if let Some(last) = cur.last()
                && l.start.is_some()
                && l.start == last.start
            {
                cur.push(l);
                continue;
            }
            if cur.len() >= 2 {
                out.push(cur.iter().map(|l| l.id).collect());
            }
            cur = vec![l];
        }
        if cur.len() >= 2 {
            out.push(cur.iter().map(|l| l.id).collect());
        }
        out
    }

    /// 指定每組的角色的試算：`roles[k]` 是每組第 k+1 行的角色（第 1 行固定原文，給什麼都當原文；組比 `roles` 長時，
    /// 多出來的行留在主軌）。翻譯、羅馬字、同時歌詞各建一條新的軌（同一種只建一條）。之後 [`Session::convention_commit`]。
    /// 每一行都留在主軌時回 `NoneChosen`。
    pub fn roles_plan(&mut self, roles: &[GroupRole]) -> Result<ConventionPlan, ConventionRefusal> {
        let mut choices = Vec::new();
        for g in self.role_groups() {
            for (p, line) in g.iter().enumerate().take(roles.len()).skip(1) {
                let choice = match roles[p] {
                    GroupRole::Main => continue,
                    GroupRole::Kana => LineChoice::Kana,
                    r => LineChoice::Track(MoveTarget::New(TrackSpec {
                        role: track_role(r),
                        name: None,
                        lang: None,
                        scheme: None,
                        default_part: None,
                        order: None,
                    })),
                };
                choices.push((*line, choice));
            }
        }
        if choices.is_empty() {
            self.convention = None;
            return Err(ConventionRefusal::NoneChosen);
        }
        self.convention_manual()?;
        let plan = self.convention_plan_with(&[], &choices)?;
        if let Some(c) = self.convention.as_mut() {
            c.roles = Some(roles.to_vec());
        }
        Ok(plan)
    }

    /// 開檔時照紀錄的角色整首重新分軌（不進復原歷史、不算未存變更）；套不上（沒有組、每一行都留在主軌、有一行做不了）時
    /// 文件不動，回 false。
    pub(super) fn apply_roles_quietly(&mut self, roles: &[GroupRole]) -> bool {
        let ok = self.roles_plan(roles).is_ok();
        let Some(run) = self.convention.take().filter(|_| ok) else {
            return false;
        };
        let Some((_, mut doc)) = run.plan else {
            return false;
        };
        doc.next_id = doc.next_id.max(run.after.next_id).max(self.doc.next_id);
        self.doc = doc;
        self.roles.current = roles.to_vec();
        self.rebuild_rows();
        true
    }

    /// 目前指定的角色（這首記住的設定的 `roles`；沒有指定時空的）。
    #[must_use]
    pub fn assigned_roles(&self) -> &[GroupRole] {
        &self.roles.current
    }

    /// 開檔時照紀錄的角色重新分軌：Some(true) 套上了、Some(false) 套不上（文件沒動）；紀錄裡沒有角色時 None。
    #[must_use]
    pub fn record_roles(&self) -> Option<bool> {
        self.roles.report
    }

    /// 跑完的辨識：(結果, 有改到東西的組, 跑之前, 跑之後)；沒有跑過時 None。
    #[must_use]
    pub fn convention_result(&self) -> Option<(&Outcome, &[RevertUnit], &Document, &Document)> {
        self.convention
            .as_ref()
            .map(|c| (&c.outcome, c.units.as_slice(), &c.before, &c.after))
    }

    /// 認不出的成對行（`recognize.unclassified` 指到的行）：(所在的軌, 那一行)。
    #[must_use]
    pub fn convention_unclassified(&self) -> Vec<(Id, Id)> {
        let Some(c) = &self.convention else {
            return Vec::new();
        };
        c.outcome
            .diagnostics
            .iter()
            .filter(|d| d.code == "recognize.unclassified")
            .filter_map(|d| {
                let at = d.at.as_ref()?;
                Some((at.track?, at.line?))
            })
            .collect()
    }

    /// 試算：`skip` 是取消勾選的項目（同一組的一起）；其他照辨識的結果。
    pub fn convention_plan(&mut self, skip: &[usize]) -> Result<ConventionPlan, ConventionRefusal> {
        self.convention_plan_with(skip, &[])
    }

    /// 試算，連同認不出的成對行選的分類（`choices`：(那一行, 分類)；沒選的留在主軌）。
    pub fn convention_plan_with(
        &mut self,
        skip: &[usize],
        choices: &[(Id, LineChoice)],
    ) -> Result<ConventionPlan, ConventionRefusal> {
        let revision = self.revision;
        let c = self.convention.as_mut().ok_or(ConventionRefusal::Stale)?;
        if c.revision != revision {
            return Err(ConventionRefusal::Stale);
        }
        let want: BTreeSet<usize> = skip.iter().copied().collect();
        let (mut applied, mut skipped) = (Vec::new(), Vec::new());
        for u in &c.units {
            if u.items.iter().any(|i| want.contains(i)) {
                skipped.extend(&u.items);
            } else {
                applied.extend(&u.items);
            }
        }
        if applied.is_empty() && choices.is_empty() {
            return Err(ConventionRefusal::NoneChosen);
        }
        let mut doc = if skipped.is_empty() {
            c.after.clone()
        } else {
            swap(
                &c.outcome.items,
                &c.units,
                &c.after,
                &c.after,
                &c.before,
                &skipped,
                &[],
            )
            .map_or_else(|| c.after.clone(), |s| s.doc)
        };
        applied.sort_unstable();
        skipped.sort_unstable();
        // 同一種「新的軌」只建一條：第一行建好之後，後面選同一種的行搬進那一條
        let mut made: Vec<(TrackSpec, Id)> = Vec::new();
        for (line, choice) in choices {
            match choice {
                LineChoice::Kana => kana_line(&mut doc, *line)?,
                LineChoice::Track(MoveTarget::New(spec)) => {
                    let target = match made.iter().find(|(s, _)| s == spec) {
                        Some((_, id)) => MoveTarget::Track(*id),
                        None => MoveTarget::New(spec.clone()),
                    };
                    doc = self.move_on(doc, *line, &target)?;
                    if matches!(target, MoveTarget::New(_))
                        && let Some(t) = doc
                            .tracks
                            .iter()
                            .find(|t| t.lines.iter().any(|l| l.id == *line))
                    {
                        made.push((spec.clone(), t.id));
                    }
                }
                LineChoice::Track(target) => doc = self.move_on(doc, *line, target)?,
            }
        }
        groups::sort_by_groups(&mut doc);
        // 自己選的分類也是認出來的寫法：存回原格式時照原檔的排法（ir-reference §9 的 `recognize.*`）。這些行在原檔裡
        // 各自是一個 cue 或事件；分到翻譯軌的照原檔寫在同一個檔裡
        if !choices.is_empty() {
            let translated = doc
                .tracks
                .iter()
                .filter(|t| t.role == TrackRole::Translation)
                .any(|t| {
                    t.lines
                        .iter()
                        .any(|l| choices.iter().any(|(id, _)| *id == l.id))
                });
            if let Some(src) = doc.source.as_mut() {
                src.options
                    .entry("recognize.subtitle_layout".into())
                    .or_insert_with(|| "separate".into());
                if translated {
                    src.options
                        .insert("recognize.translation".into(), "inline".into());
                }
            }
        }
        let c = self.convention.as_mut().ok_or(ConventionRefusal::Stale)?;
        c.plan = Some((applied.clone(), doc));
        Ok(ConventionPlan {
            revision,
            applied,
            skipped,
        })
    }

    /// 在 `doc`（試算中的複本）上把 `line` 移到軌：用移到軌的同一段程式（暫時把文件與選取換成複本的，做完換回）。
    fn move_on(
        &mut self,
        doc: Document,
        line: Id,
        target: &MoveTarget,
    ) -> Result<Document, ConventionRefusal> {
        let track = doc
            .tracks
            .iter()
            .find(|t| t.lines.iter().any(|l| l.id == line))
            .map(|t| t.id)
            .ok_or(ConventionRefusal::Choice(line, "not_found"))?;
        let saved_doc = std::mem::replace(&mut self.doc, doc);
        let saved_sel = self.selection;
        self.selection = Selection::at(track, line, Station::Head);
        let r = self.move_plan(target, &[]);
        self.move_pending = None;
        self.selection = saved_sel;
        let tmp = std::mem::replace(&mut self.doc, saved_doc);
        match r {
            Ok(p) => Ok(p.doc),
            Err(MoveRefusal::ReadOnly) => Err(ConventionRefusal::ReadOnly),
            Err(_) => {
                drop(tmp);
                Err(ConventionRefusal::Choice(line, "move_failed"))
            }
        }
    }

    /// 套用最近一次試算；一個復原步驟。
    pub fn convention_commit(
        &mut self,
        revision: u64,
    ) -> Result<super::ChangeSet, ConventionRefusal> {
        let c = self.convention.take().ok_or(ConventionRefusal::Stale)?;
        if c.revision != revision || self.revision != revision {
            return Err(ConventionRefusal::Stale);
        }
        let roles = c.roles.clone();
        let (applied, mut doc) = c.plan.ok_or(ConventionRefusal::Stale)?;
        let before_tracks = self.doc.tracks.clone();
        let before_meta = self.doc.meta.clone();
        let before_singers = self.doc.singers.clone();
        let before_source = self.doc.source.clone();
        // 辨識在複本上新發的識別碼（新的軌）：下一個識別碼照複本的
        doc.next_id = doc.next_id.max(c.after.next_id).max(self.doc.next_id);
        self.doc = doc;
        self.clear_segments();
        let sel = self.selection_after_revert();
        self.history.push(Step {
            label: StepLabel {
                kind: if roles.is_some() {
                    "recognize_roles"
                } else {
                    "recognize_convention"
                },
                at: None,
                value: None,
                count: applied.len(),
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
        if let Some(r) = roles {
            self.roles.commit(r);
        }
        self.revision += 1;
        self.rebuild_rows();
        Ok(self.change_set(Vec::new(), true))
    }
}

/// 認不出的那一行當作假名行：掛在同一組的主行（同一條軌上、往前最近、開始相同的歌詞行），照 §6.5 對齊（不看依據）；
/// 對不齊時放進主行的對不齊整行假名。主行已經有讀音或假名行時擋下。
fn kana_line(doc: &mut Document, line: Id) -> Result<(), ConventionRefusal> {
    let start_of = |l: &crate::ir::Line| l.start.or_else(|| l.words.iter().find_map(|w| w.start));
    let (ti, k) = doc
        .tracks
        .iter()
        .enumerate()
        .find_map(|(ti, t)| t.lines.iter().position(|l| l.id == line).map(|k| (ti, k)))
        .ok_or(ConventionRefusal::Choice(line, "not_found"))?;
    let lines = &doc.tracks[ti].lines;
    let start = start_of(&lines[k]);
    let host = lines[..k]
        .iter()
        .rposition(|l| l.kind == LineKind::Lyric && !l.words.is_empty() && start_of(l) == start)
        .ok_or(ConventionRefusal::Choice(line, "kana_no_host"))?;
    let h = &lines[host];
    if h.reading_unaligned.is_some() || h.words.iter().any(|w| !w.readings.is_empty()) {
        return Err(ConventionRefusal::Choice(line, "kana_has_reading"));
    }
    let kana = lines[k].clone();
    let mut new_host = lines[host].clone();
    let text = |l: &crate::ir::Line| l.words.iter().map(|w| w.text.as_str()).collect::<String>();
    let redundant = text(&kana) == text(&new_host);
    // 沒有字的行：沒有假名可以放，只拿掉那一行
    let blank = text(&kana).trim().is_empty();
    if !blank {
        crate::recognize::absorb_kana(&mut new_host, &kana);
    }
    // 假名行的原文：之後沒有改過時照原樣寫回（和開檔時的辨識相同）
    if let Some(raw) = kana.raw.as_ref().filter(|_| !blank) {
        new_host
            .format_attrs
            .insert("reading_raw".into(), raw.clone());
        let b = crate::recognize::basis(&new_host, &doc.singers);
        new_host.format_attrs.insert("reading_raw_basis".into(), b);
    }
    // 接在假名行後面的標籤（檔尾的 `@Ruby`）改接到它掛上的那一行
    for tag in &mut doc.meta.tags {
        if tag.after_line == Some(line) {
            tag.after_line = Some(new_host.id);
        }
    }
    // 配對到假名行的翻譯、羅馬字行改配到它掛上的那一行；那一行在同一條軌上已經有配對時不配對
    let host_id = new_host.id;
    for t in &mut doc.tracks {
        let taken = t.lines.iter().any(|l| l.pair == Some(host_id));
        for l in &mut t.lines {
            if l.pair == Some(line) {
                l.pair = (!taken).then_some(host_id);
            }
        }
    }
    let t = &mut doc.tracks[ti];
    t.lines[host] = new_host;
    t.lines.remove(k);
    if let Some(src) = doc.source.as_mut().filter(|_| !blank) {
        src.options
            .insert("recognize.dual_line".into(), "on".into());
        // 原檔連和歌詞一樣的句子也有假名行：存回時照寫
        if redundant {
            src.options
                .insert("recognize.dual_fold".into(), "off".into());
        }
    }
    Ok(())
}
