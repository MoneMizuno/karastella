//! 真的 foobar2000 端對端：工作區的可攜版（x64 與 x86，`.toolchain/players/`）載入
//! `cargo xtask adapters install` 放進去的 foo_karastella.dll，對正式的 player-bridge 伺服器（管道＋核心的 Hub）。
//!
//! 會開 foobar2000 的視窗、播兩段很小聲的測試音。平常的 `cargo test` 不跑（`#[ignore]`）；
//! 用 `cargo xtask adapters e2e` 跑（先建置、放進可攜版，再一次跑一個）。
//!
//! 情境：開播 → 曲目、狀態、位置送到；暫停、續播；下一首；**桌面歌詞不讀**（換成不讀的管道）時
//! foobar2000 的主執行緒照常回應、外掛自己斷線重試；不讀的狀態下結束 foobar2000 也很快。
#![cfg(windows)]
// 測試音寫在 target/（測試程式，不是產品的檔案 I/O）
#![allow(
    unsafe_code,
    clippy::unwrap_used,
    clippy::missing_panics_doc,
    clippy::disallowed_methods
)]

use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use karastella_core::bridge::{Action, Event, Hub, PlayState};
use karastella_shell::bridge::{Incoming, Server, pipe_name};
use karastella_shell::mono_ms;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, HANDLE, HWND, LPARAM, WPARAM,
};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_NULL,
};
use windows::core::{BOOL, PCWSTR};

/// 正式的管道名稱整台機器只有一個：兩個測試不可以同時跑。
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// 主執行緒回應（WM_NULL 來回）的門檻：不讀的期間最慢的一次不超過「正常時最慢的一次＋50 ms」，且不超過 250 ms。
const RESPONSE_EXTRA_MS: f64 = 50.0;
const RESPONSE_MAX_MS: f64 = 250.0;
/// 不讀的狀態下結束的門檻：外掛自己最多 300 ms，其餘是 foobar2000 本身。
const EXIT_MAX_MS: f64 = 5000.0;

