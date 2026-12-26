//! 翻譯行的時間照主行。
//!
//! - 作用在一條翻譯或羅馬字軌（選取所在的軌，或呼叫端指定的軌）；選取在這條軌上、而且有範圍時只作用在範圍裡的行。
//! - 每一行照抄它配對的主歌詞行的行頭與行尾：行頭改成主行的行頭——行裡的單位自己有時間的話，跟著一起平移（間隔不變；
//!   平移後會小於 0 的那個時間不動）；行尾改成主行的行尾（主行沒有行尾時拿掉）。都是標籤座標（和重新對齊一樣）。
//! - 沒有配對的行、配對的主行沒有行頭的行不改，列在預覽裡寫原因；已經一樣的不列。
//! - 會改你的時間標籤：先試算給你看，套用是一個復原步驟。

use std::collections::BTreeSet;

use super::Session;
use crate::edit::history::{self, Step, StepLabel};
use crate::ir::{Document, Id, Line, LineKind, Ms, TrackRole};

/// 一行要怎麼改。時間是有效時間的毫秒（含全曲偏移，和歌詞表上的一樣）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Followed {
    pub line: Id,
    pub text: String,
    /// 原本的（行頭, 行尾）
    pub before: (Option<i64>, Option<i64>),
    /// 改成的（行頭, 行尾）；不改的行和 `before` 一樣
    pub after: (Option<i64>, Option<i64>),
    /// 不改的原因：`no_pair`（沒有配對）、`no_main_head`（配對的主行沒有行頭）
    pub skipped: Option<&'static str>,
}

/// 試算的結果。
#[derive(Clone, Debug)]
pub struct FollowPlan {
    pub revision: u64,
    pub track: Id,
    pub items: Vec<Followed>,
    doc: Document,
}

impl FollowPlan {
    /// 會改幾行（不含不改的）。
    #[must_use]
    pub fn changed(&self) -> usize {
        self.items.iter().filter(|x| x.skipped.is_none()).count()
    }
}

/// 做不了的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FollowRefusal {
    ReadOnly,
    NoSelection,
    /// 只作用在翻譯、羅馬字軌
    NotTranslation,
    /// 都已經照主行了
    Unchanged,
    Stale,
}

fn ms(v: Option<Ms>) -> Option<i64> {
    v.map(|m| i64::from(m.get()))
}

fn own_start(l: &Line) -> Option<i64> {
    ms(l.start.or_else(|| l.words.iter().find_map(|w| w.start)))
}

fn shifted(v: Option<Ms>, d: i64) -> Option<Ms> {
    let m = v?;
    Some(
        u32::try_from(i64::from(m.get()) + d)
            .ok()
            .and_then(Ms::new)
            .unwrap_or(m),
    )
}

