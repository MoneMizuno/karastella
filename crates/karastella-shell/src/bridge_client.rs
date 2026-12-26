//! 把「播放器現在的樣子」當成一個播放器外掛，送進自己程式（或自己的另一個行程）的 player-bridge：協定是第 1 版
//! （plugin-ipc §2），**不改協定**——每一則都必須通過核心的 `bridge::parse`（單元測試逐則驗）。
//! 用在 Android 主 App 自己播的歌與別的音樂 App，以及 Linux 桌面環境的播放器資訊（[`crate::mpris`]）。
//!
//! - [`Reporter`]：純邏輯——給它「現在的時刻與播放器的樣子」，它決定要送哪幾行（hello、now_playing、state、seek、
//!   position、ping）。和平台無關，在 Windows 跑單元測試。
//! - [`Link`]：Unix 抽象命名空間 socket 的連線（只在 Linux／Android）；斷了就下次再連，連上後 [`Reporter::reset`] 重送。
//!
//! 節奏（照 plugin-ipc §3 與外掛的做法）：播放中每 [`POSITION_MS`] 送一次 `position`；狀態一變就送 `state`；
//! 位置和推算的差超過 [`SEEK_SLACK_MS`] 算跳轉、送 `seek`；[`PING_MS`] 內什麼都沒送就送 `ping`。

use serde_json::json;

/// 播放中多久送一次位置（毫秒）。
pub const POSITION_MS: f64 = 200.0;
/// 多久沒送任何東西就送 ping（協定：2 秒內沒送過任何訊息就送；這裡留一點餘裕）。
pub const PING_MS: f64 = 1_500.0;
/// 位置和照時間推算的差超過這個就算跳轉（毫秒）。
pub const SEEK_SLACK_MS: f64 = 300.0;
fn line(v: &serde_json::Value) -> Vec<u8> {
    let mut b = serde_json::to_vec(v).unwrap_or_default();
    b.push(b'\n');
    b
}

/// 播放器現在的樣子。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    /// 音檔的路徑（App 資料夾裡的；浮動歌詞照它找同名歌詞）。別的 App 的歌沒有路徑。
    pub path: Option<String>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub duration_ms: Option<u64>,
    pub playing: bool,
    /// 播放器的位置（毫秒）
    pub pos_ms: u64,
    /// 播放速率（協定的 `rate`；`None`＝不知道，照正常速度）
    pub rate: Option<f64>,
}

impl Snapshot {
    /// 有沒有在放東西（有路徑或有曲名）。
    fn has_track(&self) -> bool {
        self.path.is_some() || self.title.is_some()
    }

    /// 換曲的判斷：路徑、曲名、演唱者其中之一變了。
    fn key(&self) -> Option<(Option<String>, Option<String>, Option<String>)> {
        self.has_track()
            .then(|| (self.path.clone(), self.title.clone(), self.artist.clone()))
    }
}

/// 決定要送哪幾行。
#[derive(Debug)]
pub struct Reporter {
    /// `hello.player`（核心的規則：英數與 `-`、最多 32 字）
    player: String,
    hello_sent: bool,
    /// 已經送過 now_playing 的那一首
    track: Option<(Option<String>, Option<String>, Option<String>)>,
    /// 已經送過的狀態
    playing: Option<bool>,
    /// 上一次送位置的時刻與位置（推算跳轉用）
    last_pos: Option<(f64, u64)>,
    /// 上一次送的速率
    rate: Option<f64>,
    /// 上一次送任何東西的時刻
    last_any: Option<f64>,
    /// 下一次送了之後要不要把 now_playing、state 標成重送（重新連上時）
    replay: bool,
}

impl Reporter {
    /// 用這個播放器名稱回報。
    #[must_use]
    pub fn for_player(player: &str) -> Reporter {
        Reporter {
            player: player.to_string(),
            hello_sent: false,
            track: None,
            playing: None,
            last_pos: None,
            rate: None,
            last_any: None,
            replay: false,
        }
    }

    /// 重新連上：全部重送（now_playing、state 帶 `replay: true`，不算活動）。
    pub fn reset(&mut self) {
        *self = Reporter {
            replay: true,
            ..Reporter::for_player(&self.player)
        };
    }

