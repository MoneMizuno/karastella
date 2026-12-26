//! 螢幕：可用範圍（扣掉工作列）與識別。唯讀查詢（顯示組態、登錄檔裡螢幕的 EDID）。
//!
//! 座標是螢幕像素（程式宣告了每個螢幕各自的 DPI 時；winit 會宣告）。Rust 版桌面歌詞擺視窗用
//! （Qt 版用 `QScreen::availableGeometry`）。
//!
//! **識別**和 Qt 版一樣（Qt 版 `overlay.screen_id`）：「名稱｜型號｜序號」——名稱是系統的
//! 易記名稱（顯示組態的 `monitorFriendlyDeviceName`；沒有時用裝置名稱 `\\.\DISPLAYn`），型號與序號來自螢幕的 EDID
//! （型號＝描述區塊 0xFC，序號＝描述區塊 0xFF，沒有時用數字序號）。設定裡記的螢幕兩個版本通用。

#![allow(unsafe_code)]

use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME, DisplayConfigGetDeviceInfo,
    GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_BINARY, RegGetValueW};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::{BOOL, PCWSTR};

/// 一個螢幕。座標是螢幕像素。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Monitor {
    /// 裝置名稱（`\\.\DISPLAY1`）。
    pub device: String,
    pub name: String,
    pub model: String,
    pub serial: String,
    /// 整個螢幕與可用範圍（扣掉工作列）：（左, 上, 寬, 高）。
    pub area: (i64, i64, i64, i64),
    pub work: (i64, i64, i64, i64),
    pub primary: bool,
    /// 縮放（96＝100%、144＝150%）。
    pub dpi: u32,
}

impl Monitor {
    /// 縮放比例（1.5＝150%）：邏輯像素乘它是螢幕像素。
    #[must_use]
    pub fn scale(&self) -> f32 {
        self.dpi.max(1) as f32 / 96.0
    }

    /// 設定裡記螢幕用的識別（和 Qt 版 `screen_id` 一樣）。
    #[must_use]
    pub fn id(&self) -> String {
        format!("{}|{}|{}", self.name, self.model, self.serial)
    }
}

fn wstr(w: &[u16]) -> String {
    let n = w.iter().position(|c| *c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..n])
}

/// EDID 的型號（描述區塊 0xFC）與序號（0xFF；沒有時用數字序號）。
#[must_use]
pub fn edid_model_serial(edid: &[u8]) -> (String, String) {
    let mut model = String::new();
    let mut serial = String::new();
    for k in 0..4 {
        let b = 54 + k * 18;
        let Some(d) = edid.get(b..b + 18) else {
            break;
        };
        if d[0] == 0 && d[1] == 0 && d[2] == 0 {
            let text: String = d[5..18]
                .iter()
                .take_while(|c| **c != 0x0A && **c != 0)
                .map(|c| char::from(*c))
                .collect::<String>()
                .trim()
                .to_string();
            match d[3] {
                0xFC => model = text,
                0xFF => serial = text,
                _ => {}
            }
        }
    }
    if serial.is_empty()
        && let Some(n) = edid.get(12..16)
    {
        let v = u32::from_le_bytes([n[0], n[1], n[2], n[3]]);
        if v != 0 {
            serial = v.to_string();
        }
    }
    (model, serial)
}

