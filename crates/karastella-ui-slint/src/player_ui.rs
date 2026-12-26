//! 播放器畫面的接線（ui/player.slint 的 global `Player` ↔ 播放器邏輯 `crate::player` ↔ 示範的播放器）。
//! 只在新版（功能 app-next）用：每一輪（一首歌）`tap_screen::wire` 建好視窗後呼叫 [`attach`]；
//! 清單、選歌的狀態放在執行緒區域變數，換歌（新的一輪、新的視窗）時照樣在。換歌沿用 Android 的待開清單（`android::PENDING_OPEN`）。

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::LyricsView;
use crate::player::{self, Entry, Queue, Repeat, Sync};

// 清單的其餘操作（design/player §5.9）
#[path = "player_listops.rs"]
mod listops;
#[cfg(target_os = "android")]
#[path = "player_songmenu.rs"]
mod songmenu;
// 選歌的搜尋（design/player §5.10）
#[path = "player_find.rs"]
mod find;

/// 跨輪留著的狀態。
#[derive(Default)]
struct State {
    /// 資訊分頁的程度已經從記錄讀過（沒有記錄時用預設中等）
    info_level_read: bool,
    queue: Queue,
    /// 這份清單從哪裡來（資料夾名或清單檔名；畫面上「來源：…」）
    source: Option<String>,
    /// 選歌：目前這個來源的根（儲存位置或 App 資料夾）與目前這一層
    root: Option<PathBuf>,
    /// 選歌的儲存位置（名稱、路徑、底下一行小字；android-flows §4.1）：每次打開選歌重新判斷
    vols: Vec<(String, PathBuf, String)>,
    /// 你加入的資料夾（系統的選資料夾畫面給的授權網址；記在 records/player.json 的 folders）
    folders: Vec<String>,
    dir: Option<PathBuf>,
    entries: Vec<Entry>,
    /// 每首歌（音檔或只有歌詞的檔）的歌詞同步程度（背景算好才有）
    sync: HashMap<PathBuf, Sync>,
    filter: i32,
    selected: Option<usize>,
    /// 資訊分頁的程度（0 基本、1 中等、2 詳細、3 自訂；預設中等，記在 records/player.json；design/player §5.7）
    info_level: i32,
    /// 這首的資訊（背景讀好才有）
    info: Option<crate::player_info::InfoInput>,
    /// 這首多長（毫秒；重讀資訊時用）
    end_ms: u32,
    /// 資訊「自訂」的欄位（鍵；記在 records/player.json 的 info_custom；§5.11）
    info_custom: Vec<String>,
    /// 選歌的路線（0 資料夾、1 媒體庫、2 清單；§5.3 C2）
    route: i32,
    /// 媒體庫的歌（第一次切到媒體庫時查；沒有權限＝None）
    lib: Option<Vec<crate::library::Track>>,
    /// 媒體庫往下的路：第一個是分類的序號，之後是組的名稱
    lib_stack: Vec<String>,
    /// 媒體庫這一層每一列（和 entries 同序）
    lib_rows: Vec<LibRow>,
    /// 多個清單（§5.3 C1）：工作資料夾 playlists/ 的清單（名稱、路徑）；正在看第幾個（0＝播放中）與它的歌
    lists: Vec<(String, PathBuf)>,
    list_index: usize,
    list_items: Vec<PathBuf>,
    /// 清單操作：選單卡、輸入框、多選、手動排序（listops）
    ops: listops::ListOps,
    /// 換歌重建畫面時帶到下一輪（[`park`]）：清單開合你的選擇（橫放、直放；-1＝沒動過）、側欄分頁
    kept: Option<Kept>,
    /// 選歌的搜尋（find）
    find: find::Find,
    /// 這首的歌詞檔（「編輯」開的那一個；背景找好才有）
    edit_path: Option<PathBuf>,
    /// `edit_path` 是哪一個音檔的：正在準備下一首時，清單的「目前這首」已經是下一首
    edit_audio: Option<PathBuf>,
    /// 正在準備的那首（你加入的資料夾裡、還沒複製過來的）：那一列畫讀取中的圖案
    opening: Option<PathBuf>,
}

thread_local! {
    static ST: RefCell<State> = RefCell::new(State::default());
}

/// 媒體庫這一層的一列：顯示的名稱、副標、長度，與往下一層用的名稱（分類＝序號）。
#[derive(Clone, Debug, Default)]
struct LibRow {
    name: String,
    sub: String,
    length: String,
    key: String,
}

/// 媒體庫各層的「資料夾」列用的路徑（不是真的檔案；點了照 `lib_rows` 往下）。
const LIB_ROOT: &str = "\u{1}kotonoha-library";

fn in_library(p: &Path) -> bool {
    p.starts_with(LIB_ROOT)
}

/// 記住清單的檔（設定資料夾的記住紀錄，settings §9.1；player.md §1.3）。
const RECORD: &str = "records/player.json";

/// 一輪要用的東西（`tap_screen::wire` 給）。
pub(crate) struct Ctx {
    pub player: Rc<karastella_audio::Player>,
    pub end_ms: u32,
    pub toggle_play: Rc<dyn Fn()>,
    pub enter_tap: Rc<dyn Fn()>,
    pub set_speed: Rc<dyn Fn(i32)>,
    /// 這一輪在播的音檔
    pub audio: Option<PathBuf>,
    /// 設定資料夾（記住清單；None＝不記）
    pub config_dir: Option<PathBuf>,
}

/// 換歌重建畫面時帶到下一輪的畫面狀態（換歌時收起的清單被展開、設定畫面被拉回播放器）。
struct Kept {
    queue_wide: i32,
    queue_narrow: i32,
    side_tab: i32,
    /// 設定畫面開著（頁、草稿等）
    #[cfg(target_os = "android")]
    settings: Option<crate::settings_ui::Carry>,
}

/// 這一輪要結束、下一輪會重建畫面（換歌）：把畫面狀態記下來，下一輪 [`attach`] 照著還原。
pub(crate) fn park(ui: &LyricsView) {
    let g = ui.global::<crate::Player>();
    #[cfg(target_os = "android")]
    let settings = {
        SETTINGS_POLL.with(slint::Timer::stop);
        let open = ui.global::<crate::SettingsHost>().get_shown();
        SETTINGS
            .with(|s| s.borrow_mut().take())
            .filter(|_| open)
            .map(|sw| sw.carry())
    };
    let kept = Kept {
        queue_wide: g.get_queue_pref_wide(),
        queue_narrow: g.get_queue_pref_narrow(),
        side_tab: g.get_side_tab(),
        #[cfg(target_os = "android")]
        settings,
    };
    ST.with(|st| st.borrow_mut().kept = Some(kept));
}

/// 上一輪記下的畫面狀態放回來（[`park`]）。
fn unpark(ui: &LyricsView, dir: Option<&Path>) {
    let Some(k) = ST.with(|st| st.borrow_mut().kept.take()) else {
        return;
    };
    let g = ui.global::<crate::Player>();
    g.set_queue_pref_wide(k.queue_wide);
    g.set_queue_pref_narrow(k.queue_narrow);
    g.set_queue_open(g.invoke_queue_for(g.get_wide()));
    g.set_side_tab(k.side_tab);
    #[cfg(target_os = "android")]
    if let Some(c) = k.settings {
        open_settings(ui, dir.map(Path::to_path_buf));
        SETTINGS.with(|s| {
            if let Some(sw) = s.borrow().as_ref() {
                sw.resume(c);
                crate::say!("設定：換歌後接著開");
            }
        });
    }
    #[cfg(not(target_os = "android"))]
    let _ = dir;
}

#[cfg(target_os = "android")]
thread_local! {
    /// 設定畫面（PC 的同一份，嵌在主畫面裡；tablet-adaptation §2.1）
    static SETTINGS: RefCell<Option<crate::settings_ui::SettingsUi>> = const { RefCell::new(None) };
    /// 設定畫面開著時：每 0.2 秒把草稿交給歌詞畫面、看關了沒有
    static SETTINGS_POLL: slint::Timer = slint::Timer::default();
}

/// 讀取中的圖案的樣式（`[player] loading_style`：`star`＝掃光的星〔預設〕、`sparkles`＝閃爍的星點、`bar`＝掃光條；PV-493）。
/// 星與星點取自正式的圖示：非官方建置沒有設定時用掃光條（branding §2）。
fn loading_style(layer: Option<&karastella_core::settings::Layer>) -> i32 {
    use karastella_core::settings::Value;
    // 鍵可能單獨存，也可能整個 [player] 表存成一個值（和 player_focus::safe_area 同樣兩種都認）
    let v = layer.and_then(|l| {
        l.get(&["player", "loading_style"])
            .cloned()
            .or_else(|| match l.get(&["player"]) {
                Some(Value::Table(t)) => t.get("loading_style").cloned(),
                _ => None,
            })
    });
    match v {
        Some(Value::Str(s)) if s == "star" => 0,
        Some(Value::Str(s)) if s == "sparkles" => 1,
        Some(Value::Str(s)) if s == "bar" => 2,
        _ if karastella_core::brand::official() => 0,
        _ => 2,
    }
}

fn load_layer(dir: &Path) -> karastella_core::settings::Layer {
    karastella_core::sandbox::ConfigDir::open(dir, false)
        .map(|cd| karastella_core::settings::store::load(&cd).layer)
        .unwrap_or_default()
}

/// 設定頁的權限開關照實際的授權狀態（android-flows §3.3、§4.2；不存成「想要開」）：
/// 存成「開」但系統其實沒允許的（從系統畫面回來沒允許、或之後在系統設定收回），打開設定頁之前先改回「關」。
/// 畫面就照實際狀態顯示；使用者再打開時，關掉設定頁照原本的流程帶去系統設定（[`after_settings`]）。
#[cfg(target_os = "android")]
fn sync_permission_toggles(dir: &Path) {
    use crate::tablet_settings::{ALL_FILES, FLOATING, FOLLOW_APPS, lookup};
    use karastella_core::settings::{Value, edit::Change};
    let layer = load_layer(dir);
    let on = |k: &[&str]| matches!(lookup(&layer, k), Some(Value::Bool(true)));
    let mut off: Vec<&[&str]> = Vec::new();
    if on(ALL_FILES) && crate::intent::all_files_access(false) == Some(false) {
        off.push(ALL_FILES);
    }
    if on(FOLLOW_APPS) && crate::intent::media_granted() == Some(false) {
        off.push(FOLLOW_APPS);
    }
    if on(FLOATING) && crate::intent::overlay_granted() == Some(false) {
        off.push(FLOATING);
    }
    if off.is_empty() {
        return;
    }
    crate::say!("設定：沒有真的允許的開關改回關 {:?}", off);
    let changes: Vec<Change> = off
        .iter()
        .map(|k| Change::set(k, Value::Bool(false)))
        .collect();
    match karastella_core::sandbox::ConfigDir::open(dir, false) {
        Ok(cd) => {
            if let Err(e) = karastella_core::settings::store::save(&cd, &changes) {
                crate::say!("設定：權限開關改不回去（{e:?}）");
            }
        }
        Err(e) => crate::say!("設定：設定資料夾打不開（{}）", e.code),
    }
    if off.contains(&FLOATING) {
        crate::android::set_floating(false);
    }
}

#[cfg(target_os = "android")]
/// 打開設定畫面（每次重新建：草稿從空的開始）。改了即時套用到歌詞畫面；關了之後做 Android 才有的事（[`after_settings`]）。
fn open_settings(ui: &LyricsView, dir: Option<PathBuf>) {
    let Some(dir) = dir else {
        crate::say!("設定：沒有設定資料夾");
        return;
    };
    crate::settings_ui::host::attach(ui);
    sync_permission_toggles(&dir);
    let before = load_layer(&dir);
    let sw = match crate::settings_ui::SettingsUi::open(dir.clone()) {
        Ok(sw) => sw,
        Err(e) => {
            crate::say!("設定：畫面打不開（{e}）");
            return;
        }
    };
    crate::say!("設定：打開");
    SETTINGS.with(|s| *s.borrow_mut() = Some(sw));
    let w = ui.as_weak();
    SETTINGS_POLL.with(|t| {
        t.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(200),
            move || {
                let shown = w
                    .upgrade()
                    .is_some_and(|u| u.global::<crate::SettingsHost>().get_shown());
                SETTINGS.with(|s| {
                    if let Some(sw) = s.borrow().as_ref()
                        && sw.take_changed()
                    {
                        crate::settings_ui::host::set_draft(if shown {
                            sw.effective()
                        } else {
                            None
                        });
                    }
                });
                if !shown {
                    SETTINGS.with(|s| s.borrow_mut().take());
                    crate::settings_ui::host::set_draft(None);
                    SETTINGS_POLL.with(slint::Timer::stop);
                    crate::say!("設定：關掉");
                    after_settings(&dir, &before);
                    // 從編輯器打開的：編輯器放回來，照設定檔重讀
                    crate::window_stack::bring_back();
                    #[cfg(kt_studio)]
                    crate::studio_app::settings_changed_on_android();
                    // 畫面留邊改了馬上套（design/player §6.4）
                    if let Some(u) = w.upgrade() {
                        apply_safe_area(&u, Some(&dir));
                    }
                }
            },
        );
    });
}

/// 編輯器開著時打開播放器裡的設定頁：編輯器先收到一旁，設定關掉就放回來。`page`：開到哪一頁（代號）。
#[cfg(target_os = "android")]
pub(crate) fn open_settings_over_studio(page: Option<&str>) {
    let Some(ui) = crate::android::player_view() else {
        return;
    };
    let Ok(dir) = std::env::current_dir() else {
        return;
    };
    crate::window_stack::set_aside();
    open_settings(&ui, Some(dir));
    let opened = SETTINGS.with(|s| {
        let s = s.borrow();
        if let (Some(sw), Some(name)) = (s.as_ref(), page.and_then(crate::settings_ui::page_named))
        {
            sw.show_named(name);
        }
        s.is_some()
    });
    if !opened {
        crate::window_stack::bring_back();
    }
}

/// 歌詞 ▸ 編輯其他 App 播放的歌詞…：問系統正在播什麼，在背景照歌詞探索找歌詞檔、照媒體庫找音檔，找到就在編輯器打開。
/// 沒有通知存取、沒有在播、找不到歌詞檔時說明原因；只找不到音檔時照樣開，另外提一句。
#[cfg(all(target_os = "android", kt_studio))]
fn edit_other(ui: &LyricsView, dir: PathBuf) {
    use std::sync::atomic::{AtomicBool, Ordering};
    /// 正在找：這時再按一次不另外找
    static FINDING: AtomicBool = AtomicBool::new(false);
    /// 不論怎麼結束（找到、出錯、回不到畫面執行緒）都放開
    struct Done;
    impl Drop for Done {
        fn drop(&mut self) {
            FINDING.store(false, Ordering::Relaxed);
        }
    }
    if FINDING.load(Ordering::Relaxed) {
        return;
    }
    let tp = |s: &str| crate::tc("Player", "", s);
    let title = tp("編輯其他 App 播放的歌詞");
    if crate::intent::media_granted() == Some(false) {
        crate::intent::toast(&crate::tc(
            "TapTablet",
            "",
            "請在系統設定中允許 {app} 的「通知存取」（用於讀取其他 App 正在播放的歌曲）",
        ));
        let _ = crate::intent::media_access();
        return;
    }
    let Some(p) = crate::intent::now_playing().and_then(|j| crate::other_song::parse(&j)) else {
        crate::shell::info_box(&title, &tp("目前沒有其他 App 正在播放音樂。"));
        return;
    };
    ui.global::<crate::Player>()
        .set_status(tp("正在尋找歌詞檔與音檔…").into());
    let w = ui.as_weak();
    FINDING.store(true, Ordering::Relaxed);
    let done = Done;
    std::thread::spawn(move || {
        let audio = library_json(crate::intent::library_version().as_deref())
            .map(|j| crate::library::parse_tracks(&j))
            .and_then(|t| crate::other_song::find_audio(&t, &p));
        let song = karastella_core::discovery::Song {
            path: audio.as_ref().map(|a| a.to_string_lossy().into_owned()),
            artist: (!p.artist.is_empty()).then(|| p.artist.clone()),
            title: Some(p.title.clone()),
            ..karastella_core::discovery::Song::default()
        };
        crate::shared_lyrics::SHARED.wait();
        let lyrics = crate::android::discover_song(&dir, song);
        crate::say!(
            "編輯其他 App 播放的歌詞：歌詞檔 {}、音檔 {}",
            if lyrics.is_some() { "有" } else { "沒有" },
            if audio.is_some() { "有" } else { "沒有" }
        );
        let _ = slint::invoke_from_event_loop(move || {
            let _done = done;
            let Some(u) = w.upgrade() else { return };
            let g = u.global::<crate::Player>();
            g.set_status(SharedString::new());
            // 找的時候已經自己打開編輯器（或別的畫面）了：不蓋過去
            if crate::window_stack::stacked() {
                crate::say!("編輯其他 App 播放的歌詞：找到時已經開著別的畫面，不打開");
                return;
            }
            let Some(lyrics) = lyrics else {
                crate::shell::info_box(
                    &title,
                    &crate::tf(
                        "Player",
                        "找不到「{0}」的歌詞檔。\n\n請將歌詞檔放入歌詞資料夾，或在「設定」的「歌詞探索」頁加入歌詞檔所在的資料夾。",
                        &[&p.title],
                    ),
                );
                return;
            };
            if g.get_playing() {
                g.invoke_play_pause();
            }
            let mut argv = vec![
                "--config-dir".to_string(),
                dir.to_string_lossy().into_owned(),
            ];
            if let Some(a) = &audio {
                argv.push("--with-audio".to_string());
                argv.push(a.to_string_lossy().into_owned());
            }
            argv.push(lyrics);
            if let Err(e) = crate::studio_app::open_on_android(argv) {
                crate::say!("Studio 開不起來：{e}");
            } else if audio.is_none() {
                crate::intent::toast(&crate::tc(
                    "Player",
                    "",
                    "找不到這首歌曲的音檔，僅開啟歌詞。可用「檔案 ▸ 載入音訊…」指定音檔。",
                ));
            }
        });
    });
}

/// 編輯器的「編輯獨立外觀…」：和設定頁同一個畫面、只留外觀三頁，讀寫預覽自己的外觀。編輯器先收到一旁，關掉就放回來，
/// `done` 收到存好的獨立外觀（取消時是原來的）。播放器的歌詞不跟著變。
#[cfg(all(target_os = "android", kt_studio))]
pub(crate) fn open_look_over_studio(
    done: impl Fn(Option<crate::studio_preview::Table>) + 'static,
) -> bool {
    let (Some(ui), Ok(dir)) = (crate::android::player_view(), std::env::current_dir()) else {
        return false;
    };
    crate::window_stack::set_aside();
    crate::settings_ui::host::attach(&ui);
    let sw = match crate::settings_ui::SettingsUi::open_preview_look(dir.clone()) {
        Ok(sw) => sw,
        Err(e) => {
            crate::say!("編輯獨立外觀：畫面打不開（{e}）");
            crate::window_stack::bring_back();
            return false;
        }
    };
    crate::say!("編輯獨立外觀：打開");
    SETTINGS.with(|s| *s.borrow_mut() = Some(sw));
    let w = ui.as_weak();
    SETTINGS_POLL.with(|t| {
        t.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(200),
            move || {
                if w.upgrade()
                    .is_some_and(|u| u.global::<crate::SettingsHost>().get_shown())
                {
                    return;
                }
                SETTINGS.with(|s| s.borrow_mut().take());
                SETTINGS_POLL.with(slint::Timer::stop);
                crate::say!("編輯獨立外觀：關掉");
                crate::window_stack::bring_back();
                crate::studio_app::settings_changed_on_android();
                let saved = load_layer(&dir);
                done(
                    match crate::tablet_settings::lookup(&saved, &["preview", "custom"]) {
                        Some(karastella_core::settings::Value::Table(t)) => Some(t),
                        _ => None,
                    },
                );
            },
        );
    });
    true
}

