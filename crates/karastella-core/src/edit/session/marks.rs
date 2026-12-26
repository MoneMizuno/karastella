//! 標註（studio-ui §2.2「歌詞 ▸ 標註 ▸」；design/dialogs §6「管理演唱者」；ir-reference §4.3、§4.5、§4.6、§12 IR-10）。
//!
//! - 全部手動標註，不從括號或引號推斷（authoring-conventions §2）。作用在選取的行所在的軌（主軌、同時歌詞軌；翻譯、
//!   羅馬字軌不標）。
//! - **演唱者**（行）：可以複選。選取的行都已經有這一位時拿掉，否則替還沒有的加上；「無」清掉。這一行的 singers 改了就
//!   清掉辨識出的前綴原文（`singer_prefix`，ir-reference §4.5）。
//! - **聲部**（單位）：主唱／伴唱／即興／合唱／無。**強調**（單位）：選取的單位都已經強調時取消，否則全部強調。
//!   選在行頭、行尾時是整行的單位。
//! - **結尾標記、資訊行**（行）：選取的行都已經有時取消，否則全部加上。
//! - **管理演唱者**：新增、改設定（名稱、讀音、顏色、種類）、刪除（用到它的行一起拿掉這一位）；改名時單位上 WebVTT 逐段的
//!   演唱者名（`vtt.voice`）跟著改（formats/webvtt §4.3）。
//! - 每一個動作一個復原步驟。

use super::Session;
use crate::edit::history::{self, Step, StepLabel};
use crate::edit::selection::Station;
use crate::ir::{Document, Id, LineKind, Part, Singer, SingerKind, TrackRole};

/// 做不了的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkRefusal {
    ReadOnly,
    NoSelection,
    /// 翻譯、羅馬字軌的行不標
    NotMarkTrack,
    /// 沒有這位演唱者
    NoSinger,
    /// 名稱空白
    EmptyName,
    /// 已經有同名的演唱者
    DuplicateName,
    /// 顏色要寫成 #RRGGBB
    BadColor,
    Unchanged,
}

/// 結尾標記或資訊行。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkKind {
    End,
    Info,
}

/// 演唱者的設定。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SingerSpec {
    pub name: String,
    pub reading: Option<String>,
    pub color: Option<String>,
    pub kind: SingerKind,
}

/// 選取的標註狀態（選單的勾選）：`Some(true)`＝全部、`Some(false)`＝都沒有、`None`＝有的有、有的沒有。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkState {
    pub singers: Vec<(Id, Option<bool>)>,
    /// 單位的聲部：都相同時 `Some(那個)`，不同時 None
    pub part: Option<Option<Part>>,
    pub emphasis: Option<bool>,
    pub end: Option<bool>,
    pub info: Option<bool>,
}

fn all_or_mixed(v: impl Iterator<Item = bool>) -> Option<bool> {
    let mut first = None;
    for x in v {
        match first {
            None => first = Some(x),
            Some(f) if f != x => return None,
            _ => {}
        }
    }
    Some(first.unwrap_or(false))
}

fn color_ok(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit())
}

impl Session {
    /// 選取的行：(軌的索引, [行的索引])；範圍時是範圍裡的每一個歌詞行。
    fn mark_lines(&self) -> Result<(usize, Vec<usize>), MarkRefusal> {
        let (tid, lid) = self.selection.line.ok_or(MarkRefusal::NoSelection)?;
        let (ti, li) = self.locate(tid, lid).ok_or(MarkRefusal::NoSelection)?;
        if matches!(
            self.doc.tracks[ti].role,
            TrackRole::Translation | TrackRole::Romanization
        ) {
            return Err(MarkRefusal::NotMarkTrack);
        }
        let rows: Vec<usize> = match (self.segment_spans(), self.range()) {
            // 多段選取：每一段的行合起來
            (Some((_, segs)), _) => {
                let lines = &self.doc.tracks[ti].lines;
                let mut v: Vec<usize> = segs
                    .iter()
                    .flatten()
                    .filter_map(|(id, _)| lines.iter().position(|l| l.id == *id))
                    .collect();
                v.sort_unstable();
                v.dedup();
                v
            }
            (None, Some(r)) => (r.start.0..=r.end.0).collect(),
            (None, None) => vec![li],
        };
        let rows: Vec<usize> = rows
            .into_iter()
            .filter(|&k| self.doc.tracks[ti].lines[k].kind == LineKind::Lyric)
            .collect();
        if rows.is_empty() {
            return Err(MarkRefusal::NoSelection);
        }
        Ok((ti, rows))
    }

