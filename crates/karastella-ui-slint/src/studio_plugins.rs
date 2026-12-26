//! 工具 ▸ 擴充外掛…（Rust 版；Qt 版 `apps/karastella_studio/pluginsdlg.py`；design/dialogs §9、§11 D5、D6；
//! extension-and-abi §1、§2.6；settings §8.12；藍圖 `bp-plugins`）。
//!
//! - 清單照搜尋路徑掃描描述檔（核心的 `plugins::scan`，同 Qt 版、CLI），狀態照這次執行的執行環境（[`crate::ext`]）：
//!   可用（尚未使用）、已載入、本次暫停（可以「重試」）、拒絕載入、已停用、描述檔不符、重複而略過。停用清單與搜尋路徑
//!   改了，重新啟動後生效（Android：關掉編輯器再打開）。32 位元的 Android 不載入外掛，對話框下面寫明。
//! - 停用／啟用寫進 `[plugins] disabled`；搜尋路徑 `[plugins] search_paths`（最多 16 個；相對路徑以程式資料夾為準；
//!   不能和工作目錄互相包含，sandbox-paths §3.5）。新增前先提醒「只加你信任的」（PV-416：在對話框裡問，Qt 版是跳出的詢問框）。
//! - 右鍵：清單（D5）啟用／停用 ― 開啟所在資料夾 ― 複製資訊；搜尋路徑（D6）新增…／移除 ― 上移／下移。

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use karastella_core::plugins::{State, scan};
use karastella_core::sandbox::ConfigDir;
use karastella_core::settings::{Value, edit::Change, store};
use slint::{ModelRc, SharedString, VecModel};

/// 搜尋路徑最多幾個（settings §8.12）。
pub const MAX_PATHS: usize = 16;

/// 可以停用／啟用的狀態。
const TOGGLABLE: [&str; 5] = [
    "not_loaded",
    "loaded",
    "suspended",
    "load_failed",
    "disabled",
];

/// 選資料夾對話框記住位置用的 GUID（Qt 版 `PICK_GUID`）。
const PICK_GUID: u128 = 0x6B6F_746F_6E6F_6861_0002_0000_0000_0003;

/// 開對話框要的東西。
pub struct Host {
    /// 程式設定資料夾（沒有＝改了不會保留）
    pub config: Option<Rc<ConfigDir>>,
    /// 工作目錄（搜尋路徑不能和它互相包含）
    pub workdir: Option<PathBuf>,
    /// 程式資料夾（相對的搜尋路徑以它為準）
    pub program_dir: Option<PathBuf>,
}

/// 清單的一列（掃描結果）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Item {
    pub id: Option<String>,
    pub name: String,
    pub formats: String,
    pub version: String,
    /// `not_loaded`、`loaded`、`suspended`、`load_failed`、`disabled`、`rejected`、`duplicate`
    pub state: &'static str,
    pub reason: String,
    pub folder: PathBuf,
}

fn tp(s: &str) -> String {
    crate::tc("Plugins", "", s)
}

fn plain(s: &str) -> String {
    crate::studio_transform::plain(tp(s))
}

/// 狀態的字（Qt 版 `state_text`）。
#[must_use]
pub fn state_text(it: &Item) -> String {
    match it.state {
        "loaded" => tp("已載入"),
        "suspended" => tp("本次暫停（可重試）"),
        "load_failed" if it.reason == "api_mismatch" => tp("版本不符，拒絕載入"),
        "load_failed" => tp("模組不符，拒絕載入"),
        "disabled" => tp("已停用"),
        "rejected" => tp("描述檔不符，拒絕載入（{0}）").replace("{0}", &it.reason),
        "duplicate" => tp("重複而略過（使用的是 {0}）").replace("{0}", &it.reason),
        _ => tp("可用（尚未使用）"),
    }
}

