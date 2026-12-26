//! 長期回歸樣本：每個版本各存一份代表性的專案檔（`.kstproj`；改名前是 `.ktnproj`）與設定檔
//! （`karastella.toml`；改名前的版本是 `kotonoha.toml`），之後的版本都要讀得回來——可以編輯（不是「只能檢視」）、不會丟掉東西、存回去再讀一樣、設定檔沒有任何診斷。
//! 現有的往返測試只驗當前版本寫、當前版本讀；這裡驗的是「舊版寫、新版讀」。
//!
//! 樣本在 `tests/fixtures/compat/<版本>/`，**提交之後不改**（改了就驗不到舊版）。新版本要加一份時：
//! `KARASTELLA_COMPAT_BLESS=1 cargo test -p karastella-core --test compat_samples -- --ignored bless`
//! 寫到 `tests/fixtures/compat/<這一版>/`（已經有就停），看過內容再提交。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::disallowed_methods)]

use std::path::{Path, PathBuf};

use karastella_core::edit::open::{OpenRequest, open_lyrics, open_project};
use karastella_core::edit::session::Session;
use karastella_core::plugins::host::{Host, NoCalls};
use karastella_core::project::{self, Limits};
use karastella_core::settings::schema::{KEYS, Kind};
use karastella_core::settings::{FileState, Settings, parse_global};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn compat_dir() -> PathBuf {
    root().join("tests/fixtures/compat")
}

/// 每個版本的樣本資料夾（照名稱排序）。
fn versions() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(compat_dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .collect();
    out.sort();
    out
}

/// 這個版本的專案檔（`.kstproj`；改名前的版本是 `.ktnproj`）。
fn projects(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| project::is_project_path(p))
        .collect();
    out.sort();
    out
}

fn name(p: &Path) -> String {
    let v = p.parent().and_then(Path::file_name).unwrap_or_default();
    format!(
        "{}/{}",
        v.to_string_lossy(),
        p.file_name().unwrap_or_default().to_string_lossy()
    )
}

#[test]
fn there_are_samples() {
    let v = versions();
    assert!(!v.is_empty(), "tests/fixtures/compat/ 裡沒有任何版本的樣本");
    for dir in v {
        assert!(!projects(&dir).is_empty(), "{} 沒有專案檔", dir.display());
        assert!(
            settings_file(&dir).is_file(),
            "{} 沒有設定檔",
            dir.display()
        );
    }
}

/// 這個版本的設定檔：改名後是 `karastella.toml`；改名前的版本（0.1.0）是 `kotonoha.toml`。
fn settings_file(dir: &Path) -> PathBuf {
    let new = dir.join(karastella_core::settings::FILE_NAME);
    if new.is_file() {
        new
    } else {
        dir.join(karastella_core::settings::migrate::LEGACY_FILE_NAME)
    }
}

/// 改名前的版本升級上來（docs/design/branding.md §4）：設定資料夾裡的舊設定檔複製成新的名稱，內容一字不差、
/// 舊的保留；新的已經在時不覆寫。只在 target/ 的暫存資料夾裡做。
#[test]
fn old_settings_file_is_copied_to_the_new_name() {
    use karastella_core::settings::{FILE_NAME, migrate};
    for dir in versions() {
        let old = dir.join(migrate::LEGACY_FILE_NAME);
        if !old.is_file() {
            continue;
        }
        let tmp = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join("compat-migrate")
            .join(dir.file_name().unwrap());
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::copy(&old, tmp.join(migrate::LEGACY_FILE_NAME)).unwrap();
        assert!(migrate::migrate_file(&tmp), "{}：沒有複製", name(&old));
        assert_eq!(
            std::fs::read(tmp.join(FILE_NAME)).unwrap(),
            std::fs::read(&old).unwrap()
        );
        assert!(tmp.join(migrate::LEGACY_FILE_NAME).is_file(), "舊的要保留");
        // 第二次：新的已經在，不覆寫
        std::fs::write(tmp.join(FILE_NAME), "# 改過\n").unwrap();
        assert!(!migrate::migrate_file(&tmp));
        assert_eq!(
            std::fs::read_to_string(tmp.join(FILE_NAME)).unwrap(),
            "# 改過\n"
        );
    }
}

