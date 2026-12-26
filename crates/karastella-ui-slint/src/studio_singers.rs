//! 標註（studio-ui §2.2「歌詞 ▸ 標註 ▸」；Qt 版 `apps/karastella_studio/marks.py`）。
//! 演唱者、聲部、強調、結尾標記、資訊行都是選單項；「管理演唱者…」有自己的對話框。
//!
//! - 演唱者是動態子選單（[`Marks::singer_items`] 給名單與勾選），按一下切換（`toggle_singer`）；
//!   「無」＝`clear_singers`。
//! - 聲部五項單選（主唱／伴唱／即興／合唱／無）＝`set_part`；強調＝`toggle_emphasis`；
//!   結尾標記與資訊行＝`toggle_mark(MarkKind::End／Info)`。
//! - 選單的勾選照核心 `mark_state`：`Some(true)`＝全部、`Some(false)`＝都沒有、`None`＝有的有、有的沒有
//!   （畫面上寫「（部分）」）。
//! - **這些都不動時間，所以打點模式中也能用**；翻譯、羅馬字軌的行不標（核心回 `NotMarkTrack`）。
//! - **管理演唱者…**（`singer.manage`）：清單（色塊、名稱、讀音、種類、用到幾行）＋新增…／編輯…／刪除…；
//!   刪除先寫明用到幾行、預設按鈕是取消（和刪除軌同一個確認框）。新增與編輯是同一個對話框（選色器在裡面）。
//! - 每一個都是一步復原。
//! - 選色器的換算在這裡：[`hsv_to_hex`]、[`hex_to_hsv`]（色相 0–360、飽和與明度 0–100）。
//!   畫面用數字框而不是色相環與滑桿（PV-402；數字可精確輸入、用既有的 `KNumber`）。

use std::rc::Rc;

use std::cell::{Cell, RefCell};

use karastella_core::edit::session::{MarkKind, MarkRefusal, MarkState, Session, SingerSpec};
use karastella_core::ir::{Id, Part, SingerKind, TrackRole};
use slint::{ComponentHandle, Model};

use crate::studio_transform::plain;

/// 這個模組做的指令。
pub const IDS: &[&str] = &[
    "lyric.mark.singer.none",
    "lyric.mark.singer.manage",
    "lyric.mark.part.lead",
    "lyric.mark.part.backing",
    "lyric.mark.part.adlib",
    "lyric.mark.part.chorus",
    "lyric.mark.part.none",
    "lyric.mark.emphasis",
    "lyric.mark.ending",
    "lyric.mark.info",
];

fn t(s: &str) -> String {
    plain(crate::tc("Marks", "", s))
}

/// 按鈕的字：留著助記符（KButton 畫面拿掉「&」、Alt＋字母按得到）。
fn k(s: &str) -> String {
    crate::tc("Marks", "", s)
}

/// 聲部的五個指令 → 要設成哪一個聲部（`none` ＝ 不標）。
#[must_use]
pub fn part_of(id: &str) -> Option<Option<Part>> {
    match id {
        "lyric.mark.part.lead" => Some(Some(Part::Lead)),
        "lyric.mark.part.backing" => Some(Some(Part::Backing)),
        "lyric.mark.part.adlib" => Some(Some(Part::Adlib)),
        "lyric.mark.part.chorus" => Some(Some(Part::Chorus)),
        "lyric.mark.part.none" => Some(None),
        _ => None,
    }
}

/// 結尾標記與資訊行的指令 → 哪一種行標記。
#[must_use]
pub fn mark_of(id: &str) -> Option<MarkKind> {
    match id {
        "lyric.mark.ending" => Some(MarkKind::End),
        "lyric.mark.info" => Some(MarkKind::Info),
        _ => None,
    }
}

/// 做不了的原因（Qt 版 `refusal_text`）。
#[must_use]
pub fn refusal_text(r: MarkRefusal) -> String {
    match r {
        MarkRefusal::ReadOnly => t("此文件僅供檢視，無法修改。"),
        MarkRefusal::NoSelection => t("先選一行或一個單位。"),
        MarkRefusal::NotMarkTrack => t("翻譯、羅馬字軌的行不標演唱者、聲部與行標記。"),
        MarkRefusal::NoSinger => t("找不到這位演唱者。"),
        MarkRefusal::EmptyName => t("演唱者的名稱不得為空白。"),
        MarkRefusal::DuplicateName => t("已經有同名的演唱者。"),
        MarkRefusal::BadColor => t("顏色要寫成 #RRGGBB。"),
        MarkRefusal::Unchanged => t("無需變更。"),
    }
}

/// 指令能不能用：有開著的文件、而且目前軌會標（主歌詞或同時歌詞軌）。
/// **不看打點模式**——標註不動時間，打點模式中照樣可以標。
#[must_use]
pub fn enabled(id: &str, has_session: bool, current: Option<TrackRole>) -> bool {
    IDS.contains(&id) && has_session && marks_track(current)
}

/// 這種軌標不標（翻譯、羅馬字軌不標）。
#[must_use]
pub fn marks_track(current: Option<TrackRole>) -> bool {
    matches!(
        current,
        Some(TrackRole::Main | TrackRole::Simultaneous) | None
    )
}

/// 選單上這一項的勾選（`Some(true)`＝打勾、`Some(false)`＝沒勾、`None`＝部分）。
#[must_use]
pub fn check_of(state: &MarkState, id: &str) -> Option<bool> {
    if let Some(p) = part_of(id) {
        // 聲部是單選：都一樣而且就是這一個才打勾
        return state.part.map(|now| now == p);
    }
    match id {
        "lyric.mark.emphasis" => state.emphasis,
        "lyric.mark.ending" => state.end,
        "lyric.mark.info" => state.info,
        // 「無」：一位演唱者都沒標時打勾
        "lyric.mark.singer.none" => Some(state.singers.iter().all(|(_, on)| on == &Some(false))),
        _ => Some(false),
    }
}

