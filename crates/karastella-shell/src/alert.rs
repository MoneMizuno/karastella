//! 給人看的錯誤訊息框（Windows 的 `MessageBoxW`）：視窗程式沒有主控台，啟動失敗或當掉時的原因照樣看得到
//! （例：通道已被另一個程式佔用；沒有訊息框時看起來像閃退）。

#![allow(unsafe_code)]

use std::sync::OnceLock;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    IDCANCEL, IDNO, IDYES, IsIconic, IsWindowVisible, MB_DEFBUTTON1, MB_DEFBUTTON2, MB_DEFBUTTON3,
    MB_ICONERROR, MB_ICONINFORMATION, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MB_TOPMOST,
    MB_YESNO, MB_YESNOCANCEL, MESSAGEBOX_RESULT, MESSAGEBOX_STYLE, MessageBoxW,
};
use windows::core::PCWSTR;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

// 有標準錯誤可寫時（測試、`| Out-Host`）不跳框、只印出來（沒人按「確定」會卡住）
fn show(title: &str, text: &str, style: MESSAGEBOX_STYLE) {
    if has_stderr() {
        eprintln!("{title}：{text}");
    } else {
        raw(title, text, style);
    }
}

/// 由畫面層給的「現在最上面的視窗」（[`set_owner`]）。
static OWNER: OnceLock<fn() -> isize> = OnceLock::new();

/// 告訴這裡怎麼找「現在最上面的視窗」（只設一次；函式在跳框的那個執行緒上叫，沒有時回 0）。
pub fn set_owner(find: fn() -> isize) {
    let _ = OWNER.set(find);
}

/// 系統的訊息框與檔案對話框要掛在哪個視窗上：畫面層給的，沒有時用這個執行緒現在操作的視窗；都沒有回 0。
///
/// 掛著的時候系統會停用那個視窗。沒掛的話，框開著時主視窗照樣收得到點擊，關掉之後那些點擊才一次生效。
#[must_use]
pub fn owner() -> isize {
    let given = OWNER.get().map_or(0, |find| find());
    // SAFETY: 只查詢；代號失效時當作看不見
    unsafe {
        let h = if given == 0 {
            GetActiveWindow()
        } else {
            HWND(given as *mut core::ffi::c_void)
        };
        // 看不見、縮到最小的不能掛：框會跟著看不見
        if h.is_invalid() || !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() {
            0
        } else {
            h.0 as isize
        }
    }
}

fn raw(title: &str, text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let (t, x) = (wide(title), wide(text));
    let owner = owner();
    // 沒有視窗可以掛（啟動失敗、視窗還沒建）：放到最上層，免得被別的程式蓋住
    let (hwnd, top) = if owner == 0 {
        (None, MB_TOPMOST)
    } else {
        (
            Some(HWND(owner as *mut core::ffi::c_void)),
            MESSAGEBOX_STYLE(0),
        )
    };
    let _others = crate::winutil::Shield::new(owner);
    // SAFETY: 兩個字串都是以 0 結尾的 UTF-16，活到呼叫結束；擁有者是剛查過的視窗
    unsafe {
        MessageBoxW(
            hwnd,
            PCWSTR(x.as_ptr()),
            PCWSTR(t.as_ptr()),
            style | MB_SETFOREGROUND | top,
        )
    }
}

/// 問一個問題，按鈕上直接寫動作（dialogs §1；例：「儲存(&S)」「不儲存(&N)」「取消」），最後一個是取消那一類；`default`＝
/// Enter 按哪一個。回按了第幾個；按了取消、Esc、關掉視窗是 None。
///
/// **一律跳框**——有標準錯誤時也跳（從主控台開的開發版照樣要能回答，不然關不掉）；
/// 自動化測試不能讓它出現，要由呼叫端給定答案。
///
/// 用系統的工作對話框（按鈕的字可以自己寫、寬度照字排）；拿不到、或沒有視窗可以掛時退回「是／否（／取消）」的訊息框。
#[must_use]
pub fn ask(title: &str, text: &str, buttons: &[&str], default: usize) -> Option<usize> {
    let last = buttons.len().saturating_sub(1);
    if let Some(i) = task::show(title, text, buttons, default) {
        return Some(i).filter(|&i| i < last);
    }
    let style = if last > 1 { MB_YESNOCANCEL } else { MB_YESNO };
    let def = match default {
        0 => MB_DEFBUTTON1,
        1 => MB_DEFBUTTON2,
        _ => MB_DEFBUTTON3,
    };
    match raw(title, text, style | MB_ICONWARNING | def) {
        r if r == IDYES => Some(0),
        r if r == IDNO && last > 1 => Some(1),
        _ => None,
    }
}

