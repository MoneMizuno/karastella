//! 曲目資訊（studio-ui §2.2「歌詞 ▸ 曲目資訊 ▸」；Qt 版 `apps/karastella_studio/metainfo.py`）。
//! 三個工具都走既有的影響預覽，沒有自己的畫面：
//!
//! - **同步 [ti] 與顯示標題…**（`syncTitle`）：把標題改成資訊區塊裡顯示標題的寫法；兩邊有一個沒值就只寫狀態列。
//!   （要改顯示標題那一行請直接在歌詞表改字——那一行有時間。）
//! - **由資訊區塊補齊 ar／al…**（`fillArtistAlbum`）：`artists_from_info` 從資訊區塊的「歌手」補演唱者；
//!   已經有值、或資訊區塊裡找不到就只寫狀態列（專輯資訊區塊裡沒有，所以不補）。
//! - **清除舊檔標記…**（`clearLegacy`）：照設定的 `[legacy] space_markers` 與 `boundary_marker`
//!   （使用者自己歌詞裡的臨時記號，工具只負責清掉、永遠不輸出它們）；`legacy_plan` → 預覽 → `legacy_commit`。
//! - 三個都是「試算 → 影響預覽 → 按套用才 commit（照修訂號）」，一步復原；打點模式中不做。
//! - **編輯曲目資訊…**（`edit`）：標題、顯示標題、演唱者（一行一位）、專輯、製作資訊（角色＋標籤＋值，
//!   可新增與刪除列）；右邊對照資訊區塊的顯示行（有時間，預設不動；勾「一併更新顯示行」時對應的那幾行只換值、一定先預覽），
//!   全曲偏移只顯示（要改請用「時間標籤 ▸ 全曲偏移」）。按套用走和三個工具同一條 `meta_plan_with` → 影響預覽 → `meta_commit`。

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use karastella_core::edit::session::{
    LegacyPlan, LegacyRefusal, MetaPlan, MetaRefusal, MetaSpec, Session,
};
use karastella_core::ir::{Credit, CreditRole};
use karastella_core::settings::Value;
use slint::ComponentHandle;

use crate::studio_tracks::short;
use crate::studio_transform::plain;

/// 這個模組做的指令。
pub const IDS: &[&str] = &[
    "lyric.meta.edit",
    "lyric.meta.syncTitle",
    "lyric.meta.fillArtistAlbum",
    "lyric.meta.clearLegacy",
];

fn t(s: &str) -> String {
    plain(crate::tc("MetaInfo", "", s))
}

/// 按鈕的字：留著助記符（KButton 畫面拿掉「&」、Alt＋字母按得到）。
fn k(s: &str) -> String {
    crate::tc("MetaInfo", "", s)
}

/// 指令能不能用：有開著的文件、不在打點模式。
#[must_use]
pub fn enabled(id: &str, has_session: bool, tapping: bool) -> bool {
    IDS.contains(&id) && has_session && !tapping
}

/// 指令的標題（預覽的視窗標題、狀態列的「{0}：已套用」）。
#[must_use]
pub fn title(id: &str) -> String {
    match id {
        "lyric.meta.edit" => t("編輯曲目資訊"),
        "lyric.meta.syncTitle" => t("同步 [ti] 與顯示標題"),
        "lyric.meta.fillArtistAlbum" => t("由資訊區塊補齊 ar／al"),
        _ => t("清除舊檔標記"),
    }
}

/// 編輯曲目資訊做不了的原因。
#[must_use]
pub fn refusal_text(r: MetaRefusal) -> String {
    match r {
        MetaRefusal::ReadOnly => t("此文件僅供檢視，無法修改。"),
        MetaRefusal::Unchanged => t("曲目資訊沒有變。"),
        MetaRefusal::Stale => t("文件已變更，請重新執行。"),
    }
}

/// 清除舊檔標記做不了的原因。
#[must_use]
pub fn legacy_refusal_text(r: LegacyRefusal) -> String {
    match r {
        LegacyRefusal::ReadOnly => t("此文件僅供檢視，無法修改。"),
        LegacyRefusal::NoMarkers => t("沒有舊檔標記。"),
        LegacyRefusal::Stale => t("文件已變更，請重新執行。"),
    }
}

/// 欄位的字（影響預覽的「位置」欄；核心 `MetaChange` 的第一個值）。
#[must_use]
pub fn field_text(field: &str) -> String {
    match field {
        "title" => t("標題"),
        "title_display" => t("顯示標題"),
        "artists" => t("演唱者"),
        "album" => t("專輯"),
        "credits" => t("製作資訊"),
        other => other.to_string(),
    }
}

