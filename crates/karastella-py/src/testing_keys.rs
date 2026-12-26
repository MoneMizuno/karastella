//! 按鍵注入（功能 `testing`；發行版不含）：量打點延遲用。
//!
//! 對視窗 `PostMessage` 帶掃描碼的 `WM_KEYDOWN`／`WM_KEYUP`（打點鍵看的是實體鍵位，所以要帶掃描碼），
//! 送出的時刻用播放器的時鐘記——和 Studio 量「變更集回來」用的是同一個時鐘。

use std::thread::JoinHandle;
use std::time::Duration;

use pyo3::prelude::*;

use crate::audio::Player;

#[pyclass(module = "karastella")]
pub struct KeyPoster {
    handle: Option<JoinHandle<Vec<u64>>>,
}

#[pymethods]
impl KeyPoster {
    /// 對視窗 `hwnd` 送 `count` 次（虛擬鍵 `vk`、掃描碼 `scan`；預設是 F 鍵：0x46、0x21），每次間隔 `lo_ms`～`hi_ms`
    /// 毫秒（`seed` 決定的固定序列），按下後 3 毫秒放開。
    #[staticmethod]
    #[pyo3(signature = (player, hwnd, count, lo_ms, hi_ms, seed, vk=0x46, scan=0x21))]
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        player: &Player,
        hwnd: usize,
        count: usize,
        lo_ms: u64,
        hi_ms: u64,
        seed: u64,
        vk: u16,
        scan: u16,
    ) -> Self {
        let tb = player.inner.time_base();
        let handle = std::thread::spawn(move || {
            let mut x = seed.max(1);
            let mut next = move || {
                // xorshift64：只要一個固定、可重現的間隔序列
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x
            };
            let span = hi_ms.saturating_sub(lo_ms) + 1;
            let mut sent = Vec::with_capacity(count);
            for _ in 0..count {
                std::thread::sleep(Duration::from_millis(lo_ms + next() % span));
                let t = tb.now_ns();
                if win::press(hwnd, vk, scan) {
                    sent.push(t);
                } else {
                    break;
                }
            }
            sent
        });
        Self {
            handle: Some(handle),
        }
    }

    /// 送完了沒有。
    pub fn done(&self) -> bool {
        self.handle.as_ref().is_none_or(|h| h.is_finished())
    }

    /// 等送完，回傳每次送出的時刻（等的時候放開 GIL）。
    pub fn join(&mut self, py: Python<'_>) -> Vec<u64> {
        let Some(h) = self.handle.take() else {
            return Vec::new();
        };
        py.detach(|| h.join().unwrap_or_default())
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_KEYDOWN, WM_KEYUP};

    /// 送一次按下與放開；送不出去（視窗已經關了）時回傳 false。
    pub fn press(hwnd: usize, vk: u16, scan: u16) -> bool {
        let down = 1 | (isize::try_from(u32::from(scan)).unwrap_or(0) << 16);
        let up = down | (1 << 30) | (1 << 31);
        let h = hwnd as *mut core::ffi::c_void;
        // SAFETY: PostMessageW 只把訊息放進那個視窗的佇列；視窗不存在時回傳 0，不會出錯。
        let ok = unsafe { PostMessageW(h, WM_KEYDOWN, usize::from(vk), down) } != 0;
        std::thread::sleep(std::time::Duration::from_millis(3));
        // SAFETY: 同上。
        unsafe { PostMessageW(h, WM_KEYUP, usize::from(vk), up) };
        ok
    }
}

#[cfg(not(windows))]
mod win {
    /// 其他平台不注入按鍵：一律回沒有送出。
    pub fn press(_hwnd: usize, _vk: u16, _scan: u16) -> bool {
        false
    }
}
