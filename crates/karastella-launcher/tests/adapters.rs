//! 外掛安裝輔助程式的邏輯：假的播放器資料夾、假的「執行中」與版本。
//! 只用 `target/` 底下的暫存資料夾。

// 測試自己排播放器與程式資料夾（只在 target/ 的暫存資料夾裡）
#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::cell::Cell;
use std::path::{Path, PathBuf};

use karastella_launcher::adapters::{self, Env, code};

struct Fake {
    running: Cell<bool>,
    major: Option<u16>,
}

impl Env for Fake {
    fn running(&self, _exe: &Path) -> bool {
        self.running.get()
    }
    fn major_version(&self, _exe: &Path) -> Option<u16> {
        self.major
    }
}

fn fake() -> Fake {
    Fake {
        running: Cell::new(false),
        major: Some(3),
    }
}

/// 一組全新的播放器資料夾＋程式資料夾。
fn setup(name: &str) -> (PathBuf, PathBuf, PathBuf) {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("adapters-tests")
        .join(name);
    let _ = std::fs::remove_dir_all(&base);
    let player = base.join("player");
    let app = base.join("app");
    std::fs::create_dir_all(&player).unwrap();
    for (dir, file, body) in [
        ("winamp", "gen_karastella.dll", "winamp-plugin"),
        ("vlc", "libkarastella_plugin.dll", "vlc-plugin"),
        ("aimp/aimp_karastella", "aimp_karastella.dll", "aimp-plugin"),
    ] {
        let d = app.join("adapters").join(dir);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(file), body).unwrap();
    }
    (base, player, app)
}

