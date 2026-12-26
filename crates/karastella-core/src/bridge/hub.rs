//! 每個連線的狀態、仲裁與流量控制。時間都由呼叫端給（單調時鐘的毫秒；測試可以注入）。

use std::collections::{BTreeMap, VecDeque};

use super::{
    HELLO_MS, LOG_PER_SEC, Level, MAX_BAD_FRAMES, Msg, NOW_PLAYING_PER_SEC, PlayState, Reject,
    TIMEOUT_MS, VERSIONS, parse, welcome,
};

/// 連線的編號（管道那一層給的）。
pub type ConnId = u64;

/// 同時最多幾個外掛連線（暫定，PV-69）。
pub const MAX_CONNS: usize = 8;
/// 同一種原因最多記幾次（以播放器＋pid 計，重連不重新計；§3.2；暫定，PV-69）。
pub const MAX_REPORTS: u32 = 10;
/// 事件佇列最多幾則（畫面端沒來取時不無限長大；位置另外只留最新一則）。
pub const MAX_EVENTS: usize = 256;

/// 要管道那一層做的事。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// 送一行給這個連線。
    Reply(ConnId, Vec<u8>),
    /// 送完已排的回覆、等對方讀走（最多 1 秒）或斷線後關閉（拒絕時；不丟掉還沒讀的資料）。
    Close(ConnId),
    /// 立刻斷線（逾時、框幀錯誤太多）。
    Disconnect(ConnId),
}

/// 一個來源（連線）的資訊（設定畫面「播放器」頁、系統匣「來源播放器 ▸」）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceInfo {
    pub conn: ConnId,
    /// 作業系統回報的 pid。
    pub pid: u32,
    pub player: String,
    /// 同名播放器的序號（1 起）；只有一個時是 1。
    pub number: u32,
    pub player_version: Option<String>,
    pub adapter_version: Option<String>,
    pub playing: bool,
}

/// 給畫面端的事件。曲目、狀態、位置、跳轉只送作用來源的；換了作用來源時補送它目前的曲目與狀態。
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// 來源清單變了。
    Sources(Vec<SourceInfo>),
    /// 作用來源變了（`None`＝沒有）。
    Active(Option<ConnId>),
    /// 換到的作用來源沒有曲目（或沒有作用來源）：接在 `Active` 之後送。畫面端清掉前一個來源的歌——
    /// 其他播放器還連著時來源清單不是空的，只看清單會停在已經關掉的那首歌。
    NoTrack,
    NowPlaying {
        conn: ConnId,
        path: Option<String>,
        subsong: Option<u32>,
        title: Option<String>,
        artist: Option<String>,
        album: Option<String>,
        duration_ms: Option<u64>,
        tags: Vec<(String, String)>,
        /// 和這個播放器（pid）上一次的曲目相同（重連後的重送）：不算換曲，本首微調不歸零。
        same_track: bool,
    },
    State {
        conn: ConnId,
        state: PlayState,
        mono_clock_ms: Option<f64>,
    },
    Position {
        conn: ConnId,
        pos_ms: u64,
        mono_clock_ms: f64,
        /// 播放器的速率（選填，照外掛送的）
        rate: Option<f64>,
    },
    Seek {
        conn: ConnId,
        pos_ms: u64,
        mono_clock_ms: Option<f64>,
    },
    /// 外掛送來的記錄（所有來源的；畫面端存在記憶體、照開關寫記錄檔）。
    Log {
        conn: ConnId,
        player: String,
        level: Level,
        code: String,
        message: String,
    },
    /// 這一秒有幾則 `log` 因為太多被丟掉。
    LogDropped { conn: ConnId, count: u32 },
    /// 拒絕了一個外掛：`version`（`plugin_older`＝外掛的版本比較舊）、`busy`、`user`。`player`：版本不符時知道是哪一個
    /// （其他原因還沒收到 `hello`，是空字串）。
    Rejected {
        conn: ConnId,
        player: String,
        reason: &'static str,
        plugin_older: bool,
    },
    /// 不合規的訊息（以播放器＋pid、原因計，各最多 [`MAX_REPORTS`] 次）。
    Bad { conn: ConnId, fault: &'static str },
    /// 斷線的原因（`timeout`、`no_hello`、`bad_frames`、`closed`）。
    Disconnected {
        conn: ConnId,
        player: String,
        reason: &'static str,
    },
}