/// 還原了備份（設定檔、播放清單都換過了；之後畫面會重建）：設定頁連同還沒按「確定」的修改一起關掉，清單重讀，
/// 系統沒有允許的開關改回關，浮動歌詞照新的設定（字型在它打開時才讀，本來就開著的重開一次）。
#[cfg(all(target_os = "android", kt_studio_ui))]
pub(crate) fn after_restore(dir: &Path) {
    use crate::tablet_settings::{FLOATING, lookup};
    SETTINGS_POLL.with(slint::Timer::stop);
    SETTINGS.with(|s| s.borrow_mut().take());
    let _ = restore(dir);
    sync_permission_toggles(dir);
    crate::android::load_in_app(dir);
    crate::android::use_appearance(dir);
    let want = matches!(
        lookup(&load_layer(dir), FLOATING),
        Some(karastella_core::settings::Value::Bool(true))
    );
    if crate::android::floating() {
        crate::intent::overlay(false);
    }
    crate::android::set_floating(want);
    if want {
        slint::Timer::single_shot(std::time::Duration::from_millis(800), || {
            if crate::intent::overlay(true) != Some(true) {
                crate::android::set_floating(false);
            }
        });
    }
}

#[cfg(target_os = "android")]
/// 設定畫面關了（確定或取消）之後：照存好的設定做 Android 才有的事——浮動歌詞開關、要系統權限的開關、
/// 新加的系統授權歌詞資料夾同步（和陽春版的平板設定頁同一套說明；tablet_settings.rs）。
fn after_settings(dir: &Path, before: &karastella_core::settings::Layer) {
    use crate::tablet_settings::{ALL_FILES, FLOATING, FOLLOW_APPS, lookup, lyrics_trees};
    use karastella_core::settings::Value;
    // 在 App 裡時浮動歌詞怎麼辦（PV-476）：改了馬上照新的（計時器下一次就送）
    crate::android::load_in_app(dir);
    let after = load_layer(dir);
    let on = |l: &karastella_core::settings::Layer, k: &[&str]| {
        matches!(lookup(l, k), Some(Value::Bool(true)))
    };
    let mut msgs: Vec<String> = Vec::new();
    if on(before, FLOATING) != on(&after, FLOATING) {
        let want = on(&after, FLOATING);
        // 還沒允許、播放器的畫面在：出說明卡，允許了再存成開並打開。編輯器蓋著時卡看不到，照下面用提示說明
        let card = (want
            && crate::intent::overlay_granted() == Some(false)
            && !crate::android::studio_open())
        .then(crate::android::player_view)
        .flatten();
        let state = if card.is_some() {
            Some(false)
        } else {
            crate::intent::overlay(want)
        };
        match state {
            Some(true) => crate::android::set_floating(want),
            Some(false) => {
                crate::android::set_floating(false);
                if let Ok(cd) = karastella_core::sandbox::ConfigDir::open(dir, false) {
                    let _ = karastella_core::settings::store::save(
                        &cd,
                        &[karastella_core::settings::edit::Change::set(
                            FLOATING,
                            Value::Bool(false),
                        )],
                    );
                }
                if let Some(ui) = &card {
                    overlay_card(ui, Some(dir.to_path_buf()));
                } else {
                    msgs.push(crate::tc(
                        "TapTablet",
                        "",
                        "請在系統設定中允許「顯示在其他應用程式上層」，然後再開啟一次",
                    ));
                }
            }
            None => {}
        }
    }
    #[cfg(kt_studio_ui)]
    crate::android::use_appearance(dir);
    // 介面語言改了：每一輪開始時才選語言，重建一次畫面就換好（位置與播放狀態留著）。
    // 編輯器開著時不重建（會連同沒存的修改一起關掉）：編輯器自己問要不要重新啟動
    if crate::android::language_changed(dir) && !crate::android::studio_open() {
        crate::android::rebuild();
    }
    if !on(before, ALL_FILES)
        && on(&after, ALL_FILES)
        && crate::intent::all_files_access(true) == Some(false)
    {
        msgs.push(crate::tc(
            "TapTablet",
            "",
            "請在系統設定中允許 {app} 的「所有檔案存取權」；允許後將直接讀取 Music 與 karastella_lyrics",
        ));
    }
    crate::android::rename_shared_lyrics(dir);
    if !on(before, FOLLOW_APPS)
        && on(&after, FOLLOW_APPS)
        && crate::intent::media_access() == Some(false)
    {
        msgs.push(crate::tc(
            "TapTablet",
            "",
            "請在系統設定中允許 {app} 的「通知存取」（用於讀取其他 App 正在播放的歌曲）",
        ));
    }
    let old = lyrics_trees(before);
    for tree in lyrics_trees(&after)
        .into_iter()
        .filter(|t| !old.contains(t))
    {
        let d = dir.to_path_buf();
        std::thread::spawn(move || {
            let msg = match crate::intent::sync_lyrics(&tree, &d) {
                Ok(r) => crate::tf(
                    "TapTablet",
                    "歌詞資料夾已同步：已複製 {0} 個、已存在 {1} 個、略過 {2} 個",
                    &[
                        &r.copied.to_string(),
                        &r.same.to_string(),
                        &r.skipped.to_string(),
                    ],
                ),
                Err(e) => e,
            };
            crate::say!("歌詞資料夾：{msg}");
            crate::intent::toast(&msg);
        });
    }
    for m in msgs {
        crate::say!("設定：{m}");
        crate::intent::toast(&m);
    }
}

/// 這一輪在播的音檔（Android：入口記下的；桌面沒有）。
pub(crate) fn current_audio() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    {
        crate::android::audio().map(PathBuf::from)
    }
    #[cfg(not(target_os = "android"))]
    {
        None
    }
}

/// 播放器下方的一行字。
#[cfg(target_os = "android")]
fn set_status(u: &LyricsView, text: &str) {
    u.global::<crate::Player>().set_status(text.into());
}

fn sync_code(s: Option<Sync>) -> i32 {
    match s {
        Some(Sync::Word) => 0,
        Some(Sync::Line) => 1,
        Some(Sync::Plain) => 2,
        Some(Sync::Missing) => 3,
        None => 5,
    }
}

fn mmss(ms: f64) -> String {
    let s = (ms.max(0.0) / 1000.0) as i64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// 標題寫這個檔的名稱（只開歌詞檔、沒有音檔時）。
pub(crate) fn title_of(ui: &LyricsView, p: &Path) {
    ui.global::<crate::Player>().set_title(file_title(p).into());
}

fn file_title(p: &Path) -> String {
    p.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// 找歌詞用的設定與索引：一批歌共用一份（建索引要讀整個歌詞資料夾，在背景執行緒建）。
struct LyricOf {
    #[cfg(target_os = "android")]
    finder: Option<crate::android::LyricFinder>,
    #[cfg(not(target_os = "android"))]
    workdir: Option<PathBuf>,
}

impl LyricOf {
    /// 索引太舊時先重建。
    fn new(workdir: Option<PathBuf>) -> LyricOf {
        Self::with(workdir, false)
    }

    /// 有現成的索引就用，不管多舊：搜尋每改一次字就來一次，不能每次都等它重建。
    fn quick(workdir: Option<PathBuf>) -> LyricOf {
        Self::with(workdir, true)
    }

    fn with(workdir: Option<PathBuf>, quick: bool) -> LyricOf {
        #[cfg(not(target_os = "android"))]
        let _ = quick;
        // 都在背景執行緒：歌詞資料夾正在改名時等它改完，不能先說成找不到
        #[cfg(target_os = "android")]
        crate::shared_lyrics::SHARED.wait();
        LyricOf {
            #[cfg(target_os = "android")]
            finder: workdir.as_deref().map(|d| {
                let index = if quick {
                    crate::lyric_index::latest
                } else {
                    crate::lyric_index::fresh
                };
                crate::android::LyricFinder::new(d, index)
            }),
            #[cfg(not(target_os = "android"))]
            workdir,
        }
    }

    fn candidates(&self, audio: &Path) -> Vec<karastella_core::discovery::Candidate> {
        #[cfg(target_os = "android")]
        let cands = self
            .finder
            .as_ref()
            .map(|f| f.candidates(audio))
            .unwrap_or_default();
        #[cfg(not(target_os = "android"))]
        let cands = crate::song::candidates_near(audio, self.workdir.clone());
        cands
    }

    /// 這首歌會用的歌詞檔（不解析；只有內嵌歌詞的沒有檔＝None）。
    fn file(&self, audio: &Path) -> Option<PathBuf> {
        self.candidates(audio).into_iter().find_map(|c| c.path)
    }

    /// 這首改選了內嵌在音檔裡的歌詞：播放時用內嵌的，不看音檔旁那一份。
    fn chose_embedded(&self, audio: &Path) -> bool {
        #[cfg(target_os = "android")]
        let yes = self
            .finder
            .as_ref()
            .is_some_and(|f| f.chose_embedded(audio));
        #[cfg(not(target_os = "android"))]
        let yes = {
            let _ = audio;
            false
        };
        yes
    }

    /// 只要同步程度（清單的每一列用）：檔案沒變就不重新解析。
    fn sync(&self, audio: &Path) -> Sync {
        self.candidates(audio)
            .iter()
            .find_map(player::sync_of_candidate)
            .unwrap_or(Sync::Missing)
    }

    /// 這首歌的歌詞：照歌詞探索找（工作資料夾、音檔旁、歌詞資料夾、內嵌），回同步程度、「從哪裡來」與歌詞檔
    /// （「編輯」開的那一個；內嵌在音檔裡的沒有檔＝None）。找不到歌詞時第一個是 None。
    fn find(&self, audio: &Path) -> (Option<player::LyricFacts>, String, Option<PathBuf>) {
        #[cfg(target_os = "android")]
        let found = self.finder.as_ref().and_then(|f| f.find(audio));
        #[cfg(not(target_os = "android"))]
        let found = crate::song::find_lyrics(audio, self.workdir.clone());
        match found {
            Some(f) => {
                // 平板：照「改選歌詞」清單同一個寫法（來源層＋檔名，不寫整條路徑）
                #[cfg(target_os = "android")]
                let from = crate::tablet_settings::candidate_text(&f.candidate, &|s: &str| {
                    crate::tc("Lyrics", "", s)
                });
                #[cfg(not(target_os = "android"))]
                let from = f.from;
                (
                    Some(player::facts_of_bytes(&f.bytes, &f.ext)),
                    from,
                    f.candidate.path.clone(),
                )
            }
            None => (None, String::new(), None),
        }
    }
}

/// 資料夾給人看的寫法：音樂資料夾（`root`）底下＝「Music › 歌曲」；App 資料夾（工作目錄）底下＝「App 資料夾 › playlists」；
/// 其他＝完整路徑。
fn place(d: &Path, root: Option<&Path>) -> String {
    let join = |base: String, rel: &Path| {
        let rel = rel.to_string_lossy().replace(['\\', '/'], " › ");
        if rel.is_empty() {
            base
        } else {
            format!("{base} › {rel}")
        }
    };
    if let Some(r) = root
        && let Ok(rel) = d.strip_prefix(r)
    {
        // 來源的名稱（加入的資料夾不露出槽名）；不是來源的根時照資料夾名
        let base = ROOT_NAMES
            .with(|m| {
                m.borrow()
                    .iter()
                    .find(|(p, _)| p == r)
                    .map(|(_, n)| n.clone())
            })
            .unwrap_or_else(|| {
                r.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
        return join(base, rel);
    }
    if let Some(w) = std::env::current_dir().ok()
        && let Ok(rel) = d.strip_prefix(&w)
    {
        return join(crate::tc("Player", "", "App 資料夾"), rel);
    }
    // 在別的來源底下（正在看記憶卡、清單裡的歌在內部儲存空間）：照樣寫那個來源的名稱，不寫原始的路徑
    let other = ROOT_NAMES.with(|m| {
        m.borrow()
            .iter()
            .filter(|(p, _)| d.starts_with(p))
            .max_by_key(|(p, _)| p.components().count())
            .cloned()
    });
    if let Some((p, name)) = other
        && let Ok(rel) = d.strip_prefix(&p)
    {
        return join(name, rel);
    }
    d.to_string_lossy().into_owned()
}

/// 清單的列：檔案還在不在，要畫那一列時才看（只有看得到的列會來要）——上萬首的清單在手機上全部看一遍要好幾秒。
struct SongRows(Vec<(crate::PSong, Option<PathBuf>)>);

impl slint::Model for SongRows {
    type Data = crate::PSong;
    fn row_count(&self) -> usize {
        self.0.len()
    }
    fn row_data(&self, row: usize) -> Option<crate::PSong> {
        let (song, path) = self.0.get(row)?;
        let mut song = song.clone();
        song.missing = path.as_deref().is_some_and(|p| !p.exists());
        Some(song)
    }
    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &()
    }
}

/// 一首歌的列；`missing` 由 [`SongRows`] 畫的時候填。
fn song_row(p: &Path, sync: Option<Sync>, playing: bool, root: Option<&Path>) -> crate::PSong {
    let sub = p.parent().map(|d| place(d, root)).unwrap_or_default();
    crate::PSong {
        name: file_title(p).into(),
        sub: sub.into(),
        length: SharedString::new(),
        state: sync_code(sync),
        playing,
        folder: false,
        missing: false,
        loading: false,
    }
}

/// 清單上面那一行：看清單時寫它的名稱與幾首，看「播放中」時寫從哪裡來的。
fn source_line(st: &State) -> String {
    let list = st.list_index.checked_sub(1).and_then(|k| st.lists.get(k));
    if let Some((name, _)) = list {
        let n = st.list_items.len().to_string();
        return crate::tf("Player", "清單：{0}（{1} 首）", &[name, &n]);
    }
    let from = st.source.clone();
    from.or_else(|| st.root.as_deref().map(|r| place(r, Some(r))))
        .map_or_else(String::new, |s| crate::tf("Player", "來源：{0}", &[&s]))
}

/// 清單 → 畫面。
fn push_queue(ui: &LyricsView) {
    let g = ui.global::<crate::Player>();
    ST.with(|st| {
        let st = st.borrow();
        let rows: Vec<(crate::PSong, Option<PathBuf>)> = if st.list_index == 0 {
            st.queue
                .items
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let playing = Some(i) == st.queue.playing();
                    let mut row = song_row(p, st.sync.get(p).copied(), playing, st.root.as_deref());
                    row.loading = playing && st.opening.as_ref() == Some(p);
                    (row, Some(p.clone()))
                })
                .collect()
        } else {
            // 清單：正在播的是從這個清單來的、而且是這一首，才標「播放中」
            let name = st.lists.get(st.list_index - 1).map(|l| l.0.as_str());
            let from_here = name.is_some() && st.source.as_deref() == name;
            // 順序和播放中的一樣時照第幾首標：同一首放了兩次，只標正在播的那一次
            let same = from_here && st.list_items == st.queue.items;
            let at = from_here
                .then(|| st.queue.playing_in(&st.list_items))
                .flatten();
            st.list_items
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let playing = if same {
                        st.queue.playing() == Some(i)
                    } else {
                        at == Some(i)
                    };
                    let row = song_row(p, st.sync.get(p).copied(), playing, st.root.as_deref());
                    (row, Some(p.clone()))
                })
                .collect()
        };
        let lists: Vec<_> = std::iter::once(SharedString::from(crate::tc("Player", "", "播放中")))
            .chain(st.lists.iter().map(|l| SharedString::from(l.0.as_str())))
            .collect();
        // 沒有變就不換：整排分頁重建的話，手指剛捲開的位置會自己跳回去（背景算同步程度時一直重畫）
        if !slint::Model::iter(&g.get_lists()).eq(lists.iter().cloned()) {
            g.set_lists(ModelRc::new(VecModel::from(lists)));
        }
        g.set_list_index(i32::try_from(st.list_index).unwrap_or(0));
        g.set_queue_source(source_line(&st).into());
        g.set_queue(ModelRc::new(SongRows(rows)));
        g.set_repeat(match st.queue.repeat {
            Repeat::Off => 0,
            Repeat::One => 1,
            Repeat::All => 2,
        });
        g.set_shuffle(st.queue.shuffle);
    });
}

fn filter_ok(filter: i32, s: Option<Sync>) -> bool {
    match filter {
        1 => s == Some(Sync::Word),
        2 => s == Some(Sync::Line),
        3 => matches!(s, Some(Sync::Missing | Sync::Plain)),
        _ => true,
    }
}

/// 選歌這一層 → 畫面（篩選照目前的設定；還沒算好同步程度的先列出來）。
fn push_browse(ui: &LyricsView) {
    let g = ui.global::<crate::Player>();
    ST.with(|st| {
        let st = st.borrow();
        let Some(dir) = st.dir.as_deref() else {
            g.set_browse(ModelRc::default());
            return;
        };
        let mut rows = Vec::new();
        let lib = st.route == 1;
        // 搜到的歌在底下好幾層：寫它自己的檔名，不是這一層的資料夾名
        let finding = !st.find.query.is_empty();
        for (k, e) in st.entries.iter().enumerate() {
            let dir = e.path().parent().filter(|_| finding).unwrap_or(dir);
            let mut row = match e {
                Entry::Folder { songs, .. } => crate::PSong {
                    name: e.name(dir).into(),
                    sub: songs
                        .map(|n| crate::tf("Player", "{0} 首", &[&n.to_string()]))
                        .unwrap_or_default()
                        .into(),
                    length: SharedString::new(),
                    state: 5,
                    playing: false,
                    folder: true,
                    // 背景數好之前畫讀取中的圖案（媒體庫分頁的分類列不數：那邊副標另外寫）
                    missing: false,
                    loading: songs.is_none(),
                },
                Entry::Song { path, .. } => {
                    let s = st.sync.get(path).copied();
                    if st.filter != 0 && s.is_some() && !filter_ok(st.filter, s) {
                        continue;
                    }
                    let mut r = song_row(path, s, st.queue.now() == Some(path), st.root.as_deref());
                    r.name = e.name(dir).into();
                    r
                }
                Entry::Playlist { path } => {
                    if st.filter != 0 {
                        continue;
                    }
                    let mut r = song_row(path, None, false, st.root.as_deref());
                    r.name = e.name(dir).into();
                    r.state = 6;
                    r
                }
                Entry::LyricOnly { path } => {
                    if st.filter == 3 {
                        continue;
                    }
                    let mut r =
                        song_row(path, st.sync.get(path).copied(), false, st.root.as_deref());
                    r.name = e.name(dir).into();
                    r.state = 4;
                    r
                }
            };
            // 搜尋中：副標寫在哪、對到的歌詞（find）
            if let Some(n) = st.find.notes.get(e.path()) {
                row.sub = n.as_str().into();
            }
            if lib && let Some(l) = st.lib_rows.get(k) {
                row.name = l.name.as_str().into();
                row.sub = l.sub.as_str().into();
                row.length = l.length.as_str().into();
            }
            // 媒體庫的分類（演出者、專輯…）不是真的資料夾，沒有在不在可看
            let check = !(lib && row.folder);
            rows.push((row, check.then(|| e.path().to_path_buf())));
        }
        let (srcs, cur) = sources_of(&st);
        g.set_sources(ModelRc::new(VecModel::from(srcs)));
        g.set_source_current(cur);
        g.set_crumbs(ModelRc::new(VecModel::from(
            crumbs_of(&st)
                .into_iter()
                .map(|c| SharedString::from(c.0))
                .collect::<Vec<_>>(),
        )));
        if !st.find.query.is_empty() {
            // 搜尋中：頂端寫搜了什麼、幾首；返回鍵＝清除搜尋
            g.set_browse_path(st.find.header.as_str().into());
            g.set_browse_can_up(true);
        } else if lib {
            g.set_browse_path(lib_path_text(&st).into());
            g.set_browse_can_up(!st.lib_stack.is_empty());
        } else {
            let shown = place(dir, st.root.as_deref());
            g.set_browse_path(shown.into());
            g.set_browse_can_up(
                st.route != 2
                    && st
                        .root
                        .as_deref()
                        .is_some_and(|r| dir != r && dir.starts_with(r)),
            );
        }
        g.set_browse_route(st.route);
        g.set_browse_filter(st.filter);
        g.set_browse(ModelRc::new(SongRows(rows)));
        g.set_browse_selected(st.selected.map_or(-1, |i| i as i32));
    });
}

