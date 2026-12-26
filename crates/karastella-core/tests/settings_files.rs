//! 設定資料夾裡程式自己記的檔（settings §9、design/dialogs §3.2）：在 `CARGO_TARGET_TMPDIR` 裡實測。
#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

use karastella_core::sandbox::ConfigDir;
use karastella_core::settings::files::*;
use karastella_core::settings::store::SaveError;
use serde_json::{Map, Value as Json, json};

fn fresh(name: &str) -> (PathBuf, ConfigDir) {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("settings-files")
        .join(name);
    let _ = fs::remove_dir_all(&root);
    let dir = ConfigDir::open(&root, true).unwrap();
    (root, dir)
}

/// 暫時的進階開關（settings §8.16）：打開後生效；沒有正常結束三次之後自己關掉，設定檔的鍵也拿掉。
#[test]
fn the_temporary_switch_turns_itself_off() {
    use karastella_core::settings::temporary::{Outcome, at_start};
    let (root, dir) = fresh("temporary");
    let day =
        |n: u64| std::time::UNIX_EPOCH + std::time::Duration::from_secs(946_684_800 + n * 86_400);
    assert_eq!(at_start(&dir, false, day(0)), Outcome::Off);
    let toml = root.join("karastella.toml");
    let on = "# 手寫的註解\n[advanced]\nunlimited_project_sources = true\n";
    fs::write(&toml, on).unwrap();
    assert_eq!(at_start(&dir, true, day(0)), Outcome::On);
    assert_eq!(at_start(&dir, true, day(1)), Outcome::On);
    assert_eq!(at_start(&dir, true, day(1)), Outcome::On);
    assert_eq!(at_start(&dir, true, day(1)), Outcome::ExpiredByCrashes);
    let left = fs::read_to_string(&toml).unwrap();
    assert!(
        left.contains("# 手寫的註解") && !left.contains("unlimited_project_sources"),
        "{left}"
    );
    // 關掉之後就是關的；再打開重新計算，滿七天關掉
    assert_eq!(at_start(&dir, false, day(2)), Outcome::Off);
    fs::write(&toml, on).unwrap();
    assert_eq!(at_start(&dir, false, day(3)), Outcome::On);
    assert_eq!(at_start(&dir, false, day(9)), Outcome::On);
    assert_eq!(at_start(&dir, false, day(10)), Outcome::ExpiredByTime);
    assert_eq!(at_start(&dir, false, day(10)), Outcome::Off);
}

fn obj(v: Json) -> Map<String, Json> {
    v.as_object().unwrap().clone()
}

fn t(secs: u64) -> std::time::SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_800_000_000 + secs)
}

#[test]
fn records_put_get_remove_and_clear() {
    let (root, dir) = fresh("records");
    assert!(load_records(&dir, RecordKind::Audio).entries.is_empty());
    let k1 = obj(json!({"path": "D:/music/a.flac"}));
    let k2 = obj(json!({"artist": "x", "title": "y"}));
    put_record(
        &dir,
        RecordKind::Audio,
        k1.clone(),
        obj(json!({"lyric": "a.lrc"})),
        t(1),
    )
    .unwrap();
    put_record(
        &dir,
        RecordKind::Audio,
        k2.clone(),
        obj(json!({"han": "zh"})),
        t(2),
    )
    .unwrap();
    // 同一個鍵再記一次：取代、時間更新
    put_record(
        &dir,
        RecordKind::Audio,
        k1.clone(),
        obj(json!({"lyric": "b.lrc"})),
        t(3),
    )
    .unwrap();
    let r = load_records(&dir, RecordKind::Audio);
    assert_eq!(r.entries.len(), 2);
    assert_eq!(r.get(&k1).unwrap().value["lyric"], json!("b.lrc"));
    assert_eq!(r.get(&k1).unwrap().used_at, rfc3339(t(3)));
    // 鍵的欄位順序不影響比對
    let k2_reordered = obj(json!({"title": "y", "artist": "x"}));
    assert!(r.get(&k2_reordered).is_some());
    remove_record(&dir, RecordKind::Audio, &k2, t(4)).unwrap();
    assert_eq!(load_records(&dir, RecordKind::Audio).entries.len(), 1);
    assert!(root.join("records").join("audio.json").is_file());
    // 其他種類是另一個檔
    assert!(load_records(&dir, RecordKind::Encoding).entries.is_empty());
    assert_eq!(clear_records(&dir, RecordKind::Audio, t(5)).unwrap(), None);
    assert!(load_records(&dir, RecordKind::Audio).entries.is_empty());
}

