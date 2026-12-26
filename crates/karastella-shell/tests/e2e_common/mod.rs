//! 播放器外掛端對端的共用部分：正式的伺服器＋Hub（沒有畫面的桌面歌詞）、不讀的伺服器、
//! 測試音、找視窗、主執行緒的回應。從 `fb2k_e2e.rs` 抽出來給 Winamp、VLC、AIMP 用（foobar2000 的那一份之後改用這裡）。
#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use karastella_core::bridge::{Action, Event, Hub, PlayState};
use karastella_shell::bridge::{Incoming, Server, pipe_name};
use karastella_shell::mono_ms;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, HANDLE, HWND, LPARAM,
};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId};
use windows::core::{BOOL, PCWSTR};

/// 正式的管道名稱整台機器只有一個：兩個測試不可以同時跑。
pub static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// 主執行緒回應（WM_NULL 來回）的門檻：不讀的期間最慢的一次不超過「正常時最慢的一次＋50 ms」，且不超過 250 ms。
pub const RESPONSE_EXTRA_MS: f64 = 50.0;
pub const RESPONSE_MAX_MS: f64 = 250.0;
/// 不讀的狀態下結束的門檻：外掛自己最多 300 ms，其餘是 foobar2000 本身。
pub const EXIT_MAX_MS: f64 = 5000.0;

pub fn root() -> PathBuf {
    // crates/karastella-shell 往上兩層（不留 ".."：要和播放器回報的路徑逐字比）
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_path_buf()
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 兩段測試音（44.1 kHz、單聲道、16 位元、−30 dBFS）。
pub fn media() -> [PathBuf; 2] {
    let dir = root().join("target").join("adapters").join("e2e");
    std::fs::create_dir_all(&dir).unwrap();
    let make = |name: &str, hz: f64, secs: f64| {
        let sr = 44_100u32;
        let n = (f64::from(sr) * secs) as u32;
        let mut b = Vec::with_capacity(44 + n as usize * 2);
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + n * 2).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&sr.to_le_bytes());
        b.extend_from_slice(&(sr * 2).to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&(n * 2).to_le_bytes());
        let amp = 32767.0 * 10f64.powf(-30.0 / 20.0);
        for i in 0..n {
            let v =
                (amp * (std::f64::consts::TAU * hz * f64::from(i) / f64::from(sr)).sin()) as i16;
            b.extend_from_slice(&v.to_le_bytes());
        }
        let p = dir.join(name);
        std::fs::write(&p, b).unwrap();
        p
    };
    [make("A.wav", 440.0, 30.0), make("B.wav", 660.0, 30.0)]
}

