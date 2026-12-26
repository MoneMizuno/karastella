//! player-bridge 的伺服器＋仲裁（核心的 [`Hub`]）放在一條背景執行緒上，事件交給畫面端（Rust 版的桌面歌詞用）。
//! 和 `karastella-py` 的 `BridgeServer` 同一套迴圈（那邊轉成 JSON 給 Python；這邊直接交事件）。
//!
//! - 管道的收送、`hub.tick`（250 ms 一次）都在背景執行緒；畫面端用 [`HubService::events`] 取（不會等）。
//! - 位置事件只留最新一則（畫面端每一格取一次，中間的舊位置沒有用）。
//! - 停止：丟掉這個物件時關掉所有連線、放出名稱。

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use karastella_core::bridge::hub::{Action, Event, Hub};

use karastella_shell::bridge::{Error, Incoming, Server};

/// 排著還沒取的事件最多幾則（畫面卡住時不無限長大；滿了丟最舊的）。
const MAX_QUEUE: usize = 1024;

struct Shared {
    queue: Mutex<VecDeque<Event>>,
    stop: AtomicBool,
}

/// 在背景跑的 player-bridge。
pub struct HubService {
    shared: Arc<Shared>,
    pin_tx: Sender<Option<String>>,
    thread: Option<JoinHandle<()>>,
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

fn run(shared: &Shared, server: &Server, pins: &Receiver<Option<String>>) {
    let mut hub = Hub::new();
    // 讀桌面環境的播放器時，自己這個行程也會連進來（Linux）
    hub.relays_from(std::process::id());
    let mut last_tick = 0.0f64;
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
        if !events.is_empty()
            && let Ok(mut q) = shared.queue.lock()
        {
            for e in events {
                let is_pos = matches!(e, Event::Position { .. });
                if is_pos && matches!(q.back(), Some(Event::Position { .. })) {
                    q.pop_back();
                }
                if q.len() >= MAX_QUEUE {
                    q.pop_front();
                }
                q.push_back(e);
            }
        }
    }
}

impl HubService {
    /// 開始收。`pipe`：管道名稱（None＝正式的那一個；測試一律給自己的名稱，不要佔用正式的）。
    pub fn start(pipe: Option<&str>) -> Result<HubService, Error> {
        let server = match pipe {
            Some(n) => Server::start_named(n)?,
            None => Server::start()?,
        };
        let shared = Arc::new(Shared {
            queue: Mutex::new(VecDeque::new()),
            stop: AtomicBool::new(false),
        });
        let (pin_tx, pin_rx) = channel();
        let s = shared.clone();
        let thread = std::thread::Builder::new()
            .name("karastella-bridge-hub".into())
            .spawn(move || run(&s, &server, &pin_rx))
            .map_err(|e| Error::Os(e.raw_os_error().unwrap_or(-1)))?;
        Ok(HubService {
            shared,
            pin_tx,
            thread: Some(thread),
        })
    }

    /// 取出排著的事件（照發生的順序；沒有時是空的，不會等）。
    pub fn events(&self) -> Vec<Event> {
        self.shared
            .queue
            .lock()
            .map(|mut q| q.drain(..).collect())
            .unwrap_or_default()
    }

    /// 指定來源（`hello.player`；None＝自動）。
    pub fn pin(&self, player: Option<String>) {
        let _ = self.pin_tx.send(player);
    }
}

impl Drop for HubService {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
