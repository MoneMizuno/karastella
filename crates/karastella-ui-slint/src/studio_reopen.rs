//! Studio Rust 版的「檔案 ▸ 以指定方式重新開啟 ▸ 指定編碼…／指定格式…」（file.reopenAs.encoding、file.reopenAs.format；
//! design/dialogs §3；encoding-detection §7.1～§7.3；右鍵 D16；Qt 版 `apps/karastella_studio/reopen.py`）。
//!
//! - 指定編碼：清單分三段——自動偵測（結果與級距；選它＝不指定）、常用（照整份換掉幾處由少到多）、其他編碼（收合）；
//!   每一項寫出換掉幾處。下面是前 20 行的預覽。☑ 記住這個檔用這個編碼（預設勾）：記在設定資料夾的 `records/encoding.json`
//!   （鍵是檔案內容的 SHA-256）；選「自動偵測」並勾著＝忘記這個檔記住的編碼。
//! - 指定格式：格式清單照偵測的分數排、寫出分數，下面是預覽；勾「記住」時記住這個檔用這個格式（同一份紀錄）。
//!   開檔時認不出格式而開到這裡時，上方寫明原因；看起來需要擴充外掛時另外寫明並附「擴充外掛…」。
//! - 「重新開啟」交給主視窗（有未存變更先詢問）；開的是專案檔時兩項都停用。
//! - [`open`]：開檔時照「這個檔記住的編碼與格式」（你這次沒指定時才照用；Qt 版 `Session.open` 的 `records`）。
//!
//! 整份算換掉幾處在背景（[`crate::later`]）：對話框先開，還沒好時狀態寫「計算中…」。
//!
//! 和 Qt 版不同（簡化，暫定 PV-370）：清單的右鍵選單之外另有「複製」按鈕；雙擊或 Enter＝重新開啟。

use std::path::{Path, PathBuf};
use std::rc::Rc;

use karastella_core::edit::session::Session;
use karastella_core::plugins::host::Found;
use karastella_core::sandbox::{ConfigDir, ReadFailure, read_any};
use karastella_core::settings::Settings;
use karastella_core::settings::files::{RecordKind, load_records, put_record, remove_record};
use serde_json::{Map, Value as Json};
use slint::{ModelRc, SharedString, VecModel};

use crate::later::{Later, Start};

/// 清單裡「自動偵測」那一項的值。
pub const AUTO: &str = "__auto__";
/// 預覽幾行。
pub const PREVIEW_LINES: usize = 20;

fn tr(src: &str) -> String {
    crate::tc("Reopen", "", src)
}

fn te(src: &str) -> String {
    crate::tc("Encoding", "", src)
}

pub use crate::codes::encoding_name;

/// 信心級距的字。
#[must_use]
pub fn level_name(level: &str) -> String {
    match level {
        "certain" => te("確定"),
        "likely" => te("很可能"),
        "probable" => te("可能"),
        "guess" => te("推測"),
        _ => String::new(),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    karastella_core::project::audio::sha256_hex(bytes, &mut |_| true).unwrap_or_default()
}

fn ext_of(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// 開不了的是哪一種（dialogs §3「開檔失敗」）：能做的事不同。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// 讀不到檔案：只能重試
    Io,
    /// 認不出格式：改開「指定格式」；`plugin`＝看起來要擴充外掛才能讀
    Unknown { plugin: bool },
    /// 讀檔失敗（資源上限、壞的專案檔、外掛）：可以指定編碼或格式再試
    Read,
}

/// 開不了的原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub kind: FailureKind,
    /// 診斷代碼（寫進記錄檔）
    pub code: String,
    /// 給人看的原因
    pub text: String,
}

fn read(path: &Path, settings: &Settings) -> Result<Vec<u8>, Failure> {
    read_any(
        path,
        karastella_core::project::read_limit(path, settings.limits.file_bytes),
    )
    .map_err(|e| {
        let (code, text) = crate::codes::read_failure(&e, path);
        Failure {
            kind: match e {
                ReadFailure::TooLarge { .. } => FailureKind::Read,
                ReadFailure::Io(_) => FailureKind::Io,
            },
            code: code.to_string(),
            text,
        }
    })
}

