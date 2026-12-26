//! `cargo xtask release [--portable] [--serial <n>] [--official] [--sources]`：發行資料夾。
//!
//! `--official` 只給本專案的發行流程：顯示正式名稱、可以做安裝程式。不加時是自行建置的版本——內容一樣完整、
//! 顯示中性名稱（docs/design/branding.md §2），只做可攜版（安裝程式的登錄是正式版的，兩者不能混用）。
//!
//! 1. 用發行設定建 Rust 的部分（另一個 target 資料夾 `target/release-build/cargo`，不動開發用的建置）：
//!    - `RUSTFLAGS` 把工作區、cargo 與 rustup 的路徑換成短名稱（`--remap-path-prefix`），並去掉符號（不附 `.pdb`）；
//!    - 播放器外掛（`cargo xtask adapters fb2k winamp vlc aimp`）先建，雜湊交給下一步；
//!    - 兩個啟動程式、外掛的安裝輔助程式與 CLI（`KARASTELLA_RELEASE_SERIAL`＝序號，寫進版本資源；
//!      `KARASTELLA_ADAPTER_SHA256`＝各外掛的雜湊，輔助程式只複製、只刪這些檔）；
//!    - Rust 版桌面歌詞（`karastella-ui-slint` 的 `lyrics-demo`，不含 Studio；PV-495）；
//!    - `karastella` 模組的 wheel（沒有 testing、spike 功能），裝到 `target/release-build/site`；
//!    - 加了 `--official` 時以上都帶 `KARASTELLA_OFFICIAL_BRAND=1`（docs/design/branding.md §2）；閘門核對每個程式的品牌都對。
//! 2. 介面翻譯（lrelease）與授權資料（tools/third_party.py）。
//! 3. `tools/release.py` 排出 `target/karastella-release/Karastella`（`--portable` 是 `Karastella-portable`，
//!    自行建置的是 `Lyric-Studio-portable`）並跑閘門；
//!    安裝版接著用 Inno Setup 編安裝程式 `Karastella-Setup-<版本>.exe`（同一個資料夾；只編譯、不執行）。
//! 4. 官方建置，或加了 `--sources`（自行建置的版本要散佈給別人時）：在 `target/karastella-release/` 附上 Qt 與
//!    Qt for Python 的原始碼（`source/`、`SOURCE.txt`；LGPL-3.0）。
//!
//! 只寫 `target/` 底下。

use std::path::Path;
use std::process::{Command, ExitCode};

use crate::studio::{Py, ok, pip_env, toolchain};

