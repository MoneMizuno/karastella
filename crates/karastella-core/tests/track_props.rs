//! 移到軌的性質（studio-ui §1.9、§2.4 的驗收：性質測試）：
//! - 行與單位的時間從不丟失：搬過去的行、改配對的行，開始與明寫的結束都留著、值不變；文字不變；只有你選「刪除」的
//!   配對行會不見，而它們都在試算的清單裡。
//! - 讀音的逐字時間只在搬進翻譯、羅馬字軌時丟，而且丟的數量就是試算列出的；搬進其他軌時讀音原封不動。
//! - 配對只指向主軌裡的歌詞行（不會指向搬走的行）；主軌的行沒有配對；搬過去的行在目標軌上不會兩行配到同一行。
//! - 重新對齊到行（同時歌詞軌，取消勾選的列隨機）：時間一個都不動；沒有時間的行、取消勾選的行配對不變；重配的行只配到主軌裡
//!   有單位的歌詞行，同一條軌上一行主歌詞最多對到一行（重配的與保留的合起來）；清單的「改後」就是套用後的配對。
//! - 全部做完之後：存成專案再開一模一樣；寫成每一種內建格式再讀回來語意相同（`saved`）。
//! - 隨機的移到軌、重新對齊做完 → 全部復原 → 全部重做，每一步的文件都相同（`next_id` 只增不減，比的時候不算它）。
//!
//! 文件是合成的（自己造的假名與英文，不是歌詞）。
#![allow(clippy::unwrap_used)]

mod saved;

use std::collections::{BTreeMap, BTreeSet};

use karastella_core::edit::open::{OpenRequest, open_lyrics};
use karastella_core::edit::selection::{Selection, Station};
use karastella_core::edit::session::{MoveTarget, Session, TrackSpec};
use karastella_core::ir::{Document, Id, Line, LineKind, Ms, TrackRole};
use karastella_core::plugins::host::{Host, NoCalls};
use karastella_core::settings::Settings;
use proptest::prelude::*;

const TEXT: &str = "@Ruby1=漢字,かん[00:01.50]じ\n\
[00:01.00]<00:01.00>漢<00:01.50>字<00:02.80>\n\
[00:03.00]<00:03.00>い<00:04.80>\n\
[00:03.50]<00:03.50>ろ<00:04.20>\n\
[00:05.00]\n\
[00:06.00]<00:06.00>は<00:07.50>\n\
にほへと\n\
[00:08.00]<00:08.00>ち<00:08.40>り<00:09.00>\n\
[00:08.20]<00:08.20>ぬ<00:08.90>\n\
[00:10.00]<00:10.00>漢<00:10.50>字<00:11.00>\n";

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

fn session() -> Session {
    let calls = NoCalls;
    let host = Host::new(std::iter::empty(), &calls);
    let o = open_lyrics(
        &host,
        &Settings::default(),
        &OpenRequest {
            bytes: TEXT.as_bytes().to_vec(),
            ext: "lrc".into(),
            ..OpenRequest::default()
        },
    )
    .unwrap();
    let mut s = Session::from_opened(o, TEXT.as_bytes().to_vec());
    for r in [
        TrackRole::Translation,
        TrackRole::Simultaneous,
        TrackRole::Romanization,
    ] {
        s.add_track(&spec(r)).unwrap();
    }
    s
}

/// 一行的時間：行頭、行尾、每個單位（id → 開始、結束）。
type LineTimes = (Option<Ms>, Option<Ms>, Vec<(Id, Option<Ms>, Option<Ms>)>);

fn line_times(l: &Line) -> LineTimes {
    (
        l.start,
        l.end,
        l.words.iter().map(|w| (w.id, w.start, w.end)).collect(),
    )
}

fn reading_times(l: &Line) -> usize {
    l.words
        .iter()
        .flat_map(|w| w.readings.iter())
        .flat_map(|r| r.segments.iter())
        .filter(|s| s.start.is_some())
        .count()
        + usize::from(l.reading_end.is_some())
        + l.reading_unaligned.as_ref().map_or(0, |r| {
            r.segments.iter().filter(|s| s.start.is_some()).count()
        })
}

/// 每一行：（所在軌、行）。
fn lines(d: &Document) -> BTreeMap<Id, (Id, TrackRole, Line)> {
    d.tracks
        .iter()
        .flat_map(|t| t.lines.iter().map(|l| (l.id, (t.id, t.role, l.clone()))))
        .collect()
}

fn normalized(d: &Document) -> Document {
    let mut d = d.clone();
    d.next_id = Id::new(1).unwrap();
    d
}

