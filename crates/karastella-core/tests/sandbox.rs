//! 沙箱閘門（sandbox-paths §2、§3、§3.5、§3.6、§8）。只在 target/tmp 底下動。
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::fs;
use std::path::{Path, PathBuf};

use karastella_core::sandbox::{Policy, ReadFailure, RemoveOp, Sandbox, sweep_temps};

/// 每個測試一個乾淨的根：底下有 work/（工作目錄）與 outside/（不得被動到的對照資料夾）。
fn setup(name: &str) -> (PathBuf, PathBuf) {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("sandbox")
        .join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("work")).expect("建 work");
    fs::create_dir_all(root.join("outside")).expect("建 outside");
    fs::write(root.join("outside").join("keep.txt"), b"original").expect("寫對照檔");
    (root.join("work"), root.join("outside"))
}

fn open(work: &Path) -> Sandbox {
    Sandbox::open(work, &Policy::default()).expect("打開工作目錄")
}

fn outside_untouched(outside: &Path) {
    let names: Vec<String> = fs::read_dir(outside)
        .expect("列 outside")
        .map(|e| e.expect("項目").file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["keep.txt"], "outside 不得多出或少掉檔案");
    assert_eq!(
        fs::read(outside.join("keep.txt")).expect("讀對照檔"),
        b"original"
    );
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

/// 指向資料夾的符號連結；沒有權限時回 false（呼叫端印「略過」）。
fn symlink_dir(link: &Path, target: &Path) -> bool {
    #[cfg(windows)]
    return std::os::windows::fs::symlink_dir(target, link).is_ok();
    #[cfg(unix)]
    return std::os::unix::fs::symlink(target, link).is_ok();
}

fn symlink_file(link: &Path, target: &Path) -> bool {
    #[cfg(windows)]
    return std::os::windows::fs::symlink_file(target, link).is_ok();
    #[cfg(unix)]
    return std::os::unix::fs::symlink(target, link).is_ok();
}

#[test]
fn added_folder_removes_its_copy_and_listing_only() {
    let (work, _outside) = setup("added_folder");
    let sb = open(&work);
    sb.create_dir_all(&work.join("folders/Anime/x"))
        .expect("建");
    sb.create_dir_all(&work.join("folders/Other")).expect("建");
    sb.write_atomic(&work.join("folders/Anime/x/a.flac"), b"audio")
        .expect("寫");
    sb.write_atomic(
        &work.join("folders/Anime.tsv"),
        b"x/a.flac\t5\tcontent://x\n",
    )
    .expect("寫");
    sb.write_atomic(&work.join("folders/Other/b.flac"), b"keep")
        .expect("寫");
    sb.remove(&RemoveOp::AddedFolder("Anime".into()))
        .expect("刪");
    assert!(!work.join("folders/Anime").exists());
    assert!(!work.join("folders/Anime.tsv").exists());
    assert!(work.join("folders/Other/b.flac").exists(), "別的資料夾不動");
    sb.remove(&RemoveOp::AddedFolder("Anime".into()))
        .expect("已經不在也算成功");
    for bad in ["..", "a/b", ""] {
        assert!(
            sb.remove(&RemoveOp::AddedFolder(bad.into())).is_err(),
            "{bad:?}"
        );
    }
    assert!(work.join("folders/Other/b.flac").exists());
}

#[test]
fn write_atomic_from_streams_and_keeps_the_target_on_failure() {
    struct Broken(usize);
    impl std::io::Read for Broken {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.0 == 0 {
                return Err(std::io::Error::other("讀到一半斷了"));
            }
            self.0 -= 1;
            buf[0] = b'x';
            Ok(1)
        }
    }
    let (work, _outside) = setup("write_from");
    let sb = open(&work);
    let target = work.join("song.flac");
    let big = vec![7u8; 300_000];
    sb.write_atomic_from(&target, &mut big.as_slice())
        .expect("串流寫入");
    assert_eq!(fs::read(&target).expect("讀").len(), 300_000);
    assert!(sb.write_atomic_from(&target, &mut Broken(5)).is_err());
    assert_eq!(
        fs::read(&target).expect("讀").len(),
        300_000,
        "失敗時目標不動"
    );
    let names: Vec<String> = sb
        .list_dir(&work)
        .expect("列")
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, vec!["song.flac"], "不留暫存檔");
}