#[derive(Clone, Debug)]
struct NowPlaying {
    path: Option<String>,
    subsong: Option<u32>,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    duration_ms: Option<u64>,
    tags: Vec<(String, String)>,
}

#[derive(Debug)]
struct Conn {
    pid: u32,
    connected: f64,
    last_msg: f64,
    hello: Option<(String, Option<String>, Option<String>)>,
    /// 拒絕了，等關閉。
    rejected: bool,
    bad_frames: u32,
    /// 最近一次活動（`state` 變成 `play` 或送 `now_playing`；不含重送）。
    activity: Option<f64>,
    now_playing: Option<NowPlaying>,
    /// 最近一次的曲目和這個播放器（pid）上一次的相同（重連後的重送）。
    np_same: bool,
    state: Option<(PlayState, Option<f64>)>,
    position: Option<(u64, f64)>,
    /// 這個來源最近一次送的速率（換來源時一起交出）
    rate: Option<f64>,
    /// `now_playing` 的流量：這一秒的起點與次數、等著處理的最新一則。
    np_window: (f64, u32),
    np_pending: Option<(NowPlaying, bool)>,
    log_window: (f64, u32, u32),
}

/// 所有連線。
#[derive(Debug, Default)]
pub struct Hub {
    conns: BTreeMap<ConnId, Conn>,
    active: Option<ConnId>,
    /// 你指定的來源（`hello.player`）；`None`＝自動。
    pinned: Option<String>,
    events: VecDeque<Event>,
    /// 只留最新一則的位置（作用來源的）。
    pending_position: Option<Event>,
    /// （播放器, pid, 原因）→ 記過幾次。
    reports: BTreeMap<(String, u32, &'static str), u32>,
    /// pid → 上一次的曲目（path, subsong）；重連後的重送是不是同一首。
    last_track: BTreeMap<u32, (Option<String>, Option<u32>)>,
    /// 自己這個行程的 pid（[`Hub::relays_from`]）。
    own_pid: Option<u32>,
}

impl Hub {
    #[must_use]
    pub fn new() -> Hub {
        Hub::default()
    }

    /// 這個行程自己也會連進來（Linux 讀桌面環境的播放器）：同一個播放器另外有外掛連著時，
    /// 用外掛的，轉述的那一個不列、不選。
    pub fn relays_from(&mut self, pid: u32) {
        self.own_pid = Some(pid);
    }

    /// 這個連線是不是轉述的，而且同一個播放器的外掛也連著；`spoke`＝那個外掛要已經送過曲目或狀態才算
    /// （剛連上、還沒送出任何東西時先不換過去，畫面才不會空一下）。
    fn covered(&self, c: &Conn, spoke: bool) -> bool {
        let Some((player, ..)) = c.hello.as_ref().filter(|_| Some(c.pid) == self.own_pid) else {
            return false;
        };
        self.conns.values().any(|o| {
            o.pid != c.pid
                && !o.rejected
                && o.hello.as_ref().is_some_and(|h| &h.0 == player)
                && (!spoke || o.now_playing.is_some() || o.state.is_some())
        })
    }

    /// 指定來源（`hello.player`；`None`＝自動）。
    pub fn pin(&mut self, player: Option<String>) {
        self.pinned = player;
        self.rearbitrate();
    }

    /// 取出事件（位置排在最後、只有最新一則）。
    pub fn drain(&mut self) -> Vec<Event> {
        let mut out: Vec<Event> = self.events.drain(..).collect();
        out.extend(self.pending_position.take());
        out
    }

    fn push(&mut self, e: Event) {
        if self.events.len() >= MAX_EVENTS {
            // 太多沒取：丟最舊的（位置另外留，不在這裡）
            self.events.pop_front();
        }
        self.events.push_back(e);
    }

    fn sources(&self) -> Vec<SourceInfo> {
        let mut out: Vec<SourceInfo> = Vec::new();
        for (&id, c) in &self.conns {
            let Some((player, pv, av)) = c.hello.as_ref() else {
                continue;
            };
            if c.rejected || self.covered(c, false) {
                continue;
            }
            let same = out.iter().filter(|s| &s.player == player).count();
            out.push(SourceInfo {
                conn: id,
                pid: c.pid,
                player: player.clone(),
                number: u32::try_from(same + 1).unwrap_or(u32::MAX),
                player_version: pv.clone(),
                adapter_version: av.clone(),
                playing: matches!(c.state, Some((PlayState::Play, _))),
            });
        }
        out
    }