/// 停用清單改了、還沒重新啟動時，狀態後面註明（Qt 版 `_state`）。
fn shown_state(it: &Item, disabled: &[String]) -> String {
    let text = state_text(it);
    let listed = it.id.as_ref().is_some_and(|id| disabled.contains(id));
    // 這次執行裡有沒有它：沒有的（剛啟用、剛加的搜尋路徑）要等重新啟動
    let running = it
        .id
        .as_deref()
        .is_some_and(|id| crate::ext::run_state(id).is_some());
    if cfg!(not(kt_plugins)) {
        text
    } else if listed && running {
        tp("{0}；重新啟動後停用").replace("{0}", &text)
    } else if !listed && !running && it.state == "not_loaded" {
        tp("{0}；重新啟動後啟用").replace("{0}", &tp("已停用"))
    } else {
        text
    }
}

/// 掃描結果 → 清單的列。
#[must_use]
pub fn items_of(found: &[karastella_core::plugins::Found]) -> Vec<Item> {
    found
        .iter()
        .map(|f| {
            let mut it = Item {
                folder: f.folder.clone(),
                ..Item::default()
            };
            match &f.state {
                State::Ready(d) | State::Disabled(d) => {
                    it.id = Some(d.id.clone());
                    it.name = if d.name.is_empty() {
                        d.id.clone()
                    } else {
                        d.name.clone()
                    };
                    it.version = d.version.clone();
                    it.formats = d
                        .formats
                        .iter()
                        .map(|fm| {
                            let how = match (fm.read, fm.write) {
                                (true, true) => tp("讀寫"),
                                (true, false) => tp("唯讀"),
                                _ => tp("僅寫入"),
                            };
                            tp("{0}（{1}）")
                                .replace("{0}", &fm.name)
                                .replace("{1}", &how)
                        })
                        .collect::<Vec<_>>()
                        .join(&tp("、"));
                    it.state = if matches!(f.state, State::Disabled(_)) {
                        "disabled"
                    } else {
                        "not_loaded"
                    };
                    // 這次執行的狀態；停用清單剛改、還沒重新啟動時，已經在用的照樣寫它的狀態
                    if let Some((state, why)) = crate::ext::run_state(&d.id) {
                        it.state = state;
                        it.reason = why.to_string();
                    }
                }
                State::Rejected(e) => {
                    it.name = f
                        .folder
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    it.state = "rejected";
                    it.reason = e.rule.to_string();
                }
                State::Duplicate { id, kept } => {
                    it.id = Some(id.clone());
                    it.name = id.clone();
                    it.state = "duplicate";
                    it.reason = kept.display().to_string();
                }
            }
            it
        })
        .collect()
}

/// 新增的搜尋路徑能不能用；不行時回說明（Qt 版 `check_path`）。
#[must_use]
pub fn check_path(folder: &Path, existing: &[String], workdir: Option<&Path>) -> Option<String> {
    if !folder.is_absolute() {
        return Some(tp("請選擇完整的資料夾路徑。"));
    }
    if existing.iter().any(|x| Path::new(x) == folder) {
        return Some(tp("這個資料夾已在清單中。"));
    }
    let contains = |a: &Path, b: &Path| norm(b).starts_with(norm(a));
    if let Some(wd) = workdir
        && (contains(wd, folder) || contains(folder, wd))
    {
        return Some(tp(
            "外掛的搜尋路徑不得與工作目錄互相包含，請選擇其他資料夾。",
        ));
    }
    None
}

/// 比較用的路徑：還不存在的部分接在最近一層存在的上層（解開 `..`、連結、大小寫）後面。
fn norm(p: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut cur = p;
    loop {
        if let Ok(c) = cur.canonicalize() {
            return rest.iter().rev().fold(c, |acc, x| acc.join(x));
        }
        match (cur.parent(), cur.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                cur = parent;
            }
            _ => return p.to_path_buf(),
        }
    }
}

/// 開著的對話框。
pub struct Dialog {
    pub dlg: crate::StudioPluginsDialog,
    /// 自己（選完資料夾再接著做的接續拿它）
    me: std::rc::Weak<Dialog>,
    host: Host,
    items: RefCell<Vec<Item>>,
}

