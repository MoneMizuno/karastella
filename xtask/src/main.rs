//! 開發用任務。用法：`cargo xtask <指令>`。
//! xtask 是開發工具，要直接讀檔（掃描公開內容），所以不受核心的檔案 I/O 禁令限制。
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

mod adapters;
mod deps;
mod dict;
mod i18n;
mod layers;
mod materials;
mod release;
mod studio;
mod unicode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("check") => check(),
        Some("bless") => bless(),
        // 只建範例外掛（外掛與命令列的測試要用；check 也會建）
        Some("examples") => {
            if example_plugins() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Some("unicode") => unicode::generate(&root()),
        Some("dict") => dict::generate(&root()),
        Some("i18n") => i18n::generate(&root()),
        // 桌面歌詞和 Studio 共用同一個開發用執行環境
        Some("studio" | "lyrics") => studio::studio(&root(), &args[1..]),
        Some("studio-test") => studio::studio_test(&root(), &args[1..]),
        Some("adapters") if args.get(1).map(String::as_str) == Some("client") => {
            if adapter_client() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Some("adapters") => adapters::run(&root(), &args[1..]),
        Some("release") => release::run(&root(), &args[1..]),
        Some("materials") => materials::run(&root(), &args[1..]),
        Some("deps") => deps::run(&root(), &args[1..]),
        Some("ui-shots") => {
            if ui_shots() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Some(cmd @ "fuzz") => {
            eprintln!("xtask {cmd}：模糊測試要 nightly 與 Linux，用 tools/fuzz.sh");
            ExitCode::from(2)
        }
        _ => {
            eprintln!(
                "用法：cargo xtask check | bless | examples | adapters [install|e2e] | unicode | dict | i18n | fuzz <target> [秒數] | studio [--without-extras] | lyrics [--without-extras] | studio-test [--offscreen] | release [--portable] [--serial <n>] [--official] [--sources] | materials [--with-downloads] [--verify] | deps [--since <提交>] | ui-shots"
            );
            ExitCode::from(2)
        }
    }
}

/// 更新期望檔：設 `KARASTELLA_BLESS=1` 跑測試，列出改了哪些檔。CI 裡不准。
fn bless() -> ExitCode {
    if std::env::var_os("CI").is_some() {
        eprintln!("✗ CI 裡不准更新期望檔");
        return ExitCode::from(1);
    }
    println!("── cargo test（KARASTELLA_BLESS=1）");
    let ok = Command::new("cargo")
        .args(["test", "--workspace"])
        .env("KARASTELLA_BLESS", "1")
        .current_dir(root())
        .status()
        .is_ok_and(|s| s.success());
    let changed = Command::new("git")
        .args(["status", "--short", "--", "tests/fixtures"])
        .current_dir(root())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    if changed.trim().is_empty() {
        println!("期望檔沒有變動");
    } else {
        println!(
            "改了這些期望檔（用 git diff 逐項確認再提交）：
{changed}"
        );
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask 在 workspace 根目錄底下")
        .to_path_buf()
}

/// 跑一個指令；成功回 true。
fn run(label: &str, program: &str, args: &[&str]) -> bool {
    start(label, Command::new(program).args(args))
}

fn start(label: &str, command: &mut Command) -> bool {
    println!("── {label}");
    match command.current_dir(root()).status() {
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

/// wasi-sdk 的 clang：`WASI_SDK_PATH`（tools/env.sh 設定），沒有就找 `.toolchain/wasi-sdk-*`。
fn wasi_clang() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "clang.exe" } else { "clang" };
    if let Some(p) = std::env::var_os("WASI_SDK_PATH") {
        let c = PathBuf::from(p).join("bin").join(exe);
        if c.is_file() {
            return Some(c);
        }
    }
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root().join(".toolchain"))
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("wasi-sdk-"))
        })
        .collect();
    dirs.sort();
    dirs.pop()
        .map(|d| d.join("bin").join(exe))
        .filter(|c| c.is_file())
}