/// 顯示組態：裝置名稱 → （易記名稱, 裝置路徑）。
fn display_names() -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let (mut np, mut nm) = (0u32, 0u32);
    // SAFETY: 兩個計數器是本機變數
    if unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) }.is_err() {
        return out;
    }
    let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
    let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
    // SAFETY: 陣列的大小照上一步回報的數量配好
    let r = unsafe {
        QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut np,
            paths.as_mut_ptr(),
            &mut nm,
            modes.as_mut_ptr(),
            None,
        )
    };
    if r.is_err() {
        return out;
    }
    for p in paths.iter().take(np as usize) {
        let mut src = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size: u32::try_from(std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>())
                    .unwrap_or(0),
                adapterId: p.sourceInfo.adapterId,
                id: p.sourceInfo.id,
            },
            ..Default::default()
        };
        let mut tgt = DISPLAYCONFIG_TARGET_DEVICE_NAME {
            header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                size: u32::try_from(std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>())
                    .unwrap_or(0),
                adapterId: p.targetInfo.adapterId,
                id: p.targetInfo.id,
            },
            ..Default::default()
        };
        // SAFETY: 兩個結構的 header 大小與種類都照實設好；唯讀
        let ok = unsafe {
            DisplayConfigGetDeviceInfo(&mut src.header) == 0
                && DisplayConfigGetDeviceInfo(&mut tgt.header) == 0
        };
        if ok {
            out.push((
                wstr(&src.viewGdiDeviceName),
                wstr(&tgt.monitorFriendlyDeviceName),
                wstr(&tgt.monitorDevicePath),
            ));
        }
    }
    out
}

/// 登錄檔裡這個螢幕的 EDID（裝置路徑 `\\?\DISPLAY#<硬體>#<實例>#{…}` → `HKLM\SYSTEM\CurrentControlSet\Enum\DISPLAY\<硬體>\<實例>\Device Parameters\EDID`；唯讀）。
fn edid_of(device_path: &str) -> Option<Vec<u8>> {
    let mut parts = device_path.trim_start_matches(r"\\?\").split('#');
    let (_, hw, inst) = (parts.next()?, parts.next()?, parts.next()?);
    let key: Vec<u16> =
        format!(r"SYSTEM\CurrentControlSet\Enum\DISPLAY\{hw}\{inst}\Device Parameters")
            .encode_utf16()
            .chain([0])
            .collect();
    let name: Vec<u16> = "EDID".encode_utf16().chain([0]).collect();
    let mut buf = vec![0u8; 512];
    let mut size = u32::try_from(buf.len()).ok()?;
    // SAFETY: buf 的大小照實給；唯讀
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if r.is_err() {
        return None;
    }
    buf.truncate(size as usize);
    Some(buf)
}

/// 系統列舉到的一個螢幕（還沒查名稱與型號）。
struct Found {
    device: String,
    area: RECT,
    work: RECT,
    primary: bool,
    dpi: u32,
}

unsafe extern "system" fn collect(h: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    // SAFETY: data 是 monitors 傳進來的 Vec 的指標，只在 EnumDisplayMonitors 期間用
    let v = unsafe { &mut *(data.0 as *mut Vec<Found>) };
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = u32::try_from(std::mem::size_of::<MONITORINFOEXW>()).unwrap_or(0);
    // SAFETY: mi 的 cbSize 照 MONITORINFOEXW 設好
    if unsafe { GetMonitorInfoW(h, std::ptr::from_mut(&mut mi).cast::<MONITORINFO>()) }.as_bool() {
        let (mut dpi, mut same) = (96, 96);
        // SAFETY: 兩個數字是本機變數
        if unsafe { GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dpi, &mut same) }.is_err() {
            dpi = 96;
        }
        v.push(Found {
            device: wstr(&mi.szDevice),
            area: mi.monitorInfo.rcMonitor,
            work: mi.monitorInfo.rcWork,
            primary: mi.monitorInfo.dwFlags & 1 == 1,
            dpi,
        });
    }
    BOOL(1)
}

/// 這一點（螢幕像素）所在的螢幕（不在任何螢幕上時 None；Qt 版 `screenAt`）。
#[must_use]
pub fn monitor_at(x: i64, y: i64) -> Option<Monitor> {
    monitors().into_iter().find(|m| {
        let (l, t, w, h) = m.area;
        x >= l && x < l + w && y >= t && y < t + h
    })
}

/// 這個識別的螢幕；找不到（或沒指定）時主螢幕。
#[must_use]
pub fn monitor_for(id: Option<&str>) -> Option<Monitor> {
    let ms = monitors();
    id.and_then(|want| ms.iter().find(|m| m.id() == want).cloned())
        .or_else(|| ms.into_iter().find(|m| m.primary))
}

