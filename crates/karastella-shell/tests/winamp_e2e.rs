//! 真的 Winamp 端對端：工作區的可攜版（x86，`.toolchain/players/winamp/`）載入
//! `cargo xtask adapters install winamp` 放進去的**正式建置**的 `gen_karastella.dll`，對正式的 player-bridge 伺服器。
//!
//! 會開 Winamp 的視窗、播兩段很小聲的測試音。平常的 `cargo test` 不跑（`#[ignore]`）；用 `cargo xtask adapters e2e winamp`。
//!
//! 保護：工作區以外的 Winamp 在執行時不跑（Winamp 是單一執行個體，你的檔會被轉交）；
//! 播放器一律照**測試自己開的行程 pid** 找它的主視窗送訊息（不用命令列轉交）；測試期間偵測到別的 Winamp 就中止。
//!
//! 情境：開播（hello 的版本、曲目、狀態、位置）；暫停、續播；跳轉；下一首；桌面歌詞不讀時 Winamp 的主執行緒照常
//! 回應、外掛自己斷線重試；不讀的狀態下結束也很快。
#![cfg(windows)]
#![allow(
    unsafe_code,
    clippy::unwrap_used,
    clippy::missing_panics_doc,
    clippy::disallowed_methods
)]

mod e2e_common;

use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use e2e_common::{
    EXIT_MAX_MS, Lyrics, ONE_AT_A_TIME, RESPONSE_EXTRA_MS, RESPONSE_MAX_MS, Stalled, accept_raw,
    media, np_ends, positions_after, root, state_after,
};
use karastella_core::bridge::{Event, PlayState};
use karastella_shell::mono_ms;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetWindowThreadProcessId, PostMessageW, SMTO_ABORTIFHUNG,
    SendMessageTimeoutW, WM_CLOSE, WM_COMMAND, WM_NULL, WM_USER,
};
use windows::core::BOOL;

/// Winamp 的指令（gen_tray/WINAMPCMD.H）與 IPC（wa_ipc.h）。
const WINAMP_PAUSE: usize = 40046;
const WINAMP_NEXT: usize = 40048;
const WM_WA_IPC: u32 = WM_USER;
const IPC_JUMPTOTIME: isize = 106;

fn exe() -> PathBuf {
    root().join(".toolchain/players/winamp/winamp.exe")
}

/// 工作區以外的 winamp.exe（完整路徑不是工作區的那一個）。
fn foreign_winamp() -> Vec<String> {
    let mine = std::fs::canonicalize(exe()).unwrap_or_else(|_| exe());
    let out = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            "Get-Process winamp -ErrorAction SilentlyContinue | ForEach-Object { $_.Path }",
        ])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .filter(|l| std::fs::canonicalize(l).unwrap_or_else(|_| PathBuf::from(l)) != mine)
        .map(str::to_owned)
        .collect()
}

struct Player {
    child: Option<Child>,
}

impl Player {
    fn launch(files: &[PathBuf; 2]) -> Player {
        let exe = exe();
        assert!(exe.is_file(), "找不到 {}", exe.display());
        assert!(
            exe.with_file_name("Plugins")
                .join("gen_karastella.dll")
                .is_file(),
            "可攜版裡沒有外掛：先跑 cargo xtask adapters install winamp"
        );
        // 設定與播放清單放在可攜版自己的 Settings\（SP8 的做法；不寫使用者資料夾）
        let settings = exe.with_file_name("Settings");
        // Winamp 自己的記錄檔寫在 %APPDATA%\Winamp\：只給這個 Winamp 看工作區裡的 APPDATA
        let appdata = exe.with_file_name("appdata");
        std::fs::create_dir_all(&appdata).unwrap();
        let child = Command::new(&exe)
            .env("APPDATA", &appdata)
            .arg(format!("/INIDIR={}", settings.display()))
            .arg(format!("/M3UDIR={}", settings.display()))
            .args(files)
            .current_dir(exe.parent().unwrap())
            .spawn()
            .unwrap();
        Player { child: Some(child) }
    }

    fn pid(&self) -> u32 {
        self.child.as_ref().unwrap().id()
    }

