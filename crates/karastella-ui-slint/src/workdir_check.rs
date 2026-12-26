//! 一個資料夾能不能當工作目錄（核心的 `check_workdir`）與不能用的原因：桌面歌詞的第一次說明與 Studio 的
//! 「檔案 ▸ 工作目錄 ▸ 變更…」共用，各平台都有。

use std::path::PathBuf;

use karastella_core::sandbox::ConfigDir;
use slint::SharedString;

/// 工作目錄不能用的原因（Qt 版 `workdir.reason_text`）。Studio 的「檔案 ▸ 工作目錄 ▸ 變更…」也用。
/// 變更工作目錄前列出的：目前與新的位置、連帶影響（dialogs §3；Qt 版 `workdir.change_text`）。
#[must_use]
pub fn change_text(old: &std::path::Path, new: &std::path::Path) -> String {
    let t = |s: &str| crate::tc("Workdir", "", s);
    [
        t("目前：{0}").replace("{0}", &old.display().to_string()),
        t("新的：{0}").replace("{0}", &new.display().to_string()),
        String::new(),
        t("・之後的歌詞、專案、匯出、自動存檔與記錄檔都寫入新的位置；舊位置的檔案留在原處，不會搬移。"),
        t("・桌面歌詞將一併改用新的位置；在新位置找不到目前的樣式包時，改用內建的預設樣式。"),
        t("・目前的專案不在新位置時改為唯讀，儲存時另存至新位置；已設定的主要輸出將失效。"),
    ]
    .join("\n")
}

pub fn reason_text(code: &str) -> SharedString {
    let s = match code {
        "unset" => "尚未設定工作目錄。",
        "missing" => "這個資料夾不存在（例如外接磁碟已移除）。",
        "not_directory" => "這不是資料夾。",
        "settings_folder" => "無法使用程式設定資料夾，也無法使用包含它或位於其中的資料夾。",
        "program_folder" => "無法使用程式所在的資料夾，也無法使用包含它或位於其中的資料夾。",
        "plugin_path" => "工作目錄不得與擴充外掛的搜尋路徑互相包含。",
        "needs_confirm" => "這是磁碟根目錄、家目錄或系統資料夾。",
        "read_only" => "無法寫入這個資料夾（唯讀或沒有權限）。",
        _ => "無法使用這個資料夾。",
    };
    crate::plain(&crate::tc("Workdir", "", s)).into()
}

/// 檢查這個資料夾能不能當工作目錄（核心的 `check_workdir`；外掛搜尋路徑照設定、相對路徑以程式資料夾為準，同 Qt 版）。
/// 回 "ok" 或原因的代碼。磁碟根目錄、家目錄、系統資料夾不在這裡確認（回 needs_confirm，請你到 Studio 選；簡化）。
pub fn check_workdir(cd: &ConfigDir, path: &std::path::Path) -> &'static str {
    check_workdir_with(cd, path, false)
}

/// 同 [`check_workdir`]；`broad_confirmed`：磁碟根目錄、家目錄、系統資料夾已經確認過要用（Studio 的「變更…」問過之後）。
pub fn check_workdir_with(
    cd: &ConfigDir,
    path: &std::path::Path,
    broad_confirmed: bool,
) -> &'static str {
    use karastella_core::sandbox::{Policy, WorkdirCheck};
    let program_dir = karastella_core::settings::location::program_dir();
    let loaded = karastella_core::settings::store::load(cd);
    let settings = karastella_core::settings::Settings::resolve(&[&loaded.layer]);
    let plugin_dirs = settings
        .plugins
        .search_paths
        .iter()
        .filter_map(|p| {
            let p = PathBuf::from(p);
            if p.is_absolute() {
                Some(p)
            } else {
                program_dir.as_ref().map(|d| d.join(p))
            }
        })
        .collect();
    let policy = Policy {
        config_dir: Some(cd.path().to_path_buf()),
        program_dir,
        plugin_dirs,
        broad_confirmed,
    };
    match karastella_core::sandbox::check_workdir(path, &policy) {
        WorkdirCheck::Ok => "ok",
        WorkdirCheck::Missing => "missing",
        WorkdirCheck::NotDirectory => "not_directory",
        WorkdirCheck::Denied(why) => why,
        WorkdirCheck::NeedsConfirm => "needs_confirm",
        WorkdirCheck::ReadOnly(_) => "read_only",
    }
}