/// 這個檔記住的（編碼標籤, 格式 id）（`records/encoding.json`，鍵是 `{"sha256": …}`）；看不懂的略過。
#[must_use]
pub fn remembered(cfg: Option<&ConfigDir>, sha: &str) -> (Option<String>, Option<String>) {
    let Some(cfg) = cfg else { return (None, None) };
    let records = load_records(cfg, RecordKind::Encoding);
    let mut key = Map::new();
    key.insert("sha256".into(), Json::String(sha.to_string()));
    let Some(v) = records.get(&key).map(|e| &e.value) else {
        return (None, None);
    };
    let e = v
        .get("encoding")
        .and_then(Json::as_str)
        .filter(|e| karastella_core::encoding::parse_label(e).is_some())
        .map(str::to_string);
    let f = v
        .get("format")
        .and_then(Json::as_str)
        .filter(|f| Found::parse(f).is_some())
        .map(str::to_string);
    (e, f)
}

/// 指定的格式連同它的讀選項寫成一個字串（`ext:a:b?鍵=值&鍵=值`；格式 id、鍵與值都沒有這幾個字元），開檔的路上不必多帶一份。
fn join_options(format: &str, options: &[(String, String)]) -> String {
    if options.is_empty() {
        return format.to_string();
    }
    let list: Vec<String> = options.iter().map(|(k, v)| format!("{k}={v}")).collect();
    format!("{format}?{}", list.join("&"))
}

