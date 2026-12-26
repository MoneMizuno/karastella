//! 視窗的小工具（Rust 版畫面用；視窗代號照 winit 給的 HWND）。
//!
//! - [`fix_layered`]：分層視窗（滑鼠穿透會加上 `WS_EX_LAYERED`）在屬性沒設過時 Windows 不畫它——一開始隱藏、之後才叫出來的
//!   桌面歌詞就是這樣（叫出來看不到，切互動模式才出現）。沒設過時補設一次（和一開始就顯示的視窗相同）。
//! - [`bring_to_front`]：叫出來的視窗拉到最前（Windows 會擋背景程式搶前景：先暫時設成最上層再取消，再要求前景與焦點）。
//! - [`Shield`]：系統的訊息框、檔案對話框開著時，程式其他的視窗也先不能操作。
//! - [`skip_next_alt_menu`]：按著 Alt 捲過滾輪之後，放開 Alt 不跳進選單列。
//! - [`set_owner`]、[`flash_caption`]、[`work_area_of`]：對話框照系統的慣例——掛在主視窗上、按了被擋住的視窗時閃一下、開在看得到的地方。

#![allow(unsafe_code)]

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, EnumThreadWindows, GWL_EXSTYLE, GetLayeredWindowAttributes,
    GetWindowLongPtrW, HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, IsWindow, IsWindowVisible,
    LAYERED_WINDOW_ATTRIBUTES_FLAGS, SW_RESTORE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW,
    SetForegroundWindow, SetLayeredWindowAttributes, SetWindowPos, ShowWindow, WS_EX_LAYERED,
};

fn hwnd(h: isize) -> HWND {
    HWND(h as *mut core::ffi::c_void)
}

/// 活著的時候，這個執行緒其他看得見的視窗都不能操作；放掉就恢復。
///
/// 系統只停用對話框的擁有者那一個。尋找、批次那種不擋主視窗的視窗開著時，擁有者是它，主視窗照樣收得到點擊——
/// 對話框關掉之後那些點擊才一次生效，可能改到剛換上的文件。
#[derive(Debug, Default)]
pub struct Shield(Vec<isize>);

impl Shield {
    /// `owner`＝對話框的擁有者（系統自己會停用、恢復它；沒有時 0）。
    #[must_use]
    pub fn new(owner: isize) -> Shield {
        unsafe extern "system" fn each(h: HWND, data: LPARAM) -> windows::core::BOOL {
            // SAFETY: `data` 是下面那個 Vec 的位址，列舉在這次呼叫裡做完
            unsafe {
                if IsWindowVisible(h).as_bool() && IsWindowEnabled(h).as_bool() {
                    (*(data.0 as *mut Vec<isize>)).push(h.0 as isize);
                }
            }
            windows::core::BOOL(1)
        }
        let mut found: Vec<isize> = Vec::new();
        // SAFETY: 只列舉、停用自己這個執行緒的視窗
        unsafe {
            let _ = EnumThreadWindows(
                GetCurrentThreadId(),
                Some(each),
                LPARAM(&raw mut found as isize),
            );
            found.retain(|h| *h != owner);
            for h in &found {
                let _ = EnableWindow(hwnd(*h), false);
            }
        }
        Shield(found)
    }
}

impl Drop for Shield {
    fn drop(&mut self) {
        for h in &self.0 {
            // SAFETY: 期間關掉的視窗略過
            unsafe {
                if IsWindow(Some(hwnd(*h))).as_bool() {
                    let _ = EnableWindow(hwnd(*h), true);
                }
            }
        }
    }
}

/// 分層視窗而屬性沒設過：補設（不透明、不用色鍵）。回傳有沒有補。
pub fn fix_layered(h: isize) -> bool {
    let w = hwnd(h);
    // SAFETY: 僅讀取與設定自己程式的視窗樣式與屬性
    unsafe {
        let ex = GetWindowLongPtrW(w, GWL_EXSTYLE);
        if ex & (WS_EX_LAYERED.0 as isize) == 0 {
            return false;
        }
        let mut key = COLORREF(0);
        let mut alpha = 0u8;
        let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
        if GetLayeredWindowAttributes(
            w,
            Some(&raw mut key),
            Some(&raw mut alpha),
            Some(&raw mut flags),
        )
        .is_ok()
        {
            return false;
        }
        SetLayeredWindowAttributes(w, COLORREF(0), 255, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0)).is_ok()
    }
}

