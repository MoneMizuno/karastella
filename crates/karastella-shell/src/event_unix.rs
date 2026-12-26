//! 作業系統的事件物件（Linux：`eventfd`）；介面和 Windows 版（`event.rs`）相同，多一個 [`OsEvent::clear`]。
//!
//! 畫面端用 `QSocketNotifier` 等它可以讀。設很多次只醒一次；醒來先 [`OsEvent::clear`]，再把佇列整個取完。
//! [`OsEvent::set`] 只是一個系統呼叫，不配置記憶體、不拿鎖，可以在音訊回呼裡呼叫。

#![allow(unsafe_code)]

use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

use crate::ShellError;

/// 一個沒有名稱、只有這個行程看得到的事件物件。
#[derive(Debug)]
pub struct OsEvent(OwnedFd);

impl OsEvent {
    pub fn new() -> Result<OsEvent, ShellError> {
        // SAFETY: 沒有指標參數；成功時回傳新的描述子，馬上交給 OwnedFd 管
        let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if fd < 0 {
            return Err(ShellError::Os(
                std::io::Error::last_os_error().raw_os_error().unwrap_or(-1),
            ));
        }
        // SAFETY: 剛建好的、沒有別人擁有
        Ok(OsEvent(unsafe { OwnedFd::from_raw_fd(fd) }))
    }

    /// 設起來（喚醒等它的人）。
    pub fn set(&self) {
        let one = 1_u64;
        // SAFETY: 描述子有效、緩衝區剛好 8 位元組；不會等（EFD_NONBLOCK）
        let _ = unsafe { libc::write(self.0.as_raw_fd(), (&raw const one).cast(), 8) };
    }

    /// 回到未設定。
    pub fn clear(&self) {
        let mut n = 0_u64;
        // SAFETY: 同上
        let _ = unsafe { libc::read(self.0.as_raw_fd(), (&raw mut n).cast(), 8) };
    }

    /// 給 `QSocketNotifier` 的描述子。在這個物件被釋放之前有效。
    #[must_use]
    pub fn handle(&self) -> isize {
        self.0.as_raw_fd() as isize
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn ready(e: &OsEvent) -> bool {
        let mut p = libc::pollfd {
            fd: e.0.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: 一個有效的 pollfd，不等
        unsafe { libc::poll(&raw mut p, 1, 0) == 1 }
    }

    #[test]
    fn set_wakes_once_until_cleared() {
        let e = OsEvent::new().unwrap();
        assert!(!ready(&e));
        e.set();
        e.set();
        assert!(ready(&e));
        e.clear();
        assert!(!ready(&e));
        // 沒有設也可以清
        e.clear();
        e.set();
        assert!(ready(&e));
    }
}
