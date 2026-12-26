//! Android 的浮動歌詞。跑在 `:overlay` 行程（`OverlayService`，前景服務），
//! 那個行程不跑 `android_main`、沒有 Slint 的 Android 後端，所以這裡用自己的平台：軟體繪製器把桌面歌詞（`LyricsView`，
//! 桌面歌詞模式＝透明底）畫進自己的緩衝區（只重畫變動處），再整張複製進 Java 交來的 Surface（TextureView 的；
//! `ANativeWindow_lock`／`unlockAndPost`）。整張複製比只送變動的矩形省：只送矩形時 Surface 要從圖形記憶體把上一格讀回來。
//!
//! - Java（`android/java/…/OverlayService.java`）管視窗、穿透與互動模式、拖移、通知列；這裡只有一條繪製執行緒。
//! - 每秒格數照設定（`[overlay] android_fps`，預設 60，PV-305）；沒有變動的格不送。
//! - 資料來源 [`HubFeed`]：這個行程開 player-bridge 的伺服器＋核心的 Hub（`hubsvc`；名稱 `karastella-bridge-<uid>`），
//!   主 App 自己播的歌經 `bridge_client` 連過來（別的 App 的歌也餵同一個 Hub）。換曲時在背景找歌詞、建顯示時間軸
//!   （`songlyrics`，和 PC 的桌面歌詞同一套），位置、狀態、跳轉交給 Follower，偏移照設定。和 PC 版（`players.rs`）比，
//!   樣式包（`[overlay] skin`）和 PC 一樣蓋在設定下面；設定檔改了即時套用（外觀、顯示、歌詞探索）。
//!   記錄檔和 PC 一樣寫在工作目錄的 `logs/lyrics.log`（Android 的工作目錄＝App 的資料夾；`[logging] lyrics` 關掉就不寫）。
//!   改選歌詞：通知列的按鈕交這首給 App 的設定頁（tablet_settings），選了記進 records/audio.json、每秒重找時換上。
//!   跟哪一個來源照 `[overlay] source`。找不到歌詞時和 PC 一樣：
//!   預設淡色顯示曲名；設定成空白時先閃「找不到歌詞」、到時換成空白。每秒重找歌詞和 PC 一樣
//!   （歌詞檔改了、歌詞資料夾同步進新的檔時換上；指紋變了才重建，PV-131）。
//!   伺服器開不起來時用 [`Waiting`]（「等待播放」）。

#![allow(unsafe_code)]

use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use slint::ComponentHandle;
use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Platform, WindowAdapter, WindowEvent};

use crate::LyricsView;

/// 浮動視窗要多高（實體像素；照內容，0＝還不知道）。繪製執行緒寫、Java 每半秒問一次（[`nativeWantedHeight`]）。
static WANT_H: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// 穿透（`[overlay] android_passthrough`，預設開；PV-304）。關＝完全不透明、歌詞那一條不讓點穿過去。
static PASS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// 不透明度（`[overlay] android_opacity`，百分比 30～100，預設 100＝盡量不透明；穿透時 Java 再壓到系統上限 80%；
/// 可調，PV-477）。
static OPACITY: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(100);
/// 記著的位置與寬度變了幾次：變了 Java 就照新的重擺視窗。
static BOX_GEN: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
/// 互動模式閒置幾秒回到穿透（`[overlay] interactive_timeout_s`，0～600；0＝不自動結束）。
static IDLE_S: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
/// 拖過的位置（螢幕高度的千分比；`[overlay] android_y`；-1＝沒有記）。
static SAVED_Y: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
/// 拖把手改過的左邊與寬度（螢幕寬度的千分比；`[overlay] android_x`、`android_w`；-1＝沒有記＝整個螢幕寬；design/player §5.4 D）。
static SAVED_X: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
static SAVED_W: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
/// 整體字級（%；`[overlay] font_scale`）：兩指捏合從這裡起算（§5.4、§5.7 D-1）。
static FONT_SCALE: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(100);
// 互動模式的說明（PC 是滑鼠的說法；Android 照觸控；常數在 lib.rs，出圖也用）
use crate::TOUCH_HINT;
/// 螢幕常亮的設定（`keep_awake`；設定檔改了即時換）。
static KEEP_CFG: Mutex<crate::keep_awake::Cfg> = Mutex::new(crate::keep_awake::DEFAULT);

fn keep_cfg() -> crate::keep_awake::Cfg {
    KEEP_CFG.lock().map_or(crate::keep_awake::DEFAULT, |g| *g)
}

