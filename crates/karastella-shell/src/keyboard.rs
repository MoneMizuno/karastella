//! 鍵盤配置：字 → 實體鍵的掃描碼（studio-ui §4.4「打點鍵照實體鍵位」）。
//!
//! Slint 的按鍵事件只給字、不給掃描碼。打點鍵記的是實體鍵位（預設是 QWERTY 的 F、J 那兩個位置，掃描碼 0x21、0x24）；
//! 在 Dvorak 上那兩個位置打出 U、H。這裡照呼叫端執行緒**目前的鍵盤配置**把字反查回實體鍵：`VkKeyScanW`（字 → 虛擬鍵）
//! 再 `MapVirtualKeyW`（虛擬鍵 → 掃描碼）。只查、不改任何系統或使用者的設定。

#![allow(unsafe_code)]

use windows::Win32::UI::Input::KeyboardAndMouse::{
    MAPVK_VK_TO_CHAR, MAPVK_VK_TO_VSC, MapVirtualKeyW, VkKeyScanW,
};

/// 目前的鍵盤配置上打出 `c` 的實體鍵的掃描碼（set 1）；打不出來（要組字、配置裡沒有）時 None。
#[must_use]
pub fn scancode_of_char(c: char) -> Option<u32> {
    let ch = u16::try_from(u32::from(c)).ok()?;
    // SAFETY：兩個都是唯讀查表的 Win32 函式，參數是值
    let r = unsafe { VkKeyScanW(ch) };
    if r == -1 {
        return None;
    }
    let vk = u32::from(r.to_le_bytes()[0]);
    let sc = unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_VSC) };
    (sc != 0).then_some(sc)
}

/// 目前的鍵盤配置上，打出 `c` 的那個鍵不按 Shift 時的字（美式鍵盤：「<」→「,」、「{」→「[」、「A」→「A」）。
/// 快捷鍵寫的是鍵本來的字（「Shift+[」），按下去拿到的卻是「{」，要換回來才比得到。打不出來的字是 None。
#[must_use]
pub fn base_char(c: char) -> Option<char> {
    let ch = u16::try_from(u32::from(c)).ok()?;
    // SAFETY：兩個都是唯讀查表的 Win32 函式，參數是值
    let r = unsafe { VkKeyScanW(ch) };
    if r == -1 {
        return None;
    }
    let vk = u32::from(r.to_le_bytes()[0]);
    let got = unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_CHAR) };
    // 最高位元是死鍵的記號
    char::from_u32(got & 0x7FFF_FFFF).filter(|b| !b.is_control())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_base_character_of_a_key() {
        // 不假設這台的鍵盤配置：字母、數字的鍵本來就是自己；按 Shift 打出來的字換回來之後，再換一次還是同一個
        for c in ['a', 'Z', '7'] {
            assert_eq!(base_char(c), Some(c.to_ascii_uppercase()), "{c}");
        }
        for c in ['<', '{', '"', '!'] {
            if let Some(b) = base_char(c) {
                assert_eq!(base_char(b), Some(b), "{c} → {b}");
            }
        }
        assert_eq!(base_char('言'), None);
    }

    #[test]
    fn letters_map_to_some_physical_key() {
        // 不假設這台的鍵盤配置：只驗字母、數字、空白都查得到、而且是一般鍵的範圍
        for c in ['f', 'j', 'a', '1', ' '] {
            let sc = scancode_of_char(c).unwrap_or_else(|| panic!("{c} 查不到"));
            assert!((0x01..0x80).contains(&sc), "{c} → {sc:#x}");
        }
        assert_eq!(scancode_of_char(' '), Some(0x39));
        // 鍵盤上沒有的字
        assert_eq!(scancode_of_char('言'), None);
    }
}
