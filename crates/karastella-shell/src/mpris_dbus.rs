//! 讀 D-Bus 上的 MPRIS 播放器（算法在 `mpris.rs`）。
//!
//! 一條背景執行緒：連上工作階段匯流排、找播放器、讀屬性與位置，每個播放器各用一條連線送進自己程式的 player-bridge。
//! 另一條只收匯流排的通知。每次問都有期限（[`ASK`]）；匯流排連不上或斷線時隔 [`RETRY`] 再試，其他來源照常。

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use zbus::blocking::connection::Builder;
use zbus::blocking::{Connection, MessageIterator, fdo::DBusProxy};
use zbus::message::Type;
use zbus::zvariant::{OwnedValue, Value};
use zbus::{MatchRule, Message};

use super::{POLL_MS, Props, Status, Track, is_browser, player_name};
use crate::bridge_client::{Link, Reporter};
use crate::mono_ms;

const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// 一次問的期限。
const ASK: Duration = Duration::from_secs(1);
/// 匯流排連不上、斷線之後隔多久再試。
const RETRY: Duration = Duration::from_secs(5);
/// 連續這麼多次沒有回應：先不問，等它再發出通知。
const GIVE_UP: u32 = 5;
/// 最多跟幾個播放器（伺服器的連線有上限，要留給外掛）。
const MAX_PLAYERS: usize = 5;
/// 沒有別的事時多久醒來一次（送 ping）。
const WAKE_MS: f64 = 1_000.0;

/// 要跟哪些。
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// 瀏覽器也跟（預設略過：看影片時也會報告）
    pub browsers: bool,
    /// 匯流排的位址；None＝這個工作階段的（測試用自己另開的一份）
    pub address: Option<String>,
}

enum Event {
    Bus(Message),
    /// 匯流排斷線
    Lost,
    Stop,
}

/// 在背景讀的播放器資訊；丟掉就停。
#[derive(Debug)]
pub struct Source {
    tx: Sender<Event>,
    thread: Option<JoinHandle<()>>,
}

