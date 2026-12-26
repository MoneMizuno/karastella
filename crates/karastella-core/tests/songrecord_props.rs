//! 這首記住的設定（design/dialogs §9.3）：
//! - 還原一部分 → 記下紀錄 → 用紀錄重開同一個檔：開好就是同樣的樣子（照組排好、不比 `next_id`），對回的項數＝紀錄的項數。
//!   用自動分軌的全部合成樣本、每個樣本隨機還原一部分。
//! - 記著不自動分軌：重開時不跑自動分軌；其他辨識照舊。
//! - 對不回的項目計數；這次沒跑的那一種辨識，紀錄裡的項目不對回也不計數。
//! - 指定每組的角色（PV-167）：還原開檔時的辨識 → 指定角色 → 記下紀錄 → 重開同一個檔：開好就是同樣的樣子、不算未存變更；
//!   復原、重做時紀錄的角色跟著換；舊的紀錄（沒有角色）照舊；這首的組和記住時不同時套不上、文件不動。
//!
//! 樣本是合成的（tests/fixtures/recognize，不是歌詞）。
#![allow(clippy::unwrap_used)]
#![allow(clippy::disallowed_methods)] // 測試讀倉庫裡的樣本，不經產品的沙箱

use std::path::{Path, PathBuf};

use karastella_core::edit::groups;
use karastella_core::edit::open::{OpenRequest, open_lyrics_with, open_project_with};
use karastella_core::edit::session::{Session, UnitState};
use karastella_core::edit::songrecord::{GroupRole, RevertedEntry, SongRecord};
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

