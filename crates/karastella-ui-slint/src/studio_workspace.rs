//! Studio Rust 版的「檢視 ▸ 工作區」（studio-ui §1.4；gui-style §4；design/dialogs §6「管理工作區」、§11 D10；settings §8.1、§9.2；
//! Qt 版 `apps/karastella_studio/workspaces.py`）。
//!
//! Rust 版沒有停靠面板：預覽、文字面板、翻譯面板、讀音面板、驗證各是自己的視窗，時間軸在主視窗裡可以收起。所以工作區是
//! 「哪些面板開著＋各個面板視窗的位置與大小」（暫定 PV-371）：
//! - 內建三種（studio-ui §1.4 的用途）：文字整備（文字、翻譯、讀音開；預覽、驗證關）、打點（預設；預覽開，其餘關）、
//!   校對（預覽、驗證開，其餘關）；三種都開著時間軸。內建的只管開關，不動視窗的位置。
//! - 另存目前配置…：取名字，把每個面板的開關與位置（連主視窗兩條分隔線的位置，[`SPLITS`]）存在介面狀態（`state/ui.json` 的 `workspaces_slint`，附版本號；
//!   不動 Qt 版的 `workspaces`）；自訂的出現在選單的內建三種後面（主視窗的動態子選單照 [`Workspaces::custom_names`]）。
//! - 管理…：清單列內建（不能刪、不能改名）與自訂的；重新命名、刪除、設為啟動時的工作區（`[general] startup_workspace`，
//!   和 Qt 版共用：名字在 Rust 版找不到時用「打點」）。
//! - 重設目前工作區：內建的照原本的開關重排；自訂的照存下來的樣子還原。還原失敗（版本不同、資料壞了）改用「打點」並寫明。
//!
//! 和 Qt 版不同（簡化，暫定 PV-371）：見上；Qt 版內建的配置還排面板的位置與比例（停靠區），Rust 版的內建只開關視窗。
//! 名稱與管理對話框的右鍵選單（D10）改成按鈕（同 PV-366）。

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde_json::{Map, Value as Json, json};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

/// 存檔格式的版本（面板的組成改了就加一；舊的還原不了，改用內建的並告知）。
pub const LAYOUT_VERSION: i64 = 1;
/// 內建的三種（和 Qt 版同一組鍵）。
pub const BUILTIN: [&str; 3] = ["text", "tap", "proof"];
pub const DEFAULT: &str = "tap";
pub const NAME_MAX: usize = 64;
/// 介面狀態裡的鍵（Qt 版用 `workspaces`，存的是 Qt 的 saveState；兩邊不共用）。
pub const STATE_KEY: &str = "workspaces_slint";
/// 主視窗兩條分隔線（右欄的寬、時間軸的高；邏輯像素）借一筆面板存：`geom` 的前兩個數。只有自訂工作區有（內建的不動分隔線，PV-371 的簡化）；
/// 舊的自訂工作區沒有這一筆就不動。不是面板：不開關、不列在「開著」。
pub const SPLITS: &str = "splits";
/// 面板（主視窗照這些 id 開關、取位置）。`timeline` 是主視窗裡的時間軸、`transport` 是傳輸控制列（都只有開關）。
pub const PANELS: [&str; 7] = [
    "text",
    "translation",
    "reading",
    "preview",
    "validation",
    "timeline",
    TRANSPORT,
];
/// 傳輸控制列：內建的工作區都顯示；沒有記這一筆的舊工作區也當作顯示。
pub const TRANSPORT: &str = "transport";

fn tw(src: &str) -> String {
    crate::tc("Workspaces", "", src)
}

/// 內建工作區的名稱。
#[must_use]
pub fn builtin_name(key: &str) -> String {
    match key {
        "text" => tw("文字整備"),
        "tap" => tw("打點"),
        "proof" => tw("校對"),
        x => x.to_string(),
    }
}

/// 一個面板的狀態。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Panel {
    pub id: String,
    pub open: bool,
    /// 視窗的位置與大小（x, y, 寬, 高；實體像素）；不管位置時 None
    pub geom: Option<[i32; 4]>,
}

