//! 尋找、取代、移至（design/dialogs §4；studio-ui §2.2「編輯」、§1.9）。
//!
//! - **找的文字**：一行的文字（單位接起來），或讀音（每個單位的讀音、對不上單位的整行假名）。一處不跨行。
//! - **選項**：區分大小寫（關＝照 CaseFolding 折疊）、全半形視為相同（照 char-classes §8.1 換字後 NFC）。
//!   折疊以字位叢集為單位做，找到的位置對回原文的字（純量值索引）。
//! - **範圍**：主歌詞、同時歌詞、讀音（主歌詞與同時歌詞行的）、翻譯（含羅馬字軌）、全部。
//! - **順序**：照歌詞表的列序（同一行先文字、再讀音），到底從頭繞回（`wrapped`）。隱藏的軌也找（排在它顯示時的位置）；
//!   畫面跳過去之前先把那條軌勾回來（studio-ui §1.9）。
//! - **取代**：一處文字：畫面照找到的位置改那一行的文字，走原地改字；一處讀音：[`FindHit::reading_edit`] 走
//!   `SegAction::EditLines`（沒有丟時間就直接套用）。全部：[`Session::replace_all_texts`] 算出每一行的新文字、
//!   [`Session::replace_all_readings`] 列出讀音的每一處，一起走 `SegAction::EditLines`（同一套影響預覽與「保留這個時間」）。
//! - **移至**：行號（主歌詞是第幾行，其他軌是那條軌裡的第幾行，studio-ui §1.9）或時間（那個時間所在的行：開始不晚於它的
//!   最後一行）。

use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

use super::Session;
use crate::edit::groups::{self, Row, RowKind};
use crate::ir::{Id, Line, LineKind, TrackRole};
use crate::time::{TimeContext, TrackTimes};
use crate::unicode;

/// 尋找的範圍。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindScope {
    Main,
    Simultaneous,
    Reading,
    Translation,
    All,
}

/// 尋找的選項。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FindOptions {
    pub case_sensitive: bool,
    pub width_insensitive: bool,
    pub scope: FindScope,
}

/// 找到的一處。`start`、`end`：在那一行的文字（或那個單位的讀音、整行假名）裡的純量值索引。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindHit {
    pub track: Id,
    pub line: Id,
    /// 這一處開頭所在的單位（讀音：讀音所屬的單位；整行假名、沒有單位的行：None）
    pub word: Option<usize>,
    pub reading: bool,
    pub start: usize,
    pub end: usize,
    /// 這一處在全部裡的順序鍵（列, 文字 0／讀音 1＋讀音的序號, 開頭）
    pub key: (usize, usize, usize),
}

/// 讀音的一處取代：那一行的第幾份讀音（[`FindHit::key`] 的第二格）、從第幾個字到第幾個字（純量值）、換成什麼。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadingEdit {
    pub track: Id,
    pub line: Id,
    pub nth: usize,
    pub start: usize,
    pub end: usize,
    pub with: String,
}

impl FindHit {
    /// 讀音的這一處換成 `with`；不是讀音時 None。
    #[must_use]
    pub fn reading_edit(&self, with: &str) -> Option<ReadingEdit> {
        self.reading.then(|| ReadingEdit {
            track: self.track,
            line: self.line,
            nth: self.key.1,
            start: self.start,
            end: self.end,
            with: with.to_string(),
        })
    }
}

/// 折疊後的文字，以及每個位元組屬於原文的哪一段字（純量值索引的開頭與結尾）。
struct Folded {
    text: String,
    map: Vec<(usize, usize)>,
}

fn fold_str(s: &str, o: &FindOptions) -> String {
    let mut t: String = if o.width_insensitive {
        s.chars()
            .map(unicode::width_fold)
            .collect::<String>()
            .nfc()
            .collect()
    } else {
        s.to_owned()
    };
    if !o.case_sensitive {
        t = unicode::case_fold(&t);
    }
    t
}