#[test]
fn write_atomic_creates_and_replaces_without_leftovers() {
    let (work, outside) = setup("write");
    let sb = open(&work);
    let target = work.join("a.lrc");
    sb.write_atomic(&target, b"one").expect("第一次寫");
    sb.write_atomic(&target, "二".as_bytes()).expect("取代");
    assert_eq!(fs::read(&target).expect("讀"), "二".as_bytes());
    let names: Vec<String> = sb
        .list_dir(&work)
        .expect("列")
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, vec!["a.lrc"], "不留暫存檔");
    sb.create_dir_all(&work.join("sub/deeper"))
        .expect("建中間層");
    sb.write_atomic(Path::new("sub/deeper/b.srt"), b"x")
        .expect("相對路徑寫入");
    assert!(work.join("sub/deeper/b.srt").is_file());
    outside_untouched(&outside);
}

#[test]
fn writes_outside_are_denied() {
    let (work, outside) = setup("outside");
    let sb = open(&work);
    let e = sb
        .write_atomic(&outside.join("x.lrc"), b"x")
        .expect_err("工作目錄外");
    assert_eq!(e.code, "io.sandbox_denied");
    let e = sb
        .write_atomic(Path::new("../outside/x.lrc"), b"x")
        .expect_err("用 .. 越界");
    assert_eq!(e.code, "io.sandbox_denied");
    outside_untouched(&outside);
}

#[cfg(windows)]
#[test]
fn junction_pointing_outside_is_denied_but_readable() {
    let (work, outside) = setup("junction");
    assert!(junction(&work.join("j"), &outside), "建 junction");
    let sb = open(&work);
    let e = sb
        .write_atomic(&work.join("j").join("x.lrc"), b"x")
        .expect_err("經 junction 出界");
    assert_eq!(e.code, "io.sandbox_denied");
    // 讀取照常（§2）
    let bytes = sb
        .read(&work.join("j").join("keep.txt"), 1024)
        .expect("讀得到");
    assert_eq!(bytes, b"original");
    outside_untouched(&outside);
}

#[cfg(windows)]
#[test]
fn junction_pointing_inside_is_allowed() {
    let (work, outside) = setup("junction-in");
    fs::create_dir_all(work.join("real")).expect("建 real");
    assert!(
        junction(&work.join("alias"), &work.join("real")),
        "建 junction"
    );
    let sb = open(&work);
    sb.write_atomic(&work.join("alias").join("x.lrc"), b"x")
        .expect("指向內部的連結可以用");
    assert!(work.join("real").join("x.lrc").is_file());
    outside_untouched(&outside);
}

#[test]
fn symlinks_outside_denied_and_link_target_replaced_not_written_through() {
    let (work, outside) = setup("symlink");
    if !symlink_dir(&work.join("s"), &outside) {
        eprintln!("略過：這台電腦不能建立符號連結（Windows 需要開發人員模式）");
        return;
    }
    let sb = open(&work);
    let e = sb
        .write_atomic(&work.join("s").join("x.lrc"), b"x")
        .expect_err("經符號連結出界");
    assert_eq!(e.code, "io.sandbox_denied");
    // 要寫的檔本身是指到外面的連結：改名取代連結本身，外面的檔不變（§3.2）
    assert!(
        symlink_file(&work.join("f.lrc"), &outside.join("keep.txt")),
        "建檔案連結"
    );
    let note = sb
        .write_atomic(&work.join("f.lrc"), b"new")
        .expect("取代連結");
    assert!(note.replaced_link);
    assert_eq!(fs::read(work.join("f.lrc")).expect("讀"), b"new");
    assert!(
        !fs::symlink_metadata(work.join("f.lrc"))
            .expect("中繼資料")
            .file_type()
            .is_symlink()
    );
    outside_untouched(&outside);
}

#[test]
fn hard_link_is_replaced_not_written_through() {
    let (work, outside) = setup("hardlink");
    fs::write(work.join("h.lrc"), b"old").expect("寫");
    fs::hard_link(work.join("h.lrc"), outside.join("other-name.txt")).expect("建硬連結");
    let sb = open(&work);
    sb.write_atomic(&work.join("h.lrc"), b"new").expect("寫");
    assert_eq!(
        fs::read(outside.join("other-name.txt")).expect("讀"),
        b"old",
        "外面的名字還是舊內容"
    );
    fs::remove_file(outside.join("other-name.txt")).expect("清掉");
    outside_untouched(&outside);
}

