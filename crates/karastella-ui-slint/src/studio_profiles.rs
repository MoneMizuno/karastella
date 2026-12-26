//! Studio 的「工具 ▸ 慣例 Profile ▸」（Qt 版 `apps/karastella_studio/profiles.py`；
//! studio-ui 工具選單；design/dialogs §9；settings §8.3；右鍵 D14）。設定檔和 Qt 版同一份，兩版互通。
//!
//! - 一個 Profile＝`[conventions]` 裡除了 `profile` 以外的鍵的一組值，存在 `[conventions.profiles."名稱"]`（名稱最長 64 字、
//!   最多 32 個）；`default` 是內建的、不存檔也不能刪、不能改名。
//! - 子選單最上面是清單（勾選目前的；點一個＝套用：把那組值寫回 `[conventions]`、`profile` 記它的名稱）。動態子選單
//!   （`Commands::set_dynamic`），名稱不設助記符（`&` 寫成 `&&`）。
//! - 另存目前設定…：名稱對話框（和工作區的另存同一個元件）；同名時問要不要取代（主視窗的詢問框，同 Qt 版）；存好後目前的就是它。
//! - 管理…：清單＋套用、重新命名…、刪除、匯出…、匯入…、關閉。刪除與取代前的確認在對話框裡問（PV-431）。匯出只寫工作目錄（經沙箱）；
//!   匯入先驗證格式與大小上限（64 KiB），同名時逐個問。
//! - 辨識選項和桌面歌詞共用、只有全域值；改了之後下次開檔時照新的值（開檔重新讀設定檔）。

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use karastella_core::sandbox::ConfigDir;
use karastella_core::settings::edit::Change;
use karastella_core::settings::{Layer, Value, store};
use slint::{ModelRc, SharedString, VecModel};

pub const DEFAULT: &str = "default";
pub const NAME_MAX: usize = 64;
pub const COUNT_MAX: usize = 32;
/// 匯入檔的大小上限（和 Qt 版的綁定同一個）。
pub const IMPORT_MAX: u64 = 64 * 1024;
pub const MENU: &str = "menu.tools.conventions";
pub const IDS: [&str; 2] = ["tools.conventions.save", "tools.conventions.manage"];

/// 一個 Profile 的值（鍵 → 值；鍵是 `[conventions]` 的鍵名）。
pub type Values = BTreeMap<String, Value>;

fn tp(s: &str) -> String {
    crate::tc("Profiles", "", s)
}

fn tpf(s: &str, a: &[&str]) -> String {
    crate::tf("Profiles", s, a)
}

fn plain(s: &str) -> String {
    crate::studio_transform::plain(tp(s))
}

/// Profile 裡放的鍵：`[conventions]` 有預設值的鍵，除了 `profile`（Qt 版 `profile_keys`，照名稱排）。
#[must_use]
pub fn profile_keys() -> Vec<&'static str> {
    let mut keys: Vec<&'static str> = karastella_core::settings::defaults::defaults()
        .into_iter()
        .filter(|(t, k, _)| *t == "conventions" && *k != "profile")
        .map(|(_, k, _)| k)
        .collect();
    keys.sort_unstable();
    keys
}

fn default_of(key: &str) -> Option<Value> {
    karastella_core::settings::defaults::defaults()
        .into_iter()
        .find(|(t, k, _)| *t == "conventions" && *k == key)
        .map(|(_, _, v)| v)
}

/// 一層設定裡的 Profile（`default` 不在裡面）。
#[must_use]
pub fn profiles_of(layer: &Layer) -> BTreeMap<String, Values> {
    let mut out: BTreeMap<String, Values> = BTreeMap::new();
    for (k, v) in &layer.values {
        if let [t, p, name, key] = k.as_slice()
            && t == "conventions"
            && p == "profiles"
        {
            out.entry(name.clone())
                .or_default()
                .insert(key.clone(), v.clone());
        }
    }
    out
}

fn path(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| (*s).to_string()).collect()
}

/// 把一個 Profile 整個換成這些值（先拿掉整個表，再一個個寫）。
fn put_profile(name: &str, values: &Values) -> Vec<Change> {
    let mut ch = vec![Change {
        path: path(&["conventions", "profiles", name]),
        value: None,
    }];
    ch.extend(values.iter().map(|(k, v)| Change {
        path: path(&["conventions", "profiles", name, k]),
        value: Some(v.clone()),
    }));
    ch
}

/// TOML 的值（字串用 JSON 的寫法——和 TOML 的基本字串相容；布林、整數、字串陣列）。和 Qt 版 `toml_value` 同樣的寫法。
fn toml_value(v: &Value) -> String {
    match v {
        Value::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => f.to_string(),
        Value::Str(s) => serde_json::to_string(s).unwrap_or_default(),
        Value::List(l) => format!(
            "[{}]",
            l.iter().map(toml_value).collect::<Vec<_>>().join(", ")
        ),
        Value::Table(_) | Value::Other => "\"\"".to_string(),
    }
}

