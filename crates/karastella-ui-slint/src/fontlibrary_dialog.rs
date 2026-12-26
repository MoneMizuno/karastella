//! 字型管理庫的對話框（docs/design/font-library.md §3；樣稿 `bp-font-library`；Qt 版 `apps/karastella_qt/fontlib_dialog.py`）。
//!
//! - 上面：搜尋、來源、文字系統、只看使用中。左邊清單（一列一份字型家族），右邊預覽（目前的掃光配色、可以切字重）。
//! - 下面：加入字型…、開啟資料夾、停用／啟用、改用這一份、重新掃描。「額外資料夾」分頁：加入、移除、上移、下移。
//! - 停用、改用、額外資料夾馬上存進設定檔並套用（[`crate::fontlibrary`]）；「加入字型…」複製進使用者字型資料夾再重新掃描。

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use karastella_core::fontlib::{AddError, add_font};
use karastella_core::fontrows::{Choice, MAX_EXTRA_DIRS, Row, SOURCES, State, plain_path};
use karastella_core::sandbox::ConfigDir;
use karastella_core::settings::{Layer, Value, edit::Change, store};
use slint::{ModelRc, SharedString, VecModel};

use crate::fontlibrary as lib;

/// 選檔對話框各自記住上次的位置（Qt 版 `ADD_GUID`、`EXTRA_GUID`）。
const ADD_GUID: u128 = 0x6B6F_746F_6E6F_6861_0010_0000_0000_0003;
const EXTRA_GUID: u128 = 0x6B6F_746F_6E6F_6861_0010_0000_0000_0004;
/// 一個檔的上限（只拿來寫說明；核心照同一個值略過）。
const MAX_FILE_MB: u64 = karastella_core::fontlib::MAX_FILE_BYTES / (1024 * 1024);
/// 文字系統的代號（篩選下拉「全部」之後的順序）。
const SCRIPTS: [&str; 5] = ["ja", "zh-Hant", "zh-Hans", "ko", "latin"];

fn t(s: &str) -> String {
    crate::tc("FontLibrary", "", s)
}

fn source_name(s: &str) -> String {
    match s {
        "skin" => t("樣式包"),
        "user" => t("您的資料夾"),
        "extra" => t("額外資料夾"),
        "program" => t("程式附的"),
        _ => t("系統"),
    }
}

fn script_name(code: &str) -> String {
    match code {
        "ja" => t("日文"),
        "zh-Hant" => t("繁體中文"),
        "zh-Hans" => t("簡體中文"),
        "ko" => t("韓文"),
        _ => t("拉丁字母"),
    }
}

/// 「文字系統」欄：短名，中文繁簡合成一個。
fn scripts_text(r: &Row) -> String {
    let zh = r.scripts.iter().any(|s| s.starts_with("zh"));
    let v: Vec<String> = [
        (r.scripts.contains("ja"), "日"),
        (zh, "中"),
        (r.scripts.contains("ko"), "韓"),
        (r.scripts.contains("latin"), "拉丁"),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, s)| t(s))
    .collect();
    if v.is_empty() {
        "—".into()
    } else {
        v.join("・")
    }
}

/// 可變字型寫範圍（400–900），固定字重一個一個列。
fn weights_text(r: &Row) -> String {
    match r.weights.as_slice() {
        [] => "–".into(),
        [lo, .., hi] if r.variable => format!("{lo}–{hi}"),
        w => w.iter().map(u16::to_string).collect::<Vec<_>>().join("・"),
    }
}

fn state_text(r: &Row) -> String {
    match &r.state {
        State::Idle => String::new(),
        State::Active(used) => t("使用中（{0}）").replace(
            "{0}",
            &used
                .iter()
                .map(|c| script_name(c))
                .collect::<Vec<_>>()
                .join("、"),
        ),
        State::Shadowed(by) => t("已被「{0}」覆蓋").replace("{0}", &source_name(by)),
        State::Disabled => t("已停用"),
        State::TooLarge => t("略過：超過 {0} MB").replace("{0}", &MAX_FILE_MB.to_string()),
        State::OverLimit => t("略過：超過上限"),
        State::Unreadable => t("無法讀取（略過）"),
        State::Unsupported => t("不支援的格式"),
        State::Missing => t("找不到"),
    }
}

