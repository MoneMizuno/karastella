//! 系統匣（lyrics-ui §9.3 的 L1）：Windows 用 tray-icon。
//!
//! - 只放 Rust 版已經做好的指令（同 Qt 版 `karastella_lyrics/menus.py` 的規則：還沒做的不出現）；指令 ID、文字與助記符
//!   照 Qt 版（情境 `LyricsMenu`）。
//! - **圖示與選單在自己的執行緒**：選單開著時作業系統在那條執行緒跑自己的迴圈，
//!   畫面的執行緒照常跑、歌詞不凍。畫面執行緒經通道送勾選與提示過去（[`Tray`] 的 `set_*`），點了什麼由 [`Tray::take`]
//!   一次拿走（指令 ID），和全域熱鍵走同一個分派。
//! - **左鍵單擊與連按兩下**照設定（`[overlay] tray_left_click`、`tray_double_click`）：
//!   預設單擊切換顯示、連按兩下打開控制面板；連按兩下設成「不做事」時單擊馬上反應，設了動作時單擊等系統的連按間隔
//!   過了才反應。右鍵一律是選單。
//! - 圖示用 Qt 版的那兩份剪影（`apps/karastella_qt/icons/tray-on-dark.ico`／`tray-on-light.ico`），照工作列是淺色還是深色選
//!   （Windows 11 的慣例：看 `SystemUsesLightTheme`，PV-119）。
//! - **選單的字照介面語言**：字串表掛在畫面上、只能在畫面的執行緒取（[`crate::tc`]），系統匣的執行緒取不到——
//!   以前整份選單一律是繁中原文（介面語言日文、重開也一樣）。現在 [`Tray::new`]
//!   在畫面的執行緒先把 `LyricsMenu` 這一組翻好（[`crate::tr_context`]）交給系統匣的執行緒。

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};

/// 字級的一步與上下限（Qt 版 `SCALE_STEP, SCALE_MIN, SCALE_MAX`）。
pub const SCALE_STEP: i64 = 10;
pub const SCALE_MIN: i64 = 50;
pub const SCALE_MAX: i64 = 200;

/// 系統匣提示的上限（Windows 約 127 字元；超過截斷並加「…」，lyrics-ui §9.1）。
const TOOLTIP_MAX: usize = 127;

/// 提示第一行的程式名稱（核心 `brand` 的標題名稱，照目前的介面語言；官方建置的 zh-TW 是雙語，
/// docs/design/branding.md §3）。介面語言是全域的，系統匣的執行緒也能取。
#[must_use]
pub fn app_name() -> String {
    karastella_core::brand::title(
        karastella_core::brand::App::Lyrics,
        crate::codes::language(),
    )
}

/// 系統匣圖示被點了要做什麼（`[overlay] tray_left_click`／`tray_double_click` 的值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Click {
    ToggleVisible,
    Panel,
    Menu,
    Interactive,
    Settings,
    Nothing,
}

impl Click {
    /// 設定值 → 動作；認不得的用 `fallback`（左鍵預設切換顯示、連按兩下預設開啟控制面板）。
    #[must_use]
    pub fn from_key(v: Option<&str>, fallback: Click) -> Click {
        match v {
            Some("toggle_visible") => Click::ToggleVisible,
            Some("panel") => Click::Panel,
            Some("menu") => Click::Menu,
            Some("interactive") => Click::Interactive,
            Some("settings") => Click::Settings,
            Some("none") => Click::Nothing,
            _ => fallback,
        }
    }

    /// 走哪個指令 ID（打開選單、不做事沒有）。
    #[must_use]
    pub fn command(self) -> Option<&'static str> {
        match self {
            Click::ToggleVisible => Some("lyrics.visible"),
            Click::Panel => Some("lyrics.panel"),
            Click::Interactive => Some("lyrics.interactive"),
            Click::Settings => Some("lyrics.settings"),
            Click::Menu | Click::Nothing => None,
        }
    }
}

/// 圖示在螢幕上的位置與大小（實體像素）。
type Rect = Option<(f64, f64, u32, u32)>;

