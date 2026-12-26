//! 辨識的建議（studio-ui §1.9）：略過是一個復原步驟、存進專案；那一行（或同一時間的主行）的文字、開始時間改了就不再列，
//! 復原回來又列。樣本是合成的（tests/fixtures/recognize）。
#![allow(clippy::unwrap_used)]
#![allow(clippy::disallowed_methods)] // 測試讀倉庫裡的樣本，不經產品的沙箱

use std::path::Path;

use karastella_core::edit::actions::TimeAction;
use karastella_core::edit::open::{OpenRequest, open_lyrics_with, open_project};
use karastella_core::edit::selection::{Selection, Station};
use karastella_core::edit::session::Session;
use karastella_core::ir::Id;
use karastella_core::plugins::host::{Host, NoCalls};
use karastella_core::settings::Settings;

fn open(rel: &str) -> Session {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/recognize")
        .join(rel);
    let bytes = std::fs::read(p).unwrap();
    let calls = NoCalls;
    let host = Host::new(std::iter::empty(), &calls);
    let req = OpenRequest {
        bytes: bytes.clone(),
        ext: "lrc".into(),
        ..OpenRequest::default()
    };
    let opened = open_lyrics_with(&host, &Settings::default(), &req, &|_| None).unwrap();
    Session::from_opened(opened, bytes)
}

/// 建議的清單：（代碼, 軌, 行）。
fn list(s: &Session) -> Vec<(String, Id, Id)> {
    s.recognition_suggestions()
        .iter()
        .map(|d| {
            let at = d.at.as_ref().unwrap();
            (d.code.clone(), at.track.unwrap(), at.line.unwrap())
        })
        .collect()
}

#[test]
fn skipping_is_an_undo_step_and_is_kept_in_the_project() {
    let mut s = open("a2/004-word-timed-translation.lrc");
    let all = list(&s);
    assert!(!all.is_empty());
    let (code, _, line) = all[0].clone();
    assert!(!s.dirty());
    let cs = s.skip_suggestion(&code, line).unwrap();
    assert_eq!(cs.undo.unwrap().kind, "skip_suggestion");
    assert!(s.dirty());
    assert_eq!(list(&s), all[1..]);
    // 沒有這一條了：不再記一步
    assert!(s.skip_suggestion(&code, line).is_none());
    // 復原後回來，重做又不見
    s.undo().unwrap();
    assert_eq!(list(&s), all);
    assert!(!s.dirty());
    s.redo().unwrap();
    assert_eq!(list(&s), all[1..]);
    // 存成專案再開：還是略過的
    let calls = NoCalls;
    let host = Host::new(std::iter::empty(), &calls);
    let bytes = s.project_bytes().unwrap();
    let mut back =
        Session::from_project(open_project(&host, &Settings::default(), &bytes).unwrap());
    assert_eq!(list(&back), all[1..]);
    // 復原歷史不存：重開之後沒有那一步可以復原，存回去照樣是略過的
    assert!(back.undo().is_none());
    let again = Session::from_project(
        open_project(&host, &Settings::default(), &back.project_bytes().unwrap()).unwrap(),
    );
    assert_eq!(list(&again), all[1..]);
}

#[test]
fn reverting_every_split_item_drops_the_suggestions() {
    // 有自動分軌的項目、又有建議的樣本
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/recognize");
    let mut seen = 0;
    for dir in ["a2", "simple"] {
        for e in std::fs::read_dir(root.join(dir)).unwrap() {
            let p = e.unwrap().path();
            if p.extension().and_then(|x| x.to_str()) != Some("lrc") {
                continue;
            }
            let name = p.file_name().unwrap().to_str().unwrap().to_string();
            let mut s = open(&format!("{dir}/{name}"));
            let all = list(&s);
            let split: Vec<usize> = s
                .revert_units()
                .iter()
                .flat_map(|u| u.items.clone())
                .filter(|&i| s.item_family(i) == Some("split"))
                .collect();
            if all.is_empty() || split.is_empty() {
                continue;
            }
            let rev = s.revert_plan(&split).unwrap().revision;
            s.revert_commit(rev).unwrap();
            if s.revert_units().iter().any(|u| {
                u.items.iter().any(|&i| s.item_family(i) == Some("split"))
                    && u.state != karastella_core::edit::session::UnitState::Reverted
            }) {
                continue;
            }
            seen += 1;
            assert!(list(&s).is_empty(), "{name}");
            s.undo().unwrap();
            assert_eq!(list(&s), all, "{name}");
        }
    }
    println!("驗了 {seen} 個樣本");
}

#[test]
fn a_changed_line_is_not_suggested_until_it_is_undone() {
    for rel in [
        "a2/004-word-timed-translation.lrc",
        "simple/006-few-english.lrc",
    ] {
        let mut s = open(rel);
        let all = list(&s);
        assert!(!all.is_empty(), "{rel}");
        let (_, track, line) = all[0].clone();
        // 這一行的開始改了
        s.select(Selection::at(track, line, Station::Head));
        s.apply_time(TimeAction::Nudge {
            station: Station::Head,
            delta: 120,
        })
        .unwrap();
        assert!(!list(&s).iter().any(|x| x.2 == line), "{rel}");
        // 復原（同一步）：又列
        s.undo().unwrap();
        assert_eq!(list(&s), all, "{rel}");
        // 同一時間的主行改了：也不再列
        let main = s.document().main_track().unwrap();
        let start = s
            .document()
            .tracks
            .iter()
            .flat_map(|t| t.lines.iter())
            .find(|l| l.id == line)
            .unwrap()
            .start;
        let (mt, ml) = (
            main.id,
            main.lines
                .iter()
                .find(|l| l.id != line && l.start == start)
                .unwrap()
                .id,
        );
        s.select(Selection::at(mt, ml, Station::Head));
        s.apply_time(TimeAction::Nudge {
            station: Station::Head,
            delta: 120,
        })
        .unwrap();
        assert!(!list(&s).iter().any(|x| x.2 == line), "{rel}");
        s.undo().unwrap();
        assert_eq!(list(&s), all, "{rel}");
    }
}
