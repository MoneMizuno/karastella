//! 這一首的間奏設定：另外設的門檻與空白行的「是／不是間奏」。
//!
//! - 存在專案檔的 `work.interlude`（行 id）與這首記住的設定（`records/lyrics.json`，空白行的時間），**不寫進歌詞檔**。
//! - 不是編輯步驟：不進復原歷史，但算未存變更（和綁定音檔一樣，存檔後清掉）。PV-110。
//! - 標的是主軌上有時間、沒有字的行（空白行）；選取範圍裡其他的行略過。
//! - 紀錄用空白行的時間對回（開檔時第一個時間相同、還沒對到的空白行）；對不回的略過，不提示。

use super::Session;
use crate::display::{SongInterlude, is_blank};
use crate::ir::{Id, Line, TrackRole};

/// 空白行在紀錄裡的時間：行頭，沒有時第一個單位的開始。
fn blank_at(l: &Line) -> Option<i64> {
    l.start
        .or_else(|| l.words.iter().find_map(|w| w.start))
        .map(|m| i64::from(m.get()))
}

impl Session {
    /// 這一首的間奏設定（門檻與標記）。
    #[must_use]
    pub fn song_interlude(&self) -> &SongInterlude {
        &self.interlude
    }

    fn main_index(&self) -> Option<usize> {
        self.doc
            .tracks
            .iter()
            .position(|t| t.role == TrackRole::Main)
    }

    /// 這一首另外設的門檻（範圍外的當作沒有設）。回傳有沒有改。
    pub fn set_interlude_gap(&mut self, ms: Option<i64>) -> bool {
        let ms = ms.and_then(SongInterlude::valid_gap);
        if self.interlude.gap_ms == ms {
            return false;
        }
        self.interlude.gap_ms = ms;
        self.interlude_changed = true;
        true
    }

    /// 選取裡可以標的空白行（主軌上有時間、沒有字的行）。
    #[must_use]
    pub fn interlude_targets(&self) -> Vec<Id> {
        let Some(mi) = self.main_index() else {
            return Vec::new();
        };
        let Some((tid, lid)) = self.selection.line else {
            return Vec::new();
        };
        let Some((ti, li)) = self.locate(tid, lid) else {
            return Vec::new();
        };
        if ti != mi {
            return Vec::new();
        }
        let rows: Vec<usize> = match self.range() {
            Some(r) => (r.start.0..=r.end.0).collect(),
            None => vec![li],
        };
        let lines = &self.doc.tracks[mi].lines;
        rows.into_iter()
            .filter_map(|k| lines.get(k))
            .filter(|l| is_blank(l) && blank_at(l).is_some())
            .map(|l| l.id)
            .collect()
    }

    /// 選取裡的空白行目前的標記：沒有可以標的行時 None；否則（第一行的值（None＝自動判斷）, 各行不一樣）。
    #[must_use]
    pub fn interlude_state(&self) -> Option<(Option<bool>, bool)> {
        let ids = self.interlude_targets();
        let first = *ids.first()?;
        let v = self.interlude.marks.get(&first).copied();
        let mixed = ids
            .iter()
            .any(|i| self.interlude.marks.get(i).copied() != v);
        Some((v, mixed))
    }

    /// 選取裡的空白行標成「是」（true）、「不是」（false）或自動判斷（None）。回傳標了幾行。
    pub fn set_interlude_mark(&mut self, v: Option<bool>) -> usize {
        let ids = self.interlude_targets();
        let mut changed = false;
        for id in &ids {
            let before = match v {
                Some(b) => self.interlude.marks.insert(*id, b),
                None => self.interlude.marks.remove(id),
            };
            changed |= before != v;
        }
        if changed {
            self.interlude_changed = true;
        }
        ids.len()
    }

    /// 還在、還是空白行的標記（行 id → 值；照行序）。
    fn live_marks(&self) -> Vec<(&Line, bool)> {
        let Some(mi) = self.main_index() else {
            return Vec::new();
        };
        self.doc.tracks[mi]
            .lines
            .iter()
            .filter(|l| is_blank(l))
            .filter_map(|l| self.interlude.marks.get(&l.id).map(|&b| (l, b)))
            .collect()
    }

    /// 存進專案檔的（已經不在或不再是空白行的標記拿掉）。
    #[must_use]
    pub fn interlude_for_project(&self) -> SongInterlude {
        SongInterlude {
            gap_ms: self.interlude.gap_ms,
            marks: self
                .live_marks()
                .into_iter()
                .map(|(l, b)| (l.id, b))
                .collect(),
        }
    }