#[test]
fn an_oversized_record_is_not_kept() {
    let (_root, dir) = fresh("oversized");
    let big = "x".repeat(MAX_RECORD_BYTES);
    let e = put_record(
        &dir,
        RecordKind::Lyrics,
        obj(json!({"sha256": "00"})),
        obj(json!({"v": big})),
        t(1),
    );
    assert!(matches!(e, Err(SaveError::Invalid(_))));
    assert!(load_records(&dir, RecordKind::Lyrics).entries.is_empty());
}

#[test]
fn a_damaged_records_file_is_not_overwritten_until_cleared() {
    let (root, dir) = fresh("damaged");
    let file = root.join("records").join("encoding.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, b"{ not json").unwrap();
    let r = load_records(&dir, RecordKind::Encoding);
    assert!(r.corrupt && r.entries.is_empty());
    assert_eq!(r.diagnostics[0].code, "settings.corrupt");
    let e = put_record(
        &dir,
        RecordKind::Encoding,
        obj(json!({"sha256": "00"})),
        obj(json!({"encoding": "big5"})),
        t(1),
    );
    assert_eq!(e, Err(SaveError::Corrupt));
    assert_eq!(fs::read(&file).unwrap(), b"{ not json");
    // 清除：壞檔改名保留，再寫空的
    let kept = clear_records(&dir, RecordKind::Encoding, t(2))
        .unwrap()
        .unwrap();
    assert!(kept.starts_with("records/encoding.json.broken-"));
    assert_eq!(fs::read(root.join(&kept)).unwrap(), b"{ not json");
    assert!(!load_records(&dir, RecordKind::Encoding).corrupt);
}

/// 兩個程式（這裡用兩條執行緒）同時開著：一個讀了還沒存，另一個改了別的項目——存的時候各寫各改的地方。
#[test]
fn ui_state_saves_only_what_this_side_changed() {
    let (_root, dir) = fresh("ui-merge");
    save_ui_state(
        &dir,
        &obj(json!({"recent": ["a"], "windows": {"main": 1, "options": 1}, "old": true})),
    )
    .unwrap();
    let mut mine = load_ui_state(&dir, t(0)).state;
    std::thread::scope(|s| {
        s.spawn(|| {
            let mut theirs = load_ui_state(&dir, t(1)).state;
            theirs["windows"]["options"] = json!(2);
            theirs["windows"]["export"] = json!(5);
            theirs.insert("zoom".into(), json!({"tap": 110}));
            save_ui_state(&dir, &theirs).unwrap();
        });
    });
    mine["windows"]["main"] = json!(9);
    mine.insert("recent".into(), json!(["b", "a"]));
    mine.remove("old");
    save_ui_state(&dir, &mine).unwrap();
    let want = json!({
        "recent": ["b", "a"],
        "windows": {"main": 9, "options": 2, "export": 5},
        "zoom": {"tap": 110},
    });
    assert_eq!(load_ui_state(&dir, t(2)).state, obj(want));
    // 沒有先讀過：整份取代
    std::thread::scope(|s| {
        s.spawn(|| save_ui_state(&dir, &obj(json!({"only": 1}))).unwrap());
    });
    assert_eq!(load_ui_state(&dir, t(3)).state, obj(json!({"only": 1})));
}

/// 讀的時候還沒有的物件（例：第一次記視窗位置），兩邊各自新增：先存的不會被後存的蓋掉。
#[test]
fn ui_state_merges_an_object_both_sides_add() {
    let (_root, dir) = fresh("ui-merge-new");
    let mut mine = load_ui_state(&dir, t(0)).state;
    std::thread::scope(|s| {
        s.spawn(|| {
            let mut theirs = load_ui_state(&dir, t(0)).state;
            theirs.insert(
                "windows".into(),
                json!({"lyrics.settings": {"x": 1}, "both": {"w": 2}}),
            );
            save_ui_state(&dir, &theirs).unwrap();
        });
    });
    mine.insert(
        "windows".into(),
        json!({"StudioWindow": {"x": 3}, "both": {"h": 4}}),
    );
    save_ui_state(&dir, &mine).unwrap();
    assert_eq!(
        load_ui_state(&dir, t(1)).state,
        obj(json!({"windows": {
            "lyrics.settings": {"x": 1},
            "StudioWindow": {"x": 3},
            "both": {"w": 2, "h": 4},
        }}))
    );
}

/// 讀到壞檔、還在等鎖的時候，別的程式寫好了一份好的：照新的讀，不把好的檔搬走。
#[test]
fn ui_state_repaired_while_waiting_for_the_lock_is_kept() {
    let (root, dir) = fresh("ui-race");
    let file = root.join("state").join("ui.json");
    fs::create_dir_all(root.join("state")).unwrap();
    fs::write(&file, b"{").unwrap();
    let lock = dir
        .lock("state/ui.json.lock", std::time::Duration::from_secs(1))
        .unwrap();
    let got = std::thread::scope(|s| {
        let reader = s.spawn(|| load_ui_state(&dir, t(0)));
        std::thread::sleep(std::time::Duration::from_millis(300));
        fs::write(&file, br#"{"ui_version":1,"a":1}"#).unwrap();
        drop(lock);
        reader.join().unwrap()
    });
    assert_eq!(got.state, obj(json!({"a": 1})));
    assert!(got.kept_broken.is_none() && file.exists());
}

/// 再記一次自己的欄位：同一個物件裡看不懂的（較新的版本寫的）留著。
#[test]
fn merging_fields_keeps_what_it_does_not_know() {
    let mut state = obj(json!({"main": {"side_w": 300, "later": true}, "odd": 1}));
    merge_into(&mut state, "main", json!({"side_w": 420}));
    merge_into(&mut state, "odd", json!({"a": 1}));
    merge_into(&mut state, "new", json!({"b": 2}));
    assert_eq!(
        state,
        obj(json!({"main": {"side_w": 420, "later": true}, "odd": {"a": 1}, "new": {"b": 2}}))
    );
}

#[test]
fn ui_state_round_trips_and_a_damaged_one_is_set_aside() {
    let (root, dir) = fresh("ui");
    assert!(load_ui_state(&dir, t(0)).state.is_empty());
    let s = obj(json!({"workspace": {"current": "QUJD", "version": 1}, "recent": ["a.lrc"]}));
    save_ui_state(&dir, &s).unwrap();
    let back = load_ui_state(&dir, t(1));
    assert_eq!(back.state, s);
    assert!(back.diagnostics.is_empty());
    // 壞掉：當作空的、改名保留
    let file = root.join("state").join("ui.json");
    fs::write(&file, b"[1,2,3]").unwrap();
    let bad = load_ui_state(&dir, t(2));
    assert!(bad.state.is_empty());
    let kept = bad.kept_broken.unwrap();
    assert_eq!(fs::read(root.join(&kept)).unwrap(), b"[1,2,3]");
    assert!(!file.exists());
    save_ui_state(&dir, &s).unwrap();
    assert_eq!(load_ui_state(&dir, t(3)).state, s);
}

#[test]
fn files_from_a_newer_version_are_not_written_back() {
    // 用第一版的程式讀「假的下一版」寫的紀錄與介面狀態
    let (root, dir) = fresh("newer");
    fs::create_dir_all(root.join("records")).unwrap();
    fs::create_dir_all(root.join("state")).unwrap();
    let rec = root.join(RecordKind::Audio.file());
    let rec_text = r#"{"records_version":2,"entries":[{"key":{"path":"a.flac"},"value":{"lyric":"a.lrc"},"used_at":"2000-01-01T00:00:00Z","v2":1}],"v2_field":true}"#;
    fs::write(&rec, rec_text).unwrap();
    let loaded = load_records(&dir, RecordKind::Audio);
    assert!(loaded.newer);
    assert_eq!(
        loaded.get(&obj(json!({"path": "a.flac"}))).unwrap().value["lyric"],
        json!("a.lrc")
    );
    assert!(matches!(
        put_record(
            &dir,
            RecordKind::Audio,
            obj(json!({"path": "b.flac"})),
            obj(json!({})),
            t(1)
        ),
        Err(SaveError::Newer)
    ));
    assert!(matches!(
        clear_records(&dir, RecordKind::Audio, t(2)),
        Err(SaveError::Newer)
    ));
    assert_eq!(fs::read_to_string(&rec).unwrap(), rec_text);
    let ui = root.join("state").join("ui.json");
    let ui_text = r#"{"ui_version":2,"workspace":{"new":true}}"#;
    fs::write(&ui, ui_text).unwrap();
    let state = load_ui_state(&dir, t(3));
    assert!(state.state.is_empty());
    assert!(state.kept_broken.is_none());
    assert_eq!(state.diagnostics[0].code, "settings.newer_version");
    assert!(matches!(
        save_ui_state(&dir, &obj(json!({"a": 1}))),
        Err(SaveError::Newer)
    ));
    assert_eq!(fs::read_to_string(&ui).unwrap(), ui_text);
}

#[test]
fn running_marker_detects_an_unclean_exit() {
    let (root, dir) = fresh("running");
    assert_eq!(
        mark_running(&dir, App::Studio, "0.1.0", t(1)).unwrap(),
        PreviousRun::Clean
    );
    assert!(root.join("running-studio.json").is_file());
    // 沒清就再啟動＝上次沒正常結束
    match mark_running(&dir, App::Studio, "0.1.0", t(2)).unwrap() {
        PreviousRun::Unclean(Some(info)) => {
            assert_eq!(info["started_at"], json!(rfc3339(t(1))));
            assert_eq!(info["version"], json!("0.1.0"));
        }
        other => panic!("{other:?}"),
    }
    clear_running(&dir, App::Studio).unwrap();
    assert!(!root.join("running-studio.json").exists());
    clear_running(&dir, App::Studio).unwrap(); // 沒有也算成功
    // 桌面歌詞是另一份
    assert_eq!(
        mark_running(&dir, App::Lyrics, "0.1.0", t(3)).unwrap(),
        PreviousRun::Clean
    );
    assert_eq!(
        mark_running(&dir, App::Studio, "0.1.0", t(4)).unwrap(),
        PreviousRun::Clean
    );
    // 看不懂的記號仍算沒正常結束
    fs::write(root.join("running-studio.json"), b"garbage").unwrap();
    assert_eq!(
        mark_running(&dir, App::Studio, "0.1.0", t(5)).unwrap(),
        PreviousRun::Unclean(None)
    );
}

#[test]
fn hosts_the_user_has_used_are_remembered() {
    let (_root, dir) = fresh("hosts");
    let file = dir.path().join("state/known-hosts.json");
    assert!(known_hosts(&dir).is_empty());
    // 在這台電腦上的不記，也不建檔
    remember_host(&dir, r"D:\music\a.flac").unwrap();
    assert!(!file.exists());
    remember_host(&dir, r"\\NAS\music\a.flac").unwrap();
    remember_host(&dir, "//box/music/b.flac").unwrap();
    remember_host(&dir, r"\\nas\other\c.lrc").unwrap();
    assert_eq!(known_hosts(&dir), ["nas", "box"]);
    let may = |p: &str| may_look(Some(&dir), p, None);
    assert!(may(r"\\Nas\x.flac") && may(r"D:\x.flac") && !may(r"\\else\x.flac"));
    assert!(!may_look(None, r"\\nas\x.flac", None));
    // 滿了拿掉最早的
    for i in 0..70 {
        remember_host(&dir, &format!(r"\\h{i}\a.flac")).unwrap();
    }
    let all = known_hosts(&dir);
    assert_eq!((all.len(), all[63].as_str()), (64, "h69"));
    assert!(!all.contains(&"nas".to_string()));
    // 看不懂的當作都沒用過，再用一次就重寫；較新版本寫的不動
    fs::write(&file, "x").unwrap();
    assert!(known_hosts(&dir).is_empty());
    remember_host(&dir, r"\\nas\a.flac").unwrap();
    assert_eq!(known_hosts(&dir), ["nas"]);
    let newer = r#"{"hosts_version": 2, "hosts": ["nas"]}"#;
    fs::write(&file, newer).unwrap();
    assert!(known_hosts(&dir).is_empty());
    assert_eq!(remember_host(&dir, r"\\nas\a.flac"), Err(SaveError::Newer));
    assert_eq!(fs::read_to_string(&file).unwrap(), newer);
}

#[test]
fn pending_autosaves_add_and_remove() {
    let (_root, dir) = fresh("pending");
    add_pending(&dir, "D:/work/autosave/s1.ktnproj", "s1", t(1)).unwrap();
    add_pending(&dir, "D:/work/autosave/s2.ktnproj", "s2", t(2)).unwrap();
    add_pending(&dir, "D:/work/autosave/s1.ktnproj", "s1", t(3)).unwrap();
    let (list, diags) = load_pending(&dir);
    assert!(diags.is_empty());
    assert_eq!(list.len(), 2);
    assert_eq!(list[1].path, "D:/work/autosave/s1.ktnproj");
    assert_eq!(list[1].added_at, rfc3339(t(3)));
    remove_pending(&dir, "D:/work/autosave/s2.ktnproj").unwrap();
    assert_eq!(load_pending(&dir).0.len(), 1);
    assert!(matches!(
        add_pending(&dir, "", "s3", t(4)),
        Err(SaveError::Invalid(_))
    ));
}
