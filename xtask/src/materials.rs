//! `cargo xtask materials [--with-downloads] [--verify]`：建置原料包。
//!
//! 目的：十年後不靠外部網站也能重建同一個版本。放在 `target/build-materials/Karastella-materials-v<版本>-<提交>/`：
//! - `vendor/`：`cargo vendor --versioned-dirs` 收的全部 Rust 套件原始碼（主 workspace、範例外掛、模糊測試三份
//!   Cargo.lock）；每個套件自帶 `.cargo-checksum.json`，cargo 用它和 Cargo.lock 的雜湊核對。
//!   `cargo-config.toml` 是改用這份原始碼的設定（`cargo vendor` 印出來的那一段）。
//! - `lock/`：三份 Cargo.lock 與 `rust-toolchain.toml` 的副本。
//! - `materials.json`：Rust 工具鏈（`rustc -vV`、`cargo -V`）、可攜 Python 與裝在裡面的套件（版本、wheel 標籤、
//!   RECORD 的雜湊）、`.toolchain/downloads/` 每個原始檔的雜湊、Android 的 NDK／build-tools／平台版本
//!   （照 `crates/karastella-ui-slint/android/` 的建置腳本與 manifest 讀出來，不是另外抄一份）。
//! - `README.md`：怎麼用這一包離線重建。
//!
//! 這一包只供內部保存：`--with-downloads` 收進的播放器 SDK、字型等下載檔不一定允許再散佈，不對外公開。
//!
//! 選項：
//! - `--with-downloads`：連 `.toolchain/downloads/` 列了雜湊的原始檔一起複製（虛擬機用的 `.iso` 除外），複製後逐檔核對雜湊。
//! - `--verify`：用這份 vendor 離線解析整個相依圖（`cargo metadata --offline --locked`），再離線編一次 `karastella-core`
//!   （另一個 target 資料夾 `target/build-materials/verify-target`，不動開發用的建置），證明不連網也建得起來。
//!
//! 只寫 `target/build-materials/` 底下；同名的資料夾已經存在就停（不覆蓋舊的）。

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::studio::{ok, pip_env, toolchain};

/// 主 workspace 以外、也要一起收原始碼的 Cargo 專案（各有自己的 Cargo.lock；獨立的試驗專案不收）
const EXTRA_MANIFESTS: &[&str] = &["examples/plugin-rust/Cargo.toml", "fuzz/Cargo.toml"];

/// 不複製的下載檔：Windows 測試環境的安裝映像（建置用不到、又有好幾 GB）
fn skip_download(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".iso")
}

pub fn run(root: &Path, args: &[String]) -> ExitCode {
    let mut with_downloads = false;
    let mut verify = false;
    for a in args {
        match a.as_str() {
            "--with-downloads" => with_downloads = true,
            "--verify" => verify = true,
            other => {
                eprintln!("✗ 不認得的選項 {other}（只有 --with-downloads、--verify）");
                return ExitCode::from(2);
            }
        }
    }
    match build(root, with_downloads, verify) {
        Ok(out) => {
            println!("✓ 建置原料包：{}", out.display());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("✗ {e}");
            ExitCode::from(1)
        }
    }
}

