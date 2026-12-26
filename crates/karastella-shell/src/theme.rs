//! 系統色（樣式包的 `system:window`、`system:text`、`system:highlight`；Qt 版 `skinpack.system_color` 用 Qt 的調色盤）。
//!
//! 照 Qt 在 Windows 上的調色盤（PV-130）：
//! - **深色模式**（`AppsUseLightTheme` = 0）：視窗 #1e1e1e、文字 #ffffff、反白＝系統的強調色（`DWM\AccentColor`）。
//!   實際比對過：Qt 給的是 #1e1e1e／#ffffff／#881798，和這裡讀到的一樣。
//! - **淺色模式**：Windows 的系統色（`GetSysColor`：視窗＝COLOR_BTNFACE、文字＝COLOR_WINDOWTEXT、反白＝COLOR_HIGHLIGHT）。
//!   淺色這一半尚未和 Qt 比對。
//!
//! - **高對比**（`SPI_GETHIGHCONTRAST`）：一律用 Windows 的系統色（高對比主題改的就是它們）。
//!
//! 唯讀查詢（登錄檔僅讀取目前使用者的兩個值）。

#![allow(unsafe_code)]

use windows::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT,
    GetSysColor,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::w;

/// 系統色（`#rrggbb`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemColors {
    pub window: String,
    pub text: String,
    pub highlight: String,
    /// 寫在 `highlight` 底色上的字
    pub highlighted: String,
}

fn dword(key: windows::core::PCWSTR, name: windows::core::PCWSTR) -> Option<u32> {
    let mut v: u32 = 0;
    let mut size = u32::try_from(std::mem::size_of::<u32>()).ok()?;
    // SAFETY: v 是 4 位元組的 DWORD，size 是它的大小；僅讀取目前使用者的值
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            RRF_RT_REG_DWORD,
            None,
            Some(std::ptr::from_mut(&mut v).cast()),
            Some(&mut size),
        )
    };
    r.is_ok().then_some(v)
}

/// `0x00BBGGRR`（COLORREF、DWM 的 ABGR 也是這個順序）→ `#rrggbb`。
fn hex(bgr: u32) -> String {
    format!(
        "#{:02x}{:02x}{:02x}",
        bgr & 0xff,
        (bgr >> 8) & 0xff,
        (bgr >> 16) & 0xff
    )
}

/// 現在是不是深色模式（讀不到時當淺色）。
#[must_use]
pub fn dark_mode() -> bool {
    dword(
        w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
        w!("AppsUseLightTheme"),
    ) == Some(0)
}

/// 工作列（與系統匣）是不是淺色：Windows 11 看 `SystemUsesLightTheme`，不是程式的淺色／深色（讀不到時當深色，
/// Windows 11 的預設；Qt 版 `icons._taskbar_is_light`，PV-119）。
#[must_use]
pub fn taskbar_light() -> bool {
    dword(
        w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
        w!("SystemUsesLightTheme"),
    ) == Some(1)
}

/// 系統開了高對比主題沒（`SPI_GETHIGHCONTRAST`；讀不到時當沒開）。
#[must_use]
pub fn high_contrast() -> bool {
    let mut hc = HIGHCONTRASTW {
        cbSize: u32::try_from(std::mem::size_of::<HIGHCONTRASTW>()).unwrap_or(0),
        ..Default::default()
    };
    // SAFETY: hc 是大小正確的 HIGHCONTRASTW（cbSize 已設），只在這個呼叫期間借給系統寫入
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cbSize,
            Some(std::ptr::from_mut(&mut hc).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok();
    ok && (hc.dwFlags & HCF_HIGHCONTRASTON) == HCF_HIGHCONTRASTON
}

/// 高對比時用的三個色：文字、反白、視窗（高對比主題改的就是 Windows 的系統色）。
#[must_use]
pub fn contrast_colors() -> SystemColors {
    // SAFETY: GetSysColor 僅讀取系統設定
    let sys = |i| hex(unsafe { GetSysColor(i) });
    SystemColors {
        window: sys(COLOR_WINDOW),
        text: sys(COLOR_WINDOWTEXT),
        highlight: sys(COLOR_HIGHLIGHT),
        highlighted: sys(COLOR_HIGHLIGHTTEXT),
    }
}

/// 現在的系統色。
#[must_use]
pub fn system_colors() -> SystemColors {
    // SAFETY: GetSysColor 僅讀取系統設定
    let sys = |i| hex(unsafe { GetSysColor(i) });
    if high_contrast() {
        return contrast_colors();
    }
    if dark_mode() {
        let accent = dword(w!(r"Software\Microsoft\Windows\DWM"), w!("AccentColor"))
            .map_or_else(|| sys(COLOR_HIGHLIGHT), hex);
        SystemColors {
            window: "#1e1e1e".into(),
            text: "#ffffff".into(),
            highlight: accent,
            highlighted: "#ffffff".into(),
        }
    } else {
        SystemColors {
            window: sys(COLOR_BTNFACE),
            text: sys(COLOR_WINDOWTEXT),
            highlight: sys(COLOR_HIGHLIGHT),
            highlighted: sys(COLOR_HIGHLIGHTTEXT),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn colors_are_hex() {
        let c = super::system_colors();
        for v in [&c.window, &c.text, &c.highlight] {
            assert!(v.len() == 7 && v.starts_with('#'), "{v}");
        }
    }

    #[test]
    fn high_contrast_can_be_read() {
        // 這台沒開高對比（只確認查得到、不會出錯）
        let _ = super::high_contrast();
        let c = super::contrast_colors();
        assert!(c.text.starts_with('#') && c.text.len() == 7);
    }

    #[test]
    fn bgr_to_hex() {
        assert_eq!(super::hex(0x0098_1788), "#881798");
    }
}
