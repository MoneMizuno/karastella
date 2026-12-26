//! 辨識結果的還原：
//! - 沒有編輯時「全部還原」＝讀入時的樣子（基準，照組排好；不比 `next_id`）。用自動分軌的全部合成樣本逐一驗。
//! - 一組一組還原到全部、順序不同，結果一樣是基準。
//! - 還原後復原回到辨識剛做完的樣子。
//!
//! 樣本是合成的（tests/fixtures/recognize，不是歌詞）。
#![allow(clippy::unwrap_used)]
#![allow(clippy::disallowed_methods)] // 測試讀倉庫裡的樣本，不經產品的沙箱

use std::path::{Path, PathBuf};

use karastella_core::edit::groups;
use karastella_core::edit::open::{OpenRequest, open_lyrics};
use karastella_core::edit::session::Session;
use karastella_core::ir::{Document, Id};
use karastella_core::plugins::host::{Host, NoCalls};
use karastella_core::settings::Settings;

fn samples() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/recognize");
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else if matches!(
                p.extension().and_then(|x| x.to_str()),
                Some("lrc" | "srt" | "vtt" | "ass")
            ) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

fn open(p: &Path) -> Session {
    let bytes = std::fs::read(p).unwrap();
    let calls = NoCalls;
    let host = Host::new(std::iter::empty(), &calls);
    let ext = p.extension().and_then(|x| x.to_str()).unwrap().to_string();
    let opened = open_lyrics(
        &host,
        &Settings::default(),
        &OpenRequest {
            bytes: bytes.clone(),
            ext,
            ..OpenRequest::default()
        },
    )
    .unwrap();
    Session::from_opened(opened, bytes)
}

/// 比較用：照組排好、不比 `next_id`；`source`（讀入來源：辨識記下的檔案層選項與「沒有編輯過」的旗標，給寫檔用、
/// 不是歌詞內容）也不比。
fn normalized(d: &Document) -> Document {
    let mut d = d.clone();
    groups::sort_by_groups(&mut d);
    d.next_id = Id::new(1).unwrap();
    d.source = None;
    d
}

#[test]
fn revert_all_restores_the_baseline_for_every_sample() {
    let mut checked = 0;
    let mut unedited = 0;
    for p in samples() {
        let mut s = open(&p);
        let base = normalized(s.baseline_document().unwrap());
        let r0 = normalized(s.document());
        let r0_src = s.document().source.clone();
        let units = s.revert_units();
        if units.is_empty() {
            assert_eq!(
                r0,
                base,
                "{}: no units but recognition changed something",
                p.display()
            );
            continue;
        }
        assert!(units.iter().all(|u| u.available()), "{}", p.display());
        let plan = s.revert_all_plan().unwrap();
        s.revert_commit(plan.revision).unwrap();
        assert_eq!(
            normalized(s.document()),
            base,
            "{}: revert all",
            p.display()
        );
        // 整份回到讀入時的樣子：讀入來源的紀錄也回到讀入時的，「沒有編輯過」成立（匯出走原檔位元組捷徑）
        assert_eq!(
            s.document().source.as_ref().map(|x| &x.options),
            s.baseline_document()
                .unwrap()
                .source
                .as_ref()
                .map(|x| &x.options),
            "{}: source options",
            p.display()
        );
        if s.unedited() {
            unedited += 1;
        }
        // 復原回到辨識剛做完的樣子（讀入來源的紀錄也是）
        s.undo().unwrap();
        assert_eq!(normalized(s.document()), r0, "{}: undo", p.display());
        assert_eq!(s.document().source, r0_src, "{}: undo source", p.display());
        // 一組一組、從後面的開始還原：結果一樣
        for u in s.revert_units().into_iter().rev() {
            let plan = s.revert_plan(&u.items).unwrap();
            s.revert_commit(plan.revision).unwrap();
        }
        assert_eq!(
            normalized(s.document()),
            base,
            "{}: one by one",
            p.display()
        );
        checked += 1;
    }
    assert!(
        checked >= 40,
        "only {checked} samples had something to revert"
    );
    assert_eq!(unedited, checked, "unedited after revert all");
}