/// 目前這首（JSON；沒有時空字串）與換曲的序號：通知列「改選歌詞」帶給 App（Java 每半秒看序號）。
static NOW_SONG: Mutex<String> = Mutex::new(String::new());
static SONG_SERIAL: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// 記下目前這首（換曲、沒有播放器時）。
fn publish_song(song: Option<&karastella_core::discovery::Song>) {
    let j = song.map_or_else(String::new, |s| {
        serde_json::json!({
            "path": s.path,
            "subsong": s.subsong,
            "artist": s.artist,
            "title": s.title,
        })
        .to_string()
    });
    if let Ok(mut g) = NOW_SONG.lock()
        && *g != j
    {
        *g = j;
        SONG_SERIAL.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// 別的音樂 App 的歌：MediaListener 交來的最新樣子＋交來時的單調時鐘（毫秒）。
#[derive(Clone, Debug)]
struct Media {
    title: Option<String>,
    artist: Option<String>,
    duration_ms: Option<u64>,
    playing: bool,
    pos_ms: f64,
    speed: f64,
    at: f64,
}

static MEDIA: Mutex<Option<Media>> = Mutex::new(None);

/// 別的 App 的歌在這一刻的樣子（照「位置＋經過時間×速度」推到現在）。
fn media_snapshot(now: f64) -> Option<crate::bridge_client::Snapshot> {
    let m = MEDIA.lock().ok()?.clone()?;
    m.title.as_ref()?;
    let pos = if m.playing {
        m.pos_ms + (now - m.at) * m.speed
    } else {
        m.pos_ms
    };
    Some(crate::bridge_client::Snapshot {
        path: None,
        title: m.title,
        artist: m.artist,
        duration_ms: m.duration_ms,
        playing: m.playing,
        pos_ms: pos.max(0.0) as u64,
        rate: Some(m.speed),
    })
}

/// 預設每秒幾格（PV-305：Android 平板實測 60 fps 約單核 61%、120 fps 85%、30 fps 33%）。
pub(crate) const DEFAULT_FPS: u32 = 60;

mod ffi {
    use std::ffi::c_void;

    #[repr(C)]
    pub struct Buffer {
        pub width: i32,
        pub height: i32,
        pub stride: i32,
        pub format: i32,
        pub bits: *mut c_void,
        pub reserved: [u32; 6],
    }

    /// WINDOW_FORMAT_RGBA_8888：位元組順序 R、G、B、A，和 Slint 的 PremultipliedRgbaColor 一樣（透明視窗要預乘）。
    pub const RGBA_8888: i32 = 1;

    #[link(name = "android")]
    unsafe extern "C" {
        pub fn ANativeWindow_fromSurface(env: *mut c_void, surface: *mut c_void) -> *mut c_void;
        pub fn ANativeWindow_release(w: *mut c_void);
        pub fn ANativeWindow_setBuffersGeometry(
            w: *mut c_void,
            width: i32,
            height: i32,
            format: i32,
        ) -> i32;
        pub fn ANativeWindow_lock(w: *mut c_void, out: *mut Buffer, dirty: *mut c_void) -> i32;
        pub fn ANativeWindow_unlockAndPost(w: *mut c_void) -> i32;
    }
}

/// ANativeWindow 的指標（只在繪製執行緒用；Send 讓它能經過通道）。
struct Win(*mut c_void);
// SAFETY: ANativeWindow 有參考計數、可以跨執行緒使用；這裡只在繪製執行緒鎖、畫、送出
unsafe impl Send for Win {}

impl Drop for Win {
    fn drop(&mut self) {
        // SAFETY: fromSurface 取得的參考，放掉一次
        unsafe { ffi::ANativeWindow_release(self.0) };
    }
}

enum Msg {
    /// App 資料夾（設定檔、歌詞探索的工作目錄）與系統語言
    Init(PathBuf, String),
    Attach(Win, u32, u32, f32),
    Detach,
    Interactive(bool),
    /// 兩指捏合中的字級（%）：先照這個畫，放開時才存（存了之後設定檔改了、照常重讀）
    Scale(i32),
    /// 時間微調那一組上的觸控（Java 判斷點在那一組上才交過來）：0＝按下、1＝移動、2＝放開、3＝取消；視窗的實體像素
    Pointer(i32, f32, f32),
    /// 時間微調的動作（通知列的 −／＋ 等；和那一組的按鈕同一組名字，`nudge.rs`）
    Nudge(String),
}

/// 互動模式右上角時間微調那一組的範圍（視窗的實體像素：x, y, 寬, 高；看不到時寬 0）。Java 的觸控在 UI 執行緒，
/// 繪製執行緒每一格更新它，手指按下時拿它判斷要不要交給 Slint。
static NUDGE_BOX: Mutex<(f32, f32, f32, f32)> = Mutex::new((0.0, 0.0, 0.0, 0.0));
/// 目前的本首微調（毫秒；通知變了才重發）與它的字（「微調 +120 ms」，照介面語言；通知的內文用）。
static NUDGE_MS: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
static NUDGE_TEXT: Mutex<String> = Mutex::new(String::new());

thread_local! {
    /// 這一輪要處理的時間微調動作（那一組的按鈕、通知列；繪製執行緒上）
    static NUDGE_Q: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

static TX: OnceLock<Mutex<Sender<Msg>>> = OnceLock::new();
/// App 資料夾（nativeInit 交來的；nativeDisable 寫設定檔用）。
static DIR: OnceLock<PathBuf> = OnceLock::new();

fn send(m: Msg) {
    let tx = TX.get_or_init(|| {
        let (tx, rx) = channel();
        let spawned = std::thread::Builder::new()
            .name("kotonoha-overlay".into())
            .spawn(move || {
                if let Err(e) = run(&rx) {
                    crate::say!("浮動歌詞：繪製執行緒結束（{e}）");
                }
            });
        if let Err(e) = spawned {
            crate::say!("浮動歌詞：繪製執行緒開不起來（{e}）");
        }
        Mutex::new(tx)
    });
    if let Ok(tx) = tx.lock() {
        let _ = tx.send(m);
    }
}

/// Java（通知列）用的字：繪製執行緒建好畫面、選好語言之後照介面語言翻好放這裡（Java 的執行緒沒有字串表）。
static TEXTS: OnceLock<Mutex<HashMap<&'static str, String>>> = OnceLock::new();
/// 通知列與 Java 端用到的句子（情境 TapTablet；翻譯在 tr_android.rs）。
const JAVA_TEXTS: &[&str] = &[
    "浮動歌詞",
    "互動模式",
    "關閉",
    "浮動歌詞顯示中",
    "改選歌詞",
    "螢幕常亮：開",
    "螢幕常亮：關",
    "{app} 常亮",
    "浮動歌詞未開啟",
    "開",
    "關",
];

/// 浮動歌詞的資料來源：每一輪交出要顯示的東西。
pub(crate) trait Feed {
    /// 這一輪：更新畫面（列、時間、訊息）。`now_ms`＝單調時鐘的毫秒。
    fn tick(&mut self, ui: &LyricsView, now_ms: f64);
    /// 設定改了（已經蓋上樣式包的那一層）：重套外觀、重建顯示。
    fn configure(&mut self, _layer: Option<&karastella_core::settings::Layer>) {}
}

/// 還沒接上 Hub 時：顯示「等待播放」。
struct Waiting {
    shown: bool,
}

impl Feed for Waiting {
    fn tick(&mut self, ui: &LyricsView, _now_ms: f64) {
        if !self.shown {
            ui.set_rows(Rc::new(slint::VecModel::from(Vec::new())).into());
            ui.set_message(crate::tc("TapTablet", "", "等待播放…").into());
            self.shown = true;
        }
    }
}

/// 跟著 Hub 走（主 App 的播放器、之後的別的 App）。
struct HubFeed {
    svc: crate::hubsvc::HubService,
    presenter: crate::SharedPresenter,
    dir: PathBuf,
    layer: Option<karastella_core::settings::Layer>,
    dopts: karastella_core::discovery::Options,
    lyr_tx: Sender<crate::songlyrics::LyricsDone>,
    lyr_rx: Receiver<crate::songlyrics::LyricsDone>,
    lyr_seq: u64,
    /// （歌, 長度, 播放器名稱）
    current: Option<(
        karastella_core::discovery::Song,
        Option<u64>,
        Option<String>,
    )>,
    players: Vec<karastella_core::bridge::hub::SourceInfo>,
    title: String,
    stopped: bool,
    /// 這一份歌詞的指紋（重找時比）；「讀這首」還沒回來、重找進行中的旗標；上一次重找的時刻
    sig: Option<u64>,
    /// 這一首因為讀得太久再試過幾次
    slow_tries: u32,
    load_busy: bool,
    check_busy: bool,
    last_check: f64,
    /// 「找不到歌詞」閃到什麼時候（`mono_ms`；設定成找不到時空白才有）
    flash_until: Option<f64>,
    /// 記錄檔（PC 的桌面歌詞同一個；找不到歌詞、讀不了、重新載入失敗）
    logger: crate::logs::Logger,
    /// 對時誤差（畫面顯示的歌詞時間－（播放器的位置推到這一刻－偏移）的絕對值，毫秒；每 10 秒記一次）
    timing: Rc<Cell<crate::Timing>>,
    errs: Vec<f64>,
    last_stat: f64,
    /// 本首微調（換曲歸零，記住這首的照記住的）與互動模式右上角那一組的狀態
    adjust: i64,
    nudge: crate::nudge::Nudge,
    remembered: bool,
    /// 上一首的（路徑, 子曲目）：播放器斷線時 `current` 會清掉，單曲重播（App 每播完一輪重連一次）要靠它認出還是同一首（PV-480）
    last_song: Option<(Option<String>, Option<u32>)>,
    /// 這首記住的設定那個檔（Studio 標的間奏在裡面）上次看到的樣子：變了就重讀這首
    records: Option<(std::time::SystemTime, u64)>,
}

/// `records/lyrics.json` 現在的（修改時間, 大小）；沒有時 None。
fn records_stamp(dir: &std::path::Path) -> Option<(std::time::SystemTime, u64)> {
    let m = std::fs::metadata(dir.join("records").join("lyrics.json")).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// 設定沒寫工作目錄時補上 App 的資料夾（Android 的工作目錄；記錄檔照它寫）。
fn with_workdir(
    dir: &std::path::Path,
    layer: Option<&karastella_core::settings::Layer>,
) -> karastella_core::settings::Layer {
    use karastella_core::settings::Value;
    let mut l = layer.cloned().unwrap_or_default();
    let has = matches!(l.get(&["general", "workdir"]), Some(Value::Str(w)) if !w.is_empty());
    if !has {
        l.values.insert(
            vec!["general".to_string(), "workdir".to_string()],
            Value::Str(dir.to_string_lossy().into_owned()),
        );
    }
    l
}

/// 歌詞探索的選項：照設定；Android 的工作目錄＝App 的資料夾，沒設歌詞資料夾時用 App 資料夾的 `lyrics/`。
pub(crate) fn discovery_for(
    dir: &std::path::Path,
    layer: Option<&karastella_core::settings::Layer>,
) -> karastella_core::discovery::Options {
    use crate::shared_lyrics::{NEW, OLD, SHARED};
    let mut dopts = crate::song::discovery_from(layer);
    // 「所有檔案存取權」開著：共用空間的 karastella_lyrics（與改名以前的那一個）直接當第一個歌詞目錄（PV-313）。
    // 權限被收回時讀不到，等於沒有，只用同步來的 lyrics/（PV-314）；正在改名時先不找（shared_lyrics）
    let all_files = layer
        .and_then(|l| crate::tablet_settings::lookup(l, crate::tablet_settings::ALL_FILES))
        .is_some_and(|v| matches!(v, karastella_core::settings::Value::Bool(true)));
    let shared = |f: &karastella_core::discovery::Folder| {
        f.path.as_os_str() == NEW || f.path.as_os_str() == OLD
    };
    let own = dopts.folders.iter().all(shared);
    if all_files {
        let found = SHARED.folders(OLD, NEW);
        if found.is_empty() {
            dopts.folders.retain(|f| !shared(f));
        }
        dopts.folders.splice(0..0, found);
    }
    if own {
        // 別的 App 的歌只有曲名、演唱者：照歌詞資料夾找（演唱者－曲名、模糊比對）。沒設定時用 App 資料夾的 lyrics/
        // （設定的歌詞資料夾會同步複製到這裡；暫定，PV-306）
        let lyr = dir.join("lyrics");
        if !lyr.exists()
            && let Ok(sb) = karastella_core::sandbox::Sandbox::open(
                dir,
                &karastella_core::sandbox::Policy::default(),
            )
        {
            let _ = sb.create_dir_all(&lyr);
        }
        dopts.folders.push(karastella_core::discovery::Folder {
            path: lyr,
            recursive: true,
        });
    }
    if dopts.workdir.is_none() {
        // 沒設定工作目錄：和存檔、匯出同一個預設（App 資料夾的 saved/；PV-316），編好的那一份才會被用到。
        // 直接放在 App 資料夾最上層的歌詞當成歌詞資料夾找
        dopts.workdir = Some(dir.join(karastella_core::sandbox::APP_SAVED));
        dopts.folders.insert(
            0,
            karastella_core::discovery::Folder {
                path: dir.to_path_buf(),
                recursive: false,
            },
        );
    }
    dopts
}

impl HubFeed {
    /// 設定資料夾（Android 是 App 的資料夾；這首記住的設定在它底下）。
    fn config_dir(&self) -> Option<karastella_core::sandbox::ConfigDir> {
        karastella_core::sandbox::ConfigDir::open(&self.dir, false).ok()
    }

    /// 時間微調的動作（那一組的按鈕、通知列）：和 PC 的 `players.rs` 同一套。
    fn nudge_action(&mut self, a: &str, n: f64) {
        use crate::nudge::{FINE_MS, STEP_MS};
        use karastella_view::shown::total_offset;
        let player = self.current.as_ref().and_then(|c| c.2.clone());
        let before = self.adjust;
        match a {
            "minus" => self.adjust -= STEP_MS,
            "plus" => self.adjust += STEP_MS,
            "minus10" => self.adjust -= FINE_MS,
            "plus10" => self.adjust += FINE_MS,
            "reset" => self.adjust = 0,
            "value" => self.nudge.more = !self.nudge.more,
            "align" | "alignNow" => {
                if a == "alignNow" || self.nudge.aligning {
                    self.nudge.aligning = false;
                    let base = total_offset(self.layer.as_ref(), player.as_deref(), 0);
                    let r = self.presenter.borrow().align_now().map(|t| t - base);
                    if let Ok(v) = r {
                        self.adjust = v;
                    }
                    self.nudge.toast(crate::nudge::align_text(r), n);
                    crate::say!("浮動歌詞：對齊 {r:?}");
                } else {
                    self.nudge.arm();
                }
            }
            "remember" => {
                if let (Some(cd), Some(cur)) = (self.config_dir(), self.current.as_ref()) {
                    let on = !self.remembered;
                    if crate::songlyrics::write_song_nudge(&cd, &cur.0, on.then_some(self.adjust)) {
                        self.remembered = on;
                        self.nudge
                            .toast(crate::nudge::remember_text(on, self.adjust), n);
                    }
                }
            }
            "global" if self.adjust != 0 => {
                // 加到全域偏移：全域＋微調、微調歸零；這首不再另外記
                let glob = total_offset(self.layer.as_ref(), None, 0) + self.adjust;
                save_overlay(&[("offset_ms", glob)]);
                if let Some(l) = self.layer.as_mut() {
                    l.values.insert(
                        vec!["overlay".to_string(), "offset_ms".to_string()],
                        karastella_core::settings::Value::Int(glob),
                    );
                }
                if self.remembered
                    && let (Some(cd), Some(cur)) = (self.config_dir(), self.current.as_ref())
                {
                    crate::songlyrics::write_song_nudge(&cd, &cur.0, None);
                }
                self.remembered = false;
                self.adjust = 0;
                self.nudge.toast(crate::nudge::global_text(glob), n);
            }
            _ => {}
        }
        if self.adjust != before {
            self.presenter.borrow_mut().set_offset(total_offset(
                self.layer.as_ref(),
                player.as_deref(),
                self.adjust,
            ) as f64);
            if self.remembered
                && let (Some(cd), Some(cur)) = (self.config_dir(), self.current.as_ref())
            {
                crate::songlyrics::write_song_nudge(&cd, &cur.0, Some(self.adjust));
            }
            if !matches!(a, "align" | "alignNow" | "global") {
                let base = total_offset(self.layer.as_ref(), player.as_deref(), 0);
                self.nudge
                    .toast(crate::nudge::changed_text(self.adjust, base), n);
            }
            NUDGE_MS.store(self.adjust, std::sync::atomic::Ordering::SeqCst);
            crate::say!("浮動歌詞：本首微調 {:+} ms", self.adjust);
        }
    }

    fn new(
        ui: &LyricsView,
        dir: &std::path::Path,
        layer: Option<&karastella_core::settings::Layer>,
    ) -> Result<HubFeed, String> {
        use karastella_view::follow::Follower;
        use karastella_view::present::Presenter;
        let svc = crate::hubsvc::HubService::start(None).map_err(|e| format!("{e:?}"))?;
        // 跟哪一個來源：`[overlay] source`（和 PC 同一個鍵；auto＝最近開始播放或換曲的那一個、kotonoha＝這個 App、
        // android-media＝別的音樂 App）
        svc.pin(crate::songlyrics::pinned_source(layer));
        let dopts = discovery_for(dir, layer);
        let timing = Rc::new(Cell::new(crate::Timing::default()));
        let mut host = crate::SlintHost::new(ui, timing.clone());
        host.restyle(crate::look_for(layer));
        let now = karastella_shell::mono_ms;
        let presenter: crate::SharedPresenter = Rc::new(std::cell::RefCell::new(Presenter::new(
            host,
            Follower::new(),
            Box::new(now),
        )));
        {
            let v = karastella_view::idle::Rules::from_layer(layer).closed();
            presenter.borrow_mut().show_message(&v.text, v.idle);
        }
        let t = timing.clone();
        ui.on_lyric_time(move |_| t.get().at(now()) as f32);
        let pr = presenter.clone();
        ui.on_frame(move || {
            let n = now();
            let Ok(mut p) = pr.try_borrow_mut() else {
                return;
            };
            if p.host.switch_if_due(n) {
                p.page_switched();
            }
        });
        let (lyr_tx, lyr_rx) = channel();
        crate::say!(
            "浮動歌詞：等播放器連上（{}）",
            karastella_shell::bridge::pipe_name().unwrap_or_default()
        );
        Ok(HubFeed {
            svc,
            presenter,
            dir: dir.to_path_buf(),
            layer: layer.cloned(),
            dopts,
            lyr_tx,
            lyr_rx,
            lyr_seq: 0,
            current: None,
            players: Vec::new(),
            title: String::new(),
            stopped: false,
            sig: None,
            slow_tries: 0,
            load_busy: false,
            check_busy: false,
            last_check: 0.0,
            flash_until: None,
            logger: {
                let mut l = crate::logs::Logger::default();
                l.configure(Some(&with_workdir(dir, layer)));
                l
            },
            timing,
            errs: Vec::new(),
            last_stat: 0.0,
            adjust: 0,
            nudge: crate::nudge::Nudge::default(),
            remembered: false,
            last_song: None,
            records: records_stamp(dir),
        })
    }

    /// 在背景讀這首的歌詞（換曲、停止後再播放）。歌詞資料夾的索引也在那條執行緒重建（新放進去的檔馬上找得到；資料夾大時不卡畫面）。
    fn request(&mut self) {
        let Some(cur) = &self.current else { return };
        self.lyr_seq += 1;
        self.flash_until = None;
        self.load_busy = true;
        self.slow_tries = 0;
        self.sig = None;
        crate::songlyrics::spawn_lyrics(
            self.lyr_tx.clone(),
            self.lyr_seq,
            crate::songlyrics::LyricsJob::Load { flash: false },
            cur.0.clone(),
            cur.1,
            self.layer.clone(),
            self.dopts.clone(),
            crate::lyric_index::IndexFrom::Fresh,
            Some(self.dir.clone()),
        );
    }
}

impl Feed for HubFeed {
    fn configure(&mut self, layer: Option<&karastella_core::settings::Layer>) {
        self.layer = layer.cloned();
        self.logger.configure(Some(&with_workdir(&self.dir, layer)));
        self.svc.pin(crate::songlyrics::pinned_source(layer));
        let nd = discovery_for(&self.dir, layer);
        self.dopts = nd;
        {
            let mut p = self.presenter.borrow_mut();
            p.host.restyle(crate::look_for(layer));
            p.refresh();
        }
        // 顯示的選項（讀音、翻譯、行數…）也可能變了：這首重讀一次（和 PC 一樣；讀好之前照舊的畫）
        if self.current.is_some() && !self.stopped {
            self.request();
        }
        crate::say!("浮動歌詞：設定改了，已套用");
    }

    fn tick(&mut self, ui: &LyricsView, _now_ms: f64) {
        // 時間微調：這一輪的動作、那一組的畫面（結束互動模式時收起）
        {
            let n = karastella_shell::mono_ms();
            for a in NUDGE_Q.with(|q| std::mem::take(&mut *q.borrow_mut())) {
                self.nudge_action(&a, n);
            }
            if !ui.get_interactive() && (self.nudge.aligning || self.nudge.more) {
                self.nudge.reset();
            }
            self.nudge.show(ui, self.adjust, self.remembered, n);
            let text = ui.get_nudge_text();
            if let Ok(mut t) = NUDGE_TEXT.lock()
                && t.as_str() != text.as_str()
            {
                *t = text.to_string();
            }
        }
        use crate::songlyrics::{Got, LyricsJob, state_of};
        use karastella_core::bridge::PlayState;
        use karastella_core::bridge::hub::Event;
        use karastella_view::shown::total_offset;
        let n = karastella_shell::mono_ms();
        let rules = karastella_view::idle::Rules::from_layer(self.layer.as_ref());
        let tr = |s: &str| crate::tc("Lyrics", "", s);
        // 背景讀完的歌詞（序號不是最新的丟掉）
        while let Ok((seq, job, got)) = self.lyr_rx.try_recv() {
            if matches!(job, LyricsJob::Check { .. }) {
                self.check_busy = false;
            }
            if seq != self.lyr_seq {
                continue;
            }
            if matches!(job, LyricsJob::Load { .. }) {
                self.load_busy = false;
            }
            let Some(cur) = self.current.as_ref() else {
                continue;
            };
            if let (LyricsJob::Check { .. }, Got::Checked(Some((s, r, _)))) = (job, &got) {
                // 每秒重找：來源或內容變了 → 換上（讀不了時保留舊版）
                if !self.stopped {
                    // 讀得太久：下一秒再試（PV-573，和桌面相同）
                    let slow = crate::songlyrics::try_again(r, &mut self.slow_tries);
                    self.sig = (!slow).then_some(*s);
                    match r {
                        Err(_) if slow => {}
                        Ok(d) => {
                            self.flash_until = None;
                            let mut p = self.presenter.borrow_mut();
                            p.set_display(Some(crate::LyricsTimeline(d.display.clone())));
                            p.set_offset(total_offset(
                                self.layer.as_ref(),
                                cur.2.as_deref(),
                                self.adjust,
                            ) as f64);
                            p.refresh();
                            crate::say!("浮動歌詞：歌詞改了，已重新載入");
                        }
                        Err(why) => {
                            crate::say!("浮動歌詞：歌詞改了但讀不了（{why}），保留原本的");
                            self.logger.event(
                                karastella_core::diag::Severity::Warning,
                                "overlay.reload_failed",
                                "reload failed; keeping the old lyrics",
                                &[("cause", &why.code)],
                            );
                        }
                    }
                }
                continue;
            }
            if let (LyricsJob::Load { .. }, Got::Loaded(r)) = (job, got) {
                let mut p = self.presenter.borrow_mut();
                match r {
                    Ok((d, s, _)) => {
                        self.sig = Some(s);
                        self.flash_until = None;
                        p.set_display(Some(crate::LyricsTimeline(d.display)));
                        p.set_offset(total_offset(
                            self.layer.as_ref(),
                            cur.2.as_deref(),
                            self.adjust,
                        ) as f64);
                        p.refresh();
                        crate::say!("浮動歌詞：歌詞載入了");
                    }
                    Err(why) => {
                        crate::say!("浮動歌詞：{why}");
                        // 和 PC 一樣：找不到是一般資訊、讀不了是警告
                        if why.not_found() {
                            self.logger.event(
                                karastella_core::diag::Severity::Info,
                                "overlay.lyrics_not_found",
                                "no lyrics found",
                                &[],
                            );
                        } else {
                            self.logger.event(
                                karastella_core::diag::Severity::Warning,
                                &why.code,
                                "cannot read the lyrics",
                                &[("cause", &why.detail)],
                            );
                        }
                        let t =
                            karastella_view::idle::one_line(cur.0.title.as_deref().unwrap_or(""));
                        // 剛找不到：設定是空白時先閃一下（PC 版同一套規則）
                        let v = rules.no_lyrics(&t, true, &tr);
                        p.show_message(&v.text, v.idle);
                        self.flash_until = v.flash_ms.map(|ms| n + ms as f64);
                    }
                }
            }
        }
        let mut load = false;
        for e in self.svc.events() {
            let mut p = self.presenter.borrow_mut();
            match e {
                Event::Sources(list) => {
                    let empty = list.is_empty();
                    self.players = list;
                    if empty {
                        self.current = None;
                        publish_song(None);
                        self.flash_until = None;
                        p.follower = karastella_view::follow::Follower::new();
                        let v = rules.closed();
                        p.show_message(&v.text, v.idle);
                        crate::say!("浮動歌詞：沒有播放中的播放器");
                    }
                }
                // 換到的來源沒有曲目：正在播的那一個關掉了，另一個還連著、但沒在放歌
                Event::NoTrack if self.current.is_some() => {
                    self.current = None;
                    publish_song(None);
                    self.flash_until = None;
                    p.follower = karastella_view::follow::Follower::new();
                    let v = rules.closed();
                    p.show_message(&v.text, v.idle);
                    crate::say!("浮動歌詞：來源沒有曲目");
                }
                Event::NowPlaying {
                    conn,
                    path,
                    subsong,
                    title,
                    artist,
                    duration_ms,
                    same_track,
                    ..
                } => {
                    // 重連後的重送：手上還是同一首才略過（Qt 版 app.py 同一個條件）。播放器那一下斷線時已清掉目前的歌，
                    // 不重讀就一直停在「沒有播放中的播放器」——單曲重播時 App 每次播完重開一輪就是這樣（Android 平板上重現）
                    if same_track
                        && self
                            .current
                            .as_ref()
                            .is_some_and(|c| c.0.path == path && c.0.subsong == subsong)
                    {
                        continue;
                    }
                    let player = self
                        .players
                        .iter()
                        .find(|s| s.conn == conn)
                        .map(|s| s.player.clone());
                    self.title = karastella_view::idle::one_line(title.as_deref().unwrap_or(""));
                    let s = p.follower.track(n);
                    p.apply(Some(s));
                    let v = rules.waiting(&self.title);
                    p.show_message(&v.text, v.idle);
                    // 還是同一首（單曲重複、重播）：微調保留（PV-480）。不看 `current`——App 單曲重播時每一輪先斷線（清掉 `current`）
                    // 再重連，看它永遠不是同一首（Android 平板實測）
                    let key = (path.clone(), subsong);
                    let same_song = path.is_some() && self.last_song.as_ref() == Some(&key);
                    self.last_song = Some(key);
                    self.current = Some((
                        karastella_core::discovery::Song {
                            path,
                            subsong,
                            artist,
                            title,
                        },
                        duration_ms,
                        player,
                    ));
                    self.stopped = false;
                    load = true;
                    // 換曲：微調歸零；這首記過微調時用記住的
                    let remembered = self.config_dir().and_then(|cd| {
                        let song = &self.current.as_ref()?.0;
                        crate::songlyrics::song_record(&cd, song)?
                            .get("nudge_ms")
                            .and_then(serde_json::Value::as_i64)
                    });
                    if !same_song {
                        self.adjust = remembered.unwrap_or(0);
                        self.nudge.reset();
                    }
                    self.remembered = remembered.is_some();
                    NUDGE_MS.store(self.adjust, std::sync::atomic::Ordering::SeqCst);
                    publish_song(self.current.as_ref().map(|c| &c.0));
                    crate::say!("浮動歌詞：換曲");
                }
                Event::State { state, .. } => {
                    let s = p.follower.set_state(state_of(state), n);
                    p.apply(s);
                    // 別的音樂 App 只有整個關掉時才送「停止」（連線一直留著）：當成播放器關掉，不留著歌名
                    let gone = state == PlayState::Stop
                        && self.current.as_ref().is_some_and(|c| {
                            c.2.as_deref() == Some(crate::bridge_client::PLAYER_MEDIA)
                        });
                    if gone {
                        self.current = None;
                        publish_song(None);
                        self.flash_until = None;
                        p.follower = karastella_view::follow::Follower::new();
                        let v = rules.closed();
                        p.show_message(&v.text, v.idle);
                        crate::say!("浮動歌詞：別的音樂 App 關掉了");
                    } else if state == PlayState::Stop {
                        self.stopped = true;
                        self.flash_until = None;
                        let v = rules.stopped(&self.title);
                        p.show_message(&v.text, v.idle);
                    } else if self.stopped {
                        self.stopped = false;
                        load = true;
                    }
                }
                Event::Position {
                    pos_ms,
                    mono_clock_ms,
                    rate,
                    ..
                } => {
                    let s = p
                        .follower
                        .position_rate(pos_ms as f64, mono_clock_ms, n, rate);
                    p.apply(s);
                }
                Event::Seek { pos_ms, .. } => {
                    let s = p.follower.seek(pos_ms as f64, n);
                    p.apply(Some(s));
                }
                _ => {}
            }
        }
        if load {
            self.request();
        }
        // 「找不到歌詞」閃完換成空白
        if self.flash_until.is_some_and(|t| n >= t) {
            self.flash_until = None;
            self.presenter.borrow_mut().show_message("", false);
        }
        // 每秒重找一次這首的歌詞（PC 版同一套；同時只跑一件，「讀這首」還沒回來時不重找）
        if n - self.last_check >= 1000.0
            && !self.stopped
            && !self.check_busy
            && !self.load_busy
            && let Some(cur) = &self.current
        {
            self.last_check = n;
            // 在 Studio 標了間奏、改了這首的間奏門檻：歌詞檔沒變，只比檔案看不出來
            let records = records_stamp(&self.dir);
            if records == self.records {
                self.check_busy = true;
                crate::songlyrics::spawn_lyrics(
                    self.lyr_tx.clone(),
                    self.lyr_seq,
                    LyricsJob::Check { old: self.sig },
                    cur.0.clone(),
                    cur.1,
                    self.layer.clone(),
                    self.dopts.clone(),
                    crate::lyric_index::IndexFrom::Latest,
                    Some(self.dir.clone()),
                );
            } else {
                self.records = records;
                crate::say!("浮動歌詞：這首記住的設定改了，重讀");
                self.request();
            }
        }
        let mut p = self.presenter.borrow_mut();
        let s = p.follower.tick(n);
        p.apply(s);
        // 間奏、句與句之間沒有東西在動：不重畫、不送出（省電；每一輪的間隔最長約 33 ms，來得及醒）
        p.host.rest(n);
        // 螢幕常亮：暫停超過設定的時間就不再保持（keep_awake）
        if p.follower.state == karastella_view::follow::State::Play {
            crate::keep_awake::note_playing();
        }
        // 對時誤差（和 PC 版 players.rs 同一個算法）
        if p.follower.state == karastella_view::follow::State::Play
            && let Some(actual) = p.follower.actual(n)
        {
            self.errs
                .push((self.timing.get().at(n) - (actual - p.offset)).abs());
        }
        if n - self.last_stat >= 10_000.0 {
            self.last_stat = n;
            if !self.errs.is_empty() {
                self.errs.sort_by(f64::total_cmp);
                let q = |f: f64| self.errs[((self.errs.len() - 1) as f64 * f).round() as usize];
                crate::say!(
                    "浮動歌詞：對時誤差（畫面－播放器）中位數 {:.1} ms、第 95 百分位 {:.1} ms、最大 {:.1} ms（{} 格）",
                    q(0.5),
                    q(0.95),
                    q(1.0),
                    self.errs.len()
                );
                self.errs.clear();
            }
        }
    }
}

thread_local! {
    static START: Cell<Option<Instant>> = const { Cell::new(None) };
}

struct P {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for P {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }
    fn duration_since_start(&self) -> Duration {
        START.with(|c| c.get().map_or(Duration::ZERO, |t| t.elapsed()))
    }
}

/// 設定檔讀成設定層（沒有或讀不了就 None）。
fn load_layer(dir: &std::path::Path) -> Option<karastella_core::settings::Layer> {
    let cd = karastella_core::sandbox::ConfigDir::open(dir, false).ok()?;
    Some(karastella_core::settings::store::load(&cd).layer)
}

/// 設定層換掉整體字級（捏合中的預覽；`[overlay]` 是一整張表）。
fn with_font_scale(
    layer: Option<&karastella_core::settings::Layer>,
    percent: i32,
) -> karastella_core::settings::Layer {
    use karastella_core::settings::Value;
    let mut l = layer.cloned().unwrap_or_default();
    let key = vec!["overlay".to_string()];
    let v = Value::Int(i64::from(percent).clamp(
        karastella_view::look::SCALE_MIN,
        karastella_view::look::SCALE_MAX,
    ));
    match l.values.get_mut(&key) {
        Some(Value::Table(t)) => {
            t.insert("font_scale".to_string(), v);
        }
        _ => {
            l.values.insert(
                key,
                Value::Table([("font_scale".to_string(), v)].into_iter().collect()),
            );
        }
    }
    l
}

/// 存一個 `[overlay]` 的鍵到設定檔（拖完、捏合放開時）。
fn save_overlay(changes: &[(&str, i64)]) {
    if let Some(dir) = DIR.get()
        && let Ok(cd) = karastella_core::sandbox::ConfigDir::open(dir, false)
    {
        let ch: Vec<_> = changes
            .iter()
            .map(|(k, v)| {
                karastella_core::settings::edit::Change::set(
                    &["overlay", k],
                    karastella_core::settings::Value::Int(*v),
                )
            })
            .collect();
        if let Err(e) = karastella_core::settings::store::save(&cd, &ch) {
            crate::say!("浮動歌詞：設定存不了（{e:?}）");
        }
    }
}

/// 通知列與快速設定的字照現在的介面語言放好，給 Java 問（[`JAVA_TEXTS`]）。
fn publish_texts() {
    if let Ok(mut m) = TEXTS.get_or_init(Default::default).lock() {
        for s in JAVA_TEXTS {
            m.insert(s, crate::tc("TapTablet", "", s));
        }
    }
}

/// 設定裡浮動視窗的穿透與位置，放進給 Java 問的地方。
fn publish_window_settings(layer: Option<&karastella_core::settings::Layer>) {
    use karastella_core::settings::Value;
    use std::sync::atomic::Ordering;
    let get = |k: &str| layer.and_then(|l| crate::tablet_settings::lookup(l, &["overlay", k]));
    PASS.store(
        !matches!(get("android_passthrough"), Some(Value::Bool(false))),
        Ordering::SeqCst,
    );
    let opacity = match get("android_opacity") {
        Some(Value::Int(v)) => i32::try_from(v.clamp(30, 100)).unwrap_or(100),
        _ => 100,
    };
    OPACITY.store(opacity, Ordering::SeqCst);
    let idle = match get("interactive_timeout_s") {
        Some(Value::Int(v)) => i32::try_from(v.clamp(0, 600)).unwrap_or(0),
        _ => 0,
    };
    IDLE_S.store(idle, Ordering::SeqCst);
    let y = match get("android_y") {
        Some(Value::Int(v)) => i32::try_from(v.clamp(0, 1000)).unwrap_or(-1),
        _ => -1,
    };
    let permille = |k: &str| match get(k) {
        Some(Value::Int(v)) if (0..=1000).contains(&v) => i32::try_from(v).unwrap_or(-1),
        _ => -1,
    };
    let x = permille("android_x");
    // 寬度太窄（不到一成）當成沒有記
    let w = Some(permille("android_w"))
        .filter(|w| *w >= 100)
        .unwrap_or(-1);
    // 和視窗現在照的不一樣就重擺：剛啟動（視窗比這裡讀設定早擺好，那時還不知道記著的值）、
    // 設定頁的「回到預設的位置與寬度」。拖完存的先寫進這幾個值，不會重擺
    let mut moved = false;
    for (at, v) in [(&SAVED_X, x), (&SAVED_Y, y), (&SAVED_W, w)] {
        moved |= at.swap(v, Ordering::SeqCst) != v;
    }
    if moved {
        BOX_GEN.fetch_add(1, Ordering::SeqCst);
    }
    let scale = match get("font_scale") {
        Some(Value::Int(v)) => v.clamp(
            karastella_view::look::SCALE_MIN,
            karastella_view::look::SCALE_MAX,
        ),
        _ => 100,
    };
    FONT_SCALE.store(i32::try_from(scale).unwrap_or(100), Ordering::SeqCst);
    if let Ok(mut g) = KEEP_CFG.lock() {
        *g = crate::keep_awake::cfg_of(layer);
    }
}

/// 「跟著別的音樂 App 的歌」（`[overlay] android_follow_apps`，預設關）。
fn follow_apps(layer: Option<&karastella_core::settings::Layer>) -> bool {
    matches!(
        layer.and_then(|l| crate::tablet_settings::lookup(l, crate::tablet_settings::FOLLOW_APPS)),
        Some(karastella_core::settings::Value::Bool(true))
    )
}

/// 每秒格數（`[overlay] android_fps`：30／60／120，其他照預設）。
pub(crate) fn fps_of(layer: Option<&karastella_core::settings::Layer>) -> u32 {
    let v = layer.and_then(|l| crate::tablet_settings::lookup(l, &["overlay", "android_fps"]));
    match v {
        Some(karastella_core::settings::Value::Int(30)) => 30,
        Some(karastella_core::settings::Value::Int(120)) => 120,
        _ => DEFAULT_FPS,
    }
}

fn run(rx: &Receiver<Msg>) -> Result<(), String> {
    // 最後才收：這條執行緒專用的變數
    let _locals = crate::local::End;
    START.with(|c| c.set(Some(Instant::now())));
    // 第一則一定是 Init（Java 的 onCreate 先叫 nativeInit）
    let (dir, lang) = match rx.recv() {
        Ok(Msg::Init(d, l)) => (d, l),
        _ => return Err("沒有先收到 Init".into()),
    };
    crate::android::set_system_lang(&lang);
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(P {
        window: window.clone(),
    }))
    .map_err(|e| format!("{e:?}"))?;
    // App 資料夾 fonts/ 的字型（這個行程自己的字型集合）。樣式包附的字型之後才註冊
    crate::android::register_user_fonts(&dir);
    #[cfg(feature = "app-next")]
    crate::android::fontpack::register(&dir);
    // 設定檔（原樣，比對用）與蓋上樣式包的那一層（畫面用；你的設定蓋在樣式包上面，和 PC 一樣）
    let mut raw = load_layer(&dir);
    let mut skin_id = crate::skin_id_of(raw.as_ref());
    let mut skin_ov = crate::android::skin_overlay(&dir, raw.as_ref());
    let mut layer = match &skin_ov {
        Some(o) => Some(crate::android::skinned(raw.as_ref(), o)),
        None => raw.clone(),
    };
    let ui = LyricsView::new().map_err(|e| e.to_string())?;
    crate::use_for_tr(&ui);
    // 時間微調那一組的按鈕：放進這一輪要處理的動作
    ui.on_nudge(|a| NUDGE_Q.with(|q| q.borrow_mut().push(a.to_string())));
    let mut lang = crate::select_language(layer.as_ref());
    publish_texts();
    let look = crate::look_for(layer.as_ref());
    ui.set_overlay(true);
    ui.set_playing(true);
    crate::set_bleeds(&ui, &look);
    ui.show().map_err(|e| e.to_string())?;
    crate::say!(
        "浮動歌詞：繪製執行緒起來了（介面語言 {lang}、資料夾 {}）",
        dir.display()
    );

    // 擴充外掛：這是另一個行程，自己掃一次（和主程式同一個資料夾；第一次用到才編）
    crate::ext::install_in(layer.as_ref(), Some(&dir), &[]);
    let mut feed: Box<dyn Feed> = match HubFeed::new(&ui, &dir, layer.as_ref()) {
        Ok(f) => Box::new(f),
        Err(e) => {
            crate::say!("浮動歌詞：player-bridge 的伺服器開不起來（{e}），只顯示「等待播放」");
            Box::new(Waiting { shown: false })
        }
    };
    let mut win: Option<Win> = None;
    let mut frame = Duration::from_micros(1_000_000 / u64::from(fps_of(layer.as_ref())));
    publish_window_settings(layer.as_ref());
    let mut scale_now = 1.0f32;
    // 別的音樂 App 的歌：另一個播放器外掛（android-media），連到同一個 Hub；設定打開時才報
    let pipe = karastella_shell::bridge::pipe_name().unwrap_or_default();
    let mut media_link = crate::bridge_client::Link::new(pipe);
    let mut media_rep =
        crate::bridge_client::Reporter::for_player(crate::bridge_client::PLAYER_MEDIA);
    let mut media_on = false;
    let mut media_tick = Instant::now();
    let (mut bw, mut bh) = (0usize, 0usize);
    let mut own: Vec<PremultipliedRgbaColor> = Vec::new();
    let mut want = RepaintBufferType::NewBuffer;
    let mut next = Instant::now();
    let mut config_check = Instant::now();
    // 這首記住的設定（records/audio.json）上次的修改時刻、系統的高對比
    let records = dir.join("records").join("audio.json");
    let stamp = move || std::fs::metadata(&records).and_then(|m| m.modified()).ok();
    let mut records_at = stamp();
    let mut contrast = crate::contrast_on(layer.as_ref());
    let (mut sent, mut last_report) = (0u32, Instant::now());
    loop {
        // 指令（沒有視窗時等著；沒有視窗＝不畫、不耗電）
        let msg = if win.is_none() {
            match rx.recv() {
                Ok(m) => Some(m),
                Err(_) => return Ok(()),
            }
        } else {
            rx.try_recv().ok()
        };
        match msg {
            Some(Msg::Init(..)) => {}
            Some(Msg::Attach(w, width, height, scale)) => {
                scale_now = scale;
                // SAFETY: w 是 fromSurface 取得的有效視窗
                unsafe {
                    ffi::ANativeWindow_setBuffersGeometry(
                        w.0,
                        width as i32,
                        height as i32,
                        ffi::RGBA_8888,
                    )
                };
                window.dispatch_event(WindowEvent::ScaleFactorChanged {
                    scale_factor: scale,
                });
                window.set_size(slint::PhysicalSize::new(width, height));
                (bw, bh) = (width as usize, height as usize);
                own = vec![PremultipliedRgbaColor::default(); bw * bh];
                want = RepaintBufferType::NewBuffer;
                window.request_redraw();
                crate::say!("浮動歌詞：接上視窗 {width}×{height}、縮放 {scale}");
                win = Some(w);
                continue;
            }
            Some(Msg::Detach) => {
                win = None;
                crate::say!("浮動歌詞：視窗拿掉了");
                continue;
            }
            Some(Msg::Interactive(on)) => {
                // 互動模式：畫左右的把手與觸控的說明（design/player §5.4 D）
                ui.set_hint(crate::tc("TapTablet", "", TOUCH_HINT).into());
                ui.set_grips(on);
                ui.set_interactive(on);
                window.request_redraw();
            }
            Some(Msg::Pointer(kind, x, y)) => {
                // 時間微調那一組上的觸控：照 Slint 的滑鼠事件送（實體像素換成邏輯座標）
                use slint::platform::{PointerEventButton, WindowEvent};
                let position = slint::LogicalPosition::new(x / scale_now, y / scale_now);
                let ev = match kind {
                    0 => WindowEvent::PointerPressed {
                        position,
                        button: PointerEventButton::Left,
                    },
                    1 => WindowEvent::PointerMoved { position },
                    2 => WindowEvent::PointerReleased {
                        position,
                        button: PointerEventButton::Left,
                    },
                    _ => WindowEvent::PointerExited,
                };
                window.dispatch_event(ev);
                window.request_redraw();
            }
            Some(Msg::Nudge(a)) => {
                NUDGE_Q.with(|q| q.borrow_mut().push(a));
            }
            Some(Msg::Scale(p)) => {
                let l = with_font_scale(layer.as_ref(), p);
                feed.configure(Some(&l));
                let look = crate::look_for(Some(&l));
                crate::set_bleeds(&ui, &look);
                window.request_redraw();
            }
            None => {}
        }
        let Some(w) = win.as_ref() else { continue };
        // 設定檔改了：重算外觀與每秒格數（每秒看一次，和桌面一樣）
        if config_check.elapsed() >= Duration::from_secs(1) {
            config_check = Instant::now();
            crate::android::note_keys();
            let l = load_layer(&dir);
            let at = stamp();
            let system = crate::contrast_on(layer.as_ref());
            if at != records_at || system != contrast {
                records_at = at;
                contrast = system;
                feed.configure(layer.as_ref());
                let look = crate::look_for(layer.as_ref());
                crate::set_bleeds(&ui, &look);
                window.request_redraw();
            }
            if l != raw {
                raw = l;
                let id = crate::skin_id_of(raw.as_ref());
                if id != skin_id {
                    skin_ov = crate::android::skin_overlay(&dir, raw.as_ref());
                    crate::say!(
                        "浮動歌詞：樣式包換成 {}",
                        id.as_deref().unwrap_or("（不用）")
                    );
                    skin_id = id;
                }
                layer = match &skin_ov {
                    Some(o) => Some(crate::android::skinned(raw.as_ref(), o)),
                    None => raw.clone(),
                };
                // 介面語言改了：這裡沒有對話框要重建，當場換
                if crate::language_of(layer.as_ref()) != lang {
                    lang = crate::select_language(layer.as_ref());
                    publish_texts();
                    crate::say!("浮動歌詞：介面語言換成 {lang}");
                }
                feed.configure(layer.as_ref());
                let look = crate::look_for(layer.as_ref());
                crate::set_bleeds(&ui, &look);
                frame = Duration::from_micros(1_000_000 / u64::from(fps_of(layer.as_ref())));
                publish_window_settings(layer.as_ref());
                window.request_redraw();
            }
        }
        let now_ms = START.with(|c| c.get().map_or(0.0, |t| t.elapsed().as_secs_f64() * 1e3));
        // 別的 App 的歌：每 50 ms 報一次（設定「跟著別的音樂 App 的歌」打開、有在放東西時）
        if media_tick.elapsed() >= Duration::from_millis(50) {
            media_tick = Instant::now();
            let want = follow_apps(layer.as_ref());
            let m = karastella_shell::mono_ms();
            if want {
                // 設定開著就一直連著：沒有工作階段時送「停止」、新的出現時照一般換曲送（不當成重新連線的重送，
                // 那樣 Hub 不算活動、不會切過來；Android 平板用測試用播放器看到）
                let snap = media_snapshot(m).unwrap_or_default();
                if media_link.pump(&mut media_rep, m, &snap) && !media_on {
                    media_on = true;
                    crate::say!("浮動歌詞：開始跟著別的音樂 App 的歌");
                }
            } else if media_on {
                media_link.close();
                media_on = false;
                crate::say!("浮動歌詞：不再跟著別的音樂 App 的歌");
            }
        }
        feed.tick(&ui, now_ms);
        // 時間微調那一組的範圍（實體像素）：Java 的觸控按下時用它判斷
        if let Ok(mut b) = NUDGE_BOX.lock() {
            *b = (
                ui.get_nudge_box_x() * scale_now,
                ui.get_nudge_box_y() * scale_now,
                ui.get_nudge_box_w() * scale_now,
                ui.get_nudge_box_h() * scale_now,
            );
        }
        // 浮動視窗照內容的高（換頁、字級改了就變）；Java 每半秒問一次、差得多才調
        let want_h = (ui.get_content_height() * scale_now).ceil().max(1.0) as u32;
        WANT_H.store(want_h, std::sync::atomic::Ordering::SeqCst);
        slint::platform::update_timers_and_animations();
        let mut drew = false;
        window.draw_if_needed(|r| {
            if own.len() != bw * bh || bw == 0 {
                return;
            }
            r.set_repaint_buffer_type(want);
            let region = r.render(&mut own, bw);
            let z = region.bounding_box_size();
            drew = z.width > 0 && z.height > 0;
        });
        if drew {
            want = RepaintBufferType::ReusedBuffer;
            if post(w, &own, bw, bh) {
                sent += 1;
            }
        }
        if last_report.elapsed() >= Duration::from_secs(10) {
            crate::say!("浮動歌詞：10 秒送出 {sent} 格");
            sent = 0;
            last_report = Instant::now();
        }
        next += frame;
        let n = Instant::now();
        if next > n {
            std::thread::sleep(next - n);
        } else if n - next > frame * 4 {
            next = n;
        }
    }
}

/// 整張複製進 Surface 送出。
fn post(w: &Win, own: &[PremultipliedRgbaColor], bw: usize, bh: usize) -> bool {
    let mut buf = ffi::Buffer {
        width: 0,
        height: 0,
        stride: 0,
        format: 0,
        bits: std::ptr::null_mut(),
        reserved: [0; 6],
    };
    // SAFETY: 有效的視窗；dirty 給 null＝整張（不 copy-back）；鎖住後 bits 指向 stride×height 個像素，直到 unlockAndPost
    if unsafe { ffi::ANativeWindow_lock(w.0, &raw mut buf, std::ptr::null_mut()) } != 0 {
        return false;
    }
    if !buf.bits.is_null() && buf.format == ffi::RGBA_8888 && buf.stride > 0 {
        let stride = buf.stride as usize;
        let rows = (buf.height.max(0) as usize).min(bh);
        // SAFETY: 上面鎖住的緩衝區，長度 stride×height；PremultipliedRgbaColor 是 4 個 u8（repr(C)）
        let px = unsafe {
            std::slice::from_raw_parts_mut(
                buf.bits.cast::<PremultipliedRgbaColor>(),
                stride * buf.height.max(0) as usize,
            )
        };
        let cols = bw.min(stride);
        for y in 0..rows {
            px[y * stride..y * stride + cols].copy_from_slice(&own[y * bw..y * bw + cols]);
        }
    }
    // SAFETY: 上面鎖住的
    unsafe { ffi::ANativeWindow_unlockAndPost(w.0) };
    true
}

/// `OverlayService.nativeInit(String dir, String lang)`：App 資料夾與系統語言（onCreate 先叫）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeInit<'caller>(
    mut env: jni::EnvUnowned<'caller>,
    _class: jni::objects::JClass<'caller>,
    dir: jni::objects::JString<'caller>,
    lang: jni::objects::JString<'caller>,
) {
    let got = env
        .with_env(|_e| -> jni::errors::Result<(String, String)> {
            Ok((dir.to_string(), lang.to_string()))
        })
        .resolve::<jni::errors::LogErrorAndDefault>();
    let (d, l) = got;
    let _ = DIR.set(PathBuf::from(&d));
    crate::keep_awake::opened();
    send(Msg::Init(PathBuf::from(d), l));
}

/// `OverlayService.nativeAttach(Surface, int, int, float)`
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeAttach(
    env: *mut c_void,
    _class: *mut c_void,
    surface: *mut c_void,
    width: i32,
    height: i32,
    scale: f32,
) {
    // SAFETY: JNI 交來的 env 與 Surface 在這次呼叫期間有效；fromSurface 會多拿一份參考
    let w = unsafe { ffi::ANativeWindow_fromSurface(env, surface) };
    if w.is_null() {
        crate::say!("浮動歌詞：拿不到 ANativeWindow");
        return;
    }
    send(Msg::Attach(
        Win(w),
        width.max(1) as u32,
        height.max(1) as u32,
        scale,
    ));
}

/// `OverlayService.nativeDetach`
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeDetach(
    _env: *mut c_void,
    _class: *mut c_void,
) {
    send(Msg::Detach);
}

/// `OverlayService.nativeInteractive(boolean)`
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeInteractive(
    _env: *mut c_void,
    _class: *mut c_void,
    on: u8,
) {
    send(Msg::Interactive(on != 0));
}

/// `OverlayService.nativeDisable`：通知列按了「關閉」——設定檔的浮動歌詞改回關（下次開 App 不再自動打開）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeDisable(
    _env: *mut c_void,
    _class: *mut c_void,
) {
    if let Some(dir) = DIR.get()
        && let Ok(cd) = karastella_core::sandbox::ConfigDir::open(dir, false)
    {
        let ch = karastella_core::settings::edit::Change::set(
            crate::tablet_settings::FLOATING,
            karastella_core::settings::Value::Bool(false),
        );
        if let Err(e) = karastella_core::settings::store::save(&cd, &[ch]) {
            crate::say!("浮動歌詞：設定改不了（{e:?}）");
        }
    }
}

/// `OverlayService.nativeWantedHeight -> int`：浮動視窗要多高（實體像素；0＝還不知道）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeWantedHeight(
    _env: *mut c_void,
    _class: *mut c_void,
) -> i32 {
    i32::try_from(WANT_H.load(std::sync::atomic::Ordering::SeqCst)).unwrap_or(0)
}