/// 正式的伺服器＋Hub（桌面歌詞那一端，沒有畫面）。
pub struct Lyrics {
    stop: Arc<AtomicBool>,
    events: Arc<Mutex<Vec<(f64, Event)>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Lyrics {
    pub fn start() -> Lyrics {
        let server = Server::start().expect("正式的管道名稱有人在用（桌面歌詞在執行？先關掉）");
        let stop = Arc::new(AtomicBool::new(false));
        let events = Arc::new(Mutex::new(Vec::new()));
        let (s2, e2) = (stop.clone(), events.clone());
        let thread = std::thread::spawn(move || {
            let mut hub = Hub::new();
            let mut last_tick = 0.0;
            while !s2.load(Ordering::SeqCst) {
                let incoming = server.recv(Duration::from_millis(25));
                let now = mono_ms();
                let mut acts = Vec::new();
                for e in incoming {
                    acts.extend(match e {
                        Incoming::Connected { id, pid } => hub.connect(id, pid, now),
                        Incoming::Line { id, data } => hub.line(id, &data, now),
                        Incoming::Oversized { id } => hub.line(id, &[0xFF], now),
                        Incoming::WrongUser { id } => hub.reject_user(id),
                        Incoming::Gone { id } => {
                            hub.disconnect(id, "closed");
                            Vec::new()
                        }
                    });
                }
                if now - last_tick >= 250.0 {
                    last_tick = now;
                    acts.extend(hub.tick(now));
                }
                for a in acts {
                    match a {
                        Action::Reply(id, line) => server.send(id, line),
                        Action::Close(id) => server.close(id),
                        Action::Disconnect(id) => server.disconnect(id),
                    }
                }
                let mut ev = e2.lock().unwrap();
                ev.extend(hub.drain().into_iter().map(|e| (now, e)));
            }
            drop(server);
        });
        Lyrics {
            stop,
            events,
            thread: Some(thread),
        }
    }

    pub fn events(&self) -> Vec<(f64, Event)> {
        self.events.lock().unwrap().clone()
    }

    /// 等到 `pred` 對目前為止的事件成立；回傳成立的那一刻。
    pub fn wait(&self, what: &str, secs: u64, pred: impl Fn(&[(f64, Event)]) -> bool) -> f64 {
        let end = Instant::now() + Duration::from_secs(secs);
        loop {
            if pred(&self.events()) {
                return mono_ms();
            }
            assert!(
                Instant::now() < end,
                "等不到 {what}：{:#?}
最後幾則位置：{:#?}",
                tail(&self.events()),
                tail_positions(&self.events())
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn stop(mut self) {
        self.halt();
    }

    fn halt(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

// 測試失敗（panic）時也要放出正式的管道名稱，下一個測試才開得起來
impl Drop for Lyrics {
    fn drop(&mut self) {
        self.halt();
    }
}

pub fn tail(ev: &[(f64, Event)]) -> Vec<String> {
    ev.iter()
        .rev()
        .filter(|(_, e)| !matches!(e, Event::Position { .. }))
        .take(12)
        .map(|(t, e)| format!("{t:.0} {e:?}"))
        .collect()
}

/// 最後幾則位置（`tail` 不列位置；等不到東西時另外印，看得到位置與速率有沒有在送）。
pub fn tail_positions(ev: &[(f64, Event)]) -> Vec<String> {
    ev.iter()
        .rev()
        .filter(|(_, e)| matches!(e, Event::Position { .. }))
        .take(5)
        .map(|(t, e)| format!("{t:.0} {e:?}"))
        .collect()
}

pub fn np_ends(ev: &[(f64, Event)], suffix: &str) -> bool {
    ev.iter()
        .any(|(_, e)| matches!(e, Event::NowPlaying { path: Some(p), .. } if p.ends_with(suffix)))
}

pub fn state_after(ev: &[(f64, Event)], since: f64, s: PlayState) -> bool {
    ev.iter()
        .any(|(t, e)| *t >= since && matches!(e, Event::State { state, .. } if *state == s))
}

pub fn positions_after(ev: &[(f64, Event)], since: f64) -> Vec<(f64, u64, f64)> {
    ev.iter()
        .filter_map(|(t, e)| match e {
            Event::Position {
                pos_ms,
                mono_clock_ms,
                ..
            } if *t >= since => Some((*t, *pos_ms, *mono_clock_ms)),
            _ => None,
        })
        .collect()
}

/// 不讀的伺服器（桌面歌詞卡住）：同一個名稱開兩個實例。第一個接受連線之後從不讀；外掛寫不進去、自己斷線重試時
/// 會連到第二個——這就是「外掛自己放棄卡住的連線」的直接證據。
pub struct Stalled {
    pub h: Vec<isize>,
}

pub fn instance(name: &str) -> isize {
    let n = wide(name);
    let h = unsafe {
        CreateNamedPipeW(
            PCWSTR(n.as_ptr()),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            2,
            1024,
            1024,
            0,
            None,
        )
    };
    assert!(!h.is_invalid(), "開不了不讀的管道");
    h.0 as isize
}

/// 等一個連線（最多 ms）。
pub fn accept_raw(raw: isize, ms: u32) -> bool {
    let h = HANDLE(raw as *mut std::ffi::c_void);
    let mut ov = OVERLAPPED {
        hEvent: unsafe { CreateEventW(None, true, false, PCWSTR::null()) }.unwrap(),
        ..Default::default()
    };
    let ok = match unsafe { ConnectNamedPipe(h, Some(&raw mut ov)) } {
        Ok(()) => true,
        Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => true,
        Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {
            let got = unsafe { WaitForSingleObject(ov.hEvent, ms) }.0 == 0;
            if !got {
                unsafe {
                    let _ = CancelIoEx(h, Some(&raw const ov));
                }
            }
            let mut n = 0;
            unsafe { GetOverlappedResult(h, &raw const ov, &mut n, true) }.is_ok() && got
        }
        Err(_) => false,
    };
    unsafe {
        let _ = CloseHandle(ov.hEvent);
    }
    ok
}

impl Stalled {
    pub fn new() -> Stalled {
        Stalled {
            h: vec![instance(&pipe_name().unwrap())],
        }
    }

    /// 第二個實例（等外掛重試）。
    pub fn second(&mut self) -> isize {
        let h = instance(&pipe_name().unwrap());
        self.h.push(h);
        h
    }
}

impl Drop for Stalled {
    fn drop(&mut self) {
        for &raw in &self.h {
            let h = HANDLE(raw as *mut std::ffi::c_void);
            unsafe {
                let _ = DisconnectNamedPipe(h);
                let _ = CloseHandle(h);
            }
        }
    }
}

pub fn top_window(pid: u32) -> Option<HWND> {
    struct Find {
        pid: u32,
        found: Option<HWND>,
    }
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
        let f = unsafe { &mut *(lp.0 as *mut Find) };
        let mut p = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut p)) };
        if p == f.pid {
            f.found = Some(hwnd);
            return BOOL(0);
        }
        BOOL(1)
    }
    let mut f = Find { pid, found: None };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(std::ptr::from_mut(&mut f) as isize));
    }
    f.found
}