/// [`join_options`] 的反方向。
fn split_options(text: &str) -> (&str, Vec<(String, String)>) {
    let (format, rest) = text.split_once('?').unwrap_or((text, ""));
    let options = rest
        .split('&')
        .filter_map(|x| x.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    (format, options)
}

/// 開一個歌詞檔或專案檔，照「這個檔記住的編碼與格式」（`encoding`、`format` 是這次指定的，優先）。
/// 回（文件, (編碼是記住的, 格式是記住的)）。失敗回給人看的原因。
pub fn open(
    path: &Path,
    layer: Option<&karastella_core::settings::Layer>,
    cfg: Option<&ConfigDir>,
    encoding: Option<&str>,
    format: Option<&str>,
) -> Result<(Session, (bool, bool)), Failure> {
    let settings = Settings::resolve(&layer.into_iter().collect::<Vec<_>>());
    let bytes = read(path, &settings)?;
    open_bytes(path, bytes, &settings, cfg, encoding, format)
}

/// 同 [`open`]，內容已經拿到（音檔的內嵌歌詞；`path` 只當名稱）。
pub fn open_bytes(
    path: &Path,
    bytes: Vec<u8>,
    settings: &Settings,
    cfg: Option<&ConfigDir>,
    encoding: Option<&str>,
    format: Option<&str>,
) -> Result<(Session, (bool, bool)), Failure> {
    use karastella_core::edit::open::{
        OpenFailure, OpenRequest, open_lyrics_with, open_project_with,
    };
    use karastella_core::edit::songrecord::SongRecord;
    let records = cfg.map(|d| load_records(d, RecordKind::Lyrics));
    let lookup = |key: &Map<String, Json>| {
        records
            .as_ref()
            .and_then(|r| r.get(key))
            .and_then(|e| SongRecord::from_value(&e.value))
    };
    let failure = |e: OpenFailure| match e {
        OpenFailure::Unknown(d) => {
            let lines: Vec<String> = d
                .iter()
                .map(|d| crate::codes::code_text(&d.code, &d.args))
                .collect();
            Failure {
                kind: FailureKind::Unknown {
                    plugin: d.iter().any(|d| d.code == "format.plugin_required"),
                },
                code: "format.unknown".into(),
                text: if lines.is_empty() {
                    crate::codes::code_text("format.unknown", &std::collections::BTreeMap::new())
                } else {
                    lines.join("\n")
                } + &if crate::ext::missed() {
                    format!(
                        "\n{}",
                        crate::tc("Document", "", "擴充外掛仍在準備中，請稍候再開啟一次。")
                    )
                } else {
                    String::new()
                },
            }
        }
        OpenFailure::Read(e) => Failure {
            kind: FailureKind::Read,
            text: crate::codes::code_text(&e.code, &e.args),
            code: e.code,
        },
        OpenFailure::Unavailable { format, .. } => Failure {
            kind: FailureKind::Read,
            code: "format.plugin_required".into(),
            text: if crate::ext::missed() {
                crate::tc("Document", "", "擴充外掛仍在準備中，請稍候再開啟一次。")
            } else {
                crate::tf("Document", "無法使用此格式所需的擴充外掛：{0}", &[&format])
            },
        },
    };
    let is_project = karastella_core::project::is_project_path(path)
        || karastella_core::project::looks_like_project(&bytes);
    if is_project && format.is_none() {
        return crate::ext::with_host(|host| open_project_with(host, settings, &bytes, &lookup))
            .map(|p| (Session::from_project(p), (false, false)))
            .map_err(failure);
    }
    let (mut enc, mut fmt) = (encoding.map(str::to_string), format.map(str::to_string));
    let mut flags = (false, false);
    let (re, rf) = remembered(cfg, &sha256_hex(&bytes));
    if enc.is_none() && re.is_some() {
        enc = re;
        flags.0 = true;
    }
    if fmt.is_none() && rf.is_some() {
        fmt = rf;
        flags.1 = true;
    }
    let (fmt, plugin_options) = fmt.as_deref().map(split_options).unzip();
    let req = OpenRequest {
        bytes,
        file_name: path.file_name().map(|n| n.to_string_lossy().into_owned()),
        ext: ext_of(path),
        format: fmt.and_then(Found::parse),
        encoding: enc
            .as_deref()
            .and_then(karastella_core::encoding::parse_label),
        remembered: flags.0,
        plugin_options: plugin_options.unwrap_or_default(),
    };
    let opened = crate::ext::with_host(|host| open_lyrics_with(host, settings, &req, &lookup))
        .map_err(failure)?;
    Ok((Session::from_opened(opened, req.bytes), flags))
}

/// 對話框要的資料（Qt 版 `karastella.reopen_report`）。
#[derive(Clone, Debug)]
pub struct Report {
    pub sha256: String,
    pub encodings: karastella_core::edit::reopen::EncodingReport,
    /// （格式 id, 分數）照分數由高到低
    pub formats: Vec<(String, u32)>,
    /// 記住的（編碼, 格式）
    pub remembered: (Option<String>, Option<String>),
    pub bytes: Vec<u8>,
}

/// 讀檔、算編碼的報告（整份算換掉幾處）與格式的分數。
pub fn report(path: &Path, settings: &Settings, cfg: Option<&ConfigDir>) -> Result<Report, String> {
    use karastella_core::edit::reopen::{encoding_report, format_scores};
    let bytes = read(path, settings).map_err(|f| f.text)?;
    let formats = crate::ext::with_host(|host| format_scores(host, &bytes, &ext_of(path), None))
        .into_iter()
        .map(|(f, s)| (f.as_str().to_string(), s))
        .collect();
    let sha = sha256_hex(&bytes);
    Ok(Report {
        remembered: remembered(cfg, &sha),
        sha256: sha,
        encodings: encoding_report(&bytes),
        formats,
        bytes,
    })
}

/// 預覽（前 `lines` 行；`encoding` 是 None 時照自動偵測）。
#[must_use]
pub fn preview(r: &Report, encoding: Option<&str>, lines: usize) -> String {
    karastella_core::edit::reopen::preview(
        &r.bytes,
        encoding.and_then(karastella_core::encoding::parse_label),
        lines,
    )
}

/// 記住（或忘記）這個檔的編碼／格式（encoding-detection §7.3）：同一份紀錄。`value` 是 [`AUTO`] 時拿掉那一欄。
pub fn remember(cfg: &ConfigDir, sha: &str, mode: Mode, value: &str) -> Result<(), String> {
    let mut key = Map::new();
    key.insert("sha256".into(), Json::String(sha.to_string()));
    let mut current: Map<String, Json> = load_records(cfg, RecordKind::Encoding)
        .get(&key)
        .map(|e| e.value.clone())
        .unwrap_or_default();
    let field = match mode {
        Mode::Encoding => "encoding",
        Mode::Format => "format",
    };
    if value == AUTO {
        current.remove(field);
    } else {
        current.insert(field.into(), Json::String(value.to_string()));
    }
    let now = std::time::SystemTime::now();
    let r = if current.is_empty() {
        remove_record(cfg, RecordKind::Encoding, &key, now)
    } else {
        put_record(cfg, RecordKind::Encoding, key, current, now)
    };
    r.map_err(|e| format!("{e:?}"))
}

/// 指定編碼或指定格式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Encoding,
    Format,
}

/// 清單的一項。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// 值（編碼標籤、格式 id、[`AUTO`]）；群組列是空字串
    pub value: String,
    pub name: String,
    pub note: String,
    /// 群組列（常用、其他編碼）
    pub group: bool,
    /// 在「其他編碼」底下（收合時不顯示）
    pub other: bool,
}