    /// 這一刻要送的行（`now`＝單調時鐘的毫秒，和 `mono_clock_ms` 同一個時鐘）。
    pub fn step(&mut self, now: f64, s: &Snapshot) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        if !self.hello_sent {
            out.push(line(
                &json!({"v": 1, "type": "hello", "player": self.player}),
            ));
            self.hello_sent = true;
        }
        let replay = self.replay;
        let key = s.key();
        if key != self.track {
            if s.has_track() {
                let mut v = json!({"v": 1, "type": "now_playing"});
                if let Some(p) = &s.path {
                    v["path"] = json!(p);
                }
                if let Some(t) = &s.title {
                    v["title"] = json!(t);
                }
                if let Some(a) = &s.artist {
                    v["artist"] = json!(a);
                }
                if let Some(d) = s.duration_ms {
                    v["duration_ms"] = json!(d);
                }
                if replay {
                    v["replay"] = json!(true);
                }
                out.push(line(&v));
                // 換曲：狀態與位置的基準都重來
                self.playing = None;
                self.last_pos = None;
            } else {
                // 不放了
                out.push(line(
                    &json!({"v": 1, "type": "state", "state": "stop", "mono_clock_ms": now}),
                ));
                self.playing = Some(false);
                self.last_pos = None;
            }
            self.track = key;
        }
        if s.has_track() {
            if self.playing != Some(s.playing) {
                let mut v = json!({"v": 1, "type": "state", "state": if s.playing { "play" } else { "pause" }, "mono_clock_ms": now});
                if replay {
                    v["replay"] = json!(true);
                }
                out.push(line(&v));
                self.playing = Some(s.playing);
                // 狀態變了：馬上送一次位置當新的基準
                out.push(self.position(now, s));
            } else if let Some((t0, p0)) = self.last_pos {
                let speed = self.rate.unwrap_or(1.0);
                let expect = p0 as f64 + if s.playing { (now - t0) * speed } else { 0.0 };
                if (s.pos_ms as f64 - expect).abs() > SEEK_SLACK_MS {
                    out.push(line(
                        &json!({"v": 1, "type": "seek", "pos_ms": s.pos_ms, "mono_clock_ms": now}),
                    ));
                    out.push(self.position(now, s));
                } else if s.playing && (now - t0 >= POSITION_MS || s.rate != self.rate) {
                    // 速率一變就送，不等下一次：掃光才會馬上照新的速度走
                    out.push(self.position(now, s));
                }
            } else {
                out.push(self.position(now, s));
            }
        }
        if out.is_empty() && self.last_any.is_some_and(|t| now - t >= PING_MS) {
            out.push(line(&json!({"v": 1, "type": "ping"})));
        }
        if !out.is_empty() {
            self.last_any = Some(now);
            self.replay = false;
        }
        out
    }

    /// 一則位置（知道速率時一起送），並記成新的基準。
    fn position(&mut self, now: f64, s: &Snapshot) -> Vec<u8> {
        self.last_pos = Some((now, s.pos_ms));
        self.rate = s.rate;
        let mut v = json!({"v": 1, "type": "position", "pos_ms": s.pos_ms, "mono_clock_ms": now});
        if let Some(r) = s.rate {
            v["rate"] = json!(r);
        }
        line(&v)
    }

    /// 關掉之前送的最後一行（播放器關閉）。
    #[must_use]
    pub fn bye() -> Vec<u8> {
        line(&json!({"v": 1, "type": "bye"}))
    }
}

/// 連到浮動歌詞的 Hub（Unix 抽象命名空間 socket；只在 Linux／Android）。斷了就丟掉，下次 [`Link::send`] 再連。
#[cfg(any(target_os = "linux", target_os = "android"))]
pub struct Link {
    name: String,
    stream: Option<std::os::unix::net::UnixStream>,
}

#[cfg(any(target_os = "linux", target_os = "android"))]
impl Link {
    /// `name`：伺服器的名稱（[`crate::bridge::pipe_name`]）；要送的時候才連。
    pub fn new(name: impl Into<String>) -> Link {
        Link {
            name: name.into(),
            stream: None,
        }
    }