    /// 選取的單位：(軌的索引, [(行的索引, 單位的索引)])；選在行頭、行尾時是整行的單位。
    fn mark_units(&self) -> Result<(usize, Vec<(usize, usize)>), MarkRefusal> {
        let (ti, rows) = self.mark_lines()?;
        let t = &self.doc.tracks[ti];
        let mut out = Vec::new();
        if let Some((_, segs)) = self.segment_spans() {
            for (id, span) in segs.iter().flatten() {
                let Some(li) = t.lines.iter().position(|l| l.id == *id) else {
                    continue;
                };
                if let Some((lo, hi)) = *span {
                    out.extend((lo..=hi).map(|w| (li, w)));
                }
            }
            out.sort_unstable();
            out.dedup();
            return Ok((ti, out));
        }
        match self.range() {
            Some(r) => {
                for &li in &rows {
                    let n = t.lines[li].words.len();
                    if n == 0 {
                        continue;
                    }
                    let lo = if li == r.start.0 { r.start.1 } else { 0 };
                    let hi = if li == r.end.0 { r.end.1 } else { n - 1 };
                    out.extend((lo.min(n - 1)..=hi.min(n - 1)).map(|w| (li, w)));
                }
            }
            None => {
                let li = rows[0];
                let n = t.lines[li].words.len();
                match self.selection.station {
                    Station::Unit(i) if i < n => out.push((li, i)),
                    _ => out.extend((0..n).map(|w| (li, w))),
                }
            }
        }
        if out.is_empty() {
            return Err(MarkRefusal::NoSelection);
        }
        Ok((ti, out))
    }

    /// 選取的標註狀態（沒有選取、或在翻譯列上時 None）。
    #[must_use]
    pub fn mark_state(&self) -> Option<MarkState> {
        let (ti, rows) = self.mark_lines().ok()?;
        let t = &self.doc.tracks[ti];
        let lines: Vec<&crate::ir::Line> = rows.iter().map(|&k| &t.lines[k]).collect();
        let singers = self
            .doc
            .singers
            .iter()
            .map(|s| {
                (
                    s.id,
                    all_or_mixed(lines.iter().map(|l| l.singers.contains(&s.id))),
                )
            })
            .collect();
        let units: Vec<&crate::ir::Word> = self
            .mark_units()
            .map(|(_, u)| u.iter().map(|&(li, wi)| &t.lines[li].words[wi]).collect())
            .unwrap_or_default();
        let part = match units.first() {
            Some(f) => units.iter().all(|w| w.part == f.part).then_some(f.part),
            None => Some(None),
        };
        Some(MarkState {
            singers,
            part,
            emphasis: all_or_mixed(units.iter().map(|w| w.emphasis)),
            end: all_or_mixed(lines.iter().map(|l| l.marks.end)),
            info: all_or_mixed(lines.iter().map(|l| l.marks.info)),
        })
    }

    /// 改好的複本放回去、記一個復原步驟。
    fn mark_step(
        &mut self,
        kind: &'static str,
        doc: Document,
    ) -> Result<super::ChangeSet, MarkRefusal> {
        if doc == self.doc {
            return Err(MarkRefusal::Unchanged);
        }
        let patches = history::diff(&self.doc, &doc);
        let lines: Vec<Id> = patches
            .iter()
            .flat_map(|p| p.lines.iter().map(|x| x.0))
            .collect();
        let singers = (doc.singers != self.doc.singers)
            .then(|| Box::new((self.doc.singers.clone(), doc.singers.clone())));
        let count = lines.len();
        self.doc = doc;
        let sel = self.selection;
        self.history.push(Step {
            label: StepLabel {
                kind,
                at: None,
                value: None,
                count,
            },
            patches,
            meta: None,
            singers,
            tracks: None,
            settings: None,
            stakes: None,
            source: None,
            before: sel,
            after: sel,
        });
        self.revision += 1;
        self.rebuild_rows();
        Ok(self.change_set(lines, false))
    }

