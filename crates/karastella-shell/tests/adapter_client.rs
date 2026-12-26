//! 播放器外掛共用的用戶端（`adapters/bridge/`）對假伺服器。
//!
//! 用戶端由 `cargo xtask check` 用 MinGW 編成 `target/adapters/client/karastella_bridge.dll`（Linux 由
//! `cargo xtask adapters client` 用 gcc 編成 `libkarastella_bridge.so`），這裡載入它。
//! 假伺服器是測試自己開的通道（具名管道或抽象命名空間的 socket；每個測試一個名稱，不碰正式的名稱），
//! 可以照情境不讀、拒絕、斷線。用戶端送出的每一則都要通過核心的協定解析（`karastella_core::bridge::parse`）。
//! 平台各自的部分在 `adapter/`，情境兩個平台共用。
#![cfg(any(windows, target_os = "linux"))]
#![allow(unsafe_code, clippy::unwrap_used, clippy::missing_panics_doc)]

use std::ffi::{CString, c_char, c_int, c_ulong, c_void};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use karastella_core::bridge::{Msg, parse};
use serde_json::Value;

#[cfg(target_os = "linux")]
#[path = "adapter/linux.rs"]
mod sys;
#[cfg(windows)]
#[path = "adapter/windows.rs"]
mod sys;

use sys::test_pipe;

// ── 用戶端的 C 介面（karastella_bridge.h）

type ConsoleFn = unsafe extern "C" fn(*mut c_void, *const c_char);

#[repr(C)]
struct KbOptions {
    player: *const c_char,
    player_version: *const c_char,
    adapter_version: *const c_char,
    console: Option<ConsoleFn>,
    console_ctx: *mut c_void,
    pipe_name: *const c_char,
    retry_ms: u32,
    reject_retry_ms: u32,
    write_ms: u32,
    ping_ms: u32,
}

#[repr(C)]
struct KbTrack {
    path: *const c_char,
    subsong: i64,
    title: *const c_char,
    artist: *const c_char,
    album: *const c_char,
    duration_ms: i64,
    tags: *const *const c_char,
    tag_count: c_int,
}

#[repr(C)]
#[derive(Default, Debug, Clone, Copy)]
struct KbStats {
    connects: u32,
    lines_sent: u32,
    dropped: u32,
    write_timeouts: u32,
}

const KB_DISCONNECTED: c_int = 0;
const KB_ACCEPTED: c_int = 2;
const KB_REJECTED_VERSION: c_int = 3;

#[allow(clippy::struct_field_names)]
struct Api {
    open: unsafe extern "C" fn(*const KbOptions) -> *mut c_void,
    close: unsafe extern "C" fn(*mut c_void) -> c_int,
    now_playing: unsafe extern "C" fn(*mut c_void, *const KbTrack),
    state: unsafe extern "C" fn(*mut c_void, *const c_char),
    seek: unsafe extern "C" fn(*mut c_void, i64),
    position: unsafe extern "C" fn(*mut c_void, i64),
    log: unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char, *const c_char),
    status: unsafe extern "C" fn(*mut c_void) -> c_int,
    stats: unsafe extern "C" fn(*mut c_void, *mut KbStats),
    mono_ms: unsafe extern "C" fn() -> f64,
    trusted: unsafe extern "C" fn(c_ulong) -> c_int,
}

// 每個符號換成的型別由 Api 的欄位決定（巨集裡寫不出各自的型別註記）
#[allow(clippy::missing_transmute_annotations)]
fn api() -> &'static Api {
    static API: OnceLock<Api> = OnceLock::new();
    API.get_or_init(|| {
        macro_rules! sym {
            ($name:literal) => {
                // SAFETY: 名稱與型別照 karastella_bridge.h
                unsafe { std::mem::transmute(sys::symbol($name)) }
            };
        }
        Api {
            open: sym!(c"kb_open"),
            close: sym!(c"kb_close"),
            now_playing: sym!(c"kb_now_playing"),
            state: sym!(c"kb_state"),
            seek: sym!(c"kb_seek"),
            position: sym!(c"kb_position"),
            log: sym!(c"kb_log"),
            status: sym!(c"kb_status"),
            stats: sym!(c"kb_get_stats"),
            mono_ms: sym!(c"kb_mono_ms"),
            trusted: sym!(c"kb_server_trusted"),
        }
    })
}

