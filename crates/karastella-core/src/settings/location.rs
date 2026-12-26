//! 程式設定資料夾的位置（`docs/spec/sandbox-paths.md` §5；settings §2）。
//!
//! 確切路徑寫死，不用函式庫的預設值；核心算出位置，GUI 與桌面歌詞都向核心要。

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// 可攜模式的標記檔名（settings §2）。
pub const PORTABLE_MARKER: &str = "karastella-portable";
/// 改名前的標記檔名（照樣認得，docs/design/branding.md §4）。
pub const LEGACY_PORTABLE_MARKER: &str = "kotonoha-portable";

/// 平台。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Windows,
    MacOs,
    /// Linux 與其他 Unix（Flatpak 版的 `XDG_CONFIG_HOME` 是沙箱給的位置）。
    Linux,
}

/// 算位置要用到的環境。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Env {
    pub os: Option<Os>,
    /// Windows 的 `%LOCALAPPDATA%`。
    pub local_app_data: Option<PathBuf>,
    /// 家目錄（macOS、Linux 的 `HOME`）。
    pub home: Option<PathBuf>,
    /// Linux 的 `XDG_CONFIG_HOME`。
    pub xdg_config_home: Option<PathBuf>,
    /// 程式資料夾（執行檔所在的資料夾）。
    pub program_dir: Option<PathBuf>,
    /// 程式資料夾裡有可攜模式的標記（一般檔案；只看 Windows）。
    pub portable: bool,
}

/// 設定資料夾（§5 的表）。算不出來（例：環境變數都沒有）時回 `None`。
pub fn settings_dir(env: &Env) -> Option<PathBuf> {
    let abs = |p: &Option<PathBuf>| p.clone().filter(|p| p.is_absolute());
    match env.os? {
        Os::Windows => {
            if env.portable {
                return env.program_dir.as_ref().map(|d| d.join("settings"));
            }
            abs(&env.local_app_data).map(|d| d.join("Karastella"))
        }
        Os::MacOs => abs(&env.home).map(|h| {
            h.join("Library")
                .join("Application Support")
                .join("Karastella")
        }),
        Os::Linux => abs(&env.xdg_config_home)
            .or_else(|| abs(&env.home).map(|h| h.join(".config")))
            .map(|d| d.join("karastella")),
    }
}

/// 啟動程式交來的程式資料夾：正式版執行的是程式資料夾底下 `runtime\` 裡的 Python，
/// 「目前執行檔的上一層」會算成 `runtime\`——可攜標記、「工作目錄不得在程式資料夾裡」、外掛的相對路徑都會錯。
/// 只能設一次（行程開始時由 `run_*.py` 照 `--program-dir` 設）。
static PROGRAM_DIR: OnceLock<PathBuf> = OnceLock::new();

/// 設定程式資料夾（只收存在的絕對路徑的資料夾；設過了就不再改）。回傳有沒有設上。
pub fn set_program_dir(dir: &Path) -> bool {
    dir.is_absolute() && dir.is_dir() && PROGRAM_DIR.set(dir.to_path_buf()).is_ok()
}

/// 程式資料夾：啟動程式交來的那一個；沒有時（CLI、開發版）是目前執行檔的上一層。核心只在這裡算。
#[must_use]
pub fn program_dir() -> Option<PathBuf> {
    resolve_program_dir(
        PROGRAM_DIR.get().map(PathBuf::as_path),
        std::env::current_exe().ok().as_deref(),
    )
}

fn resolve_program_dir(given: Option<&Path>, exe: Option<&Path>) -> Option<PathBuf> {
    given
        .map(Path::to_path_buf)
        .or_else(|| exe.and_then(Path::parent).map(Path::to_path_buf))
}

/// 這個資料夾裡有可攜模式的標記嗎？要是一般檔案（不是資料夾或連結；settings §2）。改名前的標記也認。
pub fn has_portable_marker(program_dir: &Path) -> bool {
    [PORTABLE_MARKER, LEGACY_PORTABLE_MARKER].iter().any(|m| {
        std::fs::symlink_metadata(program_dir.join(m)).is_ok_and(|m| m.file_type().is_file())
    })
}

