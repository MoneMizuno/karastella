//! 切分編輯的性質（design/tap-flow §8）：
//! - 時間只會留著或丟失，不會跑到別的字上：開始用單位 id 與起點字追蹤，明寫的結束用終點字追蹤；丟失清單和實際一致。
//! - 原地改字：開始只會留在同一個 id 上、值不變；「保留這個時間」照勾選；文字就是你打的。
//! - 整理工具：不排序（每個單位的文字不變）；停留字元補完既有的時間一個都不動、補的時間夾在前後之間。
//! - 剪下、複製、貼上：貼上後 id 不重複，貼上的文字照原樣出現；全部取代後找不到原本的字（取代成不含它的字時）。
//! - 文字面板：套用後面板的文字就是打的；沒變的行（照順序配對）時間不動。
//! - 讀音跟著切分與改字走：每一步之後結構規則（讀音的範圍、跨單位的讀音、id）沒有錯誤。
//! - 影響預覽＝套用結果：切分類的每一行套用後就是預覽的「改後」；整理工具每一處照預覽寫的值落到文件上
//!   （選擇是隨機的組合）。
//! - 讀音：重切、合併、分割前後「讀音文字＋它蓋到的字」一份不少、不跑到別的字上；改字只會少（親文字被改到的丟掉）。
//! - 全部做完之後：存成專案再開一模一樣；寫成每一種內建格式再讀回來語意相同（`saved`）。
//! - 隨機的切分與時間動作做完 → 全部復原 → 全部重做，每一步的文件都相同（`next_id` 只增不減、不進修補，比的時候不算它）。
//!
//! 文件是合成的（自己造的假名與英文，不是歌詞）。
#![allow(clippy::unwrap_used)]

mod saved;

use std::collections::BTreeMap;
use std::ops::Range;

use karastella_core::edit::actions::TimeAction;
use karastella_core::edit::open::{OpenRequest, open_lyrics};
use karastella_core::edit::selection::{Selection, Station};
use karastella_core::edit::session::{
    CrossChoice, FindOptions, FindScope, Fix, LineAction, Move, SegAction, SegPlan, Session,
    StallOptions, TidyKind, TidyScope, TransformOp, TransformParts, TransformScope,
};
use karastella_core::ir::{Document, Id, Line, Ms};
use karastella_core::plugins::host::{Host, NoCalls};
use karastella_core::segment::{self, Rules};
use karastella_core::settings::Settings;
use proptest::prelude::*;

const TEXT: &str = "@Ruby1=漢字,かんじ\n\
@Ruby2=明日,あ[00:11.30]した\n\
[00:01.00]<00:01.00>な<00:01.20>っ<00:01.40>た、<00:01.80>「き<00:02.00>ゃ」<00:02.30>ー<00:02.60>\n\
[00:03.00]こんにちは、World!\n\
[00:05.00]<00:05.00>Let's<00:05.50> go<00:05.80>！<00:06.00>\n\
[00:07.00]<00:07.00>スー<00:07.30>パー<00:07.60>ティー<00:08.00>\n\
[00:09.00]か\u{3099}きくけこ\n\
[00:10.00]<00:10.00>漢<00:10.40>字<00:10.80>です<00:11.00>\n\
[00:11.00]<00:11.00>明<00:11.40>日<00:11.80>\n";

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
    Session::from_opened(o, TEXT.as_bytes().to_vec())
}