/// 行程 pid 可以當伺服器嗎（`kb_server_trusted`）。C 的 unsigned long 在 Windows 是 32 位元、Linux 是 64 位元。
#[allow(clippy::useless_conversion)]
fn trusted(pid: u32) -> bool {
    unsafe { (api().trusted)(pid.into()) == 1 }
}

fn cstr(s: &str) -> CString {
    CString::new(s).unwrap()
}

unsafe extern "C" fn console_sink(ctx: *mut c_void, msg: *const c_char) {
    let sink = unsafe { &*ctx.cast::<Mutex<Vec<String>>>() };
    let s = unsafe { std::ffi::CStr::from_ptr(msg) }
        .to_string_lossy()
        .into_owned();
    sink.lock().unwrap().push(s);
}

#[derive(Default)]
struct Opts {
    pipe: Option<String>,
    retry_ms: u32,
    reject_retry_ms: u32,
    write_ms: u32,
    ping_ms: u32,
}

struct Client {
    p: *mut c_void,
    console: Box<Mutex<Vec<String>>>,
    _keep: Vec<CString>,
}

impl Client {
    fn open(o: &Opts) -> Client {
        let player = cstr("fb2k");
        let pv = cstr("2.26.1");
        let av = cstr("0.1.0");
        let pipe = o.pipe.as_deref().map(cstr);
        let console = Box::new(Mutex::new(Vec::new()));
        let opts = KbOptions {
            player: player.as_ptr(),
            player_version: pv.as_ptr(),
            adapter_version: av.as_ptr(),
            console: Some(console_sink),
            console_ctx: std::ptr::from_ref(&*console).cast_mut().cast(),
            pipe_name: pipe.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()),
            retry_ms: o.retry_ms,
            reject_retry_ms: o.reject_retry_ms,
            write_ms: o.write_ms,
            ping_ms: o.ping_ms,
        };
        let p = unsafe { (api().open)(&raw const opts) };
        assert!(!p.is_null());
        let mut keep = vec![player, pv, av];
        keep.extend(pipe);
        Client {
            p,
            console,
            _keep: keep,
        }
    }

    fn state(&self, s: &str) {
        let s = cstr(s);
        unsafe { (api().state)(self.p, s.as_ptr()) }
    }

    fn position(&self, ms: i64) {
        unsafe { (api().position)(self.p, ms) }
    }

    fn seek(&self, ms: i64) {
        unsafe { (api().seek)(self.p, ms) }
    }

    fn log(&self, level: &str, code: &str, message: &str) {
        let (l, c, m) = (cstr(level), cstr(code), cstr(message));
        unsafe { (api().log)(self.p, l.as_ptr(), c.as_ptr(), m.as_ptr()) }
    }

    fn now_playing(&self, t: &Track) {
        let c = |s: &Option<Vec<u8>>| s.as_ref().map(|b| CString::new(b.clone()).unwrap());
        let (path, title, artist, album) = (c(&t.path), c(&t.title), c(&t.artist), c(&t.album));
        let tags: Vec<CString> = t
            .tags
            .iter()
            .flat_map(|(k, v)| {
                [
                    CString::new(k.clone()).unwrap(),
                    CString::new(v.clone()).unwrap(),
                ]
            })
            .collect();
        let ptrs: Vec<*const c_char> = tags.iter().map(|s| s.as_ptr()).collect();
        let p = |s: &Option<CString>| s.as_ref().map_or(std::ptr::null(), |x| x.as_ptr());
        let track = KbTrack {
            path: p(&path),
            subsong: t.subsong,
            title: p(&title),
            artist: p(&artist),
            album: p(&album),
            duration_ms: t.duration_ms,
            tags: if ptrs.is_empty() {
                std::ptr::null()
            } else {
                ptrs.as_ptr()
            },
            tag_count: c_int::try_from(t.tags.len()).unwrap(),
        };
        unsafe { (api().now_playing)(self.p, &raw const track) }
    }

    fn status(&self) -> c_int {
        unsafe { (api().status)(self.p) }
    }

    fn stats(&self) -> KbStats {
        let mut s = KbStats::default();
        unsafe { (api().stats)(self.p, &raw mut s) };
        s
    }

    fn console(&self) -> Vec<String> {
        self.console.lock().unwrap().clone()
    }

    /// 關閉；回傳（是否乾淨地結束、花了多久）。
    fn close(mut self) -> (bool, Duration) {
        let t = Instant::now();
        let ok = unsafe { (api().close)(self.p) } == 1;
        self.p = std::ptr::null_mut();
        (ok, t.elapsed())
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if !self.p.is_null() {
            unsafe { (api().close)(self.p) };
        }
    }
}