/// 匯出檔的內容：只含那一個表的 TOML（Qt 版 `profile_toml`）。
#[must_use]
pub fn profile_toml(name: &str, values: &Values) -> String {
    let mut lines = vec![format!(
        "[conventions.profiles.{}]",
        serde_json::to_string(name).unwrap_or_default()
    )];
    lines.extend(
        values
            .iter()
            .map(|(k, v)| format!("{k} = {}", toml_value(v))),
    );
    lines.join("\n") + "\n"
}

/// 選完／問完再接著做（PC 上當場呼叫；Android 等畫面回來才呼叫；design/tablet-adaptation §9 A-3）。
pub type Then<T> = Box<dyn FnOnce(T)>;
/// 詢問框（標題, 內容, 動作的按鈕, 回答後接著做：要不要）。
pub type Confirm = Rc<dyn Fn(&str, &str, &str, Then<bool>)>;
/// 匯出的位置（名稱, 工作目錄, 選完接著做：選的檔；取消是 None）。
pub type PickExport = Rc<dyn Fn(&str, &Path, Then<Option<PathBuf>>)>;

/// 宿主給的東西（主視窗接；單元測試用假的）。
#[derive(Clone)]
pub struct Host {
    pub config: Option<Rc<ConfigDir>>,
    /// 狀態列
    pub status: Rc<dyn Fn(&str)>,
    /// 工作目錄（沒設時 None）
    pub workdir: Rc<dyn Fn() -> Option<PathBuf>>,
    /// 主視窗的詢問框（另存時同名要不要取代；同 Qt 版）
    pub confirm: Confirm,
    pub pick_export: PickExport,
    /// 匯入的檔（選完接著做；取消是 None）
    pub pick_import: Rc<dyn Fn(Then<Option<PathBuf>>)>,
    /// 寫好設定檔之後（主視窗更新選單、選項對話框等）
    pub changed: Rc<dyn Fn()>,
}

/// 邏輯（不碰畫面；單元測試直接測它）。
pub struct Logic {
    pub host: Host,
}

/// 另存時名稱的結果。
#[derive(Debug, PartialEq, Eq)]
pub enum Saved {
    Done,
    /// 名稱不合、取消、寫不進去
    No,
}

impl Logic {
    fn say(&self, s: &str) {
        println!("慣例 Profile：{s}");
        (self.host.status)(s);
    }

    fn layer(&self) -> Option<Layer> {
        self.host.config.as_deref().map(|d| store::load(d).layer)
    }

    /// 設定檔裡的 Profile（`default` 不列）。
    #[must_use]
    pub fn profiles(&self) -> BTreeMap<String, Values> {
        self.layer().map(|l| profiles_of(&l)).unwrap_or_default()
    }