fn build(root: &Path, with_downloads: bool, verify: bool) -> Result<PathBuf, String> {
    let version = workspace_version(root)?;
    let (commit, dirty) = git_commit(root)?;
    let base = root.join("target").join("build-materials");
    let name = format!("Karastella-materials-v{version}-{commit}");
    let done = base.join(&name);
    if done.exists() {
        return Err(format!(
            "{} 已經有了；舊的原料包不覆蓋（要重做請先自己移走）",
            done.display()
        ));
    }
    // 先做在 `.partial`，全部成功才改名；上一次做到一半的那一份（只會是這個程式自己建的）先清掉
    let out = base.join(format!("{name}.partial"));
    if std::fs::symlink_metadata(&out).is_ok() {
        if out.parent() != Some(base.as_path()) || !out.is_absolute() {
            return Err(format!("不清 {}：位置不對", out.display()));
        }
        println!("── 清掉上一次沒做完的 {}", out.display());
        std::fs::remove_dir_all(&out).map_err(|e| format!("清不掉 {}：{e}", out.display()))?;
    }
    std::fs::create_dir_all(&out).map_err(|e| format!("建不了 {}：{e}", out.display()))?;

    // 1. Rust 套件原始碼
    let vendor = out.join("vendor");
    let mut cmd = Command::new(cargo());
    cmd.current_dir(root)
        .args(["vendor", "--locked", "--versioned-dirs"]);
    for m in EXTRA_MANIFESTS {
        cmd.args(["--sync", m]);
    }
    cmd.arg(&vendor);
    println!(
        "── cargo vendor（主 workspace＋{}）",
        EXTRA_MANIFESTS.join("、")
    );
    let o = cmd
        .output()
        .map_err(|e| format!("cargo vendor 無法執行：{e}"))?;
    if !o.status.success() {
        return Err(format!(
            "cargo vendor 失敗（{}）：{}",
            o.status,
            String::from_utf8_lossy(&o.stderr)
        ));
    }
    let config = String::from_utf8_lossy(&o.stdout).into_owned();
    write(&out.join("cargo-config.toml"), &relative_config(&config))?;
    let crates = count_dirs(&vendor)?;

    // 2. 鎖檔的副本
    let lock = out.join("lock");
    let mut locks = vec![("Cargo.lock".to_string(), root.join("Cargo.lock"))];
    for m in EXTRA_MANIFESTS {
        let dir = Path::new(m).parent().unwrap_or(Path::new(""));
        locks.push((
            format!("{}/Cargo.lock", dir.display()).replace('\\', "/"),
            root.join(dir).join("Cargo.lock"),
        ));
    }
    locks.push((
        "rust-toolchain.toml".to_string(),
        root.join("rust-toolchain.toml"),
    ));
    let mut lock_hashes = serde_json::Map::new();
    for (name, src) in &locks {
        let dst = lock.join(name);
        if let Some(p) = dst.parent() {
            std::fs::create_dir_all(p).map_err(|e| format!("建不了 {}：{e}", p.display()))?;
        }
        std::fs::copy(src, &dst).map_err(|e| format!("複製不了 {}：{e}", src.display()))?;
        lock_hashes.insert(name.clone(), json!(sha256_file(&dst)?));
    }

    // 3. 清單
    let downloads = downloads(root)?;
    let manifest = json!({
        "format": 1,
        "version": version,
        "commit": commit,
        "working_tree_dirty": dirty,
        "rust": {
            "rustc": capture(Command::new("rustc").arg("-vV").current_dir(root))?,
            "cargo": capture(Command::new(cargo()).arg("-V").current_dir(root))?,
            "vendored_crates": crates,
            "locks": lock_hashes,
        },
        "python": python(root)?,
        "android": android(root)?,
        "downloads": downloads,
    });
    write(
        &out.join("materials.json"),
        &(serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())? + "\n"),
    )?;
    write(
        &out.join("README.md"),
        &readme(&version, &commit, dirty, crates),
    )?;

    // 4. 下載的原始檔（選用）
    if with_downloads {
        copy_downloads(root, &out.join("downloads"), &manifest["downloads"])?;
    }

    // 5. 離線驗證（選用）
    if verify {
        verify_offline(root, &vendor, &base.join("verify-target"))?;
    }
    println!(
        "   {crates} 個套件；工作樹{}",
        if dirty {
            "有未提交的變更（清單有記）"
        } else {
            "是乾淨的"
        }
    );
    std::fs::rename(&out, &done).map_err(|e| format!("{} 改名不了：{e}", out.display()))?;
    Ok(done)
}

fn cargo() -> String {
    std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string())
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    std::fs::write(path, text).map_err(|e| format!("寫不了 {}：{e}", path.display()))
}

fn capture(cmd: &mut Command) -> Result<String, String> {
    let o = cmd.output().map_err(|e| format!("無法執行：{e}"))?;
    if !o.status.success() {
        return Err(format!(
            "{:?} 失敗：{}",
            cmd.get_program(),
            String::from_utf8_lossy(&o.stderr)
        ));
    }
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn workspace_version(root: &Path) -> Result<String, String> {
    let text = std::fs::read_to_string(root.join("Cargo.toml")).map_err(|e| e.to_string())?;
    let mut in_pkg = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_pkg = t == "[workspace.package]";
        } else if in_pkg && let Some(v) = t.strip_prefix("version") {
            let v = v
                .trim_start()
                .trim_start_matches('=')
                .trim()
                .trim_matches('"');
            return Ok(v.to_string());
        }
    }
    Err("Cargo.toml 的 [workspace.package] 沒有 version".to_string())
}

