//! 跟著播放器走：別的程式播的歌，照播放器回報的曲目與位置顯示歌詞。
//!
//! 播放器外掛經 player-bridge 送曲目、狀態、位置（[`crate::hubsvc`]）；換曲時照歌詞探索找歌詞（[`crate::song`]），
//! 位置交給對時（Follower）、畫面照 Presenter。規則照 Qt 版 `apps/karastella_lyrics/app.py` 的 `on_track`、`on_state`、
//! `on_position`、`on_seek`、`tick` 與 `total_offset`。
//!
//! 管道名稱：正式的那一個會被你自己的播放器外掛連上；測試一律用 `--pipe <名稱>`（搭配假播放器的 `--pipe`）。

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use karastella_core::bridge::PlayState;
use karastella_core::bridge::hub::Event;
use karastella_core::settings::Layer;
use karastella_view::follow::{Follower, State};
use karastella_view::present::Presenter;
use karastella_view::shown::total_offset;
use slint::ComponentHandle;

use crate::hubsvc::HubService;
use crate::songlyrics::{
    Got, LyricsDone, LyricsJob, chosen_of, load_skin_id, overlay_bool, overlay_int, overlay_str,
    parse_config, pinned_source, song_prefs, song_record, spawn_lyrics, state_of,
};
use crate::synctrace;

/// 共用的外觀設定（`[general] appearance`）→ [`crate::look`] 的編號（沒設、不認得＝跟隨系統）。
fn appearance_of(layer: Option<&Layer>) -> u8 {
    match layer.and_then(|l| l.get(&["general", "appearance"])) {
        Some(karastella_core::settings::Value::Str(s)) => crate::look::index_of(s).unwrap_or(0),
        _ => 0,
    }
}

/// 要讓人知道的事：系統匣跳一次通知（每種一次；Qt 版 `notify_once`），沒有系統匣時只印在主控台。
#[derive(Default)]
struct Told(std::collections::BTreeSet<String>);

/// 有設定寫不進設定檔（位置、字級、系統匣改的…）：下一輪通知一次（lyrics-ui §5「設定檔不能寫」）。
static UNSAVED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

impl Told {
    fn once(&mut self, tray: Option<&crate::tray::Tray>, key: &str, text: &str) {
        if self.0.insert(key.to_string()) {
            println!("通知：{text}");
            if let Some(t) = tray {
                t.notify(text, true);
            }
        }
    }
}

/// 啟動時要處理的（lyrics-ui §5；Qt 版 `startup_notices`）：工作目錄不能用或唯讀、設定檔毀損、寫不了設定。
/// 回（鍵, 給人看的句子）。
fn startup_notices(
    layer: Option<&Layer>,
    dir: Option<&karastella_core::sandbox::ConfigDir>,
    corrupt: bool,
) -> Vec<(&'static str, String)> {
    use karastella_core::sandbox::{Policy, WorkdirCheck, check_workdir};
    use karastella_core::settings::Value;
    let t = |s: &str| crate::tc("Lyrics", "", s);
    let mut out = Vec::new();
    if let Some(Value::Str(w)) = layer.and_then(|l| l.get(&["general", "workdir"]))
        && !w.is_empty()
    {
        let policy = Policy {
            broad_confirmed: true,
            ..Policy::default()
        };
        match check_workdir(std::path::Path::new(w), &policy) {
            WorkdirCheck::Ok | WorkdirCheck::NeedsConfirm => {}
            WorkdirCheck::ReadOnly(_) => out.push((
                "settings.workdir_unavailable",
                t("工作目錄為唯讀。歌詞搜尋不受影響，記錄檔暫停寫入。"),
            )),
            _ => out.push((
                "settings.workdir_unavailable",
                t("工作目錄無法使用：歌詞探索跳過工作目錄，記錄檔暫停。"),
            )),
        }
    }
    if corrupt {
        out.push((
            "settings.corrupt",
            t("設定檔已毀損。將以預設值執行，本次的變更不會儲存（毀損的檔案保持原狀）。"),
        ));
    } else if dir.is_none() {
        out.push((
            "settings.not_writable",
            t("無法寫入設定檔：設定僅在本次執行期間有效。"),
        ));
    }
    out
}

/// 打開設定時設定檔是毀損的：問要不要改名備份、以預設值重建（lyrics-ui §5；預設是取消）。不重建時照樣能看，
/// 只是存不進去（按確定時說明）。
fn rebuild_corrupt(cd: &karastella_core::sandbox::ConfigDir) {
    use karastella_core::settings::{FileState, store};
    if store::load(cd).state != FileState::Corrupt {
        return;
    }
    let t = |s: &str| crate::tc("LyricsSettings", "", s);
    if !crate::shell::confirm(
        &t("設定檔已毀損"),
        &t("要將毀損的設定檔重新命名並保留，然後以預設值重新建立嗎？"),
        &t("重新建立(&R)"),
    ) {
        return;
    }
    let text = match store::reset_corrupt(cd, std::time::SystemTime::now()) {
        Ok(renamed) => crate::tf("Options", "毀損的設定檔已重新命名並保留：{0}", &[&renamed]),
        Err(e) => crate::tf("Options", "無法變更（{0}）。", &[&e.diagnostic().code]),
    };
    println!("設定：{text}");
    crate::shell::info_box(&t("設定檔已毀損"), &text);
}

/// 換上讀好的歌詞；整首超過顯示的上限時寫一句說明（Qt 版 `build_display`）。
/// 把藏著的桌面歌詞露出來：照啟動時同一套重設滑鼠穿透、重畫（位置與大小由追蹤的計時器每 0.1 秒照設定擺）——
/// 一開始是隱藏的（設定 visible = false）時，只叫視窗出來會看不到內容，要切一次互動模式才出現。
fn reveal(ui: &LyricsView, through: bool) {
    let _ = ui.show();
    if through {
        crate::set_click_through(ui, !crate::solid(), |_| {});
    }
    ui.set_stamp(ui.get_stamp() + 1);
    ui.window().request_redraw();
}

fn show_loaded(p: &mut Presenter<LyricsTimeline, SlintHost>, d: karastella_core::display::Display) {
    if d.too_large {
        p.show_message(&crate::tc("Lyrics", "", "歌詞檔超過上限"), false);
    } else {
        p.set_display(Some(LyricsTimeline(d)));
    }
}

/// 讀好的歌詞要記的：有幾個問題、記住的還原對不回來、超過顯示的上限、同時歌詞放不下。
fn log_loaded(logger: &mut crate::logs::Logger, l: &crate::songlyrics::Loaded) {
    use karastella_core::diag::Severity::{Info, Warning};
    if l.problems > 0 {
        let n = l.problems.to_string();
        logger.event(
            Info,
            "overlay.lyrics_problems",
            "problems in the lyrics",
            &[("count", &n)],
        );
    }
    if l.unmatched > 0 {
        let n = l.unmatched.to_string();
        logger.event(
            Info,
            "overlay.record_unmatched",
            "remembered items could not be restored",
            &[("count", &n)],
        );
    }
    if let Some((first, lines)) = l.beyond {
        // 夾在音檔範圍內顯示，只記錄（lyrics-ui §5）
        logger.event(
            Info,
            "time.beyond_duration",
            "some times are beyond the audio length",
            &[("time", &first.to_string()), ("count", &lines.to_string())],
        );
    }
    if l.display.too_large {
        logger.event(
            Warning,
            "overlay.display_limit",
            "the lyrics exceed the display limits",
            &[],
        );
    }
    if l.display.overflow {
        logger.event(
            Info,
            "overlay.simultaneous_overflow",
            "more simultaneous lines than reserved rows",
            &[],
        );
    }
}

/// 這首歌詞目前的狀態（系統匣提示的那幾行；Qt 版 `status_lines` 的後半）。
#[derive(Default)]
struct SongStatus {
    /// 還在背景找
    loading: bool,
    failure: Option<crate::songlyrics::Failure>,
    /// 用的是哪一份：檔名；內嵌的是空字串
    name: String,
    problems: usize,
    too_large: bool,
    /// 剛重新載入（一分鐘內）
    reloaded: bool,
    /// 沒有檔名可比對（網址、CUE 分軌）
    no_filename: bool,
    /// 要讓人知道、不必處理的
    note: Option<String>,
}

/// 記住的那一份歌詞檔不見了（系統匣的提示；找到別份或都沒找到時都寫）。
fn chosen_missing_note() -> String {
    let why = "找不到先前指定的歌詞檔，改依預設的搜尋順序尋找。";
    crate::tc("Lyrics", "", why)
}

impl SongStatus {
    fn ready(l: &crate::songlyrics::Loaded, c: &karastella_core::discovery::Candidate) -> Self {
        let name = c.path.as_ref().and_then(|p| p.file_name());
        SongStatus {
            name: name.map_or_else(String::new, |n| {
                karastella_view::idle::visible_bidi(&n.to_string_lossy())
            }),
            problems: l.problems,
            too_large: l.display.too_large,
            note: if l.chosen_missing {
                Some(chosen_missing_note())
            } else {
                (l.unmatched > 0).then(|| {
                    crate::tc(
                        "Lyrics",
                        "",
                        "此歌曲記住的還原項目中有 {0} 項無法對應，已略過。",
                    )
                    .replace("{0}", &l.unmatched.to_string())
                })
            },
            ..SongStatus::default()
        }
    }

    fn lines(&self) -> Vec<String> {
        let t = |s: &str| crate::tc("Lyrics", "", s);
        let mut out = Vec::new();
        if self.loading {
            out.push(t("找歌詞中…"));
        } else if let Some(f) = &self.failure {
            out.push(f.text());
            if f.not_found() && self.no_filename {
                out.push(t("此歌曲沒有可比對的檔名，已依演唱者與曲名搜尋歌詞資料夾"));
            }
        } else {
            let name = if self.name.is_empty() {
                t("內嵌歌詞")
            } else {
                crate::tray::isolate(&self.name)
            };
            out.push(t("歌詞：{0}").replace("{0}", &name));
            if self.too_large {
                out.push(t("歌詞檔超過上限"));
            }
            if self.problems > 0 {
                out.push(
                    t("歌詞有 {0} 個問題——在編輯器開啟可查看")
                        .replace("{0}", &self.problems.to_string()),
                );
            }
            if self.reloaded {
                out.push(t("已重新載入"));
            }
        }
        out.extend(self.note.clone());
        out
    }
}

thread_local! {
    /// 測試用：排著要模擬按下的熱鍵（計時器放進來、送事件的那一格取出）。
    static SIMULATE: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) };
    /// 測試用：排著要模擬點下的選單指令（和系統匣選單點下去一樣）。
    static COMMANDS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// 放一個指令進分派佇列（控制面板的按鈕；和系統匣、熱鍵、模擬指令同一個分派）。
pub(crate) fn push_command(id: String) {
    COMMANDS.with(|q| q.borrow_mut().push(id));
}
use crate::{LyricsTimeline, LyricsView, SlintHost, Timing};

/// 跟著播放器的參數。
#[derive(Default)]
pub struct Args {
    /// 管道名稱（None＝正式的那一個）。
    pub pipe: Option<String>,
    /// 設定檔（`karastella.toml`；唯讀，不寫回）。
    pub config: Option<String>,
    /// 設定資料夾（和 Qt 版共用）：讀它的 `karastella.toml`，拖過的位置、拉過的寬度寫回去。
    /// None 而且沒給 `config`：`dev` 時用開發版的 `target/studio/config`，否則用正式的位置（Windows：`%LOCALAPPDATA%\Karastella`）。
    pub config_dir: Option<String>,
    pub dev: bool,
    /// 桌面歌詞模式。
    pub overlay: bool,
    /// 樣式包的資料夾。
    pub skin: Option<String>,
    /// 跑多久就結束（秒；測試用，None＝一直跑到關視窗）。
    pub seconds: Option<u64>,
    /// 測試用：開始後多少毫秒當作按下哪一個熱鍵（要在 `[overlay.hotkeys]` 註冊過；不送任何輸入給別的程式）。
    pub simulate: Vec<(String, u64)>,
    /// 測試用：開始後多少毫秒當作點了哪一個選單指令（系統匣 L1 的指令 ID）。
    pub commands: Vec<(String, u64)>,
    /// 系統匣（Windows；lyrics-ui §9.3 的 L1）。
    pub tray: bool,
    /// 換模式後自己重新啟動的那一個（通道還沒被上一個放開時等一下再試）。
    pub restarted: bool,
    /// 單一執行個體的名稱（測試用自己的）；None＝正式的 `lyrics`（給了 `pipe` 時不搶）。
    pub instance: Option<String>,
}

/// 全域熱鍵的名稱 → 系統匣選單的指令 ID（兩邊走同一個分派）。
fn hotkey_command(name: &str) -> Option<&'static str> {
    Some(match name {
        "visible" => "lyrics.visible",
        "interactive" => "lyrics.interactive",
        "adjust_plus10" => "lyrics.adjust.plus10",
        "adjust_minus10" => "lyrics.adjust.minus10",
        "menu" => "lyrics.menu",
        "adjust_reset" => "lyrics.adjust.reset",
        "align" => "lyrics.adjust.alignNow",
        _ => return None,
    })
}

/// 記憶體裡的設定改 `[overlay]` 底下的一個鍵（`[overlay]` 是一整張表）。
fn set_overlay_key(l: &mut Layer, key: &str, v: karastella_core::settings::Value) {
    use karastella_core::settings::Value;
    let e = l
        .values
        .entry(vec!["overlay".to_string()])
        .or_insert_with(|| Value::Table(Default::default()));
    if let Value::Table(t) = e {
        t.insert(key.to_string(), v);
    }
}

/// 在編輯器開啟目前歌詞（Qt 版 `open_in_editor`、`instance.deliver`）：Studio 開著就經通道交給它（開檔，或內嵌的匯入）；
/// 沒開就啟動它、要求放在命令列（Studio 的 messages.py 認 `<路徑>`、`--audio=`、`--import-embedded=`）。
/// `cross_app` 是 false（測試）時不送也不啟動，只回報會做什麼。回（做了什麼）或（為什麼沒做）。
fn open_in_editor(
    cand: Option<&karastella_core::discovery::Candidate>,
    audio: Option<String>,
    cross_app: bool,
) -> Result<String, String> {
    use karastella_core::discovery::Layer as L;
    let tl = |s: &str| crate::tc("Lyrics", "", s);
    let c = cand.ok_or_else(|| tl("沒有目前的歌詞"))?;
    let (msg, launch): (karastella_shell::instance::Message, Vec<String>) = match (&c.path, c.layer)
    {
        (_, L::Embedded) => {
            let a = audio.ok_or_else(|| tl("內嵌的歌詞需要本機的音訊檔"))?;
            (
                karastella_shell::instance::Message::ImportEmbedded(a.clone()),
                vec![format!("--import-embedded={a}")],
            )
        }
        (Some(p), _) => {
            let path = p.to_string_lossy().into_owned();
            let mut args = vec![path.clone()];
            if let Some(a) = &audio {
                args.push(format!("--audio={a}"));
            }
            (
                karastella_shell::instance::Message::Open { path, audio },
                args,
            )
        }
        (None, _) => return Err(tl("目前的歌詞沒有檔案")),
    };
    if !msg.valid() {
        return Err(tl("檔案的路徑過長，或不是完整路徑"));
    }
    deliver_studio(&msg, &launch, cross_app)
}