impl Source {
    /// 開始讀，送進名稱是 `pipe` 的 player-bridge（[`crate::bridge::pipe_name`]）。`tell`：匯流排連上了（真）、連不上或
    /// 斷線了（假），只在變的時候說一次；在背景執行緒上呼叫。
    pub fn start(
        pipe: &str,
        options: Options,
        tell: impl Fn(bool) + Send + 'static,
    ) -> std::io::Result<Source> {
        let (tx, rx) = channel();
        let (pipe, tx2) = (pipe.to_string(), tx.clone());
        let thread = std::thread::Builder::new()
            .name("karastella-mpris".into())
            .spawn(move || {
                let mut up = None;
                let mut tell = |now: bool| {
                    if up.replace(now) != Some(now) {
                        tell(now);
                    }
                };
                loop {
                    match follow(&pipe, &options, &tx2, &rx, &mut tell) {
                        End::Stopped => return,
                        End::Lost => {}
                    }
                    // 期間的通知都是舊的，不用
                    let until = std::time::Instant::now() + RETRY;
                    loop {
                        match rx.recv_timeout(
                            until.saturating_duration_since(std::time::Instant::now()),
                        ) {
                            Ok(Event::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                            Ok(_) => {}
                            Err(RecvTimeoutError::Timeout) => break,
                        }
                    }
                }
            })?;
        Ok(Source {
            tx,
            thread: Some(thread),
        })
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        let _ = self.tx.send(Event::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

enum End {
    Stopped,
    Lost,
}

/// 一個播放器。
struct Live {
    /// 匯流排上的名稱與現在的擁有者（通知只帶擁有者）
    bus: String,
    owner: String,
    track: Track,
    reporter: Reporter,
    link: Link,
    misses: u32,
}

impl Live {
    /// 問全部的屬性與位置。
    fn refresh(&mut self, conn: &Connection) {
        let asked = mono_ms();
        let Some(all) = ask_all(conn, &self.bus) else {
            self.misses += 1;
            return;
        };
        let answered = mono_ms();
        self.misses = 0;
        let position = all.get("Position").and_then(int);
        self.track.update(answered, props(&all));
        if let Some(us) = position {
            self.track.position(asked, answered, us);
        }
    }

    /// 只問位置。
    fn poll(&mut self, conn: &Connection) {
        let asked = mono_ms();
        let got = conn
            .call_method(
                Some(self.bus.as_str()),
                PATH,
                Some(PROPERTIES),
                "Get",
                &(PLAYER, "Position"),
            )
            .ok()
            .and_then(|m| m.body().deserialize::<OwnedValue>().ok())
            .as_ref()
            .and_then(int);
        match got {
            Some(us) => {
                self.misses = 0;
                self.track.position(asked, mono_ms(), us);
            }
            None => self.misses += 1,
        }
    }

    fn quiet(&self) -> bool {
        self.misses >= GIVE_UP
    }

    fn send(&mut self) {
        let now = mono_ms();
        let snap = if self.quiet() {
            crate::bridge_client::Snapshot::default()
        } else {
            self.track.snapshot(now)
        };
        self.link.pump(&mut self.reporter, now, &snap);
    }
}

fn ask_all(conn: &Connection, bus: &str) -> Option<HashMap<String, OwnedValue>> {
    conn.call_method(Some(bus), PATH, Some(PROPERTIES), "GetAll", &(PLAYER,))
        .ok()?
        .body()
        .deserialize()
        .ok()
}

/// 整數（播放器寫的型別不一定照規格）。
fn int(v: &OwnedValue) -> Option<i64> {
    match &**v {
        Value::I64(x) => Some(*x),
        Value::U64(x) => i64::try_from(*x).ok(),
        Value::I32(x) => Some(i64::from(*x)),
        Value::U32(x) => Some(i64::from(*x)),
        #[allow(clippy::cast_possible_truncation)]
        Value::F64(x) if x.is_finite() => Some(*x as i64),
        _ => None,
    }
}

fn text(v: &Value<'_>) -> Option<String> {
    match v {
        Value::Str(s) => Some(s.to_string()),
        Value::ObjectPath(p) => Some(p.to_string()),
        Value::Value(v) => text(v),
        _ => None,
    }
}

/// `GetAll` 的結果 → 屬性；缺的、型別不對的當作沒有。
fn props(all: &HashMap<String, OwnedValue>) -> Props {
    let meta: HashMap<String, OwnedValue> = all
        .get("Metadata")
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| HashMap::try_from(v).ok())
        .unwrap_or_default();
    let of = |k: &str| meta.get(k).and_then(|v| text(v)).filter(|s| !s.is_empty());
    let artists = match meta.get("xesam:artist").map(|v| &**v) {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(text)
            .filter(|s| !s.is_empty())
            .collect(),
        Some(v) => text(v).into_iter().filter(|s| !s.is_empty()).collect(),
        None => Vec::new(),
    };
    Props {
        status: all
            .get("PlaybackStatus")
            .and_then(|v| text(v))
            .map_or(Status::Stopped, |s| Status::of(&s)),
        rate: all.get("Rate").and_then(|v| match &**v {
            Value::F64(x) if x.is_finite() && *x > 0.0 => Some(*x),
            _ => None,
        }),
        track_id: of("mpris:trackid"),
        url: of("xesam:url"),
        title: of("xesam:title"),
        artists,
        length: meta.get("mpris:length").and_then(int),
    }
}

/// 連上匯流排，一直跟到停止或斷線。
fn follow(
    pipe: &str,
    options: &Options,
    tx: &Sender<Event>,
    rx: &Receiver<Event>,
    tell: &mut dyn FnMut(bool),
) -> End {
    let Ok((conn, bus)) = open(options.address.as_deref(), tx) else {
        tell(false);
        return End::Lost;
    };
    tell(true);
    let mut players: Vec<Live> = Vec::new();
    let add = |players: &mut Vec<Live>, name: &str| {
        let Some(player) = player_name(name).filter(|p| options.browsers || !is_browser(p)) else {
            return;
        };
        if players.len() >= MAX_PLAYERS || players.iter().any(|p| p.bus == name) {
            return;
        }
        let Some(owner) = name
            .try_into()
            .ok()
            .and_then(|n| bus.get_name_owner(n).ok())
        else {
            return;
        };
        let mut live = Live {
            bus: name.to_string(),
            owner: owner.to_string(),
            track: Track::default(),
            reporter: Reporter::for_player(&player),
            link: Link::new(pipe),
            misses: 0,
        };
        live.refresh(&conn);
        live.send();
        players.push(live);
    };
    for name in bus.list_names().unwrap_or_default() {
        add(&mut players, name.as_str());
    }
    let end = loop {
        let now = mono_ms();
        // 播放中固定每 0.2 秒送一次（和外掛一樣；位置隔一段才更新的播放器送推算的）
        let playing = players
            .iter()
            .any(|p| p.track.props().status == Status::Playing);
        let due = players
            .iter()
            .filter(|p| !p.quiet())
            .map(|p| p.track.next())
            .fold(now + if playing { POLL_MS } else { WAKE_MS }, f64::min);
        let wait = Duration::from_secs_f64((due - now).max(0.0) / 1_000.0);
        let got = if players.is_empty() {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            rx.recv_timeout(wait)
        };
        match got {
            Err(RecvTimeoutError::Disconnected) => break End::Stopped,
            Ok(first) => {
                // 排著的一次處理完：同一個播放器連續發了好幾則「變了」，只問一次
                let mut changed: Vec<(String, bool)> = Vec::new();
                let mut end = None;
                for e in std::iter::once(first).chain(rx.try_iter()) {
                    match e {
                        Event::Stop => end = Some(End::Stopped),
                        Event::Lost => end = end.or(Some(End::Lost)),
                        Event::Bus(m) => match told(&m) {
                            Some(Told::Owner { name, owner: None }) => {
                                let full = players.len() >= MAX_PLAYERS;
                                players.retain_mut(|p| {
                                    let gone = p.bus == name;
                                    if gone {
                                        p.link.close();
                                    }
                                    !gone
                                });
                                if full {
                                    // 空出位置：之前排不下的補上
                                    for name in bus.list_names().unwrap_or_default() {
                                        add(&mut players, name.as_str());
                                    }
                                }
                            }
                            Some(Told::Owner {
                                name,
                                owner: Some(owner),
                            }) => {
                                if let Some(p) = players.iter_mut().find(|p| p.bus == name) {
                                    p.owner = owner;
                                    p.misses = 0;
                                } else {
                                    add(&mut players, &name);
                                }
                            }
                            Some(Told::Changed { sender, seeked }) => {
                                match changed.iter_mut().find(|(s, _)| *s == sender) {
                                    Some((_, before)) => *before |= seeked,
                                    None => changed.push((sender, seeked)),
                                }
                            }
                            None => {}
                        },
                    }
                }
                if let Some(end) = end {
                    break end;
                }
                for (sender, seeked) in changed {
                    for p in players.iter_mut().filter(|p| p.owner == sender) {
                        if seeked {
                            p.track.seeked();
                        }
                        p.refresh(&conn);
                        p.send();
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                let now = mono_ms();
                for p in &mut players {
                    if !p.quiet() && p.track.next() <= now {
                        p.poll(&conn);
                    }
                    p.send();
                }
            }
        }
    };
    for p in &mut players {
        p.link.close();
    }
    let _ = conn.close();
    if matches!(end, End::Lost) {
        tell(false);
    }
    end
}

/// 連上工作階段匯流排、訂要收的通知；另一條執行緒把通知交過來。
fn open(
    address: Option<&str>,
    tx: &Sender<Event>,
) -> zbus::Result<(Connection, DBusProxy<'static>)> {
    let to = match address {
        Some(a) => Builder::address(a)?,
        None => Builder::session()?,
    };
    let conn = to.method_timeout(ASK).build()?;
    let bus = DBusProxy::new(&conn)?;
    let signal = || MatchRule::builder().msg_type(Type::Signal);
    for rule in [
        signal()
            .interface("org.freedesktop.DBus")?
            .member("NameOwnerChanged")?
            .arg0ns("org.mpris.MediaPlayer2")?
            .build(),
        signal()
            .interface(PROPERTIES)?
            .member("PropertiesChanged")?
            .path(PATH)?
            .build(),
        signal()
            .interface(PLAYER)?
            .member("Seeked")?
            .path(PATH)?
            .build(),
    ] {
        bus.add_match_rule(rule)?;
    }
    let (messages, tx) = (MessageIterator::from(&conn), tx.clone());
    std::thread::Builder::new()
        .name("karastella-mpris-bus".into())
        .spawn(move || {
            for m in messages {
                let Ok(m) = m else { break };
                if m.message_type() == Type::Signal && tx.send(Event::Bus(m)).is_err() {
                    return;
                }
            }
            let _ = tx.send(Event::Lost);
        })
        .map_err(|e| zbus::Error::InputOutput(std::sync::Arc::new(e)))?;
    Ok((conn, bus))
}

/// 通知說了什麼。
enum Told {
    /// 播放器開了、關了、換了行程
    Owner { name: String, owner: Option<String> },
    /// 屬性變了、跳轉了
    Changed { sender: String, seeked: bool },
}

fn told(m: &Message) -> Option<Told> {
    let head = m.header();
    match head.member()?.as_str() {
        "NameOwnerChanged" => {
            let (name, _, owner): (String, String, String) = m.body().deserialize().ok()?;
            Some(Told::Owner {
                name,
                owner: (!owner.is_empty()).then_some(owner),
            })
        }
        "PropertiesChanged" => {
            let (interface, _, _): (String, HashMap<String, OwnedValue>, Vec<String>) =
                m.body().deserialize().ok()?;
            (interface == PLAYER).then_some(Told::Changed {
                sender: head.sender()?.to_string(),
                seeked: false,
            })
        }
        "Seeked" => Some(Told::Changed {
            sender: head.sender()?.to_string(),
            seeked: true,
        }),
        _ => None,
    }
}
