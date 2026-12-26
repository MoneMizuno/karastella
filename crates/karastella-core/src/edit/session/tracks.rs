//! 軌的指令（studio-ui §1.9、§2.2「歌詞 ▸ 軌 ▸」；design/dialogs §6）：新增軌、軌設定、刪除目前軌、配對到行。
//!
//! - **新增軌**：翻譯、羅馬字、同時歌詞軌；名稱、語言、預設聲部、（羅馬字的）拼寫系統、排序（在非主軌裡的位置）。
//!   直接套用。
//! - **軌設定**：作用在目前軌（選取所在的軌）。主軌的種類固定，只能改名稱、語言、預設聲部。種類改成翻譯或羅馬字會拿掉
//!   這條軌的讀音資料（讀音與逐字時間、假名行的時間模式與行尾、對不齊的整行假名；讀音只掛在主軌與同時歌詞軌，
//!   ir-reference §4.7），把羅馬字改成別的種類會拿掉拼寫系統——這兩種先試算給你看（[`Session::track_plan`]）。
//! - **刪除目前軌**：主軌不能刪；先給行數與有自己時間的行數（確認對話框），再刪。選取在那條軌上時改成它所屬的主歌詞行。
//! - **配對到行**：選取是一行非主軌的行（不是範圍）時，指定配對的主歌詞行或不配對；同一條軌上原本配對到那一行主歌詞的
//!   行改成不配對（[`Session::pair_info`] 先說明）。之後照組排好（軌裡的順序和歌詞表一致）。
//! - 軌清單本身變了的步驟（新增、刪除、改設定）在復原歷史裡存整份軌清單的改前改後（`Step.tracks`），一步就能復原。

use super::Session;
use crate::edit::groups::{self, Owner};
use crate::edit::history::{self, Step, StepLabel};
use crate::edit::selection::{Selection, Station};
use crate::ir::{Document, Id, Line, LineKind, Part, ReadingTiming, Track, TrackRole};

/// 軌的設定（新增與軌設定共用）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackSpec {
    pub role: TrackRole,
    pub name: Option<String>,
    pub lang: Option<String>,
    pub scheme: Option<String>,
    pub default_part: Option<Part>,
    /// 在非主軌裡的位置（0＝第一條非主軌；None＝最後／不變）
    pub order: Option<usize>,
}

/// 軌設定的試算。
#[derive(Clone, Debug)]
pub struct TrackPlan {
    pub revision: u64,
    pub track: Id,
    /// 拿掉讀音的行數、讀音的份數、讀音的逐字時間數
    pub reading_lines: usize,
    pub readings: usize,
    pub reading_times: usize,
    /// 拿掉拼寫系統
    pub scheme_removed: bool,
    pub needs_review: bool,
    doc: Document,
}

/// 刪除目前軌的確認內容。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeleteInfo {
    pub track: Id,
    pub index: usize,
    pub lines: usize,
    /// 有自己的時間的行數（ir-reference §8）
    pub timed_lines: usize,
    /// 這條軌上所有存下來的時間個數
    pub times: usize,
}

/// 做不了的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackRefusal {
    ReadOnly,
    NoSelection,
    /// 主軌：不能新增第二條、不能刪、不能改種類
    MainTrack,
    /// 選了範圍、或選在主軌上（配對到行）
    NotOneLine,
    /// 指定的主歌詞行不存在、不是歌詞行
    BadTarget,
    /// 語言標籤不合 BCP 47 的樣子
    BadLang,
    /// 這條軌上已經有配對到那一行主歌詞的行（翻譯面板：改字走原地改字）
    AlreadyPaired,
    Unchanged,
    Stale,
}