fn git_commit(root: &Path) -> Result<(String, bool), String> {
    let commit = capture(
        Command::new("git")
            .args(["rev-parse", "--short=12", "HEAD"])
            .current_dir(root),
    )?;
    // 只看追蹤中的檔（未追蹤的私有檔不算）
    let status = capture(
        Command::new("git")
            .args(["status", "--porcelain", "--untracked-files=no"])
            .current_dir(root),
    )?;
    Ok((commit, !status.is_empty()))
}

/// `cargo vendor` 印出的設定寫的是絕對路徑；改成相對於原料包（`vendor`），換位置也能用
fn relative_config(text: &str) -> String {
    let mut out = String::from(
        "# 用這一包的原始碼建置：把這段放進專案的 .cargo/config.toml，或在 cargo 指令加\n\
         #   --config <這個檔>\n\
         # 用之前把 directory 改成這一包 vendor/ 資料夾的完整路徑\n",
    );
    for line in text.lines() {
        if line.trim_start().starts_with("directory") {
            out.push_str("directory = \"vendor\"\n");
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

fn count_dirs(dir: &Path) -> Result<usize, String> {
    Ok(std::fs::read_dir(dir)
        .map_err(|e| format!("讀不了 {}：{e}", dir.display()))?
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .count())
}

fn sha256_file(path: &Path) -> Result<String, String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| format!("開不了 {}：{e}", path.display()))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f
            .read(&mut buf)
            .map_err(|e| format!("讀不了 {}：{e}", path.display()))?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>())
}

/// 可攜 Python 與裝在裡面的套件
fn python(root: &Path) -> Result<Value, String> {
    let py = toolchain(root).ok_or("找不到可攜 Python")?;
    const SCRIPT: &str = r#"import json, sys, hashlib, importlib.metadata as m
out = []
for d in m.distributions():
    w = d.read_text("WHEEL") or ""
    tags = [l.split(":", 1)[1].strip() for l in w.splitlines() if l.startswith("Tag:")]
    rec = d.read_text("RECORD")
    out.append({"name": d.metadata["Name"], "version": d.version, "wheel_tags": tags,
                "record_sha256": hashlib.sha256(rec.encode("utf-8")).hexdigest() if rec else None})
out.sort(key=lambda x: x["name"].lower())
print(json.dumps({"version": sys.version.split()[0], "build": sys.version, "packages": out}))
"#;
    let mut cmd = Command::new(&py.python);
    cmd.args(["-I", "-B", "-c", SCRIPT]).current_dir(root);
    pip_env(&mut cmd, root);
    let text = capture(&mut cmd)?;
    serde_json::from_str(&text).map_err(|e| format!("Python 套件清單解析不了：{e}"))
}