/// 演唱者子選單一項的字：選取的行有的有、有的沒有時（勾選是 `None`）寫「名字（部分）」。
#[must_use]
pub fn singer_title(name: &str, check: Option<bool>) -> String {
    let name = name.replace('&', "&&");
    if check.is_none() {
        crate::tf("Marks", "{0}（部分）", &[&name])
    } else {
        name
    }
}

/// 色相（0–360）、飽和與明度（0–100）換成 `#RRGGBB`（選色器用）。
#[must_use]
pub fn hsv_to_hex(h: i32, s: i32, v: i32) -> String {
    let (h, s, v) = (
        f64::from(h.rem_euclid(360)),
        f64::from(s.clamp(0, 100)) / 100.0,
        f64::from(v.clamp(0, 100)) / 100.0,
    );
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let byte = |f: f64| ((f + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    format!("#{:02X}{:02X}{:02X}", byte(r), byte(g), byte(b))
}

/// `#RRGGBB` 換成（色相 0–360, 飽和 0–100, 明度 0–100）；看不懂時 None。
#[must_use]
pub fn hex_to_hsv(hex: &str) -> Option<(i32, i32, i32)> {
    let t = hex.trim();
    let body = t.strip_prefix('#')?;
    if body.len() != 6 || !body.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let part = |i: usize| u8::from_str_radix(&body[i..i + 2], 16).ok();
    let (r, g, b) = (
        f64::from(part(0)?) / 255.0,
        f64::from(part(2)?) / 255.0,
        f64::from(part(4)?) / 255.0,
    );
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d <= f64::EPSILON {
        0.0
    } else if (max - r).abs() <= f64::EPSILON {
        60.0 * (((g - b) / d) % 6.0)
    } else if (max - g).abs() <= f64::EPSILON {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    let h = if h < 0.0 { h + 360.0 } else { h };
    let s = if max <= f64::EPSILON { 0.0 } else { d / max };
    #[allow(clippy::cast_possible_truncation)]
    Some((
        h.round() as i32 % 360,
        (s * 100.0).round() as i32,
        (max * 100.0).round() as i32,
    ))
}

/// 色碼合不合（核心也會擋，這裡是為了打字時就寫明）。
#[must_use]
pub fn color_ok(hex: &str) -> bool {
    hex_to_hsv(hex).is_some()
}

/// 選色的色盤（Qt 版 karastella_qt/colorpicker.py 的 PALETTE，PV-47：淺色深色背景都看得清楚的幾組，加上黑白灰）。
pub const PALETTE: [&str; 24] = [
    "#E53935", "#D81B60", "#8E24AA", "#5E35B1", "#3949AB", "#1E88E5", "#039BE5", "#00ACC1",
    "#00897B", "#43A047", "#7CB342", "#C0CA33", "#FDD835", "#FFB300", "#FB8C00", "#F4511E",
    "#6D4C41", "#757575", "#546E7A", "#000000", "#FFFFFF", "#F8BBD0", "#BBDEFB", "#C8E6C9",
];

/// 選色的字（Qt 版的語境是 ColorPicker）。
fn tp(s: &str) -> String {
    plain(crate::tc("ColorPicker", "", s))
}

/// 演唱者的種類下拉（順序固定）。
pub const KINDS: [SingerKind; 3] = [SingerKind::Person, SingerKind::Group, SingerKind::All];

/// 種類的字。
#[must_use]
pub fn kind_text(k: SingerKind) -> String {
    match k {
        SingerKind::Person => t("個人"),
        SingerKind::Group => t("團體"),
        // 和 Qt 版同一個字（PV-411；之前寫「全體」，Marks 情境沒有這句的譯文）
        SingerKind::All => t("全員"),
    }
}

/// `#RRGGBB` → (R, G, B)（給畫面的色塊；看不懂時 None）。
#[must_use]
pub fn hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let body = hex.trim().strip_prefix('#')?;
    if body.len() != 6 || !body.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let p = |i: usize| u8::from_str_radix(&body[i..i + 2], 16).ok();
    Some((p(0)?, p(2)?, p(4)?))
}

/// 用目前開著的文件做事（沒有開著的文件時不呼叫、回 false）。
pub type WithSession = Rc<dyn Fn(&mut dyn FnMut(&mut Session)) -> bool>;

/// 主視窗交給標註的東西。
#[derive(Clone)]
pub struct Host {
    pub with_session: WithSession,
    /// 文件改了：歌詞表、預覽、時間軸重畫
    pub changed: Rc<dyn Fn()>,
    /// 狀態列
    pub status: Rc<dyn Fn(&str)>,
    /// 演唱者顏色的設定（桌面歌詞設定的已唱色、合唱色與「名字 → 顏色」；和預覽同一份）：管理清單的顏色欄照它算
    pub singers: Rc<dyn Fn() -> karastella_core::display::Singers>,
}

/// 管理演唱者的顏色欄寫什麼（同 Qt 版 `marks.color_source_text`）：
/// 自己設的寫色碼，其餘寫顏色從哪來；沒唱到（不在算出的表裡）寫「自動（未演唱）」。
#[must_use]
pub fn color_source_text(
    source: Option<karastella_core::display::singers::Source>,
    own: Option<&str>,
) -> String {
    use karastella_core::display::singers::Source;
    match source {
        Some(Source::Own) => own.unwrap_or_default().to_string(),
        Some(Source::Table) => t("桌面歌詞設定"),
        Some(Source::First) => t("自動・已唱色"),
        Some(Source::Palette(n)) => t("自動（第 {0} 色）").replace("{0}", &n.to_string()),
        Some(Source::Chorus) => t("自動・合唱色"),
        None => t("自動（未演唱）"),
    }
}

/// 顏色欄用的設定：一定照「名牌＋顏色」、只有一位也標來算（同 Qt 版 `Session.singer_colors`），
/// 管理清單才看得到每一位實際的顏色（不管預覽目前標不標）。
#[must_use]
pub fn manage_options(
    mut o: karastella_core::display::Singers,
) -> karastella_core::display::Singers {
    o.style = karastella_core::display::SingerStyle::from_key(Some("plate_color"));
    o.single = true;
    o.merged = false;
    o
}

/// 標註的指令。
pub struct Marks {
    host: Host,
    /// 開著的管理清單、新增／編輯、刪除確認
    list: RefCell<Option<crate::StudioSingersDialog>>,
    edit: RefCell<Option<crate::StudioSingerEditDialog>>,
    del: RefCell<Option<crate::StudioTrackDeleteDialog>>,
    /// 清單上第幾列是哪一位演唱者
    rows: RefCell<Vec<Id>>,
    /// 正在編輯哪一位（None＝新增）
    editing: Cell<Option<Id>>,
}

impl Marks {
    #[must_use]
    pub fn new(host: Host) -> Rc<Marks> {
        Rc::new(Marks {
            host,
            list: RefCell::new(None),
            edit: RefCell::new(None),
            del: RefCell::new(None),
            rows: RefCell::new(Vec::new()),
            editing: Cell::new(None),
        })
    }

    fn say(&self, text: &str) {
        (self.host.status)(text);
    }

    /// 選取的標註狀態（給選單的勾選；沒有選取時 None）。
    #[must_use]
    pub fn state(&self) -> Option<MarkState> {
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| out = s.mark_state());
        out
    }

    /// 「標註 ▸ 演唱者 ▸」子選單的內容：(演唱者, 名稱, 勾選三態)，照名單的順序。
    #[must_use]
    pub fn singer_items(&self) -> Vec<(Id, String, Option<bool>)> {
        let state = self.state();
        let mut out = Vec::new();
        (self.host.with_session)(&mut |s: &mut Session| {
            out = s
                .singers()
                .iter()
                .map(|x| {
                    let check = state
                        .as_ref()
                        .and_then(|st| st.singers.iter().find(|(id, _)| *id == x.id))
                        .map_or(Some(false), |(_, on)| *on);
                    (x.id, x.name.clone(), check)
                })
                .collect();
        });
        out
    }

    /// 切換一位演唱者（動態子選單的一項）。
    pub fn toggle_singer(self: &Rc<Self>, singer: Id) {
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            out = Some(s.toggle_singer(singer).map(|_| ()));
        });
        self.done(out, &t("演唱者"));
    }

    /// 標聲部（選單的五項、屬性分頁的下拉）。
    pub fn set_part(self: &Rc<Self>, part: Option<Part>) {
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            out = Some(s.set_part(part).map(|_| ()));
        });
        self.done(out, &t("聲部"));
    }

    /// 分派一個指令；不是這個模組的回 false。
    pub fn run(self: &Rc<Self>, id: &str) -> bool {
        if let Some(part) = part_of(id) {
            self.set_part(part);
            return true;
        }
        if let Some(which) = mark_of(id) {
            let mut out = None;
            (self.host.with_session)(&mut |s: &mut Session| {
                out = Some(s.toggle_mark(which).map(|_| ()));
            });
            self.done(
                out,
                &match which {
                    MarkKind::End => t("結尾標記"),
                    MarkKind::Info => t("資訊行"),
                },
            );
            return true;
        }
        match id {
            "lyric.mark.singer.none" => {
                let mut out = None;
                (self.host.with_session)(&mut |s: &mut Session| {
                    out = Some(s.clear_singers().map(|_| ()));
                });
                self.done(out, &t("演唱者"));
                true
            }
            "lyric.mark.singer.manage" => {
                self.open_manage();
                true
            }
            "lyric.mark.emphasis" => {
                let mut out = None;
                (self.host.with_session)(&mut |s: &mut Session| {
                    out = Some(s.toggle_emphasis().map(|_| ()));
                });
                self.done(out, &t("強調"));
                true
            }
            _ => false,
        }
    }

    /// 管理演唱者…
    pub fn open_manage(self: &Rc<Self>) {
        // 開著才拉到前面：用標題列的 ✕、Esc、手機的返回鍵關掉時這份紀錄還在，那時要重新開一個
        if let Some(d) = self.list.borrow().as_ref()
            && crate::window_stack::is_visible(d)
        {
            crate::raise(d.window());
            return;
        }
        let Ok(dlg) = crate::StudioSingersDialog::new() else {
            self.say(&t("無法開啟視窗。"));
            return;
        };
        dlg.set_text(crate::SingersText {
            title: t("管理演唱者").into(),
            add: k("新增…(&A)").into(),
            edit: k("編輯…(&E)").into(),
            remove: k("刪除…(&D)").into(),
            up: k("上移(&U)").into(),
            down: k("下移(&W)").into(),
            recolor: k("變更顏色…(&C)").into(),
            by_list: k("依此順序決定第一位與自動的顏色（不依演唱的句數）(&O)").into(),
            close: t("關閉").into(),
            empty: t("尚無演唱者：請按「新增…」。").into(),
            h_name: t("名稱").into(),
            h_reading: t("讀音").into(),
            h_color: t("顏色").into(),
            h_kind: t("種類").into(),
        });
        // 和 Qt 版一樣的四欄表格（藍圖 bp-singers-table）
        dlg.set_table(true);
        let me = Rc::downgrade(self);
        let wk = dlg.as_weak();
        dlg.on_pick(move |i| {
            if let (Some(_me), Some(d)) = (me.upgrade(), wk.upgrade()) {
                d.set_current(i);
            }
        });
        let me = Rc::downgrade(self);
        dlg.on_add(move || {
            if let Some(me) = me.upgrade() {
                me.open_edit(None);
            }
        });
        let me = Rc::downgrade(self);
        dlg.on_edit(move || {
            if let Some(me) = me.upgrade() {
                let id = me.picked();
                if let Some(id) = id {
                    me.open_edit(Some(id));
                }
            }
        });
        let me = Rc::downgrade(self);
        dlg.on_remove(move || {
            if let Some(me) = me.upgrade() {
                let id = me.picked();
                if let Some(id) = id {
                    me.open_delete(id);
                }
            }
        });
        let me = Rc::downgrade(self);
        dlg.on_move_row(move |up| {
            if let Some(me) = me.upgrade() {
                me.move_picked(up);
            }
        });
        let me = Rc::downgrade(self);
        dlg.on_by_list_toggled(move |on| {
            if let Some(me) = me.upgrade() {
                me.set_by_list(on);
            }
        });
        // 變更顏色：開編輯畫面，直接打開裡面的選色器
        let me = Rc::downgrade(self);
        dlg.on_recolor(move || {
            if let Some(me) = me.upgrade()
                && let Some(id) = me.picked()
            {
                me.open_edit(Some(id));
                if let Some(d) = me.edit_dialog() {
                    d.invoke_open_picker();
                }
            }
        });
        let me = Rc::downgrade(self);
        let wk = dlg.as_weak();
        dlg.on_closed(move || {
            if let Some(d) = wk.upgrade() {
                let _ = crate::window_stack::hide(&d);
            }
            if let Some(me) = me.upgrade() {
                *me.list.borrow_mut() = None;
            }
        });
        let _ = crate::window_stack::show(&dlg);
        crate::raise(dlg.window());
        *self.list.borrow_mut() = Some(dlg);
        self.fill_manage();
    }

    /// 開著的管理清單（出圖用）。
    #[must_use]
    pub fn manage_dialog(&self) -> Option<crate::StudioSingersDialog> {
        self.list
            .borrow()
            .as_ref()
            .map(ComponentHandle::clone_strong)
    }

    /// 清單上選著的那一位。
    fn picked(&self) -> Option<Id> {
        let i = self.list.borrow().as_ref().map(|d| d.get_current())?;
        usize::try_from(i)
            .ok()
            .and_then(|i| self.rows.borrow().get(i).copied())
    }

    /// 重畫管理清單（開的時候、改過之後）。
    fn fill_manage(&self) {
        let d = self
            .list
            .borrow()
            .as_ref()
            .map(ComponentHandle::clone_strong);
        let Some(d) = d else { return };
        let (mut rows, mut ids) = (Vec::new(), Vec::new());
        let mut opts = manage_options((self.host.singers)());
        let mut by_list = false;
        (self.host.with_session)(&mut |s: &mut Session| {
            opts.by_list = s.singers_by_list();
            by_list = opts.by_list;
            let auto = karastella_core::display::singers::Resolved::build(s.document(), &opts);
            for x in s.singers() {
                // 顏色：自己設的照用；沒設的照桌面歌詞與預覽實際用的；沒唱到的沒有色塊
                let shown = x
                    .color
                    .clone()
                    .or_else(|| auto.by_id.get(&x.id).map(|v| v.1.clone()));
                let source = if x.color.is_some() {
                    Some(karastella_core::display::singers::Source::Own)
                } else {
                    auto.sources.get(&x.id).copied()
                };
                let rgb = shown.as_deref().and_then(hex_rgb);
                rows.push(crate::SingerRow {
                    name: x.name.as_str().into(),
                    reading: x.reading.clone().unwrap_or_default().into(),
                    kind: kind_text(x.kind).into(),
                    usage: t("用到 {0} 行")
                        .replace("{0}", &s.singer_usage(x.id).to_string())
                        .into(),
                    color: match rgb {
                        Some((r, g, b)) => {
                            slint::Brush::SolidColor(slint::Color::from_rgb_u8(r, g, b))
                        }
                        None => slint::Brush::default(),
                    },
                    has_color: rgb.is_some(),
                    color_text: color_source_text(source, x.color.as_deref()).into(),
                });
                ids.push(x.id);
            }
        });
        // 選取還在的話留著
        let keep = self.picked();
        d.set_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
        *self.rows.borrow_mut() = ids;
        let now = keep
            .and_then(|id| self.rows.borrow().iter().position(|x| *x == id))
            .and_then(|i| i32::try_from(i).ok())
            .unwrap_or(-1);
        d.set_current(now);
        d.set_by_list(by_list);
    }

    /// 清單上選著的那一位往前或往後移一位（移了就改成照表的順序；一個復原步驟）。
    fn move_picked(self: &Rc<Self>, up: bool) {
        let Some(id) = self.picked() else { return };
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            out = Some(s.move_singer(id, up).map(|_| ()));
        });
        self.done(out, &t("管理演唱者"));
        self.fill_manage();
    }

    /// 第一位與自動的顏色照這張表的順序，或照唱的句數（singer-display V-3）。
    fn set_by_list(self: &Rc<Self>, on: bool) {
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            out = Some(s.set_singers_by_list(on).map(|_| ()));
        });
        self.done(out, &t("管理演唱者"));
        self.fill_manage();
    }

    /// 開著的「新增／編輯演唱者」（出圖用）。
    #[must_use]
    pub fn edit_dialog(&self) -> Option<crate::StudioSingerEditDialog> {
        self.edit
            .borrow()
            .as_ref()
            .map(ComponentHandle::clone_strong)
    }

    /// 新增／編輯演唱者（選色器在裡面）。`who`：None＝新增。
    pub fn open_edit(self: &Rc<Self>, who: Option<Id>) {
        let Ok(dlg) = crate::StudioSingerEditDialog::new() else {
            self.say(&t("無法開啟視窗。"));
            return;
        };
        self.editing.set(who);
        dlg.set_text(crate::SingerEditText {
            title: if who.is_some() {
                t("編輯演唱者")
            } else {
                t("新增演唱者")
            }
            .into(),
            // 欄位標籤留著助記符：Alt＋字母把焦點移到欄位（KBuddy，PV-502）
            name: k("名稱(&N)：").into(),
            reading: k("讀音(&R)：").into(),
            kind: k("種類(&K)：").into(),
            // 字照 Qt 版 SingerDialog 與 ColorPicker；新增與編輯的按鈕都是「確定」
            color: k("顏色(&C)：").into(),
            pick: k("選色…(&P)").into(),
            cancel: t("取消").into(),
            apply: k("確定(&O)").into(),
            picker_title: tp("選色").into(),
            picker_hex: crate::tc("ColorPicker", "", "顏色(&H)：").into(),
            picker_ok: crate::tc("ColorPicker", "", "確定(&O)").into(),
        });
        dlg.set_palette(slint::ModelRc::new(slint::VecModel::from(
            PALETTE
                .iter()
                .filter_map(|h| hex_rgb(h))
                .map(|(r, g, b)| slint::Color::from_rgb_u8(r, g, b))
                .collect::<Vec<_>>(),
        )));
        dlg.set_palette_hex(slint::ModelRc::new(slint::VecModel::from(
            PALETTE
                .iter()
                .map(|h| slint::SharedString::from(*h))
                .collect::<Vec<_>>(),
        )));
        dlg.set_kinds(slint::ModelRc::new(slint::VecModel::from(
            KINDS
                .iter()
                .map(|k| slint::SharedString::from(kind_text(*k)))
                .collect::<Vec<_>>(),
        )));
        // 編輯時先填現在的設定
        let mut now = None;
        if let Some(id) = who {
            (self.host.with_session)(&mut |s: &mut Session| {
                now = s.singers().iter().find(|x| x.id == id).cloned();
            });
        }
        let hex = now.as_ref().and_then(|x| x.color.clone());
        dlg.set_name(
            now.as_ref()
                .map(|x| x.name.clone())
                .unwrap_or_default()
                .into(),
        );
        dlg.set_reading(
            now.as_ref()
                .and_then(|x| x.reading.clone())
                .unwrap_or_default()
                .into(),
        );
        dlg.set_kind_index(
            now.as_ref()
                .and_then(|x| KINDS.iter().position(|k| *k == x.kind))
                .and_then(|i| i32::try_from(i).ok())
                .unwrap_or(0),
        );
        // 空白＝不設（Qt 版同）
        dlg.set_hex(hex.unwrap_or_default().into());
        let me = Rc::downgrade(self);
        let wk = dlg.as_weak();
        dlg.on_edited(move || {
            if let (Some(me), Some(d)) = (me.upgrade(), wk.upgrade()) {
                me.fill_edit(&d);
            }
        });
        // 選色：打的色碼合格才能按「確定」、預覽跟著變（Qt 版 ColorPicker._update）
        let wk = dlg.as_weak();
        dlg.on_picker_edited(move |text| {
            if let Some(d) = wk.upgrade() {
                let rgb = hex_rgb(text.as_str());
                d.set_picker_ok(rgb.is_some());
                d.set_picker_swatch(match rgb {
                    Some((r, g, b)) => slint::Brush::SolidColor(slint::Color::from_rgb_u8(r, g, b)),
                    None => slint::Brush::default(),
                });
                // 合格的色碼一律大寫（Qt 版 value 同）
                if rgb.is_some() && text.as_str() != text.to_uppercase() {
                    d.set_picker_hex(text.trim().to_uppercase().into());
                }
            }
        });
        let me = Rc::downgrade(self);
        let wk = dlg.as_weak();
        dlg.on_apply(move || {
            if let (Some(me), Some(d)) = (me.upgrade(), wk.upgrade()) {
                if !d.get_can_apply() {
                    return;
                }
                let spec = me.spec_of(&d);
                let _ = crate::window_stack::hide(&d);
                *me.edit.borrow_mut() = None;
                me.apply_singer(&spec);
            }
        });
        let me = Rc::downgrade(self);
        let wk = dlg.as_weak();
        dlg.on_cancel(move || {
            if let Some(d) = wk.upgrade() {
                let _ = crate::window_stack::hide(&d);
            }
            if let Some(me) = me.upgrade() {
                *me.edit.borrow_mut() = None;
            }
        });
        self.fill_edit(&dlg);
        let _ = crate::window_stack::show(&dlg);
        crate::raise(dlg.window());
        *self.edit.borrow_mut() = Some(dlg);
    }

    /// 畫面 → 核心的設定。
    fn spec_of(&self, dlg: &crate::StudioSingerEditDialog) -> SingerSpec {
        let clean = |x: String| {
            let x = x.trim().to_string();
            (!x.is_empty()).then_some(x)
        };
        SingerSpec {
            name: dlg.get_name().trim().to_string(),
            reading: clean(dlg.get_reading().to_string()),
            color: clean(dlg.get_hex().to_string()),
            kind: usize::try_from(dlg.get_kind_index())
                .ok()
                .and_then(|i| KINDS.get(i).copied())
                .unwrap_or_default(),
        }
    }

    /// 編輯對話框：警示、能不能套用（Qt 版的對話框上沒有色塊，選色裡才有預覽）。
    fn fill_edit(&self, dlg: &crate::StudioSingerEditDialog) {
        let spec = self.spec_of(dlg);
        let rgb = spec.color.as_deref().and_then(hex_rgb);
        // 名稱空白、同名、色碼看不懂：寫明並停用套用
        let mut warn = String::new();
        if spec.name.is_empty() {
            warn = refusal_text(MarkRefusal::EmptyName);
        } else if spec.color.is_some() && rgb.is_none() {
            warn = refusal_text(MarkRefusal::BadColor);
        } else {
            let (who, name) = (self.editing.get(), spec.name.clone());
            (self.host.with_session)(&mut |s: &mut Session| {
                if s.singers()
                    .iter()
                    .any(|x| x.name == name && Some(x.id) != who)
                {
                    warn = refusal_text(MarkRefusal::DuplicateName);
                }
            });
        }
        dlg.set_can_apply(warn.is_empty());
        dlg.set_warn(warn.into());
    }

    /// 按了「新增」或「套用」。
    fn apply_singer(self: &Rc<Self>, spec: &SingerSpec) {
        let who = self.editing.get();
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            out = Some(match who {
                Some(id) => s.edit_singer(id, spec).map(|_| ()),
                None => s.add_singer(spec).map(|_| ()),
            });
        });
        self.done(
            out,
            &if who.is_some() {
                t("編輯演唱者")
            } else {
                t("新增演唱者")
            },
        );
        self.fill_manage();
    }

    /// 刪除演唱者…（先寫明用到幾行；和刪除軌同一個確認框）
    pub fn open_delete(self: &Rc<Self>, who: Id) {
        let (mut name, mut usage) = (String::new(), 0);
        (self.host.with_session)(&mut |s: &mut Session| {
            if let Some(x) = s.singers().iter().find(|x| x.id == who) {
                name = x.name.clone();
            }
            usage = s.singer_usage(who);
        });
        let Ok(dlg) = crate::StudioTrackDeleteDialog::new() else {
            self.say(&t("無法開啟視窗。"));
            return;
        };
        dlg.set_text(crate::TrackDeleteText {
            title: t("刪除演唱者").into(),
            cancel: t("取消").into(),
        });
        let message = if usage > 0 {
            t("「{0}」使用於 {1} 行；刪除後，這些行將不再標示此演唱者。可用 Ctrl+Z 復原。")
                .replace("{1}", &usage.to_string())
        } else {
            t("刪除「{0}」（未使用於任何行）。可用 Ctrl+Z 復原。")
        };
        dlg.set_message(message.replace("{0}", &name).into());
        dlg.set_ok(t("刪除(&D)").into());
        let me = Rc::downgrade(self);
        let wk = dlg.as_weak();
        dlg.on_remove(move || {
            if let Some(d) = wk.upgrade() {
                let _ = crate::window_stack::hide(&d);
            }
            if let Some(me) = me.upgrade() {
                *me.del.borrow_mut() = None;
                let mut out = None;
                (me.host.with_session)(&mut |s: &mut Session| {
                    out = Some(s.delete_singer(who).map(|_| ()));
                });
                me.done(out, &t("刪除演唱者"));
                me.fill_manage();
            }
        });
        let me = Rc::downgrade(self);
        let wk = dlg.as_weak();
        dlg.on_cancel(move || {
            if let Some(d) = wk.upgrade() {
                let _ = crate::window_stack::hide(&d);
            }
            if let Some(me) = me.upgrade() {
                *me.del.borrow_mut() = None;
            }
        });
        let _ = crate::window_stack::show(&dlg);
        crate::raise(dlg.window());
        *self.del.borrow_mut() = Some(dlg);
    }

    /// 測試用：`marks.manage`、`marks.pick:<第幾列>`、`marks.add`、`marks.edit`、`marks.remove`、
    /// `marks.name:<名稱>`、`marks.hex:<色碼>`、`marks.hsv:<色相>:<飽和>:<明度>`、
    /// `marks.apply`、`marks.cancel`、`marks.confirm`、`marks.dump`。
    pub fn test_command(self: &Rc<Self>, cmd: &str) -> bool {
        let Some(rest) = cmd.strip_prefix("marks.") else {
            return false;
        };
        match rest {
            "manage" => {
                self.open_manage();
                self.dump();
                return true;
            }
            "add" => {
                self.open_edit(None);
                return true;
            }
            "edit" => {
                if let Some(id) = self.picked() {
                    self.open_edit(Some(id));
                }
                return true;
            }
            "remove" => {
                if let Some(id) = self.picked() {
                    self.open_delete(id);
                }
                return true;
            }
            "confirm" => {
                let d = self
                    .del
                    .borrow()
                    .as_ref()
                    .map(ComponentHandle::clone_strong);
                match d {
                    Some(d) => d.invoke_remove(),
                    None => println!("測試：沒有開著的刪除確認"),
                }
                return true;
            }
            _ => {}
        }
        if let Some(v) = rest.strip_prefix("pick:") {
            if let (Ok(i), Some(d)) = (v.parse::<i32>(), self.list.borrow().as_ref()) {
                d.invoke_pick(i);
            }
            self.dump();
            return true;
        }
        let d = self
            .edit
            .borrow()
            .as_ref()
            .map(ComponentHandle::clone_strong);
        let Some(d) = d else {
            println!("測試：沒有開著的演唱者對話框");
            return true;
        };
        if let Some(v) = rest.strip_prefix("name:") {
            d.set_name(v.into());
            d.invoke_edited();
        } else if let Some(v) = rest.strip_prefix("hex:") {
            d.set_hex(v.into());
            d.invoke_edited();
        } else {
            match rest {
                "apply" => {
                    d.invoke_apply();
                    println!("測試：演唱者對話框 已套用");
                    return true;
                }
                "cancel" => {
                    d.invoke_cancel();
                    println!("測試：演唱者對話框 已取消");
                    return true;
                }
                "dump" => {}
                _ => {
                    println!("測試：標註看不懂 {cmd}");
                    return true;
                }
            }
        }
        println!(
            "測試：演唱者對話框「{}」 名稱「{}」、讀音「{}」、種類 {}、顏色「{}」、警示「{}」（套用：{}）",
            d.get_text().title,
            d.get_name(),
            d.get_reading(),
            d.get_kind_index(),
            d.get_hex(),
            d.get_warn(),
            d.get_can_apply()
        );
        true
    }

    /// 印管理清單的狀態（測試用）。
    fn dump(&self) {
        let d = self
            .list
            .borrow()
            .as_ref()
            .map(ComponentHandle::clone_strong);
        match d {
            Some(d) => println!(
                "測試：管理演唱者 {} 位、選著第 {} 位、說明「{}」",
                d.get_rows().row_count(),
                d.get_current(),
                d.get_text().empty
            ),
            None => println!("測試：管理演唱者沒開著"),
        }
    }

    fn done(&self, out: Option<Result<(), MarkRefusal>>, what: &str) {
        match out {
            Some(Ok(())) => {
                (self.host.changed)();
                self.say(
                    &crate::tc("TapTablet", "", "{0}：已套用（Ctrl+Z 復原）").replace("{0}", what),
                );
            }
            Some(Err(e)) => self.say(&refusal_text(e)),
            None => {}
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn state() -> MarkState {
        MarkState {
            singers: Vec::new(),
            part: Some(Some(Part::Lead)),
            emphasis: Some(false),
            end: None,
            info: Some(true),
        }
    }

    #[test]
    fn part_commands_map_to_the_five_choices() {
        assert_eq!(part_of("lyric.mark.part.lead"), Some(Some(Part::Lead)));
        assert_eq!(part_of("lyric.mark.part.none"), Some(None), "「無」＝不標");
        assert_eq!(part_of("lyric.mark.emphasis"), None);
        assert_eq!(mark_of("lyric.mark.ending"), Some(MarkKind::End));
        assert_eq!(mark_of("lyric.mark.info"), Some(MarkKind::Info));
        assert_eq!(mark_of("lyric.mark.part.lead"), None);
    }

    #[test]
    fn menu_checks_follow_the_three_states() {
        let st = state();
        // 聲部是單選：現在是主唱
        assert_eq!(check_of(&st, "lyric.mark.part.lead"), Some(true));
        assert_eq!(check_of(&st, "lyric.mark.part.backing"), Some(false));
        assert_eq!(check_of(&st, "lyric.mark.part.none"), Some(false));
        assert_eq!(check_of(&st, "lyric.mark.emphasis"), Some(false));
        assert_eq!(check_of(&st, "lyric.mark.info"), Some(true));
        // 有的有、有的沒有：選單寫「（部分）」
        assert_eq!(check_of(&st, "lyric.mark.ending"), None);
        assert_eq!(singer_title("甲&乙", None), "甲&&乙（部分）");
        assert_eq!(singer_title("甲", Some(true)), "甲");
        assert_eq!(singer_title("甲", Some(false)), "甲");
    }

    #[test]
    fn mixed_part_shows_as_partly() {
        let st = MarkState {
            part: None,
            ..state()
        };
        assert_eq!(
            check_of(&st, "lyric.mark.part.lead"),
            None,
            "聲部不同時也算部分"
        );
    }

    #[test]
    fn marks_work_in_tap_mode_but_not_on_translation_tracks() {
        // 標註不動時間：enabled 不看打點模式（所以沒有那個參數）
        assert!(enabled("lyric.mark.emphasis", true, Some(TrackRole::Main)));
        assert!(enabled(
            "lyric.mark.ending",
            true,
            Some(TrackRole::Simultaneous)
        ));
        assert!(!enabled(
            "lyric.mark.emphasis",
            false,
            Some(TrackRole::Main)
        ));
        assert!(!enabled(
            "lyric.mark.emphasis",
            true,
            Some(TrackRole::Translation)
        ));
        assert!(!enabled(
            "lyric.mark.emphasis",
            true,
            Some(TrackRole::Romanization)
        ));
        // 管理演唱者也是標註的一員：同樣在打點模式中可用、翻譯軌上不行
        assert!(enabled(
            "lyric.mark.singer.manage",
            true,
            Some(TrackRole::Main)
        ));
        assert!(!enabled(
            "lyric.mark.singer.manage",
            true,
            Some(TrackRole::Translation)
        ));
    }

    #[test]
    fn colour_round_trips_between_hex_and_hsv() {
        // 純色與灰階
        assert_eq!(hsv_to_hex(0, 100, 100), "#FF0000");
        assert_eq!(hsv_to_hex(120, 100, 100), "#00FF00");
        assert_eq!(hsv_to_hex(240, 100, 100), "#0000FF");
        assert_eq!(hsv_to_hex(0, 0, 100), "#FFFFFF");
        assert_eq!(hsv_to_hex(0, 0, 0), "#000000");
        // 繞回去：色碼 → HSV → 色碼
        // 在格上的顏色（純色、灰階）繞一圈要回到自己
        for hex in ["#FF0000", "#00FF00", "#0000FF", "#FFFFFF", "#000000"] {
            let (h, s, v) = hex_to_hsv(hex).unwrap();
            assert_eq!(hsv_to_hex(h, s, v), hex, "{hex} 繞一圈要回到自己");
        }
        // 一般的顏色：整數 HSV 的格比 RGB 粗，只要求每個通道差不超過 2
        // （所以畫面上打色碼時只更新 HSV 的數字、不回頭改色碼）
        for hex in ["#3C78D8", "#7F3F1F", "#123456"] {
            let (h, s, v) = hex_to_hsv(hex).unwrap();
            let back = hsv_to_hex(h, s, v);
            let byte = |t: &str, i: usize| i64::from_str_radix(&t[i..i + 2], 16).unwrap_or(0);
            for i in [1, 3, 5] {
                let d = (byte(hex, i) - byte(&back, i)).abs();
                assert!(d <= 2, "{hex} → {back}：第 {i} 個通道差了 {d}");
            }
        }
        // 範圍外的值夾住、色相繞圈
        assert_eq!(hsv_to_hex(360, 100, 100), hsv_to_hex(0, 100, 100));
        assert_eq!(hsv_to_hex(-30, 150, 150), hsv_to_hex(330, 100, 100));
    }

    #[test]
    fn bad_colour_text_is_rejected() {
        for bad in ["", "#FFF", "FF0000", "#GGGGGG", "#FF00000", "紅"] {
            assert!(hex_to_hsv(bad).is_none(), "{bad} 不是 #RRGGBB");
            assert!(!color_ok(bad));
        }
        assert!(color_ok("#ff0000"), "小寫也算");
        assert!(color_ok("  #FF0000  "), "前後空白不算");
    }

    #[test]
    fn kinds_and_colour_bytes() {
        assert_eq!(KINDS.len(), 3);
        for k in KINDS {
            assert!(!kind_text(k).is_empty());
        }
        assert_eq!(hex_rgb("#3C78D8"), Some((0x3C, 0x78, 0xD8)));
        assert_eq!(hex_rgb("  #ff0000 "), Some((0xFF, 0x00, 0x00)));
        assert_eq!(hex_rgb("#FFF"), None);
        assert_eq!(hex_rgb("3C78D8"), None);
    }

    #[test]
    fn colour_column_says_where_the_colour_comes_from() {
        use karastella_core::display::singers::Source;
        // （同 Qt 版 marks.color_source_text）
        assert_eq!(
            color_source_text(Some(Source::Own), Some("#FF5050")),
            "#FF5050"
        );
        assert_eq!(color_source_text(Some(Source::Table), None), "桌面歌詞設定");
        assert_eq!(color_source_text(Some(Source::First), None), "自動・已唱色");
        assert_eq!(
            color_source_text(Some(Source::Palette(2)), None),
            "自動（第 2 色）"
        );
        assert_eq!(
            color_source_text(Some(Source::Chorus), None),
            "自動・合唱色"
        );
        assert_eq!(color_source_text(None, None), "自動（未演唱）");
        // 管理清單一定照名牌＋顏色、只有一位也標來算（預覽目前不標也一樣）
        let o = manage_options(karastella_core::display::Singers::default());
        assert!(o.single && !o.merged);
        assert_eq!(
            o.style,
            karastella_core::display::SingerStyle::from_key(Some("plate_color"))
        );
    }

    /// 用標題列的 ✕ 關掉之後（Esc 與手機的返回鍵走同一條路）還能再開，再開的看得見、也關得掉；
    /// 開著時再按一次，還是原本的那一個。
    #[test]
    fn the_manage_dialog_opens_again_after_the_title_bar_close() {
        i_slint_backend_testing::init_no_event_loop();
        let marks = Marks::new(Host {
            with_session: Rc::new(|_| false),
            changed: Rc::new(|| {}),
            status: Rc::new(|_| {}),
            singers: Rc::new(karastella_core::display::Singers::default),
        });
        let close = |d: &crate::StudioSingersDialog| {
            d.window()
                .dispatch_event(slint::platform::WindowEvent::CloseRequested);
        };
        marks.open_manage();
        let first = marks.manage_dialog().unwrap();
        assert!(crate::window_stack::is_visible(&first));
        marks.open_manage();
        assert!(std::ptr::eq(
            first.window(),
            marks.manage_dialog().unwrap().window()
        ));
        close(&first);
        assert!(!crate::window_stack::is_visible(&first));
        marks.open_manage();
        let again = marks.manage_dialog().unwrap();
        assert!(crate::window_stack::is_visible(&again));
        close(&again);
        assert!(!crate::window_stack::is_visible(&again));
    }

    #[test]
    fn every_refusal_has_a_sentence() {
        for r in [
            MarkRefusal::ReadOnly,
            MarkRefusal::NoSelection,
            MarkRefusal::NotMarkTrack,
            MarkRefusal::NoSinger,
            MarkRefusal::EmptyName,
            MarkRefusal::DuplicateName,
            MarkRefusal::BadColor,
            MarkRefusal::Unchanged,
        ] {
            assert!(!refusal_text(r).is_empty(), "{r:?} 要有說法");
        }
    }
}
