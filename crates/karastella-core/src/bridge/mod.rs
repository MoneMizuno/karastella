//! player-bridge 線路協定第 1 版（plugin-ipc §2、§3、§6、§7；已凍結）。
//!
//! 這一層只有協定：解析與驗證（[`parse`]）、每個連線的狀態與仲裁（[`Hub`]）。不碰 I/O——管道在 `karastella-shell`，
//! 它把「連上（帶作業系統回報的 pid）」「收到一行」「斷線」交進來，照 [`Action`] 回覆或斷線。所以能在任何平台上測，
//! 也能用任意位元組做性質測試（robustness-and-safety §7）。
//!
//! - **框幀**：一行一則 UTF-8 JSON；每則最多 [`MAX_LINE`] 位元組（序列化之後）。
//! - **三種不合規**（§3.2）：框幀錯誤（超長、不是 UTF-8、不是 JSON 物件）連續 [`MAX_BAD_FRAMES`] 則就斷線；不認得的
//!   `type` 略過、不認得的欄位照收（向前相容）；認得的欄位型別錯或超出範圍整則丟棄。這兩種都不算進斷線。
//! - **字串**：`path` 絕不截斷、不替換——超長、有控制字元、不是絕對路徑或網址的整個欄位不用；顯示用的字串在字的
//!   邊界截斷。
//! - **生命週期**（§3.4）：連上後 [`HELLO_MS`] 內要有 `hello`；[`TIMEOUT_MS`] 沒收到任何訊息就斷線；版本不支援回
//!   `welcome{accepted:false}`。
//! - **仲裁**：最近一次 `state` 變成 `play` 或送 `now_playing` 的連線是作用來源；`position` 與 `replay` 不算活動。
//! - **流量**：`now_playing` 每個連線每秒最多 [`NOW_PLAYING_PER_SEC`] 次（只處理最新的）；`log` 每秒最多 [`LOG_PER_SEC`] 則。

pub mod hub;

pub use hub::{Action, ConnId, Event, Hub, SourceInfo};

use serde::Deserialize;

/// 協定版本（支援的範圍）。
pub const VERSIONS: (u32, u32) = (1, 1);
/// 一則訊息最多幾位元組（序列化之後）。
pub const MAX_LINE: usize = 64 * 1024;
/// 連續幾則框幀錯誤就斷線。
pub const MAX_BAD_FRAMES: u32 = 32;
/// 連上後幾毫秒內要有 `hello`。
pub const HELLO_MS: f64 = 2_000.0;
/// 幾毫秒沒收到任何訊息就斷線（外掛每 2 秒送 `ping`）。
pub const TIMEOUT_MS: f64 = 5_000.0;
/// `now_playing` 每個連線每秒最多處理幾次（暫定，PV-69）。
pub const NOW_PLAYING_PER_SEC: u32 = 2;
/// `log` 每個連線每秒最多幾則。
pub const LOG_PER_SEC: u32 = 10;
/// 路徑最多幾位元組（跳脫前）。
pub const MAX_PATH: usize = 32 * 1024;
/// 顯示用字串最多幾位元組（跳脫前）。
pub const MAX_TEXT: usize = 1024;
/// 標籤：最多幾項、鍵與值的上限、合計。
pub const MAX_TAGS: usize = 32;
pub const MAX_TAG_KEY: usize = 64;
pub const MAX_TAGS_TOTAL: usize = 16 * 1024;

/// 播放狀態。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayState {
    Play,
    Pause,
    Stop,
}

/// `log` 的等級。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Error,
    Warn,
    Info,
}

/// 外掛送來、驗證過的訊息。
#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    Hello {
        v: u32,
        player: String,
        player_version: Option<String>,
        adapter_version: Option<String>,
    },
    NowPlaying {
        path: Option<String>,
        subsong: Option<u32>,
        title: Option<String>,
        artist: Option<String>,
        album: Option<String>,
        duration_ms: Option<u64>,
        tags: Vec<(String, String)>,
        replay: bool,
    },
    State {
        state: PlayState,
        mono_clock_ms: Option<f64>,
        replay: bool,
    },
    Position {
        pos_ms: u64,
        mono_clock_ms: f64,
        /// 播放器的速率（選填）：沒給＝照上一次的（桌面歌詞那一端記著）
        rate: Option<f64>,
    },
    Seek {
        pos_ms: u64,
        mono_clock_ms: Option<f64>,
    },
    Ping,
    Log {
        level: Level,
        code: String,
        message: String,
    },
    Bye,
}

/// 不合規的種類（§3.2）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reject {
    /// 框幀錯誤：超長、不是 UTF-8、不是 JSON 物件、沒有 `v` 或 `type`。算進斷線的計數。
    Framing(&'static str),
    /// 不認得的 `type`：略過，不算。
    UnknownType,
    /// 認得的欄位型別錯、超出範圍、重複：整則丟棄，不算。
    Field(&'static str),
}

impl Reject {
    /// 診斷用的列舉（`ipc.bad_message` 的 `fault`）。
    #[must_use]
    pub fn fault(&self) -> &'static str {
        match self {
            Reject::Framing(_) => "too_long",
            Reject::UnknownType => "schema",
            Reject::Field(_) => "schema",
        }
    }
}

