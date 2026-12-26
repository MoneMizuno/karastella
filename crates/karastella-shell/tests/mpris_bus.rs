//! Linux 的播放器資訊（src/mpris.rs、mpris_dbus.rs）：假的 MPRIS 播放器放在測試專用的匯流排上（另開一份 dbus-daemon，
//! 不碰桌面的），看送進 player-bridge 的每一則——每一則都要通過核心的協定解析，位置和假播放器的真正位置比。
//! 沒有 dbus-daemon 時跳過。
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use karastella_core::bridge::{Msg, PlayState, parse};
use karastella_shell::bridge::{Incoming, Server};
use karastella_shell::mono_ms;
use karastella_shell::mpris::dbus::{Options, Source};
use zbus::blocking::Connection;
use zbus::blocking::connection::Builder;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedValue, Value};

const PATH: &str = "/org/mpris/MediaPlayer2";

/// 測試專用的匯流排；丟掉就關。
struct Bus(Child, String);

impl Bus {
    fn start() -> Option<Bus> {
        let mut c = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--nopidfile", "--print-address"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut line = String::new();
        BufReader::new(c.stdout.take()?).read_line(&mut line).ok()?;
        Some(Bus(c, line.trim().to_string()))
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[derive(Clone)]
struct State {
    status: &'static str,
    rate: f64,
    /// 基準：（時刻, 位置毫秒）
    base: (f64, f64),
    title: &'static str,
    url: &'static str,
    /// 只有整秒
    seconds: bool,
}

impl State {
    fn real(&self, now: f64) -> f64 {
        if self.status == "Playing" {
            self.base.1 + (now - self.base.0) * self.rate
        } else {
            self.base.1
        }
    }
}

struct Fake(Arc<Mutex<State>>);

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Fake {
    #[zbus(property)]
    fn playback_status(&self) -> String {
        self.0.lock().unwrap().status.into()
    }
    #[zbus(property)]
    fn rate(&self) -> f64 {
        self.0.lock().unwrap().rate
    }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedValue> {
        let s = self.0.lock().unwrap();
        let own = |v: Value<'_>| OwnedValue::try_from(v).unwrap();
        HashMap::from([
            (
                "mpris:trackid".into(),
                own(Value::from(format!("/t/{}", s.title.len()))),
            ),
            ("mpris:length".into(), own(Value::from(180_000_000_i64))),
            ("xesam:title".into(), own(Value::from(s.title))),
            ("xesam:artist".into(), own(Value::from(vec!["甲", "乙"]))),
            ("xesam:url".into(), own(Value::from(s.url))),
        ])
    }
    #[zbus(property(emits_changed_signal = "false"))]
    #[allow(clippy::cast_possible_truncation)]
    fn position(&self) -> i64 {
        let s = self.0.lock().unwrap();
        let us = (s.real(mono_ms()) * 1_000.0) as i64;
        if s.seconds {
            us / 1_000_000 * 1_000_000
        } else {
            us
        }
    }
    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;
}

/// 開一個假播放器。
fn player(address: &str, name: &str, state: &Arc<Mutex<State>>) -> Connection {
    Builder::address(address)
        .unwrap()
        .name(format!("org.mpris.MediaPlayer2.{name}"))
        .unwrap()
        .serve_at(PATH, Fake(state.clone()))
        .unwrap()
        .build()
        .unwrap()
}

/// 改狀態、送「變了」的通知。
fn change(conn: &Connection, state: &Arc<Mutex<State>>, f: impl FnOnce(&mut State)) {
    f(&mut state.lock().unwrap());
    let server = conn.object_server();
    let fake = server.interface::<_, Fake>(PATH).unwrap();
    let (it, to) = (fake.get(), fake.signal_emitter());
    zbus::block_on(async {
        it.playback_status_changed(to).await.unwrap();
        it.rate_changed(to).await.unwrap();
        it.metadata_changed(to).await.unwrap();
    });
}

/// 收 `ms` 毫秒：（連線, 訊息）。
fn collect(server: &Server, ms: f64) -> Vec<(u64, Option<Msg>)> {
    let until = mono_ms() + ms;
    let mut out = Vec::new();
    while mono_ms() < until {
        for e in server.recv(Duration::from_millis(20)) {
            match e {
                Incoming::Line { id, data } => {
                    let m = parse(&data)
                        .unwrap_or_else(|e| panic!("{e:?}：{}", String::from_utf8_lossy(&data)));
                    out.push((id, Some(m)));
                }
                Incoming::Gone { id } => out.push((id, None)),
                Incoming::Connected { .. } => {}
                other => panic!("{other:?}"),
            }
        }
    }
    out
}

/// 送來的位置和真正的位置最多差多少（毫秒）；`skip`：前幾則不算。
fn worst(got: &[(u64, Option<Msg>)], state: &Arc<Mutex<State>>, skip: usize) -> (f64, usize) {
    let s = state.lock().unwrap().clone();
    let errors: Vec<f64> = got
        .iter()
        .filter_map(|(_, m)| match m {
            #[allow(clippy::cast_precision_loss)]
            Some(Msg::Position {
                pos_ms,
                mono_clock_ms: at,
                ..
            }) => Some((*pos_ms as f64 - s.real(*at)).abs()),
            _ => None,
        })
        .skip(skip)
        .collect();
    (errors.iter().copied().fold(0.0, f64::max), errors.len())
}

#[test]
fn a_player_on_the_desktop_bus_reaches_the_bridge() {
    let Some(bus) = Bus::start() else {
        println!("沒有 dbus-daemon，跳過");
        return;
    };
    let pipe = format!("karastella-test-mpris-{}", std::process::id());
    let server = Server::start_named(&pipe).unwrap();
    let state = Arc::new(Mutex::new(State {
        status: "Playing",
        rate: 1.0,
        base: (mono_ms(), 12_000.0),
        title: "一號",
        url: "file:///home/u/%E4%B8%80%20.flac",
        seconds: false,
    }));
    let video = Arc::new(Mutex::new(State {
        title: "影片",
        ..state.lock().unwrap().clone()
    }));
    // 瀏覽器、轉述別人的先開著：都不跟
    let _browser = player(&bus.1, "firefox.instance_1_2", &video);
    let _relay = player(&bus.1, "playerctld", &video);
    let (told, heard) = std::sync::mpsc::channel();
    let source = Source::start(
        &pipe,
        Options {
            address: Some(bus.1.clone()),
            ..Options::default()
        },
        move |up| told.send(up).unwrap(),
    )
    .unwrap();
    assert!(
        collect(&server, 500.0).is_empty(),
        "瀏覽器與 playerctld 不跟"
    );
    assert_eq!(heard.try_iter().collect::<Vec<_>>(), [true], "連上了");

    // 之後才開的播放器：hello、曲目、狀態、位置
    let conn = player(&bus.1, "fake.instance77", &state);
    let got = collect(&server, 2_000.0);
    assert!(
        matches!(&got[0].1, Some(Msg::Hello { player, .. }) if player == "fake"),
        "{got:?}"
    );
    assert!(
        matches!(&got[1].1, Some(Msg::NowPlaying { path: Some(p), title: Some(t), artist: Some(a), duration_ms: Some(180_000), .. })
            if p == "/home/u/一 .flac" && t == "一號" && a == "甲、乙"),
        "{got:?}"
    );
    assert!(
        matches!(
            &got[2].1,
            Some(Msg::State {
                state: PlayState::Play,
                ..
            })
        ),
        "{got:?}"
    );
    let (e, n) = worst(&got, &state, 0);
    assert!(e <= 5.0 && n >= 8, "最大差 {e} 毫秒、{n} 則");

    // 暫停、從別處接著播
    change(&conn, &state, |s| {
        let now = mono_ms();
        s.base = (now, s.real(now));
        s.status = "Paused";
    });
    let got = collect(&server, 400.0);
    assert!(
        got.iter().any(|(_, m)| matches!(
            m,
            Some(Msg::State {
                state: PlayState::Pause,
                ..
            })
        )),
        "{got:?}"
    );
    change(&conn, &state, |s| {
        s.base = (mono_ms(), 60_000.0);
        s.status = "Playing";
    });
    let got = collect(&server, 1_000.0);
    let (e, n) = worst(&got, &state, 0);
    assert!(e <= 5.0 && n >= 3, "接著播：最大差 {e} 毫秒、{n} 則");

    // 跳轉：只有 Seeked，屬性沒有通知
    state.lock().unwrap().base = (mono_ms(), 90_000.0);
    zbus::block_on(async {
        let server = conn.object_server();
        let fake = server.interface::<_, Fake>(PATH).unwrap();
        fake.signal_emitter().seeked(90_000_000).await.unwrap();
    });
    let got = collect(&server, 600.0);
    assert!(got.iter().any(|(_, m)| matches!(m, Some(Msg::Seek { pos_ms, .. }) if (89_900..=90_600).contains(pos_ms))), "{got:?}");

    // 換一首、只有整秒的播放器：學會它的更新時刻之後要準
    change(&conn, &state, |s| {
        s.base = (mono_ms(), 0.0);
        s.title = "第二號";
        s.url = "https://example.invalid/2";
        s.seconds = true;
    });
    let got = collect(&server, 1_500.0);
    assert!(
        got.iter().any(|(_, m)| matches!(m, Some(Msg::NowPlaying { path: None, title: Some(t), .. }) if t == "第二號")),
        "{got:?}"
    );
    let (e, n) = worst(&collect(&server, 4_000.0), &state, 0);
    assert!(e <= 30.0 && n >= 15, "只有整秒：最大差 {e} 毫秒、{n} 則");
    // 停在一秒的中間：不往回跳到整秒；繼續時接著走
    //（等的時候送來的位置是暫停之前的：先收掉，不然會拿去和停住的位置比）
    let wait = 700.0 - state.lock().unwrap().real(mono_ms()) % 1_000.0;
    collect(&server, wait.rem_euclid(1_000.0));
    for status in ["Paused", "Playing"] {
        change(&conn, &state, |s| {
            let now = mono_ms();
            s.base = (now, s.real(now));
            s.status = status;
        });
        let got = collect(&server, 1_500.0);
        let (e, n) = worst(&got, &state, 0);
        assert!(e <= 40.0 && n >= 1, "{status}：最大差 {e} 毫秒、{n} 則");
        assert!(
            !got.iter().any(|(_, m)| matches!(m, Some(Msg::Seek { .. }))),
            "{status}：{got:?}"
        );
    }

    // 狂發通知：合併處理，照樣跟得上
    let t = std::time::Instant::now();
    for _ in 0..200 {
        change(&conn, &state, |_| {});
    }
    let got = collect(&server, 1_000.0);
    let (e, n) = worst(&got, &state, 0);
    assert!(
        e <= 30.0 && n >= 3,
        "200 次通知（{:?}）之後：最大差 {e} 毫秒、{n} 則",
        t.elapsed()
    );

    // 播放器關掉：說再見、斷線
    drop(conn);
    let got = collect(&server, 800.0);
    assert!(
        got.iter().any(|(_, m)| matches!(m, Some(Msg::Bye))),
        "{got:?}"
    );
    assert!(got.iter().any(|(_, m)| m.is_none()), "{got:?}");

    // 匯流排斷線：不當掉、說一次；停得下來
    drop(bus);
    let t = std::time::Instant::now();
    assert_eq!(heard.recv_timeout(Duration::from_secs(2)), Ok(false));
    drop(source);
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    assert!(heard.try_recv().is_err(), "只說一次");
}

/// 開得比跟得了的多：關掉一個之後，排不下的那一個補上。
#[test]
fn a_waiting_player_gets_the_free_place() {
    let Some(bus) = Bus::start() else {
        println!("沒有 dbus-daemon，跳過");
        return;
    };
    let pipe = format!("karastella-test-mpris-many-{}", std::process::id());
    let server = Server::start_named(&pipe).unwrap();
    let state = Arc::new(Mutex::new(State {
        status: "Paused",
        rate: 1.0,
        base: (mono_ms(), 1_000.0),
        title: "一號",
        url: "",
        seconds: false,
    }));
    let mut open: HashMap<String, Connection> = (1..=6)
        .map(|k| format!("p{k}"))
        .map(|n| (n.clone(), player(&bus.1, &n, &state)))
        .collect();
    let _source = Source::start(
        &pipe,
        Options {
            address: Some(bus.1.clone()),
            ..Options::default()
        },
        |_| {},
    )
    .unwrap();
    let hellos = |got: &[(u64, Option<Msg>)]| -> Vec<String> {
        got.iter()
            .filter_map(|(_, m)| match m {
                Some(Msg::Hello { player, .. }) => Some(player.clone()),
                _ => None,
            })
            .collect()
    };
    let first = hellos(&collect(&server, 1_500.0));
    assert_eq!(first.len(), 5, "{first:?}");
    let left: Vec<String> = open
        .keys()
        .filter(|n| !first.contains(n))
        .cloned()
        .collect();
    drop(open.remove(&first[0]));
    assert_eq!(hellos(&collect(&server, 1_500.0)), left);
}