/// 指定編碼的清單（Qt 版 `_fill_encodings`）。
#[must_use]
pub fn encoding_entries(r: &Report) -> Vec<Entry> {
    let e = &r.encodings;
    let mut detected = crate::tf("Reopen", "自動偵測：{0}", &[&encoding_name(&e.detected)]);
    if let Some(l) = e.level {
        detected = crate::tf("Reopen", "{0}（{1}）", &[&detected, &level_name(l.name())]);
    }
    let note = e.overridden.as_ref().map_or_else(String::new, |o| {
        crate::tf(
            "Reopen",
            "偵測到 {0}，依 BOM 或格式的規定改用 {1}",
            &[&encoding_name(o), &encoding_name(&e.detected)],
        )
    });
    let entry = |c: &karastella_core::edit::reopen::EncodingChoice, other: bool| Entry {
        value: c.label.clone(),
        name: encoding_name(&c.label),
        note: if c.replaced > 0 {
            crate::tn(
                "Reopen",
                "%n 處無法解碼",
                i64::try_from(c.replaced).unwrap_or(i64::MAX),
            )
        } else {
            tr("可完整解碼")
        },
        group: false,
        other,
    };
    let group = |name: String, other: bool| Entry {
        value: String::new(),
        name,
        note: String::new(),
        group: true,
        other,
    };
    let mut out = vec![Entry {
        value: AUTO.into(),
        name: detected,
        note,
        group: false,
        other: false,
    }];
    out.push(group(tr("常用"), false));
    out.extend(
        e.choices
            .iter()
            .filter(|c| c.common)
            .map(|c| entry(c, false)),
    );
    out.push(group(tr("其他編碼"), false));
    out.extend(
        e.choices
            .iter()
            .filter(|c| !c.common)
            .map(|c| entry(c, true)),
    );
    out
}

/// 指定格式的清單（照分數排、寫分數）。
#[must_use]
pub fn format_entries(r: &Report) -> Vec<Entry> {
    r.formats
        .iter()
        .map(|(fid, score)| Entry {
            value: fid.clone(),
            name: crate::studio_export::format_name(fid),
            note: crate::tf("Reopen", "分數 {0}", &[&(score / 10).to_string()]),
            group: false,
            other: false,
        })
        .collect()
}

/// 一開始選哪一項：記住的那一個（有而且在清單裡），不然自動偵測／分數最高的。
#[must_use]
pub fn initial(entries: &[Entry], r: &Report, mode: Mode) -> usize {
    let want = match mode {
        Mode::Encoding => r.remembered.0.as_deref(),
        Mode::Format => r.remembered.1.as_deref(),
    };
    want.and_then(|w| entries.iter().position(|e| !e.group && e.value == w))
        .unwrap_or(0)
}

// ---------------------------------------------------------------- 視窗

/// 主視窗交給對話框的東西。
pub struct Host {
    /// 目前文件的歌詞檔路徑（專案檔或沒有檔時 None：兩項都停用）
    pub path: Rc<dyn Fn() -> Option<PathBuf>>,
    pub settings: Rc<dyn Fn() -> Settings>,
    pub config_dir: Rc<dyn Fn() -> Option<PathBuf>>,
    /// 重新開啟（主視窗先問未存變更）：（路徑, 指定的編碼, 指定的格式）
    #[allow(clippy::type_complexity)]
    pub reopen: Rc<dyn Fn(&Path, Option<String>, Option<String>)>,
    pub status: Rc<dyn Fn(&str)>,
    /// 執行一個指令（「擴充外掛…」）
    pub command: Rc<dyn Fn(&str)>,
}

/// 以指定方式重新開啟的對話框。
pub struct Reopen {
    host: Host,
    win: crate::StudioReopenDialog,
    mode: std::cell::Cell<Mode>,
    path: std::cell::RefCell<Option<PathBuf>>,
    report: std::cell::RefCell<Option<Rc<Report>>>,
    entries: std::cell::RefCell<Vec<Entry>>,
    current: std::cell::Cell<usize>,
    /// 選到的外掛格式的讀選項（畫面上的列）
    options: Rc<slint::VecModel<crate::ExportExtra>>,
    /// 正在背景算的報告；換了檔、關掉對話框就不要了
    pending: std::cell::RefCell<Option<Later<Loaded>>>,
    timer: slint::Timer,
}

/// 背景算好的報告（或讀不了的原因）。
type Loaded = Result<Report, String>;