/// `OverlayService.nativeSystemColors(String)`：系統的三個顏色（啟動時與深色模式換了時）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeSystemColors<'caller>(
    mut env: jni::EnvUnowned<'caller>,
    _class: jni::objects::JClass<'caller>,
    colors: jni::objects::JString<'caller>,
) {
    let s = env
        .with_env(|_e| -> jni::errors::Result<String> { Ok(colors.to_string()) })
        .resolve::<jni::errors::LogErrorAndDefault>();
    crate::android::set_system_colors(&s);
}

/// `OverlayService.nativeNowSong -> String`：目前這首（JSON；沒有時空字串）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeNowSong<'caller>(
    mut env: jni::EnvUnowned<'caller>,
    _class: jni::objects::JClass<'caller>,
) -> jni::objects::JString<'caller> {
    env.with_env(|e| -> jni::errors::Result<jni::objects::JString<'caller>> {
        let s = NOW_SONG.lock().map(|g| g.clone()).unwrap_or_default();
        jni::objects::JString::new(e, s)
    })
    .resolve::<jni::errors::LogErrorAndDefault>()
}

/// `OverlayService.nativeSongSerial -> int`：換曲的序號。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeSongSerial(
    _env: *mut c_void,
    _class: *mut c_void,
) -> i32 {
    SONG_SERIAL.load(std::sync::atomic::Ordering::SeqCst)
}