/// 製作資訊的角色下拉（順序固定）。
pub const ROLES: [CreditRole; 6] = [
    CreditRole::Lyrics,
    CreditRole::Music,
    CreditRole::Arrange,
    CreditRole::Vocal,
    CreditRole::Source,
    CreditRole::Other,
];

/// 角色的字（Qt 版 `role_text`）。
#[must_use]
pub fn role_text(r: CreditRole) -> String {
    match r {
        CreditRole::Lyrics => t("作詞"),
        CreditRole::Music => t("作曲"),
        CreditRole::Arrange => t("編曲"),
        CreditRole::Vocal => t("歌手"),
        CreditRole::Source => t("出處"),
        CreditRole::Other => t("其他"),
    }
}

/// 設定裡的舊檔臨時記號（`[legacy] space_markers` ＋ `boundary_marker`；settings §8.5 的預設是 ◆、■、➡）。
/// 這些是使用者自己歌詞裡的記號，工具只照設定找出來清掉，永遠不會輸出它們。
#[must_use]
pub fn legacy_markers(get: impl Fn(&str) -> Option<Value>) -> Vec<char> {
    let mut out: Vec<char> = match get("legacy.space_markers") {
        Some(Value::List(xs)) => xs
            .iter()
            .filter_map(|x| match x {
                Value::Str(s) => s.chars().next(),
                _ => None,
            })
            .collect(),
        _ => vec!['◆', '■'],
    };
    let boundary = boundary_marker(get);
    if !out.contains(&boundary) {
        out.push(boundary);
    }
    out
}

/// 切分記號（`[legacy] boundary_marker`，預設 ➡）。
#[must_use]
pub fn boundary_marker(get: impl Fn(&str) -> Option<Value>) -> char {
    match get("legacy.boundary_marker") {
        Some(Value::Str(s)) => s.chars().next().unwrap_or('➡'),
        _ => '➡',
    }
}

/// 演唱者有好幾位時寫進標籤用什麼接（`metadata.artist_join_separator`，預設「、」）。
#[must_use]
pub fn artist_join(get: impl Fn(&str) -> Option<Value>) -> String {
    match get("metadata.artist_join_separator") {
        Some(Value::Str(s)) if !s.is_empty() => s,
        _ => "、".to_string(),
    }
}