/// 這一層列不出東西是不是因為沒有「音樂與音訊」權限（Android 的儲存位置與媒體庫；App 資料夾與清單不用權限）。
#[cfg(target_os = "android")]
fn audio_denied() -> Option<i32> {
    let needs = ST.with(|st| {
        let st = st.borrow();
        match st.route {
            0 => !std::env::current_dir()
                .is_ok_and(|w| st.dir.as_ref().is_some_and(|d| d.starts_with(w))),
            r => r == 1,
        }
    });
    crate::intent::audio_permission().filter(|s| needs && *s != 0)
}

/// 打開「＋ 加入資料夾…」那一格（Android 才有）；沒有那一格時回 false。
fn pick_add_folder(ui: &LyricsView) -> bool {
    let add = ST.with(|st| {
        source_kinds(&st.borrow())
            .iter()
            .position(|k| *k == Src::Add)
    });
    match add.and_then(|k| i32::try_from(k).ok()) {
        Some(k) => {
            ui.global::<crate::Player>().invoke_source_pick(k);
            true
        }
        None => false,
    }
}

/// 這一層是空的時候的說明與按鈕：Android 的儲存位置裡、沒有「音樂與音訊」權限時，系統不讓 App 看到音樂檔——
/// 按鈕出授權說明卡（android-flows §4.2；「所有檔案存取權」降成進階）。其他空的資料夾＝「＋ 加入資料夾…」；
/// 我的清單＝怎麼存一份清單。
fn empty_hint(ui: &LyricsView, empty: bool) {
    let g = ui.global::<crate::Player>();
    #[cfg(target_os = "android")]
    let no_access = audio_denied().is_some();
    #[cfg(not(target_os = "android"))]
    let no_access = false;
    let (route, can_add) = ST.with(|st| {
        let st = st.borrow();
        (st.route, source_kinds(&st).contains(&Src::Add))
    });
    if empty && route == 2 {
        g.set_browse_empty_text(crate::tc("Player", "", "尚未儲存清單（檔案 ▸ 存成清單…）").into());
        g.set_browse_empty_action(SharedString::new());
    } else if empty && !no_access && can_add {
        g.set_browse_empty_text(SharedString::new());
        g.set_browse_empty_action(crate::tc("Player", "", "＋ 加入資料夾…").into());
    } else if empty && no_access {
        g.set_browse_empty_text(
            crate::tc("Player", "", "若要列出此處的音樂，需要「音樂與音訊」權限。").into(),
        );
        g.set_browse_empty_action(crate::tc("Player", "", "前往授權").into());
    } else {
        g.set_browse_empty_text(SharedString::new());
        g.set_browse_empty_action(SharedString::new());
    }
}

/// 打開一層：列出來、背景算每首的同步程度（算好一批就更新畫面）。
// 這一層的讀取第幾次（換了資料夾或重讀時加一；背景讀好的結果只收最新那一次的）
static BROWSE_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 這一層讀好了：列出來、收掉讀取中的圖案；空的就給說明與按鈕。
/// 等的時候開始搜尋了：不蓋掉搜尋的畫面，清除搜尋時才換回這一層。
fn browse_ready(ui: &LyricsView, entries: Vec<Entry>) {
    let g = ui.global::<crate::Player>();
    g.set_browse_pending(false);
    if find::active() {
        ST.with(|st| st.borrow_mut().find.saved = Some((entries, Vec::new(), None)));
        return;
    }
    g.set_browse_loading(false);
    empty_hint(ui, entries.is_empty());
    ST.with(|st| st.borrow_mut().entries = entries);
    push_browse(ui);
}

/// 開一個資料夾：這一層與每個子資料夾的歌曲數都在背景讀（Android 平板：內部儲存很大時在畫面的執行緒數歌卡 20 秒、
/// 系統跳「沒有回應」）。畫面先換成這一層（清單先空著），超過 0.3 秒還沒讀好才畫讀取中的圖案；讀好列出來、
/// 再一個一個補上歌曲數。換了資料夾就不收舊的結果（背景那一輪看到換了就停）。
fn open_dir(ui: &LyricsView, dir: PathBuf, workdir: Option<PathBuf>) {
    use std::sync::atomic::Ordering;
    let generation = BROWSE_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    ST.with(|st| {
        let mut st = st.borrow_mut();
        st.dir = Some(dir.clone());
        st.selected = None;
        st.entries = Vec::new();
    });
    let g = ui.global::<crate::Player>();
    g.set_browse_loading(false);
    g.set_browse_pending(true);
    push_browse(ui);
    // 0.3 秒後還沒讀好才畫讀取中的圖案（快的資料夾不閃一下）
    // 看「還在讀」，不看清單是不是空的：空的資料夾讀好了也是空的，照清單看會一直停在讀取中
    let w = ui.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_millis(300), move || {
        if BROWSE_GEN.load(Ordering::SeqCst) != generation {
            return;
        }
        if let Some(u) = w.upgrade() {
            let g = u.global::<crate::Player>();
            if g.get_browse_pending() {
                g.set_browse_loading(true);
            }
        }
    });
    let weak = ui.as_weak();
    let current = move || BROWSE_GEN.load(Ordering::SeqCst) == generation;
    let spawned = std::thread::Builder::new()
        .name("player-browse".into())
        .spawn(move || {
            let entries = player::browse(&dir);
            if !current() {
                return;
            }
            let rows = entries.len();
            let folders: Vec<PathBuf> = entries
                .iter()
                .filter_map(|e| match e {
                    Entry::Folder { path, songs: None } => Some(path.clone()),
                    _ => None,
                })
                .collect();
            let (w, wd) = (weak.clone(), workdir.clone());
            let _ = slint::invoke_from_event_loop(move || {
                if !current() {
                    return;
                }
                let Some(u) = w.upgrade() else { return };
                let todo: Vec<(PathBuf, bool)> = entries
                    .iter()
                    .filter_map(|e| match e {
                        Entry::Song { path, .. } => Some((path.clone(), true)),
                        Entry::LyricOnly { path } => Some((path.clone(), false)),
                        _ => None,
                    })
                    .collect();
                browse_ready(&u, entries);
                sync_in_background(&u, todo, wd, browse_left());
            });
            // 歌曲數：一個一個數，數好就補上（換了資料夾就停）；資料夾很多時隔一段時間才更新一次畫面
            let every = player::update_every(rows);
            let mut sent = std::time::Instant::now();
            let mut counted: HashMap<PathBuf, usize> = HashMap::new();
            let total = folders.len();
            let (from, before) = (
                std::time::Instant::now(),
                karastella_core::scan::shared().counts(),
            );
            for (k, f) in folders.into_iter().enumerate() {
                let Some(n) = player::count_folder(&f, &move || !current()) else {
                    return;
                };
                counted.insert(f, n);
                if k + 1 < total && sent.elapsed() < every {
                    continue;
                }
                sent = std::time::Instant::now();
                let counted = std::mem::take(&mut counted);
                let w = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if !current() {
                        return;
                    }
                    ST.with(|st| {
                        let mut st = st.borrow_mut();
                        let st = &mut *st;
                        // 搜尋中：數好的補在清除搜尋時要換回去的那一份
                        let level = match &mut st.find.saved {
                            Some((entries, ..)) => entries,
                            None => &mut st.entries,
                        };
                        for e in level {
                            if let Entry::Folder { path, songs } = e
                                && let Some(n) = counted.get(path)
                            {
                                *songs = Some(*n);
                            }
                        }
                    });
                    if let Some(u) = w.upgrade() {
                        push_browse(&u);
                    }
                });
            }
            if total > 0 {
                let now = karastella_core::scan::shared().counts();
                crate::say!(
                    "播放器：歌曲數數好了（{} ms；重讀 {} 個資料夾、沿用 {} 個）",
                    from.elapsed().as_millis(),
                    now.0 - before.0,
                    now.1 - before.1
                );
            }
        });
    if let Err(e) = spawned {
        crate::say!("播放器：讀不了資料夾（{e}）");
    }
}

/// 選歌換到別層、關掉了嗎（從現在這一層算起）。
fn browse_left() -> impl Fn() -> bool + Send + std::marker::Sync + 'static {
    use std::sync::atomic::Ordering;
    let generation = BROWSE_GEN.load(Ordering::SeqCst);
    move || BROWSE_GEN.load(Ordering::SeqCst) != generation
}

/// 背景算每首的歌詞同步程度（8 首一批，算好就更新畫面；清單很長時隔一段時間才更新一次）。`todo`：（路徑、是不是音檔）；
/// `left`：不要了（換到別層、關掉選歌：[`browse_left`]；搜尋的字換了）。
fn sync_in_background(
    ui: &LyricsView,
    todo: Vec<(PathBuf, bool)>,
    workdir: Option<PathBuf>,
    left: impl Fn() -> bool + Send + std::marker::Sync + 'static,
) {
    if todo.is_empty() {
        return;
    }
    let weak = ui.as_weak();
    let _ = std::thread::Builder::new()
        .name("player-sync".into())
        .spawn(move || {
            // 好幾首一起算；算過而檔案沒變的直接用記得的。每首記住的選擇只讀一次：這之後改選過的歌，算出來的是舊的，不寫
            let at = crate::songlyrics::choices();
            let finder = LyricOf::new(workdir);
            let every = player::update_every(todo.len());
            let send = |done: Vec<(PathBuf, Sync)>| {
                let w = weak.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    // 核對過、和畫面上一樣的不必重畫
                    let changed = ST.with(|st| {
                        let sync = &mut st.borrow_mut().sync;
                        done.into_iter()
                            .filter(|(p, _)| !crate::songlyrics::chosen_since(p, at))
                            .fold(false, |c, (p, s)| sync.insert(p, s) != Some(s) || c)
                    });
                    if changed && let Some(u) = w.upgrade() {
                        push_browse(&u);
                        push_queue(&u);
                    }
                });
            };
            let batch = std::sync::Mutex::new((Vec::new(), std::time::Instant::now()));
            let open = || {
                batch
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
            };
            karastella_core::scan::each(&todo, &left, &|(p, is_audio)| {
                let s = if *is_audio {
                    finder.sync(p)
                } else {
                    player::sync_of_file(p)
                };
                let ready = {
                    let mut g = open();
                    g.0.push((p.clone(), s));
                    // 至少湊幾首才更新畫面
                    (g.0.len() >= 8 && g.1.elapsed() >= every).then(|| {
                        g.1 = std::time::Instant::now();
                        std::mem::take(&mut g.0)
                    })
                };
                if let Some(done) = ready {
                    send(done);
                }
            });
            let rest = std::mem::take(&mut open().0);
            if !rest.is_empty() {
                send(rest);
            }
        });
}

/// 換歌：交給 Android 的待開清單（新的一輪用這個音檔開；歌詞照探索找）。桌面沒有待開清單＝只記錄。
fn open_song(p: &Path) {
    crate::say!("播放器：開 {}", p.display());
    #[cfg(target_os = "android")]
    {
        use std::sync::atomic::Ordering;
        // 這首正在準備（連點兩下）：等它就好
        if ST.with(|st| st.borrow().opening.as_deref() == Some(p)) {
            return;
        }
        let turn = OPEN_TURN.fetch_add(1, Ordering::SeqCst) + 1;
        let Some(dir) = std::env::current_dir()
            .ok()
            .filter(|d| p.starts_with(d.join(crate::player_folders::DIR)))
        else {
            open_ready(p.to_path_buf());
            return;
        };
        // 你加入的資料夾裡的歌：先在背景整個複製過來（可能在記憶卡或雲端，要好幾秒），好了才換歌——
        // 這段時間目前這首照播、畫面照動，那一列畫讀取中的圖案；期間又點了別首就只開最後點的
        let copying = crate::player_folders::needs_copy(&dir, p);
        if copying {
            ST.with(|st| st.borrow_mut().opening = Some(p.to_path_buf()));
            crate::intent::toast_short(&crate::tc(
                "Player",
                "",
                "正在從您加入的資料夾讀取這首歌曲…",
            ));
            if let Some(u) = crate::android::player_view() {
                push_queue(&u);
            }
        }
        let p = p.to_path_buf();
        std::thread::spawn(move || {
            let r = crate::player_folders::materialize(&dir, &p);
            let _ = slint::invoke_from_event_loop(move || {
                if OPEN_TURN.load(Ordering::SeqCst) != turn {
                    return;
                }
                ST.with(|st| st.borrow_mut().opening = None);
                match r {
                    Ok(_) => open_ready(p),
                    Err(e) => {
                        let msg = e.text();
                        crate::say!("加入的資料夾：{msg}");
                        crate::intent::toast(&msg);
                        // 留在目前這首：清單的「播放中」標回它
                        ST.with(|st| {
                            if let Some(now) = crate::android::audio() {
                                st.borrow_mut().queue.stay(Path::new(&now));
                            }
                        });
                        if let Some(u) = crate::android::player_view() {
                            push_queue(&u);
                        }
                    }
                }
            });
        });
    }
}

/// 第幾次換歌（準備好的時候不是最後一次就不開）。
#[cfg(target_os = "android")]
static OPEN_TURN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 檔案準備好了：結束這一輪、用它開。
#[cfg(target_os = "android")]
fn open_ready(p: PathBuf) {
    if let Ok(mut g) = crate::android::PENDING_OPEN.lock() {
        *g = Some(vec![p]);
    }
    crate::android::kick_open();
}

fn save_queue(config_dir: Option<&Path>, pos_ms: i64) {
    let Some(d) = config_dir.filter(|_| !crate::restoring::on()) else {
        return;
    };
    let json = ST.with(|st| {
        let st = st.borrow();
        let mut j = player::queue_to_json(&st.queue, pos_ms);
        j["info_level"] = serde_json::json!(st.info_level);
        j["info_custom"] = serde_json::json!(st.info_custom);
        j["folders"] = serde_json::json!(st.folders);
        j
    });
    // records/ 由 write_atomic 自己建
    let r = karastella_core::sandbox::ConfigDir::open(d, false)
        .and_then(|cd| cd.write_atomic(RECORD, json.to_string().as_bytes()));
    if let Err(e) = r {
        crate::say!("播放器：清單記不了（{}）", e.code);
    }
}

/// 記住的清單（App 重開後還原；第一輪才讀）。回要開的那一首（目前沒在播別首時）。
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn restore(config_dir: &Path) -> Option<PathBuf> {
    use karastella_core::sandbox::{ConfigDir, ReadFailure};
    let cd = ConfigDir::open(config_dir, false).ok()?;
    let bytes = match cd.read(RECORD, 1 << 20) {
        Ok(b) => b,
        // 沒有紀錄（復原之後，還原之前本來就沒有）：記憶體裡的也清掉，不然等一下又寫回去
        Err(ReadFailure::Io(e)) if e.code == "io.not_found" => {
            ST.with(|st| {
                let (mut st, new) = (st.borrow_mut(), State::default());
                st.queue = new.queue;
                st.info_custom = new.info_custom;
                st.info_level = new.info_level;
                st.info_level_read = new.info_level_read;
                st.folders = new.folders;
            });
            return None;
        }
        Err(_) => return None,
    };
    let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let (q, _) = player::queue_from_json(&v);
    ST.with(|st| {
        let mut st = st.borrow_mut();
        st.queue = q;
        if let Some(a) = v.get("info_custom").and_then(serde_json::Value::as_array) {
            let keys: Vec<String> = a
                .iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect();
            st.info_custom = crate::player_info::custom_keys(&keys);
        }
        if let Some(l) = v.get("info_level").and_then(serde_json::Value::as_i64) {
            st.info_level = i32::try_from(l.clamp(0, 3)).unwrap_or(1);
            st.info_level_read = true;
        }
        if let Some(a) = v.get("folders").and_then(serde_json::Value::as_array) {
            st.folders = a
                .iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .filter(|t| t.starts_with("content://"))
                .collect();
        }
        st.queue.now().cloned()
    })
}

/// 這首播完了（`tap_screen` 的播完判定呼叫）：照重播換下一首；換了回 true。
pub(crate) fn finished() -> bool {
    let next = ST.with(|st| {
        let mut st = st.borrow_mut();
        st.queue
            .finished()
            .and_then(|i| st.queue.items.get(i).cloned())
    });
    match next {
        Some(p) => {
            open_song(&p);
            true
        }
        None => false,
    }
}

/// 接上一輪的視窗。回傳的計時器要跟著這一輪活著。
/// 畫面留邊（`[player] safe_area`；auto 時照裝置是不是電視；design/player §6.4）。
fn apply_safe_area(ui: &LyricsView, dir: Option<&Path>) {
    let layer = dir.map(load_layer);
    #[cfg(target_os = "android")]
    let tv = crate::intent::is_tv();
    #[cfg(not(target_os = "android"))]
    let tv = false;
    let on = crate::player_focus::safe_area(layer.as_ref(), tv);
    crate::say!("畫面留邊：{}（電視 {tv}）", if on { "留" } else { "不留" });
    crate::player_focus::apply_safe_area(ui, on);
}