#[derive(Clone)]
struct Track {
    path: Option<Vec<u8>>,
    subsong: i64,
    title: Option<Vec<u8>>,
    artist: Option<Vec<u8>>,
    album: Option<Vec<u8>>,
    duration_ms: i64,
    tags: Vec<(Vec<u8>, Vec<u8>)>,
}

impl Track {
    fn simple(path: &str) -> Track {
        Track {
            path: Some(path.as_bytes().to_vec()),
            subsong: -1,
            title: Some(b"T".to_vec()),
            artist: None,
            album: None,
            duration_ms: 180_000,
            tags: Vec::new(),
        }
    }
}

// ── 假伺服器

/// 讀一段的結果。
enum Got {
    Data(Vec<u8>),
    /// 期限內沒有東西。
    Nothing,
    /// 對方斷線了。
    Broken,
}

struct FakeServer {
    chan: sys::Channel,
    acc: Vec<u8>,
    lines: Vec<String>,
    broken: bool,
}

impl FakeServer {
    /// `buffer`：通道兩個方向的緩衝區大小（小的話對方很快就寫不進來）。
    fn new(name: &str, buffer: u32) -> FakeServer {
        FakeServer {
            chan: sys::Channel::new(name, buffer),
            acc: Vec::new(),
            lines: Vec::new(),
            broken: false,
        }
    }

    /// 等用戶端連上（最多 ms）。
    fn accept(&mut self, ms: u32) -> bool {
        self.chan.accept(ms)
    }

    /// 讀一段（最多 ms）；有資料回 true。斷線時 `broken`。
    fn read_some(&mut self, ms: u32) -> bool {
        match self.chan.read(ms) {
            Got::Data(d) => {
                self.acc.extend_from_slice(&d);
                while let Some(i) = self.acc.iter().position(|&b| b == b'\n') {
                    let line: Vec<u8> = self.acc.drain(..=i).collect();
                    self.lines
                        .push(String::from_utf8(line[..line.len() - 1].to_vec()).unwrap());
                }
                !d.is_empty()
            }
            Got::Nothing => false,
            Got::Broken => {
                self.broken = true;
                false
            }
        }
    }

    /// 讀到 `pred` 成立為止（最多 ms），回傳目前為止讀到的所有行。
    fn until(&mut self, ms: u64, pred: impl Fn(&[String]) -> bool) -> Vec<String> {
        let end = Instant::now() + Duration::from_millis(ms);
        while !pred(&self.lines) {
            assert!(
                Instant::now() < end && !self.broken,
                "等不到（斷線＝{}）：{:?}",
                self.broken,
                self.lines
                    .iter()
                    .map(|l| l.chars().take(200).collect::<String>())
                    .collect::<Vec<_>>()
            );
            self.read_some(100);
        }
        self.lines.clone()
    }