/// 這一行有沒有存下來的時間（ir-reference §8「有自己的時間」）。
pub(super) fn has_own_time(l: &Line) -> bool {
    l.start.is_some()
        || l.end.is_some()
        || l.reading_end.is_some()
        || l.words.iter().any(|w| {
            w.start.is_some()
                || w.end.is_some()
                || w.readings
                    .iter()
                    .any(|r| r.segments.iter().any(|s| s.start.is_some()))
        })
        || l.reading_unaligned
            .as_ref()
            .is_some_and(|r| r.segments.iter().any(|s| s.start.is_some()))
}

pub(super) fn times_in(l: &Line) -> usize {
    let mut n = [l.start, l.end, l.reading_end].iter().flatten().count();
    for w in &l.words {
        n += [w.start, w.end].iter().flatten().count();
        n += w
            .readings
            .iter()
            .flat_map(|r| r.segments.iter())
            .filter(|s| s.start.is_some())
            .count();
    }
    n + l.reading_unaligned.as_ref().map_or(0, |r| {
        r.segments.iter().filter(|s| s.start.is_some()).count()
    })
}

/// 語言標籤的樣子（ir.schema.json 的 lang：`^[A-Za-z]{2,8}(-[A-Za-z0-9]{1,8})*$`）。
fn lang_ok(s: &str) -> bool {
    let mut parts = s.split('-');
    let first = parts.next().unwrap_or("");
    (2..=8).contains(&first.len())
        && first.chars().all(|c| c.is_ascii_alphabetic())
        && parts.all(|p| (1..=8).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphanumeric()))
}

fn clean(s: &Option<String>) -> Option<String> {
    s.as_ref()
        .map(|x| x.trim().to_owned())
        .filter(|x| !x.is_empty())
}

/// 把非主軌移到第 `order` 個非主軌的位置（主軌的位置不動）。
fn place(tracks: &mut Vec<Track>, id: Id, order: usize) {
    let Some(from) = tracks.iter().position(|t| t.id == id) else {
        return;
    };
    let t = tracks.remove(from);
    let others: Vec<usize> = (0..tracks.len())
        .filter(|&i| tracks[i].role != TrackRole::Main)
        .collect();
    let at = match others.get(order) {
        Some(&i) => i,
        None => others.last().map_or(tracks.len(), |&i| i + 1),
    };
    tracks.insert(at.min(tracks.len()), t);
}

/// 照設定在文件裡建一條新的非主軌（照排序放好），回傳它的 id；設定不對時文件不動。
pub(super) fn build_track(doc: &mut Document, spec: &TrackSpec) -> Result<Id, TrackRefusal> {
    if spec.role == TrackRole::Main {
        return Err(TrackRefusal::MainTrack);
    }
    let lang = clean(&spec.lang);
    if lang.as_deref().is_some_and(|l| !lang_ok(l)) {
        return Err(TrackRefusal::BadLang);
    }
    let id = doc.next_id;
    doc.next_id = Id::new(id.get().saturating_add(1)).unwrap_or(id);
    let mut t = Track::new(id, spec.role);
    t.name = clean(&spec.name);
    t.lang = lang;
    t.scheme = (spec.role == TrackRole::Romanization)
        .then(|| clean(&spec.scheme))
        .flatten();
    t.default_part = spec.default_part;
    doc.tracks.push(t);
    if let Some(order) = spec.order {
        place(&mut doc.tracks, id, order);
    }
    Ok(id)
}

/// 拿掉一行的讀音資料（讀音與它的逐字時間、整行假名、假名行時間模式與行尾、`reading_raw`）——翻譯、羅馬字軌不掛讀音。
pub(super) struct Stripped {
    /// 讀音份數（含整行假名）
    pub readings: usize,
    /// 讀音的逐字時間（含假名行行尾）
    pub times: usize,
    /// 這一行有任何讀音資料被拿掉（包括只有時間模式不是共用）
    pub touched: bool,
}