    fn report(&mut self, id: ConnId, fault: &'static str) {
        let Some(c) = self.conns.get(&id) else { return };
        let player = c.hello.as_ref().map_or_else(String::new, |h| h.0.clone());
        let n = self.reports.entry((player, c.pid, fault)).or_insert(0);
        if *n < MAX_REPORTS {
            *n += 1;
            self.push(Event::Bad { conn: id, fault });
        }
    }

    /// 連上了（管道那一層已確認是自己這個使用者）。
    pub fn connect(&mut self, id: ConnId, pid: u32, now: f64) -> Vec<Action> {
        if self.conns.values().filter(|c| !c.rejected).count() >= MAX_CONNS {
            self.push(Event::Rejected {
                conn: id,
                player: String::new(),
                reason: "busy",
                plugin_older: false,
            });
            return vec![
                Action::Reply(id, welcome(false, Some("busy"))),
                Action::Close(id),
            ];
        }
        self.conns.insert(
            id,
            Conn {
                pid,
                connected: now,
                last_msg: now,
                hello: None,
                rejected: false,
                bad_frames: 0,
                activity: None,
                now_playing: None,
                np_same: false,
                state: None,
                position: None,
                rate: None,
                np_window: (now, 0),
                np_pending: None,
                log_window: (now, 0, 0),
            },
        );
        Vec::new()
    }

    /// 管道那一層驗證使用者不符：回 `welcome{accepted:false, reason:"user"}` 後關閉。
    pub fn reject_user(&mut self, id: ConnId) -> Vec<Action> {
        self.push(Event::Rejected {
            conn: id,
            player: String::new(),
            reason: "user",
            plugin_older: false,
        });
        if let Some(c) = self.conns.get_mut(&id) {
            c.rejected = true;
        }
        vec![
            Action::Reply(id, welcome(false, Some("user"))),
            Action::Close(id),
        ]
    }

    /// 斷線了（對方關閉或管道那一層斷的）。
    pub fn disconnect(&mut self, id: ConnId, reason: &'static str) {
        if let Some(c) = self.conns.remove(&id) {
            if let Some(np) = &c.now_playing {
                self.last_track.insert(c.pid, (np.path.clone(), np.subsong));
            }
            if let Some((player, ..)) = c.hello.filter(|_| !c.rejected) {
                self.push(Event::Disconnected {
                    conn: id,
                    player,
                    reason,
                });
                self.push(Event::Sources(self.sources()));
            }
            if self.active == Some(id) {
                self.rearbitrate();
            }
        }
    }

