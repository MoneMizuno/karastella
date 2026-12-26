//! `cargo xtask adapters`：建置播放器外掛。
//!
//! - foobar2000：Visual Studio Build Tools 2022（MSVC v143；僅讀取它的資料夾）與 `.toolchain/sdk/foobar2000/`，
//!   x64 與 x86 各編一份，打包成 `target/adapters/foo_karastella.fb2k-component`
//!   （foobar2000 2.x 的慣例：zip，根目錄放 x86 的 dll、`x64/` 放 x64 的 dll）＋實際連結到的第三方授權聲明。
//! - 暫存檔與建置結果都在 `target/`；建置時關掉 Visual Studio 命令列的遙測與 MSBuild 的常駐節點。
//!
//! `cargo xtask adapters install`：另外把元件放進工作區的 foobar2000 可攜版（`.toolchain/players/`）給端對端測試用；
//! SP8 的量測用外掛先移到 `components-parked/`（同一個播放器不要有兩個外掛連線）。
//! `cargo xtask adapters e2e`：建置、放進可攜版，再跑真的 foobar2000 端對端（`karastella-shell/tests/fb2k_e2e.rs`；
//! 會開 foobar2000 的視窗、播很小聲的測試音）。
//! - Winamp：x86 一份，`target/adapters/winamp/gen_karastella.dll`＋`NOTICE.txt`（SDK 只在建置時引用，
//!   Z-11；`wa_ipc.h` 的 zlib 式條款照它附聲明）。
//! - VLC（只支援 3.0.x）：x64 一份，工作區的 MinGW 建 `target/adapters/vlc/libkarastella_plugin.dll`
//!   ＋`NOTICE.txt`（MIT／Apache-2.0；建置時用到 VLC 3.0.24 的標頭（LGPL-2.1-or-later），附出處）。
//!   `libvlccore.dll` 的匯入程式庫照 SP8 從可攜版的匯出表產生（gendef＋dlltool）。
//!   Linux：系統的 cc 與 pkg-config（套件 `libvlccore-dev`）建 `target/adapters/vlc/libkarastella_plugin.so`
//!   ；Linux 上只有這一個外掛。
//! - `cargo xtask adapters client`：只編共用用戶端的測試用程式庫（`cargo xtask check` 也會編）。
//! - AIMP：x64 一份，`target/adapters/aimp/aimp_karastella.dll`＋`NOTICE.txt`（SDK 標頭沒寫條款；
//!   官方使用者授權協議允許外掛以自己的授權散佈，因此隨發行物散佈）。
//! - 最後可以只寫幾個播放器（`fb2k`、`winamp`、`vlc`、`aimp`）：`cargo xtask adapters [install|e2e] [fb2k|winamp|vlc|aimp]`；不寫＝全部。
//!   `install` 時那個播放器的可攜版正在執行就不放（檔案被占用，也免得打斷你正在用的那一個）。

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::atomic::{AtomicBool, Ordering};

/// 這一次建的是不是官方建置（docs/design/branding.md §2）：外掛裡給人看的名稱照它（`karastella_bridge.h` 的
/// `KARASTELLA_OFFICIAL_BRAND`）。發行流程（release.rs）傳 true；單獨跑 `cargo xtask adapters` 照環境變數。
static OFFICIAL: AtomicBool = AtomicBool::new(false);

fn official() -> bool {
    OFFICIAL.load(Ordering::Relaxed)
}

/// 外掛與說明檔裡的產品名稱（核心 brand 的同一張表：官方 Karastella、非官方 Lyric Studio）。
fn brand() -> &'static str {
    if official() {
        "Karastella"
    } else {
        "Lyric Studio"
    }
}

/// 官方建置時給編譯器的巨集（MSVC 的 /D 或 gcc 的 -D）。
fn brand_define(msvc: bool) -> Vec<String> {
    if official() {
        vec![
            if msvc {
                "/DKARASTELLA_OFFICIAL_BRAND"
            } else {
                "-DKARASTELLA_OFFICIAL_BRAND"
            }
            .to_owned(),
        ]
    } else {
        Vec::new()
    }
}

/// Visual Studio 安裝程式附的 vswhere（照系統的 `ProgramFiles(x86)` 找；沒有這個環境變數時用預設的位置）。
fn vswhere() -> PathBuf {
    std::env::var_os("ProgramFiles(x86)")
        .map_or_else(|| PathBuf::from(r"C:\Program Files (x86)"), PathBuf::from)
        .join(r"Microsoft Visual Studio\Installer\vswhere.exe")
}

/// 架構：（vcvarsall 的參數、MSBuild 的 Platform、SDK 的 shared 匯入庫）
const ARCHES: [(&str, &str, &str); 2] = [
    ("x64", "x64", "shared-x64.lib"),
    ("x86", "Win32", "shared-Win32.lib"),
];

/// 連結進外掛的 SDK 專案（SP8 的建置：SDK 本體、元件的進入點、pfc；沒有 libPPUI）
const SDK_PROJECTS: [&str; 3] = [
    "pfc/pfc.vcxproj",
    "foobar2000/SDK/foobar2000_SDK.vcxproj",
    "foobar2000/foobar2000_component_client/foobar2000_component_client.vcxproj",
];

