//! Windows API 的呼叫（unsafe 只在這裡）。

use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::System::LibraryLoader::{
    LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, SetDefaultDllDirectories,
};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MessageBoxW};
use windows::core::HSTRING;

use crate::Lang;

/// 本行程之後載入的 DLL 只從系統資料夾、程式自己的資料夾與明確加入的資料夾找（不找目前資料夾與 PATH）。
pub fn restrict_dll_search() {
    // SAFETY：只設定本行程的 DLL 搜尋旗標，沒有指標參數；失敗（很舊的系統）時照預設，不影響後面的步驟。
    #[allow(unsafe_code)]
    let _ = unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS) };
}

/// 系統的介面語言對到四種之一（主要語言代碼：0x04 中文、0x11 日文、0x12 韓文，其餘英文）。
pub fn ui_lang() -> Lang {
    // SAFETY：沒有參數，僅讀取目前使用者的介面語言。
    #[allow(unsafe_code)]
    let id = unsafe { GetUserDefaultUILanguage() };
    match id & 0x3ff {
        0x04 => Lang::ZhHant,
        0x11 => Lang::Ja,
        0x12 => Lang::Ko,
        _ => Lang::En,
    }
}

/// 系統的錯誤訊息方塊（沒有擁有者視窗；等使用者按確定）。
pub fn message_box(title: &str, text: &str) {
    let (title, text) = (HSTRING::from(title), HSTRING::from(text));
    // SAFETY：兩個字串在呼叫期間都活著；沒有擁有者視窗。
    #[allow(unsafe_code)]
    unsafe {
        MessageBoxW(None, &text, &title, MB_OK | MB_ICONERROR | MB_SETFOREGROUND);
    }
}

/// 這個行程是不是經使用者帳戶控制（UAC）提升的。沒開 UAC 的系統沒有這道界線，回 false；查不到時當作是（保守）。
pub fn elevated_by_uac() -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        GetTokenInformation, TOKEN_ELEVATION_TYPE, TOKEN_QUERY, TokenElevationType,
        TokenElevationTypeFull,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let mut token = HANDLE::default();
    let mut kind = TOKEN_ELEVATION_TYPE::default();
    let mut got = 0u32;
    let size = u32::try_from(std::mem::size_of::<TOKEN_ELEVATION_TYPE>()).unwrap_or(0);
    // SAFETY：token 在這個函式裡開、關；輸出緩衝區是 `kind`，大小照型別填，呼叫期間活著。
    #[allow(unsafe_code)]
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return true;
        }
        let r = GetTokenInformation(
            token,
            TokenElevationType,
            Some(std::ptr::from_mut(&mut kind).cast()),
            size,
            &mut got,
        );
        let _ = CloseHandle(token);
        r.is_err() || kind == TokenElevationTypeFull
    }
}

/// 系統的程式資料夾（Program Files 的 64 與 32 位元）；問系統、不看環境變數（那是使用者改得到的）。
pub fn program_files() -> Vec<std::path::PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{
        FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
    };
    [FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86]
        .iter()
        .filter_map(|id| {
            // SAFETY：id 是常數；回傳的字串複製出來之後照文件用 CoTaskMemFree 釋放。
            #[allow(unsafe_code)]
            unsafe {
                let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
                let s = p.to_string().ok();
                CoTaskMemFree(Some(p.0.cast_const().cast()));
                s.map(std::path::PathBuf::from)
            }
        })
        .collect()
}