/// 舊版的專案檔：開得起來、可以編輯、不會丟掉東西；存回去再讀，文件一樣。
#[test]
fn old_projects_open_and_round_trip() {
    let calls = NoCalls;
    let host = Host::new(std::iter::empty(), &calls);
    let limits = Limits::default();
    for dir in versions() {
        for f in projects(&dir) {
            let n = name(&f);
            let bytes = std::fs::read(&f).unwrap();
            assert!(project::looks_like_project(&bytes), "{n}：認不出是專案檔");
            let opened = open_project(&host, &Settings::default(), &bytes)
                .unwrap_or_else(|e| panic!("{n}：開不起來：{e:?}"));
            assert!(
                opened.project.read_only().is_none(),
                "{n}：變成只能檢視：{:?}",
                opened.project.read_only()
            );
            assert!(
                opened.project.would_drop().is_empty(),
                "{n}：存回去會丟掉：{:?}",
                opened.project.would_drop()
            );
            let doc = opened.project.doc.clone();
            let session = Session::from_project(opened);
            let again = project::read(&session.project_bytes().unwrap(), &limits)
                .unwrap_or_else(|e| panic!("{n}：存回去之後讀不回來：{e:?}"));
            assert_eq!(again.doc, doc, "{n}：存回去再讀，文件變了");
        }
    }
}

/// 舊版的設定檔：認得每一個鍵、沒有任何診斷（鍵被改名或拿掉時這裡會先知道）。
#[test]
fn old_settings_load_cleanly() {
    for dir in versions() {
        let f = settings_file(&dir);
        let n = name(&f);
        let loaded = parse_global(&std::fs::read(&f).unwrap());
        assert!(
            matches!(loaded.state, FileState::Ok),
            "{n}：狀態 {:?}",
            loaded.state
        );
        assert!(
            loaded.diagnostics.is_empty(),
            "{n}：{:?}",
            loaded
                .diagnostics
                .iter()
                .map(|d| d.code.clone())
                .collect::<Vec<_>>()
        );
    }
}

// ── 產生這一版的樣本（手動；見檔頭）

/// 一個鍵的樣本值（TOML 的寫法）：照型別挑一個合法、而且多半不是預設的值；結構設計時定的鍵不寫。
fn sample_value(kind: Kind) -> Option<String> {
    Some(match kind {
        Kind::Bool => "true".into(),
        Kind::Int { min, max } => ((min + max) / 2).to_string(),
        Kind::IntAny => "1".into(),
        Kind::Num { min, max } => format!("{:?}", (min + max) / 2.0),
        Kind::Enum(v) => format!("'{}'", v.last()?),
        Kind::AutoInt { .. } | Kind::AutoBool => "'auto'".into(),
        Kind::Str { min_chars, .. } => format!("'{}'", "a".repeat(min_chars.max(1))),
        Kind::StrList { .. } => "['a']".into(),
        Kind::EnumList(v) => format!("['{}']", v.first()?),
        Kind::Label => "'utf-8'".into(),
        Kind::Format => "'a2'".into(),
        Kind::Path => "'lyrics'".into(),
        Kind::PathList { .. } => "['lyrics']".into(),
        Kind::BoolTable | Kind::Any => return None,
    })
}

fn sample_settings() -> String {
    let mut out = String::from(
        "# 長期回歸樣本：這一版認得的每一個固定鍵各一個合法的值。\nsettings_version = 1\n",
    );
    let mut table = "";
    for k in KEYS {
        let Some(v) = sample_value(k.kind) else {
            continue;
        };
        if k.table != table {
            table = k.table;
            out.push_str(&format!("\n[{table}]\n"));
        }
        out.push_str(&format!("{} = {v}\n", k.name));
    }
    out
}

fn sample_project(fixture: &str) -> Vec<u8> {
    let f = root().join("tests/fixtures/recognize/a2").join(fixture);
    let bytes = std::fs::read(&f).unwrap();
    let calls = NoCalls;
    let host = Host::new(std::iter::empty(), &calls);
    let opened = open_lyrics(
        &host,
        &Settings::default(),
        &OpenRequest {
            bytes: bytes.clone(),
            ext: "lrc".into(),
            ..OpenRequest::default()
        },
    )
    .unwrap();
    Session::from_opened(opened, bytes).project_bytes().unwrap()
}

#[test]
#[ignore = "手動產生新版本的樣本（KARASTELLA_COMPAT_BLESS=1）"]
fn bless() {
    if std::env::var_os("KARASTELLA_COMPAT_BLESS").is_none() {
        return;
    }
    let dir = compat_dir().join(env!("CARGO_PKG_VERSION"));
    assert!(!dir.exists(), "{} 已經有了；舊樣本不改", dir.display());
    std::fs::create_dir_all(&dir).unwrap();
    // 讀音（雙行、假名）＋翻譯；演唱者前綴
    for (fixture, out) in [
        (
            "012-dual-kana-translation.lrc",
            "reading-translation.kstproj",
        ),
        ("013-prefix.lrc", "singer-prefix.kstproj"),
    ] {
        std::fs::write(dir.join(out), sample_project(fixture)).unwrap();
    }
    std::fs::write(
        dir.join(karastella_core::settings::FILE_NAME),
        sample_settings(),
    )
    .unwrap();
}
