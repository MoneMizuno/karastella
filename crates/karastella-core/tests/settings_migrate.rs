//! 改名後的設定搬移（docs/design/branding.md §4）：舊的設定資料夾整個複製到新位置、逐檔核對、舊的保留。
//! 只用 `target/` 底下的暫存資料夾（把 `%LOCALAPPDATA%` 指到那裡），不碰這台電腦真正的設定資料夾。
#![allow(clippy::unwrap_used, clippy::disallowed_methods)]

use std::path::{Path, PathBuf};

use karastella_core::sandbox::copy_config_tree;
use karastella_core::settings::FILE_NAME;
use karastella_core::settings::location::{Env, Os};
use karastella_core::settings::migrate::{LEGACY_FILE_NAME, Migration, migrate_default};

fn base(name: &str) -> PathBuf {
    let b = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("settings-migrate")
        .join(name);
    let _ = std::fs::remove_dir_all(&b);
    std::fs::create_dir_all(&b).unwrap();
    b
}

fn env(local: &Path) -> Env {
    Env {
        os: Some(Os::Windows),
        local_app_data: Some(local.to_path_buf()),
        ..Env::default()
    }
}

/// 舊的設定資料夾：設定檔、紀錄、使用者字型（多層）、檔案鎖。
fn old_folder(local: &Path) -> PathBuf {
    let old = local.join("Kotonoha");
    std::fs::create_dir_all(old.join("records")).unwrap();
    std::fs::create_dir_all(old.join("fonts").join("家族").join("粗體")).unwrap();
    std::fs::write(
        old.join(LEGACY_FILE_NAME),
        "[general]\nui_language = \"ja\"\n",
    )
    .unwrap();
    std::fs::write(old.join(LEGACY_FILE_NAME).with_extension("toml.lock"), "").unwrap();
    std::fs::write(old.join("records").join("lyrics.json"), "{}").unwrap();
    std::fs::write(
        old.join("fonts").join("家族").join("粗體").join("a.otf"),
        vec![7u8; 200_000],
    )
    .unwrap();
    old
}

#[test]
fn the_old_folder_is_copied_and_kept() {
    let local = base("copied");
    let old = old_folder(&local);
    let got = migrate_default(&env(&local));
    assert_eq!(
        got,
        Migration::Copied {
            links: 0,
            from: old.clone(),
            files: 3
        }
    );
    let new = local.join("Karastella");
    // 設定檔複製成新的名稱，舊名稱那一份也在（整個資料夾照原樣複製）
    assert_eq!(
        std::fs::read_to_string(new.join(FILE_NAME)).unwrap(),
        "[general]\nui_language = \"ja\"\n"
    );
    assert!(new.join(LEGACY_FILE_NAME).is_file());
    assert_eq!(
        std::fs::read(new.join("fonts").join("家族").join("粗體").join("a.otf"))
            .unwrap()
            .len(),
        200_000
    );
    assert!(new.join("records").join("lyrics.json").is_file());
    // 檔案鎖不複製
    assert!(!new.join("kotonoha.toml.lock").exists());
    // 舊的資料夾原封不動，暫存資料夾不留
    assert!(old.join(LEGACY_FILE_NAME).is_file());
    assert!(old.join("kotonoha.toml.lock").is_file());
    assert!(!local.join("Karastella.migrating").exists());
}

#[test]
fn nothing_happens_when_the_new_folder_exists() {
    let local = base("exists");
    old_folder(&local);
    std::fs::create_dir_all(local.join("Karastella")).unwrap();
    assert_eq!(migrate_default(&env(&local)), Migration::NotNeeded);
    assert!(!local.join("Karastella").join(FILE_NAME).exists());
}

#[test]
fn nothing_happens_without_an_old_folder() {
    let local = base("none");
    assert_eq!(migrate_default(&env(&local)), Migration::NotNeeded);
    assert!(!local.join("Karastella").exists());
}

#[test]
fn a_leftover_temporary_folder_is_replaced() {
    let local = base("leftover");
    old_folder(&local);
    let tmp = local.join("Karastella.migrating");
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::write(tmp.join("half.bin"), "x").unwrap();
    assert!(matches!(
        migrate_default(&env(&local)),
        Migration::Copied { .. }
    ));
    assert!(!local.join("Karastella").join("half.bin").exists());
    assert!(!tmp.exists());
}

/// Studio 和桌面歌詞同時第一次開：只有一個搬，另一個等它做完就直接用；不留排隊的鎖檔與暫存資料夾。
#[test]
fn two_programs_starting_together_copy_once() {
    for round in 0..8 {
        let local = base(&format!("together-{round}"));
        old_folder(&local);
        let start = std::sync::Barrier::new(4);
        let got: Vec<Migration> = std::thread::scope(|s| {
            let all: Vec<_> = (0..4)
                .map(|_| {
                    s.spawn(|| {
                        start.wait();
                        migrate_default(&env(&local))
                    })
                })
                .collect();
            all.into_iter().map(|t| t.join().unwrap()).collect()
        });
        let copied = got
            .iter()
            .filter(|m| matches!(m, Migration::Copied { .. }))
            .count();
        assert_eq!(copied, 1, "{got:?}");
        assert!(
            !got.iter().any(|m| matches!(m, Migration::Failed { .. })),
            "{got:?}"
        );
        assert!(local.join("Karastella").join(FILE_NAME).is_file());
        assert!(!local.join("Karastella.migrating").exists());
        assert!(!local.join("Karastella.migrating.lock").exists());
    }
}

#[test]
fn copying_onto_an_existing_folder_is_refused() {
    let local = base("refuse");
    let old = old_folder(&local);
    let new = local.join("Karastella");
    std::fs::create_dir_all(&new).unwrap();
    assert!(copy_config_tree(&old, &new).is_err());
}

#[cfg(windows)]
#[test]
fn links_are_not_followed() {
    // 舊資料夾裡的連接點（junction）指到別處：不跟過去、不複製（mklink /J 不需要系統管理員）
    let local = base("links");
    let old = old_folder(&local);
    let outside = local.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.txt"), "x").unwrap();
    let ok = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(old.join("link"))
        .arg(&outside)
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        return; // 建不出連接點的環境：略過
    }
    let got = migrate_default(&env(&local));
    assert!(matches!(got, Migration::Copied { .. }), "{got:?}");
    assert!(!local.join("Karastella").join("link").exists());
}
