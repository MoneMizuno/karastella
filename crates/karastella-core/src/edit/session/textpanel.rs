//! 文字面板（design/tap-flow §6.2；studio-ui §1.9「只有主軌」、§2.2「套用文字面板的變更…」）。
//!
//! - **面板的文字**：主軌的歌詞行，一行一行（原樣行不放進面板，套用時照原本的位置留著）。
//! - **逐行配對、保留順序**：以最長共同子序列找出沒變的行（內容相同的行照出現順序一對一配，副歌這類重複的行不會配到
//!   另一次出現的位置）。兩個沒變的行之間夾著的改動照順序一對一配成「修改」——兩行至少一半的字相同才算（共同子序列的字數
//!   × 2 ≥ 較長那一行的字數），否則當刪除＋新增；多出來的算新增或刪除。
//! - **搬動過的行**當刪除＋新增；預覽裡把刪除的行手動配到某一行新增的行（`pairs`），就照修改處理，時間跟過去。
//! - 修改的行走原地改字（tap-flow §6.1，含「保留這個時間」）；新增的行沒有時間，照切分規則切；刪除的行連同時間刪掉，
//!   配對行照刪除行的規則（翻譯、羅馬字一起刪；同時歌詞有自己的時間就解除配對、留著；ir-reference §8）。
//! - **一律先列出影響**，套用一步就能復原。原樣行留在它前面那一行（沒變或修改的）後面；前面那一行刪掉了就往前找。

use std::collections::BTreeMap;

use super::Session;
use crate::edit::groups;
use crate::edit::history::{self, Step, StepLabel};
use crate::edit::seg::{self, Loss};
use crate::edit::selection::{Selection, Station};
use crate::edit::text::{self, KeepChoice};
use crate::ir::{Document, Id, Line, LineKind, Ms, TrackRole, Word};
use crate::segment::Rules;

/// 預覽的一處。`old`、`new`：在面板舊文字、新文字裡是第幾行（從 0 起）。
#[derive(Clone, Debug, PartialEq)]
pub struct TextItem {
    /// inserted、deleted、modified、unpaired（同時歌詞配對行解除配對、留著）、pair_deleted（跟著刪的配對行）
    pub what: &'static str,
    pub track: Id,
    pub line: Id,
    pub old: Option<usize>,
    pub new: Option<usize>,
    pub before: String,
    pub after: String,
    pub losses: Vec<Loss>,
    pub choices: Vec<KeepChoice>,
    /// 親文字被改到、丟掉的讀音
    pub readings_lost: Vec<crate::edit::text::ReadingLoss>,
}

/// 試算的結果。
#[derive(Clone, Debug)]
pub struct TextPlan {
    pub revision: u64,
    pub items: Vec<TextItem>,
    pub inserted: usize,
    pub deleted: usize,
    pub modified: usize,
    doc: Document,
    selection_after: Selection,
}

impl TextPlan {
    pub fn losses(&self) -> usize {
        self.items.iter().map(|i| i.losses.len()).sum()
    }
}

/// 不做的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextRefusal {
    ReadOnly,
    /// 和目前的文字一樣
    Unchanged,
    /// 手動配對指到的不是刪除的行與新增的行
    BadPair,
    Stale,
}

fn text_of(l: &Line) -> String {
    l.words.iter().map(|w| w.text.as_str()).collect()
}

fn has_own_time(l: &Line) -> bool {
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
}

fn all_times(l: &Line) -> Vec<Loss> {
    let text = text_of(l);
    let mut out = Vec::new();
    let mut push = |end, v: Option<Ms>| {
        if let Some(value) = v {
            out.push(Loss {
                word: l.id,
                text: text.clone(),
                end,
                value,
            });
        }
    };
    push(false, l.start);
    push(true, l.end);
    push(true, l.reading_end);
    for w in &l.words {
        push(false, w.start);
        push(true, w.end);
        for r in &w.readings {
            for s in &r.segments {
                push(false, s.start);
            }
        }
    }
    out
}