/// 目前這個行程的環境。
pub fn current_env() -> Env {
    let os = if cfg!(windows) {
        Os::Windows
    } else if cfg!(target_os = "macos") {
        Os::MacOs
    } else {
        Os::Linux
    };
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let program_dir = program_dir();
    let portable = os == Os::Windows && program_dir.as_deref().is_some_and(has_portable_marker);
    Env {
        os: Some(os),
        local_app_data: var("LOCALAPPDATA"),
        home: var("HOME"),
        xdg_config_home: var("XDG_CONFIG_HOME"),
        program_dir,
        portable,
    }
}

/// 設定資料夾是可攜模式的那一個嗎（畫面上標示用）：程式資料夾有標記，而且 `dir` 就是程式資料夾裡的那一個。
#[must_use]
pub fn is_portable_dir(dir: &Path) -> bool {
    let env = current_env();
    env.portable && settings_dir(&env).as_deref() == Some(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_given_program_folder_wins_over_the_running_executable() {
        // 正式版：執行的是程式資料夾裡的 runtime\python.exe，程式資料夾由啟動程式交來
        let exe = Path::new("/apps/Kotonoha/runtime/python.exe");
        assert_eq!(
            resolve_program_dir(Some(Path::new("/apps/Kotonoha")), Some(exe)),
            Some(PathBuf::from("/apps/Kotonoha"))
        );
        // 沒交（CLI、開發版）：目前執行檔的上一層
        assert_eq!(
            resolve_program_dir(None, Some(exe)),
            Some(PathBuf::from("/apps/Kotonoha/runtime"))
        );
        assert_eq!(resolve_program_dir(None, None), None);
        // 相對路徑、不存在的資料夾不收
        assert!(!set_program_dir(Path::new("relative")));
        assert!(!set_program_dir(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("no-such-folder-5e1")
        ));
    }

    fn p(s: &str) -> Option<PathBuf> {
        Some(PathBuf::from(s))
    }

    #[test]
    fn windows_uses_local_app_data() {
        let env = Env {
            os: Some(Os::Windows),
            local_app_data: p(r"C:\Users\u\AppData\Local"),
            program_dir: p(r"D:\Apps\Kotonoha"),
            ..Env::default()
        };
        if cfg!(windows) {
            assert_eq!(
                settings_dir(&env),
                p(r"C:\Users\u\AppData\Local\Karastella")
            );
            let portable = Env {
                portable: true,
                ..env
            };
            assert_eq!(settings_dir(&portable), p(r"D:\Apps\Kotonoha\settings"));
        }
    }

    #[test]
    fn unix_locations() {
        if cfg!(windows) {
            return; // `/home/u` 在 Windows 上不是絕對路徑
        }
        let mac = Env {
            os: Some(Os::MacOs),
            home: p("/Users/u"),
            ..Env::default()
        };
        assert_eq!(
            settings_dir(&mac),
            p("/Users/u/Library/Application Support/Karastella")
        );
        let linux = Env {
            os: Some(Os::Linux),
            home: p("/home/u"),
            ..Env::default()
        };
        assert_eq!(settings_dir(&linux), p("/home/u/.config/karastella"));
        let xdg = Env {
            xdg_config_home: p("/x/cfg"),
            ..linux.clone()
        };
        assert_eq!(settings_dir(&xdg), p("/x/cfg/karastella"));
        // 相對路徑的 XDG_CONFIG_HOME 不算（XDG 規範）
        let rel = Env {
            xdg_config_home: p("cfg"),
            ..linux
        };
        assert_eq!(settings_dir(&rel), p("/home/u/.config/karastella"));
    }

    #[test]
    fn nothing_known_gives_none() {
        assert_eq!(settings_dir(&Env::default()), None);
        let env = Env {
            os: Some(Os::Windows),
            ..Env::default()
        };
        assert_eq!(settings_dir(&env), None);
    }
}