/// 拉到最前並要求前景（縮到最小的先還原）。
pub fn bring_to_front(h: isize) {
    let w = hwnd(h);
    // SAFETY: 自己程式的視窗
    unsafe {
        if IsIconic(w).as_bool() {
            let _ = ShowWindow(w, SW_RESTORE);
        }
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW;
        let _ = SetWindowPos(w, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
        let _ = SetWindowPos(w, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags);
        let _ = BringWindowToTop(w);
        let _ = SetForegroundWindow(w);
    }
}

/// 對話框掛在主視窗上：一直在它上面、跟著它縮到最小（同 Qt 版對話框的父視窗；`GWLP_HWNDPARENT` 設的是擁有者，不是子視窗）。
pub fn set_owner(dialog: isize, owner: isize) {
    use windows::Win32::UI::WindowsAndMessaging::{GWLP_HWNDPARENT, SetWindowLongPtrW};
    if dialog == owner {
        return;
    }
    // SAFETY: 兩個都是自己程式、同一個執行緒的視窗
    unsafe {
        SetWindowLongPtrW(hwnd(dialog), GWLP_HWNDPARENT, owner);
    }
}

/// 擁有者視窗（測試用；沒有時是 0）。
#[must_use]
pub fn owner_of(h: isize) -> isize {
    use windows::Win32::UI::WindowsAndMessaging::GWLP_HWNDPARENT;
    // SAFETY: 只讀取
    unsafe { GetWindowLongPtrW(hwnd(h), GWLP_HWNDPARENT) }
}

/// 標題列閃幾下（Windows 對話框的慣例：按了被它擋住的視窗時）。
pub fn flash_caption(h: isize) {
    use windows::Win32::UI::WindowsAndMessaging::{FLASHW_CAPTION, FLASHWINFO, FlashWindowEx};
    let info = FLASHWINFO {
        cbSize: u32::try_from(std::mem::size_of::<FLASHWINFO>()).unwrap_or(0),
        hwnd: hwnd(h),
        dwFlags: FLASHW_CAPTION,
        uCount: 5,
        dwTimeout: 60,
    };
    // SAFETY: 結構的大小照實填；只影響自己視窗的標題列
    unsafe {
        let _ = FlashWindowEx(&raw const info);
    }
}

/// 視窗所在的螢幕扣掉工作列的範圍：（左, 上, 寬, 高），螢幕像素。
#[must_use]
pub fn work_area_of(h: isize) -> Option<(i32, i32, i32, i32)> {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    let mut info = MONITORINFO {
        cbSize: u32::try_from(std::mem::size_of::<MONITORINFO>()).unwrap_or(0),
        ..Default::default()
    };
    // SAFETY: 唯讀查詢；結構的大小照實填
    let ok = unsafe {
        GetMonitorInfoW(
            MonitorFromWindow(hwnd(h), MONITOR_DEFAULTTONEAREST),
            &raw mut info,
        )
    };
    let r = info.rcWork;
    ok.as_bool()
        .then(|| (r.left, r.top, r.right - r.left, r.bottom - r.top))
}

/// 現在的本地時間「時:分:秒」（24 小時制；Qt 版 `time.strftime("%H:%M:%S")`）。取不到時是空字串。
#[must_use]
pub fn local_hms() -> String {
    use windows::Win32::Globalization::{GetTimeFormatEx, TIME_FORCE24HOURFORMAT};
    let mut buf = [0u16; 32];
    // SAFETY: 地區給空的（使用者預設）、時間給空的（現在的本地時間）；格式是靜態的字串；緩衝區由這裡提供
    let n = unsafe {
        GetTimeFormatEx(
            windows::core::PCWSTR::null(),
            TIME_FORCE24HOURFORMAT,
            None,
            windows::core::w!("HH':'mm':'ss"),
            Some(&mut buf),
        )
    };
    match usize::try_from(n) {
        Ok(n) if n > 1 => String::from_utf16_lossy(&buf[..n - 1]),
        _ => String::new(),
    }
}

/// 測試用：送一則「縮放改變」給這個視窗（和 Windows 在視窗拖到縮放不同的螢幕時送的一樣：新的 DPI 與建議的位置大小——
/// 左上角不動、大小照 DPI 的比例換算）。`from_dpi`：目前的 DPI。同步送（建議的矩形在這個行程裡）。
pub fn simulate_dpi_change(hwnd: isize, from_dpi: u32, to_dpi: u32) {
    use windows::Win32::Foundation::{LPARAM, RECT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, SendMessageW, WM_DPICHANGED};
    let h = HWND(hwnd as *mut core::ffi::c_void);
    let mut r = RECT::default();
    // SAFETY: 視窗代號由 winit 給、還在；矩形是這裡的區域變數，SendMessageW 同步，回來之前都有效
    unsafe {
        if GetWindowRect(h, &raw mut r).is_err() || from_dpi == 0 {
            return;
        }
        let k = f64::from(to_dpi) / f64::from(from_dpi);
        let w = (f64::from(r.right - r.left) * k).round() as i32;
        let hh = (f64::from(r.bottom - r.top) * k).round() as i32;
        let mut s = RECT {
            left: r.left,
            top: r.top,
            right: r.left + w,
            bottom: r.top + hh,
        };
        let dpi = (to_dpi & 0xFFFF) | ((to_dpi & 0xFFFF) << 16);
        SendMessageW(
            h,
            WM_DPICHANGED,
            Some(WPARAM(dpi as usize)),
            Some(LPARAM(&raw mut s as isize)),
        );
    }
}

/// 按著 Alt 捲過滾輪：這一次放開 Alt 不跳進選單列。系統只看得到「按了 Alt、放開」，會當成要用鍵盤操作選單。
/// Alt 沒有按著時不做事（不然會吃掉下一次真的要開選單的）。
pub fn skip_next_alt_menu(h: isize) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_MENU};
    // SAFETY: 只查鍵盤狀態
    if unsafe { GetKeyState(i32::from(VK_MENU.0)) } < 0 {
        watch_alt(h);
    }
}