#[test]
fn invalid_names_are_rejected() {
    let (work, _) = setup("names");
    let sb = open(&work);
    for bad in ["CON.lrc", "ABCDEF~1.LRC", "a|b.lrc", "end."] {
        let e = sb.write_atomic(&work.join(bad), b"x").expect_err(bad);
        assert_eq!(e.code, "io.invalid_name", "{bad}");
    }
    // 檔名的上限：Windows 算 UTF-16 碼元、其他系統算位元組（每個字 3 個位元組）
    let long = "あ".repeat(if cfg!(windows) { 256 } else { 86 });
    let e = sb
        .write_atomic(&work.join(long), b"x")
        .expect_err("檔名太長");
    assert_eq!(e.code, "io.invalid_name");
}

/// 上一次沒寫完就中斷留下的暫存檔（sandbox-paths §3.2）：只清樣式符合、放了一小時以上的一般檔案，不往下找、不出工作目錄。
#[test]
fn stale_temporary_files_are_swept() {
    let (work, outside) = setup("sweep");
    for d in ["autosave", "songs", "songs/deeper"] {
        fs::create_dir_all(work.join(d)).expect("建資料夾");
    }
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(7200);
    let put = |rel: &str, stale: bool| {
        let p = work.join(rel);
        fs::write(&p, b"x").expect("寫檔");
        if stale {
            fs::File::options()
                .write(true)
                .open(&p)
                .and_then(|f| f.set_modified(old))
                .expect("改時刻");
        }
        p
    };
    let gone = [
        ".a.lrc.kotonoha-1234-0a1b2c3d.kotonoha-tmp",
        "autosave/.x.kstproj.kotonoha-9-ffffffff.kotonoha-tmp",
        "songs/.b.srt.kotonoha-77-00000000.kotonoha-tmp",
    ]
    .map(|n| put(n, true));
    let kept = [
        // 還新的（可能別的程式正在寫）、樣式不完全一樣的、更深的資料夾裡的
        put(".c.lrc.kotonoha-1234-0a1b2c3d.kotonoha-tmp", false),
        put("a.lrc", true),
        put(".a.lrc.kotonoha-tmp", true),
        put(".a.lrc.kotonoha-12x4-0a1b2c3d.kotonoha-tmp", true),
        put(".a.lrc.kotonoha-1234-0a1b2c3.kotonoha-tmp", true),
        put("songs/deeper/.d.lrc.kotonoha-1-0a1b2c3d.kotonoha-tmp", true),
    ];
    let dirs = [work.join("songs"), outside.clone(), work.join("songs")];
    assert_eq!(sweep_temps(&work, &Policy::default(), &dirs), 3);
    for p in &gone {
        assert!(!p.exists(), "{}", p.display());
    }
    for p in &kept {
        assert!(p.exists(), "{}", p.display());
    }
    outside_untouched(&outside);
    assert_eq!(sweep_temps(&work, &Policy::default(), &dirs), 0);
}

/// Unix：取代既有的檔時沿用它的權限位元。
#[cfg(unix)]
#[test]
fn replacing_a_file_keeps_its_mode() {
    use std::os::unix::fs::PermissionsExt;
    let (work, _) = setup("mode");
    let p = work.join("private.lrc");
    fs::write(&p, b"old").expect("寫檔");
    fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).expect("改權限");
    open(&work).write_atomic(&p, b"new").expect("寫得進去");
    let mode = fs::metadata(&p).expect("讀權限").permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn read_limits_and_types() {
    let (work, _) = setup("read");
    fs::write(work.join("big.lrc"), vec![b'a'; 100]).expect("寫");
    let sb = open(&work);
    assert_eq!(
        sb.read(&work.join("big.lrc"), 100).expect("剛好").len(),
        100
    );
    match sb.read(&work.join("big.lrc"), 99) {
        Err(ReadFailure::TooLarge {
            limit: 99,
            actual: 100,
        }) => {}
        other => panic!("應該是 TooLarge：{other:?}"),
    }
    match sb.read(&work, 10) {
        Err(ReadFailure::Io(e)) => assert!(
            e.code == "io.is_directory" || e.code == "io.permission_denied",
            "{e}"
        ),
        other => panic!("資料夾不能讀：{other:?}"),
    }
    match sb.read(&work.join("missing.lrc"), 10) {
        Err(ReadFailure::Io(e)) => assert_eq!(e.code, "io.not_found"),
        other => panic!("{other:?}"),
    }
    #[cfg(windows)]
    match sb.read(Path::new("CON"), 10) {
        Err(ReadFailure::Io(e)) => assert_eq!(e.code, "io.invalid_name"),
        other => panic!("裝置名稱：{other:?}"),
    }
}

