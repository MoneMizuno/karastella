//! Studio Rust 版的預覽（studio-ui §1.6）：嵌在主視窗（[`Preview::embedded`]），也能開成獨立的視窗。畫面、渲染端、換頁與對時全部用 Rust 版桌面歌詞的
//! 同一套（`LyricsView`＋`SlintHost`＋`Presenter`＋`Follower`），所以預覽和桌面歌詞看到的一樣。
//! 歌詞是 Studio 的工作階段（讀完之後的辨識都做過），顯示選項照設定（`Shown`）；時鐘照 Studio 的播放器：
//! 每一格把播放器的位置與在不在播交給 `Follower`（和桌面歌詞跟著播放器走同一套規則）。
//! 「檢視 ▸ 即時預覽」的選項（Qt 版 preview.py）：預覽樣式（透明 KTV＝KTV 的深色底＋
//! 桌面歌詞設定的掃光配色；視窗樣式＝系統的視窗色、文字色、強調色）、顯示翻譯（關掉時翻譯與羅馬字的列拿掉）、字級 50～200%
//! （一格 10）。存在設定檔的 `[preview] style`、`translation`、`font_scale`（和 Qt 版同一組鍵；寫檔由主視窗做，見 [`Opts::values`]）。

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use karastella_core::display::Display;
use karastella_core::edit::session::Session;
use karastella_core::ir::Document;
use karastella_core::settings::{Layer, Value};
use karastella_view::follow::{Follower, State};
use karastella_view::present::Presenter;
use karastella_view::shown::{Shown, hint_texts};
use slint::ComponentHandle;

use crate::{LyricsTimeline, LyricsView, SlintHost, Timing};

/// 時鐘（毫秒；和 `Follower` 推算用的同一個）。
fn now() -> f64 {
    karastella_shell::mono_ms()
}

/// 預覽字級的範圍（%；Qt 版 `SCALE_MIN` 等）。
pub const SCALE_MIN: i64 = 50;
pub const SCALE_MAX: i64 = 200;
pub const SCALE_STEP: i64 = 10;
pub const SCALE_DEFAULT: i64 = 100;
/// KTV 樣式的底色（Qt 版 `render/style.py` 的 `KTV["background"]`）。
const KTV_BACKGROUND: &str = "#101010";

/// 預覽的選項（`[preview]`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opts {
    /// true＝透明 KTV、false＝視窗樣式
    pub ktv: bool,
    pub translation: bool,
    /// 字級（%）
    pub scale: i64,
    /// 位置（`[preview] position`；studio-ergonomics §2）：0 右側（預設）、1 上方、2 收起
    pub pos: u8,
    /// 大小（`[preview] size`）：0 符合預覽框（預設）、1 固定比例（`font_scale`）、2 和桌面歌詞同大
    pub size: u8,
    /// 外觀（`[preview] look`；studio-ergonomics §5）：0 跟隨桌面歌詞（預設）、1 獨立設定、2 精簡條（目前這一行與下一行）
    pub look: u8,
}

/// 位置的設定值（和 [`Opts::pos`] 同一個順序）。
pub const POSITIONS: [&str; 3] = ["right", "top", "hidden"];
/// 大小的設定值（和 [`Opts::size`] 同一個順序；Qt 版 `preview.SIZES`）。
pub const SIZES: [&str; 3] = ["fit", "fixed", "overlay"];
/// 外觀的設定值（和 [`Opts::look`] 同一個順序；Qt 版 `preview.LOOKS`）。
pub const LOOKS: [&str; 3] = ["follow", "custom", "compact"];

/// 設定值在清單裡的位置（不認得的＝0）。
fn index_of(list: &[&str], v: Option<&Value>) -> u8 {
    match v {
        Some(Value::Str(s)) => list
            .iter()
            .position(|p| p == s)
            .and_then(|i| u8::try_from(i).ok())
            .unwrap_or(0),
        _ => 0,
    }
}

impl Default for Opts {
    fn default() -> Opts {
        Opts {
            ktv: true,
            translation: true,
            scale: SCALE_DEFAULT,
            pos: 0,
            size: 0,
            look: 0,
        }
    }
}