    /// 等對方斷線（最多 ms）。
    fn wait_broken(&mut self, ms: u64) -> bool {
        let end = Instant::now() + Duration::from_millis(ms);
        while !self.broken && Instant::now() < end {
            self.read_some(100);
        }
        self.broken
    }

    fn write(&self, data: &[u8]) {
        self.chan.write(data);
    }

    /// 斷掉這個連線（之後可以再 accept）。
    fn disconnect(&mut self) {
        self.chan.disconnect();
        self.acc.clear();
        self.lines.clear();
        self.broken = false;
    }
}

fn json(line: &str) -> Value {
    serde_json::from_str(line).unwrap()
}

fn kind(line: &str) -> String {
    json(line)["type"].as_str().unwrap().to_owned()
}

fn has(lines: &[String], t: &str) -> bool {
    lines.iter().any(|l| kind(l) == t)
}

fn find<'a>(lines: &'a [String], t: &str) -> &'a str {
    lines.iter().find(|l| kind(l) == t).unwrap()
}

/// 每一則都過核心的解析，而且不超過 64 KiB。
fn all_valid(lines: &[String]) {
    for l in lines {
        assert!(
            l.len() <= karastella_core::bridge::MAX_LINE,
            "{} 位元組",
            l.len()
        );
        assert!(
            parse(l.as_bytes()).is_ok(),
            "核心不收：{:?} {}",
            parse(l.as_bytes()),
            &l[..l.len().min(300)]
        );
    }
}