impl Host {
    fn list_setting(&self, key: &str, default: &[&str]) -> Vec<String> {
        let layer = self.config.as_deref().map(|d| store::load(d).layer);
        match layer.as_ref().and_then(|l| l.get(&["plugins", key])) {
            Some(Value::List(v)) => v
                .iter()
                .filter_map(|x| match x {
                    Value::Str(s) => Some(s.clone()),
                    _ => None,
                })
                .collect(),
            _ => default.iter().map(|s| (*s).to_string()).collect(),
        }
    }

    /// 停用的外掛 id。
    #[must_use]
    pub fn disabled(&self) -> Vec<String> {
        self.list_setting("disabled", &[])
    }

    /// 搜尋路徑（設定裡的寫法）。
    #[must_use]
    pub fn paths(&self) -> Vec<String> {
        self.list_setting("search_paths", &["extensions"])
    }

    fn resolve(&self, p: &str) -> Option<PathBuf> {
        let q = PathBuf::from(p);
        if q.is_absolute() {
            Some(q)
        } else {
            self.program_dir.as_ref().map(|d| d.join(q))
        }
    }

    /// 照搜尋路徑找到的外掛（選項「外掛」頁也列）。
    #[must_use]
    pub fn found(&self) -> Vec<Item> {
        let roots: Vec<PathBuf> = self
            .paths()
            .iter()
            .filter_map(|p| self.resolve(p))
            .collect();
        items_of(&scan(&roots, &self.disabled()).found)
    }
}

impl Dialog {
    /// 停用的外掛 id。
    #[must_use]
    pub fn disabled(&self) -> Vec<String> {
        self.host.disabled()
    }

    /// 搜尋路徑（設定裡的寫法）。
    #[must_use]
    pub fn paths(&self) -> Vec<String> {
        self.host.paths()
    }

    fn texts(&self, toggle_disables: bool) -> crate::PluginsText {
        crate::PluginsText {
            title: plain("擴充外掛").into(),
            // 兩個清單前面的標籤留著助記符：Alt＋字母把焦點移到清單（KBuddy，PV-502）
            list: tp("外掛(&G)：").into(),
            h_name: plain("名稱").into(),
            h_formats: plain("格式").into(),
            h_version: plain("版本").into(),
            h_state: plain("狀態").into(),
            h_folder: plain("所在位置").into(),
            // 按鈕留著助記符（KButton 畫面拿掉「&」、Alt＋字母按得到）；標籤、表頭拿掉
            toggle: tp(if toggle_disables {
                "停用(&S)"
            } else {
                "啟用(&S)"
            })
            .into(),
            retry: tp("重試(&T)").into(),
            open: tp("開啟所在資料夾(&O)").into(),
            paths: tp("搜尋路徑(&P)（排在前面的優先；相對路徑以程式資料夾為基準）：").into(),
            add: tp("新增…(&A)").into(),
            remove: tp("移除(&R)").into(),
            up: tp("上移(&U)").into(),
            down: tp("下移(&D)").into(),
            close: plain("關閉").into(),
            copy: tp("複製資訊(&C)").into(),
        }
    }

    /// 重新掃描並填清單（選的列盡量留著）。
    pub fn fill(&self) {
        let disabled = self.disabled();
        let paths = self.paths();
        let items = self.host.found();
        let rows: Vec<crate::PluginRow> = items
            .iter()
            .map(|it| crate::PluginRow {
                name: it.name.clone().into(),
                formats: it.formats.clone().into(),
                version: it.version.clone().into(),
                state: shown_state(it, &disabled).into(),
                folder: it.folder.display().to_string().into(),
            })
            .collect();
        let n = rows.len();
        self.dlg.set_rows(ModelRc::new(VecModel::from(rows)));
        let cur = self.dlg.get_current();
        self.dlg.set_current(if n == 0 {
            -1
        } else {
            cur.clamp(0, i32::try_from(n).unwrap_or(i32::MAX) - 1)
        });
        *self.items.borrow_mut() = items;
        let pm: Vec<SharedString> = paths.iter().map(|p| p.as_str().into()).collect();
        let pn = pm.len();
        self.dlg.set_paths(ModelRc::new(VecModel::from(pm)));
        let pc = self.dlg.get_path_current();
        self.dlg.set_path_current(if pn == 0 {
            -1
        } else {
            pc.min(i32::try_from(pn).unwrap_or(i32::MAX) - 1)
        });
        self.dlg.set_add_enabled(pn < MAX_PATHS);
        self.sync();
    }

