//! 給自己開的執行緒用的訊息迴圈小工具（系統匣搬到自己的執行緒）。
//!
//! - [`prepare`]：建好這條執行緒的訊息佇列，回它的 id（之後 [`wake`]、[`quit`] 才送得到）。
//! - [`pump`]：等到有訊息或過了 `timeout_ms`，把佇列裡的訊息全部分派（視窗程序、計時器回呼都在這裡跑）；
//!   收到 `WM_QUIT` 回 `false`。
//! - 系統匣的選單開著時，作業系統在這條執行緒跑自己的迴圈，畫面的執行緒不受影響。

#![allow(unsafe_code)]

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EndMenu, KillTimer, MSG, MsgWaitForMultipleObjects, PM_NOREMOVE, PM_REMOVE,
    PeekMessageW, PostThreadMessageW, QS_ALLINPUT, SetTimer, TranslateMessage, WM_APP, WM_QUIT,
};

/// 建好這條執行緒的訊息佇列，回這條執行緒的 id。
#[must_use]
pub fn prepare() -> u32 {
    let mut msg = MSG::default();
    // SAFETY: msg 是這裡的變數；只是讓系統建好佇列
    unsafe {
        let _ = PeekMessageW(&raw mut msg, None, 0, 0, PM_NOREMOVE);
        GetCurrentThreadId()
    }
}

/// 等訊息（最多 `timeout_ms`），然後分派佇列裡的全部訊息。收到 `WM_QUIT` 回 `false`。
pub fn pump(timeout_ms: u32) -> bool {
    // SAFETY: 沒有要等的物件，只等這條執行緒的訊息
    let _ = unsafe { MsgWaitForMultipleObjects(None, false, timeout_ms, QS_ALLINPUT) };
    let mut msg = MSG::default();
    // SAFETY: msg 是這裡的變數；分派給這條執行緒自己的視窗
    unsafe {
        while PeekMessageW(&raw mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_QUIT {
                return false;
            }
            let _ = TranslateMessage(&raw const msg);
            DispatchMessageW(&raw const msg);
        }
    }
    true
}

/// 叫醒那條執行緒（它的 [`pump`] 馬上回來）。
pub fn wake(thread_id: u32) -> bool {
    // SAFETY: 投一個沒有內容的訊息給那條執行緒
    unsafe { PostThreadMessageW(thread_id, WM_APP, WPARAM(0), LPARAM(0)) }.is_ok()
}

/// 叫那條執行緒結束（它的 [`pump`] 回 `false`）。
pub fn quit(thread_id: u32) {
    // SAFETY: 同上
    let _ = unsafe { PostThreadMessageW(thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
}

/// 系統的連按兩下間隔（毫秒；控制台的「滑鼠」設定）。
#[must_use]
pub fn double_click_ms() -> u32 {
    // SAFETY: 僅讀取系統設定
    unsafe { GetDoubleClickTime() }
}

/// 測試用：`ms` 毫秒後關掉這條執行緒上開著的選單（選單自己的迴圈也會分派計時器）。
/// 在叫出選單之前、同一條執行緒上呼叫。
pub fn close_menu_after(ms: u32) {
    unsafe extern "system" fn fire(
        _hwnd: windows::Win32::Foundation::HWND,
        _msg: u32,
        id: usize,
        _time: u32,
    ) {
        // SAFETY: 這條執行緒的計時器與選單
        unsafe {
            let _ = KillTimer(None, id);
            let _ = EndMenu();
        }
    }
    // SAFETY: 沒有視窗的計時器，回呼在這條執行緒的分派裡跑
    let _ = unsafe { SetTimer(None, 0, ms, Some(fire)) };
}