#[derive(Clone, Debug)]
enum Op {
    Merge(usize, usize),
    MergePrev(usize, usize),
    Split(usize, usize, usize),
    Reseg(usize, bool),
    ResegAll(bool),
    Nudge(usize, usize, i64),
    /// 改字：（列, 位置, 0 插入／1 刪除／2 替換, 字, 取消保留）
    Edit(usize, usize, u8, usize, bool),
    /// 行的指令：（列, 單位, 0 在上方插入／1 在下方插入／2 分割／3 合併／4 刪除）
    Line(usize, usize, u8),
    /// 範圍：（列, 單位, 延伸幾步, 方向 0←1→2↑3↓, 0 均分只補／1 均分覆寫／2 清除／3 合併）
    Range(usize, usize, u8, u8, u8),
    /// 整段平移或比例縮放：（列, 單位, 0 選取／1 本行／2 全曲, 位移或比例的千分之一, 縮放？）
    Transform(usize, usize, u8, i64, bool),
    /// 整理：（列, 單位, 0 行頭對齊／1 零間隔／2 逆序／3 停留字元補完（全曲）／4 停留字元補完（選取）／5 全曲偏移, 選擇的種子）
    Tidy(usize, usize, u8, u8),
    /// 剪貼簿：（列, 單位, 延伸幾步, 貼到第幾列, 0 複製貼上／1 剪下貼上）
    Clip(usize, usize, u8, usize, u8),
    /// 全部取代：（找的字, 換成的字）
    Replace(usize, usize),
    /// 文字面板：（0 刪一行／1 複製一行／2 搬一行到最後／3 改一行的一個字／4 加一行, 第幾行, 字）
    Text(u8, usize, usize),
}

/// 改字用的字：假名、促音、長音、標點、開括號、英文、空白
const ALPHABET: [&str; 8] = ["か", "き", "っ", "ー", "、", "「", "A", " "];

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        (0usize..5, 0usize..8).prop_map(|(r, u)| Op::Merge(r, u)),
        (0usize..5, 0usize..8).prop_map(|(r, u)| Op::MergePrev(r, u)),
        (0usize..5, 0usize..8, 0usize..6).prop_map(|(r, u, k)| Op::Split(r, u, k)),
        (0usize..5, any::<bool>()).prop_map(|(r, m)| Op::Reseg(r, m)),
        any::<bool>().prop_map(Op::ResegAll),
        (0usize..5, 0usize..8, -30i64..30).prop_map(|(r, u, d)| Op::Nudge(r, u, d)),
        (0usize..5, 0usize..12, 0u8..3, 0usize..8, any::<bool>())
            .prop_map(|(r, at, k, c, d)| Op::Edit(r, at, k, c, d)),
        (0usize..8, 0usize..8, 0u8..14).prop_map(|(r, u, k)| Op::Line(r, u, k)),
        (0usize..8, 0usize..8, 1u8..5, 0u8..4, 0u8..4)
            .prop_map(|(r, u, n, d, k)| Op::Range(r, u, n, d, k)),
        (0usize..8, 0usize..8, 0u8..3, -900i64..900, any::<bool>())
            .prop_map(|(r, u, sc, v, z)| Op::Transform(r, u, sc, v, z)),
        (0usize..8, 0usize..8, 0u8..6, any::<u8>()).prop_map(|(r, u, k, c)| Op::Tidy(r, u, k, c)),
        (0usize..8, 0usize..8, 0u8..3, 0usize..8, 0u8..2)
            .prop_map(|(r, u, n, p, k)| Op::Clip(r, u, n, p, k)),
        (0usize..8, 0usize..8).prop_map(|(a, b)| Op::Replace(a, b)),
        (0u8..5, 0usize..8, 0usize..8).prop_map(|(k, i, c)| Op::Text(k, i, c)),
    ]
}

fn ranges(line: &Line) -> Vec<Range<usize>> {
    let mut at = 0;
    line.words
        .iter()
        .map(|w| {
            let r = at..at + w.text.len();
            at = r.end;
            r
        })
        .collect()
}

/// 每個開始（id → (起點字的位置, 值)）與每個明寫的結束（終點字的位置 → 值）。
fn times(line: &Line) -> (BTreeMap<Id, (usize, Ms)>, BTreeMap<usize, Ms>) {
    let text: String = line.words.iter().map(|w| w.text.as_str()).collect();
    let r = ranges(line);
    let a = segment::anchors(&text, &r);
    let mut starts = BTreeMap::new();
    let mut ends = BTreeMap::new();
    for (w, (s, e)) in line.words.iter().zip(a) {
        if let Some(v) = w.start {
            starts.insert(w.id, (s, v));
        }
        if let Some(v) = w.end {
            ends.insert(e, v);
        }
    }
    (starts, ends)
}