/// 畫面執行緒交給系統匣執行緒的事。
enum Op {
    Visible(bool),
    Interactive(bool),
    Translation(bool),
    Reading(String),
    Scale(i64),
    Overlay(bool),
    Tooltip(String),
    /// 通知：內文、是不是警告
    Notify(String, bool),
    Clicks(Click, Click),
    /// 測試用：當作點了圖示（`true`＝連按兩下）
    SimulateClick(bool),
    /// 測試用：叫出選單，`ms` 毫秒後自動關掉
    OpenMenu(u32),
    /// 叫出選單（全域熱鍵「叫出桌面歌詞選單」）
    ShowMenu,
    /// 桌面歌詞本體的右鍵選單（L2）：同一份，互動模式中最後多一項「結束互動模式」
    BodyMenu(bool),
    /// 動態子選單換內容（樣式包、螢幕、來源播放器）
    Dynamic(Dyn, Vec<DynItem>),
    /// 「這首的漢字當作 ▸」的勾（`auto`、`ja`、`zh-Hant`、`zh-Hans`）
    SongCjk(String),
    /// 「這首的間奏門檻 ▸」的勾（None＝照設定）
    SongGap(Option<i64>),
    /// 這首有兩份以上的歌詞時「改選歌詞…」才能點
    CanChoose(bool),
    /// 有目前的歌詞時「在編輯器開啟目前歌詞」才能點
    HasLyrics(bool),
    /// 「模式 ▸」的勾：（透明 KTV？, 視窗置頂？）
    Mode(bool, bool),
    /// 「時間微調 ▸ 記住這首的微調」的勾
    SongNudge(bool),
}

/// 動態子選單（Qt 版 `DYNAMIC_MENUS`）：內容由畫面執行緒照目前的狀態給，不設助記符。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dyn {
    Skin,
    Screen,
    Source,
}

/// 動態子選單的一項：指令 ID（點了照它分派）、字、勾、能不能點。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DynItem {
    pub id: String,
    pub text: String,
    pub checked: bool,
    pub enabled: bool,
}

pub use crate::songlyrics::{SONG_CJKS, SONG_GAPS};

/// 系統匣：執行緒的把手。留著它圖示才在（丟掉就結束那條執行緒、圖示消失）。
pub struct Tray {
    ops: Sender<Op>,
    thread_id: u32,
    /// 點圖示換成的指令 ID（選單的點選另外經 tray-icon 的全域通道）
    clicks: Arc<Mutex<Vec<String>>>,
    rect: Arc<Mutex<Rect>>,
    /// 選單開著時這裡是 true（測試用：確認選單開著時畫面照常跑）
    menu_open: Arc<std::sync::atomic::AtomicBool>,
    tooltip: String,
    dynamic: std::cell::RefCell<std::collections::HashMap<Dyn, Vec<DynItem>>>,
    join: Option<std::thread::JoinHandle<()>>,
}

/// 系統匣執行緒上的圖示與選單項目（tray-icon 的物件不能跨執行緒）。
struct Inner {
    icon: tray_icon::TrayIcon,
    /// 整份選單與只在本體的右鍵選單出現的最後一段：（分隔線, 結束互動模式）
    menu: Menu,
    end: (PredefinedMenuItem, MenuItem),
    visible: CheckMenuItem,
    interactive: CheckMenuItem,
    translation: CheckMenuItem,
    reading: [CheckMenuItem; 3],
    font_in: MenuItem,
    font_out: MenuItem,
    reset_width: MenuItem,
    skin: Submenu,
    screen: Submenu,
    source: Submenu,
    /// 動態子選單目前放的項目（換內容時拿掉）
    dyn_items: std::cell::RefCell<std::collections::HashMap<Dyn, Vec<CheckMenuItem>>>,
    cjk: Vec<CheckMenuItem>,
    gap: Vec<CheckMenuItem>,
    choose: MenuItem,
    open_in_editor: MenuItem,
    mode_ktv: CheckMenuItem,
    mode_window: CheckMenuItem,
    mode_topmost: CheckMenuItem,
    /// 「時間微調 ▸ 記住這首的微調」
    nudge_remember: CheckMenuItem,
}

fn item(id: &str, text: &str) -> MenuItem {
    MenuItem::with_id(id, l(id, text), true, None)
}

thread_local! {
    /// 系統匣執行緒的選單字：指令 ID → 譯文（[`Tray::new`] 在畫面的執行緒翻好交過來）。
    static LABELS: RefCell<HashMap<String, String>> = RefCell::default();
}

/// 選單的字照介面語言（情境 `LyricsMenu`，區分註記＝指令 ID，和 Qt 版一樣）：先看交過來的譯文，
/// 沒有的（同一條執行緒有畫面時）照 [`crate::tc`]。
fn l(id: &str, text: &str) -> String {
    LABELS
        .with(|m| m.borrow().get(id).cloned())
        .unwrap_or_else(|| crate::tc("LyricsMenu", id, text))
}

/// 等事情的上限：沒事時每這麼久醒來一次（看單擊的等待有沒有到）。
const TICK: u32 = 25;