impl Session {
    /// 試算「翻譯行的時間照主行」。`track`：None＝選取所在的軌。
    pub fn follow_main_plan(&mut self, track: Option<Id>) -> Result<FollowPlan, FollowRefusal> {
        self.follow_pending = None;
        if self.read_only().is_some() {
            return Err(FollowRefusal::ReadOnly);
        }
        let tid = match track {
            Some(t) => t,
            None => self.selection.line.ok_or(FollowRefusal::NoSelection)?.0,
        };
        let ti = self
            .doc
            .tracks
            .iter()
            .position(|t| t.id == tid)
            .ok_or(FollowRefusal::NoSelection)?;
        if !matches!(
            self.doc.tracks[ti].role,
            TrackRole::Translation | TrackRole::Romanization
        ) {
            return Err(FollowRefusal::NotTranslation);
        }
        let only: Option<BTreeSet<Id>> = if self.selection.line.map(|x| x.0) == Some(tid) {
            self.range().map(|r| {
                (r.start.0..=r.end.0)
                    .filter_map(|li| self.doc.tracks[ti].lines.get(li).map(|l| l.id))
                    .collect()
            })
        } else {
            None
        };
        let main = self
            .doc
            .main_track()
            .ok_or(FollowRefusal::NotTranslation)?
            .clone();
        let off = crate::time::offset_of(&self.doc);
        let shown = |v: Option<Ms>| ms(v).map(|x| x + off);
        let mut doc = self.doc.clone();
        let mut items = Vec::new();
        for l in &mut doc.tracks[ti].lines {
            if l.kind != LineKind::Lyric || only.as_ref().is_some_and(|o| !o.contains(&l.id)) {
                continue;
            }
            let text: String = l.words.iter().map(|w| w.text.as_str()).collect();
            let before = (shown(l.start), shown(l.end));
            let m = l.pair.and_then(|p| main.lines.iter().find(|x| x.id == p));
            let Some(m) = m else {
                items.push(Followed {
                    line: l.id,
                    text,
                    before,
                    after: before,
                    skipped: Some("no_pair"),
                });
                continue;
            };
            let Some(head) = m.start else {
                items.push(Followed {
                    line: l.id,
                    text,
                    before,
                    after: before,
                    skipped: Some("no_main_head"),
                });
                continue;
            };
            let old = l.clone();
            if let Some(from) = own_start(l) {
                let d = i64::from(head.get()) - from;
                for w in &mut l.words {
                    w.start = shifted(w.start, d);
                    w.end = shifted(w.end, d);
                }
            }
            l.start = Some(head);
            l.end = m.end;
            if *l == old {
                continue;
            }
            items.push(Followed {
                line: l.id,
                text,
                before,
                after: (shown(l.start), shown(l.end)),
                skipped: None,
            });
        }
        if items.iter().all(|x| x.skipped.is_some()) {
            return Err(FollowRefusal::Unchanged);
        }
        let plan = FollowPlan {
            revision: self.revision,
            track: tid,
            items,
            doc,
        };
        self.follow_pending = Some(plan.clone());
        Ok(plan)
    }