/// 一行裡每份讀音：（讀音文字, 它蓋到的字）。
fn readings_of(line: &Line) -> Vec<(String, String)> {
    let chars: Vec<char> = line.words.iter().flat_map(|w| w.text.chars()).collect();
    let mut at = Vec::new();
    let mut n = 0;
    for w in &line.words {
        at.push(n);
        n += w.text.chars().count();
    }
    at.push(n);
    let mut out = Vec::new();
    for (k, w) in line.words.iter().enumerate() {
        for r in &w.readings {
            let span = usize::try_from(r.span.max(1)).unwrap();
            let last = (k + span - 1).min(line.words.len() - 1);
            let (a, b) = match r.base {
                Some(b) => (at[k] + b.from as usize, at[last] + b.to as usize),
                None => (at[k], at[last + 1]),
            };
            out.push((
                r.text.clone(),
                chars[a..b.min(chars.len())].iter().collect(),
            ));
        }
    }
    out.sort();
    out
}

/// 套用後文件裡的每一行就是預覽的「改後」。
fn check_applied(s: &Session, plan: &SegPlan) -> Result<(), TestCaseError> {
    for c in &plan.changes {
        let t = s
            .document()
            .tracks
            .iter()
            .find(|t| t.id == c.track)
            .unwrap();
        let l = t.lines.iter().find(|l| l.id == c.before.id).unwrap();
        prop_assert_eq!(l, &c.after);
    }
    Ok(())
}

/// 試算的每一行：時間沒有跑到別的字上、丟失清單和實際一致、文字沒變。
fn check_plan(plan: &SegPlan) -> Result<(), TestCaseError> {
    for c in &plan.changes {
        // 讀音：一份不少、不跑到別的字上
        prop_assert_eq!(readings_of(&c.before), readings_of(&c.after));
        let before: String = c.before.words.iter().map(|w| w.text.as_str()).collect();
        let after: String = c.after.words.iter().map(|w| w.text.as_str()).collect();
        prop_assert_eq!(&before, &after);
        let (s0, e0) = times(&c.before);
        let (s1, e1) = times(&c.after);
        // 新的開始一定是原本同一個 id、同一個起點字、同一個值
        for (id, x) in &s1 {
            prop_assert_eq!(s0.get(id), Some(x));
        }
        for (pos, v) in &e1 {
            prop_assert_eq!(e0.get(pos), Some(v));
        }
        // 沒留下來的就在丟失清單裡，清單裡的就是沒留下來的
        let lost_starts: Vec<(Id, Ms)> = s0
            .iter()
            .filter(|(id, _)| !s1.contains_key(id))
            .map(|(id, (_, v))| (*id, *v))
            .collect();
        let mut listed: Vec<(Id, Ms)> = c
            .losses
            .iter()
            .filter(|l| !l.end)
            .map(|l| (l.word, l.value))
            .collect();
        listed.sort();
        prop_assert_eq!(lost_starts, listed);
        let lost_ends = e0.keys().filter(|p| !e1.contains_key(p)).count();
        prop_assert_eq!(lost_ends, c.losses.iter().filter(|l| l.end).count());
        // id 不重複
        let mut ids: Vec<Id> = c.after.words.iter().map(|w| w.id).collect();
        ids.sort();
        ids.dedup();
        prop_assert_eq!(ids.len(), c.after.words.len());
    }
    Ok(())
}