fn open_with(p: &Path, settings: &Settings, rec: Option<SongRecord>) -> Session {
    let bytes = std::fs::read(p).unwrap();
    let calls = NoCalls;
    let host = Host::new(std::iter::empty(), &calls);
    let ext = p.extension().and_then(|x| x.to_str()).unwrap().to_string();
    let lookup = move |_: &serde_json::Map<String, serde_json::Value>| rec.clone();
    let opened = open_lyrics_with(
        &host,
        settings,
        &OpenRequest {
            bytes: bytes.clone(),
            ext,
            ..OpenRequest::default()
        },
        &lookup,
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

#[test]
fn reopening_with_the_record_gives_the_same_state() {
    let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
    let mut next = move || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        seed >> 33
    };
    let settings = Settings::default();
    let mut checked = 0;
    for p in samples() {
        let mut s = open_with(&p, &settings, None);
        assert!(s.record_report().is_none());
        let units = s.revert_units();
        if units.is_empty() {
            continue;
        }
        // 隨機還原一部分（至少一組）
        let mut pick: Vec<usize> = Vec::new();
        for (k, u) in units.iter().enumerate() {
            if k == 0 || next() % 2 == 0 {
                pick.extend(&u.items);
            }
        }
        let plan = s.revert_plan(&pick).unwrap();
        s.revert_commit(plan.revision).unwrap();
        let rec = s.song_record();
        assert!(s.song_record_key().is_some(), "{}", p.display());
        let want = normalized(s.document());
        let back = open_with(&p, &settings, Some(rec.clone()));
        let report = back.record_report().unwrap();
        assert_eq!(report.unmatched, 0, "{}", p.display());
        assert_eq!(report.applied, rec.reverted.len(), "{}", p.display());
        assert_eq!(normalized(back.document()), want, "{}", p.display());
        // 開檔時照紀錄還原的不算未存變更，也不進復原歷史
        assert!(!back.dirty(), "{}", p.display());
        // 重開後的狀態寫出來的紀錄和原本的一樣
        assert_eq!(back.song_record(), rec, "{}", p.display());
        let states: Vec<UnitState> = back.revert_units().iter().map(|u| u.state).collect();
        assert!(states.contains(&UnitState::Reverted), "{}", p.display());
        checked += 1;
    }
    assert!(checked >= 40, "only {checked}");
}

fn roles_of(d: &Document) -> Vec<TrackRole> {
    d.tracks.iter().map(|t| t.role).collect()
}

#[test]
fn assigned_roles_are_remembered_and_reapplied_on_open() {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/recognize/simple/001-translation.lrc");
    let settings = Settings::default();
    let mut s = open_with(&p, &settings, None);
    // 開檔時的自動分軌：主軌＋翻譯軌；沒有指定角色
    assert_eq!(
        roles_of(s.document()),
        vec![TrackRole::Main, TrackRole::Translation]
    );
    assert!(s.assigned_roles().is_empty() && s.song_record().roles.is_empty());
    // 照 Studio 的流程：先還原開檔時的辨識，再指定每組第 2 行是同時歌詞
    let plan = s.revert_all_plan().unwrap();
    s.revert_commit(plan.revision).unwrap();
    assert_eq!(roles_of(s.document()), vec![TrackRole::Main]);
    let groups = s.role_groups();
    assert!(groups.len() >= 3 && groups.iter().all(|g| g.len() == 2));
    let roles = vec![GroupRole::Main, GroupRole::Simultaneous];
    let plan = s.roles_plan(&roles).unwrap();
    let cs = s.convention_commit(plan.revision).unwrap();
    assert_eq!(
        roles_of(s.document()),
        vec![TrackRole::Main, TrackRole::Simultaneous]
    );
    assert_eq!(cs.undo.unwrap().kind, "recognize_roles");
    assert_eq!(s.assigned_roles(), roles.as_slice());
    let rec = s.song_record();
    assert_eq!(rec.roles, roles);
    // 用紀錄重開同一個檔：同樣的樣子、不算未存變更、紀錄照舊
    let back = open_with(&p, &settings, Some(rec.clone()));
    assert_eq!(back.record_roles(), Some(true));
    assert_eq!(normalized(back.document()), normalized(s.document()));
    assert!(!back.dirty());
    assert_eq!(back.song_record(), rec);
    // 復原：角色跟著拿掉；重做：回來
    s.undo().unwrap();
    assert!(s.assigned_roles().is_empty() && s.song_record().roles.is_empty());
    s.redo().unwrap();
    assert_eq!(s.song_record().roles, roles);
    // 每一行都留在主軌：沒有要改的
    assert!(s.roles_plan(&[GroupRole::Main, GroupRole::Main]).is_err());
    // 舊的紀錄（沒有角色）：不說角色
    let old = SongRecord {
        reverted: rec.reverted.clone(),
        ..SongRecord::default()
    };
    let back = open_with(&p, &settings, Some(old));
    assert_eq!(back.record_roles(), None);
    assert!(back.assigned_roles().is_empty());
    // 組和記住時不同（記的是第 3 行的角色，這首每組只有兩行）：套不上、還原也退回（照辨識完的樣子）
    let only = SongRecord {
        roles: vec![GroupRole::Main, GroupRole::Main, GroupRole::Simultaneous],
        ..SongRecord::default()
    };
    let plain = open_with(&p, &settings, None);
    let back = open_with(&p, &settings, Some(only));
    assert_eq!(back.record_roles(), Some(false));
    assert!(back.assigned_roles().is_empty());
    assert_eq!(normalized(back.document()), normalized(plain.document()));
}

#[test]
fn no_split_skips_auto_split_only() {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/recognize/simple/001-translation.lrc");
    let settings = Settings::default();
    let s = open_with(&p, &settings, None);
    assert!(s.document().tracks.len() > 1);
    let rec = SongRecord {
        no_split: true,
        reverted: Vec::new(),
        ..SongRecord::default()
    };
    let back = open_with(&p, &settings, Some(rec.clone()));
    assert_eq!(back.document().tracks.len(), 1);
    assert!(back.no_split());
    assert!(back.record_report().unwrap().no_split);
    assert_eq!(back.song_record(), rec);
}

#[test]
fn unmatched_entries_are_counted_unless_that_kind_did_not_run() {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/recognize/simple/001-translation.lrc");
    // 演唱者前綴 預設開（ir-reference §12.8）：這裡關掉，測「沒跑的種類不算」
    let layer =
        karastella_core::settings::parse_global(b"[conventions]\nrecognize_prefix = false\n").layer;
    let settings = Settings::resolve(&[&layer]);
    let rec = SongRecord {
        no_split: false,
        reverted: vec![
            RevertedEntry {
                text: "not in this file".into(),
                dest: "split.reading".into(),
                ordinal: 0,
            },
            // 演唱者前綴這裡關著（不跑）：不對回、也不算對不回
            RevertedEntry {
                text: "A：x".into(),
                dest: "prefix".into(),
                ordinal: 0,
            },
        ],
        ..SongRecord::default()
    };
    let back = open_with(&p, &settings, Some(rec));
    let r = back.record_report().unwrap();
    assert_eq!((r.applied, r.unmatched), (0, 1));
    // 對不回的不會留在重寫的紀錄裡
    assert!(back.song_record().reverted.is_empty());
}

/// 「管理演唱者」設的顏色照名字記住（singer-display §3.4）：再開同一個歌詞檔時套回、不算未存變更，逐項還原也照舊；
/// 歌詞檔自己寫的顏色不記。
#[test]
fn singer_colors_come_back_with_the_lyric_file() {
    use karastella_core::edit::session::SingerSpec;
    let bytes = "[00:01.00]甲：あ\n[00:03.00]乙：い\n[00:05.00]甲：う\n"
        .as_bytes()
        .to_vec();
    let layer =
        karastella_core::settings::parse_global(b"[conventions]\nrecognize_prefix = true\n").layer;
    let settings = Settings::resolve(&[&layer]);
    let open = |rec: Option<SongRecord>| {
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let lookup = move |_: &serde_json::Map<String, serde_json::Value>| rec.clone();
        let opened = open_lyrics_with(
            &host,
            &settings,
            &OpenRequest {
                bytes: bytes.clone(),
                ext: "lrc".into(),
                ..OpenRequest::default()
            },
            &lookup,
        )
        .unwrap();
        Session::from_opened(opened, bytes.clone())
    };
    let mut s = open(None);
    assert_eq!(s.singers().len(), 2);
    assert!(s.song_record().is_empty());
    let one = s.singers()[1].clone();
    s.edit_singer(
        one.id,
        &SingerSpec {
            name: one.name.clone(),
            reading: None,
            color: Some("#12AB34".into()),
            kind: one.kind,
        },
    )
    .unwrap();
    let rec = s.song_record();
    assert_eq!(
        rec.singer_colors,
        [("乙".to_string(), "#12ab34".to_string())].into()
    );
    assert!(!rec.is_empty());
    assert_eq!(s.song_record_for_export(), rec);
    // 寫進紀錄再讀回來一樣；舊的紀錄沒有這一欄照樣讀
    assert_eq!(SongRecord::from_value(&rec.to_value()).unwrap(), rec);
    let back = open(Some(rec.clone()));
    assert_eq!(back.singers()[1].color.as_deref(), Some("#12ab34"));
    assert_eq!(back.singers()[0].color, None);
    assert!(!back.dirty());
    assert_eq!(back.song_record(), rec);
    // 辨識出來的演唱者照樣是「辨識的樣子」，不會因為顏色變成「之後被改過」
    assert!(
        back.revert_units()
            .iter()
            .all(|u| u.state == UnitState::Recognized),
        "{:?}",
        back.revert_units()
    );
    // 復原之後沒有要記的
    s.undo().unwrap();
    assert!(s.song_record().is_empty());
}

#[test]
fn projects_keep_no_split_from_the_record() {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/recognize/simple/001-translation.lrc");
    let settings = Settings::default();
    let rec = SongRecord {
        no_split: true,
        reverted: Vec::new(),
        ..SongRecord::default()
    };
    let s = open_with(&p, &settings, Some(rec.clone()));
    let bytes = s.project_bytes().unwrap();
    let calls = NoCalls;
    let host = Host::new(std::iter::empty(), &calls);
    let lookup = move |_: &serde_json::Map<String, serde_json::Value>| Some(rec.clone());
    let back = Session::from_project(open_project_with(&host, &settings, &bytes, &lookup).unwrap());
    // 重跑的辨識也不分軌 → 和專案存的辨識結果一樣，還原用得到；不自動分軌照紀錄
    assert_eq!(
        back.recognition_status(),
        karastella_core::edit::session::RecognitionStatus::Ready
    );
    assert!(back.no_split());
}