    /// `default` 在前，其他照名稱排。
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        std::iter::once(DEFAULT.to_string())
            .chain(self.profiles().into_keys())
            .collect()
    }

    /// 目前的 Profile（設定檔記的名稱找不到時 `default`）。
    #[must_use]
    pub fn current_name(&self) -> String {
        let Some(l) = self.layer() else {
            return DEFAULT.into();
        };
        match l.get(&["conventions", "profile"]) {
            Some(Value::Str(n)) if n == DEFAULT || profiles_of(&l).contains_key(n) => n.clone(),
            _ => DEFAULT.into(),
        }
    }

    /// `[conventions]` 目前的值（沒寫的鍵用內建預設）。
    #[must_use]
    pub fn current_values(&self) -> Values {
        let l = self.layer().unwrap_or_default();
        profile_keys()
            .into_iter()
            .filter_map(|k| {
                l.get(&["conventions", k])
                    .cloned()
                    .or_else(|| default_of(k))
                    .map(|v| (k.to_string(), v))
            })
            .collect()
    }

    /// 清單的字（「預設（內建）」「名稱（目前）」）。
    #[must_use]
    pub fn rows(&self) -> Vec<String> {
        let cur = self.current_name();
        self.names()
            .iter()
            .map(|n| {
                let label = if n == DEFAULT {
                    tp("預設（內建）")
                } else {
                    n.clone()
                };
                if *n == cur {
                    tpf("{0}（目前）", &[&label])
                } else {
                    label
                }
            })
            .collect()
    }

    /// 子選單最上面的清單（勾選目前的；名稱的 `&` 寫成 `&&`）。
    #[must_use]
    pub fn menu_items(&self) -> Vec<crate::DynItem> {
        if self.host.config.is_none() {
            return Vec::new();
        }
        let cur = self.current_name();
        self.names()
            .iter()
            .map(|n| crate::DynItem {
                title: if n == DEFAULT {
                    tp("預設（內建）")
                } else {
                    n.replace('&', "&&")
                }
                .into(),
                enabled: true,
                checkable: true,
                checked: *n == cur,
            })
            .collect()
    }

    fn write(&self, changes: &[Change], ok_text: &str) -> bool {
        let Some(d) = self.host.config.as_deref() else {
            return false;
        };
        if let Err(e) = store::save(d, changes) {
            self.say(&tpf("設定未能儲存（{0}）。", &[&e.diagnostic().code]));
            return false;
        }
        if !ok_text.is_empty() {
            self.say(ok_text);
        }
        (self.host.changed)();
        true
    }

    /// 名稱能不能用（不能時在狀態列寫原因）。`exists_ok`＝已經有的名稱不算在「最多 32 個」裡。
    pub fn check_name(&self, name: &str, exists_ok: bool) -> bool {
        if name.is_empty() {
            return false;
        }
        if name == DEFAULT {
            self.say(&tp("「default」是內建的 Profile，請使用其他名稱。"));
            return false;
        }
        if name.chars().count() > NAME_MAX {
            self.say(&tpf(
                "名稱過長（最多 {0} 個字）。",
                &[&NAME_MAX.to_string()],
            ));
            return false;
        }
        let have = self.profiles();
        if !exists_ok && !have.contains_key(name) && have.len() >= COUNT_MAX {
            self.say(&tpf(
                "Profile 最多 {0} 個，請先刪除不使用的 Profile。",
                &[&COUNT_MAX.to_string()],
            ));
            return false;
        }
        true
    }

    /// 能不能用這個名稱另存（沒有設定資料夾、名稱不合時寫原因、回 false）。
    pub fn can_save(&self, name: &str) -> bool {
        self.host.config.is_some() && self.check_name(name.trim(), false)
    }

    /// 另存目前設定（同名的照樣取代：要不要取代由呼叫的一方先問過）；存好後目前的 Profile 就是它。
    pub fn save_as(&self, name: &str) -> Saved {
        let name = name.trim();
        if !self.can_save(name) {
            return Saved::No;
        }
        let mut ch = put_profile(name, &self.current_values());
        ch.push(Change::set(
            &["conventions", "profile"],
            Value::Str(name.into()),
        ));
        if self.write(&ch, &tpf("已另存慣例 Profile「{0}」。", &[name])) {
            Saved::Done
        } else {
            Saved::No
        }
    }

    /// 套用：把那組值寫回 `[conventions]`；`default`＝拿掉這些鍵（回到內建預設）。
    pub fn apply(&self, name: &str) -> bool {
        let keys = profile_keys();
        let mut ch: Vec<Change> = if name == DEFAULT {
            keys.iter()
                .map(|k| Change::reset(&["conventions", k]))
                .collect()
        } else {
            let Some(values) = self.profiles().remove(name) else {
                return false;
            };
            keys.iter()
                .map(|k| Change {
                    path: path(&["conventions", k]),
                    value: values.get(*k).cloned(),
                })
                .collect()
        };
        ch.push(if name == DEFAULT {
            Change::reset(&["conventions", "profile"])
        } else {
            Change::set(&["conventions", "profile"], Value::Str(name.into()))
        });
        self.write(
            &ch,
            &tpf(
                "已套用慣例 Profile「{0}」：下次開檔或依慣例辨識時將依此設定。",
                &[name],
            ),
        )
    }

    /// 重新命名（新名稱已經有了時由呼叫的一方先問過要不要取代）。
    pub fn rename(&self, old: &str, new: &str) -> bool {
        let new = new.trim();
        if old == new || old == DEFAULT || !self.check_name(new, true) {
            return false;
        }
        let have = self.profiles();
        let Some(values) = have.get(old) else {
            return false;
        };
        let mut ch = put_profile(new, values);
        ch.push(Change::reset(&["conventions", "profiles", old]));
        if self.current_name() == old {
            ch.push(Change::set(
                &["conventions", "profile"],
                Value::Str(new.into()),
            ));
        }
        self.write(&ch, &tpf("已改名為「{0}」。", &[new]))
    }

    pub fn delete(&self, name: &str) -> bool {
        if name == DEFAULT {
            return false;
        }
        let mut ch = vec![Change::reset(&["conventions", "profiles", name])];
        if self.current_name() == name {
            ch.push(Change::reset(&["conventions", "profile"]));
        }
        self.write(&ch, &tpf("已刪除「{0}」。", &[name]))
    }

    /// 匯出：只含那一個表的 TOML，寫到工作目錄（經沙箱）。
    /// 匯出要寫進的工作目錄（沒設時寫原因、回 None）。
    pub fn export_dir(&self) -> Option<PathBuf> {
        let wd = (self.host.workdir)().filter(|w| w.is_dir());
        if wd.is_none() {
            self.say(&tp(
                "請先設定工作目錄（「檔案 ▸ 工作目錄 ▸ 變更…」）：匯出僅會寫入工作目錄。",
            ));
        }
        wd
    }

    /// 把一個 Profile 寫到工作目錄裡的 `path`（經沙箱）。寫不進去時寫原因、回 false。
    pub fn export_to(&self, name: &str, wd: &Path, path: &Path) -> bool {
        if name == DEFAULT {
            return false;
        }
        let text = profile_toml(name, &self.profiles().remove(name).unwrap_or_default());
        let policy = karastella_core::sandbox::Policy {
            config_dir: self.host.config.as_deref().map(|d| d.path().to_path_buf()),
            broad_confirmed: true,
            ..karastella_core::sandbox::Policy::default()
        };
        let written = karastella_core::sandbox::Sandbox::open(wd, &policy)
            .and_then(|sb| sb.write_atomic(path, text.as_bytes()).map(|_| ()));
        if let Err(e) = written {
            let mut args = BTreeMap::new();
            args.insert(
                "path".to_string(),
                karastella_core::diag::ArgValue::Str(path.display().to_string()),
            );
            self.say(&crate::codes::code_text(e.code, &args));
            return false;
        }
        let file = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.say(&tpf("已匯出到 {0}", &[&file]));
        true
    }

    /// 匯入的第一步（選好檔之後）：讀（唯讀、64 KiB 上限）、驗證；回檔裡的 Profile（照名稱排）。讀不到或沒有可用的時寫在狀態列、回 None。
    pub fn read_import_from(&self, path: &Path) -> Option<Vec<(String, Values)>> {
        let bytes = match karastella_core::sandbox::read_any(path, IMPORT_MAX) {
            Ok(b) => b,
            Err(e) => {
                self.say(&crate::codes::read_failure(&e, path).1);
                return None;
            }
        };
        let got = profiles_of(&karastella_core::settings::parse_global(&bytes).layer);
        if got.is_empty() {
            self.say(&tp("此檔案中沒有可用的慣例 Profile。"));
            return None;
        }
        Some(got.into_iter().collect())
    }

    /// 匯入一個（同名要不要取代由呼叫的一方先問過）。名稱不合時寫原因、回 false。
    pub fn import_one(&self, name: &str, values: &Values) -> bool {
        self.check_name(name, false) && self.write(&put_profile(name, values), "")
    }

    pub fn import_done(&self, done: &[String]) {
        if !done.is_empty() {
            self.say(&tpf("匯入了 {0} 個 Profile。", &[&done.len().to_string()]));
        }
    }
}