fn watch_alt(h: isize) {
    // SAFETY: 視窗是這條執行緒自己的；同一個程序與編號重掛只更新，不會疊兩層
    unsafe {
        let _ = windows::Win32::UI::Shell::SetWindowSubclass(hwnd(h), Some(no_alt_menu), ALT_ID, 0);
    }
}

const ALT_ID: usize = 0x4B53_0001;

/// 等到放開 Alt（或視窗沒了）就拿掉自己；中間「只按 Alt 開選單」的那一則不往下送。
unsafe extern "system" fn no_alt_menu(
    h: HWND,
    msg: u32,
    w: windows::Win32::Foundation::WPARAM,
    l: LPARAM,
    id: usize,
    _data: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_MENU;
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        SC_KEYMENU, WM_KEYUP, WM_NCDESTROY, WM_SYSCOMMAND, WM_SYSKEYUP,
    };
    // SAFETY: 參數照原樣往下送；拿掉的是自己掛的那一層
    unsafe {
        if msg == WM_SYSCOMMAND && w.0 & 0xFFF0 == SC_KEYMENU as usize && l.0 == 0 {
            return windows::Win32::Foundation::LRESULT(0);
        }
        let r = DefSubclassProc(h, msg, w, l);
        let released = matches!(msg, WM_KEYUP | WM_SYSKEYUP) && w.0 == usize::from(VK_MENU.0);
        if released || msg == WM_NCDESTROY {
            let _ = RemoveWindowSubclass(h, Some(no_alt_menu), id);
        }
        r
    }
}