pub fn run(root: &Path, args: &[String]) -> ExitCode {
    let mut portable = false;
    let mut official = false;
    let mut sources = false;
    let mut serial: u16 = 0;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--portable" => portable = true,
            "--official" => official = true,
            "--sources" => sources = true,
            "--serial" => match it.next().and_then(|s| s.parse().ok()) {
                Some(n) => serial = n,
                None => {
                    eprintln!("✗ --serial 後面要接 0～65535 的整數");
                    return ExitCode::from(2);
                }
            },
            other => {
                eprintln!(
                    "✗ 不認得的參數 {other}（用法：cargo xtask release [--portable] [--serial <n>] [--official] [--sources]）"
                );
                return ExitCode::from(2);
            }
        }
    }
    if !cfg!(windows) {
        eprintln!("✗ 第一次發行只有 Windows");
        return ExitCode::from(2);
    }
    if !portable && !official {
        eprintln!("✗ 安裝程式只給官方建置；自行建置請加 --portable（docs/process/release.md §3）");
        return ExitCode::from(2);
    }
    // 到最後一步才會用到的，先看有沒有：全部編完要很久
    let rules = std::env::var_os("KARASTELLA_SCAN_PATTERNS");
    if official && !rules.is_some_and(|p| Path::new(&p).is_file()) {
        eprintln!(
            "✗ 官方建置要以 KARASTELLA_SCAN_PATTERNS 指定掃描規則檔，沒有設定或找不到那個檔（docs/process/release.md §0）"
        );
        return ExitCode::from(1);
    }
    if !portable && !iscc(root).is_file() {
        eprintln!(
            "✗ 找不到 {}（Inno Setup；放法見 docs/process/release.md §0）",
            iscc(root).display()
        );
        return ExitCode::from(1);
    }
    let Some(py) = toolchain(root) else {
        return ExitCode::from(1);
    };
    let work = root.join("target").join("release-build");
    // 播放器外掛：foobar2000、Winamp、VLC、AIMP（AIMP 的官方使用者授權協議允許外掛以自己的授權散佈）
    let players = ["fb2k", "winamp", "vlc", "aimp"].map(String::from);
    // 外掛裡給人看的名稱也照品牌（docs/design/branding.md §2）
    if crate::adapters::run_with(root, &players, official) != ExitCode::SUCCESS {
        return ExitCode::from(1);
    }
    let Some(adapter_hashes) = adapter_hashes(root) else {
        return ExitCode::from(1);
    };
    // 讀音自動推測的辭典（design/auto-reading §2.6）：還沒建就先建（cargo xtask dict，只寫 target/dictionary/）；
    // 授權清單要讀它的 COPYING、NOTICE，所以排在前面
    if !crate::dict::ensure(root) {
        return ExitCode::from(1);
    }
    // 字型包（安裝程式可選裝明體、黑體）：授權清單也要讀它的授權全文，所以排在前面
    if !crate::studio::fontpack(root, &py) {
        return ExitCode::from(1);
    }
    let fonts = root.join("target").join("fontpack");
    let brand = Brand { official, serial };
    let built = rust_parts(root, &work, brand, &adapter_hashes)
        && rust_lyrics(root, &work, brand)
        && wheel(root, &py, &work, brand)
        && crate::i18n::lrelease(root, &root.join("apps").join("i18n"), &work.join("i18n"))
        && licenses(root, &py, &work);
    if !built {
        return ExitCode::from(1);
    }
    // target/release/ 是 cargo 自己的 release 輸出，發行物另放
    let dist = root.join("target").join("karastella-release");
    let out = dist.join(match (official, portable) {
        (true, true) => "Karastella-portable",
        (true, false) => "Karastella",
        (false, _) => "Lyric-Studio-portable",
    });
    let mut c = Command::new(&py.python);
    c.current_dir(root)
        .args(["-I", "-B", "-X", "utf8"])
        .arg(root.join("tools").join("release.py"))
        .arg("--out")
        .arg(&out)
        .arg("--site")
        .arg(work.join("site"))
        .arg("--bins")
        .arg(work.join("cargo").join("release"))
        .arg("--i18n")
        .arg(work.join("i18n"))
        .arg("--licenses")
        .arg(work.join("licenses"))
        .arg("--adapters")
        .arg(root.join("target").join("adapters"))
        .arg("--fonts")
        .arg(&fonts)
        .arg("--dictionary")
        .arg(root.join("target").join("dictionary"));
    if portable {
        c.arg("--portable");
    }
    if official {
        c.arg("--official");
    }
    if !ok("tools/release.py", &mut c) {
        return ExitCode::from(1);
    }
    // 安裝版另外編安裝程式（Inno Setup）；可攜版是 zip，不用安裝程式
    if !portable && !installer(root, &out, &dist, serial) {
        return ExitCode::from(1);
    }
    if official || sources {
        let mut c = Command::new(&py.python);
        c.current_dir(root)
            .args(["-I", "-B", "-X", "utf8"])
            .arg(root.join("tools").join("release.py"))
            .arg("sources")
            .arg("--dist")
            .arg(&dist)
            .arg("--licenses")
            .arg(work.join("licenses"));
        if !ok("附上 Qt 的原始碼", &mut c) {
            return ExitCode::from(1);
        }
    } else {
        println!("只給自己用就到這裡；要散佈給別人時加 --sources（附上 Qt 的原始碼，LGPL-3.0）");
    }
    ExitCode::SUCCESS
}