pub(crate) fn attach(ui: &LyricsView, ctx: Ctx) -> slint::Timer {
    ui.global::<crate::Kit>().set_touch(true);
    crate::settings_dpad::keep_focus_after_windows(ui);
    let g = ui.global::<crate::Player>();
    g.set_on(true);
    // 選單「關於 …」的產品名稱（核心 brand；我方的 Android 建置是官方建置）
    g.set_app_name(karastella_core::brand::in_sentence().into());
    g.set_can_licenses(cfg!(all(target_os = "android", kt_studio_ui)));
    g.set_can_display(cfg!(target_os = "android") && ctx.config_dir.is_some());
    g.set_can_edit_other(cfg!(all(target_os = "android", kt_studio)) && ctx.config_dir.is_some());
    // 讀取中的圖案：樣式照設定（[player] loading_style）；系統關了動畫時畫靜止的
    g.set_loading_style(loading_style(
        ctx.config_dir.as_deref().map(load_layer).as_ref(),
    ));
    #[cfg(target_os = "android")]
    g.set_loading_still(crate::intent::animations_off());
    // 設定是「浮動歌詞開」但權限被收回了：不主動帶去系統設定，說一聲為什麼沒出現
    #[cfg(target_os = "android")]
    if ctx
        .config_dir
        .as_deref()
        .is_some_and(crate::android::floating_setting)
        && crate::intent::overlay_granted() == Some(false)
    {
        g.set_status(crate::tc("Player", "", "浮動歌詞尚未取得權限，請至設定重新開啟").into());
    }
    apply_safe_area(ui, ctx.config_dir.as_deref());
    let workdir = std::env::current_dir().ok();
    // 第一輪：音樂資料夾當選歌的最上層（讀得到才用；讀不到用 App 資料夾），這首排進清單
    ST.with(|st| {
        let mut st = st.borrow_mut();
        if st.root.is_none() {
            // 加入的資料夾清單第一輪就讀（從分享進來時不經 restore；沒讀就存檔會把它清空）
            st.folders = load_folders(ctx.config_dir.as_deref());
            // 第一個儲存位置當來源（Android＝內部儲存，先停在 Music；其他平台＝App 資料夾）
            st.vols = volumes(workdir.as_deref(), &st.folders);
            st.root = st
                .vols
                .first()
                .map(|v| v.1.clone())
                .or_else(|| workdir.clone());
            #[cfg(target_os = "android")]
            {
                let music = Path::new(crate::tablet_settings::MUSIC_DIR);
                if st.dir.is_none()
                    && st.root.as_deref().is_some_and(|r| music.starts_with(r))
                    && std::fs::read_dir(music).is_ok()
                {
                    st.dir = Some(music.to_path_buf());
                }
            }
        }
        if let Some(a) = &ctx.audio
            && !st.queue.mark(a)
        {
            st.queue.add(a.clone());
            let i = st.queue.items.len() - 1;
            st.queue.go(i);
        }
    });
    // 這首的資訊
    // 歌詞在哪、同步到什麼程度在背景找（歌詞資料夾很大時要好幾秒），好了才補上（下面的 song-info）
    let audio = ctx.audio.clone();
    ST.with(|st| {
        let mut st = st.borrow_mut();
        st.edit_path = None;
        st.edit_audio = audio.clone();
        st.opening = None;
    });
    if let Some(a) = &audio {
        g.set_title(file_title(a).into());
        g.set_sync(sync_code(ST.with(|st| st.borrow().sync.get(a).copied())));
        g.set_lyric_from(SharedString::new());
    } else {
        g.set_title(crate::tc("Player", "", "（範例）").into());
        g.set_sync(0);
    }
    g.set_length(mmss(f64::from(ctx.end_ms)).into());
    // 「編輯」＝這首的歌詞檔在 Studio 開、疊在播放器上（design/tablet-adaptation §9 A-5）；內嵌在音檔裡的沒有檔可開。
    // Studio 只在 android-studio 時編進來
    #[cfg(all(target_os = "android", feature = "android-studio"))]
    {
        g.set_can_edit(false);
        // 在 Studio 換了介面語言、選「現在重新啟動」：畫面重建好之後把 Studio 開回來
        slint::Timer::single_shot(
            std::time::Duration::ZERO,
            crate::studio_app::reopen_on_android,
        );
        let (w, cfg) = (ui.as_weak(), ctx.config_dir.clone());
        g.on_open_edit(move || {
            let Some(p) = ST.with(|st| st.borrow().edit_path.clone()) else {
                return;
            };
            let mut argv = Vec::new();
            if let Some(d) = &cfg {
                argv.push("--config-dir".to_string());
                argv.push(d.to_string_lossy().into_owned());
            }
            // 這份歌詞的那一首也帶過去；播放器先暫停（兩邊不一起出聲）
            if let Some(a) = ST.with(|st| st.borrow().edit_audio.clone()) {
                argv.push("--with-audio".to_string());
                argv.push(a.to_string_lossy().into_owned());
            }
            if let Some(u) = w.upgrade()
                && u.global::<crate::Player>().get_playing()
            {
                u.global::<crate::Player>().invoke_play_pause();
            }
            argv.push(p.to_string_lossy().into_owned());
            crate::say!("Studio：開 {}", p.display());
            if let Err(e) = crate::studio_app::open_on_android(argv) {
                crate::say!("Studio 開不起來：{e}");
            }
        });
    }
    #[cfg(not(all(target_os = "android", feature = "android-studio")))]
    g.set_can_edit(false);
    // 資訊分頁（§5.5）：程度照記住的（沒有記錄＝中等）；這首的標籤與格式在背景讀，好了才排
    let level = ST.with(|st| {
        let mut st = st.borrow_mut();
        if !st.info_level_read {
            st.info_level_read = true;
            st.info_level = 1;
        }
        st.info = None;
        st.end_ms = ctx.end_ms;
        st.info_level
    });
    let wanted = INFO_TURN.begin();
    g.set_info_ready(true);
    g.set_info_level(level);
    // 多個清單（§5.3 C1）：每一輪重讀 playlists/（別處加了清單檔也看得到）
    g.set_lists_ready(true);
    if let Some(d) = workdir.as_deref() {
        refresh_lists(d, None);
    }
    g.set_info(ModelRc::new(VecModel::from(Vec::<crate::PInfoRow>::new())));
    if let Some(a) = audio.clone() {
        look_up_song(ui, a, ctx.end_ms, workdir.clone(), wanted);
    }
    g.set_speed(ui.get_tap_speed());
    push_queue(ui);
    // 還原的清單、從別處加進來的歌：還沒算過同步程度的在背景補（換了一首就重新開始，算過的不重算）
    {
        use std::sync::atomic::{AtomicU64, Ordering};
        static ROUND: AtomicU64 = AtomicU64::new(0);
        let round = ROUND.fetch_add(1, Ordering::SeqCst) + 1;
        let todo = ST.with(|st| {
            let st = st.borrow();
            let new = st.queue.items.iter().filter(|p| !st.sync.contains_key(*p));
            new.map(|p| (p.clone(), true)).collect()
        });
        sync_in_background(ui, todo, std::env::current_dir().ok(), move || {
            ROUND.load(Ordering::SeqCst) != round
        });
    }

    // 傳輸
    let tp = ctx.toggle_play.clone();
    g.on_play_pause(move || {
        // 你自己按的：之後的插播結束、接回耳機不會自動播（design/player §5.8）
        #[cfg(target_os = "android")]
        media::user_toggled();
        tp()
    });
    #[cfg(target_os = "android")]
    media::begin(ctx.config_dir.as_deref());
    let w = ui.as_weak();
    g.on_seek(move |forward| {
        if let Some(u) = w.upgrade() {
            let k = if forward { "." } else { "," };
            crate::player_focus::from_code(|| {
                u.invoke_key(k.into(), false, false);
            });
        }
    });
    let (pl, end) = (ctx.player.clone(), ctx.end_ms);
    g.on_seek_to(move |f| {
        let ms = f64::from(f.clamp(0.0, 1.0)) * f64::from(end);
        let frame = (ms * f64::from(pl.sample_rate()) / 1000.0) as u64;
        pl.send(karastella_audio::Command::Seek(frame));
    });
    let (pl, cfg) = (ctx.player.clone(), ctx.config_dir.clone());
    g.on_prev(move || {
        let pos = pl
            .position()
            .map_or(0.0, |p| pl.clock().frame_to_ms(p.frame));
        let (target, same) = ST.with(|st| {
            let mut st = st.borrow_mut();
            let before = st.queue.playing();
            let i = st.queue.skip_prev(pos as i64);
            let same = st.queue.playing() == before;
            (i.and_then(|i| st.queue.items.get(i).cloned()), same)
        });
        if same {
            pl.send(karastella_audio::Command::Seek(0));
        } else if let Some(p) = target {
            save_queue(cfg.as_deref(), 0);
            open_song(&p);
        }
    });
    let cfg = ctx.config_dir.clone();
    g.on_next(move || {
        let target = ST.with(|st| {
            let mut st = st.borrow_mut();
            st.queue
                .skip_next()
                .and_then(|i| st.queue.items.get(i).cloned())
        });
        if let Some(p) = target {
            save_queue(cfg.as_deref(), 0);
            open_song(&p);
        }
    });
    let w = ui.as_weak();
    g.on_cycle_repeat(move || {
        ST.with(|st| {
            let mut st = st.borrow_mut();
            st.queue.repeat = st.queue.repeat.cycle();
        });
        if let Some(u) = w.upgrade() {
            push_queue(&u);
        }
    });
    // 隨機播放：開關跟著播放清單一起記住；洗牌的種子用現在的時間
    let w = ui.as_weak();
    g.on_toggle_shuffle(move || {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| d.as_nanos() as u64 | 1);
        ST.with(|st| {
            let mut st = st.borrow_mut();
            let on = !st.queue.shuffle;
            st.queue.set_shuffle(on, seed);
        });
        if let Some(u) = w.upgrade() {
            push_queue(&u);
        }
    });
    let (sp, w) = (ctx.set_speed.clone(), ui.as_weak());
    g.on_cycle_speed(move || {
        sp(0);
        if let Some(u) = w.upgrade() {
            u.global::<crate::Player>().set_speed(u.get_tap_speed());
        }
    });
    let et = ctx.enter_tap.clone();
    g.on_open_tap(move || et());

    // 清單的其餘操作（§5.9）：長按的選單、多選、排序、手動排序、改名
    listops::wire(ui, workdir.clone(), ctx.config_dir.clone());

    // 選歌的搜尋（§5.10）
    let (w, wd) = (ui.as_weak(), workdir.clone());
    g.on_search_edited(move |t| {
        if let Some(u) = w.upgrade() {
            find::edited(&u, t.to_string(), wd.clone());
        }
    });

    // 選欄位（§5.11）：勾了即時生效、記住；至少留一欄
    let (w, cfg) = (ui.as_weak(), ctx.config_dir.clone());
    g.on_field_toggle(move |key| {
        let changed = ST.with(|st| {
            let mut st = st.borrow_mut();
            let mut keys = crate::player_info::custom_keys(&st.info_custom);
            let ok = crate::player_info::toggle_custom(&mut keys, &key);
            st.info_custom = keys;
            ok
        });
        if let Some(u) = w.upgrade() {
            if !changed {
                u.global::<crate::Player>()
                    .set_status(crate::tc("Player", "", "至少要留一欄").into());
            }
            push_fields(&u);
            push_info(&u);
        }
        save_queue(cfg.as_deref(), 0);
    });
    let (w, cfg) = (ui.as_weak(), ctx.config_dir.clone());
    g.on_fields_reset(move || {
        ST.with(|st| st.borrow_mut().info_custom = Vec::new());
        if let Some(u) = w.upgrade() {
            push_fields(&u);
            push_info(&u);
        }
        save_queue(cfg.as_deref(), 0);
    });
    let w = ui.as_weak();
    g.on_fields_done(move || {
        if let Some(u) = w.upgrade() {
            u.global::<crate::Player>().set_fields_open(false);
        }
    });

    // 清單
    let (w, cfg) = (ui.as_weak(), ctx.config_dir.clone());
    g.on_queue_pick(move |i| {
        // 多選中：點一首＝勾或取消（不播）
        if let Some(u) = w.upgrade()
            && listops::toggle_if_selecting(&u, i)
        {
            return;
        }
        let target = ST.with(|st| {
            let mut st = st.borrow_mut();
            let i = usize::try_from(i).ok()?;
            if st.list_index > 0 {
                // 清單裡點一首：播放中換成這個清單、從這一首開始（記住從哪個清單播，§5.3 C1）
                let name = st.lists.get(st.list_index - 1)?.0.clone();
                let items = st.list_items.clone();
                (i < items.len()).then(|| {
                    st.queue.play(items, i);
                    st.source = Some(name);
                    st.queue.items[i].clone()
                })
            } else {
                (i < st.queue.items.len()).then(|| {
                    st.queue.go(i);
                    st.queue.items[i].clone()
                })
            }
        });
        if let Some(p) = target {
            save_queue(cfg.as_deref(), 0);
            open_song(&p);
        }
        if let Some(u) = w.upgrade() {
            push_queue(&u);
        }
    });
    let (w, cfg) = (ui.as_weak(), ctx.config_dir.clone());
    let wd = workdir.clone();
    g.on_queue_remove(move |i| {
        let in_list = ST.with(|st| st.borrow().list_index > 0);
        if in_list {
            // 清單裡移除一首：改寫那個清單檔（工作資料夾）
            let saved = ST.with(|st| {
                let mut st = st.borrow_mut();
                let i = usize::try_from(i).ok()?;
                if i >= st.list_items.len() {
                    return None;
                }
                st.list_items.remove(i);
                let name = st.lists.get(st.list_index - 1)?.0.clone();
                Some((name, st.list_items.clone()))
            });
            if let (Some((name, items)), Some(d)) = (saved, wd.as_deref())
                && let Err(e) = player::save_m3u8(d, &name, &items, &|_| None)
            {
                crate::say!("播放器：清單 {name} 存不了（{e}）");
            }
            if let Some(u) = w.upgrade() {
                push_queue(&u);
            }
            return;
        }
        ST.with(|st| {
            if let Ok(i) = usize::try_from(i) {
                st.borrow_mut().queue.remove(i);
            }
        });
        save_queue(cfg.as_deref(), 0);
        if let Some(u) = w.upgrade() {
            push_queue(&u);
        }
    });

    // 選歌的路線（§5.3 C2）：資料夾／媒體庫／清單
    let (w, wd) = (ui.as_weak(), workdir.clone());
    g.on_browse_route_set(move |r| {
        let Some(u) = w.upgrade() else {
            return;
        };
        // 換路線：搜尋收起（範圍跟著路線）
        if find::active() {
            find::clear(&u);
        }
        ST.with(|st| st.borrow_mut().route = r);
        match r {
            1 => {
                // 第一次切到媒體庫才查。Android 沒有「音樂與音訊」權限時先出授權說明卡（android-flows §4.2）；
                // 允許了就收卡、接著查
                // 每次切過去都重查（新加的歌、拔掉的 SD 卡；android-flows §4.1）
                #[cfg(target_os = "android")]
                match crate::intent::audio_permission() {
                    Some(0) | None => load_library(&u, wd.clone()),
                    Some(state) => perm_card(&u, state, wd.clone()),
                }
                ST.with(|st| st.borrow_mut().lib_stack.clear());
                open_lib(&u, wd.clone());
            }
            2 => {
                if let Some(d) = wd.as_deref() {
                    open_dir(&u, d.join(player::PLAYLIST_DIR), wd.clone());
                }
            }
            _ => {
                let root = ST.with(|st| st.borrow().root.clone());
                if let Some(d) = root {
                    open_dir(&u, d, wd.clone());
                }
            }
        }
    });

    // 來源一列（android-flows §4.1）：媒體庫、我的清單照原本的路線；儲存位置＝換根、到它的最上層
    let (w, wd, cfg_s) = (ui.as_weak(), workdir.clone(), ctx.config_dir.clone());
    g.on_source_pick(move |i| {
        let Some(u) = w.upgrade() else {
            return;
        };
        let pick = ST.with(|st| {
            let st = st.borrow();
            usize::try_from(i)
                .ok()
                .and_then(|i| source_kinds(&st).get(i).cloned())
                .map(|k| match k {
                    Src::Lib => Err(1),
                    Src::Lists => Err(2),
                    Src::Add => Err(-1),
                    Src::Vol(v) => Ok(st.vols[v].1.clone()),
                })
        });
        match pick {
            Some(Err(-1)) => {
                #[cfg(target_os = "android")]
                add_folder(&u, wd.clone(), cfg_s.clone());
            }
            Some(Err(route)) => u.global::<crate::Player>().invoke_browse_route_set(route),
            Some(Ok(dir)) => {
                if find::active() {
                    find::clear(&u);
                }
                ST.with(|st| {
                    let mut st = st.borrow_mut();
                    st.route = 0;
                    st.root = Some(dir.clone());
                });
                open_dir(&u, dir.clone(), wd.clone());
                // 你加入的資料夾：在背景重新走訪（新加的歌、改過的歌詞）
                #[cfg(target_os = "android")]
                {
                    let tree = ST.with(|st| {
                        let st = st.borrow();
                        wd.as_deref().and_then(|w| {
                            st.folders
                                .iter()
                                .find(|t| crate::player_folders::root_of(w, t) == dir)
                                .cloned()
                        })
                    });
                    if let Some(t) = tree {
                        refresh_folder(&u, t, wd.clone());
                    }
                }
            }
            None => {}
        }
        let _ = &cfg_s;
    });
    // 麵包屑：跳回那一層（媒體庫＝往下的路留幾段）
    let (w, wd) = (ui.as_weak(), workdir.clone());
    g.on_crumb_pick(move |k| {
        let Some(u) = w.upgrade() else {
            return;
        };
        let Some(depth) = usize::try_from(k)
            .ok()
            .and_then(|k| ST.with(|st| crumbs_of(&st.borrow()).get(k).map(|c| c.1)))
        else {
            return;
        };
        if ST.with(|st| st.borrow().route == 1) {
            ST.with(|st| st.borrow_mut().lib_stack.truncate(depth));
            open_lib(&u, wd.clone());
            return;
        }
        // 我的清單只有一段：重開清單資料夾
        if ST.with(|st| st.borrow().route == 2) {
            if let Some(w) = wd.as_deref() {
                open_dir(&u, w.join(player::PLAYLIST_DIR), wd.clone());
            }
            return;
        }
        let dir = ST.with(|st| {
            let st = st.borrow();
            let (root, dir) = (st.root.as_deref()?, st.dir.as_deref()?);
            let rel = dir.strip_prefix(root).ok()?;
            Some(
                rel.components()
                    .take(depth)
                    .fold(root.to_path_buf(), |p, c| p.join(c)),
            )
        });
        if let Some(d) = dir {
            open_dir(&u, d, wd.clone());
        }
    });

    // 授權說明卡（android-flows §4.2）：前往授權＝跳系統的權限框（系統不再問時開 App 資訊頁）；
    // 先不要＝收卡；改用「加入資料夾」＝收卡、回到資料夾（加入資料夾在 A-5 第三步接上）
    let w = ui.as_weak();
    g.on_perm_go(move || {
        let kind = w
            .upgrade()
            .map_or(0, |u| u.global::<crate::Player>().get_perm_kind());
        #[cfg(not(target_os = "android"))]
        let _ = kind;
        #[cfg(target_os = "android")]
        if kind == PERM_OVERLAY {
            // 帶去系統設定；允許了由卡上的計時器接著打開
            let _ = crate::intent::overlay(true);
        } else if crate::intent::audio_permission() == Some(2) {
            crate::intent::open_app_info();
        } else {
            crate::intent::request_audio();
        }
    });
    let w = ui.as_weak();
    g.on_perm_close(move || {
        if let Some(u) = w.upgrade() {
            perm_hide(&u);
        }
    });
    let w = ui.as_weak();
    g.on_perm_alt(move || {
        if let Some(u) = w.upgrade() {
            perm_hide(&u);
            // 「＋ 加入資料夾…」那一格（Android 才有；沒有時回到資料夾）
            if !pick_add_folder(&u) {
                u.global::<crate::Player>().invoke_browse_route_set(0);
            }
        }
    });

    // 清單分頁（§5.3 C1）：0＝播放中，其他＝playlists/ 的清單（點了才讀那個檔）
    let w = ui.as_weak();
    g.on_list_pick(move |i| {
        ST.with(|st| {
            let mut st = st.borrow_mut();
            let k = usize::try_from(i).unwrap_or(0);
            st.list_index = if k <= st.lists.len() { k } else { 0 };
            st.list_items = match st.list_index.checked_sub(1).and_then(|k| st.lists.get(k)) {
                Some((_, p)) => player::read_m3u8(p).unwrap_or_default(),
                None => Vec::new(),
            };
        });
        if let Some(u) = w.upgrade() {
            listops::reset(&u);
            push_queue(&u);
        }
    });

    // 選歌
    let (w, wd) = (ui.as_weak(), workdir.clone());
    g.on_browse_closed(|| {
        BROWSE_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });
    g.on_open_browse(move || {
        if let Some(u) = w.upgrade() {
            // 最上層每次打開都重新判斷（SD 卡插拔；android-flows §4.1）：目前這一層不在任何來源底下時回到來源的根
            ST.with(|st| {
                let mut st = st.borrow_mut();
                st.vols = volumes(wd.as_deref(), &st.folders);
                let dir = st.dir.clone().filter(|d| !in_library(d));
                let home = dir.as_deref().and_then(|d| home_of(&st.vols, d));
                if st.route == 0 {
                    match home {
                        Some(h) => st.root = Some(h),
                        None => {
                            if !st
                                .root
                                .as_ref()
                                .is_some_and(|r| st.vols.iter().any(|v| &v.1 == r))
                            {
                                st.root = st.vols.first().map(|v| v.1.clone());
                            }
                            st.dir = st.root.clone();
                        }
                    }
                }
            });
            if ST.with(|st| st.borrow().route == 1) {
                #[cfg(target_os = "android")]
                match crate::intent::audio_permission() {
                    Some(0) | None => load_library(&u, wd.clone()),
                    Some(state) => perm_card(&u, state, wd.clone()),
                }
                open_lib(&u, wd.clone());
                u.global::<crate::Player>().set_browse_open(true);
                return;
            }
            let dir = ST.with(|st| {
                let st = st.borrow();
                st.dir
                    .clone()
                    .filter(|d| !in_library(d))
                    .or_else(|| st.root.clone())
            });
            if let Some(d) = dir {
                open_dir(&u, d, wd.clone());
            }
            u.global::<crate::Player>().set_browse_open(true);
        }
    });
    let (w, wd) = (ui.as_weak(), workdir.clone());
    g.on_browse_up(move || {
        if let Some(u) = w.upgrade() {
            // 搜尋中：返回＝清除搜尋、回到搜尋前那一層；焦點也離開搜尋框，不然左右鍵走不出去。
            // 不放在 `clear` 裡：把字刪到空也會走到那裡，還在打字的人不該被趕出去
            if find::active() {
                find::clear(&u);
                let g = u.global::<crate::Player>();
                g.set_refocus(g.get_refocus().wrapping_add(1));
                return;
            }
            if ST.with(|st| st.borrow().route == 1) {
                ST.with(|st| st.borrow_mut().lib_stack.pop());
                open_lib(&u, wd.clone());
                return;
            }
            let up = ST.with(|st| {
                st.borrow()
                    .dir
                    .as_ref()
                    .and_then(|d| d.parent().map(Path::to_path_buf))
            });
            if let Some(d) = up {
                open_dir(&u, d, wd.clone());
            }
        }
    });
    let (w, wd) = (ui.as_weak(), workdir.clone());
    g.on_browse_pick(move |i| {
        let Some(u) = w.upgrade() else {
            return;
        };
        // 畫面上的第 i 列 → 這一層的第幾項（篩選掉的不算）
        let picked = ST.with(|st| {
            let st = st.borrow();
            let shown: Vec<usize> = st
                .entries
                .iter()
                .enumerate()
                .filter(|(_, e)| match e {
                    Entry::Song { path, .. } => {
                        let s = st.sync.get(path).copied();
                        st.filter == 0 || s.is_none() || filter_ok(st.filter, s)
                    }
                    Entry::LyricOnly { .. } => st.filter != 3,
                    Entry::Playlist { .. } => st.filter == 0,
                    Entry::Folder { .. } => true,
                })
                .map(|(k, _)| k)
                .collect();
            usize::try_from(i)
                .ok()
                .and_then(|i| shown.get(i).copied())
                .map(|k| (k, st.entries[k].clone()))
        });
        let Some((k, e)) = picked else {
            return;
        };
        match e {
            Entry::Folder { path, .. } if in_library(&path) => {
                let key = ST.with(|st| st.borrow().lib_rows.get(k).map(|r| r.key.clone()));
                if let Some(key) = key {
                    ST.with(|st| st.borrow_mut().lib_stack.push(key));
                    open_lib(&u, wd.clone());
                }
            }
            Entry::Folder { path, .. } => open_dir(&u, path, wd.clone()),
            Entry::Song { path, lyric } => {
                ST.with(|st| st.borrow_mut().selected = Some(k));
                let g = u.global::<crate::Player>();
                g.set_selected_title(
                    path.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                        .into(),
                );
                let _ = &path;
                let s = ST.with(|st| st.borrow().sync.get(&path).copied());
                let from = match &lyric {
                    Some(l) => crate::tf(
                        "Player",
                        "歌詞：音檔旁 {0}",
                        &[&l.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default()],
                    ),
                    None if s == Some(Sync::Missing) => crate::tc("Player", "", "歌詞：找不到"),
                    None => crate::tc("Player", "", "歌詞：依歌詞探索尋找"),
                };
                g.set_selected_sub(from.into());
                push_browse(&u);
            }
            Entry::Playlist { path } => {
                let g = u.global::<crate::Player>();
                match player::read_m3u8(&path) {
                    Ok(items) if !items.is_empty() => {
                        let first = items[0].clone();
                        let n = items.len();
                        ST.with(|st| {
                            let mut st = st.borrow_mut();
                            st.queue.play(items, 0);
                            st.source = Some(file_title(&path));
                            // 側欄回到「播放中」（以前停在原本看的清單分頁，看不到剛開的清單）
                            st.list_index = 0;
                            st.list_items.clear();
                        });
                        g.set_status(
                            crate::tf(
                                "Player",
                                "開啟清單：{0}（{1} 首）",
                                &[&file_title(&path), &n.to_string()],
                            )
                            .into(),
                        );
                        g.set_browse_open(false);
                        push_queue(&u);
                        open_song(&first);
                    }
                    Ok(_) => g.set_status(crate::tc("Player", "", "此清單中沒有歌曲").into()),
                    Err(e) => g.set_status(crate::tf("Player", "無法讀取清單：{0}", &[&e]).into()),
                }
            }
            Entry::LyricOnly { path } => {
                ST.with(|st| st.borrow_mut().selected = None);
                let g = u.global::<crate::Player>();
                g.set_status(
                    crate::tf("Player", "{0} 沒有音檔，只有歌詞", &[&file_title(&path)]).into(),
                );
                push_browse(&u);
            }
        }
    });
    let w = ui.as_weak();
    g.on_browse_filter_set(move |f| {
        ST.with(|st| {
            let mut st = st.borrow_mut();
            st.filter = f;
            st.selected = None;
        });
        if let Some(u) = w.upgrade() {
            push_browse(&u);
        }
    });
    let (w, cfg) = (ui.as_weak(), ctx.config_dir.clone());
    g.on_browse_play(move || {
        // 「播放」＝這一層的歌排進清單，從選的那首開始（player.md §1.3）
        let target = ST.with(|st| {
            let mut st = st.borrow_mut();
            let k = st.selected?;
            let sel = match st.entries.get(k)? {
                Entry::Song { path, .. } => path.clone(),
                _ => return None,
            };
            let songs = player::songs_of(&st.entries);
            st.source = if st.route == 1 {
                Some(lib_path_text(&st))
            } else {
                st.dir.as_deref().map(|d| place(d, st.root.as_deref()))
            };
            let start = songs.iter().position(|p| *p == sel).unwrap_or(0);
            st.queue.play(songs, start);
            Some(sel)
        });
        if let Some(p) = target {
            save_queue(cfg.as_deref(), 0);
            if let Some(u) = w.upgrade() {
                u.global::<crate::Player>().set_browse_open(false);
            }
            open_song(&p);
        }
    });
    let (w, cfg) = (ui.as_weak(), ctx.config_dir.clone());
    g.on_browse_add(move || {
        let added = ST.with(|st| {
            let mut st = st.borrow_mut();
            let k = st.selected?;
            let p = match st.entries.get(k)? {
                Entry::Song { path, .. } => path.clone(),
                _ => return None,
            };
            st.queue.add(p.clone());
            Some(p)
        });
        if let Some(p) = added {
            save_queue(cfg.as_deref(), 0);
            if let Some(u) = w.upgrade() {
                u.global::<crate::Player>().set_status(
                    crate::tf("Player", "加到播放清單：{0}", &[&file_title(&p)]).into(),
                );
                push_queue(&u);
            }
        }
    });
    let (w, cfg) = (ui.as_weak(), ctx.config_dir.clone());
    let pl_q = ctx.player.clone();
    g.on_menu(move |id| {
        let Some(u) = w.upgrade() else {
            return;
        };
        let g = u.global::<crate::Player>();
        match id.as_str() {
            // 清單來源那一列的「排序…」（§5.9）
            "list-sort" => listops::open_sort(&u),
            // 選歌這一層是空的時候的按鈕：搜尋找不到＝清除搜尋；否則＝打開設定（沒有存取權）
            "browse-empty" if find::active() => find::clear(&u),
            "browse-empty" => {
                // 沒有「音樂與音訊」權限＝授權說明卡；空的資料夾＝「＋ 加入資料夾…」；其他＝打開設定
                // 在 menu 回呼裡再 invoke_menu 會被 Slint 略過（回呼執行中拿不到自己）：直接開設定
                #[cfg(target_os = "android")]
                if let Some(s) = audio_denied() {
                    perm_card(&u, s, workdir.clone());
                } else if !(ST.with(|st| st.borrow().route == 0) && pick_add_folder(&u)) {
                    open_settings(&u, cfg.clone());
                }
                #[cfg(not(target_os = "android"))]
                u.invoke_open_settings();
            }
            "save-list" => {
                let items = ST.with(|st| st.borrow().queue.items.clone());
                let name = chrono_name(workdir.as_deref());
                let msg = match workdir
                    .as_deref()
                    .map(|d| player::save_m3u8(d, &name, &items, &|_| None))
                {
                    Some(Ok(p)) => {
                        if let Some(d) = workdir.as_deref() {
                            let name = p
                                .file_stem()
                                .map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            refresh_lists(d, Some(&name));
                            push_queue(&u);
                        }
                        crate::tf("Player", "已儲存清單：{0}", &[&p.display().to_string()])
                    }
                    Some(Err(e)) => crate::tf("Player", "無法儲存清單：{0}", &[&e]),
                    None => crate::tc("Player", "", "無法儲存清單：沒有工作資料夾"),
                };
                g.set_status(msg.into());
            }
            #[cfg(target_os = "android")]
            "settings" => open_settings(&u, cfg.clone()),
            #[cfg(not(target_os = "android"))]
            "settings" => u.invoke_open_settings(),
            // 微調的說明…（桌面版系統匣的同一段文字）
            #[cfg(target_os = "android")]
            "nudge-help" => {
                let (title, text) = crate::nudge::help_text();
                crate::shell::info_box(&title, &text);
            }
            // 編輯其他 App 播放的歌詞…（other_song.rs）
            #[cfg(all(target_os = "android", kt_studio))]
            "edit-other" => {
                if let Some(d) = cfg.clone() {
                    edit_other(&u, d);
                }
            }
            // 顯示與這首的設定…（桌面版在系統匣選單裡的快速切換）
            #[cfg(target_os = "android")]
            "display" => {
                if let Some(d) = cfg.as_deref() {
                    songmenu::open(&u, d);
                }
            }
            // 時間微調列（打開在 Slint 那邊，這裡只記一行）
            "nudge" => crate::say!("時間微調列：打開（選單）"),
            // 改選歌詞：設定頁的改選歌詞列（和浮動歌詞通知的「改選歌詞」同一個流程，PV-309）；選了之後重開這首
            "lyrics-choose" =>
            {
                #[cfg(target_os = "android")]
                match current_audio() {
                    Some(a) => {
                        u.invoke_open_settings();
                        crate::tablet_settings::request_choose(
                            serde_json::json!({ "path": a.to_string_lossy() }).to_string(),
                        );
                    }
                    None => {
                        g.set_status(crate::tc("Player", "", "內建範例沒有可改選的歌詞").into())
                    }
                }
            }
            // 開啟清單：選歌切到「我的清單」這個來源（PV-468；原本直接開 playlists/ 資料夾，來源列亮的是「裝置記憶體」、
            // 麵包屑一路列到 files › playlists）；別處的 .m3u8 在選歌裡一樣點得到
            "open-list" => {
                if let Some(d) = workdir.as_deref().map(|d| d.join(player::PLAYLIST_DIR))
                    && d.is_dir()
                {
                    g.invoke_browse_route_set(2);
                    g.set_browse_open(true);
                } else {
                    g.set_status(
                        crate::tc("Player", "", "尚未儲存清單（檔案 ▸ 存成清單…）").into(),
                    );
                }
            }
            "floating" => {
                #[cfg(target_os = "android")]
                {
                    let on = !crate::android::floating();
                    // 還沒有「顯示在其他應用程式上層」：先出說明卡，允許了自己接著打開（android-flows §4.2）
                    if on && crate::intent::overlay_granted() == Some(false) {
                        overlay_card(&u, None);
                        return;
                    }
                    match crate::intent::overlay(on) {
                        Some(true) | None if !on => {
                            crate::android::set_floating(false);
                            g.set_status(crate::tc("Player", "", "浮動歌詞：關").into());
                        }
                        Some(true) => {
                            crate::android::set_floating(true);
                            g.set_status(crate::tc("Player", "", "浮動歌詞：開").into());
                        }
                        _ => g.set_status(
                            crate::tc("Player", "", "要先允許「顯示在其他應用程式上層」，再按一次")
                                .into(),
                        ),
                    }
                }
            }
            // Slint 免版稅授權 §2 的署名（PAD-2 A：Android 版的「關於」放 Slint 署名）
            // 自訂的「選欄位…」：選欄位的畫面還沒畫藍圖（PV-421），先用預設的幾個
            // 「自訂」的選欄位（§5.11）
            "info-fields" => {
                push_fields(&u);
                g.set_fields_open(true);
            }
            "about" => {
                let text = format!(
                    "{} {} · Made with Slint",
                    karastella_core::brand::substitute("{app}"),
                    karastella_core::brand::version_label().0
                );
                #[cfg(all(target_os = "android", kt_studio_ui))]
                crate::backup_ui::about(&text);
                #[cfg(not(all(target_os = "android", kt_studio_ui)))]
                g.set_status(text.into());
            }
            #[cfg(all(target_os = "android", kt_studio_ui))]
            "licenses" => crate::about::show_licenses(),
            // 結束（PV-414）：Android 關浮動歌詞與 Activity、桌面版直接結束迴圈；清單先記一次（下次開還原得到）
            "quit" => {
                let ms = pl_q
                    .position()
                    .map_or(0.0, |p| pl_q.clock().frame_to_ms(p.frame));
                save_queue(cfg.as_deref(), ms as i64);
                #[cfg(target_os = "android")]
                {
                    crate::android::set_floating(false);
                    crate::intent::quit();
                }
                crate::say!("播放器：結束");
                let _ = slint::quit_event_loop();
            }
            other => {
                crate::say!("播放器：選單 {other}（還沒接）");
                g.set_status(crate::tc("Player", "", "此功能尚未提供。").into());
            }
        }
        let _ = &cfg;
    });

    // 每 0.2 秒更新位置與進度；每 10 秒記一次清單（App 被系統收掉時還原得到大概的位置）
    let timer = slint::Timer::default();
    let (pl, w, end, cfg) = (
        ctx.player.clone(),
        ui.as_weak(),
        ctx.end_ms,
        ctx.config_dir.clone(),
    );
    let tick = std::cell::Cell::new(0u32);
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(200),
        move || {
            let Some(u) = w.upgrade() else {
                return;
            };
            let g = u.global::<crate::Player>();
            let (ms, playing) = pl.position().map_or((0.0, false), |p| {
                (pl.clock().frame_to_ms(p.frame), p.playing)
            });
            // 通知區與鎖定畫面的播放控制（design/player §5.2、§5.8）
            #[cfg(target_os = "android")]
            media::tick(&u, &pl, ms, playing, end);
            g.set_position(mmss(ms).into());
            g.set_playing(playing);
            g.set_progress(if end > 0 {
                (ms / f64::from(end)).clamp(0.0, 1.0) as f32
            } else {
                0.0
            });
            let n = tick.get() + 1;
            tick.set(n);
            // 資訊分頁切了程度：重排、記住（design/player §5.7）
            let lv = g.get_info_level();
            if ST.with(|st| st.borrow().info_level != lv) {
                ST.with(|st| st.borrow_mut().info_level = lv);
                push_info(&u);
                save_queue(cfg.as_deref(), ms as i64);
            }
            if n.is_multiple_of(50) {
                save_queue(cfg.as_deref(), ms as i64);
            }
        },
    );
    // 換歌前開著的設定畫面、清單的開合照上一輪（[`park`]）
    unpark(ui, ctx.config_dir.as_deref());
    timer
}