/// 系統的工作對話框（`TaskDialogIndirect`）。
mod task {
    use windows::Win32::Foundation::{HANDLE, HWND};
    use windows::Win32::System::ApplicationInstallationAndServicing::{
        ACTCTXW, ActivateActCtx, CreateActCtxW, DeactivateActCtx, ReleaseActCtx,
    };
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
    use windows::Win32::UI::Controls::{
        TASKDIALOG_BUTTON, TASKDIALOGCONFIG, TASKDIALOGCONFIG_0, TD_WARNING_ICON,
        TDF_ALLOW_DIALOG_CANCELLATION, TDF_POSITION_RELATIVE_TO_WINDOW, TDF_SIZE_TO_CONTENT,
    };
    use windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow;
    use windows::core::{BOOL, HRESULT, PCWSTR, s, w};

    use super::{IDCANCEL, owner, wide};

    type Indirect = unsafe extern "system" fn(
        *const TASKDIALOGCONFIG,
        *mut i32,
        *mut i32,
        *mut BOOL,
    ) -> HRESULT;

    /// 工作對話框要 6.0 版的通用控制項；程式沒有宣告要用它，所以跳的時候借系統 shell32.dll 裡的那一份宣告（資源 124）。
    struct Themed {
        ctx: HANDLE,
        cookie: usize,
    }

    impl Themed {
        fn enter() -> Option<Self> {
            const ASSEMBLY_DIRECTORY_VALID: u32 = 0x4;
            const RESOURCE_NAME_VALID: u32 = 0x8;
            let mut dir = [0u16; 260];
            // SAFETY: 緩衝區的長度照實給
            let n = unsafe { GetSystemDirectoryW(Some(&mut dir)) } as usize;
            if n == 0 || n >= dir.len() {
                return None;
            }
            let mut dll = dir[..n].to_vec();
            dll.extend("\\shell32.dll".encode_utf16().chain(Some(0)));
            let ask = ACTCTXW {
                cbSize: u32::try_from(size_of::<ACTCTXW>()).ok()?,
                dwFlags: RESOURCE_NAME_VALID | ASSEMBLY_DIRECTORY_VALID,
                lpSource: PCWSTR(dll.as_ptr()),
                lpAssemblyDirectory: PCWSTR(dir.as_ptr()),
                lpResourceName: PCWSTR(124 as *const u16),
                ..Default::default()
            };
            // SAFETY: 結構裡的字串活到呼叫結束；拿到的代號在 drop 時還回去
            unsafe {
                let ctx = CreateActCtxW(&raw const ask).ok()?;
                let mut cookie = 0usize;
                if ActivateActCtx(Some(ctx), &raw mut cookie).is_err() {
                    ReleaseActCtx(ctx);
                    return None;
                }
                Some(Themed { ctx, cookie })
            }
        }
    }

    impl Drop for Themed {
        fn drop(&mut self) {
            // SAFETY: 同一個執行緒上剛啟用的那一份，照順序還
            unsafe {
                let _ = DeactivateActCtx(0, self.cookie);
                ReleaseActCtx(self.ctx);
            }
        }
    }