/// 範例外掛：Rust 版格式檢查後編成 `wasm32-unknown-unknown`，C 版用 wasi-sdk 的 clang
/// 編成沒有任何匯入的 Wasm（輸出都在 `target/examples/`）。
fn example_plugins() -> bool {
    let manifest = "examples/plugin-rust/Cargo.toml";
    let Some(clang) = wasi_clang() else {
        eprintln!("✗ 找不到 wasi-sdk 的 clang：先 source tools/env.sh（.toolchain/wasi-sdk-*）");
        return false;
    };
    let _ = std::fs::create_dir_all(root().join("target/examples/c"));
    let c_ok = run(
        "clang（C 範例外掛，wasm32）",
        &clang.to_string_lossy(),
        &[
            "--target=wasm32",
            "-O2",
            "-nostdlib",
            "-ffreestanding",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-Wl,--no-entry",
            "-Wl,--strip-all",
            "-o",
            "target/examples/c/karastella_example_plugin_c.wasm",
            "examples/plugin-c/plugin.c",
        ],
    );
    c_ok && run(
        "cargo fmt --check（範例外掛）",
        "cargo",
        &["fmt", "--manifest-path", manifest, "--check"],
    ) && run(
        "cargo build（範例外掛，wasm32-unknown-unknown）",
        "cargo",
        &[
            "build",
            "--release",
            "--locked",
            "--target",
            "wasm32-unknown-unknown",
            "--manifest-path",
            manifest,
            "--target-dir",
            "target/examples",
        ],
    ) && assemble_extensions()
}

/// 播放器外掛的共用用戶端（`adapters/bridge/`）：工作區的 MinGW 編成 `target/adapters/client/karastella_bridge.dll`
/// （Linux 用系統的 cc 編成 `libkarastella_bridge.so`），警告當錯誤。正式的外掛另外由 `cargo xtask adapters` 編
/// （靜態連進外掛）；這裡的程式庫只給測試載入。
/// 假播放器（`tools/fakeplayer/`）也在這裡編成 `target/adapters/fakeplayer`（Windows 是 `.exe`）。
fn adapter_client() -> bool {
    if !(cfg!(windows) || cfg!(target_os = "linux")) {
        println!("── adapter-client：只在 Windows 與 Linux（略過）");
        return true;
    }
    let _ = std::fs::create_dir_all(root().join("target/adapters/client"));
    const WARN: [&str; 9] = [
        "-O2",
        "-std=c11",
        "-Wall",
        "-Wextra",
        "-Wpedantic",
        "-Wshadow",
        "-Wconversion",
        "-Wno-sign-conversion",
        "-Werror",
    ];
    if cfg!(target_os = "linux") {
        let so: Vec<&str> = WARN
            .iter()
            .copied()
            .chain([
                "-DKB_BUILD_DLL",
                "-shared",
                "-fPIC",
                "-fvisibility=hidden",
                "-pthread",
                "-o",
                "target/adapters/client/libkarastella_bridge.so",
                "adapters/bridge/karastella_bridge.c",
                "-ldl",
            ])
            .collect();
        let fake: Vec<&str> = WARN
            .iter()
            .copied()
            .chain([
                "-pthread",
                "-o",
                "target/adapters/fakeplayer",
                "tools/fakeplayer/fakeplayer.c",
                "adapters/bridge/karastella_bridge.c",
                "-ldl",
            ])
            .collect();
        return run("cc（外掛的共用用戶端，測試用程式庫）", "cc", &so)
            && run("cc（假播放器）", "cc", &fake);
    }
    let dll: Vec<&str> = WARN
        .iter()
        .copied()
        .chain([
            "-DKB_BUILD_DLL",
            "-shared",
            "-static-libgcc",
            "-o",
            "target/adapters/client/karastella_bridge.dll",
            "adapters/bridge/karastella_bridge.c",
            "-ladvapi32",
        ])
        .collect();
    let fake: Vec<&str> = WARN
        .iter()
        .copied()
        .chain([
            "-static-libgcc",
            "-o",
            "target/adapters/fakeplayer.exe",
            "tools/fakeplayer/fakeplayer.c",
            "adapters/bridge/karastella_bridge.c",
            "-ladvapi32",
        ])
        .collect();
    run("gcc（外掛的共用用戶端，測試用 DLL）", "gcc", &dll) && run("gcc（假播放器）", "gcc", &fake)
}