fn hash(s: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[test]
fn refuses_folder_without_the_player() {
    let (_b, player, app) = setup("not_player");
    assert_eq!(
        adapters::install(&fake(), "vlc", &player, &app, &[]),
        code::NOT_PLAYER
    );
    assert!(!app.join(adapters::RECORD).exists());
}

#[test]
fn installs_records_and_verifies() {
    let (_b, player, app) = setup("install");
    std::fs::write(player.join("vlc.exe"), "x").unwrap();
    assert_eq!(
        adapters::verify(&fake(), "vlc", &player, &app),
        code::NOT_INSTALLED
    );
    assert_eq!(
        adapters::install(&fake(), "vlc", &player, &app, &[]),
        code::OK
    );
    let dest = player.join("plugins/control/libkarastella_plugin.dll");
    assert_eq!(std::fs::read_to_string(&dest).unwrap(), "vlc-plugin");
    assert_eq!(adapters::verify(&fake(), "vlc", &player, &app), code::OK);
    let rec = adapters::read_record(&app);
    assert_eq!(rec.len(), 1);
    assert_eq!(rec[0].player, "vlc");
    // 記錄是一行的 JSON（安裝程式用字串比對找播放器）
    let text = std::fs::read_to_string(app.join(adapters::RECORD)).unwrap();
    assert!(!text.contains('\n') && text.contains("\"player\":\"vlc\""));
    // 再裝一次：已經是這一版，照樣成功、記錄不重複
    assert_eq!(
        adapters::install(&fake(), "vlc", &player, &app, &[]),
        code::OK
    );
    assert_eq!(adapters::read_record(&app).len(), 1);
}

#[test]
fn vlc4_is_unsupported() {
    let (_b, player, app) = setup("vlc4");
    std::fs::write(player.join("vlc.exe"), "x").unwrap();
    let env = Fake {
        running: Cell::new(false),
        major: Some(4),
    };
    assert_eq!(
        adapters::install(&env, "vlc", &player, &app, &[]),
        code::UNSUPPORTED
    );
    assert!(!player.join("plugins").exists());
}

#[test]
fn running_player_is_left_alone() {
    let (_b, player, app) = setup("running");
    std::fs::write(player.join("winamp.exe"), "x").unwrap();
    let env = fake();
    env.running.set(true);
    assert_eq!(
        adapters::install(&env, "winamp", &player, &app, &[]),
        code::RUNNING
    );
    assert!(!player.join("Plugins/gen_karastella.dll").exists());
}

#[test]
fn foreign_file_is_not_overwritten() {
    let (_b, player, app) = setup("conflict");
    std::fs::write(player.join("winamp.exe"), "x").unwrap();
    std::fs::create_dir_all(player.join("Plugins")).unwrap();
    std::fs::write(player.join("Plugins/gen_karastella.dll"), "someone else").unwrap();
    assert_eq!(
        adapters::install(&fake(), "winamp", &player, &app, &[]),
        code::CONFLICT
    );
    assert_eq!(
        std::fs::read_to_string(player.join("Plugins/gen_karastella.dll")).unwrap(),
        "someone else"
    );
}

#[test]
fn our_older_version_is_replaced() {
    let (_b, player, app) = setup("upgrade");
    std::fs::write(player.join("AIMP.exe"), "x").unwrap();
    assert_eq!(
        adapters::install(&fake(), "aimp", &player, &app, &[]),
        code::OK
    );
    // 新版的外掛
    std::fs::write(
        app.join("adapters/aimp/aimp_karastella/aimp_karastella.dll"),
        "aimp-plugin-v2",
    )
    .unwrap();
    assert_eq!(
        adapters::install(&fake(), "aimp", &player, &app, &[]),
        code::OK
    );
    let dest = player.join("Plugins/aimp_karastella/aimp_karastella.dll");
    assert_eq!(std::fs::read_to_string(dest).unwrap(), "aimp-plugin-v2");
    assert_eq!(adapters::read_record(&app).len(), 1);
}

#[test]
fn source_must_match_the_built_in_hash() {
    let (_b, player, app) = setup("hash");
    std::fs::write(player.join("vlc.exe"), "x").unwrap();
    let good = vec![("libkarastella_plugin.dll".to_string(), hash("vlc-plugin"))];
    let bad = vec![("libkarastella_plugin.dll".to_string(), hash("other"))];
    assert_eq!(
        adapters::install(&fake(), "vlc", &player, &app, &bad),
        code::HASH_MISMATCH
    );
    assert!(!player.join("plugins").exists());
    assert_eq!(
        adapters::install(&fake(), "vlc", &player, &app, &good),
        code::OK
    );
}

#[test]
fn uninstall_removes_only_untouched_files() {
    let (_b, player, app) = setup("uninstall");
    std::fs::write(player.join("vlc.exe"), "x").unwrap();
    std::fs::write(player.join("winamp.exe"), "x").unwrap();
    std::fs::write(player.join("AIMP.exe"), "x").unwrap();
    for id in ["vlc", "winamp", "aimp"] {
        assert_eq!(adapters::install(&fake(), id, &player, &app, &[]), code::OK);
    }
    // 你換過的那一份不刪
    std::fs::write(player.join("Plugins/gen_karastella.dll"), "replaced by you").unwrap();
    let (rc, left) = adapters::uninstall(&fake(), &app, &[]);
    assert_eq!((rc, left), (code::OK, 0));
    assert!(
        !player
            .join("plugins/control/libkarastella_plugin.dll")
            .exists()
    );
    assert!(
        !player.join("Plugins/aimp_karastella").exists(),
        "AIMP 的空資料夾一起刪"
    );
    assert_eq!(
        std::fs::read_to_string(player.join("Plugins/gen_karastella.dll")).unwrap(),
        "replaced by you"
    );
    assert!(!app.join(adapters::RECORD).exists());
}

#[test]
fn uninstall_ignores_forged_record_entries() {
    let (_b, player, app) = setup("forged");
    // 記錄被改成指向別的檔：檔名不是外掛的檔名，或雜湊不是這一版的外掛 → 都不刪
    let victim = player.join("important.txt");
    std::fs::write(&victim, "keep me").unwrap();
    let victim2 = player.join("Plugins/gen_karastella.dll");
    std::fs::create_dir_all(victim2.parent().unwrap()).unwrap();
    std::fs::write(&victim2, "keep me too").unwrap();
    let text = serde_json::json!({"version": 1, "entries": [
        {"player": "winamp", "path": victim.display().to_string(), "sha256": hash("keep me")},
        {"player": "winamp", "path": victim2.display().to_string(), "sha256": hash("keep me too")},
    ]});
    std::fs::write(app.join(adapters::RECORD), text.to_string()).unwrap();
    let known = vec![("gen_karastella.dll".to_string(), hash("winamp-plugin"))];
    let _ = adapters::uninstall(&fake(), &app, &known);
    assert!(victim.exists());
    assert!(victim2.exists());
}

#[test]
fn uninstall_keeps_record_when_player_is_running() {
    let (_b, player, app) = setup("uninstall_running");
    std::fs::write(player.join("vlc.exe"), "x").unwrap();
    assert_eq!(
        adapters::install(&fake(), "vlc", &player, &app, &[]),
        code::OK
    );
    let env = fake();
    env.running.set(true);
    let (rc, left) = adapters::uninstall(&env, &app, &[]);
    assert_eq!((rc, left), (code::RUNNING, 1));
    assert!(
        player
            .join("plugins/control/libkarastella_plugin.dll")
            .exists()
    );
    assert_eq!(adapters::read_record(&app).len(), 1);
}

#[test]
fn usage_errors() {
    assert_eq!(adapters::main_with(&[], None), code::USAGE);
    assert_eq!(
        adapters::main_with(
            &["install".into(), "foobar".into(), "a".into(), "b".into()],
            None
        ),
        code::USAGE
    );
    assert!(adapters::known_hashes(Some("a.dll=zz;b.dll=")).is_empty());
}

#[cfg(windows)]
#[test]
fn the_real_system_checks_work() {
    let env = adapters::System;
    // 這個測試程式自己正在執行；不存在的路徑沒有
    let me = std::env::current_exe().unwrap();
    assert!(env.running(&me));
    assert!(!env.running(Path::new(r"C:\no\such\player.exe")));
    // 系統的檔案會被相容性的「版本假報」改掉（沒宣告 Windows 10 的程式讀 notepad.exe 得到 6），拿工作區的 VLC 可攜版驗
    let vlc = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.toolchain/players/vlc/vlc.exe");
    if vlc.is_file() {
        assert_eq!(env.major_version(&vlc), Some(3));
    }
    assert_eq!(env.major_version(Path::new(r"C:\no\such\player.exe")), None);
}

/// VLC 的外掛快取：重建的結果可以換掉
struct CacheEnv {
    /// 重建時要不要真的寫一份新的 plugins.dat
    regenerates: bool,
    calls: Cell<u32>,
}

impl Env for CacheEnv {
    fn running(&self, _exe: &Path) -> bool {
        false
    }
    fn major_version(&self, _exe: &Path) -> Option<u16> {
        Some(3)
    }
    fn refresh_cache(&self, p: adapters::Player, dir: &Path) -> bool {
        self.calls.set(self.calls.get() + 1);
        if p.id == "vlc" && self.regenerates {
            std::fs::write(
                dir.join("plugins").join("plugins.dat"),
                r"cache: plugins\control\libkarastella_plugin.dll",
            )
            .unwrap();
            return true;
        }
        false
    }
}

fn stale_cache(player: &Path) {
    std::fs::write(player.join("vlc.exe"), "x").unwrap();
    std::fs::create_dir_all(player.join("plugins").join("control")).unwrap();
    std::fs::write(player.join("plugins").join("plugins.dat"), "old-cache").unwrap();
}

#[test]
fn vlc_install_rebuilds_the_plugin_cache() {
    let (_b, player, app) = setup("vlc-cache-ok");
    stale_cache(&player);
    let env = CacheEnv {
        regenerates: true,
        calls: Cell::new(0),
    };
    assert_eq!(adapters::install(&env, "vlc", &player, &app, &[]), code::OK);
    assert_eq!(env.calls.get(), 1);
    assert_eq!(adapters::verify(&env, "vlc", &player, &app), code::OK);
    // 快取又被換回舊的（例如重裝 VLC）：verify 看得出來；外掛已經是這一版、只補記錄的那一條路也會重建
    std::fs::write(player.join("plugins").join("plugins.dat"), "old-cache").unwrap();
    assert_eq!(
        adapters::verify(&env, "vlc", &player, &app),
        code::CACHE_STALE
    );
    assert_eq!(adapters::install(&env, "vlc", &player, &app, &[]), code::OK);
    assert_eq!(env.calls.get(), 2);
}

#[test]
fn vlc_cache_that_cannot_be_rebuilt_is_reported_and_the_plugin_stays() {
    let (_b, player, app) = setup("vlc-cache-stale");
    stale_cache(&player);
    let env = CacheEnv {
        regenerates: false,
        calls: Cell::new(0),
    };
    assert_eq!(
        adapters::install(&env, "vlc", &player, &app, &[]),
        code::CACHE_STALE
    );
    let dest = player
        .join("plugins")
        .join("control")
        .join("libkarastella_plugin.dll");
    assert!(dest.is_file(), "外掛已就位");
    assert_eq!(
        adapters::read_record(&app).len(),
        1,
        "記錄照寫（解除安裝時才刪得掉）"
    );
    assert_eq!(
        adapters::verify(&env, "vlc", &player, &app),
        code::CACHE_STALE
    );
}

#[test]
fn vlc_uninstall_rebuilds_the_cache_and_other_players_do_not() {
    let (_b, player, app) = setup("vlc-cache-uninstall");
    stale_cache(&player);
    let env = CacheEnv {
        regenerates: true,
        calls: Cell::new(0),
    };
    assert_eq!(adapters::install(&env, "vlc", &player, &app, &[]), code::OK);
    assert_eq!(adapters::uninstall(&env, &app, &[]).0, code::OK);
    assert_eq!(env.calls.get(), 2);
    // 沒有快取的播放器：不呼叫重建
    let (_b2, wplayer, wapp) = setup("winamp-no-cache");
    std::fs::write(wplayer.join("winamp.exe"), "x").unwrap();
    let env2 = CacheEnv {
        regenerates: true,
        calls: Cell::new(0),
    };
    assert_eq!(
        adapters::install(&env2, "winamp", &wplayer, &wapp, &[]),
        code::OK
    );
    assert_eq!(env2.calls.get(), 0);
}

// ── 改名前的舊外掛（docs/design/branding.md §3）──

fn record_entry(app: &Path, player: &str, path: &Path, body: &str) {
    let text = serde_json::json!({"version": 1, "entries": [
        {"player": player, "path": path.display().to_string(), "sha256": hash(body)},
    ]});
    std::fs::write(app.join(adapters::RECORD), text.to_string()).unwrap();
}

#[test]
fn install_removes_our_legacy_plugin() {
    let (_b, player, app) = setup("legacy_remove");
    std::fs::write(player.join("winamp.exe"), "x").unwrap();
    let old = player.join("Plugins/gen_kotonoha.dll");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, "old-plugin").unwrap();
    record_entry(&app, "winamp", &old, "old-plugin");
    assert_eq!(
        adapters::install(&fake(), "winamp", &player, &app, &[]),
        code::OK
    );
    assert!(!old.exists(), "記錄上是我們裝的、沒被換過的舊外掛要移除");
    assert!(player.join("Plugins/gen_karastella.dll").exists());
    let rec = adapters::read_record(&app);
    assert_eq!(rec.len(), 1);
    assert!(rec[0].path.ends_with("gen_karastella.dll"));
}

