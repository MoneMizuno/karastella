//! 捷徑與登入時啟動（karastella-shell 的 shortcut；sandbox-paths §4 的具名例外）。只在測試的暫存資料夾裡建捷徑，
//! 不碰開始功能表、桌面、Startup。
#![cfg(windows)]
#![allow(clippy::disallowed_methods)]

use std::path::PathBuf;

use karastella_shell::ShellError;
use karastella_shell::shortcut::{
    App, ENTRIES, Place, Status, apply, apply_at, read_app_id, status_of, write,
};

fn dir(name: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("shortcut-tests")
        .join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("建資料夾");
    d
}

/// 執行檔的名稱和核心同一張表；自行建置的版本用自己的捷徑名稱，不動正式版的。
#[test]
fn names_match_the_core() {
    use karastella_core::brand;
    assert_eq!(App::Studio.exe(), brand::executable(brand::App::Studio));
    assert_eq!(App::Lyrics.exe(), brand::executable(brand::App::Lyrics));
    for app in [App::Studio, App::Lyrics] {
        assert_eq!(
            app.link().strip_suffix(".lnk"),
            app.exe().strip_suffix(".exe")
        );
    }
}

#[test]
fn writes_reads_and_only_touches_our_own_links() {
    let base = dir("own");
    let prog = base.join("Karastella");
    std::fs::create_dir_all(&prog).expect("建資料夾");
    std::fs::write(prog.join(App::Lyrics.exe()), b"x").expect("寫");
    let link = base.join("links").join("Karastella Lyrics.lnk");
    assert_eq!(
        status_of(&link, &prog, App::Lyrics).expect("讀"),
        Status::Missing
    );
    assert_eq!(
        apply_at(&link, &prog, App::Lyrics, true).expect("建"),
        Status::Current
    );
    assert_eq!(
        read_app_id(&link).expect("讀身分").as_deref(),
        Some("Karastella.Lyrics")
    );
    // 舊位置、改名前的執行檔名的我們的捷徑＝Stale，修復時換掉（docs/design/branding.md §3）
    let old = base.join("Old");
    std::fs::create_dir_all(&old).expect("建資料夾");
    std::fs::write(old.join("Kotonoha Lyrics.exe"), b"x").expect("寫");
    write(&link, &old.join("Kotonoha Lyrics.exe"), "Karastella.Lyrics").expect("寫舊的");
    assert!(matches!(
        status_of(&link, &prog, App::Lyrics).expect("讀"),
        Status::Stale(_)
    ));
    assert_eq!(
        apply_at(&link, &prog, App::Lyrics, true).expect("修"),
        Status::Current
    );
    // 別人的同名捷徑：建、刪都不動
    std::fs::write(base.join("other.exe"), b"x").expect("寫");
    write(&link, &base.join("other.exe"), "Someone.Else").expect("寫別人的");
    assert!(matches!(
        apply_at(&link, &prog, App::Lyrics, true).expect("不動"),
        Status::Other(_)
    ));
    assert!(matches!(
        apply_at(&link, &prog, App::Lyrics, false).expect("不刪"),
        Status::Other(_)
    ));
    assert!(link.is_file());
    // 我們的才刪
    write(&link, &prog.join(App::Lyrics.exe()), "Karastella.Lyrics").expect("寫");
    assert_eq!(
        apply_at(&link, &prog, App::Lyrics, false).expect("刪"),
        Status::Missing
    );
    assert!(!link.exists());
}

#[test]
fn only_the_five_named_entries_are_managed() {
    assert_eq!(ENTRIES.len(), 5);
    assert!(!ENTRIES.contains(&(Place::Startup, App::Studio)));
    let prog = dir("five");
    assert_eq!(
        apply(&prog, Place::Startup, App::Studio, true),
        Err(ShellError::Unsupported)
    );
}