impl Reopen {
    pub fn new(host: Host) -> Result<Rc<Reopen>, slint::PlatformError> {
        let win = crate::StudioReopenDialog::new()?;
        let p = crate::plain;
        win.set_preview_label(tr("預覽（前 20 行）：").into());
        win.set_options_title(tr("格式選項").into());
        let options: Rc<slint::VecModel<crate::ExportExtra>> = Rc::default();
        win.set_options(slint::ModelRc::from(options.clone()));
        let rows = options.clone();
        win.on_option_set(move |key, v| {
            use slint::Model;
            if let Some(i) = rows.iter().position(|r| r.key == key)
                && let Some(mut r) = rows.row_data(i)
            {
                crate::studio_export::set_extra(&mut r, v);
                rows.set_row_data(i, r);
            }
        });
        win.set_ok_text(tr("重新開啟(&R)").into());
        win.set_copy_text(tr("複製(&C)").into());
        win.set_cancel_text(p(&crate::tc("Options", "", "取消")).into());
        win.set_plugins_text(tr("擴充外掛…(&X)").into());
        win.set_plugin_note(tr("此檔案可能需要擴充外掛，但已安裝的外掛均無法辨識。").into());
        let r = Rc::new(Reopen {
            host,
            win,
            mode: std::cell::Cell::new(Mode::Encoding),
            path: std::cell::RefCell::default(),
            report: std::cell::RefCell::default(),
            entries: std::cell::RefCell::default(),
            current: std::cell::Cell::new(0),
            options,
            pending: std::cell::RefCell::default(),
            timer: slint::Timer::default(),
        });
        macro_rules! on {
            ($cb:ident, |$p:ident $(, $a:ident)*| $body:expr) => {{
                let w = Rc::downgrade(&r);
                r.win.$cb(move |$($a),*| {
                    if let Some($p) = w.upgrade() {
                        $body;
                    }
                });
            }};
        }
        on!(on_row_clicked, |p, i| p.click(i));
        on!(on_row_activated, |p, i| {
            p.click(i);
            p.ok();
        });
        on!(on_toggle_other, |p| {
            p.win.set_other_open(!p.win.get_other_open());
            p.fill();
        });
        on!(on_step, |p, d| p.step(d));
        on!(on_ok, |p| p.ok());
        on!(on_copy, |p| p.copy());
        on!(on_cancel, |p| {
            *p.pending.borrow_mut() = None;
            let _ = crate::window_stack::hide(&p.win);
        });
        on!(on_plugins, |p| (p.host.command)("tools.plugins"));
        Ok(r)
    }

    /// ui-shots 用：照 `path` 的檔開成 `mode`（不接主視窗；按鈕什麼都不做），回傳對話框本身好畫成圖。
    pub fn shot(
        path: &Path,
        mode: Mode,
    ) -> Result<(Rc<Reopen>, crate::StudioReopenDialog), slint::PlatformError> {
        let p = path.to_path_buf();
        let host = Host {
            path: Rc::new(move || Some(p.clone())),
            settings: Rc::new(|| Settings::resolve(&[])),
            config_dir: Rc::new(|| None),
            reopen: Rc::new(|_, _, _| {}),
            status: Rc::new(|_| {}),
            command: Rc::new(|_| {}),
        };
        let r = Reopen::new(host)?;
        r.open(mode, None, "", false);
        r.wait();
        let w = slint::ComponentHandle::clone_strong(&r.win);
        Ok((r, w))
    }

    /// 兩項能不能按（開的是歌詞檔）。
    #[must_use]
    pub fn enabled(&self) -> bool {
        (self.host.path)().is_some()
    }