/// 選單列佔掉視窗內容區多高（實體像素；換成兩行時照實算，沒有選單列是 0）。
#[must_use]
pub fn menu_height(h: isize) -> i32 {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetMenu, GetMenuBarInfo, MENUBARINFO, OBJID_MENU,
    };
    let mut info = MENUBARINFO {
        cbSize: u32::try_from(size_of::<MENUBARINFO>()).unwrap_or(0),
        ..Default::default()
    };
    // SAFETY: 唯讀查詢；`info` 是自己的、大小照實填
    unsafe {
        if GetMenu(hwnd(h)).is_invalid()
            || GetMenuBarInfo(hwnd(h), OBJID_MENU, 0, &raw mut info).is_err()
        {
            return 0;
        }
    }
    // 選單列下面還有 1 px 的線，也算在內容區外面
    info.rcBar.bottom - info.rcBar.top + 1
}

/// 測試用：過 `ms` 毫秒之後對視窗送 `WM_CANCELMODE`（交給 `DefWindowProc` 時會結束它開著的選單）。原生的右鍵選單開著時
/// 呼叫端的執行緒停在選單自己的迴圈裡，畫面的計時器不跑、測試沒辦法自己按 Esc，所以從另一條執行緒排一則訊息進去。
pub fn cancel_mode_later(hwnd: isize, ms: u64) {
    std::thread::spawn(move || {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CANCELMODE};
        std::thread::sleep(std::time::Duration::from_millis(ms));
        // SAFETY: PostMessageW 只是把一則沒有指標參數的訊息排進視窗的佇列；視窗已經不在時回錯，忽略
        unsafe {
            let _ = PostMessageW(
                Some(HWND(hwnd as *mut core::ffi::c_void)),
                WM_CANCELMODE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    });
}

/// 從已經在系統匣的圖示跳一則通知（`hwnd`：擁有圖示的視窗）。標題最多 63、內文最多 255 個字元，超過截斷。
/// 成功回 true；圖示不在、系統不收時 false。
pub fn tray_balloon(hwnd: isize, title: &str, text: &str, warning: bool) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::Shell::{
        NIF_INFO, NIIF_INFO, NIIF_WARNING, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW,
    };
    fn put<const N: usize>(to: &mut [u16; N], s: &str) {
        // 放不下時截斷（留一個結尾的 0；不切開代理對）
        let mut i = 0;
        for c in s.chars() {
            let mut b = [0u16; 2];
            let u = c.encode_utf16(&mut b);
            if i + u.len() >= N {
                break;
            }
            to[i..i + u.len()].copy_from_slice(u);
            i += u.len();
        }
    }
    let mut d = NOTIFYICONDATAW {
        cbSize: u32::try_from(std::mem::size_of::<NOTIFYICONDATAW>()).unwrap_or(0),
        hWnd: HWND(hwnd as *mut _),
        uFlags: NIF_INFO,
        dwInfoFlags: if warning { NIIF_WARNING } else { NIIF_INFO },
        ..Default::default()
    };
    put(&mut d.szInfoTitle, title);
    put(&mut d.szInfo, text);
    // 圖示的編號由系統匣的程式庫從小的數字發；對不上的那幾個系統會回失敗、不影響別的
    (0..8).any(|id| {
        d.uID = id;
        // SAFETY: 結構的大小照實填、字串以 0 結尾；只改自己視窗的圖示
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) }.as_bool()
    })
}

/// 用關聯的程式打開 foobar2000 的外掛套件檔（`.fb2k-component`；由 foobar2000 自己安裝、在它的視窗裡確認）。
/// 其他副檔名一律不開。回傳有沒有開起來。
pub fn open_component(path: &std::path::Path) -> bool {
    open_known(path, "fb2k-component")
}

/// 用瀏覽器打開使用手冊的網頁（程式資料夾的 `manual/<語言>.html`）。其他副檔名一律不開。回傳有沒有開起來。
pub fn open_page(path: &std::path::Path) -> bool {
    open_known(path, "html")
}

/// 用關聯的程式打開一個檔；副檔名要是 `ext`、檔案要真的在。
fn open_known(path: &std::path::Path, ext: &str) -> bool {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, PCWSTR, w};
    let known = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ext));
    if !known || !path.is_file() {
        return false;
    }
    let p = HSTRING::from(path.as_os_str());
    // SAFETY: 字串在呼叫期間都有效；沒有父視窗；副檔名剛檢查過
    let r = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &p,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // 32 以下是錯誤（系統的慣例；沒有關聯的程式也是）
    r.0 as usize > 32
}