/// 把兩個範例外掛排成外掛資料夾（extension-and-abi §2.1）：`target/examples/extensions/<外掛 id>/`
/// 底下放描述檔與 Wasm 模組。CLI 的整合測試把這裡當外掛的搜尋路徑。
#[allow(clippy::disallowed_methods)]
fn assemble_extensions() -> bool {
    let base = root().join("target/examples/extensions");
    let plugins = [
        (
            "example-rust",
            "examples/plugin-rust/karastella-plugin.toml",
            "target/examples/wasm32-unknown-unknown/release/karastella_example_plugin.wasm",
            "karastella_example_plugin.wasm",
        ),
        (
            "example-c",
            "examples/plugin-c/karastella-plugin.toml",
            "target/examples/c/karastella_example_plugin_c.wasm",
            "karastella_example_plugin_c.wasm",
        ),
    ];
    for (id, descriptor, wasm, module) in plugins {
        let dir = base.join(id);
        // 每次重排：先清掉這個範例外掛自己的輸出資料夾（固定路徑），免得留著改名前的描述檔或模組
        // （否則公開建置的檢查會看到舊名字的檔）
        if let Err(e) = std::fs::remove_dir_all(&dir)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("✗ 清外掛資料夾 {id} 失敗：{e}");
            return false;
        }
        let copied = std::fs::create_dir_all(&dir)
            .and_then(|()| {
                std::fs::copy(root().join(descriptor), dir.join("karastella-plugin.toml"))
            })
            .and_then(|_| std::fs::copy(root().join(wasm), dir.join(module)));
        if let Err(e) = copied {
            eprintln!("✗ 排外掛資料夾 {id} 失敗：{e}");
            return false;
        }
    }
    true
}

/// 描述檔最上面（第一個表格之前）的 `id`＝外掛 id。
fn descriptor_id(text: &str) -> Option<String> {
    text.lines()
        .take_while(|l| !l.trim_start().starts_with('['))
        .find_map(|l| {
            let (k, v) = l.split_once('=')?;
            (k.trim() == "id").then(|| v.trim().trim_matches('"').to_string())
        })
}

