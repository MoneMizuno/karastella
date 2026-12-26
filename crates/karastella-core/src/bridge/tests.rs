use super::*;

fn ok(s: &str) -> Msg {
    parse(s.as_bytes()).unwrap_or_else(|e| panic!("{s}: {e:?}"))
}

#[test]
fn messages_parse() {
    assert_eq!(
        ok(r#"{"v":1,"type":"hello","player":"fb2k","adapter_version":"1.0.0","pid":12}"#),
        Msg::Hello {
            v: 1,
            player: "fb2k".into(),
            player_version: None,
            adapter_version: Some("1.0.0".into()),
        }
    );
    assert_eq!(
        ok(r#"{"v":1,"type":"position","pos_ms":1500,"mono_clock_ms":12345.678}"#),
        Msg::Position {
            pos_ms: 1500,
            mono_clock_ms: 12345.678,
            rate: None
        }
    );
    // 選填的速率
    assert_eq!(
        ok(r#"{"v":1,"type":"position","pos_ms":1500,"mono_clock_ms":1,"rate":1.25}"#),
        Msg::Position {
            pos_ms: 1500,
            mono_clock_ms: 1.0,
            rate: Some(1.25)
        }
    );
    assert_eq!(
        ok(r#"{"v":1,"type":"position","pos_ms":1500,"mono_clock_ms":1,"rate":null}"#),
        Msg::Position {
            pos_ms: 1500,
            mono_clock_ms: 1.0,
            rate: None
        }
    );
    assert_eq!(
        ok(r#"{"v":1,"type":"state","state":"pause"}"#),
        Msg::State {
            state: PlayState::Pause,
            mono_clock_ms: None,
            replay: false
        }
    );
    assert_eq!(ok(r#"{"v":1,"type":"ping"}"#), Msg::Ping);
    // 不認得的欄位照收（向前相容）
    assert_eq!(ok(r#"{"v":1,"type":"ping","future":true}"#), Msg::Ping);
}

#[test]
fn three_kinds_of_rejects() {
    // 框幀錯誤
    assert!(matches!(parse(b"not json"), Err(Reject::Framing(_))));
    assert!(matches!(parse(b"[1,2]"), Err(Reject::Framing(_))));
    assert!(matches!(parse(&[0xFF, 0xFE]), Err(Reject::Framing(_))));
    assert!(matches!(
        parse(&vec![b' '; MAX_LINE + 1]),
        Err(Reject::Framing(_))
    ));
    assert!(matches!(
        parse(br#"{"type":"ping"}"#),
        Err(Reject::Framing(_))
    ));
    // 不認得的 type
    assert_eq!(
        parse(br#"{"v":1,"type":"future_thing"}"#),
        Err(Reject::UnknownType)
    );
    // 欄位不對（不算框幀錯誤）
    assert!(matches!(
        parse(br#"{"v":1,"type":"position","pos_ms":-1,"mono_clock_ms":1}"#),
        Err(Reject::Field(_))
    ));
    assert!(matches!(
        parse(br#"{"v":1,"type":"position","pos_ms":1.5,"mono_clock_ms":1}"#),
        Err(Reject::Field(_))
    ));
    for bad in [
        &br#"{"v":1,"type":"position","pos_ms":1,"mono_clock_ms":1,"rate":0}"#[..],
        br#"{"v":1,"type":"position","pos_ms":1,"mono_clock_ms":1,"rate":-1}"#,
        br#"{"v":1,"type":"position","pos_ms":1,"mono_clock_ms":1,"rate":"fast"}"#,
    ] {
        assert_eq!(parse(bad), Err(Reject::Field("rate")));
    }
    assert!(matches!(
        parse(br#"{"v":1,"type":"state","state":"dance"}"#),
        Err(Reject::Field(_))
    ));
    assert!(matches!(
        parse(br#"{"v":1,"type":"hello","player":"Foo Bar"}"#),
        Err(Reject::Field(_))
    ));
    // 重複的已知欄位：整則丟棄
    assert!(matches!(
        parse(br#"{"v":1,"type":"seek","pos_ms":1,"pos_ms":2}"#),
        Err(Reject::Field(_))
    ));
    // 24 小時以上的位置照收（網路電台）
    assert!(parse(br#"{"v":1,"type":"position","pos_ms":99999999999,"mono_clock_ms":1}"#).is_ok());
}

#[test]
fn paths_are_never_clipped_and_texts_are() {
    let long_title = "あ".repeat(600);
    let line = format!(
        r#"{{"v":1,"type":"now_playing","path":"C:\\Music\\a.flac","title":"{long_title}"}}"#
    );
    let Msg::NowPlaying { path, title, .. } = ok(&line) else {
        unreachable!()
    };
    assert_eq!(path.as_deref(), Some(r"C:\Music\a.flac"));
    let t = title.unwrap_or_default();
    assert!(t.len() <= MAX_TEXT && t.chars().all(|c| c == 'あ'));
    // 控制字元、相對路徑：整個欄位不用（不替換）
    for p in [r"C:\\a\u0007b.mp3", r"relative\\a.mp3"] {
        let line = format!(r#"{{"v":1,"type":"now_playing","path":"{p}"}}"#);
        let Msg::NowPlaying { path, .. } = ok(&line) else {
            unreachable!()
        };
        assert_eq!(path, None, "{p}");
    }
    let Msg::NowPlaying { path, .. } =
        ok(r#"{"v":1,"type":"now_playing","path":"http://example.com/s"}"#)
    else {
        unreachable!()
    };
    assert!(path.is_some());
}

const HELLO: &[u8] = br#"{"v":1,"type":"hello","player":"fb2k"}"#;

fn np(path: &str, replay: bool) -> Vec<u8> {
    format!(r#"{{"v":1,"type":"now_playing","path":"C:\\{path}","replay":{replay}}}"#).into_bytes()
}

fn state(s: &str, replay: bool) -> Vec<u8> {
    format!(r#"{{"v":1,"type":"state","state":"{s}","replay":{replay}}}"#).into_bytes()
}

fn actives(ev: &[Event]) -> Vec<Option<ConnId>> {
    ev.iter()
        .filter_map(|e| {
            if let Event::Active(a) = e {
                Some(*a)
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn hello_welcome_and_version_reject() {
    let mut h = Hub::new();
    assert!(h.connect(1, 100, 0.0).is_empty());
    let a = h.line(1, HELLO, 10.0);
    assert!(
        matches!(&a[..], [Action::Reply(1, w)] if String::from_utf8_lossy(w).contains("\"accepted\":true"))
    );
    // 版本不支援：拒絕並關閉
    h.connect(2, 200, 0.0);
    let a = h.line(2, br#"{"v":2,"type":"hello","player":"fb2k"}"#, 10.0);
    assert!(
        matches!(&a[..], [Action::Reply(2, w), Action::Close(2)] if String::from_utf8_lossy(w).contains("version"))
    );
    assert!(h.drain().iter().any(|e| matches!(
        e,
        Event::Rejected {
            player,
            reason: "version",
            plugin_older: false,
            ..
        } if player == "fb2k"
    )));
    // hello 之前的訊息丟棄
    h.connect(3, 300, 0.0);
    assert!(h.line(3, &np("a.mp3", false), 5.0).is_empty());
    assert!(h.list().iter().all(|s| s.conn != 3));
}

#[test]
fn hello_deadline_and_timeout() {
    let mut h = Hub::new();
    h.connect(1, 100, 0.0);
    assert!(h.tick(1_000.0).is_empty());
    assert_eq!(h.tick(2_500.0), vec![Action::Disconnect(1)]);
    h.connect(2, 200, 3_000.0);
    h.line(2, HELLO, 3_100.0);
    h.line(2, br#"{"v":1,"type":"ping"}"#, 6_000.0);
    assert!(h.tick(10_000.0).is_empty());
    assert_eq!(h.tick(11_100.0), vec![Action::Disconnect(2)]);
    assert!(h.drain().iter().any(|e| matches!(
        e,
        Event::Disconnected {
            conn: 2,
            reason: "timeout",
            ..
        }
    )));
}

#[test]
fn too_many_bad_frames_disconnects_but_unknown_types_do_not() {
    let mut h = Hub::new();
    h.connect(1, 100, 0.0);
    h.line(1, HELLO, 0.0);
    for k in 0..100 {
        assert!(
            h.line(1, br#"{"v":1,"type":"from_the_future"}"#, f64::from(k))
                .is_empty()
        );
    }
    for k in 0..MAX_BAD_FRAMES - 1 {
        assert!(h.line(1, b"garbage", f64::from(k)).is_empty());
    }
    assert_eq!(h.line(1, b"garbage", 50.0), vec![Action::Disconnect(1)]);
    // 不合規的記錄最多 10 次
    let bad = h
        .drain()
        .iter()
        .filter(|e| matches!(e, Event::Bad { .. }))
        .count();
    assert_eq!(bad, usize::try_from(hub::MAX_REPORTS).unwrap_or(0));
}

#[test]
fn arbitration_follows_play_and_ignores_positions_and_replays() {
    let mut h = Hub::new();
    for (id, pid) in [(1, 100), (2, 200)] {
        h.connect(id, pid, 0.0);
        h.line(id, HELLO, 0.0);
    }
    h.drain();
    h.line(1, &state("play", false), 10.0);
    assert_eq!(h.active(), Some(1));
    h.line(2, &state("play", false), 20.0);
    assert_eq!(h.active(), Some(2));
    // 位置不算活動：1 一直送位置也不會搶回來
    for k in 0..50 {
        h.line(
            1,
            br#"{"v":1,"type":"position","pos_ms":1,"mono_clock_ms":1}"#,
            30.0 + f64::from(k),
        );
    }
    assert_eq!(h.active(), Some(2));
    // 重送不算活動
    h.line(1, &np("a.mp3", true), 200.0);
    h.line(1, &state("play", true), 201.0);
    assert_eq!(h.active(), Some(2));
    // 換曲算活動
    h.line(1, &np("b.mp3", false), 300.0);
    assert_eq!(h.active(), Some(1));
    // 同名播放器加序號
    let l = h.list();
    assert_eq!(
        l.iter().map(|s| (s.conn, s.number)).collect::<Vec<_>>(),
        vec![(1, 1), (2, 2)]
    );
    // 指定來源
    h.pin(Some("other".into()));
    assert_eq!(h.active(), None);
    h.pin(None);
    assert_eq!(h.active(), Some(1));
}

#[test]
fn switching_active_replays_the_current_track_and_state() {
    let mut h = Hub::new();
    h.connect(1, 100, 0.0);
    h.line(1, HELLO, 0.0);
    h.line(1, &np("a.mp3", false), 10.0);
    h.line(
        1,
        br#"{"v":1,"type":"position","pos_ms":5000,"mono_clock_ms":10}"#,
        20.0,
    );
    let ev = h.drain();
    assert_eq!(actives(&ev), vec![Some(1)]);
    assert!(
        ev.iter()
            .any(|e| matches!(e, Event::NowPlaying { conn: 1, .. }))
    );
    assert!(matches!(
        ev.last(),
        Some(Event::Position { pos_ms: 5000, .. })
    ));
}

/// 事件裡和曲目有關的，照順序。
fn track_events(ev: &[Event]) -> Vec<String> {
    ev.iter()
        .filter_map(|e| match e {
            Event::Active(a) => Some(format!("active {a:?}")),
            Event::NoTrack => Some("no_track".to_owned()),
            Event::NowPlaying { conn, .. } => Some(format!("np {conn}")),
            _ => None,
        })
        .collect()
}

#[test]
fn losing_the_active_source_to_an_idle_one_reports_no_track() {
    let mut h = Hub::new();
    // 1 在放歌；2 連著、什麼都沒放
    h.connect(1, 100, 0.0);
    h.line(1, HELLO, 0.0);
    assert_eq!(track_events(&h.drain()), ["active Some(1)", "no_track"]);
    h.line(1, &np("a.mp3", false), 10.0);
    h.line(1, &state("play", false), 20.0);
    h.connect(2, 200, 30.0);
    h.line(2, br#"{"v":1,"type":"hello","player":"vlc"}"#, 30.0);
    // 2 連上來不影響正在放的 1
    assert_eq!(track_events(&h.drain()), ["np 1"]);
    // 1 沒有先送停止就不見了（當掉、被強制結束）：換到 2，並說明沒有曲目
    h.disconnect(1, "closed");
    assert_eq!(track_events(&h.drain()), ["active Some(2)", "no_track"]);
    // 2 開始放：照常換曲
    h.line(2, &np("b.mp3", false), 40.0);
    assert_eq!(track_events(&h.drain()), ["np 2"]);
    // 指定一個沒有連線的播放器：沒有作用來源，也沒有曲目
    h.pin(Some("aimp".to_owned()));
    assert_eq!(track_events(&h.drain()), ["active None", "no_track"]);
    // 改回自動：補送 2 目前的曲目
    h.pin(None);
    assert_eq!(track_events(&h.drain()), ["active Some(2)", "np 2"]);
}

#[test]
fn now_playing_is_limited_to_two_per_second_keeping_the_latest() {
    let mut h = Hub::new();
    h.connect(1, 100, 0.0);
    h.line(1, HELLO, 0.0);
    h.drain();
    for (k, name) in ["a", "b", "c", "d", "e"].iter().enumerate() {
        h.line(
            1,
            &np(&format!("{name}.mp3"), false),
            100.0 + f64::from(u8::try_from(k).unwrap_or(0)),
        );
    }
    let paths = |ev: Vec<Event>| -> Vec<String> {
        ev.into_iter()
            .filter_map(|e| {
                if let Event::NowPlaying { path, .. } = e {
                    path
                } else {
                    None
                }
            })
            .collect()
    };
    assert_eq!(paths(h.drain()), vec![r"C:\a.mp3", r"C:\b.mp3"]);
    h.tick(1_200.0);
    assert_eq!(paths(h.drain()), vec![r"C:\e.mp3"]);
}

#[test]
fn reconnect_with_the_same_track_is_not_a_track_change() {
    let mut h = Hub::new();
    h.connect(1, 100, 0.0);
    h.line(1, HELLO, 0.0);
    h.line(1, &np("a.mp3", false), 10.0);
    h.disconnect(1, "closed");
    h.drain();
    h.connect(2, 100, 1_000.0);
    h.line(2, HELLO, 1_000.0);
    h.line(2, &np("a.mp3", true), 1_010.0);
    let same: Vec<bool> = h
        .drain()
        .into_iter()
        .filter_map(|e| {
            if let Event::NowPlaying { same_track, .. } = e {
                Some(same_track)
            } else {
                None
            }
        })
        .collect();
    // 重連後的重送：同一個播放器（pid）、同一首 → 不算換曲（本首微調不歸零）；成為作用來源時的補送也帶著這個資訊
    assert_eq!(same, vec![true]);
    // 換了一首：不是同一首
    h.line(2, &np("b.mp3", false), 2_000.0);
    let same: Vec<bool> = h
        .drain()
        .into_iter()
        .filter_map(|e| {
            if let Event::NowPlaying { same_track, .. } = e {
                Some(same_track)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(same, vec![false]);
}

#[test]
fn busy_and_logs() {
    let mut h = Hub::new();
    for id in 0..u64::try_from(hub::MAX_CONNS).unwrap_or(8) {
        h.connect(id, 1, 0.0);
    }
    let a = h.connect(99, 1, 0.0);
    assert!(
        matches!(&a[..], [Action::Reply(99, w), Action::Close(99)] if String::from_utf8_lossy(w).contains("busy"))
    );
    h.line(0, HELLO, 0.0);
    h.drain();
    for k in 0..15 {
        h.line(
            0,
            br#"{"v":1,"type":"log","level":"warn","code":"fb2k.thing","message":"m"}"#,
            100.0 + f64::from(k),
        );
    }
    let logs = h
        .drain()
        .into_iter()
        .filter(|e| matches!(e, Event::Log { .. }))
        .count();
    assert_eq!(logs, 10);
    h.line(
        0,
        br#"{"v":1,"type":"log","level":"info","code":"x","message":"m"}"#,
        1_200.0,
    );
    assert!(
        h.drain()
            .iter()
            .any(|e| matches!(e, Event::LogDropped { count: 5, .. }))
    );
}

mod props {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(ProptestConfig { cases: 2_000, ..ProptestConfig::default() })]

        /// 任意位元組：解析不 panic；Hub 收任意輸入也不 panic、事件佇列有上限。
        #[test]
        fn any_bytes_are_safe(lines in prop::collection::vec(prop::collection::vec(any::<u8>(), 0..200), 0..40)) {
            let mut h = Hub::new();
            h.connect(1, 1, 0.0);
            h.line(1, HELLO, 0.0);
            for (k, l) in lines.iter().enumerate() {
                let _ = parse(l);
                let _ = h.line(1, l, f64::from(u32::try_from(k).unwrap_or(0)));
            }
            prop_assert!(h.drain().len() <= hub::MAX_EVENTS + 1);
        }

        /// 合法的 JSON 但欄位是任意值：不 panic。
        #[test]
        fn any_json_values_are_safe(kind in prop::sample::select(vec!["hello", "now_playing", "state", "position", "seek", "log", "ping", "bye"]), v in any::<i64>(), x in ".{0,40}", n in any::<f64>()) {
            let line = serde_json::json!({"v": v, "type": kind, "player": x, "path": x, "state": x, "pos_ms": n, "mono_clock_ms": n, "level": x, "code": x, "message": x, "tags": {x.clone(): x.clone()}}).to_string();
            let _ = parse(line.as_bytes());
        }
    }
}

#[test]
fn a_plugin_covers_the_same_player_read_from_the_desktop() {
    // Linux：VLC 的外掛與桌面環境（MPRIS，由自己這個行程轉述）同時在——只用外掛的
    let mut h = Hub::new();
    h.relays_from(7);
    let hello = |p: &str| format!(r#"{{"v":1,"type":"hello","player":"{p}"}}"#);
    let np = |t: &str| format!(r#"{{"v":1,"type":"now_playing","path":"/m/{t}.flac"}}"#);
    let play = r#"{"v":1,"type":"state","state":"play","mono_clock_ms":1.0}"#;
    // 轉述的先到
    h.connect(1, 7, 0.0);
    h.line(1, hello("vlc").as_bytes(), 0.0);
    h.line(1, np("a").as_bytes(), 1.0);
    h.line(1, play.as_bytes(), 1.0);
    assert_eq!(h.active(), Some(1));
    // 外掛連上：清單馬上只剩外掛的那一個；它送了曲目或狀態才換過去（畫面不會空一下）
    h.connect(2, 40, 2.0);
    h.line(2, hello("vlc").as_bytes(), 2.0);
    let ids = |h: &Hub| {
        h.list()
            .iter()
            .map(|s| (s.conn, s.number))
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&h), [(2, 1)]);
    assert_eq!(h.active(), Some(1));
    h.drain();
    h.line(2, np("a").as_bytes(), 3.0);
    assert_eq!(h.active(), Some(2));
    assert!(!h.drain().contains(&Event::NoTrack));
    // 轉述的之後換曲、開始播放也搶不回來；指定來源時一樣
    h.line(1, np("b").as_bytes(), 9.0);
    assert_eq!(h.active(), Some(2));
    h.pin(Some("vlc".into()));
    assert_eq!(h.active(), Some(2));
    h.pin(None);
    // 別的播放器照常
    h.connect(3, 7, 10.0);
    h.line(3, hello("rhythmbox").as_bytes(), 10.0);
    h.line(3, np("c").as_bytes(), 11.0);
    assert_eq!(h.active(), Some(3));
    assert_eq!(ids(&h), [(2, 1), (3, 1)]);
    // 外掛斷線：回到轉述的
    h.disconnect(3, "closed");
    h.disconnect(2, "closed");
    assert_eq!(h.active(), Some(1));
    assert_eq!(ids(&h), [(1, 1)]);
}

#[test]
fn two_of_the_same_player_are_both_listed_without_a_relay() {
    // 沒有轉述時照舊：開兩個同名的播放器，兩個都列、照順序編號
    let mut h = Hub::new();
    h.relays_from(7);
    for (id, pid) in [(1, 40), (2, 41)] {
        h.connect(id, pid, 0.0);
        h.line(id, br#"{"v":1,"type":"hello","player":"vlc"}"#, 0.0);
    }
    let got: Vec<(u64, u32)> = h.list().iter().map(|s| (s.conn, s.number)).collect();
    assert_eq!(got, [(1, 1), (2, 2)]);
}
