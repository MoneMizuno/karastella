//! 作業系統的檔案對話框（`karastella-shell`；design/dialogs §1.1）。
//!
//! 等檔的時候放開 GIL：背景的 Python 執行緒照常跑；對話框的訊息迴圈也會處理 Qt 的計時器，
//! 那些回呼在同一條執行緒上重新拿 GIL。

use std::path::PathBuf;

use karastella_shell::{Common, Filter, OpenOptions, SaveOptions, ShellError};
use pyo3::exceptions::{PyNotImplementedError, PyOSError, PyRuntimeError, PyValueError};
use pyo3::prelude::*;

fn err(e: ShellError) -> PyErr {
    match e {
        ShellError::Unsupported => PyNotImplementedError::new_err(e.to_string()),
        ShellError::BadOwner => PyValueError::new_err(e.to_string()),
        ShellError::Os(_) => PyOSError::new_err(e.to_string()),
        ShellError::Busy | ShellError::WrongApartment => PyRuntimeError::new_err(e.to_string()),
    }
}

fn filters(v: Vec<(String, Vec<String>)>) -> Vec<Filter> {
    v.into_iter()
        .map(|(name, patterns)| Filter { name, patterns })
        .collect()
}

fn common(
    title: Option<String>,
    ok_label: Option<String>,
    folder: Option<PathBuf>,
    client_guid: Option<u128>,
) -> Common {
    Common {
        title,
        ok_label,
        folder,
        client_guid,
    }
}

/// 開啟檔案；取消回 `None`。`owner` 是父視窗的 `winId`；`filters` 是 `[(名稱, [樣式…])]`。
#[pyfunction]
#[pyo3(signature = (owner, *, title=None, ok_label=None, folder=None, client_guid=None, filters=Vec::new(), filter_index=0, file_name=None, multi=false))]
#[allow(clippy::too_many_arguments)]
pub fn file_open(
    py: Python<'_>,
    owner: isize,
    title: Option<String>,
    ok_label: Option<String>,
    folder: Option<PathBuf>,
    client_guid: Option<u128>,
    filters: Vec<(String, Vec<String>)>,
    filter_index: usize,
    file_name: Option<String>,
    multi: bool,
) -> PyResult<Option<Vec<PathBuf>>> {
    let o = OpenOptions {
        common: common(title, ok_label, folder, client_guid),
        filters: self::filters(filters),
        filter_index,
        file_name,
        multi,
    };
    py.detach(|| karastella_shell::open_files(owner, &o))
        .map_err(err)
}

/// 另存新檔；取消回 `None`，否則回 `(路徑, 選的篩選)`。
#[pyfunction]
#[pyo3(signature = (owner, *, title=None, ok_label=None, folder=None, client_guid=None, filters=Vec::new(), filter_index=0, file_name=None, default_extension=None, overwrite_prompt=true, check=None))]
#[allow(clippy::too_many_arguments)]
pub fn file_save(
    py: Python<'_>,
    owner: isize,
    title: Option<String>,
    ok_label: Option<String>,
    folder: Option<PathBuf>,
    client_guid: Option<u128>,
    filters: Vec<(String, Vec<String>)>,
    filter_index: usize,
    file_name: Option<String>,
    default_extension: Option<String>,
    overwrite_prompt: bool,
    check: Option<(String, bool)>,
) -> PyResult<Option<(PathBuf, usize, bool)>> {
    let o = SaveOptions {
        common: common(title, ok_label, folder, client_guid),
        filters: self::filters(filters),
        filter_index,
        file_name,
        default_extension,
        overwrite_prompt,
        check,
    };
    let r = py
        .detach(|| karastella_shell::save_file(owner, &o))
        .map_err(err)?;
    Ok(r.map(|s| (s.path, s.filter_index, s.checked)))
}

/// 選資料夾；取消回 `None`。
#[pyfunction]
#[pyo3(signature = (owner, *, title=None, ok_label=None, folder=None, client_guid=None))]
pub fn folder_pick(
    py: Python<'_>,
    owner: isize,
    title: Option<String>,
    ok_label: Option<String>,
    folder: Option<PathBuf>,
    client_guid: Option<u128>,
) -> PyResult<Option<PathBuf>> {
    let c = common(title, ok_label, folder, client_guid);
    py.detach(|| karastella_shell::pick_folder(owner, &c))
        .map_err(err)
}