    /// 開對話框（`reason`：開檔時認不出格式而開到這裡的原因；`plugin_required`：看起來要擴充外掛）。
    pub fn open(
        self: &Rc<Self>,
        mode: Mode,
        path: Option<PathBuf>,
        reason: &str,
        plugin_required: bool,
    ) {
        let Some(path) = path.or_else(|| (self.host.path)()) else {
            return;
        };
        let settings = (self.host.settings)();
        let config_dir = (self.host.config_dir)();
        let w = &self.win;
        self.mode.set(mode);
        w.set_window_title(
            match mode {
                Mode::Encoding => tr("指定編碼"),
                Mode::Format => tr("指定格式"),
            }
            .into(),
        );
        w.set_headers(ModelRc::new(VecModel::from(vec![
            SharedString::from(match mode {
                Mode::Encoding => tr("編碼"),
                Mode::Format => tr("格式"),
            }),
            SharedString::from(tr("說明")),
        ])));
        // 勾選框：助記符留著（KCheck 畫面拿掉「&」、Alt＋字母可以按）
        w.set_remember_text(
            match mode {
                Mode::Encoding => tr("記住此檔案使用此編碼(&M)"),
                Mode::Format => tr("記住此檔案使用此格式(&M)"),
            }
            .into(),
        );
        w.set_remember(true);
        w.set_can_remember(
            config_dir
                .as_deref()
                .is_some_and(|d| ConfigDir::open(d, false).is_ok()),
        );
        w.set_reason(reason.into());
        w.set_plugin_required(plugin_required);
        w.set_other_open(false);
        *self.path.borrow_mut() = Some(path.clone());
        self.entries.borrow_mut().clear();
        *self.report.borrow_mut() = None;
        let start = Later::start(move |_| {
            let cfg = config_dir.and_then(|d| ConfigDir::open(&d, false).ok());
            Some(report(&path, &settings, cfg.as_ref()))
        });
        match start {
            Start::Done(r) => self.loaded(r),
            Start::Later(l) => {
                *self.pending.borrow_mut() = Some(l);
                w.set_status(tr("計算中…").into());
                w.set_can_ok(false);
                self.fill();
                let me = Rc::downgrade(self);
                self.timer
                    .start(slint::TimerMode::Repeated, crate::later::POLL, move || {
                        if let Some(p) = me.upgrade() {
                            p.poll();
                        }
                    });
            }
        }
        let _ = crate::window_stack::show(w);
    }

    /// 背景算好了沒。
    fn poll(&self) {
        let got = self.pending.borrow().as_ref().and_then(Later::take);
        if let Some(r) = got {
            *self.pending.borrow_mut() = None;
            if let Some(r) = r {
                self.loaded(r);
            }
        }
        if self.pending.borrow().is_none() {
            self.timer.stop();
        }
    }

    /// 測試與出圖用：等背景算完。
    fn wait(&self) {
        while self.pending.borrow().is_some() {
            std::thread::sleep(std::time::Duration::from_millis(5));
            self.poll();
        }
    }

    /// 報告好了：列出來、選一開始的那一項。
    fn loaded(&self, r: Loaded) {
        let (w, mode) = (&self.win, self.mode.get());
        match r {
            Ok(r) => {
                let entries = match mode {
                    Mode::Encoding => encoding_entries(&r),
                    Mode::Format => format_entries(&r),
                };
                let start = initial(&entries, &r, mode);
                // 記住的在「其他編碼」底下時先展開
                if entries.get(start).is_some_and(|e| e.other) {
                    w.set_other_open(true);
                }
                *self.entries.borrow_mut() = entries;
                *self.report.borrow_mut() = Some(Rc::new(r));
                self.current.set(start);
                w.set_status("".into());
                w.set_can_ok(true);
            }
            Err(e) => {
                self.entries.borrow_mut().clear();
                *self.report.borrow_mut() = None;
                w.set_status(crate::tf("Reopen", "無法讀取這個檔案：{0}", &[&e]).into());
                w.set_can_ok(false);
            }
        }
        self.fill();
    }

    /// 畫面上看得到的項目（在 entries 裡的位置）：其他編碼收合時不列。
    fn visible(&self) -> Vec<usize> {
        let open = self.win.get_other_open();
        self.entries
            .borrow()
            .iter()
            .enumerate()
            .filter(|(_, e)| !e.other || open)
            .map(|(i, _)| i)
            .collect()
    }

    fn fill(&self) {
        let entries = self.entries.borrow();
        let open = self.win.get_other_open();
        let rows: Vec<crate::ReopenRow> = self
            .visible()
            .into_iter()
            .map(|i| {
                let e = &entries[i];
                let last_group = e.group && e.name == tr("其他編碼");
                crate::ReopenRow {
                    name: e.name.clone().into(),
                    note: e.note.clone().into(),
                    group: e.group,
                    // 「其他編碼」群組列可以按著展開／收合
                    expander: if last_group {
                        if open { 2 } else { 1 }
                    } else {
                        0
                    },
                    child: !e.group && e.value != AUTO && self.mode.get() == Mode::Encoding,
                    selected: i == self.current.get(),
                }
            })
            .collect();
        drop(entries);
        self.win.set_rows(ModelRc::new(VecModel::from(rows)));
        self.refresh_preview();
    }

