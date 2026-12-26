//! 樣式包的讀取與安裝（sandbox-paths §2、§3.6）。只在 target/tmp 底下動。
//! 匯入的來源資料夾在工作目錄外（唯讀、不跟隨連結）；寫入只在工作目錄的 `skins/`。
#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::unwrap_used
)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use karastella_core::sandbox::{self, Policy, ReadFailure, RemoveOp, Sandbox};
use karastella_core::skin;

/// 每個測試一個乾淨的根：work/（工作目錄）、source/（匯入的來源，工作目錄外）、outside/（不得被動到）。
fn setup(name: &str) -> (PathBuf, PathBuf, PathBuf) {
    // CARGO_TARGET_TMPDIR 是建置時寫死的路徑；測試執行檔拿到別台裝置（Android 平板）跑時用 KARASTELLA_TEST_TMPDIR 指定
    let base = std::env::var_os("KARASTELLA_TEST_TMPDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")));
    let root = base.join("skins").join(name);
    let _ = fs::remove_dir_all(&root);
    for d in ["work", "source", "outside"] {
        fs::create_dir_all(root.join(d)).expect("建");
    }
    fs::write(root.join("outside").join("keep.txt"), b"original").expect("寫對照檔");
    (root.join("work"), root.join("source"), root.join("outside"))
}

fn outside_untouched(outside: &Path) {
    let names: Vec<String> = fs::read_dir(outside)
        .expect("列 outside")
        .map(|e| e.expect("項目").file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["keep.txt"], "outside 不得多出或少掉檔案");
    assert_eq!(fs::read(outside.join("keep.txt")).expect("讀"), b"original");
}

#[cfg(windows)]
fn junction(link: &Path, target: &Path) -> bool {
    let native = |p: &Path| p.to_string_lossy().replace('/', "\\");
    std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(native(link))
        .arg(native(target))
        .output()
        .is_ok_and(|o| o.status.success())
}