/// 通知區與鎖定畫面的播放控制（design/player §5.2）：狀態交給 Java 的 `PlaybackService`
/// （媒體工作階段＋媒體通知＋前景服務），通知區、耳機按鍵的指令與音訊焦點、裝置變化的事件照 `media_focus` 處置（§5.8）。
#[cfg(target_os = "android")]
mod media {
    use std::cell::{Cell, RefCell};
    use std::time::{Duration, Instant};

    use slint::ComponentHandle;

    use crate::media_focus::{self, Action, Why};

    thread_local! {
        static CFG: Cell<media_focus::Cfg> = const { Cell::new(media_focus::DEFAULT) };
        /// 是因為哪一類情境才暫停或壓低的（只有這樣才自動恢復）
        static WHY: Cell<Option<Why>> = const { Cell::new(None) };
        /// 等著恢復（插播結束後約 1 秒）：你在這段時間自己按了，就不恢復
        static PENDING: Cell<bool> = const { Cell::new(false) };
        static RESUME: slint::Timer = slint::Timer::default();
        static RAMP: slint::Timer = slint::Timer::default();
        /// 上次交出去的狀態（不含位置）與那時的位置、時刻：變了或位置跳了才再交
        static SENT: RefCell<(String, f64, Option<Instant>)> = const { RefCell::new((String::new(), 0.0, None)) };
        /// 上次交出去的封面（共用那一份的位址；0＝沒有封面）；`None`＝這一輪還沒交過
        static SENT_ART: Cell<Option<usize>> = const { Cell::new(None) };
        /// 上次交出去的「要最高更新率」（PV-429）；`None`＝還沒交過
        static SENT_HR: Cell<Option<bool>> = const { Cell::new(None) };
    }

    /// 每一輪（一首歌）開始：讀設定（設定頁改了下一首生效）、重交狀態。
    pub(super) fn begin(config_dir: Option<&std::path::Path>) {
        let layer = config_dir.and_then(|d| {
            let cd = karastella_core::sandbox::ConfigDir::open(d, false).ok()?;
            Some(karastella_core::settings::store::load(&cd).layer)
        });
        CFG.with(|c| c.set(media_focus::cfg_of(layer.as_ref())));
        SENT.with(|s| s.borrow_mut().0.clear());
        SENT_ART.with(|s| s.set(None));
    }

    pub(super) fn user_toggled() {
        WHY.with(|w| w.set(None));
        PENDING.with(|p| p.set(false));
    }