pub(super) fn strip_readings(l: &mut Line) -> Stripped {
    let readings = l.words.iter().map(|w| w.readings.len()).sum::<usize>()
        + usize::from(l.reading_unaligned.is_some());
    let times = l
        .words
        .iter()
        .flat_map(|w| w.readings.iter())
        .flat_map(|r| r.segments.iter())
        .filter(|s| s.start.is_some())
        .count()
        + usize::from(l.reading_end.is_some())
        + l.reading_unaligned.as_ref().map_or(0, |r| {
            r.segments.iter().filter(|s| s.start.is_some()).count()
        });
    let touched = readings > 0
        || l.reading_end.is_some()
        || l.reading_timing != ReadingTiming::Shared
        || l.format_attrs.contains_key("reading_raw");
    for w in &mut l.words {
        w.readings.clear();
    }
    l.reading_unaligned = None;
    l.reading_end = None;
    l.reading_timing = ReadingTiming::Shared;
    l.format_attrs.remove("reading_raw");
    l.format_attrs.remove("reading_raw_basis");
    Stripped {
        readings,
        times,
        touched,
    }
}

impl Session {
    fn track_step(&mut self, kind: &'static str, before: Vec<Track>, sel: Selection) {
        let after = self.doc.tracks.clone();
        let prev = self.selection;
        self.history.push(Step {
            label: StepLabel {
                kind,
                at: None,
                value: None,
                count: 0,
            },
            patches: Vec::new(),
            meta: None,
            singers: None,
            tracks: Some(Box::new((before, after))),
            settings: None,
            stakes: None,
            source: None,
            before: prev,
            after: sel,
        });
        self.selection = sel;
        self.revision += 1;
        self.rebuild_rows();
    }

    /// 不顯示的非主軌（「檢視 ▸ 顯示同時歌詞軌／顯示翻譯軌」取消勾選的），照文件裡的順序。
    #[must_use]
    pub fn hidden_tracks(&self) -> Vec<Id> {
        self.doc
            .tracks
            .iter()
            .filter(|t| self.row_opts.hidden.contains(&t.id))
            .map(|t| t.id)
            .collect()
    }

    /// 顯示或隱藏一條非主軌（studio-ui §1.9）：歌詞表、時間軸、預覽都照這裡；存在專案的工作狀態（和讀音顯示一樣，
    /// 不進復原歷史、不算未存變更，下次存檔時一起寫入）；不影響匯出。隱藏選取所在的軌時，選取改成它所屬的主歌詞行。
    pub fn set_track_hidden(
        &mut self,
        track: Id,
        hidden: bool,
    ) -> Result<super::ChangeSet, TrackRefusal> {
        let t = self
            .doc
            .tracks
            .iter()
            .find(|t| t.id == track)
            .ok_or(TrackRefusal::BadTarget)?;
        if t.role == TrackRole::Main {
            return Err(TrackRefusal::MainTrack);
        }
        if self.row_opts.hidden.contains(&track) == hidden {
            return Err(TrackRefusal::Unchanged);
        }
        if hidden {
            self.selection = self.selection_off_track(track);
            self.row_opts.hidden.insert(track);
        } else {
            self.row_opts.hidden.remove(&track);
        }
        self.rebuild_rows();
        Ok(self.change_set(Vec::new(), true))
    }

    /// 選取所在的軌（目前軌）。
    fn current_track(&self) -> Option<usize> {
        let (t, _) = self.selection.line?;
        self.doc.tracks.iter().position(|x| x.id == t)
    }

    /// 選取在 `gone` 這條軌上時，改成它所屬的主歌詞行（studio-ui §1.9「選取所在的軌不見了」）。
    pub(super) fn selection_off_track(&self, gone: Id) -> Selection {
        let Some((t, l)) = self.selection.line else {
            return self.selection;
        };
        if t != gone {
            return self.selection;
        }
        let Some(main) = self.doc.main_track() else {
            return Selection::default();
        };
        let owner = self
            .doc
            .tracks
            .iter()
            .find(|x| x.id == t)
            .and_then(|track| {
                let own = groups::owners(Some(main), track);
                track
                    .lines
                    .iter()
                    .position(|x| x.id == l)
                    .and_then(|k| own.get(k).copied())
            });
        let line = match owner {
            Some(Owner::Main(m)) => main.lines.get(m),
            _ => main.lines.first(),
        };
        match line {
            Some(x) => Selection::at(
                main.id,
                x.id,
                if x.words.is_empty() {
                    Station::Head
                } else {
                    Station::Unit(0)
                },
            ),
            None => Selection::default(),
        }
    }

