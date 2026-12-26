//! 行程的優先等級（大型編譯、測試在跑時桌面歌詞可能卡頓，因此提高桌面歌詞的優先權）。

#![allow(unsafe_code)]

use windows::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, GetCurrentProcess, SetPriorityClass,
};

/// 把目前的行程調成「高於標準」（`ABOVE_NORMAL_PRIORITY_CLASS`）：桌面歌詞要畫下一幀時排在一般的程式（編譯、測試、
/// 瀏覽器）前面。只高一級——不用「高」或「即時」，那會壓住系統的其他程式。回傳有沒有調成。
#[must_use]
pub fn raise_for_display() -> bool {
    // SAFETY: GetCurrentProcess 回傳目前行程的虛擬控制代碼（不必關閉）；SetPriorityClass 只改這個行程的排程等級
    unsafe { SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS).is_ok() }
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Threading::{
        ABOVE_NORMAL_PRIORITY_CLASS, GetCurrentProcess, GetPriorityClass, NORMAL_PRIORITY_CLASS,
        SetPriorityClass,
    };

    #[test]
    fn raises_one_step_and_reads_back() {
        assert!(super::raise_for_display());
        // SAFETY: 目前行程的虛擬控制代碼；讀完把測試行程改回標準，不影響其他測試
        let got = unsafe { GetPriorityClass(GetCurrentProcess()) };
        unsafe {
            let _ = SetPriorityClass(GetCurrentProcess(), NORMAL_PRIORITY_CLASS);
        }
        assert_eq!(got, ABOVE_NORMAL_PRIORITY_CLASS.0);
    }
}