    pub(super) fn tick(
        u: &crate::LyricsView,
        pl: &std::rc::Rc<karastella_audio::Player>,
        ms: f64,
        playing: bool,
        end: u32,
    ) {
        let g = u.global::<crate::Player>();
        let cfg = CFG.with(Cell::get);
        let tr = |s: &str| crate::tc("Player", "", s);
        // 播放中維持最高更新率、暫停交還（PV-429；變了才交）
        if SENT_HR.with(Cell::get) != Some(playing) && crate::intent::high_refresh(playing) {
            SENT_HR.with(|s| s.set(Some(playing)));
        }
        // 曲名、演出者、專輯：資訊分頁讀到的標籤（還沒讀好或沒有時用檔名、空的）
        let (title, artist, album) = super::ST.with(|st| {
            let st = st.borrow();
            let t = st.info.as_ref().map(|i| &i.tags);
            let j = |v: Option<&Vec<String>>| v.map(|v| v.join("、")).unwrap_or_default();
            (
                j(t.map(|t| &t.title)),
                j(t.map(|t| &t.artist)),
                j(t.map(|t| &t.album)),
            )
        });
        let title = if title.is_empty() {
            g.get_title().to_string()
        } else {
            title
        };
        // 封面（§5.2）：換了才交（沒有封面＝交空的，Java 用 App 圖示）
        let art = super::ST.with(|st| st.borrow().info.as_ref().and_then(|i| i.tags.cover.clone()));
        let art_key = art
            .as_ref()
            .map_or(0, |a| std::sync::Arc::as_ptr(a) as usize);
        if SENT_ART.with(Cell::get) != Some(art_key)
            && crate::intent::media_art(art.as_ref().map_or(&[][..], |a| a.data.as_slice()))
        {
            SENT_ART.with(|s| s.set(Some(art_key)));
        }
        let fixed = serde_json::json!({
            "title": title,
            "artist": artist,
            "album": album,
            "duration": end,
            "playing": playing,
            "speed": pl.position().map_or(1.0, |p| p.rate),
            "duck_pauses": cfg.duck != media_focus::Mode::Duck,
            "labels": {
                "channel": tr("播放控制"),
                "prev": tr("上一首"),
                "next": tr("下一首"),
                "play": tr("播放"),
                "pause": tr("暫停"),
            },
        });
        let key = fixed.to_string();
        let send = SENT.with(|s| {
            let s = s.borrow();
            // 播放中位置照時間往前推；差超過 1.5 秒（跳轉、卡住）才重交，媒體工作階段自己推進度條
            let expect = match s.2 {
                Some(t) if playing => s.1 + t.elapsed().as_secs_f64() * 1000.0,
                _ => s.1,
            };
            s.0 != key || (ms - expect).abs() > 1_500.0
        });
        if send {
            let mut j = fixed;
            j["position"] = serde_json::json!(ms as u64);
            if crate::intent::media_update(&j.to_string()) {
                SENT.with(|s| *s.borrow_mut() = (key, ms, Some(Instant::now())));
            }
        }
        // 指令與事件（一次最多 8 筆，避免卡住畫面）
        for _ in 0..8 {
            let Some(ev) = crate::intent::take_media_event() else {
                break;
            };
            // Studio 開著：耳機與通知的播放鍵給 Studio，播放器不在後面出聲、不換歌
            #[cfg(kt_studio)]
            if crate::studio_app::media_on_android(&ev) {
                continue;
            }
            handle(u, pl, &ev, playing, end, &cfg);
        }
    }

    fn handle(
        u: &crate::LyricsView,
        pl: &std::rc::Rc<karastella_audio::Player>,
        ev: &str,
        playing: bool,
        end: u32,
        cfg: &media_focus::Cfg,
    ) {
        let g = u.global::<crate::Player>();
        match ev {
            "play" if !playing => g.invoke_play_pause(),
            "pause" if playing => g.invoke_play_pause(),
            "toggle" => g.invoke_play_pause(),
            "play" | "pause" => {}
            "next" => g.invoke_next(),
            "prev" => g.invoke_prev(),
            _ if ev.starts_with("seek:") => {
                if let Ok(t) = ev["seek:".len()..].parse::<f64>()
                    && end > 0
                {
                    g.invoke_seek_to((t / f64::from(end)) as f32);
                }
            }
            _ => {
                let Some(e) = media_focus::Event::parse(ev) else {
                    crate::say!("播放控制：不認得的事件 {ev}");
                    return;
                };
                let why = WHY.with(Cell::get);
                let (act, next) = media_focus::decide(cfg, e, playing, why);
                crate::say!("播放控制：{ev} → {act:?}（{why:?} → {next:?}）");
                match act {
                    Action::Pause => g.invoke_play_pause(),
                    Action::Duck => pl.set_gain(0.2),
                    Action::Unduck => pl.set_gain(1.0),
                    Action::Resume => resume(u, pl),
                    Action::Warn => crate::intent::toast(&crate::tc(
                        "Player",
                        "",
                        "耳機已中斷連線，改由喇叭播放（可在通知中暫停）。",
                    )),
                    Action::None => {}
                }
                // 暫停是經過 play_pause 的（會清掉記號），之後才記這一次的
                WHY.with(|w| w.set(next));
            }
        }
    }

    /// 插播結束：先等約 1 秒、音量由小漸大（§5.8）。
    fn resume(u: &crate::LyricsView, pl: &std::rc::Rc<karastella_audio::Player>) {
        PENDING.with(|p| p.set(true));
        let (w, pl) = (u.as_weak(), pl.clone());
        RESUME.with(|t| {
            t.start(
                slint::TimerMode::SingleShot,
                Duration::from_millis(1_000),
                move || {
                    if !PENDING.with(Cell::get) {
                        return;
                    }
                    PENDING.with(|p| p.set(false));
                    let Some(u) = w.upgrade() else {
                        return;
                    };
                    if pl.position().is_some_and(|p| p.playing) {
                        return;
                    }
                    pl.set_gain(0.0);
                    u.global::<crate::Player>().invoke_play_pause();
                    let pl = pl.clone();
                    let step = Cell::new(0u32);
                    RAMP.with(|r| {
                        r.start(
                            slint::TimerMode::Repeated,
                            Duration::from_millis(50),
                            move || {
                                let n = step.get() + 1;
                                step.set(n);
                                pl.set_gain((n as f32 / 20.0).min(1.0));
                                if n >= 20 {
                                    RAMP.with(slint::Timer::stop);
                                }
                            },
                        );
                    });
                },
            );
        });
    }
}

/// 媒體庫的分類名稱（繁中原文；畫面上照介面語言翻）。
fn category_name(c: crate::library::Category) -> &'static str {
    use crate::library::Category as C;
    match c {
        C::AlbumArtist => "專輯演出者",
        C::Artist => "演出者",
        C::Album => "專輯",
        C::Genre => "類型",
        C::Year => "年份",
        C::Recent => "最近加入",
    }
}

/// 名稱是空的那一組。
fn unknown_name(s: &str) -> String {
    if s.is_empty() {
        crate::tc("Player", "", "（未知）")
    } else {
        s.to_owned()
    }
}

/// 選歌的路徑列（媒體庫）：「媒體庫 › 專輯演出者 › 某人 › 某專輯」。
fn lib_path_text(st: &State) -> String {
    lib_parts(st).join(" › ")
}

/// 媒體庫往下的路，一段一段（第 k 段＝`lib_stack` 留 k 段）。
fn lib_parts(st: &State) -> Vec<String> {
    let mut parts = vec![crate::tc("Player", "", "媒體庫")];
    let cat = st
        .lib_stack
        .first()
        .and_then(|s| s.parse::<usize>().ok())
        .and_then(|i| crate::library::CATEGORIES.get(i).copied());
    if let Some(c) = cat {
        parts.push(crate::tc("Player", "", category_name(c)));
    }
    parts.extend(st.lib_stack.iter().skip(1).map(|k| unknown_name(k)));
    parts
}

/// 選歌的來源（android-flows §4.1）：媒體庫（Android）、各個儲存位置、我的清單。
#[derive(Clone, Debug, PartialEq)]
enum Src {
    Lib,
    Vol(usize),
    Lists,
    /// 「＋ 加入資料夾…」（系統的選資料夾畫面）
    Add,
}

fn source_kinds(st: &State) -> Vec<Src> {
    let mut v = Vec::new();
    if cfg!(target_os = "android") {
        v.push(Src::Lib);
    }
    v.extend((0..st.vols.len()).map(Src::Vol));
    v.push(Src::Lists);
    if cfg!(target_os = "android") {
        v.push(Src::Add);
    }
    v
}

/// 來源一列的格子與目前是哪一個（-1＝都不是，例如還沒打開過）。
fn sources_of(st: &State) -> (Vec<crate::PSource>, i32) {
    let kinds = source_kinds(st);
    let cur = kinds
        .iter()
        .position(|k| match k {
            Src::Lib => st.route == 1,
            Src::Lists => st.route == 2,
            Src::Vol(i) => st.route == 0 && st.root.as_ref() == Some(&st.vols[*i].1),
            Src::Add => false,
        })
        .and_then(|i| i32::try_from(i).ok())
        .unwrap_or(-1);
    let rows = kinds
        .iter()
        .map(|k| {
            let (name, sub) = match k {
                Src::Lib => (
                    crate::tc("Player", "", "媒體庫"),
                    crate::tc("Player", "", "系統索引的音樂"),
                ),
                Src::Lists => (
                    crate::tc("Player", "", "我的清單"),
                    crate::tc("Player", "", "已儲存的清單"),
                ),
                Src::Vol(i) => (st.vols[*i].0.clone(), st.vols[*i].2.clone()),
                Src::Add => (crate::tc("Player", "", "＋ 加入資料夾…"), String::new()),
            };
            crate::PSource {
                name: name.into(),
                sub: sub.into(),
                add: *k == Src::Add,
            }
        })
        .collect();
    (rows, cur)
}

/// 選歌頂端的麵包屑：（字, 層數）。層數＝從來源的根往下幾層（媒體庫＝`lib_stack` 留幾段）。超過 5 段時中間收成「…」
/// （點了到它代表的那一層）。搜尋中、或這一層不在來源底下時是空的（頂端照 browse-path 寫）。
fn crumbs_of(st: &State) -> Vec<(String, usize)> {
    if !st.find.query.is_empty() {
        return Vec::new();
    }
    let all: Vec<String> = match st.route {
        1 => lib_parts(st),
        2 => vec![crate::tc("Player", "", "我的清單")],
        _ => {
            let (Some(root), Some(dir)) = (st.root.as_deref(), st.dir.as_deref()) else {
                return Vec::new();
            };
            let Ok(rel) = dir.strip_prefix(root) else {
                return Vec::new();
            };
            let base = st
                .vols
                .iter()
                .find(|v| v.1 == root)
                .map(|v| v.0.clone())
                .unwrap_or_else(|| {
                    root.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                });
            std::iter::once(base)
                .chain(
                    rel.components()
                        .map(|c| c.as_os_str().to_string_lossy().into_owned()),
                )
                .collect()
        }
    };
    collapse_crumbs(all)
}

/// 超過 5 段：第一段、「…」（＝倒數第 4 段那一層）、最後 3 段。
fn collapse_crumbs(all: Vec<String>) -> Vec<(String, usize)> {
    let n = all.len();
    if n <= 5 {
        return all.into_iter().enumerate().map(|(k, s)| (s, k)).collect();
    }
    let mut v = vec![(all[0].clone(), 0), ("…".to_string(), n - 4)];
    v.extend((n - 3..n).map(|k| (all[k].clone(), k)));
    v
}

/// 選歌的儲存位置（android-flows §4.1）：（名稱, 路徑, 底下一行小字）。Android 照系統列出的（內部儲存在前），最後是
/// App 資料夾（用系統的選檔畫面加入的歌存在這裡）；其他平台只有 App 資料夾。
fn volumes(workdir: Option<&Path>, folders: &[String]) -> Vec<(String, PathBuf, String)> {
    let v = volumes_of(workdir, folders);
    ROOT_NAMES.with(|m| *m.borrow_mut() = v.iter().map(|x| (x.1.clone(), x.0.clone())).collect());
    v
}

fn volumes_of(workdir: Option<&Path>, folders: &[String]) -> Vec<(String, PathBuf, String)> {
    let mut v = Vec::new();
    #[cfg(target_os = "android")]
    {
        let sub = if crate::intent::all_files_access(false) == Some(true) {
            crate::tc("Player", "", "音樂與歌詞檔")
        } else if crate::intent::audio_permission() == Some(0) {
            crate::tc("Player", "", "僅顯示音樂檔")
        } else {
            crate::tc("Player", "", "要「音樂與音訊」權限")
        };
        let mut sys = crate::intent::storage_volumes()
            .map(|j| parse_volumes(&j))
            .unwrap_or_default();
        if sys.is_empty() {
            sys.push((
                crate::tc("Player", "", "內部儲存"),
                PathBuf::from("/storage/emulated/0"),
            ));
        }
        v.extend(sys.into_iter().map(|(n, p)| (n, p, sub.clone())));
    }
    // 你加入的資料夾（App 資料夾的 folders/ 底下；排在 App 資料夾前面，打開選歌時先認它們；Android 才有）
    #[cfg(not(target_os = "android"))]
    let _ = folders;
    #[cfg(target_os = "android")]
    if let Some(w) = workdir {
        v.extend(folders.iter().map(|t| {
            (
                crate::player_folders::name_of(t),
                crate::player_folders::root_of(w, t),
                crate::tc("Player", "", "您加入的資料夾"),
            )
        }));
    }
    if let Some(w) = workdir {
        let sub = if cfg!(target_os = "android") {
            crate::tc("Player", "", "由選檔畫面加入")
        } else {
            String::new()
        };
        v.push((crate::tc("Player", "", "App 資料夾"), w.to_path_buf(), sub));
    }
    v
}

/// `KarastellaActivity.storageVolumes` 的 JSON → （名稱, 路徑）；內部儲存排在最前面，其他照系統的順序。
#[cfg(any(target_os = "android", test))]
fn parse_volumes(j: &str) -> Vec<(String, PathBuf)> {
    let Ok(serde_json::Value::Array(a)) = serde_json::from_str::<serde_json::Value>(j) else {
        return Vec::new();
    };
    let mut v: Vec<(bool, String, PathBuf)> = a
        .iter()
        .filter_map(|o| {
            let path = o.get("path")?.as_str()?;
            let name = o
                .get("name")
                .and_then(serde_json::Value::as_str)
                .filter(|n| !n.is_empty())
                .unwrap_or(path);
            let primary = o
                .get("primary")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            Some((!primary, name.to_string(), PathBuf::from(path)))
        })
        .collect();
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|(_, n, p)| (n, p)).collect()
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

thread_local! {
    /// 授權說明卡開著時查權限的計時器（收卡時停）
    static PERM_POLL: slint::Timer = slint::Timer::default();
    /// 出卡時把編輯器收到一旁了（收卡時放回來）
    #[cfg(target_os = "android")]
    static PERM_ASIDE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// 「＋ 加入資料夾…」：等系統的選資料夾畫面回來
    static ADD_POLL: slint::Timer = slint::Timer::default();
    /// 來源的根目錄 → 顯示的名稱（volumes 每次算出來源時記下；place 用，加入的資料夾不露出槽名）
    static ROOT_NAMES: RefCell<Vec<(PathBuf, String)>> = const { RefCell::new(Vec::new()) };
}

/// 正在背景走訪的加入的資料夾（同一個不重複開；背景執行緒走訪完就拿掉——換歌後視窗重建，畫面的回呼不會被叫）。
#[cfg(target_os = "android")]
static REFRESHING: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// 這個位置屬於哪個來源：照最長的前綴（App 資料夾與 folders/ 都在內部儲存底下）。
fn home_of(vols: &[(String, PathBuf, String)], d: &Path) -> Option<PathBuf> {
    vols.iter()
        .filter(|v| d.starts_with(&v.1))
        .max_by_key(|v| v.1.components().count())
        .map(|v| v.1.clone())
}

/// 記住紀錄裡的加入的資料夾（records/player.json 的 folders）。
fn load_folders(config_dir: Option<&Path>) -> Vec<String> {
    let Some(d) = config_dir else {
        return Vec::new();
    };
    karastella_core::sandbox::ConfigDir::open(d, false)
        .ok()
        .and_then(|cd| cd.read(RECORD, 1 << 20).ok())
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| {
            v.get("folders")
                .and_then(serde_json::Value::as_array)
                .cloned()
        })
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .filter(|t| t.starts_with("content://"))
                .collect()
        })
        .unwrap_or_default()
}

/// 「＋ 加入資料夾…」（android-flows §4.1）：叫出系統的選資料夾畫面（從 Music 開始）；選好了記進來源、打開它並在背景走訪。
/// 取消＝什麼都不做。
#[cfg(target_os = "android")]
fn add_folder(ui: &LyricsView, workdir: Option<PathBuf>, cfg: Option<PathBuf>) {
    crate::intent::pick_folder("Music");
    let w = ui.as_weak();
    ADD_POLL.with(|t| {
        t.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(300),
            move || {
                let Some(uri) = crate::intent::take_lyrics_folder() else {
                    return;
                };
                ADD_POLL.with(slint::Timer::stop);
                let Some(u) = w.upgrade() else {
                    return;
                };
                if uri.is_empty() {
                    crate::say!("加入資料夾：取消了");
                    return;
                }
                crate::say!("加入資料夾：{uri}");
                ST.with(|st| {
                    let mut st = st.borrow_mut();
                    if !st.folders.contains(&uri) {
                        st.folders.push(uri.clone());
                    }
                    st.vols = volumes(workdir.as_deref(), &st.folders);
                });
                save_folders(cfg.as_deref());
                let Some(dir) = workdir
                    .as_deref()
                    .map(|wd| crate::player_folders::root_of(wd, &uri))
                else {
                    return;
                };
                if find::active() {
                    find::clear(&u);
                }
                ST.with(|st| {
                    let mut st = st.borrow_mut();
                    st.route = 0;
                    st.root = Some(dir.clone());
                });
                open_dir(&u, dir, workdir.clone());
                refresh_folder(&u, uri, workdir.clone());
            },
        );
    });
}

/// 在背景走訪加入的資料夾（`player_folders::refresh`），好了在狀態列寫結果；還在那個資料夾裡就重列。
#[cfg(target_os = "android")]
fn refresh_folder(ui: &LyricsView, tree: String, workdir: Option<PathBuf>) {
    let Some(wd) = workdir.clone() else {
        return;
    };
    // 同一個資料夾已經在走訪就不再開一條
    {
        let Ok(mut busy) = REFRESHING.lock() else {
            return;
        };
        if busy.contains(&tree) {
            return;
        }
        busy.push(tree.clone());
    }
    ui.global::<crate::Player>()
        .set_status(crate::tc("Player", "", "正在讀這個資料夾…").into());
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let r = crate::player_folders::refresh(&wd, &tree);
        let root = crate::player_folders::root_of(&wd, &tree);
        if let Ok(mut busy) = REFRESHING.lock() {
            busy.retain(|t| *t != tree);
        }
        let _ = weak.upgrade_in_event_loop(move |u| {
            // 翻譯在主執行緒做（翻譯表每個執行緒各一份）
            let msg = match r {
                Ok(f) if f.skipped > 0 => crate::tf(
                    "Player",
                    "您加入的資料夾：{0} 首歌曲，已複製 {1} 個歌詞檔；{2} 個檔案無法加入（檔名不符或空間不足）。",
                    &[
                        &f.songs.to_string(),
                        &f.lyrics.to_string(),
                        &f.skipped.to_string(),
                    ],
                ),
                Ok(f) => crate::tf(
                    "Player",
                    "您加入的資料夾：{0} 首，已複製 {1} 個歌詞檔",
                    &[&f.songs.to_string(), &f.lyrics.to_string()],
                ),
                Err(e) => e.text(),
            };
            crate::say!("加入的資料夾：{msg}");
            u.global::<crate::Player>().set_status(msg.into());
            let here = ST
                .with(|st| st.borrow().dir.clone())
                .filter(|d| d.starts_with(&root));
            if let Some(d) = here {
                open_dir(&u, d, workdir);
            }
        });
    });
}

/// 第 `i` 格來源是不是你加入的資料夾：（授權網址, 名稱）。
fn folder_at(st: &State, i: usize) -> Option<(String, String)> {
    let Src::Vol(v) = source_kinds(st).get(i)?.clone() else {
        return None;
    };
    let (name, path, _) = st.vols.get(v)?;
    let wd = std::env::current_dir().ok()?;
    let tree = st.folders.iter().find(|t| {
        cfg!(target_os = "android") && folder_root(&wd, t).as_deref() == Some(path.as_path())
    })?;
    Some((tree.clone(), name.clone()))
}

/// 加入的資料夾在 App 資料夾裡的本機位置（Android 才有）。
fn folder_root(workdir: &Path, tree: &str) -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    return Some(crate::player_folders::root_of(workdir, tree));
    #[cfg(not(target_os = "android"))]
    {
        let _ = (workdir, tree);
        None
    }
}

