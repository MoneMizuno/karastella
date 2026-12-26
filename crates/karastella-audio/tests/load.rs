//! `Player::load`：換一首歌、輸出流不關（真的開預設輸出裝置、靜音）。沒有輸出裝置的機器上略過。
#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::thread::sleep;
use std::time::Duration;

use karastella_audio::events::Events;
use karastella_audio::player::{Command, Pcm, Player, default_output_format};

fn wait_playing(player: &Player) -> Option<karastella_audio::clock::Position> {
    // 電腦忙的時候輸出裝置的回呼可能慢：最多等 3 秒
    for _ in 0..60 {
        if let Some(p) = player.position().filter(|p| p.playing) {
            return Some(p);
        }
        sleep(Duration::from_millis(50));
    }
    None
}

#[test]
fn load_swaps_the_song_without_reopening_and_parks_at_zero() {
    let Ok((rate, _)) = default_output_format() else {
        eprintln!("沒有輸出裝置：略過");
        return;
    };
    let a = Pcm {
        sample_rate: rate,
        channels: 1,
        samples: Arc::from(vec![0.0f32; rate as usize * 4]),
    };
    let player = Player::open(
        a,
        None,
        Duration::from_secs(10),
        Arc::new(Events::new(None)),
    )
    .unwrap();
    player.set_gain(0.0);
    let tb = player.time_base();
    player.send(Command::Play);
    let before = wait_playing(&player).expect("第一首開始播");
    sleep(Duration::from_millis(400));
    assert!(player.position().unwrap().frame > before.frame);

    // 換成兩聲道、2 秒的另一首（聲道數不同：變速器跟著重建）
    let b = Pcm {
        sample_rate: rate,
        channels: 2,
        samples: Arc::from(vec![0.0f32; rate as usize * 2 * 2]),
    };
    player.load(b).unwrap();
    // 換好馬上是暫停在 0
    let p = player.position().unwrap();
    assert!(!p.playing);
    assert_eq!(p.frame.round() as u64, 0);
    assert_eq!(player.frames(), u64::from(rate) * 2);
    // 時間基準照舊（呼叫端手上的複本有效）
    assert_eq!(player.time_base().offset_from(&tb), 0);

    // 播放：從 0 開始往前走
    player.send(Command::Play);
    let start = wait_playing(&player).expect("第二首開始播");
    assert!(start.frame < f64::from(rate), "從頭開始：{}", start.frame);
    sleep(Duration::from_millis(400));
    assert!(player.position().unwrap().frame > start.frame);
    // 播完兩秒停在曲尾（不會繞回第一首的長度）
    sleep(Duration::from_millis(2_300));
    let end = player.position().unwrap();
    assert!(
        end.frame <= f64::from(rate) * 2.0 + 1.0,
        "停在第二首的結尾：{}",
        end.frame
    );
}