/// 從資訊區塊認演唱者時用哪些分隔（`metadata.artist_separators`；沒設時交給核心的預設）。
#[must_use]
pub fn artist_separators(get: impl Fn(&str) -> Option<Value>) -> Vec<String> {
    match get("metadata.artist_separators") {
        Some(Value::List(xs)) => xs
            .iter()
            .filter_map(|x| match x {
                Value::Str(s) if !s.is_empty() => Some(s.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// 影響預覽的說明（「編輯曲目資訊」）：這一次有哪幾種改動就寫哪幾句（同 Qt 版 `_edit_summary`）。
fn edit_note(plan: &MetaPlan) -> String {
    let mut out = Vec::new();
    if !plan.removed.is_empty() {
        out.push(t("同一個鍵的重複標籤僅保留第一個（改為新值），其餘刪除。"));
    }
    if !plan.lines.is_empty() {
        out.push(t("顯示行僅更換對應的值，標籤維持原樣，時間隨文字移動。"));
    }
    if !plan.kept.is_empty() {
        out.push(
            t("有 {0} 行顯示行不會更改：同一行寫了多項而變更後的值不同，或該項已刪除。請直接在歌詞表修改。")
                .replace("{0}", &plan.kept.len().to_string()),
        );
    }
    out.join("\n")
}

/// 預覽裡的文字（沒有文字時「—」）。
fn text_or_dash(text: &str) -> String {
    if text.is_empty() {
        "—".into()
    } else {
        short(text, 40)
    }
}

/// 一行的文字。
fn text_of(l: &karastella_core::ir::Line) -> String {
    l.words.iter().map(|w| w.text.as_str()).collect()
}

/// 編輯曲目資訊的試算 → 影響預覽的列（改了的欄位、刪掉的重複標籤、新增的標籤、一併更新的顯示行與不會改的顯示行）。
#[must_use]
pub fn meta_rows(s: &Session, plan: &MetaPlan) -> Vec<crate::studio_impact::Row> {
    let mut out: Vec<crate::studio_impact::Row> = plan
        .changes
        .iter()
        .map(|(field, before, after)| crate::studio_impact::Row {
            line: "—".into(),
            place: field_text(field),
            before: text_or_dash(before),
            after: text_or_dash(after),
            result: crate::studio_impact::Outcome::Modified,
            lost: "—".into(),
            choice: "—".into(),
            pick: crate::studio_impact::Pick::None,
            jump: None,
            readings: 0,
        })
        .collect();
    for (key, value) in &plan.removed {
        out.push(crate::studio_impact::Row {
            line: "—".into(),
            place: t("重複的標籤 [{0}]").replace("{0}", key),
            before: text_or_dash(value),
            after: t("（刪除）"),
            result: crate::studio_impact::Outcome::Loses,
            lost: "—".into(),
            choice: "—".into(),
            pick: crate::studio_impact::Pick::None,
            jump: None,
            readings: 0,
        });
    }
    for (key, value) in &plan.added {
        out.push(crate::studio_impact::Row {
            line: "—".into(),
            place: t("新增的標籤 [{0}]").replace("{0}", key),
            before: "—".into(),
            after: text_or_dash(value),
            result: crate::studio_impact::Outcome::Modified,
            lost: "—".into(),
            choice: "—".into(),
            pick: crate::studio_impact::Pick::None,
            jump: None,
            readings: 0,
        });
    }
    let line = |id, place: &str, before: &str, after: &str, result, lost: String| {
        crate::studio_impact::Row {
            line: crate::studio_table::line_label(s, id),
            place: t(place),
            before: text_or_dash(before),
            after: text_or_dash(after),
            result,
            lost,
            choice: "—".into(),
            pick: crate::studio_impact::Pick::None,
            jump: Some((id, None)),
            readings: 0,
        }
    };
    for c in &plan.lines {
        let mut lost = Vec::new();
        if !c.losses.is_empty() {
            lost.push(t("{0} 個時間").replace("{0}", &c.losses.len().to_string()));
        }
        if !c.readings_lost.is_empty() {
            lost.push(t("{0} 份讀音").replace("{0}", &c.readings_lost.len().to_string()));
        }
        let (result, lost) = if lost.is_empty() {
            (crate::studio_impact::Outcome::Modified, "—".to_string())
        } else {
            (crate::studio_impact::Outcome::Loses, lost.join("、"))
        };
        out.push(line(
            c.before.id,
            "顯示行",
            &text_of(&c.before),
            &text_of(&c.after),
            result,
            lost,
        ));
    }
    for l in s.document().main_track().into_iter().flat_map(|t| &t.lines) {
        if plan.kept.iter().any(|k| k.0 == l.id) {
            out.push(line(
                l.id,
                "顯示行（未更改）",
                &text_of(l),
                "—",
                crate::studio_impact::Outcome::Skipped,
                "—".into(),
            ));
        }
    }
    out
}

/// 清除舊檔標記的試算 → 影響預覽的列（一行一列）。
#[must_use]
pub fn legacy_rows(s: &Session, plan: &LegacyPlan) -> Vec<crate::studio_impact::Row> {
    plan.items
        .iter()
        .map(|x| {
            let mut lost = Vec::new();
            if x.lost > 0 {
                lost.push(t("{0} 個時間").replace("{0}", &x.lost.to_string()));
            }
            if x.reading_lost > 0 {
                lost.push(t("讀音的 {0} 個時間").replace("{0}", &x.reading_lost.to_string()));
            }
            crate::studio_impact::Row {
                line: crate::studio_table::line_label(s, x.line),
                place: if x.raw_basis {
                    t("假名行不再依原樣寫出")
                } else {
                    t("文字")
                },
                before: text_or_dash(&x.before),
                after: text_or_dash(&x.after_shown()),
                result: if lost.is_empty() {
                    crate::studio_impact::Outcome::Modified
                } else {
                    crate::studio_impact::Outcome::Loses
                },
                lost: if lost.is_empty() {
                    "—".into()
                } else {
                    lost.join("、")
                },
                choice: "—".into(),
                pick: crate::studio_impact::Pick::None,
                jump: Some((x.line, None)),
                readings: 0,
            }
        })
        .collect()
}

/// 用目前開著的文件做事（沒有開著的文件時不呼叫、回 false）。
pub type WithSession = Rc<dyn Fn(&mut dyn FnMut(&mut Session)) -> bool>;

/// 設定值（全域疊上這份專案的覆寫）。
pub type Setting = Rc<dyn Fn(&Session, &[&str]) -> Option<Value>>;

/// 主視窗交給曲目資訊的東西。
#[derive(Clone)]
pub struct Host {
    pub with_session: WithSession,
    pub setting: Setting,
    /// 打點模式中
    pub tapping: Rc<dyn Fn() -> bool>,
    /// 文件改了：歌詞表、預覽、時間軸重畫
    pub changed: Rc<dyn Fn()>,
    /// 狀態列
    pub status: Rc<dyn Fn(&str)>,
    /// 留住開著的影響預覽（主視窗的 `impact_dlg`）
    pub keep_impact: Rc<dyn Fn(crate::StudioImpactDialog)>,
}

/// 曲目資訊的指令。
pub struct Meta {
    host: Host,
    /// 開著的「編輯曲目資訊」與它正在編的製作資訊
    dlg: RefCell<Option<crate::StudioMetaDialog>>,
    credits: RefCell<Vec<Credit>>,
}

/// 把第 `i` 列往上或往下換一格；超出頭尾時不動。
fn move_row<T>(rows: &mut [T], i: i32, delta: i32) {
    let (Ok(a), Ok(b)) = (usize::try_from(i), usize::try_from(i + delta)) else {
        return;
    };
    if a < rows.len() && b < rows.len() {
        rows.swap(a, b);
    }
}

impl Meta {
    #[must_use]
    pub fn new(host: Host) -> Rc<Meta> {
        Rc::new(Meta {
            host,
            dlg: RefCell::new(None),
            credits: RefCell::new(Vec::new()),
        })
    }

    fn say(&self, text: &str) {
        (self.host.status)(text);
    }

    /// 分派一個指令；不是這個模組的回 false。
    pub fn run(self: &Rc<Self>, id: &str) -> bool {
        if (self.host.tapping)() {
            if IDS.contains(&id) {
                self.say(&t("打點模式中無法變更曲目資訊。"));
                return true;
            }
            return false;
        }
        match id {
            "lyric.meta.edit" => {
                self.open_edit();
                true
            }
            "lyric.meta.syncTitle" => {
                self.sync_title();
                true
            }
            "lyric.meta.fillArtistAlbum" => {
                self.fill_artist_album();
                true
            }
            "lyric.meta.clearLegacy" => {
                self.clear_legacy();
                true
            }
            _ => false,
        }
    }

    /// 開著的「編輯曲目資訊」（出圖用）。
    #[must_use]
    pub fn edit_dialog(&self) -> Option<crate::StudioMetaDialog> {
        self.dlg
            .borrow()
            .as_ref()
            .map(ComponentHandle::clone_strong)
    }

    /// 編輯曲目資訊…
    pub fn open_edit(self: &Rc<Self>) {
        let (mut spec, mut info, mut offset) = (None, Vec::new(), None);
        (self.host.with_session)(&mut |s: &mut Session| {
            spec = Some(s.meta_spec());
            info = s.info_lines();
            // 有寫偏移才有值（Qt 版的 offset_ms；沒寫＝「沒有」）
            offset = s
                .document()
                .meta
                .offset
                .as_ref()
                .map(|o| i64::from(o.ms.get()));
        });
        let Some(spec) = spec else { return };
        let Ok(dlg) = crate::StudioMetaDialog::new() else {
            self.say(&t("無法開啟視窗。"));
            return;
        };
        dlg.set_text(crate::MetaText {
            // 字照 Qt 版 MetaDialog
            title: t("編輯曲目資訊").into(),
            name: k("標題(&T)：").into(),
            display: k("顯示標題(&D)：").into(),
            artists: k("演唱者（一行一位）(&S)：").into(),
            album: k("專輯(&L)：").into(),
            offset_label: t("全曲偏移：").into(),
            credits: k("製作資訊(&C)：").into(),
            col_role: t("角色").into(),
            col_label: t("標籤").into(),
            col_value: t("值").into(),
            up: k("上移(&U)").into(),
            down: k("下移(&W)").into(),
            menu_add: k("新增(&N)").into(),
            menu_remove: k("刪除(&D)").into(),
            remove: k("刪除這一列(&R)").into(),
            add: k("新增一列(&N)").into(),
            info: t("資訊區塊的顯示行：").into(),
            update: k("一併更新顯示行(&I)").into(),
            update_tip: t("製作資訊或顯示標題有變更時，一併修改對應的顯示行。時間隨文字移動，套用前將先顯示預覽。").into(),
            cancel: t("取消").into(),
            apply: k("套用(&A)").into(),
        });
        dlg.set_name(spec.title.clone().unwrap_or_default().into());
        dlg.set_display(spec.title_display.clone().unwrap_or_default().into());
        dlg.set_artists(spec.artists.join("\n").into());
        dlg.set_album(spec.album.clone().unwrap_or_default().into());
        dlg.set_roles(slint::ModelRc::new(slint::VecModel::from(
            ROLES
                .iter()
                .map(|r| slint::SharedString::from(role_text(*r)))
                .collect::<Vec<_>>(),
        )));
        dlg.set_can_update(!info.is_empty());
        // 沒有標成資訊行的行時寫一句（Qt 版同）
        let info = if info.is_empty() {
            vec![t("（沒有標成資訊行的行）")]
        } else {
            info
        };
        dlg.set_info_lines(slint::ModelRc::new(slint::VecModel::from(
            info.iter()
                .map(|x| slint::SharedString::from(x.as_str()))
                .collect::<Vec<_>>(),
        )));
        dlg.set_offset(
            offset
                .map_or_else(
                    || t("沒有"),
                    |v| t("{0} ms（改用「時間標籤 ▸ 全曲偏移…」）").replace("{0}", &v.to_string()),
                )
                .into(),
        );
        *self.credits.borrow_mut() = spec.credits.clone();
        // 製作資訊的三個欄位
        let me = Rc::downgrade(self);
        dlg.on_credit_role(move |i, k| {
            if let Some(me) = me.upgrade() {
                let (i, k) = (
                    usize::try_from(i).unwrap_or(0),
                    usize::try_from(k).unwrap_or(0),
                );
                if let Some(c) = me.credits.borrow_mut().get_mut(i) {
                    c.role = ROLES.get(k).copied().unwrap_or(CreditRole::Other);
                }
                me.refill_credits();
            }
        });
        let me = Rc::downgrade(self);
        dlg.on_credit_label(move |i, text| {
            if let Some(me) = me.upgrade() {
                let i = usize::try_from(i).unwrap_or(0);
                if let Some(c) = me.credits.borrow_mut().get_mut(i) {
                    let v = text.trim().to_string();
                    c.label = (!v.is_empty()).then_some(v);
                }
            }
        });
        let me = Rc::downgrade(self);
        dlg.on_credit_value(move |i, text| {
            if let Some(me) = me.upgrade() {
                let i = usize::try_from(i).unwrap_or(0);
                if let Some(c) = me.credits.borrow_mut().get_mut(i) {
                    c.value = text.trim().to_string();
                }
            }
        });
        let me = Rc::downgrade(self);
        dlg.on_credit_removed(move |i| {
            if let Some(me) = me.upgrade() {
                let i = usize::try_from(i).unwrap_or(0);
                if i < me.credits.borrow().len() {
                    me.credits.borrow_mut().remove(i);
                }
                me.refill_credits();
            }
        });
        let me = Rc::downgrade(self);
        dlg.on_credit_moved(move |i, delta| {
            if let Some(me) = me.upgrade() {
                move_row(&mut me.credits.borrow_mut(), i, delta);
                me.refill_credits();
            }
        });
        let me = Rc::downgrade(self);
        dlg.on_credit_added(move || {
            if let Some(me) = me.upgrade() {
                me.credits.borrow_mut().push(Credit {
                    role: CreditRole::Other,
                    label: None,
                    value: String::new(),
                });
                me.refill_credits();
            }
        });
        let me = Rc::downgrade(self);
        let wk = dlg.as_weak();
        dlg.on_apply(move || {
            if let (Some(me), Some(d)) = (me.upgrade(), wk.upgrade()) {
                let (spec, lines) = (me.spec_of(&d), d.get_update_lines());
                let _ = crate::window_stack::hide(&d);
                *me.dlg.borrow_mut() = None;
                me.apply_meta("lyric.meta.edit", &spec, None, lines);
            }
        });
        let me = Rc::downgrade(self);
        let wk = dlg.as_weak();
        dlg.on_cancel(move || {
            if let Some(d) = wk.upgrade() {
                let _ = crate::window_stack::hide(&d);
            }
            if let Some(me) = me.upgrade() {
                *me.dlg.borrow_mut() = None;
            }
        });
        *self.dlg.borrow_mut() = Some(dlg);
        self.refill_credits();
        if let Some(d) = self.dlg.borrow().as_ref() {
            let _ = crate::window_stack::show(d);
            crate::raise(d.window());
        }
    }

    /// 製作資訊那一塊重畫（新增、刪除、改角色之後）。
    fn refill_credits(&self) {
        let d = self
            .dlg
            .borrow()
            .as_ref()
            .map(ComponentHandle::clone_strong);
        let Some(d) = d else { return };
        let rows: Vec<crate::CreditRow> = self
            .credits
            .borrow()
            .iter()
            .map(|c| crate::CreditRow {
                role: ROLES
                    .iter()
                    .position(|r| *r == c.role)
                    .and_then(|i| i32::try_from(i).ok())
                    .unwrap_or(0),
                label: c.label.clone().unwrap_or_default().into(),
                value: c.value.as_str().into(),
            })
            .collect();
        d.set_credits(slint::ModelRc::new(slint::VecModel::from(rows)));
    }

    /// 畫面 → 核心的設定。
    fn spec_of(&self, dlg: &crate::StudioMetaDialog) -> MetaSpec {
        let clean = |x: String| {
            let x = x.trim().to_string();
            (!x.is_empty()).then_some(x)
        };
        MetaSpec {
            title: clean(dlg.get_name().to_string()),
            title_display: clean(dlg.get_display().to_string()),
            artists: dlg
                .get_artists()
                .lines()
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect(),
            album: clean(dlg.get_album().to_string()),
            // 值空白的列不算（標籤還在也不算）
            credits: self
                .credits
                .borrow()
                .iter()
                .filter(|c| !c.value.trim().is_empty())
                .cloned()
                .collect(),
        }
    }

    /// 同步 [ti] 與顯示標題：把標題改成顯示標題的寫法。
    fn sync_title(self: &Rc<Self>) {
        let mut spec = None;
        (self.host.with_session)(&mut |s: &mut Session| spec = Some(s.meta_spec()));
        let Some(mut spec) = spec else { return };
        let Some(display) = spec.title_display.clone().filter(|x| !x.trim().is_empty()) else {
            self.say(&t("標題與資訊區塊的顯示標題其中一項沒有值，無法同步。"));
            return;
        };
        if spec.title.as_deref().is_none_or(|x| x.trim().is_empty()) {
            self.say(&t("標題與資訊區塊的顯示標題其中一項沒有值，無法同步。"));
            return;
        }
        spec.title = Some(display);
        self.apply_meta(
            "lyric.meta.syncTitle",
            &spec,
            Some(&t("將 [ti] 改為顯示標題的寫法。若要變更顯示標題的那一行，請直接在歌詞表修改文字（該行有時間）。")),
            false,
        );
    }

    /// 由資訊區塊補齊 ar／al：從資訊區塊的「歌手」補演唱者。
    fn fill_artist_album(self: &Rc<Self>) {
        let (mut spec, mut found) = (None, Vec::new());
        (self.host.with_session)(&mut |s: &mut Session| {
            spec = Some(s.meta_spec());
            let seps = artist_separators(|k| (self.host.setting)(s, &["metadata", k]));
            found = s.artists_from_info(&seps);
        });
        let Some(mut spec) = spec else { return };
        if !spec.artists.is_empty() || found.is_empty() {
            self.say(&t(
                "演唱者已有值，或資訊區塊中沒有「歌手」的製作資訊；資訊區塊中沒有專輯，請使用「編輯曲目資訊…」。",
            ));
            return;
        }
        spec.artists = found;
        self.apply_meta(
            "lyric.meta.fillArtistAlbum",
            &spec,
            Some(&t(
                "演唱者已依資訊區塊的「歌手」補上；資訊區塊中沒有專輯，未補上。",
            )),
            false,
        );
    }

    /// 套用試算好的曲目資訊（`changed` 項）。
    fn commit_meta(self: &Rc<Self>, revision: u64, changed: usize) {
        let mut done = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            done = Some(s.meta_commit(revision).map(|_| ()));
        });
        match done {
            Some(Ok(())) => {
                (self.host.changed)();
                self.say(&crate::tf(
                    "MetaInfo",
                    "曲目資訊改了 {0} 項。",
                    &[&changed.to_string()],
                ));
            }
            Some(Err(e)) => self.say(&refusal_text(e)),
            None => {}
        }
    }

    /// 試算曲目資訊 → 影響預覽 → 套用（三個工具共用）。「編輯曲目資訊」沒有要刪的重複標籤、也沒有要動顯示行時直接套用
    /// （同 Qt 版），另外兩個工具一律先預覽。`note`：預覽的說明（None＝照這一次的改動寫）；`lines`：一併更新顯示行。
    fn apply_meta(self: &Rc<Self>, id: &str, spec: &MetaSpec, note: Option<&str>, lines: bool) {
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            let join = artist_join(|k| (self.host.setting)(s, &["metadata", k]));
            let rules = lines.then(|| self.rules(s));
            out = Some(match s.meta_plan_with(spec, &join, rules.as_ref()) {
                Ok(plan) => Ok((
                    meta_rows(s, &plan),
                    note.map_or_else(|| edit_note(&plan), str::to_string),
                    plan.lines.iter().map(|c| c.losses.len()).sum::<usize>(),
                    plan.revision,
                    plan.changes.len(),
                    plan.needs_review,
                )),
                Err(e) => Err(e),
            });
        });
        let (rows, note, losses, rev, changed, review) = match out {
            Some(Ok(x)) => x,
            Some(Err(e)) => {
                self.say(&refusal_text(e));
                return;
            }
            None => return,
        };
        if id == "lyric.meta.edit" && !review {
            self.commit_meta(rev, changed);
            return;
        }
        let me = Rc::downgrade(self);
        let count = rows.len();
        match crate::studio_impact::open(
            &title(id),
            &rows,
            &note,
            losses,
            Some(count),
            move || {
                if let Some(me) = me.upgrade() {
                    me.commit_meta(rev, changed);
                }
            },
            |_| {},
        ) {
            Ok(d) => (self.host.keep_impact)(d),
            Err(_) => self.say(&t("無法開啟視窗。")),
        }
    }

    /// 改字用的切分規則（全域疊上這份專案的覆寫）。
    fn rules(&self, s: &Session) -> karastella_core::segment::Rules {
        let table = (self.host.setting)(s, &["editor", "segment_rules"]);
        let latin = (self.host.setting)(s, &["editor", "latin_split"]);
        crate::studio_seg::rules(table.as_ref(), latin.as_ref())
    }

    /// 試算清除舊檔標記；`split`：在切分記號的位置切開單位。
    fn legacy_plan(&self, s: &mut Session, split: bool) -> Result<LegacyPlan, LegacyRefusal> {
        let key = |k: &str| (self.host.setting)(s, &k.split('.').collect::<Vec<_>>());
        let markers = legacy_markers(key);
        let boundary = split.then(|| boundary_marker(key));
        let rules = self.rules(s);
        s.legacy_plan(&markers, boundary, &rules)
    }

    /// 剛開了一個歌詞檔：選項開著時清除舊檔的臨時記號（metadata-and-info-block §3），一個復原步驟。沒有記號時不說話。
    pub fn strip_opened(self: &Rc<Self>) {
        let mut lines = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            let on = (self.host.setting)(s, &["legacy", "strip_on_import"]);
            if on != Some(Value::Bool(true)) || s.dirty() {
                return;
            }
            if let Ok(plan) = self.legacy_plan(s, true)
                && s.legacy_commit(plan.revision).is_ok()
            {
                lines = Some(plan.items.len());
            }
        });
        if let Some(n) = lines {
            (self.host.changed)();
            self.say(
                &t("已清除舊檔的臨時記號：{0} 行（可用 Ctrl+Z 復原）。")
                    .replace("{0}", &n.to_string()),
            );
        }
    }

    /// 清除舊檔標記…
    fn clear_legacy(self: &Rc<Self>) {
        let mut out = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            let key = |k: &str| (self.host.setting)(s, &k.split('.').collect::<Vec<_>>());
            let listed: Vec<String> = legacy_markers(key).iter().map(char::to_string).collect();
            let mark = boundary_marker(key);
            out = Some(self.legacy_plan(s, false).map(|plan| {
                (
                    legacy_rows(s, &plan),
                    plan.lost(),
                    plan.revision,
                    listed.join("、"),
                    // 沒有切分記號的不必問要不要切開
                    plan.items
                        .iter()
                        .any(|x| x.before.contains(mark))
                        .then_some(mark),
                )
            }));
        });
        let (rows, losses, rev, listed, mark) = match out {
            Some(Ok(x)) => x,
            Some(Err(e)) => {
                self.say(&legacy_refusal_text(e));
                return;
            }
            None => return,
        };
        let me = Rc::downgrade(self);
        let count = rows.len();
        let rev = Rc::new(Cell::new(rev));
        let now = rev.clone();
        let summary = crate::tf(
            "MetaInfo",
            "移除舊檔的臨時記號（{0}）；本工具不會寫入任何記號。",
            &[&listed],
        );
        match crate::studio_impact::open(
            &title("lyric.meta.clearLegacy"),
            &rows,
            &summary,
            losses,
            Some(count),
            move || {
                if let Some(me) = me.upgrade() {
                    let mut done = None;
                    (me.host.with_session)(&mut |s: &mut Session| {
                        done = Some(s.legacy_commit(now.get()).map(|_| ()));
                    });
                    match done {
                        Some(Ok(())) => me.applied(&title("lyric.meta.clearLegacy")),
                        Some(Err(e)) => me.say(&legacy_refusal_text(e)),
                        None => {}
                    }
                }
            },
            |_| {},
        ) {
            Ok(d) => {
                if let Some(mark) = mark {
                    let me = Rc::downgrade(self);
                    let text = crate::studio_transform::plain(
                        t("在切分記號「{0}」的位置切開單位(&B)").replace("{0}", &mark.to_string()),
                    );
                    crate::studio_impact::with_option(&d, &text, false, move |d, on| {
                        let Some(me) = me.upgrade() else { return };
                        (me.host.with_session)(&mut |s: &mut Session| {
                            if let Ok(plan) = me.legacy_plan(s, on) {
                                rev.set(plan.revision);
                                let rows = legacy_rows(s, &plan);
                                let n = Some(rows.len());
                                crate::studio_impact::fill(d, &rows, &summary, plan.lost(), n);
                            }
                        });
                    });
                }
                (self.host.keep_impact)(d);
            }
            Err(_) => self.say(&t("無法開啟視窗。")),
        }
    }

    fn applied(&self, what: &str) {
        (self.host.changed)();
        self.say(&crate::tc("TapTablet", "", "{0}：已套用（Ctrl+Z 復原）").replace("{0}", what));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn no_setting(_: &str) -> Option<Value> {
        None
    }

    #[test]
    fn legacy_markers_fall_back_to_the_defaults() {
        let out = legacy_markers(no_setting);
        assert_eq!(out.len(), 3, "預設是兩個空白記號加一個分界記號");
        // 設定有列的時候照設定，分界記號沒列到就補上
        let get = |k: &str| match k {
            "legacy.space_markers" => Some(Value::List(vec![Value::Str("@".into())])),
            "legacy.boundary_marker" => Some(Value::Str("#".into())),
            _ => None,
        };
        assert_eq!(legacy_markers(get), vec!['@', '#']);
        // 分界記號已經在空白記號裡時不重複
        let get = |k: &str| match k {
            "legacy.space_markers" => Some(Value::List(vec![Value::Str("@".into())])),
            "legacy.boundary_marker" => Some(Value::Str("@".into())),
            _ => None,
        };
        assert_eq!(legacy_markers(get), vec!['@']);
    }

    #[test]
    fn artist_join_and_separators_read_the_settings() {
        assert_eq!(artist_join(no_setting), "、");
        let get = |k: &str| match k {
            "metadata.artist_join_separator" => Some(Value::Str(" / ".into())),
            _ => None,
        };
        assert_eq!(artist_join(get), " / ");
        assert!(
            artist_separators(no_setting).is_empty(),
            "沒設時交給核心的預設"
        );
        let get = |k: &str| match k {
            "metadata.artist_separators" => Some(Value::List(vec![
                Value::Str("、".into()),
                Value::Str("".into()),
            ])),
            _ => None,
        };
        assert_eq!(artist_separators(get), vec!["、".to_string()], "空的不算");
    }

    #[test]
    fn fields_and_titles_read_plainly() {
        for f in ["title", "title_display", "artists", "album", "credits"] {
            assert!(!field_text(f).is_empty());
        }
        assert_eq!(field_text("別的"), "別的", "沒見過的欄位照原樣寫出來");
        let xs = [
            title("lyric.meta.syncTitle"),
            title("lyric.meta.fillArtistAlbum"),
            title("lyric.meta.clearLegacy"),
        ];
        assert_eq!(
            xs.iter().collect::<std::collections::HashSet<_>>().len(),
            3,
            "三個工具的標題不一樣"
        );
    }

    #[test]
    fn rows_move_one_step_and_stop_at_the_ends() {
        let mut v = vec!['a', 'b', 'c'];
        super::move_row(&mut v, 0, 1);
        assert_eq!(v, ['b', 'a', 'c']);
        super::move_row(&mut v, 2, -1);
        assert_eq!(v, ['b', 'c', 'a']);
        for (i, d) in [(0, -1), (2, 1), (-1, 1), (9, -1)] {
            super::move_row(&mut v, i, d);
        }
        assert_eq!(v, ['b', 'c', 'a']);
    }

    #[test]
    fn credit_roles_are_listed_once_each() {
        assert_eq!(ROLES.len(), 6);
        let xs: std::collections::HashSet<String> = ROLES.iter().map(|r| role_text(*r)).collect();
        assert_eq!(xs.len(), 6, "六種角色的字不重複");
        assert!(xs.iter().all(|x| !x.is_empty()));
    }

    #[test]
    fn commands_need_a_document_outside_tapping() {
        for id in IDS {
            assert!(enabled(id, true, false));
            assert!(!enabled(id, true, true), "{id} 打點模式中不能做");
            assert!(!enabled(id, false, false));
        }
        assert!(
            enabled("lyric.meta.edit", true, false),
            "E-1 也要有文件、不在打點模式"
        );
    }

    #[test]
    fn every_refusal_has_a_sentence() {
        for r in [
            MetaRefusal::ReadOnly,
            MetaRefusal::Unchanged,
            MetaRefusal::Stale,
        ] {
            assert!(!refusal_text(r).is_empty(), "{r:?} 要有說法");
        }
        for r in [
            LegacyRefusal::ReadOnly,
            LegacyRefusal::NoMarkers,
            LegacyRefusal::Stale,
        ] {
            assert!(!legacy_refusal_text(r).is_empty(), "{r:?} 要有說法");
        }
    }
}
