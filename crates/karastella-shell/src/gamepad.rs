//! 遊戲手把（Windows 的 XInput；docs/design/quick-tap.md §3）。Xbox 相容的手把不必另外裝東西。
//!
//! - 一條專用的執行緒讀手把，**只在需要時讀**（[`Gamepads::set_active`]：打點模式開著、手把按鍵的設定畫面開著）；
//!   其餘時間停著等，不佔處理器。
//! - 按下的時刻在這條執行緒上記（[`Signal::Button`] 的 `at`）：畫面忙、晚一點才處理也不影響蓋章的時間。
//!   手把自己每 4～8 ms 回報一次，讀的間隔 [`PERIOD`] 比它密。
//! - XInput 不管哪個程式在前景都讀得到：這個程式不在前景時不送（你在玩遊戲，歌詞不該跟著動）。系統的檔案對話框也算這個程式，
//!   所以另外可以指定只看哪一個視窗（[`Gamepads::set_window`]）。
//! - 開始讀、剛接上的那一刻已經按著的不算按下。
//! - `xinput1_4.dll` 執行時才載入：沒有它的系統照常啟動，只是沒有手把。
//!
//! 這裡只回報「哪一顆按下、放開」；哪顆做哪件事、長按與重複在核心的 `pad`（名稱相同）。

#![allow(unsafe_code)]

use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
};
use windows::Win32::UI::Input::{
    GetRawInputDeviceInfoW, GetRawInputDeviceList, RAWINPUTDEVICELIST, RID_DEVICE_INFO,
    RIDI_DEVICEINFO, RIDI_DEVICENAME, RIM_TYPEHID,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
use windows::core::{PCSTR, PCWSTR, s, w};

/// 有手把接著時多久讀一次。
const PERIOD: Duration = Duration::from_millis(2);
/// 沒接手把的位置多久看一次（XInput 查空的位置很慢）。
const PROBE: Duration = Duration::from_secs(2);
/// XInput 最多幾支。
const SLOTS: u32 = 4;

/// 回報的名稱（和核心 `pad::Pad::id` 相同）；陣列的位置就是 [`Held`] 的第幾個位元。
pub const NAMES: [&str; 24] = [
    "A",
    "B",
    "X",
    "Y",
    "LB",
    "RB",
    "Start",
    "Back",
    "Up",
    "Down",
    "Left",
    "Right",
    "LS",
    "RS",
    "LT",
    "RT",
    "LeftStickUp",
    "LeftStickDown",
    "LeftStickLeft",
    "LeftStickRight",
    "RightStickUp",
    "RightStickDown",
    "RightStickLeft",
    "RightStickRight",
];
/// `XINPUT_GAMEPAD.wButtons` 的位元，照 [`NAMES`] 前 14 個的順序。
const BUTTON_BITS: [u16; 14] = [
    0x1000, 0x2000, 0x4000, 0x8000, 0x0100, 0x0200, 0x0010, 0x0020, 0x0001, 0x0002, 0x0004, 0x0008,
    0x0040, 0x0080,
];
const LT: usize = 14;
const LEFT_STICK: usize = 16;
const RIGHT_STICK: usize = 20;
/// 扳機過半算按下；放到這以下才算放開（在門檻附近抖動不會連按好幾下）。
const TRIGGER_ON: u8 = 128;
const TRIGGER_OFF: u8 = 96;
/// 搖桿推過六成算推到那一邊；回到四成五以下才算放開。
const STICK_ON: i32 = 19_660;
const STICK_OFF: i32 = 14_745;

/// 手把現在的樣子（`XINPUT_GAMEPAD`）。
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Raw {
    pub buttons: u16,
    pub lt: u8,
    pub rt: u8,
    pub lx: i16,
    pub ly: i16,
    pub rx: i16,
    pub ry: i16,
}

/// 按著哪幾顆（位元照 [`NAMES`]）。
type Held = u32;

/// 現在按著哪幾顆；`was`：上一次的（扳機、搖桿的放開門檻比按下低）。
fn held_of(r: Raw, was: Held) -> Held {
    let mut now = 0;
    for (i, bit) in BUTTON_BITS.iter().enumerate() {
        if r.buttons & bit != 0 {
            now |= 1 << i;
        }
    }
    for (k, v) in [r.lt, r.rt].into_iter().enumerate() {
        let i = LT + k;
        let on = if was & (1 << i) != 0 {
            v >= TRIGGER_OFF
        } else {
            v >= TRIGGER_ON
        };
        if on {
            now |= 1 << i;
        }
    }
    for (first, x, y) in [(LEFT_STICK, r.lx, r.ly), (RIGHT_STICK, r.rx, r.ry)] {
        let (x, y) = (i32::from(x), i32::from(y));
        // 上、下、左、右；斜推時只算偏得比較多的那一邊
        for (k, v, other) in [(0, y, x), (1, -y, x), (2, -x, y), (3, x, y)] {
            let i = first + k;
            let on = if was & (1 << i) != 0 {
                v >= STICK_OFF
            } else {
                v >= STICK_ON && v >= other.abs()
            };
            if on {
                now |= 1 << i;
            }
        }
    }
    now
}

/// 接著的手把。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PadInfo {
    /// 第幾支（0～3）
    pub slot: u32,
    /// 廠商與產品編號（`045e:0b13`；延遲校正照它記）；問不到時是空的
    pub id: String,
    /// 裝置自己的名稱；問不到時是空的
    pub name: String,
}