    fn click(&self, row: i32) {
        let vis = self.visible();
        let Some(&i) = usize::try_from(row).ok().and_then(|r| vis.get(r)) else {
            return;
        };
        let group = self.entries.borrow()[i].group;
        if group {
            if self.entries.borrow()[i].name == tr("其他編碼") {
                self.win.set_other_open(!self.win.get_other_open());
                self.fill();
            }
            return;
        }
        self.current.set(i);
        self.fill();
    }

    /// 上下鍵：跳過群組列。
    fn step(&self, d: i32) {
        let vis = self.visible();
        let entries = self.entries.borrow();
        let pos = vis
            .iter()
            .position(|&i| i == self.current.get())
            .unwrap_or(0);
        let mut k = pos;
        loop {
            let next = if d > 0 {
                k.checked_add(1)
            } else {
                k.checked_sub(1)
            };
            match next.filter(|&n| n < vis.len()) {
                Some(n) => {
                    k = n;
                    if !entries[vis[k]].group {
                        break;
                    }
                }
                None => return,
            }
        }
        drop(entries);
        self.current.set(vis[k]);
        self.fill();
    }

    fn chosen(&self) -> Option<Entry> {
        self.entries
            .borrow()
            .get(self.current.get())
            .filter(|e| !e.group)
            .cloned()
    }

    /// 選到的格式有讀選項時列出來（只有指定格式；extension-and-abi §2.2）。
    fn refresh_options(&self) {
        let rows: Vec<crate::ExportExtra> = self
            .chosen()
            .filter(|_| self.mode.get() == Mode::Format)
            .map(|e| {
                let dir = (self.host.config_dir)();
                let layer = dir
                    .and_then(|d| ConfigDir::open(&d, false).ok())
                    .map(|d| karastella_core::settings::store::load(&d).layer);
                crate::ext::options_of(
                    &e.value,
                    karastella_core::plugins::descriptor::Direction::Read,
                    layer.as_ref(),
                    None,
                )
            })
            .unwrap_or_default()
            .iter()
            .map(crate::studio_export::plugin_row)
            .collect();
        self.options.set_vec(rows);
    }

    fn refresh_preview(&self) {
        self.refresh_options();
        let (Some(r), Some(e)) = (self.report.borrow().clone(), self.chosen()) else {
            self.win.set_preview("".into());
            return;
        };
        let enc =
            (self.mode.get() == Mode::Encoding && e.value != AUTO).then_some(e.value.as_str());
        self.win.set_preview(preview(&r, enc, PREVIEW_LINES).into());
    }

    /// 重新開啟：勾著記住時先記（或忘記），再交給主視窗。
    pub fn ok(&self) {
        let (Some(e), Some(r), Some(path)) = (
            self.chosen(),
            self.report.borrow().clone(),
            self.path.borrow().clone(),
        ) else {
            return;
        };
        let mode = self.mode.get();
        if self.win.get_remember()
            && self.win.get_can_remember()
            && let Some(cfg) =
                (self.host.config_dir)().and_then(|d| ConfigDir::open(&d, false).ok())
            && let Err(code) = remember(&cfg, &r.sha256, mode, &e.value)
        {
            (self.host.status)(&crate::tf("Reopen", "無法記住（{0}）。", &[&code]));
        }
        let _ = crate::window_stack::hide(&self.win);
        let value = (e.value != AUTO).then_some(e.value);
        match mode {
            Mode::Encoding => (self.host.reopen)(&path, value, None),
            Mode::Format => {
                use slint::Model;
                let options: Vec<(String, String)> = self
                    .options
                    .iter()
                    .filter_map(|r| crate::studio_export::extra_value(&r))
                    .filter_map(|(k, v)| Some((k.strip_prefix("plugin.")?.to_string(), v)))
                    .collect();
                let value = value.map(|f| join_options(&f, &options));
                (self.host.reopen)(&path, None, value);
            }
        }
    }

    fn copy(&self) {
        if let Some(e) = self.chosen() {
            let text = format!("{}\t{}", e.name, e.note);
            let _ = crate::shell::set_clipboard_text(&text);
            println!("重開：複製「{text}」");
        }
    }