#[test]
fn workdir_policy_is_enforced_by_the_core() {
    let (work, outside) = setup("policy");
    fs::create_dir_all(work.join("cfg")).expect("建");
    let p = Policy {
        config_dir: Some(work.join("cfg")),
        ..Policy::default()
    };
    assert_eq!(
        Sandbox::open(&work, &p).expect_err("包含設定資料夾").code,
        "io.sandbox_denied"
    );
    let p = Policy {
        plugin_dirs: vec![work.clone()],
        ..Policy::default()
    };
    assert_eq!(
        Sandbox::open(&work.join("cfg"), &p)
            .expect_err("位於外掛搜尋路徑之內")
            .code,
        "io.sandbox_denied"
    );
    let p = Policy {
        config_dir: Some(outside.clone()),
        ..Policy::default()
    };
    assert!(Sandbox::open(&work, &p).is_ok(), "不相干的設定資料夾沒關係");
}

#[test]
fn named_removals_only() {
    let (work, outside) = setup("remove");
    fs::create_dir_all(work.join("skins/blue")).expect("建");
    fs::write(work.join("skins/blue/skin.toml"), b"x").expect("寫");
    fs::create_dir_all(work.join("autosave")).expect("建");
    fs::write(work.join("autosave/old.ktnproj"), b"x").expect("寫");
    let sb = open(&work);
    sb.remove(&RemoveOp::Skin("blue".into())).expect("刪樣式包");
    assert!(!work.join("skins/blue").exists());
    sb.remove(&RemoveOp::AutosaveFile("old.ktnproj".into()))
        .expect("刪舊份");
    let e = sb
        .remove(&RemoveOp::AutosaveFile("../outside/keep.txt".into()))
        .expect_err("越界");
    assert_eq!(e.code, "io.sandbox_denied");
    let e = sb.remove(&RemoveOp::Skin("..".into())).expect_err("名稱");
    assert_eq!(e.code, "io.invalid_name");
    // opened/ 底下的一個檔（Android 選檔複製進來的舊檔）
    fs::create_dir_all(work.join("opened")).expect("建");
    fs::write(work.join("opened/old.flac"), b"x").expect("寫");
    sb.remove(&RemoveOp::OpenedFile("old.flac".into()))
        .expect("刪 opened 的舊檔");
    assert!(!work.join("opened/old.flac").exists());
    let e = sb
        .remove(&RemoveOp::OpenedFile("../outside/keep.txt".into()))
        .expect_err("越界");
    assert_eq!(e.code, "io.sandbox_denied");
    // 同名的檔放在 opened/<數字>/：只准一層、只准數字
    fs::create_dir_all(work.join("opened/2/3")).expect("建");
    fs::create_dir_all(work.join("opened/x")).expect("建");
    for f in ["2/01.wav", "2/3/01.wav", "x/01.wav"] {
        fs::write(work.join("opened").join(f), b"x").expect("寫");
    }
    sb.remove(&RemoveOp::OpenedFile("2/01.wav".into()))
        .expect("刪數字資料夾裡的");
    assert!(!work.join("opened/2/01.wav").exists());
    for bad in [
        "2/3/01.wav",
        "x/01.wav",
        "../2/01.wav",
        "2/../../keep.txt",
        "2/..",
    ] {
        let e = sb.remove(&RemoveOp::OpenedFile(bad.into())).expect_err(bad);
        assert_eq!(e.code, "io.sandbox_denied", "{bad}");
    }
    assert!(work.join("opened/2/3/01.wav").exists() && work.join("opened/x/01.wav").exists());
    // playlists/ 底下的一個清單檔（播放器刪除清單、改名）；不是 .m3u8、越界、多層都拒絕
    fs::create_dir_all(work.join("playlists")).expect("建");
    fs::write(work.join("playlists/通勤.m3u8"), b"#EXTM3U\n").expect("寫");
    fs::write(work.join("playlists/keep.txt"), b"x").expect("寫");
    sb.remove(&RemoveOp::Playlist("通勤.m3u8".into()))
        .expect("刪清單");
    assert!(!work.join("playlists/通勤.m3u8").exists());
    for bad in ["keep.txt", "../outside/keep.m3u8", "a/b.m3u8"] {
        let e = sb.remove(&RemoveOp::Playlist(bad.into())).expect_err(bad);
        assert_eq!(e.code, "io.sandbox_denied", "{bad}");
    }
    assert!(work.join("playlists/keep.txt").exists());
    outside_untouched(&outside);
}