/// 一件事交給 Studio：開著就經通道交給它，沒開就啟動它、要求放在命令列（Qt 版 `instance.deliver`）。
/// `cross_app` 是 false（測試）時不送也不啟動，只回報會做什麼。
fn deliver_studio(
    msg: &karastella_shell::instance::Message,
    launch: &[String],
    cross_app: bool,
) -> Result<String, String> {
    if !cross_app {
        return Ok(format!("（測試，不送）{msg:?}；沒開時會啟動 {launch:?}"));
    }
    #[cfg(windows)]
    {
        match karastella_shell::instance::send("studio", msg, std::time::Duration::ZERO) {
            Ok(()) => return Ok("交給開著的 Studio".into()),
            Err(karastella_shell::instance::SendError::NoServer) => {}
            Err(e) => {
                crate::say!("交給 Studio：{e:?}");
                return Err(crate::tc("Lyrics", "", "無法連線到執行中的編輯器"));
            }
        }
    }
    let target =
        studio_launcher().ok_or_else(|| crate::tc("Lyrics", "", "找不到編輯器的程式檔"))?;
    let mut cmd = std::process::Command::new(&target);
    cmd.args(launch);
    if let Some(d) = target.parent() {
        cmd.current_dir(d);
    }
    cmd.spawn()
        .map(|_| format!("啟動 Studio（{}）", target.display()))
        .map_err(|e| e.to_string())
}

/// 用同樣的參數再啟動自己一次（換模式；模擬的指令與熱鍵不帶過去，免得新的那一個又換一次），加上 `--restarted`。
fn restart_self() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--simulate-command" | "--simulate-hotkey" | "--simulate-tap" => {
                it.next();
            }
            "--restarted" => {}
            _ => out.push(a),
        }
    }
    out.push("--restarted".into());
    std::process::Command::new(exe)
        .args(out)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Studio 的啟動程式：發行資料夾裡的那一個（`brand::executable`；和桌面歌詞同一個程式資料夾），或開發版與測試資料夾的 `studio.cmd`
/// （工作區與測試資料夾的最上層）；從執行檔所在的資料夾往上找三層。
fn studio_launcher() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.parent()?.ancestors().take(4).find_map(|d| {
        let own = karastella_core::brand::executable(karastella_core::brand::App::Studio);
        [own, "studio.cmd"]
            .iter()
            .map(|n| d.join(n))
            .find(|p| p.is_file())
    })
}

/// 候選在「改選歌詞」清單上的字（Qt 版 `_candidate_label`）：哪一層、路徑、模糊比對。
fn candidate_label(c: &karastella_core::discovery::Candidate) -> slint::SharedString {
    use karastella_core::discovery::Layer as L;
    let tr = |s: &str| crate::tc("Lyrics", "", s);
    let mut name = match c.layer {
        L::Workdir => tr("工作目錄"),
        L::Sidecar => tr("音檔旁"),
        L::Folder => tr("歌詞資料夾"),
        L::Embedded => tr("內嵌歌詞"),
    };
    if let Some(p) = &c.path {
        name.push('：');
        name.push_str(&karastella_view::idle::visible_bidi(
            &p.display().to_string(),
        ));
    }
    if c.fuzzy {
        name.push_str(&tr("（模糊比對）"));
    }
    name.into()
}