#[derive(Deserialize)]
struct Envelope {
    v: serde_json::Value,
    #[serde(rename = "type")]
    kind: serde_json::Value,
}

#[derive(Deserialize)]
struct HelloJ {
    player: serde_json::Value,
    player_version: Option<serde_json::Value>,
    adapter_version: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct NowPlayingJ {
    path: Option<serde_json::Value>,
    subsong: Option<serde_json::Value>,
    title: Option<serde_json::Value>,
    artist: Option<serde_json::Value>,
    album: Option<serde_json::Value>,
    duration_ms: Option<serde_json::Value>,
    tags: Option<serde_json::Value>,
    replay: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct StateJ {
    state: serde_json::Value,
    mono_clock_ms: Option<serde_json::Value>,
    replay: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct PositionJ {
    pos_ms: serde_json::Value,
    mono_clock_ms: serde_json::Value,
    rate: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct SeekJ {
    pos_ms: serde_json::Value,
    mono_clock_ms: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct LogJ {
    level: serde_json::Value,
    code: serde_json::Value,
    message: serde_json::Value,
}

/// 在字的邊界截到 `max` 位元組以內。
fn clip(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_owned();
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}

/// 選填的顯示用字串：不是字串就整則丟棄；太長的截斷。
fn text(v: Option<&serde_json::Value>, name: &'static str) -> Result<Option<String>, Reject> {
    match v {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(s)) => Ok(Some(clip(s, MAX_TEXT))),
        Some(_) => Err(Reject::Field(name)),
    }
}

fn uint(v: &serde_json::Value, name: &'static str) -> Result<u64, Reject> {
    v.as_u64().filter(|_| v.is_u64()).ok_or(Reject::Field(name))
}

fn opt_uint(v: Option<&serde_json::Value>, name: &'static str) -> Result<Option<u64>, Reject> {
    match v {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(x) => uint(x, name).map(Some),
    }
}

fn mono(v: &serde_json::Value) -> Result<f64, Reject> {
    v.as_f64()
        .filter(|x| x.is_finite() && *x >= 0.0)
        .ok_or(Reject::Field("mono_clock_ms"))
}

/// 選填的速率：有限的正數（0.1～10；超出範圍的照收、由對時那一端略過）；null／沒給＝None。
fn opt_rate(v: Option<&serde_json::Value>) -> Result<Option<f64>, Reject> {
    match v {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(x) => x
            .as_f64()
            .filter(|r| r.is_finite() && *r > 0.0)
            .map(Some)
            .ok_or(Reject::Field("rate")),
    }
}

fn opt_mono(v: Option<&serde_json::Value>) -> Result<Option<f64>, Reject> {
    match v {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(x) => mono(x).map(Some),
    }
}

fn flag(v: Option<&serde_json::Value>, name: &'static str) -> Result<bool, Reject> {
    match v {
        None | Some(serde_json::Value::Null) => Ok(false),
        Some(serde_json::Value::Bool(b)) => Ok(*b),
        Some(_) => Err(Reject::Field(name)),
    }
}

/// 路徑：絕不截斷、不替換。超長、有控制字元、不是絕對路徑或網址的 → 整個欄位不用（`None`）。型別不對整則丟棄。
fn path(v: Option<&serde_json::Value>) -> Result<Option<String>, Reject> {
    let s = match v {
        None | Some(serde_json::Value::Null) => return Ok(None),
        Some(serde_json::Value::String(s)) => s,
        Some(_) => return Err(Reject::Field("path")),
    };
    let absolute = {
        let b = s.as_bytes();
        (b.len() >= 3
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && (b[2] == b'\\' || b[2] == b'/'))
            || s.starts_with(r"\\")
            || s.starts_with('/')
            || s.split_once("://").is_some_and(|(scheme, _)| {
                !scheme.is_empty()
                    && scheme
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.')
            })
    };
    if s.len() > MAX_PATH || s.chars().any(char::is_control) || !absolute {
        return Ok(None);
    }
    Ok(Some(s.clone()))
}

fn tags(v: Option<&serde_json::Value>) -> Result<Vec<(String, String)>, Reject> {
    let m = match v {
        None | Some(serde_json::Value::Null) => return Ok(Vec::new()),
        Some(serde_json::Value::Object(m)) => m,
        Some(_) => return Err(Reject::Field("tags")),
    };
    let mut out = Vec::new();
    let mut total = 0usize;
    for (k, val) in m {
        let serde_json::Value::String(s) = val else {
            continue;
        };
        if k.is_empty() || k.len() > MAX_TAG_KEY || k.chars().any(char::is_control) {
            continue;
        }
        let s = clip(s, MAX_TEXT);
        total += k.len() + s.len();
        if out.len() >= MAX_TAGS || total > MAX_TAGS_TOTAL {
            break;
        }
        out.push((k.clone(), s));
    }
    Ok(out)
}

fn ident(s: &str, max: usize, extra: &[char]) -> bool {
    !s.is_empty()
        && s.len() <= max
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || extra.contains(&c))
}

/// 解析並驗證一則訊息（不含結尾的 `\n`）。
pub fn parse(line: &[u8]) -> Result<Msg, Reject> {
    if line.len() > MAX_LINE {
        return Err(Reject::Framing("too_long"));
    }
    let Ok(s) = std::str::from_utf8(line) else {
        return Err(Reject::Framing("utf8"));
    };
    let s = s.strip_suffix('\r').unwrap_or(s);
    let Ok(env) = serde_json::from_str::<Envelope>(s) else {
        return Err(Reject::Framing("json"));
    };
    let Some(v) = env.v.as_u64().filter(|_| env.v.is_u64()) else {
        return Err(Reject::Framing("v"));
    };
    let Some(kind) = env.kind.as_str() else {
        return Err(Reject::Framing("type"));
    };
    let v = u32::try_from(v).map_err(|_| Reject::Field("v"))?;
    // 欄位的重複：serde 的結構反序列化遇到重複的已知欄位會失敗（整則丟棄）
    let field = |_: serde_json::Error| Reject::Field("duplicate_or_missing");
    Ok(match kind {
        "hello" => {
            let h: HelloJ = serde_json::from_str(s).map_err(field)?;
            let player = h
                .player
                .as_str()
                .filter(|p| ident(p, 32, &['-']))
                .ok_or(Reject::Field("player"))?;
            Msg::Hello {
                v,
                player: player.to_owned(),
                player_version: text(h.player_version.as_ref(), "player_version")?,
                adapter_version: text(h.adapter_version.as_ref(), "adapter_version")?,
            }
        }
        "now_playing" => {
            let n: NowPlayingJ = serde_json::from_str(s).map_err(field)?;
            let subsong = opt_uint(n.subsong.as_ref(), "subsong")?
                .map(|x| u32::try_from(x).map_err(|_| Reject::Field("subsong")))
                .transpose()?;
            Msg::NowPlaying {
                path: path(n.path.as_ref())?,
                subsong,
                title: text(n.title.as_ref(), "title")?,
                artist: text(n.artist.as_ref(), "artist")?,
                album: text(n.album.as_ref(), "album")?,
                duration_ms: opt_uint(n.duration_ms.as_ref(), "duration_ms")?,
                tags: tags(n.tags.as_ref())?,
                replay: flag(n.replay.as_ref(), "replay")?,
            }
        }
        "state" => {
            let t: StateJ = serde_json::from_str(s).map_err(field)?;
            let state = match t.state.as_str() {
                Some("play") => PlayState::Play,
                Some("pause") => PlayState::Pause,
                Some("stop") => PlayState::Stop,
                _ => return Err(Reject::Field("state")),
            };
            Msg::State {
                state,
                mono_clock_ms: opt_mono(t.mono_clock_ms.as_ref())?,
                replay: flag(t.replay.as_ref(), "replay")?,
            }
        }
        "position" => {
            let p: PositionJ = serde_json::from_str(s).map_err(field)?;
            Msg::Position {
                pos_ms: uint(&p.pos_ms, "pos_ms")?,
                mono_clock_ms: mono(&p.mono_clock_ms)?,
                rate: opt_rate(p.rate.as_ref())?,
            }
        }
        "seek" => {
            let p: SeekJ = serde_json::from_str(s).map_err(field)?;
            Msg::Seek {
                pos_ms: uint(&p.pos_ms, "pos_ms")?,
                mono_clock_ms: opt_mono(p.mono_clock_ms.as_ref())?,
            }
        }
        "ping" => Msg::Ping,
        "log" => {
            let l: LogJ = serde_json::from_str(s).map_err(field)?;
            let level = match l.level.as_str() {
                Some("error") => Level::Error,
                Some("warn") => Level::Warn,
                Some("info") => Level::Info,
                _ => return Err(Reject::Field("level")),
            };
            let code = l
                .code
                .as_str()
                .filter(|c| ident(c, 64, &['.', '_']))
                .ok_or(Reject::Field("code"))?;
            let message = l
                .message
                .as_str()
                .map(|m| clip(m, MAX_TEXT))
                .ok_or(Reject::Field("message"))?;
            Msg::Log {
                level,
                code: code.to_owned(),
                message,
            }
        }
        "bye" => Msg::Bye,
        _ => return Err(Reject::UnknownType),
    })
}

/// `welcome` 的一行（含 `\n`）。
#[must_use]
pub fn welcome(accepted: bool, reason: Option<&str>) -> Vec<u8> {
    let mut m = serde_json::json!({
        "v": VERSIONS.1,
        "type": "welcome",
        "accepted": accepted,
        "versions": [VERSIONS.0, VERSIONS.1],
    });
    if let (Some(r), Some(o)) = (reason, m.as_object_mut()) {
        o.insert("reason".into(), serde_json::Value::String(r.to_owned()));
    }
    let mut out = m.to_string().into_bytes();
    out.push(b'\n');
    out
}

#[cfg(test)]
mod tests;