/// 對話框裡正在問的事（PV-431：清單下面出一塊說明＋兩個按鈕，預設是取消）。
enum Ask {
    Delete(String),
    Rename {
        old: String,
        new: String,
    },
    /// 匯入：第一個是正在問的那一個（同名），後面還沒處理
    Import {
        queue: Vec<(String, Values)>,
        done: Vec<String>,
    },
}

/// 名稱對話框在問什麼。
#[derive(Clone)]
enum Naming {
    Save,
    Rename(String),
}

/// 慣例 Profile（主視窗一個）：邏輯＋管理與名稱的對話框。
pub struct Profiles {
    /// 自己（選完／問完再接著做的接續拿它）
    me: std::rc::Weak<Profiles>,
    logic: Logic,
    manage: crate::StudioProfilesDialog,
    name_dlg: crate::StudioNameDialog,
    naming: RefCell<Option<Naming>>,
    ask: RefCell<Option<Ask>>,
    /// 設定檔上次看到的修改時間（選單清單照這個決定要不要重讀）
    seen: Cell<Option<Option<std::time::SystemTime>>>,
    /// 測試用：名稱對話框一出現就填這個並按確定
    pub auto_name: RefCell<Option<String>>,
}

impl std::ops::Deref for Profiles {
    type Target = Logic;
    fn deref(&self) -> &Logic {
        &self.logic
    }
}

