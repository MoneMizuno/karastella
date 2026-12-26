//! 啟動程式的端對端測試（Windows）：照發行資料夾的樣子排一個程式資料夾——啟動程式、`runtime\python.exe`
//! （工作區可攜 Python 的執行檔與 DLL，`python313._pth` 指回它的標準函式庫）、`app\run_studio.py`（假的入口：
//! 把收到的東西寫進程式資料夾的 `seen.txt`）——真的跑一次，看環境變數、直譯器旗標、程式資料夾與參數。
//! 只用 `target/` 底下的暫存資料夾；工作區沒有可攜 Python 時略過。
#![cfg(windows)]
// 測試自己排程式資料夾（只在 target/ 的暫存資料夾裡；產品的寫檔照樣經沙箱閘門）
#![allow(clippy::disallowed_methods)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const PROBE: &str = r#"
import ctypes, os, sys
def held(name):
    k = ctypes.WinDLL("kernel32", use_last_error=True)
    k.OpenMutexW.restype = ctypes.c_void_p
    h = k.OpenMutexW(0x00100000, False, name)  # SYNCHRONIZE
    if h:
        k.CloseHandle(ctypes.c_void_p(h))
    return 1 if h else 0
flag = sys.argv[1]
folder = flag.split("=", 1)[1]
lines = [
    "argv=" + "|".join(sys.argv[1:]),
    "isolated=%d" % sys.flags.isolated,
    "no_bytecode=%d" % sys.flags.dont_write_bytecode,
    "utf8=%d" % sys.flags.utf8_mode,
    "steering=" + ",".join(sorted(k for k in os.environ if k.upper().startswith(("PYTHON", "QT_", "QML")))),
    "kept=" + os.environ.get("KARASTELLA_E2E_KEPT", ""),
    "mutex=%d" % held("Karastella.Studio.Running"),
    "other=%d" % held("Karastella.Lyrics.Running"),
]
with open(os.path.join(folder, "seen.txt"), "w", encoding="utf-8") as f:
    f.write("\n".join(lines))
"#;

fn toolchain_python() -> Option<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)?
        .to_path_buf();
    let py = root.join(".toolchain").join("python");
    py.join("python.exe").is_file().then_some(py)
}

#[test]
fn the_launcher_starts_the_runtime_isolated_and_cleaned() {
    let Some(py) = toolchain_python() else {
        eprintln!("略過：工作區沒有 .toolchain/python");
        return;
    };
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("launcher-e2e")
        .join("Kotonoha 測試");
    let _ = fs::remove_dir_all(&dir);
    let runtime = dir.join("runtime");
    fs::create_dir_all(&runtime).expect("runtime");
    fs::create_dir_all(dir.join("app")).expect("app");
    for name in [
        "python.exe",
        "python313.dll",
        "python3.dll",
        "vcruntime140.dll",
        "vcruntime140_1.dll",
    ] {
        let from = py.join(name);
        if from.is_file() {
            fs::copy(&from, runtime.join(name)).expect("copy runtime");
        }
    }
    let pth = format!(
        "{}\n{}\n",
        py.join("Lib").display(),
        py.join("DLLs").display()
    );
    fs::write(runtime.join("python313._pth"), pth).expect("pth");
    fs::write(dir.join("app").join("run_studio.py"), PROBE).expect("probe");
    let exe = dir.join("Karastella Studio.exe");
    fs::copy(env!("CARGO_BIN_EXE_karastella-studio"), &exe).expect("launcher");

    let status = Command::new(&exe)
        .arg(r"D:\歌\曲 名.lrc")
        .arg("--program-dir=C:\\elsewhere")
        .env("PYTHONPATH", r"C:\evil")
        .env("PYTHONSTARTUP", r"C:\evil\x.py")
        .env("QT_PLUGIN_PATH", r"C:\evil")
        .env("QML2_IMPORT_PATH", r"C:\evil")
        .env("KARASTELLA_E2E_KEPT", "yes")
        .status()
        .expect("run launcher");
    assert_eq!(status.code(), Some(0));

    let seen = fs::read_to_string(dir.join("seen.txt")).expect("the probe ran");
    let want = [
        format!(
            r"argv=--program-dir={}|D:\歌\曲 名.lrc|--program-dir=C:\elsewhere",
            dir.display()
        ),
        "isolated=1".to_string(),
        "no_bytecode=1".to_string(),
        "utf8=1".to_string(),
        "steering=".to_string(),
        "kept=yes".to_string(),
        // 啟動程式拿著自己的「執行中」mutex（安裝程式的 AppMutex），不是另一個程式的
        "mutex=1".to_string(),
        "other=0".to_string(),
    ];
    assert_eq!(seen.lines().collect::<Vec<_>>(), want);
    // -B：執行時不寫 __pycache__
    assert!(!dir.join("app").join("__pycache__").exists());
}

/// 版本資源（build.rs）：兩個執行檔都帶名稱、發行者與版本（UTF-16 字串直接在檔案裡找）。
#[test]
fn both_launchers_carry_their_version_resource() {
    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }
    // 名稱與發行時的檔名照官方旗標（build.rs；docs/design/branding.md §2）：開發與測試的建置是非官方建置
    let official = matches!(option_env!("KARASTELLA_OFFICIAL_BRAND"), Some("1"));
    let company = if official {
        "Karastella Project"
    } else {
        "Unofficial build"
    };
    for (exe, name, unofficial) in [
        (
            env!("CARGO_BIN_EXE_karastella-studio"),
            "Karastella Studio",
            "Lyric Studio",
        ),
        (
            env!("CARGO_BIN_EXE_karastella-lyrics"),
            "Karastella Lyrics",
            "Desktop Lyrics",
        ),
    ] {
        let (title, file) = if official {
            (name.to_string(), name)
        } else {
            (format!("{unofficial} (Unofficial build)"), unofficial)
        };
        let bytes = fs::read(exe).expect("read launcher");
        let serial = option_env!("KARASTELLA_RELEASE_SERIAL").unwrap_or("0");
        let version = format!("{}-alpha.{serial}", env!("CARGO_PKG_VERSION"));
        for want in [
            title.as_str(),
            company,
            version.as_str(),
            &format!("{file}.exe"),
        ] {
            let w = utf16(want);
            assert!(
                bytes.windows(w.len()).any(|x| x == w.as_slice()),
                "{exe} 沒有 {want}"
            );
        }
    }
}