/// 測試用（功能 `testing`）：在背景等掛在 `owner` 上的對話框出現，停一下再按確定或取消。
#[cfg(all(windows, feature = "testing"))]
#[pyclass(frozen)]
pub struct DialogDismisser {
    handle: std::sync::Mutex<Option<std::thread::JoinHandle<karastella_shell::testing::Seen>>>,
}

#[cfg(all(windows, feature = "testing"))]
#[pymethods]
impl DialogDismisser {
    #[new]
    #[pyo3(signature = (owner, press, linger_ms=300, timeout_ms=10_000))]
    pub fn new(owner: isize, press: &str, linger_ms: u64, timeout_ms: u64) -> PyResult<Self> {
        use karastella_shell::testing::{Press, dismiss_when_shown};
        let press = match press {
            "ok" => Press::Ok,
            "cancel" => Press::Cancel,
            _ => return Err(PyValueError::new_err("press 只能是 ok 或 cancel")),
        };
        let h = dismiss_when_shown(
            owner,
            press,
            std::time::Duration::from_millis(linger_ms),
            std::time::Duration::from_millis(timeout_ms),
        );
        Ok(Self {
            handle: std::sync::Mutex::new(Some(h)),
        })
    }

    /// 等它做完，回傳看到的樣子：`found`、`after_ms`、`title`、`ok_text`、`owner_disabled`、`foreground`、`posted`。
    pub fn join<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, pyo3::types::PyDict>> {
        let h = self
            .handle
            .lock()
            .map_err(|_| PyRuntimeError::new_err("lock"))?
            .take();
        let seen = match h {
            Some(h) => py.detach(|| h.join().unwrap_or_default()),
            None => karastella_shell::testing::Seen::default(),
        };
        let d = pyo3::types::PyDict::new(py);
        d.set_item("found", seen.found)?;
        d.set_item("after_ms", seen.after_ms)?;
        d.set_item("title", seen.title)?;
        d.set_item("owner_disabled", seen.owner_disabled)?;
        d.set_item("ok_text", seen.ok_text)?;
        d.set_item("foreground", seen.foreground)?;
        d.set_item("foreground_class", seen.foreground_class)?;
        d.set_item("foreground_ours", seen.foreground_ours)?;
        d.set_item("posted", seen.posted)?;
        Ok(d)
    }
}

/// 單一執行個體的伺服器。`start` 回 None＝已經有一個在執行，改當客戶端（[`instance_send`]）。
#[cfg(windows)]
#[pyclass(module = "karastella", frozen)]
pub struct InstanceServer {
    server: std::sync::Mutex<Option<karastella_shell::instance::Server>>,
    event: isize,
}

#[cfg(windows)]
#[pymethods]
impl InstanceServer {
    /// `app` 是 studio 或 lyrics（只能是小寫英文字母）。
    #[staticmethod]
    pub fn start(app: &str) -> PyResult<Option<Self>> {
        match karastella_shell::instance::Server::start(app).map_err(err)? {
            Some(s) => Ok(Some(Self {
                event: s.event_handle(),
                server: std::sync::Mutex::new(Some(s)),
            })),
            None => Ok(None),
        }
    }

    /// 給 `QWinEventNotifier` 的事件句柄（有新訊息時被設起來）。
    #[getter]
    pub fn event_handle(&self) -> isize {
        self.event
    }

    /// 取出排著的訊息：`[("activate", None, None), ("open", 路徑, 音檔或 None), ("open_settings", 頁或 None, None),
    /// ("open_options", 頁, None), ("import_embedded", 音檔, None), ("settings_changed", what, None)]`。
    pub fn take(&self) -> Vec<(String, Option<String>, Option<String>)> {
        use karastella_shell::instance::Message;
        let guard = self.server.lock();
        let Ok(Some(s)) = guard.as_deref() else {
            return Vec::new();
        };
        s.take()
            .into_iter()
            .map(|m| match m {
                Message::Activate => ("activate".to_string(), None, None),
                Message::Open { path, audio } => ("open".to_string(), Some(path), audio),
                Message::ImportEmbedded(a) => ("import_embedded".to_string(), Some(a), None),
                Message::OpenOptions(p) => ("open_options".to_string(), Some(p), None),
                Message::OpenSettings(p) => ("open_settings".to_string(), p, None),
                Message::SettingsChanged(w) => ("settings_changed".to_string(), Some(w), None),
            })
            .collect()
    }