    fn alive(&mut self) -> bool {
        self.child
            .as_mut()
            .is_some_and(|c| c.try_wait().ok().flatten().is_none())
    }

    /// 測試開的那一個的主視窗（類別 `Winamp v1.x`）。
    fn main_window(&self) -> Option<HWND> {
        main_window(self.pid())
    }

    /// 送給測試開的那一個（別的 Winamp 出現就中止：你的檔可能被轉交進來）。
    fn send(&mut self, msg: u32, w: usize, l: isize) {
        assert!(self.alive(), "測試開的 Winamp 已經結束");
        let others = foreign_winamp();
        assert!(
            others.is_empty(),
            "測試期間有別的 Winamp 在執行：{others:?}，中止"
        );
        let hwnd = self.main_window().expect("找不到測試開的 Winamp 的主視窗");
        let mut r = 0usize;
        let ok = unsafe {
            SendMessageTimeoutW(
                hwnd,
                msg,
                WPARAM(w),
                LPARAM(l),
                SMTO_ABORTIFHUNG,
                5000,
                Some(&mut r),
            )
        };
        assert!(ok.0 != 0, "Winamp 沒有回應訊息 {msg}");
    }

    fn response_ms(&self) -> Option<f64> {
        let hwnd = self.main_window()?;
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

    fn exit(mut self) -> f64 {
        let t = mono_ms();
        if let Some(h) = self.main_window() {
            unsafe {
                let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        let mut child = self.child.take().unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            if child.try_wait().unwrap().is_some() {
                return mono_ms() - t;
            }
            if Instant::now() > end {
                let _ = child.kill();
                panic!("Winamp 20 秒內沒有結束");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let Some(mut c) = self.child.take() else {
            return;
        };
        if c.try_wait().ok().flatten().is_none() {
            if let Some(h) = main_window(c.id()) {
                unsafe {
                    let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            let end = Instant::now() + Duration::from_secs(5);
            while c.try_wait().ok().flatten().is_none() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        let _ = c.kill();
        let _ = c.wait();
    }
}

fn main_window(pid: u32) -> Option<HWND> {
    struct Find {
        pid: u32,
        found: Option<HWND>,
    }
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
        let f = unsafe { &mut *(lp.0 as *mut Find) };
        let mut p = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut p)) };
        if p == f.pid {
            let mut buf = [0u16; 64];
            let n = unsafe { GetClassNameW(hwnd, &mut buf) };
            if String::from_utf16_lossy(&buf[..usize::try_from(n).unwrap_or(0)]) == "Winamp v1.x" {
                f.found = Some(hwnd);
                return BOOL(0);
            }
        }
        BOOL(1)
    }
    let mut f = Find { pid, found: None };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(std::ptr::from_mut(&mut f) as isize));
    }
    f.found
}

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

/// 使用者資料夾裡 Winamp 的記錄檔（大小、修改時間）；唯讀。
fn real_log_state() -> Option<(u64, std::time::SystemTime)> {
    let p = PathBuf::from(std::env::var_os("APPDATA")?)
        .join("Winamp")
        .join("winamp.log");
    let m = std::fs::metadata(p).ok()?;
    Some((m.len(), m.modified().ok()?))
}

#[test]
#[ignore = "會開 Winamp（cargo xtask adapters e2e winamp）"]
fn winamp_x86() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // Winamp 每次啟動都會附加 %APPDATA%\Winamp\winamp.log（`paths.ini`、`/INIDIR=` 管不到）：
    // 啟動時只給它看工作區裡的 APPDATA，最後比對使用者資料夾裡那個檔沒被碰到
    let real_log = real_log_state();
    let others = foreign_winamp();
    assert!(
        others.is_empty(),
        "工作區以外的 Winamp 在執行（{others:?}）：為了不打擾它，這個測試不跑"
    );
    let files = media();
    let lyrics = Lyrics::start();
    let t0 = mono_ms();
    let mut p = Player::launch(&files);

