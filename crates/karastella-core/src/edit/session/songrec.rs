//! 這首記住的設定在 Session 這一側（design/dialogs §9.3；格式在 `edit::songrecord`）：
//!
//! - 每一項的（文字, 去處, 出現序號）：文字是讀入時那一行自己的文字（B 裡沒有的行——cue 拆出來的——用辨識剛做完時的）；
//!   出現序號照讀入行序（B 裡的位置；B 裡沒有的排在後面，照 R0 的位置）數同樣的（文字, 去處）。
//! - 開檔時照紀錄：對得回的項目（連同同一組的）還原——這是開檔的一部分，不進復原歷史、不算未存變更；對不回的計數，
//!   提示列寫明。某一種辨識這次沒跑、或自動分軌沒做完時，那一種的項目不對回、也不算對不回。
//! - 寫紀錄（Studio 在辨識結果按「套用」時）：照目前的狀態整份重寫——已還原的組裡有改動、指到一行的項目。
//! - 指定每組的角色（`roles`；PV-167）：Studio 指定角色時先還原開檔時的辨識（能還原的），所以開檔時照紀錄也先全部還原，
//!   再照角色整首重新分軌；套不上時兩步都不做（文件照辨識完的樣子），`record_roles` 說明。指定之後那些組的狀態是「之後被改過」，
//!   不在 `reverted` 裡——還原這一步由 `roles` 帶。

use std::collections::BTreeMap;

use super::Session;
use super::revert::{ItemRole, UnitState, item_role};
use crate::edit::songrecord::{Ran, RevertedEntry, SongRecord, key_of};
use crate::ir::{Document, Id, Line};
use crate::recognize::Item;

/// 開檔時照這首記住的設定做了什麼。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RecordReport {
    /// 照紀錄不自動分軌
    pub no_split: bool,
    /// 照紀錄還原了幾項
    pub applied: usize,
    /// 對不回、略過了幾項
    pub unmatched: usize,
}

fn line_text(l: &Line) -> String {
    l.words.iter().map(|w| w.text.as_str()).collect()
}

fn position(doc: &Document, id: Id) -> Option<usize> {
    let mut n = 0;
    for t in &doc.tracks {
        for l in &t.lines {
            if l.id == id {
                return Some(n);
            }
            n += 1;
        }
    }
    None
}

fn find_line(doc: &Document, id: Id) -> Option<&Line> {
    doc.tracks
        .iter()
        .find_map(|t| t.lines.iter().find(|l| l.id == id))
}

/// 這一項記在紀錄裡的（那一行, 去處）；沒有行的項目（新增的演唱者…）不記。
fn dest_of(item: &Item, r0: &Document) -> Option<(Id, String)> {
    Some(match item {
        Item::Moved { line, track, .. } => {
            let i = r0.tracks.iter().position(|t| t.id == *track)?;
            let label = super::track_labels(&r0.tracks).get(i).cloned()?;
            let role = serde_json::to_value(label.role).ok()?;
            (
                *line,
                format!("split.track:{}:{}", role.as_str()?, label.ordinal),
            )
        }
        Item::Reading { line, .. } => (*line, "split.reading".into()),
        Item::Unaligned { line, .. } => (*line, "split.unaligned".into()),
        Item::Reordered { lines } => (*lines.first()?, "split.reorder".into()),
        Item::CueLine { line, .. } => (*line, "split.cue".into()),
        Item::LayerCopy { line, .. } => (*line, "layers.copy".into()),
        Item::InfoLine { line } => (*line, "info.line".into()),
        Item::TitleDisplay { line } => (*line, "info.title".into()),
        Item::CreditAdded { line, role } => {
            let r = serde_json::to_value(role).ok()?;
            (*line, format!("info.credit:{}", r.as_str()?))
        }
        Item::EndMark { line } => (*line, "info.end".into()),
        Item::Prefix { line, .. } => (*line, "prefix".into()),
        Item::Continued { line, .. } => (*line, "prefix.continued".into()),
        _ => return None,
    })
}