/// 兩串的最長共同子序列：配對的 (i, j)，照順序。
fn lcs_pairs<T: PartialEq>(a: &[T], b: &[T]) -> Vec<(usize, usize)> {
    let (n, m) = (a.len(), b.len());
    let mut dp = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < n && j < m {
        if a[i] == b[j] {
            out.push((i, j));
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// 兩行至少一半的字相同（字＝純量值；共同子序列的字數 × 2 ≥ 較長那一行的字數；PV-33）。
fn similar(a: &str, b: &str) -> bool {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let longer = a.len().max(b.len());
    longer == 0 || lcs_pairs(&a, &b).len() * 2 >= longer
}

/// 舊的第 i 行 → 新的第 j 行（沒變或修改）；其餘舊的是刪除、新的是新增。
fn match_lines(old: &[String], new: &[String], pairs: &[(usize, usize)]) -> BTreeMap<usize, usize> {
    let mut map = BTreeMap::new();
    let anchors = lcs_pairs(old, new);
    let mut prev = (0, 0);
    for &(ai, aj) in anchors
        .iter()
        .chain(std::iter::once(&(old.len(), new.len())))
    {
        let (os, ns) = (prev.0..ai, prev.1..aj);
        for (i, j) in os.zip(ns) {
            if similar(&old[i], &new[j]) {
                map.insert(i, j);
            }
        }
        if ai < old.len() {
            map.insert(ai, aj);
        }
        prev = (ai + 1, aj + 1);
    }
    // 手動配對：刪除的行配到新增的行
    for &(i, j) in pairs {
        map.insert(i, j);
    }
    map
}

/// 新的一行：沒有時間，照切分規則切。
pub(super) fn fresh_line(text: &str, rules: &Rules, alloc: &mut dyn FnMut() -> Id) -> Line {
    let mut l = Line::new(alloc());
    if !text.is_empty() {
        l.words = vec![Word::new(alloc(), text)];
        if let Ok(r) = seg::resegment(&l, rules, alloc) {
            l = r.line;
            l.seg_manual = false;
        }
    }
    l
}

/// 一句歌詞裡的換行（字幕的一個 cue 有好幾行）在面板裡的樣子：面板一行就是一句。
const BREAK: &str = "⏎";

impl Session {
    /// 面板的文字：主軌的歌詞行，一行一行；一句裡的換行寫成 `⏎`，套用時換回來（[`Session::text_plan`]）。
    #[must_use]
    pub fn panel_text(&self) -> String {
        self.doc
            .main_track()
            .map(|t| {
                t.lines
                    .iter()
                    .filter(|l| l.kind == LineKind::Lyric)
                    .map(|l| text_of(l).replace('\n', BREAK))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default()
    }

    /// 試算套用面板的文字。`pairs`：手動配成一對的（舊的第 i 行, 新的第 j 行），只能是刪除的行配新增的行；
    /// `drop`：取消「保留這個時間」的單位 id。
    #[allow(clippy::too_many_lines)]
    pub fn text_plan(
        &mut self,
        new_text: &str,
        pairs: &[(usize, usize)],
        drop: &[Id],
        rules: &Rules,
    ) -> Result<TextPlan, TextRefusal> {
        self.text_pending = None;
        if self.read_only().is_some() {
            return Err(TextRefusal::ReadOnly);
        }
        let mut doc = self.doc.clone();
        let mut next = doc.next_id.get();
        let mut alloc = || {
            let id = Id::new(next).unwrap_or_else(|| unreachable!());
            next = next.saturating_add(1);
            id
        };
        let Some(ti) = doc.tracks.iter().position(|t| t.role == TrackRole::Main) else {
            return Err(TextRefusal::Unchanged);
        };
        let tid = doc.tracks[ti].id;
        let lines = doc.tracks[ti].lines.clone();
        let lyric: Vec<usize> = (0..lines.len())
            .filter(|&k| lines[k].kind == LineKind::Lyric)
            .collect();
        let old: Vec<String> = lyric.iter().map(|&k| text_of(&lines[k])).collect();
        let body = new_text.replace("\r\n", "\n").replace('\r', "\n");
        // 一行一行照原樣切（最後換行後面的空行也是一行，和面板顯示的一樣）；整個是空的＝沒有行，
        // 除非原本就只有一行空行
        let mut new: Vec<String> = body.split('\n').map(str::to_owned).collect();
        if body.is_empty() && old != [String::new()] {
            new.clear();
        }
        // 面板裡的 `⏎` 換回一句裡的換行；沒有這種句子的歌裡它就是歌詞的字，不動
        if old.iter().any(|t| t.contains('\n')) {
            for t in &mut new {
                *t = t.replace(BREAK, "\n");
            }
        }
        if old == new {
            return Err(TextRefusal::Unchanged);
        }
        let auto = match_lines(&old, &new, &[]);
        for &(i, j) in pairs {
            let deleted = i < old.len() && !auto.contains_key(&i);
            let inserted = j < new.len() && !auto.values().any(|&v| v == j);
            if !deleted || !inserted {
                return Err(TextRefusal::BadPair);
            }
        }
        let map = match_lines(&old, &new, pairs);
        let by_new: BTreeMap<usize, usize> = map.iter().map(|(&i, &j)| (j, i)).collect();
        // 原樣行跟著它前面那一行歌詞行（沒有的話在最前面）
        let mut raw_after: BTreeMap<Option<usize>, Vec<Line>> = BTreeMap::new();
        let mut last: Option<usize> = None;
        for (k, l) in lines.iter().enumerate() {
            if l.kind == LineKind::Lyric {
                last = lyric.iter().position(|&x| x == k);
            } else {
                raw_after.entry(last).or_default().push(l.clone());
            }
        }
        // 前面那一行刪掉了：往前找留著的那一行
        let keys: Vec<Option<usize>> = raw_after.keys().copied().collect();
        for key in keys {
            let Some(i) = key else { continue };
            if map.contains_key(&i) {
                continue;
            }
            let to = (0..i).rev().find(|k| map.contains_key(k));
            let moved = raw_after.remove(&key).unwrap_or_default();
            raw_after.entry(to).or_default().extend(moved);
        }
        let mut items = Vec::new();
        let (mut ins, mut del, mut modi) = (0, 0, 0);
        let mut out: Vec<Line> = raw_after.remove(&None).unwrap_or_default();
        for (j, text) in new.iter().enumerate() {
            match by_new.get(&j) {
                Some(&i) => {
                    let l = &lines[lyric[i]];
                    if old[i] == *text {
                        out.push(l.clone());
                    } else {
                        let e = text::edit_text(l, text, rules, true, drop, &mut alloc)
                            .map_err(|_| TextRefusal::Stale)?;
                        modi += 1;
                        items.push(TextItem {
                            what: "modified",
                            track: tid,
                            line: l.id,
                            old: Some(i),
                            new: Some(j),
                            before: old[i].clone(),
                            after: text.clone(),
                            losses: e.losses,
                            choices: e.choices,
                            readings_lost: e.readings_lost,
                        });
                        out.push(e.line);
                    }
                    out.extend(raw_after.remove(&Some(i)).unwrap_or_default());
                }
                None => {
                    let l = fresh_line(text, rules, &mut alloc);
                    ins += 1;
                    items.push(TextItem {
                        what: "inserted",
                        track: tid,
                        line: l.id,
                        old: None,
                        new: Some(j),
                        before: String::new(),
                        after: text.clone(),
                        losses: Vec::new(),
                        choices: Vec::new(),
                        readings_lost: Vec::new(),
                    });
                    out.push(l);
                }
            }
        }
        // 刪除的行（它們後面的原樣行上面已經往前接）
        let mut gone: Vec<Id> = Vec::new();
        for (i, &k) in lyric.iter().enumerate() {
            if map.contains_key(&i) {
                continue;
            }
            let l = &lines[k];
            del += 1;
            gone.push(l.id);
            items.push(TextItem {
                what: "deleted",
                track: tid,
                line: l.id,
                old: Some(i),
                new: None,
                before: old[i].clone(),
                after: String::new(),
                losses: all_times(l),
                choices: Vec::new(),
                readings_lost: Vec::new(),
            });
        }
        for rest in raw_after.into_values() {
            out.extend(rest);
        }
        doc.tracks[ti].lines = out;
        // 刪除的主歌詞行的配對行（ir-reference §8）
        for t in doc.tracks.iter_mut().filter(|t| t.role != TrackRole::Main) {
            let mut keep = Vec::with_capacity(t.lines.len());
            for mut l in std::mem::take(&mut t.lines) {
                if !l.pair.is_some_and(|p| gone.contains(&p)) {
                    keep.push(l);
                    continue;
                }
                if t.role == TrackRole::Simultaneous && has_own_time(&l) {
                    l.pair = None;
                    items.push(TextItem {
                        what: "unpaired",
                        track: t.id,
                        line: l.id,
                        old: None,
                        new: None,
                        before: text_of(&l),
                        after: text_of(&l),
                        losses: Vec::new(),
                        choices: Vec::new(),
                        readings_lost: Vec::new(),
                    });
                    keep.push(l);
                } else {
                    items.push(TextItem {
                        what: "pair_deleted",
                        track: t.id,
                        line: l.id,
                        old: None,
                        new: None,
                        before: text_of(&l),
                        after: String::new(),
                        losses: all_times(&l),
                        choices: Vec::new(),
                        readings_lost: Vec::new(),
                    });
                }
            }
            t.lines = keep;
        }
        doc.next_id = Id::new(next).unwrap_or(doc.next_id);
        groups::sort_by_groups(&mut doc);
        // 選取：那一行還在就留著，不在就移到主軌第一行
        let mut sel = self.selection;
        let alive = sel.line.is_some_and(|(t, l)| {
            doc.tracks
                .iter()
                .find(|x| x.id == t)
                .is_some_and(|x| x.lines.iter().any(|y| y.id == l))
        });
        if !alive {
            sel = match doc.tracks[ti].lines.first() {
                Some(l) => Selection::at(tid, l.id, Station::Head),
                None => Selection::default(),
            };
        } else if let (Some((t, l)), Station::Unit(u)) = (sel.line, sel.station)
            && let Some(line) = doc
                .tracks
                .iter()
                .find(|x| x.id == t)
                .and_then(|x| x.lines.iter().find(|y| y.id == l))
        {
            sel.station = match line.words.len() {
                0 => Station::Head,
                n => Station::Unit(u.min(n - 1)),
            };
        }
        sel.anchor = None;
        let plan = TextPlan {
            revision: self.revision,
            items,
            inserted: ins,
            deleted: del,
            modified: modi,
            doc,
            selection_after: sel,
        };
        self.text_pending = Some(plan.clone());
        Ok(plan)
    }

    /// 套用最近一次的試算（修訂號要相同）；一個復原步驟。
    pub fn text_commit(&mut self, revision: u64) -> Result<super::ChangeSet, TextRefusal> {
        let plan = self.text_pending.take().ok_or(TextRefusal::Stale)?;
        if plan.revision != revision || self.revision != revision {
            return Err(TextRefusal::Stale);
        }
        let patches = history::diff(&self.doc, &plan.doc);
        let lines: Vec<Id> = patches
            .iter()
            .flat_map(|p| {
                p.lines
                    .iter()
                    .map(|x| x.0)
                    .chain(p.inserted.iter().map(|l| l.id))
            })
            .collect();
        self.doc = plan.doc;
        self.history.push(Step {
            label: StepLabel {
                kind: "apply_text",
                at: None,
                value: None,
                count: plan.inserted + plan.deleted + plan.modified,
            },
            patches,
            meta: None,
            singers: None,
            tracks: None,
            settings: None,
            stakes: None,
            source: None,
            before: self.selection,
            after: plan.selection_after,
        });
        self.selection = plan.selection_after;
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
    use crate::ir::Track;
    use crate::plugins::host::{Host, NoCalls};
    use crate::settings::Settings;

    fn session(text: &str) -> Session {
        session_as(text, "lrc")
    }

    fn session_as(text: &str, ext: &str) -> Session {
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let opened = open_lyrics(
            &host,
            &Settings::default(),
            &OpenRequest {
                bytes: text.as_bytes().to_vec(),
                ext: ext.into(),
                ..OpenRequest::default()
            },
        )
        .unwrap();
        Session::from_opened(opened, text.as_bytes().to_vec())
    }

    fn starts(s: &Session) -> Vec<(String, Option<u32>)> {
        s.document()
            .main_track()
            .unwrap()
            .lines
            .iter()
            .map(|l| (text_of(l), l.start.map(Ms::get)))
            .collect()
    }

    const SONG: &str =
        "[00:01.00]あいう\n[00:02.00]さびの行\n[00:03.00]かきく\n[00:04.00]さびの行\n";

    #[test]
    fn repeated_lines_pair_in_order_and_edits_keep_times() {
        let mut s = session(SONG);
        assert_eq!(s.panel_text(), "あいう\nさびの行\nかきく\nさびの行");
        // 第三行改一個字（修改）、最後加一行（新增）
        let plan = s
            .text_plan(
                "あいう\nさびの行\nかきけ\nさびの行\nたちつ",
                &[],
                &[],
                &Rules::default(),
            )
            .unwrap();
        assert_eq!((plan.modified, plan.inserted, plan.deleted), (1, 1, 0));
        s.text_commit(plan.revision).unwrap();
        let st = starts(&s);
        assert_eq!(st[2], ("かきけ".to_owned(), Some(3000)));
        // 副歌兩次照順序配：第二次的時間沒有配到第一次的位置
        assert_eq!(st[3], ("さびの行".to_owned(), Some(4000)));
        assert_eq!(st[4], ("たちつ".to_owned(), None));
        assert_eq!(s.document().main_track().unwrap().lines[4].words.len(), 3);
        s.undo().unwrap();
        assert_eq!(s.panel_text(), "あいう\nさびの行\nかきく\nさびの行");
        assert!(!s.dirty());
    }

    #[test]
    fn moved_lines_are_delete_plus_insert_unless_paired() {
        let mut s = session(SONG);
        // 第一行搬到最後
        let text = "さびの行\nかきく\nさびの行\nあいう";
        let plan = s.text_plan(text, &[], &[], &Rules::default()).unwrap();
        assert_eq!((plan.deleted, plan.inserted), (1, 1));
        assert_eq!(plan.losses(), 1);
        // 手動配成一對：時間跟過去
        let plan = s
            .text_plan(text, &[(0, 3)], &[], &Rules::default())
            .unwrap();
        assert_eq!((plan.deleted, plan.inserted, plan.losses()), (0, 0, 0));
        s.text_commit(plan.revision).unwrap();
        assert_eq!(starts(&s)[3], ("あいう".to_owned(), Some(1000)));
        // 配錯（沒變的行）：不做
        assert_eq!(
            s.text_plan(
                "さびの行\nかきく\nさびの行\nあいう\nx",
                &[(1, 4)],
                &[],
                &Rules::default()
            )
            .unwrap_err(),
            TextRefusal::BadPair
        );
    }

    /// 一個字幕有兩行：面板裡是一行（換行寫成 ⏎），改一個字只改那一句，時間都還在，存回去換行照舊。
    #[test]
    fn a_break_inside_a_line_stays_one_row_in_the_panel() {
        let text = "1\n00:00:01,000 --> 00:00:03,000\nHello there\nmy friend\n\n2\n00:00:04,000 --> 00:00:06,000\nSee you\ntomorrow\n\n";
        let mut s = session_as(text, "srt");
        assert_eq!(s.panel_text(), "Hello there⏎my friend\nSee you⏎tomorrow");
        assert_eq!(
            s.text_plan(&s.panel_text(), &[], &[], &Rules::default())
                .unwrap_err(),
            TextRefusal::Unchanged
        );
        let plan = s
            .text_plan(
                "Hello there⏎my friends\nSee you⏎tomorrow",
                &[],
                &[],
                &Rules::default(),
            )
            .unwrap();
        assert_eq!((plan.inserted, plan.deleted, plan.modified), (0, 0, 1));
        assert!(plan.items.iter().all(|i| i.losses.is_empty()));
        s.text_commit(plan.revision).unwrap();
        assert_eq!(
            starts(&s),
            [
                ("Hello there\nmy friends".to_string(), Some(1000)),
                ("See you\ntomorrow".to_string(), Some(4000)),
            ]
        );
        // 沒有這種句子的歌：⏎ 就是歌詞的字
        let mut s = session("[00:01.00]あ\n[00:02.00]い\n");
        let plan = s.text_plan("あ⏎\nい", &[], &[], &Rules::default()).unwrap();
        s.text_commit(plan.revision).unwrap();
        assert_eq!(starts(&s)[0].0, "あ⏎");
    }

    #[test]
    fn dissimilar_lines_are_delete_plus_insert_and_pairs_follow() {
        let mut s = session("[00:01.00]あいう\n[00:02.00]かきく\n");
        let main = s.document().main_track().unwrap().lines[1].id;
        let mut tr = Track::new(Id::new(90).unwrap(), TrackRole::Translation);
        let mut l = Line::new(Id::new(91).unwrap());
        l.pair = Some(main);
        l.words = vec![Word::new(Id::new(92).unwrap(), "x")];
        tr.lines.push(l);
        s.doc.tracks.push(tr);
        s.doc.next_id = Id::new(100).unwrap();
        s.rebuild_rows();
        // 「かきく」→「ABCDEF」：一半以上不同 → 刪除＋新增；翻譯配對行跟著刪
        let plan = s
            .text_plan("あいう\nABCDEF", &[], &[], &Rules::default())
            .unwrap();
        assert_eq!((plan.deleted, plan.inserted, plan.modified), (1, 1, 0));
        assert!(plan.items.iter().any(|i| i.what == "pair_deleted"));
        // 改一半以內：修改，翻譯留著
        let plan = s
            .text_plan("あいう\nかきこ", &[], &[], &Rules::default())
            .unwrap();
        assert_eq!(plan.modified, 1);
        s.text_commit(plan.revision).unwrap();
        assert_eq!(s.document().tracks[1].lines.len(), 1);
        assert_eq!(
            s.text_plan("あいう\nかきこ", &[], &[], &Rules::default())
                .unwrap_err(),
            TextRefusal::Unchanged
        );
    }

    #[test]
    fn passthrough_lines_stay_after_their_line() {
        let mut s = session("[00:01.00]あ\n[00:02.00]い\n[00:03.00]う\n");
        let mut raw = Line::new(Id::new(80).unwrap());
        raw.kind = LineKind::Passthrough;
        raw.raw = Some("x".into());
        s.doc.tracks[0].lines.insert(2, raw);
        s.doc.next_id = Id::new(100).unwrap();
        s.rebuild_rows();
        assert_eq!(s.panel_text(), "あ\nい\nう");
        // 「い」（原樣行前面那一行）刪掉：原樣行接到「あ」後面
        let plan = s
            .text_plan("あ\nう\nえ", &[], &[], &Rules::default())
            .unwrap();
        s.text_commit(plan.revision).unwrap();
        let k: Vec<(LineKind, String)> = s
            .document()
            .main_track()
            .unwrap()
            .lines
            .iter()
            .map(|l| (l.kind, text_of(l)))
            .collect();
        assert_eq!(
            k,
            [
                (LineKind::Lyric, "あ".to_owned()),
                (LineKind::Passthrough, String::new()),
                (LineKind::Lyric, "う".to_owned()),
                (LineKind::Lyric, "え".to_owned())
            ]
        );
    }
}