#[test]
fn install_keeps_legacy_plugin_you_replaced() {
    let (_b, player, app) = setup("legacy_replaced");
    std::fs::write(player.join("winamp.exe"), "x").unwrap();
    let old = player.join("Plugins/gen_kotonoha.dll");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, "your own build").unwrap();
    record_entry(&app, "winamp", &old, "old-plugin");
    assert_eq!(
        adapters::install(&fake(), "winamp", &player, &app, &[]),
        code::OK
    );
    assert_eq!(std::fs::read_to_string(&old).unwrap(), "your own build");
    assert_eq!(
        adapters::read_record(&app).len(),
        1,
        "被換過的舊檔不刪、也不再記"
    );
}

#[test]
fn install_ignores_legacy_entry_pointing_elsewhere() {
    let (b, player, app) = setup("legacy_elsewhere");
    std::fs::write(player.join("winamp.exe"), "x").unwrap();
    // 記錄被改成指向播放器資料夾以外的同名檔：不碰
    let elsewhere = b.join("other/Plugins/gen_kotonoha.dll");
    std::fs::create_dir_all(elsewhere.parent().unwrap()).unwrap();
    std::fs::write(&elsewhere, "old-plugin").unwrap();
    record_entry(&app, "winamp", &elsewhere, "old-plugin");
    assert_eq!(
        adapters::install(&fake(), "winamp", &player, &app, &[]),
        code::OK
    );
    assert!(elsewhere.exists());
}

