//! `Player::reopen_default`：真的開預設輸出裝置（靜音）。沒有輸出裝置的機器上略過。
#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::thread::sleep;
use std::time::Duration;

use karastella_audio::events::{Events, StopReason};
use karastella_audio::player::{Command, Pcm, Player, default_output_format};

#[test]
fn reopen_keeps_clock_and_parks_where_sound_stopped() {
    let Ok((rate, _)) = default_output_format() else {
        eprintln!("沒有輸出裝置：略過");
        return;
    };
    let frames = rate as usize * 4;
    let pcm = Pcm {
        sample_rate: rate,
        channels: 1,
        samples: Arc::from(vec![0.0f32; frames]),
    };
    let player = Player::open(
        pcm,
        None,
        Duration::from_secs(10),
        Arc::new(Events::new(None)),
    )
    .unwrap();
    player.set_gain(0.0);
    let tb_before = player.time_base();
    player.send(Command::Rate(0.75));
    player.send(Command::Play);
    sleep(Duration::from_millis(600));
    // 電腦忙的時候（完整檢查同時在編譯）輸出裝置的第一批回呼可能還沒到：最多再等 3 秒拿到位置
    let mut before = player.position();
    for _ in 0..60 {
        if before.as_ref().is_some_and(|p| p.playing) {
            break;
        }
        sleep(Duration::from_millis(50));
        before = player.position();
    }
    let before = before.unwrap();
    assert!(before.playing);
    // 當作裝置被拔掉：呼叫端取走原因後重開
    player.events().simulate_stop(StopReason::DeviceRemoved);
    assert_eq!(
        player.events().take_stopped(),
        Some(StopReason::DeviceRemoved)
    );
    player.reopen_default().unwrap();
    let parked = player.position().unwrap();
    assert!(!parked.playing, "重開後停著");
    let ms = |f: f64| f * 1000.0 / f64::from(rate);
    // 停在聲音停下的地方：和重開前讀到的位置差不到 0.2 秒（最新一批錨點在未來一點點）
    assert!(
        (ms(parked.frame) - ms(before.frame)).abs() < 200.0,
        "{} vs {}",
        ms(parked.frame),
        ms(before.frame)
    );
    assert!(player.events().take_stopped().is_none());
    // 先前複製出來的時間基準照樣有效
    assert!(tb_before.now_ns().abs_diff(player.now_ns()) < 1_000_000);
    // 再播：位置往前走，速率照重開前的 0.75
    sleep(Duration::from_millis(200));
    player.send(Command::Play);
    sleep(Duration::from_millis(800));
    let after = player.position().unwrap();
    assert!(after.playing);
    assert!((after.rate - 0.75).abs() < 1e-9, "速率 {}", after.rate);
    let gained = ms(after.frame) - ms(parked.frame);
    assert!(
        gained > 300.0 && gained < 800.0,
        "播了 {gained} ms 的歌曲時間"
    );
    // 位置照牆鐘走（時間域沒有跳）：再過 500 ms，歌曲時間多 375 ms 左右
    let a = player.position().unwrap();
    sleep(Duration::from_millis(500));
    let b = player.position().unwrap();
    let d = ms(b.frame) - ms(a.frame);
    assert!((d - 375.0).abs() < 60.0, "500 ms 牆鐘走了 {d} ms 歌曲時間");
    eprintln!(
        "重開前 {:.0} ms、停在 {:.0} ms、再播 0.8 秒後 {:.0} ms；裝置 {}",
        ms(before.frame),
        ms(parked.frame),
        ms(after.frame),
        player.current_device_name()
    );
}