/// 從來源拿掉加入的資料夾（長按那一格的選單卡）：記住的清單拿掉、本機的複本（歌詞、佔位檔、複製過的音檔、走訪清單）一起刪；
/// 正在看它的話回到第一個來源。來源本身（使用者的資料夾）不動。
fn remove_folder(u: &LyricsView, tree: &str, workdir: Option<PathBuf>, cfg: Option<PathBuf>) {
    let root = workdir.as_deref().and_then(|w| folder_root(w, tree));
    let here = ST.with(|st| {
        let mut st = st.borrow_mut();
        st.folders.retain(|t| t != tree);
        st.vols = volumes(workdir.as_deref(), &st.folders);
        let here = st.route == 0
            && root
                .as_deref()
                .is_some_and(|r| st.dir.as_deref().is_some_and(|d| d.starts_with(r)));
        if here {
            st.root = st.vols.first().map(|v| v.1.clone());
            st.dir = st.root.clone();
        }
        here
    });
    #[cfg(target_os = "android")]
    save_folders(cfg.as_deref());
    #[cfg(not(target_os = "android"))]
    let _ = &cfg;
    // 槽名＝本機位置的資料夾名（player_folders::root_of）
    let slot = root
        .as_deref()
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned());
    if let (Some(w), Some(slot)) = (workdir.as_deref(), slot) {
        // 複本可能有上萬個檔：在背景刪
        let w = w.to_path_buf();
        std::thread::spawn(move || {
            let r = karastella_core::sandbox::Sandbox::open(&w, &Default::default())
                .and_then(|sb| sb.remove(&karastella_core::sandbox::RemoveOp::AddedFolder(slot)));
            if let Err(e) = r {
                crate::say!("加入的資料夾：本機的複本刪不掉（{}）", e.code);
            }
        });
    }
    // 系統的資料夾授權也放掉（PV-469：拿掉了就不再留著讀取權）；同一個資料夾也選成歌詞資料夾時留著
    #[cfg(target_os = "android")]
    {
        let lyrics = cfg
            .as_deref()
            .is_some_and(|d| crate::android::lyrics_trees(d).iter().any(|t| t == tree));
        if lyrics {
            crate::say!("加入的資料夾：它也是歌詞資料夾，授權留著");
        } else if !crate::intent::release_tree(tree) {
            crate::say!("加入的資料夾：系統的授權放不掉");
        }
    }
    crate::say!("加入的資料夾：拿掉 {tree}");
    let g = u.global::<crate::Player>();
    g.set_status(
        crate::tc(
            "Player",
            "",
            "已將這個資料夾從來源中移除（原資料夾未變更）。",
        )
        .into(),
    );
    match ST.with(|st| st.borrow().dir.clone()) {
        Some(d) if here => open_dir(u, d, workdir),
        _ => push_browse(u),
    }
}

/// 只改 records/player.json 的 folders（其他照原本的；清單與位置不動）。
#[cfg(target_os = "android")]
fn save_folders(config_dir: Option<&Path>) {
    let Some(d) = config_dir.filter(|_| !crate::restoring::on()) else {
        return;
    };
    let Ok(cd) = karastella_core::sandbox::ConfigDir::open(d, false) else {
        return;
    };
    let mut v: serde_json::Value = cd
        .read(RECORD, 1 << 20)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .filter(serde_json::Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}));
    v["folders"] = serde_json::json!(ST.with(|st| st.borrow().folders.clone()));
    if let Err(e) = cd.write_atomic(RECORD, v.to_string().as_bytes()) {
        crate::say!("播放器：加入的資料夾記不了（{}）", e.code);
    }
}

thread_local! {
    /// 媒體庫正在背景查。
    static LIB_LOADING: Cell<bool> = const { Cell::new(false) };
    /// `State::lib` 是媒體庫的第幾版（問不到時 None）
    #[cfg(target_os = "android")]
    static LIB_VERSION: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// 媒體庫正在背景查嗎。
fn lib_loading() -> bool {
    LIB_LOADING.with(Cell::get)
}

/// 記得的媒體庫（設定資料夾；隨時可以刪）。
#[cfg(target_os = "android")]
const LIBRARY_STORE: &str = "cache/library.json";

/// 媒體庫的內容：系統說從上次到現在沒有變過，就用記得的（不必一首一首重查）；變過、或問不到有沒有變就重查。
#[cfg(target_os = "android")]
fn library_json(version: Option<&str>) -> Option<String> {
    let dir = std::env::current_dir()
        .ok()
        .and_then(|d| karastella_core::sandbox::ConfigDir::open(&d, false).ok());
    let kept = || -> Option<String> {
        let bytes = dir.as_ref()?.read(LIBRARY_STORE, 64 << 20).ok()?;
        let text = String::from_utf8(bytes).ok()?;
        let (v, json) = text.split_once('\n')?;
        (Some(v) == version).then(|| json.to_string())
    };
    // 沒有權限時不能拿記得的出來
    if crate::intent::audio_permission() == Some(0)
        && let Some(j) = kept()
    {
        return Some(j);
    }
    let json = crate::intent::query_library()?;
    if let (Some(v), Some(d)) = (version, &dir) {
        let _ = d.write_atomic(LIBRARY_STORE, format!("{v}\n{json}").as_bytes());
    }
    Some(json)
}

/// 在背景查 Android 媒體庫、記下來，好了還在媒體庫就重列（沒有權限或查不了時不記，下次切到媒體庫再查）。
/// 查過的也要先問系統有沒有變，問好之前不列舊的；0.3 秒還沒好就畫讀取中的圖案。
#[cfg(target_os = "android")]
fn load_library(ui: &LyricsView, workdir: Option<PathBuf>) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static BUSY: AtomicBool = AtomicBool::new(false);
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    LIB_LOADING.with(|l| l.set(true));
    // 上一次的先收起來，確定沒變才放回去
    let kept = ST
        .with(|st| st.borrow_mut().lib.take())
        .zip(LIB_VERSION.with(|v| v.borrow_mut().take()));
    let w = ui.as_weak();
    slint::Timer::single_shot(Duration::from_millis(300), move || {
        let waiting = BUSY.load(Ordering::SeqCst)
            && ST.with(|st| {
                let st = st.borrow();
                st.route == 1 && st.lib.is_none()
            });
        if waiting && let Some(u) = w.upgrade() {
            u.global::<crate::Player>().set_browse_loading(true);
        }
    });
    let w = ui.as_weak();
    std::thread::spawn(move || {
        // 先問版本再查：查的時候才變的話，下次版本不同、會重查
        let version = crate::intent::library_version();
        let same = kept
            .filter(|(_, v)| Some(v) == version.as_ref())
            .filter(|_| crate::intent::audio_permission() == Some(0))
            .map(|(t, _)| t);
        let tracks = same
            .or_else(|| library_json(version.as_deref()).map(|j| crate::library::parse_tracks(&j)));
        let done = slint::invoke_from_event_loop(move || {
            BUSY.store(false, Ordering::SeqCst);
            LIB_LOADING.with(|l| l.set(false));
            if let Some(t) = tracks {
                crate::say!("播放器：媒體庫 {} 首", t.len());
                ST.with(|st| st.borrow_mut().lib = Some(t));
                LIB_VERSION.with(|v| *v.borrow_mut() = version);
            }
            // 期間切去別的來源：不動畫面；換了歌（畫面是新的一輪）：排在現在的畫面上
            if ST.with(|st| st.borrow().route != 1) {
                return;
            }
            let Some(u) = w.upgrade().or_else(crate::android::player_view) else {
                return;
            };
            if find::active() {
                find::library_ready(&u, workdir.clone(), || open_lib(&u, workdir.clone()));
            } else {
                open_lib(&u, workdir);
            }
        });
        if done.is_err() {
            BUSY.store(false, Ordering::SeqCst);
        }
    });
}

/// 出授權說明卡（`state`：1＝可以向系統要、2＝系統不再問）。開著時每半秒查一次權限：允許了就收卡、查媒體庫、
/// 還在媒體庫就重列；拒絕到系統不再問時換成「到 App 資訊頁開啟」那一版。
#[cfg(target_os = "android")]
fn perm_card(ui: &LyricsView, state: i32, workdir: Option<PathBuf>) {
    let g = ui.global::<crate::Player>();
    g.set_perm_kind(PERM_AUDIO);
    g.set_perm_denied(state == 2);
    g.set_perm_open(true);
    crate::say!("播放器：沒有「音樂與音訊」權限（{state}），出授權說明卡");
    let w = ui.as_weak();
    PERM_POLL.with(|t| {
        t.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(500),
            move || {
                let Some(u) = w.upgrade() else {
                    PERM_POLL.with(slint::Timer::stop);
                    return;
                };
                let g = u.global::<crate::Player>();
                if !g.get_perm_open() {
                    PERM_POLL.with(slint::Timer::stop);
                    return;
                }
                match crate::intent::audio_permission() {
                    Some(0) => {
                        crate::say!("播放器：允許了「音樂與音訊」權限，接著查媒體庫");
                        crate::intent::view_changed();
                        perm_hide(&u);
                        load_library(&u, workdir.clone());
                        ST.with(|st| {
                            let mut st = st.borrow_mut();
                            st.vols = volumes(workdir.as_deref(), &st.folders);
                        });
                        match ST.with(|st| st.borrow().route) {
                            1 => {
                                ST.with(|st| st.borrow_mut().lib_stack.clear());
                                open_lib(&u, workdir.clone());
                            }
                            0 => {
                                if let Some(d) = ST.with(|st| st.borrow().dir.clone()) {
                                    open_dir(&u, d, workdir.clone());
                                }
                            }
                            _ => {}
                        }
                    }
                    Some(s) => g.set_perm_denied(s == 2),
                    None => {}
                }
            },
        );
    });
}

/// 授權說明卡是哪一種權限（`Player.perm-kind`）。
#[cfg(target_os = "android")]
const PERM_AUDIO: i32 = 0;
#[cfg(target_os = "android")]
const PERM_OVERLAY: i32 = 1;

/// 浮動歌詞的授權說明卡：和讀音樂同一張、換說明文字。開著時每半秒查一次：允許了就收卡、打開浮動歌詞
/// （`save` 有值＝從設定頁來的，把開關存成開）；沒允許就留著。
#[cfg(target_os = "android")]
pub(crate) fn overlay_card(ui: &LyricsView, save: Option<PathBuf>) {
    let g = ui.global::<crate::Player>();
    g.set_perm_kind(PERM_OVERLAY);
    g.set_perm_denied(false);
    g.set_perm_open(true);
    crate::say!("播放器：沒有「顯示在其他應用程式上層」權限，出授權說明卡");
    let w = ui.as_weak();
    PERM_POLL.with(|t| {
        t.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(500),
            move || {
                let Some(u) = w.upgrade() else {
                    PERM_POLL.with(slint::Timer::stop);
                    return;
                };
                let g = u.global::<crate::Player>();
                if !g.get_perm_open() {
                    PERM_POLL.with(slint::Timer::stop);
                    return;
                }
                if crate::intent::overlay_granted() != Some(true) {
                    return;
                }
                // 還在系統設定的畫面：等回到這裡再打開（通知的權限框才不會蓋在系統設定上）
                if crate::intent::visible() == Some(false) {
                    return;
                }
                perm_hide(&u);
                if crate::intent::overlay(true) != Some(true) {
                    return;
                }
                crate::say!("播放器：允許了「顯示在其他應用程式上層」，打開浮動歌詞");
                crate::android::set_floating(true);
                g.set_status(crate::tc("Player", "", "浮動歌詞：開").into());
                let Some(dir) = &save else { return };
                let on = karastella_core::settings::edit::Change::set(
                    crate::tablet_settings::FLOATING,
                    karastella_core::settings::Value::Bool(true),
                );
                match karastella_core::sandbox::ConfigDir::open(dir, false) {
                    Ok(cd) => {
                        if let Err(e) = karastella_core::settings::store::save(&cd, &[on]) {
                            crate::say!("設定：浮動歌詞的開關存不進去（{e:?}）");
                        }
                    }
                    Err(e) => crate::say!("設定：設定資料夾打不開（{}）", e.code),
                }
            },
        );
    });
}

/// 編輯器開著時打開浮動歌詞、還沒有權限：編輯器先收到一旁，在播放器上出同一張說明卡，卡收掉就放回來。
#[cfg(target_os = "android")]
pub(crate) fn overlay_card_over_studio() {
    let Some(ui) = crate::android::player_view() else {
        return;
    };
    let aside = crate::window_stack::set_aside();
    PERM_ASIDE.with(|a| a.set(aside));
    overlay_card(&ui, None);
    // 換了內容，焦點被清掉：遙控器才按得到卡上的按鈕
    let g = ui.global::<crate::Player>();
    g.set_refocus(g.get_refocus().wrapping_add(1));
}

/// 收授權說明卡、停止查權限。
fn perm_hide(ui: &LyricsView) {
    ui.global::<crate::Player>().set_perm_open(false);
    PERM_POLL.with(slint::Timer::stop);
    #[cfg(target_os = "android")]
    if PERM_ASIDE.with(std::cell::Cell::take) {
        crate::window_stack::bring_back();
    }
}

/// 打開媒體庫的這一層（照 `lib_stack`）：分類 → 組（專輯演出者再分專輯）→ 歌；歌的同步程度在背景算。
fn open_lib(ui: &LyricsView, workdir: Option<PathBuf>) {
    // 資料夾那邊還在背景讀的結果不要了（不然讀好會蓋掉媒體庫）
    BROWSE_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    use crate::library::{self as lib, Category};
    let tf = |k: &str, a: &[&str]| crate::tf("Player", k, a);
    let now = now_secs();
    let (entries, rows, has_lib) = ST.with(|st| {
        let st = st.borrow();
        let empty: Vec<lib::Track> = Vec::new();
        let tracks = st.lib.as_ref().unwrap_or(&empty);
        let root = Path::new(LIB_ROOT);
        let folder = |k: usize, name: String, sub: String, key: String| {
            (
                Entry::Folder {
                    path: root.join(k.to_string()),
                    songs: Some(0),
                },
                LibRow {
                    name,
                    sub,
                    length: String::new(),
                    key,
                },
            )
        };
        let songs = |v: Vec<lib::Track>| -> Vec<(Entry, LibRow)> {
            v.into_iter()
                .map(|t| {
                    let name = if t.title.is_empty() {
                        file_title(&t.path)
                    } else {
                        t.title.clone()
                    };
                    let length = if t.duration_ms > 0 {
                        mmss(t.duration_ms as f64)
                    } else {
                        String::new()
                    };
                    (
                        Entry::Song {
                            path: t.path,
                            lyric: None,
                        },
                        LibRow {
                            name,
                            sub: t.artist,
                            length,
                            key: String::new(),
                        },
                    )
                })
                .collect()
        };
        let groups = |v: Vec<(String, usize)>| -> Vec<(Entry, LibRow)> {
            v.into_iter()
                .enumerate()
                .map(|(k, (name, n))| {
                    folder(
                        k,
                        unknown_name(&name),
                        tf("{0} 首", &[&n.to_string()]),
                        name,
                    )
                })
                .collect()
        };
        let cat = st
            .lib_stack
            .first()
            .and_then(|s| s.parse::<usize>().ok())
            .and_then(|i| lib::CATEGORIES.get(i).copied());
        let keys: &[String] = st.lib_stack.get(1..).unwrap_or(&[]);
        let v: Vec<(Entry, LibRow)> = match (cat, keys) {
            (None, _) => lib::CATEGORIES
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let n = lib::group_count(tracks, *c, now).to_string();
                    let sub = match c {
                        Category::AlbumArtist | Category::Artist => tf("{0} 位", &[&n]),
                        Category::Album => tf("{0} 張", &[&n]),
                        Category::Genre => tf("{0} 種", &[&n]),
                        Category::Year => lib::year_range(tracks)
                            .map(|(a, b)| format!("{a}～{b}"))
                            .unwrap_or_default(),
                        Category::Recent => tf("30 天內 {0} 首", &[&n]),
                    };
                    folder(
                        i,
                        crate::tc("Player", "", category_name(*c)),
                        sub,
                        i.to_string(),
                    )
                })
                .collect(),
            (Some(Category::Recent), _) => songs(lib::recent(tracks, now)),
            (Some(Category::AlbumArtist), [aa]) => groups(lib::albums_of(tracks, aa)),
            (Some(Category::AlbumArtist), [aa, album, ..]) => {
                songs(lib::songs_of_album(tracks, aa, album))
            }
            (Some(c), []) => groups(lib::groups(tracks, c)),
            (Some(c), [key, ..]) => songs(lib::songs_in(tracks, c, key)),
        };
        let (entries, rows): (Vec<Entry>, Vec<LibRow>) = v.into_iter().unzip();
        (entries, rows, st.lib.is_some())
    });
    // 空的時候的說明：沒有權限（已向系統要）／媒體庫裡沒有音樂
    let g = ui.global::<crate::Player>();
    // 第一次查、還沒查好：先空著（0.3 秒後由 load_library 畫讀取中），不說「沒有權限」
    g.set_browse_pending(!has_lib && lib_loading());
    g.set_browse_loading(false);
    // 沒有「音樂與音訊」權限：和儲存位置同一句、同一顆「前往授權」（出授權說明卡；android-flows §4.1）
    #[cfg(target_os = "android")]
    let no_access = !has_lib && crate::intent::audio_permission().is_some_and(|s| s != 0);
    #[cfg(not(target_os = "android"))]
    let no_access = false;
    if no_access {
        g.set_browse_empty_text(
            crate::tc("Player", "", "若要列出此處的音樂，需要「音樂與音訊」權限。").into(),
        );
        g.set_browse_empty_action(crate::tc("Player", "", "前往授權").into());
    } else if entries.is_empty() || !has_lib {
        g.set_browse_empty_text(
            crate::tc(
                "Player",
                "",
                if has_lib {
                    "媒體庫裡沒有音樂。"
                } else {
                    "必須允許 {app} 讀取「音樂與音訊」，才能顯示媒體庫；允許後請再按一次「媒體庫」。"
                },
            )
            .into(),
        );
        g.set_browse_empty_action(SharedString::new());
    } else {
        g.set_browse_empty_text(SharedString::new());
        g.set_browse_empty_action(SharedString::new());
    }
    let todo: Vec<(PathBuf, bool)> = ST.with(|st| {
        let mut st = st.borrow_mut();
        st.dir = Some(PathBuf::from(LIB_ROOT));
        st.selected = None;
        st.lib_rows = rows;
        st.entries = if has_lib { entries } else { Vec::new() };
        st.entries
            .iter()
            .filter_map(|e| match e {
                Entry::Song { path, .. } => Some((path.clone(), true)),
                _ => None,
            })
            .collect()
    });
    push_browse(ui);
    sync_in_background(ui, todo, workdir, browse_left());
}

/// 重讀工作資料夾的清單；`select`：切到這個名稱的清單（剛存好的）。正在看的清單不見了就回到「播放中」。
fn refresh_lists(workdir: &Path, select: Option<&str>) {
    let lists = player::list_files(workdir);
    ST.with(|st| {
        let mut st = st.borrow_mut();
        let viewing = st
            .list_index
            .checked_sub(1)
            .and_then(|k| st.lists.get(k))
            .map(|l| l.0.clone());
        let want = select.map(str::to_owned).or(viewing);
        st.lists = lists;
        st.list_index = want
            .and_then(|n| st.lists.iter().position(|l| l.0 == n))
            .map_or(0, |k| k + 1);
        st.list_items = match st.list_index.checked_sub(1).and_then(|k| st.lists.get(k)) {
            Some((_, p)) => player::read_m3u8(p).unwrap_or_default(),
            None => Vec::new(),
        };
    });
}