/// 記錄檔放在一般使用者改得到的地方：指到別處的（資料夾的名稱不對、經過連結的）一律不刪。
#[test]
fn uninstall_ignores_entries_outside_the_plugin_folder() {
    let (b, player, app) = setup("legacy_uninstall_elsewhere");
    std::fs::write(player.join("winamp.exe"), "x").unwrap();
    for elsewhere in ["other/gen_kotonoha.dll", "Documents/gen_karastella.dll"] {
        let victim = b.join(elsewhere);
        std::fs::create_dir_all(victim.parent().unwrap()).unwrap();
        std::fs::write(&victim, "old-plugin").unwrap();
        record_entry(&app, "winamp", &victim, "old-plugin");
        assert_eq!(adapters::uninstall(&fake(), &app, &[]), (code::OK, 0));
        assert!(victim.exists(), "{elsewhere}");
    }
    // `Plugins` 是連到別處的連結（junction，不需要特權）
    #[cfg(windows)]
    {
        let real = b.join("real/Plugins");
        std::fs::create_dir_all(&real).unwrap();
        std::fs::write(real.join("gen_kotonoha.dll"), "old-plugin").unwrap();
        let link = b.join("linked/Plugins");
        std::fs::create_dir_all(link.parent().unwrap()).unwrap();
        let bs = |p: &Path| p.display().to_string().replace('/', "\\");
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J", &bs(&link), &bs(&real)])
            .output()
            .is_ok_and(|o| o.status.success());
        if made {
            record_entry(&app, "winamp", &link.join("gen_kotonoha.dll"), "old-plugin");
            assert_eq!(adapters::uninstall(&fake(), &app, &[]), (code::OK, 0));
            assert!(real.join("gen_kotonoha.dll").exists());
        }
    }
}