    fn current(&self) -> Option<Item> {
        let i = usize::try_from(self.dlg.get_current()).ok()?;
        self.items.borrow().get(i).cloned()
    }

    /// 按鈕的狀態與「停用／啟用」的字。
    pub fn sync(&self) {
        let cur = self.current();
        let togglable = cur.as_ref().is_some_and(|it| TOGGLABLE.contains(&it.state));
        let disabled = self.disabled();
        let disables = cur
            .as_ref()
            .is_some_and(|it| it.id.as_ref().is_some_and(|id| !disabled.contains(id)));
        self.dlg.set_toggle_enabled(togglable);
        self.dlg
            .set_retry_enabled(cur.is_some_and(|it| it.state == "suspended"));
        self.dlg.set_text(self.texts(disables || !togglable));
    }

    fn say(&self, s: &str) {
        self.dlg.set_note(s.into());
    }

    fn save(&self, key: &str, list: &[String]) -> bool {
        let Some(cd) = self.host.config.as_deref() else {
            self.say(&tp("找不到程式設定資料夾：變更的設定不會保留。"));
            return false;
        };
        let ch = Change::set(
            &["plugins", key],
            Value::List(list.iter().map(|s| Value::Str(s.clone())).collect()),
        );
        match store::save(cd, &[ch]) {
            Ok(()) => true,
            Err(e) => {
                self.say(&tp("設定未能儲存（{0}）。").replace("{0}", &format!("{e:?}")));
                false
            }
        }
    }

    /// 停用／啟用目前的外掛。
    pub fn toggle(&self) {
        let Some(it) = self.current() else { return };
        let Some(id) = it.id.clone() else { return };
        if !TOGGLABLE.contains(&it.state) {
            return;
        }
        let mut list = self.disabled();
        if let Some(k) = list.iter().position(|x| *x == id) {
            list.remove(k);
        } else {
            list.push(id);
        }
        if self.save("disabled", &list) {
            self.say(&tp("已變更停用清單，重新啟動 Studio 後生效。"));
        }
        self.fill();
    }

    /// 「重試」：解除這次的暫停。
    pub fn retry(&self) {
        let Some(it) = self.current().filter(|it| it.state == "suspended") else {
            return;
        };
        if it.id.as_deref().is_some_and(crate::ext::resume) {
            self.say(&tp("已解除「{0}」的暫停，下次使用時會再試一次。").replace("{0}", &it.name));
        }
        self.fill();
    }

    /// 開啟目前外掛所在的資料夾。
    pub fn open_folder(&self) {
        let Some(it) = self.current() else { return };
        println!("外掛：開資料夾 {}", it.folder.display());
        #[cfg(windows)]
        let _ = crate::shell::open_folder(&it.folder);
    }

    /// 複製目前外掛的資訊（名稱、id、版本、格式、狀態、所在位置）。
    #[must_use]
    pub fn info_text(&self) -> Option<String> {
        let it = self.current()?;
        let mut v = vec![it.name.clone()];
        if let Some(id) = &it.id {
            v.push(format!("id: {id}"));
        }
        if !it.version.is_empty() {
            v.push(format!("{}: {}", tp("版本"), it.version));
        }
        if !it.formats.is_empty() {
            v.push(format!("{}: {}", tp("格式"), it.formats));
        }
        v.push(format!("{}: {}", tp("狀態"), state_text(&it)));
        v.push(format!("{}: {}", tp("所在位置"), it.folder.display()));
        Some(v.join("\n"))
    }

    fn copy_info(&self) {
        if let Some(t) = self.info_text() {
            let _ = crate::shell::set_clipboard_text(&t);
            println!("外掛：複製資訊（{} 字）", t.chars().count());
        }
    }

