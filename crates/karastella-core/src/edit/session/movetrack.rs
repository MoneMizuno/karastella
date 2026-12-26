//! 移到軌（studio-ui §1.9「移到軌 ▸」；design/dialogs §6）。
//!
//! - 選取的行（範圍時是範圍裡的每一行；選在單位上就是它所在的行）整行搬到另一條軌：文字、單位、時間、演唱者、行標記都
//!   跟著走，行的 id 不變。原樣行不能搬：略過、數量另外回報。
//! - **搬進非主軌時自動配對**，照這個順序：
//!   1. 保留還能用的原配對（從一條非主軌搬到另一條、原本配對的主歌詞行在目標軌上還沒有配對行）；
//!   2. 其餘有時間的行照開始的先後（相同時照原本的順序），配到還沒被佔、時間重疊最多的主歌詞行（重疊要大於 0，一樣多時取
//!      主軌順序在前的；候選不含這次一起搬走的行與沒有單位的行）；時間範圍一律用搬之前的有效開始到有效結束；
//!   3. 其餘沒有時間的行配到它原本所屬的主歌詞行（還沒被佔時）；從主軌搬出時是主軌裡往前最近、這次沒有一起搬走、有單位的
//!      歌詞行；
//!   4. 都不行就不配對。之後照組排好（沒配對也沒時間的行放在它原本所屬那一組的最後）。
//! - **搬進主軌**：拿掉配對，照 ir-reference §5.6 的插入規則依時間插進主軌（放在開始不晚於它的最後一個歌詞行之後）；沒有
//!   時間的放在它原本所屬的主歌詞行後面，屬於「第一行之前」的放在第一個歌詞行之前。
//! - **從主軌搬出的行**：它自己的配對行改對到替它選出的那一行主歌詞；那一行在那條軌上已經有配對行、或根本沒選出時列出，
//!   讓你選取消配對（預設，行留著）或刪除。
//! - **搬進翻譯、羅馬字軌**：拿掉讀音資料，列出。
//! - 沒有丟失、也不用你選的直接套用；否則先試算給你看。一步就能復原（「新的軌…」連同建立新軌算同一步）。

use std::collections::{BTreeMap, BTreeSet};

use super::Session;
use super::tracks::{TrackRefusal, TrackSpec, build_track, strip_readings};
use crate::edit::groups::{self, Owner};
use crate::edit::history::{Step, StepLabel};
use crate::edit::selection::{Selection, Station};
use crate::ir::{Document, Id, Line, LineKind, TrackRole};
use crate::time::{TimeContext, TimeIndex, TrackTimes};

/// 搬到哪裡。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MoveTarget {
    Track(Id),
    /// 先建一條新軌（新增與搬移算一步；試算後取消就不建立）
    New(TrackSpec),
}

/// 一行搬過去之後的樣子。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moved {
    pub line: Id,
    pub text: String,
    /// 新的配對（主歌詞行 id）；搬進主軌或不配對時 None
    pub pair: Option<Id>,
    /// 拿掉的讀音份數、讀音的逐字時間數（搬進翻譯、羅馬字軌時）
    pub readings: usize,
    pub reading_times: usize,
    /// 這一行有讀音資料被拿掉（包括只有假名行的時間模式）
    pub readings_touched: bool,
}

/// 從主軌搬出的行，它的配對行改不過去、要你選的一項。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Orphan {
    pub track: Id,
    pub line: Id,
    pub text: String,
    /// 它原本配對的（搬走的）主歌詞行
    pub owner: Id,
    /// 這一行自己的時間個數（選刪除時會跟著丟）
    pub times: usize,
    /// 目前的選擇：true＝刪除；false＝取消配對（預設）
    pub delete: bool,
}

/// 試算的結果。
#[derive(Clone, Debug)]
pub struct MovePlan {
    pub revision: u64,
    pub target: Id,
    /// 目標軌是這次新建的
    pub created: bool,
    pub moved: Vec<Moved>,
    pub orphans: Vec<Orphan>,
    /// 略過的原樣行
    pub skipped: usize,
    /// 有東西會丟、或要你選：先給你看
    pub needs_review: bool,
    selection_after: Selection,
    pub(super) doc: Document,
}

/// 做不了的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveRefusal {
    ReadOnly,
    NoSelection,
    /// 目標就是選取所在的軌、或不存在
    BadTarget,
    /// 選取裡只有原樣行
    NothingToMove,
    /// 新軌的設定不對（主軌、語言標籤）
    BadSpec(TrackRefusal),
    Stale,
}