/// 外掛輸出只有範例外掛（extension-and-abi §2.8）：
/// 外掛輸出資料夾只有 `examples/` 的範例外掛、每個資料夾只有描述檔與模組；git 不追蹤任何 Wasm，
/// 描述檔只在 `examples/`。
fn public_plugins() -> bool {
    println!("── 外掛輸出只有範例外掛");
    let mut bad = 0usize;
    let mut expected: Vec<(String, Vec<String>)> = Vec::new();
    for (descriptor, module) in [
        (
            "examples/plugin-rust/karastella-plugin.toml",
            "karastella_example_plugin.wasm",
        ),
        (
            "examples/plugin-c/karastella-plugin.toml",
            "karastella_example_plugin_c.wasm",
        ),
    ] {
        let Some(id) = std::fs::read_to_string(root().join(descriptor))
            .ok()
            .as_deref()
            .and_then(descriptor_id)
        else {
            eprintln!("✗ 讀不到範例外掛的 id：{descriptor}");
            return false;
        };
        expected.push((id, vec!["karastella-plugin.toml".into(), module.into()]));
    }
    let base = root().join("target/examples/extensions");
    let mut dirs: Vec<String> = match std::fs::read_dir(&base) {
        Ok(rd) => rd
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect(),
        Err(e) => {
            eprintln!("✗ 讀不到外掛輸出資料夾：{e}");
            return false;
        }
    };
    dirs.sort();
    for d in &dirs {
        let Some((_, files)) = expected.iter().find(|(id, _)| id == d) else {
            eprintln!("  不是範例外掛：target/examples/extensions/{d}");
            bad += 1;
            continue;
        };
        let mut got: Vec<String> = std::fs::read_dir(base.join(d))
            .map(|rd| {
                rd.filter_map(Result::ok)
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        got.sort();
        let mut want = files.clone();
        want.sort();
        if got != want {
            eprintln!(
                "  {d} 裡多了或少了檔案（有 {} 個，應該 {} 個）",
                got.len(),
                want.len()
            );
            bad += 1;
        }
    }
    for (id, _) in &expected {
        if !dirs.contains(id) {
            eprintln!("  缺少範例外掛：{id}");
            bad += 1;
        }
    }
    let Some(files) = git_files() else {
        eprintln!("✗ 讀不到 git 的檔案清單");
        return false;
    };
    for f in &files {
        let r = rel(f).replace('\\', "/");
        let name = f
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if r.ends_with(".wasm") {
            eprintln!("  git 追蹤了 Wasm 模組：{r}");
            bad += 1;
        } else if name == "karastella-plugin.toml" && !r.starts_with("examples/") {
            eprintln!("  描述檔不在 examples/：{r}");
            bad += 1;
        }
    }
    println!(
        "  輸出資料夾 {} 個外掛（範例 {} 個），{bad} 個問題",
        dirs.len(),
        expected.len()
    );
    bad == 0
}

/// Rust 版畫面的套件。它的測試用到 Windows 的字型與外殼，只在 Windows 編與跑；其他平台只檢查程式本身
/// （那裡只編跨平台的部分，正式版是 Qt 版）。
const UI: &str = "karastella-ui-slint";

fn lint(label: &str, picked: &[&str]) -> bool {
    let mut args = vec!["clippy", "--locked"];
    args.extend(picked);
    args.extend(["--", "-D", "warnings"]);
    run(label, "cargo", &args)
}

fn clippy() -> bool {
    let mut all = vec!["--workspace", "--all-targets"];
    if !cfg!(windows) {
        all.extend(["--exclude", UI]);
    }
    let ok = lint("cargo clippy", &all);
    // 量測用（spike）與測試用（testing）的功能也要檢查
    all.push("--all-features");
    let ok = lint("cargo clippy --all-features", &all) & ok;
    let ok = (cfg!(windows)
        || lint(
            "cargo clippy -p karastella-ui-slint",
            &["-p", UI, "--lib", "--bins"],
        ))
        & ok;
    // 桌面歌詞單獨建置（不含 Rust 版 Studio）也要編得過
    lint(
        "cargo clippy -p karastella-ui-slint --no-default-features",
        &["-p", UI, "--no-default-features", "--lib", "--bins"],
    ) & ok
}

fn tests() -> bool {
    // 有失敗也全部跑完：一次看到所有沒過的
    let mut args = vec![
        "test",
        "--workspace",
        "--all-features",
        "--locked",
        "--no-fail-fast",
    ];
    if !cfg!(windows) {
        println!("── {UI} 的測試：只在 Windows，略過");
        args.extend(["--exclude", UI]);
    }
    let mut cargo = Command::new("cargo");
    // 綁定套件的測試程式要 python3.dll：用工作區的 Python，不必在系統另外裝
    let python = root().join(".toolchain").join("python");
    if cfg!(windows) && python.is_dir() {
        let old = std::env::var_os("PATH").unwrap_or_default();
        let dirs = std::iter::once(python).chain(std::env::split_paths(&old));
        if let Ok(path) = std::env::join_paths(dirs) {
            cargo.env("PATH", path);
        }
    }
    start("cargo test --all-features", cargo.args(&args))
}

/// 這個平台沒有跑、或只跑了一部分的項目：結果表照實寫，不只寫 ✓。
fn not_run(name: &str) -> Option<&'static str> {
    match name {
        "adapter-client" if !cfg!(any(windows, target_os = "linux")) => {
            Some("這個平台沒有跑：只有 Windows 與 Linux")
        }
        "test" if !cfg!(windows) => Some("不含 Rust 版畫面的測試：只在 Windows 跑"),
        "ui-shots" if !cfg!(windows) => Some("這個平台沒有跑：只在 Windows"),
        _ => None,
    }
}

fn check() -> ExitCode {
    // 依序執行（vec! 的元素照順序求值）
    let mut results: Vec<(&str, bool)> = vec![
        (
            "fmt",
            run("cargo fmt --check", "cargo", &["fmt", "--all", "--check"]),
        ),
        ("clippy", clippy()),
        // 範例外掛編成 Wasm（extension-and-abi §2.8）；外掛執行環境的端到端測試要用
        ("example-plugins", example_plugins()),
        ("public-plugins", public_plugins()),
        // 播放器外掛的共用用戶端編成 DLL；karastella-shell 的 adapter_client 測試要用
        ("adapter-client", adapter_client()),
        // 讀音自動推測的辭典（auto-reading §2.6）；核心的 autoread_engine 測試要用
        ("dictionary", dict::ensure(&root())),
        ("test", tests()),
        // Rust 版畫面畫成圖與自動檢查
        ("ui-shots", ui_shots()),
        ("python", studio::lint(&root())),
        ("i18n", i18n::check(&root())),
        (
            "deny",
            run(
                "cargo deny check",
                "cargo",
                &[
                    "deny",
                    "--locked",
                    "check",
                    "advisories",
                    "bans",
                    "licenses",
                    "sources",
                ],
            ),
        ),
        // 分層規則
        ("layers", layers::check(&root())),
        ("public-scan", public_scan()),
        ("line-endings", line_endings()),
        // 舊版本的測試執行檔：每個程式只留最新一份，不影響結果
        ("prune-old-exes", prune_old_exes()),
        // 舊的增量編譯快取（不清會一直累積）
        ("prune-old-incremental", prune_old_incremental()),
    ];
    // 本機附加的檢查（KARASTELLA_CHECK_HOOK；沒設就不列這一項）
    if let Some(script) = std::env::var_os("KARASTELLA_CHECK_HOOK") {
        results.push(("local-hook", local_hook(&script)));
    }

    println!("\n結果：");
    let mut ok = true;
    for (name, passed) in &results {
        let note = not_run(name).map_or_else(String::new, |why| format!("（{why}）"));
        println!("  {} {name}{note}", if *passed { "✓" } else { "✗" });
        ok &= passed;
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// 舊的增量編譯快取多久沒用就清（天）。
const INCREMENTAL_KEEP_DAYS: u64 = 3;

/// 清掉 `target/debug/incremental` 裡很久沒用的快取（不清會累積到數百 GiB）：
/// cargo 只清同一份（同一組功能與選項）裡的舊快取；檢查用好幾組功能組合編，組合或相依一換，舊的那一份就永遠留著。
/// 只看這一層、名字是 `<套件>-<13 位小寫英數>` 的資料夾（逐項比對，不用萬用字元），修改時間超過
/// [`INCREMENTAL_KEEP_DAYS`] 天的用絕對路徑整個刪（cargo 每次編到那一份都會在裡面建新的一次，資料夾的修改時間跟著更新）。
/// 刪到還會用的，下次 cargo 只是重新從頭編那個套件。
fn prune_old_incremental() -> bool {
    println!("── 清很久沒用的增量編譯快取（超過 {INCREMENTAL_KEEP_DAYS} 天）");
    let dir = root().join("target").join("debug").join("incremental");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        println!("沒有 {}，略過", dir.display());
        return true;
    };
    let keep = std::time::Duration::from_secs(INCREMENTAL_KEEP_DAYS * 24 * 3600);
    let now = std::time::SystemTime::now();
    let (mut total, mut count, mut failed) = (0u64, 0u64, 0u64);
    for e in entries.filter_map(Result::ok) {
        let name = e.file_name().to_string_lossy().to_string();
        let Some((_, hash)) = name.rsplit_once('-') else {
            continue;
        };
        if hash.len() != 13
            || !hash
                .bytes()
                .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
        {
            continue;
        }
        // 連結不跟（symlink_metadata 不會穿過去）
        let Ok(meta) = std::fs::symlink_metadata(e.path()) else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        total += 1;
        let age = meta
            .modified()
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .unwrap_or_default();
        if age <= keep {
            continue;
        }
        let path = dir.join(&name);
        if !path.is_absolute() || path.parent() != Some(dir.as_path()) {
            continue;
        }
        match std::fs::remove_dir_all(&path) {
            Ok(()) => count += 1,
            Err(_) => failed += 1,
        }
    }
    println!(
        "{total} 份裡刪了 {count} 份{}",
        if failed > 0 {
            format!("；{failed} 份刪不掉（可能正在用），下次再清")
        } else {
            String::new()
        }
    );
    true
}

/// 清掉 `target/debug/deps` 裡舊版本的執行檔（不清會累積到數百 GB）：
/// 程式碼或編譯選項一改，cargo 就多一個新雜湊的執行檔、舊的不清。只看這一層、名字是 `<名稱>-<16 位十六進位>.exe` 的檔
/// （逐檔比對，不用萬用字元），同名的照修改時間留最新一份，其餘用絕對路徑一個一個刪、列出刪了多少。
/// 被刪到的若其實還在用，下次 cargo 會發現輸出不見、重新連結。只在 Windows（其他平台的執行檔沒有副檔名，先不動）。
fn prune_old_exes() -> bool {
    println!("── 清舊版本的測試執行檔（每個程式留最新一份）");
    if !cfg!(windows) {
        println!("只在 Windows，略過");
        return true;
    }
    let deps = root().join("target").join("debug").join("deps");
    let Ok(dir) = std::fs::read_dir(&deps) else {
        println!("沒有 {}，略過", deps.display());
        return true;
    };
    let mut groups: std::collections::BTreeMap<
        String,
        Vec<(std::time::SystemTime, std::path::PathBuf, u64)>,
    > = std::collections::BTreeMap::new();
    for e in dir.filter_map(Result::ok) {
        let name = e.file_name().to_string_lossy().to_string();
        let Some(stem) = name.strip_suffix(".exe") else {
            continue;
        };
        let Some((base, hash)) = stem.rsplit_once('-') else {
            continue;
        };
        if hash.len() != 16
            || !hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            continue;
        }
        let Ok(meta) = e.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let when = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
        groups
            .entry(base.to_string())
            .or_default()
            .push((when, deps.join(&name), meta.len()));
    }
    let (mut count, mut bytes, mut failed) = (0u64, 0u64, 0u64);
    for items in groups.values_mut() {
        items.sort_by_key(|a| std::cmp::Reverse(a.0));
        for (_, path, size) in items.iter().skip(1) {
            if !path.is_absolute() || path.parent() != Some(deps.as_path()) {
                continue;
            }
            match std::fs::remove_file(path) {
                Ok(()) => {
                    count += 1;
                    bytes += size;
                }
                Err(_) => failed += 1,
            }
        }
    }
    #[allow(clippy::cast_precision_loss)]
    let gb = bytes as f64 / 1e9;
    println!(
        "刪了 {count} 個、{gb:.1} GB（{} 種各留最新一份）{}",
        groups.len(),
        if failed > 0 {
            format!("；{failed} 個刪不掉（可能正在用），下次再清")
        } else {
            String::new()
        }
    );
    true
}

/// 把 Rust 版的畫面畫成圖（`target/ui-shots/`，軟體繪製、不開視窗），並跑圖上的自動檢查。
/// 只在 Windows（畫面程式目前只在 Windows 建）；其他平台略過。
fn ui_shots() -> bool {
    if !cfg!(windows) {
        println!("── ui-shots：只在 Windows，略過");
        return true;
    }
    run(
        "ui-shots（Rust 版畫面畫成圖＋自動檢查）",
        "cargo",
        &[
            "run",
            "--quiet",
            "--locked",
            "-p",
            "karastella-ui-slint",
            "--features",
            "blueprint",
            "--bin",
            "ui-shots",
            "--",
            "target/ui-shots",
        ],
    )
}

/// git 追蹤或準備加入的檔案（不含 .gitignore 排除的）。
fn git_files() -> Option<Vec<PathBuf>> {
    let out = Command::new("git")
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .current_dir(root())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(
        out.stdout
            .split(|b| *b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| root().join(String::from_utf8_lossy(s).as_ref()))
            .collect(),
    )
}

/// 內容掃描：追蹤中的檔不得含本機使用者資料夾的絕對路徑。內建兩種規則：
/// 一般的使用者資料夾路徑（斜線或反斜線、英數的使用者名稱；測試裡的 `C:\Users\u` 這類範例名稱不算），
/// 以及這台電腦目前的使用者名稱出現在使用者資料夾路徑裡（任何寫法）。環境變數
/// `KARASTELLA_SCAN_PATTERNS` 指向一個規則檔（每行一條不分大小寫的正規表示式，`#` 開頭是註解）時，
/// 那些規則一起掃。
fn public_scan() -> bool {
    println!("── 內容掃描");
    let mut patterns: Vec<String> = vec![GENERIC_USER_PATH.to_string()];
    patterns.extend(user_folder_patterns());
    if let Some(path) = std::env::var_os("KARASTELLA_SCAN_PATTERNS") {
        match std::fs::read_to_string(&path) {
            Ok(text) => patterns.extend(
                text.lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty() && !l.starts_with('#'))
                    .map(|l| format!("(?i){l}")),
            ),
            Err(e) => {
                eprintln!("✗ 讀不到 KARASTELLA_SCAN_PATTERNS 指的規則檔：{e}");
                return false;
            }
        }
    }
    let regexes: Vec<fancy_regex::Regex> = match patterns
        .iter()
        .map(|p| fancy_regex::Regex::new(p))
        .collect()
    {
        Ok(r) => r,
        Err(e) => {
            eprintln!("✗ 掃描規則有看不懂的寫法：{e}");
            return false;
        }
    };
    let Some(files) = git_files() else {
        eprintln!("✗ 讀不到 git 的檔案清單");
        return false;
    };
    let mut hits = 0usize;
    for f in &files {
        let Ok(bytes) = std::fs::read(f) else {
            continue;
        };
        let bytes = without_pixels(bytes);
        let text = String::from_utf8_lossy(&bytes);
        for (i, re) in regexes.iter().enumerate() {
            if re.is_match(text.as_ref()).unwrap_or(false) {
                hits += 1;
                // 只印檔名與規則編號，不印命中的內容
                eprintln!("  命中：{}（規則 #{}）", rel(f), i + 1);
            }
        }
    }
    println!(
        "  掃了 {} 個檔，{} 條規則，{hits} 處命中",
        files.len(),
        regexes.len()
    );
    hits == 0
}