impl Profiles {
    pub fn new(host: Host) -> Result<Rc<Profiles>, slint::PlatformError> {
        // 名稱對話框先建（出圖的軟體繪製只有一個視窗，後建的是管理對話框）
        let name_dlg = crate::StudioNameDialog::new()?;
        let manage = crate::StudioProfilesDialog::new()?;
        manage.set_text(crate::ProfilesText {
            title: tp("慣例 Profile 管理").into(),
            // 按鈕留著助記符（KButton 畫面拿掉「&」、Alt＋字母按得到）
            apply: tp("套用(&A)").into(),
            rename: tp("重新命名…(&N)").into(),
            remove: tp("刪除(&D)").into(),
            export_file: tp("匯出…(&E)").into(),
            import_file: tp("匯入…(&I)").into(),
            close: plain("關閉").into(),
        });
        manage.set_ask_no(crate::studio_transform::plain(crate::tc("Autosave", "", "取消")).into());
        name_dlg.set_label(tp("名稱：").into());
        name_dlg
            .set_ok_text(crate::studio_transform::plain(crate::tc("Options", "", "確定")).into());
        name_dlg.set_cancel_text(
            crate::studio_transform::plain(crate::tc("Options", "", "取消")).into(),
        );
        let p = Rc::new_cyclic(|me| Profiles {
            me: me.clone(),
            logic: Logic { host },
            manage,
            name_dlg,
            naming: RefCell::default(),
            ask: RefCell::default(),
            seen: Cell::new(None),
            auto_name: RefCell::default(),
        });
        macro_rules! on {
            ($obj:ident, $cb:ident, |$p:ident $(, $a:ident)*| $body:expr) => {{
                let x = Rc::downgrade(&p);
                p.$obj.$cb(move |$($a),*| {
                    if let Some($p) = x.upgrade() {
                        $body;
                    }
                });
            }};
        }
        on!(manage, on_pick, |p, i| p.pick(i));
        on!(manage, on_apply, |p| p.apply_chosen());
        on!(manage, on_rename, |p| p.ask_rename());
        on!(manage, on_remove, |p| p.ask_delete());
        on!(manage, on_export_file, |p| p.export_chosen());
        on!(manage, on_import_file, |p| p.import());
        on!(manage, on_closed, |p| p.close());
        on!(manage, on_ask_answer, |p, yes| p.answer(yes));
        crate::window_stack::on_close(&p.manage, {
            let x = Rc::downgrade(&p);
            move || {
                if let Some(p) = x.upgrade() {
                    *p.ask.borrow_mut() = None;
                    p.manage.set_asking(false);
                }
                slint::CloseRequestResponse::HideWindow
            }
        });
        on!(name_dlg, on_ok, |p| p.name_ok());
        on!(name_dlg, on_cancel, |p| {
            *p.naming.borrow_mut() = None;
            let _ = crate::window_stack::hide(&p.name_dlg);
        });
        Ok(p)
    }

    /// 設定檔改過（自己寫的或外面改的）時回 true；第一次也算。
    #[must_use]
    pub fn settings_changed(&self) -> bool {
        let now = self.host.config.as_deref().and_then(|d| {
            std::fs::metadata(d.path().join(karastella_core::settings::FILE_NAME))
                .and_then(|m| m.modified())
                .ok()
        });
        let changed = self.seen.get() != Some(now);
        self.seen.set(Some(now));
        changed
    }

    /// 子選單的第 j 項（清單）被按下：套用。
    pub fn menu_pick(&self, j: usize) {
        if let Some(n) = self.names().get(j) {
            self.apply(n);
        }
    }

    pub fn run(&self, id: &str) {
        match id {
            "tools.conventions.save" => self.ask_save(),
            "tools.conventions.manage" => self.show_manage(),
            _ => {}
        }
    }

    fn open_name(&self, naming: Naming, title: &str, value: &str) {
        *self.naming.borrow_mut() = Some(naming);
        self.name_dlg.set_window_title(title.into());
        self.name_dlg.set_value(value.into());
        let auto = self.auto_name.borrow().clone();
        if let Some(v) = auto {
            self.name_dlg.set_value(v.into());
            self.name_ok();
            return;
        }
        let _ = crate::window_stack::show(&self.name_dlg);
    }

    pub fn ask_save(&self) {
        if self.host.config.is_none() {
            return;
        }
        self.open_name(Naming::Save, &tp("另存慣例 Profile"), "");
    }

    fn name_ok(&self) {
        let value = self.name_dlg.get_value().trim().to_string();
        let naming = self.naming.borrow_mut().take();
        let _ = crate::window_stack::hide(&self.name_dlg);
        match naming {
            Some(Naming::Save) => {
                if !self.can_save(&value) {
                    return;
                }
                let me = self.me.clone();
                let name = value.clone();
                let go = move |yes: bool| {
                    if let Some(p) = me.upgrade()
                        && yes
                        && p.save_as(&name) == Saved::Done
                        && crate::window_stack::is_visible(&p.manage)
                    {
                        p.fill(Some(&name));
                    }
                };
                if self.profiles().contains_key(&value) {
                    (self.host.confirm)(
                        &tp("取代 Profile"),
                        &tpf("「{0}」已經存在。要取代嗎？", &[&value]),
                        &tp("取代(&R)"),
                        Box::new(go),
                    );
                } else {
                    go(true);
                }
            }
            Some(Naming::Rename(old)) => self.rename_to(&old, &value),
            None => {}
        }
    }

    pub fn show_manage(&self) {
        if self.host.config.is_none() {
            return;
        }
        *self.ask.borrow_mut() = None;
        self.manage.set_asking(false);
        self.fill(None);
        let _ = crate::window_stack::show(&self.manage);
    }

    /// 兩個對話框都收起來（出圖用）。
    pub fn hide_all(&self) {
        let _ = crate::window_stack::hide(&self.name_dlg);
        self.close();
    }

    fn close(&self) {
        *self.ask.borrow_mut() = None;
        self.manage.set_asking(false);
        let _ = crate::window_stack::hide(&self.manage);
    }