/// 還原之後再改、復原、重做：整份文件（連同讀入來源的紀錄，寫檔時照它決定寫法）每一步都一樣，不因為走過復原就不同。
#[test]
fn undo_and_redo_after_reverting_restore_everything() {
    use karastella_core::edit::selection::{Selection, Station};
    use karastella_core::edit::session::LineAction;
    let mut checked = 0;
    for p in samples() {
        let mut s = open(&p);
        let mut states = vec![s.document().clone()];
        let Ok(plan) = s.revert_all_plan() else {
            continue;
        };
        s.revert_commit(plan.revision).unwrap();
        states.push(s.document().clone());
        for _ in 0..2 {
            let m = s.document().main_track().unwrap();
            let Some(l) = m.lines.first() else { break };
            let at = Selection::at(m.id, l.id, Station::Head);
            s.select(at);
            let Ok(plan) = s.line_plan(LineAction::InsertBelow) else {
                break;
            };
            s.line_commit(plan.revision).unwrap();
            states.push(s.document().clone());
        }
        // 用過的識別碼不重用：復原時不倒退
        let same = |a: &Document, b: &Document| {
            let mut b = b.clone();
            b.next_id = a.next_id;
            *a == b
        };
        let n = states.len() - 1;
        for k in (0..n).rev() {
            s.undo().unwrap();
            assert!(same(s.document(), &states[k]), "{}: undo {k}", p.display());
        }
        for (k, want) in states.iter().enumerate().skip(1) {
            s.redo().unwrap();
            assert!(same(s.document(), want), "{}: redo {k}", p.display());
        }
        checked += 1;
    }
    assert!(checked >= 40, "only {checked} samples");
}

#[test]
fn edited_lines_are_skipped() {
    // 主行＋翻譯行（翻譯會被分到翻譯軌）；把翻譯行改掉 → 那一項不能還原
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/recognize/simple/001-translation.lrc");
    let mut s = open(&p);
    let units = s.revert_units();
    assert!(!units.is_empty());
    // 改一行翻譯的字（走一般的編輯指令）
    let tr = s
        .document()
        .tracks
        .iter()
        .find(|t| t.role == karastella_core::ir::TrackRole::Translation)
        .unwrap()
        .clone();
    let line = tr.lines[0].id;
    s.select(karastella_core::edit::selection::Selection::at(
        tr.id,
        line,
        karastella_core::edit::selection::Station::Head,
    ));
    let plan = s
        .seg_plan(
            karastella_core::edit::session::SegAction::EditText {
                text: "changed".into(),
                drop: Vec::new(),
            },
            &karastella_core::segment::Rules::default(),
        )
        .unwrap();
    s.seg_commit(plan.revision).unwrap();
    let after = s.revert_units();
    let blocked: Vec<_> = after.iter().filter(|u| !u.available()).collect();
    assert_eq!(blocked.len(), 1);
    // 全部還原：被改過的那一組略過，其他照還原
    let plan = s.revert_all_plan().unwrap();
    assert!(plan.items.iter().all(|i| !blocked[0].items.contains(i)));
    s.revert_commit(plan.revision).unwrap();
    assert!(
        s.document()
            .tracks
            .iter()
            .any(|t| t.lines.iter().any(|l| l.id == line))
    );
}

#[test]
fn reopened_projects_can_revert_while_the_settings_match() {
    use karastella_core::edit::open::open_project;
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/recognize/simple/001-translation.lrc");
    let s = open(&p);
    let base = normalized(s.baseline_document().unwrap());
    let bytes = s.project_bytes().unwrap();
    let calls = NoCalls;
    let host = Host::new(std::iter::empty(), &calls);
    // 同一組設定：重跑的辨識結果相同 → 可以逐項還原，全部還原＝基準
    let mut back =
        Session::from_project(open_project(&host, &Settings::default(), &bytes).unwrap());
    assert!(!back.revert_units().is_empty());
    let plan = back.revert_all_plan().unwrap();
    back.revert_commit(plan.revision).unwrap();
    assert_eq!(normalized(back.document()), base);
    // 辨識設定改過（不自動分軌）：重跑的結果不同 → 當作沒有辨識結果
    let mut settings = Settings::default();
    settings.conventions.recognize_split = false;
    let mut other = Session::from_project(open_project(&host, &settings, &bytes).unwrap());
    assert!(other.revert_units().is_empty());
    assert_eq!(
        other.revert_all_plan().unwrap_err(),
        karastella_core::edit::session::RevertRefusal::NoResult
    );
}

