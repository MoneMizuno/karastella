//! 桌面歌詞用的 player-bridge：`karastella-shell` 的伺服器（Windows 具名管道、Linux 的 socket）＋核心的
//! `Hub`，接在一條 Rust 執行緒上。Linux 另外可以讀桌面環境的播放器資訊（[`BridgeServer::follow_desktop`]）。
//!
//! - 執行緒：收管道的事件 → 交給 `Hub`（時間用 `mono_ms()`）→ 照指示回覆、送完再關或斷線；每 250 ms `tick`。
//! - 給畫面端的事件排進佇列（JSON 字串）、設事件物件；畫面端用 `QWinEventNotifier`（Linux：`QSocketNotifier`）等、在主執行緒取。
//!   位置只留最新一則、通知最多 20 Hz；其他事件馬上通知。
//! - Python 不在協定的路徑上：解析、驗證、仲裁都在 Rust。

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use karastella_core::bridge::{Action, Event, Hub, Level};
use karastella_shell::bridge::{Incoming, Server};
use karastella_shell::event::OsEvent;
use pyo3::prelude::*;

/// 佇列最多幾則（畫面端沒來取時丟最舊的；暫定，PV-69）。
const MAX_QUEUE: usize = 1024;
/// 位置通知的最短間隔（毫秒；20 Hz；暫定，PV-69）。
const POSITION_MS: f64 = 50.0;

fn level(l: Level) -> &'static str {
    match l {
        Level::Error => "error",
        Level::Warn => "warn",
        Level::Info => "info",
    }
}

fn state_name(s: karastella_core::bridge::PlayState) -> &'static str {
    match s {
        karastella_core::bridge::PlayState::Play => "play",
        karastella_core::bridge::PlayState::Pause => "pause",
        karastella_core::bridge::PlayState::Stop => "stop",
    }
}

fn to_json(e: &Event) -> serde_json::Value {
    use serde_json::json;
    match e {
        Event::Sources(list) => json!({"type": "sources", "sources": list.iter().map(|s| json!({
            "conn": s.conn, "pid": s.pid, "player": s.player, "number": s.number,
            "player_version": s.player_version, "adapter_version": s.adapter_version, "playing": s.playing,
        })).collect::<Vec<_>>()}),
        Event::Active(a) => json!({"type": "active", "conn": a}),
        Event::NoTrack => json!({"type": "no_track"}),
        Event::NowPlaying {
            conn,
            path,
            subsong,
            title,
            artist,
            album,
            duration_ms,
            tags,
            same_track,
        } => {
            json!({"type": "now_playing", "conn": conn, "path": path, "subsong": subsong, "title": title,
            "artist": artist, "album": album, "duration_ms": duration_ms,
            "tags": tags.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(), "same_track": same_track})
        }
        Event::State {
            conn,
            state,
            mono_clock_ms,
        } => {
            json!({"type": "state", "conn": conn, "state": state_name(*state), "mono_clock_ms": mono_clock_ms})
        }
        Event::Position {
            conn,
            pos_ms,
            mono_clock_ms,
            rate,
        } => {
            json!({"type": "position", "conn": conn, "pos_ms": pos_ms, "mono_clock_ms": mono_clock_ms, "rate": rate})
        }
        Event::Seek {
            conn,
            pos_ms,
            mono_clock_ms,
        } => {
            json!({"type": "seek", "conn": conn, "pos_ms": pos_ms, "mono_clock_ms": mono_clock_ms})
        }
        Event::Log {
            conn,
            player,
            level: l,
            code,
            message,
        } => {
            json!({"type": "log", "conn": conn, "player": player, "level": level(*l), "code": code, "message": message})
        }
        Event::LogDropped { conn, count } => {
            json!({"type": "log_dropped", "conn": conn, "count": count})
        }
        Event::Rejected {
            conn,
            player,
            reason,
            plugin_older,
        } => {
            json!({"type": "rejected", "conn": conn, "player": player, "reason": reason, "plugin_older": plugin_older})
        }
        Event::Bad { conn, fault } => json!({"type": "bad", "conn": conn, "fault": fault}),
        Event::Disconnected {
            conn,
            player,
            reason,
        } => {
            json!({"type": "disconnected", "conn": conn, "player": player, "reason": reason})
        }
    }
}

struct Shared {
    queue: Mutex<VecDeque<(bool, String)>>,
    event: OsEvent,
    stop: AtomicBool,
}

/// 桌面歌詞的 player-bridge。`start()` 回 None＝管道的名稱被別的程式佔用（提示「通道被其他程式佔用」，lyrics-ui §5）。
#[pyclass(module = "karastella", frozen)]
pub struct BridgeServer {
    shared: Arc<Shared>,
    pin_tx: Mutex<Sender<Option<String>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
    /// 桌面環境的播放器資訊
    #[cfg(target_os = "linux")]
    desktop: Mutex<Option<karastella_shell::mpris::dbus::Source>>,
}

fn apply(server: &Server, actions: Vec<Action>) {
    for a in actions {
        match a {
            Action::Reply(id, line) => server.send(id, line),
            Action::Close(id) => server.close(id),
            Action::Disconnect(id) => server.disconnect(id),
        }
    }
}