    /// 新增一條非主軌；直接套用、一步復原。回傳新軌的 id 與變更集。
    pub fn add_track(&mut self, spec: &TrackSpec) -> Result<(Id, super::ChangeSet), TrackRefusal> {
        if self.read_only().is_some() {
            return Err(TrackRefusal::ReadOnly);
        }
        let before = self.doc.tracks.clone();
        let id = build_track(&mut self.doc, spec)?;
        let sel = self.selection;
        self.track_step("track_add", before, sel);
        Ok((id, self.change_set(Vec::new(), true)))
    }

    /// 目前軌的設定（沒有選取時是主軌）：(軌 id, 設定, 在非主軌裡的位置)。
    #[must_use]
    pub fn track_spec(&self, track: Option<Id>) -> Option<(Id, TrackSpec)> {
        let i = match track {
            Some(id) => self.doc.tracks.iter().position(|t| t.id == id)?,
            None => self.current_track().or_else(|| {
                self.doc
                    .tracks
                    .iter()
                    .position(|t| t.role == TrackRole::Main)
            })?,
        };
        let t = &self.doc.tracks[i];
        let order = (t.role != TrackRole::Main).then(|| {
            self.doc.tracks[..i]
                .iter()
                .filter(|x| x.role != TrackRole::Main)
                .count()
        });
        Some((
            t.id,
            TrackSpec {
                role: t.role,
                name: t.name.clone(),
                lang: t.lang.clone(),
                scheme: t.scheme.clone(),
                default_part: t.default_part,
                order,
            },
        ))
    }

    /// 試算軌設定（會拿掉讀音或拼寫系統時 `needs_review`）。
    pub fn track_plan(&mut self, track: Id, spec: &TrackSpec) -> Result<TrackPlan, TrackRefusal> {
        self.track_pending = None;
        if self.read_only().is_some() {
            return Err(TrackRefusal::ReadOnly);
        }
        let i = self
            .doc
            .tracks
            .iter()
            .position(|t| t.id == track)
            .ok_or(TrackRefusal::NoSelection)?;
        let old_role = self.doc.tracks[i].role;
        if (old_role == TrackRole::Main) != (spec.role == TrackRole::Main) {
            return Err(TrackRefusal::MainTrack);
        }
        let lang = clean(&spec.lang);
        if lang.as_deref().is_some_and(|l| !lang_ok(l)) {
            return Err(TrackRefusal::BadLang);
        }
        let mut doc = self.doc.clone();
        let t = &mut doc.tracks[i];
        t.role = spec.role;
        t.name = clean(&spec.name);
        t.lang = lang;
        t.default_part = spec.default_part;
        let scheme_removed = t.scheme.is_some() && spec.role != TrackRole::Romanization;
        t.scheme = (spec.role == TrackRole::Romanization)
            .then(|| clean(&spec.scheme))
            .flatten();
        let (mut reading_lines, mut readings, mut reading_times) = (0, 0, 0);
        if matches!(spec.role, TrackRole::Translation | TrackRole::Romanization) {
            for l in &mut t.lines {
                let s = strip_readings(l);
                reading_lines += usize::from(s.touched);
                readings += s.readings;
                reading_times += s.times;
            }
        }
        if let Some(order) = spec.order
            && spec.role != TrackRole::Main
        {
            place(&mut doc.tracks, track, order);
        }
        if doc.tracks == self.doc.tracks {
            return Err(TrackRefusal::Unchanged);
        }
        groups::sort_by_groups(&mut doc);
        let plan = TrackPlan {
            revision: self.revision,
            track,
            reading_lines,
            readings,
            reading_times,
            scheme_removed,
            needs_review: readings > 0 || reading_lines > 0 || scheme_removed,
            doc,
        };
        self.track_pending = Some(plan.clone());
        Ok(plan)
    }