/// `OverlayService.nativeBoxGeneration -> int`：記著的位置與寬度變了幾次。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeBoxGeneration(
    _env: *mut c_void,
    _class: *mut c_void,
) -> i32 {
    BOX_GEN.load(std::sync::atomic::Ordering::SeqCst)
}

/// `OverlayService.nativeContrast(boolean)`：系統的高對比開著嗎（這個行程沒有 Activity 可以問，由服務報）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeContrast(
    _env: *mut c_void,
    _class: *mut c_void,
    on: u8,
) {
    crate::SYSTEM_CONTRAST.store(on != 0, std::sync::atomic::Ordering::Relaxed);
}

/// `OverlayService.nativeIdleSeconds -> int`：互動模式閒置幾秒回到穿透（0＝不自動結束）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeIdleSeconds(
    _env: *mut c_void,
    _class: *mut c_void,
) -> i32 {
    IDLE_S.load(std::sync::atomic::Ordering::SeqCst)
}

/// `OverlayService.nativeOpacity -> int`：設定的不透明度（百分比，PV-477）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeOpacity(
    _env: *mut c_void,
    _class: *mut c_void,
) -> i32 {
    OPACITY.load(std::sync::atomic::Ordering::SeqCst)
}

/// `OverlayService.nativePassThrough -> boolean`：穿透（PV-304）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativePassThrough(
    _env: *mut c_void,
    _class: *mut c_void,
) -> u8 {
    u8::from(PASS.load(std::sync::atomic::Ordering::SeqCst))
}