fn text_of(l: &Line) -> String {
    l.words.iter().map(|w| w.text.as_str()).collect()
}

/// 這一行自己的開始（行頭，沒有時第一個有開始的單位；不借配對的主歌詞行），標籤座標。
fn own_start(l: &Line) -> Option<i64> {
    l.start
        .or_else(|| l.words.iter().find_map(|w| w.start))
        .map(|m| i64::from(m.get()))
}

/// 主軌裡第 `k` 行往前最近、不在 `moving` 裡、有單位的歌詞行。
fn preceding_main(main: &[Line], k: usize, moving: &BTreeSet<Id>) -> Option<Id> {
    main[..k]
        .iter()
        .rev()
        .find(|x| x.kind == LineKind::Lyric && !x.words.is_empty() && !moving.contains(&x.id))
        .map(|x| x.id)
}

impl Session {
    /// 試算移到軌。`orphan_delete`：從主軌搬出的行的配對行改不過去時，選「刪除」的那幾行 id（其餘取消配對）。
    #[allow(clippy::too_many_lines)]
    pub fn move_plan(
        &mut self,
        target: &MoveTarget,
        orphan_delete: &[Id],
    ) -> Result<MovePlan, MoveRefusal> {
        self.move_pending = None;
        if self.read_only().is_some() {
            return Err(MoveRefusal::ReadOnly);
        }
        let (st, sl) = self.selection.line.ok_or(MoveRefusal::NoSelection)?;
        let (si, _) = self.locate(st, sl).ok_or(MoveRefusal::NoSelection)?;
        // 範圍裡的每一行（含原樣行，才數得到略過幾行）；沒有範圍時是目前的行
        let ids: BTreeSet<Id> = match self.range() {
            Some(r) => self.doc.tracks[si].lines[r.start.0..=r.end.0]
                .iter()
                .map(|l| l.id)
                .collect(),
            None => std::iter::once(sl).collect(),
        };
        let mut doc = self.doc.clone();
        let (tid, created) = match target {
            MoveTarget::Track(id) => (*id, false),
            MoveTarget::New(spec) => (
                build_track(&mut doc, spec).map_err(MoveRefusal::BadSpec)?,
                true,
            ),
        };
        let ti = doc
            .tracks
            .iter()
            .position(|t| t.id == tid)
            .ok_or(MoveRefusal::BadTarget)?;
        let src = &self.doc.tracks[si];
        if tid == src.id {
            return Err(MoveRefusal::BadTarget);
        }
        let src_role = src.role;
        let dst_role = doc.tracks[ti].role;
        // 搬走的行（照軌裡的順序）；原樣行略過
        let mut picked: Vec<usize> = Vec::new();
        let mut skipped = 0;
        for (k, l) in src.lines.iter().enumerate() {
            if !ids.contains(&l.id) {
                continue;
            }
            if l.kind == LineKind::Lyric {
                picked.push(k);
            } else {
                skipped += 1;
            }
        }
        if picked.is_empty() {
            return Err(MoveRefusal::NothingToMove);
        }
        let moving: BTreeSet<Id> = picked.iter().map(|&k| src.lines[k].id).collect();
        let main = self.doc.main_track();
        // 搬之前每一行原本所屬的主歌詞行；從主軌搬出時是主軌裡往前最近、這次沒有一起搬走、有單位的歌詞行
        let owners: Vec<Option<Id>> = match (src_role, main) {
            (TrackRole::Main, _) => picked
                .iter()
                .map(|&k| preceding_main(&src.lines, k, &moving))
                .collect(),
            (_, Some(m)) => {
                let own = groups::owners(Some(m), src);
                picked
                    .iter()
                    .map(|&k| match own[k] {
                        Owner::Main(i) => Some(m.lines[i].id),
                        Owner::BeforeFirst => None,
                    })
                    .collect()
            }
            (_, None) => vec![None; picked.len()],
        };
        // 搬進非主軌時的配對
        let mut pairs: BTreeMap<Id, Id> = BTreeMap::new();
        if dst_role != TrackRole::Main {
            let Some(main) = main else {
                return Err(MoveRefusal::BadTarget);
            };
            let ctx = TimeContext::without_audio(&self.doc);
            let index = TimeIndex::new(&self.doc);
            let mtimes = TrackTimes::new(&self.doc, main, ctx).indexed(&index);
            let stimes = TrackTimes::new(&self.doc, src, ctx).indexed(&index);
            // 每一行都要和全部的主歌詞行比：主歌詞每一行的開始與結束先算一次
            let spans: Vec<Option<(i64, i64)>> = (0..main.lines.len())
                .map(|i| mtimes.line_start(i).zip(mtimes.line_end(i)))
                .collect();
            // 已經被佔的主歌詞行：目標軌上原有的行配對到的
            let mut taken: BTreeSet<Id> =
                doc.tracks[ti].lines.iter().filter_map(|l| l.pair).collect();
            // 1. 保留還能用的原配對（從一條非主軌搬到另一條）
            if src_role != TrackRole::Main {
                for &k in &picked {
                    let l = &src.lines[k];
                    if let Some(p) = l.pair
                        && !taken.contains(&p)
                    {
                        taken.insert(p);
                        pairs.insert(l.id, p);
                    }
                }
            }
            // 2. 有時間的行照開始的先後（相同時照原本的順序），配到重疊最多、還沒被佔的主歌詞行
            let mut timed: Vec<(i64, usize)> = picked
                .iter()
                .filter(|&&k| !pairs.contains_key(&src.lines[k].id))
                .filter_map(|&k| own_start(&src.lines[k]).map(|s| (s, k)))
                .collect();
            timed.sort_unstable();
            for (_, k) in timed {
                let (Some(a), Some(b)) = (stimes.line_start(k), stimes.line_end(k)) else {
                    continue;
                };
                let mut best: Option<(i64, Id)> = None;
                for (mi, ml) in main.lines.iter().enumerate() {
                    if ml.kind != LineKind::Lyric
                        || ml.words.is_empty()
                        || moving.contains(&ml.id)
                        || taken.contains(&ml.id)
                    {
                        continue;
                    }
                    let Some((ma, mb)) = spans[mi] else {
                        continue;
                    };
                    let overlap = b.min(mb) - a.max(ma);
                    if overlap > 0 && best.is_none_or(|(o, _)| overlap > o) {
                        best = Some((overlap, ml.id));
                    }
                }
                if let Some((_, id)) = best {
                    taken.insert(id);
                    pairs.insert(src.lines[k].id, id);
                }
            }
            // 3. 沒有時間的行：配到它原本所屬的主歌詞行（還沒被佔時）
            for (n, &k) in picked.iter().enumerate() {
                let l = &src.lines[k];
                if pairs.contains_key(&l.id) || own_start(l).is_some() {
                    continue;
                }
                if let Some(id) = owners[n]
                    && !taken.contains(&id)
                {
                    taken.insert(id);
                    pairs.insert(l.id, id);
                }
            }
        }
        // 從主軌搬出的行：別條軌上配對到它的行，改對到替它選出的主歌詞行；那一行在那條軌上已經有配對行
        // （包括這次搬過去的行）、或根本沒選出時列出，讓你選取消配對或刪除
        let mut orphans: Vec<Orphan> = Vec::new();
        let mut repoint: BTreeMap<(Id, Id), Id> = BTreeMap::new();
        if src_role == TrackRole::Main {
            for t in self.doc.tracks.iter().filter(|t| t.role != TrackRole::Main) {
                for l in &t.lines {
                    let Some(p) = l.pair.filter(|p| moving.contains(p)) else {
                        continue;
                    };
                    let chosen = pairs.get(&p).copied();
                    let busy = chosen.is_some_and(|c| {
                        t.lines.iter().any(|x| x.pair == Some(c))
                            || repoint.iter().any(|((tt, _), v)| *tt == t.id && *v == c)
                            || (t.id == tid && pairs.values().any(|v| *v == c))
                    });
                    match chosen {
                        Some(c) if !busy => {
                            repoint.insert((t.id, l.id), c);
                        }
                        _ => orphans.push(Orphan {
                            track: t.id,
                            line: l.id,
                            text: text_of(l),
                            owner: p,
                            times: super::tracks::times_in(l),
                            delete: orphan_delete.contains(&l.id),
                        }),
                    }
                }
            }
        }
        // 拿出搬走的行
        let mut lines: Vec<Line> = Vec::new();
        doc.tracks[si].lines.retain(|l| {
            if moving.contains(&l.id) {
                lines.push(l.clone());
                false
            } else {
                true
            }
        });
        // 別條軌上的配對行：改對、取消配對或刪除
        for t in &mut doc.tracks {
            let at = t.id;
            t.lines.retain(|l| {
                !orphans
                    .iter()
                    .any(|o| o.track == at && o.line == l.id && o.delete)
            });
            for l in &mut t.lines {
                if let Some(v) = repoint.get(&(at, l.id)) {
                    l.pair = Some(*v);
                } else if orphans.iter().any(|o| o.track == at && o.line == l.id) {
                    l.pair = None;
                }
            }
        }
        // 換軌：配對、讀音、原文
        let strip = matches!(dst_role, TrackRole::Translation | TrackRole::Romanization);
        let mut moved: Vec<Moved> = Vec::new();
        for l in &mut lines {
            l.raw = None;
            l.pair = if dst_role == TrackRole::Main {
                None
            } else {
                pairs.get(&l.id).copied()
            };
            let s = if strip {
                strip_readings(l)
            } else {
                super::tracks::Stripped {
                    readings: 0,
                    times: 0,
                    touched: false,
                }
            };
            moved.push(Moved {
                line: l.id,
                text: text_of(l),
                pair: l.pair,
                readings: s.readings,
                reading_times: s.times,
                readings_touched: s.touched,
            });
        }
        if dst_role == TrackRole::Main {
            // 照時間插進主軌（ir-reference §5.6）；沒有時間的放在原本所屬的主歌詞行後面，屬於第一行之前的放在第一個歌詞行之前
            for (n, l) in lines.into_iter().enumerate() {
                let dst = &mut doc.tracks[ti].lines;
                let first_lyric = dst
                    .iter()
                    .position(|x| x.kind == LineKind::Lyric)
                    .unwrap_or(dst.len());
                let at = match own_start(&l) {
                    Some(s) => dst
                        .iter()
                        .rposition(|x| {
                            x.kind == LineKind::Lyric && own_start(x).is_some_and(|v| v <= s)
                        })
                        .map_or(first_lyric, |k| k + 1),
                    None => owners[n]
                        .and_then(|id| dst.iter().position(|x| x.id == id))
                        .map_or(first_lyric, |k| k + 1),
                };
                dst.insert(at, l);
            }
        } else {
            // 先插在它那一組（配對的、沒配對時原本所屬的主歌詞行；都沒有時是第一行之前）的最後，之後照組排好
            let main_now = doc.main_track().cloned();
            let main_index = |id: Id| {
                main_now
                    .as_ref()
                    .and_then(|m| m.lines.iter().position(|x| x.id == id))
            };
            let rank = |o: Owner| match o {
                Owner::BeforeFirst => 0usize,
                Owner::Main(m) => m + 1,
            };
            for (n, l) in lines.into_iter().enumerate() {
                let want = l
                    .pair
                    .or(owners[n])
                    .and_then(main_index)
                    .map_or(0, |m| m + 1);
                let dst = &doc.tracks[ti];
                let own = groups::owners(main_now.as_ref(), dst);
                let at = (0..dst.lines.len())
                    .rev()
                    .find(|&k| rank(own[k]) <= want)
                    .map_or(0, |k| k + 1);
                doc.tracks[ti].lines.insert(at, l);
            }
        }
        groups::sort_by_groups(&mut doc);
        // 搬完選在第一行搬過去的行（PV-39）
        let sel = moved
            .first()
            .and_then(|m| doc.tracks[ti].lines.iter().find(|l| l.id == m.line))
            .map_or(self.selection, |l| {
                Selection::at(
                    tid,
                    l.id,
                    if l.words.is_empty() {
                        Station::Head
                    } else {
                        Station::Unit(0)
                    },
                )
            });
        let needs_review = !orphans.is_empty() || moved.iter().any(|m| m.readings_touched);
        let plan = MovePlan {
            revision: self.revision,
            target: tid,
            created,
            moved,
            orphans,
            skipped,
            needs_review,
            selection_after: sel,
            doc,
        };
        self.move_pending = Some(plan.clone());
        Ok(plan)
    }