fn write_skin(dir: &Path, name: &str) {
    fs::create_dir_all(dir.join("docs")).expect("建");
    fs::write(
        dir.join("skin.toml"),
        format!("[skin]\nformat = 1\nname = \"{name}\"\n[overlay]\nalign = \"left\"\n"),
    )
    .expect("寫");
    fs::write(dir.join("docs").join("LICENSE.txt"), b"license").expect("寫");
    fs::write(dir.join("Thumbs.db"), b"junk").expect("寫");
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .expect("列")
        .map(|e| e.expect("項目").file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[test]
fn import_reads_once_and_installs_atomically() {
    let (work, source, outside) = setup("import");
    let src = source.join("Blue");
    write_skin(&src, "Blue");
    let got = skin::load_dir(&src, &[]).expect("驗證");
    assert_eq!(got.name, "Blue");
    assert!(got.files.contains_key("docs/LICENSE.txt") && !got.files.contains_key("Thumbs.db"));
    let sb = Sandbox::open(&work, &Policy::default()).expect("打開");
    sb.install_skin("Blue", &got.files, false).expect("安裝");
    assert_eq!(
        names(&work.join("skins")),
        vec!["Blue"],
        "沒有留下暫存資料夾"
    );
    assert_eq!(names(&work.join("skins/Blue")), vec!["docs", "skin.toml"]);
    // 同名、不取代：拒絕
    let e = sb
        .install_skin("Blue", &got.files, false)
        .expect_err("已經在");
    assert_eq!(e.code, "io.exists");
    // 取代：舊的換掉、不留暫存
    let mut v2 = got.files.clone();
    v2.insert(
        "skin.toml".into(),
        b"[skin]\nformat = 1\nname = \"Blue 2\"\n".to_vec(),
    );
    v2.remove("docs/LICENSE.txt");
    sb.install_skin("Blue", &v2, true).expect("取代");
    assert_eq!(names(&work.join("skins")), vec!["Blue"]);
    assert_eq!(names(&work.join("skins/Blue")), vec!["skin.toml"]);
    // 來源沒被動
    assert_eq!(names(&src), vec!["Thumbs.db", "docs", "skin.toml"]);
    // 不合的資料夾名
    for bad in ["..", ".hidden", "a/b", "CON"] {
        assert!(sb.install_skin(bad, &got.files, false).is_err(), "{bad}");
    }
    outside_untouched(&outside);
}

#[test]
fn leftover_temps_are_cleaned_and_bad_skins_can_be_deleted() {
    let (work, _source, outside) = setup("clean");
    fs::create_dir_all(work.join("skins/.importing-1234abcd/fonts")).expect("建");
    fs::write(work.join("skins/.importing-1234abcd/fonts/x.ttf"), b"x").expect("寫");
    fs::create_dir_all(work.join("skins/.replaced-0000ffff")).expect("建");
    fs::create_dir_all(work.join("skins/Broken")).expect("建");
    fs::write(work.join("skins/Broken/skin.toml"), b"not toml [").expect("寫");
    let sb = Sandbox::open(&work, &Policy::default()).expect("打開");
    assert_eq!(sb.clean_skin_temps(), 2);
    assert_eq!(names(&work.join("skins")), vec!["Broken"]);
    // 驗證不過的也刪得掉
    assert_eq!(
        skin::load_dir(&work.join("skins/Broken"), &[])
            .unwrap_err()
            .reason,
        "bad_manifest"
    );
    sb.remove(&RemoveOp::Skin("Broken".into())).expect("刪");
    assert!(names(&work.join("skins")).is_empty());
    outside_untouched(&outside);
}

#[test]
fn limits_are_checked_while_reading() {
    let (_work, source, outside) = setup("limits");
    let src = source.join("Deep");
    fs::create_dir_all(src.join("a/b/c/d")).expect("建");
    fs::write(src.join("skin.toml"), b"[skin]\nformat = 1\nname = \"x\"\n").expect("寫");
    fs::write(src.join("a/b/c/d/x.txt"), b"x").expect("寫");
    assert_eq!(skin::load_dir(&src, &[]).unwrap_err().reason, "too_deep");
    let src = source.join("Many");
    fs::create_dir_all(&src).expect("建");
    fs::write(src.join("skin.toml"), b"[skin]\nformat = 1\nname = \"x\"\n").expect("寫");
    for i in 0..skin::MAX_FILES {
        fs::write(src.join(format!("n{i}.txt")), b"").expect("寫");
    }
    assert_eq!(
        skin::load_dir(&src, &[]).unwrap_err().reason,
        "too_many_files"
    );
    outside_untouched(&outside);
}

/// Unix：不跟隨連結的讀法遇到符號連結要回 io.link（O_NOFOLLOW 的值照平台；值錯了開檔照樣成功、連結照樣跟，
/// 保護靜默失效——這支測試在每個 Unix 平台上確認它真的擋下）。
#[cfg(unix)]
#[test]
fn symlinks_are_refused_by_the_nofollow_read() {
    let (_work, source, outside) = setup("symlink");
    fs::write(outside.join("secret.txt"), b"x").expect("寫");
    let link = source.join("link.txt");
    std::os::unix::fs::symlink(outside.join("secret.txt"), &link).expect("建符號連結");
    match sandbox::read_nofollow_any(&link, 1024) {
        Err(ReadFailure::Io(e)) => assert_eq!(e.code, "io.link"),
        other => panic!("符號連結應該被擋下：{other:?}"),
    }
    // 一般檔照讀
    fs::write(source.join("plain.txt"), b"ok").expect("寫");
    assert_eq!(
        sandbox::read_nofollow_any(&source.join("plain.txt"), 1024).expect("讀"),
        b"ok"
    );
}

/// 樣式包裡放一個指向外面的 junction、樣式包資料夾本身就是 junction。
#[cfg(windows)]
#[test]
fn junctions_are_rejected_on_import_and_only_the_link_is_deleted() {
    let (work, source, outside) = setup("junction");
    // ① 來源樣式包裡有 junction：整份拒絕，不讀它指的地方
    let src = source.join("Sneaky");
    write_skin(&src, "Sneaky");
    assert!(
        junction(&src.join("docs").join("more"), &outside),
        "建 junction"
    );
    assert_eq!(skin::load_dir(&src, &[]).unwrap_err().reason, "link");
    // ② 來源資料夾本身是 junction
    let real = source.join("Real");
    write_skin(&real, "Real");
    assert!(junction(&source.join("Alias"), &real), "建 junction");
    assert_eq!(
        skin::load_dir(&source.join("Alias"), &[])
            .unwrap_err()
            .reason,
        "link"
    );
    // 不跟隨連結的讀法：junction 指的資料夾裡的檔讀不到（路徑本身是連結）
    match sandbox::read_nofollow_any(&source.join("Alias"), 1024) {
        Err(ReadFailure::Io(e)) => assert_eq!(e.code, "io.link"),
        other => panic!("{other:?}"),
    }
    // ③ skins/ 底下的樣式包資料夾本身是 junction：刪除只刪連結，目標完好
    fs::create_dir_all(work.join("skins")).expect("建");
    assert!(
        junction(&work.join("skins").join("Evil"), &outside),
        "建 junction"
    );
    let sb = Sandbox::open(&work, &Policy::default()).expect("打開");
    sb.remove(&RemoveOp::Skin("Evil".into()))
        .expect("刪連結本身");
    assert!(
        !work.join("skins/Evil").exists() && fs::symlink_metadata(work.join("skins/Evil")).is_err()
    );
    // ④ skins/ 裡的樣式包裡有 junction：刪整個資料夾時不進入連結
    fs::create_dir_all(work.join("skins/Inner")).expect("建");
    assert!(
        junction(&work.join("skins/Inner/link"), &outside),
        "建 junction"
    );
    sb.remove(&RemoveOp::Skin("Inner".into())).expect("刪");
    assert!(!work.join("skins/Inner").exists());
    // ⑤ skins/ 本身是 junction：安裝拒絕
    fs::remove_dir_all(work.join("skins")).expect("清");
    assert!(
        junction(&work.join("skins"), &work.join("..").join("work")),
        "建 junction"
    );
    let got = skin::load_dir(&real, &[]).expect("驗證");
    let e = sb
        .install_skin("Real", &got.files, false)
        .expect_err("skins 是連結");
    assert_eq!(e.code, "io.sandbox_denied");
    outside_untouched(&outside);
}

#[test]
fn a_regular_file_reads_normally_without_following() {
    let (_work, source, _outside) = setup("plain");
    fs::write(source.join("a.txt"), b"hello").expect("寫");
    assert_eq!(
        sandbox::read_nofollow_any(&source.join("a.txt"), 10).expect("讀"),
        b"hello"
    );
    match sandbox::read_nofollow_any(&source.join("a.txt"), 3) {
        Err(ReadFailure::TooLarge { .. }) => {}
        other => panic!("{other:?}"),
    }
    match sandbox::read_nofollow_any(&source, 10) {
        Err(ReadFailure::Io(e)) => assert_eq!(e.code, "io.is_directory"),
        other => panic!("{other:?}"),
    }
    let _ = BTreeMap::<String, Vec<u8>>::new();
}