#[derive(Clone, Debug)]
struct Op {
    row: usize,
    len: usize,
    target: usize,
    delete_mask: u8,
    /// 搬完之後對一條同時歌詞軌重新對齊；值是取消勾選的遮罩
    realign: Option<u8>,
}

fn op() -> impl Strategy<Value = Op> {
    (
        0usize..40,
        0usize..4,
        0usize..5,
        any::<u8>(),
        prop::option::of(any::<u8>()),
    )
        .prop_map(|(row, len, target, delete_mask, realign)| Op {
            row,
            len,
            target,
            delete_mask,
            realign,
        })
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, ..ProptestConfig::default() })]

    #[test]
    fn times_stay_readings_go_only_when_listed_and_undo_restores(ops in prop::collection::vec(op(), 1..20)) {
        let mut s = session();
        let mut states: Vec<Document> = vec![normalized(s.document())];
        let mut steps = 0usize;
        for o in ops {
            if s.row_count() == 0 {
                break;
            }
            let Some(v) = s.row_view(o.row % s.row_count()) else { continue };
            let t = s.document().tracks.iter().find(|t| t.id == v.track).unwrap();
            let k = t.lines.iter().position(|l| l.id == v.line).unwrap();
            let to = (k + o.len).min(t.lines.len() - 1);
            let to_id = t.lines[to].id;
            s.select(Selection {
                line: Some((v.track, to_id)),
                station: Station::Head,
                anchor: (to != k).then_some((v.line, Station::Head)),
            });
            let mut targets: Vec<MoveTarget> = s
                .document()
                .tracks
                .iter()
                .filter(|x| x.id != v.track)
                .map(|x| MoveTarget::Track(x.id))
                .collect();
            targets.push(MoveTarget::New(spec(TrackRole::Simultaneous)));
            let target = targets[o.target % targets.len()].clone();
            let Ok(plan) = s.move_plan(&target, &[]) else { continue };
            // 配對行改不過去的：照遮罩選刪除
            let delete: Vec<Id> = plan
                .orphans
                .iter()
                .enumerate()
                .filter(|(i, _)| o.delete_mask & (1 << (i % 8)) != 0)
                .map(|(_, x)| x.line)
                .collect();
            let plan = s.move_plan(&target, &delete).unwrap();
            prop_assert_eq!(
                plan.needs_review,
                !plan.orphans.is_empty() || plan.moved.iter().any(|m| m.readings_touched)
            );
            let before = lines(s.document());
            s.move_commit(plan.revision).unwrap();
            steps += 1;
            let after = lines(s.document());
            let d = s.document();
            let dst = d.tracks.iter().find(|x| x.id == plan.target).unwrap();
            let deleted: BTreeSet<Id> = plan.orphans.iter().filter(|x| x.delete).map(|x| x.line).collect();
            prop_assert_eq!(&deleted, &delete.iter().copied().collect::<BTreeSet<Id>>());
            let moved: BTreeMap<Id, _> = plan.moved.iter().map(|m| (m.line, m)).collect();
            for (id, (track, _, bl)) in &before {
                let Some((at, role, al)) = after.get(id) else {
                    // 不見的只有選了刪除的配對行
                    prop_assert!(deleted.contains(id), "line {id:?} vanished");
                    continue;
                };
                prop_assert!(!deleted.contains(id));
                // 時間與文字都留著
                prop_assert_eq!(line_times(bl), line_times(al));
                let bt: String = bl.words.iter().map(|w| w.text.as_str()).collect();
                let atx: String = al.words.iter().map(|w| w.text.as_str()).collect();
                prop_assert_eq!(bt, atx);
                if let Some(m) = moved.get(id) {
                    prop_assert_eq!(*at, plan.target);
                    prop_assert_eq!(al.pair, m.pair);
                    if matches!(role, TrackRole::Translation | TrackRole::Romanization) {
                        prop_assert_eq!(reading_times(al), 0);
                        prop_assert_eq!(m.reading_times, reading_times(bl));
                    } else {
                        prop_assert_eq!(m.reading_times, 0);
                        prop_assert_eq!(
                            &bl.words.iter().map(|w| w.readings.clone()).collect::<Vec<_>>(),
                            &al.words.iter().map(|w| w.readings.clone()).collect::<Vec<_>>()
                        );
                    }
                } else {
                    prop_assert_eq!(at, track);
                    prop_assert_eq!(reading_times(bl), reading_times(al));
                }
            }
            // 配對只指向主軌的歌詞行；主軌的行沒有配對；搬過去的行不會兩行配到同一行，也不和目標軌原有的撞
            let main = d.main_track().unwrap();
            let main_lines: BTreeSet<Id> = main
                .lines
                .iter()
                .filter(|l| l.kind == LineKind::Lyric)
                .map(|l| l.id)
                .collect();
            for t in &d.tracks {
                for l in &t.lines {
                    if t.role == TrackRole::Main {
                        prop_assert!(l.pair.is_none());
                    } else if let Some(p) = l.pair {
                        prop_assert!(main_lines.contains(&p), "dangling pair {p:?}");
                    }
                }
            }
            let mut seen = BTreeSet::new();
            for l in dst.lines.iter().filter(|l| moved.contains_key(&l.id)) {
                if let Some(p) = l.pair {
                    prop_assert!(seen.insert(p), "two moved lines paired to {p:?}");
                    let others = dst
                        .lines
                        .iter()
                        .filter(|x| x.id != l.id && x.pair == Some(p))
                        .count();
                    prop_assert_eq!(others, 0);
                }
            }
            prop_assert!(
                karastella_core::validate::check_structure(d)
                    .iter()
                    .all(|x| x.severity != karastella_core::diag::Severity::Error)
            );
            states.push(normalized(d));
            if let Some(mask) = o.realign {
                realign_step(&mut s, mask, &mut states, &mut steps)?;
            }
        }
        // 全部復原、全部重做
        saved::check(&s).map_err(TestCaseError::fail)?;
        for i in (0..steps).rev() {
            s.undo().unwrap();
            prop_assert_eq!(&normalized(s.document()), &states[i]);
        }
        for state in states.iter().skip(1) {
            s.redo().unwrap();
            prop_assert_eq!(&normalized(s.document()), state);
        }
    }
}

