//! 依慣例辨識目前歌詞（design/dialogs §9.3）：
//! - 開檔時的辨識全部還原之後再依慣例辨識：分到的軌、變成讀音的行和開檔時一樣（沒有一行多個時間、cue 的樣本照內容比）；
//!   套用是一個復原步驟，復原回到辨識之前。
//! - 既有的翻譯軌當作成立的欄：搬回主軌的一行，依慣例辨識後回到原本那條翻譯軌，不另外建新的軌。
//! - 取消勾選的組不套用；再跑一次沒有要改的。
//!
//! 樣本是合成的（tests/fixtures/recognize，不是歌詞）。
#![allow(clippy::unwrap_used)]
#![allow(clippy::disallowed_methods)] // 測試讀倉庫裡的樣本，不經產品的沙箱

use std::path::{Path, PathBuf};

use karastella_core::edit::groups;
use karastella_core::edit::open::{OpenRequest, open_lyrics};
use karastella_core::edit::session::{ConventionRefusal, Session};
use karastella_core::ir::{Document, Id, TrackRole};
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

fn normalized(d: &Document) -> Document {
    let mut d = d.clone();
    groups::sort_by_groups(&mut d);
    d.next_id = Id::new(1).unwrap();
    d.source = None;
    d
}

/// 各軌（種類）的行文字，照軌的順序；比「分到哪裡」用（識別碼不同也算一樣）。
fn shape(d: &Document) -> Vec<(TrackRole, Vec<String>)> {
    d.tracks
        .iter()
        .map(|t| {
            (
                t.role,
                t.lines
                    .iter()
                    .map(|l| {
                        let mut s: String = l.words.iter().map(|w| w.text.as_str()).collect();
                        let n: usize = l.words.iter().map(|w| w.readings.len()).sum();
                        s.push_str(&format!("/{n}"));
                        s
                    })
                    .collect(),
            )
        })
        .collect()
}

#[test]
fn reverting_then_recognizing_again_matches_opening() {
    let opts = Settings::default().recognize_options();
    let mut same = 0;
    let mut ran = 0;
    for p in samples() {
        let mut s = open(&p);
        let r0 = normalized(s.document());
        let Ok(plan) = s.revert_all_plan() else {
            continue;
        };
        s.revert_commit(plan.revision).unwrap();
        let before = normalized(s.document());
        let before_source = s.document().source.clone();
        if s.convention_run(&opts).is_err() {
            continue;
        }
        let plan = s.convention_plan(&[]).unwrap();
        assert!(plan.skipped.is_empty());
        s.convention_commit(plan.revision).unwrap();
        ran += 1;
        if shape(&normalized(s.document())) == shape(&r0) {
            same += 1;
        }
        let (after, after_source) = (normalized(s.document()), s.document().source.clone());
        // 一個復原步驟：復原回到辨識之前，重做回到辨識之後；讀入來源的紀錄（寫法的選項）也是
        s.undo().unwrap();
        assert_eq!(normalized(s.document()), before, "{}: undo", p.display());
        assert_eq!(s.document().source, before_source, "{}", p.display());
        s.redo().unwrap();
        assert_eq!(normalized(s.document()), after, "{}: redo", p.display());
        assert_eq!(s.document().source, after_source, "{}", p.display());
    }
    // 一行多個時間的重排、cue 的拆法等只在開檔時做，那些樣本的樣子可能不同；其餘應該一樣
    assert!(ran >= 30, "only {ran} ran");
    assert!(same * 10 >= ran * 7, "only {same} of {ran} matched opening");
}

#[test]
fn existing_translation_tracks_are_used_as_columns() {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/recognize/simple/001-translation.lrc");
    let mut s = open(&p);
    let r0 = normalized(s.document());
    let tracks = s.document().tracks.len();
    // 第一組（第一行翻譯）還原回主軌
    let first = s.revert_units()[0].items.clone();
    let plan = s.revert_plan(&first).unwrap();
    s.revert_commit(plan.revision).unwrap();
    assert_eq!(s.document().tracks.len(), tracks);
    let opts = Settings::default().recognize_options();
    s.convention_run(&opts).unwrap();
    let (outcome, units, _, _) = s.convention_result().unwrap();
    assert_eq!(units.len(), 1, "{:?}", outcome.items);
    let plan = s.convention_plan(&[]).unwrap();
    s.convention_commit(plan.revision).unwrap();
    // 回到原本那條翻譯軌：軌數不變，樣子和開檔時一樣
    assert_eq!(s.document().tracks.len(), tracks);
    assert_eq!(shape(&normalized(s.document())), shape(&r0));
    // 再跑一次：沒有要改的
    assert_eq!(s.convention_run(&opts), Err(ConventionRefusal::Nothing));
}