/// PNG 只看像素以外的部分（文字、時間、相機資訊、結尾之後多出來的）：像素是壓縮過的，任何一段位元組都可能碰巧像
/// 規則裡的短字。其他的檔、讀不懂的 PNG 原樣回傳、整個都看。
fn without_pixels(bytes: Vec<u8>) -> Vec<u8> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    if !bytes.starts_with(SIGNATURE) {
        return bytes;
    }
    let (mut out, mut at) = (Vec::new(), SIGNATURE.len());
    while let Some(head) = bytes.get(at..at + 8) {
        let size = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let Some(data) = bytes.get(at + 8..(at + 8).saturating_add(size)) else {
            return bytes;
        };
        if &head[4..] != b"IDAT" {
            out.extend_from_slice(data);
            out.push(b'\n');
        }
        at += 12 + size;
        if &head[4..] == b"IEND" {
            break;
        }
    }
    out.extend_from_slice(bytes.get(at..).unwrap_or_default());
    out
}

/// 一般的使用者資料夾路徑：磁碟代號＋`Users`＋兩個字以上的英數名稱，斜線或反斜線（含字串裡跳脫過的 `\\`）。
const GENERIC_USER_PATH: &str = r"(?i)\b[a-z]:[\\/]+users[\\/]+[a-z0-9._-]{2,}";

