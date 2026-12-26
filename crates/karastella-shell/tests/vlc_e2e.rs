//! 真的 VLC 端對端：工作區的可攜版（x64，`.toolchain/players/vlc/`，有 `portable\`）載入
//! `cargo xtask adapters install vlc` 放進去的**正式建置**的 `libkarastella_plugin.dll`，對正式的 player-bridge 伺服器。
//!
//! 會播兩段很小聲的測試音（VLC 用 dummy 介面、不開視窗）。平常的 `cargo test` 不跑（`#[ignore]`）；
//! 用 `cargo xtask adapters e2e vlc`。
//!
//! 保護：一律加 `--no-one-instance --no-one-instance-when-started-from-file`（不轉交給已經在執行的 VLC、
//! 也不接收其他程式送來的檔）；操作只經**測試自己開的那一個**的遠端控制介面（只聽 127.0.0.1、隨機埠）。其他已經在執行的 VLC
//! 不受影響。
//!
//! 情境：開播（hello 的版本、曲目、狀態、位置）；暫停、續播；變速（位置帶 rate）；跳轉；下一首；桌面歌詞不讀時 VLC 照常回應遠端控制、
//! 外掛自己斷線重試；不讀的狀態下結束也很快。
#![cfg(windows)]
#![allow(
    unsafe_code,
    clippy::unwrap_used,
    clippy::missing_panics_doc,
    clippy::disallowed_methods,
    clippy::disallowed_types
)]

mod e2e_common;

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use e2e_common::{
    EXIT_MAX_MS, Lyrics, ONE_AT_A_TIME, RESPONSE_EXTRA_MS, RESPONSE_MAX_MS, Stalled, accept_raw,
    media, np_ends, positions_after, root, state_after,
};
use karastella_core::bridge::{Event, PlayState};
use karastella_shell::mono_ms;

fn exe() -> PathBuf {
    root().join(".toolchain/players/vlc/vlc.exe")
}

struct Player {
    child: Option<Child>,
    rc: BufReader<TcpStream>,
}

impl Player {
    fn launch(files: &[PathBuf; 2]) -> Player {
        let exe = exe();
        assert!(exe.is_file(), "找不到 {}", exe.display());
        assert!(
            exe.with_file_name("plugins")
                .join("control")
                .join("libkarastella_plugin.dll")
                .is_file(),
            "可攜版裡沒有外掛：先跑 cargo xtask adapters install vlc"
        );
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let child = Command::new(&exe)
            .args([
                "-I",
                "dummy",
                "--dummy-quiet",
                "--extraintf=karastella:rc",
                &format!("--rc-host=127.0.0.1:{port}"),
                "--rc-quiet",
                "--no-qt-privacy-ask",
                "--no-media-library",
                "--no-video",
                "--no-one-instance",
                "--no-one-instance-when-started-from-file",
                "--reset-plugins-cache",
            ])
            .args(files)
            .current_dir(exe.parent().unwrap())
            .spawn()
            .unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        let stream = loop {
            if let Ok(s) = TcpStream::connect(("127.0.0.1", port)) {
                break s;
            }
            assert!(Instant::now() < end, "連不上 VLC 的遠端控制（埠 {port}）");
            std::thread::sleep(Duration::from_millis(100));
        };
        stream
            .set_read_timeout(Some(Duration::from_millis(2000)))
            .unwrap();
        Player {
            child: Some(child),
            rc: BufReader::new(stream),
        }
    }

    fn pid(&self) -> u32 {
        self.child.as_ref().unwrap().id()
    }

    /// 送一行指令給測試開的那一個 VLC。
    fn command(&mut self, cmd: &str) {
        let alive = self
            .child
            .as_mut()
            .is_some_and(|c| c.try_wait().ok().flatten().is_none());
        assert!(alive, "測試開的 VLC 已經結束，不送 {cmd}");
        let s = self.rc.get_mut();
        s.write_all(format!("{cmd}\n").as_bytes()).unwrap();
        s.flush().unwrap();
    }

    /// 遠端控制的回應時間（毫秒）：送 get_time、讀回一行數字。
    fn response_ms(&mut self) -> Option<f64> {
        let t = mono_ms();
        self.command("get_time");
        let mut line = String::new();
        loop {
            line.clear();
            if self.rc.read_line(&mut line).ok()? == 0 {
                return None;
            }
            if line
                .trim()
                .trim_start_matches('>')
                .trim()
                .parse::<i64>()
                .is_ok()
            {
                return Some(mono_ms() - t);
            }
        }
    }