fn fold(s: &str, o: &FindOptions) -> Folded {
    let mut text = String::with_capacity(s.len());
    let mut map = Vec::with_capacity(s.len());
    let mut at = 0;
    for g in s.graphemes(true) {
        let n = g.chars().count();
        let f = fold_str(g, o);
        for _ in 0..f.len() {
            map.push((at, at + n));
        }
        text.push_str(&f);
        at += n;
    }
    Folded { text, map }
}

/// `s` 裡 `q`（已折疊）出現的每一處（原文的純量值索引）；不重疊。
fn matches(s: &str, q: &str, o: &FindOptions) -> Vec<(usize, usize)> {
    if q.is_empty() {
        return Vec::new();
    }
    let f = fold(s, o);
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(k) = f.text[from..].find(q) {
        let b = from + k;
        let e = b + q.len();
        let start = f.map[b].0;
        let end = f.map[e - 1].1;
        // 同一段字裡的兩處（例：一個字折疊成兩個字母）只算一次
        if out
            .last()
            .is_none_or(|&(_, pe): &(usize, usize)| start >= pe)
        {
            out.push((start, end));
        }
        from = e;
    }
    out
}

/// 一段文字裡的每一處（純量值索引；不重疊）：原始碼模式的尋找用，折疊同 [`Session::find_all`]，範圍不看。
#[must_use]
pub fn find_in_text(text: &str, query: &str, o: &FindOptions) -> Vec<(usize, usize)> {
    matches(text, &fold_str(query, o), o)
}

fn text_of(l: &Line) -> String {
    l.words.iter().map(|w| w.text.as_str()).collect()
}

/// 純量值索引 `at` 在第幾個單位（落在最後時算最後一個）。
fn unit_at(l: &Line, at: usize) -> Option<usize> {
    let mut pos = 0;
    for (i, w) in l.words.iter().enumerate() {
        pos += w.text.chars().count();
        if at < pos {
            return Some(i);
        }
    }
    l.words.len().checked_sub(1)
}