/// 這個識別的螢幕的可用範圍；找不到（或沒指定）時用主螢幕（Qt 版 `target_screen`）。
#[must_use]
pub fn work_area_for(id: Option<&str>) -> Option<(i64, i64, i64, i64)> {
    let ms = monitors();
    id.and_then(|want| ms.iter().find(|m| m.id() == want))
        .or_else(|| ms.iter().find(|m| m.primary))
        .map(|m| m.work)
        .or_else(primary_work_area)
}

/// 所有螢幕（照系統列舉的順序）。
#[must_use]
pub fn monitors() -> Vec<Monitor> {
    let mut raw: Vec<Found> = Vec::new();
    // SAFETY: 回呼只在這個呼叫期間用 raw
    let _ = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM(std::ptr::from_mut(&mut raw) as isize),
        )
    };
    let names = display_names();
    let rect = |r: RECT| {
        (
            i64::from(r.left),
            i64::from(r.top),
            i64::from(r.right - r.left),
            i64::from(r.bottom - r.top),
        )
    };
    raw.into_iter()
        .map(|f| {
            let Found {
                device,
                area,
                work,
                primary,
                dpi,
            } = f;
            let (friendly, path) = names
                .iter()
                .find(|(d, _, _)| *d == device)
                .map(|(_, f, p)| (f.clone(), p.clone()))
                .unwrap_or_default();
            let (model, serial) = edid_of(&path)
                .map(|e| edid_model_serial(&e))
                .unwrap_or_default();
            Monitor {
                dpi,
                name: if friendly.is_empty() {
                    device.clone()
                } else {
                    friendly
                },
                device,
                model,
                serial,
                area: rect(area),
                work: rect(work),
                primary,
            }
        })
        .collect()
}

/// 主螢幕的可用範圍：（左, 上, 寬, 高）；查不到時 None。
#[must_use]
pub fn primary_work_area() -> Option<(i64, i64, i64, i64)> {
    let mut r = RECT::default();
    // SAFETY: r 是 RECT，SPI_GETWORKAREA 只寫入一個 RECT
    unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(std::ptr::from_mut(&mut r).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .ok()?;
    let (w, h) = (i64::from(r.right - r.left), i64::from(r.bottom - r.top));
    (w > 0 && h > 0).then_some((i64::from(r.left), i64::from(r.top), w, h))
}

#[cfg(test)]
mod tests {
    #[test]
    fn edid_descriptors_give_model_and_serial() {
        let mut e = vec![0u8; 128];
        e[12..16].copy_from_slice(&123_456u32.to_le_bytes());
        // 描述區塊 1：型號
        e[54..59].copy_from_slice(&[0, 0, 0, 0xFC, 0]);
        e[59..72].copy_from_slice(b"MYSCREEN\n    ");
        let (m, s) = super::edid_model_serial(&e);
        assert_eq!((m.as_str(), s.as_str()), ("MYSCREEN", "123456"));
        // 有 0xFF 的字串序號時用它
        e[72..77].copy_from_slice(&[0, 0, 0, 0xFF, 0]);
        e[77..90].copy_from_slice(b"SN0001\n      ");
        assert_eq!(super::edid_model_serial(&e).1, "SN0001");
        // 壞的（太短）不出錯
        assert_eq!(
            super::edid_model_serial(&[1, 2, 3]),
            (String::new(), String::new())
        );
    }

    #[test]
    fn there_is_a_primary_monitor() {
        let ms = super::monitors();
        assert!(ms.iter().any(|m| m.primary), "{ms:?}");
        for m in &ms {
            println!("螢幕：{}（{}）工作範圍 {:?}", m.id(), m.device, m.work);
            assert!(!m.name.is_empty() && m.work.2 > 0 && m.work.3 > 0, "{m:?}");
        }
    }

    #[test]
    fn the_primary_screen_has_a_work_area() {
        let (_, _, w, h) = super::primary_work_area().expect("查得到主螢幕的可用範圍");
        assert!(w >= 320 && h >= 200, "{w}x{h}");
    }
}