/// `OverlayService.nativeKeepAwake(int pct, boolean charging) -> boolean`：浮動歌詞的視窗要不要帶「保持螢幕亮著」
/// （design/player §5.1、§5.7 A-1；電量讀不到時 pct 給 -1）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeKeepAwake(
    _env: *mut c_void,
    _class: *mut c_void,
    pct: i32,
    charging: u8,
) -> u8 {
    let battery = u8::try_from(pct)
        .ok()
        .map(|pct| crate::keep_awake::Battery {
            pct,
            charging: charging != 0,
        });
    u8::from(crate::keep_awake::keep(
        &keep_cfg(),
        crate::keep_awake::session(),
        crate::keep_awake::paused_ms(),
        battery,
    ))
}

/// `OverlayService.nativeKeepSwitch -> boolean`：常亮這一次的開關（通知的動作與快速設定那一格顯示用）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeKeepSwitch(
    _env: *mut c_void,
    _class: *mut c_void,
) -> u8 {
    u8::from(crate::keep_awake::switch(
        &keep_cfg(),
        crate::keep_awake::session(),
    ))
}

/// `OverlayService.nativeKeepToggle -> boolean`：通知的動作、快速設定那一格：這一次的開關反過來（§5.7 A-2）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeKeepToggle(
    _env: *mut c_void,
    _class: *mut c_void,
) -> u8 {
    let on = crate::keep_awake::toggle(&keep_cfg());
    crate::say!("浮動歌詞：螢幕常亮這一次 {}", if on { "開" } else { "關" });
    u8::from(on)
}