/// Inno Setup 的編譯器。
fn iscc(root: &Path) -> std::path::PathBuf {
    root.join(".toolchain").join("innosetup").join("ISCC.exe")
}

/// `release/installer/karastella.iss` → `target/karastella-release/Karastella-Setup-<版本>.exe`（只編譯，不執行）。
fn installer(root: &Path, out: &Path, dist: &Path, serial: u16) -> bool {
    println!("── Inno Setup（安裝程式）");
    let version = env!("CARGO_PKG_VERSION");
    let mut c = Command::new(iscc(root));
    c.current_dir(root)
        .arg("/Q")
        .arg(format!("/DSourceDir={}", out.display()))
        .arg(format!("/DOutputDir={}", dist.display()))
        .arg(format!("/DAppVersion={version}-alpha.{serial}"))
        .arg(format!("/DFileVersion={version}.{serial}"))
        .arg(format!(
            "/DFontFiles={}",
            out.with_file_name(format!(
                "{}.fonts.iss",
                out.file_name()
                    .map(|n| n.to_string_lossy())
                    .unwrap_or_default()
            ))
            .display()
        ))
        .arg(
            root.join("release")
                .join("installer")
                .join("karastella.iss"),
        );
    ok("ISCC", &mut c)
}

/// 這次建置的品牌（docs/design/branding.md §2）與發行序號。
#[derive(Clone, Copy)]
struct Brand {
    official: bool,
    serial: u16,
}

/// 發行建置共用的環境：自己的 target 資料夾、換掉路徑、去掉符號、品牌與序號。
fn release_env(cmd: &mut Command, root: &Path, work: &Path, brand: Brand) {
    let mut flags = vec![
        format!("--remap-path-prefix={}=karastella", root.display()),
        "-Cstrip=symbols".to_string(),
    ];
    for (var, short) in [("CARGO_HOME", "cargo"), ("RUSTUP_HOME", "rustup")] {
        if let Some(v) = std::env::var_os(var) {
            flags.push(format!(
                "--remap-path-prefix={}={short}",
                Path::new(&v).display()
            ));
        }
    }
    // 使用者資料夾（例如沒設 CARGO_HOME 時的預設位置）也換掉
    if let Some(home) = std::env::var_os("USERPROFILE") {
        flags.push(format!(
            "--remap-path-prefix={}=home",
            Path::new(&home).display()
        ));
    }
    // 執行檔的標頭不寫連結的時刻：同樣的原始碼建出同樣的檔，也不透露什麼時候建的
    if cfg!(all(windows, target_env = "gnu")) {
        flags.push("-Clink-arg=-Wl,--no-insert-timestamp".into());
    }
    // 外掛執行環境的程式庫會用 git 查目前的提交、寫進自己的版本字串：指到不存在的地方，它就只寫版本號
    cmd.env("GIT_DIR", work.join("no-git"));
    // 品牌只在這裡帶（核心 `brand`）。沒有 `--official` 時連外面設的環境變數也拿掉
    if brand.official {
        cmd.env("KARASTELLA_OFFICIAL_BRAND", "1")
            .env_remove("KARASTELLA_ICONS");
    } else {
        cmd.env_remove("KARASTELLA_OFFICIAL_BRAND");
    }
    // 關於對話框的版本標示（核心 brand::version_label）和啟動程式的版本資源同一個序號
    cmd.env("KARASTELLA_RELEASE_SERIAL", brand.serial.to_string())
        // CARGO_ENCODED_RUSTFLAGS 用 0x1f 分隔：路徑裡有空白也不會被拆開
        .env("CARGO_ENCODED_RUSTFLAGS", flags.join("\u{1f}"))
        .env_remove("RUSTFLAGS")
        .env("CARGO_TARGET_DIR", work.join("cargo"));
}