    /// 套用最近一次移到軌的試算；一步復原（連同新建的軌）。
    pub fn move_commit(&mut self, revision: u64) -> Result<super::ChangeSet, MoveRefusal> {
        let plan = self.move_pending.take().ok_or(MoveRefusal::Stale)?;
        if plan.revision != revision || self.revision != revision {
            return Err(MoveRefusal::Stale);
        }
        let before_tracks = self.doc.tracks.clone();
        let next_id = plan.doc.next_id;
        self.doc.tracks = plan.doc.tracks;
        self.doc.next_id = next_id;
        let after = self.doc.tracks.clone();
        let prev = self.selection;
        self.history.push(Step {
            label: StepLabel {
                kind: "move_to_track",
                at: None,
                value: None,
                count: plan.moved.len(),
            },
            patches: Vec::new(),
            meta: None,
            singers: None,
            tracks: Some(Box::new((before_tracks, after))),
            settings: None,
            stakes: None,
            source: None,
            before: prev,
            after: plan.selection_after,
        });
        self.selection = plan.selection_after;
        // 搬進隱藏的軌：把那條軌勾回來，搬過去的行看得到（PV-40）
        self.row_opts.hidden.remove(&plan.target);
        self.revision += 1;
        self.rebuild_rows();
        Ok(self.change_set(Vec::new(), true))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::edit::open::{OpenRequest, open_lyrics};
    use crate::ir::{Ms, Reading, Segment, Track, Word};

    /// 在軌的最後加一行（一個單位；`start`、`end` 是那個單位的開始與明寫的結束，行頭照 `start`）。
    fn add_line(
        s: &mut Session,
        track: Id,
        text: &str,
        pair: Option<Id>,
        start: Option<u32>,
        end: Option<u32>,
    ) -> Id {
        let id = s.doc.next_id;
        s.doc.next_id = Id::new(id.get() + 2).unwrap();
        let mut l = Line::new(id);
        let mut w = Word::new(Id::new(id.get() + 1).unwrap(), text);
        w.start = start.and_then(Ms::new);
        w.end = end.and_then(Ms::new);
        l.words = vec![w];
        l.pair = pair;
        l.start = start.and_then(Ms::new);
        let t = s.doc.tracks.iter_mut().find(|t| t.id == track).unwrap();
        t.lines.push(l);
        s.rebuild_rows();
        id
    }

    fn ids_of(s: &Session, track: Id) -> Vec<Id> {
        self::track(s, track).lines.iter().map(|l| l.id).collect()
    }

    fn pair_of(s: &Session, track: Id, line: Id) -> Option<Id> {
        self::track(s, track)
            .lines
            .iter()
            .find(|l| l.id == line)
            .unwrap()
            .pair
    }

    fn range(s: &mut Session, track: Id, from: Id, to: Id) {
        s.select(Selection {
            line: Some((track, to)),
            station: Station::Unit(0),
            anchor: Some((from, Station::Unit(0))),
        });
    }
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

    fn main_ids(s: &Session) -> Vec<Id> {
        s.document()
            .main_track()
            .unwrap()
            .lines
            .iter()
            .map(|l| l.id)
            .collect()
    }

    fn track(s: &Session, id: Id) -> &Track {
        s.document().tracks.iter().find(|t| t.id == id).unwrap()
    }

    // 每一行都有結束的標籤；第四行「え」（5.5～6.5）是寫在主軌裡、和「う」（5.0～6.8）同時唱的和聲
    const TEXT: &str = "[00:01.00]<00:01.00>あ<00:02.80>\n[00:03.00]<00:03.00>い<00:04.80>\n[00:05.00]<00:05.00>う<00:06.80>\n[00:05.50]<00:05.50>え<00:06.50>\n[00:07.00]<00:07.00>お<00:08.00>\n";

    #[test]
    fn moving_out_of_main_pairs_by_overlap_and_undoes() {
        let mut s = session(TEXT);
        let (sim, _) = s.add_track(&spec(TrackRole::Simultaneous)).unwrap();
        let ids = main_ids(&s);
        // 「え」搬到同時歌詞軌：配到重疊最多的「う」（範圍用搬之前的）
        s.select(Selection::at(
            s.document().tracks[0].id,
            ids[3],
            Station::Head,
        ));
        let plan = s.move_plan(&MoveTarget::Track(sim), &[]).unwrap();
        assert!(!plan.needs_review);
        assert_eq!(plan.moved[0].pair, Some(ids[2]));
        s.move_commit(plan.revision).unwrap();
        assert_eq!(main_ids(&s).len(), 4);
        assert_eq!(track(&s, sim).lines[0].id, ids[3]);
        assert_eq!(track(&s, sim).lines[0].pair, Some(ids[2]));
        assert_eq!(s.selection().line, Some((sim, ids[3])));
        // 搬回主軌：拿掉配對、照時間插回原位
        let plan = s
            .move_plan(&MoveTarget::Track(s.document().tracks[0].id), &[])
            .unwrap();
        s.move_commit(plan.revision).unwrap();
        assert_eq!(main_ids(&s), ids);
        assert!(s.document().main_track().unwrap().lines[3].pair.is_none());
        s.undo().unwrap();
        s.undo().unwrap();
        assert_eq!(main_ids(&s), ids);
        assert!(track(&s, sim).lines.is_empty());
    }

    #[test]
    fn untimed_lines_keep_their_group_and_new_track_is_one_step() {
        let mut s = session("[00:01.00]あ\n[00:03.00]い\nかきく\n");
        let ids = main_ids(&s);
        // 沒有時間的「かきく」搬到新的同時歌詞軌：配到往前最近的「い」；新建軌與搬移算一步
        s.select(Selection::at(
            s.document().tracks[0].id,
            ids[2],
            Station::Head,
        ));
        let plan = s
            .move_plan(&MoveTarget::New(spec(TrackRole::Simultaneous)), &[])
            .unwrap();
        assert_eq!(plan.moved[0].pair, Some(ids[1]));
        let new = plan.target;
        s.move_commit(plan.revision).unwrap();
        assert_eq!(s.document().tracks.len(), 2);
        s.undo().unwrap();
        assert_eq!(s.document().tracks.len(), 1);
        assert!(s.document().tracks.iter().all(|t| t.id != new));
        assert!(!s.dirty());
    }

    #[test]
    fn readings_are_stripped_into_translation_and_pair_lines_are_orphaned() {
        let mut s = session(TEXT);
        let ids = main_ids(&s);
        let (tr, _) = s.add_track(&spec(TrackRole::Translation)).unwrap();
        // 第二行有一行翻譯配對；第二行帶ルビ
        {
            let id = s.doc.next_id;
            s.doc.next_id = Id::new(id.get() + 2).unwrap();
            let mut l = Line::new(id);
            l.words = vec![Word::new(Id::new(id.get() + 1).unwrap(), "two")];
            l.pair = Some(ids[1]);
            s.doc
                .tracks
                .iter_mut()
                .find(|t| t.id == tr)
                .unwrap()
                .lines
                .push(l);
            let m = &mut s.doc.tracks[0].lines[1];
            m.words[0].readings.push(Reading {
                text: "い".into(),
                base: None,
                span: 1,
                segments: vec![Segment {
                    text: "い".into(),
                    start: Ms::new(3000),
                }],
            });
            s.rebuild_rows();
        }
        let (tr2, _) = s.add_track(&spec(TrackRole::Translation)).unwrap();
        // 主歌詞第二行「い」搬到另一條翻譯軌：讀音拿掉；它和別的主歌詞行都不重疊（範圍用搬之前的）→ 不配對 →
        // 原本配對到它的那一行翻譯改不過去，要你選（預設取消配對）
        s.select(Selection::at(
            s.document().tracks[0].id,
            ids[1],
            Station::Head,
        ));
        let plan = s.move_plan(&MoveTarget::Track(tr2), &[]).unwrap();
        assert!(plan.needs_review);
        assert_eq!(
            (plan.moved[0].readings, plan.moved[0].reading_times),
            (1, 1)
        );
        assert_eq!(plan.orphans.len(), 1);
        assert!(!plan.orphans[0].delete);
        // 選「刪除」：那一行翻譯刪掉
        let orphan = plan.orphans[0].line;
        let plan = s.move_plan(&MoveTarget::Track(tr2), &[orphan]).unwrap();
        s.move_commit(plan.revision).unwrap();
        assert!(track(&s, tr).lines.is_empty());
        let moved = &track(&s, tr2).lines[0];
        assert!(moved.words[0].readings.is_empty());
        // 目標就是自己所在的軌：不做
        assert_eq!(
            s.move_plan(&MoveTarget::Track(tr2), &[]).unwrap_err(),
            MoveRefusal::BadTarget
        );
    }

    #[test]
    fn original_pairs_are_kept_between_non_main_tracks() {
        let mut s = session("[00:01.00]あ\n[00:03.00]い\n");
        let ids = main_ids(&s);
        let (tr, _) = s.add_track(&spec(TrackRole::Translation)).unwrap();
        let (sim, _) = s.add_track(&spec(TrackRole::Simultaneous)).unwrap();
        // 同時歌詞軌上已經有一行配對到「い」
        let s1 = add_line(&mut s, sim, "x", Some(ids[1]), None, None);
        let t1 = add_line(&mut s, tr, "one", Some(ids[0]), None, None);
        let t2 = add_line(&mut s, tr, "two", Some(ids[1]), None, None);
        // 兩行翻譯一起搬到同時歌詞軌：配到「あ」的保留；配到「い」的被佔了、沒有時間 → 不配對，放在「い」那一組的最後
        range(&mut s, tr, t1, t2);
        let plan = s.move_plan(&MoveTarget::Track(sim), &[]).unwrap();
        assert!(!plan.needs_review);
        let pairs: Vec<Option<Id>> = plan.moved.iter().map(|m| m.pair).collect();
        assert_eq!(pairs, [Some(ids[0]), None]);
        s.move_commit(plan.revision).unwrap();
        assert_eq!(ids_of(&s, sim), [t1, s1, t2]);
        assert!(ids_of(&s, tr).is_empty());
        // 一步復原
        s.undo().unwrap();
        assert_eq!(ids_of(&s, tr), [t1, t2]);
        assert_eq!(ids_of(&s, sim), [s1]);
        assert_eq!(pair_of(&s, tr, t2), Some(ids[1]));
    }

    #[test]
    fn overlap_ties_zero_overlap_and_candidates() {
        // 主歌詞 あ 1.0～2.0、い 2.0～3.0、清空畫面的空行 3.0、う 4.0～5.0
        let mut s = session(
            "[00:01.00]<00:01.00>あ<00:02.00>\n[00:02.00]<00:02.00>い<00:03.00>\n[00:03.00]\n[00:04.00]<00:04.00>う<00:05.00>\n",
        );
        let ids = main_ids(&s);
        let (tr, _) = s.add_track(&spec(TrackRole::Translation)).unwrap();
        let (sim, _) = s.add_track(&spec(TrackRole::Simultaneous)).unwrap();
        // x：1.5～2.5（和あ、い各重疊 0.5 → 取前面的あ）；y：1.6～2.6（あ被 x 佔了 → い）；
        // z：3.1～3.9（只和空行重疊 → 不配對）
        let x = add_line(&mut s, tr, "x", None, Some(1500), Some(2500));
        let y = add_line(&mut s, tr, "y", None, Some(1600), Some(2600));
        let z = add_line(&mut s, tr, "z", None, Some(3100), Some(3900));
        range(&mut s, tr, x, z);
        let plan = s.move_plan(&MoveTarget::Track(sim), &[]).unwrap();
        let pairs: Vec<(Id, Option<Id>)> = plan.moved.iter().map(|m| (m.line, m.pair)).collect();
        assert_eq!(pairs, [(x, Some(ids[0])), (y, Some(ids[1])), (z, None)]);
        // 開始的先後決定誰先挑：y 比 x 早開始時 y 拿到あ
        s.move_pending = None;
        s.doc.tracks.iter_mut().find(|t| t.id == tr).unwrap().lines[1].words[0].start =
            Ms::new(1400);
        s.doc.tracks.iter_mut().find(|t| t.id == tr).unwrap().lines[1].start = Ms::new(1400);
        s.rebuild_rows();
        range(&mut s, tr, x, z);
        let plan = s.move_plan(&MoveTarget::Track(sim), &[]).unwrap();
        let pairs: Vec<(Id, Option<Id>)> = plan.moved.iter().map(|m| (m.line, m.pair)).collect();
        assert_eq!(pairs, [(x, Some(ids[1])), (y, Some(ids[0])), (z, None)]);
    }

    #[test]
    fn moving_into_main_inserts_by_time_and_owner() {
        let mut s = session("[00:01.00]あ\n[00:03.00]い\n[00:05.00]う\n");
        let ids = main_ids(&s);
        let main = s.document().tracks[0].id;
        let (sim, _) = s.add_track(&spec(TrackRole::Simultaneous)).unwrap();
        // b：第一行之前、沒有時間；u：配到あ、沒有時間；t：3.5 開始、配到い
        let b = add_line(&mut s, sim, "b", None, None, None);
        let u = add_line(&mut s, sim, "u", Some(ids[0]), None, None);
        let t = add_line(&mut s, sim, "t", Some(ids[1]), Some(3500), None);
        groups::sort_by_groups(&mut s.doc);
        s.rebuild_rows();
        assert_eq!(ids_of(&s, sim), [b, u, t]);
        range(&mut s, sim, b, t);
        let plan = s.move_plan(&MoveTarget::Track(main), &[]).unwrap();
        assert!(plan.moved.iter().all(|m| m.pair.is_none()));
        s.move_commit(plan.revision).unwrap();
        assert_eq!(main_ids(&s), [b, ids[0], u, ids[1], t, ids[2]]);
        assert!(
            s.document()
                .main_track()
                .unwrap()
                .lines
                .iter()
                .all(|l| l.pair.is_none())
        );
    }

    #[test]
    fn passthrough_lines_are_skipped_and_new_track_spec_is_checked() {
        let mut s = session("[00:01.00]あ\n[00:03.00]い\n[00:05.00]う\n");
        let ids = main_ids(&s);
        let main = s.document().tracks[0].id;
        // 第二行之後放一行原樣行
        let pid = s.doc.next_id;
        s.doc.next_id = Id::new(pid.get() + 1).unwrap();
        let mut p = Line::new(pid);
        p.kind = LineKind::Passthrough;
        p.raw = Some("[xx]".into());
        s.doc.tracks[0].lines.insert(2, p);
        s.rebuild_rows();
        range(&mut s, main, ids[1], ids[2]);
        let plan = s
            .move_plan(&MoveTarget::New(spec(TrackRole::Simultaneous)), &[])
            .unwrap();
        assert!(plan.created);
        assert_eq!(plan.skipped, 1);
        assert_eq!(plan.moved.len(), 2);
        // 只選原樣行：沒有東西可以搬
        s.select(Selection::at(main, pid, Station::Head));
        assert_eq!(
            s.move_plan(&MoveTarget::New(spec(TrackRole::Simultaneous)), &[])
                .unwrap_err(),
            MoveRefusal::NothingToMove
        );
        // 新軌的設定不對：不建
        s.select(Selection::at(main, ids[0], Station::Head));
        let mut bad = spec(TrackRole::Translation);
        bad.lang = Some("中文".into());
        assert_eq!(
            s.move_plan(&MoveTarget::New(bad), &[]).unwrap_err(),
            MoveRefusal::BadSpec(TrackRefusal::BadLang)
        );
        assert_eq!(
            s.move_plan(&MoveTarget::New(spec(TrackRole::Main)), &[])
                .unwrap_err(),
            MoveRefusal::BadSpec(TrackRefusal::MainTrack)
        );
        assert_eq!(s.document().tracks.len(), 1);
        // 試算過、沒套用：文件沒動
        assert!(!s.dirty());
    }

    #[test]
    fn pair_lines_follow_the_moved_main_line() {
        let mut s = session(TEXT);
        let ids = main_ids(&s);
        let main = s.document().tracks[0].id;
        let (tr, _) = s.add_track(&spec(TrackRole::Translation)).unwrap();
        let (sim, _) = s.add_track(&spec(TrackRole::Simultaneous)).unwrap();
        // 「え」有一行翻譯、也有一行同時歌詞配對到它
        let te = add_line(&mut s, tr, "e", Some(ids[3]), None, None);
        let se = add_line(&mut s, sim, "e2", Some(ids[3]), None, None);
        // 「え」搬到同時歌詞軌、配到「う」：翻譯軌上「う」還沒有配對 → 翻譯改對到「う」；
        // 同時歌詞軌上的那一行，「う」已經被搬過去的「え」佔了 → 要你選
        s.select(Selection::at(main, ids[3], Station::Head));
        let plan = s.move_plan(&MoveTarget::Track(sim), &[]).unwrap();
        assert_eq!(plan.moved[0].pair, Some(ids[2]));
        assert!(plan.needs_review);
        assert_eq!(plan.orphans.len(), 1);
        assert_eq!((plan.orphans[0].track, plan.orphans[0].line), (sim, se));
        s.move_commit(plan.revision).unwrap();
        assert_eq!(pair_of(&s, tr, te), Some(ids[2]));
        // 預設取消配對：行留著
        assert_eq!(pair_of(&s, sim, se), None);
        assert_eq!(pair_of(&s, sim, ids[3]), Some(ids[2]));
    }

    #[test]
    fn moving_into_a_hidden_track_shows_it() {
        let mut s = session(TEXT);
        let ids = main_ids(&s);
        let main = s.document().tracks[0].id;
        let (sim, _) = s.add_track(&spec(TrackRole::Simultaneous)).unwrap();
        s.set_track_hidden(sim, true).unwrap();
        s.select(Selection::at(main, ids[3], Station::Head));
        let plan = s.move_plan(&MoveTarget::Track(sim), &[]).unwrap();
        s.move_commit(plan.revision).unwrap();
        assert!(s.hidden_tracks().is_empty());
        assert!(s.row_of(sim, ids[3]).is_some());
    }
}