    fn writable(&self) -> Result<(), MarkRefusal> {
        if self.read_only().is_some() {
            Err(MarkRefusal::ReadOnly)
        } else {
            Ok(())
        }
    }

    /// 演唱者：選取的行都已經有這一位時拿掉，否則替還沒有的加上。
    pub fn toggle_singer(&mut self, singer: Id) -> Result<super::ChangeSet, MarkRefusal> {
        self.writable()?;
        if !self.doc.singers.iter().any(|s| s.id == singer) {
            return Err(MarkRefusal::NoSinger);
        }
        let (ti, rows) = self.mark_lines()?;
        let mut doc = self.doc.clone();
        let all = rows
            .iter()
            .all(|&k| doc.tracks[ti].lines[k].singers.contains(&singer));
        for &k in &rows {
            let l = &mut doc.tracks[ti].lines[k];
            let before = l.singers.clone();
            if all {
                l.singers.retain(|s| *s != singer);
            } else if !l.singers.contains(&singer) {
                l.singers.push(singer);
            }
            if l.singers != before {
                l.singer_prefix = None;
            }
        }
        self.mark_step("mark_singer", doc)
    }

    /// 演唱者「無」：清掉選取的行的演唱者。
    pub fn clear_singers(&mut self) -> Result<super::ChangeSet, MarkRefusal> {
        self.writable()?;
        let (ti, rows) = self.mark_lines()?;
        let mut doc = self.doc.clone();
        for &k in &rows {
            let l = &mut doc.tracks[ti].lines[k];
            if !l.singers.is_empty() {
                l.singers.clear();
                l.singer_prefix = None;
            }
        }
        self.mark_step("mark_singer", doc)
    }

    /// 聲部（選取的單位）。
    pub fn set_part(&mut self, part: Option<Part>) -> Result<super::ChangeSet, MarkRefusal> {
        self.writable()?;
        let (ti, units) = self.mark_units()?;
        let mut doc = self.doc.clone();
        for (li, wi) in units {
            doc.tracks[ti].lines[li].words[wi].part = part;
        }
        self.mark_step("mark_part", doc)
    }

    /// 強調：選取的單位都已經強調時取消，否則全部強調。
    pub fn toggle_emphasis(&mut self) -> Result<super::ChangeSet, MarkRefusal> {
        self.writable()?;
        let (ti, units) = self.mark_units()?;
        let mut doc = self.doc.clone();
        let all = units
            .iter()
            .all(|&(li, wi)| doc.tracks[ti].lines[li].words[wi].emphasis);
        for (li, wi) in units {
            doc.tracks[ti].lines[li].words[wi].emphasis = !all;
        }
        self.mark_step("mark_emphasis", doc)
    }

    /// 結尾標記、資訊行：選取的行都已經有時取消，否則全部加上。
    pub fn toggle_mark(&mut self, which: MarkKind) -> Result<super::ChangeSet, MarkRefusal> {
        self.writable()?;
        let (ti, rows) = self.mark_lines()?;
        let mut doc = self.doc.clone();
        let get = |l: &crate::ir::Line| match which {
            MarkKind::End => l.marks.end,
            MarkKind::Info => l.marks.info,
        };
        let all = rows.iter().all(|&k| get(&doc.tracks[ti].lines[k]));
        for &k in &rows {
            let m = &mut doc.tracks[ti].lines[k].marks;
            match which {
                MarkKind::End => m.end = !all,
                MarkKind::Info => m.info = !all,
            }
        }
        self.mark_step(
            match which {
                MarkKind::End => "mark_end",
                MarkKind::Info => "mark_info",
            },
            doc,
        )
    }