pub fn run(root: &Path, args: &[String]) -> ExitCode {
    run_with(
        root,
        args,
        std::env::var("KARASTELLA_OFFICIAL_BRAND").as_deref() == Ok("1"),
    )
}

/// 同 [`run`]，指定是不是官方建置（發行流程用）。
pub fn run_with(root: &Path, args: &[String], official: bool) -> ExitCode {
    OFFICIAL.store(official, Ordering::Relaxed);
    if cfg!(target_os = "linux") {
        // 這裡只有 VLC 的外掛：指定別的播放器、安裝、打錯字都要說，不可以照樣建好回成功
        if let Some(other) = args.iter().find(|a| a.as_str() != "vlc") {
            eprintln!(
                "✗ Linux 上只建得了 VLC 的外掛，沒有「{other}」（cargo xtask adapters [vlc]）"
            );
            return ExitCode::FAILURE;
        }
        return match build_vlc_linux(root) {
            Ok(so) => {
                println!("✓ {}", rel(root, &so));
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("✗ VLC 外掛：{e}");
                ExitCode::FAILURE
            }
        };
    }
    let sub = args
        .first()
        .map(String::as_str)
        .filter(|s| matches!(*s, "install" | "e2e"));
    let install = sub.is_some();
    let only: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|s| matches!(*s, "fb2k" | "winamp" | "vlc" | "aimp"))
        .collect();
    let want = |p: &str| only.is_empty() || only.contains(&p);
    if install {
        remove_legacy_portable(root);
    }
    if want("winamp") {
        match build_winamp(root) {
            Ok(dll) => println!("✓ {}", rel(root, &dll)),
            Err(e) => {
                eprintln!("✗ Winamp 外掛：{e}");
                return ExitCode::FAILURE;
            }
        }
        if install && let Err(e) = install_winamp(root) {
            eprintln!("✗ 放進 Winamp 可攜版失敗：{e}");
            return ExitCode::FAILURE;
        }
        if sub == Some("e2e") {
            println!("── Winamp 端對端（測的是正式建置的外掛）");
            let ok = Command::new("cargo")
                .args([
                    "test",
                    "-p",
                    "karastella-shell",
                    "--test",
                    "winamp_e2e",
                    "--locked",
                    "--",
                    "--ignored",
                    "--test-threads=1",
                    "--nocapture",
                ])
                .current_dir(root)
                .status()
                .is_ok_and(|s| s.success());
            if !ok {
                eprintln!("✗ Winamp 端對端失敗");
                return ExitCode::FAILURE;
            }
            println!("✓ Winamp 端對端");
        }
    }
    if want("vlc") {
        match build_vlc(root) {
            Ok(dll) => println!("✓ {}", rel(root, &dll)),
            Err(e) => {
                eprintln!("✗ VLC 外掛：{e}");
                return ExitCode::FAILURE;
            }
        }
        if install && let Err(e) = install_vlc(root) {
            eprintln!("✗ 放進 VLC 可攜版失敗：{e}");
            return ExitCode::FAILURE;
        }
        if sub == Some("e2e") {
            println!("── VLC 端對端（測的是正式建置的外掛）");
            let ok = Command::new("cargo")
                .args([
                    "test",
                    "-p",
                    "karastella-shell",
                    "--test",
                    "vlc_e2e",
                    "--locked",
                    "--",
                    "--ignored",
                    "--test-threads=1",
                    "--nocapture",
                ])
                .current_dir(root)
                .status()
                .is_ok_and(|s| s.success());
            if !ok {
                eprintln!("✗ VLC 端對端失敗");
                return ExitCode::FAILURE;
            }
            println!("✓ VLC 端對端");
        }
    }
    if want("aimp") {
        match build_aimp(root) {
            Ok(dll) => println!("✓ {}", rel(root, &dll)),
            Err(e) => {
                eprintln!("✗ AIMP 外掛：{e}");
                return ExitCode::FAILURE;
            }
        }
        if install && let Err(e) = install_aimp(root) {
            eprintln!("✗ 放進 AIMP 可攜版失敗：{e}");
            return ExitCode::FAILURE;
        }
        if sub == Some("e2e") {
            println!("── AIMP 端對端（測的是正式建置的外掛；位置準不準另外量）");
            let ok = Command::new("cargo")
                .args([
                    "test",
                    "-p",
                    "karastella-shell",
                    "--test",
                    "aimp_e2e",
                    "--locked",
                    "--",
                    "--ignored",
                    "--test-threads=1",
                    "--nocapture",
                ])
                .current_dir(root)
                .status()
                .is_ok_and(|s| s.success());
            if !ok {
                eprintln!("✗ AIMP 端對端失敗");
                return ExitCode::FAILURE;
            }
            println!("✓ AIMP 端對端");
        }
    }
    if !want("fb2k") {
        return ExitCode::SUCCESS;
    }
    match build(root) {
        Ok(component) => {
            println!("✓ {}", rel(root, &component));
            if install && let Err(e) = install_portable(root) {
                eprintln!("✗ 放進可攜版失敗：{e}");
                return ExitCode::FAILURE;
            }
            if sub == Some("e2e") {
                // 真的 foobar2000（x64、x86）端對端：一次一個（正式的管道名稱只有一個）
                println!("── foobar2000 端對端");
                let ok = Command::new("cargo")
                    .args([
                        "test",
                        "-p",
                        "karastella-shell",
                        "--test",
                        "fb2k_e2e",
                        "--locked",
                        "--",
                        "--ignored",
                        "--test-threads=1",
                        "--nocapture",
                    ])
                    .current_dir(root)
                    .status()
                    .is_ok_and(|s| s.success());
                if !ok {
                    eprintln!("✗ foobar2000 端對端失敗");
                    return ExitCode::FAILURE;
                }
                println!("✓ foobar2000 端對端（x64、x86）");
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("✗ {e}");
            ExitCode::FAILURE
        }
    }
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).display().to_string()
}