impl Tray {
    /// 建立系統匣圖示（`overlay`：透明 KTV 才有「重設寬度」、互動模式；`left`、`double`：點圖示做什麼）。
    /// 圖示與選單在新開的執行緒；最多等 5 秒它回報建好了沒。
    pub fn new(overlay: bool, left: Click, double: Click) -> Result<Tray, String> {
        let (ops_tx, ops_rx) = channel::<Op>();
        let (ready_tx, ready_rx) = channel::<Result<u32, String>>();
        let clicks: Arc<Mutex<Vec<String>>> = Arc::default();
        let rect: Arc<Mutex<Rect>> = Arc::default();
        let menu_open: Arc<std::sync::atomic::AtomicBool> = Arc::default();
        let (c2, r2, m2) = (clicks.clone(), rect.clone(), menu_open.clone());
        // 選單的字在這裡（畫面的執行緒）先翻好：系統匣的執行緒取不到字串表
        let labels = crate::tr_context("LyricsMenu");
        let join = std::thread::Builder::new()
            .name("kotonoha-tray".into())
            .spawn(move || {
                LABELS.with(|m| *m.borrow_mut() = labels.into_iter().collect());
                let id = karastella_shell::msgloop::prepare();
                match Inner::build(overlay, left) {
                    Ok(inner) => {
                        crate::say!("系統匣選單：{}", l("lyrics.visible", "顯示桌面歌詞(&V)"));
                        *lock(&r2) = inner.rect();
                        let _ = ready_tx.send(Ok(id));
                        run(&inner, &ops_rx, &c2, &r2, &m2, left, double);
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        let thread_id = ready_rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| "系統匣的執行緒沒有回應".to_string())??;
        Ok(Tray {
            ops: ops_tx,
            thread_id,
            clicks,
            rect,
            menu_open,
            tooltip: app_name(),
            dynamic: std::cell::RefCell::default(),
            join: Some(join),
        })
    }

    fn post(&self, op: Op) {
        if self.ops.send(op).is_ok() {
            karastella_shell::msgloop::wake(self.thread_id);
        }
    }

    /// 「顯示桌面歌詞」的勾。
    pub fn set_visible(&self, on: bool) {
        self.post(Op::Visible(on));
    }

    /// 「互動模式」的勾。
    pub fn set_interactive(&self, on: bool) {
        self.post(Op::Interactive(on));
    }

    /// 「顯示翻譯」的勾。
    pub fn set_translation(&self, on: bool) {
        self.post(Op::Translation(on));
    }

    /// 「讀音顯示 ▸」三選一的勾（`none`／`ruby`／`dual`；`dual_line` 當 `dual`）。
    pub fn set_reading(&self, mode: &str) {
        self.post(Op::Reading(mode.to_string()));
    }

    /// 字級到了上下限時停用放大或縮小（Qt 版 `set_scale`）。
    pub fn set_scale(&self, percent: i64) {
        self.post(Op::Scale(percent));
    }

    /// 透明 KTV 才能重設寬度、切互動模式（視窗樣式沒有這兩項的作用）。
    pub fn set_overlay(&self, overlay: bool) {
        self.post(Op::Overlay(overlay));
    }

    /// 點圖示做什麼（設定改了時）。
    pub fn set_clicks(&self, left: Click, double: Click) {
        self.post(Op::Clicks(left, double));
    }

    /// 跳一則通知（系統匣的氣球；標題是程式名稱）。
    pub fn notify(&self, text: &str, warning: bool) {
        self.post(Op::Notify(text.to_string(), warning));
    }

    /// 系統匣的提示：程式名稱＋狀態各一行；只在變了時才交給系統。
    pub fn set_status(&mut self, lines: &[String]) {
        let text = tooltip_text(lines);
        if text != self.tooltip {
            self.post(Op::Tooltip(text.clone()));
            self.tooltip = text;
        }
    }

    /// 圖示在螢幕上的位置與大小（實體像素；測試用來確認圖示真的放上系統匣了）。
    pub fn rect(&self) -> Option<(f64, f64, u32, u32)> {
        *lock(&self.rect)
    }

    /// 從上次拿到現在，選單上點了哪些指令、點圖示換成的指令（指令 ID，各自照點的順序）。
    pub fn take(&self) -> Vec<String> {
        let mut out: Vec<String> = MenuEvent::receiver()
            .try_iter()
            .map(|e| e.id().0.clone())
            .collect();
        out.append(&mut lock(&self.clicks));
        out
    }

    /// 選單現在開著嗎（測試用）。
    pub fn menu_open(&self) -> bool {
        self.menu_open.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// 測試用：當作點了圖示（`double`＝連按兩下；單擊照設定可能要等連按間隔）。
    pub fn simulate_click(&self, double: bool) {
        self.post(Op::SimulateClick(double));
    }

    /// 叫出選單（全域熱鍵；系統匣的圖示不見時一樣叫得出來）。
    pub fn show_menu(&self) {
        self.post(Op::ShowMenu);
    }

    /// 桌面歌詞本體上按右鍵（studio-ui §3.3 的 L2；Qt 版 `overlay.context_menu`）：開在滑鼠的位置。`interactive`：互動模式中
    /// （最後多一項「結束互動模式」）。
    pub fn show_body_menu(&self, interactive: bool) {
        self.post(Op::BodyMenu(interactive));
    }

    /// 動態子選單的內容；和上次一樣時不送。
    pub fn set_dynamic(&self, which: Dyn, items: Vec<DynItem>) {
        let mut d = self.dynamic.borrow_mut();
        if d.get(&which) != Some(&items) {
            // 記錄（端對端測試照它看）：哪一份、幾項、勾著哪一個
            let on: Vec<&str> = items
                .iter()
                .filter(|i| i.checked)
                .map(|i| i.id.as_str())
                .collect();
            println!("系統匣選單：{which:?} {} 項，勾 {on:?}", items.len());
            d.insert(which, items.clone());
            self.post(Op::Dynamic(which, items));
        }
    }

    /// 「這首的漢字當作 ▸」的勾（記錄裡的值；沒有記＝`auto`）。
    pub fn set_song_cjk(&self, value: &str) {
        self.post(Op::SongCjk(value.to_string()));
    }

    /// 「這首的間奏門檻 ▸」的勾。
    pub fn set_song_gap(&self, ms: Option<i64>) {
        self.post(Op::SongGap(ms));
    }

    /// 「時間微調 ▸ 記住這首的微調」的勾。
    pub fn set_song_nudge(&self, on: bool) {
        self.post(Op::SongNudge(on));
    }

    /// 這首有兩份以上的歌詞時「改選歌詞…」才能點（Qt 版一樣）。
    pub fn set_can_choose(&self, on: bool) {
        self.post(Op::CanChoose(on));
    }

    /// 有目前的歌詞時「在編輯器開啟目前歌詞」才能點。
    pub fn set_has_lyrics(&self, on: bool) {
        self.post(Op::HasLyrics(on));
    }

    /// 「模式 ▸」的勾（視窗置頂只在視窗樣式能點；Qt 版 `_sync_mode_actions`）。
    pub fn set_mode(&self, ktv: bool, topmost: bool) {
        self.post(Op::Mode(ktv, topmost));
    }

    /// 測試用：叫出選單，`ms` 毫秒後自動關掉（不點任何項目）。
    pub fn open_menu_for(&self, ms: u32) {
        self.post(Op::OpenMenu(ms));
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        karastella_shell::msgloop::quit(self.thread_id);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Inner {
    fn build(overlay: bool, left: Click) -> Result<Inner, String> {
        let visible = CheckMenuItem::with_id(
            "lyrics.visible",
            l("lyrics.visible", "顯示桌面歌詞(&V)"),
            true,
            true,
            None,
        );
        let interactive = CheckMenuItem::with_id(
            "lyrics.interactive",
            l("lyrics.interactive", "互動模式(&I)"),
            overlay,
            false,
            None,
        );
        let translation = CheckMenuItem::with_id(
            "lyrics.translation",
            l("lyrics.translation", "顯示翻譯(&T)"),
            true,
            true,
            None,
        );
        let reading = [
            CheckMenuItem::with_id(
                "lyrics.reading.none",
                l("lyrics.reading.none", "不顯示(&N)"),
                true,
                false,
                None,
            ),
            CheckMenuItem::with_id(
                "lyrics.reading.ruby",
                l("lyrics.reading.ruby", "ルビ(&R)"),
                true,
                true,
                None,
            ),
            CheckMenuItem::with_id(
                "lyrics.reading.dual",
                l("lyrics.reading.dual", "雙行(&D)"),
                true,
                false,
                None,
            ),
        ];
        let reading_menu = Submenu::with_id_and_items(
            "menu.lyrics.reading",
            l("menu.lyrics.reading", "讀音顯示(&Y)"),
            true,
            &[&reading[0], &reading[1], &reading[2]],
        )
        .map_err(|e| e.to_string())?;
        let font_in = item("lyrics.fontSize.in", "放大(&I)");
        let font_out = item("lyrics.fontSize.out", "縮小(&O)");
        let reset_width = MenuItem::with_id(
            "lyrics.resetWidth",
            l("lyrics.resetWidth", "重設寬度(&D)"),
            overlay,
            None,
        );
        let font = Submenu::with_id_and_items(
            "menu.lyrics.fontSize",
            l("menu.lyrics.fontSize", "字級(&Z)"),
            true,
            &[
                &font_in,
                &font_out,
                &item("lyrics.fontSize.reset", "重設(&R)"),
            ],
        )
        .map_err(|e| e.to_string())?;
        // 點一下對齊、記住這首、加到全域、說明（Qt 版 menus.l1 同一組）
        let nudge_remember = CheckMenuItem::with_id(
            "lyrics.adjust.remember",
            l("lyrics.adjust.remember", "記住這首的微調(&S)"),
            true,
            false,
            None,
        );
        let adjust = Submenu::with_id_and_items(
            "menu.lyrics.adjust",
            l("menu.lyrics.adjust", "時間微調(&J)"),
            true,
            &[
                &item("lyrics.adjust.plus100", "+100 ms(&1)"),
                &item("lyrics.adjust.minus100", "−100 ms(&2)"),
                &item("lyrics.adjust.plus10", "+10 ms(&3)"),
                &item("lyrics.adjust.minus10", "−10 ms(&4)"),
                &item("lyrics.adjust.reset", "歸零(&0)"),
                &PredefinedMenuItem::separator(),
                &item("lyrics.adjust.align", "按一下對齊(&A)"),
                &nudge_remember,
                &item("lyrics.adjust.toGlobal", "把這個值加到全域偏移(&G)"),
                &PredefinedMenuItem::separator(),
                &item("lyrics.adjust.help", "微調的說明…(&H)"),
            ],
        )
        .map_err(|e| e.to_string())?;
        // 動態的三個：內容由畫面執行緒給（Qt 版每次打開選單時填；這裡變了才換）
        let skin = Submenu::with_id(
            "menu.lyrics.skin",
            l("menu.lyrics.skin", "樣式包(&K)"),
            true,
        );
        // 樣式包清單的最後：管理…（開設定的樣式包頁）；清單插在它前面
        skin.append_items(&[
            &PredefinedMenuItem::separator(),
            &item("lyrics.skin.manage", "管理…(&M)"),
        ])
        .map_err(|e| e.to_string())?;
        let screen = Submenu::with_id(
            "menu.lyrics.screen",
            l("menu.lyrics.screen", "顯示在螢幕(&N)"),
            true,
        );
        let source = Submenu::with_id(
            "menu.lyrics.source",
            l("menu.lyrics.source", "來源播放器(&P)"),
            true,
        );
        let cjk: Vec<CheckMenuItem> = SONG_CJKS
            .iter()
            .map(|(tail, value, text)| {
                let id = format!("lyrics.cjk.{tail}");
                CheckMenuItem::with_id(&id, l(&id, text), true, *value == "auto", None)
            })
            .collect();
        let cjk_menu = Submenu::with_id(
            "menu.lyrics.cjk",
            l("menu.lyrics.cjk", "這首的漢字當作(&H)"),
            true,
        );
        for it in &cjk {
            cjk_menu.append(it).map_err(|e| e.to_string())?;
        }
        let gap: Vec<CheckMenuItem> = SONG_GAPS
            .iter()
            .map(|(tail, ms, text)| {
                let id = format!("lyrics.gap.{tail}");
                CheckMenuItem::with_id(&id, l(&id, text), true, ms.is_none(), None)
            })
            .collect();
        let gap_menu = Submenu::with_id(
            "menu.lyrics.gap",
            l("menu.lyrics.gap", "這首的間奏門檻(&G)"),
            true,
        );
        for it in &gap {
            gap_menu.append(it).map_err(|e| e.to_string())?;
        }
        let choose = MenuItem::with_id(
            "lyrics.choose",
            l("lyrics.choose", "改選歌詞…(&C)"),
            false,
            None,
        );
        let research = item("lyrics.research", "重新搜尋歌詞(&R)");
        let open_in_editor = MenuItem::with_id(
            "lyrics.openInEditor",
            l("lyrics.openInEditor", "在編輯器開啟目前歌詞(&E)"),
            false,
            None,
        );
        let mode_ktv = CheckMenuItem::with_id(
            "lyrics.mode.ktv",
            l("lyrics.mode.ktv", "透明 KTV(&K)"),
            true,
            overlay,
            None,
        );
        let mode_window = CheckMenuItem::with_id(
            "lyrics.mode.window",
            l("lyrics.mode.window", "視窗樣式(&W)"),
            true,
            !overlay,
            None,
        );
        let mode_topmost = CheckMenuItem::with_id(
            "lyrics.mode.topmost",
            l("lyrics.mode.topmost", "視窗置頂(&T)"),
            !overlay,
            false,
            None,
        );
        let mode_menu = Submenu::with_id_and_items(
            "menu.lyrics.mode",
            l("menu.lyrics.mode", "模式(&M)"),
            true,
            &[&mode_ktv, &mode_window, &mode_topmost],
        )
        .map_err(|e| e.to_string())?;
        let menu = Menu::new();
        let seps: Vec<PredefinedMenuItem> =
            (0..5).map(|_| PredefinedMenuItem::separator()).collect();
        let quit = item("lyrics.quit", "結束桌面歌詞(&X)");
        let panel = item("lyrics.panel", "顯示控制面板(&W)");
        let settings = item("lyrics.settings", "設定…(&S)");
        let about = item("lyrics.about", "關於 {lyrics}(&A)");
        // 順序照 Qt 版 menus.l1
        for it in [
            &visible as &dyn tray_icon::menu::IsMenuItem,
            &interactive,
            &seps[0],
            &mode_menu,
            &translation,
            &reading_menu,
            &font,
            &skin,
            &adjust,
            &screen,
            &reset_width,
            &cjk_menu,
            &gap_menu,
            &seps[1],
            &source,
            &choose,
            &research,
            &open_in_editor,
            &seps[2],
            &panel,
            &seps[3],
            &settings,
            &about,
            &seps[4],
            &quit,
        ] {
            menu.append(it).map_err(|e| e.to_string())?;
        }
        let mut b = tray_icon::TrayIconBuilder::new()
            .with_menu(Box::new(menu.clone()))
            // 左鍵照設定：設成「開啟選單」時才交給 tray-icon 自己開
            .with_menu_on_left_click(left == Click::Menu)
            .with_tooltip(app_name());
        if let Some(icon) = icon_file().and_then(|p| tray_icon::Icon::from_path(p, None).ok()) {
            b = b.with_icon(icon);
        }
        let icon = b.build().map_err(|e| e.to_string())?;
        let end = (
            PredefinedMenuItem::separator(),
            MenuItem::with_id(
                "lyrics.interactive.end",
                l("lyrics.interactive.end", "結束互動模式(&Q)"),
                true,
                None,
            ),
        );
        Ok(Inner {
            icon,
            menu,
            end,
            visible,
            interactive,
            translation,
            reading,
            font_in,
            font_out,
            reset_width,
            skin,
            screen,
            source,
            dyn_items: std::cell::RefCell::default(),
            cjk,
            gap,
            choose,
            open_in_editor,
            mode_ktv,
            mode_window,
            mode_topmost,
            nudge_remember,
        })
    }

    /// 動態子選單換內容：拿掉上次放的，照順序插回去（樣式包插在「管理…」前面）。
    fn fill(&self, which: Dyn, items: Vec<DynItem>) {
        let sub = match which {
            Dyn::Skin => &self.skin,
            Dyn::Screen => &self.screen,
            Dyn::Source => &self.source,
        };
        let mut all = self.dyn_items.borrow_mut();
        for old in all.remove(&which).unwrap_or_default() {
            let _ = sub.remove(&old);
        }
        let mut now = Vec::with_capacity(items.len());
        for (i, it) in items.into_iter().enumerate() {
            // 外部的字（播放器、螢幕、樣式包的名稱）：& 寫成 &&，不當助記符（Qt 版 menu_text）
            let c = CheckMenuItem::with_id(
                &it.id,
                it.text.replace('&', "&&"),
                it.enabled,
                it.checked,
                None,
            );
            let _ = sub.insert(&c, i);
            now.push(c);
        }
        all.insert(which, now);
    }

    fn rect(&self) -> Option<(f64, f64, u32, u32)> {
        self.icon
            .rect()
            .map(|r| (r.position.x, r.position.y, r.size.width, r.size.height))
    }

    fn apply(&self, op: Op) {
        match op {
            Op::Visible(on) => self.visible.set_checked(on),
            Op::Interactive(on) => self.interactive.set_checked(on),
            Op::Translation(on) => self.translation.set_checked(on),
            Op::Reading(mode) => {
                let mode = if mode == "dual_line" { "dual" } else { &mode };
                for (it, m) in self.reading.iter().zip(["none", "ruby", "dual"]) {
                    it.set_checked(m == mode);
                }
            }
            Op::Scale(percent) => {
                self.font_in.set_enabled(percent < SCALE_MAX);
                self.font_out.set_enabled(percent > SCALE_MIN);
            }
            Op::Overlay(overlay) => {
                self.reset_width.set_enabled(overlay);
                self.interactive.set_enabled(overlay);
            }
            Op::Tooltip(text) => {
                let _ = self.icon.set_tooltip(Some(&text));
            }
            Op::Notify(text, warning) => {
                let h = self.icon.window_handle() as isize;
                if !karastella_shell::winutil::tray_balloon(h, &app_name(), &text, warning) {
                    println!("系統匣：通知跳不出來");
                }
            }
            Op::Dynamic(which, items) => self.fill(which, items),
            Op::SongCjk(value) => {
                for (it, (_, v, _)) in self.cjk.iter().zip(SONG_CJKS) {
                    it.set_checked(v == value);
                }
            }
            Op::CanChoose(on) => self.choose.set_enabled(on),
            Op::HasLyrics(on) => self.open_in_editor.set_enabled(on),
            Op::Mode(ktv, topmost) => {
                self.mode_ktv.set_checked(ktv);
                self.mode_window.set_checked(!ktv);
                self.mode_topmost.set_enabled(!ktv);
                self.mode_topmost.set_checked(topmost);
            }
            Op::SongGap(ms) => {
                for (it, (_, m, _)) in self.gap.iter().zip(SONG_GAPS) {
                    it.set_checked(m == ms);
                }
            }
            Op::SongNudge(on) => self.nudge_remember.set_checked(on),

            Op::Clicks(..)
            | Op::SimulateClick(_)
            | Op::OpenMenu(_)
            | Op::ShowMenu
            | Op::BodyMenu(_) => {}
        }
    }
}

/// 系統匣執行緒的迴圈：分派訊息（選單開著時作業系統在這裡跑自己的迴圈）、套用畫面執行緒送來的事、處理點圖示。
fn run(
    inner: &Inner,
    ops: &Receiver<Op>,
    clicks: &Mutex<Vec<String>>,
    rect: &Mutex<Rect>,
    menu_open: &std::sync::atomic::AtomicBool,
    mut left: Click,
    mut double: Click,
) {
    let dbl = Duration::from_millis(u64::from(karastella_shell::msgloop::double_click_ms()));
    // 單擊在等連按間隔；連按兩下之後、連按間隔之內的那一次放開不算單擊
    let mut pending: Option<Instant> = None;
    let mut swallow_until: Option<Instant> = None;
    let mut last_rect = Instant::now();
    let fire = |c: Click| {
        if c == Click::Menu {
            menu_open.store(true, std::sync::atomic::Ordering::SeqCst);
            inner.icon.show_menu();
            menu_open.store(false, std::sync::atomic::Ordering::SeqCst);
        } else if let Some(id) = c.command() {
            lock(clicks).push(id.to_string());
        }
    };
    loop {
        if !karastella_shell::msgloop::pump(TICK) {
            break;
        }
        let mut events: Vec<(bool, bool)> = Vec::new(); // （連按兩下？, 放開？）
        while let Ok(op) = ops.try_recv() {
            match op {
                Op::Clicks(l, d) => {
                    if l != left {
                        inner.icon.set_show_menu_on_left_click(l == Click::Menu);
                    }
                    left = l;
                    double = d;
                }
                Op::SimulateClick(d) => events.push((d, true)),
                Op::OpenMenu(ms) => {
                    karastella_shell::msgloop::close_menu_after(ms);
                    fire(Click::Menu);
                }
                Op::ShowMenu => fire(Click::Menu),
                Op::BodyMenu(interactive) => {
                    // 開著的時候停在選單裡，關掉才往下走：這一段只有這一次開的時候在
                    if interactive {
                        let _ = inner.menu.append(&inner.end.0);
                        let _ = inner.menu.append(&inner.end.1);
                    }
                    fire(Click::Menu);
                    if interactive {
                        let _ = inner.menu.remove(&inner.end.1);
                        let _ = inner.menu.remove(&inner.end.0);
                    }
                }
                other => inner.apply(other),
            }
        }
        for e in TrayIconEvent::receiver().try_iter() {
            match e {
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } => events.push((false, true)),
                TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } => events.push((true, false)),
                _ => {}
            }
        }
        for (is_double, _) in events {
            if is_double {
                pending = None;
                fire(double);
                // 做完才算（打開選單時會停在選單裡）
                swallow_until = Some(Instant::now() + dbl);
            } else if swallow_until.take().is_some_and(|t| Instant::now() < t) {
                // 連按兩下的第二下放開（只認連按間隔之內的）
            } else if left == Click::Menu {
                // tray-icon 自己開了選單
            } else if double == Click::Nothing {
                fire(left);
            } else {
                pending = Some(Instant::now());
            }
        }
        if let Some(t) = pending
            && t.elapsed() >= dbl
        {
            pending = None;
            fire(left);
        }
        if last_rect.elapsed() >= Duration::from_secs(1) {
            last_rect = Instant::now();
            *lock(rect) = inner.rect();
        }
    }
}

/// 提示的文字：程式名稱一行，下面接狀態；超過上限截斷並加「…」。
pub fn tooltip_text(lines: &[String]) -> String {
    let mut text = app_name();
    for l in lines {
        text.push('\n');
        text.push_str(l);
    }
    if text.chars().count() > TOOLTIP_MAX {
        let mut cut: String = text.chars().take(TOOLTIP_MAX - 1).collect();
        cut.push('…');
        cut
    } else {
        text
    }
}

/// 外部來的字串（播放器名稱、曲名）前後加雙向隔離，免得把提示的其他字帶著反向（Qt 版 `isolate`，lyrics-ui §9.1）。
pub fn isolate(s: &str) -> String {
    format!("\u{2068}{s}\u{2069}")
}

/// 系統匣的剪影：照工作列換白色或深色的那一份。執行檔旁的 `icons/`（發行物），或從執行檔往上找
/// `apps/karastella_qt/icons/`（開發版；照這個建置用的那一套圖示）。
fn icon_file() -> Option<PathBuf> {
    let name = if karastella_shell::theme::taskbar_light() {
        "tray-on-light.ico"
    } else {
        "tray-on-dark.ico"
    };
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let beside = dir.join("icons").join(name);
    if beside.is_file() {
        return Some(beside);
    }
    dir.ancestors()
        .map(|d| {
            d.join("apps")
                .join("karastella_qt")
                .join("icons")
                .join(karastella_core::brand::icon_set())
                .join(name)
        })
        .find(|p| Path::new(p).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tooltip_is_cut_at_the_limit() {
        let short = tooltip_text(&["微調 +30 ms".to_string()]);
        assert_eq!(short, format!("{}\n微調 +30 ms", app_name()));
        // 測試不是官方建置：中性名稱（branding §1）
        assert!(short.starts_with("Desktop Lyrics"));
        let long = tooltip_text(&["あ".repeat(300)]);
        assert_eq!(long.chars().count(), TOOLTIP_MAX);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn menu_labels_come_from_the_handed_over_translations() {
        // 交過來的那一組包含選單用的指令 ID（同一個 TR_KEYS）
        let ctx = crate::tr_context("LyricsMenu");
        for id in [
            "lyrics.visible",
            "lyrics.quit",
            "lyrics.settings",
            "lyrics.about",
            "lyrics.panel",
        ] {
            assert!(ctx.iter().any(|(k, _)| k == id), "少了 {id}");
        }
        // 系統匣的執行緒：照交過來的譯文（不碰字串表）；沒交過來的照原文
        let got = std::thread::spawn(|| {
            LABELS.with(|m| {
                *m.borrow_mut() =
                    HashMap::from([("lyrics.visible".to_string(), "訳した".to_string())]);
            });
            (
                l("lyrics.visible", "顯示桌面歌詞(&V)"),
                l("lyrics.quit", "結束桌面歌詞(&X)"),
            )
        })
        .join()
        .expect("執行緒");
        assert_eq!(got.0, "訳した");
        assert_eq!(got.1, "結束桌面歌詞(&X)");
    }

    #[test]
    fn isolate_wraps_with_fsi_pdi() {
        assert_eq!(isolate("x"), "\u{2068}x\u{2069}");
    }

    #[test]
    fn click_keys() {
        assert_eq!(Click::from_key(None, Click::Panel), Click::Panel);
        assert_eq!(
            Click::from_key(Some("bogus"), Click::ToggleVisible),
            Click::ToggleVisible
        );
        assert_eq!(Click::from_key(Some("none"), Click::Panel), Click::Nothing);
        assert_eq!(Click::from_key(Some("menu"), Click::Panel).command(), None);
        assert_eq!(Click::ToggleVisible.command(), Some("lyrics.visible"));
        assert_eq!(Click::Settings.command(), Some("lyrics.settings"));
    }
}