/// 在背景找這首的歌詞（同步程度、從哪裡來、「編輯」要開的檔）與音檔的資訊，好了才補上畫面。
/// `end`：曲長（毫秒）；`wanted`：資訊分頁這一次還算不算數（[`INFO_TURN`]）。
fn look_up_song(
    ui: &LyricsView,
    a: PathBuf,
    end: u32,
    wd: Option<PathBuf>,
    wanted: impl Fn() -> bool + Send + 'static,
) {
    let (w, texts) = (ui.as_weak(), crate::tr_snapshot());
    let current = OPENED.begin();
    let spawned = std::thread::Builder::new()
        .name("song-info".into())
        .spawn(move || {
            crate::use_tr_snapshot(texts);
            // 找的這段時間改選了這首的歌詞（改選、快速打點存檔）：再找一次
            let mut tries = 0;
            let (at, (lyric, from, path)) = loop {
                let at = crate::songlyrics::choices();
                let got = LyricOf::new(wd.clone()).find(&a);
                tries += 1;
                if tries == 3 || !crate::songlyrics::chosen_since(&a, at) {
                    break (at, got);
                }
            };
            let sync = lyric.as_ref().map_or(Sync::Missing, |l| l.sync);
            let (w2, a2, from2, file) = (w.clone(), a.clone(), from.clone(), path.clone());
            let _ = slint::invoke_from_event_loop(move || {
                let here = ST.with(|st| {
                    // 這中間改選了這首的歌詞：這是舊的那一份，重開的那一次會寫
                    if crate::songlyrics::chosen_since(&a2, at) {
                        return false;
                    }
                    let mut st = st.borrow_mut();
                    st.sync.insert(a2.clone(), sync);
                    // 這中間換了歌：只記同步程度（正在準備下一首不算，還是這一首）
                    let here = current() && st.edit_audio.as_ref() == Some(&a2);
                    if here {
                        st.edit_path = path;
                    }
                    here
                });
                if let (true, Some(u)) = (here, w2.upgrade()) {
                    let g = u.global::<crate::Player>();
                    g.set_sync(sync_code(Some(sync)));
                    g.set_lyric_from(from2.into());
                    #[cfg(all(target_os = "android", feature = "android-studio"))]
                    g.set_can_edit(ST.with(|st| st.borrow().edit_path.is_some()));
                    push_queue(&u);
                }
            });
            let input = read_info(&a, Some(sync), from, lyric, file, end);
            let _ = slint::invoke_from_event_loop(move || {
                ST.with(|st| {
                    let mut st = st.borrow_mut();
                    // 這中間換了歌、改選了歌詞、看了別首的資訊：不用
                    let again = |p: &PathBuf| crate::songlyrics::chosen_since(p, at);
                    if wanted()
                        && st.queue.now() == input.path.as_ref()
                        && !input.path.as_ref().is_some_and(again)
                    {
                        st.info = Some(input);
                    }
                });
                if let Some(u) = w.upgrade() {
                    push_info(&u);
                }
            });
        });
    if let Err(e) = spawned {
        crate::say!("播放器：歌曲資訊讀不了（{e}）");
    }
}

/// 快速打點存好了檔（`file`）、記成這首用的歌詞：這首重找一次。不重找的話，「編輯」開的還是打點前那一份，
/// 同步程度、歌詞來源與資訊分頁也是舊的。「編輯」先指到剛存的檔：歌詞資料夾很大時，重找要好幾秒。
#[cfg(target_os = "android")]
pub(crate) fn lyrics_saved(file: &Path) {
    let Some(ui) = crate::android::player_view() else {
        return;
    };
    let now = ST.with(|st| {
        let mut st = st.borrow_mut();
        st.edit_path = Some(file.to_path_buf());
        st.edit_audio.clone().map(|a| (a, st.end_ms))
    });
    #[cfg(feature = "android-studio")]
    ui.global::<crate::Player>().set_can_edit(true);
    if let Some((a, end)) = now {
        let wd = std::env::current_dir().ok();
        look_up_song(&ui, a, end, wd, INFO_TURN.begin());
    }
}

/// 第幾次：在背景讀的東西，讀得慢的先叫後到時，不能蓋掉後叫的。
struct Turns(std::sync::atomic::AtomicU64);

impl Turns {
    const fn new() -> Turns {
        Turns(std::sync::atomic::AtomicU64::new(0))
    }

    /// 開始新的一次；回傳的函式問「之後沒有再叫過嗎」。
    fn begin(&'static self) -> impl Fn() -> bool + Send + 'static {
        use std::sync::atomic::Ordering;
        let turn = self.0.fetch_add(1, Ordering::SeqCst) + 1;
        move || self.0.load(Ordering::SeqCst) == turn
    }
}

/// 資訊分頁（正在播的那首、從清單點的「歌曲資訊」共用）。
static INFO_TURN: Turns = Turns::new();
/// 開一首歌時找它的歌詞（同步程度、「編輯」要開的檔）。同一首改選歌詞之後也會重開。
static OPENED: Turns = Turns::new();

/// 讀這首的資訊（背景執行緒；檔案經核心的沙箱唯讀打開，標籤上限同內嵌歌詞）。
fn read_info(
    audio: &Path,
    sync: Option<Sync>,
    lyric_from: String,
    lyric: Option<player::LyricFacts>,
    lyric_path: Option<PathBuf>,
    end_ms: u32,
) -> crate::player_info::InfoInput {
    let ext = audio
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    let tags = karastella_core::sandbox::open_read_any(audio)
        .map(|f| {
            karastella_audio::tags::song_info(Box::new(f), ext.as_deref(), crate::song::TAG_BYTES)
        })
        .unwrap_or_default();
    let meta = std::fs::metadata(audio).ok();
    crate::player_info::InfoInput {
        tags,
        sync,
        lyric_from,
        lyric,
        lyric_path,
        modified: meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|d| i64::try_from(d.as_secs()).ok())
            .map(crate::codes::local_text)
            .unwrap_or_default(),
        size: meta.map(|m| m.len()),
        path: Some(audio.to_path_buf()),
        length_ms: (end_ms > 0).then_some(u64::from(end_ms)),
    }
}

/// 選欄位卡片的兩欄（左：曲目、歌詞；右：檔案），勾的照記住的欄位。
fn push_fields(u: &LyricsView) {
    use crate::player_info::{FIELDS, custom_keys};
    let g = u.global::<crate::Player>();
    let tr = |s: &str| crate::tc("Player", "", s);
    let keys = ST.with(|st| custom_keys(&st.borrow().info_custom));
    let col = |sections: &[&str]| {
        let mut v: Vec<crate::PField> = Vec::new();
        for sec in sections {
            v.push(crate::PField {
                section: tr(sec).into(),
                label: SharedString::new(),
                on: false,
                key: SharedString::new(),
            });
            for (k, l, s) in FIELDS.iter().filter(|(_, _, s)| s == sec) {
                let _ = s;
                v.push(crate::PField {
                    section: SharedString::new(),
                    label: tr(l).into(),
                    on: keys.iter().any(|x| x == k),
                    key: (*k).into(),
                });
            }
        }
        ModelRc::new(VecModel::from(v))
    };
    g.set_fields_a(col(&["曲目", "歌詞"]));
    g.set_fields_b(col(&["檔案"]));
}

/// 資訊分頁照目前的程度重排（還沒讀好時是空的）。
fn push_info(u: &LyricsView) {
    let g = u.global::<crate::Player>();
    let tr = |s: &str| crate::tc("Player", "", s);
    let rows: Vec<crate::PInfoRow> = ST.with(|st| {
        let st = st.borrow();
        st.info.as_ref().map_or_else(Vec::new, |i| {
            let custom = crate::player_info::custom_keys(&st.info_custom);
            crate::player_info::info_rows_with(i, st.info_level, &tr, &custom)
                .into_iter()
                .map(|r| crate::PInfoRow {
                    section: if r.section.is_empty() {
                        SharedString::new()
                    } else {
                        tr(r.section).into()
                    },
                    label: if r.label.is_empty() {
                        SharedString::new()
                    } else {
                        tr(r.label).into()
                    },
                    value: r.value.into(),
                })
                .collect()
        })
    });
    g.set_info(ModelRc::new(VecModel::from(rows)));
}

/// 「＋」存成新清單的名稱：「清單 <年-月-日> <時-分>」（本地時間；PV-467）。
/// 同一分鐘存第二次時接「 (2)」「 (3)」…，不蓋掉前一份（`save_m3u8` 同名會覆蓋）。
fn chrono_name(workdir: Option<&std::path::Path>) -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let base = match local_stamp(secs) {
        Some(s) => crate::tf("Player", "清單 {0}", &[&s]),
        None => format!("清單-{secs}"),
    };
    unique_list_name(workdir, &base)
}

/// 本地時間的 `YYYY-MM-DD HH-MM`（Android 照系統的時區由 Java 算；Windows 照目前的時區）；算不出來是 None。
fn local_stamp(secs: u64) -> Option<String> {
    #[cfg(target_os = "android")]
    {
        let _ = secs;
        crate::intent::local_stamp()
    }
    #[cfg(windows)]
    {
        karastella_shell::locale::local_ymd_hm(i64::try_from(secs).ok()?)
    }
    #[cfg(not(any(target_os = "android", windows)))]
    {
        let _ = secs;
        None
    }
}

/// 清單資料夾裡還沒有的名稱：`base`、`base (2)`、`base (3)`…（最多試到 999）。
fn unique_list_name(workdir: Option<&std::path::Path>, base: &str) -> String {
    let Some(dir) = workdir.map(|d| d.join(player::PLAYLIST_DIR)) else {
        return base.to_string();
    };
    let taken = |name: &str| {
        player::clean_list_name(name).is_some_and(|c| dir.join(format!("{c}.m3u8")).exists())
    };
    (1..1000)
        .map(|i| {
            if i == 1 {
                base.to_string()
            } else {
                format!("{base} ({i})")
            }
        })
        .find(|n| !taken(n))
        .unwrap_or_else(|| base.to_string())
}

#[cfg(test)]
mod source_tests {
    use super::*;

    /// 還原備份期間播放器不寫紀錄：剛放回來的播放清單不可以被記憶體裡的舊清單蓋掉。
    #[test]
    #[allow(clippy::disallowed_methods)]
    fn the_queue_is_not_written_while_restoring() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/queue-restoring");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("records")).unwrap();
        let file = dir.join(RECORD);
        let put_back = r#"{"items":["restored.mp3"],"current":0}"#;
        std::fs::write(&file, put_back).unwrap();
        ST.with(|st| st.borrow_mut().queue.play(vec!["old.mp3".into()], 0));

        assert!(crate::restoring::start());
        save_queue(Some(&dir), 10_000);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), put_back);
        // 讀進記憶體之後才放開：之後寫的就是放回來的那一份
        assert_eq!(restore(&dir), Some("restored.mp3".into()));
        crate::restoring::end();
        save_queue(Some(&dir), 0);
        let now = std::fs::read_to_string(&file).unwrap();
        assert!(now.contains("restored.mp3") && !now.contains("old.mp3"));
    }

    /// 復原之後沒有紀錄檔（還原之前本來就沒有）：記憶體裡的清單也清掉，不會又寫回去。
    #[test]
    #[allow(clippy::disallowed_methods)]
    fn no_record_means_an_empty_queue() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/queue-none");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        ST.with(|st| {
            let mut st = st.borrow_mut();
            st.queue.play(vec!["restored.mp3".into()], 0);
            st.folders = vec!["content://x".into()];
        });
        assert_eq!(restore(&dir), None);
        save_queue(Some(&dir), 0);
        let now = std::fs::read_to_string(dir.join(RECORD)).unwrap();
        assert!(!now.contains("restored.mp3") && !now.contains("content://"));
    }

    /// 先叫的慢慢讀、後叫的先到，先叫的不能蓋掉它；兩種各算各的（看別首的資訊，不影響正在播的那首找歌詞）。
    #[test]
    fn only_the_last_one_asked_for_counts() {
        static A: Turns = Turns::new();
        static B: Turns = Turns::new();
        let (first, other) = (A.begin(), B.begin());
        assert!(first() && other());
        let second = A.begin();
        assert!(!first() && second() && other());
    }

    /// 「＋」存成新清單的名稱：同名已經有了就接「 (2)」「 (3)」（PV-467；不蓋掉前一份）。
    #[test]
    #[allow(clippy::disallowed_methods)]
    fn new_list_name_does_not_overwrite_one_saved_in_the_same_minute() {
        // 工作區的 target/tmp/ 底下（不用系統暫存資料夾）
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp/player-ui")
            .join(format!("list-name-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join(player::PLAYLIST_DIR);
        std::fs::create_dir_all(&dir).expect("建資料夾");
        let base = "清單 2000-01-01 00-00";
        assert_eq!(unique_list_name(Some(&root), base), base);
        std::fs::write(dir.join(format!("{base}.m3u8")), "").expect("寫檔");
        assert_eq!(unique_list_name(Some(&root), base), format!("{base} (2)"));
        std::fs::write(dir.join(format!("{base} (2).m3u8")), "").expect("寫檔");
        assert_eq!(unique_list_name(Some(&root), base), format!("{base} (3)"));
        assert_eq!(unique_list_name(None, base), base);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// 儲存位置：內部儲存排最前面、沒有名稱用路徑、壞的 JSON 是空的。
    #[test]
    fn volumes_from_json() {
        let v = parse_volumes(
            r#"[{"name":"SD 卡","path":"/storage/AB12-CD34","primary":false,"removable":true},
                {"name":"內部共用儲存空間","path":"/storage/emulated/0","primary":true,"removable":false},
                {"name":"","path":"/storage/usb1","primary":false}]"#,
        );
        assert_eq!(
            v,
            vec![
                (
                    "內部共用儲存空間".to_string(),
                    PathBuf::from("/storage/emulated/0")
                ),
                ("SD 卡".to_string(), PathBuf::from("/storage/AB12-CD34")),
                ("/storage/usb1".to_string(), PathBuf::from("/storage/usb1")),
            ]
        );
        assert!(parse_volumes("not json").is_empty());
        assert!(parse_volumes("{}").is_empty());
    }

    /// 來源照最長的前綴：App 資料夾與加入的資料夾在內部儲存底下時，認它們、不認內部儲存。
    #[test]
    fn home_is_the_longest_prefix() {
        let v = |n: &str, p: &str| (n.to_string(), PathBuf::from(p), String::new());
        let vols = vec![
            v("內部儲存", "/storage/emulated/0"),
            v(
                "Anime",
                "/storage/emulated/0/Android/data/app/files/folders/x",
            ),
            v("App 資料夾", "/storage/emulated/0/Android/data/app/files"),
        ];
        let at = |p: &str| home_of(&vols, Path::new(p));
        assert_eq!(
            at("/storage/emulated/0/Music"),
            Some(PathBuf::from("/storage/emulated/0"))
        );
        assert_eq!(
            at("/storage/emulated/0/Android/data/app/files/folders/x/a"),
            Some(PathBuf::from(
                "/storage/emulated/0/Android/data/app/files/folders/x"
            ))
        );
        assert_eq!(
            at("/storage/emulated/0/Android/data/app/files/playlists"),
            Some(PathBuf::from("/storage/emulated/0/Android/data/app/files"))
        );
        assert_eq!(at("/other"), None);
    }

    /// 麵包屑：五段以內全列；更深時第一段、「…」（倒數第 4 段那一層）、最後三段。
    #[test]
    fn crumbs_collapse() {
        let s = |n: usize| (0..n).map(|k| format!("d{k}")).collect::<Vec<_>>();
        assert_eq!(
            collapse_crumbs(s(3))
                .iter()
                .map(|c| c.1)
                .collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        let c = collapse_crumbs(s(8));
        assert_eq!(
            c.iter().map(|c| c.1).collect::<Vec<_>>(),
            vec![0, 4, 5, 6, 7]
        );
        assert_eq!(c[1].0, "…");
        assert_eq!(c[4].0, "d7");
    }

    /// 來源與麵包屑：儲存位置的根往下兩層＝三段；我的清單一段；目前的來源照路線與根。
    /// 從選單進顯示設定、打點再回來：選單的狀態要歸零，不然按鍵都交給看不見的選單。
    #[test]
    fn the_menu_state_is_cleared_when_the_player_comes_back() {
        use i_slint_backend_testing::ElementHandle;
        i_slint_backend_testing::init_no_event_loop();
        let ui = LyricsView::new().unwrap();
        let g = ui.global::<crate::Player>();
        g.set_on(true);
        let shown = || ElementHandle::find_by_element_type_name(&ui, "PlayerChrome").count();
        assert_eq!(shown(), 1);
        // 遙控器停在選單的一項上，那一項打開顯示設定
        g.set_menu_shown(true);
        g.set_menu_index(2);
        g.set_focus_block(crate::player_focus::id::MENU_POP);
        ui.set_settings_mode(true);
        assert_eq!(shown(), 0);
        ui.set_settings_mode(false);
        assert_eq!(shown(), 1);
        assert!(!g.get_menu_shown(), "選單的狀態沒有歸零");
        assert_eq!(
            (g.get_focus_block(), g.get_focus_i()),
            (crate::player_focus::id::MENU, 2)
        );
    }

    /// 空的資料夾很快就讀好：0.3 秒的計時器不可以又把讀取中打開（會一直轉、按鈕也蓋住）。還在讀的才畫。
    #[test]
    fn an_empty_folder_does_not_stay_loading() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = LyricsView::new().unwrap();
        let g = ui.global::<crate::Player>();
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/browse-none");
        let wait = std::time::Duration::from_millis(400);
        // 還沒讀好：先不畫，0.3 秒後才畫
        open_dir(&ui, dir.clone(), None);
        assert!(g.get_browse_pending() && !g.get_browse_loading());
        i_slint_backend_testing::mock_elapsed_time(wait);
        assert!(g.get_browse_loading(), "還在讀：畫讀取中");
        // 讀好了、裡面是空的：收掉
        browse_ready(&ui, Vec::new());
        assert!(!g.get_browse_pending() && !g.get_browse_loading());
        // 0.3 秒內就讀好：時間到了也不打開
        open_dir(&ui, dir, None);
        browse_ready(&ui, Vec::new());
        i_slint_backend_testing::mock_elapsed_time(wait);
        assert!(!g.get_browse_loading(), "讀好了又打開讀取中");
        // 清單的那一頁空的：說明怎麼存一份
        ST.with(|st| st.borrow_mut().route = 2);
        browse_ready(&ui, Vec::new());
        assert!(!g.get_browse_empty_text().is_empty());
        ST.with(|st| st.borrow_mut().route = 0);
    }

    #[test]
    fn sources_and_crumbs_follow_the_route() {
        let mut st = State {
            vols: vec![
                ("內部儲存".into(), PathBuf::from("/s/0"), String::new()),
                ("SD 卡".into(), PathBuf::from("/s/sd"), String::new()),
            ],
            root: Some(PathBuf::from("/s/sd")),
            dir: Some(PathBuf::from("/s/sd/Music/a")),
            ..State::default()
        };
        let lib = usize::from(cfg!(target_os = "android"));
        let (rows, cur) = sources_of(&st);
        assert_eq!(rows.len(), lib + 3);
        assert_eq!(cur, i32::try_from(lib + 1).unwrap());
        let c = crumbs_of(&st);
        assert_eq!(
            c.iter().map(|c| c.0.as_str()).collect::<Vec<_>>(),
            vec!["SD 卡", "Music", "a"]
        );
        st.route = 2;
        assert_eq!(sources_of(&st).1, i32::try_from(lib + 2).unwrap());
        assert_eq!(crumbs_of(&st).len(), 1);
        // 不在來源底下：沒有麵包屑（頂端照 browse-path）
        st.route = 0;
        st.dir = Some(PathBuf::from("/elsewhere"));
        assert!(crumbs_of(&st).is_empty());
    }
}