    fn singer_from(
        &self,
        spec: &SingerSpec,
        id: Id,
        except: Option<Id>,
    ) -> Result<Singer, MarkRefusal> {
        let name = spec.name.trim();
        if name.is_empty() {
            return Err(MarkRefusal::EmptyName);
        }
        if self
            .doc
            .singers
            .iter()
            .any(|s| Some(s.id) != except && s.name == name)
        {
            return Err(MarkRefusal::DuplicateName);
        }
        let color = spec
            .color
            .as_ref()
            .map(|c| c.trim().to_ascii_uppercase())
            .filter(|c| !c.is_empty());
        if color.as_deref().is_some_and(|c| !color_ok(c)) {
            return Err(MarkRefusal::BadColor);
        }
        Ok(Singer {
            id,
            name: name.to_string(),
            reading: spec
                .reading
                .as_ref()
                .map(|r| r.trim().to_string())
                .filter(|r| !r.is_empty()),
            color,
            kind: spec.kind,
        })
    }

    /// 新增一位演唱者；回傳 (id, 變更集)。
    pub fn add_singer(&mut self, spec: &SingerSpec) -> Result<(Id, super::ChangeSet), MarkRefusal> {
        self.writable()?;
        let id = self.doc.next_id;
        let singer = self.singer_from(spec, id, None)?;
        let mut doc = self.doc.clone();
        doc.next_id = Id::new(id.get().saturating_add(1)).unwrap_or(id);
        doc.singers.push(singer);
        let cs = self.mark_step("singer_add", doc)?;
        Ok((id, cs))
    }

    /// 改一位演唱者的設定；改名時單位上的 `vtt.voice` 跟著改（同一個復原步驟）。
    pub fn edit_singer(
        &mut self,
        id: Id,
        spec: &SingerSpec,
    ) -> Result<super::ChangeSet, MarkRefusal> {
        self.writable()?;
        let old = self
            .doc
            .singers
            .iter()
            .find(|s| s.id == id)
            .cloned()
            .ok_or(MarkRefusal::NoSinger)?;
        let new = self.singer_from(spec, id, Some(id))?;
        let mut doc = self.doc.clone();
        if new.name != old.name {
            for t in &mut doc.tracks {
                for l in &mut t.lines {
                    for w in &mut l.words {
                        if w.format_attrs.get("vtt.voice") == Some(&old.name) {
                            w.format_attrs.insert("vtt.voice".into(), new.name.clone());
                        }
                    }
                }
            }
        }
        if let Some(s) = doc.singers.iter_mut().find(|s| s.id == id) {
            *s = new;
        }
        self.mark_step("singer_edit", doc)
    }

    /// 用到這位演唱者的行數（刪除前先說明）。
    #[must_use]
    pub fn singer_usage(&self, id: Id) -> usize {
        self.doc
            .tracks
            .iter()
            .flat_map(|t| t.lines.iter())
            .filter(|l| l.singers.contains(&id))
            .count()
    }

    /// 刪除一位演唱者：用到它的行一起拿掉這一位（那些行的前綴原文也清掉）。
    pub fn delete_singer(&mut self, id: Id) -> Result<super::ChangeSet, MarkRefusal> {
        self.writable()?;
        if !self.doc.singers.iter().any(|s| s.id == id) {
            return Err(MarkRefusal::NoSinger);
        }
        let mut doc = self.doc.clone();
        doc.singers.retain(|s| s.id != id);
        for t in &mut doc.tracks {
            for l in &mut t.lines {
                if l.singers.contains(&id) {
                    l.singers.retain(|s| *s != id);
                    l.singer_prefix = None;
                }
            }
        }
        self.mark_step("singer_delete", doc)
    }

    /// 演唱者表（照文件裡的順序）。
    #[must_use]
    pub fn singers(&self) -> &[Singer] {
        &self.doc.singers
    }

    /// 第一位與自動的顏色照演唱者表的順序（在「管理演唱者」改過）；否則照唱的句數（singer-display V-3）。
    #[must_use]
    pub fn singers_by_list(&self) -> bool {
        self.singers_by_list
    }

    /// 演唱者表照唱的句數排好的樣子。
    fn ranked_singers(&self) -> Vec<Singer> {
        crate::display::singers::ranked(&self.doc)
            .into_iter()
            .filter_map(|id| self.doc.singers.iter().find(|s| s.id == id).cloned())
            .collect()
    }