/// 預覽的字重按鈕：固定字重全列；可變字型列範圍裡的 400、500、900。
fn weight_choices(r: &Row) -> Vec<u16> {
    if let ([lo, .., hi], true) = (r.weights.as_slice(), r.variable) {
        let v: Vec<u16> = [400, 500, 900]
            .into_iter()
            .filter(|w| (lo..=hi).contains(&w))
            .collect();
        if !v.is_empty() {
            return v;
        }
    }
    r.weights.clone()
}

/// 樣本句（合成的，不是歌詞）：（讀音, 主行, 第二行），照字型涵蓋的文字挑。
fn sample(r: &Row) -> (&'static str, &'static str, &'static str) {
    if r.scripts.contains("ja") || r.scripts.is_empty() {
        ("ほしぞら　うた　とも", "星空に歌が灯る", "小さな声で")
    } else if r.scripts.iter().any(|s| s.starts_with("zh")) {
        ("", "星空亮起歌聲", "小小的聲音裡")
    } else if r.scripts.contains("ko") {
        ("", "별이 뜬 밤에 노래가", "작은 목소리로")
    } else {
        ("", "Starlit song", "In a tiny voice")
    }
}

/// 篩選：搜尋的字、來源、文字系統、只看使用中。
fn passes(r: &Row, query: &str, source: Option<&str>, script: Option<&str>, active: bool) -> bool {
    r.matches(query)
        && source.is_none_or(|s| r.source == s)
        && script.is_none_or(|s| r.scripts.contains(s))
        && (!active || matches!(r.state, State::Active(_)))
}

fn add_failure(e: &AddError) -> String {
    match e {
        AddError::Rejected("too_large") => {
            t("略過：超過 {0} MB").replace("{0}", &MAX_FILE_MB.to_string())
        }
        AddError::Rejected("too_many") => t("略過：超過上限"),
        AddError::Rejected("unsupported") => t("不支援的格式"),
        _ => t("無法讀取（略過）"),
    }
}

/// 開對話框要的東西。
pub struct Host {
    /// 設定資料夾
    pub dir: PathBuf,
    /// 目前的設定（含還沒存的草稿）：掃光配色、「使用中」照它
    pub layer: Box<dyn Fn() -> Layer>,
    /// 字型變了（字型選單要重列）
    pub changed: Box<dyn Fn()>,
}

pub struct Dialog {
    pub dlg: crate::FontLibraryDialog,
    me: std::rc::Weak<Dialog>,
    host: Host,
    lang: &'static str,
    rows: RefCell<Vec<Row>>,
    /// 畫面上這幾列在 `rows` 的位置
    shown: RefCell<Vec<usize>>,
}

impl Dialog {
    fn choice(&self) -> Choice {
        let layer = ConfigDir::open(&self.host.dir, false)
            .ok()
            .map(|d| store::load(&d).layer);
        Choice::from_layer(layer.as_ref())
    }

    /// 目前的字型表各文字系統排第一、真的有的那一個。
    fn usage(&self) -> BTreeMap<String, Vec<String>> {
        use karastella_core::fontrun::Font;
        let look = crate::look_for(Some(&(self.host.layer)()));
        let table = karastella_view::fonts::FontTable::with_style(
            &look.script_font_map,
            &crate::installed_families(),
            crate::PLATFORM,
            look.font_style,
        );
        let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for f in [Font::Ja, Font::ZhHant, Font::ZhHans, Font::Ko, Font::Latin] {
            if let Some(first) = table.families(f).first() {
                out.entry(first.clone())
                    .or_default()
                    .push(karastella_view::fonts::code(f).to_string());
            }
        }
        out
    }