fn run(shared: &Arc<Shared>, server: &Server, pins: &Receiver<Option<String>>) {
    let mut hub = Hub::new();
    // 讀桌面環境的播放器時，自己這個行程也會連進來（Linux）
    hub.relays_from(std::process::id());
    let mut last_tick = 0.0f64;
    let mut last_signal = 0.0f64;
    let mut dirty = false;
    while !shared.stop.load(Ordering::SeqCst) {
        let incoming = server.recv(Duration::from_millis(25));
        let now = karastella_shell::mono_ms();
        for e in incoming {
            let acts = match e {
                Incoming::Connected { id, pid } => hub.connect(id, pid, now),
                Incoming::Line { id, data } => hub.line(id, &data, now),
                // 過長的一行：協定那一層算框幀錯誤
                Incoming::Oversized { id } => hub.line(id, &[0xFF], now),
                Incoming::WrongUser { id } => hub.reject_user(id),
                Incoming::Gone { id } => {
                    hub.disconnect(id, "closed");
                    Vec::new()
                }
            };
            apply(server, acts);
        }
        while let Ok(p) = pins.try_recv() {
            hub.pin(p);
        }
        if now - last_tick >= 250.0 {
            last_tick = now;
            let acts = hub.tick(now);
            apply(server, acts);
        }
        let events = hub.drain();
        let mut urgent = false;
        if !events.is_empty()
            && let Ok(mut q) = shared.queue.lock()
        {
            for e in &events {
                let is_pos = matches!(e, Event::Position { .. });
                urgent |= !is_pos;
                let line = to_json(e).to_string();
                // 位置只留最新一則（佇列尾端的那一則換掉）
                if is_pos && q.back().is_some_and(|(p, _)| *p) {
                    q.pop_back();
                }
                if q.len() >= MAX_QUEUE {
                    q.pop_front();
                }
                q.push_back((is_pos, line));
            }
            dirty = true;
        }
        if dirty && (urgent || now - last_signal >= POSITION_MS) {
            shared.event.set();
            last_signal = now;
            dirty = false;
        }
    }
}

#[pymethods]
impl BridgeServer {
    #[staticmethod]
    pub fn start() -> PyResult<Option<Self>> {
        let server = match Server::start() {
            Ok(s) => s,
            Err(karastella_shell::bridge::Error::Taken) => return Ok(None),
            Err(karastella_shell::bridge::Error::Os(c)) => {
                return Err(pyo3::exceptions::PyOSError::new_err(format!(
                    "bridge: os error {c}"
                )));
            }
        };
        let event =
            OsEvent::new().map_err(|e| pyo3::exceptions::PyOSError::new_err(format!("{e:?}")))?;
        let shared = Arc::new(Shared {
            queue: Mutex::new(VecDeque::new()),
            event,
            stop: AtomicBool::new(false),
        });
        let (pin_tx, pin_rx) = channel();
        let s = shared.clone();
        let thread = std::thread::Builder::new()
            .name("karastella-bridge-hub".into())
            .spawn(move || run(&s, &server, &pin_rx))
            .map_err(|e| pyo3::exceptions::PyOSError::new_err(e.to_string()))?;
        Ok(Some(Self {
            shared,
            pin_tx: Mutex::new(pin_tx),
            thread: Mutex::new(Some(thread)),
            #[cfg(target_os = "linux")]
            desktop: Mutex::new(None),
        }))
    }

    /// Linux：讀桌面環境的播放器資訊（MPRIS），當成一個個播放器外掛連進來；`browsers`＝瀏覽器也跟。改了設定就再叫一次。
    /// 匯流排連上了、連不上時排一則 `{"type": "desktop", "ok": …}`。
    #[cfg(target_os = "linux")]
    #[pyo3(signature = (on, browsers=false))]
    pub fn follow_desktop(&self, py: Python<'_>, on: bool, browsers: bool) -> PyResult<()> {
        // 停掉舊的要等它那一條執行緒結束（最多一次詢問的期限）
        py.detach(|| {
            let Ok(mut now) = self.desktop.lock() else {
                return Ok(());
            };
            *now = None;
            if on && let Some(pipe) = karastella_shell::bridge::pipe_name() {
                let shared = self.shared.clone();
                *now = Some(karastella_shell::mpris::dbus::Source::start(
                    &pipe,
                    karastella_shell::mpris::dbus::Options {
                        browsers,
                        address: None,
                    },
                    move |ok| {
                        if let Ok(mut q) = shared.queue.lock() {
                            let line = serde_json::json!({"type": "desktop", "ok": ok});
                            q.push_back((false, line.to_string()));
                        }
                        shared.event.set();
                    },
                )?);
            }
            Ok(())
        })
    }

    /// 給 `QWinEventNotifier`（Linux：`QSocketNotifier`）的事件句柄（有新事件時被設起來）。
    #[getter]
    pub fn event_handle(&self) -> isize {
        self.shared.event.handle()
    }

    /// 取出排著的事件（JSON 字串，照發生的順序）。
    pub fn take(&self) -> Vec<String> {
        self.shared.event.clear();
        self.shared
            .queue
            .lock()
            .map(|mut q| q.drain(..).map(|(_, s)| s).collect())
            .unwrap_or_default()
    }

    /// 指定來源（`hello.player`；None＝自動）。
    #[pyo3(signature = (player=None))]
    pub fn pin(&self, player: Option<String>) {
        if let Ok(tx) = self.pin_tx.lock() {
            let _ = tx.send(player);
        }
    }

    /// 停止（結束時）：關掉所有連線、放出名稱。
    pub fn close(&self, py: Python<'_>) {
        #[cfg(target_os = "linux")]
        py.detach(|| {
            if let Ok(mut d) = self.desktop.lock() {
                *d = None;
            }
        });
        self.shared.stop.store(true, Ordering::SeqCst);
        let t = self.thread.lock().ok().and_then(|mut g| g.take());
        py.detach(move || {
            if let Some(t) = t {
                let _ = t.join();
            }
        });
    }
}

/// player-bridge 的管道名稱（測試與診斷用）。
#[pyfunction]
pub fn bridge_pipe_name() -> Option<String> {
    karastella_shell::bridge::pipe_name()
}