impl Opts {
    /// 照設定檔讀（不合的值用預設；Qt 版 `Preview.__init__`）。
    #[must_use]
    pub fn from_layer(layer: Option<&Layer>) -> Opts {
        // [preview] 是開放的表（settings 的 Table::Open）：設定層裡整張表存在 ["preview"]，不是逐鍵
        let table = match layer.and_then(|l| l.get(&["preview"])) {
            Some(Value::Table(t)) => Some(t),
            _ => None,
        };
        let get = |k: &str| table.and_then(|t| t.get(k));
        Opts {
            ktv: !matches!(get("style"), Some(Value::Str(s)) if s == "window"),
            translation: !matches!(get("translation"), Some(Value::Bool(false))),
            scale: match get("font_scale") {
                Some(Value::Int(i)) if (SCALE_MIN..=SCALE_MAX).contains(i) => *i,
                _ => SCALE_DEFAULT,
            },
            pos: index_of(&POSITIONS, get("position")),
            size: index_of(&SIZES, get("size")),
            look: index_of(&LOOKS, get("look")),
        }
    }

    /// 要寫回設定檔的值：（`[preview]` 底下的鍵, 值）。
    #[must_use]
    pub fn values(&self) -> [(&'static str, Value); 6] {
        [
            (
                "style",
                Value::Str(if self.ktv { "ktv" } else { "window" }.into()),
            ),
            ("translation", Value::Bool(self.translation)),
            ("font_scale", Value::Int(self.scale)),
            (
                "position",
                Value::Str(POSITIONS[usize::from(self.pos.min(2))].into()),
            ),
            (
                "size",
                Value::Str(SIZES[usize::from(self.size.min(2))].into()),
            ),
            (
                "look",
                Value::Str(LOOKS[usize::from(self.look.min(2))].into()),
            ),
        ]
    }

    /// 字級 ▸ 放大、縮小、重設與大小三種之後的選項（Qt 版 `_step`、`set_size_mode`）：放大縮小從目前實際的比例
    /// （`current`，%）取整到一級起算、夾在範圍裡，並切成固定比例；重設＝回到符合預覽框。
    #[must_use]
    pub fn sized(&self, id: &str, current: f64) -> Opts {
        let mut o = *self;
        match id {
            "view.preview.fontSize.in" | "view.preview.fontSize.out" => {
                let base = if self.size == 1 {
                    self.scale
                } else {
                    (current / SCALE_STEP as f64).round() as i64 * SCALE_STEP
                };
                let d = if id.ends_with(".in") {
                    SCALE_STEP
                } else {
                    -SCALE_STEP
                };
                o.scale = (base + d).clamp(SCALE_MIN, SCALE_MAX);
                o.size = 1;
            }
            "view.preview.fontSize.reset" => o.size = 0,
            id => {
                if let Some(k) = id.strip_prefix("view.preview.size.")
                    && let Some(i) = SIZES.iter().position(|x| *x == k)
                {
                    o.size = u8::try_from(i).unwrap_or(0);
                }
            }
        }
        o
    }

    /// 選單上要勾的項目（樣式、顯示翻譯、位置、大小）。
    #[must_use]
    pub fn check_marks(&self) -> Vec<(String, bool)> {
        let mut v = vec![
            ("view.preview.style.ktv".to_string(), self.ktv),
            ("view.preview.style.window".to_string(), !self.ktv),
            ("view.preview.translation".to_string(), self.translation),
        ];
        for (i, k) in POSITIONS.iter().enumerate() {
            v.push((
                format!("view.preview.position.{k}"),
                usize::from(self.pos) == i,
            ));
        }
        for (i, k) in SIZES.iter().enumerate() {
            v.push((
                format!("view.preview.size.{k}"),
                usize::from(self.size) == i,
            ));
        }
        for (i, k) in LOOKS.iter().enumerate() {
            v.push((
                format!("view.preview.look.{k}"),
                usize::from(self.look) == i,
            ));
        }
        v
    }

    /// 預覽右上角的大小標籤：符合預覽框／固定比例 n%／和桌面歌詞同大（字和選項頁同一句）。
    #[must_use]
    pub fn size_text(&self) -> String {
        let t = |s: &str| crate::tc("Options", "", s);
        match self.size {
            1 => format!("{} {}%", t("固定比例"), self.scale),
            2 => t("和桌面歌詞同大"),
            _ => t("符合預覽框"),
        }
    }
}

/// 照預覽的選項改外觀：字級換成預覽的；KTV＝深色底＋掃光配色照桌面歌詞設定、視窗樣式＝系統的視窗色、文字色、強調色。
#[must_use]
pub fn styled(mut look: karastella_view::look::Look, opts: Opts) -> karastella_view::look::Look {
    // 和桌面歌詞同大＝照桌面歌詞的字級（`look` 本來的）；其他照預覽的（符合預覽框時嵌在主視窗的再換成框算的，見 `fitted`）
    if opts.size != 2 {
        look.scale_percent = opts.scale as f64;
    }
    look.opacity = 100;
    if opts.ktv {
        look.window_background = Some(KTV_BACKGROUND.into());
    } else {
        look.window_background = None;
        #[cfg(windows)]
        {
            let s = karastella_shell::theme::system_colors();
            look.unsung = s.text;
            look.sung = s.highlight;
            look.window_background = Some(s.window);
        }
        #[cfg(target_os = "android")]
        if let (Some(window), Some(text), Some(highlight)) = (
            crate::android::system_color("system:window"),
            crate::android::system_color("system:text"),
            crate::android::system_color("system:highlight"),
        ) {
            look.unsung = text;
            look.sung = highlight;
            look.window_background = Some(window);
        }
    }
    look
}

/// `[overlay]` 裡不算外觀的鍵（Qt 版 preview.py 的 `NOT_LOOK`）：從桌面歌詞複製外觀時不抄。
pub const NOT_LOOK: [&str; 21] = [
    "mode",
    "topmost",
    "position",
    "anchor",
    "margin",
    "screen",
    "source",
    "when_no_lyrics",
    "when_player_stopped",
    "when_player_closed",
    "player_offsets",
    "offset_ms",
    "hotkeys",
    "tray_left_click",
    "tray_double_click",
    "android_passthrough",
    "android_fps",
    "android_lyrics_tree",
    "android_all_files",
    "width",
    "click_through",
];

/// 一張設定表（`[preview.custom]`、`[overlay]`）。
pub type Table = BTreeMap<String, Value>;

/// 從桌面歌詞複製外觀：`[overlay]` 裡和外觀有關的鍵整組（Qt 版 `copy_from_lyrics`）。
#[must_use]
pub fn look_of(layer: Option<&Layer>) -> Table {
    match layer.and_then(|l| l.get(&["overlay"])) {
        Some(Value::Table(t)) => t
            .iter()
            // 手機專用的（`android_…`）也不是外觀（settings §8.14）
            .filter(|(k, _)| !NOT_LOOK.contains(&k.as_str()) && !k.starts_with("android_"))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        _ => Table::new(),
    }
}

/// 設定檔裡的 `[preview.custom]`（沒有、不是表＝None）。
#[must_use]
pub fn custom_of(layer: Option<&Layer>) -> Option<Table> {
    match layer.and_then(|l| l.get(&["preview"])) {
        Some(Value::Table(t)) => match t.get("custom") {
            Some(Value::Table(c)) => Some(c.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// 預覽照哪一份設定畫：外觀是獨立設定（`look` 1）而且有 `[preview.custom]` 時，`[overlay]` 換成它（同一套鍵；
/// Qt 版 `apply_fonts` 的 `mine`），其他照原本的設定。
#[must_use]
pub fn shown_layer(layer: Option<&Layer>, custom: Option<&Table>, opts: Opts) -> Option<Layer> {
    let Some(c) = custom.filter(|_| opts.look == 1) else {
        return layer.cloned();
    };
    let mut l = layer.cloned().unwrap_or_default();
    l.values
        .insert(vec!["overlay".to_string()], Value::Table(c.clone()));
    Some(l)
}

/// 讀好的樣式包：（識別碼, 它寫的 `[overlay]`；找不到、不能用時 None）。
type SkinRead = RefCell<Option<(String, Option<Value>)>>;

/// 套上設定選的樣式包（和桌面歌詞同一個；overlay-design §7）：換了才重讀；沒選、不能用時照原本的設定。
fn with_skin(read: &SkinRead, layer: Option<Layer>) -> Option<Layer> {
    let mut read = read.borrow_mut();
    let Some(id) = crate::skin_id_of(layer.as_ref()) else {
        *read = None;
        return layer;
    };
    if read.as_ref().is_none_or(|(x, _)| *x != id) {
        *read = Some((
            id.clone(),
            crate::songlyrics::load_skin_id(&id, layer.as_ref()),
        ));
    }
    match read.as_ref().and_then(|(_, o)| o.as_ref()) {
        Some(o) => Some(crate::skinned(layer.as_ref(), o)),
        None => layer,
    }
}

/// 嵌在右欄時「符合預覽框」的字級（百分比）：照桌面歌詞的基準大小（寬 600、高 260 的框放得下兩行）換算框的寬與高，取小的那一邊；
/// 25～100（PV-192；Qt 版是照實際排好的寬與高算，PV-178）。
#[must_use]
pub fn fit_percent(frame_w: f64, frame_h: f64) -> f64 {
    (100.0 * (frame_w / 600.0).min(frame_h / 260.0)).clamp(25.0, 100.0)
}

/// 大小是「符合預覽框」時，字級換成照框算的（嵌在主視窗時才有框；獨立視窗照預覽的字級）。
fn fitted(
    mut look: karastella_view::look::Look,
    fit: Option<f64>,
    opts: Opts,
) -> karastella_view::look::Look {
    if opts.size == 0
        && let Some(f) = fit
    {
        look.scale_percent = f;
    }
    look
}

/// 預覽視窗。
/// 預覽目前顯示的文件、它自己的顯示狀態與音檔長度（換樣式時照它重建）。
type Source = (Document, Song, Option<i64>);

pub struct Preview {
    /// 獨立的預覽視窗（嵌在主視窗右欄時是 None）
    win: Option<LyricsView>,
    /// 嵌在主視窗時「符合預覽框」的字級（百分比；PV-192；框大小變了重算），獨立視窗時 None
    fit: Cell<Option<f64>>,
    presenter: Rc<RefCell<Presenter<LyricsTimeline, SlintHost>>>,
    /// 上一次交給 `Follower` 的（位置, 在不在播）
    last: Cell<Option<(f64, bool)>>,
    opts: Cell<Opts>,
    /// 上一次的（文件, 音檔長度, 設定）：改了顯示翻譯時重建
    source: RefCell<Option<Source>>,
    /// 桌面歌詞改過設定之後的那一份（[`Preview::settings_changed`]）：有就蓋過呼叫端傳進來的（那是啟動時讀的）
    live: RefCell<Option<Layer>>,
    /// 獨立設定的外觀（`[preview.custom]`；外觀選獨立設定時照它畫）
    custom: RefCell<Option<Table>>,
    /// 套用中的樣式包（見 [`with_skin`]）
    skin: SkinRead,
}

/// 這一份文件自己的顯示狀態（Qt 版 `Session.display_scene`）：間奏的門檻與標記、讀音顯示、隱藏的軌、專案覆寫的 `[timing]`。
#[derive(Clone, Default)]
pub struct Song {
    interlude: karastella_core::display::SongInterlude,
    hidden: std::collections::BTreeSet<karastella_core::ir::Id>,
    /// None＝照設定（沒有工作階段時）
    reading: Option<karastella_core::project::ReadingDisplay>,
    timing: Layer,
}

impl Song {
    #[must_use]
    pub fn of(s: &Session) -> Song {
        let mut timing = s.project_layer();
        timing
            .values
            .retain(|k, _| k.first().is_some_and(|x| x == "timing"));
        Song {
            interlude: s.song_interlude().clone(),
            hidden: s.hidden_tracks().into_iter().collect(),
            reading: Some(s.reading_display()),
            timing,
        }
    }
}

/// 照設定把文件建成顯示時間軸（和桌面歌詞同一套顯示選項）；`translation` 是 false 時翻譯與羅馬字不顯示（預覽的「顯示翻譯」）；`compact`＝精簡條：
/// 捲動、只排目前這一行與下一行、不顯示翻譯（Qt 版 `Preview.refresh` 的 compact）。
#[must_use]
pub fn display_with(
    doc: &Document,
    duration_ms: Option<i64>,
    layer: Option<&Layer>,
    translation: bool,
    compact: bool,
    song: &Song,
) -> Display {
    let mut own = layer.cloned().unwrap_or_default();
    own.values.extend(song.timing.values.clone());
    let layer = (layer.is_some() || !song.timing.values.is_empty()).then_some(&own);
    let mut shown = Shown::from_settings(layer);
    if let Some(r) = song.reading {
        // Studio 的預覽一律顯示同時歌詞與羅馬字（隱藏的軌除外），讀音照編輯區的顯示方式
        shown.reading = r;
        shown.simultaneous = true;
        shown.romanization = true;
    }
    if compact {
        shown.flow = karastella_core::display::Flow::Scroll;
        shown.lines = 2;
    }
    if !translation || compact {
        shown.translation_visible = false;
        shown.romanization = false;
    }
    let title = doc.meta.title.clone().unwrap_or_default();
    let artist = doc.meta.artists.join("、");
    let hints = hint_texts(shown.hint, &shown.hint_text, &title, &artist, &|s: &str| {
        crate::tc("InterludeHint", "", s)
    });
    let mut opts = shown.options(
        doc,
        duration_ms,
        None,
        song.interlude.gap_ms,
        hints,
        song.interlude.marks.clone(),
    );
    opts.hidden = song.hidden.clone();
    Display::build(doc, &opts)
}

impl Preview {
    /// 建預覽視窗（視窗樣式、不是透明的桌面歌詞）；還沒 `show`。
    pub fn new(layer: Option<&Layer>) -> Result<Preview, slint::PlatformError> {
        let ui = LyricsView::new()?;
        ui.set_overlay(false);
        let timing = Rc::new(Cell::new(Timing::default()));
        let mut host = SlintHost::new(&ui, timing.clone());
        let opts = Opts::from_layer(layer);
        let custom = custom_of(layer);
        let skin = SkinRead::default();
        let shown = with_skin(&skin, shown_layer(layer, custom.as_ref(), opts));
        host.restyle(styled(crate::look_for(shown.as_ref()), opts));
        let presenter = Rc::new(RefCell::new(Presenter::new(
            host,
            Follower::new(),
            Box::new(now),
        )));
        let t = timing.clone();
        ui.on_lyric_time(move |_| t.get().at(now()) as f32);
        // 每一格：到了就換頁（別處正借著就跳過這一格）
        let p2 = presenter.clone();
        ui.on_frame(move || {
            let n = now();
            let Ok(mut p) = p2.try_borrow_mut() else {
                return;
            };
            if p.host.switch_if_due(n) {
                p.page_switched();
            }
        });
        crate::apply_layout(&ui, &karastella_view::place::Layout::from_layer(layer));
        ui.window().set_size(slint::LogicalSize::new(1000.0, 260.0));
        Ok(Preview {
            win: Some(ui),
            fit: Cell::new(None),
            presenter,
            last: Cell::new(None),
            opts: Cell::new(opts),
            source: RefCell::default(),
            live: RefCell::default(),
            custom: RefCell::new(custom),
            skin,
        })
    }

    /// 嵌在 Studio 主視窗右欄的預覽（標題列＋和桌面歌詞同一套掃光；`StudioWindow` 的 `pv-*` 轉給 `LyricsPane`）。
    /// 大小「符合預覽框」：照框的寬與高算字級（[`fit_percent`]），再乘上預覽的字級比例。
    #[cfg(kt_studio_ui)]
    pub fn embedded(ui: &crate::StudioWindow, layer: Option<&Layer>) -> Preview {
        let timing = Rc::new(Cell::new(Timing::default()));
        let mut host = SlintHost::on(crate::SurfaceRef::Studio(ui.as_weak()), timing.clone());
        let opts = Opts::from_layer(layer);
        let custom = custom_of(layer);
        let fit = fit_percent(
            f64::from(ui.get_pv_frame_w()),
            f64::from(ui.get_pv_frame_h()),
        );
        let skin = SkinRead::default();
        let shown = with_skin(&skin, shown_layer(layer, custom.as_ref(), opts));
        host.restyle(fitted(
            styled(crate::look_for(shown.as_ref()), opts),
            Some(fit),
            opts,
        ));
        let presenter = Rc::new(RefCell::new(Presenter::new(
            host,
            Follower::new(),
            Box::new(now),
        )));
        let t = timing.clone();
        ui.on_pv_lyric_time(move |_| t.get().at(now()) as f32);
        let p2 = presenter.clone();
        ui.on_pv_frame(move || {
            let n = now();
            let Ok(mut p) = p2.try_borrow_mut() else {
                return;
            };
            if p.host.switch_if_due(n) {
                p.page_switched();
            }
        });
        crate::apply_layout(ui, &karastella_view::place::Layout::from_layer(layer));
        Preview {
            win: None,
            fit: Cell::new(Some(fit)),
            presenter,
            last: Cell::new(None),
            opts: Cell::new(opts),
            source: RefCell::default(),
            live: RefCell::default(),
            custom: RefCell::new(custom),
            skin,
        }
    }

    /// 獨立的預覽視窗（嵌在右欄時 None）。
    #[must_use]
    pub fn win(&self) -> Option<&LyricsView> {
        self.win.as_ref()
    }

    /// 目前的預覽選項。
    #[must_use]
    pub fn opts(&self) -> Opts {
        self.opts.get()
    }

    /// 預覽照哪一份設定畫（見 [`shown_layer`]）。
    fn shown(&self, layer: Option<&Layer>) -> Option<Layer> {
        let live = self.live.borrow();
        let own = shown_layer(
            live.as_ref().or(layer),
            self.custom.borrow().as_ref(),
            self.opts.get(),
        );
        with_skin(&self.skin, own)
    }

    /// 桌面歌詞改了設定（字型、外觀、行數…）：照新的重畫、重建（Qt 版 `Messages.settings_changed`）。
    pub fn settings_changed(&self, now: Layer) {
        *self.custom.borrow_mut() = custom_of(Some(&now));
        *self.live.borrow_mut() = Some(now);
        // 樣式包的檔案可能也改過（「重新載入樣式包」）：重讀
        *self.skin.borrow_mut() = None;
        self.restyle(None);
        self.rebuild(None);
    }

    /// 換獨立設定的外觀（從桌面歌詞複製之後）：外觀是獨立設定時馬上照新的重畫。
    pub fn set_custom(&self, custom: Option<Table>, layer: Option<&Layer>) {
        *self.custom.borrow_mut() = custom;
        if self.opts.get().look == 1 {
            self.restyle(layer);
            self.rebuild(layer);
        }
    }

    fn restyle(&self, layer: Option<&Layer>) {
        let opts = self.opts.get();
        self.presenter.borrow_mut().host.restyle(fitted(
            styled(crate::look_for(self.shown(layer).as_ref()), opts),
            self.fit.get(),
            opts,
        ));
    }

    /// 照上一次的文件重建（顯示選項改了時）。
    fn rebuild(&self, layer: Option<&Layer>) {
        let src = self.source.borrow().clone();
        if let Some((doc, song, dur)) = src {
            self.set(&doc, song, dur, layer);
        }
    }

    /// 換預覽選項（選單的樣式、顯示翻譯、字級）：重新套外觀；顯示翻譯改了時重建歌詞。`layer` 是目前的設定（外觀的其他部分照它）。
    pub fn set_opts(&self, opts: Opts, layer: Option<&Layer>) {
        let old = self.opts.replace(opts);
        self.restyle(layer);
        // 獨立設定的外觀連顯示選項（行數、換句方式…）也是自己一份：換外觀也重建
        if old.translation != opts.translation || old.look != opts.look {
            self.rebuild(layer);
        }
    }

    /// 預覽框的大小變了（分隔線、放上方、視窗大小）：重算「符合預覽框」的字級，差 1% 以上才重套外觀（免得拖的時候一直重排）。
    pub fn refit(&self, frame_w: f64, frame_h: f64, layer: Option<&Layer>) {
        let Some(old) = self.fit.get() else { return };
        let f = fit_percent(frame_w, frame_h);
        if (f - old).abs() < 1.0 {
            return;
        }
        self.fit.set(Some(f));
        if self.opts.get().size == 0 {
            self.restyle(layer);
        }
    }

    /// 目前實際的字級（%）：固定比例＝預覽的、和桌面歌詞同大＝桌面歌詞的、符合預覽框＝照框算的。
    #[must_use]
    pub fn percent(&self, layer: Option<&Layer>) -> f64 {
        let o = self.opts.get();
        match o.size {
            1 => o.scale as f64,
            2 => crate::look_for(self.shown(layer).as_ref()).scale_percent,
            _ => self.fit.get().unwrap_or(o.scale as f64),
        }
    }

    /// 換一份歌詞（開檔、換文件時）。
    pub fn set_session(&self, s: &Session, duration_ms: Option<i64>, layer: Option<&Layer>) {
        self.set(s.document(), Song::of(s), duration_ms, layer);
    }

    fn set(&self, doc: &Document, song: Song, duration_ms: Option<i64>, layer: Option<&Layer>) {
        let o = self.opts.get();
        let shown = self.shown(layer);
        let d = display_with(
            doc,
            duration_ms,
            shown.as_ref(),
            o.translation,
            o.look == 2,
            &song,
        );
        *self.source.borrow_mut() = Some((doc.clone(), song, duration_ms));
        let mut p = self.presenter.borrow_mut();
        p.set_display(Some(LyricsTimeline(d)));
        let s = p.follower.track(now());
        p.apply(Some(s));
        self.last.set(None);
    }

    /// 跳轉（Studio 自己跳的：開頭、停止、拖位置）。
    pub fn seek(&self, pos_ms: f64) {
        let mut p = self.presenter.borrow_mut();
        let s = p.follower.seek(pos_ms, now());
        p.apply(Some(s));
        self.last
            .set(self.last.get().map(|(_, playing)| (pos_ms, playing)));
    }

    /// 播放器現在的位置、在不在播、播放速率（每一格）。
    pub fn update(&self, pos_ms: f64, playing: bool, rate: f64) {
        let n = now();
        let mut p = self.presenter.borrow_mut();
        if self.last.get().map(|l| l.1) != Some(playing) {
            let s = p
                .follower
                .set_state(if playing { State::Play } else { State::Pause }, n);
            p.apply(s);
        }
        let s = p.follower.position_rate(pos_ms, n, n, Some(rate));
        p.apply(s);
        let s = p.follower.tick(n);
        p.apply(s);
        self.last.set(Some((pos_ms, playing)));
    }

    /// 現在畫面上顯示的歌詞時間（毫秒；測試與記錄用）。
    #[must_use]
    pub fn lyric_time(&self) -> f64 {
        self.presenter.borrow().host.timing.get().at(now())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 照設定檔的寫法讀成設定層（和 Studio 啟動時同一條路）。
    fn layer_from(toml: &str) -> Layer {
        karastella_core::settings::parse_global(toml.as_bytes()).layer
    }

    /// 獨立設定（Qt 版 copy_from_lyrics、apply_fonts 的 mine）：複製只抄外觀的鍵；選獨立設定時 `[overlay]` 換成那一份，
    /// 跟隨桌面歌詞時照原本的
    #[test]
    fn custom_look_replaces_the_overlay_table() {
        let l = layer_from(
            "[overlay]
font_scale = 130
position = \"top\"
hotkeys = { toggle = \"Ctrl+Alt+L\" }
[preview]
look = \"custom\"
[preview.custom]
font_scale = 80
",
        );
        let copied = look_of(Some(&l));
        assert_eq!(copied.get("font_scale"), Some(&Value::Int(130)));
        assert!(!copied.contains_key("position") && !copied.contains_key("hotkeys"));
        let custom = custom_of(Some(&l)).expect("讀得到 [preview.custom]");
        assert_eq!(custom.get("font_scale"), Some(&Value::Int(80)));
        let opts = Opts::from_layer(Some(&l));
        assert_eq!(opts.look, 1);
        let shown = shown_layer(Some(&l), Some(&custom), opts).expect("有設定");
        assert_eq!(crate::look_for(Some(&shown)).scale_percent, 80.0);
        let follow =
            shown_layer(Some(&l), Some(&custom), Opts { look: 0, ..opts }).expect("有設定");
        assert_eq!(crate::look_for(Some(&follow)).scale_percent, 130.0);
        // 沒有 [preview.custom]（還沒複製過）照原本的
        assert_eq!(
            crate::look_for(shown_layer(Some(&l), None, opts).as_ref()).scale_percent,
            130.0
        );
    }

    /// 存下去的設定下次開啟讀得回來（以前逐鍵查開放的表，一項都沒讀到）
    #[test]
    fn opts_round_trip_through_the_settings_file() {
        let l = layer_from(
            "[preview]
style = \"window\"
translation = false
font_scale = 110
position = \"top\"
size = \"fixed\"
look = \"compact\"
",
        );
        assert_eq!(
            Opts::from_layer(Some(&l)),
            Opts {
                ktv: false,
                translation: false,
                scale: 110,
                pos: 1,
                size: 1,
                look: 2,
            }
        );
    }

    #[test]
    fn opts_read_clamp_and_write_like_qt() {
        assert_eq!(Opts::from_layer(None), Opts::default());
        let o = Opts {
            ktv: false,
            translation: false,
            scale: 200,
            pos: 1,
            size: 1,
            look: 0,
        };
        assert_eq!(o.sized("view.preview.fontSize.in", 0.0).scale, 200);
        assert_eq!(o.sized("view.preview.fontSize.out", 0.0).scale, 190);
        assert_eq!(o.sized("view.preview.fontSize.reset", 0.0).size, 0);
        let v = o.values();
        assert_eq!(v[0], ("style", Value::Str("window".into())));
        assert_eq!(v[1], ("translation", Value::Bool(false)));
        assert_eq!(v[2], ("font_scale", Value::Int(200)));
        assert_eq!(v[3], ("position", Value::Str("top".into())));
        assert_eq!(v[4], ("size", Value::Str("fixed".into())));
        let low = Opts { scale: 50, ..o };
        assert_eq!(low.sized("view.preview.fontSize.out", 0.0).scale, 50);
    }

    /// 大小：符合預覽框時放大從目前實際的比例（61%→60）起算、切成固定比例；大小三種照選單換；不認得的設定值＝符合預覽框
    #[test]
    fn size_modes_follow_qt() {
        let fit = Opts::default();
        let up = fit.sized("view.preview.fontSize.in", 61.0);
        assert_eq!((up.size, up.scale), (1, 70));
        let down = fit.sized("view.preview.fontSize.out", 30.0);
        assert_eq!((down.size, down.scale), (1, SCALE_MIN));
        assert_eq!(fit.sized("view.preview.size.overlay", 0.0).size, 2);
        assert_eq!(
            up.sized("view.preview.size.fit", 0.0),
            Opts { size: 0, ..up }
        );
        assert_eq!(fit.sized("view.preview.size.huge", 0.0), fit);
        for (v, want) in [("fit", 0), ("fixed", 1), ("overlay", 2), ("big", 0)] {
            let l = layer_from(&format!(
                "[preview]
size = \"{v}\"
"
            ));
            assert_eq!(Opts::from_layer(Some(&l)).size, want, "{v}");
        }
        let marks = up.check_marks();
        assert!(marks.contains(&("view.preview.size.fixed".to_string(), true)));
        assert!(marks.contains(&("view.preview.size.fit".to_string(), false)));
        // 和桌面歌詞同大：字級照桌面歌詞的、不換成預覽的；符合預覽框：嵌在主視窗時換成框算的
        let look = karastella_view::look::look(None);
        let ov = styled(
            look.clone(),
            Opts {
                scale: 150,
                size: 2,
                ..fit
            },
        );
        assert!((ov.scale_percent - look.scale_percent).abs() < f64::EPSILON);
        let f = fitted(styled(look.clone(), fit), Some(61.0), fit);
        assert!((f.scale_percent - 61.0).abs() < f64::EPSILON);
        let fx = fitted(styled(look, up), Some(61.0), up);
        assert!((fx.scale_percent - 70.0).abs() < f64::EPSILON);
    }

    /// 預覽的位置（[preview] position）：照設定讀；不認得的值用右側
    #[test]
    fn position_reads_known_values_only() {
        for (v, want) in [("right", 0), ("top", 1), ("hidden", 2), ("left", 0)] {
            let l = layer_from(&format!(
                "[preview]
position = \"{v}\"
"
            ));
            assert_eq!(Opts::from_layer(Some(&l)).pos, want, "{v}");
        }
    }

    /// 右欄 380×210（藍圖）的框：寬是限制的那一邊，約 61%；很小的框不小於 25%、很大的不大於 100%。
    #[test]
    fn fit_follows_the_smaller_side() {
        assert!((fit_percent(364.0, 182.0) - 100.0 * 364.0 / 600.0).abs() < 1e-9);
        assert!((fit_percent(10.0, 10.0) - 25.0).abs() < 1e-9);
        assert!((fit_percent(4000.0, 4000.0) - 100.0).abs() < 1e-9);
    }

    #[test]
    fn styled_sets_scale_and_background() {
        let look = karastella_view::look::look(None);
        let k = styled(look.clone(), Opts::default());
        assert_eq!(k.window_background.as_deref(), Some(KTV_BACKGROUND));
        assert!((k.scale_percent - 100.0).abs() < f64::EPSILON);
        let w = styled(
            look,
            Opts {
                ktv: false,
                translation: true,
                scale: 150,
                pos: 0,
                size: 1,
                look: 0,
            },
        );
        assert!((w.scale_percent - 150.0).abs() < f64::EPSILON);
        assert_ne!(w.window_background.as_deref(), Some(KTV_BACKGROUND));
    }
}