/// 跑起來。播放器外掛（或假播放器）連上、換曲、播放時，桌面歌詞跟著走。
pub fn run(args: Args) -> Result<(), Box<dyn std::error::Error>> {
    // 設定：給了檔就僅讀取它；否則用設定資料夾（和 Qt 版共用，會寫回）
    let mut args = args;
    let cfg_dir: Option<karastella_core::sandbox::ConfigDir> = if args.config.is_some() {
        None
    } else {
        let dir = match (&args.config_dir, args.dev) {
            (Some(d), _) => Some(std::path::PathBuf::from(d)),
            (None, true) => std::env::current_dir()
                .ok()
                .map(|w| w.join("target").join("studio").join("config")),
            (None, false) => {
                let (dir, moved) = crate::home::default_dir();
                if let Some(text) = crate::home::moved_text(&moved) {
                    println!("{text}");
                }
                dir
            }
        };
        if let Some(d) = &dir {
            karastella_core::settings::migrate::migrate_file(d);
        }
        // 預設位置（可攜模式的 settings\ 或使用者設定資料夾）第一次啟動時還沒有：建立它（Qt 版同樣在啟動時建立）。
        // 命令列給的 --config-dir、--dev 照原樣只開啟。
        let create = args.config_dir.is_none() && !args.dev;
        dir.and_then(|d| karastella_core::sandbox::ConfigDir::open(&d, create).ok())
    };
    // 使用者字型資料夾在設定資料夾底下；設定資料夾之後會交給別處，先記下路徑
    #[cfg(not(target_os = "android"))]
    let font_cfg_dir: Option<std::path::PathBuf> = cfg_dir.as_ref().map(|d| d.path().to_path_buf());
    if let Some(cd) = &cfg_dir {
        let f = cd.path().join(karastella_core::settings::FILE_NAME);
        println!("設定資料夾：{}", cd.path().display());
        crate::remember_folders(cd.path());
        args.config = Some(f.to_string_lossy().into_owned());
    }
    let mut config_bytes = Vec::new();
    let layer = match &args.config {
        Some(c) => match karastella_core::sandbox::read_any(std::path::Path::new(c), 1 << 20) {
            Ok(bytes) => {
                let layer = parse_config(&bytes);
                config_bytes = bytes;
                Some(layer)
            }
            // 設定資料夾裡還沒有設定檔：全部用預設
            Err(_) if cfg_dir.is_some() => None,
            Err(e) => return Err(format!("讀不到設定檔：{e:?}").into()),
        },
        None => None,
    };
    // 拖過的位置、拉過的寬度寫回設定資料夾（Qt 版 [overlay.layout] positions、widths 的寫法；經核心的設定存檔：加鎖、原子寫入）
    // 設定檔毀損：照預設執行、壞檔不動，啟動後通知一次
    let corrupt = cfg_dir.as_ref().is_some_and(|d| {
        karastella_core::settings::store::load(d).state
            == karastella_core::settings::FileState::Corrupt
    });
    let cfg_dir: Option<Rc<karastella_core::sandbox::ConfigDir>> = cfg_dir.map(Rc::new);
    let cfg_win = cfg_dir.clone();
    // 設定視窗記住大小與位置（settings §9.2）
    crate::window_stack::remember_places(cfg_dir.clone());
    // 系統匣的「字級」「重設寬度」寫回設定資料夾（Qt 版 `save("overlay.font_scale")`、`reset_width`）
    let cfg_menu = cfg_dir.clone();
    // 開歌詞時讀「這首記住的設定」
    let cfg_open = cfg_dir.clone();
    let save: Option<crate::SavePlace> = cfg_dir.map(|cd| {
        let f: crate::SavePlace =
            Rc::new(move |id: &str, pos: Option<(i64, i64)>, w: Option<i64>| {
                use karastella_core::settings::Value;
                use karastella_core::settings::edit::Change;
                let mut changes = Vec::new();
                if let Some((x, y)) = pos {
                    changes.push(Change::set(
                        &["overlay", "layout", "positions", id],
                        Value::List(vec![Value::Int(x), Value::Int(y)]),
                    ));
                }
                if let Some(w) = w {
                    changes.push(Change::set(
                        &["overlay", "layout", "widths", id],
                        Value::Int(w),
                    ));
                }
                // 拖到哪個螢幕就是之後要顯示的螢幕（Qt 版 screen_changed → overlay.layout.monitor）
                changes.push(Change::set(
                    &["overlay", "layout", "monitor"],
                    Value::Str(id.to_string()),
                ));
                match karastella_core::settings::store::save(&cd, &changes) {
                    Ok(()) => println!("記住了：{id} 位置 {pos:?}、寬度 {w:?}"),
                    Err(e) => {
                        println!("設定只在這次執行有效：設定檔不能寫（{e:?}）");
                        UNSAVED.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                }
            });
        f
    });
    // 設定寫了 mode 就照它（ktv＝透明桌面歌詞、window＝視窗樣式）；沒寫照命令列的 --overlay。
    // 要在選後端之前決定（透明桌面歌詞的視窗建立時就不搶焦點、不上工作列）；樣式包不能設 mode
    if let Some(k) =
        karastella_view::look::look(layer.as_ref().and_then(|l| l.get(&["overlay"]))).ktv
    {
        args.overlay = k;
    }
    crate::select_backend(args.overlay)?;
    // 程式附的字型（程式資料夾的 fonts\）與使用者字型資料夾（設定資料夾的 fonts\）：建字型表之前註冊（font-library §1；
    // 和 demo.rs 同一個步驟）。沒有這一步時，系統沒裝這些字型的電腦會退回系統預設字型。
    #[cfg(not(target_os = "android"))]
    {
        let got = crate::register_font_folders(font_cfg_dir.as_deref());
        if !got.is_empty() {
            crate::say!("註冊的字型：{}", got.join("、"));
        }
    }
    println!(
        "啟動：{}{}",
        if args.overlay {
            "透明 KTV"
        } else {
            "視窗樣式"
        },
        if args.restarted {
            "（換模式後重新啟動）"
        } else {
            ""
        }
    );
    // 樣式包：命令列的 --skin 優先；沒給時照設定的 `[overlay] skin`（設定畫面的「樣式包」頁；改了就換，PV-161）。
    // 你的設定照樣蓋在它上面
    let fixed_skin = args.skin.is_some();
    let mut skin_id = if fixed_skin {
        None
    } else {
        crate::skin_id_of(layer.as_ref())
    };
    let mut skin_ov = match &args.skin {
        Some(d) => Some(crate::load_skin(std::path::Path::new(d))?),
        None => skin_id
            .as_deref()
            .and_then(|id| load_skin_id(id, layer.as_ref())),
    };
    let layer = match &skin_ov {
        Some(o) => Some(crate::skinned(layer.as_ref(), o)),
        None => layer,
    };
    // 目前的設定（設定檔改了時換掉；計時器裡用它）
    let conf: Rc<RefCell<Option<Layer>>> = Rc::new(RefCell::new(layer.clone()));
    // 單一執行個體（和 Qt 版共用名稱）：已經有一個在執行就叫它打開控制面板、自己結束；換模式重新啟動的等上一個結束
    #[cfg(windows)]
    let server = {
        use crate::single::{Claim, claim};
        let name = args
            .instance
            .clone()
            .or_else(|| args.pipe.is_none().then(|| "lyrics".to_string()));
        let until = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let Some(name) = &name else { break None };
            if args.restarted && std::time::Instant::now() < until {
                // 不交出去：上一個就是自己，等它放開名稱
                match karastella_shell::instance::Server::start(name) {
                    Ok(Some(s)) => break Some(s),
                    Ok(None) => std::thread::sleep(Duration::from_millis(200)),
                    Err(e) => {
                        println!("單一執行個體：照常執行（{e:?}）");
                        break None;
                    }
                }
                continue;
            }
            match claim(name, &[]) {
                Claim::First(s) => break Some(s),
                Claim::HandedOff => {
                    println!("已經有一個桌面歌詞在執行：叫它打開控制面板");
                    return Ok(());
                }
                Claim::Alone(why) => {
                    println!("單一執行個體：照常執行（{why}）");
                    break None;
                }
            }
        }
    };
    // 換模式重新啟動的：上一個還在結束、通道還沒放開時，最多等 5 秒
    let mut started = HubService::start(args.pipe.as_deref());
    if args.restarted {
        let until = std::time::Instant::now() + Duration::from_secs(5);
        while matches!(started, Err(karastella_shell::bridge::Error::Taken))
            && std::time::Instant::now() < until
        {
            std::thread::sleep(Duration::from_millis(200));
            started = HubService::start(args.pipe.as_deref());
        }
    }
    // 通道被其他程式佔用：照常執行（設定、控制面板都能用），提示寫原因、通知一次（lyrics-ui §5；Qt 版同）；
    // 測試給了自己的管道名稱時直接結束
    let (svc, channel_busy) = match started {
        Ok(s) => (Some(s), false),
        Err(karastella_shell::bridge::Error::Taken) if args.pipe.is_none() => {
            println!("通道被其他程式佔用：照常執行，收不到播放器");
            (None, true)
        }
        Err(karastella_shell::bridge::Error::Taken) => {
            return Err("通道被其他程式佔用（測試請用 --pipe）".into());
        }
        Err(e) => return Err(format!("開不了通道：{e:?}").into()),
    };
    // 指定跟哪一個播放器（`[overlay] source`：`auto`＝自動；其他＝那個播放器的 `hello.player`）
    let pinned = pinned_source(layer.as_ref());
    if let Some(p) = &pinned {
        println!("指定來源：{p}");
    }
    if let Some(s) = &svc {
        s.pin(pinned);
    }

    // 擴充外掛：歌詞探索要它能讀的副檔名，所以先建
    crate::ext::install_for(layer.as_ref(), args.dev);
    // 歌詞探索的設定與歌詞資料夾的索引（啟動時建一次；Qt 版在背景建、重新搜尋時重建）
    let mut dopts = crate::song::discovery_from(layer.as_ref());
    if args.config.is_none() {
        // 沒給設定檔（示範）：工作目錄用目前的資料夾（PV-128）
        dopts.workdir = std::env::current_dir().ok();
    }
    // 歌詞資料夾的索引一律在背景建（啟動時、設定改了、「重新搜尋歌詞」）：資料夾很大時視窗照樣馬上出來。
    // 啟動的那一次建好之前先不找歌詞，免得閃一下「找不到」
    let mut index = std::sync::Arc::new(karastella_core::discovery::Index::default());
    let (index_tx, index_rx) = std::sync::mpsc::channel::<(
        karastella_core::discovery::Options,
        karastella_core::discovery::Index,
    )>();
    let build_index = move |nd: karastella_core::discovery::Options| {
        let tx = index_tx.clone();
        std::thread::spawn(move || {
            let t0 = std::time::Instant::now();
            let idx = karastella_core::discovery::Index::build(&nd.folders, &nd.plugin_exts);
            println!(
                "歌詞資料夾 {} 個：索引 {} 個檔（{:.1} 秒）",
                nd.folders.len(),
                idx.len(),
                t0.elapsed().as_secs_f64()
            );
            let _ = tx.send((nd, idx));
        });
    };
    let mut index_ready = dopts.folders.is_empty();
    if !index_ready {
        build_index(dopts.clone());
    }

    if args.overlay {
        crate::overlay_window_next();
    }
    let ui = LyricsView::new()?;
    // 介面語言：選好打包的翻譯，之後的字都照它（換語言要重新啟動，和 Qt 版一樣）
    crate::use_for_tr(&ui);
    println!("介面語言：{}", crate::select_language(layer.as_ref()));
    ui.set_window_title(
        karastella_core::brand::title(
            karastella_core::brand::App::Lyrics,
            crate::codes::language(),
        )
        .into(),
    );
    let timing = Rc::new(Cell::new(Timing::default()));
    let mut host = SlintHost::new(&ui, timing.clone());
    host.restyle(crate::look_for(layer.as_ref()));
    // 時鐘：和外掛送來的時刻同一個（單調時鐘，毫秒）
    let now = karastella_shell::mono_ms;
    let presenter = Rc::new(RefCell::new(Presenter::new(
        host,
        Follower::new(),
        Box::new(now),
    )));
    // 還沒有播放器：和 Qt 版一樣照「沒有播放中的播放器」的顯示（預設空白）
    {
        let v = karastella_view::idle::Rules::from_layer(layer.as_ref()).closed();
        presenter.borrow_mut().show_message(&v.text, v.idle);
    }
    let t_lyric = timing.clone();
    ui.on_lyric_time(move |_| t_lyric.get().at(now()) as f32);
    // 每一格：到了就換頁；播放中記對時誤差（畫面顯示的歌詞時間－（播放器回報的位置推到這一刻－偏移）；歌詞時間＝位置－偏移，和 `Presenter::lyric_time` 同一個方向：寫反了統計會多算兩倍的偏移）
    // 除錯紀錄開著時：實際畫完一格也記（分辨「沒畫」和「畫了沒送上螢幕」）
    if synctrace::on()
        && let Err(e) = ui.window().set_rendering_notifier(move |state, _| {
            if matches!(state, slint::RenderingState::AfterRendering) {
                synctrace::drawn(now());
            }
        })
    {
        println!("追蹤：拿不到繪製通知（{e:?}）");
    }
    let errs: Rc<RefCell<Vec<f64>>> = Rc::default();
    let (p2, tm2, e2) = (presenter.clone(), timing.clone(), errs.clone());
    ui.on_frame(move || {
        let n = now();
        synctrace::changed(n);
        // 別處正借著（計時器的處理裡叫了 show，有的顯示卡會同步畫一格，再借一次會當掉）：跳過這一格
        let Ok(mut p) = p2.try_borrow_mut() else {
            return;
        };
        if p.host.switch_if_due(n) {
            p.page_switched();
        }
        if p.follower.state == State::Play
            && let Some(actual) = p.follower.actual(n)
        {
            e2.borrow_mut()
                .push((tm2.get().at(n) - (actual - p.offset)).abs());
        }
    });
    // 版面（[overlay.layout]）：行距與排法；桌面歌詞模式照錨點、邊距、最大寬度擺視窗、高度跟著內容
    let layout = karastella_view::place::Layout::from_layer(layer.as_ref());
    crate::apply_layout(&ui, &layout);
    let fitconf = Rc::new(RefCell::new((layout, crate::main_font_px(layer.as_ref()))));
    // 拖過的位置與調過的寬度（擺視窗的計時器與按鍵共用）
    let fit: Rc<Cell<crate::Fit>> = Rc::default();
    // 互動模式（lyrics-ui §5）：熱鍵切換；Esc 結束；左鍵拖移
    let interactive = Rc::new(Cell::new(false));
    // 只建一次、整個執行期間用（閉包要 'static 的字）
    let hint: &'static str = Box::leak(
        crate::tc("Lyrics", "", "互動模式：可拖移；按 Esc 或從系統匣結束").into_boxed_str(),
    );
    let hint_click: &'static str = Box::leak(
        crate::tc(
            "Lyrics",
            "",
            "互動模式：可拖移；按一下歌詞後再按 Esc，或從系統匣結束",
        )
        .into_boxed_str(),
    );
    // 閒置多久回到穿透（`[overlay] interactive_timeout_s`，0～600 秒；0＝不自動結束，預設；PV-94）。
    // 到期的時刻：開互動模式與每次操作（拖移、調寬度）時往後延
    // 設定檔改了也跟著（設定畫面的「行為」頁；每秒看一次設定檔時重讀）
    let timeout_ms: Rc<Cell<i64>> = Rc::new(Cell::new(
        overlay_int(layer.as_ref(), "interactive_timeout_s").map_or(0, |s| s.clamp(0, 600)) * 1000,
    ));
    let idle_until: Rc<Cell<Option<f64>>> = Rc::default();
    let touch = {
        let (idle, tmo) = (idle_until.clone(), timeout_ms.clone());
        move || {
            if tmo.get() > 0 {
                idle.set(Some(now() + tmo.get() as f64));
            }
        }
    };
    {
        let touch_k = touch.clone();
        let (w, on) = (ui.as_weak(), interactive.clone());
        let esc: slint::SharedString = slint::platform::Key::Escape.into();
        let (left, right): (slint::SharedString, slint::SharedString) = (
            slint::platform::Key::LeftArrow.into(),
            slint::platform::Key::RightArrow.into(),
        );
        let fit_k = fit.clone();
        let fitconf_k = fitconf.clone();
        ui.on_key(move |t, ctrl, _repeat| {
            if on.get() && ctrl && (t == left || t == right) {
                touch_k();
                if let Some(ui) = w.upgrade() {
                    let mon = fitconf_k.borrow().0.monitor.clone();
                    crate::step_overlay_width(
                        &ui,
                        &fit_k,
                        if t == left { -1 } else { 1 },
                        mon.as_deref(),
                    );
                }
                return true;
            }
            if t == esc && on.get() {
                on.set(false);
                if let Some(ui) = w.upgrade() {
                    crate::set_interactive(&ui, false, hint);
                }
                println!("互動模式：關（Esc）");
                return true;
            }
            false
        });
        let w = ui.as_weak();
        let touch_r = touch.clone();
        ui.on_resize_requested(move |_left| touch_r());
        let touch_r = touch.clone();
        ui.on_resize_moved(move |left, dx| {
            touch_r();
            if let Some(ui) = w.upgrade() {
                crate::resize_by(&ui, left, dx);
            }
        });
        let w = ui.as_weak();
        let touch_d = touch.clone();
        ui.on_drag_requested(touch_d);
        // 本體的右鍵選單（L2）：視窗樣式一直都能按，透明 KTV 是互動模式中
        ui.set_body_menu(!args.overlay);
        let touch_m = touch.clone();
        ui.on_menu_requested(move || {
            touch_m();
            push_command("body.menu".to_string());
        });
        // 互動模式右上角的時間微調：按鈕放進指令佇列，和系統匣、熱鍵同一個分派
        let touch_n = touch.clone();
        ui.on_nudge(move |a| {
            touch_n();
            push_command(format!("nudge:{a}"));
        });
        let touch_d = touch.clone();
        ui.on_drag_moved(move |dx, dy| {
            touch_d();
            if let Some(ui) = w.upgrade() {
                crate::drag_by(&ui, dx, dy);
            }
        });
    }
    let mut hotkeys = None;
    let mut hotkey_have: [Option<String>; crate::HOTKEY_COUNT] = Default::default();
    let hotkeys_failed = crate::apply_hotkeys(
        &mut hotkeys,
        &mut hotkey_have,
        crate::hotkey_mapping(layer.as_ref()),
    );
    if !args.overlay {
        // 視窗樣式按關閉＝隱藏，不是結束（overlay-design §1）：和系統匣的「顯示桌面歌詞」同一條路，勾與設定一起跟著變
        ui.window().on_close_requested(|| {
            push_command("lyrics.visible".to_string());
            slint::CloseRequestResponse::KeepWindowShown
        });
    }
    // `[overlay] visible`（啟動時顯不顯示；先讀起來，下面的計時器會拿走設定）
    let start_visible = overlay_bool(layer.as_ref(), "visible").unwrap_or(true);
    let start_solid = !overlay_bool(layer.as_ref(), "click_through").unwrap_or(true);
    // 測試用：到了時刻把要模擬的熱鍵排進去（送事件的那一格交給熱鍵執行緒；只對註冊過的有效）
    let _cmds: Vec<slint::Timer> = args
        .commands
        .iter()
        .map(|(name, ms)| {
            let t = slint::Timer::default();
            let name = name.clone();
            t.start(
                slint::TimerMode::SingleShot,
                Duration::from_millis(*ms),
                move || {
                    COMMANDS.with(|q| q.borrow_mut().push(name.clone()));
                },
            );
            t
        })
        .collect();
    let _sims: Vec<slint::Timer> = args
        .simulate
        .iter()
        .filter(|_| hotkeys.is_some())
        .filter_map(|(name, ms)| {
            let id = crate::HOTKEY_NAMES.iter().position(|n| n == name)? as i32;
            let t = slint::Timer::default();
            t.start(
                slint::TimerMode::SingleShot,
                Duration::from_millis(*ms),
                move || {
                    SIMULATE.with(|q| q.borrow_mut().push(id));
                },
            );
            Some(t)
        })
        .collect();
    let _fit = args
        .overlay
        .then(|| crate::keep_fitted(&ui, fitconf.clone(), fit.clone(), save.clone()));
    // 視窗樣式：照螢幕記住的位置與大小擺、移動或縮放後寫回介面狀態檔
    let _win = (!args.overlay)
        .then(|| crate::keep_window_placed(&ui, cfg_win.clone(), fitconf.clone(), save.clone()));

    // 作用來源的播放器名稱（偏移照它）與曲目；沒有歌詞時顯示什麼照設定（karastella-view::idle）
    let players: Rc<RefCell<Vec<karastella_core::bridge::hub::SourceInfo>>> = Rc::default();
    let tr = |s: &str| crate::tc("Lyrics", "", s);
    let cfg_path = args.config.clone();
    let mut last_cfg_check = now();
    // 目前這首：（曲目, 曲長, 播放器）、曲名（收成一行）、有沒有歌詞、停止了沒、「找不到歌詞」閃到什麼時候
    let mut current: Option<(
        karastella_core::discovery::Song,
        Option<u64>,
        Option<String>,
    )> = None;
    let mut title = String::new();
    let mut has_lyrics = false;
    let mut song_status = SongStatus::default();
    let mut reloaded_at: Option<f64> = None;
    let mut stopped = false;
    let mut flash_until: Option<f64> = None;
    // 本首微調（熱鍵 ±10 ms、系統匣 ±10／±100 ms、互動模式右上角 ±50 ms；換曲歸零，記住這首的照記住的——）
    let mut adjust: i64 = 0;
    let mut nudge = crate::nudge::Nudge::default();
    let mut nudge_remembered = false;
    // 系統匣（lyrics-ui §9.3 的 L1）：建不了時照常跑（熱鍵、互動模式照用）
    // 點系統匣圖示做什麼：設定改了時跟著換
    let clicks_of = |l: Option<&Layer>| {
        use crate::tray::Click;
        (
            Click::from_key(
                overlay_str(l, "tray_left_click").as_deref(),
                Click::ToggleVisible,
            ),
            Click::from_key(overlay_str(l, "tray_double_click").as_deref(), Click::Panel),
        )
    };
    let mut shown_clicks = clicks_of(layer.as_ref());
    let mut tray = if args.tray {
        match crate::tray::Tray::new(args.overlay, shown_clicks.0, shown_clicks.1) {
            Ok(t) => {
                println!("系統匣：好了（{:?}）", t.rect());
                Some(t)
            }
            Err(e) => {
                println!("系統匣：建不了（{e}）");
                None
            }
        }
    } else {
        None
    };
    // 設定、控制面板的深淺色照共用的外觀設定（[general] appearance；在 Studio 選項「外觀」改，lyrics-ui §2）
    crate::look::set(appearance_of(layer.as_ref()));
    if crate::look::current() != 0 {
        crate::look::apply(ui.window());
    }
    // 控制面板（lyrics-ui §4）：沒有系統匣時自動打開；有系統匣時從「顯示控制面板」打開
    let mut panel: Option<crate::panel::Panel> = None;
    // 設定畫面（lyrics-ui §3）：第一次打開時建立，之後重新顯示
    let mut settings_win: Option<crate::settings_ui::SettingsUi> = None;
    // 設定畫面上次看到是不是開著、桌面歌詞是不是為了它才露出來的
    let (mut setting_seen, mut shown_for_setting) = (false, false);
    if tray.is_none() {
        match crate::panel::Panel::new(args.overlay) {
            Ok(mut pn) => {
                pn.auto_opened = true;
                pn.show();
                println!("控制面板：沒有系統匣，自動打開");
                panel = Some(pn);
            }
            Err(e) => println!("控制面板：建不了（{e}）"),
        }
    }
    // 字級（`[overlay] font_scale`；系統匣的放大、縮小、重設；Qt 版 `set_scale`）。改了的下一格才套用（套用時要改設定）
    let mut scale = (crate::look_for(layer.as_ref()).scale_percent.round() as i64)
        .clamp(crate::tray::SCALE_MIN, crate::tray::SCALE_MAX);
    if let Some(t) = &tray {
        t.set_scale(scale);
        t.set_visible(start_visible);
    }
    // 系統匣改的 [overlay] 設定（字級、顯示翻譯、讀音顯示）：下一格才套用（套用時要改設定）
    let mut pending: Vec<(&'static str, karastella_core::settings::Value)> = Vec::new();
    // 系統匣上的勾跟著目前的設定（設定檔改了也跟著）
    let mut shown_marks: Option<(bool, String, i64)> = None;
    let mut last_status = now();
    let mut menu_ticks: u32 = 0;
    let overlay_mode = args.overlay;
    // 歌詞檔改了就重讀（Qt 版用檔案系統通知＋300 ms 去抖動；這裡每秒重找一次、指紋變了才重建，PV-131）
    let mut sig: Option<u64> = None;
    let mut slow_tries = 0;
    // 背景讀歌詞：序號＝最新一次「讀這首」；每秒的重找同時只跑一件
    let (lyr_tx, lyr_rx) = std::sync::mpsc::channel::<LyricsDone>();
    let mut lyr_seq: u64 = 0;
    let mut check_busy = false;
    // 「讀這首」還沒回來時不重找（不然第一次重找會把剛讀的再讀一次）
    let mut load_busy = false;
    let lyr_cfg: Option<std::path::PathBuf> = cfg_open.as_ref().map(|c| c.path().to_path_buf());
    let mut last_check = now();
    // 系統匣改了「這首的…」、樣式包等之後要重建這首的顯示（下一格做）
    let mut want_reload = false;
    // 設定裡新的字型資料夾在背景掃好了
    let fonts_ready = Rc::new(Cell::new(false));
    // 動態子選單（樣式包、螢幕、來源播放器）多久照目前的狀態換一次；「這首的…」的勾照哪一首
    let mut last_dyn = 0.0_f64;
    let mut pref_key: Option<serde_json::Map<String, serde_json::Value>> = None;
    let mut active_conn: Option<karastella_core::bridge::hub::ConnId> = None;
    // 「改選歌詞…」的小視窗與它列出的候選（照順序）
    let mut chooser: Option<(
        crate::ChooseLyrics,
        Vec<karastella_core::discovery::Candidate>,
    )> = None;
    // 畫面上這一份歌詞是哪個候選（「在編輯器開啟目前歌詞」）
    let mut shown_cand: Option<karastella_core::discovery::Candidate> = None;
    // 測試（給了自己的管道名稱）時不送訊息給 Studio、不啟動它（你自己的 Studio 可能正開著）
    let cross_app = args.pipe.is_none();
    crate::NO_SHELL_OPEN.store(!cross_app, std::sync::atomic::Ordering::Relaxed);
    let mut shown_has_lyrics: Option<bool> = None;
    // 換模式的重新啟動已經開始（不再開第二個）
    let mut restarting = false;
    // 介面語言：現在用的，改了就問一次要不要重新啟動
    let mut asked_lang = crate::codes::language();
    // 記錄檔（工作目錄的 logs/lyrics.log；[logging] lyrics 關掉時不寫）
    let mut logger = crate::logs::Logger::default();
    // 掃描時的診斷只記一次
    let mut plugin_scan_logged = false;
    logger.configure(conf.borrow().as_ref());
    let log_problem: Rc<std::cell::RefCell<Option<String>>> = Rc::default();
    let lp = log_problem.clone();
    logger.on_failed(move |d| *lp.borrow_mut() = Some(d.to_string()));
    let mut told = Told::default();
    let mut startup = startup_notices(layer.as_ref(), cfg_open.as_deref(), corrupt);
    if channel_busy {
        startup.push((
            "ipc.pipe_busy",
            crate::tc("Lyrics", "", "無法接收播放器資訊：通道被其他程式佔用。"),
        ));
    }
    crate::log_hotkeys(&mut logger, &hotkeys_failed);
    let mut tell_hotkeys = !hotkeys_failed.is_empty();
    // 第一次啟動的說明（lyrics-ui §7）：哪一版都還沒顯示過才自動打開；測試（給了自己的管道名稱）時不自動打開
    let mut welcome_win: Option<crate::welcome::Welcome> = None;
    // 關於（系統匣「關於 {lyrics}」）：第一次按才建
    let mut about_win: Option<crate::LyricsAboutWindow> = None;
    if cross_app
        && cfg_menu
            .as_deref()
            .is_some_and(|cd| !crate::welcome::shown_before(cd))
    {
        push_command("lyrics.welcome".to_string());
    }
    // 外掛送來的錯誤與警告（設定的播放器頁；每個播放器最多 100 筆，Qt 版 adapter_errors）與被拒絕的外掛（版本不符）
    let mut adapter_errors: std::collections::BTreeMap<
        String,
        std::collections::VecDeque<[String; 4]>,
    > = std::collections::BTreeMap::new();
    // 這次連過、現在沒連著的播放器：為什麼（設定的播放器頁；lyrics-ui §3.1）
    let mut gone: std::collections::BTreeMap<String, &'static str> =
        std::collections::BTreeMap::new();
    // 協定版本不符、現在還沒連上的播放器 → 外掛太舊（false＝桌面歌詞太舊）；被拒絕的連線不在來源清單裡
    let mut rejected: std::collections::BTreeMap<String, bool> = std::collections::BTreeMap::new();
    // 系統匣與控制面板共用：來源播放器的清單、這首的（漢字當作, 間奏門檻, 改選歌詞能不能點）
    let mut shared_src: Vec<crate::tray::DynItem> = Vec::new();
    let mut song_marks: (String, Option<i64>, bool) = ("auto".to_string(), None, false);
    // 目前套用的樣式包（id, 檔案的狀態）：讀過的、上一秒看到的
    let mut skin_check = now();
    let mut skin_loaded: Option<(String, u64)> = None;
    let mut skin_last: Option<(String, u64)> = None;
    // 系統匣多久看一次還在不在、互動模式從什麼時候開始、記住的螢幕是不是不在
    let want_tray = args.tray;
    let mut tray_check = now();
    let mut interactive_at: Option<f64> = None;
    let mut screen_lost = false;
    // 播放器斷線前播的那一首
    let mut gone_song: Option<karastella_core::discovery::Song> = None;
    let mut contrast_now = crate::contrast_on(conf.borrow().as_ref());
    let mut contrast_check = now();
    let weak_ui = ui.as_weak();
    let feed = slint::Timer::default();
    let p3 = presenter.clone();
    let last_print = Cell::new(now());
    feed.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(15),
        move || {
            let n = now();
            // 整個處理期間都借著 presenter。處理裡會同步回頭借它的只有顯示視窗時立刻畫的那一格
            // （`on_frame`，用 try_borrow_mut、這一格跳過）；系統匣、控制面板、設定畫面都不碰 presenter。
            // 之後在這裡加會同步碰 presenter 的呼叫前，先把借用縮到真的要用的那幾行。
            let mut p = p3.borrow_mut();
            // Studio 或第二次啟動送來的要求（Qt 版 app.py 的 Listener）
            #[cfg(windows)]
            for m in server.iter().flat_map(|s| s.take()) {
                use karastella_shell::instance::Message;
                println!("收到要求：{m:?}");
                match m {
                    Message::Activate => push_command("lyrics.panel".to_string()),
                    Message::OpenSettings(page) => {
                        push_command("lyrics.settings".to_string());
                        if let Some(name) = page.as_deref().and_then(crate::settings_ui::page_named) {
                            push_command(format!("settings.page:{name}"));
                        }
                    }
                    // 設定檔本身每秒都在看；這首記住的設定與工作目錄改了要重讀這首
                    Message::SettingsChanged(_) => want_reload = true,
                    _ => {}
                }
            }
            // 新的字型資料夾掃好了：照新的字型重排
            if fonts_ready.take() {
                p.host.restyle(crate::look_for(conf.borrow().as_ref()));
                p.refresh();
            }
            // 系統匣改的設定：改記憶體裡的設定、重排、寫回設定資料夾；顯示翻譯與讀音顯示要重建這首的顯示
            let mut reload_display = false;
            // 高對比跟著系統：執行中開關系統的高對比主題，每秒看一次
            if n - contrast_check >= 1000.0 {
                contrast_check = n;
                let now_on = crate::contrast_on(conf.borrow().as_ref());
                if now_on != contrast_now {
                    contrast_now = now_on;
                    println!("高對比：{}", if now_on { "開" } else { "關" });
                    p.host.restyle(crate::look_for(conf.borrow().as_ref()));
                    p.refresh();
                    reload_display = current.is_some() && !stopped;
                }
            }
            if want_reload {
                want_reload = false;
                reload_display = current.is_some() && !stopped;
            }
            if !pending.is_empty() {
                let changes = std::mem::take(&mut pending);
                let mut c = conf.borrow_mut();
                let mut l = c.clone().unwrap_or_default();
                for (k, v) in &changes {
                    set_overlay_key(&mut l, k, v.clone());
                }
                crate::fontlibrary::choose(Some(&l), {
                    let fonts_ready = fonts_ready.clone();
                    move || fonts_ready.set(true)
                });
                p.host.restyle(crate::look_for(Some(&l)));
                p.refresh();
                fitconf.borrow_mut().1 = crate::main_font_px(Some(&l));
                *c = Some(l);
                if changes.iter().any(|(k, _)| *k != "font_scale") {
                    reload_display = current.is_some() && !stopped;
                }
                let chs: Vec<_> = changes
                    .iter()
                    .map(|(k, v)| {
                        karastella_core::settings::edit::Change::set(&["overlay", k], v.clone())
                    })
                    .collect();
                // 設定視窗開著時進它的草稿（取消時一起還原；lyrics-ui §1），不然寫進設定檔
                if settings_win.as_ref().is_some_and(|sw| sw.absorb(&chs)) {
                    println!("設定：系統匣的改動進了設定視窗的草稿");
                } else if let Some(cd) = &cfg_menu
                    && let Err(e) = karastella_core::settings::store::save(cd, &chs)
                {
                    println!("只在這次執行有效：設定檔不能寫（{e:?}）");
                    UNSAVED.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                for (k, v) in &changes {
                    match v {
                        karastella_core::settings::Value::Int(pct) if *k == "font_scale" => {
                            println!("字級：{pct}%");
                        }
                        _ => println!("設定 {k}：{v:?}"),
                    }
                }
            }
            // 樣式包的檔改了就重新載入（lyrics-ui §3.6）：每秒看一次檔名、大小與時間，停下來了（和上一秒一樣）才讀；
            // 驗證不過時保留上一個可用的，原因由下面的提示寫出來
            if n - skin_check >= 1000.0 {
                skin_check = n;
                let seen = skin_id
                    .as_deref()
                    .filter(|id| !fixed_skin && !id.starts_with("builtin:"))
                    .map(|id| (id.to_string(), crate::skin_stamp(id, conf.borrow().as_ref())));
                if seen.as_ref().map(|s| &s.0) != skin_loaded.as_ref().map(|s| &s.0) {
                    // 剛換成這一個（或換成內建的）：那時已經讀過
                    skin_loaded = seen.clone();
                } else if seen == skin_last && seen != skin_loaded {
                    skin_loaded = seen.clone();
                    let got = skin_id
                        .as_deref()
                        .and_then(|id| load_skin_id(id, conf.borrow().as_ref()));
                    if let Some(o) = got {
                        println!("樣式包改了：重新載入");
                        skin_ov = Some(o);
                        // 下面照新的樣式包重新套用整份設定
                        config_bytes.clear();
                        last_cfg_check = 0.0;
                    }
                }
                skin_last = seen;
            }
            // 設定檔改了就套用（和 Qt 版一樣即時）：每秒看一次內容；外觀、版面、沒有歌詞時的樣子、指定來源、
            // 這首的顯示（重建）、熱鍵、歌詞探索（背景重建索引）都照新的（PV-132）
            // 設定視窗的草稿：改了馬上套用「設定檔 ⊕ 草稿」，不等一秒；確定、取消後照設定檔
            let draft_moved = settings_win.as_ref().is_some_and(|sw| sw.take_changed());
            if (n - last_cfg_check >= 1000.0 || draft_moved)
                && let Some(c) = &cfg_path
            {
                last_cfg_check = n;
                let got = match settings_win.as_ref().and_then(|sw| sw.effective()) {
                    Some(b) => Ok(b),
                    None => karastella_core::sandbox::read_any(std::path::Path::new(c), 1 << 20),
                };
                if let Ok(bytes) = got
                    && bytes != config_bytes
                {
                    config_bytes = bytes;
                    let mut l = parse_config(&config_bytes);
                    if !fixed_skin {
                        let id = crate::skin_id_of(Some(&l));
                        if id != skin_id {
                            crate::fontlibrary::set_skin(Vec::new());
                            skin_ov = id.as_deref().and_then(|x| load_skin_id(x, Some(&l)));
                            println!("設定：樣式包換成 {}", id.as_deref().unwrap_or("（不用）"));
                            skin_id = id;
                        }
                    }
                    if let Some(o) = &skin_ov {
                        l = crate::skinned(Some(&l), o);
                    }
                    crate::fontlibrary::choose(Some(&l), {
                    let fonts_ready = fonts_ready.clone();
                    move || fonts_ready.set(true)
                });
                    p.host.restyle(crate::look_for(Some(&l)));
                    let lay = karastella_view::place::Layout::from_layer(Some(&l));
                    if let Some(ui) = weak_ui.upgrade() {
                        crate::apply_layout(&ui, &lay);
                        let solid = !overlay_bool(Some(&l), "click_through").unwrap_or(true);
                        if overlay_mode && solid != crate::solid() {
                            println!("滑鼠穿透：{}", if solid { "關" } else { "開" });
                            crate::set_solid(&ui, solid, interactive.get());
                        }
                    }
                    *fitconf.borrow_mut() = (lay, crate::main_font_px(Some(&l)));
                    if let Some(s) = &svc {
                        s.pin(pinned_source(Some(&l)));
                    }
                    timeout_ms.set(
                        overlay_int(Some(&l), "interactive_timeout_s")
                            .map_or(0, |s| s.clamp(0, 600))
                            * 1000,
                    );
                    logger.configure(Some(&l));
                    let failed = crate::apply_hotkeys(
                        &mut hotkeys,
                        &mut hotkey_have,
                        crate::hotkey_mapping(Some(&l)),
                    );
                    crate::log_hotkeys(&mut logger, &failed);
                    // 設定的熱鍵頁開著：錄好就顯示註冊的結果
                    if let Some(sw) = &settings_win {
                        sw.refresh_states();
                    }
                    // 歌詞探索的設定變了：背景重建索引（這段期間照舊的找）
                    let mut nd = crate::song::discovery_from(Some(&l));
                    if nd.workdir.is_none() {
                        nd.workdir.clone_from(&dopts.workdir);
                    }
                    if nd != dopts {
                        build_index(nd);
                    }
                    let look = appearance_of(Some(&l));
                    *conf.borrow_mut() = Some(l);
                    if look != crate::look::current()
                        && let Some(ui) = weak_ui.upgrade()
                    {
                        crate::look::set(look);
                        crate::look::apply(ui.window());
                        println!("外觀：{}", crate::look::name());
                    }
                    reload_display = current.is_some() && !stopped;
                    println!("設定檔改了：已套用");
                }
                // 換模式（設定畫面按了確定、或從別處改了設定檔）：Rust 版的模式在建視窗前決定，重新啟動。
                // 草稿裡的不算（按確定之後設定檔的內容和草稿一樣、上面不會再「改了」，所以這裡每秒另外看一次）
                let drafting = settings_win
                    .as_ref()
                    .is_some_and(|sw| sw.effective().is_some());
                let mode_ktv = karastella_view::look::look(
                    conf.borrow().as_ref().and_then(|l| l.get(&["overlay"])),
                )
                .ktv;
                if !drafting && !restarting && mode_ktv.is_some_and(|k| k != overlay_mode) {
                    restarting = true;
                    match restart_self() {
                        Ok(()) => {
                            println!("模式：設定改了，重新啟動");
                            let _ = slint::quit_event_loop();
                        }
                        Err(e) => println!("模式：換不了（{e}）"),
                    }
                }
                // 介面語言改了（這裡或 Studio 改的）：重新啟動後生效，問要不要現在重新啟動（Qt 版 check_language）
                let lang = crate::language_of(conf.borrow().as_ref());
                if !drafting && !restarting && lang != asked_lang {
                    asked_lang = lang;
                    // 等這一輪做完再問：對話框開著時歌詞照樣走
                    slint::Timer::single_shot(std::time::Duration::ZERO, || {
                        let tr = |s: &str| crate::tc("Lyrics", "", s);
                        if crate::shell::confirm(
                            &tr("介面語言"),
                            &tr("介面語言已變更，重新啟動桌面歌詞後生效。要立即重新啟動嗎？"),
                            &tr("現在重新啟動(&R)"),
                        ) {
                            match restart_self() {
                                Ok(()) => {
                                    let _ = slint::quit_event_loop();
                                }
                                Err(e) => println!("重新啟動不了：{e}"),
                            }
                        }
                    });
                }
            }
            if let Ok((nd, idx)) = index_rx.try_recv() {
                println!(
                    "歌詞探索的索引{}：{} 個檔",
                    if index_ready { "重建了" } else { "好了" },
                    idx.len()
                );
                dopts = nd;
                index = std::sync::Arc::new(idx);
                index_ready = true;
                // 新的索引照這首重找一次（設定改了、「重新搜尋歌詞」）；「改選歌詞…」能不能點也重算
                reload_display = current.is_some() && !stopped;
                pref_key = None;
            }
            let conf_b = conf.borrow();
            let layer = conf_b.as_ref();
            let rules = karastella_view::idle::Rules::from_layer(layer);
            // 背景讀完的歌詞：序號不是最新的丟掉（換曲很快時）
            while let Ok((seq, job, got)) = lyr_rx.try_recv() {
                if matches!(job, LyricsJob::Check { .. }) {
                    check_busy = false;
                }
                if matches!(job, LyricsJob::Load { .. }) && seq == lyr_seq {
                    load_busy = false;
                }
                let Some(cur) = current.as_ref().filter(|_| seq == lyr_seq) else {
                    continue;
                };
                match (job, got) {
                    (LyricsJob::Load { flash }, Got::Loaded(r)) => match r {
                        Ok((l, s, c)) => {
                            log_loaded(&mut logger, &l);
                            song_status = SongStatus::ready(&l, &c);
                            reloaded_at = None;
                            shown_cand = Some(c);
                            show_loaded(&mut p, l.display);
                            p.set_offset(total_offset(layer, cur.2.as_deref(), adjust) as f64);
                            p.refresh();
                            (has_lyrics, flash_until, sig) = (true, None, Some(s));
                        }
                        Err(why) => {
                            println!("{why}");
                            if why.not_found() {
                                logger.event(
                                    karastella_core::diag::Severity::Info,
                                    "overlay.lyrics_not_found",
                                    &why.detail,
                                    &[],
                                );
                            } else {
                                logger.event(
                                    karastella_core::diag::Severity::Warning,
                                    &why.code,
                                    "cannot read the lyrics",
                                    &[("cause", &why.detail)],
                                );
                            }
                            song_status = SongStatus {
                                no_filename: !crate::song::has_local_name(&cur.0),
                                note: why.chosen_missing.then(chosen_missing_note),
                                failure: Some(why),
                                ..SongStatus::default()
                            };
                            let t = karastella_view::idle::one_line(
                                cur.0.title.as_deref().unwrap_or(""),
                            );
                            let v = rules.no_lyrics(&t, flash, &tr);
                            p.show_message(&v.text, v.idle);
                            (has_lyrics, flash_until, sig) =
                                (false, v.flash_ms.map(|ms| n + ms as f64), None);
                        }
                    },
                    (LyricsJob::Check { .. }, Got::Checked(Some((s, r, c)))) if !stopped => {
                        // 讀得太久（多半是電腦正忙）：下一秒再試（PV-573）
                        let slow = crate::songlyrics::try_again(&r, &mut slow_tries);
                        sig = (!slow).then_some(s);
                        match r {
                            Err(_) if slow => {}
                            Ok(l) => {
                                log_loaded(&mut logger, &l);
                                song_status = SongStatus::ready(&l, &c);
                                reloaded_at = Some(n);
                                shown_cand = Some(c);
                                has_lyrics = true;
                                flash_until = None;
                                show_loaded(&mut p, l.display);
                                p.set_offset(total_offset(layer, cur.2.as_deref(), adjust) as f64);
                                p.refresh();
                                println!("歌詞改了：已重新載入");
                            }
                            // 再試過還是讀不了，本來就沒有歌詞可以留著：狀態照實寫讀不了
                            Err(why) if !has_lyrics => {
                                println!("{why}");
                                song_status.failure = Some(why);
                            }
                            Err(why) => {
                                println!("歌詞改了但讀不了（{why}）：保留原本的");
                                logger.event(
                                    karastella_core::diag::Severity::Warning,
                                    "overlay.reload_failed",
                                    "reload failed; keeping the old lyrics",
                                    &[("cause", &why.code)],
                                );
                                song_status.note = Some(crate::tf(
                                    "Lyrics",
                                    "重新載入失敗，保留原本的歌詞：{0}",
                                    &[&why.text()],
                                ));
                            }
                        }
                    }
                    _ => {}
                }
            }
            // 擴充外掛的事件（掃描、載入失敗、連續出錯被暫停）寫進記錄檔
            for d in crate::ext::take_diagnostics(!std::mem::replace(&mut plugin_scan_logged, true))
            {
                println!("外掛：{} {}", d.code, d.message);
                logger.write(&d);
                if d.code == "plugin.suspended" {
                    let name = match d.args.get("plugin") {
                        Some(karastella_core::diag::ArgValue::Str(s)) => s.clone(),
                        _ => String::new(),
                    };
                    let text = crate::tc("Lyrics", "", "擴充外掛〈{0}〉連續發生錯誤，本次執行期間暫停使用。您可以到 Studio 的「工具 ▸ 擴充外掛…」停用或重試。")
                        .replace("{0}", &crate::tray::isolate(&crate::codes::plugin_name(&name)));
                    told.once(tray.as_ref(), &format!("plugin.suspended.{name}"), &text);
                }
            }
            // 啟動時有熱鍵註冊不了（被別的程式用掉）：通知一次；哪幾個寫在記錄檔與設定的熱鍵頁
            if std::mem::take(&mut tell_hotkeys) {
                let why = "部分熱鍵無法註冊（已被其他程式佔用或無法使用）。詳細資料請參閱「設定 ▸ 熱鍵」。";
                let text = crate::tc("Lyrics", "", why);
                told.once(tray.as_ref(), "overlay.hotkey_failed", &text);
            }
            // 啟動時要處理的、字型沒裝、缺字、樣式包用不了：記錄＋通知一次（Qt 版 startup_notices、_apply_fonts、_flush_skin_notes）
            {
                use karastella_core::diag::{ArgValue, Severity};
                let mut tell = |sev: Severity, code: &str, key: &str, args: &[(&str, &str)], text: Option<String>| {
                    if told.0.contains(key) {
                        return;
                    }
                    logger.event(sev, code, code, args);
                    let shown = text.unwrap_or_else(|| {
                        let a = args
                            .iter()
                            .map(|(k, v)| ((*k).to_string(), ArgValue::Str((*v).to_string())))
                            .collect();
                        crate::codes::code_text(code, &a)
                    });
                    told.once(tray.as_ref(), key, &shown);
                };
                if let Some(d) = log_problem.borrow_mut().take() {
                    let text = crate::tf("Lyrics", "無法寫入記錄檔：{0}", &[&d]);
                    startup.push(("log.write_failed", text));
                }
                if UNSAVED.swap(false, std::sync::atomic::Ordering::Relaxed) {
                    startup.push((
                        "settings.not_writable",
                        crate::tc(
                            "Lyrics",
                            "",
                            "無法寫入設定檔：設定僅在本次執行期間有效。",
                        ),
                    ));
                }
                for (key, text) in startup.drain(..) {
                    let sev = if matches!(key, "settings.corrupt" | "ipc.pipe_busy") {
                        Severity::Error
                    } else {
                        Severity::Warning
                    };
                    tell(sev, key, key, &[], Some(text));
                }
                if let Some((_, font)) = p.host.fonts.missing_fonts.first() {
                    let font = font.clone();
                    tell(
                        Severity::Warning,
                        "overlay.font_missing",
                        "overlay.font_missing",
                        &[("font", &font)],
                        None,
                    );
                }
                let found = std::mem::take(&mut p.host.glyph_missing);
                if !found.is_empty()
                    && let Some(sw) = &settings_win
                {
                    sw.refresh_states();
                }
                for (code, list) in found {
                    tell(
                        Severity::Warning,
                        "overlay.glyph_missing",
                        &format!("overlay.glyph_missing.{code}"),
                        &[("script", code), ("font", &list.join(", "))],
                        None,
                    );
                }
                let skins = crate::songlyrics::SKIN_PROBLEMS
                    .lock()
                    .map(|mut v| std::mem::take(&mut *v))
                    .unwrap_or_default();
                for (code, id, detail) in skins {
                    tell(
                        Severity::Warning,
                        code,
                        &format!("{code}.{id}"),
                        &[("skin", &id), ("reason", &detail)],
                        None,
                    );
                }
            }
            // 換曲、停止後再播放、設定改了：在背景讀這首的歌詞（找不到時照設定顯示）
            let mut request = |cur: &(
                karastella_core::discovery::Song,
                Option<u64>,
                Option<String>,
            ),
                               flash: bool| {
                // 索引好了會再叫一次（上面的 reload_display）
                if !index_ready {
                    return;
                }
                lyr_seq += 1;
                load_busy = true;
                slow_tries = 0;
                spawn_lyrics(
                    lyr_tx.clone(),
                    lyr_seq,
                    LyricsJob::Load { flash },
                    cur.0.clone(),
                    cur.1,
                    layer.cloned(),
                    dopts.clone(),
                    crate::lyric_index::IndexFrom::This(index.clone()),
                    lyr_cfg.clone(),
                );
            };
            if reload_display && let Some(cur) = &current {
                request(cur, false);
            }
            for e in svc.iter().flat_map(HubService::events) {
                match e {
                    Event::Sources(list) => {
                        // 更新過、連上了的不再說版本不符
                        rejected.retain(|p, _| list.iter().all(|s| s.player != *p));
                        let empty = list.is_empty();
                        *players.borrow_mut() = list;
                        if empty {
                            // 沒有播放中的播放器（播放器關掉了、斷線）；記住是哪一首：重連後還是同一首時保留微調（offset-nudge §4.3）
                            if let Some(c) = current.take() {
                                gone_song = Some(c.0);
                            }
                            has_lyrics = false;
                            p.follower = Follower::new();
                            let v = rules.closed();
                            p.show_message(&v.text, v.idle);
                            println!("沒有播放中的播放器");
                        }
                    }
                    Event::NowPlaying {
                        conn,
                        path,
                        subsong,
                        title: t,
                        artist,
                        duration_ms,
                        same_track,
                        ..
                    } => {
                        // 重連後的重送：手上還是同一首才略過（Qt 版 app.py 同一個條件；播放器斷線那一下已清掉目前的歌）
                        if same_track
                            && current
                                .as_ref()
                                .is_some_and(|c| c.0.path == path && c.0.subsong == subsong)
                        {
                            continue;
                        }
                        let player = players
                            .borrow()
                            .iter()
                            .find(|s| s.conn == conn)
                            .map(|s| s.player.clone());
                        title = karastella_view::idle::one_line(t.as_deref().unwrap_or(""));
                        println!(
                            "換曲（{}）：{}",
                            player.as_deref().unwrap_or("?"),
                            if title.is_empty() {
                                "（沒有曲名）"
                            } else {
                                &title
                            }
                        );
                        let s = p.follower.track(n);
                        synctrace::sync(n, Some(&s));
                        p.apply(Some(s));
                        // 找的途中：淡色顯示曲名
                        let v = rules.waiting(&title);
                        p.show_message(&v.text, v.idle);
                        let cur = (
                            karastella_core::discovery::Song {
                                path,
                                subsong,
                                artist,
                                title: t,
                            },
                            duration_ms,
                            player,
                        );
                        // 換曲：微調歸零；這首記過微調時用記住的。還是同一首（單曲重複、重播）時保留（PV-480）
                        let before = gone_song.take();
                        let before = current.as_ref().map(|c| &c.0).or(before.as_ref());
                        let same_song = before.is_some_and(|s| {
                            s.path.is_some()
                                && s.path == cur.0.path
                                && s.subsong == cur.0.subsong
                        });
                        let remembered = cfg_menu
                            .as_ref()
                            .and_then(|cd| song_record(cd, &cur.0))
                            .and_then(|r| r.get("nudge_ms").and_then(serde_json::Value::as_i64));
                        if !same_song {
                            adjust = remembered.unwrap_or(0);
                        }
                        nudge_remembered = remembered.is_some();
                        nudge.reset();
                        if let Some(t) = &tray {
                            t.set_song_nudge(nudge_remembered);
                        }
                        println!("換曲的微調：{adjust:+} ms（記住這首：{nudge_remembered}）");
                        (has_lyrics, flash_until, sig) = (false, None, None);
                        song_status = SongStatus {
                            loading: true,
                            ..SongStatus::default()
                        };
                        request(&cur, true);
                        current = Some(cur);
                        stopped = false;
                    }
                    Event::State { state, .. } => {
                        let s = p.follower.set_state(state_of(state), n);
                        synctrace::sync(n, s.as_ref());
                        p.apply(s);
                        if state == PlayState::Stop {
                            stopped = true;
                            let v = rules.stopped(&title);
                            p.show_message(&v.text, v.idle);
                            println!("停止");
                        } else if stopped {
                            // 停止後再播放：把這首的歌詞放回來（Qt 版要等播放器再送一次曲目）
                            stopped = false;
                            if let Some(cur) = &current {
                                request(cur, false);
                            }
                        }
                    }
                    Event::Position {
                        pos_ms,
                        mono_clock_ms,
                        rate,
                        ..
                    } => {
                        // 播放器的速率（選填）：Follower 照它推算、變了馬上重排
                        let s = p
                            .follower
                            .position_rate(pos_ms as f64, mono_clock_ms, n, rate);
                        synctrace::position(n);
                        synctrace::sync(n, s.as_ref());
                        p.apply(s);
                    }
                    Event::Seek { pos_ms, .. } => {
                        let s = p.follower.seek(pos_ms as f64, n);
                        synctrace::sync(n, Some(&s));
                        p.apply(Some(s));
                    }
                    Event::Rejected {
                        reason,
                        player,
                        plugin_older,
                        ..
                    } => {
                        println!("拒絕了一個外掛：{reason}");
                        if reason == "version" {
                            // 通知一次（lyrics-ui §5「外掛協定版本不符」；Qt 版 on_rejected）
                            told.once(
                                tray.as_ref(),
                                if plugin_older {
                                    "ipc.version_mismatch.plugin_older"
                                } else {
                                    "ipc.version_mismatch.lyrics_older"
                                },
                                &crate::tc(
                                    "Lyrics",
                                    "",
                                    if plugin_older {
                                        "播放器外掛的版本過舊：請更新外掛。"
                                    } else {
                                        "桌面歌詞的版本過舊：請更新桌面歌詞。"
                                    },
                                ),
                            );
                            if !player.is_empty() {
                                gone.insert(
                                    player.clone(),
                                    if plugin_older {
                                        "外掛版本不符：請更新外掛"
                                    } else {
                                        "外掛版本不符：請更新桌面歌詞"
                                    },
                                );
                                rejected.insert(player, plugin_older);
                            }
                            logger.event(
                                karastella_core::diag::Severity::Warning,
                                "ipc.version_mismatch",
                                "protocol version mismatch",
                                &[("side", if plugin_older { "plugin" } else { "lyrics" })],
                            );
                        }
                    }
                    Event::Log {
                        player,
                        level,
                        code,
                        message,
                        ..
                    } => {
                        use karastella_core::bridge::Level;
                        println!("外掛記錄：{player} {level:?} {code}");
                        logger.event(
                            match level {
                                Level::Error => karastella_core::diag::Severity::Error,
                                Level::Warn => karastella_core::diag::Severity::Warning,
                                _ => karastella_core::diag::Severity::Info,
                            },
                            "ipc.adapter_log",
                            &format!("{code}: {message}"),
                            &[("player", &player)],
                        );
                        if matches!(level, Level::Error | Level::Warn) {
                            let q = adapter_errors.entry(player.clone()).or_default();
                            if q.len() >= 100 {
                                q.pop_front();
                            }
                            q.push_back([
                                karastella_shell::winutil::local_hms(),
                                crate::tray::isolate(karastella_view::shown::player_name(&player)),
                                karastella_view::idle::one_line(&code),
                                karastella_view::idle::one_line(&message),
                            ]);
                        }
                    }
                    Event::Disconnected { reason, player, .. } => {
                        println!("外掛斷線：{reason}");
                        gone.insert(
                            player,
                            if reason == "closed" {
                                "未連線"
                            } else {
                                "連線中斷"
                            },
                        );
                        if reason == "timeout" {
                            logger.event(
                                karastella_core::diag::Severity::Warning,
                                "ipc.timeout",
                                "a player plugin stopped responding",
                                &[("player", "")],
                            );
                        }
                    }
                    Event::Active(c) => active_conn = c,
                    // 換到的來源沒有曲目：正在播的播放器關掉了，別的播放器還連著、但沒在放歌
                    Event::NoTrack if current.is_some() => {
                        current = None;
                        has_lyrics = false;
                        stopped = false;
                        (flash_until, sig) = (None, None);
                        p.follower = Follower::new();
                        let v = rules.closed();
                        p.show_message(&v.text, v.idle);
                        println!("來源沒有曲目");
                    }
                    _ => {}
                }
            }
            // 熱鍵（和 Qt 版 on_hotkey 一樣）：顯示／隱藏、互動模式、時間微調 ±10 ms／歸零
            // 指令：全域熱鍵、系統匣選單、測試排的，都換成選單的指令 ID 走同一個分派
            let mut cmds: Vec<String> = Vec::new();
            if let Some(hk) = &hotkeys {
                for id in SIMULATE.with(|q| std::mem::take(&mut *q.borrow_mut())) {
                    hk.simulate(id);
                }
                for id in hk.take() {
                    if let Some(c) = crate::HOTKEY_NAMES
                        .get(id as usize)
                        .and_then(|n| hotkey_command(n))
                    {
                        cmds.push(c.to_string());
                    }
                }
            }
            if let Some(t) = &tray {
                cmds.extend(t.take());
                // 選單開著時畫面照常跑：數這段期間跑了幾格，關掉時印出來（測試用）
                if t.menu_open() {
                    menu_ticks += 1;
                } else if menu_ticks > 0 {
                    println!("系統匣：選單開著時畫面跑了 {menu_ticks} 格");
                    menu_ticks = 0;
                }
            }
            cmds.extend(COMMANDS.with(|q| std::mem::take(&mut *q.borrow_mut())));
            for cmd in cmds {
                let Some(ui) = weak_ui.upgrade() else {
                    continue;
                };
                match cmd.as_str() {
                    "lyrics.visible" => {
                        let shown = ui.window().is_visible();
                        if shown {
                            let _ = ui.hide();
                        } else {
                            reveal(&ui, overlay_mode && !interactive.get());
                        }
                        if let Some(t) = &tray {
                            t.set_visible(!shown);
                        }
                        // 記住（Qt 版一樣寫 [overlay] visible；兩個程式共用）
                        pending.push(("visible", karastella_core::settings::Value::Bool(!shown)));
                        println!("顯示：{}", if shown { "隱藏" } else { "顯示" });
                    }
                    "body.menu" => {
                        // 沒有系統匣時由控制面板提供同一組指令
                        if let Some(t) = &tray {
                            t.show_body_menu(interactive.get());
                        } else if let Some(pn) = panel.as_mut() {
                            pn.show();
                        }
                        println!("本體的右鍵選單（互動模式 {}）", interactive.get());
                    }
                    "lyrics.interactive.end" if !interactive.get() => {}
                    "lyrics.interactive" | "lyrics.interactive.end" if overlay_mode => {
                        let on = !interactive.get();
                        interactive.set(on);
                        crate::set_interactive(&ui, on, hint);
                        if on {
                            touch();
                        } else {
                            idle_until.set(None);
                        }
                        println!("互動模式：{}", if on { "開" } else { "關" });
                    }
                    "lyrics.adjust.plus100"
                    | "lyrics.adjust.minus100"
                    | "lyrics.adjust.plus10"
                    | "lyrics.adjust.minus10"
                    | "lyrics.adjust.reset"
                    | "nudge:minus"
                    | "nudge:plus"
                    | "nudge:minus10"
                    | "nudge:plus10"
                    | "nudge:reset" => {
                        use crate::nudge::{FINE_MS, STEP_MS};
                        adjust = match cmd.as_str() {
                            "lyrics.adjust.plus100" => adjust + 100,
                            "lyrics.adjust.minus100" => adjust - 100,
                            "lyrics.adjust.plus10" | "nudge:plus10" => adjust + FINE_MS,
                            "lyrics.adjust.minus10" | "nudge:minus10" => adjust - FINE_MS,
                            "nudge:plus" => adjust + STEP_MS,
                            "nudge:minus" => adjust - STEP_MS,
                            _ => 0,
                        };
                        let player = current.as_ref().and_then(|c| c.2.clone());
                        p.set_offset(total_offset(layer, player.as_deref(), adjust) as f64);
                        // 記著這首的微調時跟著更新（PV-480）
                        if nudge_remembered && let (Some(cd), Some(cur)) = (&cfg_menu, &current) {
                            crate::songlyrics::write_song_nudge(cd, &cur.0, Some(adjust));
                        }
                        let base = total_offset(layer, player.as_deref(), 0);
                        nudge.toast(crate::nudge::changed_text(adjust, base), n);
                        println!("本首微調：{adjust:+} ms");
                    }
                    "nudge:value" => {
                        nudge.more = !nudge.more;
                    }
                    "nudge:align" | "lyrics.adjust.align" | "lyrics.adjust.alignNow" => {
                        // 第一下準備、第二下就是那一刻；熱鍵（alignNow）一次到位
                        if cmd == "lyrics.adjust.alignNow" || nudge.aligning {
                            nudge.aligning = false;
                            let player = current.as_ref().and_then(|c| c.2.clone());
                            let base = total_offset(layer, player.as_deref(), 0);
                            let r = p.align_now().map(|total| total - base);
                            if let Ok(a) = r {
                                adjust = a;
                                p.set_offset(total_offset(layer, player.as_deref(), adjust) as f64);
                                if nudge_remembered
                                    && let (Some(cd), Some(cur)) = (&cfg_menu, &current)
                                {
                                    crate::songlyrics::write_song_nudge(cd, &cur.0, Some(adjust));
                                }
                            }
                            nudge.toast(crate::nudge::align_text(r), n);
                            println!("對齊：{r:?}");
                        } else {
                            nudge.arm();
                            println!("對齊：準備好了");
                        }
                    }
                    "nudge:remember" | "lyrics.adjust.remember" => {
                        if let (Some(cd), Some(cur)) = (&cfg_menu, &current) {
                            let on = !nudge_remembered;
                            if crate::songlyrics::write_song_nudge(cd, &cur.0, on.then_some(adjust))
                            {
                                nudge_remembered = on;
                                nudge.toast(crate::nudge::remember_text(on, adjust), n);
                                println!("記住這首的微調：{on}");
                            }
                        }
                        if let Some(t) = &tray {
                            t.set_song_nudge(nudge_remembered);
                        }
                    }
                    "nudge:global" | "lyrics.adjust.toGlobal" if adjust != 0 => {
                        // 加到全域偏移：全域＋微調、微調歸零；這首不再另外記（不然會重複加）
                        let glob = total_offset(layer, None, 0) + adjust;
                        pending.push(("offset_ms", karastella_core::settings::Value::Int(glob)));
                        if nudge_remembered && let (Some(cd), Some(cur)) = (&cfg_menu, &current) {
                            crate::songlyrics::write_song_nudge(cd, &cur.0, None);
                        }
                        nudge_remembered = false;
                        if let Some(t) = &tray {
                            t.set_song_nudge(false);
                        }
                        let player = current.as_ref().and_then(|c| c.2.clone());
                        let player_ms = total_offset(layer, player.as_deref(), 0)
                            - total_offset(layer, None, 0);
                        adjust = 0;
                        p.set_offset((glob + player_ms) as f64);
                        nudge.toast(crate::nudge::global_text(glob), n);
                        println!("加到全域偏移：{glob:+} ms");
                    }
                    "lyrics.adjust.help" => {
                        let (title, text) = crate::nudge::help_text();
                        crate::shell::info_box(&title, &text);
                    }
                    "lyrics.fontSize.in" | "lyrics.fontSize.out" | "lyrics.fontSize.reset" => {
                        let next = match cmd.as_str() {
                            "lyrics.fontSize.in" => scale + crate::tray::SCALE_STEP,
                            "lyrics.fontSize.out" => scale - crate::tray::SCALE_STEP,
                            _ => 100,
                        }
                        .clamp(crate::tray::SCALE_MIN, crate::tray::SCALE_MAX);
                        if next != scale {
                            scale = next;
                            pending
                                .push(("font_scale", karastella_core::settings::Value::Int(next)));
                        }
                    }
                    "lyrics.translation" => {
                        let on = !overlay_bool(layer, "translation_visible").unwrap_or(true);
                        pending.push((
                            "translation_visible",
                            karastella_core::settings::Value::Bool(on),
                        ));
                    }
                    "lyrics.reading.none" | "lyrics.reading.ruby" | "lyrics.reading.dual" => {
                        let mode = cmd.trim_start_matches("lyrics.reading.");
                        pending.push((
                            "reading_display",
                            karastella_core::settings::Value::Str(mode.to_string()),
                        ));
                    }
                    "lyrics.backToAnchor" if overlay_mode => {
                        // 回到錨點位置（Qt 版 back_to_anchor）：拿掉這個螢幕記住的位置；設定視窗開著時進草稿
                        let mon = fitconf.borrow().0.monitor.clone();
                        if let Some(m) = karastella_shell::screen::monitor_for(mon.as_deref()) {
                            let id = m.id();
                            fitconf.borrow_mut().0.positions.remove(&id);
                            let ch = karastella_core::settings::edit::Change::reset(&[
                                "overlay",
                                "layout",
                                "positions",
                                &id,
                            ]);
                            if settings_win
                                .as_ref()
                                .is_some_and(|sw| sw.absorb(std::slice::from_ref(&ch)))
                            {
                                println!("設定：回到錨點位置進了設定視窗的草稿");
                            } else if let Some(cd) = &cfg_menu
                                && let Err(e) = karastella_core::settings::store::save(cd, &[ch])
                            {
                                println!("位置只在這次執行重設：設定檔不能寫（{e:?}）");
                                UNSAVED.store(true, std::sync::atomic::Ordering::Relaxed);
                            }
                        }
                        fit.set(crate::Fit {
                            moved: None,
                            ..fit.get()
                        });
                        println!("回到錨點位置");
                    }
                    "lyrics.resetWidth" if overlay_mode => {
                        // 拿掉這個螢幕記的寬度，回到「最大寬度」（Qt 版 `reset_width`）
                        let mon = fitconf.borrow().0.monitor.clone();
                        if let Some(m) = karastella_shell::screen::monitor_for(mon.as_deref()) {
                            let id = m.id();
                            fitconf.borrow_mut().0.widths.remove(&id);
                            if let Some(cd) = &cfg_menu {
                                let ch = karastella_core::settings::edit::Change::reset(&[
                                    "overlay", "layout", "widths", &id,
                                ]);
                                if let Err(e) = karastella_core::settings::store::save(cd, &[ch]) {
                                    println!("寬度只在這次執行重設：設定檔不能寫（{e:?}）");
                                    UNSAVED.store(true, std::sync::atomic::Ordering::Relaxed);
                                }
                            }
                        }
                        fit.set(crate::Fit {
                            width: None,
                            ..fit.get()
                        });
                        println!("重設寬度");
                    }
                    "lyrics.menu" => {
                        // 全域熱鍵「叫出桌面歌詞選單」：系統匣的選單（圖示不見時一樣叫得出來）；沒有系統匣時打開控制面板
                        if let Some(t) = &tray {
                            t.show_menu();
                        } else {
                            if panel.is_none()
                                && let Ok(pn) = crate::panel::Panel::new(overlay_mode)
                            {
                                panel = Some(pn);
                            }
                            if let Some(pn) = &panel {
                                pn.show();
                            }
                        }
                        println!("叫出選單");
                    }
                    "lyrics.research" => {
                        // 重新搜尋歌詞（Qt 版 finder.research）：背景重建索引（新加的檔才找得到），好了照這首重找
                        build_index(dopts.clone());
                        println!("重新搜尋歌詞");
                    }
                    s if s.starts_with("lyrics.skin:") => {
                        // 樣式包 ▸（和設定的樣式包頁同一個鍵；設定檔改了的那條路會換上它）
                        let id = s["lyrics.skin:".len()..].to_string();
                        println!("樣式包：{}", if id.is_empty() { "（不用）" } else { &id });
                        pending.push(("skin", karastella_core::settings::Value::Str(id)));
                    }
                    "lyrics.skin.manage" => {
                        // 樣式包 ▸ 管理…：打開設定的樣式包頁
                        push_command("lyrics.settings".to_string());
                        push_command("settings.page:樣式包".to_string());
                    }
                    s if s.starts_with("settings.page:") => {
                        if let Some(sw) = &settings_win {
                            sw.show_named(&s["settings.page:".len()..]);
                        }
                    }
                    s if s.starts_with("lyrics.source:") => {
                        // 來源播放器 ▸（`[overlay] source`；auto＝自動）
                        let who = s["lyrics.source:".len()..].to_string();
                        if let Some(s) = &svc {
                            s.pin((who != "auto").then(|| who.clone()));
                        }
                        println!("來源播放器：{who}");
                        pending.push(("source", karastella_core::settings::Value::Str(who)));
                    }
                    s if s.starts_with("lyrics.screen:") && overlay_mode => {
                        // 顯示在螢幕 ▸（`[overlay.layout] monitor`）：換過去照那個螢幕的錨點擺（Qt 版 set_screen）
                        let id = s["lyrics.screen:".len()..].to_string();
                        fitconf.borrow_mut().0.monitor = Some(id.clone());
                        // 位置與寬度照那個螢幕記的、沒記過照錨點與最大寬度（擺視窗的計時器看到換了螢幕就照記的；Qt 版 overlay.set_screen）
                        if let Some(cd) = &cfg_menu {
                            let ch = karastella_core::settings::edit::Change::set(
                                &["overlay", "layout", "monitor"],
                                karastella_core::settings::Value::Str(id.clone()),
                            );
                            if let Err(e) = karastella_core::settings::store::save(cd, &[ch]) {
                                println!("螢幕只在這次執行有效：設定檔不能寫（{e:?}）");
                                UNSAVED.store(true, std::sync::atomic::Ordering::Relaxed);
                            }
                        }
                        println!("顯示在螢幕：{id}");
                    }
                    s if s.starts_with("lyrics.cjk.") || s.starts_with("lyrics.gap.") => {
                        // 這首的漢字當作、這首的間奏門檻（依音檔記住，records/audio.json；Qt 版 set_song_cjk／set_song_gap）
                        if let (Some(cd), Some(cur)) = (&cfg_menu, &current) {
                            use karastella_core::settings::files::{RecordKind, put_record};
                            let key = karastella_core::discovery::audio_record_key(&cur.0);
                            let mut rec = song_record(cd, &cur.0).unwrap_or_default();
                            if let Some(tail) = s.strip_prefix("lyrics.cjk.")
                                && let Some((_, v, _)) =
                                    crate::tray::SONG_CJKS.iter().find(|x| x.0 == tail)
                            {
                                rec.insert("cjk".into(), serde_json::Value::String((*v).into()));
                                if let Some(t) = &tray {
                                    t.set_song_cjk(v);
                                }
                            }
                            if let Some(tail) = s.strip_prefix("lyrics.gap.")
                                && let Some((_, ms, _)) =
                                    crate::tray::SONG_GAPS.iter().find(|x| x.0 == tail)
                            {
                                match ms {
                                    Some(v) => {
                                        rec.insert("interlude_gap_ms".into(), (*v).into());
                                    }
                                    None => {
                                        rec.remove("interlude_gap_ms");
                                    }
                                }
                                if let Some(t) = &tray {
                                    t.set_song_gap(*ms);
                                }
                            }
                            match put_record(
                                cd,
                                RecordKind::Audio,
                                key,
                                rec,
                                std::time::SystemTime::now(),
                            ) {
                                Ok(()) => {
                                    want_reload = true;
                                    // 共用的勾照新記錄重算（不然下一次更新會把勾換回舊的）
                                    pref_key = None;
                                    println!("這首記住了：{s}");
                                }
                                Err(e) => {
                                    println!("這首的設定記不住（{e:?}）");
                                    UNSAVED.store(true, std::sync::atomic::Ordering::Relaxed);
                                }
                            }
                        }
                    }
                    "lyrics.choose" => {
                        // 改選歌詞…（Qt 版 choose_lyrics）：列出這首全部的候選（記住的那一份排第一）讓你選
                        if let Some(cur) = &current {
                            let ch = chosen_of(cfg_menu.as_deref(), &cur.0);
                            let cands =
                                crate::song::candidates(&cur.0, &dopts, &index, ch.as_ref());
                            if cands.len() < 2 {
                                println!("改選歌詞：只有 {} 份", cands.len());
                            } else {
                                match crate::ChooseLyrics::new() {
                                    Ok(w) => {
                                        let tr = |s: &str| crate::tc("Lyrics", "", s);
                                        w.set_window_title(tr("改選歌詞").into());
                                        w.set_prompt(tr("此歌曲使用的歌詞：").into());
                                        let labels: Vec<slint::SharedString> =
                                            cands.iter().map(candidate_label).collect();
                                        w.set_items(slint::ModelRc::new(slint::VecModel::from(
                                            labels,
                                        )));
                                        w.set_current(0);
                                        w.set_ok_text(
                                            crate::tc("LyricsSettings", "", "確定").into(),
                                        );
                                        w.set_cancel_text(
                                            crate::tc("LyricsSettings", "", "取消").into(),
                                        );
                                        let wk = w.as_weak();
                                        w.on_ok(move |i| {
                                            push_command(format!("lyrics.chosen:{i}"));
                                            if let Some(w) = wk.upgrade() {
                                                let _ = w.hide();
                                            }
                                        });
                                        let wk = w.as_weak();
                                        w.on_cancel(move || {
                                            if let Some(w) = wk.upgrade() {
                                                let _ = w.hide();
                                            }
                                        });
                                        let _ = w.show();
                                        crate::raise(w.window());
                                        println!("改選歌詞：{} 份", cands.len());
                                        chooser = Some((w, cands));
                                    }
                                    Err(e) => println!("改選歌詞：畫面打不開（{e}）"),
                                }
                            }
                        }
                    }
                    s if s.starts_with("chooser.ok:") => {
                        // 測試用（chooser.ok:<第幾個>）：在改選歌詞的小視窗選這一份、按確定
                        if let (Some((w, _)), Ok(i)) =
                            (&chooser, s["chooser.ok:".len()..].trim().parse::<i32>())
                        {
                            w.set_current(i);
                            w.invoke_ok(i);
                        }
                    }
                    s if s.starts_with("lyrics.chosen:") => {
                        // 記住這首用哪一份（records/audio.json 的 lyrics，和 Qt 版 remember_choice 同一筆），照它重讀
                        let pick = s["lyrics.chosen:".len()..]
                            .trim()
                            .parse::<usize>()
                            .ok()
                            .and_then(|i| chooser.as_ref().and_then(|c| c.1.get(i)).cloned());
                        if let (Some(c), Some(cd), Some(cur)) = (pick, &cfg_menu, &current) {
                            use karastella_core::settings::files::{RecordKind, put_record};
                            let key = karastella_core::discovery::audio_record_key(&cur.0);
                            let mut rec = song_record(cd, &cur.0).unwrap_or_default();
                            rec.insert("lyrics".into(), crate::song::Chosen::of(&c).to_json());
                            match put_record(
                                cd,
                                RecordKind::Audio,
                                key,
                                rec,
                                std::time::SystemTime::now(),
                            ) {
                                Ok(()) => {
                                    want_reload = true;
                                    println!("改選歌詞：這首用 {}", candidate_label(&c));
                                }
                                Err(e) => println!("改選歌詞：記不住（{e:?}）"),
                            }
                        }
                    }
                    "lyrics.mode.ktv" | "lyrics.mode.window" => {
                        // 透明 KTV ↔ 視窗樣式：寫 [overlay] mode，用同樣的參數重新啟動（模式在建視窗前決定）
                        let ktv = cmd == "lyrics.mode.ktv";
                        if ktv == overlay_mode {
                            if let Some(t) = &tray {
                                t.set_mode(
                                    overlay_mode,
                                    overlay_bool(layer, "topmost").unwrap_or(false),
                                );
                            }
                        } else if let Some(cd) = &cfg_menu {
                            let ch = karastella_core::settings::edit::Change::set(
                                &["overlay", "mode"],
                                karastella_core::settings::Value::Str(
                                    if ktv { "ktv" } else { "window" }.into(),
                                ),
                            );
                            // 每秒的模式檢查不再另外重新啟動一次
                            restarting = true;
                            match karastella_core::settings::store::save(cd, &[ch])
                                .map_err(|e| format!("{e:?}"))
                                .and_then(|()| restart_self())
                            {
                                Ok(()) => {
                                    println!(
                                        "模式：換成{}，重新啟動",
                                        if ktv { "透明 KTV" } else { "視窗樣式" }
                                    );
                                    let _ = slint::quit_event_loop();
                                }
                                Err(e) => println!("模式：換不了（{e}）"),
                            }
                        } else {
                            println!("模式：用 --config 指定的設定檔時不能換（設定檔不寫回）");
                        }
                    }
                    "lyrics.mode.topmost" if !overlay_mode => {
                        // 視窗置頂（[overlay] topmost）：照設定即時套用
                        let on = !overlay_bool(layer, "topmost").unwrap_or(false);
                        pending.push(("topmost", karastella_core::settings::Value::Bool(on)));
                        if let Some(t) = &tray {
                            t.set_mode(false, on);
                        }
                    }
                    "lyrics.openInEditor" => {
                        // 在編輯器開啟目前歌詞（Qt 版 open_in_editor）：帶歌詞與音檔；內嵌的改成匯入
                        let audio = current.as_ref().and_then(|c| {
                            c.0.path
                                .as_deref()
                                .filter(|_| c.0.subsong.is_none())
                                .and_then(karastella_core::discovery::local_path)
                                .map(|p| p.to_string_lossy().into_owned())
                        });
                        match open_in_editor(
                            shown_cand.as_ref().filter(|_| has_lyrics),
                            audio,
                            cross_app,
                        ) {
                            Ok(how) => println!("在編輯器開啟：{how}"),
                            Err(why) => {
                                println!("在編輯器開啟：{why}");
                                // 沒開成就說原因（lyrics-ui §8「對方啟動失敗或逾時」）
                                if let Some(t) = &tray {
                                    t.notify(
                                        &crate::tf("Lyrics", "無法啟動 Studio（{0}）。", &[&why]),
                                        true,
                                    );
                                }
                            }
                        }
                    }
                    s if s.starts_with("studio.options:") => {
                        // 設定「一般」頁的「在 Studio 變更…」：開 Studio 選項的那一頁（lyrics-ui §2）
                        let page = s["studio.options:".len()..].to_string();
                        let launch = [format!("--open-options={page}")];
                        let msg = karastella_shell::instance::Message::OpenOptions(page);
                        match deliver_studio(&msg, &launch, cross_app) {
                            Ok(how) => println!("開 Studio 選項：{how}"),
                            Err(why) => {
                                println!("開 Studio 選項：{why}");
                                if let Some(t) = &tray {
                                    t.notify(
                                        &crate::tf("Lyrics", "無法啟動 Studio（{0}）。", &[&why]),
                                        true,
                                    );
                                }
                            }
                        }
                    }
                    "lyrics.quit" => {
                        println!("結束（系統匣）");
                        let _ = slint::quit_event_loop();
                    }
                    "lyrics.panel" => {
                        if panel.is_none() {
                            match crate::panel::Panel::new(overlay_mode) {
                                Ok(pn) => panel = Some(pn),
                                Err(e) => println!("控制面板：建不了（{e}）"),
                            }
                        }
                        if let Some(pn) = &panel {
                            // 已經開著也拉到最前
                            pn.show();
                            last_status = 0.0;
                            println!("控制面板：打開");
                        }
                    }
                    "lyrics.about" => {
                        if about_win.is_none() {
                            match crate::about::lyrics_window() {
                                Ok(w) => about_win = Some(w),
                                Err(e) => println!("關於：畫面打不開（{e}）"),
                            }
                        }
                        if let Some(w) = &about_win {
                            // 已經開著也拉到最前
                            let _ = w.show();
                            let shown = format!("{}\n{}", w.get_heading(), w.get_body());
                            for line in shown.lines() {
                                println!("關於：{line}");
                            }
                            println!("關於：打開");
                        }
                    }
                    "lyrics.welcome" => {
                        // 第一次啟動的說明（設定的播放器頁「顯示第一次啟動的說明…」、第一次啟動）
                        match &welcome_win {
                            Some(w) => w.show(),
                            None => {
                                let no_wd = !crate::welcome::has_workdir(conf.borrow().as_ref());
                                match crate::welcome::Welcome::open(cfg_menu.clone(), no_wd) {
                                    Ok(w) => {
                                        for r in w.rows_text() {
                                            println!("說明：{r}");
                                        }
                                        welcome_win = Some(w);
                                    }
                                    Err(e) => println!("說明：畫面打不開（{e}）"),
                                }
                            }
                        }
                        println!("說明：打開");
                    }
                    "welcome.ok" => {
                        // 測試用：按說明的「知道了」
                        if let Some(w) = &welcome_win {
                            w.simulate_ok();
                        }
                    }
                    s if s.starts_with("lyrics.settings:") => {
                        // 啟動時就要開到哪一頁（`--open-settings=頁`）
                        push_command("lyrics.settings".to_string());
                        #[cfg(windows)]
                        if let Some(name) = crate::settings_ui::page_named(&s["lyrics.settings:".len()..]) {
                            push_command(format!("settings.page:{name}"));
                        }
                    }
                    "lyrics.settings" => {
                        match (&settings_win, &cfg_menu) {
                            (Some(sw), _) => sw.show(),
                            (None, Some(cd)) => {
                                rebuild_corrupt(cd);
                                match crate::settings_ui::SettingsUi::open(cd.path().to_path_buf())
                                {
                                    Ok(sw) => settings_win = Some(sw),
                                    Err(e) => println!("設定：畫面打不開（{e}）"),
                                }
                            }
                            (None, None) => println!(
                                "設定：沒有設定資料夾（用 --config 指定的設定檔時不能用設定畫面）"
                            ),
                        }
                        println!("設定：打開");
                    }
                    "settings.ok" | "settings.cancel" => {
                        // 測試用：按設定畫面的確定／取消
                        if let Some(sw) = &settings_win {
                            sw.finish(cmd == "settings.ok");
                        }
                    }
                    s if s.starts_with("hotkey:") => {
                        // 測試用（hotkey:<欄位>,<按鍵>,<ctrl>,<alt>）：在設定畫面的熱鍵頁錄一個組合（按鍵空白＝清除）
                        let parts: Vec<&str> = s["hotkey:".len()..].split(',').collect();
                        if let (Some(sw), [fd, key, c, a]) = (&settings_win, parts.as_slice()) {
                            sw.simulate_hotkey(
                                3,
                                fd.parse().unwrap_or(0),
                                key,
                                *c == "1",
                                *a == "1",
                            );
                        }
                    }
                    "settings.skindelete" => {
                        // 測試用：樣式包頁的刪除（畫面上的確認已經按過）
                        if let Some(sw) = &settings_win {
                            sw.simulate_clear_on("樣式包", 2);
                        }
                    }
                    s if s.starts_with("settings.skinimport:") => {
                        // 測試用（settings.skinimport:<資料夾>）：樣式包頁的匯入，不叫出選資料夾的對話框
                        if let Some(sw) = &settings_win {
                            sw.simulate_skin_import(s["settings.skinimport:".len()..].trim());
                        }
                    }
                    s if s.starts_with("settings.font:") => {
                        // 測試用（settings.font:<欄位>,<add|up|down|remove|reset>,<字型名或第幾個>）
                        let parts: Vec<&str> = s["settings.font:".len()..].splitn(3, ',').collect();
                        if let (Some(sw), [fd, op, rest @ ..]) = (&settings_win, parts.as_slice()) {
                            sw.simulate_font(
                                fd.trim().parse().unwrap_or(-1),
                                op.trim(),
                                rest.first().map_or("", |x| x.trim()),
                            );
                        }
                    }
                    s if s.starts_with("settings.clear:") => {
                        // 測試用：「一般」頁按第幾個欄位的清除
                        if let (Some(sw), Ok(fd)) = (
                            &settings_win,
                            s["settings.clear:".len()..].trim().parse::<i32>(),
                        ) {
                            sw.simulate_clear(fd);
                        }
                    }
                    s if s.starts_with("settings:") => {
                        // 測試用（settings:<頁>,<欄位>,<值>）：在設定畫面改一個欄位
                        let n: Vec<i32> = s["settings:".len()..]
                            .split(',')
                            .filter_map(|x| x.trim().parse().ok())
                            .collect();
                        if let (Some(sw), [pg, fd, v]) = (&settings_win, n.as_slice()) {
                            sw.simulate(*pg, *fd, *v);
                        }
                    }
                    s if s.starts_with("drag:") => {
                        // 測試用（drag:<dx>,<dy>）：互動模式拖了一步（和滑鼠拖移走同一條路）
                        let v: Vec<f32> = s["drag:".len()..]
                            .split(',')
                            .filter_map(|x| x.trim().parse().ok())
                            .collect();
                        if let [dx, dy] = v.as_slice() {
                            ui.invoke_drag_moved(*dx, *dy);
                        }
                    }
                    s if s.starts_with("resize:") => {
                        // 測試用（resize:<left|right>,<dx>）：拉了一步把手
                        let v: Vec<&str> = s["resize:".len()..].split(',').collect();
                        if let [side, dx] = v.as_slice()
                            && let Ok(dx) = dx.trim().parse::<f32>()
                        {
                            ui.invoke_resize_moved(side.trim() == "left", dx);
                        }
                    }
                    "tray.click" | "tray.dblclick" => {
                        // 測試用：當作點了系統匣圖示（單擊照設定可能要等連按間隔）
                        if let Some(t) = &tray {
                            t.simulate_click(cmd == "tray.dblclick");
                        }
                    }
                    s if s.starts_with("tray.menu:") => {
                        // 測試用（tray.menu:<毫秒>）：叫出系統匣選單，過這麼久自動關掉
                        if let Some(t) = &tray {
                            t.open_menu_for(s["tray.menu:".len()..].trim().parse().unwrap_or(1000));
                        }
                    }
                    s if s.starts_with("test.dpi:") => {
                        // 測試用（test.dpi:<DPI>）：讓控制面板收到「縮放改變」，前後印出大小
                        if let (Some(pn), Ok(dpi)) =
                            (&panel, s["test.dpi:".len()..].trim().parse::<u32>())
                        {
                            println!("控制面板大小（之前）：{}", pn.size_text());
                            pn.simulate_dpi(dpi);
                            println!("控制面板大小（之後）：{}", pn.size_text());
                        }
                    }
                    "panel.size" => {
                        if let Some(pn) = &panel {
                            println!("控制面板大小：{}", pn.size_text());
                        }
                    }
                    "panel.close" => {
                        // 測試用：按控制面板的關閉
                        if let Some(pn) = &panel {
                            pn.request_close();
                        }
                    }
                    s if s.starts_with("panel:") => {
                        // 測試用（--simulate-command panel:<指令 ID>）：按控制面板上的那個按鈕
                        if let Some(pn) = &panel {
                            pn.press(&s["panel:".len()..]);
                        }
                    }
                    other => println!("指令 {other}：Rust 版還沒有"),
                }
            }
            // 設定畫面開著：桌面歌詞一定顯示，沒有歌詞時顯示示範文字（lyrics-ui §3「預覽」；Qt 版 settings_dialog 的
            // _begin、_finish）；關掉之後照「顯示桌面歌詞」的開關
            let setting = settings_win.as_ref().is_some_and(|sw| sw.is_open());
            if setting != setting_seen {
                setting_seen = setting;
                p.set_demo(setting.then(crate::demo_scene::demo_scene).flatten());
                if let Some(ui) = weak_ui.upgrade() {
                    if setting {
                        shown_for_setting = !ui.window().is_visible();
                        if shown_for_setting {
                            reveal(&ui, overlay_mode && !interactive.get());
                        }
                    } else if shown_for_setting
                        && !overlay_bool(conf.borrow().as_ref(), "visible").unwrap_or(true)
                    {
                        let _ = ui.hide();
                    }
                }
                println!(
                    "設定畫面{}：示範文字{}{}",
                    if setting { "開了" } else { "關了" },
                    if setting { "開" } else { "關" },
                    if shown_for_setting { "（原本是隱藏的）" } else { "" }
                );
            }
            // 系統匣可能晚出現或中途消失（工作列重新啟動；lyrics-ui §4）：每 5 秒看一次。消失就打開控制面板，
            // 出現時只收起自動打開的那一個；你自己收起來的不再打開
            if want_tray && n - tray_check >= 5000.0 {
                tray_check = n;
                let here = karastella_shell::winutil::tray_available();
                if here
                    && tray.is_none()
                    && let Ok(t) =
                        crate::tray::Tray::new(overlay_mode, shown_clicks.0, shown_clicks.1)
                {
                    println!("系統匣：出現了");
                    t.set_scale(scale);
                    t.set_visible(
                        weak_ui
                            .upgrade()
                            .is_some_and(|ui| ui.window().is_visible()),
                    );
                    tray = Some(t);
                    (shown_marks, pref_key, shown_has_lyrics) = (None, None, None);
                    last_dyn = 0.0;
                }
                if here && tray.is_some() {
                    if let Some(pn) = panel
                        .as_ref()
                        .filter(|p| p.auto_opened && p.is_visible())
                    {
                        println!("控制面板：系統匣出現了，收起自動打開的");
                        pn.hide();
                    }
                } else if !panel
                    .as_ref()
                    .is_some_and(|p| p.is_visible() || p.dismissed())
                {
                    if panel.is_none() {
                        panel = crate::panel::Panel::new(overlay_mode).ok();
                    }
                    if let Some(pn) = &mut panel {
                        println!("控制面板：系統匣不在，自動打開");
                        pn.auto_opened = true;
                        pn.show();
                    }
                }
            }
            // 互動模式拿不到焦點時（從系統匣切進來，焦點回到原本的程式）收不到 Esc：提示改成先點一下（lyrics-ui §5）
            if interactive.get() {
                let since = *interactive_at.get_or_insert(n);
                if n - since >= 400.0
                    && let Some(ui) = weak_ui.upgrade()
                {
                    let text = if crate::has_focus(ui.window()) {
                        hint
                    } else {
                        hint_click
                    };
                    if ui.get_hint() != text {
                        ui.set_hint(text.into());
                    }
                }
            } else {
                interactive_at = None;
            }
            // 系統匣與控制面板：勾跟著實際的狀態（Esc、閒置也會關互動模式）；提示每 0.25 秒照目前的狀態更新
            let panel_open = panel.as_ref().is_some_and(crate::panel::Panel::is_visible);
            if (tray.is_some() || panel_open) && n - last_status >= 250.0 {
                last_status = n;
                if let Some(t) = &tray {
                    t.set_interactive(interactive.get());
                    let c = clicks_of(layer);
                    if c != shown_clicks {
                        t.set_clicks(c.0, c.1);
                        shown_clicks = c;
                    }
                }
                let marks = (
                    overlay_bool(layer, "translation_visible").unwrap_or(true),
                    overlay_str(layer, "reading_display").unwrap_or_else(|| "ruby".to_string()),
                    (crate::look_for(layer).scale_percent.round() as i64)
                        .clamp(crate::tray::SCALE_MIN, crate::tray::SCALE_MAX),
                );
                if shown_marks.as_ref() != Some(&marks) {
                    if let Some(t) = &tray {
                        t.set_translation(marks.0);
                        t.set_reading(&marks.1);
                        t.set_scale(marks.2);
                    }
                    scale = marks.2;
                    shown_marks = Some(marks.clone());
                }
                let mut lines = Vec::new();
                match &current {
                    None => {
                        // 外掛的版本對不上時先說要更新哪一邊
                        if !rejected.is_empty() {
                            lines.push(if rejected.values().any(|older| *older) {
                                crate::tc("Lyrics", "", "請更新外掛")
                            } else {
                                crate::tc("Lyrics", "", "請更新桌面歌詞")
                            });
                        }
                        lines.push(if channel_busy {
                            crate::tc("Lyrics", "", "無法接收播放器資訊：通道被其他程式佔用")
                        } else {
                            crate::tc("Lyrics", "", "沒有播放中的播放器")
                        });
                    }
                    Some(cur) => {
                        if let Some(pl) = &cur.2 {
                            // 自動（跟著最近開始播放的）還是你指定的（lyrics-ui §4 的線框）
                            let auto = overlay_str(layer, "source").is_none_or(|p| p == "auto");
                            lines.push(
                                crate::tc(
                                    "Lyrics",
                                    "",
                                    if auto {
                                        "來源：{0}（已連線；自動）"
                                    } else {
                                        "來源：{0}（已連線；指定）"
                                    },
                                )
                                    .replace(
                                        "{0}",
                                        &crate::tray::isolate(karastella_view::shown::player_name(
                                            pl,
                                        )),
                                    ),
                            );
                        }
                        if !title.is_empty() {
                            lines.push(crate::tray::isolate(&title));
                        }
                        if stopped {
                            lines.push(crate::tc("Lyrics", "", "已停止"));
                        } else if p.follower.state == State::Pause {
                            lines.push(crate::tc("Lyrics", "", "暫停"));
                        }
                        song_status.reloaded = reloaded_at.is_some_and(|at| n - at < 60_000.0);
                        lines.extend(song_status.lines());
                    }
                }
                if adjust != 0 {
                    lines.push(
                        crate::tc("LyricsPanel", "", "微調 {0} ms")
                            .replace("{0}", &format!("{adjust:+}")),
                    );
                }
                if screen_lost {
                    lines.push(crate::tc(
                        "Lyrics",
                        "",
                        "記住的螢幕目前未連接，暫時顯示於主螢幕；重新連接後將恢復原來的位置。",
                    ));
                }
                if let Some(t) = &mut tray {
                    t.set_status(&lines);
                }
                // 動態子選單（Qt 版每次打開選單時填；這裡每 2 秒照目前的狀態，變了才換）與「這首的…」的勾
                // 來源清單、這首的勾與「改選歌詞…」能不能點：系統匣與控制面板共用（沒有系統匣時面板照樣要）
                let dyn_due = n - last_dyn >= 2000.0;
                if dyn_due {
                    last_dyn = n;
                    // 記住的螢幕不在了（擺視窗的計時器自己改用主螢幕、接回來時照記住的位置）：寫在提示裡（lyrics-ui §5）
                    let want = fitconf.borrow().0.monitor.clone();
                    let lost = want.is_some_and(|w| {
                        !karastella_shell::screen::monitors()
                            .iter()
                            .any(|m| m.id() == w)
                    });
                    if lost != screen_lost {
                        screen_lost = lost;
                        println!(
                            "記住的螢幕{}",
                            if lost { "不在：用主螢幕" } else { "接回來了" }
                        );
                    }
                    use crate::tray::DynItem;
                    let pinned = overlay_str(layer, "source").unwrap_or_else(|| "auto".into());
                    let mut src = vec![DynItem {
                        id: "lyrics.source:auto".into(),
                        text: crate::tc("LyricsMenu", "", "自動（最近開始播放或換曲的播放器）"),
                        checked: pinned == "auto",
                        enabled: true,
                    }];
                    for s in players.borrow().iter() {
                        let name = karastella_view::shown::player_name(&s.player);
                        let mut text = if s.number <= 1 {
                            name.to_string()
                        } else {
                            format!("{name} ({})", s.number)
                        };
                        if Some(s.conn) == active_conn {
                            text.push_str(&crate::tc("Lyrics", "", "（目前）"));
                        }
                        src.push(DynItem {
                            id: format!("lyrics.source:{}", s.player),
                            text: crate::tray::isolate(&text),
                            checked: pinned == s.player,
                            enabled: true,
                        });
                    }
                    // 協定版本不符、連不上的：寫哪一邊要更新，不能選（Qt 版同）
                    for (p, plugin_older) in &rejected {
                        let why = crate::tc(
                            "Lyrics",
                            "",
                            if *plugin_older {
                                "（請更新外掛）"
                            } else {
                                "（請更新桌面歌詞）"
                            },
                        );
                        let name = karastella_view::shown::player_name(p);
                        src.push(DynItem {
                            id: format!("lyrics.source.outdated:{p}"),
                            text: crate::tray::isolate(&format!("{name}{why}")),
                            checked: false,
                            enabled: false,
                        });
                    }
                    let key = current
                        .as_ref()
                        .map(|c| karastella_core::discovery::audio_record_key(&c.0));
                    if key != pref_key {
                        let (cjk, gap) = match &current {
                            Some(c) => song_prefs(cfg_menu.as_deref(), &c.0),
                            None => ("auto".to_string(), None),
                        };
                        // 「改選歌詞…」：這首有兩份以上才能點（換曲、重建索引時算一次）
                        let n_cands = current.as_ref().map_or(0, |c| {
                            let ch = chosen_of(cfg_menu.as_deref(), &c.0);
                            crate::song::count(&c.0, &dopts, &index, ch.as_ref())
                        });
                        song_marks = (cjk, gap, n_cands > 1);
                        pref_key = key;
                    }
                    shared_src = src;
                }
                if let Some(t) = &tray
                    && dyn_due
                {
                    use crate::tray::{Dyn, DynItem};
                    let empty = Layer::default();
                    let lay = layer.unwrap_or(&empty);
                    let cur_skin = skin_id.clone().unwrap_or_default();
                    t.set_dynamic(
                        Dyn::Skin,
                        crate::settings_ui::skin_ids(lay)
                            .into_iter()
                            .map(|id| DynItem {
                                text: crate::settings_ui::skin_label(&id).to_string(),
                                checked: id == cur_skin,
                                // 命令列給了 --skin 時固定用它
                                enabled: !fixed_skin,
                                id: format!("lyrics.skin:{id}"),
                            })
                            .collect(),
                    );
                    let mon = karastella_shell::screen::monitor_for(
                        fitconf.borrow().0.monitor.as_deref(),
                    )
                    .map(|m| m.id());
                    t.set_dynamic(
                        Dyn::Screen,
                        karastella_shell::screen::monitors()
                            .into_iter()
                            .map(|m| DynItem {
                                id: format!("lyrics.screen:{}", m.id()),
                                text: if m.name.is_empty() {
                                    m.device.clone()
                                } else {
                                    m.name.clone()
                                },
                                checked: mon.as_deref() == Some(m.id().as_str()),
                                // 視窗樣式照它自己記的位置（拖過去）；這裡只換透明桌面歌詞的螢幕
                                enabled: overlay_mode,
                            })
                            .collect(),
                    );
                    t.set_dynamic(Dyn::Source, shared_src.clone());
                    t.set_song_cjk(&song_marks.0);
                    t.set_song_gap(song_marks.1);
                    t.set_can_choose(song_marks.2);
                    t.set_mode(
                        overlay_mode,
                        overlay_bool(layer, "topmost").unwrap_or(false),
                    );
                    if shown_has_lyrics != Some(has_lyrics) {
                        t.set_has_lyrics(has_lyrics);
                        shown_has_lyrics = Some(has_lyrics);
                    }
                }
                if let (Some(pn), Some(ui)) = (&panel, weak_ui.upgrade())
                    && panel_open
                {
                    pn.update(
                        &lines,
                        ui.window().is_visible(),
                        interactive.get(),
                        &marks,
                        adjust,
                    );
                    pn.set_extra(&shared_src, song_marks.2, has_lyrics);
                }
                // 設定開著：播放器頁的即時清單（連線中的播放器、最近的錯誤；Qt 版 refresh_players）
                if let Some(sw) = &settings_win {
                    let tr = |s: &str| crate::tc("LyricsSettings", "", s);
                    let mut list: Vec<(String, [String; 4])> = players
                        .borrow()
                        .iter()
                        .map(|s| {
                            let known = karastella_view::shown::player_name(&s.player);
                            let name = if s.number <= 1 {
                                known.to_string()
                            } else {
                                format!("{known} ({})", s.number)
                            };
                            let state = if Some(s.conn) == active_conn {
                                tr("已連線（目前的來源）")
                            } else {
                                tr("已連線")
                            };
                            let version = |v: Option<&str>| {
                                karastella_view::idle::one_line(v.unwrap_or(""))
                            };
                            (
                                s.player.clone(),
                                [
                                    crate::tray::isolate(&name),
                                    state,
                                    version(s.player_version.as_deref()),
                                    version(s.adapter_version.as_deref()),
                                ],
                            )
                        })
                        .collect();
                    // 沒連上的也列：四個支援的播放器，加上這次連過、現在斷了的
                    let here = players.borrow();
                    let known = karastella_view::shown::PLAYER_OFFSETS.iter().map(|x| x.0);
                    let others = gone
                        .keys()
                        .map(String::as_str)
                        .filter(|p| karastella_view::shown::player_name(p) == *p);
                    for p in known.chain(others) {
                        if here.iter().any(|s| s.player == p) {
                            continue;
                        }
                        let state = tr(gone.get(p).copied().unwrap_or("未連線"));
                        list.push((
                            p.to_string(),
                            [
                                crate::tray::isolate(karastella_view::shown::player_name(p)),
                                state,
                                String::new(),
                                String::new(),
                            ],
                        ));
                    }
                    drop(here);
                    let errors: Vec<[String; 4]> =
                        adapter_errors.values().flatten().cloned().collect();
                    sw.set_live(list, errors);
                }
            }
            // 每秒重找一次這首的歌詞：來源或內容變了就重建（照目前的位置；讀不了時保留舊版）
            if n - last_check >= 1000.0
                && index_ready
                && !stopped
                && let Some(cur) = &current
            {
                last_check = n;
                if !check_busy && !load_busy {
                    check_busy = true;
                    spawn_lyrics(
                        lyr_tx.clone(),
                        lyr_seq,
                        LyricsJob::Check { old: sig },
                        cur.0.clone(),
                        cur.1,
                        layer.cloned(),
                        dopts.clone(),
                        crate::lyric_index::IndexFrom::This(index.clone()),
                        lyr_cfg.clone(),
                    );
                }
            }
            // 時間微調那一組：結束互動模式時收起；每一格照狀態更新畫面
            if let Some(ui) = weak_ui.upgrade() {
                if !interactive.get() && (nudge.aligning || nudge.more) {
                    nudge.reset();
                }
                nudge.show(&ui, adjust, nudge_remembered, n);
            }
            // 互動模式閒置到期：回到穿透
            if interactive.get()
                && idle_until.get().is_some_and(|t| n >= t)
                && let Some(ui) = weak_ui.upgrade()
            {
                idle_until.set(None);
                interactive.set(false);
                crate::set_interactive(&ui, false, hint);
                println!("互動模式：關（閒置）");
            }
            // 「找不到歌詞」閃完換成空白
            if flash_until.is_some_and(|t| n >= t) {
                flash_until = None;
                if !has_lyrics {
                    p.show_message("", false);
                }
            }
            let s = p.follower.tick(n);
            synctrace::sync(n, s.as_ref());
            p.apply(s);
            p.host.rest(n);
            // 每秒印一次對時誤差（播放中才有）
            if n - last_print.get() >= 1000.0 {
                last_print.set(n);
                synctrace::second(n);
                let mut e = std::mem::take(&mut *errs.borrow_mut());
                if !e.is_empty() {
                    e.sort_by(f64::total_cmp);
                    let q = |r: f64| e[((e.len() - 1) as f64 * r).round() as usize];
                    println!(
                        "對時誤差：{} 格、中位數 {:.1} ms、第 95 百分位 {:.1} ms、最大 {:.1} ms",
                        e.len(),
                        q(0.5),
                        q(0.95),
                        q(1.0)
                    );
                }
            }
        },
    );

    // 測試用：跑多久就結束
    let stop = slint::Timer::default();
    if let Some(sec) = args.seconds {
        stop.start(
            slint::TimerMode::SingleShot,
            Duration::from_secs(sec),
            || {
                let _ = slint::quit_event_loop();
            },
        );
    }
    ui.set_overlay(args.overlay);
    // `[overlay] visible`：false＝啟動時先不顯示（熱鍵「顯示」叫出來）；沒有視窗時事件迴圈照常跑
    if start_visible {
        ui.show()?;
    } else {
        println!("顯示：隱藏（設定 visible = false）");
    }
    if args.overlay {
        // 「行為 ▸ 滑鼠穿透」關著時一開始就收滑鼠
        crate::set_solid(&ui, start_solid, false);
    }
    slint::run_event_loop_until_quit()?;
    ui.hide()?;
    Ok(())
}