    /// 寫進這首記住的設定的：（門檻, [(空白行的時間, 是不是間奏)]），照目前的時間。
    #[must_use]
    pub fn interlude_for_record(&self) -> (Option<i64>, Vec<(i64, bool)>) {
        let marks = self
            .live_marks()
            .into_iter()
            .filter_map(|(l, b)| blank_at(l).map(|t| (t, b)))
            .collect();
        (self.interlude.gap_ms, marks)
    }

    /// 開檔時照紀錄（時間 → 空白行）。不算未存變更。
    pub(super) fn apply_interlude_record(&mut self, gap: Option<i64>, marks: &[(i64, bool)]) {
        self.interlude.gap_ms = gap.and_then(SongInterlude::valid_gap);
        self.interlude.marks.clear();
        let Some(mi) = self.main_index() else {
            return;
        };
        let blanks: Vec<(Id, i64)> = self.doc.tracks[mi]
            .lines
            .iter()
            .filter(|l| is_blank(l))
            .filter_map(|l| blank_at(l).map(|t| (l.id, t)))
            .collect();
        for &(at, b) in marks {
            if let Some(&(id, _)) = blanks
                .iter()
                .find(|(id, t)| *t == at && !self.interlude.marks.contains_key(id))
            {
                self.interlude.marks.insert(id, b);
            }
        }
    }

    /// 開專案時照 `work.interlude`（行 id）。不算未存變更。
    pub(super) fn apply_project_interlude(&mut self, it: &SongInterlude) {
        self.interlude = SongInterlude {
            gap_ms: it.gap_ms.and_then(SongInterlude::valid_gap),
            marks: it.marks.clone(),
        };
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use crate::edit::open::{OpenRequest, open_lyrics, open_project};
    use crate::edit::selection::Selection;
    use crate::edit::session::Session;
    use crate::plugins::host::{Host, NoCalls};
    use crate::settings::Settings;

    // 合成的四行（第 2、4 行是空白行），不是歌詞
    const BYTES: &[u8] = b"[00:01.00]<00:01.00>a<00:02.00>\n[00:02.00]\n[00:04.00]<00:04.00>b<00:05.00>\n[00:06.00]\n";

    fn session() -> Session {
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let o = open_lyrics(
            &host,
            &Settings::default(),
            &OpenRequest {
                bytes: BYTES.to_vec(),
                ext: "lrc".into(),
                ..OpenRequest::default()
            },
        )
        .unwrap();
        Session::from_opened(o, BYTES.to_vec())
    }

    fn reopen(bytes: &[u8]) -> Session {
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        Session::from_project(open_project(&host, &Settings::default(), bytes).unwrap())
    }

    fn select_row(s: &mut Session, k: usize) {
        let t = s.doc.tracks[0].id;
        let l = s.doc.tracks[0].lines[k].id;
        s.select(Selection {
            line: Some((t, l)),
            ..Selection::default()
        });
    }

    #[test]
    fn only_blank_lines_on_the_main_track_can_be_marked() {
        let mut s = session();
        select_row(&mut s, 0);
        assert!(s.interlude_targets().is_empty());
        assert_eq!(s.set_interlude_mark(Some(true)), 0);
        assert!(!s.dirty());
        select_row(&mut s, 1);
        assert_eq!(s.set_interlude_mark(Some(true)), 1);
        assert!(s.dirty());
        assert_eq!(s.interlude_state(), Some((Some(true), false)));
        assert_eq!(s.interlude_for_record(), (None, vec![(2000, true)]));
        s.set_interlude_mark(None);
        assert_eq!(s.interlude_state(), Some((None, false)));
    }

    #[test]
    fn marks_survive_the_project_and_come_back_from_the_record_by_time() {
        let mut s = session();
        select_row(&mut s, 3);
        s.set_interlude_mark(Some(false));
        assert!(s.set_interlude_gap(Some(8000)));
        assert!(!s.set_interlude_gap(Some(8000)));
        let bytes = s.project_bytes().unwrap();
        let back = reopen(&bytes);
        assert_eq!(back.song_interlude(), &s.interlude_for_project());
        assert!(!back.dirty());
        let (gap, marks) = s.interlude_for_record();
        let mut fresh = session();
        fresh.apply_interlude_record(gap, &marks);
        assert_eq!(
            fresh.interlude_for_record(),
            (Some(8000), vec![(6000, false)])
        );
        // 範圍外的門檻當作沒有設；對不回的時間略過
        fresh.apply_interlude_record(Some(10), &[(1234, true)]);
        assert_eq!(fresh.interlude_for_record(), (None, vec![]));
    }
}