/// 用檔案總管打開資料夾（「開啟所在資料夾」，lyrics-ui §9.2）：只打開、不寫入任何檔案；給的是檔案就取上一層，
/// 確認是資料夾才開（不會執行檔案）。回傳有沒有開起來。
pub fn open_folder(path: &std::path::Path) -> bool {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, PCWSTR, w};
    let target = if path.is_dir() {
        path
    } else {
        match path.parent() {
            Some(p) => p,
            None => return false,
        }
    };
    if !target.is_dir() {
        return false;
    }
    let p = HSTRING::from(target.as_os_str());
    // SAFETY: 字串在呼叫期間都有效；沒有父視窗；動詞是「瀏覽」（只對資料夾有意義、不會執行檔案）
    let r = unsafe {
        ShellExecuteW(
            None,
            w!("explore"),
            &p,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // 回傳值大於 32 是成功（ShellExecuteW 的慣例）
    r.0 as isize > 32
}

/// 把一段文字放進剪貼簿（「複製路徑」；Unicode 文字）。回傳有沒有放進去。
pub fn set_clipboard_text(text: &str) -> bool {
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::Win32::System::Ole::CF_UNICODETEXT;
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * 2;
    // SAFETY: 配置的記憶體大小照字數算、鎖住後只寫這麼多；交給剪貼簿之後由系統擁有（不再釋放），
    // 交不出去才自己釋放；剪貼簿打開後一定關上
    unsafe {
        if OpenClipboard(None).is_err() {
            return false;
        }
        let ok = (|| {
            EmptyClipboard().ok()?;
            let h: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, bytes).ok()?;
            let p = GlobalLock(h);
            if p.is_null() {
                let _ = GlobalFree(Some(h));
                return None;
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), p.cast::<u16>(), wide.len());
            let _ = GlobalUnlock(h);
            if SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(h.0))).is_err() {
                let _ = GlobalFree(Some(h));
                return None;
            }
            Some(())
        })()
        .is_some();
        let _ = CloseClipboard();
        ok
    }
}

/// 自訂格式在剪貼簿上的編號：名稱就是 MIME 型別本身。Qt 6 的 `QMimeData.setData` 也這樣註冊（`application/…`、`text/…`
/// 之類的型別不另外包裝），兩個程式用同一個名稱才能互貼。
fn clip_format(mime: &str) -> u32 {
    use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
    use windows::core::HSTRING;
    let name = HSTRING::from(mime);
    // SAFETY: 字串在呼叫期間有效
    unsafe { RegisterClipboardFormatW(&name) }
}

/// 剪貼簿放一份：Unicode 文字＋幾份自訂格式（MIME 型別, 位元組；和 Qt 版 `QMimeData.setData` 同一個格式名稱）。
/// 寫完讀回第一份自訂格式確認是這一份，不是就重試（共 3 次、每次隔 50 ms；Qt 版 clipboard._put 的做法）。成功回 true。
pub fn set_clipboard(text: &str, extra: &[(&str, &[u8])]) -> bool {
    for k in 0..3 {
        if put_clipboard(text, extra)
            && extra
                .first()
                .is_none_or(|(m, d)| get_clipboard_bytes(m).as_deref() == Some(*d))
        {
            return true;
        }
        if k < 2 {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    false
}

fn put_clipboard(text: &str, extra: &[(&str, &[u8])]) -> bool {
    use windows::Win32::Foundation::{GlobalFree, HANDLE};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::Win32::System::Ole::CF_UNICODETEXT;
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    // （格式, 位元組）
    let mut items: Vec<(u32, Vec<u8>)> = vec![(
        u32::from(CF_UNICODETEXT.0),
        wide.iter().flat_map(|c| c.to_le_bytes()).collect(),
    )];
    for (mime, data) in extra {
        items.push((clip_format(mime), data.to_vec()));
    }
    // SAFETY: 每份記憶體照位元組數配置、鎖住後只寫這麼多；交給剪貼簿之後由系統擁有，交不出去才自己釋放；剪貼簿打開後一定關上
    unsafe {
        if OpenClipboard(None).is_err() {
            return false;
        }
        let ok = EmptyClipboard().is_ok()
            && items.iter().all(|(fmt, bytes)| {
                let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)) else {
                    return false;
                };
                let p = GlobalLock(h);
                if p.is_null() {
                    let _ = GlobalFree(Some(h));
                    return false;
                }
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), p.cast::<u8>(), bytes.len());
                let _ = GlobalUnlock(h);
                if SetClipboardData(*fmt, Some(HANDLE(h.0))).is_err() {
                    let _ = GlobalFree(Some(h));
                    return false;
                }
                true
            });
        let _ = CloseClipboard();
        ok
    }
}