/// 讀手把的執行緒回報的事。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Signal {
    Button {
        slot: u32,
        name: &'static str,
        down: bool,
        at: Instant,
    },
    /// 每一輪一次：長按、按住重複看時間用
    Tick(Instant),
    /// 換到別的程式：按著的當作放開
    Lost,
    Connected(PadInfo),
    Gone(u32),
}

/// 手把的狀態從哪裡來（正式的是 XInput；測試換成假的）。
pub trait Source: Send {
    /// 要開始讀了：停著的這段時間按下、放開的都不算。
    fn started(&mut self) {}
    /// 第 `slot` 支現在的樣子；沒接時 None。
    fn read(&mut self, slot: u32) -> Option<Raw>;
    fn info(&mut self, slot: u32) -> PadInfo;
    /// 在前景的是這個視窗；`window` 是 0 時，這個程式的哪一個視窗都算。
    fn front(&mut self, window: isize) -> bool;
}

type Handler = Box<dyn FnMut(Signal) + Send>;

#[derive(Default)]
struct State {
    active: bool,
    quit: bool,
    /// 第幾次打開：執行緒還沒看到關掉就又打開時，照樣重新開始（重新報接著的）
    turn: u64,
    /// 只在這個視窗在前景時送按鍵；0＝這個程式的都可以
    window: isize,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn change(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.lock());
        self.wake.notify_all();
    }
}

/// 讀手把的執行緒。放掉時結束。
pub struct Gamepads {
    shared: Arc<Shared>,
    join: Option<JoinHandle<()>>,
}

impl Gamepads {
    /// 開執行緒（先停著）。`on` 在那條執行緒上叫，要快。開不了執行緒時 None。
    #[must_use]
    pub fn start(on: impl FnMut(Signal) + Send + 'static) -> Option<Gamepads> {
        Gamepads::start_with(Box::new(XInput::load()), on)
    }

    /// 同 [`Gamepads::start`]，手把的狀態從 `source` 來（測試用假的）。
    #[must_use]
    pub fn start_with(
        source: Box<dyn Source>,
        on: impl FnMut(Signal) + Send + 'static,
    ) -> Option<Gamepads> {
        let shared = Arc::new(Shared::default());
        let s = Arc::clone(&shared);
        let on: Handler = Box::new(on);
        let join = std::thread::Builder::new()
            .name("gamepad".into())
            .spawn(move || run(&s, source, on))
            .ok()?;
        Some(Gamepads {
            shared,
            join: Some(join),
        })
    }

    /// 要不要讀。停下來時按著的當作放開（送 [`Signal::Lost`]）。
    pub fn set_active(&self, on: bool) {
        self.shared.change(|s| {
            if on && !s.active {
                s.turn += 1;
            }
            s.active = on;
        });
    }

    /// 只在這個視窗（HWND）在前景時送按鍵：上面開著檔案對話框、別的視窗時不算。0＝這個程式的都可以。
    pub fn set_window(&self, window: isize) {
        self.shared.lock().window = window;
    }