/// 這個執行檔（完整路徑，不分大小寫）有沒有正在執行的行程（外掛的安裝輔助程式用；查不到路徑的行程略過）。
pub fn running(exe: &std::path::Path) -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::core::PWSTR;
    let want = exe.to_string_lossy().into_owned();
    let file = exe
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    // SAFETY：快照與行程的 handle 都在這個函式裡關掉；結構的大小照文件先填；緩衝區在呼叫期間活著。
    #[allow(unsafe_code)]
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return false;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = false;
        let mut ok = Process32FirstW(snap, &mut entry).is_ok();
        while ok && !found {
            let len = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase();
            if name == file
                && let Ok(h) = OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION,
                    false,
                    entry.th32ProcessID,
                )
            {
                let mut buf = [0u16; 1024];
                let mut size = buf.len() as u32;
                if QueryFullProcessImageNameW(
                    h,
                    PROCESS_NAME_WIN32,
                    PWSTR(buf.as_mut_ptr()),
                    &mut size,
                )
                .is_ok()
                {
                    let path = String::from_utf16_lossy(&buf[..size as usize]);
                    found = same_path(&path, &want);
                }
                let _ = CloseHandle(h);
            }
            ok = Process32NextW(snap, &mut entry).is_ok();
        }
        let _ = CloseHandle(snap);
        found
    }
}

/// 兩個路徑是不是同一個檔：先照字面（不分大小寫），再照實際位置（資料夾連結、短檔名轉過之後）。
fn same_path(a: &str, b: &str) -> bool {
    if a.eq_ignore_ascii_case(b) {
        return true;
    }
    let real = |p: &str| {
        std::fs::canonicalize(p)
            .ok()
            .map(|c| c.to_string_lossy().to_lowercase())
    };
    matches!((real(a), real(b)), (Some(x), Some(y)) if x == y)
}

/// 執行檔版本資源的主要版本號（讀不到＝None）。
pub fn major_version(exe: &std::path::Path) -> Option<u16> {
    use windows::Win32::Storage::FileSystem::{
        FILE_VER_GET_NEUTRAL, GetFileVersionInfoExW, GetFileVersionInfoSizeExW, VS_FIXEDFILEINFO,
        VerQueryValueW,
    };
    let path = HSTRING::from(exe.as_os_str());
    // SAFETY：緩衝區照系統回報的大小配置、在查詢期間活著；VerQueryValueW 給的指標指在這個緩衝區裡，用完才釋放。
    #[allow(unsafe_code)]
    unsafe {
        // 不要語言資源檔（.mui）的版本：系統的執行檔照預設會讀到 .mui 那一份（例：notepad.exe 讀成 6）
        let size = GetFileVersionInfoSizeExW(FILE_VER_GET_NEUTRAL, &path, std::ptr::null_mut());
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoExW(
            FILE_VER_GET_NEUTRAL,
            &path,
            None,
            size,
            data.as_mut_ptr().cast(),
        )
        .ok()?;
        let mut info: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        let sub = HSTRING::from("\\");
        if !VerQueryValueW(data.as_ptr().cast(), &sub, &mut info, &mut len).as_bool()
            || info.is_null()
            || (len as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>()
        {
            return None;
        }
        let fixed = &*(info as *const VS_FIXEDFILEINFO);
        Some((fixed.dwFileVersionMS >> 16) as u16)
    }
}

/// 「程式執行中」的具名 mutex：安裝程式（Inno 的 `AppMutex`）用它判斷要不要請你先關掉程式。
/// 啟動程式在子行程跑完之前一直拿著；結束時自動放掉。
pub struct Running(windows::Win32::Foundation::HANDLE);

impl Running {
    /// `name`：例如 `Karastella.Studio.Running`（工作階段內的名稱）。建不起來時回 None（不影響啟動）。
    pub fn hold(name: &str) -> Option<Self> {
        use windows::Win32::System::Threading::CreateMutexW;
        let name = HSTRING::from(name);
        // SAFETY：沒有安全屬性、不取得擁有權；名稱字串在呼叫期間活著
        #[allow(unsafe_code)]
        let h = unsafe { CreateMutexW(None, false, &name) }.ok()?;
        Some(Self(h))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // SAFETY：handle 是 CreateMutexW 給的、只關一次
        #[allow(unsafe_code)]
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_program_folders_are_found() {
        let dirs = program_files();
        assert!(
            !dirs.is_empty() && dirs.iter().all(|d| d.is_dir()),
            "{dirs:?}"
        );
        let _ = elevated_by_uac();
    }
}
