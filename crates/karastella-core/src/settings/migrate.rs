//! 改名後的設定搬移（docs/design/branding.md §4；Kotonoha → Karastella）。
//!
//! - 預設位置：新的設定資料夾還不存在、舊的存在時，**整個複製**到新位置（沙箱的 [`copy_config_tree`]：
//!   先複製到暫存資料夾、逐檔核對後才改名），舊資料夾保留不刪；畫面提示一次（[`Migration::Copied`]）。
//!   複製失敗就用新的空白設定開啟、提示原因，不碰舊資料夾（[`Migration::Failed`]）。
//! - 同一個資料夾裡（開發版的 `target/studio/config/`、可攜版的 `settings\`、剛搬過來的資料夾）：
//!   新的設定檔 `karastella.toml` 不存在、舊的 `kotonoha.toml` 存在時複製一份（舊的保留），不另外提示。
//!
//! [`copy_config_tree`]: crate::sandbox::copy_config_tree

use std::path::{Path, PathBuf};

use super::location::{Env, Os, settings_dir};
use crate::sandbox::{ConfigDir, copy_config_tree};

/// 改名前的設定檔名。
pub const LEGACY_FILE_NAME: &str = "kotonoha.toml";

/// 設定檔的大小上限（和讀設定一樣；settings §5）。
const MAX_FILE: u64 = 1 << 20;

/// 搬移的結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Migration {
    /// 不用搬（新的已經在、沒有舊的、可攜模式或算不出位置）。
    NotNeeded,
    /// 已從舊的位置複製過來；舊的資料夾保留。
    /// `links`：連結與中途變成連結的檔，沒有複製。
    Copied {
        from: PathBuf,
        files: usize,
        links: usize,
    },
    /// 複製失敗：新位置沒有建立（之後照常用空白設定開啟），舊的資料夾沒動。
    Failed { from: PathBuf, reason: String },
}

/// 改名前的設定資料夾（Windows `%LOCALAPPDATA%\Kotonoha`、macOS `…/Application Support/Kotonoha`、
/// Linux `~/.config/kotonoha`）。可攜模式的設定在程式資料夾裡、名稱沒變，回 `None`。
#[must_use]
pub fn legacy_settings_dir(env: &Env) -> Option<PathBuf> {
    let abs = |p: &Option<PathBuf>| p.clone().filter(|p| p.is_absolute());
    match env.os? {
        Os::Windows if env.portable => None,
        Os::Windows => abs(&env.local_app_data).map(|d| d.join("Kotonoha")),
        Os::MacOs => abs(&env.home).map(|h| {
            h.join("Library")
                .join("Application Support")
                .join("Kotonoha")
        }),
        Os::Linux => abs(&env.xdg_config_home)
            .or_else(|| abs(&env.home).map(|h| h.join(".config")))
            .map(|d| d.join("kotonoha")),
    }
}

/// 預設位置的搬移（Studio、桌面歌詞在打開設定資料夾**之前**呼叫；打開時會建立資料夾）。
#[must_use]
pub fn migrate_default(env: &Env) -> Migration {
    let (Some(new), Some(old)) = (settings_dir(env), legacy_settings_dir(env)) else {
        return Migration::NotNeeded;
    };
    if new == old || std::fs::symlink_metadata(&new).is_ok() {
        return Migration::NotNeeded;
    }
    if !std::fs::symlink_metadata(&old).is_ok_and(|m| m.is_dir()) {
        return Migration::NotNeeded;
    }
    match copy_config_tree(&old, &new) {
        Ok(report) => {
            let _ = migrate_file(&new);
            Migration::Copied {
                from: old,
                files: report.files,
                links: report.links,
            }
        }
        // 等另一個程式（Studio、桌面歌詞同時第一次開）的時候，它已經搬好了
        Err(_) if std::fs::symlink_metadata(&new).is_ok() => Migration::NotNeeded,
        Err(e) => Migration::Failed {
            from: old,
            reason: e.to_string(),
        },
    }
}

/// 同一個資料夾裡：新的設定檔不存在、舊的存在時複製一份（舊的保留）。回傳有沒有複製。
/// 資料夾不存在、讀寫失敗都當作沒複製（之後照常開啟；壞掉的照 settings §5 處理）。
pub fn migrate_file(dir: &Path) -> bool {
    let Ok(cd) = ConfigDir::open(dir, false) else {
        return false;
    };
    if std::fs::symlink_metadata(cd.path().join(super::FILE_NAME)).is_ok() {
        return false;
    }
    let Ok(bytes) = cd.read(LEGACY_FILE_NAME, MAX_FILE) else {
        return false;
    };
    cd.write_atomic(super::FILE_NAME, &bytes).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Option<PathBuf> {
        Some(PathBuf::from(s))
    }

    #[test]
    fn legacy_locations() {
        let win = Env {
            os: Some(Os::Windows),
            local_app_data: p(r"C:\Users\u\AppData\Local"),
            ..Env::default()
        };
        if cfg!(windows) {
            assert_eq!(
                legacy_settings_dir(&win),
                p(r"C:\Users\u\AppData\Local\Kotonoha")
            );
        }
        let portable = Env {
            portable: true,
            program_dir: p(r"D:\Apps\Karastella"),
            ..win
        };
        assert_eq!(legacy_settings_dir(&portable), None);
        if !cfg!(windows) {
            let linux = Env {
                os: Some(Os::Linux),
                home: p("/home/u"),
                ..Env::default()
            };
            assert_eq!(legacy_settings_dir(&linux), p("/home/u/.config/kotonoha"));
        }
    }
}
