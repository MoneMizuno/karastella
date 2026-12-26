//! 開發用的 Studio 執行環境。
//!
//! - `cargo xtask studio [--without-extras]`：建 `karastella` 模組的 wheel（沒有 spike、testing 功能，和發行版一樣），
//!   裝到 `target/studio/site/`；之後雙擊 `studio.cmd`。程式附的字型與讀音辭典也一起備好，缺來源檔時停下來說明——
//!   不默默建出少了功能的程式；確定不要附時才加 `--without-extras`。
//! - `cargo xtask studio-test [--offscreen]`：建含 `testing` 的版本裝到 `target/studio/site-testing/`，
//!   再用 pytest＋pytest-qt 跑 `apps/tests/`（預設真的開視窗；`--offscreen` 只跑不量字寬的部分）。
//!
//! 不動 `.toolchain/python/` 的 site-packages（spike 用的那一份），建一半失敗也不影響它。

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

pub(crate) struct Py {
    pub(crate) python: PathBuf,
    pub(crate) maturin: PathBuf,
}

pub(crate) fn toolchain(root: &Path) -> Option<Py> {
    let base = root.join(".toolchain").join("python");
    let (python, maturin) = if cfg!(windows) {
        (
            base.join("python.exe"),
            base.join("Scripts").join("maturin.exe"),
        )
    } else {
        (
            base.join("bin").join("python3"),
            base.join("bin").join("maturin"),
        )
    };
    if python.is_file() && maturin.is_file() {
        Some(Py { python, maturin })
    } else {
        eprintln!(
            "✗ 找不到可攜 Python 或 maturin：{}（docs/process/release.md §0）",
            base.display()
        );
        None
    }
}