fn own_start(l: &Line) -> Option<Ms> {
    l.start.or_else(|| l.words.iter().find_map(|w| w.start))
}

/// 對第一條有行的同時歌詞軌重新對齊（`mask` 的位元＝取消勾選第幾列），檢查後套用。
fn realign_step(
    s: &mut Session,
    mask: u8,
    states: &mut Vec<Document>,
    steps: &mut usize,
) -> Result<(), TestCaseError> {
    let Some(t) = s
        .document()
        .tracks
        .iter()
        .find(|t| t.role == TrackRole::Simultaneous && !t.lines.is_empty())
    else {
        return Ok(());
    };
    let (tid, first) = (t.id, t.lines[0].id);
    s.select(Selection {
        line: Some((tid, first)),
        station: Station::Head,
        anchor: None,
    });
    let Ok(plan) = s.realign_plan(None, &[]) else {
        return Ok(());
    };
    let keep: Vec<Id> = plan
        .items
        .iter()
        .enumerate()
        .filter(|(i, _)| mask & (1 << (i % 8)) != 0)
        .map(|(_, x)| x.line)
        .collect();
    let Ok(plan) = s.realign_plan(None, &keep) else {
        return Ok(());
    };
    let before = lines(s.document());
    s.realign_commit(plan.revision).unwrap();
    *steps += 1;
    let d = s.document();
    let after = lines(d);
    prop_assert_eq!(before.len(), after.len());
    let items: BTreeMap<Id, _> = plan.items.iter().map(|x| (x.line, x)).collect();
    let main = d.main_track().unwrap();
    let candidates: BTreeSet<Id> = main
        .lines
        .iter()
        .filter(|l| l.kind == LineKind::Lyric && !l.words.is_empty())
        .map(|l| l.id)
        .collect();
    for (id, (track, _, bl)) in &before {
        let (at, _, al) = &after[id];
        prop_assert_eq!(at, track);
        // 時間一個都不動
        prop_assert_eq!(line_times(bl), line_times(al));
        if *track != tid {
            prop_assert_eq!(bl.pair, al.pair);
            continue;
        }
        let kept = keep.contains(id);
        if own_start(bl).is_none() || kept {
            prop_assert_eq!(bl.pair, al.pair);
        }
        match items.get(id) {
            Some(x) => {
                prop_assert_eq!(x.new, al.pair);
                prop_assert_eq!(x.old, bl.pair);
                prop_assert_eq!(x.kept, kept);
            }
            None => prop_assert_eq!(bl.pair, al.pair),
        }
        if own_start(bl).is_some()
            && !kept
            && al.pair != bl.pair
            && let Some(p) = al.pair
        {
            prop_assert!(candidates.contains(&p));
        }
    }
    // 同一條軌上一行主歌詞最多對到一行（這條軌原本就重複的不算：只看這次重配的行）
    let t = d.tracks.iter().find(|t| t.id == tid).unwrap();
    for x in plan.items.iter().filter(|x| !x.kept) {
        if let Some(p) = x.new {
            let n = t.lines.iter().filter(|l| l.pair == Some(p)).count();
            prop_assert_eq!(n, 1, "main line {:?} paired twice", p);
        }
    }
    states.push(normalized(d));
    Ok(())
}