    /// 新增搜尋路徑：先提醒（在對話框裡問），答「繼續」才選資料夾。
    pub fn ask_add(&self) {
        if self.paths().len() >= MAX_PATHS {
            self.say(&tp("搜尋路徑最多 {0} 個。").replace("{0}", &MAX_PATHS.to_string()));
            return;
        }
        self.dlg.set_ask_text(
            tp("外掛在沒有任何權限的環境中執行，但歌詞內容由外掛轉換，請僅加入您信任的外掛。要繼續嗎？").into(),
        );
        self.dlg.set_ask_yes(
            crate::studio_transform::plain(crate::tc("LineOps", "", "繼續(&A)")).into(),
        );
        self.dlg.set_ask_no(plain("取消").into());
        self.dlg.set_asking(true);
    }

    /// 選好的資料夾加進搜尋路徑（檢查不過就說明、不加）。
    pub fn add_folder(&self, folder: &Path) {
        let mut paths = self.paths();
        if let Some(why) = check_path(folder, &paths, self.host.workdir.as_deref()) {
            self.say(&why);
            return;
        }
        paths.push(folder.display().to_string());
        if self.save("search_paths", &paths) {
            self.dlg
                .set_path_current(i32::try_from(paths.len()).unwrap_or(i32::MAX) - 1);
            self.say(&tp("已變更搜尋路徑，重新啟動 Studio 後生效。"));
        }
        self.fill();
    }

    fn answer(&self, yes: bool) {
        self.dlg.set_asking(false);
        if !yes {
            return;
        }
        // 選完再接著做（design/tablet-adaptation §9 A-3）；PC 上當場選、當場加
        let me = self.me.clone();
        crate::shell::pick_folder_then(
            0,
            &karastella_shell::Common {
                title: Some(tp("新增外掛的搜尋路徑")),
                client_guid: Some(PICK_GUID),
                ..Default::default()
            },
            move |picked| {
                if let (Some(p), Some(d)) = (picked, me.upgrade()) {
                    d.add_folder(&p);
                }
            },
        );
    }

    /// 移除目前的搜尋路徑。
    pub fn remove_path(&self) {
        let Ok(row) = usize::try_from(self.dlg.get_path_current()) else {
            return;
        };
        let mut paths = self.paths();
        if row >= paths.len() {
            return;
        }
        paths.remove(row);
        if self.save("search_paths", &paths) {
            self.say(&tp("已變更搜尋路徑，重新啟動 Studio 後生效。"));
        }
        self.fill();
    }

    /// 上移（-1）／下移（+1）目前的搜尋路徑。
    pub fn move_path(&self, step: i32) {
        let Ok(row) = usize::try_from(self.dlg.get_path_current()) else {
            return;
        };
        let mut paths = self.paths();
        let Some(to) = row.checked_add_signed(step as isize) else {
            return;
        };
        if row >= paths.len() || to >= paths.len() {
            return;
        }
        paths.swap(row, to);
        if self.save("search_paths", &paths) {
            self.dlg
                .set_path_current(i32::try_from(to).unwrap_or(i32::MAX));
        }
        self.fill();
    }
}