    /// 重填清單；`select`＝要選的名稱（沒給時選目前的）。
    fn fill(&self, select: Option<&str>) {
        let names = self.names();
        let want = select.map_or_else(|| self.current_name(), str::to_string);
        let rows: Vec<SharedString> = self.rows().into_iter().map(Into::into).collect();
        self.manage.set_rows(ModelRc::new(VecModel::from(rows)));
        let i = names.iter().position(|n| *n == want);
        self.manage
            .set_current(i.and_then(|i| i32::try_from(i).ok()).unwrap_or(-1));
        self.manage.set_builtin(i == Some(0));
    }

    fn pick(&self, i: i32) {
        if self.ask.borrow().is_some() {
            return;
        }
        let n = self.names().len();
        if usize::try_from(i).is_ok_and(|i| i < n) {
            self.manage.set_current(i);
            self.manage.set_builtin(i == 0);
        }
    }

    /// 清單選到的名稱。
    #[must_use]
    pub fn chosen(&self) -> Option<String> {
        usize::try_from(self.manage.get_current())
            .ok()
            .and_then(|i| self.names().get(i).cloned())
    }

    fn apply_chosen(&self) {
        if let Some(n) = self.chosen()
            && self.apply(&n)
        {
            self.fill(Some(&n));
        }
    }

    fn ask_rename(&self) {
        let Some(n) = self.chosen().filter(|n| n != DEFAULT) else {
            return;
        };
        self.open_name(Naming::Rename(n.clone()), &tp("重新命名"), &n);
    }

    fn rename_to(&self, old: &str, new: &str) {
        if old == new || !self.check_name(new, true) {
            return;
        }
        if self.profiles().contains_key(new) {
            self.start_ask(
                Ask::Rename {
                    old: old.into(),
                    new: new.into(),
                },
                &tpf("「{0}」已經存在。要取代嗎？", &[new]),
                &plain("取代 Profile"),
            );
            return;
        }
        if self.rename(old, new) {
            self.fill(Some(new));
        }
    }

    fn ask_delete(&self) {
        let Some(n) = self.chosen().filter(|n| n != DEFAULT) else {
            return;
        };
        let text = tpf("要刪除「{0}」嗎？", &[&n]);
        self.start_ask(Ask::Delete(n), &text, &tp("刪除(&D)"));
    }

    fn start_ask(&self, ask: Ask, text: &str, yes: &str) {
        *self.ask.borrow_mut() = Some(ask);
        self.manage.set_ask_text(text.into());
        self.manage.set_ask_yes(yes.into());
        self.manage.set_asking(true);
    }

    /// 對話框裡的確認被回答了（Esc＝取消）。
    pub fn answer(&self, yes: bool) {
        let ask = self.ask.borrow_mut().take();
        self.manage.set_asking(false);
        match ask {
            Some(Ask::Delete(n)) => {
                if yes && self.delete(&n) {
                    self.fill(None);
                }
            }
            Some(Ask::Rename { old, new }) => {
                if yes && self.rename(&old, &new) {
                    self.fill(Some(&new));
                }
            }
            Some(Ask::Import {
                mut queue,
                mut done,
            }) => {
                if !queue.is_empty() {
                    let (name, values) = queue.remove(0);
                    if yes && self.import_one_existing(&name, &values) {
                        done.push(name);
                    }
                }
                self.import_next(queue, done);
            }
            None => {}
        }
    }

    fn import_one_existing(&self, name: &str, values: &Values) -> bool {
        self.check_name(name, true) && self.write(&put_profile(name, values), "")
    }

    fn export_chosen(&self) {
        if let Some(n) = self.chosen().filter(|n| n != DEFAULT)
            && let Some(wd) = self.export_dir()
        {
            let me = self.me.clone();
            let wd2 = wd.clone();
            (self.host.pick_export)(
                &n.clone(),
                &wd,
                Box::new(move |path| {
                    if let (Some(path), Some(p)) = (path, me.upgrade()) {
                        p.export_to(&n, &wd2, &path);
                    }
                }),
            );
        }
    }

    fn import(&self) {
        if self.ask.borrow().is_some() {
            return;
        }
        let me = self.me.clone();
        (self.host.pick_import)(Box::new(move |path| {
            if let (Some(path), Some(p)) = (path, me.upgrade())
                && let Some(got) = p.read_import_from(&path)
            {
                p.import_next(got, Vec::new());
            }
        }));
    }

    /// 照順序匯入；同名的停下來在對話框裡問，回答後接著做（`answer`）。
    fn import_next(&self, mut queue: Vec<(String, Values)>, mut done: Vec<String>) {
        while !queue.is_empty() {
            let name = queue[0].0.clone();
            if self.profiles().contains_key(&name) {
                if !self.check_name(&name, true) {
                    queue.remove(0);
                    continue;
                }
                let text = tpf("「{0}」已經存在。要取代嗎？", &[&name]);
                self.start_ask(Ask::Import { queue, done }, &text, &plain("取代 Profile"));
                return;
            }
            let (name, values) = queue.remove(0);
            if self.import_one(&name, &values) {
                done.push(name);
            }
        }
        self.import_done(&done);
        if crate::window_stack::is_visible(&self.manage) {
            self.fill(done.first().map(String::as_str));
        }
    }