/// 改字的試算：文字就是打的、開始只留在同一個 id 上、結束的值是原本有的、丟失清單一致、勾選照 `drop`。
fn check_edit(plan: &SegPlan, want: &str, drop: &[Id]) -> Result<(), TestCaseError> {
    let c = &plan.changes[0];
    // 讀音只會少（親文字被改到的丟掉、列出），留下來的蓋到的字不變
    let before_r = readings_of(&c.before);
    let after_r = readings_of(&c.after);
    for x in &after_r {
        prop_assert!(before_r.contains(x), "{:?} not in {:?}", x, before_r);
    }
    prop_assert_eq!(before_r.len(), after_r.len() + c.readings_lost.len());
    let after: String = c.after.words.iter().map(|w| w.text.as_str()).collect();
    prop_assert_eq!(after.as_str(), want);
    let old: BTreeMap<Id, Ms> = c
        .before
        .words
        .iter()
        .filter_map(|w| w.start.map(|v| (w.id, v)))
        .collect();
    let new: BTreeMap<Id, Ms> = c
        .after
        .words
        .iter()
        .filter_map(|w| w.start.map(|v| (w.id, v)))
        .collect();
    for (id, v) in &new {
        prop_assert_eq!(old.get(id), Some(v));
        prop_assert!(!drop.contains(id));
    }
    let mut lost: Vec<(Id, Ms)> = old
        .iter()
        .filter(|(id, _)| !new.contains_key(id))
        .map(|(a, b)| (*a, *b))
        .collect();
    lost.sort();
    let mut listed: Vec<(Id, Ms)> = c
        .losses
        .iter()
        .filter(|l| !l.end)
        .map(|l| (l.word, l.value))
        .collect();
    listed.sort();
    prop_assert_eq!(lost, listed);
    let old_ends = c.before.words.iter().filter(|w| w.end.is_some()).count();
    let new_ends: Vec<Ms> = c.after.words.iter().filter_map(|w| w.end).collect();
    for v in &new_ends {
        prop_assert!(c.before.words.iter().any(|w| w.end == Some(*v)));
    }
    prop_assert_eq!(
        old_ends - new_ends.len(),
        c.losses.iter().filter(|l| l.end).count()
    );
    for ch in &c.choices {
        prop_assert_eq!(ch.keep, !drop.contains(&ch.word));
    }
    let mut ids: Vec<Id> = c.after.words.iter().map(|w| w.id).collect();
    ids.sort();
    ids.dedup();
    prop_assert_eq!(ids.len(), c.after.words.len());
    prop_assert!(c.after.words.iter().all(|w| !w.text.is_empty()));
    Ok(())
}

/// 結構規則沒有錯誤（讀音的範圍、跨單位的讀音、id；ir-reference §6.1）。
fn no_structure_errors(d: &Document) -> bool {
    karastella_core::validate::check_structure(d)
        .iter()
        .all(|x| x.severity != karastella_core::diag::Severity::Error)
}

