//! 作業系統的事件物件：背景或音訊執行緒設起來，畫面端用 `QWinEventNotifier` 等它，
//! 主執行緒不用輪詢、也不開 Python 的等待執行緒。
//!
//! 自動重設：等的人醒來時就回到未設定；設很多次只醒一次（醒來後把佇列整個取完）。
//! [`OsEvent::set`] 只是一個系統呼叫，不配置記憶體、不拿鎖，可以在音訊回呼裡呼叫。

#![allow(unsafe_code)]

use std::ffi::c_void;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
use windows::core::PCWSTR;

use crate::ShellError;

/// 一個沒有名稱、只有這個行程看得到的事件物件。
#[derive(Debug)]
pub struct OsEvent {
    // HANDLE 本身不是 Send；存成整數，只在這個檔案裡轉回去
    handle: isize,
}

impl OsEvent {
    pub fn new() -> Result<OsEvent, ShellError> {
        // SAFETY: 參數都是預設（不繼承、自動重設、一開始未設定、沒有名稱）；回傳的 handle 由 Drop 關閉
        let h = unsafe { CreateEventW(None, false, false, PCWSTR::null()) }
            .map_err(|e| ShellError::Os(e.code().0))?;
        Ok(OsEvent {
            handle: h.0 as isize,
        })
    }

    /// 設起來（喚醒等它的人）。
    pub fn set(&self) {
        // SAFETY: handle 在 self 活著時有效；SetEvent 不會阻塞
        let _ = unsafe { SetEvent(HANDLE(self.handle as *mut c_void)) };
    }

    /// 回到未設定：Windows 的事件醒來時自己回去，這裡不必做事（和 Linux 版同一個介面）。
    pub fn clear(&self) {}

    /// 給 `QWinEventNotifier` 的 HANDLE（數值）。在這個物件被釋放之前有效。
    pub fn handle(&self) -> isize {
        self.handle
    }
}

impl Drop for OsEvent {
    fn drop(&mut self) {
        // SAFETY: 只關一次（Drop）
        unsafe {
            let _ = CloseHandle(HANDLE(self.handle as *mut c_void));
        }
    }
}

// SAFETY 的理由：事件物件的 handle 在行程內任何執行緒都能用，Windows 的事件 API 是執行緒安全的
unsafe impl Send for OsEvent {}
unsafe impl Sync for OsEvent {}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::WAIT_OBJECT_0;
    use windows::Win32::System::Threading::WaitForSingleObject;

    #[test]
    fn set_wakes_one_wait_and_resets() {
        let e = OsEvent::new().expect("event");
        let h = HANDLE(e.handle() as *mut c_void);
        // SAFETY: handle 有效
        assert_ne!(unsafe { WaitForSingleObject(h, 0) }, WAIT_OBJECT_0);
        e.set();
        e.set();
        assert_eq!(unsafe { WaitForSingleObject(h, 0) }, WAIT_OBJECT_0);
        // 自動重設：第二次等不到
        assert_ne!(unsafe { WaitForSingleObject(h, 0) }, WAIT_OBJECT_0);
    }
}