    /// 測試用：`profiles.pick:<名稱>`、`profiles.apply|rename:<新名稱>|delete|export|import`、
    /// `profiles.yes`、`profiles.no`、`profiles.dump`。
    pub fn test_command(&self, cmd: &str) -> bool {
        let Some(c) = cmd.strip_prefix("profiles.") else {
            return false;
        };
        if let Some(n) = c.strip_prefix("pick:") {
            if let Some(i) = self.names().iter().position(|x| x == n) {
                self.pick(i32::try_from(i).unwrap_or(-1));
            }
        } else if let Some(n) = c.strip_prefix("rename:") {
            if let Some(old) = self.chosen().filter(|x| x != DEFAULT) {
                *self.auto_name.borrow_mut() = Some(n.to_string());
                self.open_name(Naming::Rename(old), &tp("重新命名"), "");
                *self.auto_name.borrow_mut() = None;
            }
        } else {
            match c {
                "apply" => self.apply_chosen(),
                "delete" => self.ask_delete(),
                "export" => self.export_chosen(),
                "import" => self.import(),
                "yes" => self.answer(true),
                "no" => self.answer(false),
                "dump" => {}
                _ => return false,
            }
        }
        let rows: Vec<String> = self.rows();
        println!(
            "測試：Profile 目前 {}｜清單 {}｜選到 {}｜詢問 {}",
            self.current_name(),
            rows.join("、"),
            self.chosen().unwrap_or_default(),
            if self.manage.get_asking() {
                self.manage.get_ask_text().to_string()
            } else {
                "沒有".into()
            }
        );
        true
    }
}

/// ui-shots 用（做完的畫面和藍圖並排）：實際的管理對話框，樣本和藍圖同一份——內建的、目前的「三行一組的檔」、
/// 「字幕用」，選目前的。`asking`＝按了刪除之後。設定資料夾用 `dir`（呼叫的一方給工作區裡的位置；經核心的設定模組寫）。
pub fn shot_manage(dir: &Path, asking: bool) -> Option<Rc<Profiles>> {
    let cd = ConfigDir::open(dir, true).ok()?;
    let mut sample = Values::new();
    sample.insert("recognize_split".into(), Value::Bool(true));
    let mut ch = put_profile("三行一組的檔", &sample);
    sample.insert("recognize_split".into(), Value::Bool(false));
    ch.extend(put_profile("字幕用", &sample));
    ch.push(Change::set(
        &["conventions", "profile"],
        Value::Str("三行一組的檔".into()),
    ));
    store::save(&cd, &ch).ok()?;
    let p = Profiles::new(Host {
        config: Some(Rc::new(cd)),
        status: Rc::new(|_: &str| {}),
        workdir: Rc::new(|| None),
        confirm: Rc::new(|_: &str, _: &str, _: &str, then: Then<bool>| then(false)),
        pick_export: Rc::new(|_: &str, _: &Path, then: Then<Option<PathBuf>>| then(None)),
        pick_import: Rc::new(|then: Then<Option<PathBuf>>| then(None)),
        changed: Rc::new(|| {}),
    })
    .ok()?;
    p.show_manage();
    if asking {
        p.ask_delete();
    }
    Some(p)
}

#[cfg(test)]
#[allow(clippy::disallowed_methods, clippy::unwrap_used)]
mod tests {
    use super::*;

