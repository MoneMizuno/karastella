//! 設定檔的讀寫（settings §5、§6）：在 `CARGO_TARGET_TMPDIR` 裡建設定資料夾實測。
#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

use karastella_core::sandbox::ConfigDir;
use karastella_core::settings::edit::Change;
use karastella_core::settings::store::{LOCK_NAME, SaveError, load, reset_corrupt, save};
use karastella_core::settings::{FileState, Settings, Value};

fn fresh(name: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("settings")
        .join(name);
    let _ = fs::remove_dir_all(&root);
    root
}

#[test]
fn creates_folder_and_file() {
    let root = fresh("create");
    let dir = ConfigDir::open(&root, true).expect("建設定資料夾");
    // 沒有檔：全部預設
    let l = load(&dir);
    assert_eq!(l.state, FileState::Ok);
    assert_eq!(Settings::resolve(&[&l.layer]), Settings::default());
    save(
        &dir,
        &[Change::set(&["output", "format"], Value::Str("srt".into()))],
    )
    .expect("存得了");
    let text = fs::read_to_string(root.join("karastella.toml")).unwrap();
    assert_eq!(text, "settings_version = 1\n\n[output]\nformat = \"srt\"\n");
    assert_eq!(Settings::resolve(&[&load(&dir).layer]).output.format, "srt");
    // 暫存檔沒有留下來
    let names: Vec<String> = fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        names.iter().all(|n| !n.contains("kotonoha-tmp")),
        "{names:?}"
    );
}

#[test]
fn keeps_hand_written_text() {
    let root = fresh("keep");
    fs::create_dir_all(&root).unwrap();
    let hand = "# 我自己寫的設定\nsettings_version = 1\n\n[output]\nnewline = \"crlf\"  # Windows 用\nformat = \"a2\"\n\n[mystery]\nfuture_key = 1\n";
    fs::write(root.join("karastella.toml"), hand).unwrap();
    let dir = ConfigDir::open(&root, false).unwrap();
    save(
        &dir,
        &[
            Change::set(&["output", "newline"], Value::Str("lf".into())),
            Change::reset(&["output", "format"]),
            Change::set(&["timing", "last_word_cap_ms"], Value::Int(7000)),
        ],
    )
    .expect("存得了");
    let text = fs::read_to_string(root.join("karastella.toml")).unwrap();
    assert_eq!(
        text,
        "# 我自己寫的設定\nsettings_version = 1\n\n[output]\nnewline = \"lf\"  # Windows 用\n\n[mystery]\nfuture_key = 1\n\n[timing]\nlast_word_cap_ms = 7000\n"
    );
}

#[test]
fn refuses_damaged_newer_and_invalid() {
    let root = fresh("refuse");
    fs::create_dir_all(&root).unwrap();
    let dir = ConfigDir::open(&root, false).unwrap();
    let change = [Change::set(&["output", "format"], Value::Str("ass".into()))];

    fs::write(root.join("karastella.toml"), "[output\n").unwrap();
    assert_eq!(save(&dir, &change), Err(SaveError::Corrupt));
    assert_eq!(
        fs::read_to_string(root.join("karastella.toml")).unwrap(),
        "[output\n"
    );
    // 改用預設值並把壞檔改名保留
    let t = UNIX_EPOCH + Duration::from_secs(946_684_800);
    let backup = reset_corrupt(&dir, t).expect("改名得了");
    assert_eq!(backup, "karastella.toml.broken-20000101-000000");
    assert_eq!(fs::read_to_string(root.join(&backup)).unwrap(), "[output\n");
    assert_eq!(
        fs::read_to_string(root.join("karastella.toml")).unwrap(),
        "settings_version = 1\n"
    );
    // 同一秒再壞一次：不覆寫第一份
    fs::write(root.join("karastella.toml"), "[[[\n").unwrap();
    let second = reset_corrupt(&dir, t).expect("改名得了");
    assert_eq!(second, "karastella.toml.broken-20000101-000000-2");

    fs::write(root.join("karastella.toml"), "settings_version = 9\n").unwrap();
    assert_eq!(save(&dir, &change), Err(SaveError::Newer));

    fs::write(root.join("karastella.toml"), "settings_version = 1\n").unwrap();
    let bad = [Change::set(&["output", "format"], Value::Str("lrc".into()))];
    assert_eq!(
        save(&dir, &bad),
        Err(SaveError::Invalid("output.format".into()))
    );
    let unknown = [Change::set(&["output", "colour"], Value::Str("red".into()))];
    assert!(matches!(save(&dir, &unknown), Err(SaveError::Invalid(_))));
    assert_eq!(
        fs::read_to_string(root.join("karastella.toml")).unwrap(),
        "settings_version = 1\n"
    );
}

#[test]
fn lock_blocks_a_second_writer() {
    let root = fresh("lock");
    let dir = ConfigDir::open(&root, true).unwrap();
    let held = dir
        .lock(LOCK_NAME, Duration::from_millis(10))
        .expect("第一把鎖");
    let other = ConfigDir::open(&root, false).unwrap();
    let e = other
        .lock(LOCK_NAME, Duration::from_millis(200))
        .expect_err("第二把等不到");
    assert_eq!(e.code, "io.locked");
    drop(held);
    other
        .lock(LOCK_NAME, Duration::from_millis(200))
        .expect("放掉後拿得到");
}

#[test]
fn names_stay_inside_the_folder() {
    let root = fresh("names");
    let dir = ConfigDir::open(&root, true).unwrap();
    dir.write_atomic("records/audio.json", b"{}")
        .expect("兩層可以");
    assert!(root.join("records").join("audio.json").is_file());
    for bad in ["../x.toml", "a/b/c.json", "", "records/..", "CON"] {
        assert!(dir.write_atomic(bad, b"x").is_err(), "{bad:?} 應該被擋");
    }
}

#[cfg(unix)]
#[test]
fn link_is_not_written() {
    let root = fresh("link");
    let dir = ConfigDir::open(&root, true).unwrap();
    let target = root.with_file_name("link-target.toml");
    fs::write(&target, "settings_version = 1\n").unwrap();
    std::os::unix::fs::symlink(&target, root.join("karastella.toml")).unwrap();
    let e = save(
        &dir,
        &[Change::set(&["output", "format"], Value::Str("srt".into()))],
    )
    .expect_err("連結不寫");
    assert!(matches!(e, SaveError::NotWritable(ref io) if io.code == "io.sandbox_denied"));
    assert_eq!(
        fs::read_to_string(&target).unwrap(),
        "settings_version = 1\n"
    );
}
