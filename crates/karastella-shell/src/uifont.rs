//! 系統的介面字型（Windows：訊息方塊的字型，`SystemParametersInfoW(SPI_GETNONCLIENTMETRICS)` 的 `lfMessageFont`）。
//!
//! Qt 的預設字型就是它（Qt 版的桌面歌詞在字型清單是空的時用它），Rust 版要畫得和 Qt 版一樣時，空的清單也用它。
//! 唯讀查詢，不改任何系統設定。

#![allow(unsafe_code)]

use windows::Win32::UI::WindowsAndMessaging::{
    NONCLIENTMETRICSW, SPI_GETNONCLIENTMETRICS, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    SystemParametersInfoW,
};

/// 系統訊息字型的字型家族名；查不到時 None。
#[must_use]
pub fn message_font_family() -> Option<String> {
    let mut m = NONCLIENTMETRICSW {
        cbSize: u32::try_from(std::mem::size_of::<NONCLIENTMETRICSW>()).ok()?,
        ..Default::default()
    };
    // SAFETY: m 是大小正確的 NONCLIENTMETRICSW（cbSize 已設），只在這個呼叫期間借給系統寫入
    unsafe {
        SystemParametersInfoW(
            SPI_GETNONCLIENTMETRICS,
            m.cbSize,
            Some(std::ptr::from_mut(&mut m).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .ok()?;
    let face = &m.lfMessageFont.lfFaceName;
    let n = face.iter().position(|c| *c == 0).unwrap_or(face.len());
    let name = String::from_utf16_lossy(&face[..n]);
    (!name.trim().is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_message_font_has_a_name() {
        let name = super::message_font_family().expect("查得到系統的訊息字型");
        assert!(!name.is_empty() && name.len() < 64, "{name}");
    }
}