    /// 測試用：`reopen.dump`（清單與目前選的、預覽第一行）、`reopen.select:<值>`（編碼標籤、格式 id 或 auto）、
    /// `reopen.remember:on|off`、`reopen.ok`、`reopen.cancel`、`reopen.other`（展開／收合其他編碼）、`reopen.copy`。
    pub fn test_command(&self, cmd: &str) -> bool {
        self.wait();
        if cmd == "reopen.dump" {
            let entries = self.entries.borrow();
            let open = self.win.get_other_open();
            for (i, e) in entries.iter().enumerate() {
                if e.other && !open {
                    continue;
                }
                println!(
                    "測試：重開 {}｜{}｜{}{}",
                    if e.group { "群組" } else { e.value.as_str() },
                    e.name,
                    e.note,
                    if i == self.current.get() {
                        "｜目前"
                    } else {
                        ""
                    }
                );
            }
            println!(
                "測試：重開 預覽「{}」｜狀態「{}」",
                self.win.get_preview().lines().next().unwrap_or(""),
                self.win.get_status()
            );
            return true;
        }
        if let Some(v) = cmd.strip_prefix("reopen.select:") {
            let v = if v == "auto" { AUTO } else { v };
            let i = self
                .entries
                .borrow()
                .iter()
                .position(|e| !e.group && e.value == v);
            if let Some(i) = i {
                if self.entries.borrow()[i].other {
                    self.win.set_other_open(true);
                }
                self.current.set(i);
                self.fill();
            }
            return true;
        }
        match cmd {
            "reopen.remember:on" => self.win.set_remember(true),
            "reopen.remember:off" => self.win.set_remember(false),
            "reopen.ok" => self.ok(),
            "reopen.cancel" => {
                let _ = crate::window_stack::hide(&self.win);
            }
            "reopen.other" => {
                self.win.set_other_open(!self.win.get_other_open());
                self.fill();
            }
            "reopen.copy" => self.copy(),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_format_can_carry_its_read_options() {
        let own = |k: &str, v: &str| (k.to_string(), v.to_string());
        let opts = [own("unit", "cs"), own("depth", "-3")];
        let text = join_options("ext:a.b:one", &opts);
        assert_eq!(text, "ext:a.b:one?unit=cs&depth=-3");
        assert_eq!(split_options(&text), ("ext:a.b:one", opts.to_vec()));
        assert_eq!(split_options("lrc"), ("lrc", Vec::new()));
        assert_eq!(join_options("a2", &[]), "a2");
    }

    fn rep(bytes: &[u8]) -> Report {
        use karastella_core::edit::reopen::{encoding_report, format_scores};
        Report {
            sha256: sha256_hex(bytes),
            encodings: encoding_report(bytes),
            formats: crate::ext::with_host(|host| format_scores(host, bytes, "lrc", None))
                .into_iter()
                .map(|(f, s)| (f.as_str().to_string(), s))
                .collect(),
            remembered: (None, None),
            bytes: bytes.to_vec(),
        }
    }

    #[test]
    fn encoding_entries_have_auto_then_groups() {
        let r = rep("[00:01.00]<00:01.00>あ<00:02.00>\n".as_bytes());
        let e = encoding_entries(&r);
        assert_eq!(e[0].value, AUTO);
        assert!(e[0].name.contains("UTF-8"));
        assert!(e[1].group && !e[1].other);
        let other = e
            .iter()
            .position(|x| x.group && x.name == tr("其他編碼"))
            .unwrap();
        assert!(e[2..other].iter().all(|x| !x.other && !x.group));
        assert!(e[other + 1..].iter().all(|x| x.other));
        // utf-8 解得乾淨
        assert!(
            e.iter()
                .any(|x| x.value == "utf-8" && x.note == tr("可完整解碼"))
        );
    }

    #[test]
    fn format_entries_sorted_by_score_and_initial_prefers_remembered() {
        let mut r = rep("[00:01.00]<00:01.00>あ<00:02.00>\n".as_bytes());
        let f = format_entries(&r);
        assert_eq!(f[0].value, "a2");
        assert!(f[0].note.starts_with("分數 "));
        assert_eq!(initial(&f, &r, Mode::Format), 0);
        r.remembered.1 = Some("simple".into());
        let k = initial(&f, &r, Mode::Format);
        assert_eq!(f[k].value, "simple");
    }

    #[test]
    fn names_and_levels() {
        assert_eq!(encoding_name("shift_jis"), "日文（Shift_JIS）");
        assert_eq!(encoding_name("iso-8859-2"), "ISO-8859-2");
        assert_eq!(encoding_name("x-mac-cyrillic"), "x-mac-cyrillic");
        assert_eq!(level_name("likely"), "很可能");
    }
}
