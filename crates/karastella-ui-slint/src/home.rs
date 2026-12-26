//! 平常啟動（沒有用參數指定）時的程式設定資料夾：可攜模式的 `settings\` 或使用者設定資料夾（settings §2）。
//! Studio 與桌面歌詞共用同一個，和 Qt 版也是同一個。

use std::path::PathBuf;

use karastella_core::settings::{location, migrate};

/// 設定資料夾；改名前的設定資料夾還在、新的還沒有時整個複製過來（docs/design/branding.md §4；舊的保留）。
#[must_use]
pub fn default_dir() -> (Option<PathBuf>, migrate::Migration) {
    let env = location::current_env();
    let moved = migrate::migrate_default(&env);
    (location::settings_dir(&env), moved)
}

/// 搬了設定之後的提示（沒有搬＝None）；介面語言選好之後再叫。
#[must_use]
pub fn moved_text(moved: &migrate::Migration) -> Option<String> {
    match moved {
        migrate::Migration::Copied { from, links, .. } => {
            let mut text = crate::tf(
                "Settings",
                "已將設定從舊的位置複製到新的位置。舊的資料夾仍保留：{0}",
                &[&from.display().to_string()],
            );
            if *links > 0 {
                text.push('\n');
                text.push_str(&crate::tf(
                    "Settings",
                    "其中 {0} 個項目是連結，未複製。",
                    &[&links.to_string()],
                ));
            }
            Some(text)
        }
        migrate::Migration::Failed { from, reason } => Some(crate::tf(
            "Settings",
            "無法從舊的位置複製設定（{0}）。目前使用新的設定；舊的資料夾沒有變更：{1}",
            &[reason, &from.display().to_string()],
        )),
        migrate::Migration::NotNeeded => None,
    }
}