    /// 重新列出（掃描完、設定改了）。
    pub fn refresh(&self) {
        *self.rows.borrow_mut() = lib::list(&self.usage());
        self.fill();
        self.fill_dirs();
    }

    fn set_note(&self, scanning: bool) {
        let dir = lib::user_dir().map_or_else(|| "—".to_string(), |d| plain_path(&d));
        let mut text = t(
            "使用者字型資料夾：{0}。「加入字型…」會將您選取的檔案複製至此；程式不會修改或刪除資料夾中的檔案。",
        )
        .replace("{0}", &dir);
        if scanning {
            text = format!("{}　{text}", t("掃描中…"));
        }
        self.dlg.set_note(text.into());
    }

    /// 照篩選填清單；選的那一份盡量留著。
    pub fn fill(&self) {
        let keep = self.current().map(|r| (r.family, r.source));
        let pick = |i: i32, all: &[&'static str]| -> Option<&'static str> {
            usize::try_from(i - 1)
                .ok()
                .and_then(|k| all.get(k))
                .copied()
        };
        let source = pick(self.dlg.get_source_index(), &SOURCES);
        let script = pick(self.dlg.get_script_index(), &SCRIPTS);
        let query = self.dlg.get_query();
        let active = self.dlg.get_active_only();
        let installed = crate::installed_families();
        let rows = self.rows.borrow();
        let shown: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter(|(_, r)| passes(r, &query, source, script, active))
            .map(|(i, _)| i)
            .collect();
        let model: Vec<crate::FontLibRow> = shown
            .iter()
            .map(|&i| {
                let r = &rows[i];
                crate::FontLibRow {
                    family: r.display(self.lang).into(),
                    face: if r.usable() && installed.contains(&r.family) {
                        r.family.as_str().into()
                    } else {
                        SharedString::new()
                    },
                    source: source_name(&r.source).into(),
                    weights: weights_text(r).into(),
                    scripts: scripts_text(r).into(),
                    state: state_text(r).into(),
                    tone: match r.state {
                        State::Idle => 0,
                        State::Active(_) => 1,
                        State::Unreadable => 3,
                        _ => 2,
                    },
                }
            })
            .collect();
        let at = keep
            .and_then(|(f, s)| {
                shown
                    .iter()
                    .position(|&i| rows[i].family == f && rows[i].source == s)
            })
            .unwrap_or(0);
        let empty = shown.is_empty();
        drop(rows);
        *self.shown.borrow_mut() = shown;
        self.dlg.set_rows(ModelRc::new(VecModel::from(model)));
        self.dlg.set_current(if empty {
            -1
        } else {
            i32::try_from(at).unwrap_or(0)
        });
        self.sync();
    }

    fn current(&self) -> Option<Row> {
        let i = usize::try_from(self.dlg.get_current()).ok()?;
        let k = *self.shown.borrow().get(i)?;
        self.rows.borrow().get(k).cloned()
    }

    /// 選的列變了：按鈕、預覽。
    fn sync(&self) {
        let cur = self.current();
        let usable = cur.as_ref().is_some_and(Row::usable);
        self.dlg.set_can_disable(usable);
        self.dlg.set_can_prefer(
            cur.as_ref()
                .is_some_and(|r| matches!(r.state, State::Shadowed(_))),
        );
        self.dlg
            .set_can_reveal(cur.as_ref().is_some_and(|r| !r.paths.is_empty()));
        self.dlg.set_text(texts(
            cur.as_ref().is_some_and(|r| r.state == State::Disabled),
        ));
        let Some(r) = cur.filter(Row::usable) else {
            self.dlg.set_face("".into());
            self.dlg.set_weights(ModelRc::default());
            return;
        };
        if r.source != "system" {
            lib::ensure(&r.family);
        }
        let weights = weight_choices(&r);
        let w = if weights.contains(&400) {
            400
        } else {
            weights.first().copied().unwrap_or(400)
        };
        let (ruby, line1, line2) = sample(&r);
        self.dlg.set_ruby(ruby.into());
        self.dlg.set_line1(line1.into());
        self.dlg.set_line2(line2.into());
        self.dlg.set_weight(i32::from(w));
        self.dlg.set_weights(ModelRc::new(VecModel::from(
            weights.into_iter().map(i32::from).collect::<Vec<_>>(),
        )));
        self.dlg.set_face(r.family.as_str().into());
    }

    fn fill_dirs(&self) {
        let missing: Vec<String> = self
            .rows
            .borrow()
            .iter()
            .filter(|r| r.state == State::Missing)
            .map(|r| r.family.clone())
            .collect();
        let dirs = self.choice().extra_dirs;
        let n = dirs.len();
        let model: Vec<SharedString> = dirs
            .iter()
            .map(|d| {
                let gone = missing.iter().any(|m| Path::new(m).ends_with(d));
                if gone {
                    format!("{d}{}", t("（找不到）")).into()
                } else {
                    d.as_str().into()
                }
            })
            .collect();
        self.dlg.set_dirs(ModelRc::new(VecModel::from(model)));
        let last = i32::try_from(n).unwrap_or(i32::MAX) - 1;
        self.dlg
            .set_dir_current(self.dlg.get_dir_current().max(0).min(last));
        self.dlg.set_can_add_dir(n < MAX_EXTRA_DIRS);
    }

    /// 存一個 `[fonts]` 的鍵並馬上套用。
    fn save(&self, change: Change) -> bool {
        let saved = ConfigDir::open(&self.host.dir, false)
            .map_err(|e| format!("{e:?}"))
            .and_then(|d| {
                store::save(&d, &[change]).map_err(|e| format!("{e:?}"))?;
                Ok(store::load(&d).layer)
            });
        match saved {
            Ok(layer) => {
                let more = lib::set_choice(Some(&layer));
                (self.host.changed)();
                self.set_note(false);
                self.refresh();
                if more {
                    self.rescan();
                }
                true
            }
            Err(e) => {
                self.dlg
                    .set_note(t("設定未能儲存（{0}）。").replace("{0}", &e).into());
                false
            }
        }
    }

    fn list(items: impl IntoIterator<Item = String>) -> Value {
        Value::List(items.into_iter().map(Value::Str).collect())
    }

    /// 停用／啟用選到的字型家族。
    pub fn toggle(&self) {
        let Some(r) = self.current().filter(Row::usable) else {
            return;
        };
        let mut off = self.choice().disabled;
        if !off.remove(&r.family) {
            off.insert(r.family);
        }
        self.save(Change::set(&["fonts", "disabled"], Self::list(off)));
    }

    /// 同名的改用選到的這一份。
    pub fn prefer(&self) {
        let Some(r) = self
            .current()
            .filter(|r| matches!(r.state, State::Shadowed(_)))
        else {
            return;
        };
        let mut prefer = self.choice().prefer;
        prefer.insert(r.family, r.source);
        let table = prefer
            .into_iter()
            .map(|(k, v)| (k, Value::Str(v)))
            .collect();
        self.save(Change::set(&["fonts", "prefer"], Value::Table(table)));
    }

    /// 在背景重新掃描。
    pub fn rescan(&self) {
        self.set_note(true);
        let me = self.me.clone();
        lib::rescan(move || {
            if let Some(d) = me.upgrade() {
                d.set_note(false);
                d.refresh();
                (d.host.changed)();
            }
        });
    }

    /// 第一次打開：系統字型要一個一個開檔看，在背景讀；先列其他的。
    fn read_system(&self) {
        let me = self.me.clone();
        crate::later::run_then(
            lib::read_system(),
            || self.set_note(true),
            move |()| {
                if let Some(d) = me.upgrade() {
                    d.set_note(false);
                    d.refresh();
                }
            },
        );
    }

    /// 把選好的字型檔複製進使用者字型資料夾；有沒加進去的就說原因。
    pub fn add_files(&self, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        let cfg = ConfigDir::open(&self.host.dir, true);
        let mut failed = Vec::new();
        for p in paths {
            let done = match &cfg {
                Ok(c) => add_font(c, p).map(|_| ()).map_err(|e| add_failure(&e)),
                Err(e) => Err(format!("{e:?}")),
            };
            if let Err(why) = done {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                failed.push(format!("{name}（{why}）"));
            }
        }
        if failed.len() < paths.len() {
            self.rescan();
        }
        if !failed.is_empty() {
            let n = failed.len().to_string();
            failed.truncate(3);
            self.dlg.set_note(
                t("有 {0} 個檔案未加入：{1}")
                    .replace("{0}", &n)
                    .replace("{1}", &failed.join("、"))
                    .into(),
            );
        }
    }

    fn pick_files(&self) {
        let me = self.me.clone();
        crate::shell::open_files_then(
            0,
            &karastella_shell::OpenOptions {
                common: karastella_shell::Common {
                    title: Some(t("加入字型")),
                    client_guid: Some(ADD_GUID),
                    ..Default::default()
                },
                filters: vec![karastella_shell::Filter {
                    name: t("字型檔"),
                    patterns: ["*.ttf", "*.otf", "*.ttc", "*.otc"]
                        .map(String::from)
                        .to_vec(),
                }],
                multi: true,
                ..Default::default()
            },
            move |paths| {
                if let Some(d) = me.upgrade() {
                    d.add_files(&paths);
                }
            },
        );
    }

    fn set_dirs(&self, dirs: Vec<String>, select: usize) {
        self.dlg.set_dir_current(i32::try_from(select).unwrap_or(0));
        self.save(Change::set(&["fonts", "extra_dirs"], Self::list(dirs)));
    }

    /// 加一個額外資料夾（已經有、到上限時不動）。
    pub fn add_dir(&self, dir: &Path) {
        let mut dirs = self.choice().extra_dirs;
        let p = plain_path(dir);
        if dirs.contains(&p) || dirs.len() >= MAX_EXTRA_DIRS {
            return;
        }
        dirs.push(p);
        let at = dirs.len() - 1;
        self.set_dirs(dirs, at);
    }

    fn pick_dir(&self) {
        let me = self.me.clone();
        crate::shell::pick_folder_then(
            0,
            &karastella_shell::Common {
                title: Some(t("加入字型資料夾")),
                client_guid: Some(EXTRA_GUID),
                ..Default::default()
            },
            move |p| {
                if let (Some(p), Some(d)) = (p, me.upgrade()) {
                    d.add_dir(&p);
                }
            },
        );
    }

    /// 移除選到的額外資料夾（只從設定拿掉，不動檔案）。
    pub fn remove_dir(&self) {
        let mut dirs = self.choice().extra_dirs;
        if let Ok(i) = usize::try_from(self.dlg.get_dir_current())
            && i < dirs.len()
        {
            dirs.remove(i);
            self.set_dirs(dirs, i);
        }
    }

    /// 上移（-1）、下移（1）：排在前面的優先。
    pub fn move_dir(&self, step: i32) {
        let mut dirs = self.choice().extra_dirs;
        let i = self.dlg.get_dir_current();
        if let (Ok(a), Ok(b)) = (usize::try_from(i), usize::try_from(i + step))
            && a < dirs.len()
            && b < dirs.len()
        {
            dirs.swap(a, b);
            self.set_dirs(dirs, b);
        }
    }

    fn open_dir(&self, dir: Option<PathBuf>) {
        if let Some(d) = dir {
            println!("字型管理庫：開資料夾 {}", d.display());
            let _ = crate::shell::open_folder(&d);
        }
    }

    /// 清單目前的樣子（實測與測試用）：（字型家族, 來源, 狀態的字）。
    #[must_use]
    pub fn listed(&self) -> Vec<(String, String, String)> {
        let rows = self.rows.borrow();
        self.shown
            .borrow()
            .iter()
            .map(|&i| {
                let r = &rows[i];
                (r.family.clone(), r.source.clone(), state_text(r))
            })
            .collect()
    }

    /// 選到某一份（實測與測試用）。
    pub fn select(&self, family: &str, source: &str) -> bool {
        let at = self
            .listed()
            .iter()
            .position(|(f, s, _)| f == family && s == source);
        if let Some(i) = at.and_then(|i| i32::try_from(i).ok()) {
            self.dlg.set_current(i);
            self.sync();
        }
        at.is_some()
    }
}

fn texts(disabled: bool) -> crate::FontLibText {
    crate::FontLibText {
        title: t("字型管理庫").into(),
        search: t("搜尋字型家族…").into(),
        source: t("來源(&C)").into(),
        script: t("文字系統(&W)").into(),
        active: t("只看使用中(&V)").into(),
        tab_fonts: t("字型(&F)").into(),
        tab_extra: t("額外資料夾(&X)").into(),
        h_family: t("字型家族").into(),
        h_source: t("來源").into(),
        h_weights: t("字重").into(),
        h_scripts: t("文字系統").into(),
        h_state: t("狀態").into(),
        preview: t("預覽（目前的掃光配色）").into(),
        add: t("加入字型…(&A)").into(),
        folder: t("開啟資料夾(&O)").into(),
        disable: t(if disabled { "啟用(&D)" } else { "停用(&D)" }).into(),
        prefer: t("改用這一份(&U)").into(),
        rescan: t("重新掃描(&R)").into(),
        reveal: t("開啟所在資料夾(&L)").into(),
        copy: t("複製字型家族名稱(&C)").into(),
        close: t("關閉").into(),
        extra_add: t("加入資料夾…(&I)").into(),
        extra_remove: t("移除(&M)").into(),
        extra_up: t("上移(&P)").into(),
        extra_down: t("下移(&N)").into(),
        extra_note: t(
            "順序較前者優先：同名的字型家族採用順序較前的一份。最多 {0} 個資料夾，唯讀，不會修改。",
        )
        .replace("{0}", &MAX_EXTRA_DIRS.to_string())
        .into(),
    }
}

/// 建立（還沒顯示）。
pub fn new(host: Host) -> Result<Rc<Dialog>, slint::PlatformError> {
    let dlg = crate::FontLibraryDialog::new()?;
    let d = Rc::new_cyclic(|me| Dialog {
        dlg,
        me: me.clone(),
        host,
        lang: crate::codes::language(),
        rows: RefCell::default(),
        shown: RefCell::default(),
    });
    let all = |names: Vec<String>| -> ModelRc<SharedString> {
        let mut v: Vec<SharedString> = vec![t("全部").into()];
        v.extend(names.into_iter().map(SharedString::from));
        ModelRc::new(VecModel::from(v))
    };
    d.dlg
        .set_sources(all(SOURCES.iter().map(|s| source_name(s)).collect()));
    d.dlg
        .set_scripts(all(SCRIPTS.iter().map(|s| script_name(s)).collect()));
    let look = crate::look_for(Some(&(d.host.layer)()));
    d.dlg.set_unsung(crate::color(&look.unsung));
    d.dlg.set_sung(crate::color(&look.sung));
    d.set_note(false);
    d.refresh();
    d.read_system();
    macro_rules! on {
        ($cb:ident, |$d:ident $(, $a:ident)*| $body:expr) => {{
            let w = Rc::downgrade(&d);
            d.dlg.$cb(move |$($a),*| {
                if let Some($d) = w.upgrade() {
                    $body;
                }
            });
        }};
    }
    on!(on_filter, |d| d.fill());
    on!(on_pick, |d, i| {
        d.dlg.set_current(i);
        d.sync();
    });
    on!(on_pick_weight, |d, w| d.dlg.set_weight(w));
    on!(on_add, |d| d.pick_files());
    on!(on_open_folder, |d| d.open_dir(lib::user_dir()));
    on!(on_toggle, |d| d.toggle());
    on!(on_prefer, |d| d.prefer());
    on!(on_rescan, |d| d.rescan());
    on!(on_reveal, |d| d.open_dir(d.current().and_then(|r| {
        r.paths
            .first()
            .and_then(|p| p.parent().map(Path::to_path_buf))
    })));
    on!(on_copy_name, |d| {
        if let Some(r) = d.current() {
            let _ = crate::shell::set_clipboard_text(&r.family);
        }
    });
    on!(on_dir_add, |d| d.pick_dir());
    on!(on_dir_remove, |d| d.remove_dir());
    on!(on_dir_move, |d, s| d.move_dir(s));
    on!(on_closed, |d| {
        hide(&d.dlg);
    });
    Ok(d)
}

// 有 Studio 的建置（含 Android）經視窗疊顯示；只有桌面歌詞的建置沒有那一組元件，照一般視窗
#[cfg(kt_studio_ui)]
fn show(d: &crate::FontLibraryDialog) -> Result<(), slint::PlatformError> {
    crate::window_stack::show(d)
}

#[cfg(kt_studio_ui)]
fn hide(d: &crate::FontLibraryDialog) {
    let _ = crate::window_stack::hide(d);
}

#[cfg(not(kt_studio_ui))]
fn show(d: &crate::FontLibraryDialog) -> Result<(), slint::PlatformError> {
    slint::ComponentHandle::show(d)
}

#[cfg(not(kt_studio_ui))]
fn hide(d: &crate::FontLibraryDialog) {
    let _ = slint::ComponentHandle::hide(d);
}

/// 打開（建立並顯示）。
pub fn open(host: Host) -> Option<Rc<Dialog>> {
    let d = new(host).ok()?;
    show(&d.dlg).ok()?;
    println!("字型管理庫：{} 列", d.rows.borrow().len());
    Some(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(weights: &[u16], variable: bool, scripts: &[&'static str], state: State) -> Row {
        Row {
            family: "Alpha".into(),
            source: "user".into(),
            weights: weights.to_vec(),
            variable,
            scripts: scripts.iter().copied().collect(),
            state,
            ..Row::default()
        }
    }

    #[test]
    fn columns_read_like_qt() {
        let r = row(
            &[400, 900],
            true,
            &["ja", "zh-Hant", "zh-Hans", "latin"],
            State::Idle,
        );
        assert_eq!(weights_text(&r), "400–900");
        assert_eq!(weight_choices(&r), [400, 500, 900]);
        assert_eq!(scripts_text(&r), "日・中・拉丁");
        assert_eq!(state_text(&r), "");
        let r = row(
            &[300, 700],
            false,
            &["ko"],
            State::Active(vec!["ko".into(), "ja".into()]),
        );
        assert_eq!(weights_text(&r), "300・700");
        assert_eq!(weight_choices(&r), [300, 700]);
        assert_eq!(state_text(&r), "使用中（韓文、日文）");
        assert_eq!(sample(&r).1, "별이 뜬 밤에 노래가");
        let r = row(&[], false, &[], State::TooLarge);
        assert_eq!(
            (weights_text(&r), scripts_text(&r)),
            ("–".into(), "—".into())
        );
        assert_eq!(state_text(&r), "略過：超過 64 MB");
        assert_eq!(
            state_text(&row(&[], false, &[], State::Shadowed("program".into()))),
            "已被「程式附的」覆蓋"
        );
    }

    #[test]
    fn filters_combine() {
        let r = row(&[400], false, &["ja"], State::Active(vec!["ja".into()]));
        assert!(passes(&r, "alp", Some("user"), Some("ja"), true));
        assert!(!passes(&r, "beta", None, None, false));
        assert!(!passes(&r, "", Some("system"), None, false));
        assert!(!passes(&r, "", None, Some("ko"), false));
        assert!(!passes(
            &row(&[], false, &["ja"], State::Idle),
            "",
            None,
            None,
            true
        ));
    }
}