fn base_env(root: &Path) -> BTreeMap<String, String> {
    let tmp = root.join("target/tmp");
    let _ = std::fs::create_dir_all(&tmp);
    let mut env: BTreeMap<String, String> = std::env::vars().collect();
    for (k, v) in [
        ("TMP", tmp.display().to_string()),
        ("TEMP", tmp.display().to_string()),
        ("VSCMD_SKIP_SENDTELEMETRY", "1".into()),
        ("DOTNET_CLI_TELEMETRY_OPTOUT", "1".into()),
        ("MSBUILDDISABLENODEREUSE", "1".into()),
    ] {
        env.insert(k.into(), v);
    }
    env
}

/// vcvarsall 之後的環境變數。
fn msvc_env(root: &Path, arch: &str) -> Result<BTreeMap<String, String>, String> {
    // 外掛的專案指定 v143 工具集：先找 2022（17.x）；沒有時才用更新的版本（要另外裝 v143）
    let find = |version: &[&str]| -> Result<String, String> {
        let out = Command::new(vswhere())
            .args([
                "-latest",
                "-products",
                "*",
                "-requires",
                "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
                "-property",
                "installationPath",
            ])
            .args(version)
            .output()
            .map_err(|e| format!("找不到 vswhere（Visual Studio Installer）：{e}"))?;
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    let mut install = find(&["-version", "[17.0,18.0)"])?;
    if install.is_empty() {
        install = find(&["-version", "[17.0,)"])?;
    }
    if install.is_empty() {
        return Err(
            "找不到 Visual Studio 2022 的 C++ 建置工具（MSVC v143）：見 docs/process/release.md §0"
                .into(),
        );
    }
    let vcvars = Path::new(&install).join(r"VC\Auxiliary\Build\vcvarsall.bat");
    // 剛取出的工作區還沒有 target/tmp
    let tmp = root.join("target/tmp");
    let bat = tmp.join(format!("vcvars-{arch}.bat"));
    let text = format!("@call \"{}\" {arch} >nul\r\n@set\r\n", vcvars.display());
    std::fs::create_dir_all(&tmp)
        .and_then(|()| std::fs::write(&bat, text))
        .map_err(|e| format!("寫不了 {}：{e}", rel(root, &bat)))?;
    let out = Command::new("cmd")
        .args(["/d", "/c"])
        .arg(&bat)
        .env_clear()
        .envs(base_env(root))
        .output()
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut env = BTreeMap::new();
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=')
            && !k.is_empty()
        {
            env.insert(k.to_owned(), v.to_owned());
        }
    }
    if !env.contains_key("VCToolsInstallDir") {
        return Err(format!("vcvarsall {arch} 失敗"));
    }
    for (k, v) in [
        ("VSCMD_SKIP_SENDTELEMETRY", "1"),
        ("MSBUILDDISABLENODEREUSE", "1"),
    ] {
        env.insert(k.into(), v.into());
    }
    let tmp = tmp.display().to_string();
    env.insert("TMP".into(), tmp.clone());
    env.insert("TEMP".into(), tmp);
    Ok(env)
}

/// 跑一個 MSVC 的工具（找執行檔用 env 的 PATH）。
fn tool(env: &BTreeMap<String, String>, exe: &str, args: &[String]) -> Result<(), String> {
    let path = env
        .get("PATH")
        .or_else(|| env.get("Path"))
        .cloned()
        .unwrap_or_default();
    let found = std::env::split_paths(&path)
        .map(|d| d.join(format!("{exe}.exe")))
        .find(|p| p.is_file())
        .ok_or_else(|| format!("PATH 裡沒有 {exe}"))?;
    let shown: String = args.join(" ").chars().take(200).collect();
    println!("  $ {exe} {shown}");
    let out = Command::new(found)
        .args(args)
        .env_clear()
        .envs(env)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        // MSVC 的訊息用系統的字碼頁；只顯示看得懂的部分
        let so = String::from_utf8_lossy(&out.stdout);
        let se = String::from_utf8_lossy(&out.stderr);
        let tail = |s: &str| {
            s.chars()
                .rev()
                .take(4000)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<String>()
        };
        return Err(format!(
            "{exe} 失敗（{}）\n{}\n{}",
            out.status,
            tail(&so),
            tail(&se)
        ));
    }
    // 警告也要看（cl 的 /W4 /WX 已經把警告當錯誤）
    Ok(())
}

