//! 作業系統的顯示語言（Windows：`GetUserPreferredUILanguages`，BCP 47 的清單、照偏好順序；Qt 版用
//! `QLocale.system().uiLanguages()`）。唯讀，不改任何設定。

#![allow(unsafe_code)]

use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Globalization::{
    DATE_SHORTDATE, GetDateFormatEx, GetTimeFormatEx, GetUserPreferredUILanguages,
    MUI_LANGUAGE_NAME, TIME_NOSECONDS,
};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows::core::{HSTRING, PCWSTR, PWSTR};

/// 目前使用者偏好的顯示語言（例：`["zh-TW", "en-US"]`）；讀不到時是空的。
#[must_use]
pub fn ui_languages() -> Vec<String> {
    let mut count = 0u32;
    let mut len = 0u32;
    // SAFETY: 第一次只問需要的長度（緩衝區給 None）
    if unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, None, &mut len) }
        .is_err()
        || len == 0
    {
        return Vec::new();
    }
    let mut buf = vec![0u16; len as usize];
    // SAFETY: buf 有 len 個 u16，和上一步問到的長度一樣
    if unsafe {
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            Some(PWSTR(buf.as_mut_ptr())),
            &mut len,
        )
    }
    .is_err()
    {
        return Vec::new();
    }
    // 以 \0 分隔、兩個 \0 結尾
    buf.split(|&c| c == 0)
        .filter(|s| !s.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

/// 1970 起的秒數 → 本地時間（目前的時區）照 `locale`（例：`zh-TW`）的短日期＋不帶秒的時間（Qt 版
/// `QLocale.toString(..., ShortFormat)` 的對應；例：`2000/01/01 下午 12:00`）。轉不出來時 None。
#[must_use]
pub fn short_datetime(unix_secs: i64, locale: &str) -> Option<String> {
    // FILETIME：1601 起的 100 奈秒
    let ticks = u64::try_from(unix_secs.checked_add(11_644_473_600)?)
        .ok()?
        .checked_mul(10_000_000)?;
    let ft = FILETIME {
        dwLowDateTime: (ticks & 0xFFFF_FFFF) as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    // SAFETY：三個都是唯讀轉換的 Win32 函式，指標指向這裡的區域變數
    unsafe {
        FileTimeToSystemTime(&ft, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    let name = HSTRING::from(locale);
    let mut d = [0u16; 128];
    let mut t = [0u16; 128];
    // SAFETY：緩衝區是這裡的陣列，長度由切片帶進去；回傳值是寫了幾個字（含結尾的 0），0＝失敗
    let (nd, nt) = unsafe {
        (
            GetDateFormatEx(
                &name,
                DATE_SHORTDATE,
                Some(&local),
                PCWSTR::null(),
                Some(&mut d),
                PCWSTR::null(),
            ),
            GetTimeFormatEx(
                &name,
                TIME_NOSECONDS,
                Some(&local),
                PCWSTR::null(),
                Some(&mut t),
            ),
        )
    };
    if nd <= 1 || nt <= 1 {
        return None;
    }
    let date = String::from_utf16_lossy(&d[..usize::try_from(nd - 1).ok()?]);
    let time = String::from_utf16_lossy(&t[..usize::try_from(nt - 1).ok()?]);
    Some(format!("{date} {time}"))
}

/// 1970 起的秒數 → 本地時間（目前的時區）。
fn local_systemtime(unix_secs: i64) -> Option<SYSTEMTIME> {
    let ticks = u64::try_from(unix_secs.checked_add(11_644_473_600)?)
        .ok()?
        .checked_mul(10_000_000)?;
    let ft = FILETIME {
        dwLowDateTime: (ticks & 0xFFFF_FFFF) as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    // SAFETY：兩個都是唯讀轉換的 Win32 函式，指標指向這裡的區域變數
    unsafe {
        FileTimeToSystemTime(&ft, &mut utc).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
    }
    Some(local)
}

/// 1970 起的秒數 → 本地時間（目前的時區）的日期 `YYYY-MM-DD`（我的讀音表的「最後一次」；Qt 版 `astimezone().strftime`）。
#[must_use]
pub fn local_ymd(unix_secs: i64) -> Option<String> {
    let t = local_systemtime(unix_secs)?;
    Some(format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay))
}

/// 1970 起的秒數 → 本地時間的 `YYYY-MM-DD HH-MM`（時與分之間用「-」：會放進檔名，Windows 的檔名不能有「:」；
/// 播放器「＋」存成新清單的名稱，PV-467）。
#[must_use]
pub fn local_ymd_hm(unix_secs: i64) -> Option<String> {
    let t = local_systemtime(unix_secs)?;
    Some(format!(
        "{:04}-{:02}-{:02} {:02}-{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_ymd_is_a_date_near_utc() {
        // 世界協調時間的中午：任何時區（UTC−12～＋14）都還在當天或隔天
        let d = local_ymd(946_728_000).unwrap_or_default();
        assert!(d == "2000-01-01" || d == "2000-01-02", "{d}");
    }

    #[test]
    fn local_ymd_hm_has_no_colon_and_matches_the_date() {
        let s = local_ymd_hm(946_728_000).unwrap_or_default();
        // `YYYY-MM-DD HH-MM`：檔名用，沒有「:」；日期部分和 local_ymd 一樣
        assert_eq!(s.len(), 16, "{s}");
        assert!(!s.contains(':'), "{s}");
        assert_eq!(&s[..10], local_ymd(946_728_000).unwrap_or_default(), "{s}");
    }

    #[test]
    fn short_datetime_writes_the_year_in_three_locales() {
        for loc in ["zh-TW", "ja-JP", "en-US"] {
            // 2000-01-15 12:00（UTC）：哪個時區都還在同一年；短日期的年有的地區只寫兩位數
            let s = short_datetime(947_937_600, loc).expect("轉得出來");
            assert!(s.contains("2000") || s.contains("/00"), "{loc}：{s}");
            assert!(s.contains(':'), "{loc}：{s}");
        }
    }
}