/// 隨機的主歌詞：(開始, 長度, 有沒有結束的標籤)；None＝沒有時間的行。
fn lrc(lines: &[Option<(u32, u32, bool)>]) -> String {
    let tag = |ms: u32| {
        format!(
            "{:02}:{:02}.{:02}",
            ms / 60_000,
            ms / 1000 % 60,
            ms % 1000 / 10
        )
    };
    let mut out = String::new();
    for (i, l) in lines.iter().enumerate() {
        match l {
            Some((a, d, end)) => {
                let a = a * 10;
                if *end {
                    out += &format!("[{}]<{}>l{i}<{}>\n", tag(a), tag(a), tag(a + d * 10));
                } else {
                    out += &format!("[{}]l{i}\n", tag(a));
                }
            }
            None => out += &format!("u{i}\n"),
        }
    }
    out
}

fn open_text(text: &str) -> Session {
    let calls = NoCalls;
    let host = Host::new(std::iter::empty(), &calls);
    let o = open_lyrics(
        &host,
        &Settings::default(),
        &OpenRequest {
            bytes: text.as_bytes().to_vec(),
            ext: "lrc".into(),
            ..OpenRequest::default()
        },
    )
    .unwrap();
    Session::from_opened(o, text.as_bytes().to_vec())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 400, ..ProptestConfig::default() })]

    #[test]
    fn realign_keeps_times_and_pairs_one_to_one(
        main in prop::collection::vec(prop::option::weighted(0.85, (0u32..2000, 10u32..400, any::<bool>())), 4..18),
        picks in prop::collection::vec((0usize..40, 0usize..3), 1..6),
        scramble in prop::collection::vec((0usize..40, prop::option::of(0usize..40)), 0..8),
        masks in prop::collection::vec(any::<u8>(), 1..4),
    ) {
        let mut sorted: Vec<_> = main.clone();
        sorted.sort_by_key(|l| l.map(|(a, _, _)| a));
        let mut s = open_text(&lrc(&sorted));
        let mut states: Vec<Document> = vec![normalized(s.document())];
        let mut steps = 0usize;
        let main_track = s.document().tracks[0].id;
        let mut sim: Option<Id> = None;
        // 主歌詞的幾段搬到同一條同時歌詞軌
        for (row, len) in picks {
            let t = s.document().main_track().unwrap();
            if t.lines.len() < 2 {
                break;
            }
            let k = row % t.lines.len();
            let to = (k + len).min(t.lines.len() - 1);
            let (from_id, to_id) = (t.lines[k].id, t.lines[to].id);
            s.select(Selection {
                line: Some((main_track, to_id)),
                station: Station::Head,
                anchor: (to != k).then_some((from_id, Station::Head)),
            });
            let target = match sim {
                Some(id) => MoveTarget::Track(id),
                None => MoveTarget::New(spec(TrackRole::Simultaneous)),
            };
            let Ok(plan) = s.move_plan(&target, &[]) else { continue };
            sim = Some(plan.target);
            s.move_commit(plan.revision).unwrap();
            steps += 1;
            states.push(normalized(s.document()));
        }
        let Some(sim) = sim else { return Ok(()) };
        // 用配對到行把配對打亂
        for (li, target) in scramble {
            let t = s.document().tracks.iter().find(|t| t.id == sim).unwrap();
            let m = s.document().main_track().unwrap();
            if t.lines.is_empty() {
                break;
            }
            let line = t.lines[li % t.lines.len()].id;
            let target = target.and_then(|i| {
                let c: Vec<Id> = m.lines.iter().filter(|l| l.kind == LineKind::Lyric).map(|l| l.id).collect();
                (!c.is_empty()).then(|| c[i % c.len()])
            });
            s.select(Selection { line: Some((sim, line)), station: Station::Head, anchor: None });
            if s.pair_to(target).is_ok() {
                steps += 1;
                states.push(normalized(s.document()));
            }
        }
        for mask in masks {
            realign_step(&mut s, mask, &mut states, &mut steps)?;
        }
        saved::check(&s).map_err(TestCaseError::fail)?;
        for i in (0..steps).rev() {
            s.undo().unwrap();
            prop_assert_eq!(&normalized(s.document()), &states[i]);
        }
        for state in states.iter().skip(1) {
            s.redo().unwrap();
            prop_assert_eq!(&normalized(s.document()), state);
        }
    }
}
