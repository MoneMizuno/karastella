//! 組與歌詞表的列序（design/studio-ui §1.9）。
//!
//! - **所屬的主歌詞行**：非主軌的每一行都屬於一行主歌詞，或屬於「第一行之前」。有配對就是配對的那一行；
//!   沒有配對、有時間時，是開始不晚於它的主歌詞行當中主軌順序最後的那一行（沒有時間、沒有單位與原樣行的
//!   主歌詞行略過）；沒有配對也沒有時間時，和同一條軌的前一行同一組（第一行屬於「第一行之前」）。
//! - **軌裡的順序和歌詞表一致**（不變式）：非主軌的行在軌裡的順序，就是照組排的順序。開檔時對不上就照組
//!   做穩定排序（[`sort_by_groups`]；只重排、不改時間）。
//! - **歌詞表的列**：第一行之前的組在最上面；一組裡是主歌詞列 → 讀音列（雙行顯示時）→ 同時歌詞列（依軌的
//!   排序）→ 翻譯列、羅馬字列（依軌的排序）。

use std::collections::BTreeSet;

use crate::ir::{Document, Id, Line, LineKind, Ms, Track, TrackRole};

/// 一行非主軌的行屬於哪一組。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Owner {
    /// 第一行之前
    BeforeFirst,
    /// 主軌第 i 行（索引）那一組
    Main(usize),
}

/// 這一行自己的開始（標籤值）：行頭，沒有時第一個有開始的單位；不借配對（studio-ui §1.9「這一行的開始」）。
pub fn own_start(line: &Line) -> Option<Ms> {
    line.start
        .or_else(|| line.words.iter().find_map(|w| w.start))
}

/// 主軌裡能當「所屬的主歌詞行」候選的行：歌詞行、有單位、有時間。
fn candidate(line: &Line) -> Option<Ms> {
    if line.kind != LineKind::Lyric || line.words.is_empty() {
        return None;
    }
    own_start(line)
}

/// 一條非主軌的每一行屬於哪一組（照目前軌裡的順序算）。主軌傳進來時每一行都是自己那一組。
pub fn owners(main: Option<&Track>, track: &Track) -> Vec<Owner> {
    if track.role == TrackRole::Main {
        return (0..track.lines.len()).map(Owner::Main).collect();
    }
    let main_lines: &[Line] = main.map_or(&[], |m| m.lines.as_slice());
    // 主軌候選行的（開始, 索引），照索引
    let cands: Vec<(Ms, usize)> = main_lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| candidate(l).map(|s| (s, i)))
        .collect();
    let mut out = Vec::with_capacity(track.lines.len());
    let mut prev = Owner::BeforeFirst;
    for line in &track.lines {
        let paired = line
            .pair
            .and_then(|p| main_lines.iter().position(|m| m.id == p));
        let owner = match (paired, own_start(line)) {
            (Some(i), _) => Owner::Main(i),
            (None, Some(s)) => cands
                .iter()
                .filter(|(cs, _)| *cs <= s)
                .map(|(_, i)| *i)
                .max()
                .map_or(Owner::BeforeFirst, Owner::Main),
            (None, None) => prev,
        };
        out.push(owner);
        prev = owner;
    }
    out
}

/// 非主軌的行照組做穩定排序（studio-ui §1.9：開專案或收到讀入的結果時）。回傳有沒有動到。
/// 只重排、不改時間；沒配對也沒時間的行跟著它原本的前一行（它的組就是前一行的組，所以穩定排序不會拆開）。
pub fn sort_by_groups(doc: &mut Document) -> bool {
    let main = doc.main_track().cloned();
    let mut changed = false;
    for track in doc.tracks.iter_mut() {
        if track.role == TrackRole::Main {
            continue;
        }
        let own = owners(main.as_ref(), track);
        let mut order: Vec<usize> = (0..track.lines.len()).collect();
        order.sort_by_key(|&i| own[i]);
        if order.iter().enumerate().any(|(k, &i)| k != i) {
            let mut old: Vec<Option<Line>> = track.lines.drain(..).map(Some).collect();
            track.lines = order.iter().filter_map(|&i| old[i].take()).collect();
            changed = true;
        }
    }
    changed
}

/// 歌詞表一列的種類。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    Main,
    /// 雙行顯示時的讀音列（主歌詞或同時歌詞行的假名行）
    Reading,
    Simultaneous,
    Translation,
    Romanization,
}

/// 歌詞表的一列：哪一條軌（索引）的哪一行（索引）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub kind: RowKind,
    pub track: usize,
    pub line: usize,
}

/// 列序的選項。
#[derive(Clone, Debug, Default)]
pub struct RowOptions {
    /// 雙行顯示：有讀音的主歌詞、同時歌詞行下面多一列讀音
    pub reading_rows: bool,
    /// 不顯示的非主軌（「顯示同時歌詞軌」「顯示翻譯軌」取消勾選的）
    pub hidden: BTreeSet<Id>,
}

fn has_reading(line: &Line) -> bool {
    line.reading_unaligned.is_some() || line.words.iter().any(|w| !w.readings.is_empty())
}

