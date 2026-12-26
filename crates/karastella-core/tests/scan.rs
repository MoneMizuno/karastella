//! 資料夾的走訪、記住與核對（docs/spec/folder-scan.md）。只在 target/tmp 底下動。
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use karastella_core::sandbox::ConfigDir;
use karastella_core::scan::{self, STORE, Scanner, Stamp, TreeList, files_with};

fn setup(name: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("scan")
        .join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("建資料夾");
    root
}

/// 檔案系統的時刻沒有那麼細（Linux 約 4 毫秒）：每次變動之間隔一下，才分得出來。
fn tick() {
    std::thread::sleep(Duration::from_millis(20));
}

/// 測試用的憑據：修改時刻往前挪十秒（當作已經安定，不必真的等）；名稱含「記憶卡」的資料夾當作核對不了的磁碟。
fn stamp(dir: &Path) -> Option<Stamp> {
    if dir.to_string_lossy().contains("記憶卡") {
        return None;
    }
    let t = fs::metadata(dir).ok()?.modified().ok()?;
    let ns = t.duration_since(UNIX_EPOCH).ok()? - Duration::from_secs(10);
    Some(Stamp {
        changed_ns: i64::try_from(ns.as_nanos()).ok()?,
        id: 1,
    })
}

/// Windows 的 junction（不需要特權）。`mklink` 把 `/` 當成選項開頭，所以先換成 `\`
/// （`CARGO_TARGET_DIR` 用正斜線時，測試的暫存路徑就會帶 `/`）。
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

/// 「加入資料夾」（dialogs §9.1）：不限個數與層數、不跟隨 junction（不會繞圈）、可以中途停。
#[test]
fn listing_a_tree_has_no_limits_and_does_not_follow_links() {
    let work = setup("tree");
    let exts = ["lrc".to_string()];
    let mut deep = work.clone();
    for i in 0..12 {
        deep.push(format!("d{i}"));
    }
    fs::create_dir_all(&deep).expect("建深的資料夾");
    fs::write(deep.join("深.LRC"), b"").expect("寫檔");
    fs::write(deep.join("深.txt"), b"").expect("寫檔");
    for i in 0..300 {
        let d = work.join(format!("{:02}", i % 40));
        fs::create_dir_all(&d).expect("建資料夾");
        fs::write(d.join(format!("{i:03}.lrc")), b"").expect("寫檔");
    }
    fs::write(work.join("上.lrc"), b"").expect("寫檔");
    #[cfg(windows)]
    assert!(junction(&deep.join("loop"), &work), "建 junction");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&work, deep.join("loop")).expect("建連結");
    let all = files_with(&work, &exts, true, &|| false)
        .expect("列")
        .expect("沒有停");
    assert_eq!((all.files.len(), all.skipped), (302, 0));
    assert!(all.files.contains(&deep.join("深.LRC")));
    assert!(all.files.is_sorted());
    let top = files_with(&work, &exts, false, &|| false).expect("列");
    assert_eq!(top.map(|l| l.files.len()), Some(1));
    assert_eq!(files_with(&work, &exts, true, &|| true), Ok(None));
    assert!(files_with(&work.join("沒有"), &exts, true, &|| false).is_err());
    assert_eq!(
        files_with(&deep, &["srt".to_string()], true, &|| false),
        Ok(Some(TreeList::default()))
    );
}

/// 沒變過的不重讀；多了檔、少了檔、改了名、深處多了資料夾，馬上看得到；核對不了的磁碟每次都重讀。
#[test]
fn a_remembered_folder_is_checked_before_it_is_used() {
    scan::set_stamp_of(stamp);
    let work = setup("cache");
    for d in ["a/b", "c", "記憶卡"] {
        fs::create_dir_all(work.join(d)).expect("建資料夾");
        fs::write(work.join(d).join("1.lrc"), b"").expect("寫檔");
    }
    let list = |s: &Scanner| -> Vec<String> {
        let t = s
            .walk(&work, true, &|_| true, &|| false)
            .expect("走")
            .expect("沒有停");
        t.levels
            .iter()
            .flat_map(|(d, l)| l.files.iter().map(|f| d.join(f)))
            .map(|p| {
                let r = p.strip_prefix(&work).expect("在裡面");
                r.to_string_lossy().replace('\\', "/")
            })
            .collect()
    };
    let s = Scanner::default();
    let first = list(&s);
    assert_eq!(first, ["a/b/1.lrc", "c/1.lrc", "記憶卡/1.lrc"]);
    assert_eq!(s.counts(), (5, 0));
    // 第二次：只有核對不了的那一個重讀
    assert_eq!(list(&s), first);
    assert_eq!(s.counts(), (6, 4));
    // 各種變動都看得到
    tick();
    fs::write(work.join("a/b/2.lrc"), b"").expect("寫檔");
    assert_eq!(list(&s).len(), 4);
    tick();
    fs::rename(work.join("c/1.lrc"), work.join("c/9.lrc")).expect("改名");
    assert!(list(&s).contains(&"c/9.lrc".to_string()));
    tick();
    fs::remove_file(work.join("a/b/1.lrc")).expect("刪檔");
    fs::create_dir_all(work.join("a/b/x/y")).expect("建資料夾");
    fs::write(work.join("a/b/x/y/新.lrc"), b"").expect("寫檔");
    fs::write(work.join("記憶卡/2.lrc"), b"").expect("寫檔");
    let now = list(&s);
    assert_eq!(
        now,
        [
            "a/b/2.lrc",
            "a/b/x/y/新.lrc",
            "c/9.lrc",
            "記憶卡/1.lrc",
            "記憶卡/2.lrc"
        ]
    );
    // 關掉再開：讀回記得的，沒變的不重讀；期間變過的照樣看得到
    let cfg = ConfigDir::open(&setup("cache-config"), true).expect("設定資料夾");
    assert!(s.unsaved());
    s.save(&cfg).expect("寫");
    assert!(!s.unsaved());
    tick();
    fs::write(work.join("c/關掉時加的.lrc"), b"").expect("寫檔");
    let again = Scanner::default();
    again.load(&cfg);
    let got = list(&again);
    assert_eq!(got.len(), 6);
    assert!(got.contains(&"c/關掉時加的.lrc".to_string()));
    // 重讀的只有變過的 c 與記憶卡
    assert_eq!(again.counts().0, 2);
    // 壞掉的檔當沒有
    fs::write(cfg.path().join(STORE), b"karastella-folders 1\nE9\n").expect("寫檔");
    let broken = Scanner::default();
    broken.load(&cfg);
    assert_eq!(list(&broken), got);
    assert_eq!(broken.counts().1, 0);
}
