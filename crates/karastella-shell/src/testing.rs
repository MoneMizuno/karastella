//! 測試用（功能 `testing`，發行版不含）：在背景找到掛在 `owner` 上的檔案對話框，記下它的樣子再按確定或取消。
//! 只對自己行程的視窗送訊息（`PostMessage`），不動使用者的其他程式。

#![allow(unsafe_code)]

use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GW_OWNER, GetClassNameW, GetDlgItem, GetForegroundWindow, GetWindow,
    GetWindowTextW, GetWindowThreadProcessId, IDCANCEL, IDOK, IsWindowVisible, PostMessageW,
    WM_COMMAND,
};
use windows::core::w;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    Ok,
    Cancel,
}

/// 看到的對話框。
#[derive(Debug, Clone, Default)]
pub struct Seen {
    /// 有沒有找到。
    pub found: bool,
    /// 從開始找到看見它的毫秒數。
    pub after_ms: u64,
    /// 標題列的文字。
    pub title: String,
    /// 對話框開著時，父視窗是不是被停用（＝強制回應）。
    pub owner_disabled: bool,
    /// 確定鈕的文字。
    pub ok_text: String,
    /// 對話框是不是前景視窗（鍵盤輸入會進到它）。
    pub foreground: bool,
    /// 前景視窗的類別名稱，與它是不是這個行程的（不是對話框時用來判斷原因）。
    pub foreground_class: String,
    pub foreground_ours: bool,
    /// 送出按鈕的訊息有沒有成功。
    pub posted: bool,
}

/// 在背景執行緒等對話框出現（最多 `timeout`），停 `linger` 之後按下 `press`。
pub fn dismiss_when_shown(
    owner: isize,
    press: Press,
    linger: Duration,
    timeout: Duration,
) -> JoinHandle<Seen> {
    std::thread::spawn(move || {
        let owner = HWND(owner as *mut core::ffi::c_void);
        let t0 = Instant::now();
        while t0.elapsed() < timeout {
            if let Some(dlg) = find(owner) {
                let mut seen = Seen {
                    found: true,
                    after_ms: t0.elapsed().as_millis() as u64,
                    ..Seen::default()
                };
                std::thread::sleep(linger);
                let mut buf = [0u16; 512];
                let n = unsafe { GetWindowTextW(dlg, &mut buf) }.max(0) as usize;
                seen.title = String::from_utf16_lossy(&buf[..n]);
                if let Ok(ok) = unsafe { GetDlgItem(Some(dlg), IDOK.0) } {
                    let n = unsafe { GetWindowTextW(ok, &mut buf) }.max(0) as usize;
                    seen.ok_text = String::from_utf16_lossy(&buf[..n]);
                }
                let fg = unsafe { GetForegroundWindow() };
                seen.foreground = fg == dlg;
                let n = unsafe { GetClassNameW(fg, &mut buf) }.max(0) as usize;
                seen.foreground_class = String::from_utf16_lossy(&buf[..n]);
                let mut pid = 0u32;
                unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)) };
                seen.foreground_ours = pid == unsafe { GetCurrentProcessId() };
                seen.owner_disabled = !unsafe { IsWindowEnabled(owner) }.as_bool();
                let id = match press {
                    Press::Ok => IDOK.0,
                    Press::Cancel => IDCANCEL.0,
                };
                seen.posted =
                    unsafe { PostMessageW(Some(dlg), WM_COMMAND, WPARAM(id as usize), LPARAM(0)) }
                        .is_ok();
                return seen;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Seen::default()
    })
}

/// 這個行程裡、看得見、父視窗是 `owner` 的對話框（類別 `#32770`）。
fn find(owner: HWND) -> Option<HWND> {
    let me = unsafe { GetCurrentProcessId() };
    let mut after: Option<HWND> = None;
    loop {
        let h = unsafe { FindWindowExW(None, after, w!("#32770"), None) }.ok()?;
        if h.0.is_null() {
            return None;
        }
        after = Some(h);
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        if pid != me || !unsafe { IsWindowVisible(h) }.as_bool() {
            continue;
        }
        if unsafe { GetWindow(h, GW_OWNER) }.ok() == Some(owner) {
            return Some(h);
        }
    }
}