    /// 套用最近一次的試算；一個復原步驟。
    pub fn follow_main_commit(&mut self, revision: u64) -> Result<super::ChangeSet, FollowRefusal> {
        let plan = self.follow_pending.take().ok_or(FollowRefusal::Stale)?;
        if plan.revision != revision || self.revision != revision {
            return Err(FollowRefusal::Stale);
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
                kind: "follow_main",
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
    use crate::ir::Word;
    use crate::plugins::host::{Host, NoCalls};
    use crate::settings::Settings;

    /// 主歌詞兩行＋翻譯兩行（翻譯讀進來有自己的時間，例：比曲子還長的 04:40 那種）；回傳（session, 翻譯軌, 翻譯行）。
    fn session() -> (Session, Id, Vec<Id>) {
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let text = "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n[00:03.00]<00:03.00>う<00:03.50>え<00:04.00>\n";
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
        let mut s = Session::from_opened(opened, text.as_bytes().to_vec());
        let tid = s
            .add_track(&TrackSpec {
                role: TrackRole::Translation,
                name: None,
                lang: None,
                scheme: None,
                default_part: None,
                order: None,
            })
            .unwrap()
            .0;
        let mains: Vec<Id> = s
            .doc
            .main_track()
            .unwrap()
            .lines
            .iter()
            .map(|l| l.id)
            .collect();
        let mut ids = Vec::new();
        for (k, m) in mains.iter().enumerate() {
            let id = s.doc.next_id;
            s.doc.next_id = Id::new(id.get() + 2).unwrap();
            let mut l = Line::new(id);
            l.words = vec![Word::new(Id::new(id.get() + 1).unwrap(), format!("譯{k}"))];
            l.pair = Some(*m);
            l.start = Ms::new(280_900 + 3_000 * u32::try_from(k).unwrap());
            s.doc
                .tracks
                .iter_mut()
                .find(|t| t.id == tid)
                .unwrap()
                .lines
                .push(l);
            ids.push(id);
        }
        s.rebuild_rows();
        (s, tid, ids)
    }

    #[test]
    fn translation_lines_copy_the_main_line_head_and_end() {
        let (mut s, tid, _ids) = session();
        let plan = s.follow_main_plan(Some(tid)).unwrap();
        assert_eq!(plan.changed(), 2);
        assert_eq!(plan.items[0].before, (Some(280_900), None));
        assert_eq!(plan.items[0].after.0, Some(1_000));
        s.follow_main_commit(plan.revision).unwrap();
        let t = s.doc.tracks.iter().find(|t| t.id == tid).unwrap();
        let main = s.doc.main_track().unwrap();
        assert_eq!(t.lines[0].start, main.lines[0].start);
        assert_eq!(t.lines[1].start, main.lines[1].start);
        assert_eq!(t.lines[1].end, main.lines[1].end);
        // 再做一次：都照主行了
        assert_eq!(
            s.follow_main_plan(Some(tid)).unwrap_err(),
            FollowRefusal::Unchanged
        );
        // 一步復原
        s.undo().unwrap();
        let t = s.doc.tracks.iter().find(|t| t.id == tid).unwrap();
        assert_eq!(t.lines[0].start, Ms::new(280_900));
    }

    /// 有全曲偏移時，預覽寫的時間和歌詞表上看到的一樣（有效時間）；存進去的仍是主行的標籤值。
    #[test]
    fn times_are_shown_with_the_song_offset() {
        let (mut s, tid, _ids) = session();
        s.doc.meta.offset = Some(crate::ir::Offset {
            ms: crate::ir::OffsetMs::new(-500).unwrap(),
            origin: crate::ir::OffsetOrigin::Lrc,
            raw: None,
        });
        let plan = s.follow_main_plan(Some(tid)).unwrap();
        assert_eq!(plan.items[0].before, (Some(280_400), None));
        assert_eq!(plan.items[0].after.0, Some(500));
        s.follow_main_commit(plan.revision).unwrap();
        let t = s.doc.tracks.iter().find(|t| t.id == tid).unwrap();
        assert_eq!(t.lines[0].start, Ms::new(1_000));
    }

    #[test]
    fn unit_times_shift_with_the_head_and_unpaired_lines_are_listed() {
        let (mut s, tid, _ids) = session();
        {
            let t = s.doc.tracks.iter_mut().find(|t| t.id == tid).unwrap();
            // 第一行的單位有自己的時間：開始比行頭晚 200 ms
            t.lines[0].words[0].start = Ms::new(281_100);
            // 第二行沒有配對
            t.lines[1].pair = None;
        }
        s.rebuild_rows();
        let plan = s.follow_main_plan(Some(tid)).unwrap();
        assert_eq!(plan.changed(), 1);
        assert_eq!(plan.items[1].skipped, Some("no_pair"));
        s.follow_main_commit(plan.revision).unwrap();
        let t = s.doc.tracks.iter().find(|t| t.id == tid).unwrap();
        assert_eq!(t.lines[0].start, Ms::new(1_000));
        assert_eq!(t.lines[0].words[0].start, Ms::new(1_200), "間隔不變");
        assert_eq!(t.lines[1].start, Ms::new(283_900), "沒有配對的不動");
    }

    #[test]
    fn main_and_simultaneous_tracks_are_refused_and_a_range_limits_the_lines() {
        let (mut s, tid, ids) = session();
        let main = s.doc.main_track().unwrap().id;
        assert_eq!(
            s.follow_main_plan(Some(main)).unwrap_err(),
            FollowRefusal::NotTranslation
        );
        // 範圍只選第二行：只改第二行
        let l2 = ids[1];
        s.select(Selection::at(tid, l2, Station::Head));
        s.selection.anchor = Some((l2, Station::End));
        let plan = s.follow_main_plan(None).unwrap();
        assert_eq!(plan.items.len(), 1);
        assert_eq!(plan.items[0].line, l2);
    }
}
