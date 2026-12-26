//! 系統負載（桌面歌詞卡頓的除錯紀錄用）：大型編譯、測試在跑時桌面歌詞可能卡頓，
//! 紀錄要能直接對照同一秒的 CPU 與磁碟忙不忙、桌面歌詞自己的優先等級（`KARASTELLA_SYNC_TRACE` 開著時才量）。
//!
//! - CPU：`GetSystemTimes`（全系統的閒置／核心／使用者時間）與 `GetProcessTimes`（這個行程），兩次取樣相減。
//! - 磁碟：效能計數器 `\PhysicalDisk(_Total)\% Idle Time`，用英文名稱加（`PdhAddEnglishCounterW`；中文 Windows 的
//!   計數器名稱是翻譯過的）；忙碌＝100 − 閒置。拿不到時是 `None`，不影響其他兩個數。

#![allow(unsafe_code)]

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Performance::{
    PDH_FMT_COUNTERVALUE, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PdhAddEnglishCounterW,
    PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterValue, PdhOpenQueryW,
};
use windows::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, GetPriorityClass,
    GetProcessTimes, GetSystemTimes, HIGH_PRIORITY_CLASS, IDLE_PRIORITY_CLASS,
    NORMAL_PRIORITY_CLASS, REALTIME_PRIORITY_CLASS,
};
use windows::core::{PCWSTR, w};

/// 一段時間裡的負載（百分比）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Load {
    /// 全系統 CPU 忙碌（0～100）
    pub cpu: f64,
    /// 這個行程佔整台機器的 CPU（0～100；和工作管理員的算法一樣，所有核心合起來是 100）
    pub own: f64,
    /// 磁碟忙碌（所有實體磁碟合起來；0～100，計數器拿不到時 None）
    pub disk: Option<f64>,
}

fn ticks(f: FILETIME) -> u64 {
    (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime)
}

/// （閒置, 核心＋使用者）——核心時間本來就含閒置。
fn system_times() -> Option<(u64, u64)> {
    let (mut idle, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: 三個指標都指向這裡的區域變數
    unsafe {
        GetSystemTimes(
            Some(&raw mut idle),
            Some(&raw mut kernel),
            Some(&raw mut user),
        )
    }
    .ok()?;
    Some((ticks(idle), ticks(kernel) + ticks(user)))
}

fn process_times() -> Option<u64> {
    let mut t = [FILETIME::default(); 4];
    let [c, e, k, u] = &mut t;
    // SAFETY: 目前行程的虛擬控制代碼；四個指標都指向這裡的區域變數
    unsafe { GetProcessTimes(GetCurrentProcess(), c, e, k, u) }.ok()?;
    Some(ticks(t[2]) + ticks(t[3]))
}

/// 量負載：建立時取第一次樣，之後每次 [`LoadMeter::sample`] 回傳和上一次之間的負載。
pub struct LoadMeter {
    sys: Option<(u64, u64)>,
    own: Option<u64>,
    pdh: Option<(PDH_HQUERY, PDH_HCOUNTER)>,
}

impl LoadMeter {
    #[must_use]
    pub fn new() -> LoadMeter {
        LoadMeter {
            sys: system_times(),
            own: process_times(),
            pdh: open_disk_counter(),
        }
    }

    /// 和上一次取樣之間的負載（時間太短、系統沒走時 None）。
    pub fn sample(&mut self) -> Option<Load> {
        let (sys, own) = (system_times(), process_times());
        let prev = (self.sys, self.own);
        (self.sys, self.own) = (sys, own);
        let ((i0, t0), (i1, t1)) = (prev.0?, sys?);
        let total = t1.checked_sub(t0).filter(|&d| d > 0)? as f64;
        let idle = i1.saturating_sub(i0) as f64;
        let mine = own?.saturating_sub(prev.1?) as f64;
        Some(Load {
            cpu: (100.0 * (total - idle) / total).clamp(0.0, 100.0),
            own: (100.0 * mine / total).clamp(0.0, 100.0),
            disk: self.disk_busy(),
        })
    }

    fn disk_busy(&self) -> Option<f64> {
        let (q, c) = self.pdh?;
        let mut v = PDH_FMT_COUNTERVALUE::default();
        // SAFETY: q、c 是 open_disk_counter 開的、還沒關；v 是區域變數
        let ok = unsafe {
            PdhCollectQueryData(q) == 0
                && PdhGetFormattedCounterValue(c, PDH_FMT_DOUBLE, None, &raw mut v) == 0
        };
        // SAFETY: 要的是 PDH_FMT_DOUBLE，聯合體裡填的是 doubleValue
        ok.then(|| (100.0 - unsafe { v.Anonymous.doubleValue }).clamp(0.0, 100.0))
    }
}

impl Default for LoadMeter {
    fn default() -> Self {
        LoadMeter::new()
    }
}

impl Drop for LoadMeter {
    fn drop(&mut self) {
        if let Some((q, _)) = self.pdh.take() {
            // SAFETY: open_disk_counter 開的查詢，只關這一次（計數器跟著查詢一起關）
            unsafe {
                PdhCloseQuery(q);
            }
        }
    }
}

fn open_disk_counter() -> Option<(PDH_HQUERY, PDH_HCOUNTER)> {
    let mut q = PDH_HQUERY::default();
    let mut c = PDH_HCOUNTER::default();
    // SAFETY: 指標都指向這裡的區域變數；失敗時關掉已經開的查詢
    unsafe {
        if PdhOpenQueryW(PCWSTR::null(), 0, &raw mut q) != 0 {
            return None;
        }
        if PdhAddEnglishCounterW(q, w!("\\PhysicalDisk(_Total)\\% Idle Time"), 0, &raw mut c) != 0 {
            PdhCloseQuery(q);
            return None;
        }
        // 比率型的計數器要兩次取樣才有值：先取第一次
        PdhCollectQueryData(q);
    }
    Some((q, c))
}

/// 目前行程的優先等級（給人看的名稱）。
#[must_use]
pub fn priority_name() -> &'static str {
    // SAFETY: 目前行程的虛擬控制代碼
    let p = unsafe { GetPriorityClass(GetCurrentProcess()) };
    match p {
        x if x == IDLE_PRIORITY_CLASS.0 => "低",
        x if x == BELOW_NORMAL_PRIORITY_CLASS.0 => "低於標準",
        x if x == NORMAL_PRIORITY_CLASS.0 => "標準",
        x if x == ABOVE_NORMAL_PRIORITY_CLASS.0 => "高於標準",
        x if x == HIGH_PRIORITY_CLASS.0 => "高",
        x if x == REALTIME_PRIORITY_CLASS.0 => "即時",
        _ => "不明",
    }
}

#[cfg(test)]
mod tests {
    use super::{LoadMeter, priority_name};

    #[test]
    fn busy_loop_shows_up_as_own_cpu() {
        let mut m = LoadMeter::new();
        // 空轉 300 ms：這個行程至少吃了一個核心的一部分
        let end = std::time::Instant::now() + std::time::Duration::from_millis(300);
        let mut x = 0u64;
        while std::time::Instant::now() < end {
            x = std::hint::black_box(x.wrapping_add(1));
        }
        let l = m.sample().expect("量得到");
        assert!(l.own > 0.0 && l.own <= l.cpu + 1.0, "{l:?}");
        assert!((0.0..=100.0).contains(&l.cpu), "{l:?}");
        if let Some(d) = l.disk {
            assert!((0.0..=100.0).contains(&d), "{l:?}");
        }
    }

    #[test]
    fn priority_has_a_name() {
        assert_ne!(priority_name(), "不明");
    }
}