/// 讀剪貼簿的一份自訂格式（MIME 型別；Qt 版放的也讀得到）。沒有時 None。尾端的 0 拿掉（系統配置的大小可能多幾個位元組）。
#[must_use]
pub fn get_clipboard_bytes(mime: &str) -> Option<Vec<u8>> {
    read_clipboard(clip_format(mime)).map(|mut v| {
        while v.last() == Some(&0) {
            v.pop();
        }
        v
    })
}

/// 讀剪貼簿的 Unicode 文字。沒有時 None。
#[must_use]
pub fn get_clipboard_text() -> Option<String> {
    use windows::Win32::System::Ole::CF_UNICODETEXT;
    let raw = read_clipboard(u32::from(CF_UNICODETEXT.0))?;
    let wide: Vec<u16> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .take_while(|&c| c != 0)
        .collect();
    Some(String::from_utf16_lossy(&wide))
}

fn read_clipboard(fmt: u32) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    };
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    // SAFETY: 剪貼簿打開後一定關上；資料照 GlobalSize 的大小讀、讀完解鎖；資料由剪貼簿擁有，不釋放
    unsafe {
        if IsClipboardFormatAvailable(fmt).is_err() || OpenClipboard(None).is_err() {
            return None;
        }
        let out = GetClipboardData(fmt).ok().and_then(|h| {
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g);
            if p.is_null() {
                return None;
            }
            let n = GlobalSize(g);
            let v = std::slice::from_raw_parts(p.cast::<u8>(), n).to_vec();
            let _ = GlobalUnlock(g);
            Some(v)
        });
        let _ = CloseClipboard();
        out
    }
}

/// 滑鼠左鍵現在是不是按著（左右手互換的設定也照實際按的那一個）。在視窗外面放開時程式收不到事件，用它收尾。
#[must_use]
pub fn left_button_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON};
    // SAFETY：兩個都只查狀態，參數是值
    unsafe {
        let key = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
            VK_RBUTTON
        } else {
            VK_LBUTTON
        };
        GetAsyncKeyState(i32::from(key.0)) < 0
    }
}