/// 這台電腦目前的使用者名稱（`USERNAME`、`USER`，以及使用者資料夾的最後一段）出現在使用者資料夾路徑裡的規則。
/// 名稱照字面比對（特殊字元先跳脫）；一個字的名稱不收，免得和範例路徑相撞。
fn user_folder_patterns() -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for key in ["USERNAME", "USER"] {
        if let Ok(v) = std::env::var(key) {
            names.push(v);
        }
    }
    for key in ["USERPROFILE", "HOME"] {
        if let Some(v) = std::env::var_os(key)
            && let Some(last) = std::path::Path::new(&v).file_name()
        {
            names.push(last.to_string_lossy().into_owned());
        }
    }
    names.sort();
    names.dedup();
    names
        .iter()
        .map(|n| n.trim())
        .filter(|n| n.chars().count() >= 2)
        .map(user_name_pattern)
        .collect()
}

/// 一個使用者名稱的規則：`users` 或 `home` 底下的那一層剛好是這個名稱（不分大小寫、斜線或反斜線）。
fn user_name_pattern(name: &str) -> String {
    let escaped: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' {
                c.to_string()
            } else {
                format!("\\{c}")
            }
        })
        .collect();
    format!(r"(?i)(?:users|home)[\\/]+{escaped}(?![\w])")
}