/// 安裝輔助程式要認得的外掛（`檔名=sha256;…`；檔名照 crates/karastella-launcher/src/adapters.rs 的 PLAYERS）。
fn adapter_hashes(root: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    let dir = root.join("target").join("adapters");
    let mut parts = Vec::new();
    for rel in [
        "winamp/gen_karastella.dll",
        "vlc/libkarastella_plugin.dll",
        "aimp/aimp_karastella.dll",
    ] {
        let path = dir.join(rel);
        // 建置工具僅讀取 target/ 底下自己建出來的檔（不是產品的檔案 I/O）
        #[allow(clippy::disallowed_methods)]
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("✗ 讀不到 {}：{e}", path.display());
                return None;
            }
        };
        let hash: String = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let name = rel.rsplit('/').next().unwrap_or(rel);
        parts.push(format!("{name}={hash}"));
    }
    Some(parts.join(";"))
}

fn rust_parts(root: &Path, work: &Path, brand: Brand, adapter_hashes: &str) -> bool {
    println!(
        "── cargo build --release（啟動程式、外掛的安裝輔助程式、CLI；序號 {}）",
        brand.serial
    );
    let mut c = Command::new("cargo");
    c.current_dir(root).args([
        "build",
        "--release",
        "-p",
        "karastella-launcher",
        "-p",
        "karastella-cli",
    ]);
    release_env(&mut c, root, work, brand);
    c.env("KARASTELLA_ADAPTER_SHA256", adapter_hashes);
    ok("cargo build --release", &mut c)
}

/// Rust 版桌面歌詞（PV-495）：`--no-default-features` 不編 Studio；和其他 Rust 的部分同樣換掉路徑、
/// 去掉符號、帶品牌（`tools/release.py` 改名成「Karastella Lyrics (Rust).exe」，用 `--brand-info` 核對）。
fn rust_lyrics(root: &Path, work: &Path, brand: Brand) -> bool {
    println!(
        "── cargo build --release（Rust 版桌面歌詞；序號 {}）",
        brand.serial
    );
    let mut c = Command::new("cargo");
    c.current_dir(root).args([
        "build",
        "--release",
        "-p",
        "karastella-ui-slint",
        "--bin",
        "lyrics-demo",
        "--no-default-features",
    ]);
    release_env(&mut c, root, work, brand);
    ok("cargo build --release（Rust 版桌面歌詞）", &mut c)
}

fn wheel(root: &Path, py: &Py, work: &Path, brand: Brand) -> bool {
    println!("── maturin build（karastella 模組，發行設定）");
    let wheels = work.join("wheels");
    let site = work.join("site");
    for d in [&wheels, &site] {
        if d.exists()
            && let Err(e) = std::fs::remove_dir_all(d)
        {
            eprintln!("✗ 清不掉 {}：{e}", d.display());
            return false;
        }
    }
    let mut m = Command::new(&py.maturin);
    m.current_dir(root)
        .args([
            "build",
            "--release",
            "-m",
            "crates/karastella-py/Cargo.toml",
            "-o",
        ])
        .arg(&wheels)
        .arg("-i")
        .arg(&py.python);
    release_env(&mut m, root, work, brand);
    if !ok("maturin build", &mut m) {
        return false;
    }
    let Some(whl) = std::fs::read_dir(&wheels).ok().and_then(|rd| {
        rd.filter_map(Result::ok)
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|x| x == "whl"))
    }) else {
        eprintln!("✗ {} 裡沒有 wheel", wheels.display());
        return false;
    };
    let mut pip = Command::new(&py.python);
    pip.current_dir(root)
        .args([
            "-I",
            "-B",
            "-m",
            "pip",
            "install",
            "--no-deps",
            "--no-compile",
            "--target",
        ])
        .arg(&site)
        .arg(&whl);
    pip_env(&mut pip, root);
    ok("pip install --target", &mut pip)
}

fn licenses(root: &Path, py: &Py, work: &Path) -> bool {
    println!("── 第三方授權清單");
    let mut c = Command::new(&py.python);
    c.current_dir(root)
        .args(["-I", "-B", "-X", "utf8"])
        .arg(root.join("tools").join("third_party.py"))
        .arg(work.join("licenses"));
    ok("third_party.py", &mut c)
}