/// `OverlayService.nativeSavedX -> int`：拖把手改過的左邊（螢幕寬度的千分比；-1＝沒有記）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeSavedX(
    _env: *mut c_void,
    _class: *mut c_void,
) -> i32 {
    SAVED_X.load(std::sync::atomic::Ordering::SeqCst)
}

/// `OverlayService.nativeSavedW -> int`：拖把手改過的寬度（螢幕寬度的千分比；-1＝整個螢幕寬）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeSavedW(
    _env: *mut c_void,
    _class: *mut c_void,
) -> i32 {
    SAVED_W.load(std::sync::atomic::Ordering::SeqCst)
}

/// `OverlayService.nativeSaveBox(int x, int w)`：拖完把手記住左邊與寬度（螢幕寬度的千分比）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeSaveBox(
    _env: *mut c_void,
    _class: *mut c_void,
    x: i32,
    w: i32,
) {
    let (x, w) = (x.clamp(0, 1000), w.clamp(100, 1000));
    SAVED_X.store(x, std::sync::atomic::Ordering::SeqCst);
    SAVED_W.store(w, std::sync::atomic::Ordering::SeqCst);
    save_overlay(&[("android_x", i64::from(x)), ("android_w", i64::from(w))]);
}

/// 時間微調的動作代號（Java 交整數；和 `nudge.rs` 那一組的按鈕同一組名字）。
const NUDGE_ACTIONS: [&str; 9] = [
    "minus", "plus", "value", "align", "minus10", "plus10", "reset", "remember", "global",
];