#[cfg(windows)]
#[test]
fn removing_a_skin_that_is_a_junction_does_not_touch_its_target() {
    let (work, outside) = setup("remove-junction");
    fs::create_dir_all(work.join("skins")).expect("建");
    assert!(
        junction(&work.join("skins").join("evil"), &outside),
        "建 junction"
    );
    let sb = open(&work);
    let _ = sb.remove(&RemoveOp::Skin("evil".into()));
    outside_untouched(&outside);
}

/// Windows 會把 `a:b.lrc` 解讀成「A 磁碟機的相對路徑」：不在工作目錄內，擋下。
#[cfg(windows)]
#[test]
fn drive_relative_path_is_denied() {
    let (work, outside) = setup("drive-relative");
    let sb = open(&work);
    let e = sb
        .write_atomic(&work.join("a:b.lrc"), b"x")
        .expect_err("磁碟機相對路徑");
    assert_eq!(e.code, "io.sandbox_denied");
    outside_untouched(&outside);
}

#[test]
fn checking_a_workdir_sorts_out_each_case_and_leaves_nothing_behind() {
    use karastella_core::sandbox::{WorkdirCheck, check_workdir};
    let (work, outside) = setup("check-workdir");
    let none = Policy::default();
    assert_eq!(check_workdir(&work, &none), WorkdirCheck::Ok);
    assert_eq!(
        fs::read_dir(&work).expect("讀 work").count(),
        0,
        "檢查不留下檔案"
    );
    assert_eq!(
        check_workdir(&work.join("missing"), &none),
        WorkdirCheck::Missing
    );
    assert_eq!(
        check_workdir(&outside.join("keep.txt"), &none),
        WorkdirCheck::NotDirectory
    );
    // 設定資料夾、程式資料夾：等於、包含或在裡面都擋
    let inner = work.join("inner");
    fs::create_dir_all(&inner).expect("建 inner");
    let cfg = Policy {
        config_dir: Some(inner.clone()),
        ..Policy::default()
    };
    assert_eq!(
        check_workdir(&work, &cfg),
        WorkdirCheck::Denied("settings_folder")
    );
    assert_eq!(
        check_workdir(&inner, &cfg),
        WorkdirCheck::Denied("settings_folder")
    );
    let prog = Policy {
        program_dir: Some(work.clone()),
        ..Policy::default()
    };
    assert_eq!(
        check_workdir(&inner, &prog),
        WorkdirCheck::Denied("program_folder")
    );
    let plug = Policy {
        plugin_dirs: vec![inner.clone()],
        ..Policy::default()
    };
    assert_eq!(
        check_workdir(&work, &plug),
        WorkdirCheck::Denied("plugin_path")
    );
    assert_eq!(check_workdir(&outside, &plug), WorkdirCheck::Ok);
    // 磁碟根目錄要確認；確認過才往下檢查
    let root = work.ancestors().last().expect("根").to_path_buf();
    assert_eq!(check_workdir(&root, &none), WorkdirCheck::NeedsConfirm);
    outside_untouched(&outside);
}

/// 目標一時被別的程式開著（不准別人刪除、改名）：稍等就存得進去；一直開著時回錯誤，原檔不動、不留暫存檔。
#[cfg(windows)]
#[test]
fn a_target_held_open_by_another_program_is_retried() {
    use std::os::windows::fs::OpenOptionsExt;
    use std::time::{Duration, Instant};
    let (work, outside) = setup("held-open");
    let sb = open(&work);
    let p = work.join("song.lrc");
    fs::write(&p, b"old").expect("寫原檔");
    let hold = || {
        fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&p)
            .expect("佔住")
    };
    let held = hold();
    let t = Instant::now();
    assert!(sb.write_atomic(&p, b"new").is_err());
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    drop(held);
    assert_eq!(fs::read(&p).expect("讀"), b"old");
    assert_eq!(fs::read_dir(&work).expect("列").count(), 1, "暫存檔要清掉");
    let held = hold();
    let other = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(60));
        drop(held);
    });
    sb.write_atomic(&p, b"new").expect("放開之後就存得進去");
    other.join().expect("等另一條");
    assert_eq!(fs::read(&p).expect("讀"), b"new");
    outside_untouched(&outside);
}