#[test]
fn reapplying_returns_to_the_recognized_document() {
    use karastella_core::edit::session::UnitState;
    let mut checked = 0;
    for p in samples() {
        let mut s = open(&p);
        let r0 = normalized(s.document());
        let base = normalized(s.baseline_document().unwrap());
        let units = s.revert_units();
        if units.is_empty() {
            continue;
        }
        let plan = s.revert_all_plan().unwrap();
        s.revert_commit(plan.revision).unwrap();
        let after = s.revert_units();
        assert!(
            after.iter().all(|u| u.state == UnitState::Reverted),
            "{}: all reverted",
            p.display()
        );
        // 整份重新套用＝辨識剛做完的樣子
        let all: Vec<usize> = after.iter().flat_map(|u| u.items.clone()).collect();
        let plan = s.recognition_plan(&[], &all).unwrap();
        assert_eq!(plan.reapplied, {
            let mut v = all.clone();
            v.sort_unstable();
            v
        });
        s.revert_commit(plan.revision).unwrap();
        assert_eq!(normalized(s.document()), r0, "{}: reapply all", p.display());
        // 一組還原、另一組同時重新套用：先還原第一組，再一次把第一組重新套用、第二組還原
        if after.len() >= 2 {
            let (a, b) = (&after[0].items, &after[1].items);
            let plan = s.revert_plan(a).unwrap();
            s.revert_commit(plan.revision).unwrap();
            let plan = s.recognition_plan(b, a).unwrap();
            s.revert_commit(plan.revision).unwrap();
            let states = s.revert_units();
            assert_eq!(states[0].state, UnitState::Recognized, "{}", p.display());
            assert_eq!(states[1].state, UnitState::Reverted, "{}", p.display());
            // 全部還原後一樣是基準
            let rest: Vec<usize> = states
                .iter()
                .filter(|u| u.available())
                .flat_map(|u| u.items.clone())
                .collect();
            let plan = s.revert_plan(&rest).unwrap();
            s.revert_commit(plan.revision).unwrap();
            let ord = |d: &Document| -> Vec<Vec<u32>> {
                d.tracks
                    .iter()
                    .map(|t| t.lines.iter().map(|l| l.id.get()).collect())
                    .collect()
            };
            assert_eq!(
                ord(&normalized(s.document())),
                ord(&base),
                "{}: mixed order",
                p.display()
            );
            assert_eq!(normalized(s.document()), base, "{}: mixed", p.display());
        }
        checked += 1;
    }
    assert!(checked >= 40, "only {checked}");
}

#[test]
fn random_toggles_always_return_to_either_end() {
    use karastella_core::edit::session::UnitState;
    // 固定種子的 LCG：每個樣本做 8 輪隨機勾選，勾到辨識的樣子就還原、已還原的就重新套用
    let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = move || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        seed >> 33
    };
    let mut rounds = 0;
    for p in samples() {
        let mut s = open(&p);
        let r0 = normalized(s.document());
        let base = normalized(s.baseline_document().unwrap());
        if s.revert_units().is_empty() {
            continue;
        }
        for _ in 0..8 {
            let units = s.revert_units();
            assert!(
                units.iter().all(|u| u.state != UnitState::Edited),
                "{}: nothing was edited",
                p.display()
            );
            let (mut back, mut again) = (Vec::new(), Vec::new());
            for u in &units {
                if next() % 2 == 0 {
                    match u.state {
                        UnitState::Recognized => back.extend(&u.items),
                        UnitState::Reverted => again.extend(&u.items),
                        UnitState::Edited => {}
                    }
                }
            }
            if back.is_empty() && again.is_empty() {
                continue;
            }
            let plan = s.recognition_plan(&back, &again).unwrap();
            assert!(plan.skipped.is_empty(), "{}", p.display());
            s.revert_commit(plan.revision).unwrap();
            rounds += 1;
        }
        let rest: Vec<usize> = s
            .revert_units()
            .iter()
            .filter(|u| u.available())
            .flat_map(|u| u.items.clone())
            .collect();
        if !rest.is_empty() {
            let plan = s.revert_plan(&rest).unwrap();
            s.revert_commit(plan.revision).unwrap();
        }
        assert_eq!(
            normalized(s.document()),
            base,
            "{}: to baseline",
            p.display()
        );
        let all: Vec<usize> = s.revert_units().into_iter().flat_map(|u| u.items).collect();
        let plan = s.recognition_plan(&[], &all).unwrap();
        s.revert_commit(plan.revision).unwrap();
        assert_eq!(
            normalized(s.document()),
            r0,
            "{}: to recognized",
            p.display()
        );
    }
    assert!(rounds >= 100, "only {rounds} rounds");
}