/// 歌詞表的全部列（照組；studio-ui §1.9）。
pub fn rows(doc: &Document, opts: &RowOptions) -> Vec<Row> {
    let main_idx = doc.tracks.iter().position(|t| t.role == TrackRole::Main);
    let main = main_idx.map(|i| &doc.tracks[i]);
    let main_len = main.map_or(0, |m| m.lines.len());
    // 每個組號（0＝第一行之前，i+1＝主軌第 i 行）收集各非主軌的行
    let slots = main_len + 1;
    let slot = |o: Owner| match o {
        Owner::BeforeFirst => 0,
        Owner::Main(i) => i + 1,
    };
    // [組][非主軌的序] → 行索引
    let others: Vec<(usize, RowKind)> = doc
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.role != TrackRole::Main && !opts.hidden.contains(&t.id))
        .map(|(i, t)| {
            let kind = match t.role {
                TrackRole::Simultaneous => RowKind::Simultaneous,
                TrackRole::Romanization => RowKind::Romanization,
                _ => RowKind::Translation,
            };
            (i, kind)
        })
        .collect();
    let mut by_slot: Vec<Vec<Vec<usize>>> = vec![vec![Vec::new(); others.len()]; slots];
    for (k, (ti, _)) in others.iter().enumerate() {
        for (li, o) in owners(main, &doc.tracks[*ti]).into_iter().enumerate() {
            by_slot[slot(o)][k].push(li);
        }
    }
    let mut out = Vec::new();
    for (s, groups) in by_slot.iter().enumerate() {
        if s > 0
            && let Some(mi) = main_idx
        {
            let li = s - 1;
            out.push(Row {
                kind: RowKind::Main,
                track: mi,
                line: li,
            });
            if opts.reading_rows && has_reading(&doc.tracks[mi].lines[li]) {
                out.push(Row {
                    kind: RowKind::Reading,
                    track: mi,
                    line: li,
                });
            }
        }
        // 同時歌詞列先（依軌的排序），翻譯、羅馬字列後
        for pass in [true, false] {
            for (k, (ti, kind)) in others.iter().enumerate() {
                if (*kind == RowKind::Simultaneous) != pass {
                    continue;
                }
                for &li in &groups[k] {
                    out.push(Row {
                        kind: *kind,
                        track: *ti,
                        line: li,
                    });
                    if pass && opts.reading_rows && has_reading(&doc.tracks[*ti].lines[li]) {
                        out.push(Row {
                            kind: RowKind::Reading,
                            track: *ti,
                            line: li,
                        });
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::ir::{Document, Id, Line, Ms, Track, TrackRole, Word};

    fn id(n: u32) -> Id {
        Id::new(n).unwrap()
    }

    fn line(n: u32, start: Option<u32>, text: &str) -> Line {
        let mut l = Line::new(id(n));
        l.start = start.and_then(Ms::new);
        if !text.is_empty() {
            l.words.push(Word::new(id(n * 100), text));
        }
        l
    }

    fn track(n: u32, role: TrackRole, lines: Vec<Line>) -> Track {
        let mut t = Track::new(id(n), role);
        t.lines = lines;
        t
    }

    fn doc(tracks: Vec<Track>) -> Document {
        let mut d = Document::new_empty();
        d.tracks = tracks;
        d
    }

    #[test]
    fn owner_by_pair_time_and_previous() {
        let main = track(
            1,
            TrackRole::Main,
            vec![
                line(10, Some(1000), "a"),
                line(11, None, "untimed"),
                line(12, Some(5000), "c"),
                line(13, Some(6000), ""),
            ],
        );
        let mut paired = line(20, None, "x");
        paired.pair = Some(id(11));
        let sim = track(
            2,
            TrackRole::Simultaneous,
            vec![
                line(21, Some(500), "before"),
                paired,
                line(22, Some(5500), "late"),
                line(23, None, "follows"),
                line(24, Some(9000), "after empty main"),
            ],
        );
        let own = owners(Some(&main), &sim);
        assert_eq!(
            own,
            vec![
                Owner::BeforeFirst,
                Owner::Main(1),
                Owner::Main(2),
                Owner::Main(2),
                // 沒有單位的主歌詞行（第 4 行）略過
                Owner::Main(2),
            ]
        );
    }

    #[test]
    fn rows_follow_groups_and_kinds() {
        let main = track(
            1,
            TrackRole::Main,
            vec![line(10, Some(1000), "a"), line(11, Some(3000), "b")],
        );
        let mut tr = line(30, None, "translation of b");
        tr.pair = Some(id(11));
        let trans = track(3, TrackRole::Translation, vec![tr]);
        let sim = track(
            2,
            TrackRole::Simultaneous,
            vec![line(20, Some(200), "early"), line(21, Some(3100), "with b")],
        );
        let d = doc(vec![main, trans, sim]);
        let r = rows(&d, &RowOptions::default());
        let got: Vec<(RowKind, usize, usize)> =
            r.iter().map(|r| (r.kind, r.track, r.line)).collect();
        assert_eq!(
            got,
            vec![
                (RowKind::Simultaneous, 2, 0),
                (RowKind::Main, 0, 0),
                (RowKind::Main, 0, 1),
                // 同時歌詞列在翻譯列之前，不論軌的排序
                (RowKind::Simultaneous, 2, 1),
                (RowKind::Translation, 1, 0),
            ]
        );
        let mut hidden = RowOptions::default();
        hidden.hidden.insert(id(2));
        assert_eq!(rows(&d, &hidden).len(), 3);
    }

    #[test]
    fn stable_sort_keeps_followers() {
        let main = track(
            1,
            TrackRole::Main,
            vec![line(10, Some(1000), "a"), line(11, Some(5000), "b")],
        );
        // 軌裡的順序和組對不上：屬於 b 的行排在屬於 a 的行前面；沒有時間的行跟著它的前一行
        let sim = track(
            2,
            TrackRole::Simultaneous,
            vec![
                line(20, Some(5200), "in b"),
                line(21, None, "follows in b"),
                line(22, Some(1200), "in a"),
            ],
        );
        let mut d = doc(vec![main, sim]);
        assert!(sort_by_groups(&mut d));
        let ids: Vec<u32> = d.tracks[1].lines.iter().map(|l| l.id.get()).collect();
        assert_eq!(ids, vec![22, 20, 21]);
        assert!(!sort_by_groups(&mut d));
    }
}