/// 打開「擴充外掛」對話框。
pub fn open(host: Host) -> Option<Rc<Dialog>> {
    let dlg = crate::StudioPluginsDialog::new().ok()?;
    let d = Rc::new_cyclic(|me| Dialog {
        dlg,
        me: me.clone(),
        host,
        items: RefCell::new(Vec::new()),
    });
    #[cfg(not(kt_plugins))]
    d.dlg.set_runtime_note(
        tp("此裝置使用 32 位元的系統，無法載入擴充外掛。請在電腦上開啟或匯出外掛提供的格式。")
            .into(),
    );
    d.fill();
    let w = Rc::downgrade(&d);
    let on = move |f: &dyn Fn(&Dialog)| {
        if let Some(d) = w.upgrade() {
            f(&d);
        }
    };
    let on = Rc::new(on);
    {
        let on = on.clone();
        d.dlg.on_pick(move |i| {
            on(&|d| {
                d.dlg.set_current(i);
                d.sync();
            });
        });
    }
    {
        let on = on.clone();
        d.dlg
            .on_pick_path(move |i| on(&|d| d.dlg.set_path_current(i)));
    }
    {
        let on = on.clone();
        d.dlg.on_toggle(move || on(&|d| d.toggle()));
    }
    {
        let on = on.clone();
        d.dlg.on_retry(move || on(&|d| d.retry()));
    }
    {
        let on = on.clone();
        d.dlg.on_open_folder(move || on(&|d| d.open_folder()));
    }
    {
        let on = on.clone();
        d.dlg.on_copy_info(move || on(&|d| d.copy_info()));
    }
    {
        let on = on.clone();
        d.dlg.on_add_path(move || on(&|d| d.ask_add()));
    }
    {
        let on = on.clone();
        d.dlg.on_ask_answer(move |yes| on(&|d| d.answer(yes)));
    }
    {
        let on = on.clone();
        d.dlg.on_remove_path(move || on(&|d| d.remove_path()));
    }
    {
        let on = on.clone();
        d.dlg.on_move_path(move |s| on(&|d| d.move_path(s)));
    }
    {
        let on = on.clone();
        d.dlg.on_closed(move || {
            on(&|d| {
                let _ = crate::window_stack::hide(&d.dlg);
            });
        });
    }
    crate::window_stack::show(&d.dlg).ok()?;
    Some(d)
}

// 測試只清自己在 target/test-tmp 底下建的資料夾（和 studio_batch、studio_shortcuts 的測試同一個做法）
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::disallowed_methods)]
mod tests {
    use super::*;

    fn plugin(dir: &Path, id: &str) {
        // 描述檔照 examples/plugin-rust/karastella-plugin.toml 的寫法；資料夾名稱要和 id 相同
        let d = dir.join(id);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("karastella-plugin.toml"),
            format!(
                "descriptor_version = 1\nid = \"{id}\"\nname = \"Sample {id}\"\nversion = \"0.1.0\"\napi_version = 1\nlicense = \"MIT-0\"\nmodule = \"m.wasm\"\n\n[[formats]]\nid = \"f\"\nname = \"Sample format\"\nextensions = [\"smp\"]\nread = true\nwrite = false\nroundtrip = \"lossy\"\n"
            ),
        )
        .unwrap();
        std::fs::write(d.join("m.wasm"), b"\0asm\x01\0\0\0").unwrap();
    }

    #[test]
    fn scanned_plugins_become_rows_with_states() {
        let tmp = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!("studio-plugins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        plugin(&tmp, "alpha");
        plugin(&tmp, "beta");
        std::fs::create_dir_all(tmp.join("bad")).unwrap();
        let s = scan(std::slice::from_ref(&tmp), &["beta".to_string()]);
        let items = items_of(&s.found);
        let by = |id: &str| items.iter().find(|i| i.id.as_deref() == Some(id)).cloned();
        let a = by("alpha").unwrap_or_else(|| panic!("{items:?} {:?}", s.diagnostics));
        assert_eq!(a.state, "not_loaded");
        assert!(a.formats.contains("Sample format"), "{}", a.formats);
        assert_eq!(by("beta").expect("beta").state, "disabled");
        assert!(items.iter().any(|i| i.state == "rejected"), "{items:?}");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn search_paths_must_be_absolute_new_and_apart_from_the_workdir() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/test-tmp");
        let wd = base.join("kotonoha-wd-check");
        assert!(check_path(Path::new("rel"), &[], None).is_some());
        let other = base.join("kotonoha-other");
        assert!(check_path(&other, &[], Some(&wd)).is_none());
        assert!(check_path(&other, &[other.display().to_string()], Some(&wd)).is_some());
        assert!(check_path(&wd.join("plugins"), &[], Some(&wd)).is_some());
        assert!(check_path(&base, &[], Some(&wd)).is_some());
    }
}