    /// 套用最近一次軌設定的試算；一步復原。
    pub fn track_commit(&mut self, revision: u64) -> Result<super::ChangeSet, TrackRefusal> {
        let plan = self.track_pending.take().ok_or(TrackRefusal::Stale)?;
        if plan.revision != revision || self.revision != revision {
            return Err(TrackRefusal::Stale);
        }
        let before = std::mem::replace(&mut self.doc.tracks, plan.doc.tracks);
        let sel = self.selection;
        self.track_step("track_settings", before, sel);
        Ok(self.change_set(Vec::new(), true))
    }

    /// 刪除目前軌的確認內容（主軌不能刪）。
    pub fn delete_info(&self, track: Id) -> Result<DeleteInfo, TrackRefusal> {
        let i = self
            .doc
            .tracks
            .iter()
            .position(|t| t.id == track)
            .ok_or(TrackRefusal::NoSelection)?;
        let t = &self.doc.tracks[i];
        if t.role == TrackRole::Main {
            return Err(TrackRefusal::MainTrack);
        }
        Ok(DeleteInfo {
            track,
            index: i,
            lines: t.lines.len(),
            timed_lines: t.lines.iter().filter(|l| has_own_time(l)).count(),
            times: t.lines.iter().map(times_in).sum(),
        })
    }

    /// 刪除一條非主軌；一步復原。選取在那條軌上時改成它所屬的主歌詞行。
    pub fn delete_track(&mut self, track: Id) -> Result<super::ChangeSet, TrackRefusal> {
        if self.read_only().is_some() {
            return Err(TrackRefusal::ReadOnly);
        }
        let info = self.delete_info(track)?;
        let sel = self.selection_off_track(track);
        let before = self.doc.tracks.clone();
        self.doc.tracks.remove(info.index);
        self.track_step("track_delete", before, sel);
        Ok(self.change_set(Vec::new(), true))
    }

    /// 配對到行之前的說明：同一條軌上原本配對到 `target` 的那一行（會改成不配對）。
    pub fn pair_info(&self, target: Option<Id>) -> Result<Option<Id>, TrackRefusal> {
        let (ti, li) = self.pair_source()?;
        let Some(m) = target else { return Ok(None) };
        self.main_target(m)?;
        let t = &self.doc.tracks[ti];
        Ok(t.lines
            .iter()
            .enumerate()
            .find(|(k, l)| *k != li && l.pair == Some(m))
            .map(|(_, l)| l.id))
    }

    fn pair_source(&self) -> Result<(usize, usize), TrackRefusal> {
        let (t, l) = self.selection.line.ok_or(TrackRefusal::NoSelection)?;
        if self.selection.anchor.is_some_and(|a| a.0 != l) {
            return Err(TrackRefusal::NotOneLine);
        }
        let (ti, li) = self.locate(t, l).ok_or(TrackRefusal::NoSelection)?;
        if self.doc.tracks[ti].role == TrackRole::Main {
            return Err(TrackRefusal::NotOneLine);
        }
        Ok((ti, li))
    }

    pub(super) fn main_target(&self, m: Id) -> Result<(), TrackRefusal> {
        let main = self.doc.main_track().ok_or(TrackRefusal::BadTarget)?;
        match main.lines.iter().find(|l| l.id == m) {
            Some(l) if l.kind == LineKind::Lyric => Ok(()),
            _ => Err(TrackRefusal::BadTarget),
        }
    }