    /// 測試用的資料夾：工作區的 `target/test-tmp/`（只寫工作目錄）。
    fn temp(tag: &str) -> PathBuf {
        let d = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!(
                "kotonoha-profiles-{tag}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos())
            ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    struct Fake {
        logic: Logic,
        said: Rc<RefCell<Vec<String>>>,
        file: Rc<RefCell<Option<PathBuf>>>,
        wd: PathBuf,
    }

    fn fake(tag: &str, toml: &str) -> Fake {
        let base = temp(tag);
        let cfg = base.join("cfg");
        let wd = base.join("wd");
        std::fs::create_dir_all(&cfg).unwrap();
        std::fs::create_dir_all(&wd).unwrap();
        std::fs::write(cfg.join("karastella.toml"), toml).unwrap();
        let said = Rc::new(RefCell::new(Vec::new()));
        let file: Rc<RefCell<Option<PathBuf>>> = Rc::default();
        let (s, f1, f2, w) = (said.clone(), file.clone(), file.clone(), wd.clone());
        let host = Host {
            config: Some(Rc::new(ConfigDir::open(&cfg, false).unwrap())),
            status: Rc::new(move |t: &str| s.borrow_mut().push(t.to_string())),
            workdir: Rc::new(move || Some(w.clone())),
            // 要不要取代由畫面層問（Profiles::name_ok）；邏輯層用不到
            confirm: Rc::new(|_: &str, _: &str, _: &str, then: Then<bool>| then(true)),
            pick_export: Rc::new(move |_: &str, _: &Path, then: Then<Option<PathBuf>>| {
                then(f1.borrow().clone());
            }),
            pick_import: Rc::new(move |then: Then<Option<PathBuf>>| then(f2.borrow().clone())),
            changed: Rc::new(|| {}),
        };
        Fake {
            logic: Logic { host },
            said,
            file,
            wd,
        }
    }

    #[test]
    fn names_checks_and_rows() {
        let f = fake(
            "names",
            "[conventions]\nprofile = \"字幕用\"\n[conventions.profiles.\"字幕用\"]\nrecognize_split = false\n",
        );
        let l = &f.logic;
        assert_eq!(l.names(), vec!["default".to_string(), "字幕用".into()]);
        assert_eq!(l.current_name(), "字幕用");
        let rows = l.rows();
        assert_eq!(rows[0], "預設（內建）");
        assert_eq!(rows[1], "字幕用（目前）");
        // 名稱檢查三種
        assert!(!l.check_name("default", false));
        assert!(!l.check_name(&"長".repeat(65), false));
        assert!(l.check_name(&"長".repeat(64), false));
        let many: String = (0..32)
            .map(|i| format!("[conventions.profiles.p{i}]\nrecognize_split = true\n"))
            .collect();
        let g = fake("many", &many);
        assert!(!g.logic.check_name("新的", false));
        assert!(g.logic.check_name("p3", false));
        let said = g.said.borrow().join("｜");
        assert!(said.contains("32"), "{said}");
        // 選單：勾選目前的、& 寫成 &&
        let items = l.menu_items();
        assert_eq!(items.len(), 2);
        assert!(!items[0].checked && items[1].checked);
    }

    #[test]
    fn save_apply_rename_delete() {
        let f = fake("cycle", "[conventions]\nrecognize_split = false\n");
        let l = &f.logic;
        assert_eq!(l.save_as("三行一組"), Saved::Done);
        assert_eq!(l.current_name(), "三行一組");
        let p = l.profiles();
        assert_eq!(
            p["三行一組"].get("recognize_split"),
            Some(&Value::Bool(false))
        );
        // 沒寫的鍵存內建預設
        assert_eq!(
            p["三行一組"].get("recognize_info"),
            Some(&Value::Bool(true))
        );
        // 套用 default：拿掉 [conventions] 的鍵
        assert!(l.apply(DEFAULT));
        assert_eq!(l.current_name(), DEFAULT);
        assert_eq!(
            l.current_values().get("recognize_split"),
            Some(&Value::Bool(true))
        );
        // 套回
        assert!(l.apply("三行一組"));
        assert_eq!(
            l.current_values().get("recognize_split"),
            Some(&Value::Bool(false))
        );
        // 同名另存：名稱可以用（要不要取代由畫面層先問，見 Profiles::name_ok）
        assert!(l.can_save("三行一組"));
        assert!(l.profiles().contains_key("三行一組"));
        // 改名：目前的跟著改
        assert!(l.rename("三行一組", "字幕用"));
        assert_eq!(l.names(), vec!["default".to_string(), "字幕用".into()]);
        assert_eq!(l.current_name(), "字幕用");
        assert!(!l.rename(DEFAULT, "x"));
        // 刪掉目前的：回到 default
        assert!(l.delete("字幕用"));
        assert_eq!(l.names(), vec!["default".to_string()]);
        assert_eq!(l.current_name(), DEFAULT);
    }

    #[test]
    fn export_then_import() {
        let f = fake(
            "io",
            "[conventions.profiles.\"甲 & 乙\"]\nrecognize_split = false\nend_marker_words = [\"終\", \"おわり\"]\n",
        );
        let l = &f.logic;
        let out = f.wd.join("甲.toml");
        *f.file.borrow_mut() = Some(out.clone());
        assert!(l.export_to("甲 & 乙", &f.wd, &out));
        let text = std::fs::read_to_string(&out).unwrap();
        assert!(
            text.starts_with("[conventions.profiles.\"甲 & 乙\"]\n"),
            "{text}"
        );
        assert!(
            text.contains("end_marker_words = [\"終\", \"おわり\"]"),
            "{text}"
        );
        assert_eq!(l.menu_items()[1].title, "甲 && 乙");
        // 匯入到另一份設定：讀得回同樣的值
        let g = fake("io2", "");
        *g.file.borrow_mut() = Some(out.clone());
        let got = g.logic.read_import_from(&out).unwrap();
        assert_eq!(got.len(), 1);
        assert!(g.logic.import_one(&got[0].0, &got[0].1));
        assert_eq!(g.logic.profiles(), l.profiles());
        // 不是 Profile 的檔
        let bad = g.wd.join("bad.toml");
        std::fs::write(&bad, "[general]\nui_language = \"ja\"\n").unwrap();
        assert!(g.logic.read_import_from(&bad).is_none());
        assert!(g.said.borrow().last().unwrap().contains("沒有可用"));
    }
}