    /// 驗證不過、丟掉的訊息數。
    #[getter]
    pub fn rejected(&self) -> u64 {
        self.server
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(karastella_shell::instance::Server::rejected))
            .unwrap_or(0)
    }

    /// 停止監聽、放出名稱（結束時）。
    pub fn close(&self, py: Python<'_>) {
        let s = self.server.lock().ok().and_then(|mut g| g.take());
        py.detach(move || drop(s));
    }
}

/// 全域熱鍵（design/lyrics-ui §3.5）：一條專用執行緒的 `RegisterHotKey`。按下時事件被設起來，`take` 取出 id。
#[cfg(windows)]
#[pyclass(module = "karastella", frozen)]
pub struct HotkeyServer {
    keys: std::sync::Mutex<Option<karastella_shell::hotkey::Hotkeys>>,
    event: isize,
}

#[cfg(windows)]
#[pymethods]
impl HotkeyServer {
    #[staticmethod]
    pub fn start(py: Python<'_>) -> PyResult<Self> {
        let h = py
            .detach(karastella_shell::hotkey::Hotkeys::start)
            .map_err(err)?;
        Ok(Self {
            event: h.event_handle(),
            keys: std::sync::Mutex::new(Some(h)),
        })
    }

    /// 給 `QWinEventNotifier` 的事件句柄（按下熱鍵時被設起來）。
    #[getter]
    pub fn event_handle(&self) -> isize {
        self.event
    }

    /// 註冊（同一個 id 已有的先放掉）：回 `ok`、`taken`（被佔用）、`invalid`（按鍵字串不認得）、`failed:<錯誤碼>`。
    /// `text` 是 Qt 的 PortableText（例：`Ctrl+Alt+L`）。
    pub fn register(&self, py: Python<'_>, id: i32, text: &str) -> String {
        use karastella_shell::hotkey::Outcome;
        let guard = self.keys.lock();
        let Ok(Some(h)) = guard.as_deref() else {
            return "failed:0".into();
        };
        match py.detach(|| h.register(id, text)) {
            Outcome::Ok => "ok".into(),
            Outcome::Taken => "taken".into(),
            Outcome::Invalid => "invalid".into(),
            Outcome::Failed(c) => format!("failed:{c}"),
        }
    }

    pub fn unregister(&self, py: Python<'_>, id: i32) {
        let guard = self.keys.lock();
        if let Ok(Some(h)) = guard.as_deref() {
            py.detach(|| h.unregister(id));
        }
    }

    /// 按鍵字串認不認得（不註冊）。
    #[staticmethod]
    pub fn valid(text: &str) -> bool {
        karastella_shell::hotkey::parse(text).is_some()
    }

    /// 取出按過的熱鍵 id（依序）。
    pub fn take(&self) -> Vec<i32> {
        let guard = self.keys.lock();
        match guard.as_deref() {
            Ok(Some(h)) => h.take(),
            _ => Vec::new(),
        }
    }

    /// 測試用：當作按下了 id（只投給自己的執行緒，不送任何輸入給別的程式）。
    pub fn simulate(&self, id: i32) {
        let guard = self.keys.lock();
        if let Ok(Some(h)) = guard.as_deref() {
            h.simulate(id);
        }
    }

    /// 全部放掉、結束執行緒。
    pub fn close(&self, py: Python<'_>) {
        let h = self.keys.lock().ok().and_then(|mut g| g.take());
        py.detach(move || drop(h));
    }
}