    /// 換成照演唱者表的順序（先把表排成現在的名次，畫面上的顏色不變），或換回照唱的句數。一個復原步驟。
    pub fn set_singers_by_list(&mut self, on: bool) -> Result<super::ChangeSet, MarkRefusal> {
        self.writable()?;
        let singers = if on && !self.singers_by_list {
            self.ranked_singers()
        } else {
            self.doc.singers.clone()
        };
        self.order_step(singers, on)
    }

    /// 一位演唱者往前（`up`）或往後移一位；還照句數時先排成現在的名次、改成照表的順序。一個復原步驟。
    pub fn move_singer(&mut self, id: Id, up: bool) -> Result<super::ChangeSet, MarkRefusal> {
        self.writable()?;
        let mut singers = if self.singers_by_list {
            self.doc.singers.clone()
        } else {
            self.ranked_singers()
        };
        let i = singers
            .iter()
            .position(|s| s.id == id)
            .ok_or(MarkRefusal::NoSinger)?;
        let j = if up {
            i.checked_sub(1)
        } else {
            Some(i + 1).filter(|j| *j < singers.len())
        };
        singers.swap(i, j.ok_or(MarkRefusal::Unchanged)?);
        self.order_step(singers, true)
    }

    /// 演唱者表的順序與「照表的順序」一起換。步驟的 `value` 記著換之前（第 0 位元）與之後（第 1 位元）照不照表的順序。
    fn order_step(
        &mut self,
        singers: Vec<Singer>,
        by_list: bool,
    ) -> Result<super::ChangeSet, MarkRefusal> {
        let before = self.singers_by_list;
        if before == by_list && singers == self.doc.singers {
            return Err(MarkRefusal::Unchanged);
        }
        let patch = (singers != self.doc.singers)
            .then(|| Box::new((self.doc.singers.clone(), singers.clone())));
        self.doc.singers = singers;
        self.singers_by_list = by_list;
        let sel = self.selection;
        self.history.push(Step {
            label: StepLabel {
                kind: ORDER_STEP,
                at: None,
                value: Some(i64::from(before) | (i64::from(by_list) << 1)),
                count: 0,
            },
            patches: Vec::new(),
            meta: None,
            singers: patch,
            tracks: None,
            settings: None,
            stakes: None,
            source: None,
            before: sel,
            after: sel,
        });
        self.revision += 1;
        self.rebuild_rows();
        Ok(self.change_set(Vec::new(), false))
    }
}

/// 演唱者順序的復原步驟。
const ORDER_STEP: &str = "singer_order";