fn normalized(d: &Document) -> Document {
    let mut d = d.clone();
    d.next_id = Id::new(1).unwrap();
    d
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, ..ProptestConfig::default() })]

    #[test]
    fn times_stay_or_are_listed_and_undo_restores(ops in prop::collection::vec(op(), 1..30)) {
        let rules = Rules::default();
        let mut s = session();
        let mut states: Vec<Document> = vec![normalized(s.document())];
        let mut max_id = s.document().next_id.get();
        for o in ops {
            let row = match o {
                Op::Merge(r, _) | Op::MergePrev(r, _) | Op::Split(r, _, _) | Op::Reseg(r, _) | Op::Nudge(r, _, _)
                | Op::Edit(r, ..)
                | Op::Line(r, ..)
                | Op::Range(r, ..)
                | Op::Transform(r, ..)
                | Op::Tidy(r, ..)
                | Op::Clip(r, ..) => r,
                Op::ResegAll(_) | Op::Replace(..) | Op::Text(..) => 0,
            };
            // 剪下可能把每一行都刪掉
            if s.row_count() == 0 {
                continue;
            }
            let Some(v) = s.row_view(row % s.row_count()) else { continue };
            let n = s.document().tracks.iter().find(|t| t.id == v.track).unwrap()
                .lines.iter().find(|l| l.id == v.line).unwrap().words.len();
            let unit = match o {
                Op::Merge(_, u) | Op::MergePrev(_, u) | Op::Split(_, u, _) | Op::Nudge(_, u, _) | Op::Line(_, u, _) | Op::Range(_, u, ..) | Op::Transform(_, u, ..) | Op::Tidy(_, u, ..) | Op::Clip(_, u, ..) => u,
                _ => 0,
            };
            let st = if n == 0 { Station::Head } else { Station::Unit(unit % n) };
            s.select(Selection::at(v.track, v.line, st));
            let action = match o {
                Op::Text(k, i, c) => {
                    let before = s.panel_text();
                    let mut lines: Vec<String> = if before.is_empty() { Vec::new() } else { before.split('\n').map(str::to_owned).collect() };
                    let n = lines.len();
                    match k {
                        0 if n > 0 => { lines.remove(i % n); }
                        1 if n > 0 => { let l = lines[i % n].clone(); lines.insert(i % n, l); }
                        2 if n > 0 => { let l = lines.remove(i % n); lines.push(l); }
                        3 if n > 0 => { let l = &mut lines[i % n]; l.push_str(ALPHABET[c]); }
                        _ => lines.push(ALPHABET[c].to_owned()),
                    }
                    let want = lines.join("\n");
                    // 沒變的行：時間照順序留著
                    let main_before: Vec<(String, Option<Ms>)> = s.document().main_track().unwrap().lines.iter()
                        .map(|l| (l.words.iter().map(|w| w.text.as_str()).collect(), l.start)).collect();
                    let Ok(plan) = s.text_plan(&want, &[], &[], &rules) else { continue };
                    s.text_commit(plan.revision).unwrap();
                    prop_assert_eq!(s.panel_text(), want);
                    let main_after: Vec<(String, Option<Ms>)> = s.document().main_track().unwrap().lines.iter()
                        .map(|l| (l.words.iter().map(|w| w.text.as_str()).collect(), l.start)).collect();
                    // 沒刪掉的、文字沒變的舊行：在新的裡找得到同樣的（文字, 開始）
                    if k == 4 {
                        for x in &main_before {
                            prop_assert!(main_after.contains(x));
                        }
                    }
                    prop_assert!(s.document().next_id.get() >= max_id);
                    max_id = s.document().next_id.get();
                    states.push(normalized(s.document()));
                    continue;
                }
                Op::Replace(a, b) => {
                    let (q, r) = (ALPHABET[a], ALPHABET[b]);
                    let opts = FindOptions { case_sensitive: true, width_insensitive: false, scope: FindScope::All };
                    let edits: Vec<(Id, Id, String)> = s.replace_all_texts(q, r, &opts).into_iter().map(|e| (e.0, e.1, e.2)).collect();
                    let readings = s.replace_all_readings(q, r, &opts);
                    let Ok(plan) = s.seg_plan(SegAction::EditLines { edits, readings, drop: Vec::new() }, &rules) else { continue };
                    s.seg_commit(plan.revision).unwrap();
                    check_applied(&s, &plan)?;
                    if !r.contains(q) {
                        let text_only = FindOptions { scope: FindScope::Main, ..opts };
                        prop_assert!(s.find_all(q, &text_only).is_empty());
                    }
                    prop_assert!(s.document().next_id.get() >= max_id);
                    max_id = s.document().next_id.get();
                    states.push(normalized(s.document()));
                    continue;
                }
                Op::Clip(_, _, n, p, k) => {
                    for _ in 0..n {
                        s.extend_selection(Move::Down);
                    }
                    let Some(clip) = s.copy_clip() else { continue };
                    if k == 1 {
                        // 剪下：單位用原地改字拿掉，整行用刪除行
                        let ok = match s.cut_text() {
                            Some(text) => s.seg_plan(SegAction::EditText { text, drop: Vec::new() }, &rules).map(|pl| s.seg_commit(pl.revision).is_ok()).unwrap_or(false),
                            None => s.line_plan(LineAction::Delete).map(|pl| s.line_commit(pl.revision).is_ok()).unwrap_or(false),
                        };
                        if ok {
                            states.push(normalized(s.document()));
                            max_id = max_id.max(s.document().next_id.get());
                        }
                        if s.row_count() == 0 {
                            continue;
                        }
                    }
                    let Some(dest) = s.row_view(p % s.row_count()) else { continue };
                    s.select(Selection::at(dest.track, dest.line, Station::Head));
                    let Ok(plan) = s.paste_plan(Some(&clip.json), None, &rules) else { continue };
                    s.line_commit(plan.revision).unwrap();
                    let mut ids = std::collections::BTreeSet::new();
                    for t in &s.document().tracks {
                        for l in &t.lines {
                            prop_assert!(ids.insert(l.id));
                            for w in &l.words {
                                prop_assert!(ids.insert(w.id));
                            }
                        }
                    }
                    if clip.words == 0 {
                        // 貼上的每一行都在
                        let all: Vec<String> = s.document().tracks.iter().flat_map(|t| t.lines.iter())
                            .map(|l| l.words.iter().map(|w| w.text.as_str()).collect()).collect();
                        for line in clip.text.split('\n') {
                            prop_assert!(all.iter().any(|x| x == line));
                        }
                    }
                    prop_assert!(s.document().next_id.get() >= max_id);
                    max_id = s.document().next_id.get();
                    states.push(normalized(s.document()));
                    continue;
                }
                Op::Tidy(_, _, k, c) => {
                    if k == 5 {
                        let new = i64::from(c) * 10 - 1280;
                        if s.set_offset(new).is_ok() {
                            states.push(normalized(s.document()));
                        }
                        continue;
                    }
                    let kind = [TidyKind::AlignHeads, TidyKind::ZeroGap, TidyKind::Order, TidyKind::StallFill, TidyKind::StallFill][usize::from(k)];
                    let scope = if k == 4 { TidyScope::Selection } else { TidyScope::All };
                    let opts = StallOptions { sokuon: c % 2 == 0, ..StallOptions::default() };
                    let Ok(first) = s.tidy_plan(kind, scope, &[], opts, None) else { continue };
                    let choices: Vec<Fix> = (0..first.items.len()).map(|i| {
                        let n = usize::from(c) + i;
                        if kind == TidyKind::Order {
                            [Fix::This, Fix::Prev, Fix::Clear, Fix::Skip][n % 4]
                        } else if n % 3 == 0 { Fix::Skip } else { Fix::Apply }
                    }).collect();
                    let Ok(plan) = s.tidy_plan(kind, scope, &choices, opts, None) else { continue };
                    prop_assert_eq!(plan.items.len(), first.items.len());
                    let before = s.document().clone();
                    if s.tidy_commit(plan.revision).is_err() {
                        prop_assert_eq!(plan.changes, 0);
                        continue;
                    }
                    // 影響預覽＝套用結果：每一處照預覽寫的值（有效時間）落到那一行
                    let off = i64::from(s.document().meta.offset.as_ref().map_or(0, |o| o.ms.get()));
                    for it in plan.items.iter().filter(|x| x.choice == Fix::Apply) {
                        let Some(to) = it.to else { continue };
                        let t = s.document().tracks.iter().find(|t| t.id == it.track).unwrap();
                        let l = t.lines.iter().find(|l| l.id == it.line).unwrap();
                        let stored: Vec<i64> = std::iter::once(l.start)
                            .chain(l.words.iter().map(|w| w.start))
                            .chain(l.words.iter().flat_map(|w| w.readings.iter().flat_map(|r| r.segments.iter().map(|g| g.start))))
                            .flatten()
                            .map(|m| i64::from(m.get()) + off)
                            .collect();
                        prop_assert!(stored.contains(&to), "{:?} {:?} {:?}", kind, to, stored);
                    }
                    for (bt, at) in before.tracks.iter().zip(&s.document().tracks) {
                        for bl in &bt.lines {
                            let al = at.lines.iter().find(|l| l.id == bl.id).unwrap();
                            let bx: String = bl.words.iter().map(|w| w.text.as_str()).collect();
                            let ax: String = al.words.iter().map(|w| w.text.as_str()).collect();
                            prop_assert_eq!(bx, ax);
                            if kind == TidyKind::StallFill {
                                // 既有的時間一個都不動；補的時間比前一個單位晚、比後一個早
                                prop_assert_eq!(bl.start, al.start);
                                prop_assert_eq!(bl.end, al.end);
                                for w in &bl.words {
                                    let n = al.words.iter().find(|x| x.id == w.id).unwrap();
                                    if w.start.is_some() {
                                        prop_assert_eq!(w.start, n.start);
                                    }
                                    prop_assert_eq!(w.end, n.end);
                                    prop_assert_eq!(&w.readings, &n.readings);
                                }
                                for (i, w) in al.words.iter().enumerate() {
                                    // 補的：新的單位，或原本沒有時間、自成一個單位的停留字元段
                                    if bl.words.iter().any(|x| x.id == w.id && x.start == w.start) {
                                        continue;
                                    }
                                    let v = w.start.unwrap();
                                    if let Some(p) = al.words[..i].iter().rev().find_map(|x| x.start) {
                                        prop_assert!(v > p);
                                    }
                                    if let Some(q) = al.words[i + 1..].iter().find_map(|x| x.start) {
                                        prop_assert!(v < q);
                                    }
                                }
                            } else {
                                // 不排序：每個單位的 id 與文字不變
                                let bw: Vec<(Id, &str)> = bl.words.iter().map(|w| (w.id, w.text.as_str())).collect();
                                let aw: Vec<(Id, &str)> = al.words.iter().map(|w| (w.id, w.text.as_str())).collect();
                                prop_assert_eq!(bw, aw);
                            }
                        }
                    }
                    prop_assert!(s.document().next_id.get() >= max_id);
                    max_id = s.document().next_id.get();
                    states.push(normalized(s.document()));
                    continue;
                }
                Op::Transform(_, _, sc, v, z) => {
                    let scope = [TransformScope::Selection, TransformScope::Line, TransformScope::All][usize::from(sc)];
                    #[allow(clippy::cast_precision_loss)]
                    let op = if z { TransformOp::Scale(1.0 + (v as f64) / 1000.0) } else { TransformOp::Shift(v) };
                    let parts = TransformParts {
                        translation: v % 2 == 0,
                        simultaneous: v % 3 == 0,
                        ..TransformParts::default()
                    };
                    let Ok(plan) = s.transform_plan(scope, op, parts, None) else { continue };
                    prop_assert!(plan.times > 0);
                    s.transform_commit(plan.revision).unwrap();
                    // 標籤值都不是負的（IR 的型別保證）；文字不變
                    states.push(normalized(s.document()));
                    continue;
                }
                Op::Range(_, _, n, d, k) => {
                    let dir = [Move::Left, Move::Right, Move::Up, Move::Down][usize::from(d)];
                    for _ in 0..n {
                        s.extend_selection(dir);
                    }
                    let action = match k {
                        0 => SegAction::Distribute { overwrite: false },
                        1 => SegAction::Distribute { overwrite: true },
                        2 => SegAction::ClearRange,
                        _ => SegAction::MergeRange,
                    };
                    let before = s.document().clone();
                    let Ok(plan) = s.seg_plan(action.clone(), &rules) else { continue };
                    if action == (SegAction::Distribute { overwrite: false }) {
                        // 只補沒有時間的：已有的開始一個都不動
                        prop_assert!(!plan.needs_review);
                        for c in &plan.changes {
                            prop_assert_eq!(&c.before.start, &c.after.start);
                            prop_assert_eq!(&c.before.end, &c.after.end);
                            for (a, b) in c.before.words.iter().zip(&c.after.words) {
                                if a.start.is_some() {
                                    prop_assert_eq!(a.start, b.start);
                                }
                            }
                        }
                    }
                    let _ = before;
                    s.seg_commit(plan.revision).unwrap();
                    check_applied(&s, &plan)?;
                    prop_assert!(s.document().next_id.get() >= max_id);
                    max_id = s.document().next_id.get();
                    states.push(normalized(s.document()));
                    continue;
                }
                Op::Line(_, _, k) => {
                    let a = [
                        LineAction::InsertAbove,
                        LineAction::InsertBelow,
                        LineAction::Split,
                        LineAction::Join,
                        LineAction::Delete,
                        LineAction::SplitWith(CrossChoice::Drop),
                        LineAction::SplitWith(CrossChoice::Cut { at: usize::from(k) % 3 + 1, keep: k % 2 == 0 }),
                    ][usize::from(k) % 7];
                    let before = s.document().clone();
                    let Ok(plan) = s.line_plan(a) else { continue };
                    // 丟失清單：刪除、合併時列出的時間都是原本文件裡有的值
                    let values: Vec<u32> = before.tracks.iter().flat_map(|t| t.lines.iter()).flat_map(|l| {
                        let mut v: Vec<u32> = [l.start, l.end, l.reading_end].into_iter().flatten().map(Ms::get).collect();
                        v.extend(l.words.iter().flat_map(|w| [w.start, w.end]).flatten().map(Ms::get));
                        v.extend(l.words.iter().flat_map(|w| w.readings.iter()).flat_map(|r| r.segments.iter()).filter_map(|s| s.start).map(Ms::get));
                        v
                    }).collect();
                    for item in &plan.items {
                        for loss in &item.losses {
                            prop_assert!(values.contains(&loss.value.get()));
                        }
                    }
                    s.line_commit(plan.revision).unwrap();
                    prop_assert!(s.document().next_id.get() >= max_id);
                    max_id = s.document().next_id.get();
                    states.push(normalized(s.document()));
                    continue;
                }
                Op::Edit(_, at, k, c, d) => {
                    let line = s.document().tracks.iter().find(|t| t.id == v.track).unwrap()
                        .lines.iter().find(|l| l.id == v.line).unwrap().clone();
                    let text: String = line.words.iter().map(|w| w.text.as_str()).collect();
                    let mut gs: Vec<String> = text.chars().map(String::from).collect();
                    let i = if gs.is_empty() { 0 } else { at % (gs.len() + 1) };
                    match k {
                        0 => gs.insert(i, ALPHABET[c].to_owned()),
                        1 if i < gs.len() => { gs.remove(i); }
                        _ if i < gs.len() => gs[i] = ALPHABET[c].to_owned(),
                        _ => gs.push(ALPHABET[c].to_owned()),
                    }
                    let want: String = gs.concat();
                    // 第一次試算看有哪些「保留這個時間」；`d` 時全部取消
                    let Ok(first) = s.seg_plan(SegAction::EditText { text: want.clone(), drop: Vec::new() }, &rules) else { continue };
                    let drop: Vec<Id> = if d { first.changes[0].choices.iter().map(|x| x.word).collect() } else { Vec::new() };
                    let Ok(plan) = s.seg_plan(SegAction::EditText { text: want.clone(), drop: drop.clone() }, &rules) else { continue };
                    check_edit(&plan, &want, &drop)?;
                    s.seg_commit(plan.revision).unwrap();
                    check_applied(&s, &plan)?;
                    prop_assert!(s.document().next_id.get() >= max_id);
                    max_id = s.document().next_id.get();
                    states.push(normalized(s.document()));
                    continue;
                }
                Op::Nudge(_, _, delta) => {
                    if s.apply_time(TimeAction::Nudge { station: st, delta }).is_ok() {
                        states.push(normalized(s.document()));
                    }
                    continue;
                }
                Op::Merge(..) => SegAction::Merge,
                Op::MergePrev(..) => SegAction::MergePrev,
                Op::Split(_, _, k) => {
                    let text = match st {
                        Station::Unit(i) => s.row_view(row % s.row_count()).map(|_| {
                            s.document().tracks.iter().find(|t| t.id == v.track).unwrap()
                                .lines.iter().find(|l| l.id == v.line).unwrap().words[i].text.clone()
                        }),
                        _ => None,
                    };
                    let points = text.map(|t| segment::split_points(&t)).unwrap_or_default();
                    // 不在字的邊界上的位置也試（要被擋下）
                    let at = points.get(k % (points.len() + 1)).copied().unwrap_or(1);
                    // 有時一次切兩刀（含順序顛倒、重複）
                    let at = match (k % 3, points.first(), points.last()) {
                        (2, Some(&a), Some(&b)) => vec![b, a, b],
                        _ => vec![at],
                    };
                    SegAction::Split { at, reading: None }
                }
                Op::Reseg(_, m) => SegAction::Reseg { all: false, include_manual: m },
                Op::ResegAll(m) => SegAction::Reseg { all: true, include_manual: m },
            };
            let Ok(plan) = s.seg_plan(action, &rules) else { continue };
            check_plan(&plan)?;
            s.seg_commit(plan.revision).unwrap();
            check_applied(&s, &plan)?;
            // next_id 只增不減，新發的 id 都比之前的大
            prop_assert!(s.document().next_id.get() >= max_id);
            max_id = s.document().next_id.get();
            states.push(normalized(s.document()));
        }
        saved::check(&s).map_err(TestCaseError::fail)?;
        for want in states.iter().rev().skip(1) {
            // 每一步做完的文件（復原之前）：結構規則沒有錯誤
            prop_assert!(no_structure_errors(s.document()), "{:?}", karastella_core::validate::check_structure(s.document()));
            s.undo().unwrap();
            prop_assert_eq!(&normalized(s.document()), want);
        }
        prop_assert!(s.undo().is_none());
        prop_assert!(!s.dirty());
        for want in states.iter().skip(1) {
            s.redo().unwrap();
            prop_assert_eq!(&normalized(s.document()), want);
        }
    }
}