impl Session {
    /// 辨識結果裡會記進紀錄的項目：(紀錄的一項, 項目的索引)，照讀入行序。
    fn record_entries(&self) -> Vec<(RevertedEntry, usize)> {
        let Some((r0, base)) = self.recognized.as_ref().map(|(r, b)| (r, b)) else {
            return Vec::new();
        };
        let n_base = base.tracks.iter().map(|t| t.lines.len()).sum::<usize>();
        // cue 內拆出來的行：B 裡是那個 cue 的第幾行（它自己的文字是 cue 的文字的那一行）
        let cue_rows: BTreeMap<Id, (Id, usize)> = self
            .recognition
            .items
            .iter()
            .filter_map(|it| match it {
                Item::CueLine { cue, line, row } => Some((*line, (*cue, *row as usize))),
                _ => None,
            })
            .collect();
        let mut rows: Vec<((usize, usize), usize, String, String)> = Vec::new();
        for (i, it) in self.recognition.items.iter().enumerate() {
            if item_role(it) != ItemRole::Change {
                continue;
            }
            let Some((line, dest)) = dest_of(it, r0) else {
                continue;
            };
            let cue = cue_rows.get(&line).and_then(|&(cue, row)| {
                let l = find_line(base, cue)?;
                let text = line_text(l).split('\n').nth(row)?.to_string();
                Some(((position(base, cue)?, row + 1), text))
            });
            let (pos, text) = match (position(base, line), find_line(base, line), cue) {
                (Some(p), Some(l), _) => ((p, 0), line_text(l)),
                (_, _, Some(c)) => c,
                _ => match (position(r0, line), find_line(r0, line)) {
                    (Some(p), Some(l)) => ((n_base + p, 0), line_text(l)),
                    _ => continue,
                },
            };
            rows.push((pos, i, text, dest));
        }
        rows.sort_by_key(|r| (r.0, r.1));
        let mut seen: BTreeMap<(String, String), u32> = BTreeMap::new();
        rows.into_iter()
            .map(|(_, i, text, dest)| {
                let k = seen.entry((text.clone(), dest.clone())).or_insert(0);
                let e = RevertedEntry {
                    text,
                    dest,
                    ordinal: *k,
                };
                *k += 1;
                (e, i)
            })
            .collect()
    }

    /// 「管理演唱者」設的顏色裡要記的（名字 → `#rrggbb`）：歌詞檔自己寫了一樣的不記（ASS 的樣式）。
    #[must_use]
    pub fn singer_colors_to_record(&self) -> BTreeMap<String, String> {
        use crate::display::singers::{hex, name_key};
        let own: BTreeMap<String, String> = self
            .baseline
            .iter()
            .flat_map(|b| &b.read.singers)
            .filter_map(|s| Some((name_key(&s.name), hex(s.color.as_deref()?)?)))
            .collect();
        self.doc
            .singers
            .iter()
            .filter_map(|s| Some((s.name.clone(), hex(s.color.as_deref()?)?)))
            .filter(|(name, color)| own.get(&name_key(name)) != Some(color))
            .collect()
    }

    /// 在「管理演唱者」改過的順序（名字）；沒改過時是空的。
    #[must_use]
    pub fn singer_order_to_record(&self) -> Vec<String> {
        if !self.singers_by_list() {
            return Vec::new();
        }
        self.doc.singers.iter().map(|s| s.name.clone()).collect()
    }

    /// 開檔時照紀錄的順序排演唱者表（照名字對；紀錄裡沒有的排在後面、順序不變）：不算未存變更。
    fn apply_singer_order(&mut self, order: &[String]) {
        use crate::display::singers::name_key;
        if order.is_empty() {
            return;
        }
        let keys: Vec<String> = order.iter().map(|n| name_key(n)).collect();
        let sort = |doc: &mut Document| {
            doc.singers.sort_by_key(|s| {
                let k = name_key(&s.name);
                keys.iter().position(|x| *x == k).unwrap_or(keys.len())
            });
        };
        sort(&mut self.doc);
        if let Some((r0, _)) = self.recognized.as_mut() {
            sort(r0);
        }
        self.singers_by_list = true;
    }

    /// 開檔時照紀錄的演唱者顏色（照名字對；對不到的略過）：不算未存變更。辨識剛做完的樣子一起改，逐項還原的比對才對得上。
    fn apply_singer_colors(&mut self, colors: &BTreeMap<String, String>) {
        use crate::display::singers::{hex, name_key};
        let table: BTreeMap<String, String> = colors
            .iter()
            .filter_map(|(n, c)| Some((name_key(n), hex(c)?)))
            .collect();
        if table.is_empty() {
            return;
        }
        let paint = |doc: &mut Document| {
            for s in &mut doc.singers {
                if let Some(c) = table.get(&name_key(&s.name)) {
                    s.color = Some(c.clone());
                }
            }
        };
        paint(&mut self.doc);
        if let Some((r0, _)) = self.recognized.as_mut() {
            paint(r0);
        }
    }

    /// 開檔時照這首記住的設定（`Session::from_opened`）。
    pub(super) fn apply_song_record(&mut self, rec: &SongRecord, ran: Ran) {
        self.apply_singer_colors(&rec.singer_colors);
        self.apply_singer_order(&rec.singer_order);
        self.no_split = rec.no_split;
        self.auto_reading_ask = rec.auto_reading.is_none_or(|a| a.ask);
        let incomplete = self
            .recognition
            .items
            .iter()
            .any(|i| matches!(i, Item::Incomplete));
        let entries = self.record_entries();
        let mut items = Vec::new();
        let (mut applied, mut unmatched) = (0, 0);
        for want in &rec.reverted {
            let family = want.family();
            if !ran.has(family) || (family == "split" && incomplete) {
                continue;
            }
            match entries.iter().find(|(e, _)| e == want) {
                Some((_, i)) => {
                    items.push(*i);
                    applied += 1;
                }
                None => unmatched += 1,
            }
        }
        if !items.is_empty()
            && let Ok(plan) = self.revert_plan(&items)
        {
            let next = self.doc.next_id;
            self.doc = plan.doc;
            self.doc.next_id = next;
            self.recompute_source();
            self.revert_pending = None;
            self.rebuild_rows();
        }
        self.record_report = Some(RecordReport {
            no_split: rec.no_split,
            applied,
            unmatched,
        });
        if !rec.roles.is_empty() {
            let ok = self.apply_recorded_roles(&rec.roles);
            self.roles.report = Some(ok);
            // 重新分軌後演唱者可能是新認出來的
            self.apply_singer_colors(&rec.singer_colors);
            self.apply_singer_order(&rec.singer_order);
        }
    }