/// pip 只用工作區的快取、不讀使用者層的設定。
pub(crate) fn pip_env(cmd: &mut Command, root: &Path) {
    cmd.env("PYTHONNOUSERSITE", "1")
        .env("PIP_CACHE_DIR", root.join(".toolchain").join("pip-cache"))
        .env(
            "PIP_CONFIG_FILE",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("PIP_DISABLE_PIP_VERSION_CHECK", "1");
}

pub(crate) fn ok(label: &str, cmd: &mut Command) -> bool {
    println!("── {label}");
    match cmd.status() {
        Ok(s) if s.success() => true,
        Ok(s) => {
            eprintln!("✗ {label} 失敗（{s}）");
            false
        }
        Err(e) => {
            eprintln!("✗ {label} 無法執行：{e}");
            false
        }
    }
}

/// 建 wheel 並裝到 `site`；回傳 site 的路徑。
fn build(root: &Path, py: &Py, testing: bool) -> Option<PathBuf> {
    let variant = if testing { "site-testing" } else { "site" };
    let studio = root.join("target").join("studio");
    let wheels = studio.join("wheels").join(variant);
    let site = studio.join(variant);
    // 只清 target/studio/ 底下自己的資料夾
    for d in [&wheels, &site] {
        if d.exists()
            && let Err(e) = std::fs::remove_dir_all(d)
        {
            eprintln!("✗ 清不掉 {}：{e}", d.display());
            return None;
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
    if testing {
        m.args(["--features", "testing"]);
    }
    if !ok("maturin build", &mut m) {
        return None;
    }
    let wheel = std::fs::read_dir(&wheels)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|x| x == "whl"));
    let Some(wheel) = wheel else {
        eprintln!("✗ {} 裡沒有 wheel", wheels.display());
        return None;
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
        .arg(&wheel);
    pip_env(&mut pip, root);
    if !ok("pip install --target", &mut pip) {
        return None;
    }
    // 冒煙：載得起來、版本對、發行版不含量測用的類別
    let probe = format!(
        "import sys; sys.path.insert(0, {site:?}); import karastella as k; \
         assert k.__version__ == {ver:?}, k.__version__; \
         assert not hasattr(k, 'SpikeDoc') and not hasattr(k, 'KeyInjector'); \
         assert hasattr(k, 'DialogDismisser') == {dismisser} and hasattr(k, 'KeyPoster') == {testing}; print('karastella', k.__version__, k.__file__)",
        site = site.to_string_lossy(),
        ver = env!("CARGO_PKG_VERSION"),
        testing = if testing { "True" } else { "False" },
        // 自動按掉檔案對話框的探針只有 Windows 版（karastella-py 的 lib.rs：cfg(all(windows, feature = "testing"))）
        dismisser = if testing && cfg!(windows) {
            "True"
        } else {
            "False"
        },
    );
    let mut c = Command::new(&py.python);
    c.current_dir(root).args(["-I", "-B", "-c", &probe]);
    if !ok("載入 karastella", &mut c) {
        return None;
    }
    Some(site)
}

/// 這一份字型包是不是從現在的清單（`tools/sources.json`）列的檔取出來的：字型換了版本就不是。
fn fontpack_is_current(manifest: &str, paths: &[String]) -> bool {
    let Ok(m) = serde_json::from_str::<serde_json::Value>(manifest) else {
        return false;
    };
    let files = m["files"].as_array().map(Vec::as_slice).unwrap_or_default();
    !files.is_empty()
        && files.iter().all(|f| {
            f["from"]
                .as_str()
                .is_some_and(|x| paths.contains(&format!(".toolchain/downloads/{x}")))
        })
}

/// 清單列的每個檔都在、內容也相同（寫到一半中斷、被刪掉一個檔的不算備好）。
fn fontpack_is_complete(manifest: &str, dir: &Path) -> bool {
    let Ok(m) = serde_json::from_str::<serde_json::Value>(manifest) else {
        return false;
    };
    m["files"].as_array().is_some_and(|files| {
        files.iter().all(|f| {
            f["name"].as_str().is_some_and(|name| {
                crate::dict::sha256_file(&dir.join(name)).ok().as_deref() == f["sha256"].as_str()
            })
        })
    })
}

/// 字型包（`tools/fontpack.py`，只寫 `target/fontpack/`）：已經有、檔案齊全、而且來源沒有換版本就沿用，不然從來源檔產生一次。
pub(crate) fn fontpack(root: &Path, py: &Py) -> bool {
    println!("── 字型包（target/fontpack/）");
    let fonts = root.join("target").join("fontpack");
    let paths: Vec<String> = match crate::dict::sources() {
        Ok(list) => list
            .iter()
            .filter_map(|i| i["path"].as_str().map(str::to_owned))
            .collect(),
        Err(e) => {
            println!("✗ {e}");
            return false;
        }
    };
    let have: Vec<Option<bool>> = ["mincho", "gothic"]
        .iter()
        .map(|p| {
            let dir = fonts.join(p);
            std::fs::read_to_string(dir.join("manifest.json"))
                .ok()
                .map(|m| fontpack_is_current(&m, &paths) && fontpack_is_complete(&m, &dir))
        })
        .collect();
    if have.iter().all(|x| *x == Some(true)) {
        println!("已經有，沿用");
        return true;
    }
    if have.contains(&Some(false)) {
        println!("字型的來源換了版本，或檔案不齊，重新產生");
    }
    let mut c = Command::new(&py.python);
    c.current_dir(root)
        .args(["-I", "-B", "-X", "utf8"])
        .arg(root.join("tools").join("fontpack.py"))
        .arg("all");
    ok("tools/fontpack.py", &mut c)
}

/// 開發版的程式附字型 `target/studio/fonts/`：明體包與黑體包放在同一個資料夾，和發行版的 `fonts/` 一樣
/// （硬連結，不多佔空間；不能連結時複製）。
fn dev_fonts(root: &Path) -> std::io::Result<()> {
    let out = root.join("target").join("studio").join("fonts");
    std::fs::create_dir_all(&out)?;
    let mut keep = std::collections::BTreeSet::new();
    for pack in ["mincho", "gothic"] {
        for e in std::fs::read_dir(root.join("target").join("fontpack").join(pack))? {
            let e = e?;
            let from = e.path();
            let font = from
                .extension()
                .is_some_and(|x| ["ttf", "otf", "ttc", "otc"].iter().any(|k| x == *k));
            if !font || !e.file_type()?.is_file() {
                continue;
            }
            let to = out.join(e.file_name());
            keep.insert(e.file_name());
            let same = std::fs::metadata(&to).is_ok_and(|m| {
                e.metadata()
                    .is_ok_and(|n| n.len() == m.len() && n.modified().ok() == m.modified().ok())
            });
            if !same {
                let _ = std::fs::remove_file(&to);
                if std::fs::hard_link(&from, &to).is_err() {
                    std::fs::copy(&from, &to)?;
                }
            }
        }
    }
    // 換了版本之後，舊的檔不留
    for e in std::fs::read_dir(&out)? {
        let e = e?;
        if e.file_type()?.is_file() && !keep.contains(&e.file_name()) {
            std::fs::remove_file(e.path())?;
        }
    }
    Ok(())
}

pub fn studio(root: &Path, args: &[String]) -> ExitCode {
    let bare = match args {
        [] => false,
        [a] if a == "--without-extras" => true,
        _ => {
            eprintln!("✗ 用法：cargo xtask studio [--without-extras]");
            return ExitCode::from(2);
        }
    };
    let Some(py) = toolchain(root) else {
        return ExitCode::from(1);
    };
    // 辭典與字型都要備好才建：少了的話程式照樣開得起來，只是少了功能，不會有人發現
    if !bare && !(crate::dict::ensure(root) && fontpack(root, &py)) {
        eprintln!(
            "✗ 還沒備好讀音辭典或字型包，先停在這裡：少了辭典就不能「自動推測讀音」，少了字型包就改用系統字型。準備的方法見 docs/process/release.md §0；確定不要附時加 --without-extras。"
        );
        return ExitCode::from(1);
    }
    if !bare && let Err(e) = dev_fonts(root) {
        eprintln!("✗ 排不出開發版的字型（target/studio/fonts/）：{e}");
        return ExitCode::from(1);
    }
    match build(root, &py, false) {
        Some(site) if translations(root) && manual(root, &py) => {
            let how = if cfg!(windows) {
                "雙擊 studio.cmd 開 Studio、lyrics.cmd 開桌面歌詞"
            } else {
                "用 .toolchain/python/bin/python3 -I -B -X utf8 執行 apps/run_studio.py（Studio）或 apps/run_lyrics.py（桌面歌詞）"
            };
            println!("✓ 裝好了：{}。{how}。", site.display());
            // 桌面歌詞要有播放器外掛才知道在播哪一首：這裡不建，寫明免得以為齊全
            println!(
                "　播放器外掛另外建：cargo xtask adapters（要準備的工具見 docs/process/release.md §0）。"
            );
            if bare {
                println!(
                    "⚠ 這一份沒有備字型包與讀音辭典（--without-extras）：target/ 裡沒有的話，改用系統字型、不能「自動推測讀音」。"
                );
            }
            ExitCode::SUCCESS
        }
        _ => ExitCode::from(1),
    }
}

/// 介面翻譯編成 `target/studio/i18n/karastella_<語言>.qm`（`.ts` 由 `cargo xtask i18n` 維護）。
fn translations(root: &Path) -> bool {
    println!("── lrelease（介面翻譯）");
    crate::i18n::lrelease(
        root,
        &root.join("apps").join("i18n"),
        &root.join("target").join("studio").join("i18n"),
    ) && third_party(root)
}

/// 「授權與第三方聲明」的資料（`target/studio/licenses/licenses.json`；tools/third_party.py）。
fn third_party(root: &Path) -> bool {
    println!("── 第三方授權清單");
    let Some(py) = toolchain(root) else {
        return false;
    };
    let mut c = Command::new(&py.python);
    c.current_dir(root)
        .args(["-I", "-B", "-X", "utf8"])
        .arg(root.join("tools").join("third_party.py"))
        .arg(root.join("target").join("studio").join("licenses"));
    ok("third_party.py", &mut c)
}

/// 使用手冊（`target/studio/manual/<語言>.html`，按 F1 打開）與它的示範檔（`manual/sample/`）。
/// 開發版是非官方建置，手冊裡的名稱跟著換（docs/design/branding.md §2）。
fn manual(root: &Path, py: &Py) -> bool {
    println!("── 使用手冊");
    let out = root.join("target").join("studio").join("manual");
    let tools = root.join("tools").join("manual");
    [("build.py", out.clone()), ("sample.py", out.join("sample"))]
        .into_iter()
        .all(|(tool, dir)| {
            let mut c = Command::new(&py.python);
            c.current_dir(root)
                .args(["-I", "-B", "-X", "utf8"])
                .arg(tools.join(tool))
                .arg("--out")
                .arg(dir);
            if tool == "build.py" {
                c.arg("--unofficial");
            }
            ok(tool, &mut c)
        })
}

pub fn studio_test(root: &Path, args: &[String]) -> ExitCode {
    let Some(py) = toolchain(root) else {
        return ExitCode::from(1);
    };
    let Some(site) = build(root, &py, true) else {
        return ExitCode::from(1);
    };
    if !translations(root) {
        return ExitCode::from(1);
    }
    let mut t = Command::new(&py.python);
    t.current_dir(root)
        .args([
            "-I",
            "-B",
            "-X",
            "utf8",
            "-m",
            "pytest",
            "-p",
            "no:cacheprovider",
            "-q",
            "apps/tests",
        ])
        // 測試用的暫存資料夾放在工作區裡（不用系統的暫存資料夾）
        .arg("--basetemp")
        .arg(root.join("target").join("studio").join("pytest-tmp"))
        .env("KARASTELLA_SITE", &site)
        .env(
            "KARASTELLA_I18N",
            root.join("target").join("studio").join("i18n"),
        );
    pip_env(&mut t, root);
    if args.iter().any(|a| a == "--offscreen") {
        t.env("QT_QPA_PLATFORM", "offscreen");
    }
    if ok("pytest apps/tests", &mut t) {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

/// `cargo xtask check` 的 python 一項（sandbox-paths §7）：ruff（含禁用 API）＋寫檔檢查，只管 `apps/`。
pub fn lint(root: &Path) -> bool {
    println!("── python（ruff＋寫檔檢查）");
    let Some(py) = toolchain(root) else {
        return false;
    };
    let ruff = py.python.parent().map(|d| {
        if cfg!(windows) {
            d.join("Scripts").join("ruff.exe")
        } else {
            d.join("ruff")
        }
    });
    let Some(ruff) = ruff.filter(|r| r.is_file()) else {
        eprintln!("✗ 找不到 ruff（應裝在 .toolchain/python/）");
        return false;
    };
    let mut r = Command::new(ruff);
    r.current_dir(root).args(["check", "--no-cache", "."]);
    let mut w = Command::new(&py.python);
    w.current_dir(root)
        .args(["-I", "-B", "-X", "utf8", "tools/check_py_writes.py"]);
    let mut t = Command::new(&py.python);
    t.current_dir(root)
        .args(["-I", "-B", "-X", "utf8", "tools/check_py_text.py"]);
    // 對 Slint Android 後端的修改套得上現在的版本（不必編 Android；升級 Slint 而沒有重做修改時在這裡失敗）
    let mut s = Command::new(&py.python);
    s.current_dir(root).args([
        "-I",
        "-B",
        "-X",
        "utf8",
        "crates/karastella-ui-slint/android/slint-backend/apply.py",
        "--check",
    ]);
    ok("ruff check", &mut r)
        & ok("tools/check_py_writes.py", &mut w)
        & ok("tools/check_py_text.py", &mut t)
        & ok("slint-backend/apply.py --check", &mut s)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::disallowed_methods)]
mod tests {
    use super::{fontpack_is_complete, fontpack_is_current};

    #[test]
    fn a_fontpack_from_another_version_is_not_reused() {
        let paths = vec![".toolchain/downloads/fonts/a-2/A.7z".to_string()];
        let from = |x: &str| format!(r#"{{"files":[{{"name":"A.otf","from":"{x}"}}]}}"#);
        assert!(fontpack_is_current(&from("fonts/a-2/A.7z"), &paths));
        assert!(!fontpack_is_current(&from("fonts/a-1/A.7z"), &paths));
        // 空的、讀不了的清單也不算
        assert!(!fontpack_is_current(r#"{"files":[]}"#, &paths));
        assert!(!fontpack_is_current("", &paths));
    }

    /// 缺一個檔、內容不同，都不算備好。
    #[test]
    fn a_font_pack_with_a_missing_or_changed_file_is_built_again() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../target/tmp")
            .join(format!("xtask-fontpack-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.otf"), b"abc").unwrap();
        let hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let one = |name: &str| format!(r#"{{"files":[{{"name":"{name}","sha256":"{hash}"}}]}}"#);
        assert!(fontpack_is_complete(&one("a.otf"), &dir));
        assert!(!fontpack_is_complete(&one("b.otf"), &dir));
        std::fs::write(dir.join("a.otf"), b"ab").unwrap();
        assert!(!fontpack_is_complete(&one("a.otf"), &dir));
        std::fs::remove_file(dir.join("a.otf")).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }
}