fn build(root: &Path) -> Result<PathBuf, String> {
    if !cfg!(windows) {
        return Err("foobar2000 外掛只在 Windows 建置".into());
    }
    let sdk = root.join(".toolchain/sdk/foobar2000");
    if !sdk.join("foobar2000/SDK/foobar2000.h").is_file() {
        return Err(format!("找不到 foobar2000 SDK：{}", rel(root, &sdk)));
    }
    let out = root.join("target/adapters/foobar2000");
    let mut dlls = Vec::new();
    for (arch, platform, shared) in ARCHES {
        println!("── foobar2000（{arch}）");
        let env = msvc_env(root, arch)?;
        let ad = out.join(arch);
        let mut libs = Vec::new();
        for proj in SDK_PROJECTS {
            let name = Path::new(proj)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let od = ad.join("sdk").join(&name);
            tool(
                &env,
                "msbuild",
                &[
                    sdk.join(proj).display().to_string(),
                    "/nologo".into(),
                    "/v:minimal".into(),
                    "/m".into(),
                    "/nr:false".into(),
                    "/p:Configuration=Release".into(),
                    format!("/p:Platform={platform}"),
                    format!("/p:OutDir={}\\", od.display()),
                    format!("/p:IntDir={}\\obj\\", od.display()),
                ],
            )?;
            let mut found: Vec<PathBuf> = std::fs::read_dir(&od)
                .map_err(|e| e.to_string())?
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "lib"))
                .collect();
            if found.is_empty() {
                return Err(format!("{name} 沒有產生 .lib"));
            }
            libs.append(&mut found);
        }
        let obj = ad.join("obj");
        std::fs::create_dir_all(&obj).map_err(|e| e.to_string())?;
        let dll = ad.join("foo_karastella.dll");
        let mut args: Vec<String> = [
            "/nologo",
            "/utf-8",
            "/LD",
            "/O2",
            // 不寫編譯與連結的時刻（連結的那一半在 /link 後面）
            "/Brepro",
            "/MD",
            "/EHsc",
            "/W3",
            "/WX",
            "/DNDEBUG",
            "/DUNICODE",
            "/D_UNICODE",
            "/D_CRT_SECURE_NO_WARNINGS",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        args.extend(brand_define(true));
        args.extend([
            format!("/I{}", sdk.join("foobar2000").display()),
            format!("/I{}", sdk.display()),
            format!("/Fo{}\\", obj.display()),
            format!("/Fe{}", dll.display()),
            // C++ 的外掛本體用 C++20；共用用戶端是 C（/TC 只套在它身上）
            "/std:c++20".into(),
            root.join("adapters/foobar2000/foo_karastella.cpp")
                .display()
                .to_string(),
            "/Tc".into(),
            root.join("adapters/bridge/karastella_bridge.c")
                .display()
                .to_string(),
            "/link".into(),
            "/NOLOGO".into(),
            "/Brepro".into(),
        ]);
        args.extend(libs.iter().map(|p| p.display().to_string()));
        args.push(
            sdk.join("foobar2000/shared")
                .join(shared)
                .display()
                .to_string(),
        );
        args.extend(["advapi32.lib", "user32.lib", "shell32.lib", "ole32.lib"].map(String::from));
        tool(&env, "cl", &args)?;
        dlls.push((arch, dll));
    }
    package(root, &sdk, &dlls)
}