/// 工作列在不在（系統匣圖示放得上去；檔案總管重新啟動的那幾秒沒有。和 Qt 的 `isSystemTrayAvailable` 同樣的看法）。
#[must_use]
pub fn tray_available() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
    use windows::core::{PCWSTR, w};
    // SAFETY: 只用固定的類別名稱找視窗
    unsafe { FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) }.is_ok()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
    };
    use windows::core::w;

    /// 看得見、但在螢幕外面的小視窗（不搶焦點、不上工作列）。
    fn window() -> HWND {
        // SAFETY: 系統內建的視窗類別，測試結束前自己關掉
        unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("STATIC"),
                w!(""),
                WS_POPUP | WS_VISIBLE,
                -32000,
                -32000,
                1,
                1,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        }
    }

    fn on(h: HWND) -> bool {
        // SAFETY: 只查詢
        unsafe { IsWindowEnabled(h).as_bool() }
    }

    /// 按著 Alt 捲過滾輪之後：放開 Alt 那一次不開選單、之後照常；帶字母的（Alt＋F）與別的指令不受影響。
    #[test]
    fn only_the_next_bare_alt_is_kept_out_of_the_menu() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use windows::Win32::Foundation::{LRESULT, WPARAM};
        use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
        use windows::Win32::UI::WindowsAndMessaging::{
            SC_KEYMENU, SendMessageW, WM_SYSCOMMAND, WM_SYSKEYUP,
        };
        static MENUS: AtomicUsize = AtomicUsize::new(0);
        /// 數得到幾次「用鍵盤開選單」（不真的打開）
        unsafe extern "system" fn count(
            h: HWND,
            msg: u32,
            w: WPARAM,
            l: LPARAM,
            _id: usize,
            _data: usize,
        ) -> LRESULT {
            if msg == WM_SYSCOMMAND && w.0 & 0xFFF0 == SC_KEYMENU as usize {
                MENUS.fetch_add(1, Ordering::Relaxed);
                return LRESULT(0);
            }
            // SAFETY: 照原樣往下送
            unsafe { DefSubclassProc(h, msg, w, l) }
        }
        let h = window();
        // SAFETY: 自己的視窗，測試結束前關掉
        unsafe {
            let _ = SetWindowSubclass(h, Some(count), 1, 0);
            let menu = |letter: isize| {
                SendMessageW(
                    h,
                    WM_SYSCOMMAND,
                    Some(WPARAM(SC_KEYMENU as usize)),
                    Some(LPARAM(letter)),
                );
                MENUS.swap(0, Ordering::Relaxed)
            };
            assert_eq!(menu(0), 1, "平常只按 Alt 會開選單");
            watch_alt(h.0 as isize);
            watch_alt(h.0 as isize);
            assert_eq!(menu(isize::from(b'f')), 1, "Alt＋F 照常");
            assert_eq!(menu(0), 0, "這一次不開");
            // 放開 Alt：之後照常（系統可能在這一則裡面自己又送一次，也不算）
            SendMessageW(h, WM_SYSKEYUP, Some(WPARAM(0x12)), Some(LPARAM(0)));
            MENUS.store(0, Ordering::Relaxed);
            assert_eq!(menu(0), 1, "下一次照常");
            DestroyWindow(h).unwrap();
        }
        // Alt 沒按著時不掛
        let h = window();
        skip_next_alt_menu(h.0 as isize);
        // SAFETY: 同上
        unsafe {
            let _ = SetWindowSubclass(h, Some(count), 1, 0);
            SendMessageW(
                h,
                WM_SYSCOMMAND,
                Some(WPARAM(SC_KEYMENU as usize)),
                Some(LPARAM(0)),
            );
            assert_eq!(MENUS.swap(0, Ordering::Relaxed), 1);
            DestroyWindow(h).unwrap();
        }
    }

    /// 正式版（Qt 6）用 MIME 型別本身當格式名稱：名稱不同時，兩個編輯器互相貼上只剩純文字。
    #[test]
    fn custom_clipboard_formats_are_named_after_the_mime_type() {
        use windows::Win32::System::DataExchange::GetClipboardFormatNameW;
        for mime in ["application/x-kotonoha-fragment+json", "text/x-lrc"] {
            let mut name = [0u16; 128];
            // SAFETY: 緩衝區在呼叫期間有效，系統照它的長度寫
            let n = unsafe { GetClipboardFormatNameW(clip_format(mime), &mut name) };
            let n = usize::try_from(n).unwrap();
            assert_eq!(String::from_utf16_lossy(&name[..n]), mime);
        }
    }

    #[test]
    fn other_windows_are_disabled_while_a_system_dialog_is_open() {
        let (owner, other) = (window(), window());
        {
            let _shield = Shield::new(owner.0 as isize);
            assert!(on(owner), "擁有者由系統自己停用");
            assert!(!on(other));
        }
        assert!(on(owner) && on(other));
        // 期間關掉的視窗略過
        let shield = Shield::new(0);
        assert!(!on(owner) && !on(other));
        // SAFETY: 這個測試自己開的視窗
        unsafe { DestroyWindow(other).unwrap() };
        drop(shield);
        assert!(on(owner));
        // SAFETY: 同上
        unsafe { DestroyWindow(owner).unwrap() };
    }
}