    fn connect(&self) -> Option<std::os::unix::net::UnixStream> {
        #[cfg(target_os = "android")]
        use std::os::android::net::SocketAddrExt;
        #[cfg(target_os = "linux")]
        use std::os::linux::net::SocketAddrExt;
        let a = std::os::unix::net::SocketAddr::from_abstract_name(self.name.as_bytes()).ok()?;
        let s = std::os::unix::net::UnixStream::connect_addr(&a).ok()?;
        s.set_write_timeout(Some(std::time::Duration::from_millis(200)))
            .ok()?;
        s.set_nonblocking(false).ok()?;
        Some(s)
    }

    /// 送這一輪的行；沒連上時先連（連上了就 `reporter.reset()`、照新的一輪重算）。回傳現在有沒有連著。
    pub fn pump(&mut self, reporter: &mut Reporter, now: f64, snap: &Snapshot) -> bool {
        use std::io::{Read, Write};
        if self.stream.is_none() {
            let Some(s) = self.connect() else {
                return false;
            };
            self.stream = Some(s);
            reporter.reset();
        }
        let lines = reporter.step(now, snap);
        let Some(s) = self.stream.as_mut() else {
            return false;
        };
        for l in lines {
            if s.write_all(&l).is_err() {
                self.stream = None;
                return false;
            }
        }
        // 對方送來的（welcome 等）讀掉丟棄；對方關了就斷
        let _ = s.set_nonblocking(true);
        let mut buf = [0u8; 4096];
        let gone = match s.read(&mut buf) {
            Ok(0) => true,
            Ok(_) => false,
            Err(e) => e.kind() != std::io::ErrorKind::WouldBlock,
        };
        let _ = s.set_nonblocking(false);
        if gone {
            self.stream = None;
        }
        !gone
    }