/// 內建工作區的面板開關（studio-ui §1.4）。
#[must_use]
pub fn builtin_panels(key: &str) -> Vec<Panel> {
    let open: &[&str] = match key {
        "text" => &["text", "translation", "reading", "timeline"],
        "proof" => &["preview", "validation", "timeline"],
        _ => &["preview", "timeline"],
    };
    PANELS
        .iter()
        .map(|id| Panel {
            id: (*id).to_string(),
            open: *id == TRANSPORT || open.contains(id),
            geom: None,
        })
        .collect()
}

/// 內建工作區的右欄寬（文字整備 520、校對 560；打點＝預設 380）；時間軸照內容（-1）；
/// 第三格＝驗證清單放在時間軸下面（校對＝1，bp-studio-main-zh-proof；其餘在右欄分頁＝0）、第四格＝那一條的高（0＝預設 132）。
/// 切到內建工作區時和面板開關一起套（Qt 版 `workspaces.py` 也照工作區重排停靠面板的大小）。
#[must_use]
pub fn builtin_splits(key: &str) -> Panel {
    let side = match key {
        "text" => 520,
        "proof" => 560,
        _ => 380,
    };
    Panel {
        id: SPLITS.into(),
        open: true,
        geom: Some([side, -1, i32::from(key == "proof"), 0]),
    }
}

fn with_splits(key: &str) -> Vec<Panel> {
    let mut p = builtin_panels(key);
    p.push(builtin_splits(key));
    p
}

fn panel_json(p: &Panel) -> Json {
    json!({"id": p.id, "open": p.open, "geom": p.geom.map(|g| g.to_vec())})
}

fn panel_of(v: &Json) -> Option<Panel> {
    let id = v.get("id")?.as_str()?.to_string();
    let open = v.get("open")?.as_bool()?;
    let geom = match v.get("geom") {
        Some(Json::Array(a)) if a.len() == 4 => {
            let n: Vec<i32> = a
                .iter()
                .filter_map(|x| x.as_i64().and_then(|x| i32::try_from(x).ok()))
                .collect();
            (n.len() == 4).then(|| [n[0], n[1], n[2], n[3]])
        }
        _ => None,
    };
    Some(Panel { id, open, geom })
}

/// 存下來的自訂工作區：{名稱: 面板}；版本不對或壞了的那一筆是 Err（切換時寫明、改用打點）。
#[must_use]
pub fn customs(
    state: &Map<String, Json>,
) -> std::collections::BTreeMap<String, Result<Vec<Panel>, ()>> {
    let mut out = std::collections::BTreeMap::new();
    let Some(Json::Object(ws)) = state.get(STATE_KEY) else {
        return out;
    };
    for (name, v) in ws {
        let ok = (|| {
            if v.get("version")?.as_i64()? != LAYOUT_VERSION {
                return None;
            }
            let mut panels = v
                .get("panels")?
                .as_array()?
                .iter()
                .map(panel_of)
                .collect::<Option<Vec<_>>>()?;
            if !panels.iter().any(|p| p.id == TRANSPORT) {
                panels.push(Panel {
                    id: TRANSPORT.into(),
                    open: true,
                    geom: None,
                });
            }
            Some(panels)
        })();
        out.insert(name.clone(), ok.ok_or(()));
    }
    out
}

/// 名稱可不可以用（另存、改名）：空的、太長、內建的名稱或鍵、和別的同名都不行。回不行的原因。
pub fn check_name(name: &str, existing: &[String], old: Option<&str>) -> Result<String, String> {
    let name = name.trim().to_string();
    if name.is_empty() {
        return Err(String::new());
    }
    if name.chars().count() > NAME_MAX {
        return Err(crate::tf(
            "Workspaces",
            "名稱過長（最多 {0} 個字）。",
            &[&NAME_MAX.to_string()],
        ));
    }
    if BUILTIN.contains(&name.as_str()) || BUILTIN.iter().any(|k| builtin_name(k) == name) {
        return Err(crate::tf(
            "Workspaces",
            "「{0}」是內建工作區的名稱，請使用其他名稱。",
            &[&name],
        ));
    }
    if old.is_some() && Some(name.as_str()) != old && existing.contains(&name) {
        return Err(crate::tf(
            "Workspaces",
            "無法改為「{0}」（名稱空白、過長、與其他工作區同名，或為內建名稱）。",
            &[&name],
        ));
    }
    Ok(name)
}