/// `.fb2k-component`：根目錄 x86、`x64/` 放 x64；附第三方授權聲明（實際連結到的 SDK 與 pfc）。
fn package(root: &Path, sdk: &Path, dlls: &[(&str, PathBuf)]) -> Result<PathBuf, String> {
    let notices = notices(sdk)?;
    let path = root.join("target/adapters/foo_karastella.fb2k-component");
    let file = std::fs::File::create(&path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (arch, dll) in dlls {
        let name = if *arch == "x86" {
            "foo_karastella.dll".to_owned()
        } else {
            format!("{arch}/foo_karastella.dll")
        };
        let bytes = std::fs::read(dll).map_err(|e| e.to_string())?;
        zip.start_file(name, opts).map_err(|e| e.to_string())?;
        zip.write_all(&bytes).map_err(|e| e.to_string())?;
    }
    zip.start_file("THIRD-PARTY-NOTICES.txt", opts)
        .map_err(|e| e.to_string())?;
    zip.write_all(notices.as_bytes())
        .map_err(|e| e.to_string())?;
    zip.finish().map_err(|e| e.to_string())?;
    Ok(path)
}

fn notices(sdk: &Path) -> Result<String, String> {
    let read = |p: &str| {
        std::fs::read_to_string(sdk.join(p))
            .map(|s| s.replace("\r\n", "\n").trim_end().to_owned())
            .map_err(|e| format!("讀不到 {p}：{e}"))
    };
    let mut s = String::new();
    s.push_str(&format!(
        "foo_karastella ({} component for foobar2000)\n\
         Licensed under MIT OR Apache-2.0, at your option.\n\n\
         This component statically links the following third-party code.\n\n",
        brand()
    ));
    s.push_str("==== foobar2000 SDK ====\n\n");
    s.push_str(&read("sdk-license.txt")?);
    s.push_str("\n\n==== pfc ====\n\n");
    s.push_str(&read("pfc/pfc-license.txt")?);
    s.push('\n');
    Ok(s.replace('\n', "\r\n"))
}

/// 改名前放進工作區可攜版的外掛：不清掉的話播放器會同時載入新舊兩份
/// （舊的連不上改名後的桌面歌詞）。只動 `.toolchain/players/` 裡我們自己放的檔（docs/design/branding.md §3）。
fn remove_legacy_portable(root: &Path) {
    let players = root.join(".toolchain/players");
    for rel_path in [
        "foobar2000/components/foo_kotonoha.dll",
        "foobar2000-x86/components/foo_kotonoha.dll",
        "winamp/Plugins/gen_kotonoha.dll",
        "vlc/plugins/control/libkotonoha_plugin.dll",
        "aimp/AIMP/Plugins/aimp_kotonoha/aimp_kotonoha.dll",
    ] {
        let p = players.join(rel_path);
        if p.is_file() && std::fs::remove_file(&p).is_ok() {
            println!("  （移除改名前的外掛）{}", rel(root, &p));
            // AIMP 的外掛自己一個資料夾：空了就一起刪
            if let Some(parent) = p.parent()
                && parent.ends_with("aimp_kotonoha")
            {
                let _ = std::fs::remove_dir(parent);
            }
        }
    }
}

/// 放進工作區的可攜版（x64 與 x86）：解開元件檔的對應 dll 到 `components/`。
fn install_portable(root: &Path) -> Result<(), String> {
    let players = root.join(".toolchain/players");
    for (dir, arch) in [("foobar2000", "x64"), ("foobar2000-x86", "x86")] {
        let comp = players.join(dir).join("components");
        if !comp.is_dir() {
            return Err(format!("找不到 {}", rel(root, &comp)));
        }
        let sp8 = comp.join("foo_karastella_sp8.dll");
        if sp8.is_file() {
            let parked = players.join(dir).join("components-parked");
            std::fs::create_dir_all(&parked).map_err(|e| e.to_string())?;
            std::fs::rename(&sp8, parked.join("foo_karastella_sp8.dll"))
                .map_err(|e| e.to_string())?;
            println!("  （移開）{}", rel(root, &sp8));
        }
        let src = root
            .join("target/adapters/foobar2000")
            .join(arch)
            .join("foo_karastella.dll");
        let dst = comp.join("foo_karastella.dll");
        std::fs::copy(&src, &dst).map_err(|e| e.to_string())?;
        println!("  → {}", rel(root, &dst));
    }
    Ok(())
}

/// Winamp 的外掛（x86）：`gen_karastella.dll`＋`NOTICE.txt`。
fn build_winamp(root: &Path) -> Result<PathBuf, String> {
    if !cfg!(windows) {
        return Err("Winamp 外掛只在 Windows 建置".into());
    }
    let sdk = root.join(".toolchain/sdk/winamp");
    if !sdk.join("Winamp/wa_ipc.h").is_file() {
        return Err(format!("找不到 Winamp SDK：{}", rel(root, &sdk)));
    }
    println!("── Winamp（x86）");
    let env = msvc_env(root, "x86")?;
    let out = root.join("target/adapters/winamp");
    let obj = out.join("obj");
    std::fs::create_dir_all(&obj).map_err(|e| e.to_string())?;
    let dll = out.join("gen_karastella.dll");
    let mut args: Vec<String> = [
        "/nologo",
        "/utf-8",
        "/LD",
        "/O2",
        "/Brepro",
        "/MT",
        "/W3",
        "/WX",
        "/DNDEBUG",
        "/DUNICODE",
        "/D_UNICODE",
        "/D_CRT_SECURE_NO_WARNINGS",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    args.extend(brand_define(true));
    args.extend([
        format!("/I{}", sdk.display()),
        format!("/Fo{}\\", obj.display()),
        format!("/Fe{}", dll.display()),
        root.join("adapters/winamp/gen_karastella.c")
            .display()
            .to_string(),
        root.join("adapters/bridge/karastella_bridge.c")
            .display()
            .to_string(),
        "/link".into(),
        "/NOLOGO".into(),
        "/Brepro".into(),
        "advapi32.lib".into(),
        "user32.lib".into(),
    ]);
    tool(&env, "cl", &args)?;
    let license = std::fs::read_to_string(sdk.join("Winamp/wa_ipc.h"))
        .map_err(|e| e.to_string())?
        .lines()
        .take_while(|l| !l.starts_with("#ifndef") && !l.starts_with("#define"))
        .collect::<Vec<_>>()
        .join("\n");
    let notice = format!(
        "gen_karastella ({} plug-in for Winamp)\n\
         Licensed under MIT OR Apache-2.0, at your option.\n\n\
         Built against the Winamp SDK headers (not redistributed). The notice of wa_ipc.h:\n\n{}\n",
        brand(),
        license.trim()
    );
    std::fs::write(out.join("NOTICE.txt"), notice.replace('\n', "\r\n"))
        .map_err(|e| e.to_string())?;
    Ok(dll)
}

/// 放進工作區的 Winamp 可攜版：SP8 的外掛先移到 `Plugins-parked/`；Winamp 正在執行就不放。
fn install_winamp(root: &Path) -> Result<(), String> {
    let app = root.join(".toolchain/players/winamp");
    let plugins = app.join("Plugins");
    if !plugins.is_dir() {
        return Err(format!("找不到 {}", rel(root, &plugins)));
    }
    if running(&app.join("winamp.exe")) {
        return Err("工作區的 Winamp 可攜版正在執行；關掉它再放".into());
    }
    let sp8 = plugins.join("gen_karastella_sp8.dll");
    if sp8.is_file() {
        let parked = app.join("Plugins-parked");
        std::fs::create_dir_all(&parked).map_err(|e| e.to_string())?;
        std::fs::rename(&sp8, parked.join("gen_karastella_sp8.dll")).map_err(|e| e.to_string())?;
        println!("  （移開）{}", rel(root, &sp8));
    }
    let dst = plugins.join("gen_karastella.dll");
    std::fs::copy(root.join("target/adapters/winamp/gen_karastella.dll"), &dst)
        .map_err(|e| e.to_string())?;
    println!("  → {}", rel(root, &dst));
    Ok(())
}

/// 這個執行檔（完整路徑）有沒有正在執行的行程。
fn running(exe: &Path) -> bool {
    let want = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    let out = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            "Get-Process | Where-Object { $_.Path } | ForEach-Object { $_.Path }",
        ])
        .output();
    let Ok(out) = out else { return false };
    String::from_utf8_lossy(&out.stdout).lines().any(|l| {
        let p = std::fs::canonicalize(l.trim()).unwrap_or_else(|_| PathBuf::from(l.trim()));
        p == want
    })
}