/// 復原（`undo`）或重做到這一步時，照不照演唱者表的順序；不是這種步驟時 None。
pub(super) fn order_after(label: Option<&StepLabel>, undo: bool) -> Option<bool> {
    let l = label.filter(|l| l.kind == ORDER_STEP)?;
    Some(l.value? & (if undo { 1 } else { 2 }) != 0)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::edit::open::{OpenRequest, open_lyrics};
    use crate::edit::selection::Selection;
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

    fn spec(name: &str) -> SingerSpec {
        SingerSpec {
            name: name.into(),
            reading: None,
            color: None,
            kind: SingerKind::Person,
        }
    }

    const TEXT: &str = "[00:01.00]<00:01.00>あ<00:01.40>い<00:01.80>\n[00:03.00]<00:03.00>う<00:03.40>え<00:03.80>\n";

    fn range_all(s: &mut Session) {
        let t = s.document().tracks[0].id;
        let l0 = s.document().tracks[0].lines[0].id;
        let l1 = s.document().tracks[0].lines[1].id;
        s.select(Selection {
            line: Some((t, l1)),
            station: Station::Unit(1),
            anchor: Some((l0, Station::Unit(0))),
        });
    }

    /// 演唱者的順序（singer-display V-3）：平常照唱的句數；移動過就照表的順序，復原、重做一起回來，專案檔與這首記住的
    /// 設定都帶著。
    #[test]
    fn moving_a_singer_fixes_the_order_and_undoes() {
        use crate::display::singers::{Resolved, Singers, Source};
        let text = "[00:01.00]<00:01.00>あ<00:01.80>\n[00:03.00]<00:03.00>い<00:03.80>\n[00:05.00]<00:05.00>う<00:05.80>\n";
        let mut s = session(text);
        let (a, _) = s.add_singer(&spec("A")).unwrap();
        let (b, _) = s.add_singer(&spec("B")).unwrap();
        let (c, _) = s.add_singer(&spec("C")).unwrap();
        // A 唱一句、B 唱兩句、C 沒唱
        let t = s.document().tracks[0].id;
        let lines: Vec<Id> = s.document().tracks[0].lines.iter().map(|l| l.id).collect();
        for (l, who) in lines.iter().zip([a, b, b]) {
            s.select(Selection::at(t, *l, Station::Head));
            s.toggle_singer(who).unwrap();
        }
        let first = |s: &Session| {
            let o = Singers {
                by_list: s.singers_by_list(),
                ..Singers::default()
            };
            Resolved::build(s.document(), &o)
                .sources
                .into_iter()
                .find(|(_, x)| *x == Source::First)
                .map(|(id, _)| id)
        };
        let order = |s: &Session| s.singers().iter().map(|x| x.id).collect::<Vec<_>>();
        assert_eq!((first(&s), s.singers_by_list()), (Some(b), false));
        assert_eq!(order(&s), [a, b, c]);
        // 改成照表的順序：先排成現在的名次，第一位不變
        s.set_singers_by_list(true).unwrap();
        assert_eq!((order(&s), first(&s)), (vec![b, a, c], Some(b)));
        assert_eq!(
            s.set_singers_by_list(true).unwrap_err(),
            MarkRefusal::Unchanged
        );
        s.undo().unwrap();
        assert_eq!((order(&s), s.singers_by_list()), (vec![a, b, c], false));
        // 直接移動：還照句數時先排成名次（B、A、C），再把 A 往前
        s.move_singer(a, true).unwrap();
        assert_eq!((order(&s), first(&s)), (vec![a, b, c], Some(a)));
        assert!(s.singers_by_list() && s.dirty());
        assert_eq!(s.move_singer(a, true).unwrap_err(), MarkRefusal::Unchanged);
        assert_eq!(s.move_singer(c, false).unwrap_err(), MarkRefusal::Unchanged);
        s.undo().unwrap();
        assert_eq!((first(&s), s.singers_by_list()), (Some(b), false));
        s.redo().unwrap();
        assert_eq!((first(&s), s.singers_by_list()), (Some(a), true));
        // 這首記住的設定：名字照順序；重新開同一個檔時照它
        s.move_singer(c, true).unwrap();
        let rec = s.song_record();
        assert_eq!(rec.singer_order, ["A", "C", "B"]);
        let mut again = session(text);
        for n in ["B", "A", "D"] {
            again.add_singer(&spec(n)).unwrap();
        }
        again.apply_song_record(&rec, crate::edit::songrecord::Ran::default());
        let names: Vec<&str> = again.singers().iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["A", "B", "D"]);
        assert!(again.singers_by_list());
        // 專案檔
        let p = s.project_snapshot(None);
        assert!(p.singers_by_list);
        // 換回照句數
        s.set_singers_by_list(false).unwrap();
        assert_eq!(first(&s), Some(b));
        assert!(s.song_record().singer_order.is_empty());
    }

    #[test]
    fn singers_toggle_on_lines_and_the_table_undoes() {
        let mut s = session(TEXT);
        let (a, _) = s.add_singer(&spec("A")).unwrap();
        let (b, _) = s.add_singer(&spec("B")).unwrap();
        assert_eq!(
            s.add_singer(&spec(" A ")).unwrap_err(),
            MarkRefusal::DuplicateName
        );
        assert_eq!(
            s.add_singer(&spec("  ")).unwrap_err(),
            MarkRefusal::EmptyName
        );
        let mut bad = spec("C");
        bad.color = Some("red".into());
        assert_eq!(s.add_singer(&bad).unwrap_err(), MarkRefusal::BadColor);
        // 第一行先掛 A；整個範圍按 A：有的沒有 → 全部加上；再按一次 → 全部拿掉
        let t = s.document().tracks[0].id;
        let l0 = s.document().tracks[0].lines[0].id;
        s.select(Selection::at(t, l0, Station::Head));
        s.toggle_singer(a).unwrap();
        s.doc.tracks[0].lines[0].singer_prefix = Some("A：".into());
        s.rebuild_rows();
        range_all(&mut s);
        assert_eq!(s.mark_state().unwrap().singers[0], (a, None));
        s.toggle_singer(a).unwrap();
        assert_eq!(s.mark_state().unwrap().singers[0], (a, Some(true)));
        s.toggle_singer(b).unwrap();
        assert_eq!(s.document().tracks[0].lines[1].singers, [a, b]);
        s.toggle_singer(a).unwrap();
        assert_eq!(s.document().tracks[0].lines[0].singers, [b]);
        // 改了 singers 的行，前綴原文清掉
        assert!(s.document().tracks[0].lines[0].singer_prefix.is_none());
        s.clear_singers().unwrap();
        assert!(
            s.document().tracks[0]
                .lines
                .iter()
                .all(|l| l.singers.is_empty())
        );
        assert_eq!(s.clear_singers().unwrap_err(), MarkRefusal::Unchanged);
        // 刪除演唱者：用到它的行一起拿掉；復原連演唱者表一起回來
        s.undo().unwrap();
        assert_eq!(s.singer_usage(b), 2);
        s.delete_singer(b).unwrap();
        assert!(s.singers().iter().all(|x| x.id != b));
        assert!(
            s.document().tracks[0]
                .lines
                .iter()
                .all(|l| !l.singers.contains(&b))
        );
        s.undo().unwrap();
        assert!(s.singers().iter().any(|x| x.id == b));
        assert_eq!(s.singer_usage(b), 2);
    }

    #[test]
    fn rename_follows_vtt_voice_and_parts_emphasis_marks() {
        let mut s = session(TEXT);
        let (a, _) = s.add_singer(&spec("A")).unwrap();
        s.doc.tracks[0].lines[0].words[0]
            .format_attrs
            .insert("vtt.voice".into(), "A".into());
        s.rebuild_rows();
        let mut sp = spec("Alice");
        sp.color = Some("#ff8800".into());
        s.edit_singer(a, &sp).unwrap();
        assert_eq!(s.singers()[0].color.as_deref(), Some("#FF8800"));
        assert_eq!(
            s.document().tracks[0].lines[0].words[0].format_attrs["vtt.voice"],
            "Alice"
        );
        // 改名一個復原步驟：vtt.voice 也回去
        s.undo().unwrap();
        assert_eq!(
            s.document().tracks[0].lines[0].words[0].format_attrs["vtt.voice"],
            "A"
        );
        // 聲部與強調在單位上；選在行頭是整行
        let t = s.document().tracks[0].id;
        let l0 = s.document().tracks[0].lines[0].id;
        s.select(Selection::at(t, l0, Station::Unit(1)));
        s.set_part(Some(Part::Backing)).unwrap();
        assert_eq!(
            s.document().tracks[0].lines[0].words[1].part,
            Some(Part::Backing)
        );
        assert_eq!(s.document().tracks[0].lines[0].words[0].part, None);
        s.select(Selection::at(t, l0, Station::Head));
        assert_eq!(s.mark_state().unwrap().part, None);
        s.toggle_emphasis().unwrap();
        assert!(
            s.document().tracks[0].lines[0]
                .words
                .iter()
                .all(|w| w.emphasis)
        );
        s.toggle_emphasis().unwrap();
        assert!(
            s.document().tracks[0].lines[0]
                .words
                .iter()
                .all(|w| !w.emphasis)
        );
        // 結尾標記、資訊行
        range_all(&mut s);
        s.toggle_mark(MarkKind::End).unwrap();
        assert!(s.document().tracks[0].lines.iter().all(|l| l.marks.end));
        assert_eq!(s.mark_state().unwrap().end, Some(true));
        s.toggle_mark(MarkKind::Info).unwrap();
        s.toggle_mark(MarkKind::Info).unwrap();
        assert!(s.document().tracks[0].lines.iter().all(|l| !l.marks.info));
    }
}