    /// 播放器關閉：送 bye、斷線。
    pub fn close(&mut self) {
        use std::io::Write;
        if let Some(mut s) = self.stream.take() {
            let _ = s.write_all(&Reporter::bye());
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const PLAYER: &str = "app";
    const PLAYER_MEDIA: &str = "android-media";
    use karastella_core::bridge::{Msg, PlayState, parse};

    fn msgs(lines: &[Vec<u8>]) -> Vec<Msg> {
        lines
            .iter()
            .map(|l| {
                assert_eq!(l.last(), Some(&b'\n'));
                parse(&l[..l.len() - 1])
                    .unwrap_or_else(|e| panic!("{e:?}：{}", String::from_utf8_lossy(l)))
            })
            .collect()
    }

    fn snap(playing: bool, pos: u64) -> Snapshot {
        Snapshot {
            path: Some("/data/x/song.mp3".into()),
            title: Some("t".into()),
            artist: None,
            duration_ms: Some(30_000),
            playing,
            pos_ms: pos,
            rate: None,
        }
    }

    #[test]
    fn first_round_says_hello_track_state_and_position() {
        let mut r = Reporter::for_player(PLAYER);
        let m = msgs(&r.step(1_000.0, &snap(true, 0)));
        assert!(matches!(&m[0], Msg::Hello { v: 1, player, .. } if player == PLAYER));
        assert!(
            matches!(&m[1], Msg::NowPlaying { path: Some(p), duration_ms: Some(30_000), replay: false, .. } if p == "/data/x/song.mp3")
        );
        assert!(
            matches!(m[2], Msg::State { state: PlayState::Play, mono_clock_ms: Some(t), replay: false } if t == 1_000.0)
        );
        assert!(matches!(m[3], Msg::Position { pos_ms: 0, .. }));
        assert_eq!(m.len(), 4);
    }

    #[test]
    fn positions_are_paced_and_seeks_detected() {
        let mut r = Reporter::for_player(PLAYER);
        r.step(0.0, &snap(true, 0));
        assert!(r.step(100.0, &snap(true, 100)).is_empty(), "還不到 200 ms");
        assert!(matches!(
            msgs(&r.step(200.0, &snap(true, 200)))[..],
            [Msg::Position { pos_ms: 200, .. }]
        ));
        // 位置突然跳 5 秒：seek＋position
        let m = msgs(&r.step(300.0, &snap(true, 5_300)));
        assert!(
            matches!(
                m[..],
                [
                    Msg::Seek { pos_ms: 5_300, .. },
                    Msg::Position { pos_ms: 5_300, .. }
                ]
            ),
            "{m:?}"
        );
    }

    #[test]
    fn the_rate_goes_with_the_position() {
        let at = |pos, rate| Snapshot {
            rate: Some(rate),
            ..snap(true, pos)
        };
        let mut r = Reporter::for_player(PLAYER);
        let m = msgs(&r.step(0.0, &at(0, 1.0)));
        assert!(matches!(m.last(), Some(Msg::Position { rate: Some(v), .. }) if *v == 1.0));
        // 改成 0.5 倍：不等 200 ms，馬上送
        let m = msgs(&r.step(50.0, &at(50, 0.5)));
        assert!(
            matches!(m[..], [Msg::Position { pos_ms: 50, rate: Some(v), .. }] if v == 0.5),
            "{m:?}"
        );
        // 照 0.5 倍往前推，不會被當成跳轉（正常速度推算會差 500 ms）
        let m = msgs(&r.step(1_050.0, &at(550, 0.5)));
        assert!(
            matches!(m[..], [Msg::Position { pos_ms: 550, .. }]),
            "{m:?}"
        );
    }

    #[test]
    fn pause_resume_stop_and_ping() {
        let mut r = Reporter::for_player(PLAYER);
        r.step(0.0, &snap(true, 0));
        let m = msgs(&r.step(500.0, &snap(false, 500)));
        assert!(matches!(
            m[0],
            Msg::State {
                state: PlayState::Pause,
                ..
            }
        ));
        // 暫停中不送位置；1.5 秒沒送就 ping
        assert!(r.step(1_000.0, &snap(false, 500)).is_empty());
        assert!(matches!(
            msgs(&r.step(2_100.0, &snap(false, 500)))[..],
            [Msg::Ping]
        ));
        // 不放了：stop
        let stop = Snapshot::default();
        assert!(matches!(
            msgs(&r.step(2_200.0, &stop))[..],
            [Msg::State {
                state: PlayState::Stop,
                ..
            }]
        ));
    }

    #[test]
    fn media_sessions_without_a_path_change_track_by_title() {
        // 別的 App 的歌：沒有路徑，曲名換了就算換曲；播放器名稱是 android-media
        let mut r = Reporter::for_player(PLAYER_MEDIA);
        let mut s = snap(true, 0);
        s.path = None;
        let m = msgs(&r.step(0.0, &s));
        assert!(matches!(&m[0], Msg::Hello { player, .. } if player == PLAYER_MEDIA));
        assert!(matches!(&m[1], Msg::NowPlaying { path: None, title: Some(t), .. } if t == "t"));
        s.title = Some("u".into());
        let m = msgs(&r.step(100.0, &s));
        assert!(
            matches!(&m[0], Msg::NowPlaying { title: Some(t), .. } if t == "u"),
            "{m:?}"
        );
        r.reset();
        assert!(
            matches!(&msgs(&r.step(200.0, &s))[0], Msg::Hello { player, .. } if player == PLAYER_MEDIA)
        );
    }

    #[test]
    fn a_new_track_and_a_reconnect_resend_with_replay() {
        let mut r = Reporter::for_player(PLAYER);
        r.step(0.0, &snap(true, 0));
        let mut s2 = snap(true, 0);
        s2.path = Some("/data/x/other.mp3".into());
        let m = msgs(&r.step(100.0, &s2));
        assert!(matches!(&m[0], Msg::NowPlaying { path: Some(p), .. } if p.ends_with("other.mp3")));
        assert!(matches!(
            m[1],
            Msg::State {
                state: PlayState::Play,
                replay: false,
                ..
            }
        ));
        r.reset();
        let m = msgs(&r.step(200.0, &s2));
        assert!(matches!(m[0], Msg::Hello { .. }));
        assert!(matches!(m[1], Msg::NowPlaying { replay: true, .. }));
        assert!(matches!(m[2], Msg::State { replay: true, .. }));
        // 重送只標第一輪
        let m = msgs(&r.step(300.0, &snap(false, 300)));
        assert!(
            matches!(&m[0], Msg::NowPlaying { replay: false, .. }),
            "{m:?}"
        );
        assert!(matches!(msgs(&[Reporter::bye()])[..], [Msg::Bye]));
    }
}