    /// 收到一行（不含 `\n`）。
    pub fn line(&mut self, id: ConnId, bytes: &[u8], now: f64) -> Vec<Action> {
        let Some(c) = self.conns.get_mut(&id) else {
            return Vec::new();
        };
        if c.rejected {
            return Vec::new();
        }
        c.last_msg = now;
        let msg = match parse(bytes) {
            Ok(m) => {
                c.bad_frames = 0;
                m
            }
            Err(Reject::Framing(_)) => {
                c.bad_frames += 1;
                let too_many = c.bad_frames >= MAX_BAD_FRAMES;
                self.report(id, "too_long");
                if too_many {
                    self.disconnect(id, "bad_frames");
                    return vec![Action::Disconnect(id)];
                }
                return Vec::new();
            }
            Err(Reject::UnknownType) => {
                c.bad_frames = 0;
                return Vec::new();
            }
            Err(Reject::Field(_)) => {
                c.bad_frames = 0;
                self.report(id, "schema");
                return Vec::new();
            }
        };
        if let Msg::Hello {
            v,
            player,
            player_version,
            adapter_version,
        } = msg
        {
            if c.hello.is_some() {
                return Vec::new();
            }
            if v < VERSIONS.0 || v > VERSIONS.1 {
                c.rejected = true;
                self.push(Event::Rejected {
                    conn: id,
                    player,
                    reason: "version",
                    plugin_older: v < VERSIONS.0,
                });
                return vec![
                    Action::Reply(id, welcome(false, Some("version"))),
                    Action::Close(id),
                ];
            }
            c.hello = Some((player, player_version, adapter_version));
            self.push(Event::Sources(self.sources()));
            self.rearbitrate();
            return vec![Action::Reply(id, welcome(true, None))];
        }
        if c.hello.is_none() {
            // hello 之前的訊息丟棄
            return Vec::new();
        }
        match msg {
            Msg::NowPlaying {
                path,
                subsong,
                title,
                artist,
                album,
                duration_ms,
                tags,
                replay,
            } => {
                let np = NowPlaying {
                    path,
                    subsong,
                    title,
                    artist,
                    album,
                    duration_ms,
                    tags,
                };
                if now - c.np_window.0 >= 1_000.0 {
                    c.np_window = (now, 0);
                }
                if c.np_window.1 >= NOW_PLAYING_PER_SEC {
                    // 這一秒太多：只留最新一則，等下一秒（tick）
                    c.np_pending = Some((np, replay));
                } else {
                    c.np_window.1 += 1;
                    self.apply_now_playing(id, np, replay, now);
                }
            }
            Msg::State {
                state,
                mono_clock_ms,
                replay,
            } => {
                let was_play = matches!(c.state, Some((PlayState::Play, _)));
                c.state = Some((state, mono_clock_ms));
                if state == PlayState::Play && !was_play && !replay {
                    c.activity = Some(now);
                }
                let changed_playing = was_play != (state == PlayState::Play);
                if self.active == Some(id) {
                    self.push(Event::State {
                        conn: id,
                        state,
                        mono_clock_ms,
                    });
                }
                if changed_playing {
                    self.push(Event::Sources(self.sources()));
                }
                self.rearbitrate();
            }
            Msg::Position {
                pos_ms,
                mono_clock_ms,
                rate,
            } => {
                c.position = Some((pos_ms, mono_clock_ms));
                if rate.is_some() {
                    c.rate = rate;
                }
                if self.active == Some(id) {
                    self.pending_position = Some(Event::Position {
                        conn: id,
                        pos_ms,
                        mono_clock_ms,
                        rate,
                    });
                }
            }
            Msg::Seek {
                pos_ms,
                mono_clock_ms,
            } => {
                c.position = Some((pos_ms, mono_clock_ms.unwrap_or(now)));
                if self.active == Some(id) {
                    self.pending_position = None;
                    self.push(Event::Seek {
                        conn: id,
                        pos_ms,
                        mono_clock_ms,
                    });
                }
            }
            Msg::Ping => {}
            Msg::Log {
                level,
                code,
                message,
            } => {
                if now - c.log_window.0 >= 1_000.0 {
                    let dropped = c.log_window.2;
                    c.log_window = (now, 0, 0);
                    if dropped > 0 {
                        self.push(Event::LogDropped {
                            conn: id,
                            count: dropped,
                        });
                    }
                }
                let Some(c) = self.conns.get_mut(&id) else {
                    return Vec::new();
                };
                if c.log_window.1 >= LOG_PER_SEC {
                    c.log_window.2 += 1;
                } else {
                    c.log_window.1 += 1;
                    let player = c.hello.as_ref().map_or_else(String::new, |h| h.0.clone());
                    self.push(Event::Log {
                        conn: id,
                        player,
                        level,
                        code,
                        message,
                    });
                }
            }
            Msg::Bye => {
                self.disconnect(id, "closed");
                return vec![Action::Disconnect(id)];
            }
            Msg::Hello { .. } => {}
        }
        Vec::new()
    }

    fn apply_now_playing(&mut self, id: ConnId, np: NowPlaying, replay: bool, now: f64) {
        let Some(c) = self.conns.get_mut(&id) else {
            return;
        };
        let key = (np.path.clone(), np.subsong);
        let prev = c
            .now_playing
            .as_ref()
            .map(|p| (p.path.clone(), p.subsong))
            .or_else(|| self.last_track.get(&c.pid).cloned());
        let same_track = replay && prev.as_ref() == Some(&key);
        if !replay {
            c.activity = Some(now);
        }
        c.now_playing = Some(np.clone());
        c.np_same = same_track;
        // 換曲：舊的位置不再適用
        if !same_track {
            c.position = None;
        }
        let was_active = self.active == Some(id);
        self.rearbitrate();
        if was_active && self.active == Some(id) {
            self.emit_now_playing(id, &np, same_track);
        }
    }