    // ① 開播
    let t_np = lyrics.wait("第一首的曲目", 30, |ev| np_ends(ev, "A.wav"));
    lyrics.wait("播放中", 10, |ev| state_after(ev, t0, PlayState::Play));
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
        .expect("來源清單裡有這個 Winamp");
    assert_eq!(me.player, "winamp");
    assert_eq!(me.adapter_version.as_deref(), Some("0.1.0"));
    assert!(
        me.player_version
            .as_deref()
            .is_some_and(|v| v.starts_with("5.")),
        "{:?}",
        me.player_version
    );
    let np = ev
        .iter()
        .find_map(|(_, e)| match e {
            Event::NowPlaying {
                path,
                duration_ms,
                subsong,
                ..
            } => Some((path.clone(), *duration_ms, *subsong)),
            _ => None,
        })
        .unwrap();
    assert_eq!(np.0.as_deref(), Some(files[0].to_str().unwrap()));
    assert!(
        np.1.is_some_and(|d| d.abs_diff(30_000) <= 50),
        "長度 {:?}",
        np.1
    );
    assert_eq!(np.2, None);
    // 位置跟著走：開播第 1 秒以後的位置對時刻做線性迴歸
    let pos = positions_after(&ev, t0);
    let from = pos[0].2 + 1000.0;
    let pts: Vec<(f64, f64)> = pos
        .iter()
        .filter(|p| p.2 >= from)
        .map(|p| (p.2, p.1 as f64))
        .collect();
    assert!(pts.len() >= 10, "位置太少：{}", pts.len());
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
        (rate - 1.0).abs() < 0.02 && resid < 60.0,
        "位置的速率 {rate:.4}、最大殘差 {resid:.1} ms"
    );
    let baseline = worst_response(&p, || false, 2.0);

    // ② 暫停、續播（Winamp 的「暫停」是切換）
    let t = mono_ms();
    p.send(WM_COMMAND, WINAMP_PAUSE, 0);
    lyrics.wait("暫停", 5, |ev| state_after(ev, t, PlayState::Pause));
    let t = mono_ms();
    p.send(WM_COMMAND, WINAMP_PAUSE, 0);
    lyrics.wait("續播", 5, |ev| state_after(ev, t, PlayState::Play));

    // ③ 跳轉（Winamp 沒有跳轉事件：外掛照「位置和預期差超過半秒」判斷）
    let t = mono_ms();
    p.send(WM_WA_IPC, 20_000, IPC_JUMPTOTIME);
    lyrics.wait("跳轉", 5, |ev| {
        ev.iter().any(|(at, e)| {
            *at >= t && matches!(e, Event::Seek { pos_ms, .. } if pos_ms.abs_diff(20_000) <= 500)
        })
    });

    // ④ 下一首
    p.send(WM_COMMAND, WINAMP_NEXT, 0);
    lyrics.wait("第二首的曲目", 5, |ev| np_ends(ev, "B.wav"));

    // ⑤ 桌面歌詞不讀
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

    // ⑥ 不讀的狀態下結束
    let exit_ms = p.exit();
    drop(stalled);

    println!(
        "Winamp：開到第一首的曲目 {:.0} ms；位置的速率 {rate:.4}、最大殘差 {resid:.1} ms；主執行緒最慢的回應 正常 {baseline:.1} ms、\
         不讀 {stall_worst:.1} ms；不讀時外掛自己放棄卡住的連線、重新連上＝{gone}（{gave_up_ms:.0} ms 內）；結束 {exit_ms:.0} ms",
        t_np - t0
    );
    assert!(
        stall_worst <= (baseline + RESPONSE_EXTRA_MS).max(RESPONSE_EXTRA_MS)
            && stall_worst <= RESPONSE_MAX_MS,
        "不讀時主執行緒變慢：{stall_worst:.1} ms（正常 {baseline:.1} ms）"
    );
    assert!(gone, "桌面歌詞不讀時，外掛要在寫入期限後自己斷線");
    assert!(exit_ms <= EXIT_MAX_MS, "結束花了 {exit_ms:.0} ms");
    // 使用者資料夾裡 Winamp 的記錄檔沒有被碰到
    assert_eq!(
        real_log_state(),
        real_log,
        "Winamp 寫了使用者資料夾裡的 winamp.log"
    );
}