    fn exit(mut self) -> f64 {
        let t = mono_ms();
        self.command("quit");
        let mut child = self.child.take().unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            if child.try_wait().unwrap().is_some() {
                return mono_ms() - t;
            }
            if Instant::now() > end {
                let _ = child.kill();
                panic!("VLC 20 秒內沒有結束");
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
            let _ = self.rc.get_mut().write_all(b"quit\n");
            let end = Instant::now() + Duration::from_secs(5);
            while c.try_wait().ok().flatten().is_none() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        let _ = c.kill();
        let _ = c.wait();
    }
}

fn worst_response(p: &mut Player, done: impl Fn() -> bool, secs: f64) -> f64 {
    let end = mono_ms() + secs * 1000.0;
    let mut worst = 0.0f64;
    let mut n = 0;
    while mono_ms() < end && !done() {
        if let Some(ms) = p.response_ms() {
            worst = worst.max(ms);
            n += 1;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(n > 5, "量不到遠端控制的回應");
    worst
}

#[test]
#[ignore = "會開 VLC（cargo xtask adapters e2e vlc）"]
fn vlc_x64() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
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
        .expect("來源清單裡有這個 VLC");
    assert_eq!(me.player, "vlc");
    assert_eq!(me.adapter_version.as_deref(), Some("0.1.0"));
    assert!(
        me.player_version
            .as_deref()
            .is_some_and(|v| v.starts_with("3.0")),
        "{:?}",
        me.player_version
    );
    let np = ev
        .iter()
        .find_map(|(_, e)| match e {
            Event::NowPlaying {
                path, duration_ms, ..
            } => Some((path.clone(), *duration_ms)),
            _ => None,
        })
        .unwrap();
    assert_eq!(np.0.as_deref(), Some(files[0].to_str().unwrap()));
    assert!(
        np.1.is_some_and(|d| d.abs_diff(30_000) <= 50),
        "長度 {:?}",
        np.1
    );
    let pos = positions_after(&ev, t0);
    let from = pos[0].2 + 1000.0;
    let pts: Vec<(f64, f64)> = pos
        .iter()
        .filter(|p| p.2 >= from)
        .map(|p| (p.2, p.1 as f64))
        .collect();
    assert!(pts.len() >= 8, "位置太少：{}", pts.len());
    let n = pts.len() as f64;
    let (mx, my) = (
        pts.iter().map(|p| p.0).sum::<f64>() / n,
        pts.iter().map(|p| p.1).sum::<f64>() / n,
    );
    let sxy: f64 = pts.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    let sxx: f64 = pts.iter().map(|p| (p.0 - mx).powi(2)).sum();
    let rate = sxy / sxx;
    assert!((rate - 1.0).abs() < 0.03, "位置的速率 {rate:.4}");
    let baseline = worst_response(&mut p, || false, 2.0);

    // ② 暫停、續播（rc 的 pause 是切換）
    let t = mono_ms();
    p.command("pause");
    lyrics.wait("暫停", 5, |ev| state_after(ev, t, PlayState::Pause));
    let t = mono_ms();
    p.command("pause");
    lyrics.wait("續播", 5, |ev| state_after(ev, t, PlayState::Play));

    // ②b 變速：rc 的 faster（VLC 的速率表 1.0 的下一檔是 1.5）→ 位置帶 rate 1.5；
    // normal → 帶 1.0。VLC 3.0 的 rc 沒有「rate」指令（回「未知的命令」；照可攜版 3.0.24 的 help 改）
    let t = mono_ms();
    p.command("faster");
    lyrics.wait("變速 1.5 的位置", 5, |ev| {
        ev.iter().any(|(at, e)| {
            *at >= t && matches!(e, Event::Position { rate: Some(r), .. } if (r - 1.5).abs() < 0.01)
        })
    });
    let t = mono_ms();
    p.command("normal");
    lyrics.wait("回到原速的位置", 5, |ev| {
        ev.iter().any(|(at, e)| {
            *at >= t && matches!(e, Event::Position { rate: Some(r), .. } if (r - 1.0).abs() < 0.01)
        })
    });

    // ③ 跳轉
    let t = mono_ms();
    p.command("seek 20");
    lyrics.wait("跳轉", 5, |ev| {
        ev.iter().any(|(at, e)| {
            *at >= t && matches!(e, Event::Seek { pos_ms, .. } if pos_ms.abs_diff(20_000) <= 500)
        })
    });

    // ④ 下一首
    p.command("next");
    lyrics.wait("第二首的曲目", 5, |ev| np_ends(ev, "B.wav"));

    // ⑤ 桌面歌詞不讀：外掛在自己的執行緒上，VLC 照常回應
    lyrics.stop();
    let mut stalled = Stalled::new();
    assert!(
        accept_raw(stalled.h[0], 5000),
        "外掛沒有重新連上（不讀的管道）"
    );
    let t_stall = mono_ms();
    let h2 = stalled.second();
    let waiter = std::thread::spawn(move || accept_raw(h2, 20_000));
    let stall_worst = worst_response(&mut p, || waiter.is_finished(), 22.0);
    let gone = waiter.join().unwrap();
    let gave_up_ms = mono_ms() - t_stall;

    // ⑥ 不讀的狀態下結束
    let exit_ms = p.exit();
    drop(stalled);

    println!(
        "VLC：開到第一首的曲目 {:.0} ms；位置的速率 {rate:.4}；遠端控制最慢的回應 正常 {baseline:.1} ms、不讀 {stall_worst:.1} ms；\
         不讀時外掛自己放棄卡住的連線、重新連上＝{gone}（{gave_up_ms:.0} ms 內）；結束 {exit_ms:.0} ms",
        t_np - t0
    );
    assert!(
        stall_worst <= (baseline + RESPONSE_EXTRA_MS).max(RESPONSE_EXTRA_MS)
            && stall_worst <= RESPONSE_MAX_MS,
        "不讀時 VLC 變慢：{stall_worst:.1} ms（正常 {baseline:.1} ms）"
    );
    assert!(gone, "桌面歌詞不讀時，外掛要在寫入期限後自己斷線");
    assert!(exit_ms <= EXIT_MAX_MS, "結束花了 {exit_ms:.0} ms");
}