impl Session {
    /// 尋找看的列：和歌詞表同一個順序，隱藏的軌也算。
    fn find_rows(&self) -> std::borrow::Cow<'_, [Row]> {
        if self.row_opts.hidden.is_empty() {
            return std::borrow::Cow::Borrowed(&self.rows);
        }
        let mut o = self.row_opts.clone();
        o.hidden.clear();
        std::borrow::Cow::Owned(groups::rows(&self.doc, &o))
    }

    /// 把這些軌裡隱藏的勾回來（取代要動到它們時）；回傳有沒有勾到。
    pub fn show_tracks(&mut self, tracks: impl IntoIterator<Item = Id>) -> bool {
        let before = self.row_opts.hidden.len();
        for t in tracks {
            self.row_opts.hidden.remove(&t);
        }
        let shown = self.row_opts.hidden.len() != before;
        if shown {
            self.rebuild_rows();
        }
        shown
    }

    /// 依列序的每一處（範圍照選項）。
    #[must_use]
    pub fn find_all(&self, query: &str, o: &FindOptions) -> Vec<FindHit> {
        let q = fold_str(query, o);
        let mut out = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for (ri, row) in self.find_rows().iter().enumerate() {
            if row.kind == RowKind::Reading || !seen.insert((row.track, row.line)) {
                continue;
            }
            let t = &self.doc.tracks[row.track];
            let l = &t.lines[row.line];
            if l.kind != LineKind::Lyric {
                continue;
            }
            let text_scope = match t.role {
                TrackRole::Main => matches!(o.scope, FindScope::Main | FindScope::All),
                TrackRole::Simultaneous => {
                    matches!(o.scope, FindScope::Simultaneous | FindScope::All)
                }
                TrackRole::Translation | TrackRole::Romanization => {
                    matches!(o.scope, FindScope::Translation | FindScope::All)
                }
            };
            if text_scope {
                for (s, e) in matches(&text_of(l), &q, o) {
                    out.push(FindHit {
                        track: t.id,
                        line: l.id,
                        word: unit_at(l, s),
                        reading: false,
                        start: s,
                        end: e,
                        key: (ri, 0, s),
                    });
                }
            }
            let reading_scope = matches!(t.role, TrackRole::Main | TrackRole::Simultaneous)
                && matches!(o.scope, FindScope::Reading | FindScope::All);
            if !reading_scope {
                continue;
            }
            let mut k = 1;
            for (wi, w) in l.words.iter().enumerate() {
                for r in &w.readings {
                    for (s, e) in matches(&r.text, &q, o) {
                        out.push(FindHit {
                            track: t.id,
                            line: l.id,
                            word: Some(wi),
                            reading: true,
                            start: s,
                            end: e,
                            key: (ri, k, s),
                        });
                    }
                    k += 1;
                }
            }
            if let Some(u) = &l.reading_unaligned {
                for (s, e) in matches(&u.text, &q, o) {
                    out.push(FindHit {
                        track: t.id,
                        line: l.id,
                        word: None,
                        reading: true,
                        start: s,
                        end: e,
                        key: (ri, k, s),
                    });
                }
            }
        }
        out
    }

    /// 找下一處（`forward`）或上一處。`after`：上一次找到的那一處的順序鍵（沒有時從目前的選取開始，選取所在的那個單位
    /// 也算）。回傳那一處與有沒有從頭（或從尾）繞回。
    #[must_use]
    pub fn find_next(
        &self,
        query: &str,
        o: &FindOptions,
        after: Option<(usize, usize, usize)>,
        forward: bool,
    ) -> Option<(FindHit, bool)> {
        let all = self.find_all(query, o);
        if all.is_empty() {
            return None;
        }
        let (from, inclusive) = match after {
            Some(k) => (k, false),
            None => (self.selection_key(), true),
        };
        let hit = if forward {
            all.iter().find(|h| {
                if inclusive {
                    h.key >= from
                } else {
                    h.key > from
                }
            })
        } else {
            all.iter().rev().find(|h| h.key < from)
        };
        match hit {
            Some(h) => Some((h.clone(), false)),
            None => {
                let h = if forward { all.first() } else { all.last() };
                h.map(|h| (h.clone(), true))
            }
        }
    }

    /// 目前選取在列序上的位置（列, 0, 單位開頭的純量值索引）。
    fn selection_key(&self) -> (usize, usize, usize) {
        let Some((t, l)) = self.selection.line else {
            return (0, 0, 0);
        };
        let Some((ti, li)) = self.locate(t, l) else {
            return (0, 0, 0);
        };
        let Some(ri) = self
            .find_rows()
            .iter()
            .position(|r| r.kind != RowKind::Reading && r.track == ti && r.line == li)
        else {
            return (0, 0, 0);
        };
        let line = &self.doc.tracks[ti].lines[li];
        let at = match self.selection.station {
            crate::edit::selection::Station::Unit(u) => line
                .words
                .iter()
                .take(u)
                .map(|w| w.text.chars().count())
                .sum(),
            _ => 0,
        };
        (ri, 0, at)
    }

    /// 全部取代裡讀音的每一處（範圍是「全部」「讀音」時才有）。
    #[must_use]
    pub fn replace_all_readings(
        &self,
        query: &str,
        replacement: &str,
        o: &FindOptions,
    ) -> Vec<ReadingEdit> {
        self.find_all(query, o)
            .iter()
            .filter_map(|h| h.reading_edit(replacement))
            .collect()
    }

    /// 全部取代：每一行的新文字與取代了幾處（只看文字；讀音見 [`Self::replace_all_readings`]）。
    #[must_use]
    pub fn replace_all_texts(
        &self,
        query: &str,
        replacement: &str,
        o: &FindOptions,
    ) -> Vec<(Id, Id, String, usize)> {
        let mut out: Vec<(Id, Id, String, usize)> = Vec::new();
        let hits: Vec<FindHit> = self
            .find_all(query, o)
            .into_iter()
            .filter(|h| !h.reading)
            .collect();
        let mut i = 0;
        while i < hits.len() {
            let (t, l) = (hits[i].track, hits[i].line);
            let mut j = i;
            while j < hits.len() && hits[j].track == t && hits[j].line == l {
                j += 1;
            }
            let Some((ti, li)) = self.locate(t, l) else {
                i = j;
                continue;
            };
            let chars: Vec<char> = text_of(&self.doc.tracks[ti].lines[li]).chars().collect();
            let mut s = String::new();
            let mut at = 0;
            for h in &hits[i..j] {
                s.extend(&chars[at..h.start]);
                s.push_str(replacement);
                at = h.end;
            }
            s.extend(&chars[at..]);
            out.push((t, l, s, j - i));
            i = j;
        }
        out
    }

    /// 移至行號：`track` 那條軌（None＝主歌詞）的第 `number` 行（從 1 起；照列首的行號＝軌裡第幾行）。
    #[must_use]
    pub fn goto_line(&self, track: Option<Id>, number: usize) -> Option<(Id, Id)> {
        let t = match track {
            Some(id) => self.doc.tracks.iter().find(|t| t.id == id)?,
            None => self.doc.main_track()?,
        };
        let l = t.lines.get(number.checked_sub(1)?)?;
        Some((t.id, l.id))
    }

    /// 移至時間：主歌詞裡那個時間（有效時間）所在的行：開始不晚於它的最後一行；比第一行還早時是第一行有開始的行。
    #[must_use]
    pub fn goto_time(&self, eff_ms: i64) -> Option<(Id, Id)> {
        let t = self.doc.main_track()?;
        let tt = TrackTimes::new(&self.doc, t, TimeContext::without_audio(&self.doc));
        let mut best: Option<usize> = None;
        let mut first: Option<usize> = None;
        for (li, l) in t.lines.iter().enumerate() {
            if l.kind != LineKind::Lyric {
                continue;
            }
            if let Some(s) = tt.line_start(li) {
                first.get_or_insert(li);
                if s <= eff_ms {
                    best = Some(li);
                }
            }
        }
        best.or(first).map(|li| (t.id, t.lines[li].id))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::edit::open::{OpenRequest, open_lyrics};
    use crate::edit::selection::{Selection, Station};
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

    const ALL: FindOptions = FindOptions {
        case_sensitive: false,
        width_insensitive: true,
        scope: FindScope::All,
    };

    #[test]
    fn folding_maps_back_to_the_original_characters() {
        // 半形片假名＋半形濁點、全形英文字母、大小寫
        let s = session("[00:01.00]<00:01.00>ｶﾞｷﾞ<00:02.00>ＡＢｃ<00:03.00>\n[00:04.00]abc\n");
        let hits = s.find_all("ギ", &ALL);
        assert_eq!(hits.len(), 1);
        assert_eq!((hits[0].start, hits[0].end, hits[0].word), (2, 4, Some(0)));
        let hits = s.find_all("abc", &ALL);
        assert_eq!(hits.len(), 2);
        assert_eq!((hits[0].start, hits[0].end, hits[0].word), (4, 7, Some(1)));
        // 區分大小寫、全半形不同
        let strict = FindOptions {
            case_sensitive: true,
            width_insensitive: false,
            scope: FindScope::All,
        };
        assert_eq!(s.find_all("abc", &strict).len(), 1);
        assert_eq!(s.find_all("ギ", &strict).len(), 0);
    }

    /// 隱藏的軌也找得到（順序和顯示時一樣）；`show_tracks` 勾回來。
    #[test]
    fn hidden_tracks_are_searched_too() {
        use crate::edit::session::TrackSpec;
        let mut s = session("[00:01.00]あ\n[00:03.00]い\n");
        let main: Vec<Id> = s
            .document()
            .main_track()
            .unwrap()
            .lines
            .iter()
            .map(|l| l.id)
            .collect();
        let (tr, _) = s
            .add_track(&TrackSpec {
                role: TrackRole::Translation,
                name: None,
                lang: None,
                scheme: None,
                default_part: None,
                order: None,
            })
            .unwrap();
        s.add_pair_line(tr, main[0], "hello", &crate::segment::Rules::default())
            .unwrap();
        let shown = s.find_all("hello", &ALL);
        s.set_track_hidden(tr, true).unwrap();
        assert_eq!(s.find_all("hello", &ALL), shown);
        // 從選取往後找：順序照顯示時的列
        s.select(Selection::at(
            s.document().tracks[0].id,
            main[0],
            Station::Head,
        ));
        let (hit, wrapped) = s.find_next("hello", &ALL, None, true).unwrap();
        assert_eq!((hit.track, wrapped), (tr, false));
        assert!(s.show_tracks([tr]) && s.hidden_tracks().is_empty());
        assert!(!s.show_tracks([tr]));
    }

    #[test]
    fn plain_text_is_searched_with_the_same_folding() {
        // 原始碼模式：同一套大小寫、全半形；跨行的不算（要找的字裡沒有換行）
        assert_eq!(find_in_text("ＡＢ\nab x", "ab", &ALL), [(0, 2), (3, 5)]);
        assert_eq!(find_in_text("aaa", "aa", &ALL), [(0, 2)]);
        assert!(find_in_text("abc", "", &ALL).is_empty());
    }

    #[test]
    fn next_and_previous_wrap_in_row_order() {
        let mut s = session("[00:01.00]あいあ\n[00:02.00]いあ\n");
        let t = s.document().main_track().unwrap();
        let (tid, l0) = (t.id, t.lines[0].id);
        s.select(Selection::at(tid, l0, Station::Head));
        let (h, w) = s.find_next("あ", &ALL, None, true).unwrap();
        assert_eq!((h.start, w), (0, false));
        let (h2, _) = s.find_next("あ", &ALL, Some(h.key), true).unwrap();
        assert_eq!(h2.start, 2);
        let (h3, _) = s.find_next("あ", &ALL, Some(h2.key), true).unwrap();
        assert_eq!(
            (h3.line, h3.start),
            (s.document().main_track().unwrap().lines[1].id, 1)
        );
        let (h4, wrapped) = s.find_next("あ", &ALL, Some(h3.key), true).unwrap();
        assert!(wrapped && h4.key == h.key);
        let (back, wrapped) = s.find_next("あ", &ALL, Some(h.key), false).unwrap();
        assert!(wrapped && back.key == h3.key);
        assert!(s.find_next("ん", &ALL, None, true).is_none());
    }

    /// 取代讀音：一處、全部；其他段的時間照舊，整段被換掉的時間列出，換成空的整份拿掉。
    #[test]
    fn readings_can_be_replaced() {
        use crate::edit::session::SegAction;
        let rules = crate::segment::Rules::default();
        let text = "[00:01.00]<00:01.00>風<00:02.00>が<00:03.00>\n[00:04.00]<00:04.00>風<00:05.00>\n\
                    @Ruby1=風,か[00:00:50]ぜ\n";
        let mut s = session(text);
        let reading = FindOptions {
            scope: FindScope::Reading,
            ..ALL
        };
        let hits = s.find_all("ぜ", &reading);
        assert_eq!(hits.len(), 2, "{:?}", s.document().main_track());
        // 一處：後一段換掉，那一段的時間照舊；沒有丟東西，不用預覽
        let one = |s: &mut Session, h: &FindHit, with: &str| {
            s.seg_plan(
                SegAction::EditLines {
                    edits: Vec::new(),
                    readings: h.reading_edit(with).into_iter().collect(),
                    drop: Vec::new(),
                },
                &rules,
            )
        };
        let plan = one(&mut s, &hits[0], "ざ").unwrap();
        assert_eq!((plan.kind, plan.needs_review), ("replace_reading", false));
        s.seg_commit(plan.revision).unwrap();
        let r = &s.document().main_track().unwrap().lines[0].words[0].readings[0];
        assert_eq!(r.text, "かざ");
        assert_eq!(r.segments.len(), 2);
        assert!(r.segments[1].start.is_some());
        // 換成空的：那一段不見、它的時間列出（要先給你看）
        let hits = s.find_all("ぜ", &reading);
        let plan = one(&mut s, &hits[0], "").unwrap();
        assert!(plan.needs_review);
        let c = &plan.changes[0].readings_changed[0];
        assert_eq!((c.before.as_str(), c.after.as_str()), ("かぜ", "か"));
        assert_eq!(c.times.len(), 1);
        // 全部（文字與讀音一起、一個復原步驟）
        let before = s.document().clone();
        let edits: Vec<_> = s
            .replace_all_texts("風", "空", &ALL)
            .into_iter()
            .map(|e| (e.0, e.1, e.2))
            .collect();
        let readings = s.replace_all_readings("か", "そ", &reading);
        assert_eq!((edits.len(), readings.len()), (2, 2));
        let plan = s
            .seg_plan(
                SegAction::EditLines {
                    edits,
                    readings,
                    drop: Vec::new(),
                },
                &rules,
            )
            .unwrap();
        assert_eq!((plan.kind, plan.needs_review), ("replace_all", true));
        s.seg_commit(plan.revision).unwrap();
        s.undo().unwrap();
        assert_eq!(s.document().tracks, before.tracks);
        // 整份換成空的：讀音拿掉
        let hits = s.find_all("かざ", &reading);
        let plan = one(&mut s, &hits[0], "").unwrap();
        s.seg_commit(plan.revision).unwrap();
        assert!(
            s.document().main_track().unwrap().lines[0].words[0]
                .readings
                .is_empty()
        );
    }

    #[test]
    fn scope_and_replace_all() {
        let mut s = session("[00:01.00]<00:01.00>あい<00:02.00>あ<00:03.00>\n[00:04.00]いい\n");
        let main_only = FindOptions {
            scope: FindScope::Main,
            ..ALL
        };
        let edits = s.replace_all_texts("い", "イ", &main_only);
        assert_eq!(edits.len(), 2);
        assert_eq!((edits[0].2.as_str(), edits[0].3), ("あイあ", 1));
        assert_eq!((edits[1].2.as_str(), edits[1].3), ("イイ", 2));
        // 翻譯的範圍：主歌詞不找
        let tr = FindOptions {
            scope: FindScope::Translation,
            ..ALL
        };
        assert!(s.find_all("い", &tr).is_empty());
        // 走 EditLines：一個復原步驟
        let plan = s
            .seg_plan(
                super::super::SegAction::EditLines {
                    edits: edits.iter().map(|e| (e.0, e.1, e.2.clone())).collect(),
                    readings: Vec::new(),
                    drop: Vec::new(),
                },
                &crate::segment::Rules::default(),
            )
            .unwrap();
        assert_eq!(plan.changes.len(), 2);
        s.seg_commit(plan.revision).unwrap();
        let texts: Vec<String> = s
            .document()
            .main_track()
            .unwrap()
            .lines
            .iter()
            .map(text_of)
            .collect();
        assert_eq!(texts, ["あイあ", "イイ"]);
        s.undo().unwrap();
        assert!(!s.dirty());
    }

    #[test]
    fn goto_line_and_time() {
        let s = session("[00:01.00]あ\n[00:03.00]い\n[00:05.00]う\n");
        let t = s.document().main_track().unwrap();
        assert_eq!(s.goto_line(None, 2), Some((t.id, t.lines[1].id)));
        assert_eq!(s.goto_line(None, 9), None);
        assert_eq!(s.goto_time(4000), Some((t.id, t.lines[1].id)));
        assert_eq!(s.goto_time(0), Some((t.id, t.lines[0].id)));
        assert_eq!(s.goto_time(99_000), Some((t.id, t.lines[2].id)));
    }
}