/// `OverlayService.nativeNudgeHit(float, float) -> boolean`：手指按在時間微調那一組上嗎（視窗的實體像素）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeNudgeHit(
    _env: *mut c_void,
    _class: *mut c_void,
    x: f32,
    y: f32,
) -> u8 {
    let (bx, by, bw, bh) = NUDGE_BOX.lock().map_or((0.0, 0.0, 0.0, 0.0), |b| *b);
    u8::from(bw > 0.0 && x >= bx && x <= bx + bw && y >= by && y <= by + bh)
}

/// `OverlayService.nativeNudgePointer(int, float, float)`：交給 Slint 的觸控（0 按下、1 移動、2 放開、3 取消）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeNudgePointer(
    _env: *mut c_void,
    _class: *mut c_void,
    kind: i32,
    x: f32,
    y: f32,
) {
    send(Msg::Pointer(kind, x, y));
}

/// `OverlayService.nativeNudge(int)`：時間微調的動作（通知列的 −／＋；代號見 [`NUDGE_ACTIONS`]）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeNudge(
    _env: *mut c_void,
    _class: *mut c_void,
    action: i32,
) {
    if let Some(a) = usize::try_from(action)
        .ok()
        .and_then(|i| NUDGE_ACTIONS.get(i))
    {
        send(Msg::Nudge((*a).to_string()));
    }
}