// ---------------------------------------------------------------- 主視窗交給的東西

/// 讀寫介面狀態（`state/ui.json`）。
pub type LoadState = Rc<dyn Fn() -> Map<String, Json>>;
pub type SaveState = Rc<dyn Fn(&Map<String, Json>) -> Result<(), String>>;
/// 寫 `[general] startup_workspace`（None＝刪掉、回預設）。
pub type SaveStartup = Rc<dyn Fn(Option<&str>) -> Result<(), String>>;

/// 照這些開關與位置擺。
pub type Apply = Rc<dyn Fn(&[Panel])>;

/// 自訂的工作區變了：別處照工作區記的東西（文字大小）跟著搬。
#[derive(Clone, Copy, Debug)]
pub enum Kept<'a> {
    /// 目前的配置存成這個名字
    SavedAs(&'a str),
    /// （舊的, 新的）
    Renamed(&'a str, &'a str),
    Deleted(&'a str),
}

pub struct Host {
    /// 各面板目前的開關與位置（[`PANELS`] 的 id）
    pub panels: Rc<dyn Fn() -> Vec<Panel>>,
    /// 照這些開關與位置擺（`geom` 是 None 的不動位置；位置落在不存在的螢幕上時主視窗移回主螢幕）
    pub apply: Apply,
    pub load_state: LoadState,
    pub save_state: SaveState,
    /// 設定檔的 `[general] startup_workspace`
    pub startup: Rc<dyn Fn() -> Option<String>>,
    pub save_startup: SaveStartup,
    pub status: Rc<dyn Fn(&str)>,
    /// 自訂的清單改了：主視窗重排選單的動態子選單（照 `custom_names`、`current`）
    pub changed: Rc<dyn Fn()>,
    /// 另存、改名、刪除之後（在 `changed` 之前叫）
    pub kept: Rc<dyn Fn(Kept<'_>)>,
}

/// 名稱對話框要做的事。
#[derive(Clone, Debug, PartialEq, Eq)]
enum Asking {
    Save,
    Rename(String),
}

/// 工作區的邏輯（不碰畫面；單元測試直接測它）。
pub struct Logic {
    pub host: Host,
    current: RefCell<String>,
    /// 選單要重填（換了工作區、另存、改名、刪除）
    stale: Cell<bool>,
}

/// 工作區（主視窗一個）：邏輯＋管理與名稱的對話框。
pub struct Workspaces {
    logic: Logic,
    manage: crate::StudioWorkspaceManage,
    name_dlg: crate::StudioNameDialog,
    asking: RefCell<Option<Asking>>,
    /// 管理對話框目前選的那一列
    selected: Cell<usize>,
}

/// 管理對話框（字都填好；按鈕的字留著助記符）。
fn manage_window() -> Result<crate::StudioWorkspaceManage, slint::PlatformError> {
    let manage = crate::StudioWorkspaceManage::new()?;
    manage.set_window_title(tw("管理工作區").into());
    manage.set_rename_text(tw("重新命名…(&R)").into());
    manage.set_delete_text(tw("刪除(&D)").into());
    manage.set_startup_text(tw("設為啟動時的工作區(&S)").into());
    manage.set_close_text(tw("關閉").into());
    Ok(manage)
}

/// 清單（鍵、顯示名稱、自訂的？）、選的那一列與按鈕能不能按。
fn fill_rows(
    manage: &crate::StudioWorkspaceManage,
    entries: &[(String, String, bool)],
    startup: &str,
    sel: usize,
) {
    let rows: Vec<SharedString> = entries
        .iter()
        .map(|(k, text, custom)| {
            let mut label = if *custom {
                text.clone()
            } else {
                crate::tf("Workspaces", "{0}（內建）", &[text])
            };
            if k == startup {
                label = crate::tf("Workspaces", "{0}　★ 啟動時", &[&label]);
            }
            label.into()
        })
        .collect();
    manage.set_rows(ModelRc::new(VecModel::from(rows)));
    manage.set_current(i32::try_from(sel).unwrap_or(0));
    let custom = entries.get(sel).is_some_and(|e| e.2);
    manage.set_can_rename(custom);
    manage.set_can_delete(custom);
    manage.set_can_startup(!entries.is_empty());
}

/// ui-shots 用（電腦版）：只建管理這一個視窗；資料同 [`shot_manage`]。
pub fn shot_manage_only() -> Result<crate::StudioWorkspaceManage, slint::PlatformError> {
    let w = manage_window()?;
    let mut entries: Vec<(String, String, bool)> = BUILTIN
        .iter()
        .map(|k| ((*k).to_string(), builtin_name(k), false))
        .collect();
    for name in ["大預覽", "我的打點"] {
        entries.push((name.into(), name.into(), true));
    }
    fill_rows(&w, &entries, "我的打點", 4);
    Ok(w)
}

impl Workspaces {
    pub fn new(host: Host) -> Result<Rc<Workspaces>, slint::PlatformError> {
        let manage = manage_window()?;
        let name_dlg = crate::StudioNameDialog::new()?;
        let p = crate::plain;
        name_dlg.set_label(tw("名稱：").into());
        name_dlg.set_ok_text(p(&crate::tc("Options", "", "確定")).into());
        name_dlg.set_cancel_text(p(&crate::tc("Options", "", "取消")).into());
        let w = Rc::new(Workspaces {
            logic: Logic::new(host),
            manage,
            name_dlg,
            asking: RefCell::default(),
            selected: Cell::new(0),
        });
        macro_rules! on {
            ($obj:ident, $cb:ident, |$p:ident $(, $a:ident)*| $body:expr) => {{
                let x = Rc::downgrade(&w);
                w.$obj.$cb(move |$($a),*| {
                    if let Some($p) = x.upgrade() {
                        $body;
                    }
                });
            }};
        }
        on!(manage, on_row_clicked, |p, i| {
            p.selected.set(usize::try_from(i).unwrap_or(0));
            p.fill_manage();
        });
        on!(manage, on_rename, |p| p.ask_rename());
        on!(manage, on_delete, |p| p.delete_selected());
        on!(manage, on_startup, |p| p.startup_selected());
        on!(manage, on_close_clicked, |p| {
            let _ = crate::window_stack::hide(&p.manage);
        });
        on!(name_dlg, on_ok, |p| Workspaces::name_ok(&p));
        on!(name_dlg, on_cancel, |p| {
            *p.asking.borrow_mut() = None;
            let _ = crate::window_stack::hide(&p.name_dlg);
        });
        Ok(w)
    }
}

impl std::ops::Deref for Workspaces {
    type Target = Logic;
    fn deref(&self) -> &Logic {
        &self.logic
    }
}

impl Logic {
    #[must_use]
    pub fn new(host: Host) -> Logic {
        Logic {
            host,
            current: RefCell::new(DEFAULT.into()),
            stale: Cell::new(true),
        }
    }

    fn say(&self, text: &str) {
        (self.host.status)(text);
    }

    fn state(&self) -> Map<String, Json> {
        (self.host.load_state)()
    }

    /// 自訂的名稱（照名稱排；選單的動態子選單用）。
    #[must_use]
    pub fn custom_names(&self) -> Vec<String> {
        customs(&self.state()).into_keys().collect()
    }

    fn changed(&self) {
        self.stale.set(true);
        (self.host.changed)();
    }

    /// 檢視 ▸ 工作區 ▸ 裡自訂的那幾項（接在內建三種後面、照名稱排、目前的打勾；Qt 版 `fill_menu`）。上次拿了之後沒變時 None。
    pub fn menu_items(&self) -> Option<Vec<crate::DynItem>> {
        if !self.stale.replace(false) {
            return None;
        }
        let now = self.current();
        Some(
            self.custom_names()
                .into_iter()
                .map(|n| crate::DynItem {
                    checked: n == now,
                    title: n.replace('&', "&&").into(),
                    enabled: true,
                    checkable: true,
                })
                .collect(),
        )
    }

    /// 按了選單裡第幾個自訂的工作區。
    pub fn menu_pick(&self, i: usize) {
        if let Some(name) = self.custom_names().get(i) {
            self.switch(name);
        }
    }

    /// 目前的工作區（內建的鍵或自訂的名稱）。
    #[must_use]
    pub fn current(&self) -> String {
        self.current.borrow().clone()
    }

    /// [(鍵, 顯示名稱, 自訂的？)]：內建三種在前，自訂的照名稱排。
    #[must_use]
    pub fn entries(&self) -> Vec<(String, String, bool)> {
        BUILTIN
            .iter()
            .map(|k| ((*k).to_string(), builtin_name(k), false))
            .chain(
                self.custom_names()
                    .into_iter()
                    .map(|n| (n.clone(), n, true)),
            )
            .collect()
    }

    /// 啟動時的工作區（設定的名字找不到時「打點」）。
    #[must_use]
    pub fn startup(&self) -> String {
        match (self.host.startup)() {
            Some(v) if BUILTIN.contains(&v.as_str()) || customs(&self.state()).contains_key(&v) => {
                v
            }
            _ => DEFAULT.into(),
        }
    }

    pub fn apply_startup(&self) {
        self.switch_quiet(&self.startup(), true);
    }

    /// 切換（`view.workspace.text|tap|proof`，或選單裡自訂的那一項）。
    pub fn switch(&self, key: &str) {
        self.switch_quiet(key, false);
    }

    fn switch_quiet(&self, key: &str, quiet: bool) {
        if BUILTIN.contains(&key) {
            (self.host.apply)(&with_splits(key));
        } else {
            match customs(&self.state()).remove(key) {
                Some(Ok(panels)) => (self.host.apply)(&panels),
                _ => {
                    (self.host.apply)(&with_splits(DEFAULT));
                    *self.current.borrow_mut() = DEFAULT.into();
                    self.say(&crate::tf(
                        "Workspaces",
                        "無法還原工作區「{0}」（版本不同或資料已毀損），已改用內建的「打點」。",
                        &[key],
                    ));
                    self.changed();
                    return;
                }
            }
        }
        *self.current.borrow_mut() = key.into();
        if !quiet {
            let name = if BUILTIN.contains(&key) {
                builtin_name(key)
            } else {
                key.to_string()
            };
            self.say(&crate::tf("Workspaces", "工作區：{0}", &[&name]));
        }
        self.changed();
    }

    /// 重設目前工作區。
    pub fn reset(&self) {
        let cur = self.current();
        self.switch(&cur);
    }

    /// 把目前的開關與位置存成 `name`（同名的蓋掉）。
    pub fn save_as(&self, name: &str) -> bool {
        let name = match check_name(name, &[], None) {
            Ok(n) => n,
            Err(e) => {
                if !e.is_empty() {
                    self.say(&e);
                }
                return false;
            }
        };
        let mut state = self.state();
        let mut ws = match state.remove(STATE_KEY) {
            Some(Json::Object(m)) => m,
            _ => Map::new(),
        };
        let panels: Vec<Json> = (self.host.panels)().iter().map(panel_json).collect();
        ws.insert(
            name.clone(),
            json!({"version": LAYOUT_VERSION, "panels": panels}),
        );
        state.insert(STATE_KEY.into(), Json::Object(ws));
        if self.write(&state) {
            *self.current.borrow_mut() = name.clone();
            self.say(&crate::tf("Workspaces", "已另存工作區「{0}」。", &[&name]));
            (self.host.kept)(Kept::SavedAs(&name));
            self.changed();
            true
        } else {
            false
        }
    }

    fn write(&self, state: &Map<String, Json>) -> bool {
        match (self.host.save_state)(state) {
            Ok(()) => true,
            Err(code) => {
                self.say(&crate::tf(
                    "Workspaces",
                    "工作區未能儲存（{0}）。",
                    &[&code],
                ));
                false
            }
        }
    }

    /// 改名（啟動時的工作區是它時跟著改）。
    pub fn rename(&self, old: &str, new: &str) -> bool {
        let existing = self.custom_names();
        if !existing.iter().any(|e| e == old) {
            return false;
        }
        let new = match check_name(new, &existing, Some(old)) {
            Ok(n) if n != old => n,
            Ok(_) => return false,
            Err(e) => {
                self.say(&if e.is_empty() {
                    crate::tf(
                        "Workspaces",
                        "無法改為「{0}」（名稱空白、過長、與其他工作區同名，或為內建名稱）。",
                        &[new.trim()],
                    )
                } else {
                    e
                });
                return false;
            }
        };
        let mut state = self.state();
        let Some(Json::Object(mut ws)) = state.remove(STATE_KEY) else {
            return false;
        };
        if let Some(v) = ws.remove(old) {
            ws.insert(new.clone(), v);
        }
        state.insert(STATE_KEY.into(), Json::Object(ws));
        if !self.write(&state) {
            return false;
        }
        if self.current() == old {
            *self.current.borrow_mut() = new.clone();
        }
        if (self.host.startup)().as_deref() == Some(old) {
            let _ = (self.host.save_startup)(Some(&new));
        }
        (self.host.kept)(Kept::Renamed(old, &new));
        self.changed();
        true
    }

    /// 刪除自訂的（啟動時的工作區是它時改回預設）。
    pub fn delete(&self, key: &str) -> bool {
        let mut state = self.state();
        let Some(Json::Object(mut ws)) = state.remove(STATE_KEY) else {
            return false;
        };
        if ws.remove(key).is_none() {
            return false;
        }
        state.insert(STATE_KEY.into(), Json::Object(ws));
        if !self.write(&state) {
            return false;
        }
        if (self.host.startup)().as_deref() == Some(key) {
            let _ = (self.host.save_startup)(None);
        }
        if self.current() == key {
            *self.current.borrow_mut() = DEFAULT.into();
        }
        (self.host.kept)(Kept::Deleted(key));
        self.changed();
        true
    }
}

impl Workspaces {
    /// 另存目前配置…：問名字。
    pub fn ask_save(&self) {
        *self.asking.borrow_mut() = Some(Asking::Save);
        self.name_dlg.set_window_title(tw("另存目前配置").into());
        self.name_dlg.set_value("".into());
        let _ = crate::window_stack::show(&self.name_dlg);
    }
    fn ask_rename(&self) {
        let entries = self.entries();
        let Some((key, _, true)) = entries.get(self.selected.get()).cloned() else {
            return;
        };
        *self.asking.borrow_mut() = Some(Asking::Rename(key.clone()));
        self.name_dlg.set_window_title(tw("重新命名工作區").into());
        self.name_dlg.set_value(key.into());
        let _ = crate::window_stack::show(&self.name_dlg);
    }
    fn name_ok(self: &Rc<Self>) {
        let value = self.name_dlg.get_value().to_string();
        let asking = self.asking.borrow_mut().take();
        let _ = crate::window_stack::hide(&self.name_dlg);
        match asking {
            // 已經有這個名字：先問要不要取代（dialogs §5）
            Some(Asking::Save) if customs(&self.state()).contains_key(value.trim()) => {
                let me = Rc::downgrade(self);
                let text = tw("工作區「{0}」已經存在，要取代嗎？").replace("{0}", value.trim());
                crate::shell::must_confirm_then(
                    &tw("取代工作區"),
                    &text,
                    &crate::tc("Workspaces", "", "取代(&R)"),
                    move |go| {
                        if let Some(me) = me.upgrade().filter(|_| go) {
                            me.save_as(&value);
                        }
                    },
                );
            }
            Some(Asking::Save) => {
                self.save_as(&value);
            }
            Some(Asking::Rename(old)) if self.rename(&old, &value) => {
                self.fill_manage_select(value.trim());
            }
            Some(Asking::Rename(_)) => {}
            None => {}
        }
    }

    /// 管理…
    pub fn manage(&self) {
        let cur = self.current();
        self.fill_manage_select(&cur);
        let _ = crate::window_stack::show(&self.manage);
    }

    fn fill_manage_select(&self, key: &str) {
        if let Some(i) = self.entries().iter().position(|e| e.0 == key) {
            self.selected.set(i);
        }
        self.fill_manage();
    }

    fn fill_manage(&self) {
        let startup = self.startup();
        let entries = self.entries();
        let sel = self.selected.get().min(entries.len().saturating_sub(1));
        self.selected.set(sel);
        fill_rows(&self.manage, &entries, &startup, sel);
    }

    fn delete_selected(&self) {
        let entries = self.entries();
        if let Some((key, _, true)) = entries.get(self.selected.get()).cloned()
            && self.delete(&key)
        {
            self.fill_manage();
        }
    }

    fn startup_selected(&self) {
        let entries = self.entries();
        if let Some((key, ..)) = entries.get(self.selected.get()).cloned() {
            if let Err(code) = (self.host.save_startup)(Some(&key)) {
                self.say(&crate::tf(
                    "Workspaces",
                    "工作區未能儲存（{0}）。",
                    &[&code],
                ));
            }
            self.fill_manage_select(&key);
        }
    }

    /// 測試用：`workspace.save:<名稱>`、`workspace.rename:<舊>|<新>`、`workspace.delete:<名稱>`、`workspace.startup:<鍵>`、
    /// `workspace.switch:<鍵或名稱>`、`workspace.dump`（目前、清單、啟動時、各面板的開關）。
    pub fn test_command(&self, cmd: &str) -> bool {
        if let Some(n) = cmd.strip_prefix("workspace.save:") {
            self.save_as(n);
        } else if let Some((a, b)) = cmd
            .strip_prefix("workspace.rename:")
            .and_then(|v| v.split_once('|'))
        {
            self.rename(a, b);
        } else if let Some(n) = cmd.strip_prefix("workspace.delete:") {
            self.delete(n);
        } else if let Some(k) = cmd.strip_prefix("workspace.startup:") {
            if let Some(i) = self.entries().iter().position(|e| e.0 == k) {
                self.selected.set(i);
                self.startup_selected();
            }
        } else if let Some(k) = cmd.strip_prefix("workspace.switch:") {
            self.switch(k);
        } else if cmd == "workspace.dump" {
            let names: Vec<String> = self.entries().into_iter().map(|e| e.0).collect();
            let open: Vec<String> = (self.host.panels)()
                .into_iter()
                .filter(|p| p.open && p.id != SPLITS)
                .map(|p| p.id)
                .collect();
            println!(
                "測試：工作區 目前 {}｜清單 {}｜啟動時 {}｜開著 {}",
                self.current(),
                names.join("、"),
                self.startup(),
                open.join("、")
            );
        } else {
            return false;
        }
        true
    }
}

/// ui-shots 用：管理工作區（內建三種＋兩個自訂、第二個是啟動時）。
pub fn shot_manage() -> Result<crate::StudioWorkspaceManage, slint::PlatformError> {
    let state = Rc::new(RefCell::new({
        let mut m = Map::new();
        m.insert(
            STATE_KEY.into(),
            json!({
                "我的打點": {"version": LAYOUT_VERSION, "panels": []},
                "大預覽": {"version": LAYOUT_VERSION, "panels": []},
            }),
        );
        m
    }));
    let st = state.clone();
    let w = Workspaces::new(Host {
        panels: Rc::new(|| builtin_panels(DEFAULT)),
        apply: Rc::new(|_| {}),
        load_state: Rc::new(move || st.borrow().clone()),
        save_state: Rc::new(|_| Ok(())),
        startup: Rc::new(|| Some("我的打點".into())),
        save_startup: Rc::new(|_| Ok(())),
        status: Rc::new(|_| {}),
        changed: Rc::new(|| {}),
        kept: Rc::new(|_| {}),
    })?;
    w.fill_manage_select("我的打點");
    Ok(w.manage.clone_strong())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn builtin_panels_follow_studio_ui() {
        let open = |k| -> Vec<String> {
            builtin_panels(k)
                .into_iter()
                .filter(|p| p.open)
                .map(|p| p.id)
                .collect()
        };
        assert_eq!(
            open("text"),
            ["text", "translation", "reading", "timeline", "transport"]
        );
        assert_eq!(open("tap"), ["preview", "timeline", "transport"]);
        assert_eq!(
            open("proof"),
            ["preview", "validation", "timeline", "transport"]
        );
        assert!(builtin_panels("tap").iter().all(|p| p.geom.is_none()));
        let side = |k| builtin_splits(k).geom.unwrap()[0];
        assert_eq!((side("text"), side("tap"), side("proof")), (520, 380, 560));
        let bottom = |k| builtin_splits(k).geom.unwrap()[2];
        assert_eq!((bottom("text"), bottom("tap"), bottom("proof")), (0, 0, 1));
    }

    #[test]
    fn customs_skip_wrong_versions_and_keep_geometry() {
        let mut state = Map::new();
        state.insert(
            STATE_KEY.into(),
            json!({
                "a": {"version": LAYOUT_VERSION, "panels": [{"id": "preview", "open": true, "geom": [1, 2, 300, 200]}]},
                "old": {"version": 0, "panels": []},
                "bad": {"version": LAYOUT_VERSION, "panels": [{"id": 3}]},
            }),
        );
        let c = customs(&state);
        assert_eq!(c["a"].as_ref().unwrap()[0].geom, Some([1, 2, 300, 200]));
        assert!(c["old"].is_err() && c["bad"].is_err());
    }

    #[test]
    fn names_are_checked() {
        assert!(check_name("  ", &[], None).is_err());
        assert!(check_name(&"字".repeat(NAME_MAX + 1), &[], None).is_err());
        assert!(check_name("打點", &[], None).is_err());
        assert!(check_name("tap", &[], None).is_err());
        assert_eq!(check_name(" 我的 ", &[], None).unwrap(), "我的");
        let existing = vec!["a".to_string(), "b".to_string()];
        assert!(check_name("b", &existing, Some("a")).is_err());
        assert!(check_name("c", &existing, Some("a")).is_ok());
    }

    #[test]
    fn save_rename_delete_and_startup_round_trip() {
        let state = Rc::new(RefCell::new(Map::new()));
        let startup = Rc::new(RefCell::new(None::<String>));
        let applied = Rc::new(RefCell::new(Vec::<Panel>::new()));
        let (s1, s2, st1, st2, ap) = (
            state.clone(),
            state.clone(),
            startup.clone(),
            startup.clone(),
            applied.clone(),
        );
        let w = Logic::new(Host {
            panels: Rc::new(|| {
                let mut p = builtin_panels("proof");
                p[3].geom = Some([10, 20, 400, 300]);
                p
            }),
            apply: Rc::new(move |p| *ap.borrow_mut() = p.to_vec()),
            load_state: Rc::new(move || s1.borrow().clone()),
            save_state: Rc::new(move |m| {
                *s2.borrow_mut() = m.clone();
                Ok(())
            }),
            startup: Rc::new(move || st1.borrow().clone()),
            save_startup: Rc::new(move |v| {
                *st2.borrow_mut() = v.map(str::to_string);
                Ok(())
            }),
            status: Rc::new(|_| {}),
            changed: Rc::new(|| {}),
            kept: Rc::new(|_| {}),
        });
        assert!(w.save_as("我的"));
        assert_eq!(w.current(), "我的");
        assert_eq!(w.custom_names(), ["我的"]);
        w.switch("tap");
        assert!(applied.borrow().iter().any(|p| p.id == "preview" && p.open));
        w.switch("我的");
        assert_eq!(applied.borrow()[3].geom, Some([10, 20, 400, 300]));
        *startup.borrow_mut() = Some("我的".into());
        assert!(w.rename("我的", "新名"));
        assert_eq!(startup.borrow().as_deref(), Some("新名"));
        assert_eq!(w.current(), "新名");
        assert!(w.delete("新名"));
        assert_eq!(*startup.borrow(), None);
        assert_eq!(w.current(), DEFAULT);
        // 找不到的名字：改用打點
        w.switch("沒有這個");
        assert_eq!(w.current(), DEFAULT);
    }
}