/// 本機附加的檢查：環境變數 `KARASTELLA_CHECK_HOOK` 指向一支 Python 程式時，用工作區的可攜 Python 執行
/// （參數是工作區根目錄），結束碼 0 算通過。
fn local_hook(script: &std::ffi::OsStr) -> bool {
    let Some(py) = studio::toolchain(&root()) else {
        return false;
    };
    let mut c = Command::new(&py.python);
    c.current_dir(root())
        .args(["-I", "-B", "-X", "utf8"])
        .arg(script)
        .arg(root());
    studio::ok("本機附加檢查", &mut c)
}

/// 工作資料夾裡的換行照 `.gitattributes`：該是 LF 的檔不得是 CRLF（git 存的是 LF，但打包時拿的是工作資料夾裡的檔；
/// 改檔的腳本若寫成 CRLF，打包出的檔就會是 CRLF）。
fn line_endings() -> bool {
    println!("── 換行（工作資料夾照 .gitattributes）");
    let out = Command::new("git")
        .args(["ls-files", "--eol"])
        .current_dir(root())
        .output();
    let Ok(o) = out else {
        eprintln!("✗ 無法執行 git");
        return false;
    };
    if !o.status.success() {
        eprintln!("✗ git ls-files --eol 失敗");
        return false;
    }
    let text = String::from_utf8_lossy(&o.stdout);
    let bad: Vec<&str> = text
        .lines()
        .filter(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            // 欄位：i/<索引> w/<工作資料夾> attr/<屬性…> <路徑>
            f.len() >= 4
                && f[1] == "w/crlf"
                && !l.contains("eol=crlf")
                && !l.contains("-text")
                && !l.ends_with(".out")
        })
        .filter_map(|l| l.split('\t').nth(1))
        .collect();
    if bad.is_empty() {
        return true;
    }
    eprintln!("✗ 這些檔在工作資料夾裡是 CRLF（應該是 LF）：");
    for f in &bad {
        eprintln!("  {f}");
    }
    false
}