/// 送給已經在執行的那一個：`kind` 是 activate 或 open（open 要給絕對路徑）。
/// 送不出去時丟 OSError，`args[0]` 是原因：no_server、not_ours、os。
#[cfg(windows)]
#[pyfunction]
#[pyo3(signature = (app, kind, path=None, wait_ms=2000, audio=None, page=None, what=None))]
#[allow(clippy::too_many_arguments)]
pub fn instance_send(
    py: Python<'_>,
    app: &str,
    kind: &str,
    path: Option<String>,
    wait_ms: u64,
    audio: Option<String>,
    page: Option<String>,
    what: Option<String>,
) -> PyResult<()> {
    use karastella_shell::instance::{Message, SendError, send};
    let m = match (kind, path, audio, page, what) {
        ("activate", None, None, None, None) => Message::Activate,
        ("open", Some(p), a, None, None) => Message::Open { path: p, audio: a },
        ("import_embedded", None, Some(a), None, None) => Message::ImportEmbedded(a),
        ("open_options", None, None, Some(p), None) => Message::OpenOptions(p),
        ("open_settings", None, None, p, None) => Message::OpenSettings(p),
        ("settings_changed", None, None, None, Some(w)) => Message::SettingsChanged(w),
        _ => {
            return Err(PyValueError::new_err("kind 與欄位不合"));
        }
    };
    if !m.valid() {
        return Err(PyValueError::new_err(
            "訊息的欄位不合（路徑要是絕對路徑、頁的代號只能是小寫英數與底線）",
        ));
    }
    let app = app.to_string();
    let r = py.detach(move || send(&app, &m, std::time::Duration::from_millis(wait_ms)));
    r.map_err(|e| {
        let why = match e {
            SendError::NoServer => "no_server".to_string(),
            SendError::NotOurs => "not_ours".to_string(),
            SendError::Os(hr) => format!("os 0x{:08X}", hr as u32),
        };
        PyOSError::new_err((why.split(' ').next().unwrap_or("os").to_string(), why))
    })
}

// ───────────────────────── 捷徑與登入時啟動（sandbox-paths §4 的具名例外）

#[cfg(windows)]
fn sc_place(s: &str) -> PyResult<karastella_shell::shortcut::Place> {
    use karastella_shell::shortcut::Place;
    match s {
        "menu" => Ok(Place::Menu),
        "desktop" => Ok(Place::Desktop),
        "startup" => Ok(Place::Startup),
        _ => Err(PyValueError::new_err(format!("unknown place: {s}"))),
    }
}

#[cfg(windows)]
fn sc_app(s: &str) -> PyResult<karastella_shell::shortcut::App> {
    use karastella_shell::shortcut::App;
    match s {
        "studio" => Ok(App::Studio),
        "lyrics" => Ok(App::Lyrics),
        _ => Err(PyValueError::new_err(format!("unknown app: {s}"))),
    }
}

#[cfg(windows)]
fn sc_status(s: &karastella_shell::shortcut::Status) -> (String, Option<String>) {
    use karastella_shell::shortcut::Status;
    match s {
        Status::Missing => ("missing".into(), None),
        Status::Current => ("current".into(), None),
        Status::Stale(p) => ("stale".into(), Some(p.display().to_string())),
        Status::Other(p) => ("other".into(), Some(p.display().to_string())),
    }
}

/// （place, app, status, 目標）
#[cfg(windows)]
type ShortcutRow = (String, String, String, Option<String>);

/// 五個捷徑的狀態：[(place, app, status, 目標)]；status 是 missing／current／stale／other。
#[cfg(windows)]
#[pyfunction]
pub fn shortcut_state(py: Python<'_>, program_dir: PathBuf) -> PyResult<Vec<ShortcutRow>> {
    use karastella_shell::shortcut::{App, Place};
    let rows = py
        .detach(|| karastella_shell::shortcut::state(&program_dir))
        .map_err(err)?;
    Ok(rows
        .into_iter()
        .map(|(place, app, st)| {
            let p = match place {
                Place::Menu => "menu",
                Place::Desktop => "desktop",
                Place::Startup => "startup",
            };
            let a = match app {
                App::Studio => "studio",
                App::Lyrics => "lyrics",
            };
            let (s, t) = sc_status(&st);
            (p.into(), a.into(), s, t)
        })
        .collect())
}

/// 套用一個捷徑（只建／刪我們的；別人的同名捷徑回 other、不動）。回傳套用後的 (status, 目標)。
#[cfg(windows)]
#[pyfunction]
pub fn shortcut_apply(
    py: Python<'_>,
    program_dir: PathBuf,
    place: &str,
    app: &str,
    enable: bool,
) -> PyResult<(String, Option<String>)> {
    let (place, app) = (sc_place(place)?, sc_app(app)?);
    let st = py
        .detach(|| karastella_shell::shortcut::apply(&program_dir, place, app, enable))
        .map_err(err)?;
    Ok(sc_status(&st))
}