fn wait_status(c: &Client, want: c_int, ms: u64) -> bool {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if c.status() == want {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

fn fast(pipe: &str) -> Opts {
    Opts {
        pipe: Some(pipe.to_owned()),
        retry_ms: 100,
        ..Opts::default()
    }
}

// ── 測試

#[test]
fn hello_fields_strings_and_order() {
    let name = test_pipe();
    let mut s = FakeServer::new(&name, 65536);
    let c = Client::open(&fast(&name));
    assert!(s.accept(3000));
    let lines = s.until(3000, |l| !l.is_empty());
    let hello = json(&lines[0]);
    assert_eq!(hello["type"], "hello");
    assert_eq!(hello["v"], 1);
    assert_eq!(hello["player"], "fb2k");
    assert_eq!(hello["player_version"], "2.26.1");
    assert_eq!(hello["adapter_version"], "0.1.0");
    assert_eq!(hello["pid"], std::process::id());
    // 先佔名稱的伺服器不能冒用播放器的權限（§3.1；Windows 的 SQOS）
    s.chan.check_client_identity();
    // welcome 讀得到
    s.write(b"{\"v\":1,\"type\":\"welcome\",\"accepted\":true,\"versions\":[1,1]}\n");
    assert!(wait_status(&c, KB_ACCEPTED, 2000));

    let long_album = "あ".repeat(400); // 1200 位元組 → 截在 1023（字的邊界）
    let mut tags: Vec<(Vec<u8>, Vec<u8>)> = vec![
        (b"genre".to_vec(), b"pop".to_vec()),
        (b"genre".to_vec(), b"dup".to_vec()),
        (b"".to_vec(), b"empty key".to_vec()),
        (b"bad\x07".to_vec(), b"x".to_vec()),
        ("k".repeat(65).into_bytes(), b"long key".to_vec()),
    ];
    for i in 0..40 {
        tags.push((format!("t{i}").into_bytes(), b"v".to_vec()));
    }
    c.now_playing(&Track {
        path: Some(br#"C:\Music\a "q".flac"#.to_vec()),
        subsong: 3,
        title: Some(b"A\xff\xfeB".to_vec()),
        artist: Some(b"x\x01y\n\"\\".to_vec()),
        album: Some(long_album.into_bytes()),
        duration_ms: 1234,
        tags,
    });
    c.state("play");
    c.state("dance"); // 不送
    c.seek(5000);
    c.position(6000);
    c.log("warn", "fb2k.test", "message \"x\"");
    c.log("warn", "Bad Code", "不送");
    c.log("fatal", "fb2k.test", "不送");
    // 位置先送到（換曲之類的事件進佇列時，還沒送出的舊位置會被丟掉——這是設計；不等的話這裡會看背景執行緒快慢）
    s.until(3000, |l| has(l, "position"));
    // 相對路徑、有控制字元的路徑：不送 path
    c.now_playing(&Track::simple(r"relative\a.flac"));
    c.now_playing(&Track::simple("C:\\a\u{85}b.flac"));
    c.now_playing(&Track::simple("http://example.invalid/stream"));
    let lines = s.until(3000, |l| {
        l.iter().filter(|x| kind(x) == "now_playing").count() == 4
    });
    all_valid(&lines);
    // 位置不在佇列裡（只留最新的一則、送的時機看背景執行緒），和記錄的先後不固定：事件的順序另外比，位置另外找
    let pos: Vec<&String> = lines.iter().filter(|l| kind(l) == "position").collect();
    assert_eq!(pos.len(), 1, "{pos:?}");
    // 記錄不讓還沒送的位置作廢
    assert_eq!(json(pos[0])["pos_ms"], 6000);
    let lines: Vec<String> = lines
        .into_iter()
        .filter(|l| kind(l) != "position")
        .collect();
    let kinds: Vec<String> = lines.iter().map(|l| kind(l)).collect();
    assert_eq!(
        kinds[1..],
        [
            "now_playing",
            "state",
            "seek",
            "log",
            "now_playing",
            "now_playing",
            "now_playing"
        ],
        "{kinds:?}"
    );
    let np = json(&lines[1]);
    assert_eq!(np["path"], r#"C:\Music\a "q".flac"#);
    assert_eq!(np["subsong"], 3);
    assert_eq!(np["title"], "A\u{FFFD}\u{FFFD}B");
    assert_eq!(np["artist"], "x\u{1}y\n\"\\");
    assert_eq!(np["album"].as_str().unwrap().len(), 1023);
    assert_eq!(np["duration_ms"], 1234);
    let tags = np["tags"].as_object().unwrap();
    assert_eq!(tags.len(), 32);
    assert_eq!(tags["genre"], "pop");
    assert!(tags.contains_key("t30") && !tags.contains_key("t31"));
    assert!(np.get("replay").is_none());
    let st = json(&lines[2]);
    assert_eq!(st["state"], "play");
    assert!(st["mono_clock_ms"].as_f64().unwrap() > 0.0);
    assert_eq!(json(&lines[3])["pos_ms"], 5000);
    let log = json(&lines[4]);
    assert_eq!(
        (log["level"].as_str(), log["code"].as_str()),
        (Some("warn"), Some("fb2k.test"))
    );
    assert_eq!(log["message"], "message \"x\"");
    assert!(json(&lines[5]).get("path").is_none());
    assert!(json(&lines[6]).get("path").is_none());
    assert_eq!(json(&lines[7])["path"], "http://example.invalid/stream");
    // 和核心同一個時鐘
    let now = unsafe { (api().mono_ms)() };
    assert!((now - st["mono_clock_ms"].as_f64().unwrap()).abs() < 60_000.0);
    let (clean, took) = c.close();
    assert!(clean);
    assert!(took < Duration::from_millis(350), "{took:?}");
    // 關閉時送 bye
    let lines = s.until(2000, |l| has(l, "bye"));
    all_valid(&lines);
}

#[test]
fn oversized_now_playing_drops_fields_in_order() {
    let name = test_pipe();
    let mut s = FakeServer::new(&name, 65536);
    let c = Client::open(&fast(&name));
    assert!(s.accept(3000));
    // ①路徑跳脫後 4 萬位元組＋標籤跳脫後 3.2 萬位元組：拿掉標籤就放得下
    let path = format!("C:\\{}", "\\".repeat(20_000));
    let tags: Vec<(Vec<u8>, Vec<u8>)> = (0..16)
        .map(|i| (format!("k{i}").into_bytes(), vec![b'"'; 1000]))
        .collect();
    c.now_playing(&Track {
        path: Some(path.clone().into_bytes()),
        subsong: -1,
        title: Some(b"title".to_vec()),
        artist: Some(b"artist".to_vec()),
        album: Some(b"album".to_vec()),
        duration_ms: 1,
        tags,
    });
    // ②路徑本身跳脫後就超過 64 KiB：連路徑都不送
    let huge = format!("C:\\{}", "\\".repeat(32_765));
    assert_eq!(huge.len(), 32_768);
    let mut t = Track::simple(&huge);
    t.album = Some(b"album".to_vec());
    c.now_playing(&t);
    let lines = s.until(3000, |l| {
        l.iter().filter(|x| kind(x) == "now_playing").count() == 2
    });
    all_valid(&lines);
    let a = json(find(&lines, "now_playing"));
    assert_eq!(a["path"].as_str().unwrap(), path);
    assert!(a.get("tags").is_none());
    assert_eq!(a["album"], "album");
    let b = json(
        lines
            .iter()
            .filter(|x| kind(x) == "now_playing")
            .nth(1)
            .unwrap(),
    );
    assert!(b.get("path").is_none() && b.get("title").is_none() && b.get("album").is_none());
    assert_eq!(b["duration_ms"], 180_000);
    drop(c);
}

#[test]
fn reconnect_replays_track_state_and_position() {
    let name = test_pipe();
    let mut s = FakeServer::new(&name, 65536);
    let c = Client::open(&fast(&name));
    assert!(s.accept(3000));
    c.now_playing(&Track::simple(r"C:\Music\a.flac"));
    c.state("play");
    c.position(1000);
    s.until(3000, |l| has(l, "position"));
    // 伺服器斷線：用戶端一般斷線每秒重試（這裡 100 ms），依序重送
    s.disconnect();
    assert!(s.accept(3000));
    let lines = s.until(3000, |l| has(l, "position"));
    all_valid(&lines);
    let kinds: Vec<String> = lines.iter().map(|l| kind(l)).collect();
    assert_eq!(kinds, ["hello", "now_playing", "state", "position"]);
    assert!(matches!(
        parse(lines[1].as_bytes()),
        Ok(Msg::NowPlaying { replay: true, .. })
    ));
    assert!(matches!(
        parse(lines[2].as_bytes()),
        Ok(Msg::State { replay: true, .. })
    ));
    assert_eq!(json(&lines[3])["pos_ms"], 1000);
    assert_eq!(c.stats().connects, 2);
    // 跳轉之後，舊的位置不再重送
    c.seek(50_000);
    s.until(3000, |l| has(l, "seek"));
    s.disconnect();
    assert!(s.accept(3000));
    let lines = s.until(3000, |l| has(l, "state"));
    std::thread::sleep(Duration::from_millis(200));
    s.read_some(100);
    assert!(!has(&s.lines, "position"), "{lines:?}");
    drop(c);
}

#[test]
fn ping_when_idle_and_positions_are_coalesced() {
    let name = test_pipe();
    let mut s = FakeServer::new(&name, 65536);
    let c = Client::open(&Opts {
        ping_ms: 300,
        ..fast(&name)
    });
    assert!(s.accept(3000));
    s.until(3000, |l| has(l, "hello"));
    let t = Instant::now();
    s.until(3000, |l| has(l, "ping"));
    assert!(t.elapsed() < Duration::from_millis(1000));
    // 位置連發：只留最新的一則（不會照呼叫的次數送）
    for i in 0..500 {
        c.position(i);
    }
    let lines = s.until(3000, |l| {
        l.iter()
            .any(|x| kind(x) == "position" && json(x)["pos_ms"] == 499)
    });
    all_valid(&lines);
    // 送得比呼叫慢時只留最新的：則數少於呼叫次數、照順序、最後一則是最新的
    let pos: Vec<i64> = lines
        .iter()
        .filter(|x| kind(x) == "position")
        .map(|x| json(x)["pos_ms"].as_i64().unwrap())
        .collect();
    assert!(pos.len() < 500, "送了 {} 則位置", pos.len());
    assert!(pos.windows(2).all(|w| w[0] < w[1]), "{pos:?}");
    assert_eq!(pos.last(), Some(&499));
    drop(c);
}

#[test]
fn rejected_backs_off_and_tells_the_console_once() {
    let name = test_pipe();
    let mut s = FakeServer::new(&name, 65536);
    let c = Client::open(&fast(&name));
    assert!(s.accept(3000));
    s.until(3000, |l| has(l, "hello"));
    s.write(b"{\"v\":1,\"type\":\"welcome\",\"accepted\":false,\"reason\":\"version\",\"versions\":[1,1]}\n");
    assert!(wait_status(&c, KB_REJECTED_VERSION, 2000));
    assert!(s.wait_broken(2000), "被拒之後用戶端要自己關掉");
    s.disconnect();
    // 等 60 秒才再試：1.5 秒內不會再連
    assert!(!s.accept(1500));
    let console = c.console();
    assert_eq!(console.len(), 1, "{console:?}");
    assert!(console[0].contains("protocol version"));
    drop(c);

    // 退避時間到了才再試（測試把它縮短成 300 ms）
    let c = Client::open(&Opts {
        reject_retry_ms: 300,
        ..fast(&name)
    });
    assert!(s.accept(3000));
    s.until(3000, |l| has(l, "hello"));
    s.write(b"{\"v\":1,\"type\":\"welcome\",\"accepted\":false,\"reason\":\"busy\"}\n");
    assert!(s.wait_broken(2000));
    s.disconnect();
    assert!(s.accept(3000));
    s.until(3000, |l| has(l, "hello"));
    assert_eq!(c.stats().connects, 2);
    drop(c);
}

#[test]
fn a_server_that_stops_reading_never_blocks_the_player() {
    let name = test_pipe();
    let mut s = FakeServer::new(&name, 4096);
    let c = Client::open(&fast(&name));
    assert!(s.accept(3000));
    s.until(3000, |l| has(l, "hello"));
    // 伺服器不再讀：每一則 16 KiB 以上，管道很快就滿
    let mut t = Track::simple(r"C:\Music\a.flac");
    t.tags = (0..16)
        .map(|i| (format!("k{i}").into_bytes(), vec![b'x'; 1000]))
        .collect();
    let start = Instant::now();
    let mut slowest = Duration::ZERO;
    for i in 0..200 {
        let one = Instant::now();
        c.now_playing(&t);
        c.position(i);
        slowest = slowest.max(one.elapsed());
    }
    assert!(
        slowest < Duration::from_millis(20),
        "播放器的呼叫被卡住：{slowest:?}"
    );
    assert!(
        start.elapsed() < Duration::from_millis(500),
        "{:?}",
        start.elapsed()
    );
    // 寫入期限（1 秒）到了：取消、當作斷線
    let end = Instant::now() + Duration::from_secs(5);
    while c.stats().write_timeouts == 0 {
        assert!(Instant::now() < end, "{:?}", c.stats());
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(wait_status(&c, KB_DISCONNECTED, 3000));
    assert!(c.stats().dropped > 0, "佇列有上限：{:?}", c.stats());
    let (clean, took) = c.close();
    assert!(
        clean && took < Duration::from_millis(350),
        "{clean} {took:?}"
    );
    s.disconnect();

    // 寫到一半就關閉：取消寫入，300 ms 內回來
    let c = Client::open(&fast(&name));
    assert!(s.accept(3000));
    s.until(3000, |l| has(l, "hello"));
    for _ in 0..8 {
        c.now_playing(&t);
    }
    std::thread::sleep(Duration::from_millis(300));
    let (clean, took) = c.close();
    assert!(
        clean && took < Duration::from_millis(350),
        "{clean} {took:?}"
    );
}

#[test]
fn close_without_a_server_is_quick() {
    let c = Client::open(&fast(&test_pipe()));
    c.state("play");
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(c.status(), KB_DISCONNECTED);
    let (clean, took) = c.close();
    assert!(
        clean && took < Duration::from_millis(350),
        "{clean} {took:?}"
    );
}

#[test]
fn default_name_reaches_the_real_server() {
    use karastella_shell::bridge::{Error, Incoming, Server};
    let server = match Server::start() {
        Ok(s) => s,
        Err(Error::Taken) => {
            eprintln!("略過：正式的管道名稱有人在用（桌面歌詞在執行？）");
            return;
        }
        Err(e) => panic!("{e:?}"),
    };
    let c = Client::open(&Opts {
        retry_ms: 100,
        ..Opts::default()
    });
    let end = Instant::now() + Duration::from_secs(5);
    let mut hello = None;
    while hello.is_none() {
        assert!(Instant::now() < end, "正式的伺服器沒收到 hello");
        for e in server.recv(Duration::from_millis(100)) {
            if let Incoming::Line { data, .. } = e {
                hello = Some(String::from_utf8(data).unwrap());
            }
        }
    }
    assert!(
        matches!(parse(hello.unwrap().as_bytes()), Ok(Msg::Hello { player, .. }) if player == "fb2k")
    );
    let (clean, _) = c.close();
    assert!(clean);
    drop(server);
}

#[test]
fn the_real_server_keeps_reading_a_long_stream() {
    // 真的伺服器（karastella-shell 的 Server，不是假伺服器）收一長串：400 則位置（約 44 KB，比管道緩衝區的幾 KB 多得多），
    // 最後一則要收到（查桌面歌詞卡頓時補的）。
    use karastella_shell::bridge::{Incoming, Server};
    let name = test_pipe();
    let server = Server::start_named(&name).expect("開得了伺服器");
    let c = Client::open(&fast(&name));
    let mut got: Vec<i64> = Vec::new();
    let mut hello = false;
    let end = Instant::now() + Duration::from_secs(5);
    while !hello {
        assert!(Instant::now() < end, "伺服器沒收到 hello");
        for e in server.recv(Duration::from_millis(50)) {
            if let Incoming::Line { data, .. } = e {
                hello |= kind(&String::from_utf8_lossy(&data)) == "hello";
            }
        }
    }
    let n = 400i64;
    for i in 0..n {
        c.position(i);
        std::thread::sleep(Duration::from_millis(5));
        for e in server.recv(Duration::from_millis(0)) {
            if let Incoming::Line { data, .. } = e {
                let s = String::from_utf8_lossy(&data).into_owned();
                if kind(&s) == "position" {
                    got.push(json(&s)["pos_ms"].as_i64().unwrap());
                }
            }
        }
    }
    let end = Instant::now() + Duration::from_secs(5);
    while got.last() != Some(&(n - 1)) && Instant::now() < end {
        for e in server.recv(Duration::from_millis(50)) {
            if let Incoming::Line { data, .. } = e {
                let s = String::from_utf8_lossy(&data).into_owned();
                if kind(&s) == "position" {
                    got.push(json(&s)["pos_ms"].as_i64().unwrap());
                }
            }
        }
    }
    assert_eq!(
        got.last(),
        Some(&(n - 1)),
        "收到 {} 則，最後一則 {:?}",
        got.len(),
        got.last()
    );
    let (clean, _) = c.close();
    assert!(clean);
    drop(server);
}