/// Android 建置用的版本：照建置腳本與 manifest 讀，免得兩邊不一致
fn android(root: &Path) -> Result<Value, String> {
    let dir = root.join("crates/karastella-ui-slint/android");
    let script = std::fs::read_to_string(dir.join("build.sh")).map_err(|e| e.to_string())?;
    let manifest =
        std::fs::read_to_string(dir.join("AndroidManifest.xml")).map_err(|e| e.to_string())?;
    let find = |text: &str, pat: &str| -> Value {
        fancy_regex::Regex::new(pat)
            .ok()
            .and_then(|re| re.captures(text).ok().flatten())
            .and_then(|c| c.get(1).map(|m| json!(m.as_str())))
            .unwrap_or(Value::Null)
    };
    Ok(json!({
        "ndk": find(&script, r"ndk/([0-9][0-9.]*)"),
        "build_tools": find(&script, r"build-tools/([0-9][0-9.]*)"),
        "platform": find(&script, r"platforms/android-([0-9]+)"),
        "jdk": find(&script, r"JDK ([0-9]+)"),
        "min_sdk": find(&manifest, r#"minSdkVersion="([0-9]+)""#),
        "target_sdk": find(&manifest, r#"targetSdkVersion="([0-9]+)""#),
        "source": "crates/karastella-ui-slint/android/build.sh、AndroidManifest.xml",
    }))
}

/// `tools/sources.json` 列的檔裡放在 `.toolchain/downloads/` 的：（相對位置, 雜湊）
fn listed() -> Result<Vec<(String, String)>, String> {
    Ok(crate::dict::sources()?
        .iter()
        .filter_map(|i| {
            let rel = i["path"].as_str()?.strip_prefix(".toolchain/downloads/")?;
            Some((rel.to_owned(), i["sha256"].as_str()?.to_ascii_lowercase()))
        })
        .collect())
}

/// `.toolchain/downloads/` 裡的原始檔：`tools/sources.json` 列的，加上另外記了雜湊的——`<檔>.sha256`（第一個欄位是
/// 雜湊）與 `SHA256SUMS.txt`（`雜湊 檔名`）
fn downloads(root: &Path) -> Result<Value, String> {
    let base = root.join(".toolchain").join("downloads");
    let mut list: Vec<(PathBuf, String)> = listed()?
        .into_iter()
        .map(|(rel, hash)| (base.join(rel), hash))
        .collect();
    let mut stack = vec![base.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.filter_map(Result::ok) {
            let p = e.path();
            // 連結不跟（sandbox-paths 的原則）
            let Ok(meta) = std::fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.is_dir() {
                stack.push(p);
                continue;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            let text = || std::fs::read_to_string(&p).unwrap_or_default();
            if let Some(target) = name.strip_suffix(".sha256") {
                if let Some(hash) = text().split_whitespace().next() {
                    list.push((dir.join(target), hash.to_ascii_lowercase()));
                }
            } else if name == "SHA256SUMS.txt" {
                for line in text().lines() {
                    let mut it = line.split_whitespace();
                    if let (Some(hash), Some(file)) = (it.next(), it.next()) {
                        list.push((
                            dir.join(file.trim_start_matches('*')),
                            hash.to_ascii_lowercase(),
                        ));
                    }
                }
            }
        }
    }
    list.sort();
    list.dedup();
    let mut out = Vec::new();
    for (path, hash) in list {
        let rel = path
            .strip_prefix(&base)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let size = std::fs::metadata(&path).ok().map(|m| m.len());
        out.push(json!({"file": rel, "sha256": hash, "size": size, "present": size.is_some()}));
    }
    Ok(Value::Array(out))
}

fn copy_downloads(root: &Path, to: &Path, list: &Value) -> Result<(), String> {
    let base = root.join(".toolchain").join("downloads");
    let missing: Vec<String> = listed()?
        .into_iter()
        .map(|(rel, _)| rel)
        .filter(|rel| !base.join(rel).is_file())
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "還缺 {}：先執行 tools\\bootstrap.ps1 -For check,release,distribute",
            missing.join("、")
        ));
    }
    let mut n = 0usize;
    let mut bytes = 0u64;
    for item in list.as_array().into_iter().flatten() {
        let (Some(rel), Some(hash)) = (item["file"].as_str(), item["sha256"].as_str()) else {
            continue;
        };
        if skip_download(rel) || item["present"] != json!(true) {
            continue;
        }
        let src = base.join(rel);
        let dst = to.join(rel);
        if let Some(p) = dst.parent() {
            std::fs::create_dir_all(p).map_err(|e| format!("建不了 {}：{e}", p.display()))?;
        }
        std::fs::copy(&src, &dst).map_err(|e| format!("複製不了 {}：{e}", src.display()))?;
        let got = sha256_file(&dst)?;
        if got != hash {
            return Err(format!("{rel} 的雜湊不符：記的是 {hash}、複製出來是 {got}"));
        }
        n += 1;
        bytes += std::fs::metadata(&dst).map(|m| m.len()).unwrap_or(0);
    }
    println!(
        "── 下載的原始檔：{n} 個、{:.1} MiB，雜湊都相符",
        bytes as f64 / 1048576.0
    );
    Ok(())
}