fn root() -> PathBuf {
    // crates/karastella-shell 往上兩層（不留 ".."：要和播放器回報的路徑逐字比）
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_path_buf()
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 兩段測試音（44.1 kHz、單聲道、16 位元、−30 dBFS）。
fn media() -> [PathBuf; 2] {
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
struct Lyrics {
    stop: Arc<AtomicBool>,
    events: Arc<Mutex<Vec<(f64, Event)>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Lyrics {
    fn start() -> Lyrics {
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

    fn events(&self) -> Vec<(f64, Event)> {
        self.events.lock().unwrap().clone()
    }

    /// 等到 `pred` 對目前為止的事件成立；回傳成立的那一刻。
    fn wait(&self, what: &str, secs: u64, pred: impl Fn(&[(f64, Event)]) -> bool) -> f64 {
        let end = Instant::now() + Duration::from_secs(secs);
        loop {
            if pred(&self.events()) {
                return mono_ms();
            }
            assert!(
                Instant::now() < end,
                "等不到 {what}：{:#?}",
                tail(&self.events())
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn stop(mut self) {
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

fn tail(ev: &[(f64, Event)]) -> Vec<String> {
    ev.iter()
        .rev()
        .filter(|(_, e)| !matches!(e, Event::Position { .. }))
        .take(12)
        .map(|(t, e)| format!("{t:.0} {e:?}"))
        .collect()
}

fn np_ends(ev: &[(f64, Event)], suffix: &str) -> bool {
    ev.iter()
        .any(|(_, e)| matches!(e, Event::NowPlaying { path: Some(p), .. } if p.ends_with(suffix)))
}

fn state_after(ev: &[(f64, Event)], since: f64, s: PlayState) -> bool {
    ev.iter()
        .any(|(t, e)| *t >= since && matches!(e, Event::State { state, .. } if *state == s))
}

fn positions_after(ev: &[(f64, Event)], since: f64) -> Vec<(f64, u64, f64)> {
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
struct Stalled {
    h: Vec<isize>,
}

fn instance(name: &str) -> isize {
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
fn accept_raw(raw: isize, ms: u32) -> bool {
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
    fn new() -> Stalled {
        Stalled {
            h: vec![instance(&pipe_name().unwrap())],
        }
    }

    /// 第二個實例（等外掛重試）。
    fn second(&mut self) -> isize {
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

/// 播放器行程（測試失敗時也一定結束它）。
struct Player {
    exe: PathBuf,
    child: Option<Child>,
}

impl Player {
    fn launch(dir: &str, files: &[PathBuf; 2]) -> Player {
        let exe = root()
            .join(".toolchain/players")
            .join(dir)
            .join("foobar2000.exe");
        assert!(exe.is_file(), "找不到 {}", exe.display());
        let comp = exe.with_file_name("components").join("foo_karastella.dll");
        assert!(
            comp.is_file(),
            "可攜版裡沒有外掛：先跑 cargo xtask adapters install"
        );
        // 上次被強制結束時留下的「執行中」記號：留著的話 foobar2000 會當作上次當掉、啟動時停下來問（只動工作區的可攜版）
        let marker = exe.with_file_name("profile").join("running");
        if marker.is_file() {
            std::fs::remove_file(&marker).unwrap();
        }
        let child = Command::new(&exe)
            .args(files)
            .current_dir(exe.parent().unwrap())
            .spawn()
            .unwrap();
        Player {
            exe,
            child: Some(child),
        }
    }

    /// 對執行中的 foobar2000 下指令（例：/playpause、/next、/exit）。測試開的那一個已經結束時不送
    /// （指令只給同一份可攜版的執行個體；不讓它有機會開新的、或碰到別的 foobar2000）。
    fn command(&mut self, cmd: &str) {
        let alive = self
            .child
            .as_mut()
            .is_some_and(|c| c.try_wait().ok().flatten().is_none());
        assert!(alive, "測試開的 foobar2000 已經結束，不送 {cmd}");
        let st = Command::new(&self.exe)
            .arg(cmd)
            .current_dir(self.exe.parent().unwrap())
            .status()
            .unwrap();
        assert!(st.success(), "{cmd}：{st}");
    }

    fn pid(&self) -> u32 {
        self.child.as_ref().unwrap().id()
    }

    /// 主執行緒的回應時間（毫秒；對它的頂層視窗送 WM_NULL 來回）。沒有視窗時 None。
    fn response_ms(&self) -> Option<f64> {
        let hwnd = top_window(self.pid())?;
        let t = mono_ms();
        let mut r = 0usize;
        let ok = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_NULL,
                WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                2000,
                Some(&mut r),
            )
        };
        (ok.0 != 0).then(|| mono_ms() - t)
    }

    /// 結束並等它真的結束；回傳毫秒。
    fn exit(mut self) -> f64 {
        let t = mono_ms();
        self.command("/exit");
        let mut child = self.child.take().unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            if child.try_wait().unwrap().is_some() {
                return mono_ms() - t;
            }
            if Instant::now() > end {
                let _ = child.kill();
                panic!("foobar2000 20 秒內沒有結束");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Player {
    /// 測試失敗時：先照正常的方式結束（/exit），5 秒內沒結束才強制結束。
    fn drop(&mut self) {
        let Some(mut c) = self.child.take() else {
            return;
        };
        if c.try_wait().ok().flatten().is_none() {
            let _ = Command::new(&self.exe)
                .arg("/exit")
                .current_dir(self.exe.parent().unwrap())
                .status();
            let end = Instant::now() + Duration::from_secs(5);
            while c.try_wait().ok().flatten().is_none() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        let _ = c.kill();
        let _ = c.wait();
    }
}

fn top_window(pid: u32) -> Option<HWND> {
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

/// 每 50 ms 量一次主執行緒的回應，直到 `done` 或 secs 秒；回傳最慢的一次。
fn worst_response(p: &Player, done: impl Fn() -> bool, secs: f64) -> f64 {
    let end = mono_ms() + secs * 1000.0;
    let mut worst = 0.0f64;
    let mut n = 0;
    while mono_ms() < end && !done() {
        if let Some(ms) = p.response_ms() {
            worst = worst.max(ms);
            n += 1;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(n > 10, "量不到主執行緒的回應（找不到視窗？）");
    worst
}

fn run(dir: &str) {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let files = media();
    let lyrics = Lyrics::start();
    let t0 = mono_ms();
    let mut p = Player::launch(dir, &files);

    // ① 開播：hello（播放器與外掛的版本）、曲目、狀態、位置
    let t_np = lyrics.wait("第一首的曲目", 30, |ev| np_ends(ev, "A.wav"));
    lyrics.wait("播放中", 10, |ev| state_after(ev, t0, PlayState::Play));
    // 位置：開播後第 1 秒以後、3 秒的資料
    lyrics.wait("位置", 15, |ev| {
        let p = positions_after(ev, t0);
        p.len() >= 2 && p[p.len() - 1].2 - p[0].2 >= 4000.0
    });
    let ev = lyrics.events();
    let sources = ev
        .iter()
        .rev()
        .find_map(|(_, e)| {
            if let Event::Sources(s) = e {
                Some(s.clone())
            } else {
                None
            }
        })
        .unwrap();
    let me = sources
        .iter()
        .find(|s| s.pid == p.pid())
        .expect("來源清單裡有這個 foobar2000");
    assert_eq!(me.player, "fb2k");
    assert_eq!(me.adapter_version.as_deref(), Some("0.1.0"));
    assert!(
        me.player_version
            .as_deref()
            .is_some_and(|v| v.contains("2.26")),
        "{:?}",
        me.player_version
    );
    let np = ev
        .iter()
        .find_map(|(_, e)| match e {
            Event::NowPlaying {
                path,
                title,
                duration_ms,
                subsong,
                ..
            } => Some((path.clone(), title.clone(), *duration_ms, *subsong)),
            _ => None,
        })
        .unwrap();
    assert_eq!(np.0.as_deref(), Some(files[0].to_str().unwrap()));
    assert_eq!(np.2, Some(30_000));
    // 一般的檔不是分軌：不帶 subsong（帶了的話桌面歌詞會跳過工作目錄與音檔旁兩層）
    assert_eq!(np.3, None);
    // 位置跟著走（每 100 ms 一則）：開播第 1 秒以後的位置對時刻做線性迴歸，速率約 1、殘差小
    let pos = positions_after(&ev, t0);
    let from = pos[0].2 + 1000.0;
    let pts: Vec<(f64, f64)> = pos
        .iter()
        .filter(|p| p.2 >= from)
        .map(|p| (p.2, p.1 as f64))
        .collect();
    assert!(pts.len() >= 20, "位置太少：{}", pts.len());
    let n = pts.len() as f64;
    let (mx, my) = (
        pts.iter().map(|p| p.0).sum::<f64>() / n,
        pts.iter().map(|p| p.1).sum::<f64>() / n,
    );
    let sxy: f64 = pts.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    let sxx: f64 = pts.iter().map(|p| (p.0 - mx).powi(2)).sum();
    let rate = sxy / sxx;
    let resid = pts
        .iter()
        .map(|p| (p.1 - (my + rate * (p.0 - mx))).abs())
        .fold(0.0f64, f64::max);
    assert!(
        (rate - 1.0).abs() < 0.02 && resid < 50.0,
        "位置的速率 {rate:.4}、最大殘差 {resid:.1} ms"
    );
    let baseline = worst_response(&p, || false, 2.0);

    // ② 暫停、續播
    let t = mono_ms();
    p.command("/playpause");
    lyrics.wait("暫停", 5, |ev| state_after(ev, t, PlayState::Pause));
    let t = mono_ms();
    p.command("/playpause");
    lyrics.wait("續播", 5, |ev| state_after(ev, t, PlayState::Play));

    // ③ 下一首
    p.command("/next");
    lyrics.wait("第二首的曲目", 5, |ev| np_ends(ev, "B.wav"));

    // ④ 桌面歌詞不讀：換成不讀的管道。外掛重新連上、寫不進去之後自己斷線重試；主執行緒照常回應
    lyrics.stop();
    let mut stalled = Stalled::new();
    assert!(
        accept_raw(stalled.h[0], 5000),
        "外掛沒有重新連上（不讀的管道）"
    );
    let t_stall = mono_ms();
    let h2 = stalled.second();
    let waiter = std::thread::spawn(move || accept_raw(h2, 20_000));
    let stall_worst = worst_response(&p, || waiter.is_finished(), 22.0);
    let gone = waiter.join().unwrap();
    let gave_up_ms = mono_ms() - t_stall;

    // ⑤ 不讀的狀態下結束
    let exit_ms = p.exit();
    drop(stalled);

    println!(
        "{dir}：開到第一首的曲目 {:.0} ms；位置的速率 {rate:.4}、最大殘差 {resid:.1} ms；主執行緒最慢的回應 正常 {baseline:.1} ms、不讀 {stall_worst:.1} ms；\
         不讀時外掛自己放棄卡住的連線、重新連上＝{gone}（{gave_up_ms:.0} ms 內）；結束 {exit_ms:.0} ms",
        t_np - t0
    );
    assert!(
        stall_worst <= (baseline + RESPONSE_EXTRA_MS).max(RESPONSE_EXTRA_MS)
            && stall_worst <= RESPONSE_MAX_MS,
        "不讀時主執行緒變慢：{stall_worst:.1} ms（正常 {baseline:.1} ms）"
    );
    assert!(
        gone,
        "桌面歌詞不讀時，外掛要在寫入期限後自己斷線（之後每秒重試）"
    );
    assert!(exit_ms <= EXIT_MAX_MS, "結束花了 {exit_ms:.0} ms");
}

#[test]
#[ignore = "會開 foobar2000（cargo xtask adapters e2e）"]
fn fb2k_x64() {
    run("foobar2000");
}

#[test]
#[ignore = "會開 foobar2000（cargo xtask adapters e2e）"]
fn fb2k_x86() {
    run("foobar2000-x86");
}