/// Linux 的 VLC 外掛：`libkarastella_plugin.so`＋`NOTICE.txt`。編譯器是系統的 cc，標頭與連結的
/// 參數由 pkg-config 給（`vlc-plugin`；Debian、Ubuntu 的套件是 `libvlccore-dev`）。只支援 VLC 3.0.x。
/// 沒裝那個套件時，環境變數 `KARASTELLA_VLC_INCLUDE` 可以指定 VLC 3.0.x 原始碼的 `include/`，連結系統上的 `libvlccore.so.9`。
fn build_vlc_linux(root: &Path) -> Result<PathBuf, String> {
    let ask = |what: &str| -> Result<Vec<String>, String> {
        let out = Command::new("pkg-config")
            .args([what, "vlc-plugin"])
            .output()
            .map_err(|e| format!("執行不了 pkg-config：{e}"))?;
        if !out.status.success() {
            return Err("找不到 VLC 的標頭（vlc-plugin）；Debian、Ubuntu 裝 libvlccore-dev".into());
        }
        Ok(String::from_utf8_lossy(&out.stdout)
            .split_whitespace()
            .map(str::to_owned)
            .collect())
    };
    let (version, cflags, libs) = if let Some(inc) = std::env::var_os("KARASTELLA_VLC_INCLUDE") {
        let inc = PathBuf::from(inc);
        if !inc.join("vlc_plugin.h").is_file() {
            return Err(format!("{} 裡沒有 vlc_plugin.h", inc.display()));
        }
        (
            "3.0.x".to_owned(),
            vec![
                format!("-I{}", inc.display()),
                "-D__PLUGIN__".into(),
                "-D_FILE_OFFSET_BITS=64".into(),
                "-D_REENTRANT".into(),
                "-D_THREAD_SAFE".into(),
            ],
            vec!["-l:libvlccore.so.9".into()],
        )
    } else {
        let version = ask("--modversion")?.join("");
        if !version.starts_with("3.0.") {
            return Err(format!("只支援 VLC 3.0.x（這台是 {version}）"));
        }
        (version, ask("--cflags")?, ask("--libs")?)
    };
    println!("── VLC {version}（{}）", std::env::consts::ARCH);
    let out = root.join("target/adapters/vlc");
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let so = out.join("libkarastella_plugin.so");
    let mut args: Vec<String> = [
        "-O2",
        "-std=gnu11",
        "-Wall",
        "-Werror",
        "-shared",
        "-fPIC",
        "-fvisibility=hidden",
        "-pthread",
        "-s",
    ]
    .map(String::from)
    .into();
    args.push(format!("-ffile-prefix-map={}=.", root.display()));
    args.push("-o".into());
    args.push(so.display().to_string());
    args.extend(cflags);
    args.extend(brand_define(false));
    args.push("adapters/vlc/karastella_vlc.c".into());
    args.push("adapters/bridge/karastella_bridge.c".into());
    args.extend(libs);
    args.push("-ldl".into());
    args.push("-lm".into());
    let ok = Command::new("cc")
        .args(&args)
        .current_dir(root)
        .status()
        .map_err(|e| format!("執行不了 cc：{e}"))?
        .success();
    if !ok {
        return Err("編不過（訊息在上面）".into());
    }
    let notice = format!(
        "libkarastella_plugin ({} interface module for VLC 3.0.x)\n\
         Licensed under MIT OR Apache-2.0, at your option.\n\n\
         Built against the public headers of VLC {version}, which are licensed under the\n\
         GNU Lesser General Public License, version 2.1 or later. The VLC libraries\n\
         themselves are not redistributed with this module.\n",
        brand()
    );
    std::fs::write(out.join("NOTICE.txt"), notice).map_err(|e| e.to_string())?;
    Ok(so)
}