fn rel(p: &Path) -> String {
    p.strip_prefix(root()).unwrap_or(p).display().to_string()
}

#[cfg(test)]
mod scan_tests {
    /// 測試用的路徑在執行時才組起來：原始碼裡不出現完整的使用者資料夾路徑（內容掃描會掃到自己）。
    fn path(drive: &str, sep: &str, parts: &[&str]) -> String {
        format!("{drive}:{sep}{}", parts.join(sep))
    }

    #[test]
    fn images_are_scanned_without_their_pixels() {
        let chunk = |kind: &[u8], data: &[u8]| {
            let size = u32::try_from(data.len()).expect("小").to_be_bytes();
            [&size, kind, data, &[0; 4]].concat()
        };
        let png = |parts: &[Vec<u8>]| [b"\x89PNG\r\n\x1a\n".to_vec(), parts.concat()].concat();
        let has = |bytes: Vec<u8>, word: &[u8]| {
            super::without_pixels(bytes)
                .windows(word.len())
                .any(|w| w == word)
        };
        let (head, end) = (chunk(b"IHDR", &[1; 13]), chunk(b"IEND", b""));
        // 像素裡碰巧像的不算；文字區塊、結尾之後的照樣看得到
        let pixels = chunk(b"IDAT", b"xx secret xx");
        assert!(!has(
            png(&[head.clone(), pixels.clone(), end.clone()]),
            b"secret"
        ));
        let note = chunk(b"tEXt", b"Comment\0secret");
        assert!(has(
            png(&[head.clone(), note, pixels.clone(), end.clone()]),
            b"secret"
        ));
        let after = [
            png(&[head.clone(), pixels.clone(), end]),
            b"secret".to_vec(),
        ]
        .concat();
        assert!(has(after, b"secret"));
        // 被截斷的 PNG、不是 PNG 的：整個都看
        let mut cut = png(&[head, pixels]);
        cut.truncate(cut.len() - 6);
        assert!(has(cut, b"secret"));
        assert!(has(b"plain secret text".to_vec(), b"secret"));
    }

    #[test]
    fn user_folder_rules_catch_both_slashes_and_skip_examples() {
        let users = "Users";
        let generic = fancy_regex::Regex::new(super::GENERIC_USER_PATH).expect("規則");
        assert!(
            generic
                .is_match(&path("C", "\\", &[users, "someone", "a.lrc"]))
                .expect("比對")
        );
        assert!(
            generic
                .is_match(&path("C", "\\\\", &[users, "someone"]))
                .expect("比對")
        );
        assert!(
            generic
                .is_match(&path("D", "/", &[users, "someone", "x"]))
                .expect("比對")
        );
        assert!(
            !generic
                .is_match(&path("C", "\\", &[users, "u"]))
                .expect("比對")
        );
        assert!(
            !generic
                .is_match(&path("C", "\\", &[users, "測試"]))
                .expect("比對")
        );
        assert!(
            !generic
                .is_match(&path("C", "\\\\", &[users, "（使用者）"]))
                .expect("比對")
        );
        // 實際名稱的規則（用假的名稱測）
        let re = fancy_regex::Regex::new(&super::user_name_pattern("Sample.User-1")).expect("規則");
        assert!(
            re.is_match(&path("C", "\\", &[users, "sample.user-1", "Music"]))
                .expect("比對")
        );
        assert!(
            re.is_match(&format!("/{}/{}/x", "home", "Sample.User-1"))
                .expect("比對")
        );
        assert!(
            !re.is_match(&path("C", "\\", &[users, "Sample.User-10"]))
                .expect("比對")
        );
        assert!(
            !re.is_match(&path("C", "\\", &[users, "SampleXUser-1"]))
                .expect("比對")
        );
    }
}