    /// 跳框，回按了第幾個（最後一個＝取消那一類：按了它、Esc、關掉視窗）。跳不出來時 None。
    pub fn show(title: &str, text: &str, buttons: &[&str], default: usize) -> Option<usize> {
        let owner = owner();
        if owner == 0 || buttons.is_empty() {
            return None;
        }
        let _themed = Themed::enter()?;
        // SAFETY: 名稱對得上系統文件的宣告；函式庫留著不卸（之後還會用）
        let indirect: Indirect = unsafe {
            let lib = LoadLibraryW(w!("comctl32.dll")).ok()?;
            std::mem::transmute::<unsafe extern "system" fn() -> isize, Indirect>(GetProcAddress(
                lib,
                s!("TaskDialogIndirect"),
            )?)
        };
        let last = buttons.len() - 1;
        // 最後一個用「取消」的代號：Esc、關掉視窗回的也是它
        let id = |i: usize| {
            if i == last {
                IDCANCEL.0
            } else {
                100 + i32::try_from(i).unwrap_or(0)
            }
        };
        let (t, x) = (wide(title), wide(text));
        let labels: Vec<Vec<u16>> = buttons.iter().map(|b| wide(b)).collect();
        let list: Vec<TASKDIALOG_BUTTON> = labels
            .iter()
            .enumerate()
            .map(|(i, l)| TASKDIALOG_BUTTON {
                nButtonID: id(i),
                pszButtonText: PCWSTR(l.as_ptr()),
            })
            .collect();
        let hwnd = HWND(owner as *mut core::ffi::c_void);
        let config = TASKDIALOGCONFIG {
            cbSize: u32::try_from(size_of::<TASKDIALOGCONFIG>()).ok()?,
            hwndParent: hwnd,
            dwFlags: TDF_ALLOW_DIALOG_CANCELLATION
                | TDF_POSITION_RELATIVE_TO_WINDOW
                | TDF_SIZE_TO_CONTENT,
            pszWindowTitle: PCWSTR(t.as_ptr()),
            Anonymous1: TASKDIALOGCONFIG_0 {
                pszMainIcon: TD_WARNING_ICON,
            },
            pszContent: PCWSTR(x.as_ptr()),
            cButtons: u32::try_from(list.len()).ok()?,
            pButtons: list.as_ptr(),
            nDefaultButton: id(default.min(last)),
            ..Default::default()
        };
        let _others = crate::winutil::Shield::new(owner);
        let mut hit = 0i32;
        // SAFETY: 字串與按鈕的清單都活到呼叫結束；擁有者是剛查過的視窗
        let ok = unsafe {
            let _ = SetForegroundWindow(hwnd);
            indirect(
                &raw const config,
                &raw mut hit,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        ok.ok().ok()?;
        (0..=last).find(|&i| id(i) == hit)
    }

    #[cfg(test)]
    mod tests {
        /// 借得到系統的宣告、找得到工作對話框（跳框的樣子要用人看；這裡只確認不會退回舊的訊息框）。
        #[test]
        fn the_system_dialog_is_there() {
            use super::*;
            let themed = Themed::enter();
            assert!(themed.is_some(), "借不到 6.0 版通用控制項的宣告");
            // SAFETY: 只查有沒有這個函式
            let found = unsafe {
                LoadLibraryW(w!("comctl32.dll"))
                    .ok()
                    .and_then(|l| GetProcAddress(l, s!("TaskDialogIndirect")))
                    .is_some()
            };
            assert!(found, "找不到工作對話框");
        }
    }
}

/// 跳一個錯誤訊息框，等使用者按「確定」（啟動失敗時視窗可能還沒建、或已經不在：那時不掛在視窗上）。
pub fn error_box(title: &str, text: &str) {
    show(title, text, MB_OK | MB_ICONERROR);
}

/// 警告（例：無法儲存），等使用者按「確定」。
pub fn warning_box(title: &str, text: &str) {
    show(title, text, MB_OK | MB_ICONWARNING);
}

/// 資訊（例：只能檢視），等使用者按「確定」。
pub fn info_box(title: &str, text: &str) {
    show(title, text, MB_OK | MB_ICONINFORMATION);
}

/// 問要不要做一件事：按鈕直接寫那個動作與取消，預設是取消（dialogs §1）；按了動作回 true。有標準錯誤可寫時（測試、接了管道）
/// 不跳框、只印出來，當作取消。
#[must_use]
pub fn confirm(title: &str, text: &str, act: &str, cancel: &str) -> bool {
    if has_stderr() {
        eprintln!("{title}：{text}");
        return false;
    }
    ask(title, text, &[act, cancel], 1) == Some(0)
}

/// 這個行程有沒有標準錯誤可以寫：測試或 PowerShell 的 `| Out-Host` 接了管道時有（原因印在那裡就好，不跳訊息框，
/// 免得沒人按「確定」卡住測試）；從檔案總管或 `start` 開的視窗程式沒有。
#[must_use]
pub fn has_stderr() -> bool {
    use std::os::windows::io::AsRawHandle;
    let h = std::io::stderr().as_raw_handle();
    !h.is_null() && h as isize != -1
}