#[test]
fn unchecked_groups_are_not_applied() {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/recognize/simple/001-translation.lrc");
    let mut s = open(&p);
    let plan = s.revert_all_plan().unwrap();
    s.revert_commit(plan.revision).unwrap();
    let opts = Settings::default().recognize_options();
    s.convention_run(&opts).unwrap();
    let units: Vec<Vec<usize>> = s
        .convention_result()
        .unwrap()
        .1
        .iter()
        .map(|u| u.items.clone())
        .collect();
    assert_eq!(units.len(), 3);
    // 第二組不套用
    let plan = s.convention_plan(&units[1]).unwrap();
    assert_eq!(plan.skipped, units[1]);
    s.convention_commit(plan.revision).unwrap();
    let tr: usize = s
        .document()
        .tracks
        .iter()
        .filter(|t| t.role == TrackRole::Translation)
        .map(|t| t.lines.len())
        .sum();
    assert_eq!(tr, 2);
    // 全部取消勾選：不套用
    s.convention_run(&opts).unwrap();
    let all: Vec<usize> = s
        .convention_result()
        .unwrap()
        .1
        .iter()
        .flat_map(|u| u.items.clone())
        .collect();
    assert_eq!(s.convention_plan(&all), Err(ConventionRefusal::NoneChosen));
    // 跑完之後文件改了：試算過期
    s.convention_run(&opts).unwrap();
    s.undo().unwrap();
    assert_eq!(s.convention_plan(&[]), Err(ConventionRefusal::Stale));
}

#[test]
fn unclassified_lines_take_the_chosen_category() {
    use karastella_core::edit::session::{LineChoice, MoveTarget, TrackSpec};
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/recognize/simple/006-few-english.lrc");
    let opts = Settings::default().recognize_options();
    // 選翻譯（新的軌）：搬過去、配對到同一組的主行
    let mut s = open(&p);
    s.convention_run(&opts).unwrap();
    let un = s.convention_unclassified();
    assert_eq!(un.len(), 1);
    let line = un[0].1;
    // 沒選分類、也沒有能套用的組：不套用
    assert_eq!(s.convention_plan(&[]), Err(ConventionRefusal::NoneChosen));
    let spec = TrackSpec {
        role: TrackRole::Translation,
        name: None,
        lang: Some("en".into()),
        scheme: None,
        default_part: None,
        order: None,
    };
    let plan = s
        .convention_plan_with(&[], &[(line, LineChoice::Track(MoveTarget::New(spec)))])
        .unwrap();
    s.convention_commit(plan.revision).unwrap();
    let tr = s
        .document()
        .tracks
        .iter()
        .find(|t| t.role == TrackRole::Translation)
        .unwrap();
    assert_eq!(tr.lines.len(), 1);
    assert_eq!(tr.lines[0].id, line);
    assert!(tr.lines[0].pair.is_some());
    // 一個復原步驟：軌與行一起回去
    s.undo().unwrap();
    assert_eq!(s.document().tracks.len(), 1);
    // 選假名行：對不齊（不是假名）→ 放進主行的對不齊整行假名
    let mut s = open(&p);
    s.convention_run(&opts).unwrap();
    let plan = s
        .convention_plan_with(&[], &[(line, LineChoice::Kana)])
        .unwrap();
    s.convention_commit(plan.revision).unwrap();
    let main = s.document().main_track().unwrap();
    assert!(main.lines.iter().all(|l| l.id != line));
    let host = main
        .lines
        .iter()
        .find(|l| l.reading_unaligned.is_some())
        .unwrap();
    assert_eq!(host.reading_unaligned.as_ref().unwrap().text, "climb");
    // 主行已經有假名行：選假名行就擋下，說明是哪一行
    s.undo().unwrap();
    let main = s.document().main_track().unwrap().clone();
    let host = main
        .lines
        .iter()
        .rev()
        .find(|l| {
            l.id != line && l.start == main.lines.iter().find(|x| x.id == line).unwrap().start
        })
        .unwrap()
        .id;
    s.select(karastella_core::edit::selection::Selection::at(
        main.id,
        host,
        karastella_core::edit::selection::Station::Head,
    ));
    let plan = s.kana_line_plan("やまにのぼる").unwrap();
    s.reading_commit(plan.revision).unwrap();
    s.convention_run(&opts).unwrap();
    assert_eq!(
        s.convention_plan_with(&[], &[(line, LineChoice::Kana)]),
        Err(ConventionRefusal::Choice(line, "kana_has_reading"))
    );
}