    /// 開檔時照紀錄的角色：先把開檔時的辨識全部還原（能還原的），再整首重新分軌；套不上時兩步都退回。
    fn apply_recorded_roles(&mut self, roles: &[crate::edit::songrecord::GroupRole]) -> bool {
        let before = self.doc.clone();
        let next = self.doc.next_id;
        if let Ok(plan) = self.revert_all_plan() {
            self.doc = plan.doc;
            self.doc.next_id = next;
            self.revert_pending = None;
            self.rebuild_rows();
        }
        if self.apply_roles_quietly(roles) {
            self.recompute_source();
            return true;
        }
        self.doc = before;
        self.revert_pending = None;
        self.recompute_source();
        self.rebuild_rows();
        false
    }

    /// 照目前的狀態要寫進紀錄的值：這首不自動分軌，與已還原的組裡有改動、指到一行的項目。
    #[must_use]
    pub fn song_record(&self) -> SongRecord {
        let reverted_units: Vec<Vec<usize>> = self
            .revert_units()
            .into_iter()
            .filter(|u| u.state == UnitState::Reverted)
            .map(|u| u.items)
            .collect();
        let mut reverted: Vec<RevertedEntry> = self
            .record_entries()
            .into_iter()
            .filter(|(_, i)| reverted_units.iter().any(|u| u.contains(i)))
            .map(|(e, _)| e)
            .collect();
        reverted.dedup();
        let (interlude_gap_ms, marks) = self.interlude_for_record();
        SongRecord {
            no_split: self.no_split,
            reverted,
            interlude_gap_ms,
            interlude: marks
                .into_iter()
                .map(|(at, interlude)| crate::edit::songrecord::InterludeMark { at, interlude })
                .collect(),
            roles: self.roles.current.clone(),
            auto_reading: (!self.auto_reading_ask)
                .then_some(crate::edit::songrecord::AutoReadingRecord { ask: false }),
            singer_colors: self.singer_colors_to_record(),
            singer_order: self.singer_order_to_record(),
        }
    }

    /// 匯出的新檔要記的：同 [`Session::song_record`]，但寫出的檔裡沒有演唱者的顏色，來源檔自己帶的（外掛格式）也要記，
    /// 不然播新檔時就沒有了（singer-display §3.4）。
    #[must_use]
    pub fn song_record_for_export(&self) -> SongRecord {
        let hex = crate::display::singers::hex;
        SongRecord {
            singer_colors: self
                .doc
                .singers
                .iter()
                .filter_map(|s| Some((s.name.clone(), hex(s.color.as_deref()?)?)))
                .collect(),
            ..self.song_record()
        }
    }

    /// 紀錄的鍵（讀入的位元組、採用的格式與編碼）；新文件、沒有基準或沒有編碼時 None。
    #[must_use]
    pub fn song_record_key(&self) -> Option<serde_json::Map<String, serde_json::Value>> {
        let b = self.baseline.as_ref()?;
        key_of(&b.bytes, &b.read)
    }

    /// 這首不自動分軌（寫紀錄時用；這次的狀態由辨識結果的還原另外做）。
    /// 讀音自動推測的提示列要不要問這首（「這首不用」＝false；寫紀錄時用，不算文件的改動）。
    pub fn set_auto_reading_ask(&mut self, on: bool) {
        self.auto_reading_ask = on;
    }

    #[must_use]
    pub fn auto_reading_ask(&self) -> bool {
        self.auto_reading_ask
    }

    pub fn set_no_split(&mut self, on: bool) {
        self.no_split = on;
    }

    #[must_use]
    pub fn no_split(&self) -> bool {
        self.no_split
    }

    /// 開檔時照這首記住的設定做了什麼（沒有紀錄時 None）。
    #[must_use]
    pub fn record_report(&self) -> Option<RecordReport> {
        self.record_report
    }

    /// 這一項的種類（紀錄的去處的種類：`layers`、`info`、`split`、`prefix`）；沒有這一項時 None。
    #[must_use]
    pub fn item_family(&self, index: usize) -> Option<&'static str> {
        self.recognition
            .items
            .get(index)
            .map(crate::edit::songrecord::family_of_item)
    }
}