fn verify_offline(root: &Path, vendor: &Path, target: &Path) -> Result<(), String> {
    let dir = vendor.to_string_lossy().replace('\\', "/");
    let configs = [
        "source.crates-io.replace-with=\"kotonoha-materials\"".to_string(),
        format!("source.kotonoha-materials.directory=\"{dir}\""),
    ];
    let with = |cmd: &mut Command| {
        for c in &configs {
            cmd.args(["--config", c]);
        }
    };
    let mut manifests = vec!["Cargo.toml".to_string()];
    manifests.extend(EXTRA_MANIFESTS.iter().map(|s| s.to_string()));
    for m in &manifests {
        let mut cmd = Command::new(cargo());
        cmd.current_dir(root).args([
            "metadata",
            "--format-version",
            "1",
            "--offline",
            "--locked",
            "--manifest-path",
            m,
        ]);
        with(&mut cmd);
        cmd.stdout(std::process::Stdio::null());
        if !ok(&format!("離線解析相依圖：{m}"), &mut cmd) {
            return Err(format!("{m} 用這份原始碼解析不出完整的相依圖"));
        }
    }
    let mut cmd = Command::new(cargo());
    cmd.current_dir(root)
        .args([
            "check",
            "-p",
            "karastella-core",
            "--offline",
            "--locked",
            "--target-dir",
        ])
        .arg(target);
    with(&mut cmd);
    if !ok("離線編譯 karastella-core", &mut cmd) {
        return Err("用這份原始碼離線編不起來".to_string());
    }
    Ok(())
}

fn readme(version: &str, commit: &str, dirty: bool, crates: usize) -> String {
    format!(
        "# Karastella {version} 的建置原料包\n\
\n\
提交 `{commit}`{dirty}；{crates} 個 Rust 套件的原始碼。由 `cargo xtask materials` 產生。\n\
\n\
## 內容\n\
\n\
- `vendor/`：全部 Rust 套件的原始碼（主 workspace、`examples/plugin-rust`、`fuzz` 三份 Cargo.lock 用到的）。\n\
- `cargo-config.toml`：改用 `vendor/` 的設定。\n\
- `lock/`：Cargo.lock 與 `rust-toolchain.toml` 的副本。\n\
- `materials.json`：Rust 工具鏈、可攜 Python 與套件、`.toolchain/downloads/` 原始檔、Android 建置工具的版本與雜湊。\n\
- `downloads/`（產生時加了 `--with-downloads` 才有）：工具鏈與字型等原始檔，雜湊與 `materials.json` 相符。\n\
\n\
## 離線重建\n\
\n\
1. 取出同一個提交的原始碼（Alpha 包或 git）。\n\
2. 照 `materials.json` 的 `rust.rustc` 裝同一版 Rust（`rust-toolchain.toml` 會指定），Windows 另需\
`downloads/` 裡的 MinGW-w64。\n\
3. 在 cargo 指令加 `--offline --locked --config 'source.crates-io.replace-with=\"kotonoha-materials\"' \
--config 'source.kotonoha-materials.directory=\"<這一包>/vendor\"'`\
（或把 `cargo-config.toml` 的內容放進專案的 `.cargo/config.toml`、`directory` 改成完整路徑）。\n\
4. Python 的部分照 `materials.json` 的 `python.packages` 裝同一版（wheel 標籤與 RECORD 雜湊可核對裝的是不是同一份）。\n\
5. Android 照 `materials.json` 的 `android` 裝同一版 NDK、build-tools、平台與 JDK。\n",
        dirty = if dirty {
            "（產生時工作樹有未提交的變更）"
        } else {
            ""
        },
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn vendor_config_points_inside_the_pack() {
        let printed = "[source.crates-io]\nreplace-with = \"vendored-sources\"\n\n[source.vendored-sources]\ndirectory = \"D:\\x\\target\\vendor\"\n";
        let out = relative_config(printed);
        assert!(out.contains("directory = \"vendor\"\n"));
        assert!(!out.contains("D:"), "絕對路徑不留在原料包裡");
        assert!(out.contains("replace-with = \"vendored-sources\""));
    }

    #[test]
    fn vm_images_are_not_copied() {
        assert!(skip_download("26300.x64FRE_zh-tw.ISO"));
        assert!(!skip_download("rustup-init.exe"));
        assert!(!skip_download("fonts/shanggu-1.028/a.zip"));
    }

    #[test]
    fn workspace_version_is_read_from_the_root_manifest() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let v = workspace_version(root).unwrap();
        assert_eq!(v, env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn android_versions_come_from_the_build_script() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let a = android(root).unwrap();
        for key in [
            "ndk",
            "build_tools",
            "platform",
            "jdk",
            "min_sdk",
            "target_sdk",
        ] {
            assert!(a[key].is_string(), "{key} 讀不到：{a}");
        }
    }
}