    /// 現在接著哪幾支（設定畫面用；在叫的執行緒上問一次）。
    #[must_use]
    pub fn connected() -> Vec<PadInfo> {
        let mut x = XInput::load();
        (0..SLOTS)
            .filter(|s| x.read(*s).is_some())
            .collect::<Vec<u32>>()
            .into_iter()
            .map(|s| x.info(s))
            .collect()
    }
}

impl Drop for Gamepads {
    fn drop(&mut self) {
        self.shared.change(|s| s.quit = true);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Slot {
    on: bool,
    held: Held,
    /// 沒接時下一次什麼時候看
    probe: Option<Instant>,
}

fn run(shared: &Shared, mut source: Box<dyn Source>, mut on: Handler) {
    // SAFETY: 目前執行緒的虛擬控制代碼；只改這條執行緒的排程
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    }
    loop {
        let turn = {
            let mut s = shared.lock();
            while !s.active && !s.quit {
                s = shared
                    .wake
                    .wait(s)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
            }
            if s.quit {
                return;
            }
            s.turn
        };
        read_until_idle(shared, turn, source.as_mut(), &mut on);
        on(Signal::Lost);
    }
}

/// 一直讀，讀到不需要讀了（或關掉又重新打開了）為止。
fn read_until_idle(shared: &Shared, turn: u64, source: &mut dyn Source, on: &mut Handler) {
    let mut slots = [Slot::default(); SLOTS as usize];
    let mut front = true;
    let go_on = |s: &State| s.active && !s.quit && s.turn == turn;
    source.started();
    loop {
        let now = Instant::now();
        let window = shared.lock().window;
        let was_front = std::mem::replace(&mut front, source.front(window));
        if was_front && !front {
            on(Signal::Lost);
        }
        for (i, slot) in (0..SLOTS).zip(slots.iter_mut()) {
            if !slot.on && slot.probe.is_some_and(|t| now < t) {
                continue;
            }
            let Some(raw) = source.read(i) else {
                if std::mem::take(&mut slot.on) {
                    slot.held = 0;
                    on(Signal::Gone(i));
                }
                slot.probe = Some(now + PROBE);
                continue;
            };
            // 讀到之後才取時刻：不會比實際按下早
            let at = Instant::now();
            let held = held_of(raw, slot.held);
            if !slot.on {
                // 剛接上、剛開始讀：已經按著的不算按下
                slot.on = true;
                slot.held = held;
                on(Signal::Connected(source.info(i)));
                continue;
            }
            let changed = held ^ slot.held;
            slot.held = held;
            if changed == 0 || !front {
                continue;
            }
            // 同一次讀到有按下也有放開：先說按下的
            for (bits, down) in [(changed & held, true), (changed & !held, false)] {
                for (_, name) in NAMES
                    .iter()
                    .enumerate()
                    .filter(|(k, _)| bits & (1 << k) != 0)
                {
                    on(Signal::Button {
                        slot: i,
                        name,
                        down,
                        at,
                    });
                }
            }
        }
        on(Signal::Tick(now));
        if slots.iter().any(|s| s.on) {
            if !go_on(&shared.lock()) {
                return;
            }
            std::thread::sleep(PERIOD);
        } else {
            // 一支都沒接：等到下一次要看的時候（或不用讀了）
            let s = shared.lock();
            let (s, _) = shared
                .wake
                .wait_timeout_while(s, PROBE, |s| go_on(s))
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !go_on(&s) {
                return;
            }
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct XState {
    packet: u32,
    pad: Raw,
}

/// `XINPUT_CAPABILITIES_EX`：`XINPUT_CAPABILITIES` 後面多了廠商與產品編號。
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct XCapsEx {
    kind: u8,
    sub_kind: u8,
    flags: u16,
    pad: Raw,
    vibration: [u16; 2],
    vendor: u16,
    product: u16,
    version: u16,
    unknown1: u16,
    unknown2: u32,
}

/// `GetProcAddress` 給的還不知道型別的函式
type Proc = unsafe extern "system" fn() -> isize;
type GetState = unsafe extern "system" fn(u32, *mut XState) -> u32;
/// 序號 108 的 `XInputGetCapabilitiesEx`（第一個參數固定 1）。沒有正式文件；拿不到時手把照樣能用，只是不知道型號
type GetCapsEx = unsafe extern "system" fn(u32, u32, u32, *mut XCapsEx) -> u32;
type ProductString = unsafe extern "system" fn(HANDLE, *mut u16, u32) -> u8;

/// 真的手把。
struct XInput {
    get_state: Option<GetState>,
    get_caps: Option<GetCapsEx>,
}

/// 系統資料夾的程式庫（不找別的地方）。
fn system_library(name: PCWSTR) -> Option<HMODULE> {
    // SAFETY: 名稱是以 NUL 結尾的常數；只從系統資料夾載入，載入後留到行程結束
    unsafe { LoadLibraryExW(name, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.ok()
}

impl XInput {
    fn load() -> XInput {
        let lib = system_library(w!("xinput1_4.dll"));
        // SAFETY: 名稱與序號取到的函式，型別照 XInput 的標頭（GetState）與 SDL 的宣告（GetCapabilitiesEx）
        unsafe {
            XInput {
                get_state: lib
                    .and_then(|l| GetProcAddress(l, s!("XInputGetState")))
                    .map(|f| std::mem::transmute::<Proc, GetState>(f)),
                get_caps: lib
                    .and_then(|l| GetProcAddress(l, PCSTR(108 as *const u8)))
                    .map(|f| std::mem::transmute::<Proc, GetCapsEx>(f)),
            }
        }
    }

    fn ids(&self, slot: u32) -> Option<(u16, u16)> {
        let get = self.get_caps?;
        let mut c = XCapsEx::default();
        // SAFETY: 結構和函式的宣告一致，指標在呼叫期間有效
        let ok = unsafe { get(1, slot, 0, &raw mut c) } == 0;
        (ok && c.vendor != 0).then_some((c.vendor, c.product))
    }
}

impl Source for XInput {
    fn read(&mut self, slot: u32) -> Option<Raw> {
        let get = self.get_state?;
        let mut s = XState::default();
        // SAFETY: 結構和函式的宣告一致，指標在呼叫期間有效
        (unsafe { get(slot, &raw mut s) } == 0).then_some(s.pad)
    }

    fn info(&mut self, slot: u32) -> PadInfo {
        let ids = self.ids(slot);
        PadInfo {
            slot,
            id: ids.map_or_else(String::new, |(v, p)| format!("{v:04x}:{p:04x}")),
            name: ids
                .and_then(|(v, p)| product_name(v, p))
                .unwrap_or_default(),
        }
    }

    fn front(&mut self, window: isize) -> bool {
        // SAFETY: 只讀前景視窗與它的行程編號；沒有前景視窗時編號留在 0
        unsafe {
            let w = GetForegroundWindow();
            if window != 0 {
                return w.0 as isize == window;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(w, Some(&raw mut pid));
            pid == GetCurrentProcessId()
        }
    }
}

/// 照廠商與產品編號找裝置自己的名稱（HID 的產品字串）。
fn product_name(vendor: u16, product: u16) -> Option<String> {
    let entry = size_of::<RAWINPUTDEVICELIST>() as u32;
    let mut n = 0u32;
    // SAFETY: 第一次只問有幾個；第二次的緩衝區剛好那麼大
    let list = unsafe {
        GetRawInputDeviceList(None, &raw mut n, entry);
        let mut v = vec![RAWINPUTDEVICELIST::default(); n as usize];
        let got = GetRawInputDeviceList(Some(v.as_mut_ptr()), &raw mut n, entry);
        v.truncate(usize::try_from(got).unwrap_or(0).min(v.len()));
        v
    };
    list.iter()
        .filter(|d| d.dwType == RIM_TYPEHID)
        .find_map(|d| {
            let mut info = RID_DEVICE_INFO {
                cbSize: size_of::<RID_DEVICE_INFO>() as u32,
                ..Default::default()
            };
            let mut size = info.cbSize;
            // SAFETY: 緩衝區是一個 RID_DEVICE_INFO；種類是 HID，所以讀聯合裡的 hid
            let hid = unsafe {
                let got = GetRawInputDeviceInfoW(
                    Some(d.hDevice),
                    RIDI_DEVICEINFO,
                    Some((&raw mut info).cast()),
                    &raw mut size,
                );
                (got != u32::MAX && got != 0).then_some(info.Anonymous.hid)?
            };
            if (hid.dwVendorId, hid.dwProductId) != (u32::from(vendor), u32::from(product)) {
                return None;
            }
            let mut path = vec![0u16; 512];
            let mut len = path.len() as u32;
            // SAFETY: 緩衝區的長度（字數）照實給
            let got = unsafe {
                GetRawInputDeviceInfoW(
                    Some(d.hDevice),
                    RIDI_DEVICENAME,
                    Some(path.as_mut_ptr().cast()),
                    &raw mut len,
                )
            };
            (got != u32::MAX && got != 0).then(|| product_string(&path))?
        })
}

/// 打開裝置（不要求讀寫的權限）問它的產品字串。
fn product_string(path: &[u16]) -> Option<String> {
    let hid = system_library(w!("hid.dll"))?;
    // SAFETY: 路徑以 NUL 結尾（緩衝區歸零、系統寫入）；代碼用完就關；字串緩衝區的位元組數照實給
    unsafe {
        let get = GetProcAddress(hid, s!("HidD_GetProductString"))?;
        let get = std::mem::transmute::<Proc, ProductString>(get);
        let h = CreateFileW(
            PCWSTR(path.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
        .ok()?;
        let mut buf = [0u16; 127];
        let ok = get(h, buf.as_mut_ptr(), (buf.len() * 2) as u32) != 0;
        let _ = CloseHandle(h);
        let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
        let name = String::from_utf16_lossy(&buf[..end]).trim().to_string();
        (ok && !name.is_empty()).then_some(name)
    }
}

/// 假的手把（測試用）：在別的執行緒上改它的樣子。
#[derive(Clone, Default)]
pub struct Fake(Arc<Mutex<FakeState>>);

#[derive(Default)]
struct FakeState {
    slots: [Option<Raw>; SLOTS as usize],
    /// 還沒被讀到的樣子，照先後：按下馬上放開（叫的那一邊忙、擠在一起做）時兩個都讀得到
    next: [std::collections::VecDeque<Raw>; SLOTS as usize],
    away: bool,
    /// 在前景的視窗；0＝不分（指定了視窗也算在前景）
    front: isize,
}

impl Fake {
    fn with<R>(&self, f: impl FnOnce(&mut FakeState) -> R) -> R {
        f(&mut self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner))
    }

    /// 第 `slot` 支換成這個樣子（None＝拔掉）。
    pub fn set(&self, slot: usize, raw: Option<Raw>) {
        self.with(|s| {
            s.next[slot].clear();
            s.slots[slot] = raw;
        });
    }

    /// 按下或放開（名稱照 [`NAMES`]）；沒接的先接上。認不得的名稱回 false。
    pub fn press(&self, slot: usize, name: &str, down: bool) -> bool {
        let Some(k) = NAMES.iter().position(|n| *n == name) else {
            return false;
        };
        self.with(|s| {
            let last = s.next[slot].back().copied().or(s.slots[slot]);
            let r = &mut last.unwrap_or_default();
            let full = if down { i16::MAX } else { 0 };
            match k {
                0..LT => {
                    if down {
                        r.buttons |= BUTTON_BITS[k];
                    } else {
                        r.buttons &= !BUTTON_BITS[k];
                    }
                }
                14 => r.lt = if down { 255 } else { 0 },
                15 => r.rt = if down { 255 } else { 0 },
                16 => r.ly = full,
                17 => r.ly = -full,
                18 => r.lx = -full,
                19 => r.lx = full,
                20 => r.ry = full,
                21 => r.ry = -full,
                22 => r.rx = -full,
                _ => r.rx = full,
            }
            s.next[slot].push_back(*r);
        });
        true
    }

    /// 換到別的程式、換回來。
    pub fn set_away(&self, away: bool) {
        self.with(|s| s.away = away);
    }

    /// 在前景的是這個程式的這一個視窗（例：檔案對話框）；0＝不分。
    pub fn set_front(&self, window: isize) {
        self.with(|s| s.front = window);
    }
}

impl Source for Fake {
    fn started(&mut self) {
        // 只留最後的樣子（和真的手把一樣：讀到的是現在按著哪幾顆）
        self.with(|s| {
            for (at, next) in s.slots.iter_mut().zip(&mut s.next) {
                *at = next.pop_back().or(*at);
                next.clear();
            }
        });
    }

    fn read(&mut self, slot: u32) -> Option<Raw> {
        self.with(|s| {
            let k = slot as usize;
            if let Some(r) = s.next[k].pop_front() {
                s.slots[k] = Some(r);
            }
            s.slots[k]
        })
    }

    fn info(&mut self, slot: u32) -> PadInfo {
        PadInfo {
            slot,
            id: format!("0000:000{slot}"),
            name: "Test Gamepad".into(),
        }
    }

    fn front(&mut self, window: isize) -> bool {
        self.with(|s| !s.away && (window == 0 || s.front == 0 || s.front == window))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, channel};

    fn bit(name: &str) -> Held {
        1 << NAMES.iter().position(|n| *n == name).expect("名稱")
    }

    #[test]
    fn triggers_and_sticks_do_not_chatter_around_the_threshold() {
        let t = |lt: u8, was| {
            held_of(
                Raw {
                    lt,
                    ..Raw::default()
                },
                was,
            )
        };
        assert_eq!(t(127, 0), 0);
        let on = t(128, 0);
        assert_eq!(on, bit("LT"));
        assert_eq!(t(100, on), on, "還沒放到底，不算放開");
        assert_eq!(t(95, on), 0);
        let s = |lx: i16, ly: i16, was| {
            held_of(
                Raw {
                    lx,
                    ly,
                    ..Raw::default()
                },
                was,
            )
        };
        assert_eq!(s(-19_000, 0, 0), 0);
        let left = s(-20_000, 0, 0);
        assert_eq!(left, bit("LeftStickLeft"));
        assert_eq!(s(-15_000, 0, left), left);
        assert_eq!(s(-14_000, 0, left), 0);
        assert_eq!(s(22_000, 30_000, 0), bit("LeftStickUp"), "斜推只算一邊");
        assert_eq!(s(i16::MIN, 0, 0), bit("LeftStickLeft"), "最小值不溢位");
    }

    #[test]
    fn every_button_bit_has_its_own_name() {
        for (i, b) in BUTTON_BITS.iter().enumerate() {
            let h = held_of(
                Raw {
                    buttons: *b,
                    ..Raw::default()
                },
                0,
            );
            assert_eq!(h, 1 << i, "{}", NAMES[i]);
        }
    }

    fn buttons(rx: &Receiver<Signal>, n: usize) -> Vec<(&'static str, bool)> {
        let end = Instant::now() + Duration::from_secs(10);
        let mut out = Vec::new();
        while out.len() < n && Instant::now() < end {
            if let Ok(Signal::Button { name, down, .. }) =
                rx.recv_timeout(Duration::from_millis(200))
            {
                out.push((name, down));
            }
        }
        out
    }

    fn wait_for(rx: &Receiver<Signal>, what: impl Fn(&Signal) -> bool) -> Signal {
        let end = Instant::now() + Duration::from_secs(10);
        while Instant::now() < end {
            if let Ok(s) = rx.recv_timeout(Duration::from_millis(200))
                && what(&s)
            {
                return s;
            }
        }
        panic!("等不到")
    }

    #[test]
    fn reports_presses_with_their_time_only_while_active_and_in_front() {
        let fake = Fake::default();
        let (tx, rx) = channel();
        let g = Gamepads::start_with(Box::new(fake.clone()), move |s| {
            if !matches!(s, Signal::Tick(_)) {
                let _ = tx.send(s);
            }
        })
        .expect("執行緒");
        // 還沒要讀：按什麼都沒有
        fake.press(0, "A", true);
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
        // 開始讀時已經按著的不算按下
        g.set_active(true);
        let info = wait_for(&rx, |s| matches!(s, Signal::Connected(_)));
        assert_eq!(
            info,
            Signal::Connected(PadInfo {
                slot: 0,
                id: "0000:0000".into(),
                name: "Test Gamepad".into()
            })
        );
        fake.press(0, "A", false);
        assert_eq!(buttons(&rx, 1), [("A", false)]);
        // 兩顆肩鍵重疊：各一下，時刻就在按下的附近
        let t = Instant::now();
        fake.press(0, "LB", true);
        let s = wait_for(&rx, |s| matches!(s, Signal::Button { .. }));
        let Signal::Button {
            name: "LB",
            down: true,
            at,
            ..
        } = s
        else {
            panic!("{s:?}")
        };
        assert!(at >= t && at - t < Duration::from_millis(200));
        fake.press(0, "RB", true);
        fake.press(0, "LB", false);
        assert_eq!(buttons(&rx, 2), [("RB", true), ("LB", false)]);
        // 換到別的程式：不送；回來之後，在外面放開、按下的不補送
        fake.set_away(true);
        wait_for(&rx, |s| *s == Signal::Lost);
        fake.press(0, "RB", false);
        std::thread::sleep(Duration::from_millis(50));
        fake.set_away(false);
        std::thread::sleep(Duration::from_millis(50));
        fake.press(0, "B", true);
        assert_eq!(buttons(&rx, 1), [("B", true)]);
        // 拔掉
        fake.set(0, None);
        wait_for(&rx, |s| *s == Signal::Gone(0));
        // 不用讀了：按著的當作放開，之後按什麼都沒有
        g.set_active(false);
        wait_for(&rx, |s| *s == Signal::Lost);
        fake.press(0, "A", true);
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
        drop(g);
    }

    /// 指定了視窗：上面開著同一個程式的別的視窗（檔案對話框）時不送；關掉之後，在那時按下、放開的不補送。
    /// 關掉馬上又打開：接著的手把照樣重新報一次。
    #[test]
    fn only_the_given_window_counts_and_reopening_reports_the_pads_again() {
        let fake = Fake::default();
        let (tx, rx) = channel();
        let g = Gamepads::start_with(Box::new(fake.clone()), move |s| {
            if !matches!(s, Signal::Tick(_)) {
                let _ = tx.send(s);
            }
        })
        .expect("執行緒");
        fake.set(0, Some(Raw::default()));
        fake.set_front(7);
        g.set_window(7);
        g.set_active(true);
        wait_for(&rx, |s| matches!(s, Signal::Connected(_)));
        fake.press(0, "A", true);
        assert_eq!(buttons(&rx, 1), [("A", true)]);
        fake.press(0, "A", false);
        assert_eq!(buttons(&rx, 1), [("A", false)]);
        // 檔案對話框（同一個程式的另一個視窗）在前景
        fake.set_front(8);
        wait_for(&rx, |s| *s == Signal::Lost);
        for down in [true, false, true, false] {
            fake.press(0, "LB", down);
            std::thread::sleep(Duration::from_millis(20));
        }
        fake.set_front(7);
        std::thread::sleep(Duration::from_millis(50));
        fake.press(0, "B", true);
        assert_eq!(buttons(&rx, 1), [("B", true)], "對話框開著時按的不補送");
        fake.press(0, "B", false);
        assert_eq!(buttons(&rx, 1), [("B", false)]);
        // 按下馬上放開（擠在同一瞬間）：兩下都讀得到
        for down in [true, false, true, false] {
            fake.press(0, "RB", down);
        }
        let twice = [("RB", true), ("RB", false), ("RB", true), ("RB", false)];
        assert_eq!(buttons(&rx, 4), twice);
        // 不指定時，這個程式的哪一個視窗都算（手把按鍵、校正的對話框自己收）
        g.set_window(0);
        fake.set_front(8);
        std::thread::sleep(Duration::from_millis(50));
        fake.press(0, "X", true);
        assert_eq!(buttons(&rx, 1), [("X", true)]);
        // 關掉馬上又打開
        for _ in 0..20 {
            g.set_active(false);
            g.set_active(true);
            wait_for(&rx, |s| matches!(s, Signal::Connected(_)));
        }
        // 沒在讀的時候按下、放開的不補送
        g.set_active(false);
        wait_for(&rx, |s| *s == Signal::Lost);
        for down in [true, false, true, false] {
            fake.press(0, "Y", down);
        }
        g.set_active(true);
        wait_for(&rx, |s| matches!(s, Signal::Connected(_)));
        fake.press(0, "Start", true);
        assert_eq!(buttons(&rx, 1), [("Start", true)]);
    }

    #[test]
    fn asking_the_real_system_never_fails() {
        // 有沒有接手把都可以；沒有 xinput 的系統回空的
        for p in Gamepads::connected() {
            assert!(p.slot < SLOTS);
        }
        assert!(product_name(0xFFFF, 0xFFFF).is_none());
    }
}