/// VLC 的外掛（x64）：`libkarastella_plugin.dll`＋`NOTICE.txt`。
fn build_vlc(root: &Path) -> Result<PathBuf, String> {
    if !cfg!(windows) {
        return Err("這個步驟只在 Windows 執行（Linux 用 build_vlc_linux）".into());
    }
    let inc = root.join(".toolchain/sdk/vlc/vlc-3.0.24/include");
    if !inc.join("vlc_common.h").is_file() {
        return Err(format!("找不到 VLC 3.0.24 的標頭：{}", rel(root, &inc)));
    }
    let core = root.join(".toolchain/players/vlc/libvlccore.dll");
    if !core.is_file() {
        return Err(format!("找不到 {}", rel(root, &core)));
    }
    println!("── VLC（x64）");
    let out = root.join("target/adapters/vlc");
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let env = base_env(root);
    tool(&env, "gendef", &[core.display().to_string()]).map_err(|e| format!("gendef：{e}"))?;
    // gendef 把 .def 寫在目前的資料夾：移到 target/ 裡
    let def_here = root.join("libvlccore.def");
    let def = out.join("libvlccore.def");
    if def_here.is_file() {
        std::fs::rename(&def_here, &def).map_err(|e| e.to_string())?;
    }
    let implib = out.join("libvlccore.dll.a");
    tool(
        &env,
        "dlltool",
        &[
            "-d".into(),
            def.display().to_string(),
            "-D".into(),
            "libvlccore.dll".into(),
            "-l".into(),
            implib.display().to_string(),
        ],
    )?;
    let dll = out.join("libkarastella_plugin.dll");
    let mut gcc_args: Vec<String> = vec![
        "-O2".into(),
        "-std=gnu11".into(),
        "-Wall".into(),
        "-Werror".into(),
        "-shared".into(),
        // 發行物不帶這台電腦的路徑：__FILE__ 的路徑換成相對的、去掉符號表
        // （匯入程式庫的符號名稱帶著它的完整路徑）
        format!("-ffile-prefix-map={}=.", root.display()),
        "-s".into(),
        // 不寫連結的時刻
        "-Wl,--no-insert-timestamp".into(),
        "-o".into(),
        dll.display().to_string(),
        "-D__PLUGIN__".into(),
        "-D_FILE_OFFSET_BITS=64".into(),
        "-D_REENTRANT".into(),
        "-D_THREAD_SAFE".into(),
        "-D_WIN32_WINNT=0x0601".into(),
        "-DWINVER=0x0601".into(),
        format!("-I{}", inc.display()),
        "-include".into(),
        root.join("adapters/vlc/vlc_config.h").display().to_string(),
        root.join("adapters/vlc/karastella_vlc.c")
            .display()
            .to_string(),
        root.join("adapters/bridge/karastella_bridge.c")
            .display()
            .to_string(),
        implib.display().to_string(),
        "-ladvapi32".into(),
        "-lws2_32".into(),
        "-static-libgcc".into(),
    ];
    // 官方建置：外掛裡給人看的名稱用正式名稱（karastella_bridge.h）
    gcc_args.extend(brand_define(false));
    tool(&env, "gcc", &gcc_args)?;
    let notice = format!(
        "libkarastella_plugin ({} interface module for VLC 3.0.x)\n\
                  Licensed under MIT OR Apache-2.0, at your option.\n\n\
                  Built against the VLC 3.0.24 public headers (include/ of the VLC source,\n\
                  https://download.videolan.org/pub/videolan/vlc/3.0.24/), which are licensed under\n\
                  the GNU Lesser General Public License, version 2.1 or later. The VLC libraries\n\
                  themselves are not redistributed with this module.\n",
        brand()
    );
    std::fs::write(out.join("NOTICE.txt"), notice.replace('\n', "\r\n"))
        .map_err(|e| e.to_string())?;
    Ok(dll)
}

