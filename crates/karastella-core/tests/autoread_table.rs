//! 我的讀音表（design/auto-reading §2.5）：在 `CARGO_TARGET_TMPDIR` 的設定資料夾實測。
#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

use karastella_core::autoread::table::{self, How};
use karastella_core::sandbox::ConfigDir;
use karastella_core::settings::store::SaveError;

fn fresh(name: &str) -> (PathBuf, ConfigDir) {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("autoread-table")
        .join(name);
    let _ = fs::remove_dir_all(&root);
    let dir = ConfigDir::open(&root, true).unwrap();
    (root, dir)
}

fn t(secs: u64) -> std::time::SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_800_000_000 + secs)
}

#[test]
fn learn_counts_songs_and_undo_restores() {
    let (_root, dir) = fresh("learn");
    // 第一次學：原本沒有
    let before = table::learn(&dir, "宇宙", "そら", How::Edited, Some("song-a"), t(1)).unwrap();
    assert!(before.is_none());
    // 同一首再用一次：首數不變；別首：加一
    table::learn(&dir, "宇宙", "そら", How::Picked, Some("song-a"), t(2)).unwrap();
    let before = table::learn(&dir, "宇宙", "そら", How::Picked, Some("song-b"), t(3)).unwrap();
    let tb = table::load(&dir);
    let e = tb.lookup("宇宙");
    assert_eq!(e.len(), 1);
    assert_eq!(e[0].songs, 2);
    assert_eq!(e[0].how, How::Edited, "怎麼來的照第一次");
    // 復原最後一次：放回套用前（首數 1），不是刪掉
    table::restore(&dir, "宇宙", "そら", before).unwrap();
    assert_eq!(table::load(&dir).lookup("宇宙")[0].songs, 1);
    // 復原第一次：刪掉
    table::restore(&dir, "宇宙", "そら", None).unwrap();
    assert!(table::load(&dir).lookup("宇宙").is_empty());
}

#[test]
fn per_surface_limit_and_bad_input() {
    let (_root, dir) = fresh("limits");
    let kana = ["あ", "い", "う", "え", "お", "か", "き", "く", "け"];
    for (i, k) in kana.iter().enumerate() {
        let r = table::learn(&dir, "海", k, How::Edited, None, t(i as u64));
        if i < table::MAX_PER_SURFACE {
            assert!(r.is_ok());
        } else {
            assert!(
                matches!(r, Err(SaveError::Invalid(_))),
                "一個寫法最多 8 個讀音"
            );
        }
    }
    assert!(matches!(
        table::learn(&dir, "海", "海", How::Edited, None, t(20)),
        Err(SaveError::Invalid(_))
    ));
    assert!(matches!(
        table::learn(&dir, "うみ", "うみ", How::Edited, None, t(20)),
        Err(SaveError::Invalid(_))
    ));
}

#[test]
fn corrupt_file_is_kept_and_not_overwritten() {
    let (root, dir) = fresh("corrupt");
    fs::create_dir_all(root.join("dictionary")).unwrap();
    fs::write(root.join(table::FILE), b"{not json").unwrap();
    let tb = table::load(&dir);
    assert!(tb.corrupt && tb.entries.is_empty());
    assert!(matches!(
        table::learn(&dir, "宇宙", "そら", How::Edited, None, t(1)),
        Err(SaveError::Corrupt)
    ));
    assert_eq!(fs::read(root.join(table::FILE)).unwrap(), b"{not json");
    // 清除：壞檔改名保留、寫空的
    let kept = table::clear(&dir, t(2)).unwrap().expect("改名保留");
    assert!(root.join(&kept).is_file());
    assert!(table::load(&dir).entries.is_empty() && !table::load(&dir).corrupt);
}

#[test]
fn newer_version_is_not_written_and_bad_entries_skipped() {
    let (root, dir) = fresh("newer");
    fs::create_dir_all(root.join("dictionary")).unwrap();
    fs::write(root.join(table::FILE), br#"{"version": 99, "entries": []}"#).unwrap();
    assert!(table::load(&dir).newer);
    assert!(matches!(
        table::remove(&dir, "宇宙", "そら"),
        Err(SaveError::Newer)
    ));
    fs::write(
        root.join(table::FILE),
        r#"{"version": 1, "entries": [
            {"surface": "宇宙", "reading": "そら", "how": "edited", "songs": 3, "recent": ["a"], "last": "2000-01-01T00:00:00Z"},
            {"surface": "宇宙", "reading": "宇宙", "how": "edited"},
            {"surface": "ok", "reading": "おけ", "how": "edited"},
            {"surface": "海", "reading": "うみ", "how": "magic"},
            7
        ]}"#,
    )
    .unwrap();
    let tb = table::load(&dir);
    assert_eq!(tb.entries.len(), 1);
    assert_eq!(tb.diagnostics.len(), 4);
}

#[test]
fn import_then_export() {
    let (_root, dir) = fresh("import");
    let p = table::parse_tsv("宇宙\tそら\n運命\tさだめ\n宇宙\tそら\n");
    let c = table::import(&dir, &p.rows, t(1)).unwrap();
    assert_eq!((c.added, c.existing, c.full), (2, 1, 0));
    let tb = table::load(&dir);
    assert!(tb.entries.iter().all(|e| e.how == How::Imported));
    assert_eq!(table::export_tsv(&tb), "宇宙\tそら\n運命\tさだめ\n");
}

#[test]
fn add_and_replace_keep_history() {
    let (_root, dir) = fresh("replace");
    assert!(table::add(&dir, "約束", "やくそく", t(1)).unwrap());
    assert!(
        !table::add(&dir, "約束", "やくそく", t(2)).unwrap(),
        "同一組不重複"
    );
    table::learn(&dir, "宇宙", "そら", How::Edited, Some("song-a"), t(3)).unwrap();
    table::learn(&dir, "宇宙", "うちゅう", How::Picked, None, t(4)).unwrap();
    // 改讀音：紀錄照舊
    assert!(table::replace(&dir, "宇宙", "そら", "ほし").unwrap());
    let tb = table::load(&dir);
    let e = tb.lookup("宇宙");
    let hoshi = e.iter().find(|x| x.reading == "ほし").unwrap();
    assert_eq!((hoshi.how, hoshi.songs), (How::Edited, 1));
    // 改成同寫法另一筆已有的讀音：併成一筆
    assert!(table::replace(&dir, "宇宙", "ほし", "うちゅう").unwrap());
    let tb = table::load(&dir);
    assert_eq!(tb.lookup("宇宙").len(), 1);
    assert_eq!(tb.lookup("宇宙")[0].how, How::Edited);
    // 原本那筆不見了
    assert!(!table::replace(&dir, "宇宙", "そら", "あ").unwrap());
    assert_eq!(tb.lookup("約束")[0].how, How::Added);
}