    fn emit_now_playing(&mut self, id: ConnId, np: &NowPlaying, same_track: bool) {
        self.push(Event::NowPlaying {
            conn: id,
            path: np.path.clone(),
            subsong: np.subsong,
            title: np.title.clone(),
            artist: np.artist.clone(),
            album: np.album.clone(),
            duration_ms: np.duration_ms,
            tags: np.tags.clone(),
            same_track,
        });
    }

    /// 重新選作用來源；變了就送 `Active`，並補送新來源目前的曲目、狀態與位置。
    fn rearbitrate(&mut self) {
        let eligible =
            |c: &Conn| -> bool { c.hello.is_some() && !c.rejected && !self.covered(c, true) };
        let pinned = self.pinned.clone();
        let candidates: Vec<(&ConnId, &Conn)> = self
            .conns
            .iter()
            .filter(|(_, c)| eligible(c))
            .filter(|(_, c)| {
                pinned
                    .as_ref()
                    .is_none_or(|p| c.hello.as_ref().is_some_and(|h| &h.0 == p))
            })
            .collect();
        let by_activity = candidates
            .iter()
            .filter(|(_, c)| c.activity.is_some())
            .max_by(|a, b| {
                a.1.activity
                    .partial_cmp(&b.1.activity)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(a.0.cmp(b.0))
            })
            .map(|(id, _)| **id);
        let playing = candidates
            .iter()
            .find(|(_, c)| matches!(c.state, Some((PlayState::Play, _))))
            .map(|(id, _)| **id);
        let next = by_activity
            .or(playing)
            .or_else(|| candidates.first().map(|(id, _)| **id));
        if next == self.active {
            return;
        }
        self.active = next;
        self.pending_position = None;
        self.push(Event::Active(next));
        let has_track = next
            .and_then(|id| self.conns.get(&id))
            .is_some_and(|c| c.now_playing.is_some());
        if !has_track {
            self.push(Event::NoTrack);
        }
        if let Some(id) = next
            && let Some(c) = self.conns.get(&id)
        {
            let np = c.now_playing.clone();
            let same = c.np_same;
            let st = c.state;
            let pos = c.position;
            let rate = c.rate;
            if let Some(np) = np {
                self.emit_now_playing(id, &np, same);
            }
            if let Some((state, mono)) = st {
                self.push(Event::State {
                    conn: id,
                    state,
                    mono_clock_ms: mono,
                });
            }
            if let Some((pos_ms, mono)) = pos {
                self.pending_position = Some(Event::Position {
                    conn: id,
                    pos_ms,
                    mono_clock_ms: mono,
                    rate,
                });
            }
        }
    }

    /// 定時呼叫（例：每 250 ms）：`hello` 的期限、逾時、延後的 `now_playing`。
    pub fn tick(&mut self, now: f64) -> Vec<Action> {
        let mut actions = Vec::new();
        let ids: Vec<ConnId> = self.conns.keys().copied().collect();
        for id in ids {
            let Some(c) = self.conns.get_mut(&id) else {
                continue;
            };
            if c.rejected {
                continue;
            }
            if c.hello.is_none() && now - c.connected > HELLO_MS {
                self.disconnect(id, "no_hello");
                self.conns.remove(&id);
                actions.push(Action::Disconnect(id));
                continue;
            }
            if now - c.last_msg > TIMEOUT_MS {
                self.disconnect(id, "timeout");
                actions.push(Action::Disconnect(id));
                continue;
            }
            if c.np_pending.is_some() && now - c.np_window.0 >= 1_000.0 {
                c.np_window = (now, 1);
                if let Some((np, replay)) = c.np_pending.take() {
                    self.apply_now_playing(id, np, replay, now);
                }
            }
        }
        actions
    }

    /// 目前的作用來源。
    #[must_use]
    pub fn active(&self) -> Option<ConnId> {
        self.active
    }

    /// 目前的來源清單。
    #[must_use]
    pub fn list(&self) -> Vec<SourceInfo> {
        self.sources()
    }
}