    /// 配對到行：選取的那一行非主軌的行配對到主歌詞行 `target`（None＝不配對）；一步復原。
    pub fn pair_to(&mut self, target: Option<Id>) -> Result<super::ChangeSet, TrackRefusal> {
        if self.read_only().is_some() {
            return Err(TrackRefusal::ReadOnly);
        }
        let (ti, li) = self.pair_source()?;
        if let Some(m) = target {
            self.main_target(m)?;
        }
        if self.doc.tracks[ti].lines[li].pair == target {
            return Err(TrackRefusal::Unchanged);
        }
        let mut doc = self.doc.clone();
        let lid = doc.tracks[ti].lines[li].id;
        for (k, l) in doc.tracks[ti].lines.iter_mut().enumerate() {
            if k == li {
                l.pair = target;
            } else if target.is_some() && l.pair == target {
                l.pair = None;
            }
        }
        groups::sort_by_groups(&mut doc);
        let patches = history::diff(&self.doc, &doc);
        let lines: Vec<Id> = patches
            .iter()
            .flat_map(|p| p.lines.iter().map(|x| x.0))
            .collect();
        let tid = doc.tracks[ti].id;
        self.doc = doc;
        let sel = self.selection;
        self.history.push(Step {
            label: StepLabel {
                kind: "pair_to",
                at: Some((tid, lid, None)),
                value: None,
                count: 1,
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
    use crate::edit::actions::TimeAction;
    use crate::edit::open::{OpenRequest, open_lyrics};
    use crate::ir::{Base, Ms, Reading, Segment, Word};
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

    fn spec(role: TrackRole) -> TrackSpec {
        TrackSpec {
            role,
            name: None,
            lang: None,
            scheme: None,
            default_part: None,
            order: None,
        }
    }

    const TEXT: &str = "[00:01.00]あ\n[00:03.00]い\n";

    fn add_line(
        s: &mut Session,
        track: Id,
        text: &str,
        pair: Option<Id>,
        start: Option<u32>,
    ) -> Id {
        let id = s.doc.next_id;
        s.doc.next_id = Id::new(id.get() + 2).unwrap();
        let mut l = Line::new(id);
        l.words = vec![Word::new(Id::new(id.get() + 1).unwrap(), text)];
        l.pair = pair;
        l.start = start.and_then(Ms::new);
        let t = s.doc.tracks.iter_mut().find(|t| t.id == track).unwrap();
        t.lines.push(l);
        s.rebuild_rows();
        id
    }

    #[test]
    fn add_settings_delete_and_undo() {
        let mut s = session(TEXT);
        let mut sp = spec(TrackRole::Translation);
        sp.name = Some("  中文  ".into());
        sp.lang = Some("zh-Hant".into());
        let (tr, _) = s.add_track(&sp).unwrap();
        let (sim, _) = s.add_track(&spec(TrackRole::Simultaneous)).unwrap();
        // 排序：同時歌詞放到第一條非主軌
        let mut sp2 = spec(TrackRole::Simultaneous);
        sp2.order = Some(0);
        let plan = s.track_plan(sim, &sp2).unwrap();
        assert!(!plan.needs_review);
        s.track_commit(plan.revision).unwrap();
        let roles: Vec<TrackRole> = s.document().tracks.iter().map(|t| t.role).collect();
        assert_eq!(
            roles,
            [
                TrackRole::Main,
                TrackRole::Simultaneous,
                TrackRole::Translation
            ]
        );
        assert_eq!(s.document().tracks[2].name.as_deref(), Some("中文"));
        // 主軌不能刪、不能改種類；語言標籤要合格
        let main = s.document().tracks[0].id;
        assert_eq!(s.delete_info(main).unwrap_err(), TrackRefusal::MainTrack);
        assert_eq!(
            s.track_plan(main, &spec(TrackRole::Translation))
                .unwrap_err(),
            TrackRefusal::MainTrack
        );
        let mut bad = spec(TrackRole::Translation);
        bad.lang = Some("中文".into());
        assert_eq!(s.add_track(&bad).unwrap_err(), TrackRefusal::BadLang);
        // 刪除：確認內容、選取在那條軌上時改成所屬的主歌詞行
        let m1 = s.document().tracks[0].lines[1].id;
        let l = add_line(&mut s, tr, "two", Some(m1), Some(3000));
        s.select(Selection::at(tr, l, Station::Head));
        let info = s.delete_info(tr).unwrap();
        assert_eq!((info.lines, info.timed_lines, info.times), (1, 1, 1));
        s.delete_track(tr).unwrap();
        assert_eq!(s.document().tracks.len(), 2);
        assert_eq!(s.selection().line, Some((main, m1)));
        // 復原：一步一步回來
        for n in [3, 3, 2, 1] {
            s.undo().unwrap();
            assert_eq!(s.document().tracks.len(), n);
        }
        assert!(s.undo().is_none());
        assert!(!s.dirty());
    }

    #[test]
    fn changing_to_translation_removes_readings_after_review() {
        let mut s = session(TEXT);
        let (sim, _) = s.add_track(&spec(TrackRole::Simultaneous)).unwrap();
        let l = add_line(&mut s, sim, "漢", None, Some(1000));
        {
            let t = s.doc.tracks.iter_mut().find(|t| t.id == sim).unwrap();
            let line = t.lines.iter_mut().find(|x| x.id == l).unwrap();
            line.words[0].readings.push(Reading {
                text: "かん".into(),
                base: None::<Base>,
                span: 1,
                segments: vec![Segment {
                    text: "かん".into(),
                    start: Ms::new(1000),
                }],
            });
        }
        let plan = s.track_plan(sim, &spec(TrackRole::Translation)).unwrap();
        assert!(plan.needs_review);
        assert_eq!(
            (plan.reading_lines, plan.readings, plan.reading_times),
            (1, 1, 1)
        );
        s.track_commit(plan.revision).unwrap();
        let t = s.document().tracks.iter().find(|t| t.id == sim).unwrap();
        assert_eq!(t.role, TrackRole::Translation);
        assert!(t.lines[0].words[0].readings.is_empty());
        // 羅馬字改成別的種類：拿掉拼寫系統
        let mut ro = spec(TrackRole::Romanization);
        ro.scheme = Some("hepburn".into());
        let (r, _) = s.add_track(&ro).unwrap();
        let plan = s.track_plan(r, &spec(TrackRole::Translation)).unwrap();
        assert!(plan.scheme_removed && plan.needs_review);
    }

    #[test]
    fn pair_to_moves_the_line_and_unpairs_the_previous_one() {
        let mut s = session(TEXT);
        let (tr, _) = s.add_track(&spec(TrackRole::Translation)).unwrap();
        let main = s.document().main_track().unwrap().clone();
        let (m0, m1) = (main.lines[0].id, main.lines[1].id);
        let a = add_line(&mut s, tr, "A", Some(m0), None);
        let b = add_line(&mut s, tr, "B", Some(m1), None);
        // 「B」改配對到第一行：原本配對第一行的「A」改成不配對
        s.select(Selection::at(tr, b, Station::Head));
        assert_eq!(s.pair_info(Some(m0)).unwrap(), Some(a));
        s.pair_to(Some(m0)).unwrap();
        let t = s.document().tracks.iter().find(|t| t.id == tr).unwrap();
        let pairs: Vec<(Id, Option<Id>)> = t.lines.iter().map(|l| (l.id, l.pair)).collect();
        assert!(pairs.contains(&(b, Some(m0))) && pairs.contains(&(a, None)));
        // 軌裡的順序和歌詞表一致：「A」沒配對也沒時間、又是這條軌的第一行 → 屬於「第一行之前」，排最前面
        assert_eq!((t.lines[0].id, t.lines[1].id), (a, b));
        s.undo().unwrap();
        let t = s.document().tracks.iter().find(|t| t.id == tr).unwrap();
        assert_eq!(
            t.lines.iter().map(|l| l.pair).collect::<Vec<_>>(),
            [Some(m0), Some(m1)]
        );
        // 主軌的行、不存在的目標
        s.select(Selection::at(main.id, m0, Station::Head));
        assert_eq!(s.pair_to(None).unwrap_err(), TrackRefusal::NotOneLine);
        s.select(Selection::at(tr, a, Station::Head));
        assert_eq!(
            s.pair_to(Some(Id::new(999).unwrap())).unwrap_err(),
            TrackRefusal::BadTarget
        );
    }

    #[test]
    fn hiding_a_track_moves_the_selection_and_keeps_the_lines() {
        let mut s = session(TEXT);
        let main = s.document().tracks[0].id;
        let m: Vec<Id> = s.document().tracks[0].lines.iter().map(|l| l.id).collect();
        let (tr, _) = s.add_track(&spec(TrackRole::Translation)).unwrap();
        let t = add_line(&mut s, tr, "two", Some(m[1]), None);
        let rows = s.row_count();
        s.select(Selection::at(tr, t, Station::Head));
        s.set_track_hidden(tr, true).unwrap();
        // 列少了一列、選取回到它所屬的主歌詞行；行還在文件裡
        assert_eq!(s.row_count(), rows - 1);
        assert_eq!(s.selection().line, Some((main, m[1])));
        assert_eq!(s.hidden_tracks(), [tr]);
        assert!(s.row_of(tr, t).is_none());
        assert_eq!(s.document().tracks[1].lines.len(), 1);
        // 不進復原歷史、不算未存變更
        let undo = s.history.undo_label().map(|l| l.kind);
        assert_eq!(undo, Some("track_add"));
        assert_eq!(
            s.set_track_hidden(tr, true).unwrap_err(),
            TrackRefusal::Unchanged
        );
        assert_eq!(
            s.set_track_hidden(main, true).unwrap_err(),
            TrackRefusal::MainTrack
        );
        s.set_track_hidden(tr, false).unwrap();
        assert_eq!(s.row_count(), rows);
        assert!(s.hidden_tracks().is_empty());
        // 驗證的位置：隱藏的軌上的行沒有列號，但有軌與行的 id
        s.set_track_hidden(tr, true).unwrap();
        let p = s.place(&crate::diag::Location {
            line: Some(t),
            ..crate::diag::Location::default()
        });
        assert_eq!((p.row, p.track_id, p.line_id), (None, Some(tr), Some(t)));
    }

    /// 復原、重做回到的那一步是在隱藏的軌上做的：文件照樣復原，選取換到它所屬的主歌詞行（看得到的那一行）。
    #[test]
    fn undo_does_not_select_a_line_on_a_hidden_track() {
        let mut s = session(TEXT);
        let main = s.document().tracks[0].id;
        let m: Vec<Id> = s.document().tracks[0].lines.iter().map(|l| l.id).collect();
        let (tr, _) = s.add_track(&spec(TrackRole::Translation)).unwrap();
        let t = add_line(&mut s, tr, "two", Some(m[1]), None);
        s.select(Selection::at(tr, t, Station::Head));
        s.apply_time(TimeAction::Set {
            station: Station::Head,
            eff: 1234,
        })
        .unwrap();
        let timed = |s: &Session| s.document().tracks[1].lines[0].start.is_some();
        assert!(timed(&s));
        s.set_track_hidden(tr, true).unwrap();
        let cs = s.undo().unwrap();
        assert!(!timed(&s));
        assert_eq!(s.selection().line, Some((main, m[1])));
        assert_eq!(cs.selection.line, Some((main, m[1])));
        assert!(s.row_of(main, m[1]).is_some());
        let cs = s.redo().unwrap();
        assert!(timed(&s));
        assert_eq!(cs.selection.line, Some((main, m[1])));
        // 顯示回來之後，復原照舊回到那一行
        s.set_track_hidden(tr, false).unwrap();
        s.undo().unwrap();
        assert_eq!(s.selection().line, Some((tr, t)));
    }
}