#[test]
fn uninstall_also_removes_legacy_plugin() {
    let (_b, player, app) = setup("legacy_uninstall");
    std::fs::write(player.join("AIMP.exe"), "x").unwrap();
    let old = player.join("Plugins/aimp_kotonoha/aimp_kotonoha.dll");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, "old-aimp").unwrap();
    record_entry(&app, "aimp", &old, "old-aimp");
    // 這一版的雜湊清單裡沒有舊檔：只比對記錄
    let known = vec![("aimp_karastella.dll".to_string(), hash("aimp-plugin"))];
    let (rc, left) = adapters::uninstall(&fake(), &app, &known);
    assert_eq!((rc, left), (code::OK, 0));
    assert!(!old.exists());
    assert!(
        !player.join("Plugins/aimp_kotonoha").exists(),
        "AIMP 的空資料夾一起刪"
    );
}

/// 以系統管理員執行時只執行 Program Files 底下的工具：用解開連結之後的位置比。
#[test]
fn only_real_subfolders_count_as_inside() {
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("adapters-inside");
    let _ = std::fs::remove_dir_all(&base);
    let (root, outside) = (base.join("Program Files"), base.join("elsewhere"));
    for d in [
        root.join("VLC"),
        outside.join("VLC"),
        base.join("Program Files2").join("VLC"),
    ] {
        std::fs::create_dir_all(d).expect("建");
    }
    let roots = [root.clone()];
    // 回的是解開後的一般寫法（沒有 `\\?\` 開頭）
    let real = PathBuf::from(
        root.join("VLC")
            .canonicalize()
            .expect("解開")
            .to_string_lossy()
            .trim_start_matches(r"\\?\"),
    );
    let inside = |d: PathBuf| adapters::inside_any(&d, &roots);
    assert_eq!(inside(root.join("VLC")).as_ref(), Some(&real));
    assert_eq!(
        inside(root.join("VLC").join("..").join("VLC")).as_ref(),
        Some(&real)
    );
    assert_eq!(inside(root.clone()), None);
    assert_eq!(inside(outside.join("VLC")), None);
    assert_eq!(inside(base.join("Program Files2").join("VLC")), None);
    assert_eq!(inside(root.join("..").join("elsewhere").join("VLC")), None);
    assert_eq!(inside(root.join("missing")), None);
    #[cfg(windows)]
    {
        let native = |p: &Path| p.to_string_lossy().replace('/', "\\");
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(native(&root.join("Link")))
            .arg(native(&outside.join("VLC")))
            .output();
        assert!(made.is_ok_and(|o| o.status.success()), "建 junction");
        assert_eq!(inside(root.join("Link")), None);
        // 外面的連結指進來：回的是裡面的真正位置，不是連結
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(native(&outside.join("In")))
            .arg(native(&root.join("VLC")))
            .output();
        assert!(made.is_ok_and(|o| o.status.success()), "建 junction");
        assert_eq!(inside(outside.join("In")).as_ref(), Some(&real));
    }
}