/// `OverlayService.nativeNudgeMs -> long`：目前的本首微調（毫秒；通知的內文用）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeNudgeMs(
    _env: *mut c_void,
    _class: *mut c_void,
) -> i64 {
    NUDGE_MS.load(std::sync::atomic::Ordering::SeqCst)
}

/// `OverlayService.nativeNudgeText -> String`：「微調 +120 ms」（照介面語言；通知的內文用）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeNudgeText<'caller>(
    mut env: jni::EnvUnowned<'caller>,
    _class: jni::objects::JClass<'caller>,
) -> jni::objects::JString<'caller> {
    env.with_env(|e| -> jni::errors::Result<jni::objects::JString<'caller>> {
        let s = NUDGE_TEXT.lock().map(|g| g.clone()).unwrap_or_default();
        jni::objects::JString::new(e, s)
    })
    .resolve::<jni::errors::LogErrorAndDefault>()
}

/// `OverlayService.nativeFontScale -> int`：目前的整體字級（%；捏合從這裡起算）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeFontScale(
    _env: *mut c_void,
    _class: *mut c_void,
) -> i32 {
    FONT_SCALE.load(std::sync::atomic::Ordering::SeqCst)
}

/// `OverlayService.nativeScalePreview(int)`：捏合中照這個字級畫（不存）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeScalePreview(
    _env: *mut c_void,
    _class: *mut c_void,
    percent: i32,
) {
    send(Msg::Scale(percent));
}

/// `OverlayService.nativeSaveScale(int)`：捏合放開，整體字級存進設定（§5.7 D-1）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeSaveScale(
    _env: *mut c_void,
    _class: *mut c_void,
    percent: i32,
) {
    let p = i64::from(percent).clamp(
        karastella_view::look::SCALE_MIN,
        karastella_view::look::SCALE_MAX,
    );
    FONT_SCALE.store(
        i32::try_from(p).unwrap_or(100),
        std::sync::atomic::Ordering::SeqCst,
    );
    send(Msg::Scale(i32::try_from(p).unwrap_or(100)));
    save_overlay(&[("font_scale", p)]);
    crate::say!("浮動歌詞：整體字級 {p}%");
}

/// `OverlayService.nativeSavedY -> int`：拖過的位置（螢幕高度的千分比；-1＝沒有記）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeSavedY(
    _env: *mut c_void,
    _class: *mut c_void,
) -> i32 {
    SAVED_Y.load(std::sync::atomic::Ordering::SeqCst)
}

/// `OverlayService.nativeSaveY(int)`：拖完記住位置（螢幕高度的千分比）到設定檔（`[overlay] android_y`）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeSaveY(
    _env: *mut c_void,
    _class: *mut c_void,
    permille: i32,
) {
    let v = permille.clamp(0, 1000);
    SAVED_Y.store(v, std::sync::atomic::Ordering::SeqCst);
    if let Some(dir) = DIR.get()
        && let Ok(cd) = karastella_core::sandbox::ConfigDir::open(dir, false)
    {
        let ch = karastella_core::settings::edit::Change::set(
            &["overlay", "android_y"],
            karastella_core::settings::Value::Int(i64::from(v)),
        );
        if let Err(e) = karastella_core::settings::store::save(&cd, &[ch]) {
            crate::say!("浮動歌詞：位置存不了（{e:?}）");
        }
    }
}

/// `MediaListener.nativeMedia(...)`：別的音樂 App 這一刻的樣子（title 是 null＝沒有在放）。
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "system" fn Java_io_github_karastella_MediaListener_nativeMedia<'caller>(
    mut env: jni::EnvUnowned<'caller>,
    _class: jni::objects::JClass<'caller>,
    _pkg: jni::objects::JString<'caller>,
    title: jni::objects::JString<'caller>,
    artist: jni::objects::JString<'caller>,
    _album: jni::objects::JString<'caller>,
    duration_ms: i64,
    playing: u8,
    pos_ms: i64,
    speed: f32,
) {
    let opt = |s: &jni::objects::JString<'caller>| (!s.is_null()).then(|| s.to_string());
    let (t, a) = env
        .with_env(
            |_e| -> jni::errors::Result<(Option<String>, Option<String>)> {
                Ok((opt(&title), opt(&artist)))
            },
        )
        .resolve::<jni::errors::LogErrorAndDefault>();
    let m = Media {
        title: t.filter(|s| !s.trim().is_empty()),
        artist: a.filter(|s| !s.trim().is_empty()),
        duration_ms: u64::try_from(duration_ms).ok().filter(|d| *d > 0),
        playing: playing != 0,
        pos_ms: pos_ms.max(0) as f64,
        speed: if speed.is_finite() && speed > 0.0 {
            f64::from(speed)
        } else {
            1.0
        },
        at: karastella_shell::mono_ms(),
    };
    if let Ok(mut g) = MEDIA.lock() {
        *g = Some(m);
    }
}

/// `OverlayService.nativeTr(String) -> String`：通知列的字（照介面語言；還沒翻好時回原文）。
#[unsafe(no_mangle)]
pub extern "system" fn Java_io_github_karastella_OverlayService_nativeTr<'caller>(
    mut env: jni::EnvUnowned<'caller>,
    _class: jni::objects::JClass<'caller>,
    src: jni::objects::JString<'caller>,
) -> jni::objects::JString<'caller> {
    env.with_env(|e| -> jni::errors::Result<jni::objects::JString<'caller>> {
        let s = src.to_string();
        let t = TEXTS
            .get()
            .and_then(|m| m.lock().ok().and_then(|m| m.get(s.as_str()).cloned()))
            // 還沒填表（快速設定的格子可能比浮動歌詞先開）：照原文，產品名稱的佔位一樣代入
            .unwrap_or_else(|| karastella_core::brand::substitute(&s).into_owned());
        jni::objects::JString::new(e, t)
    })
    .resolve::<jni::errors::LogErrorAndDefault>()
}