/// 放進工作區的 VLC 可攜版：`plugins/control/`；`portable\` 讓設定、快取寫在可攜版裡（SP8）；VLC 正在執行就不放。
fn install_vlc(root: &Path) -> Result<(), String> {
    let app = root.join(".toolchain/players/vlc");
    let control = app.join("plugins/control");
    if !control.is_dir() {
        return Err(format!("找不到 {}", rel(root, &control)));
    }
    if running(&app.join("vlc.exe")) {
        return Err("工作區的 VLC 可攜版正在執行；關掉它再放".into());
    }
    std::fs::create_dir_all(app.join("portable")).map_err(|e| e.to_string())?;
    // SP8 的模組同名同檔名：直接換掉（先留一份在 plugins-parked/）
    let dst = control.join("libkarastella_plugin.dll");
    if dst.is_file() {
        let parked = app.join("plugins-parked");
        std::fs::create_dir_all(&parked).map_err(|e| e.to_string())?;
        let keep = parked.join("libkarastella_plugin.sp8.dll");
        if !keep.is_file() {
            std::fs::copy(&dst, &keep).map_err(|e| e.to_string())?;
            println!("  （留一份 SP8 的）{}", rel(root, &keep));
        }
    }
    std::fs::copy(
        root.join("target/adapters/vlc/libkarastella_plugin.dll"),
        &dst,
    )
    .map_err(|e| e.to_string())?;
    println!("  → {}", rel(root, &dst));
    Ok(())
}

/// AIMP 的外掛（x64）：`aimp_karastella.dll`＋`NOTICE.txt`。
fn build_aimp(root: &Path) -> Result<PathBuf, String> {
    if !cfg!(windows) {
        return Err("AIMP 外掛只在 Windows 建置".into());
    }
    let sdk = root.join(".toolchain/sdk/aimp/Sources/Cpp");
    if !sdk.join("apiPlugin.h").is_file() {
        return Err(format!("找不到 AIMP SDK：{}", rel(root, &sdk)));
    }
    println!("── AIMP（x64）");
    let env = msvc_env(root, "x64")?;
    let out = root.join("target/adapters/aimp");
    let obj = out.join("obj");
    std::fs::create_dir_all(&obj).map_err(|e| e.to_string())?;
    let dll = out.join("aimp_karastella.dll");
    let mut args: Vec<String> = [
        "/nologo",
        "/utf-8",
        "/LD",
        "/O2",
        "/Brepro",
        "/MD",
        "/EHsc",
        "/W3",
        "/WX",
        "/DNDEBUG",
        "/DUNICODE",
        "/D_UNICODE",
        "/D_CRT_SECURE_NO_WARNINGS",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    args.extend(brand_define(true));
    args.extend([
        format!("/I{}", sdk.display()),
        // AIMP SDK 標頭的檔頭有不是 UTF-8 的字（著作權符號）：只關這一個警告（SDK 本身的，不是我們的程式）
        "/wd4828".into(),
        format!("/Fo{}\\", obj.display()),
        format!("/Fe{}", dll.display()),
        "/std:c++20".into(),
        root.join("adapters/aimp/aimp_karastella.cpp")
            .display()
            .to_string(),
        "/Tc".into(),
        root.join("adapters/bridge/karastella_bridge.c")
            .display()
            .to_string(),
        "/link".into(),
        "/NOLOGO".into(),
        "/Brepro".into(),
        "advapi32.lib".into(),
        "user32.lib".into(),
    ]);
    tool(&env, "cl", &args)?;
    let notice = format!(
        "aimp_karastella ({} plug-in for AIMP)\n\
                  Licensed under MIT OR Apache-2.0, at your option.\n\n\
                  Built against the AIMP SDK headers (not redistributed). The AIMP end-user license\n\
                  agreement allows add-ons for AIMP to be developed and distributed under their own license.\n\
                  AIMP itself is not included; install it from the official site.\n",
        brand()
    );
    std::fs::write(out.join("NOTICE.txt"), notice.replace('\n', "\r\n"))
        .map_err(|e| e.to_string())?;
    Ok(dll)
}

/// 放進工作區的 AIMP 可攜版：`Plugins/aimp_karastella/`；SP8 的外掛資料夾先移到 `Plugins-parked-kotonoha/`；
/// AIMP 正在執行就不放。
fn install_aimp(root: &Path) -> Result<(), String> {
    let app = root.join(".toolchain/players/aimp/AIMP");
    let plugins = app.join("Plugins");
    if !plugins.is_dir() {
        return Err(format!("找不到 {}", rel(root, &plugins)));
    }
    if running(&app.join("AIMP.exe")) {
        return Err("工作區的 AIMP 可攜版正在執行；關掉它再放".into());
    }
    let sp8 = plugins.join("aimp_karastella_sp8");
    if sp8.is_dir() {
        let parked = app.join("Plugins-parked-kotonoha");
        std::fs::create_dir_all(&parked).map_err(|e| e.to_string())?;
        // 上次停放的那一份是我們自己建的 SP8 外掛：換成這一次的
        let old = parked.join("aimp_karastella_sp8");
        if old.is_dir() {
            std::fs::remove_dir_all(&old).map_err(|e| e.to_string())?;
        }
        std::fs::rename(&sp8, &old).map_err(|e| e.to_string())?;
        println!("  （移開）{}", rel(root, &sp8));
    }
    let dir = plugins.join("aimp_karastella");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let dst = dir.join("aimp_karastella.dll");
    std::fs::copy(root.join("target/adapters/aimp/aimp_karastella.dll"), &dst)
        .map_err(|e| e.to_string())?;
    println!("  → {}", rel(root, &dst));
    Ok(())
}
