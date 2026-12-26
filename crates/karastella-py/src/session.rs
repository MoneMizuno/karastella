//! 編輯模型的綁定：`karastella.Session`。
//!
//! - IR 只在 Rust；Python 拿歌詞表的列（`rows(i0, i1)` 只取看得到的）與摘要。
//! - `#[pyclass(frozen)]` 加 `Mutex`（避免 PyO3 的借用旗標讓按鍵失敗）。
//! - 開檔在 Rust 裡放開 GIL（讀檔、偵測、讀、辨識都可能要一點時間）。
//! - 失敗丟 `karastella.OpenFailed(種類, 代碼, args 的 JSON, 英文訊息)`：種類是 `io`（讀不到檔案）、`read`
//!   （ReadError）、`unknown`（認不出格式；args 是那幾條診斷的 JSON 清單）、`unavailable`（指定的外掛格式不能用）、
//!   `usage`（格式或編碼的代號不對）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use karastella_core::autoread::Piece;
use karastella_core::autoread::guess::{Confidence, Pick, Refused, Source as GuessSource};
use karastella_core::autoread::scan::Cjk;
use karastella_core::autoread::table::{self as autoread_table, Table as AutoTable};
use karastella_core::diag::Diagnostic;
use karastella_core::edit::actions::{Refusal, TimeAction};
use karastella_core::edit::groups::RowKind;
use karastella_core::edit::history::StepLabel;
use karastella_core::edit::open::{OpenFailure, OpenRequest, open_lyrics_with, open_project_with};
use karastella_core::edit::selection::{Selection, Station};
use karastella_core::edit::session::{
    AutoReadingRefusal, LegacyRefusal, LineKept, MetaRefusal, MetaSpec,
};
use karastella_core::edit::session::{
    ChangeSet, CrossChoice, FindOptions, FindScope, Fix, FollowRefusal, LineAction, LinePlan,
    LineRefusal, LoopRefusal, MarkKind, MarkRefusal, Move, MoveRefusal, MoveTarget, Order,
    ReadingCut, ReadingPlan, ReadingRefusal, RealignRefusal, RowView, SegAction, SegPlan,
    SegPlanRefusal, Session as CoreSession, SingerSpec, StallOptions, TapMove, TapRefusal,
    TapTarget, TextRefusal, TidyKind, TidyRefusal, TidyScope, TrackRefusal, TrackSpec, TransformOp,
    TransformParts, TransformRefusal, TransformScope, TransformWhat,
};
use karastella_core::edit::session::{
    ConventionRefusal, ItemRole, LineChoice, RecognitionStatus, RevertPlan, RevertRefusal,
    UnitState, item_role, track_labels,
};
use karastella_core::edit::session::{PasteHow, PasteTimesMode, TimeClipRefusal};
use karastella_core::edit::songrecord::{GroupRole, SongRecord, family_of_item};
use karastella_core::ir::Id;
use karastella_core::ir::TrackRole;
use karastella_core::plugins::host::{Calls, Found, Host, NoCalls};
use karastella_core::project::{ReadingDisplay, looks_like_project};
use karastella_core::recognize::Item;
use karastella_core::sandbox::ConfigDir;
use karastella_core::sandbox::{Policy, Sandbox};
use karastella_core::sandbox::{ReadFailure, read_any};
use karastella_core::segment::Rules;
use karastella_core::settings::{Settings, store};
use karastella_plugin_runtime::registry::Registry;
use pyo3::exceptions::PyException;
use pyo3::prelude::*;
use pyo3::types::PyDict;

pyo3::create_exception!(karastella, OpenFailed, PyException);
pyo3::create_exception!(karastella, SaveFailed, PyException);
pyo3::create_exception!(karastella, EditRefused, PyException);
// 匯出被擋下（WriteError）：(代碼, 參數的 JSON, 位置的數目, 英文說明)
pyo3::create_exception!(karastella, ExportBlocked, PyException);

/// 用 `plugins`（沒有時只認內建格式）做一件要用到外掛宿主的事。
fn with_host<R>(
    plugins: Option<&Py<crate::plugins::Plugins>>,
    f: impl FnOnce(&Host<'_>) -> R,
) -> R {
    let calls_holder = NoCalls;
    let registry = plugins.and_then(|p| p.get().registry.as_deref());
    let calls: &dyn Calls = match registry {
        Some(r) => r,
        None => &calls_holder,
    };
    let host = Host::new(registry.into_iter().flat_map(Registry::descriptors), calls);
    f(&host)
}

fn newline_of(s: &str) -> PyResult<karastella_core::formats::write::LineEnding> {
    use karastella_core::formats::write::LineEnding;
    match s {
        "lf" => Ok(LineEnding::Lf),
        "crlf" => Ok(LineEnding::Crlf),
        "cr" => Ok(LineEnding::Cr),
        other => Err(pyo3::exceptions::PyValueError::new_err(format!(
            "unknown newline `{other}`"
        ))),
    }
}

fn newline_str(n: karastella_core::formats::write::LineEnding) -> &'static str {
    use karastella_core::formats::write::LineEnding;
    match n {
        LineEnding::Lf => "lf",
        LineEnding::Crlf => "crlf",
        LineEnding::Cr => "cr",
    }
}

fn bad_value(what: &str, v: &str) -> PyErr {
    pyo3::exceptions::PyValueError::new_err(format!("unknown {what} `{v}`"))
}

/// 匯出的讀音：`ruby`、`dual_line`、`both`、`none`（design/dialogs §3.1）。
fn reading_of(s: &str) -> PyResult<karastella_core::formats::write::ReadingOutput> {
    use karastella_core::formats::write::ReadingOutput as R;
    Ok(match s {
        "ruby" => R::Ruby,
        "dual_line" => R::DualLine,
        "both" => R::Both,
        "none" => R::None,
        v => return Err(bad_value("reading", v)),
    })
}

fn reading_str(r: karastella_core::formats::write::ReadingOutput) -> &'static str {
    use karastella_core::formats::write::ReadingOutput as R;
    match r {
        R::Ruby => "ruby",
        R::DualLine => "dual_line",
        R::Both => "both",
        R::None => "none",
    }
}

/// 匯出的翻譯：`inline`、`separate`、`none`。
fn translation_of(s: &str) -> PyResult<karastella_core::formats::write::TranslationOutput> {
    use karastella_core::formats::write::TranslationOutput as T;
    Ok(match s {
        "inline" => T::Inline,
        "separate" => T::Separate,
        "none" => T::None,
        v => return Err(bad_value("translation", v)),
    })
}

fn translation_str(t: karastella_core::formats::write::TranslationOutput) -> &'static str {
    use karastella_core::formats::write::TranslationOutput as T;
    match t {
        T::Inline => "inline",
        T::Separate => "separate",
        T::None => "none",
    }
}

/// 要輸出的翻譯軌、羅馬字軌：`auto`、`all`、`track:<軌 id>`（只有這一條翻譯軌與羅馬字軌）。
fn tracks_of(s: &str) -> PyResult<karastella_core::formats::write::TrackSelect> {
    karastella_core::formats::write::TrackSelect::parse(s).ok_or_else(|| bad_value("tracks", s))
}

fn tracks_str(t: karastella_core::formats::write::TrackSelect) -> String {
    t.key()
}

/// 小數位數：`auto` 或 `0`～`3`。
fn decimals_of(s: &str) -> PyResult<karastella_core::formats::write::Decimals> {
    use karastella_core::formats::write::Decimals as D;
    Ok(match s {
        "auto" => D::Auto,
        "0" => D::Fixed(0),
        "1" => D::Fixed(1),
        "2" => D::Fixed(2),
        "3" => D::Fixed(3),
        v => return Err(bad_value("decimals", v)),
    })
}

fn decimals_str(d: karastella_core::formats::write::Decimals) -> String {
    use karastella_core::formats::write::Decimals as D;
    match d {
        D::Auto => "auto".to_string(),
        D::Fixed(n) => n.to_string(),
    }
}

/// 演唱者前綴：`keep`、`rebuild`、`none`。
fn prefix_of(s: &str) -> PyResult<karastella_core::formats::write::PrefixOutput> {
    use karastella_core::formats::write::PrefixOutput as P;
    Ok(match s {
        "keep" => P::Keep,
        "rebuild" => P::Rebuild,
        "none" => P::None,
        v => return Err(bad_value("prefix", v)),
    })
}

fn prefix_str(p: karastella_core::formats::write::PrefixOutput) -> &'static str {
    use karastella_core::formats::write::PrefixOutput as P;
    match p {
        P::Keep => "keep",
        P::Rebuild => "rebuild",
        P::None => "none",
    }
}

/// 位元組的格式與編碼（下次開這個檔時會採用的；design/dialogs §9.3 的紀錄轉移）。認不出格式時 None。
#[pyfunction]
#[pyo3(signature = (data, ext, plugins=None))]
pub fn detect_bytes(
    py: Python<'_>,
    data: &[u8],
    ext: &str,
    plugins: Option<Py<crate::plugins::Plugins>>,
) -> Option<(String, String)> {
    let bytes = data.to_vec();
    let ext = ext.to_ascii_lowercase();
    py.detach(|| {
        with_host(plugins.as_ref(), |host| {
            let d = host.detect(&bytes, &ext, karastella_core::encoding::Options::default());
            d.format.map(|f| {
                (
                    f.as_str().to_string(),
                    d.encoding.encoding.name().to_ascii_lowercase(),
                )
            })
        })
    })
}

/// 交給 reader 的位元組的 SHA-256（記住的編碼的鍵，encoding-detection §7.3）。
fn sha256_hex(bytes: &[u8]) -> String {
    karastella_core::project::audio::sha256_hex(bytes, &mut |_| true).unwrap_or_default()
}

/// 這個檔記住的（編碼, 格式）：`records/encoding.json` 裡鍵是 `{"sha256": …}`、值是
/// `{"encoding": 標籤（選填）, "format": 格式 id（選填）}`。看不懂的標籤（含 replacement、x-user-defined）略過。
fn remembered_encoding(
    config_dir: Option<&Path>,
    bytes: &[u8],
) -> Option<(
    Option<&'static karastella_core::encoding::EncodingRef>,
    Option<Found>,
)> {
    let dir = ConfigDir::open(config_dir?, false).ok()?;
    let records = karastella_core::settings::files::load_records(
        &dir,
        karastella_core::settings::files::RecordKind::Encoding,
    );
    let mut key = serde_json::Map::new();
    key.insert(
        "sha256".into(),
        serde_json::Value::String(sha256_hex(bytes)),
    );
    let v = &records.get(&key)?.value;
    let e = v
        .get("encoding")
        .and_then(|e| e.as_str())
        .and_then(karastella_core::encoding::parse_label);
    let f = v
        .get("format")
        .and_then(|f| f.as_str())
        .and_then(Found::parse);
    (e.is_some() || f.is_some()).then_some((e, f))
}

/// 「以指定方式重新開啟」要的資料（design/dialogs §3；encoding-detection §7.1）：經沙箱唯讀讀取。回
/// `{sha256, detected, level, method, overridden, choices: [(標籤, 換掉幾處, 常用段?)], formats: [(格式 id, 分數)],
/// remembered: {encoding, format} 或 None}`。整份算換掉幾處，大檔要一點時間（放在背景執行緒呼叫）。
#[pyfunction]
#[pyo3(signature = (path, plugins=None, config_dir=None))]
pub fn reopen_report<'py>(
    py: Python<'py>,
    path: PathBuf,
    plugins: Option<Py<crate::plugins::Plugins>>,
    config_dir: Option<PathBuf>,
) -> PyResult<Bound<'py, PyDict>> {
    use karastella_core::edit::reopen::{encoding_report, format_scores};
    let (sha, report, formats, remembered) = py.detach(|| {
        let settings = settings_of(config_dir.as_deref());
        let bytes = read_any(
            &path,
            karastella_core::project::read_limit(&path, settings.limits.file_bytes),
        )
        .map_err(|e| {
            pyo3::exceptions::PyOSError::new_err(match e {
                ReadFailure::TooLarge { .. } => "limit.file_size".to_string(),
                ReadFailure::Io(e) => e.code.to_string(),
            })
        })?;
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let formats = with_host(plugins.as_ref(), |host| {
            format_scores(host, &bytes, &ext, None)
                .into_iter()
                .map(|(f, s)| (f.as_str().to_string(), s))
                .collect::<Vec<_>>()
        });
        let remembered = remembered_encoding(config_dir.as_deref(), &bytes);
        Ok::<_, PyErr>((
            sha256_hex(&bytes),
            encoding_report(&bytes),
            formats,
            remembered,
        ))
    })?;
    let d = PyDict::new(py);
    d.set_item("sha256", sha)?;
    d.set_item("detected", report.detected)?;
    d.set_item(
        "level",
        report.level.map(karastella_core::encoding::Level::name),
    )?;
    d.set_item("method", method_name(report.method))?;
    d.set_item("overridden", report.overridden)?;
    let choices: Vec<(String, usize, bool)> = report
        .choices
        .into_iter()
        .map(|c| (c.label, c.replaced, c.common))
        .collect();
    d.set_item("choices", choices)?;
    d.set_item("formats", formats)?;
    match remembered {
        Some((e, f)) => {
            let r = PyDict::new(py);
            r.set_item("encoding", e.map(karastella_core::encoding::label))?;
            r.set_item("format", f.map(|f| f.as_str().to_string()))?;
            d.set_item("remembered", r)?;
        }
        None => d.set_item("remembered", py.None())?,
    }
    Ok(d)
}

/// 前 `lines` 行的預覽（「以指定方式重新開啟」；`encoding` 是 None 時照自動偵測；BOM 和選的編碼不一致時照內容顯示）。
#[pyfunction]
#[pyo3(signature = (path, encoding=None, lines=20, config_dir=None))]
pub fn reopen_preview(
    py: Python<'_>,
    path: PathBuf,
    encoding: Option<String>,
    lines: usize,
    config_dir: Option<PathBuf>,
) -> PyResult<String> {
    let enc = match encoding.as_deref() {
        Some(e) => Some(karastella_core::encoding::parse_label(e).ok_or_else(|| {
            pyo3::exceptions::PyValueError::new_err(format!("unknown encoding `{e}`"))
        })?),
        None => None,
    };
    py.detach(|| {
        let settings = settings_of(config_dir.as_deref());
        let bytes = read_any(
            &path,
            karastella_core::project::read_limit(&path, settings.limits.file_bytes),
        )
        .map_err(|e| {
            pyo3::exceptions::PyOSError::new_err(match e {
                ReadFailure::TooLarge { .. } => "limit.file_size".to_string(),
                ReadFailure::Io(e) => e.code.to_string(),
            })
        })?;
        Ok(karastella_core::edit::reopen::preview(&bytes, enc, lines))
    })
}

fn method_name(m: karastella_core::encoding::Method) -> &'static str {
    use karastella_core::encoding::Method;
    match m {
        Method::Specified => "specified",
        Method::Remembered => "remembered",
        Method::Bom => "bom",
        Method::Container => "container",
        Method::Format => "format",
        Method::Detected => "detected",
        Method::Fallback => "fallback",
    }
}

/// 檔案的格式與編碼（批次轉換的來源清單；design/dialogs §9.1）：經沙箱唯讀讀取。回
/// `(格式或 None, 編碼, 信心級距或 None, 決定方式)`；信心級距是 guess、probable、likely、certain（只有自動偵測時有）。
/// 讀不到或超過上限時丟 `OSError`（args 是原因）。
#[pyfunction]
#[pyo3(signature = (path, plugins=None, config_dir=None))]
pub fn detect_path(
    py: Python<'_>,
    path: PathBuf,
    plugins: Option<Py<crate::plugins::Plugins>>,
    config_dir: Option<PathBuf>,
) -> PyResult<(Option<String>, String, Option<&'static str>, &'static str)> {
    use karastella_core::encoding::Method;
    py.detach(|| {
        let settings = settings_of(config_dir.as_deref());
        let bytes = read_any(
            &path,
            karastella_core::project::read_limit(&path, settings.limits.file_bytes),
        )
        .map_err(|e| {
            pyo3::exceptions::PyOSError::new_err(match e {
                ReadFailure::TooLarge { .. } => "limit.file_size".to_string(),
                other => format!("{other:?}"),
            })
        })?;
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        Ok(with_host(plugins.as_ref(), |host| {
            let d = host.detect(&bytes, &ext, karastella_core::encoding::Options::default());
            let method = match d.encoding.method {
                Method::Specified => "specified",
                Method::Remembered => "remembered",
                Method::Bom => "bom",
                Method::Container => "container",
                Method::Format => "format",
                Method::Detected => "detected",
                Method::Fallback => "fallback",
            };
            (
                d.format.map(|f| f.as_str().to_string()),
                d.encoding.encoding.name().to_ascii_lowercase(),
                d.encoding.level.map(karastella_core::encoding::Level::name),
                method,
            )
        }))
    })
}

/// 資料夾裡副檔名在 `exts`（小寫、不含點）的檔（批次轉換、多版本對齊的「加入資料夾」）：核心的 `scan::files_with`。
/// 回 `(檔案, 讀不了而略過的子資料夾數)`；`stop`（沒有參數、回布林）每進一個資料夾問一次，回 True 就不列了、回 None。
#[pyfunction]
#[pyo3(signature = (folder, exts, recursive=false, stop=None))]
pub fn list_files(
    py: Python<'_>,
    folder: PathBuf,
    exts: Vec<String>,
    recursive: bool,
    stop: Option<Py<PyAny>>,
) -> PyResult<Option<(Vec<PathBuf>, usize)>> {
    py.detach(|| {
        let asked = || {
            stop.as_ref().is_some_and(|f| {
                Python::attach(|py| {
                    // 問的時候出錯就停下來，不要列個沒完
                    f.call0(py).and_then(|v| v.is_truthy(py)).unwrap_or(true)
                })
            })
        };
        karastella_core::scan::files_with(&folder, &exts, recursive, &asked)
            .map(|r| r.map(|l| (l.files, l.skipped)))
            .map_err(|e| pyo3::exceptions::PyOSError::new_err(format!("{e:?}")))
    })
}

/// 經沙箱寫檔（只寫工作目錄，先寫暫存檔再改名）：`files` 是 [(路徑, 位元組)]；`make_parents` 時先建上層資料夾（只在工作目錄裡）。
/// 回原本是連結、存檔後變成一般檔案的那幾個（sandbox-paths §3.2）。失敗丟 `SaveFailed`。
#[pyfunction]
#[pyo3(signature = (workdir, files, config_dir=None, make_parents=false))]
pub fn write_files(
    py: Python<'_>,
    workdir: PathBuf,
    files: Vec<(PathBuf, Vec<u8>)>,
    config_dir: Option<PathBuf>,
    make_parents: bool,
) -> PyResult<Vec<PathBuf>> {
    py.detach(|| {
        let mut links = Vec::new();
        let policy = Policy {
            config_dir,
            broad_confirmed: true,
            ..Policy::default()
        };
        let sandbox = Sandbox::open(&workdir, &policy).map_err(|e| {
            SaveFailed::new_err((e.code.to_string(), workdir.clone(), e.to_string()))
        })?;
        for (path, bytes) in &files {
            // 批次轉換的輸出資料夾：還沒有時建起來（只在工作目錄裡）
            if make_parents && let Some(parent) = path.parent() {
                sandbox.create_dir_all(parent).map_err(|e| {
                    SaveFailed::new_err((e.code.to_string(), parent.to_path_buf(), e.to_string()))
                })?;
            }
            let note = sandbox.write_atomic(path, bytes).map_err(|e| {
                SaveFailed::new_err((e.code.to_string(), path.clone(), e.to_string()))
            })?;
            if note.replaced_link {
                links.push(path.clone());
            }
        }
        Ok(links)
    })
}

/// 自動存檔的 `work.autosave`（復原清單用；design/dialogs §3.2）：`(工作階段 id, 原來的檔的種類, 原來的檔, 寫的時間)`；
/// 種類是 `none`、`project`、`lyrics`。不是自動存檔、讀不到或壞了時 None（唯讀，舊的工作目錄也可以）。
#[pyfunction]
pub fn autosave_peek(
    py: Python<'_>,
    path: PathBuf,
) -> Option<(String, &'static str, Option<PathBuf>, String)> {
    use karastella_core::project::autosave::{Origin, peek};
    let limits = karastella_core::project::Limits::current();
    let info = py.detach(|| {
        let bytes = read_any(&path, Settings::default().limits.file_bytes).ok()?;
        peek(&bytes, &limits).ok().flatten()
    })?;
    let (kind, origin) = match info.origin {
        Origin::None => ("none", None),
        Origin::Project(p) => ("project", Some(p)),
        Origin::Lyrics(p) => ("lyrics", Some(p)),
    };
    Some((info.session_id, kind, origin, info.saved_at))
}

/// 刪掉工作目錄 `autosave/` 裡的一份自動存檔（`name` 是檔名；沙箱的具名刪除，sandbox-paths §3.6）。
/// 失敗丟 `SaveFailed`。
#[pyfunction]
#[pyo3(signature = (workdir, name, config_dir=None))]
pub fn autosave_remove(
    py: Python<'_>,
    workdir: PathBuf,
    name: String,
    config_dir: Option<PathBuf>,
) -> PyResult<()> {
    py.detach(|| {
        let policy = Policy {
            config_dir,
            broad_confirmed: true,
            ..Policy::default()
        };
        let shown = workdir
            .join(karastella_core::project::autosave::DIR)
            .join(&name);
        let sandbox = Sandbox::open(&workdir, &policy)
            .map_err(|e| SaveFailed::new_err((e.code.to_string(), shown.clone(), e.to_string())))?;
        sandbox
            .remove(&karastella_core::sandbox::RemoveOp::AutosaveFile(
                PathBuf::from(&name),
            ))
            .map_err(|e| SaveFailed::new_err((e.code.to_string(), shown, e.to_string())))
    })
}

/// 自動存檔要寫的專案（主執行緒取，`write` 在背景執行緒寫）。
#[pyclass(module = "karastella", frozen)]
pub struct AutosaveSnapshot {
    project: karastella_core::project::Project,
    name: String,
}

#[pymethods]
impl AutosaveSnapshot {
    /// 寫到 `workdir/autosave/<工作階段 id>.kstproj`（沙箱；先寫暫存檔再改名取代同一份）。回寫到的路徑；
    /// 失敗丟 `SaveFailed`。
    #[pyo3(signature = (workdir, config_dir=None))]
    pub fn write(
        &self,
        py: Python<'_>,
        workdir: PathBuf,
        config_dir: Option<PathBuf>,
    ) -> PyResult<PathBuf> {
        py.detach(|| {
            let dir = workdir.join(karastella_core::project::autosave::DIR);
            let dest = dir.join(&self.name);
            let bytes = self
                .project
                .write_to(&karastella_core::project::Limits::current(), Some(&dest))
                .map_err(|m| SaveFailed::new_err(("project.write".to_string(), dest.clone(), m)))?;
            let policy = Policy {
                config_dir,
                broad_confirmed: true,
                ..Policy::default()
            };
            let failed = |e: karastella_core::sandbox::IoError| {
                SaveFailed::new_err((e.code.to_string(), dest.clone(), e.to_string()))
            };
            let sandbox = Sandbox::open(&workdir, &policy).map_err(failed)?;
            sandbox.create_dir_all(&dir).map_err(failed)?;
            sandbox.write_atomic(&dest, &bytes).map_err(failed)?;
            Ok(dest.clone())
        })
    }
}

/// 要存的專案（[`Session::save_begin`] 取，`write` 在背景執行緒組檔、寫檔）。
#[pyclass(module = "karastella", frozen)]
pub struct SaveSnapshot {
    project: karastella_core::project::Project,
    path: PathBuf,
}

#[pymethods]
impl SaveSnapshot {
    /// 經沙箱寫到工作目錄裡（先寫暫存檔再改名取代；放開 GIL）。回原本是不是連結（存檔後變成一般檔案）。失敗丟 `SaveFailed`。
    #[pyo3(signature = (workdir, config_dir=None))]
    pub fn write(
        &self,
        py: Python<'_>,
        workdir: PathBuf,
        config_dir: Option<PathBuf>,
    ) -> PyResult<bool> {
        let bytes = py
            .detach(|| {
                let limits = karastella_core::project::Limits::current();
                self.project.write_to(&limits, Some(&self.path))
            })
            .map_err(|m| {
                SaveFailed::new_err(("project.write".to_string(), self.path.clone(), m))
            })?;
        write_project(py, &self.path, &workdir, config_dir, &bytes)
    }
}

fn source_refused(r: karastella_core::edit::session::SourceRefusal) -> PyErr {
    use karastella_core::edit::session::SourceRefusal as R;
    EditRefused::new_err(match r {
        R::ReadOnly => "read_only".to_string(),
        R::Write(c) => format!("source_write:{c}"),
        R::Read(c) => format!("source_read:{c}"),
        R::Unchanged => "source_unchanged".to_string(),
        R::Stale => "stale_plan".to_string(),
    })
}

fn diags_json(list: &[Diagnostic]) -> String {
    serde_json::to_string(list).unwrap_or_else(|_| "[]".into())
}

fn failed(kind: &str, code: &str, args: String, message: String) -> PyErr {
    OpenFailed::new_err((kind.to_string(), code.to_string(), args, message))
}

/// 設定資料夾的設定（沒有或讀不到時用預設值；開檔唯讀不寫）。
pub(crate) fn settings_of(config_dir: Option<&Path>) -> Settings {
    config_dir
        .and_then(|p| ConfigDir::open(p, false).ok())
        .map(|dir| Settings::resolve(&[&store::load(&dir).layer]))
        .unwrap_or_default()
}

/// 全域那一層疊上專案覆寫（settings §4；選項的「只用在本專案」）。
fn settings_with(
    config_dir: Option<&Path>,
    project: &karastella_core::settings::Layer,
) -> Settings {
    let global = config_dir
        .and_then(|p| ConfigDir::open(p, false).ok())
        .map(|dir| store::load(&dir).layer)
        .unwrap_or_default();
    Settings::resolve(&[&global, project])
}

fn project_setting_refused(r: karastella_core::edit::session::ProjectSettingRefusal) -> PyErr {
    use karastella_core::edit::session::ProjectSettingRefusal as R;
    EditRefused::new_err(match r {
        R::ReadOnly => "read_only",
        R::NotOverridable => "not_overridable",
        R::Invalid => "invalid_value",
        R::Unchanged => "unchanged",
    })
}

fn inside(path: &Path, workdir: &Path) -> bool {
    match (std::fs::canonicalize(path), std::fs::canonicalize(workdir)) {
        (Ok(p), Ok(w)) => p.starts_with(w),
        _ => false,
    }
}

fn role_of(s: &str) -> PyResult<TrackRole> {
    Ok(match s {
        "main" => TrackRole::Main,
        "translation" => TrackRole::Translation,
        "romanization" => TrackRole::Romanization,
        "simultaneous" => TrackRole::Simultaneous,
        other => {
            return Err(pyo3::exceptions::PyValueError::new_err(format!(
                "unknown track role `{other}`"
            )));
        }
    })
}

fn part_of(s: Option<&str>) -> PyResult<Option<karastella_core::ir::Part>> {
    use karastella_core::ir::Part;
    Ok(match s {
        None | Some("") => None,
        Some("lead") => Some(Part::Lead),
        Some("backing") => Some(Part::Backing),
        Some("adlib") => Some(Part::Adlib),
        Some("chorus") => Some(Part::Chorus),
        Some(other) => {
            return Err(pyo3::exceptions::PyValueError::new_err(format!(
                "unknown part `{other}`"
            )));
        }
    })
}

fn part_str(p: Option<karastella_core::ir::Part>) -> Option<&'static str> {
    use karastella_core::ir::Part;
    p.map(|p| match p {
        Part::Lead => "lead",
        Part::Backing => "backing",
        Part::Adlib => "adlib",
        Part::Chorus => "chorus",
    })
}

fn meta_refused(r: MetaRefusal) -> PyErr {
    EditRefused::new_err(match r {
        MetaRefusal::ReadOnly => "read_only",
        MetaRefusal::Unchanged => "meta_unchanged",
        MetaRefusal::Stale => "stale_plan",
    })
}

fn credit_role_of(s: &str) -> PyResult<karastella_core::ir::CreditRole> {
    use karastella_core::ir::CreditRole;
    Ok(match s {
        "lyrics" => CreditRole::Lyrics,
        "music" => CreditRole::Music,
        "arrange" => CreditRole::Arrange,
        "vocal" => CreditRole::Vocal,
        "source" => CreditRole::Source,
        "other" => CreditRole::Other,
        other => {
            return Err(pyo3::exceptions::PyValueError::new_err(format!(
                "unknown credit role `{other}`"
            )));
        }
    })
}

fn credit_role_str(r: karastella_core::ir::CreditRole) -> &'static str {
    use karastella_core::ir::CreditRole;
    match r {
        CreditRole::Lyrics => "lyrics",
        CreditRole::Music => "music",
        CreditRole::Arrange => "arrange",
        CreditRole::Vocal => "vocal",
        CreditRole::Source => "source",
        CreditRole::Other => "other",
    }
}

fn mark_refused(r: MarkRefusal) -> PyErr {
    EditRefused::new_err(match r {
        MarkRefusal::ReadOnly => "read_only",
        MarkRefusal::NoSelection => "no_selection",
        MarkRefusal::NotMarkTrack => "not_mark_track",
        MarkRefusal::NoSinger => "no_singer",
        MarkRefusal::EmptyName => "singer_empty_name",
        MarkRefusal::DuplicateName => "singer_duplicate_name",
        MarkRefusal::BadColor => "singer_bad_color",
        MarkRefusal::Unchanged => "mark_unchanged",
    })
}

/// 演唱者標示的參數（singer-display §4）：`style` None＝不標；`plate_color`｜`plate`｜`color`｜`text`。
fn singer_opts(
    style: Option<&str>,
    single: bool,
    merged: bool,
    first: &str,
    chorus: &str,
    colors: std::collections::HashMap<String, String>,
    palette: Vec<String>,
) -> Option<karastella_core::display::Singers> {
    use karastella_core::display::singers::{hex, name_key};
    let style = style?;
    let mut o = karastella_core::display::Singers {
        style: karastella_core::display::SingerStyle::from_key(Some(style)),
        single,
        merged,
        ..Default::default()
    };
    if let Some(c) = hex(first) {
        o.first = c;
    }
    if let Some(c) = hex(chorus) {
        o.chorus = c;
    }
    // 樣式包設的色盤（沒設時用內建的）
    let palette: Vec<String> = palette.iter().filter_map(|c| hex(c)).collect();
    if !palette.is_empty() {
        o.palette = palette;
    }
    for (name, c) in colors {
        if let Some(c) = hex(&c) {
            o.table.insert(name_key(&name), c);
        }
    }
    Some(o)
}

fn singer_kind_of(s: &str) -> PyResult<karastella_core::ir::SingerKind> {
    use karastella_core::ir::SingerKind;
    Ok(match s {
        "person" => SingerKind::Person,
        "group" => SingerKind::Group,
        "all" => SingerKind::All,
        other => {
            return Err(pyo3::exceptions::PyValueError::new_err(format!(
                "unknown singer kind `{other}`"
            )));
        }
    })
}

fn singer_kind_str(k: karastella_core::ir::SingerKind) -> &'static str {
    use karastella_core::ir::SingerKind;
    match k {
        SingerKind::Person => "person",
        SingerKind::Group => "group",
        SingerKind::All => "all",
    }
}

fn track_refused(r: TrackRefusal) -> PyErr {
    EditRefused::new_err(match r {
        TrackRefusal::ReadOnly => "read_only",
        TrackRefusal::NoSelection => "no_selection",
        TrackRefusal::MainTrack => "main_track",
        TrackRefusal::NotOneLine => "not_one_line",
        TrackRefusal::BadTarget => "bad_target",
        TrackRefusal::BadLang => "bad_lang",
        TrackRefusal::AlreadyPaired => "already_paired",
        TrackRefusal::Unchanged => "unchanged",
        TrackRefusal::Stale => "stale_plan",
    })
}

fn reading_refused(r: ReadingRefusal) -> PyErr {
    EditRefused::new_err(match r {
        ReadingRefusal::ReadOnly => "read_only",
        ReadingRefusal::NoSelection => "no_selection",
        ReadingRefusal::NotReadingTrack => "not_reading_track",
        ReadingRefusal::NoUnaligned => "no_unaligned",
        ReadingRefusal::NotAligned => "kana_not_aligned",
        ReadingRefusal::Unchanged => "reading_unchanged",
        ReadingRefusal::OnlyUnaligned => "only_unaligned",
        ReadingRefusal::CrossLine => "ruby_cross_line",
        ReadingRefusal::HasUnaligned => "ruby_has_unaligned",
        ReadingRefusal::BadRange => "ruby_bad_range",
        ReadingRefusal::BadTime => "ruby_bad_time",
        ReadingRefusal::BadSplit => "reading_bad_split",
        ReadingRefusal::Stale => "stale_plan",
    })
}

fn reading_plan_dict<'py>(py: Python<'py>, p: &ReadingPlan) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("revision", p.revision)?;
    d.set_item(
        "to",
        p.to.map(|t| match t {
            karastella_core::ir::ReadingTiming::Shared => "shared",
            karastella_core::ir::ReadingTiming::Independent => "independent",
        }),
    )?;
    let timing: Vec<_> = p
        .timing
        .iter()
        .map(|x| (x.line.get(), x.text.clone(), x.lost, x.written, x.skipped))
        .collect();
    d.set_item("timing", timing)?;
    let aligned: Vec<_> = p
        .aligned
        .iter()
        .map(|(l, t, ok, lost)| (l.get(), t.clone(), *ok, *lost))
        .collect();
    d.set_item("aligned", aligned)?;
    d.set_item("unmatched", p.unmatched.clone())?;
    d.set_item("units", p.units.clone())?;
    d.set_item("unread", p.unread)?;
    d.set_item("overwritten", p.overwritten)?;
    d.set_item("lost", p.lost)?;
    d.set_item("needs_review", p.needs_review)?;
    Ok(d)
}

fn realign_refused(r: RealignRefusal) -> PyErr {
    EditRefused::new_err(match r {
        RealignRefusal::ReadOnly => "read_only",
        RealignRefusal::NoSelection => "no_selection",
        RealignRefusal::MainTrack => "main_track_realign",
        RealignRefusal::Unchanged => "realign_unchanged",
        RealignRefusal::Stale => "stale_plan",
    })
}

fn follow_refused(r: FollowRefusal) -> PyErr {
    EditRefused::new_err(match r {
        FollowRefusal::ReadOnly => "read_only",
        FollowRefusal::NoSelection => "no_selection",
        FollowRefusal::NotTranslation => "not_translation_track",
        FollowRefusal::Unchanged => "follow_unchanged",
        FollowRefusal::Stale => "stale_plan",
    })
}

fn timeclip_refused(r: TimeClipRefusal) -> PyErr {
    EditRefused::new_err(match r {
        TimeClipRefusal::ReadOnly => "read_only",
        TimeClipRefusal::NoSelection => "no_selection",
        TimeClipRefusal::NoTimes => "no_times_to_copy",
        TimeClipRefusal::Empty => "no_time_clip",
        TimeClipRefusal::NoTargetTime => "no_target_time",
        TimeClipRefusal::Negative => "negative_after_shift",
        TimeClipRefusal::NoMatch => "paste_times_nomatch",
        TimeClipRefusal::SegmentMismatch => "paste_times_segments",
        TimeClipRefusal::Unchanged => "paste_times_unchanged",
        TimeClipRefusal::Stale => "stale_plan",
    })
}

fn move_refused(r: MoveRefusal) -> PyErr {
    match r {
        MoveRefusal::BadSpec(t) => track_refused(t),
        _ => EditRefused::new_err(match r {
            MoveRefusal::ReadOnly => "read_only",
            MoveRefusal::NoSelection => "no_selection",
            MoveRefusal::BadTarget => "bad_target_track",
            MoveRefusal::NothingToMove => "nothing_to_move",
            MoveRefusal::Stale | MoveRefusal::BadSpec(_) => "stale_plan",
        }),
    }
}

#[allow(clippy::too_many_arguments)]
fn track_spec(
    role: &str,
    name: Option<String>,
    lang: Option<String>,
    scheme: Option<String>,
    part: Option<&str>,
    order: Option<usize>,
) -> PyResult<TrackSpec> {
    Ok(TrackSpec {
        role: role_of(role)?,
        name,
        lang,
        scheme,
        default_part: part_of(part)?,
        order,
    })
}

fn role_str(r: TrackRole) -> &'static str {
    match r {
        TrackRole::Main => "main",
        TrackRole::Translation => "translation",
        TrackRole::Romanization => "romanization",
        TrackRole::Simultaneous => "simultaneous",
    }
}

fn kind_str(k: RowKind) -> &'static str {
    match k {
        RowKind::Main => "main",
        RowKind::Reading => "reading",
        RowKind::Simultaneous => "simultaneous",
        RowKind::Translation => "translation",
        RowKind::Romanization => "romanization",
    }
}

/// 一列 → Python 的 tuple（欄位順序見 `Session.rows` 的說明）。
type UnitTuple = (u32, String, Option<i64>, Option<i64>, Option<String>);
type LabelTuple = (&'static str, Option<String>, usize, usize);
type RowTuple = (
    &'static str,
    u32,
    u32,
    usize,
    Option<LabelTuple>,
    Option<i64>,
    Vec<String>,
    Vec<UnitTuple>,
    Option<String>,
    Option<String>,
    Option<i64>,
);

impl Session {
    /// 要寫的專案內容與當下的修訂號（同一把鎖裡取，兩者一致）。
    fn snapshot_for_save(&self, path: &std::path::Path) -> PyResult<(Vec<u8>, u64)> {
        let s = self.lock();
        let bytes = s.project_bytes_for(Some(path)).map_err(|m| {
            SaveFailed::new_err(("project.write".to_string(), path.to_path_buf(), m))
        })?;
        Ok((bytes, s.revision()))
    }
}

/// 經沙箱把專案寫到工作目錄裡（寫的時候放開 GIL）。回原本是不是連結。
fn write_project(
    py: Python<'_>,
    path: &std::path::Path,
    workdir: &std::path::Path,
    config_dir: Option<PathBuf>,
    bytes: &[u8],
) -> PyResult<bool> {
    py.detach(|| {
        let policy = Policy {
            config_dir,
            broad_confirmed: true,
            ..Policy::default()
        };
        let fail =
            |code: &str, m: String| SaveFailed::new_err((code.to_string(), path.to_path_buf(), m));
        let sandbox = Sandbox::open(workdir, &policy).map_err(|e| fail(e.code, e.to_string()))?;
        sandbox
            .write_atomic(path, bytes)
            .map(|n| n.replaced_link)
            .map_err(|e| fail(e.code, e.to_string()))
    })
}

fn row_tuple(r: RowView) -> RowTuple {
    (
        kind_str(r.kind),
        r.track.get(),
        r.line.get(),
        r.number,
        r.label
            .map(|l| (role_str(l.role), l.name, l.ordinal, l.dup)),
        r.head,
        r.singers,
        r.units
            .into_iter()
            .map(|u| (u.id.get(), u.text, u.start, u.end, u.reading))
            .collect(),
        r.raw,
        r.reading_text,
        r.end,
    )
}

/// 時間軸的一塊：(軌道, 子列, 軌 id, 行 id, 單位序號或 None, 開始, 結束, 文字, 開始是自己存的, 結束是明寫的)。
type SpanTuple = (
    usize,
    usize,
    u32,
    u32,
    Option<usize>,
    i64,
    i64,
    String,
    bool,
    bool,
    bool,
);

fn time_context(
    s: &CoreSession,
    duration_ms: Option<i64>,
    cap_ms: i64,
) -> karastella_core::time::TimeContext {
    use karastella_core::time::TimeContext;
    let cap = if cap_ms > 0 {
        cap_ms
    } else {
        TimeContext::DEFAULT_CAP_MS
    };
    match duration_ms {
        Some(d) => TimeContext::with_audio(d).with_cap(cap),
        None => TimeContext::without_audio(s.document()).with_cap(cap),
    }
}

/// 一份正在編輯的文件。
#[pyclass(module = "karastella", frozen)]
pub struct Session {
    inner: Mutex<CoreSession>,
    /// （開的或存到的檔, 是不是工作目錄外的檔）
    place: Mutex<(Option<PathBuf>, bool)>,
    /// 開檔時照這個檔記住的（編碼, 格式）開的（encoding-detection §7.3；提示列寫明）
    remembered: (bool, bool),
}

impl Session {
    fn lock(&self) -> std::sync::MutexGuard<'_, CoreSession> {
        // 毒化只會發生在 panic 之後；資料仍可讀，照常取用（不讓畫面跟著當掉）
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn place(&self) -> std::sync::MutexGuard<'_, (Option<PathBuf>, bool)> {
        self.place
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn with(core: CoreSession, path: Option<PathBuf>, outside_workdir: bool) -> Self {
        Session {
            inner: Mutex::new(core),
            place: Mutex::new((path, outside_workdir)),
            remembered: (false, false),
        }
    }
}

fn refused(r: Refusal) -> PyErr {
    let why = match r {
        Refusal::NoSelection => "no_selection",
        Refusal::NoStation => "no_station",
        Refusal::NoTime => "no_time",
        Refusal::NegativeAfterOffset => "negative_after_offset",
        Refusal::OutOfRange => "out_of_range",
        Refusal::ReadOnly => "read_only",
        Refusal::Unchanged => "unchanged",
    };
    EditRefused::new_err(why)
}

fn tap_refused(r: TapRefusal) -> PyErr {
    match r {
        TapRefusal::Off => EditRefused::new_err("tap_off"),
        TapRefusal::NoStations => EditRefused::new_err("no_stations"),
        TapRefusal::NotStation => EditRefused::new_err("not_station"),
        TapRefusal::NotReadingLine => EditRefused::new_err("not_reading_line"),
        TapRefusal::AtEnd => EditRefused::new_err("at_end"),
        TapRefusal::Time(t) => refused(t),
    }
}

fn seg_refused(r: SegPlanRefusal) -> PyErr {
    use karastella_core::edit::seg::SegRefusal;
    let why = match r {
        SegPlanRefusal::ReadOnly => "read_only",
        SegPlanRefusal::NoSelection => "no_selection",
        SegPlanRefusal::NotSegmentable => "not_segmentable",
        SegPlanRefusal::NothingToDo => "nothing_to_resegment",
        SegPlanRefusal::Stale => "stale_plan",
        SegPlanRefusal::RangeAcrossLines => "merge_range_across_lines",
        SegPlanRefusal::NoAnchor => "no_anchor",
        SegPlanRefusal::Seg(SegRefusal::NotLyric) => "no_units",
        SegPlanRefusal::Seg(SegRefusal::HasReadings) => "has_readings",
        SegPlanRefusal::Seg(SegRefusal::NoUnit) => "no_unit_to_merge",
        SegPlanRefusal::Seg(SegRefusal::CannotSplit) => "cannot_split",
        SegPlanRefusal::Seg(SegRefusal::Unchanged) => "unchanged",
    };
    EditRefused::new_err(why)
}

fn seg_rules(rules: Option<BTreeMap<String, bool>>, latin_split: Option<&str>) -> Rules {
    Rules::from_settings(&rules.unwrap_or_default(), latin_split)
}

fn seg_action(
    kind: &str,
    at: Option<Vec<usize>>,
    include_manual: bool,
    text: Option<String>,
    drop: Option<Vec<u32>>,
    reading: Option<(Vec<usize>, bool)>,
) -> PyResult<SegAction> {
    Ok(match kind {
        "merge_range" => SegAction::MergeRange,
        "clear_range" => SegAction::ClearRange,
        "distribute" => SegAction::Distribute {
            overwrite: include_manual,
        },
        "edit_text" => {
            let text = text
                .ok_or_else(|| pyo3::exceptions::PyValueError::new_err("edit_text needs `text`"))?;
            let drop = drop
                .unwrap_or_default()
                .into_iter()
                .map(id_of)
                .collect::<PyResult<Vec<_>>>()?;
            // `reading`：刪掉被跨到的單位時讀音的分割點（deletion_cut）
            match reading {
                Some((cuts, keep)) => SegAction::EditTextCut {
                    text,
                    drop,
                    cut: ReadingCut { cuts, keep },
                },
                None => SegAction::EditText { text, drop },
            }
        }
        "merge" => SegAction::Merge,
        "merge_prev" => SegAction::MergePrev,
        "split" => SegAction::Split {
            at: at.ok_or_else(|| pyo3::exceptions::PyValueError::new_err("split needs `at`"))?,
            reading: reading.map(|(cuts, keep)| ReadingCut { cuts, keep }),
        },
        "reseg_line" => SegAction::Reseg {
            all: false,
            include_manual,
        },
        "reseg_all" => SegAction::Reseg {
            all: true,
            include_manual,
        },
        "kana_merge" => SegAction::KanaMerge,
        other => {
            return Err(pyo3::exceptions::PyValueError::new_err(format!(
                "unknown segmentation action `{other}`"
            )));
        }
    })
}

type SegUnitTuple = (String, Option<i64>, u32);
type LossTuple = (String, bool, i64);

/// 試算結果給畫面（時間都是有效時間）。
/// 單位 id、[(原本的文字, 聲部, 強調)]、選了第幾個。
type AttrChoiceTuple = (u32, Vec<(String, Option<&'static str>, bool)>, usize);

/// 讀音改前、改後、不見的時間、單位。
type ReadingChangeTuple = (String, String, Vec<i64>, Option<usize>);

fn plan_dict<'py>(py: Python<'py>, p: &SegPlan, offset: i64) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("revision", p.revision)?;
    d.set_item("kind", p.kind)?;
    d.set_item("needs_review", p.needs_review)?;
    d.set_item("skipped_manual", p.skipped_manual)?;
    d.set_item("skipped_readings", p.skipped_readings)?;
    let units = |l: &karastella_core::ir::Line| -> Vec<SegUnitTuple> {
        l.words
            .iter()
            .map(|w| {
                (
                    w.text.clone(),
                    w.start.map(|m| i64::from(m.get()) + offset),
                    w.id.get(),
                )
            })
            .collect()
    };
    let mut lines = Vec::new();
    for c in &p.changes {
        let e = PyDict::new(py);
        e.set_item("track", c.track.get())?;
        e.set_item("line", c.before.id.get())?;
        e.set_item("before", units(&c.before))?;
        e.set_item("after", units(&c.after))?;
        let losses: Vec<LossTuple> = c
            .losses
            .iter()
            .map(|l| (l.text.clone(), l.end, i64::from(l.value.get()) + offset))
            .collect();
        e.set_item("losses", losses)?;
        // 聲部或強調不同、要選留哪一個的：(單位 id, [(原本的文字, 聲部, 強調)], 選了第幾個)
        let attrs: Vec<AttrChoiceTuple> = c
            .attr_choices
            .iter()
            .map(|a| {
                (
                    a.word.get(),
                    a.options
                        .iter()
                        .map(|(text, part, emphasis)| (text.clone(), part_str(*part), *emphasis))
                        .collect(),
                    a.chosen,
                )
            })
            .collect();
        e.set_item("attr_choices", attrs)?;
        let choices: Vec<(u32, String, i64, bool)> = c
            .choices
            .iter()
            .map(|x| {
                (
                    x.word.get(),
                    x.text.clone(),
                    i64::from(x.value.get()) + offset,
                    x.keep,
                )
            })
            .collect();
        e.set_item("choices", choices)?;
        let readings_lost: Vec<(String, Vec<i64>)> = c
            .readings_lost
            .iter()
            .map(|r| {
                (
                    r.text.clone(),
                    r.times
                        .iter()
                        .map(|m| i64::from(m.get()) + offset)
                        .collect(),
                )
            })
            .collect();
        e.set_item("readings_lost", readings_lost)?;
        // 取代時改到的讀音：(改前, 改後（空的＝拿掉）, 不見的時間, 單位（整行假名是 None）)
        let readings_changed: Vec<ReadingChangeTuple> = c
            .readings_changed
            .iter()
            .map(|r| {
                (
                    r.before.clone(),
                    r.after.clone(),
                    r.times
                        .iter()
                        .map(|m| i64::from(m.get()) + offset)
                        .collect(),
                    r.unit,
                )
            })
            .collect();
        e.set_item("readings_changed", readings_changed)?;
        lines.push(e);
    }
    d.set_item("lines", lines)?;
    Ok(d)
}

fn line_refused(r: LineRefusal) -> PyErr {
    let why = match r {
        LineRefusal::ReadOnly => "read_only",
        LineRefusal::NoSelection => "no_selection",
        LineRefusal::NotLineTrack => "not_line_track",
        LineRefusal::CannotSplitLine => "cannot_split_line",
        LineRefusal::NoNextLine => "no_next_line",
        LineRefusal::InsertAboveFirstInGroup => "insert_above_first_in_group",
        LineRefusal::HasReadings => "has_readings",
        LineRefusal::CrossingReading => "crossing_reading",
        LineRefusal::NotLyric => "not_lyric_line",
        LineRefusal::BadClip => "bad_clipboard",
        LineRefusal::NegativeTime => "negative_after_offset",
        LineRefusal::Stale => "stale_plan",
    };
    EditRefused::new_err(why)
}

fn transform_refused(r: TransformRefusal) -> PyErr {
    let why = match r {
        TransformRefusal::ReadOnly => "read_only",
        TransformRefusal::NoSelection => "no_selection",
        TransformRefusal::NothingToMove => "nothing_to_move",
        TransformRefusal::Negative => "negative_after_offset",
        TransformRefusal::BeyondEnd => "beyond_audio_end",
        TransformRefusal::BadRatio => "bad_ratio",
        TransformRefusal::Stale => "stale_plan",
    };
    EditRefused::new_err(why)
}

fn find_options(case: bool, width: bool, scope: &str) -> PyResult<FindOptions> {
    let scope = match scope {
        "main" => FindScope::Main,
        "simultaneous" => FindScope::Simultaneous,
        "reading" => FindScope::Reading,
        "translation" => FindScope::Translation,
        "all" => FindScope::All,
        other => {
            return Err(pyo3::exceptions::PyValueError::new_err(format!(
                "unknown find scope `{other}`"
            )));
        }
    };
    Ok(FindOptions {
        case_sensitive: case,
        width_insensitive: width,
        scope,
    })
}

fn text_refused(r: TextRefusal) -> PyErr {
    let why = match r {
        TextRefusal::ReadOnly => "read_only",
        TextRefusal::Unchanged => "text_unchanged",
        TextRefusal::BadPair => "bad_pair",
        TextRefusal::Stale => "stale_plan",
    };
    EditRefused::new_err(why)
}

fn tidy_refused(r: TidyRefusal) -> PyErr {
    let why = match r {
        TidyRefusal::ReadOnly => "read_only",
        TidyRefusal::NoSelection => "no_selection",
        TidyRefusal::Nothing => "nothing_to_tidy",
        TidyRefusal::OutOfRange => "offset_out_of_range",
        TidyRefusal::Stale => "stale_plan",
    };
    EditRefused::new_err(why)
}

fn fix_str(f: Fix) -> &'static str {
    match f {
        Fix::Skip => "skip",
        Fix::Apply => "apply",
        Fix::This => "this",
        Fix::Prev => "prev",
        Fix::Clear => "clear",
    }
}

/// 停留字元補完的設定：`offset_ms`、`space`、`symbol`、`sokuon`（沒給的照預設）。
fn stall_options(o: Option<&BTreeMap<String, i64>>) -> StallOptions {
    let d = StallOptions::default();
    let Some(o) = o else { return d };
    let flag = |k: &str, v: bool| o.get(k).map_or(v, |x| *x != 0);
    StallOptions {
        offset_ms: o.get("offset_ms").copied().unwrap_or(d.offset_ms),
        space: flag("space", d.space),
        symbol: flag("symbol", d.symbol),
        sokuon: flag("sokuon", d.sokuon),
    }
}

fn line_action(kind: &str, reading: Option<&str>, at: usize, keep: bool) -> PyResult<LineAction> {
    Ok(match kind {
        "insert_above" => LineAction::InsertAbove,
        "insert_below" => LineAction::InsertBelow,
        "split" => match reading {
            None => LineAction::Split,
            Some("drop") => LineAction::SplitWith(CrossChoice::Drop),
            Some("cut") => LineAction::SplitWith(CrossChoice::Cut { at, keep }),
            Some(other) => {
                return Err(pyo3::exceptions::PyValueError::new_err(format!(
                    "unknown reading choice `{other}`"
                )));
            }
        },
        "join" => LineAction::Join,
        // 行層的欄位不同時留後一行的
        "join_keep_second" => LineAction::JoinKeepSecond,
        "delete" => LineAction::Delete,
        other => {
            return Err(pyo3::exceptions::PyValueError::new_err(format!(
                "unknown line action `{other}`"
            )));
        }
    })
}

/// 行的指令的試算結果給畫面（時間都是有效時間）。
fn line_plan_dict<'py>(py: Python<'py>, p: &LinePlan, offset: i64) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("revision", p.revision)?;
    d.set_item("kind", p.kind)?;
    d.set_item("needs_review", p.needs_review)?;
    d.set_item("attr_conflicts", p.attr_conflicts)?;
    d.set_item("kept_second", p.kept_second)?;
    d.set_item("joins_group", p.joins_group)?;
    let mut items = Vec::new();
    for i in &p.items {
        let e = PyDict::new(py);
        e.set_item("track", i.track.get())?;
        e.set_item("line", i.line.get())?;
        e.set_item("what", i.what)?;
        e.set_item("before", &i.before)?;
        e.set_item("after", &i.after)?;
        let losses: Vec<(String, bool, i64)> = i
            .losses
            .iter()
            .map(|l| (l.text.clone(), l.end, i64::from(l.value.get()) + offset))
            .collect();
        e.set_item("losses", losses)?;
        items.push(e);
    }
    d.set_item("items", items)?;
    Ok(d)
}

fn tap_target(s: &str) -> PyResult<TapTarget> {
    match s {
        "line" => Ok(TapTarget::Line),
        "word" => Ok(TapTarget::Word),
        "reading" => Ok(TapTarget::Reading),
        "kana" => Ok(TapTarget::Kana),
        other => Err(pyo3::exceptions::PyValueError::new_err(format!(
            "unknown tap target `{other}`"
        ))),
    }
}

/// 診斷、會失去的資訊指到哪裡（`Session.place`；Python 端的 validation.place_text 寫成字）。
fn place_dict<'py>(
    py: Python<'py>,
    s: &karastella_core::edit::session::Session,
    at: &karastella_core::diag::Location,
) -> PyResult<Bound<'py, PyDict>> {
    let p = s.place(at);
    let pd = PyDict::new(py);
    pd.set_item(
        "label",
        p.label
            .map(|l| (role_str(l.role), l.name, l.ordinal, l.dup)),
    )?;
    pd.set_item("track", p.track)?;
    pd.set_item("number", p.number)?;
    pd.set_item("word", p.word)?;
    pd.set_item("row", p.row)?;
    pd.set_item("track_id", p.track_id.map(Id::get))?;
    pd.set_item("line_id", p.line_id.map(Id::get))?;
    pd.set_item("reading", at.reading)?;
    pd.set_item("segment", at.segment)?;
    pd.set_item("kana", p.kana)?;
    pd.set_item("tag", at.tag)?;
    pd.set_item("src_line", at.src_line)?;
    pd.set_item("src_col", at.src_col)?;
    Ok(pd)
}

/// 軌的稱呼：（種類, 名稱, 第幾條, 有沒有同種類的）；主軌是 None。
type Label = Option<(&'static str, Option<String>, usize, usize)>;

/// 「設定時間…」的提示：（一起改的另一站, 和前一個時間比）。
type TimeNote = (Option<Py<PyAny>>, &'static str);

/// 一段行：（軌名, 第一行是第幾行, 最後一行是第幾行, 幾行, 幾個單位）。
type RangeTuple = (Label, Option<usize>, Option<usize>, usize, usize);

/// 一行的稱呼：軌（主軌不寫）與第幾行。
fn line_number(s: &CoreSession, track: Id, line: Id) -> (Label, Option<usize>) {
    let p = s.place(&karastella_core::diag::Location {
        track: Some(track),
        line: Some(line),
        ..Default::default()
    });
    (
        p.label
            .map(|l| (role_str(l.role), l.name, l.ordinal, l.dup)),
        p.number,
    )
}

fn transform_scope(name: &str) -> PyResult<TransformScope> {
    Ok(match name {
        "selection" => TransformScope::Selection,
        "line" => TransformScope::Line,
        "all" => TransformScope::All,
        other => {
            return Err(pyo3::exceptions::PyValueError::new_err(format!(
                "unknown scope `{other}`"
            )));
        }
    })
}

fn what_str(w: TransformWhat) -> &'static str {
    match w {
        TransformWhat::Head => "head",
        TransformWhat::Unit => "unit",
        TransformWhat::Reading => "reading",
        TransformWhat::UnitEnd => "unit_end",
        TransformWhat::End => "end",
        TransformWhat::ReadingEnd => "reading_end",
    }
}

/// 會失去的一類列出幾個位置（formats/README §8.3）；擋下匯出時列出幾個。
const LOSS_PLACES: usize = 20;
const BLOCKED_PLACES: usize = 200;

fn station_py(st: Station) -> Py<PyAny> {
    Python::attach(|py| -> PyResult<Py<PyAny>> {
        Ok(match st {
            Station::Head => "head".into_pyobject(py)?.into_any().unbind(),
            Station::End => "end".into_pyobject(py)?.into_any().unbind(),
            Station::Unit(i) => i.into_pyobject(py)?.into_any().unbind(),
            Station::Reading(k) => ("reading", k).into_pyobject(py)?.into_any().unbind(),
            Station::ReadingEnd => "reading_end".into_pyobject(py)?.into_any().unbind(),
            Station::Kana(k) => ("kana", k).into_pyobject(py)?.into_any().unbind(),
            Station::KanaEnd => "kana_end".into_pyobject(py)?.into_any().unbind(),
        })
    })
    .unwrap_or_else(|_| Python::attach(|py| py.None()))
}

fn station_of(v: &Bound<'_, PyAny>) -> PyResult<Station> {
    if let Ok(i) = v.extract::<usize>() {
        return Ok(Station::Unit(i));
    }
    // 假名行的站：("reading", k)；照全假名打點的站：("kana", k)
    if let Ok((kind, k)) = v.extract::<(String, usize)>() {
        match kind.as_str() {
            "reading" => return Ok(Station::Reading(k)),
            "kana" => return Ok(Station::Kana(k)),
            _ => {}
        }
    }
    match v.extract::<String>()?.as_str() {
        "head" => Ok(Station::Head),
        "end" => Ok(Station::End),
        "reading_end" => Ok(Station::ReadingEnd),
        "kana_end" => Ok(Station::KanaEnd),
        other => Err(pyo3::exceptions::PyValueError::new_err(format!(
            "unknown station `{other}`"
        ))),
    }
}

fn id_of(n: u32) -> PyResult<Id> {
    Id::new(n).ok_or_else(|| pyo3::exceptions::PyValueError::new_err("id must be positive"))
}

type SelTuple = Option<(u32, u32, Py<PyAny>)>;
type LabelTuple2 = (
    &'static str,
    Option<u32>,
    Option<u32>,
    Option<usize>,
    Option<i64>,
    usize,
);

/// 打點頁頂列的時間：現在到十分之一秒、全長到秒（`0:42.3 / 4:00`；和 Rust 版同一個寫法）。
#[pyfunction]
pub fn quick_clock(now_ms: i64, all_ms: i64) -> String {
    karastella_view::tapview::clock_text(now_ms, all_ms)
}

/// 按下打點鍵那一刻聽到的有效時間（毫秒）、算不算播放中、是不是跳轉前那一下（`tap_stamp`、`tap_heard_ms` 共用）。
/// 歸屬的判斷在時鐘裡（純函式，用假時鐘測；karastella-audio）。`at`：手把按下的時刻（`Gamepad.take` 給的）；沒給＝現在。
/// 不知道那一刻聽到哪裡（播放中、時鐘只留最近的一段，畫面卡了很久才輪到）時 None。
fn heard_ms(
    player: &crate::audio::Player,
    at: Option<u64>,
    calibration_ms: f64,
    live_until_ns: Option<u64>,
    pending_jump: bool,
    playhead_ms: Option<f64>,
) -> Option<(i64, bool, bool)> {
    let now = match at {
        None => player.inner.now_ns(),
        Some(t) => player.inner.ns_at(crate::gamepad::instant_of(t)),
    };
    let cal = (calibration_ms * 1e6).round() as i64;
    let heard = player
        .inner
        .clock()
        .tap_heard(now, cal, live_until_ns, pending_jump);
    let ms = match (heard.live, playhead_ms) {
        (false, Some(p)) => p.max(0.0),
        _ => player.to_ms(heard.frame?).max(0.0),
    }
    .round() as i64;
    Some((ms, heard.live, heard.jumped))
}

fn sel_tuple(s: Selection) -> SelTuple {
    s.line
        .map(|(t, l)| (t.get(), l.get(), station_py(s.station)))
}

fn label_tuple(l: &StepLabel) -> LabelTuple2 {
    (
        l.kind,
        l.at.map(|a| a.0.get()),
        l.at.map(|a| a.1.get()),
        l.at.and_then(|a| a.2),
        l.value,
        l.count,
    )
}

/// 辨識結果逐項的 dict（辨識結果的清單與依慣例辨識的預覽共用）：`doc` 是目前的文件（跳至位置用），`r0` 是辨識剛做完的，
/// `base` 是辨識前的。
#[allow(clippy::too_many_lines)]
fn item_dicts<'py>(
    py: Python<'py>,
    items: &[Item],
    units: &[karastella_core::edit::session::RevertUnit],
    doc: &karastella_core::ir::Document,
    r0: Option<&karastella_core::ir::Document>,
    base: Option<&karastella_core::ir::Document>,
) -> PyResult<Vec<Bound<'py, PyDict>>> {
    let docs: Vec<&karastella_core::ir::Document> =
        std::iter::once(doc).chain(r0).chain(base).collect();
    let text_of = |id: Id| -> Option<String> {
        docs.iter().find_map(|d| {
            d.tracks.iter().find_map(|t| {
                t.lines
                    .iter()
                    .find(|l| l.id == id)
                    .map(|l| l.words.iter().map(|w| w.text.as_str()).collect::<String>())
            })
        })
    };
    let at = |id: Id| -> Option<(u32, u32)> {
        doc.tracks.iter().find_map(|t| {
            t.lines
                .iter()
                .any(|l| l.id == id)
                .then(|| (t.id.get(), id.get()))
        })
    };
    let label_in_r0 = |track: Id| -> Option<LabelTuple> {
        let d = r0?;
        let i = d.tracks.iter().position(|t| t.id == track)?;
        let l = track_labels(&d.tracks).get(i).cloned()?;
        Some((role_str(l.role), l.name, l.ordinal, l.dup))
    };
    let singer_name = |id: Id| -> Option<String> {
        docs.iter().find_map(|d| {
            d.singers
                .iter()
                .find(|x| x.id == id)
                .map(|x| x.name.clone())
        })
    };
    let mut out = Vec::new();
    for (i, it) in items.iter().enumerate() {
        let d = PyDict::new(py);
        let data = serde_json::to_value(it).unwrap_or_default();
        d.set_item("index", i)?;
        d.set_item(
            "item",
            data.get("item").and_then(|v| v.as_str()).unwrap_or(""),
        )?;
        d.set_item("data", serde_json::to_string(&data).unwrap_or_default())?;
        d.set_item(
            "role",
            match item_role(it) {
                ItemRole::Change => "change",
                ItemRole::Dependent => "dependent",
                ItemRole::Note => "note",
            },
        )?;
        d.set_item("unit", units.iter().position(|u| u.items.contains(&i)))?;
        d.set_item("family", family_of_item(it))?;
        let (line, host): (Option<Id>, Option<Id>) = match it {
            Item::Moved { line, .. }
            | Item::LostTimes { line, .. }
            | Item::ReadingsRemoved { line, .. }
            | Item::MadeIndependent { line }
            | Item::NoRaw { line }
            | Item::Repaired { line, .. }
            | Item::CueLine { line, .. }
            | Item::LayerCopy { line, .. }
            | Item::InfoLine { line }
            | Item::TitleDisplay { line }
            | Item::CreditAdded { line, .. }
            | Item::EndMark { line }
            | Item::Prefix { line, .. }
            | Item::Continued { line, .. } => (Some(*line), None),
            Item::Reading { line, host, .. } | Item::Unaligned { line, host } => {
                (Some(*line), Some(*host))
            }
            Item::GroupSkipped { lines, .. } | Item::Reordered { lines } => {
                (lines.first().copied(), None)
            }
            Item::Reanchored { to, .. } => (Some(*to), None),
            Item::MaybeWrong { .. }
            | Item::Incomplete
            | Item::SingerAdded { .. }
            | Item::SingerReading { .. } => (None, None),
        };
        d.set_item("text", line.and_then(text_of))?;
        d.set_item("host", host.and_then(text_of))?;
        d.set_item(
            "track",
            match it {
                Item::Moved { track, .. } => label_in_r0(*track),
                Item::MaybeWrong {
                    track: Some(track), ..
                } => label_in_r0(*track),
                _ => None,
            },
        )?;
        d.set_item(
            "singer",
            match it {
                Item::SingerAdded { singer } | Item::SingerReading { singer } => {
                    singer_name(*singer)
                }
                _ => None,
            },
        )?;
        d.set_item("jump", line.and_then(at).or_else(|| host.and_then(at)))?;
        out.push(d);
    }
    Ok(out)
}

fn convention_refused(r: ConventionRefusal) -> PyErr {
    EditRefused::new_err(match r {
        ConventionRefusal::ReadOnly => "read_only",
        ConventionRefusal::Nothing => "nothing_to_recognize",
        ConventionRefusal::NoneChosen => "none_chosen",
        ConventionRefusal::Stale => "stale_plan",
        ConventionRefusal::Choice(line, why) => return EditRefused::new_err((why, line.get())),
    })
}

fn revert_refused(r: RevertRefusal) -> PyErr {
    EditRefused::new_err(match r {
        RevertRefusal::ReadOnly => "read_only",
        RevertRefusal::NoResult => "no_recognition",
        RevertRefusal::Nothing => "nothing_to_revert",
        RevertRefusal::Stale => "stale_plan",
    })
}

fn revert_plan_dict<'py>(py: Python<'py>, p: &RevertPlan) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item("revision", p.revision)?;
    d.set_item("reverted", p.items.clone())?;
    d.set_item("reapplied", p.reapplied.clone())?;
    d.set_item("skipped", p.skipped.clone())?;
    Ok(d)
}

fn change_dict<'py>(py: Python<'py>, cs: &ChangeSet) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    d.set_item(
        "lines",
        cs.lines.iter().map(|i| i.get()).collect::<Vec<_>>(),
    )?;
    d.set_item("reordered", cs.reordered)?;
    d.set_item("selection", sel_tuple(cs.selection))?;
    d.set_item("undo", cs.undo.as_ref().map(label_tuple))?;
    d.set_item("redo", cs.redo.as_ref().map(label_tuple))?;
    d.set_item("dirty", cs.dirty)?;
    Ok(d)
}

fn display_str(d: ReadingDisplay) -> &'static str {
    match d {
        ReadingDisplay::None => "none",
        ReadingDisplay::Ruby => "ruby",
        ReadingDisplay::DualLine => "dual_line",
    }
}

fn open_failed(f: OpenFailure) -> PyErr {
    match f {
        OpenFailure::Unknown(d) => failed(
            "unknown",
            "format.unknown",
            diags_json(&d),
            "unknown format".into(),
        ),
        OpenFailure::Read(e) => failed(
            "read",
            &e.code,
            serde_json::to_string(&e.args).unwrap_or_else(|_| "{}".into()),
            e.message,
        ),
        OpenFailure::Unavailable { format, message } => failed(
            "unavailable",
            "format",
            serde_json::json!({ "format": format }).to_string(),
            message,
        ),
    }
}

#[pymethods]
impl Session {
    /// 新增專案：空的文件。
    #[staticmethod]
    pub fn new_empty() -> Self {
        Session::with(CoreSession::new_empty(), None, false)
    }

    /// 開歌詞檔或專案檔（副檔名 `.kstproj`、改名前的 `.ktnproj`，或檔頭是 zip）。`config_dir`：設定資料夾（讀讀檔與辨識的設定）；`workdir`：判斷是不是工作目錄外的檔；
    /// `format`、`encoding`：「以指定方式重新開啟」；`plugins`：擴充外掛（沒給時只認內建格式）。失敗丟 `OpenFailed`。
    /// `data`：已經拿到的位元組（音檔的內嵌歌詞）——給了就不讀 `path`，`path` 只當名稱。
    #[staticmethod]
    #[pyo3(signature = (path, config_dir=None, workdir=None, format=None, encoding=None, plugins=None, records=false, data=None, plugin_options=None))]
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        py: Python<'_>,
        path: PathBuf,
        config_dir: Option<PathBuf>,
        workdir: Option<PathBuf>,
        format: Option<String>,
        encoding: Option<String>,
        plugins: Option<Py<crate::plugins::Plugins>>,
        records: bool,
        data: Option<Vec<u8>>,
        plugin_options: Option<BTreeMap<String, String>>,
    ) -> PyResult<Self> {
        let format = match format.as_deref() {
            Some(f) => Some(Found::parse(f).ok_or_else(|| {
                failed(
                    "usage",
                    "format",
                    "{}".into(),
                    format!("unknown format `{f}`"),
                )
            })?),
            None => None,
        };
        let encoding = match encoding.as_deref() {
            Some(e) => Some(karastella_core::encoding::parse_label(e).ok_or_else(|| {
                failed(
                    "usage",
                    "encoding",
                    "{}".into(),
                    format!("unknown encoding `{e}`"),
                )
            })?),
            None => None,
        };
        let hosts_dir = config_dir
            .as_deref()
            .and_then(|p| ConfigDir::open(p, false).ok());
        let result = py.detach(|| {
            let (mut format, mut encoding) = (format, encoding);
            let mut remembered = (false, false);
            let settings = settings_of(config_dir.as_deref());
            // 這首記住的設定（records/lyrics.json；Studio 才給 records=True，CLI 一律不看）
            let lyrics_records = if records {
                config_dir
                    .as_deref()
                    .and_then(|p| ConfigDir::open(p, false).ok())
                    .map(|dir| {
                        karastella_core::settings::files::load_records(
                            &dir,
                            karastella_core::settings::files::RecordKind::Lyrics,
                        )
                    })
            } else {
                None
            };
            let lookup = |key: &serde_json::Map<String, serde_json::Value>| {
                lyrics_records
                    .as_ref()
                    .and_then(|r| r.get(key))
                    .and_then(|e| SongRecord::from_value(&e.value))
            };
            let read = match data {
                Some(d) if d.len() as u64 > settings.limits.file_bytes => {
                    Err(ReadFailure::TooLarge {
                        limit: settings.limits.file_bytes,
                        actual: d.len() as u64,
                    })
                }
                Some(d) => Ok(d),
                None => read_any(
                    &path,
                    karastella_core::project::read_limit(&path, settings.limits.file_bytes),
                ),
            };
            let bytes = read.map_err(|e| match e {
                ReadFailure::TooLarge { limit, actual } => failed(
                    "read",
                    "limit.file_size",
                    format!("{{\"limit\":{limit},\"actual\":{actual}}}"),
                    format!("the file is larger than {limit} bytes"),
                ),
                ReadFailure::Io(e) => failed("io", e.code, "{}".into(), e.to_string()),
            })?;
            let calls_holder = NoCalls;
            let registry = plugins.as_ref().and_then(|p| p.get().registry.as_deref());
            let calls: &dyn Calls = match registry {
                Some(r) => r,
                None => &calls_holder,
            };
            let host = Host::new(registry.into_iter().flat_map(Registry::descriptors), calls);
            let is_project =
                karastella_core::project::is_project_path(&path) || looks_like_project(&bytes);
            if is_project && format.is_none() {
                let opened =
                    open_project_with(&host, &settings, &bytes, &lookup).map_err(open_failed)?;
                return Ok::<_, PyErr>((CoreSession::from_project(opened), remembered));
            }
            // 這個檔記住的編碼與格式（records/encoding.json）：你這次沒指定時才照用
            if records && let Some((e, f)) = remembered_encoding(config_dir.as_deref(), &bytes) {
                if encoding.is_none() && e.is_some() {
                    encoding = e;
                    remembered.0 = true;
                }
                if format.is_none() && f.is_some() {
                    format = f;
                    remembered.1 = true;
                }
            }
            let req = OpenRequest {
                bytes,
                file_name: path.file_name().map(|n| n.to_string_lossy().into_owned()),
                ext: path
                    .extension()
                    .map(|e| e.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_default(),
                format,
                encoding,
                remembered: remembered.0,
                plugin_options: plugin_options.unwrap_or_default().into_iter().collect(),
            };
            let opened = open_lyrics_with(&host, &settings, &req, &lookup).map_err(open_failed)?;
            Ok::<_, PyErr>((CoreSession::from_opened(opened, req.bytes), remembered))
        })?;
        let outside_workdir = workdir.as_deref().is_none_or(|w| !inside(&path, w));
        let (mut core, remembered) = result;
        // 專案檔寫著使用者沒有用過的主機上的音檔時，不自動連過去
        core.hold_back_audio(Some(&path), |h| {
            hosts_dir.as_ref().is_some_and(|d| {
                karastella_core::settings::files::known_hosts(d)
                    .iter()
                    .any(|k| k == h)
            })
        });
        let mut session = Session::with(core, Some(path), outside_workdir);
        session.remembered = remembered;
        Ok(session)
    }

    /// 存成專案檔：只寫工作目錄（沙箱；先寫暫存檔再改名取代）。成功後這份文件改指向 `path`、清掉未存變更。
    /// 失敗丟 `karastella.SaveFailed(代碼, 路徑, 英文訊息)`。
    #[pyo3(signature = (path, workdir, config_dir=None))]
    pub fn save(
        &self,
        py: Python<'_>,
        path: PathBuf,
        workdir: PathBuf,
        config_dir: Option<PathBuf>,
    ) -> PyResult<()> {
        let (bytes, revision) = self.snapshot_for_save(&path)?;
        write_project(py, &path, &workdir, config_dir, &bytes)?;
        self.save_finish(path, revision);
        Ok(())
    }

    /// 存檔的第一段（存檔不擋按鍵與畫面，tap-flow §1.2、gui-style §5.1）：要寫的內容與當下的修訂號。很快，在畫面
    /// 執行緒做；組檔與寫檔交給 [`SaveSnapshot::write`]（背景執行緒），寫完叫 [`Session::save_finish`]。
    pub fn save_begin(&self, path: PathBuf) -> (SaveSnapshot, u64) {
        let s = self.lock();
        let project = s.project_snapshot(None);
        (SaveSnapshot { project, path }, s.revision())
    }

    /// 存檔的第三段：記下存到哪裡；修訂號和第一段相同才算存好（寫的時候又改了就仍是未存變更）。回傳算不算存好。
    pub fn save_finish(&self, path: PathBuf, revision: u64) -> bool {
        let clean = {
            let mut s = self.lock();
            let same = s.revision() == revision;
            if same {
                s.mark_saved();
            }
            same
        };
        *self.place() = (Some(path), false);
        clean
    }

    /// 自動存檔要寫的內容（design/dialogs §3.2）。`session_id`：32 個小寫十六進位字；`origin`：`none`、`project`、
    /// `lyrics`（原來的檔的種類），`origin_path`：原來的檔。
    #[pyo3(signature = (session_id, origin, origin_path=None))]
    pub fn autosave_snapshot(
        &self,
        session_id: &str,
        origin: &str,
        origin_path: Option<PathBuf>,
    ) -> PyResult<AutosaveSnapshot> {
        use karastella_core::project::autosave::{
            AutosaveInfo, Origin, file_name, valid_session_id,
        };
        let bad = |m: String| pyo3::exceptions::PyValueError::new_err(m);
        if !valid_session_id(session_id) {
            return Err(bad(format!("bad session id `{session_id}`")));
        }
        let origin = match (origin, origin_path) {
            ("none", _) => Origin::None,
            ("project", Some(p)) => Origin::Project(p),
            ("lyrics", Some(p)) => Origin::Lyrics(p),
            (other, _) => return Err(bad(format!("bad origin `{other}`"))),
        };
        let info = AutosaveInfo {
            session_id: session_id.to_string(),
            origin,
            saved_at: karastella_core::settings::files::rfc3339(std::time::SystemTime::now()),
        };
        Ok(AutosaveSnapshot {
            project: self.lock().project_snapshot(Some(info)),
            name: file_name(session_id),
        })
    }

    /// 換了工作目錄（design/dialogs §3「變更工作目錄」）：照新的位置重算「工作目錄外」（目前的檔不在新位置就唯讀，
    /// 存檔時導向新位置）。新增的文件（沒有檔）不受影響。
    #[pyo3(signature = (workdir=None))]
    pub fn rebase_workdir(&self, workdir: Option<PathBuf>) {
        let mut place = self.place();
        let outside = match (&place.0, &workdir) {
            (Some(p), Some(w)) => !inside(p, w),
            (Some(_), None) => true,
            (None, _) => false,
        };
        place.1 = outside;
    }

    /// 從自動存檔復原（design/dialogs §3.2）：這份文件改指向原來的檔（`origin_path`；從沒存過的是 None），
    /// 存檔之前算未存變更。原來的檔在工作目錄外時唯讀（存檔時導向工作目錄）。
    #[pyo3(signature = (origin_path, workdir=None))]
    pub fn recovered(&self, origin_path: Option<PathBuf>, workdir: Option<PathBuf>) {
        {
            let mut s = self.lock();
            // 自動存檔不帶嵌入的音檔：從原專案檔拿回來
            if s.embed_wanted()
                && let Some(p) = &origin_path
                && let Ok(b) = read_any(p, karastella_core::project::read_limit(p, 0))
            {
                s.restore_embedded(&b);
            }
            s.mark_recovered();
        }
        let outside = match (&origin_path, &workdir) {
            (Some(p), Some(w)) => !inside(p, w),
            (Some(_), None) => true,
            (None, _) => false,
        };
        *self.place() = (origin_path, outside);
    }

    /// 開的或存到的檔（新增的是 None）。
    #[getter]
    pub fn path(&self) -> Option<PathBuf> {
        self.place().0.clone()
    }

    /// 讀入來源的編碼：`(標籤, 信心級距的值或 None, 照這個檔記住的編碼開的?, 照記住的格式開的?)`；新文件、專案是 None
    /// （開檔後的提示列，encoding-detection §7.2）。
    pub fn source_encoding(&self) -> Option<(String, Option<f64>, bool, bool)> {
        let s = self.lock();
        let src = s.document().source.as_ref()?;
        Some((
            src.encoding.clone()?,
            src.encoding_confidence,
            self.remembered.0,
            self.remembered.1,
        ))
    }

    /// 工作目錄外的檔（唯讀開啟；存檔時導向工作目錄，studio-ui §1.7）。
    #[getter]
    pub fn outside_workdir(&self) -> bool {
        self.place().1
    }

    /// 只能檢視的原因：`newer`（版本比這個程式新）、`structure`（結構規則不過，修補另外做）；可以編輯時 None。
    #[getter]
    pub fn read_only(&self) -> Option<&'static str> {
        self.lock().read_only().map(|r| match r {
            karastella_core::project::ReadOnly::Newer => "newer",
            karastella_core::project::ReadOnly::Structure => "structure",
        })
    }

    /// 略過一條辨識的建議（代碼、行 id；studio-ui §1.9）：一個復原步驟。回變更集；沒有這一條時 None。
    pub fn skip_suggestion<'py>(
        &self,
        py: Python<'py>,
        code: &str,
        line: u32,
    ) -> PyResult<Option<Bound<'py, PyDict>>> {
        let Some(id) = Id::new(line) else {
            return Ok(None);
        };
        let cs = self.lock().skip_suggestion(code, id);
        cs.as_ref().map(|c| change_dict(py, c)).transpose()
    }

    /// 音檔的長度（毫秒；沒有音檔時 None）：特殊貼上時晚於它的站不寫（time-clipboard §4）。
    #[pyo3(signature = (ms=None))]
    pub fn set_audio_length(&self, ms: Option<i64>) {
        self.lock().set_audio_length(ms);
    }

    /// 超出曲長的時間：（最早的那一個, 有幾行）；沒有時 None（桌面歌詞寫進記錄檔；lyrics-ui §5）。
    pub fn beyond_audio(&self, duration_ms: i64) -> Option<(i64, usize)> {
        let s = self.lock();
        karastella_core::timecheck::beyond_audio(s.document(), duration_ms)
    }

    /// 專案記的音檔：{path, absolute, sha256, duration_ms, embedded, file_name, candidates, held_back}；沒有時 None。
    /// `candidates` 是要找的位置（照順序：相對於專案檔的 `path`，再來是 `absolute`）；`held_back` 是在別台主機上、
    /// 等使用者自己重新定位的位置（沒有時 None）。
    pub fn audio<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyDict>>> {
        let place = self.place().0.clone();
        let s = self.lock();
        let Some(a) = s.audio() else {
            return Ok(None);
        };
        let d = PyDict::new(py);
        d.set_item("path", a.path.clone())?;
        d.set_item("absolute", a.absolute.clone())?;
        d.set_item("sha256", a.sha256.clone())?;
        d.set_item("duration_ms", a.duration_ms)?;
        d.set_item("embedded", s.embedded_audio().is_some())?;
        d.set_item("file_name", a.file_name())?;
        d.set_item("candidates", a.candidates(place.as_deref()))?;
        d.set_item("held_back", a.held_back())?;
        Ok(Some(d))
    }

    /// 載入專案檔裡嵌入的音檔的工作（同 `AudioLoad`）；沒有嵌入時 None。
    #[pyo3(signature = (device=None))]
    pub fn embedded_load(&self, device: Option<String>) -> Option<crate::audio::AudioLoad> {
        let s = self.lock();
        let (name, bytes) = s.embedded_audio()?;
        Some(crate::audio::AudioLoad::with(
            PathBuf::from(name),
            Some(bytes.clone()),
            device,
        ))
    }

    /// 存檔時要不要嵌入音檔（另存專案的勾選）；設成 False 會拿掉已經嵌入的那一份。
    #[getter]
    pub fn embed_wanted(&self) -> bool {
        self.lock().embed_wanted()
    }

    #[setter]
    pub fn set_embed_wanted(&self, on: bool) {
        self.lock().set_embed_wanted(on);
    }

    /// 嵌入會讓專案檔大多少（位元組）；沒有音檔、找不到時 None。
    pub fn embed_size(&self) -> Option<u64> {
        let place = self.place().0.clone();
        let s = self.lock();
        if let Some((_, b)) = s.embedded_audio() {
            return Some(b.len() as u64);
        }
        s.audio()?
            .candidates(place.as_deref())
            .iter()
            .find_map(|p| std::fs::metadata(p).ok().filter(|m| m.is_file()))
            .map(|m| m.len())
    }

    /// 存檔前把要嵌入的音檔讀進來。成功或不用嵌入時回 None；讀不到、或都不是綁定的那一個時回音檔的名稱。
    /// 大的音檔要好幾秒：在背景執行緒呼叫（讀與算雜湊時不占著文件的鎖，畫面照樣能問）。
    pub fn embed_pending(&self, py: Python<'_>) -> Option<String> {
        let place = self.place().0.clone();
        let (places, want, name) = {
            let s = self.lock();
            let a = s.audio()?;
            if !s.embed_wanted() || s.embedded_audio().is_some() {
                return None;
            }
            (
                s.embed_pending(place.as_deref()),
                a.sha256.clone(),
                a.file_name().unwrap_or_default(),
            )
        };
        let got = py.detach(|| {
            karastella_core::project::audio::read_to_embed(
                &places,
                want.as_deref(),
                crate::audio::MAX_FILE_BYTES,
            )
        });
        let ok = got.is_some_and(|(file, bytes, sha)| self.lock().embed_known(file, bytes, &sha));
        (!ok).then_some(name)
    }

    /// 開專案時找到了記的音檔（只更新絕對路徑，不算未存變更）。
    pub fn audio_found(&self, path: PathBuf) {
        self.lock().audio_found(path);
    }

    /// 綁定或更換音檔（算未存變更，不進復原）。
    pub fn set_audio(&self, absolute: PathBuf, sha256: String, duration_ms: u64) {
        self.lock()
            .set_audio(karastella_core::project::AudioRef::bound(
                absolute,
                sha256,
                duration_ms,
            ));
    }

    /// 存檔前列出這次會丟的看不懂的欄位（IR-8）：`[(所屬物件, [欄位名稱])]`。
    pub fn would_drop(&self) -> Vec<(String, Vec<String>)> {
        self.lock().would_drop()
    }

    /// 讀音顯示：none、ruby、dual_line。
    #[getter]
    pub fn reading_display(&self) -> &'static str {
        display_str(self.lock().reading_display())
    }

    #[getter]
    pub fn dirty(&self) -> bool {
        self.lock().dirty()
    }

    #[getter]
    pub fn revision(&self) -> u64 {
        self.lock().revision()
    }

    /// 讀入時的格式代號（新增的是 None）。
    #[getter]
    pub fn format(&self) -> Option<String> {
        self.lock()
            .baseline()
            .map(|b| b.format.as_str().to_string())
    }

    /// 讀入時的編碼（WHATWG 標籤；沒有時 None）。
    #[getter]
    pub fn encoding(&self) -> Option<String> {
        self.lock()
            .document()
            .source
            .as_ref()
            .and_then(|s| s.encoding.clone())
    }

    pub fn row_count(&self) -> usize {
        self.lock().row_count()
    }

    /// 第 i0 列到第 i1 列（不含）。每列是 tuple：
    /// `(種類, 軌 id, 行 id, 號碼, 軌名或 None, 行頭, 演唱者[], 單位[], 原樣行的原文, 讀音列的文字, 行尾)`；
    /// 軌名是 `(種類, 自訂名稱, 序號, 重複序號)`；單位是 `(id, 文字, 開始, 結束, 讀音)`，時間是有效時間（毫秒）或 None。
    pub fn rows(&self, i0: usize, i1: usize) -> Vec<RowTuple> {
        let s = self.lock();
        (i0..i1.min(s.row_count()))
            .filter_map(|i| s.row_view(i))
            .map(row_tuple)
            .collect()
    }

    /// 所有的軌，照文件裡的順序（＝軌的排序；隱藏的也算）：`[(軌 id, 種類, 軌名 (種類, 名稱, 序號, 重複序號))]`。
    pub fn track_list(&self) -> Vec<(u32, &'static str, LabelTuple)> {
        let s = self.lock();
        (0..s.document().tracks.len())
            .map(|i| {
                let t = &s.document().tracks[i];
                let label = s.track_label(i);
                (
                    t.id.get(),
                    role_str(t.role),
                    (role_str(label.role), label.name, label.ordinal, label.dup),
                )
            })
            .collect()
    }

    /// 時間軸的軌道：`[(軌 id, 種類, 軌名 (種類, 名稱, 序號, 重複序號), 子列數)]`。
    /// `duration_ms`：音檔的長度（沒有音檔時 None，曲長取檔案寫的）；`cap_ms`：推算結束的上限。
    #[pyo3(signature = (simultaneous=true, translation=true, duration_ms=None, cap_ms=5000))]
    pub fn timeline_lanes(
        &self,
        simultaneous: bool,
        translation: bool,
        duration_ms: Option<i64>,
        cap_ms: i64,
    ) -> Vec<(u32, &'static str, LabelTuple, usize)> {
        let s = self.lock();
        let ctx = time_context(&s, duration_ms, cap_ms);
        s.timeline_lanes(simultaneous, translation, ctx)
            .into_iter()
            .map(|l| {
                let label = s.track_label(l.index);
                (
                    l.track.get(),
                    role_str(l.role),
                    (role_str(label.role), label.name, label.ordinal, label.dup),
                    l.sub_rows,
                )
            })
            .collect()
    }

    /// 讀音列的方塊：`[(軌 id, 行 id, 單位或 None, 開始, 結束, 文字)]`（主軌與顯示中的同時歌詞軌；studio-ui §1.9）。
    #[pyo3(signature = (t0, t1, simultaneous=true, duration_ms=None, cap_ms=5000))]
    #[allow(clippy::type_complexity)]
    pub fn timeline_reading_spans(
        &self,
        t0: i64,
        t1: i64,
        simultaneous: bool,
        duration_ms: Option<i64>,
        cap_ms: i64,
    ) -> Vec<(u32, u32, Option<usize>, i64, i64, String, Option<usize>)> {
        let s = self.lock();
        let ctx = time_context(&s, duration_ms, cap_ms);
        s.timeline_reading_spans(t0, t1, simultaneous, ctx)
            .into_iter()
            .map(|x| {
                (
                    x.track.get(),
                    x.line.get(),
                    x.unit,
                    x.start,
                    x.end,
                    x.text,
                    x.kana,
                )
            })
            .collect()
    }

    /// 和 `[t0, t1)` 有交集的方塊（欄位見 `SpanTuple`；時間是有效時間）。
    #[pyo3(signature = (t0, t1, simultaneous=true, translation=true, duration_ms=None, cap_ms=5000))]
    pub fn timeline_spans(
        &self,
        t0: i64,
        t1: i64,
        simultaneous: bool,
        translation: bool,
        duration_ms: Option<i64>,
        cap_ms: i64,
    ) -> Vec<SpanTuple> {
        let s = self.lock();
        let ctx = time_context(&s, duration_ms, cap_ms);
        s.timeline_spans(t0, t1, simultaneous, translation, ctx)
            .into_iter()
            .map(|x| {
                (
                    x.lane,
                    x.sub,
                    x.track.get(),
                    x.line.get(),
                    x.unit,
                    x.start,
                    x.end,
                    x.text,
                    x.own_start,
                    x.own_end,
                    x.unit_end,
                )
            })
            .collect()
    }

    /// 顯示視圖（即時預覽）：（scene 的 JSON（第 2 版格式）, 適用範圍的開始, 結束）。
    /// 播放頭走出 [開始, 結束) 時重算；範圍沒有邊時是 None。
    /// 停留字元的渲染期安全呈現（space-pullback §2 (B)）：`safe_render` 關掉時不處理；`stall_offset_ms`、`stall_sokuon`
    /// 照 `[timing]`（空白與符號一律處理）。
    /// `flow`、`lines`：換句方式（`scroll`｜`slots`）與顯示行數（2～4），照桌面歌詞的設定。
    /// `interlude_gap_ms`、`hint_intro`／`hint_interlude`／`hint_outro`：間奏的門檻與前奏、間奏、尾奏的提示文字
    /// （畫面端照語言與設定組好；空的＝不顯示提示）。
    #[pyo3(signature = (t, duration_ms=None, cap_ms=5000, safe_render=true, stall_offset_ms=75, stall_sokuon=false,
        flow="scroll", lines=2, interlude_gap_ms=5000, hint_intro=Vec::new(), hint_interlude=Vec::new(), hint_outro=Vec::new(), singer_style=None, singer_single=false, singer_merged=false, singer_first="#40b0ff", singer_chorus="#ffc20e", singer_colors=std::collections::HashMap::new(), singer_palette=Vec::new(), credits=false))]
    #[allow(clippy::too_many_arguments)]
    pub fn display_scene(
        &self,
        t: i64,
        duration_ms: Option<i64>,
        cap_ms: i64,
        safe_render: bool,
        stall_offset_ms: i64,
        stall_sokuon: bool,
        flow: &str,
        lines: usize,
        interlude_gap_ms: i64,
        hint_intro: Vec<String>,
        hint_interlude: Vec<String>,
        hint_outro: Vec<String>,
        singer_style: Option<&str>,
        singer_single: bool,
        singer_merged: bool,
        singer_first: &str,
        singer_chorus: &str,
        singer_colors: std::collections::HashMap<String, String>,
        singer_palette: Vec<String>,
        credits: bool,
    ) -> PyResult<(String, Option<i64>, Option<i64>)> {
        let s = self.lock();
        let ctx = time_context(&s, duration_ms, cap_ms);
        let stall = safe_render.then_some(karastella_core::edit::session::StallOptions {
            offset_ms: stall_offset_ms,
            space: true,
            symbol: true,
            sokuon: stall_sokuon,
        });
        let layout = karastella_core::display::Layout {
            flow: karastella_core::display::Flow::parse_setting(flow).unwrap_or_default(),
            lines,
            interlude_gap_ms,
            hints: hints(hint_intro, hint_interlude, hint_outro),
            singers: singer_opts(
                singer_style,
                singer_single,
                singer_merged,
                singer_first,
                singer_chorus,
                singer_colors,
                singer_palette,
            ),
            credits,
        };
        let sc = s.display_scene(t, ctx, stall, layout);
        let json = serde_json::to_string(&sc)
            .map_err(|e| pyo3::exceptions::PyRuntimeError::new_err(e.to_string()))?;
        Ok((
            json,
            (sc.valid_from != i64::MIN).then_some(sc.valid_from),
            (sc.valid_until != i64::MAX).then_some(sc.valid_until),
        ))
    }

    /// 桌面歌詞的顯示時間軸：整首算一次（釋放 GIL）。`reading`：`none`｜`ruby`｜`dual`；
    /// `translation_visible`、`translation_track`（`auto`｜`lang:…`｜`name:…`）、`translation_fallback`（`first`｜`none`）照
    /// settings §8.14；`song_cjk`：這首的指定（`ja`、`zh-Hant`、`zh-Hans`；None＝自動）；`cjk_default`：全域預設；
    /// `countdown_ms`：前奏倒數（行前的空白超過幾毫秒才顯示；None＝不顯示）。專案自己的隱藏軌與讀音顯示不用（lyrics-ui §2）。
    #[pyo3(signature = (duration_ms=None, cap_ms=5000, reading="ruby", simultaneous=true, romanization=true,
        translation_visible=true, translation_track="auto", translation_fallback="first", song_cjk=None, cjk_default="ja",
        countdown_ms=None, safe_render=true, stall_offset_ms=75, stall_sokuon=false, flow="scroll", lines=2,
        interlude_gap_ms=5000, hint_intro=Vec::new(), hint_interlude=Vec::new(), hint_outro=Vec::new(), singer_style=None, singer_single=false, singer_merged=false, singer_first="#40b0ff", singer_chorus="#ffc20e", singer_colors=std::collections::HashMap::new(), singer_palette=Vec::new(), credits=false))]
    #[allow(clippy::too_many_arguments)]
    pub fn display(
        &self,
        py: Python<'_>,
        duration_ms: Option<i64>,
        cap_ms: i64,
        reading: &str,
        simultaneous: bool,
        romanization: bool,
        translation_visible: bool,
        translation_track: &str,
        translation_fallback: &str,
        song_cjk: Option<&str>,
        cjk_default: &str,
        countdown_ms: Option<i64>,
        safe_render: bool,
        stall_offset_ms: i64,
        stall_sokuon: bool,
        flow: &str,
        lines: usize,
        interlude_gap_ms: i64,
        hint_intro: Vec<String>,
        hint_interlude: Vec<String>,
        hint_outro: Vec<String>,
        singer_style: Option<&str>,
        singer_single: bool,
        singer_merged: bool,
        singer_first: &str,
        singer_chorus: &str,
        singer_colors: std::collections::HashMap<String, String>,
        singer_palette: Vec<String>,
        credits: bool,
    ) -> PyResult<crate::overlay::Display> {
        use karastella_core::fontrun::Cjk;
        let reading = match reading {
            "none" => ReadingDisplay::None,
            "ruby" => ReadingDisplay::Ruby,
            "dual" | "dual_line" => ReadingDisplay::DualLine,
            other => {
                return Err(pyo3::exceptions::PyValueError::new_err(format!(
                    "unknown reading display `{other}`"
                )));
            }
        };
        let (doc, ctx, interlude_marks, by_list) = {
            let s = self.lock();
            (
                s.document().clone(),
                time_context(&s, duration_ms, cap_ms),
                s.song_interlude().marks.clone(),
                s.singers_by_list(),
            )
        };
        let translations = karastella_core::display::pick_translation(
            &doc,
            translation_visible,
            translation_track,
            translation_fallback != "none",
        );
        let opts = karastella_core::display::Options {
            ctx,
            hidden: Default::default(),
            reading,
            simultaneous,
            romanization,
            translations,
            song_cjk: song_cjk.and_then(Cjk::parse_setting),
            cjk_default: Cjk::parse_setting(cjk_default).unwrap_or(Cjk::Ja),
            countdown_gap_ms: countdown_ms,
            stall: safe_render.then_some(karastella_core::edit::session::StallOptions {
                offset_ms: stall_offset_ms,
                space: true,
                symbol: true,
                sokuon: stall_sokuon,
            }),
            flow: karastella_core::display::Flow::parse_setting(flow).unwrap_or_default(),
            lines,
            interlude_gap_ms,
            hints: hints(hint_intro, hint_interlude, hint_outro),
            interlude_marks,
            singers: singer_opts(
                singer_style,
                singer_single,
                singer_merged,
                singer_first,
                singer_chorus,
                singer_colors,
                singer_palette,
            )
            .map(|mut o| {
                o.by_list = by_list;
                o
            }),
            credits,
        };
        let d = py.detach(|| karastella_core::display::Display::build(&doc, &opts));
        Ok(crate::overlay::Display::from_core(d))
    }

    /// 外掛格式的寫選項（匯出對話框；extension-and-abi §2.2）：同 `Plugins.format_options`，值另外疊上讀入時記下的同名讀選項。
    #[pyo3(signature = (format, plugins, lang, config_dir=None))]
    pub fn plugin_write_options(
        &self,
        format: &str,
        plugins: &crate::plugins::Plugins,
        lang: &str,
        config_dir: Option<PathBuf>,
    ) -> Vec<crate::plugins::OptionRow> {
        let s = self.lock();
        let recorded = s.document().source.as_ref().map(|x| &x.options);
        plugins.options_of(format, "write", lang, config_dir.as_deref(), recorded)
    }

    /// 讀入之後有沒有改過會影響輸出的東西（保守：有疑問就是改過）。
    #[getter]
    pub fn unedited(&self) -> bool {
        self.lock().unedited()
    }

    /// 匯出的預設格式（讀入時的格式；新文件是 a2）。
    #[getter]
    pub fn export_format(&self) -> String {
        self.lock().export_format().as_str().to_string()
    }

    /// 寫出（不寫檔）。`format`：格式 id（None＝讀入時的格式）；`offset`："keep_tag"／"apply"；
    /// `encoding`：編碼的標籤；`newline`："lf"／"crlf"／"cr"。沒給的照原檔的寫法與設定（ir-reference §9）。
    ///
    /// 回傳 {format, files: [{role, ext, suffix, bytes}], losses: [{code, count}], notices: JSON,
    /// options: {encoding, bom, newline, offset, reading, translation, tracks, decimals, prefix, guard_space, 以及下面 10 個}, shortcut}；
    /// 字幕、ASS、LRC 系列的其餘選項（design/dialogs §3.1）：reading_bracket、dual_fold、emphasis_bold、fix_player、lang_tags 是 bool；
    /// simultaneous "insert"／"none"；subtitle_layout "same"／"separate"；trailing_space "keep"／"strip"／"add"；
    /// ass_styles "keep"／"tool"；ass_karaoke "keep"／"kf"／"k"／"ko"。擋下時丟 `ExportBlocked(代碼, 參數, 位置數, 說明, 位置的清單)`。
    #[allow(clippy::too_many_arguments)]
    #[pyo3(signature = (format=None, plugins=None, config_dir=None, offset=None, encoding=None, bom=None, newline=None, stake_tags=false, reading=None, translation=None, tracks=None, decimals=None, prefix=None, guard_space=None, reading_bracket=None, dual_fold=None, simultaneous=None, subtitle_layout=None, emphasis_bold=None, fix_player=None, lang_tags=None, trailing_space=None, ass_styles=None, ass_karaoke=None, plugin=None))]
    pub fn export<'py>(
        &self,
        py: Python<'py>,
        format: Option<String>,
        plugins: Option<Py<crate::plugins::Plugins>>,
        config_dir: Option<PathBuf>,
        offset: Option<String>,
        encoding: Option<String>,
        bom: Option<bool>,
        newline: Option<String>,
        stake_tags: bool,
        reading: Option<String>,
        translation: Option<String>,
        tracks: Option<String>,
        decimals: Option<String>,
        prefix: Option<String>,
        guard_space: Option<bool>,
        reading_bracket: Option<bool>,
        dual_fold: Option<bool>,
        simultaneous: Option<String>,
        subtitle_layout: Option<String>,
        emphasis_bold: Option<bool>,
        fix_player: Option<bool>,
        lang_tags: Option<bool>,
        trailing_space: Option<String>,
        ass_styles: Option<String>,
        ass_karaoke: Option<String>,
        plugin: Option<BTreeMap<String, String>>,
    ) -> PyResult<Bound<'py, PyDict>> {
        use karastella_core::edit::session::ExportChoice;
        use karastella_core::formats::write::{
            AssKaraoke, AssStyles, OffsetOutput, SimultaneousOutput, SubtitleLayout, TrailingSpace,
        };
        let to = match format.as_deref() {
            Some(f) => Found::parse(f).ok_or_else(|| {
                pyo3::exceptions::PyValueError::new_err(format!("unknown format `{f}`"))
            })?,
            None => self.lock().export_format(),
        };
        let simultaneous = match simultaneous.as_deref() {
            None => None,
            Some("insert") => Some(SimultaneousOutput::Insert),
            Some("none") => Some(SimultaneousOutput::None),
            Some(v) => {
                return Err(pyo3::exceptions::PyValueError::new_err(format!(
                    "unknown simultaneous `{v}`"
                )));
            }
        };
        let subtitle_layout = match subtitle_layout.as_deref() {
            None => None,
            Some("same") => Some(SubtitleLayout::Same),
            Some("separate") => Some(SubtitleLayout::Separate),
            Some(v) => {
                return Err(pyo3::exceptions::PyValueError::new_err(format!(
                    "unknown subtitle_layout `{v}`"
                )));
            }
        };
        let trailing_space = match trailing_space.as_deref() {
            None => None,
            Some("keep") => Some(TrailingSpace::Keep),
            Some("strip") => Some(TrailingSpace::Strip),
            Some("add") => Some(TrailingSpace::Add),
            Some(v) => {
                return Err(pyo3::exceptions::PyValueError::new_err(format!(
                    "unknown trailing_space `{v}`"
                )));
            }
        };
        let ass_styles = match ass_styles.as_deref() {
            None => None,
            Some("keep") => Some(AssStyles::Keep),
            Some("tool") => Some(AssStyles::Tool),
            Some(v) => {
                return Err(pyo3::exceptions::PyValueError::new_err(format!(
                    "unknown ass_styles `{v}`"
                )));
            }
        };
        let ass_karaoke = match ass_karaoke.as_deref() {
            None => None,
            Some("keep") => Some(AssKaraoke::Keep),
            Some("kf") => Some(AssKaraoke::Kf),
            Some("k") => Some(AssKaraoke::K),
            Some("ko") => Some(AssKaraoke::Ko),
            Some(v) => {
                return Err(pyo3::exceptions::PyValueError::new_err(format!(
                    "unknown ass_karaoke `{v}`"
                )));
            }
        };
        let choice = ExportChoice {
            offset: match offset.as_deref() {
                None => None,
                Some("keep_tag") => Some(OffsetOutput::KeepTag),
                Some("apply") => Some(OffsetOutput::Apply),
                Some(o) => {
                    return Err(pyo3::exceptions::PyValueError::new_err(format!(
                        "unknown offset `{o}`"
                    )));
                }
            },
            encoding: match encoding.as_deref() {
                None => None,
                Some(e) => Some(karastella_core::encoding::parse_label(e).ok_or_else(|| {
                    pyo3::exceptions::PyValueError::new_err(format!("unknown encoding `{e}`"))
                })?),
            },
            bom,
            newline: newline.as_deref().map(newline_of).transpose()?,
            stake_tags,
            reading: reading.as_deref().map(reading_of).transpose()?,
            translation: translation.as_deref().map(translation_of).transpose()?,
            tracks: tracks.as_deref().map(tracks_of).transpose()?,
            decimals: decimals.as_deref().map(decimals_of).transpose()?,
            prefix: prefix.as_deref().map(prefix_of).transpose()?,
            guard_space,
            reading_bracket,
            dual_fold,
            simultaneous,
            subtitle_layout,
            emphasis_bold,
            fix_player,
            lang_tags,
            trailing_space,
            ass_styles,
            ass_karaoke,
            plugin: plugin.unwrap_or_default().into_iter().collect(),
        };
        let (snap, project) = {
            let s = self.lock();
            (s.export_snapshot(), s.project_layer())
        };
        let baseline = snap.baseline.clone();
        let result = py.detach(|| {
            let settings = settings_with(config_dir.as_deref(), &project);
            with_host(plugins.as_ref(), |host| {
                snap.write(host, &settings, &to, &choice)
            })
        });
        let core = self.lock();
        let places = |list: &[karastella_core::diag::Location], cap: usize| {
            list.iter()
                .take(cap)
                .map(|at| place_dict(py, &core, at))
                .collect::<PyResult<Vec<_>>>()
        };
        let (out, opts) = result.map_err(|e| {
            let args = serde_json::to_string(&e.args).unwrap_or_else(|_| "{}".into());
            // 第五個：擋下的那些位置
            let at: Vec<Py<PyAny>> = places(&e.positions, BLOCKED_PLACES)
                .unwrap_or_default()
                .into_iter()
                .map(|d| d.into_any().unbind())
                .collect();
            ExportBlocked::new_err((
                e.code.clone(),
                args,
                e.positions.len(),
                e.message.clone(),
                at,
            ))
        })?;
        let d = PyDict::new(py);
        d.set_item("format", to.as_str())?;
        let files = pyo3::types::PyList::empty(py);
        for f in &out.files {
            let fd = PyDict::new(py);
            fd.set_item(
                "role",
                match f.role {
                    karastella_core::formats::write::FileRole::Main => "main",
                    karastella_core::formats::write::FileRole::Translation(_) => "translation",
                },
            )?;
            fd.set_item("ext", &f.ext)?;
            fd.set_item("suffix", &f.suffix)?;
            fd.set_item("bytes", pyo3::types::PyBytes::new(py, &f.bytes))?;
            files.append(fd)?;
        }
        d.set_item("files", files)?;
        let losses = pyo3::types::PyList::empty(py);
        for l in &out.losses {
            let ld = PyDict::new(py);
            ld.set_item("code", &l.code)?;
            ld.set_item("count", l.count)?;
            ld.set_item("positions", places(&l.positions, LOSS_PLACES)?)?;
            losses.append(ld)?;
        }
        drop(core);
        d.set_item("losses", losses)?;
        d.set_item(
            "notices",
            serde_json::to_string(&out.notices).unwrap_or_else(|_| "[]".into()),
        )?;
        let od = PyDict::new(py);
        od.set_item("encoding", opts.encoding.name().to_ascii_lowercase())?;
        od.set_item("bom", opts.bom)?;
        od.set_item("newline", newline_str(opts.newline))?;
        od.set_item("reading", reading_str(opts.reading))?;
        od.set_item("translation", translation_str(opts.translation))?;
        od.set_item("tracks", tracks_str(opts.tracks))?;
        od.set_item("decimals", decimals_str(opts.decimals))?;
        od.set_item("prefix", prefix_str(opts.prefix))?;
        od.set_item("guard_space", opts.guard_space)?;
        od.set_item("reading_bracket", opts.reading_bracket)?;
        od.set_item("dual_fold", opts.dual_fold)?;
        od.set_item(
            "simultaneous",
            match opts.simultaneous {
                SimultaneousOutput::Insert => "insert",
                SimultaneousOutput::None => "none",
            },
        )?;
        od.set_item(
            "subtitle_layout",
            match opts.subtitle_layout {
                SubtitleLayout::Same => "same",
                SubtitleLayout::Separate => "separate",
            },
        )?;
        od.set_item("emphasis_bold", opts.emphasis_bold)?;
        od.set_item("fix_player", opts.fix_player)?;
        od.set_item("lang_tags", opts.lang_tags)?;
        od.set_item(
            "trailing_space",
            match opts.trailing_space {
                TrailingSpace::Keep => "keep",
                TrailingSpace::Strip => "strip",
                TrailingSpace::Add => "add",
            },
        )?;
        od.set_item(
            "ass_styles",
            match opts.ass_styles {
                AssStyles::Keep => "keep",
                AssStyles::Tool => "tool",
            },
        )?;
        od.set_item(
            "ass_karaoke",
            match opts.ass_karaoke {
                AssKaraoke::Keep => "keep",
                AssKaraoke::Kf => "kf",
                AssKaraoke::K => "k",
                AssKaraoke::Ko => "ko",
            },
        )?;
        od.set_item(
            "offset",
            match opts.offset {
                OffsetOutput::KeepTag => "keep_tag",
                OffsetOutput::Apply => "apply",
            },
        )?;
        d.set_item("options", od)?;
        d.set_item(
            "shortcut",
            baseline.is_some_and(|b| out.files.len() == 1 && out.files[0].bytes == b),
        )?;
        Ok(d)
    }

    /// 快速匯出記住的上次匯出（JSON；沒有時 None）。
    #[getter]
    pub fn quick_export(&self) -> Option<String> {
        self.lock().quick_export().map(|v| v.to_string())
    }

    /// 記住這次匯出（JSON 物件；None 清掉）。不算未存變更，存專案時一併寫入。
    #[pyo3(signature = (value=None))]
    pub fn set_quick_export(&self, value: Option<String>) -> PyResult<()> {
        let v = match value {
            Some(s) => Some(
                serde_json::from_str::<serde_json::Value>(&s)
                    .ok()
                    .filter(serde_json::Value::is_object)
                    .ok_or_else(|| {
                        pyo3::exceptions::PyValueError::new_err(
                            "quick export must be a JSON object",
                        )
                    })?,
            ),
            None => None,
        };
        self.lock().set_quick_export(v);
        Ok(())
    }

    /// 這個專案上次匯出的選擇（JSON `{ "format", "options" }`；沒有時 None；design/dialogs §3.1）。
    #[getter]
    pub fn last_export(&self) -> Option<String> {
        self.lock().last_export().map(|v| v.to_string())
    }

    /// 記住這次匯出的選擇（JSON 物件；None 清掉）。不算未存變更，存專案時一併寫入。
    #[pyo3(signature = (value=None))]
    pub fn set_last_export(&self, value: Option<String>) -> PyResult<()> {
        let v = match value {
            Some(s) => Some(
                serde_json::from_str::<serde_json::Value>(&s)
                    .ok()
                    .filter(serde_json::Value::is_object)
                    .ok_or_else(|| {
                        pyo3::exceptions::PyValueError::new_err("last export must be a JSON object")
                    })?,
            ),
            None => None,
        };
        self.lock().set_last_export(v);
        Ok(())
    }

    /// 全曲偏移（毫秒，IR 的方向：正值＝延後）；沒有時 None。
    #[getter]
    pub fn offset_ms(&self) -> Option<i64> {
        self.lock()
            .document()
            .meta
            .offset
            .as_ref()
            .map(|o| i64::from(o.ms.get()))
    }

    /// 往返的比對（formats/README §6）：寫成 `via`（None＝讀入時的格式）→ 讀回來 → 和目前的文件比。
    /// 回傳 {diffs: [說明], losses: [{code, count}]}（diffs 空的＝相等）；寫出或讀回失敗時丟 `ExportBlocked`。
    #[pyo3(signature = (via=None, plugins=None, config_dir=None))]
    pub fn roundtrip<'py>(
        &self,
        py: Python<'py>,
        via: Option<String>,
        plugins: Option<Py<crate::plugins::Plugins>>,
        config_dir: Option<PathBuf>,
    ) -> PyResult<Bound<'py, PyDict>> {
        use karastella_core::compare::RoundtripError;
        let via = match via.as_deref() {
            Some(f) => Found::parse(f).ok_or_else(|| {
                pyo3::exceptions::PyValueError::new_err(format!("unknown format `{f}`"))
            })?,
            None => self.lock().export_format(),
        };
        let (snap, project) = {
            let s = self.lock();
            (s.export_snapshot(), s.project_layer())
        };
        let r = py.detach(|| {
            let settings = settings_with(config_dir.as_deref(), &project);
            with_host(plugins.as_ref(), |host| {
                snap.roundtrip(host, &settings, &via)
            })
        });
        let r = r.map_err(|e| match e {
            RoundtripError::NotImplemented => ExportBlocked::new_err((
                "roundtrip.unsupported".to_string(),
                "{}".to_string(),
                0usize,
                String::new(),
            )),
            RoundtripError::Write(e) => {
                ExportBlocked::new_err((e.code, "{}".to_string(), e.positions.len(), e.message))
            }
            RoundtripError::Read(e) => {
                ExportBlocked::new_err((e.code, "{}".to_string(), 0usize, e.message))
            }
        })?;
        let d = PyDict::new(py);
        d.set_item("diffs", r.diffs.clone())?;
        let losses = pyo3::types::PyList::empty(py);
        for l in &r.written.losses {
            let ld = PyDict::new(py);
            ld.set_item("code", &l.code)?;
            ld.set_item("count", l.count)?;
            losses.append(ld)?;
        }
        d.set_item("losses", losses)?;
        Ok(d)
    }

    /// 讀入時交給 reader 的位元組的 SHA-256、格式與編碼（記住的紀錄的鍵；ir-reference §9）；新文件是 None。
    #[getter]
    pub fn source_key(&self) -> Option<(String, String, String)> {
        self.lock().source_key()
    }

    /// 有時間的範圍（最早的開始, 最晚的結束）；沒有時 None。
    #[pyo3(signature = (simultaneous=true, translation=true, duration_ms=None, cap_ms=5000))]
    pub fn timeline_extent(
        &self,
        simultaneous: bool,
        translation: bool,
        duration_ms: Option<i64>,
        cap_ms: i64,
    ) -> Option<(i64, i64)> {
        let s = self.lock();
        let ctx = time_context(&s, duration_ms, cap_ms);
        s.timeline_extent(simultaneous, translation, ctx)
    }

    /// 匯出的預設格式：讀入時的格式；新文件照設定的 `output.format`（全域＋專案覆寫）。
    #[pyo3(signature = (config_dir=None))]
    pub fn default_export_format(&self, config_dir: Option<PathBuf>) -> String {
        let s = self.lock();
        let settings = settings_with(config_dir.as_deref(), &s.project_layer());
        s.default_export_format(&settings).as_str().to_string()
    }

    /// 專案覆寫的設定（project-format `settings`，JSON 物件，照 TOML 的表格巢狀）。
    pub fn project_settings(&self) -> String {
        serde_json::Value::Object(self.lock().project_settings().clone()).to_string()
    }

    /// 專案覆寫裡驗證過、會採用的值：`{"output.format": 值…}` 的 JSON（不能覆寫或不合的鍵不列）。
    pub fn project_values(&self) -> String {
        let layer = self.lock().project_layer();
        let m: serde_json::Map<String, serde_json::Value> = layer
            .values
            .iter()
            .map(|(k, v)| (k.join("."), crate::config::to_json(v)))
            .collect();
        serde_json::Value::Object(m).to_string()
    }

    /// 改專案覆寫：`[(表格, 鍵, 值的 JSON 或 None＝改回跟隨全域)]`；一個復原步驟、算未存變更。
    /// 拒絕時丟 `EditRefused`：read_only、not_overridable、invalid_value、unchanged。
    pub fn set_project_settings<'py>(
        &self,
        py: Python<'py>,
        changes: Vec<(String, String, Option<String>)>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let mut parsed = Vec::with_capacity(changes.len());
        for (table, key, value) in changes {
            let v = match value {
                Some(j) => Some(serde_json::from_str(&j).map_err(|e| {
                    pyo3::exceptions::PyValueError::new_err(format!(
                        "bad JSON for {table}.{key}: {e}"
                    ))
                })?),
                None => None,
            };
            parsed.push((table, key, v));
        }
        let cs = self
            .lock()
            .set_project_settings(&parsed)
            .map_err(project_setting_refused)?;
        change_dict(py, &cs)
    }

    /// 曲目資訊的正規化（批次整理曲目資訊；metadata-and-info-block §3）：
    /// `colon` 是 fullwidth／halfwidth／keep，`title_case` 是 keep／as_display／lower／title，`label_profile` 是 ja 或 None。
    /// `apply`＝False 時只試算。回 `(項目 [(種類, 改前, 改後, 會丟的時間數)], 變更集或 None)`；沒有要改的時項目是空的。
    #[pyo3(signature = (colon, title_case, label_profile=None, separators=Vec::new(), join=String::new(), apply=false))]
    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    pub fn normalize_meta<'py>(
        &self,
        py: Python<'py>,
        colon: &str,
        title_case: &str,
        label_profile: Option<String>,
        separators: Vec<String>,
        join: String,
        apply: bool,
    ) -> PyResult<(
        Vec<(&'static str, String, String, usize)>,
        Option<Bound<'py, PyDict>>,
    )> {
        use karastella_core::edit::session::{
            Colon, NormalizeOptions, NormalizeRefusal, TitleCase,
        };
        let colon = match colon {
            "fullwidth" => Colon::Fullwidth,
            "halfwidth" => Colon::Halfwidth,
            _ => Colon::Keep,
        };
        let title_case = match title_case {
            "as_display" => TitleCase::AsDisplay,
            "lower" => TitleCase::Lower,
            "title" => TitleCase::Title,
            _ => TitleCase::Keep,
        };
        let o = NormalizeOptions {
            colon,
            title_case,
            label_profile,
            artist_separators: separators,
            artist_join: join,
        };
        let mut s = self.lock();
        let plan = match s.normalize_plan(&o) {
            Ok(p) => p,
            Err(NormalizeRefusal::Unchanged) => return Ok((Vec::new(), None)),
            Err(NormalizeRefusal::ReadOnly) => return Err(EditRefused::new_err("read_only")),
            Err(NormalizeRefusal::Stale) => return Err(EditRefused::new_err("stale_plan")),
        };
        let items = plan
            .items
            .iter()
            .map(|i| (i.what, i.before.clone(), i.after.clone(), i.lost_times))
            .collect();
        if !apply {
            return Ok((items, None));
        }
        let cs = s
            .normalize_commit(plan)
            .map_err(|_| EditRefused::new_err("stale_plan"))?;
        drop(s);
        Ok((items, Some(change_dict(py, &cs)?)))
    }

    /// 讀音顯示（none、ruby、dual_line；雙行時歌詞表多讀音列）。
    pub fn set_reading_display<'py>(
        &self,
        py: Python<'py>,
        display: &str,
    ) -> PyResult<Bound<'py, PyDict>> {
        let d = match display {
            "none" => ReadingDisplay::None,
            "ruby" => ReadingDisplay::Ruby,
            "dual_line" => ReadingDisplay::DualLine,
            other => {
                return Err(pyo3::exceptions::PyValueError::new_err(format!(
                    "unknown reading display `{other}`"
                )));
            }
        };
        let cs = self.lock().set_reading_display(d);
        change_dict(py, &cs)
    }

    /// 開檔後提示列的摘要（studio-ui §1.7）。
    pub fn recognition_summary<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let s = self.lock().recognition_summary();
        let d = PyDict::new(py);
        d.set_item("translation", s.translation)?;
        d.set_item("romanization", s.romanization)?;
        d.set_item("reading", s.reading)?;
        d.set_item("suggested", s.suggested)?;
        d.set_item("unclassified", s.unclassified)?;
        d.set_item("doubts", s.doubts)?;
        d.set_item("incomplete", s.incomplete)?;
        d.set_item("other", s.other)?;
        d.set_item("prefix_like", s.prefix_like)?;
        d.set_item("lyric_lines", s.lyric_lines)?;
        Ok(d)
    }

    /// 文件的 IR（JSON）。只在測試版（功能 `testing`）：驗收時比對存讀前後的 IR 用；畫面不拿 IR。
    #[cfg(feature = "testing")]
    pub fn _ir_json(&self) -> String {
        self.lock().document().to_json().unwrap_or_default()
    }

    /// 讀入時（辨識前）的文件，照組排好（JSON）；沒有辨識結果時 None。只在測試版：驗收時比「全部還原＝讀入時」用。
    #[cfg(feature = "testing")]
    pub fn _baseline_ir_json(&self) -> Option<String> {
        self.lock()
            .recognized_baseline()
            .and_then(|d| d.to_json().ok())
    }

    /// 目前的選取：`(軌 id, 行 id, 站)` 或 None；站是 "head"、"end" 或單位的序號。
    #[getter]
    pub fn selection(&self) -> SelTuple {
        sel_tuple(self.lock().selection())
    }

    /// 改選取（不進復原歷史）；行不存在時清掉。回傳變更集。
    pub fn select<'py>(
        &self,
        py: Python<'py>,
        track: u32,
        line: u32,
        station: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let st = station_of(station)?;
        let sel = Selection::at(id_of(track)?, id_of(line)?, st);
        let mut core = self.lock();
        core.select(sel);
        let cs = core.move_selection_noop();
        change_dict(py, &cs)
    }

    /// 用方向鍵移動選取：`"up"`、`"down"`、`"left"`、`"right"`。
    pub fn move_selection<'py>(
        &self,
        py: Python<'py>,
        direction: &str,
    ) -> PyResult<Bound<'py, PyDict>> {
        let dir = match direction {
            "up" => Move::Up,
            "down" => Move::Down,
            "left" => Move::Left,
            "right" => Move::Right,
            other => {
                return Err(pyo3::exceptions::PyValueError::new_err(format!(
                    "unknown direction `{other}`"
                )));
            }
        };
        let cs = self.lock().move_selection(dir);
        change_dict(py, &cs)
    }

    /// 一站設成 `eff` 會怎樣：(一起改的另一站〔"head"、0 或 None〕, "ok"／"reverse"／"zero_gap")；沒有選取時 None。
    /// `at`：(軌, 行, 站)，不給＝目前選取的那一站。
    #[pyo3(signature = (eff, at=None))]
    pub fn set_time_note(
        &self,
        eff: i64,
        at: Option<(u32, u32, Bound<'_, PyAny>)>,
    ) -> PyResult<Option<TimeNote>> {
        let at = match at {
            Some((track, line, station)) => Some(Selection::at(
                id_of(track)?,
                id_of(line)?,
                station_of(&station)?,
            )),
            None => None,
        };
        let core = self.lock();
        let Some(n) = core.set_time_note_at(at.unwrap_or_else(|| core.selection()), eff) else {
            return Ok(None);
        };
        Ok(Some((
            n.coupled.map(station_py),
            match n.order {
                Order::Ok => "ok",
                Order::Reverse => "reverse",
                Order::ZeroGap => "zero_gap",
            },
        )))
    }

    /// 在目前選取的站設定時間（有效時間的毫秒）。不做時丟 `EditRefused(原因)`。
    pub fn set_time<'py>(&self, py: Python<'py>, eff: i64) -> PyResult<Bound<'py, PyDict>> {
        let mut core = self.lock();
        let station = core.selection().station;
        let cs = core
            .apply_time(TimeAction::Set { station, eff })
            .map_err(refused)?;
        change_dict(py, &cs)
    }

    /// 時間軸上拖單位方塊的右緣：改這個單位自己的結束時間（行中的停頓），並選到它。不做時丟 `EditRefused(原因)`。
    pub fn set_unit_end<'py>(
        &self,
        py: Python<'py>,
        track: u32,
        line: u32,
        unit: usize,
        eff: i64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let (track, line) = (id_of(track)?, id_of(line)?);
        let cs = self
            .lock()
            .set_unit_end(track, line, unit, eff)
            .map_err(refused)?;
        change_dict(py, &cs)
    }

    /// 清掉目前選取的站的時間（只清這一站）。
    pub fn clear_time<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let mut core = self.lock();
        let station = core.selection().station;
        let cs = core
            .apply_time(TimeAction::Clear { station })
            .map_err(refused)?;
        change_dict(py, &cs)
    }

    // ------------------------------------------------------------------ 切分（studio-ui §2.2「切分 ▸」；tap-flow §5）

    /// 試算切分的指令（不改文件）：`kind` 是 "merge"、"merge_prev"、"split"（要 `at`：選取單位文字裡的位元組位置的清單）、
    /// "reseg_line"、"reseg_all"、"merge_range"、"clear_range"、"distribute"（`include_manual` 在這裡當「覆寫」），
    /// 或 "edit_text"（原地改字：要 `text`；`drop` 是取消「保留這個時間」的單位 id）；`rules` 是 `editor.segment_rules` 的表、`latin_split` 是 "word"／"letter"。
    /// 回傳試算結果（`seg_commit` 用它的 `revision` 套用）。
    #[pyo3(signature = (kind, at=None, include_manual=false, rules=None, latin_split=None, text=None, drop=None, reading_cuts=None, keep_reading_times=true))]
    #[allow(clippy::too_many_arguments)] // Python 端的關鍵字參數
    pub fn seg_plan<'py>(
        &self,
        py: Python<'py>,
        kind: &str,
        at: Option<Vec<usize>>,
        include_manual: bool,
        rules: Option<BTreeMap<String, bool>>,
        latin_split: Option<&str>,
        text: Option<String>,
        drop: Option<Vec<u32>>,
        reading_cuts: Option<Vec<usize>>,
        keep_reading_times: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        let action = seg_action(
            kind,
            at,
            include_manual,
            text,
            drop,
            reading_cuts.map(|c| (c, keep_reading_times)),
        )?;
        let rules = seg_rules(rules, latin_split);
        let mut core = self.lock();
        let plan = core.seg_plan(action, &rules).map_err(seg_refused)?;
        let offset = karastella_core::time::offset_of(core.document());
        plan_dict(py, &plan, offset)
    }

    /// 套用最近一次試算（文件變過就丟 `EditRefused("stale_plan")`，要重新試算）；一個復原步驟。
    pub fn seg_commit<'py>(&self, py: Python<'py>, revision: u64) -> PyResult<Bound<'py, PyDict>> {
        let cs = self.lock().seg_commit(revision).map_err(seg_refused)?;
        change_dict(py, &cs)
    }

    /// 試算後不需要給你看就直接套用：回傳 ("applied", 變更集)；要先給你看時不套用，回傳 ("review", 試算結果)。
    #[pyo3(signature = (kind, at=None, include_manual=false, rules=None, latin_split=None, text=None, drop=None, reading_cuts=None, keep_reading_times=true))]
    #[allow(clippy::too_many_arguments)] // Python 端的關鍵字參數
    pub fn seg_apply<'py>(
        &self,
        py: Python<'py>,
        kind: &str,
        at: Option<Vec<usize>>,
        include_manual: bool,
        rules: Option<BTreeMap<String, bool>>,
        latin_split: Option<&str>,
        text: Option<String>,
        drop: Option<Vec<u32>>,
        reading_cuts: Option<Vec<usize>>,
        keep_reading_times: bool,
    ) -> PyResult<(&'static str, Bound<'py, PyDict>)> {
        let action = seg_action(
            kind,
            at,
            include_manual,
            text,
            drop,
            reading_cuts.map(|c| (c, keep_reading_times)),
        )?;
        let rules = seg_rules(rules, latin_split);
        let mut core = self.lock();
        match core.seg_apply(action, &rules).map_err(seg_refused)? {
            Ok(cs) => Ok(("applied", change_dict(py, &cs)?)),
            Err(plan) => {
                let offset = karastella_core::time::offset_of(core.document());
                Ok(("review", plan_dict(py, &plan, offset)?))
            }
        }
    }

    /// 影響預覽按了取消：選過留哪一個的不留到下一次。
    pub fn seg_forget(&self) {
        self.lock().seg_forget();
    }

    /// 影響預覽裡，合成一個的單位 `word` 改留第 `option` 種聲部與強調（試算結果的 `attr_choices`）；沒有這一項時 False。
    pub fn seg_choose(&self, word: u32, option: usize) -> PyResult<bool> {
        Ok(self.lock().seg_choose(id_of(word)?, option))
    }

    /// 試算行的指令：`kind` 是 "insert_above"、"insert_below"、"split"、"join"（"join_keep_second"：行層的欄位留後一行的）、
    /// "delete"（作用在選取的那一行）。
    /// `reading`：分割行切在跨單位ルビ中間時怎麼處理（"cut"：拆開、`reading_at` 是讀音文字裡的位置；"drop"：取消此ルビ；
    /// None：要你選時丟 `EditRefused("crossing_reading")`）。
    #[pyo3(signature = (kind, reading=None, reading_at=0, keep_reading_times=true))]
    pub fn line_plan<'py>(
        &self,
        py: Python<'py>,
        kind: &str,
        reading: Option<&str>,
        reading_at: usize,
        keep_reading_times: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        let action = line_action(kind, reading, reading_at, keep_reading_times)?;
        let mut core = self.lock();
        let plan = core.line_plan(action).map_err(line_refused)?;
        let offset = karastella_core::time::offset_of(core.document());
        line_plan_dict(py, &plan, offset)
    }

    /// 套用最近一次行的試算（文件變過就丟 `EditRefused("stale_plan")`）；一個復原步驟。
    pub fn line_commit<'py>(&self, py: Python<'py>, revision: u64) -> PyResult<Bound<'py, PyDict>> {
        let cs = self.lock().line_commit(revision).map_err(line_refused)?;
        change_dict(py, &cs)
    }

    /// 試算後不需要給你看就直接套用：("applied", 變更集)；要先給你看時 ("review", 試算結果)。
    #[pyo3(signature = (kind, reading=None, reading_at=0, keep_reading_times=true))]
    pub fn line_apply<'py>(
        &self,
        py: Python<'py>,
        kind: &str,
        reading: Option<&str>,
        reading_at: usize,
        keep_reading_times: bool,
    ) -> PyResult<(&'static str, Bound<'py, PyDict>)> {
        let action = line_action(kind, reading, reading_at, keep_reading_times)?;
        let mut core = self.lock();
        match core.line_apply(action).map_err(line_refused)? {
            Ok(cs) => Ok(("applied", change_dict(py, &cs)?)),
            Err(plan) => {
                let offset = karastella_core::time::offset_of(core.document());
                Ok(("review", line_plan_dict(py, &plan, offset)?))
            }
        }
    }

    // ------------------------------------------------------------------ 範圍選取（studio-ui §1.9）

    /// Shift＋方向鍵：`"up"`、`"down"`、`"left"`、`"right"`（只在同一條軌裡延伸）。
    pub fn extend_selection<'py>(
        &self,
        py: Python<'py>,
        direction: &str,
    ) -> PyResult<Bound<'py, PyDict>> {
        let dir = match direction {
            "up" => Move::Up,
            "down" => Move::Down,
            "left" => Move::Left,
            "right" => Move::Right,
            other => {
                return Err(pyo3::exceptions::PyValueError::new_err(format!(
                    "unknown direction `{other}`"
                )));
            }
        };
        let cs = self.lock().extend_selection(dir);
        change_dict(py, &cs)
    }

    /// Shift＋點選：延伸到這一站（另一條軌時只選那一站）。
    pub fn select_to<'py>(
        &self,
        py: Python<'py>,
        track: u32,
        line: u32,
        station: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let st = station_of(station)?;
        let cs = self
            .lock()
            .select_to(Selection::at(id_of(track)?, id_of(line)?, st));
        change_dict(py, &cs)
    }

    /// Ctrl＋點選：加一段（目前的選取收進其他段、從這一站另起一段），或取消點到的那一段。
    pub fn add_segment<'py>(
        &self,
        py: Python<'py>,
        track: u32,
        line: u32,
        station: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let st = station_of(station)?;
        let cs = self
            .lock()
            .add_segment(Selection::at(id_of(track)?, id_of(line)?, st));
        change_dict(py, &cs)
    }

    /// Ctrl＋拖曳：從前一站拖到後一站加一段（拖曳中每次移動都可以再叫）。起點落在已選的段裡時也是加一段。
    /// `fresh`：另一次拖曳（放開時才叫一次）；起點剛好是目前這一段的起頭時也不把它縮短。
    #[pyo3(signature = (from, to, fresh=false))]
    pub fn drag_segment<'py>(
        &self,
        py: Python<'py>,
        from: (u32, u32, Bound<'py, PyAny>),
        to: (u32, u32, Bound<'py, PyAny>),
        fresh: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        let at = |(track, line, station): (u32, u32, Bound<'py, PyAny>)| -> PyResult<Selection> {
            Ok(Selection::at(
                id_of(track)?,
                id_of(line)?,
                station_of(&station)?,
            ))
        };
        let (from, to) = (at(from)?, at(to)?);
        let cs = self.lock().drag_segment(from, to, fresh);
        change_dict(py, &cs)
    }

    /// 選了幾段（不是多段時 1、沒有選取時 0）。
    pub fn segment_count(&self) -> usize {
        self.lock().segment_count()
    }

    /// 多段時每一段蓋到的行：[[(行 id, 第一個單位, 最後一個單位)…]…]（沒有單位的行兩個都是 None）；不是多段時 None。
    #[allow(clippy::type_complexity)]
    pub fn segment_spans(&self) -> Option<Vec<Vec<(u32, Option<usize>, Option<usize>)>>> {
        let (_, segs) = self.lock().segment_spans()?;
        Some(
            segs.into_iter()
                .map(|seg| {
                    seg.into_iter()
                        .map(|(id, span)| (id.get(), span.map(|x| x.0), span.map(|x| x.1)))
                        .collect()
                })
                .collect(),
        )
    }

    /// 回到一段（Esc）。
    pub fn clear_segments(&self) {
        self.lock().clear_segments();
    }

    /// 全選：目前這條軌的全部行。
    pub fn select_all<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let cs = self.lock().select_all_in_track();
        change_dict(py, &cs)
    }

    /// 範圍：(軌 id, [(行 id, (第一個, 最後一個單位) 或 None)])；沒有範圍時 None。
    #[allow(clippy::type_complexity)]
    pub fn selection_range(&self) -> Option<(u32, Vec<(u32, Option<(usize, usize)>)>)> {
        let (t, lines) = self.lock().range_lines()?;
        Some((
            t.get(),
            lines.into_iter().map(|(l, s)| (l.get(), s)).collect(),
        ))
    }

    // ------------------------------------------------------------------ 整段平移、比例縮放（dialogs §8）

    /// 試算：`scope` 是 "selection"、"line"、"all"；`op` 是 "shift"（`value`＝毫秒）、"scale"（`value`＝比例）、
    /// "scale_to"（`value`＝目標結束的有效時間）；`parts` 是 units、heads、ends、readings、translation、
    /// romanization、simultaneous 的布林；`audio_ms`：音檔長度（None＝不檢查曲長）。
    #[pyo3(signature = (scope, op, value, parts=None, audio_ms=None))]
    pub fn transform_plan<'py>(
        &self,
        py: Python<'py>,
        scope: &str,
        op: &str,
        value: f64,
        parts: Option<BTreeMap<String, bool>>,
        audio_ms: Option<i64>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let scope = transform_scope(scope)?;
        #[allow(clippy::cast_possible_truncation)]
        let op = match op {
            "shift" => TransformOp::Shift(value.round() as i64),
            "scale" => TransformOp::Scale(value),
            "scale_to" => TransformOp::ScaleTo(value.round() as i64),
            other => {
                return Err(pyo3::exceptions::PyValueError::new_err(format!(
                    "unknown op `{other}`"
                )));
            }
        };
        let mut p = TransformParts::default();
        if let Some(m) = parts {
            let get = |k: &str, d: bool| m.get(k).copied().unwrap_or(d);
            p = TransformParts {
                units: get("units", p.units),
                heads: get("heads", p.heads),
                ends: get("ends", p.ends),
                readings: get("readings", p.readings),
                translation: get("translation", p.translation),
                romanization: get("romanization", p.romanization),
                simultaneous: get("simultaneous", p.simultaneous),
            };
        }
        let mut s = self.lock();
        let plan = s
            .transform_plan(scope, op, p, audio_ms)
            .map_err(transform_refused)?;
        let d = PyDict::new(py);
        // 每個時間的改前改後：（軌名, 第幾行, 哪一種, 第幾個單位, 那個單位的字, 改前, 改後）；同一行只查一次行號
        let mut at: Option<(Id, Label, Option<usize>)> = None;
        let mut changes = Vec::with_capacity(plan.changes.len());
        for c in &plan.changes {
            if at.as_ref().is_none_or(|x| x.0 != c.line) {
                let (label, number) = line_number(&s, c.track, c.line);
                at = Some((c.line, label, number));
            }
            let (label, number) = at.as_ref().map(|x| (x.1.clone(), x.2)).unwrap_or_default();
            changes.push((
                label,
                number,
                what_str(c.what),
                c.word,
                c.text.clone(),
                c.before,
                c.after,
            ));
        }
        d.set_item("changes", changes)?;
        d.set_item("revision", plan.revision)?;
        d.set_item("kind", plan.kind)?;
        d.set_item("lines", plan.lines)?;
        d.set_item("times", plan.times)?;
        d.set_item("first", plan.first)?;
        d.set_item("last", plan.last)?;
        d.set_item("other_tracks_off", plan.other_tracks_off)?;
        let issues: Vec<(String, Option<u32>, Option<u32>)> = plan
            .issues
            .iter()
            .map(|x| {
                let at = x.at.as_ref();
                (
                    x.code.clone(),
                    at.and_then(|a| a.track).map(|i| i.get()),
                    at.and_then(|a| a.line).map(|i| i.get()),
                )
            })
            .collect();
        d.set_item("issues", issues)?;
        Ok(d)
    }

    /// 平移、縮放的範圍：（軌名, 第一行是第幾行, 最後一行是第幾行, 幾行, 幾個單位）；沒有選取、範圍裡沒有歌詞行時 None。
    pub fn transform_range(&self, scope: &str) -> PyResult<Option<RangeTuple>> {
        let scope = transform_scope(scope)?;
        let s = self.lock();
        Ok(s.transform_range(scope).and_then(|(lines, units)| {
            let (first, last) = (*lines.first()?, *lines.last()?);
            let track = s
                .document()
                .tracks
                .iter()
                .find(|t| t.lines.iter().any(|l| l.id == first))?
                .id;
            let (label, a) = line_number(&s, track, first);
            Some((label, a, line_number(&s, track, last).1, lines.len(), units))
        }))
    }

    /// 套用最近一次的整段平移或比例縮放；一個復原步驟。
    pub fn transform_commit<'py>(
        &self,
        py: Python<'py>,
        revision: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let cs = self
            .lock()
            .transform_commit(revision)
            .map_err(transform_refused)?;
        change_dict(py, &cs)
    }

    // ------------------------------------------------------------------ 尋找、取代、移至（dialogs §4）

    /// 找下一處（`forward`）或上一處：`after` 是上一次找到的那一處的 `key`（None＝從目前的選取開始）。
    /// 回傳 dict（track、line、word、reading、start、end：那一行文字或讀音裡的字（純量值）索引、key、wrapped）；找不到 None。
    #[pyo3(signature = (query, case=false, width=true, scope="all", after=None, forward=true))]
    #[allow(clippy::too_many_arguments)] // Python 端的關鍵字參數
    pub fn find_next<'py>(
        &self,
        py: Python<'py>,
        query: &str,
        case: bool,
        width: bool,
        scope: &str,
        after: Option<(usize, usize, usize)>,
        forward: bool,
    ) -> PyResult<Option<Bound<'py, PyDict>>> {
        let o = find_options(case, width, scope)?;
        let Some((h, wrapped)) = self.lock().find_next(query, &o, after, forward) else {
            return Ok(None);
        };
        let d = PyDict::new(py);
        d.set_item("track", h.track.get())?;
        d.set_item("line", h.line.get())?;
        d.set_item("word", h.word)?;
        d.set_item("reading", h.reading)?;
        d.set_item("start", h.start)?;
        d.set_item("end", h.end)?;
        d.set_item("key", h.key)?;
        d.set_item("wrapped", wrapped)?;
        Ok(Some(d))
    }

    /// 一段文字裡的每一處：[(開頭, 結尾)]（字的索引；原始碼模式的尋找用）。
    #[staticmethod]
    #[pyo3(signature = (text, query, case=false, width=true))]
    pub fn find_in_text(
        text: &str,
        query: &str,
        case: bool,
        width: bool,
    ) -> PyResult<Vec<(usize, usize)>> {
        let o = find_options(case, width, "all")?;
        Ok(karastella_core::edit::session::find_in_text(
            text, query, &o,
        ))
    }

    /// 一共有幾處。
    #[pyo3(signature = (query, case=false, width=true, scope="all"))]
    pub fn find_count(&self, query: &str, case: bool, width: bool, scope: &str) -> PyResult<usize> {
        let o = find_options(case, width, scope)?;
        Ok(self.lock().find_all(query, &o).len())
    }

    /// 取代一處讀音的試算：`nth`、`start`、`end` 照 `find_next` 的結果（`key` 的第二格、`start`、`end`）；用 `seg_commit` 套用。
    #[pyo3(signature = (track, line, nth, start, end, replacement, rules=None, latin_split=None))]
    #[allow(clippy::too_many_arguments)] // Python 端的關鍵字參數
    pub fn replace_reading_plan<'py>(
        &self,
        py: Python<'py>,
        track: u32,
        line: u32,
        nth: usize,
        start: usize,
        end: usize,
        replacement: &str,
        rules: Option<BTreeMap<String, bool>>,
        latin_split: Option<&str>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let rules = seg_rules(rules, latin_split);
        let mut core = self.lock();
        let plan = core
            .seg_plan(
                SegAction::EditLines {
                    edits: Vec::new(),
                    readings: vec![karastella_core::edit::session::ReadingEdit {
                        track: id_of(track)?,
                        line: id_of(line)?,
                        nth,
                        start,
                        end,
                        with: replacement.to_string(),
                    }],
                    drop: Vec::new(),
                },
                &rules,
            )
            .map_err(seg_refused)?;
        let offset = karastella_core::time::offset_of(core.document());
        plan_dict(py, &plan, offset)
    }

    /// 全部取代的試算（文字與讀音）：回傳 (取代的處數, 試算結果)；沒有可取代的丟 `EditRefused("nothing_to_do")`。
    /// `drop`：取消「保留這個時間」的單位 id（照上一次的試算）。用 `seg_commit` 套用。
    #[pyo3(signature = (query, replacement, case=false, width=true, scope="all", drop=None, rules=None, latin_split=None))]
    #[allow(clippy::too_many_arguments)] // Python 端的關鍵字參數
    pub fn replace_all_plan<'py>(
        &self,
        py: Python<'py>,
        query: &str,
        replacement: &str,
        case: bool,
        width: bool,
        scope: &str,
        drop: Option<Vec<u32>>,
        rules: Option<BTreeMap<String, bool>>,
        latin_split: Option<&str>,
    ) -> PyResult<(usize, Bound<'py, PyDict>)> {
        let o = find_options(case, width, scope)?;
        let rules = seg_rules(rules, latin_split);
        let mut core = self.lock();
        let edits = core.replace_all_texts(query, replacement, &o);
        let readings = core.replace_all_readings(query, replacement, &o);
        let count = edits.iter().map(|e| e.3).sum::<usize>() + readings.len();
        let drop = drop
            .unwrap_or_default()
            .into_iter()
            .map(id_of)
            .collect::<PyResult<Vec<_>>>()?;
        let plan = core
            .seg_plan(
                SegAction::EditLines {
                    edits: edits.into_iter().map(|e| (e.0, e.1, e.2)).collect(),
                    readings,
                    drop,
                },
                &rules,
            )
            .map_err(seg_refused)?;
        let offset = karastella_core::time::offset_of(core.document());
        Ok((count, plan_dict(py, &plan, offset)?))
    }

    /// 移至行號：`track`（None＝主歌詞）的第 `number` 行 → (軌 id, 行 id)；沒有這一行 None。
    #[pyo3(signature = (number, track=None))]
    pub fn goto_line(&self, number: usize, track: Option<u32>) -> PyResult<Option<(u32, u32)>> {
        let track = track.map(id_of).transpose()?;
        Ok(self
            .lock()
            .goto_line(track, number)
            .map(|(t, l)| (t.get(), l.get())))
    }

    /// 移至時間：主歌詞裡那個時間（有效時間）所在的行 → (軌 id, 行 id)。
    pub fn goto_time(&self, ms: i64) -> Option<(u32, u32)> {
        self.lock().goto_time(ms).map(|(t, l)| (t.get(), l.get()))
    }

    // ------------------------------------------------------------------ 剪下、複製、貼上（ir-reference §11）

    /// 複製選取：dict（json：IR 片段、text：純文字、lrc：A2 文字、lines、words）；沒有選取時 None。
    pub fn copy_clip<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyDict>>> {
        let Some(c) = self.lock().copy_clip() else {
            return Ok(None);
        };
        let d = PyDict::new(py);
        d.set_item("json", c.json)?;
        d.set_item("text", c.text)?;
        d.set_item("lrc", c.lrc)?;
        d.set_item("lines", c.lines)?;
        d.set_item("words", c.words)?;
        Ok(Some(d))
    }

    /// 剪下單位時：拿掉那幾個單位之後那一行的文字（給原地改字）；剪下整行時 None（用「刪除行」）。
    pub fn cut_text(&self) -> Option<String> {
        self.lock().cut_text()
    }

    /// 試算貼上：`json` 是本程式的片段（優先），沒有時用 `text`（外面來的文字）。用 `line_commit` 套用。
    #[pyo3(signature = (json=None, text=None, rules=None, latin_split=None))]
    pub fn paste_plan<'py>(
        &self,
        py: Python<'py>,
        json: Option<&str>,
        text: Option<&str>,
        rules: Option<BTreeMap<String, bool>>,
        latin_split: Option<&str>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let rules = seg_rules(rules, latin_split);
        let mut core = self.lock();
        let plan = core.paste_plan(json, text, &rules).map_err(line_refused)?;
        let offset = karastella_core::time::offset_of(core.document());
        line_plan_dict(py, &plan, offset)
    }

    // ------------------------------------------------------------------ 軌的指令（studio-ui §1.9；dialogs §6）

    /// 新增一條非主軌：`role` 是 "translation"、"romanization"、"simultaneous"；`part` 是 "lead"、"backing"、"adlib"、
    /// "chorus" 或 None；`order`：在非主軌裡的位置（None＝最後）。回傳 (新軌 id, 變更集)。
    #[pyo3(signature = (role, name=None, lang=None, scheme=None, part=None, order=None))]
    #[allow(clippy::too_many_arguments)] // Python 端的關鍵字參數
    pub fn add_track<'py>(
        &self,
        py: Python<'py>,
        role: &str,
        name: Option<String>,
        lang: Option<String>,
        scheme: Option<String>,
        part: Option<&str>,
        order: Option<usize>,
    ) -> PyResult<(u32, Bound<'py, PyDict>)> {
        let spec = track_spec(role, name, lang, scheme, part, order)?;
        let (id, cs) = self.lock().add_track(&spec).map_err(track_refused)?;
        Ok((id.get(), change_dict(py, &cs)?))
    }

    /// 軌的設定：`track` 是 None 時是目前軌（選取所在的軌；沒有選取時主軌）。回傳 dict（track、role、name、lang、
    /// scheme、part、order）；找不到時 None。
    #[pyo3(signature = (track=None))]
    pub fn track_spec<'py>(
        &self,
        py: Python<'py>,
        track: Option<u32>,
    ) -> PyResult<Option<Bound<'py, PyDict>>> {
        let track = track.map(id_of).transpose()?;
        let Some((id, sp)) = self.lock().track_spec(track) else {
            return Ok(None);
        };
        let d = PyDict::new(py);
        d.set_item("track", id.get())?;
        d.set_item("role", role_str(sp.role))?;
        d.set_item("name", sp.name)?;
        d.set_item("lang", sp.lang)?;
        d.set_item("scheme", sp.scheme)?;
        d.set_item("part", part_str(sp.default_part))?;
        d.set_item("order", sp.order)?;
        Ok(Some(d))
    }

    /// 試算軌設定：回傳 dict（revision、reading_lines、readings、reading_times、scheme_removed、needs_review）。
    #[pyo3(signature = (track, role, name=None, lang=None, scheme=None, part=None, order=None))]
    #[allow(clippy::too_many_arguments)] // Python 端的關鍵字參數
    pub fn track_plan<'py>(
        &self,
        py: Python<'py>,
        track: u32,
        role: &str,
        name: Option<String>,
        lang: Option<String>,
        scheme: Option<String>,
        part: Option<&str>,
        order: Option<usize>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let spec = track_spec(role, name, lang, scheme, part, order)?;
        let p = self
            .lock()
            .track_plan(id_of(track)?, &spec)
            .map_err(track_refused)?;
        let d = PyDict::new(py);
        d.set_item("revision", p.revision)?;
        d.set_item("reading_lines", p.reading_lines)?;
        d.set_item("readings", p.readings)?;
        d.set_item("reading_times", p.reading_times)?;
        d.set_item("scheme_removed", p.scheme_removed)?;
        d.set_item("needs_review", p.needs_review)?;
        Ok(d)
    }

    /// 套用最近一次的軌設定試算；一個復原步驟。
    pub fn track_commit<'py>(
        &self,
        py: Python<'py>,
        revision: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let cs = self.lock().track_commit(revision).map_err(track_refused)?;
        change_dict(py, &cs)
    }

    /// 刪除軌之前的確認內容：(行數, 有自己時間的行數, 時間個數)。主軌丟 `EditRefused("main_track")`。
    pub fn delete_info(&self, track: u32) -> PyResult<(usize, usize, usize)> {
        let i = self
            .lock()
            .delete_info(id_of(track)?)
            .map_err(track_refused)?;
        Ok((i.lines, i.timed_lines, i.times))
    }

    /// 刪除一條非主軌；一個復原步驟。
    pub fn delete_track<'py>(&self, py: Python<'py>, track: u32) -> PyResult<Bound<'py, PyDict>> {
        let cs = self
            .lock()
            .delete_track(id_of(track)?)
            .map_err(track_refused)?;
        change_dict(py, &cs)
    }

    /// 「翻譯」面板的列（studio-ui §1.9）：`[(主歌詞行 id, 第幾行, 主歌詞文字, 這條軌的行 id, 文字)]`；
    /// 未配對的列主歌詞行與第幾行是 None。
    #[allow(clippy::type_complexity)]
    pub fn pair_rows(
        &self,
        track: u32,
    ) -> PyResult<Vec<(Option<u32>, Option<usize>, String, Option<u32>, String)>> {
        let rows = self
            .lock()
            .pair_rows(id_of(track)?)
            .map_err(track_refused)?;
        Ok(rows
            .into_iter()
            .map(|r| {
                (
                    r.main.map(Id::get),
                    r.number,
                    r.main_text,
                    r.line.map(Id::get),
                    r.text,
                )
            })
            .collect())
    }

    /// 在主歌詞行 `main` 旁新增配對到它的行（翻譯面板）；回傳 (新行 id, 變更集)。同時歌詞照切分規則切。
    #[pyo3(signature = (track, main, text, rules=None, latin_split=None))]
    pub fn add_pair_line<'py>(
        &self,
        py: Python<'py>,
        track: u32,
        main: u32,
        text: &str,
        rules: Option<BTreeMap<String, bool>>,
        latin_split: Option<&str>,
    ) -> PyResult<(u32, Bound<'py, PyDict>)> {
        let rules = seg_rules(rules, latin_split);
        let (id, cs) = self
            .lock()
            .add_pair_line(id_of(track)?, id_of(main)?, text, &rules)
            .map_err(track_refused)?;
        Ok((id.get(), change_dict(py, &cs)?))
    }

    /// 不顯示的非主軌 id（照文件裡的順序）。
    pub fn hidden_tracks(&self) -> Vec<u32> {
        self.lock()
            .hidden_tracks()
            .iter()
            .map(|i| i.get())
            .collect()
    }

    /// 顯示或隱藏一條非主軌（studio-ui §1.9）；不進復原歷史。回傳變更集。
    pub fn set_track_hidden<'py>(
        &self,
        py: Python<'py>,
        track: u32,
        hidden: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        let cs = self
            .lock()
            .set_track_hidden(id_of(track)?, hidden)
            .map_err(track_refused)?;
        change_dict(py, &cs)
    }

    /// 一行目前配對到的主歌詞行 id（沒有配對、找不到時 None）。
    pub fn line_pair(&self, track: u32, line: u32) -> PyResult<Option<u32>> {
        let (t, l) = (id_of(track)?, id_of(line)?);
        let s = self.lock();
        Ok(s.document()
            .tracks
            .iter()
            .find(|x| x.id == t)
            .and_then(|x| x.lines.iter().find(|y| y.id == l))
            .and_then(|y| y.pair)
            .map(|i| i.get()))
    }

    /// 配對到行之前的說明：同一條軌上原本配對到 `target`（主歌詞行 id；None＝不配對）的那一行 id，沒有時 None。
    #[pyo3(signature = (target=None))]
    pub fn pair_info(&self, target: Option<u32>) -> PyResult<Option<u32>> {
        let target = target.map(id_of).transpose()?;
        Ok(self
            .lock()
            .pair_info(target)
            .map_err(track_refused)?
            .map(|i| i.get()))
    }

    /// 配對到行：選取的那一行非主軌的行配對到 `target`（None＝不配對）；一個復原步驟。
    #[pyo3(signature = (target=None))]
    pub fn pair_to<'py>(
        &self,
        py: Python<'py>,
        target: Option<u32>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let target = target.map(id_of).transpose()?;
        let cs = self.lock().pair_to(target).map_err(track_refused)?;
        change_dict(py, &cs)
    }

    /// 試算移到軌（studio-ui §1.9）：`track` 是目標軌 id；None 時照 `role` 等設定先建一條新軌（新增與搬移算一步）。
    /// `delete`：從主軌搬出的行的配對行改不過去時，選「刪除」的那幾行 id（其餘取消配對）。
    /// 回傳 dict：revision、target、created、skipped（略過的原樣行）、needs_review、
    /// moved [(行 id, 文字, 新的配對或 None, 讀音份數, 讀音的逐字時間數, 有讀音資料被拿掉)]、
    /// orphans [(軌 id, 行 id, 文字, 原本配對的主歌詞行 id, 自己的時間個數, 刪除)]。
    #[pyo3(signature = (track=None, role="simultaneous", name=None, lang=None, scheme=None, part=None, order=None, delete=None))]
    #[allow(clippy::too_many_arguments)] // Python 端的關鍵字參數
    pub fn move_plan<'py>(
        &self,
        py: Python<'py>,
        track: Option<u32>,
        role: &str,
        name: Option<String>,
        lang: Option<String>,
        scheme: Option<String>,
        part: Option<&str>,
        order: Option<usize>,
        delete: Option<Vec<u32>>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let target = match track {
            Some(t) => MoveTarget::Track(id_of(t)?),
            None => MoveTarget::New(track_spec(role, name, lang, scheme, part, order)?),
        };
        let delete = delete
            .unwrap_or_default()
            .into_iter()
            .map(id_of)
            .collect::<PyResult<Vec<_>>>()?;
        let p = self
            .lock()
            .move_plan(&target, &delete)
            .map_err(move_refused)?;
        let d = PyDict::new(py);
        d.set_item("revision", p.revision)?;
        d.set_item("target", p.target.get())?;
        d.set_item("created", p.created)?;
        d.set_item("skipped", p.skipped)?;
        d.set_item("needs_review", p.needs_review)?;
        let moved: Vec<_> = p
            .moved
            .iter()
            .map(|m| {
                (
                    m.line.get(),
                    m.text.clone(),
                    m.pair.map(Id::get),
                    m.readings,
                    m.reading_times,
                    m.readings_touched,
                )
            })
            .collect();
        d.set_item("moved", moved)?;
        let orphans: Vec<_> = p
            .orphans
            .iter()
            .map(|o| {
                (
                    o.track.get(),
                    o.line.get(),
                    o.text.clone(),
                    o.owner.get(),
                    o.times,
                    o.delete,
                )
            })
            .collect();
        d.set_item("orphans", orphans)?;
        Ok(d)
    }

    /// 套用最近一次移到軌的試算；一個復原步驟（「新的軌…」連同建立新軌）。
    pub fn move_commit<'py>(&self, py: Python<'py>, revision: u64) -> PyResult<Bound<'py, PyDict>> {
        let cs = self.lock().move_commit(revision).map_err(move_refused)?;
        change_dict(py, &cs)
    }

    /// 試算重新對齊目前軌（dialogs §6）：`keep` 是在預覽取消勾選的行 id（保留原配對、算佔用）。
    /// 回傳 dict：revision、track、changed（會改幾行）、items [(行 id, 文字, 原配對, 新配對, 保留)]（配對是主歌詞行 id 或 None）。
    #[pyo3(signature = (keep=None, track=None))]
    pub fn realign_plan<'py>(
        &self,
        py: Python<'py>,
        keep: Option<Vec<u32>>,
        track: Option<u32>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let track = track.map(id_of).transpose()?;
        let keep = keep
            .unwrap_or_default()
            .into_iter()
            .map(id_of)
            .collect::<PyResult<Vec<_>>>()?;
        let p = self
            .lock()
            .realign_plan(track, &keep)
            .map_err(realign_refused)?;
        let d = PyDict::new(py);
        d.set_item("revision", p.revision)?;
        d.set_item("track", p.track.get())?;
        d.set_item("changed", p.changed())?;
        let items: Vec<_> = p
            .items
            .iter()
            .map(|x| {
                (
                    x.line.get(),
                    x.text.clone(),
                    x.old.map(Id::get),
                    x.new.map(Id::get),
                    x.kept,
                    x.shift,
                )
            })
            .collect();
        d.set_item("items", items)?;
        Ok(d)
    }

    /// 套用最近一次重新對齊的試算；一個復原步驟。
    pub fn realign_commit<'py>(
        &self,
        py: Python<'py>,
        revision: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let cs = self
            .lock()
            .realign_commit(revision)
            .map_err(realign_refused)?;
        change_dict(py, &cs)
    }

    /// 試算「翻譯行的時間照主行」：dict（revision、track、changed、items）；
    /// items 每一項 (行 id, 文字, 原行頭, 原行尾, 新行頭, 新行尾, 不改的原因或 None)，時間是標籤座標的毫秒。
    #[pyo3(signature = (track=None))]
    pub fn follow_main_plan<'py>(
        &self,
        py: Python<'py>,
        track: Option<u32>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let track = track.map(id_of).transpose()?;
        let p = self
            .lock()
            .follow_main_plan(track)
            .map_err(follow_refused)?;
        let d = PyDict::new(py);
        d.set_item("revision", p.revision)?;
        d.set_item("track", p.track.get())?;
        d.set_item("changed", p.changed())?;
        let items: Vec<_> = p
            .items
            .iter()
            .map(|x| {
                (
                    x.line.get(),
                    x.text.clone(),
                    x.before.0,
                    x.before.1,
                    x.after.0,
                    x.after.1,
                    x.skipped,
                )
            })
            .collect();
        d.set_item("items", items)?;
        Ok(d)
    }

    /// 複製時間：選取範圍（或那一個單位、那一整行）的時間記在這份文件的工作狀態；回傳記下幾個單位。
    pub fn copy_times(&self) -> PyResult<usize> {
        self.lock().copy_times().map_err(timeclip_refused)
    }

    /// 有複製下來的時間時是幾個單位，沒有是 None。
    pub fn time_clip_units(&self) -> Option<usize> {
        self.lock().time_clip_units()
    }

    /// 複製下來的時間：dict（units、lines、stations、single＝只有一站、segments、head＝開頭 `chars` 個字），
    /// 沒有是 None。
    #[pyo3(signature = (chars=8))]
    pub fn time_clip_info<'py>(
        &self,
        py: Python<'py>,
        chars: usize,
    ) -> PyResult<Option<Bound<'py, PyDict>>> {
        let s = self.lock();
        let Some(c) = s.time_clip() else {
            return Ok(None);
        };
        let d = PyDict::new(py);
        d.set_item("units", c.units())?;
        d.set_item("lines", c.lines())?;
        d.set_item("stations", c.stations())?;
        d.set_item("single", c.is_single())?;
        d.set_item("segments", c.segments())?;
        d.set_item("head", c.head_text(chars))?;
        Ok(Some(d))
    }

    /// 試算特殊貼上（只貼時間）：`mode` 是 "original"、"playhead"（`playhead`＝有效時間的毫秒）、"target"（對齊選取的字）、
    /// "perline"（每一行對齊目標行原本的行頭）；`how` 是 "same"（照相同的字）或 "order"（照順序）。
    /// dict（revision、how、delta、delta_range、matched、skipped、carried、clip_unmatched、items、line_info）；items 每一項
    /// (行 id, 文字, 對上幾個, 對不上的單位文字的清單)；line_info 和 items 同序，每一項 (平移量, 照上一行, 略過幾站,
    /// 跟著開始平移的結束與讀音時間有幾個)。
    #[pyo3(signature = (mode, playhead=None, how="same"))]
    pub fn paste_times_plan<'py>(
        &self,
        py: Python<'py>,
        mode: &str,
        playhead: Option<i64>,
        how: &str,
    ) -> PyResult<Bound<'py, PyDict>> {
        let how_v = match how {
            "same" => PasteHow::SameText,
            "order" => PasteHow::InOrder,
            other => {
                return Err(pyo3::exceptions::PyValueError::new_err(format!(
                    "unknown how {other}"
                )));
            }
        };
        let mode = match mode {
            "original" => PasteTimesMode::Original,
            "playhead" => PasteTimesMode::Playhead(playhead.unwrap_or(0)),
            "target" => PasteTimesMode::TargetStart,
            "perline" => PasteTimesMode::PerLine,
            other => {
                return Err(pyo3::exceptions::PyValueError::new_err(format!(
                    "unknown mode {other}"
                )));
            }
        };
        let p = self
            .lock()
            .paste_times_plan_how(how_v, mode)
            .map_err(timeclip_refused)?;
        let d = PyDict::new(py);
        d.set_item("revision", p.revision)?;
        d.set_item("how", how)?;
        d.set_item("delta", p.delta)?;
        d.set_item("delta_range", p.delta_range)?;
        d.set_item("matched", p.matched())?;
        d.set_item("skipped", p.skipped())?;
        d.set_item("carried", p.carried())?;
        d.set_item("clip_unmatched", p.clip_unmatched)?;
        let items: Vec<_> = p
            .items
            .iter()
            .map(|x| (x.line.get(), x.text.clone(), x.matched, x.unmatched.clone()))
            .collect();
        d.set_item("items", items)?;
        let info: Vec<_> = p
            .items
            .iter()
            .map(|x| (x.delta, x.inherited, x.skipped, x.carried))
            .collect();
        d.set_item("line_info", info)?;
        Ok(d)
    }

    /// 套用最近一次特殊貼上的試算；一個復原步驟。
    pub fn paste_times_commit<'py>(
        &self,
        py: Python<'py>,
        revision: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let cs = self
            .lock()
            .paste_times_commit(revision)
            .map_err(timeclip_refused)?;
        change_dict(py, &cs)
    }

    /// 套用最近一次「翻譯行的時間照主行」的試算；一個復原步驟。
    pub fn follow_main_commit<'py>(
        &self,
        py: Python<'py>,
        revision: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let cs = self
            .lock()
            .follow_main_commit(revision)
            .map_err(follow_refused)?;
        change_dict(py, &cs)
    }

    // ------------------------------------------------------------------ 曲目資訊（dialogs §6「編輯曲目資訊」）

    /// 曲目資訊對話框的起始內容：dict（title、title_display、artists、album、credits [(角色, 標籤, 值)]、offset_ms、info_lines）。
    pub fn meta_spec<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let s = self.lock();
        let m = s.meta_spec();
        let d = PyDict::new(py);
        d.set_item("title", m.title)?;
        d.set_item("title_display", m.title_display)?;
        d.set_item("artists", m.artists)?;
        d.set_item("album", m.album)?;
        let credits: Vec<_> = m
            .credits
            .iter()
            .map(|c| (credit_role_str(c.role), c.label.clone(), c.value.clone()))
            .collect();
        d.set_item("credits", credits)?;
        d.set_item(
            "offset_ms",
            s.document()
                .meta
                .offset
                .as_ref()
                .map(|o| i64::from(o.ms.get())),
        )?;
        d.set_item("info_lines", s.info_lines())?;
        Ok(d)
    }

    /// 試算編輯曲目資訊：回傳 dict（revision、changes [(欄位, 改前, 改後)]、removed、added [(鍵, 值)]、needs_review；
    /// `update_lines`＝一併更新顯示行：lines [(軌 id, 行 id, 改前, 改後, 丟的時間, 丟的讀音)]、
    /// kept [(軌 id, 行 id, 文字, `differ`｜`removed`)]＝沒有跟著改的）。
    #[pyo3(signature = (title=None, title_display=None, artists=None, album=None, credits=None, join="、", update_lines=false, rules=None, latin_split=None))]
    #[allow(clippy::too_many_arguments)] // Python 端的關鍵字參數
    pub fn meta_plan<'py>(
        &self,
        py: Python<'py>,
        title: Option<String>,
        title_display: Option<String>,
        artists: Option<Vec<String>>,
        album: Option<String>,
        credits: Option<Vec<(String, Option<String>, String)>>,
        join: &str,
        update_lines: bool,
        rules: Option<BTreeMap<String, bool>>,
        latin_split: Option<&str>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let credits = credits
            .unwrap_or_default()
            .into_iter()
            .map(|(role, label, value)| {
                Ok(karastella_core::ir::Credit {
                    role: credit_role_of(&role)?,
                    label,
                    value,
                })
            })
            .collect::<PyResult<Vec<_>>>()?;
        let spec = MetaSpec {
            title,
            title_display,
            artists: artists.unwrap_or_default(),
            album,
            credits,
        };
        let rules = update_lines.then(|| seg_rules(rules, latin_split));
        let mut s = self.lock();
        let p = s
            .meta_plan_with(&spec, join, rules.as_ref())
            .map_err(meta_refused)?;
        let text = |l: &karastella_core::ir::Line| -> String {
            l.words.iter().map(|w| w.text.as_str()).collect()
        };
        let lines: Vec<_> = p
            .lines
            .iter()
            .map(|c| {
                (
                    c.track.get(),
                    c.before.id.get(),
                    text(&c.before),
                    text(&c.after),
                    c.losses.len(),
                    c.readings_lost.len(),
                )
            })
            .collect();
        let kept: Vec<_> = s
            .document()
            .main_track()
            .into_iter()
            .flat_map(|t| t.lines.iter().map(move |l| (t.id, l)))
            .filter_map(|(t, l)| {
                let why = p.kept.iter().find(|k| k.0 == l.id)?.1;
                let why = match why {
                    LineKept::Differ => "differ",
                    LineKept::Removed => "removed",
                };
                Some((t.get(), l.id.get(), text(l), why))
            })
            .collect();
        drop(s);
        let d = PyDict::new(py);
        d.set_item("revision", p.revision)?;
        d.set_item("changes", p.changes.clone())?;
        d.set_item("removed", p.removed.clone())?;
        d.set_item("added", p.added.clone())?;
        d.set_item("lines", lines)?;
        d.set_item("kept", kept)?;
        d.set_item("needs_review", p.needs_review)?;
        Ok(d)
    }

    /// 由資訊區塊補齊演唱者：資訊區塊辨識出的「歌手」製作資訊照 `separators` 拆開（None＝讀檔的預設分隔符）。
    #[pyo3(signature = (separators=None))]
    pub fn artists_from_info(&self, separators: Option<Vec<String>>) -> Vec<String> {
        let seps = separators.unwrap_or_else(|| {
            karastella_core::formats::read::DEFAULT_ARTIST_SEPARATORS
                .iter()
                .map(|x| (*x).to_string())
                .collect()
        });
        self.lock().artists_from_info(&seps)
    }

    /// 試算清除舊檔標記：dict（revision、lost、items [(軌 id, 行 id, 改前, 改後, 丟的時間, 丟的讀音時間, 拿掉 basis)]）。
    /// `boundary`：在這個記號的位置切開單位（None＝不切）。
    #[pyo3(signature = (markers, rules=None, latin_split=None, boundary=None))]
    pub fn legacy_plan<'py>(
        &self,
        py: Python<'py>,
        markers: Vec<String>,
        rules: Option<BTreeMap<String, bool>>,
        latin_split: Option<&str>,
        boundary: Option<char>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let rules = seg_rules(rules, latin_split);
        let chars: Vec<char> = markers.iter().filter_map(|m| m.chars().next()).collect();
        let p = self
            .lock()
            .legacy_plan(&chars, boundary, &rules)
            .map_err(|r| {
                EditRefused::new_err(match r {
                    LegacyRefusal::ReadOnly => "read_only",
                    LegacyRefusal::NoMarkers => "no_legacy_markers",
                    LegacyRefusal::Stale => "stale_plan",
                })
            })?;
        let d = PyDict::new(py);
        d.set_item("revision", p.revision)?;
        d.set_item("lost", p.lost())?;
        let items: Vec<_> = p
            .items
            .iter()
            .map(|i| {
                (
                    i.track.get(),
                    i.line.get(),
                    i.before.clone(),
                    i.after_shown(),
                    i.lost,
                    i.reading_lost,
                    i.raw_basis,
                )
            })
            .collect();
        d.set_item("items", items)?;
        Ok(d)
    }

    /// 開檔時的辨識結果在不在：`ready`（可以逐項還原）、`none`（新文件，或專案裡沒有存）、`mismatch`（專案裡有，
    /// 但重跑的辨識和它不同：辨識設定或程式版本改過，或它的版本看不懂）。
    pub fn recognition_status(&self) -> &'static str {
        match self.lock().recognition_status() {
            RecognitionStatus::Ready => "ready",
            RecognitionStatus::None => "none",
            RecognitionStatus::Mismatch => "mismatch",
        }
    }

    /// 辨識結果逐項（照發生的順序；design/dialogs §9.3 的清單）：dict 的清單——`index`、`item`（種類，`moved`、`reading`…）、
    /// `data`（這一項的 JSON：識別碼與依據）、`role`（`change`、`dependent`、`note`）、`unit`（一起還原的那一組在
    /// `recognition_units` 裡的索引；只是提示的項目 None）、`text`（這一項那一行的文字：目前的、辨識剛做完的、讀入時的，
    /// 找到哪個用哪個）、`host`（讀音掛上的那一行的文字）、`track`（分到的軌的軌名 (種類, 名稱, 序號, 重複序號)）、
    /// `singer`（演唱者的名字）、`jump`（目前在文件裡的 (軌 id, 行 id)；不在時 None）。
    #[allow(clippy::too_many_lines)]
    pub fn recognition_items<'py>(&self, py: Python<'py>) -> PyResult<Vec<Bound<'py, PyDict>>> {
        let s = self.lock();
        item_dicts(
            py,
            &s.recognition().items,
            &s.revert_units(),
            s.document(),
            s.recognized_document(),
            s.baseline_document(),
        )
    }

    /// 依慣例辨識目前歌詞：在目前文件的複本上跑辨識（照設定資料夾的辨識設定與時間上限）。沒有要改的時候丟
    /// `EditRefused("nothing_to_recognize")`；唯讀時 `read_only`。
    #[pyo3(signature = (config_dir=None))]
    pub fn convention_run(&self, py: Python<'_>, config_dir: Option<PathBuf>) -> PyResult<()> {
        let settings = settings_of(config_dir.as_deref());
        let mut opts = settings.recognize_options();
        opts.budget.time_limit_ms = Some(settings.split_time_ms);
        py.detach(|| self.lock().convention_run(&opts))
            .map_err(convention_refused)
    }

    /// 依慣例辨識的預覽逐項（格式同 `recognition_items`；`unit` 指 `convention_units` 的索引）。
    pub fn convention_items<'py>(&self, py: Python<'py>) -> PyResult<Vec<Bound<'py, PyDict>>> {
        let s = self.lock();
        let Some((outcome, units, before, after)) = s.convention_result() else {
            return Ok(Vec::new());
        };
        item_dicts(
            py,
            &outcome.items,
            units,
            s.document(),
            Some(after),
            Some(before),
        )
    }

    /// 依慣例辨識的組：`[(項目的索引, "recognized")]`（都是有改到東西的組）。
    pub fn convention_units(&self) -> Vec<(Vec<usize>, &'static str)> {
        self.lock()
            .convention_result()
            .map(|(_, units, _, _)| {
                units
                    .iter()
                    .map(|u| (u.items.clone(), "recognized"))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// 依慣例辨識的認不出的成對行：`[(軌 id, 行 id)]`。
    pub fn convention_unclassified(&self) -> Vec<(u32, u32)> {
        self.lock()
            .convention_unclassified()
            .into_iter()
            .map(|(t, l)| (t.get(), l.get()))
            .collect()
    }

    /// 依慣例辨識的試算：`skip` 是取消勾選的項目；`choices` 是認不出的成對行選的分類 `[(行 id, 分類, 值)]`——分類
    /// `kana`（值不用）、`track`（值是目標軌的 id）、`new`（值是新軌的種類：translation、romanization、simultaneous）。
    /// 回 `{revision, applied, skipped}`；選的分類做不了時丟 `EditRefused(原因, 行 id)`。
    #[pyo3(signature = (skip, choices=Vec::new()))]
    pub fn convention_plan<'py>(
        &self,
        py: Python<'py>,
        skip: Vec<usize>,
        choices: Vec<(u32, String, Option<String>)>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let mut list = Vec::new();
        for (line, kind, value) in choices {
            let c = match (kind.as_str(), value) {
                ("kana", _) => LineChoice::Kana,
                ("track", Some(v)) => LineChoice::Track(MoveTarget::Track(id_of(
                    v.parse::<u32>()
                        .map_err(|_| pyo3::exceptions::PyValueError::new_err("bad track id"))?,
                )?)),
                ("new", Some(role)) => LineChoice::Track(MoveTarget::New(track_spec(
                    &role, None, None, None, None, None,
                )?)),
                _ => {
                    return Err(pyo3::exceptions::PyValueError::new_err(format!(
                        "unknown choice `{kind}`"
                    )));
                }
            };
            list.push((id_of(line)?, c));
        }
        let p = self
            .lock()
            .convention_plan_with(&skip, &list)
            .map_err(convention_refused)?;
        let d = PyDict::new(py);
        d.set_item("revision", p.revision)?;
        d.set_item("applied", p.applied)?;
        d.set_item("skipped", p.skipped)?;
        Ok(d)
    }

    /// 套用最近一次依慣例辨識的試算；一個復原步驟。
    pub fn convention_commit<'py>(
        &self,
        py: Python<'py>,
        revision: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let cs = self
            .lock()
            .convention_commit(revision)
            .map_err(convention_refused)?;
        change_dict(py, &cs)
    }

    /// 這首記住的設定照目前的狀態要寫的值（JSON：`{no_split, reverted: [{text, dest, ordinal}], interlude_gap_ms?,
    /// interlude?: [{at, interlude}]}`）。`export`：給匯出的新檔用（檔裡沒有演唱者的顏色，全部記）。
    #[pyo3(signature = (export=false))]
    pub fn song_record(&self, export: bool) -> String {
        let s = self.lock();
        let r = if export {
            s.song_record_for_export()
        } else {
            s.song_record()
        };
        serde_json::Value::Object(r.to_value()).to_string()
    }

    /// 這首記住的設定的鍵（JSON：`{sha256, format, encoding}`）；新文件、沒有基準或沒有編碼時 None。
    pub fn song_record_key(&self) -> Option<String> {
        self.lock()
            .song_record_key()
            .map(|k| serde_json::Value::Object(k).to_string())
    }

    /// 這一首另外設的間奏門檻（毫秒；沒有設時 None）。
    pub fn interlude_gap(&self) -> Option<i64> {
        self.lock().song_interlude().gap_ms
    }

    /// 改這一首的間奏門檻（None＝照設定；範圍外當作 None）。回傳有沒有改。不進復原，算未存變更。
    #[pyo3(signature = (ms=None))]
    pub fn set_interlude_gap(&self, ms: Option<i64>) -> bool {
        self.lock().set_interlude_gap(ms)
    }

    /// 選取裡的空白行目前的間奏標記：沒有可以標的行時 None；否則 `(值, 各行不一樣)`，值是 True／False／None（自動判斷）。
    pub fn interlude_state(&self) -> Option<(Option<bool>, bool)> {
        self.lock().interlude_state()
    }

    /// 選取裡的空白行標成是（True）、不是（False）或自動判斷（None）。回傳標了幾行。不進復原，算未存變更。
    #[pyo3(signature = (value=None))]
    pub fn set_interlude_mark(&self, value: Option<bool>) -> usize {
        self.lock().set_interlude_mark(value)
    }

    /// 空白行的間奏標記：`{行 id: 是不是}`（沒標的不列；歌詞表顯示用）。
    pub fn interlude_marks(&self) -> std::collections::BTreeMap<u32, bool> {
        self.lock()
            .song_interlude()
            .marks
            .iter()
            .map(|(id, &b)| (id.get(), b))
            .collect()
    }

    /// 這首不自動分軌（寫紀錄時用）。
    pub fn set_no_split(&self, on: bool) {
        self.lock().set_no_split(on);
    }

    pub fn no_split(&self) -> bool {
        self.lock().no_split()
    }

    /// 讀音自動推測的提示列要不要問這首（這首記住的設定 `auto_reading.ask`；「這首不用」＝False；不算文件的改動）。
    pub fn set_auto_reading_ask(&self, on: bool) {
        self.lock().set_auto_reading_ask(on);
    }

    pub fn auto_reading_ask(&self) -> bool {
        self.lock().auto_reading_ask()
    }

    /// 開檔時照這首記住的設定做了什麼：`(不自動分軌, 還原了幾項, 對不回幾項)`；沒有紀錄時 None。
    pub fn record_report(&self) -> Option<(bool, usize, usize)> {
        self.lock()
            .record_report()
            .map(|r| (r.no_split, r.applied, r.unmatched))
    }

    /// 一起還原的組：`[(項目的索引, 狀態)]`，狀態是 `recognized`（可以還原）、`reverted`（已還原，可以重新套用）、
    /// `edited`（之後被改過）。
    pub fn recognition_units(&self) -> Vec<(Vec<usize>, &'static str)> {
        self.lock()
            .revert_units()
            .into_iter()
            .map(|u| {
                (
                    u.items,
                    match u.state {
                        UnitState::Recognized => "recognized",
                        UnitState::Reverted => "reverted",
                        UnitState::Edited => "edited",
                    },
                )
            })
            .collect()
    }

    /// 試算還原與重新套用（design/dialogs §9.3）：`revert` 要還原、`reapply` 要重新套用的項目；連帶的一起。
    /// 回 `{revision, reverted, reapplied, skipped}`。做不了時丟 `EditRefused`（`read_only`、`no_recognition`、
    /// `nothing_to_revert`、`stale_plan`）。
    #[pyo3(signature = (revert, reapply=Vec::new()))]
    pub fn recognition_plan<'py>(
        &self,
        py: Python<'py>,
        revert: Vec<usize>,
        reapply: Vec<usize>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let p = self
            .lock()
            .recognition_plan(&revert, &reapply)
            .map_err(revert_refused)?;
        revert_plan_dict(py, &p)
    }

    /// 一鍵還原的試算：還能還原的全部（之後被改過的略過）。
    pub fn revert_all_plan<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let p = self.lock().revert_all_plan().map_err(revert_refused)?;
        revert_plan_dict(py, &p)
    }

    /// 套用最近一次還原的試算；一個復原步驟。
    pub fn recognition_commit<'py>(
        &self,
        py: Python<'py>,
        revision: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let cs = self
            .lock()
            .revert_commit(revision)
            .map_err(revert_refused)?;
        change_dict(py, &cs)
    }

    /// 套用最近一次清除舊檔標記的試算；一個復原步驟。
    pub fn legacy_commit<'py>(
        &self,
        py: Python<'py>,
        revision: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let cs = self.lock().legacy_commit(revision).map_err(|r| {
            EditRefused::new_err(match r {
                LegacyRefusal::ReadOnly => "read_only",
                LegacyRefusal::NoMarkers => "no_legacy_markers",
                LegacyRefusal::Stale => "stale_plan",
            })
        })?;
        change_dict(py, &cs)
    }

    /// 套用最近一次曲目資訊的試算；一個復原步驟。
    pub fn meta_commit<'py>(&self, py: Python<'py>, revision: u64) -> PyResult<Bound<'py, PyDict>> {
        let cs = self.lock().meta_commit(revision).map_err(meta_refused)?;
        change_dict(py, &cs)
    }

    // ------------------------------------------------------------------ 標註（studio-ui §2.2「歌詞 ▸ 標註 ▸」）

    /// 演唱者表：`[(id, 名稱, 讀音, 顏色, 種類)]`（種類是 "person"、"group"、"all"）。
    #[allow(clippy::type_complexity)]
    pub fn singers(&self) -> Vec<(u32, String, Option<String>, Option<String>, &'static str)> {
        self.lock()
            .singers()
            .iter()
            .map(|x| {
                (
                    x.id.get(),
                    x.name.clone(),
                    x.reading.clone(),
                    x.color.clone(),
                    singer_kind_str(x.kind),
                )
            })
            .collect()
    }

    /// 選取的標註狀態（選單的勾選）：dict（singers [(id, 狀態)]、part、part_mixed、emphasis、end、info）；狀態 True／False／None（有的有）。
    pub fn mark_state<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyDict>>> {
        let Some(m) = self.lock().mark_state() else {
            return Ok(None);
        };
        let d = PyDict::new(py);
        let singers: Vec<_> = m.singers.iter().map(|(i, v)| (i.get(), *v)).collect();
        d.set_item("singers", singers)?;
        d.set_item("part", m.part.and_then(part_str))?;
        d.set_item("part_mixed", m.part.is_none())?;
        d.set_item("emphasis", m.emphasis)?;
        d.set_item("end", m.end)?;
        d.set_item("info", m.info)?;
        Ok(Some(d))
    }

    /// 演唱者：選取的行都已經有這一位時拿掉，否則加上；一個復原步驟。
    pub fn toggle_singer<'py>(&self, py: Python<'py>, singer: u32) -> PyResult<Bound<'py, PyDict>> {
        let cs = self
            .lock()
            .toggle_singer(id_of(singer)?)
            .map_err(mark_refused)?;
        change_dict(py, &cs)
    }

    /// 演唱者「無」。
    pub fn clear_singers<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let cs = self.lock().clear_singers().map_err(mark_refused)?;
        change_dict(py, &cs)
    }

    /// 聲部（"lead"、"backing"、"adlib"、"chorus" 或 None）。
    #[pyo3(signature = (part=None))]
    pub fn set_part<'py>(
        &self,
        py: Python<'py>,
        part: Option<&str>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let part = part_of(part)?;
        let cs = self.lock().set_part(part).map_err(mark_refused)?;
        change_dict(py, &cs)
    }

    /// 強調（切換）。
    pub fn toggle_emphasis<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let cs = self.lock().toggle_emphasis().map_err(mark_refused)?;
        change_dict(py, &cs)
    }

    /// 結尾標記（"end"）、資訊行（"info"）的切換。
    pub fn toggle_mark<'py>(&self, py: Python<'py>, which: &str) -> PyResult<Bound<'py, PyDict>> {
        let which = match which {
            "end" => MarkKind::End,
            "info" => MarkKind::Info,
            other => {
                return Err(pyo3::exceptions::PyValueError::new_err(format!(
                    "unknown mark `{other}`"
                )));
            }
        };
        let cs = self.lock().toggle_mark(which).map_err(mark_refused)?;
        change_dict(py, &cs)
    }

    /// 新增演唱者：回傳 (id, 變更集)。
    #[pyo3(signature = (name, reading=None, color=None, kind="person"))]
    pub fn add_singer<'py>(
        &self,
        py: Python<'py>,
        name: String,
        reading: Option<String>,
        color: Option<String>,
        kind: &str,
    ) -> PyResult<(u32, Bound<'py, PyDict>)> {
        let spec = SingerSpec {
            name,
            reading,
            color,
            kind: singer_kind_of(kind)?,
        };
        let (id, cs) = self.lock().add_singer(&spec).map_err(mark_refused)?;
        Ok((id.get(), change_dict(py, &cs)?))
    }

    /// 改演唱者的設定（改名時單位上的 `vtt.voice` 跟著改）。
    #[pyo3(signature = (singer, name, reading=None, color=None, kind="person"))]
    pub fn edit_singer<'py>(
        &self,
        py: Python<'py>,
        singer: u32,
        name: String,
        reading: Option<String>,
        color: Option<String>,
        kind: &str,
    ) -> PyResult<Bound<'py, PyDict>> {
        let spec = SingerSpec {
            name,
            reading,
            color,
            kind: singer_kind_of(kind)?,
        };
        let cs = self
            .lock()
            .edit_singer(id_of(singer)?, &spec)
            .map_err(mark_refused)?;
        change_dict(py, &cs)
    }

    /// 第一位與自動的顏色照演唱者表的順序（在「管理演唱者」改過）；否則照唱的句數（singer-display V-3）。
    #[getter]
    pub fn singers_by_list(&self) -> bool {
        self.lock().singers_by_list()
    }

    /// 換成照演唱者表的順序，或換回照唱的句數；一個復原步驟。
    pub fn set_singers_by_list<'py>(
        &self,
        py: Python<'py>,
        on: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        let cs = self.lock().set_singers_by_list(on).map_err(mark_refused)?;
        change_dict(py, &cs)
    }

    /// 一位演唱者往前或往後移一位（移了就改成照表的順序）；一個復原步驟。
    pub fn move_singer<'py>(
        &self,
        py: Python<'py>,
        singer: u32,
        up: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        let cs = self
            .lock()
            .move_singer(id_of(singer)?, up)
            .map_err(mark_refused)?;
        change_dict(py, &cs)
    }

    /// 用到這位演唱者的行數。
    pub fn singer_usage(&self, singer: u32) -> PyResult<usize> {
        Ok(self.lock().singer_usage(id_of(singer)?))
    }

    /// 管理演唱者的顏色欄：每位演唱者 (id, 顏色, 來源)，照桌面歌詞與預覽同一套規則算
    /// （display/singers.rs 的 Resolved::build）。來源：`own`（演唱者表裡設的）、`table`（桌面歌詞設定的「名字 → 顏色」）、
    /// `first`（第一位＝已唱色）、`palette`（色盤，第 n 色）、`chorus`（全員＝合唱色）、`unused`（沒唱到，顏色 None）。
    #[pyo3(signature = (singer_first="#40b0ff", singer_chorus="#ffc20e", singer_colors=std::collections::HashMap::new(), singer_palette=Vec::new()))]
    pub fn singer_colors(
        &self,
        singer_first: &str,
        singer_chorus: &str,
        singer_colors: std::collections::HashMap<String, String>,
        singer_palette: Vec<String>,
    ) -> Vec<(u32, Option<String>, &'static str, usize)> {
        use karastella_core::display::singers::{Resolved, Source};
        let Some(mut o) = singer_opts(
            Some("plate_color"),
            true,
            false,
            singer_first,
            singer_chorus,
            singer_colors,
            singer_palette,
        ) else {
            return Vec::new();
        };
        let s = self.lock();
        o.by_list = s.singers_by_list();
        let doc = s.document();
        let r = Resolved::build(doc, &o);
        doc.singers
            .iter()
            .map(|x| {
                let color = r.by_id.get(&x.id).map(|v| v.1.clone());
                let (source, n) = match r.sources.get(&x.id) {
                    Some(Source::Own) => ("own", 0),
                    Some(Source::Table) => ("table", 0),
                    Some(Source::First) => ("first", 0),
                    Some(Source::Palette(n)) => ("palette", *n),
                    Some(Source::Chorus) => ("chorus", 0),
                    None => ("unused", 0),
                };
                (x.id.get(), color, source, n)
            })
            .collect()
    }

    /// 刪除演唱者（用到它的行一起拿掉這一位）。
    pub fn delete_singer<'py>(&self, py: Python<'py>, singer: u32) -> PyResult<Bound<'py, PyDict>> {
        let cs = self
            .lock()
            .delete_singer(id_of(singer)?)
            .map_err(mark_refused)?;
        change_dict(py, &cs)
    }

    // ------------------------------------------------------------------ 讀音的指令（reading-annotation §4）

    /// 目前行的假名行文字（「輸入整行假名」預先填入）。
    pub fn kana_line_text(&self) -> Option<String> {
        self.lock().kana_line_text()
    }

    /// 目前行是不是獨立的假名行時間（沒有選取時 None）。
    pub fn kana_timing_independent(&self) -> Option<bool> {
        self.lock().kana_timing_independent()
    }

    /// 試算「假名行時間：共用主行 ↔ 獨立」（選取的行）。
    pub fn kana_timing_plan<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let p = self.lock().kana_timing_plan().map_err(reading_refused)?;
        reading_plan_dict(py, &p)
    }

    /// 合併讀音段（選到的那一段和下一段；`prev`＝和前一段）：回傳（變更集, 丟了幾個時間）。
    #[pyo3(signature = (prev=false))]
    pub fn reading_merge<'py>(
        &self,
        py: Python<'py>,
        prev: bool,
    ) -> PyResult<(Bound<'py, PyDict>, usize)> {
        let (cs, lost) = self.lock().reading_merge(prev).map_err(reading_refused)?;
        Ok((change_dict(py, &cs)?, lost))
    }

    /// 分割讀音段：選到的讀音段在第 `at` 個字之後切成兩段（前段留時間、後段沒有時間）；回 change dict。
    /// 擋下時丟 `EditRefused`：reading_unchanged（切點不對、不是已分段的讀音）、reading_bad_split（切點在拗音或組合字元前面）、
    /// no_selection、read_only。
    pub fn reading_split<'py>(&self, py: Python<'py>, at: usize) -> PyResult<Bound<'py, PyDict>> {
        let cs = self.lock().reading_split(at).map_err(reading_refused)?;
        change_dict(py, &cs)
    }

    /// 試算「清除讀音的時間」（選取範圍或目前行；讀音的文字留著）：同一份 dict，`timing` 每一行丟幾個時間。
    pub fn reading_clear_times_plan<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let p = self
            .lock()
            .reading_clear_times_plan()
            .map_err(reading_refused)?;
        reading_plan_dict(py, &p)
    }

    /// 試算「清除此字讀音的時間」（只有選到的那一個單位；驗證面板的快速修正）：同一份 dict。
    pub fn reading_clear_unit_times_plan<'py>(
        &self,
        py: Python<'py>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let p = self
            .lock()
            .reading_clear_unit_times_plan()
            .map_err(reading_refused)?;
        reading_plan_dict(py, &p)
    }

    /// 「輸入ルビ」對話框的起始內容：dict（line、units、text、reading、times、first_fixed）。
    pub fn ruby_target<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let t = self.lock().ruby_target().map_err(reading_refused)?;
        let d = PyDict::new(py);
        d.set_item("line", t.line.get())?;
        d.set_item("units", t.units)?;
        d.set_item("text", t.text)?;
        d.set_item("reading", t.reading)?;
        d.set_item("times", t.times)?;
        d.set_item("first_fixed", t.first_fixed)?;
        Ok(d)
    }

    /// 試算輸入ルビ：`from`、`to` 是親文字在選取文字裡的範圍；`times` 是讀音每個字的開始（有效時間毫秒或 None）。
    #[pyo3(signature = (from_, to, text, times=None))]
    pub fn ruby_plan<'py>(
        &self,
        py: Python<'py>,
        from_: usize,
        to: usize,
        text: &str,
        times: Option<Vec<Option<i64>>>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let p = self
            .lock()
            .ruby_plan(from_, to, text, &times.unwrap_or_default())
            .map_err(reading_refused)?;
        reading_plan_dict(py, &p)
    }

    /// 「從全假名文字檔匯入」的檔：經沙箱唯讀；認得出是歌詞格式時取主軌各歌詞行的文字（時間不看），否則偵測編碼後一行一行。
    #[staticmethod]
    pub fn kana_file_lines(py: Python<'_>, path: std::path::PathBuf) -> PyResult<Vec<String>> {
        py.detach(|| {
            let bytes =
                read_any(&path, Settings::default().limits.file_bytes).map_err(|e| match e {
                    ReadFailure::TooLarge { limit, .. } => {
                        EditRefused::new_err(format!("too_large:{limit}"))
                    }
                    ReadFailure::Io(e) => EditRefused::new_err(format!("io:{}", e.code)),
                })?;
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            let det = karastella_core::formats::sniff::detect(&bytes, ext);
            if let Some(format) = det.format
                && let Some(Ok(out)) = karastella_core::formats::read_as(
                    format,
                    &bytes,
                    &karastella_core::formats::read::ReadOptions::default(),
                )
                && let Some(main) = out.document.main_track()
            {
                return Ok(main
                    .lines
                    .iter()
                    .filter(|l| l.kind == karastella_core::ir::LineKind::Lyric)
                    .map(|l| l.words.iter().map(|w| w.text.as_str()).collect())
                    .collect());
            }
            let d = karastella_core::encoding::detect(&bytes);
            let text = karastella_core::encoding::decode(&bytes, &d, true).text;
            Ok(text.lines().map(str::to_string).collect())
        })
    }

    /// 試算「從全假名文字檔匯入」：`lines` 是檔案的每一行。
    pub fn kana_import_plan<'py>(
        &self,
        py: Python<'py>,
        lines: Vec<String>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let p = self
            .lock()
            .kana_import_plan(&lines)
            .map_err(reading_refused)?;
        reading_plan_dict(py, &p)
    }

    /// 試算「自動對齊假名」（整首）。
    pub fn kana_align_plan<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let p = self.lock().kana_align_plan().map_err(reading_refused)?;
        reading_plan_dict(py, &p)
    }

    /// 輸入的整行假名對不上時標出哪裡：照原文的順序，[(原文的一段, 對到的假名（照原文寫的是空的）, 對不上)]。
    pub fn kana_line_spans(&self, text: &str) -> Vec<(String, String, bool)> {
        self.lock().kana_line_spans(text)
    }

    /// 一行現在的讀音：[(單位的文字, [讀音])]；沒有這一行時是空的。
    pub fn line_readings(&self, line: u32) -> PyResult<Vec<(String, Vec<String>)>> {
        Ok(self.lock().line_readings(id_of(line)?))
    }

    /// 試算「輸入整行假名」（目前行）。
    pub fn kana_line_plan<'py>(&self, py: Python<'py>, text: &str) -> PyResult<Bound<'py, PyDict>> {
        // 對不上時哪裡對不上：見 `kana_line_spans`
        let p = self.lock().kana_line_plan(text).map_err(reading_refused)?;
        reading_plan_dict(py, &p)
    }

    /// 套用最近一次讀音指令的試算；一個復原步驟。
    pub fn reading_commit<'py>(
        &self,
        py: Python<'py>,
        revision: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let cs = self
            .lock()
            .reading_commit(revision)
            .map_err(reading_refused)?;
        change_dict(py, &cs)
    }

    // ------------------------------------------------------------------ 讀音的樁

    /// 這一行每一份讀音的切點：[(單位, 第幾份讀音, [切點（字數）], 是不是已經分段)]。
    pub fn reading_cuts(
        &self,
        track: u32,
        line: u32,
    ) -> PyResult<Vec<karastella_core::edit::session::ReadingCuts>> {
        Ok(self.lock().reading_cuts(id_of(track)?, id_of(line)?))
    }

    /// 在第 `w` 個單位第 `r` 份讀音的第 `at` 個字之前打一根樁（已經有就拿掉）：
    /// 回傳（變更集, "added"／"removed"／"split"／"merged", 拿掉的時間數）。
    pub fn toggle_reading_stake<'py>(
        &self,
        py: Python<'py>,
        track: u32,
        line: u32,
        w: usize,
        r: usize,
        at: usize,
    ) -> PyResult<(Bound<'py, PyDict>, &'static str, usize)> {
        use karastella_core::edit::session::{StakeEffect, StakeRefusal};
        let got = self
            .lock()
            .toggle_reading_stake(id_of(track)?, id_of(line)?, w, r, at);
        let (cs, e) = got.map_err(|e| {
            EditRefused::new_err(match e {
                StakeRefusal::ReadOnly => "read_only",
                StakeRefusal::NoReading => "stake_no_reading",
                StakeRefusal::BadPlace => "stake_bad_place",
            })
        })?;
        let (kind, lost) = match e {
            StakeEffect::Added => ("added", 0),
            StakeEffect::Removed => ("removed", 0),
            StakeEffect::Split => ("split", 0),
            StakeEffect::Merged { lost } => ("merged", lost),
        };
        Ok((change_dict(py, &cs)?, kind, lost))
    }

    // ------------------------------------------------------------------ 原始碼模式（spec/source-mode.md）

    /// 原始碼：目前的匯出格式、UTF-8、LF、不加 BOM。回傳（文字, [(放不下的代碼, 處數)]）。
    #[pyo3(signature = (plugins=None, config_dir=None))]
    pub fn source_text(
        &self,
        plugins: Option<Py<crate::plugins::Plugins>>,
        config_dir: Option<PathBuf>,
    ) -> PyResult<(String, Vec<(String, usize)>)> {
        let s = self.lock();
        let settings = settings_with(config_dir.as_deref(), &s.project_layer());
        let t = with_host(plugins.as_ref(), |host| s.source_text(host, &settings))
            .map_err(source_refused)?;
        Ok((t.text, t.losses))
    }

    /// 讀回的試算：{revision, lines_before, lines_after, changed, times_before, times_after, errors, warnings,
    /// diagnostics: JSON}。文字和 `original` 一樣時丟 `source_unchanged`。
    #[pyo3(signature = (original, text, plugins=None, config_dir=None))]
    pub fn source_plan<'py>(
        &self,
        py: Python<'py>,
        original: &str,
        text: &str,
        plugins: Option<Py<crate::plugins::Plugins>>,
        config_dir: Option<PathBuf>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let mut s = self.lock();
        let settings = settings_with(config_dir.as_deref(), &s.project_layer());
        let p = with_host(plugins.as_ref(), |host| {
            s.source_plan(host, &settings, original, text)
        })
        .map_err(source_refused)?;
        let d = PyDict::new(py);
        d.set_item("revision", p.revision)?;
        d.set_item("lines_before", p.lines_before)?;
        d.set_item("lines_after", p.lines_after)?;
        d.set_item("changed", p.changed)?;
        d.set_item("times_before", p.times_before)?;
        d.set_item("times_after", p.times_after)?;
        d.set_item("errors", p.errors)?;
        d.set_item("warnings", p.warnings)?;
        d.set_item("diagnostics", diags_json(&p.diagnostics))?;
        Ok(d)
    }

    /// 套用讀回（整份換上，一個復原步驟）。
    pub fn source_commit<'py>(
        &self,
        py: Python<'py>,
        revision: u64,
    ) -> PyResult<Bound<'py, PyDict>> {
        let cs = self
            .lock()
            .source_commit(revision)
            .map_err(source_refused)?;
        change_dict(py, &cs)
    }

    /// 打字時的即時檢查：（錯誤數, 警告數, 提示數, 有問題的原檔行號〔從 1 起〕）。提示也算（例：看起來像時間標籤、
    /// 其實讀不懂的 `time.tag_like_text`——讀取器把它當成文字，不算錯誤）。
    #[pyo3(signature = (text, plugins=None, config_dir=None))]
    pub fn source_check(
        &self,
        text: &str,
        plugins: Option<Py<crate::plugins::Plugins>>,
        config_dir: Option<PathBuf>,
    ) -> (usize, usize, usize, Vec<u32>) {
        use karastella_core::diag::Severity;
        let s = self.lock();
        let settings = settings_with(config_dir.as_deref(), &s.project_layer());
        let d = with_host(plugins.as_ref(), |host| {
            s.source_check(host, &settings, text)
        });
        let errors = d.iter().filter(|x| x.severity == Severity::Error).count();
        let warnings = d.iter().filter(|x| x.severity == Severity::Warning).count();
        let infos = d.iter().filter(|x| x.severity == Severity::Info).count();
        let mut lines: Vec<u32> = d
            .iter()
            .filter(|x| {
                matches!(
                    x.severity,
                    Severity::Error | Severity::Warning | Severity::Info
                )
            })
            .filter_map(|x| x.at.as_ref().and_then(|a| a.src_line))
            .collect();
        lines.sort_unstable();
        lines.dedup();
        (errors, warnings, infos, lines)
    }

    // ------------------------------------------------------------------ 文字面板（tap-flow §6.2）

    /// 面板的文字：主軌的歌詞行，一行一行。
    pub fn panel_text(&self) -> String {
        self.lock().panel_text()
    }

    /// 試算套用面板的文字：`pairs` 是手動配成一對的（舊的第 i 行, 新的第 j 行）；`drop` 是取消「保留這個時間」的單位 id。
    /// 回傳 dict：revision、inserted、deleted、modified、items（what、track、line、old、new、before、after、
    /// losses [(文字, 是結束, 有效時間)]、choices [(單位 id, 文字, 有效時間, 保留)]）。
    #[pyo3(signature = (text, pairs=None, drop=None, rules=None, latin_split=None))]
    pub fn text_plan<'py>(
        &self,
        py: Python<'py>,
        text: &str,
        pairs: Option<Vec<(usize, usize)>>,
        drop: Option<Vec<u32>>,
        rules: Option<BTreeMap<String, bool>>,
        latin_split: Option<&str>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let rules = seg_rules(rules, latin_split);
        let drop = drop
            .unwrap_or_default()
            .into_iter()
            .map(id_of)
            .collect::<PyResult<Vec<_>>>()?;
        let mut core = self.lock();
        let plan = core
            .text_plan(text, &pairs.unwrap_or_default(), &drop, &rules)
            .map_err(text_refused)?;
        let offset = karastella_core::time::offset_of(core.document());
        let d = PyDict::new(py);
        d.set_item("revision", plan.revision)?;
        d.set_item("inserted", plan.inserted)?;
        d.set_item("deleted", plan.deleted)?;
        d.set_item("modified", plan.modified)?;
        let mut items = Vec::new();
        for i in &plan.items {
            let e = PyDict::new(py);
            e.set_item("what", i.what)?;
            e.set_item("track", i.track.get())?;
            e.set_item("line", i.line.get())?;
            e.set_item("old", i.old)?;
            e.set_item("new", i.new)?;
            e.set_item("before", &i.before)?;
            e.set_item("after", &i.after)?;
            let losses: Vec<(String, bool, i64)> = i
                .losses
                .iter()
                .map(|l| (l.text.clone(), l.end, i64::from(l.value.get()) + offset))
                .collect();
            e.set_item("losses", losses)?;
            let choices: Vec<(u32, String, i64, bool)> = i
                .choices
                .iter()
                .map(|c| {
                    (
                        c.word.get(),
                        c.text.clone(),
                        i64::from(c.value.get()) + offset,
                        c.keep,
                    )
                })
                .collect();
            e.set_item("choices", choices)?;
            let readings_lost: Vec<(String, Vec<i64>)> = i
                .readings_lost
                .iter()
                .map(|r| {
                    (
                        r.text.clone(),
                        r.times
                            .iter()
                            .map(|m| i64::from(m.get()) + offset)
                            .collect(),
                    )
                })
                .collect();
            e.set_item("readings_lost", readings_lost)?;
            items.push(e);
        }
        d.set_item("items", items)?;
        Ok(d)
    }

    /// 套用最近一次的文字面板試算；一個復原步驟。
    pub fn text_commit<'py>(&self, py: Python<'py>, revision: u64) -> PyResult<Bound<'py, PyDict>> {
        let cs = self.lock().text_commit(revision).map_err(text_refused)?;
        change_dict(py, &cs)
    }

    // ------------------------------------------------------------------ 整理工具、全曲偏移（dialogs §8）

    /// 試算：`kind` 是 "align_heads"、"zero_gap"、"order"、"stall_fill"、"end_overlap"；`scope` 是 "all"、"selection" 或 "tapped"（只有停留字元
    /// 補完）；`choices`：每一處的選擇（"skip"、"apply"、"this"、"prev"、"clear"；照上一次試算的順序，沒給的用預設）；
    /// `stall`：停留字元補完的設定（`offset_ms` 也是零間隔回推的量）；`audio_ms`：音檔長度。
    /// 回傳 dict：revision、changes、lines、items（每一處的 dict；時間都是有效時間）、issues（新出現的問題）。
    #[pyo3(signature = (kind, scope="all", choices=None, stall=None, audio_ms=None))]
    pub fn tidy_plan<'py>(
        &self,
        py: Python<'py>,
        kind: &str,
        scope: &str,
        choices: Option<Vec<String>>,
        stall: Option<BTreeMap<String, i64>>,
        audio_ms: Option<i64>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let kind = match kind {
            "align_heads" => TidyKind::AlignHeads,
            "zero_gap" => TidyKind::ZeroGap,
            "order" => TidyKind::Order,
            "stall_fill" => TidyKind::StallFill,
            "end_overlap" => TidyKind::EndOverlap,
            other => {
                return Err(pyo3::exceptions::PyValueError::new_err(format!(
                    "unknown tidy kind `{other}`"
                )));
            }
        };
        let scope = match scope {
            "all" => TidyScope::All,
            "selection" => TidyScope::Selection,
            "tapped" => TidyScope::Tapped,
            other => {
                return Err(pyo3::exceptions::PyValueError::new_err(format!(
                    "unknown scope `{other}`"
                )));
            }
        };
        let mut fixes = Vec::new();
        for c in choices.unwrap_or_default() {
            fixes.push(match c.as_str() {
                "skip" => Fix::Skip,
                "apply" => Fix::Apply,
                "this" => Fix::This,
                "prev" => Fix::Prev,
                "clear" => Fix::Clear,
                other => {
                    return Err(pyo3::exceptions::PyValueError::new_err(format!(
                        "unknown choice `{other}`"
                    )));
                }
            });
        }
        let mut core = self.lock();
        let plan = core
            .tidy_plan(kind, scope, &fixes, stall_options(stall.as_ref()), audio_ms)
            .map_err(tidy_refused)?;
        let d = PyDict::new(py);
        d.set_item("revision", plan.revision)?;
        d.set_item("changes", plan.changes)?;
        d.set_item("lines", plan.lines)?;
        let mut items = Vec::with_capacity(plan.items.len());
        for it in &plan.items {
            let x = PyDict::new(py);
            let p = core.place(&karastella_core::diag::Location {
                track: Some(it.track),
                line: Some(it.line),
                ..karastella_core::diag::Location::default()
            });
            x.set_item("track", it.track.get())?;
            x.set_item("line", it.line.get())?;
            x.set_item(
                "label",
                p.label
                    .map(|l| (role_str(l.role), l.name, l.ordinal, l.dup)),
            )?;
            x.set_item("number", p.number)?;
            x.set_item("row", p.row)?;
            x.set_item("word", it.word)?;
            x.set_item("reading", it.reading)?;
            x.set_item("text", it.text.as_str())?;
            x.set_item("time", it.time)?;
            x.set_item("before2", it.before2)?;
            x.set_item("before1", it.before1)?;
            x.set_item("after1", it.after1)?;
            x.set_item("to", it.to)?;
            x.set_item("this_to", it.this_to)?;
            x.set_item("prev_to", it.prev_to)?;
            x.set_item("head", it.head)?;
            x.set_item("choice", fix_str(it.choice))?;
            x.set_item("reason", it.reason)?;
            items.push(x);
        }
        d.set_item("items", items)?;
        let issues: Vec<(String, Option<u32>, Option<u32>)> = plan
            .issues
            .iter()
            .map(|x| {
                let at = x.at.as_ref();
                (
                    x.code.clone(),
                    at.and_then(|a| a.track).map(|i| i.get()),
                    at.and_then(|a| a.line).map(|i| i.get()),
                )
            })
            .collect();
        d.set_item("issues", issues)?;
        Ok(d)
    }

    /// 選取裡能補的停留字元段有幾處（右鍵選單判斷要不要放「停留字元補完 ▸」）。
    #[pyo3(signature = (stall=None))]
    pub fn stall_fillable(&self, stall: Option<BTreeMap<String, i64>>) -> usize {
        self.lock().stall_fillable(&stall_options(stall.as_ref()))
    }

    /// 套用最近一次的整理；一個復原步驟。
    pub fn tidy_commit<'py>(&self, py: Python<'py>, revision: u64) -> PyResult<Bound<'py, PyDict>> {
        let cs = self.lock().tidy_commit(revision).map_err(tidy_refused)?;
        change_dict(py, &cs)
    }

    /// 全曲偏移的預覽：`new` 是 IR 的方向（正值＝延後）。回傳 (目前值, 新值, 檔案裡的寫法或 None, 變成負值的個數,
    /// 超出曲長的個數)。
    #[pyo3(signature = (new, audio_ms=None))]
    pub fn offset_preview(
        &self,
        new: i64,
        audio_ms: Option<i64>,
    ) -> PyResult<(i64, i64, Option<String>, usize, usize)> {
        let p = self
            .lock()
            .offset_preview(new, audio_ms)
            .map_err(tidy_refused)?;
        Ok((p.old, p.new, p.written, p.negative, p.beyond))
    }

    /// 改全曲偏移（只改偏移、不動任何標籤；0＝拿掉）；一個復原步驟，畫面整份重排。
    pub fn set_offset<'py>(&self, py: Python<'py>, new: i64) -> PyResult<Bound<'py, PyDict>> {
        let cs = self.lock().set_offset(new).map_err(tidy_refused)?;
        change_dict(py, &cs)
    }

    /// 分割行時跨過切點的跨單位ルビ（IR-6）：`(讀音, 有時間的假名的位置, 這一行是不是共用主行)`；沒有時 None。
    pub fn crossing_reading(&self) -> Option<(String, Vec<usize>, bool)> {
        let core = self.lock();
        let sel = core.selection();
        let (t, l) = sel.line?;
        let line = core
            .document()
            .tracks
            .iter()
            .find(|x| x.id == t)?
            .lines
            .iter()
            .find(|x| x.id == l)?;
        let Station::Unit(i) = sel.station else {
            return None;
        };
        let bound = karastella_core::edit::readings::unit_spans(&line.words)
            .get(i)?
            .0;
        let (_, r) = karastella_core::edit::readings::crossing(line, bound)?;
        let mut timed = Vec::new();
        let mut at = 0;
        for s in &r.segments {
            if s.start.is_some() {
                timed.push(at);
            }
            at += s.text.chars().count();
        }
        Some((
            r.text,
            timed,
            line.reading_timing == karastella_core::ir::ReadingTiming::Shared,
        ))
    }

    /// 選取的那一行改成 `text` 是「刪掉被跨到的單位、其他字沒變」時，可以拆開的那份讀音：
    /// `(讀音, 有時間的假名的位置, 這一行是不是共用主行, 刪掉的是讀音的頭？)`；不是時 None。
    pub fn deletion_cut(&self, text: &str) -> Option<(String, Vec<usize>, bool, bool)> {
        let core = self.lock();
        let (t, l) = core.selection().line?;
        let line = core
            .document()
            .tracks
            .iter()
            .find(|x| x.id == t)?
            .lines
            .iter()
            .find(|x| x.id == l)?;
        let (_, r, head) = karastella_core::edit::readings::deletion_cut(line, text)?;
        let mut timed = Vec::new();
        let mut at = 0;
        for s in &r.segments {
            if s.start.is_some() {
                timed.push(at);
            }
            at += s.text.chars().count();
        }
        Some((
            r.text,
            timed,
            line.reading_timing == karastella_core::ir::ReadingTiming::Shared,
            head,
        ))
    }

    /// 分割對話框的讀音列：選的單位上的讀音 `(這一行是不是共用主行, [(讀音, 親文字在單位裡的開頭, 結尾, 有時間的假名的位置)])`
    /// （純量值；跨到後面單位的讀音到這個單位的結尾）。只存時間的讀音不列。沒選到單位時 None。
    #[allow(clippy::type_complexity)]
    pub fn split_readings(&self) -> Option<(bool, Vec<(String, usize, usize, Vec<usize>)>)> {
        let core = self.lock();
        let sel = core.selection();
        let (t, l) = sel.line?;
        let line = core
            .document()
            .tracks
            .iter()
            .find(|x| x.id == t)?
            .lines
            .iter()
            .find(|x| x.id == l)?;
        let i = match sel.station {
            Station::Unit(i) => i,
            Station::Head => 0,
            _ => return None,
        };
        let w = line.words.get(i)?;
        let len = w.text.chars().count();
        let mut out = Vec::new();
        for r in &w.readings {
            let (a, b) = match r.base {
                Some(b) if r.span <= 1 => (b.from as usize, b.to as usize),
                Some(b) => (b.from as usize, len),
                None => (0, len),
            };
            let base: String = w.text.chars().skip(a).take(b - a).collect();
            if r.span <= 1 && base == r.text {
                continue;
            }
            let mut timed = Vec::new();
            let mut at = 0;
            for s in &r.segments {
                if s.start.is_some() {
                    timed.push(at);
                }
                at += s.text.chars().count();
            }
            out.push((r.text.clone(), a, b, timed));
        }
        Some((
            line.reading_timing == karastella_core::ir::ReadingTiming::Shared,
            out,
        ))
    }

    /// 選取的單位文字裡可以分割的位置（字的邊界，位元組位置）與文字；沒選到單位時 None。
    pub fn split_points(&self) -> Option<(String, Vec<usize>)> {
        let core = self.lock();
        let sel = core.selection();
        let (t, l) = sel.line?;
        let line = core
            .document()
            .tracks
            .iter()
            .find(|x| x.id == t)?
            .lines
            .iter()
            .find(|x| x.id == l)?;
        let i = match sel.station {
            Station::Unit(i) => i,
            Station::Head => 0,
            _ => return None,
        };
        let w = line.words.get(i)?;
        Some((
            w.text.clone(),
            karastella_core::segment::split_points(&w.text),
        ))
    }

    /// 微調目前選取的站（毫秒，可以是負的）。
    pub fn nudge<'py>(&self, py: Python<'py>, delta: i64) -> PyResult<Bound<'py, PyDict>> {
        let mut core = self.lock();
        let station = core.selection().station;
        let cs = core
            .apply_time(TimeAction::Nudge { station, delta })
            .map_err(refused)?;
        change_dict(py, &cs)
    }

    // ------------------------------------------------------------------ 打點（tap-flow §2）

    /// 進入打點模式：`target` 是 "line"（行頭）或 "word"（逐字）；`end_stop`：逐字時每行多停一站行尾。
    #[pyo3(signature = (target, end_stop=true))]
    pub fn tap_enter<'py>(
        &self,
        py: Python<'py>,
        target: &str,
        end_stop: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        let t = tap_target(target)?;
        let cs = self.lock().tap_enter(t, end_stop).map_err(tap_refused)?;
        change_dict(py, &cs)
    }

    pub fn tap_exit(&self) {
        self.lock().tap_exit();
    }

    /// 打點時每蓋一下就補停留字元（`timing.stall_autofill_write = "tap"`；space-pullback §7.1 P-2 的 A）。
    /// `stall`：補完的設定（`offset_ms`、`space`、`symbol`、`sokuon`）；None＝不補。
    #[pyo3(signature = (stall=None))]
    pub fn tap_set_autofill(&self, stall: Option<BTreeMap<String, i64>>) {
        self.lock()
            .tap_set_autofill(stall.as_ref().map(|o| stall_options(Some(o))));
    }

    /// 打點對象 3、4 遇到還沒分段的讀音：一份一站（`timing.kana_whole_reading`，預設 True）。
    pub fn tap_set_whole_readings(&self, on: bool) {
        self.lock().tap_set_whole_readings(on);
    }

    /// 讀音切成一拍一拍時用的切分規則（`editor.segment_rules` 的表、`editor.latin_split`；PV-160）。
    #[pyo3(signature = (rules=None, latin_split=None))]
    pub fn set_segment_rules(
        &self,
        rules: Option<BTreeMap<String, bool>>,
        latin_split: Option<&str>,
    ) {
        self.lock().set_segment_rules(seg_rules(rules, latin_split));
    }

    /// 這一次打點蓋過幾行（離開打點時列出能補的停留字元）。
    pub fn tap_touched(&self) -> usize {
        self.lock().tap_touched()
    }

    /// 打點模式的狀態：None（沒開）或 {target, at_end}。
    #[getter]
    pub fn tap_state<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyDict>>> {
        let Some(st) = self.lock().tap() else {
            return Ok(None);
        };
        let d = PyDict::new(py);
        d.set_item(
            "target",
            match st.target {
                TapTarget::Line => "line",
                TapTarget::Word => "word",
                TapTarget::Reading => "reading",
                TapTarget::Kana => "kana",
            },
        )?;
        d.set_item("at_end", st.at_end)?;
        d.set_item("end_stop", st.end_stop)?;
        Ok(Some(d))
    }

    pub fn tap_set_target<'py>(
        &self,
        py: Python<'py>,
        target: &str,
    ) -> PyResult<Bound<'py, PyDict>> {
        let t = tap_target(target)?;
        let cs = self.lock().tap_set_target(t).map_err(tap_refused)?;
        change_dict(py, &cs)
    }

    /// 點選（只移動游標、不蓋章；翻譯、羅馬字列丟 `EditRefused("not_station")`）。
    pub fn tap_click<'py>(
        &self,
        py: Python<'py>,
        track: u32,
        line: u32,
        station: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let st = station_of(station)?;
        let (Some(t), Some(l)) = (Id::new(track), Id::new(line)) else {
            return Err(tap_refused(TapRefusal::NotStation));
        };
        let cs = self
            .lock()
            .tap_click(Selection::at(t, l, st))
            .map_err(tap_refused)?;
        change_dict(py, &cs)
    }

    /// 方向鍵："prev"、"next"、"up"、"down"（只在游標所在的軌上）。
    pub fn tap_move<'py>(&self, py: Python<'py>, direction: &str) -> PyResult<Bound<'py, PyDict>> {
        let dir = match direction {
            "prev" => TapMove::Prev,
            "next" => TapMove::Next,
            "up" => TapMove::PrevLine,
            "down" => TapMove::NextLine,
            other => {
                return Err(pyo3::exceptions::PyValueError::new_err(format!(
                    "unknown direction `{other}`"
                )));
            }
        };
        let cs = self.lock().tap_move(dir).map_err(tap_refused)?;
        change_dict(py, &cs)
    }

    /// 跳轉之後：游標移到 `eff`（有效時間的毫秒）之後的第一站。
    pub fn tap_after<'py>(&self, py: Python<'py>, eff: i64) -> PyResult<Bound<'py, PyDict>> {
        let cs = self.lock().tap_after(eff).map_err(tap_refused)?;
        change_dict(py, &cs)
    }

    /// 蓋章：**第一個動作就讀音訊時鐘**，之後才拿 Session 的鎖。
    ///
    /// - 播放中，或 `live_until_ns`（停止後寬限時間的期限，時鐘奈秒）之前：取按下的那一刻往前扣掉校正量
    ///   （`calibration_ms`，通常是負值）實際聽到的位置，游標前進；否則取播放頭、不扣校正、不前進（待命）。
    /// - `pending_jump_ms`：播放中跳轉（含繞回）之後游標還沒移過去時，跳轉的目標。值已經在跳轉後
    ///   （那一刻聽到的已經是跳轉後的聲音）時，游標先移到目標之後的第一站再蓋（tap-flow §2.4）。
    ///
    /// - `playhead_ms`：待命時用的播放頭（畫面剛送出跳轉、時鐘還沒跟上時，畫面知道的目標）；不給時讀時鐘。
    ///
    /// - `split`：邊打點邊切（Shift＋打點鍵）：先切出游標那一格的第一拍再蓋（同一步）。
    ///
    /// - `at`：手把按下的時刻（`Gamepad.take` 給的；quick-tap §3），照那一刻聽到的位置蓋；不給＝現在。
    ///
    /// 回傳（變更集, 蓋章的結果 {value, overwrote, coupled, order, advanced, reached_end, unchanged, jumped}）。
    #[pyo3(signature = (player, calibration_ms=0.0, live_until_ns=None, pending_jump_ms=None, playhead_ms=None, split=false, at=None))]
    #[allow(clippy::too_many_arguments)]
    pub fn tap_stamp<'py>(
        &self,
        py: Python<'py>,
        player: PyRef<'py, crate::audio::Player>,
        calibration_ms: f64,
        live_until_ns: Option<u64>,
        pending_jump_ms: Option<f64>,
        playhead_ms: Option<f64>,
        split: bool,
        at: Option<u64>,
    ) -> PyResult<(Bound<'py, PyDict>, Bound<'py, PyDict>)> {
        let (ms, live, jumped) = heard_ms(
            &player,
            at,
            calibration_ms,
            live_until_ns,
            pending_jump_ms.is_some(),
            playhead_ms,
        )
        .ok_or_else(|| EditRefused::new_err("not_heard"))?;
        drop(player);
        let mut core = self.lock();
        if jumped && let Some(j) = pending_jump_ms {
            core.tap_after(j.round() as i64).map_err(tap_refused)?;
        }
        let (cs, st) = if split {
            core.tap_split_stamp(ms, live)
        } else {
            core.tap_stamp(ms, live)
        }
        .map_err(tap_refused)?;
        drop(core);
        let d = PyDict::new(py);
        d.set_item("value", st.value)?;
        d.set_item("overwrote", st.overwrote)?;
        d.set_item("coupled", st.coupled)?;
        d.set_item(
            "order",
            match st.order {
                Order::Ok => "ok",
                Order::Reverse => "reverse",
                Order::ZeroGap => "zero_gap",
            },
        )?;
        d.set_item("advanced", st.advanced)?;
        d.set_item("reached_end", st.reached_end)?;
        d.set_item("unchanged", st.unchanged)?;
        d.set_item("filled", st.filled)?;
        d.set_item("reading_out", st.reading_out)?;
        d.set_item("jumped", jumped)?;
        d.set_item("at", sel_tuple(st.at))?;
        Ok((change_dict(py, &cs)?, d))
    }

    /// 打點貼上（PV-471）：按下那一刻聽到的有效時間（毫秒）；不知道時 None。算法和 `tap_stamp` 相同（同一個 `heard_ms`），
    /// 但不蓋章、不動游標；待命時用 `playhead_ms`（畫面知道的播放頭）。
    #[pyo3(signature = (player, calibration_ms=0.0, live_until_ns=None, playhead_ms=None))]
    pub fn tap_heard_ms(
        &self,
        player: PyRef<'_, crate::audio::Player>,
        calibration_ms: f64,
        live_until_ns: Option<u64>,
        playhead_ms: Option<f64>,
    ) -> Option<i64> {
        heard_ms(
            &player,
            None,
            calibration_ms,
            live_until_ns,
            false,
            playhead_ms,
        )
        .map(|h| h.0)
    }

    /// 打點頁的歌詞帶（docs/design/quick-tap.md §1）：歌詞帶 `width`×`height`（邏輯像素）、整個畫面高 `page_height`（字級照它算）、
    /// 你捲開了 `scroll`（往下看是負的）時，看得到的各列。回 {scale, margin, frame: (y, 高), rows, line, scroll: (最小, 最大)}；`line` 是目前這一行的索引（整首打完時
    /// None）。一列是（哪一種〔0 目前、1 下一行、2 前面的、3 再下面的〕, y, 高, 第幾行的索引, 這一列從第幾個單位開始, 行號〔只有
    /// 第一列；否則 0〕, 是不是最後一列, 游標在行頭, 游標在行尾, 行尾有時間, 那一行的時間, 各單位）；一個單位是（字, 有時間, 游標,
    /// 時間, [(讀音, 有時間, 游標)]）。
    pub fn quick_band<'py>(
        &self,
        py: Python<'py>,
        width: f32,
        height: f32,
        page_height: f32,
        scroll: f32,
    ) -> PyResult<Bound<'py, PyDict>> {
        use karastella_view::tapview::{self, Kind};
        let (lines, _) = tapview::lines(&self.lock());
        let scale = tapview::band_scale(width, page_height);
        let band = tapview::band(lines, width, scale);
        let spot = band.follow(height, scale);
        let scroll = scroll.clamp(spot.scroll.0, spot.scroll.1);
        let up = spot.offset - scroll;
        let time = |t: Option<i64>| t.map(tapview::unit_time).unwrap_or_default();
        let rows: Vec<_> = band
            .rows
            .iter()
            .filter(|r| r.y + r.h > up && r.y < up + height)
            .map(|b| {
                let r = &b.row;
                let units: Vec<_> = r
                    .units
                    .iter()
                    .map(|u| {
                        let ruby: Vec<_> = u
                            .ruby
                            .iter()
                            .map(|s| (s.text.as_str(), s.timed, s.cursor))
                            .collect();
                        (u.text.as_str(), u.timed, u.cursor, time(u.time), ruby)
                    })
                    .collect();
                let kind = match b.kind {
                    Kind::Current => 0,
                    Kind::Next => 1,
                    Kind::Before => 2,
                    Kind::After => 3,
                };
                (
                    kind,
                    b.y - up,
                    b.h,
                    r.line,
                    r.first,
                    if r.first_row { r.no } else { 0 },
                    r.last_row,
                    r.head_cursor,
                    r.end_cursor,
                    r.end_timed,
                    time(r.start),
                    units,
                )
            })
            .collect();
        let line = band
            .cursor_row
            .and_then(|i| band.rows.get(i))
            .map(|b| b.row.line);
        let d = PyDict::new(py);
        d.set_item("scale", scale)?;
        d.set_item("margin", tapview::band_margin(width))?;
        d.set_item("frame", (band.frame.0 - up, band.frame.1))?;
        d.set_item("line", line)?;
        d.set_item("scroll", spot.scroll)?;
        d.set_item("rows", rows)?;
        Ok(d)
    }

    /// 打點頁上第 `index` 行（`quick_band` 的「第幾行的索引」）是哪一行：(軌 id, 行 id)。
    pub fn quick_line(&self, index: usize) -> Option<(u32, u32)> {
        karastella_view::tapview::line_at(&self.lock(), index).map(|(t, l)| (t.get(), l.get()))
    }

    /// 「這一行重來」（quick-tap §1）：清掉那一行的時間（一步復原），打點游標回到第一個單位。回（變更集, 有沒有清掉東西）。
    pub fn quick_restart_line<'py>(
        &self,
        py: Python<'py>,
        track: u32,
        line: u32,
    ) -> PyResult<(Bound<'py, PyDict>, bool)> {
        let (Some(t), Some(l)) = (Id::new(track), Id::new(line)) else {
            return Err(tap_refused(TapRefusal::NotStation));
        };
        let mut core = self.lock();
        let (cs, cleared) =
            karastella_view::tapview::restart_line(&mut core, t, l).map_err(tap_refused)?;
        drop(core);
        Ok((change_dict(py, &cs)?, cleared))
    }

    /// 同 `tap_stamp`，但時間由呼叫端給（測試、沒有播放器時）；`live` 決定前不前進。
    pub fn tap_stamp_at<'py>(
        &self,
        py: Python<'py>,
        eff: i64,
        live: bool,
    ) -> PyResult<Bound<'py, PyDict>> {
        let (cs, _) = self.lock().tap_stamp(eff, live).map_err(tap_refused)?;
        change_dict(py, &cs)
    }

    /// 游標那一站的預告：None（不在打點模式、在終點）或 {existing, coupled, with_head, at, coupled_existing, no_reading,
    /// next}（coupled 是 "head"、單位索引或 None；照全假名打點時是一起寫的那個單位，with_head＝也連同行頭，
    /// coupled_existing＝那個單位原本的時間，no_reading＝停在沒有讀音的漢字上；next＝下一站或 None）。
    pub fn tap_info<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyDict>>> {
        let core = self.lock();
        let Some(i) = core.tap_info() else {
            return Ok(None);
        };
        let next = core.tap_next();
        drop(core);
        let d = PyDict::new(py);
        d.set_item("existing", i.existing)?;
        d.set_item("coupled", i.coupled.map(station_py))?;
        d.set_item("with_head", i.with_head)?;
        d.set_item("at", sel_tuple(i.at))?;
        d.set_item("coupled_existing", i.coupled_existing)?;
        d.set_item("no_reading", i.no_reading)?;
        d.set_item("next", next.map(sel_tuple))?;
        Ok(Some(d))
    }

    /// 游標在這一行的第幾站（從 0 起）與這一行共幾站；不在打點模式、在終點時 None。
    pub fn tap_line_position(&self) -> Option<(usize, usize)> {
        self.lock().tap_line_position()
    }

    /// 「循環目前行」的那一行：(軌 id, 行 id, 有效開始, 有效結束或 None＝到曲尾)。不能循環時丟
    /// `EditRefused`："no_selection"、"before_first_line"（翻譯列屬於第一行之前）、"no_line_start"。
    #[pyo3(signature = (duration_ms=None))]
    pub fn line_loop_span(
        &self,
        duration_ms: Option<i64>,
    ) -> PyResult<(u32, u32, i64, Option<i64>)> {
        let (t, l, a, b) = self.lock().line_loop_span(duration_ms).map_err(|r| {
            EditRefused::new_err(match r {
                LoopRefusal::NoSelection => "no_selection",
                LoopRefusal::BeforeFirstLine => "before_first_line",
                LoopRefusal::NoStart => "no_line_start",
            })
        })?;
        Ok((t.get(), l.get(), a, b))
    }

    /// 「播放選取範圍」「循環選取範圍」的時間：(有效開始, 有效結束或 None＝到曲尾)。不能時丟 `EditRefused`：
    /// "no_selection"、"no_line_start"（選取的開頭沒有時間）。
    #[pyo3(signature = (duration_ms=None))]
    pub fn selection_span(&self, duration_ms: Option<i64>) -> PyResult<(i64, Option<i64>)> {
        self.lock().selection_span(duration_ms).map_err(|r| {
            EditRefused::new_err(match r {
                LoopRefusal::NoSelection | LoopRefusal::BeforeFirstLine => "no_selection",
                LoopRefusal::NoStart => "no_line_start",
            })
        })
    }

    /// 預捲的基準（有效時間；沒有時 None，畫面改用播放頭）。
    pub fn tap_preroll_base(&self) -> Option<i64> {
        self.lock().tap_preroll_base()
    }

    /// 復原一步；沒有可復原的時 None。
    pub fn undo<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyDict>>> {
        let cs = self.lock().undo();
        cs.as_ref().map(|c| change_dict(py, c)).transpose()
    }

    /// 重做一步；沒有可重做的時 None。
    pub fn redo<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyDict>>> {
        let cs = self.lock().redo();
        cs.as_ref().map(|c| change_dict(py, c)).transpose()
    }

    /// 這一行在歌詞表上是第幾列；不在表上時 None。
    pub fn row_of(&self, track: u32, line: u32) -> PyResult<Option<usize>> {
        Ok(self.lock().row_of(id_of(track)?, id_of(line)?))
    }

    /// 這一行（照 id 找，不論在哪條軌）在歌詞表上是第幾列；不在表上時 None。
    pub fn row_of_line(&self, line: u32) -> PyResult<Option<usize>> {
        Ok(self.lock().row_of_line(id_of(line)?))
    }

    /// 讀檔的診斷、辨識的診斷、偵測與外掛的事件（JSON 清單；給驗證面板與記錄檔）。
    /// 驗證面板的清單（每次整份重跑）：`[(來源, 嚴重度, 代碼, args 的 JSON, 英文訊息, 位置)]`。
    /// 來源是 `read`（讀檔的診斷：描述原檔，不會因為編輯而改）或 `check`（結構與時間規則，照目前的文件）。
    /// 位置是 dict（`label`：非主軌的軌名組成、`track`：指到的軌在不在、`number`：軌裡第幾行、`word`：第幾個單位
    /// （從 0 起）、`row`：歌詞表的列，以及原樣帶過來的 `reading`、`segment`、`tag`、`src_line`、`src_col`），沒有位置時 None。
    /// `per_code`：同一個代碼最多幾條（設定 `limits.diagnostics_per_code`，和讀檔同一個值）。
    /// `stall`：要列出漏編的停留字元（`stall.untagged`，提醒 `[reminders] stall_autofill` 是 ask 時）的話，給停留字元
    /// 補完的設定加上 `detect_gap_ms`。
    /// `markers`：舊檔的臨時記號（`[legacy] space_markers` 與 `boundary_marker`）；給了才檢查 `text.legacy_marker`，
    /// 曲目資訊的驗證（`meta.title_mismatch`、`meta.missing_artist_album`）一律做。
    #[pyo3(signature = (duration_ms=None, cap_ms=5000, per_code=200, stall=None, markers=None))]
    pub fn validate<'py>(
        &self,
        py: Python<'py>,
        duration_ms: Option<i64>,
        cap_ms: i64,
        per_code: usize,
        stall: Option<BTreeMap<String, i64>>,
        markers: Option<Vec<String>>,
    ) -> PyResult<Vec<Bound<'py, pyo3::types::PyTuple>>> {
        let s = self.lock();
        let ctx = time_context(&s, duration_ms, cap_ms);
        let mut checked = s.validate(ctx, per_code.max(1));
        let chars: Vec<char> = markers
            .unwrap_or_default()
            .iter()
            .filter_map(|m| m.chars().next())
            .collect();
        let mut meta = s.meta_checks(&chars);
        karastella_core::diag::cap_per_code(&mut meta, per_code.max(1));
        // 「被截斷」的提示排在最後：曲目資訊的診斷插在它們前面
        let (notes, meta): (Vec<_>, Vec<_>) =
            meta.into_iter().partition(|d| d.code == "diag.truncated");
        let at = checked
            .iter()
            .position(|d| d.code == "diag.truncated")
            .unwrap_or(checked.len());
        checked.splice(at..at, meta);
        checked.extend(notes);
        if let Some(o) = &stall {
            let mut more = s.stall_reminders(
                &stall_options(Some(o)),
                o.get("detect_gap_ms").copied().unwrap_or(200),
            );
            karastella_core::diag::cap_per_code(&mut more, per_code.max(1));
            checked.extend(more);
        }
        let suggestions = s.recognition_suggestions();
        let mut out = Vec::new();
        for (source, d) in s
            .read_diagnostics()
            .iter()
            .map(|d| ("read", d))
            .chain(checked.iter().map(|d| ("check", d)))
            .chain(suggestions.iter().map(|d| ("recognize", d)))
        {
            let place = d.at.as_ref().map(|at| place_dict(py, &s, at)).transpose()?;
            let severity = match d.severity {
                karastella_core::diag::Severity::Error => "error",
                karastella_core::diag::Severity::Warning => "warning",
                karastella_core::diag::Severity::Info => "info",
                karastella_core::diag::Severity::Reminder => "reminder",
            };
            out.push(pyo3::types::PyTuple::new(
                py,
                [
                    source.into_pyobject(py)?.into_any(),
                    severity.into_pyobject(py)?.into_any(),
                    d.code.as_str().into_pyobject(py)?.into_any(),
                    serde_json::to_string(&d.args)
                        .unwrap_or_else(|_| "{}".into())
                        .into_pyobject(py)?
                        .into_any(),
                    d.message.as_str().into_pyobject(py)?.into_any(),
                    match place {
                        Some(pd) => pd.into_any(),
                        None => py.None().into_bound(py),
                    },
                ],
            )?);
        }
        Ok(out)
    }

    /// 這一行假名行上的站（讀音行打點）：`([(所在單位或 None, 文字, 有效時間)], 假名行行尾)`；假名行時間不獨立時 None。
    #[allow(clippy::type_complexity)]
    pub fn reading_stations(
        &self,
        track: u32,
        line: u32,
    ) -> PyResult<Option<(Vec<(Option<usize>, String, Option<i64>)>, Option<i64>)>> {
        Ok(self.lock().reading_stations(id_of(track)?, id_of(line)?))
    }

    /// 讀進來已經切好、和目前切分規則不同的行：`[(軌 id, 行 id)]`。`rules`、`latin_split` 同 `seg_plan`。
    #[pyo3(signature = (rules=None, latin_split=None))]
    pub fn seg_differs(
        &self,
        rules: Option<BTreeMap<String, bool>>,
        latin_split: Option<&str>,
    ) -> Vec<(u32, u32)> {
        let rules = seg_rules(rules, latin_split);
        self.lock()
            .seg_differs(&rules)
            .into_iter()
            .map(|(t, l)| (t.get(), l.get()))
            .collect()
    }

    /// 指定每組的角色：不跑辨識，準備一份只套逐行分類的試算（之後 `convention_plan`、`convention_commit`）。
    pub fn convention_manual(&self) -> PyResult<()> {
        self.lock()
            .convention_manual()
            .map_err(|_| EditRefused::new_err("read_only"))
    }

    /// 指定每組的角色用的組（PV-167）：主軌裡同時開始、排在一起的兩行以上，照行序；`[[行 id, …], …]`。
    pub fn role_groups(&self) -> Vec<Vec<u32>> {
        self.lock()
            .role_groups()
            .into_iter()
            .map(|g| g.into_iter().map(|l| l.get()).collect())
            .collect()
    }

    /// 指定每組的角色的試算（之後 `convention_commit`；復原步驟是 `recognize_roles`，角色記進這首記住的設定）：
    /// `roles` 是每組第 1、2、3…行的角色（`main`、`kana`、`translation`、`romanization`、`simultaneous`；第 1 行固定原文）。
    /// 回 `{revision, applied, skipped}`；每一行都留在主軌時丟 `EditRefused("none_chosen")`，某一行做不了時
    /// `EditRefused(原因, 行 id)`；看不懂的角色丟 `ValueError`。
    pub fn roles_plan<'py>(
        &self,
        py: Python<'py>,
        roles: Vec<String>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let list = roles
            .iter()
            .map(|r| {
                GroupRole::parse(r).ok_or_else(|| {
                    pyo3::exceptions::PyValueError::new_err(format!("unknown role `{r}`"))
                })
            })
            .collect::<PyResult<Vec<_>>>()?;
        let p = self.lock().roles_plan(&list).map_err(convention_refused)?;
        let d = PyDict::new(py);
        d.set_item("revision", p.revision)?;
        d.set_item("applied", p.applied)?;
        d.set_item("skipped", p.skipped)?;
        Ok(d)
    }

    /// 目前指定的角色（這首記住的設定的 `roles`；沒有指定時空的）。
    pub fn assigned_roles(&self) -> Vec<&'static str> {
        self.lock()
            .assigned_roles()
            .iter()
            .map(|r| r.as_str())
            .collect()
    }

    /// 開檔時照這首記住的設定的角色重新分軌：True 套上了、False 套不上（文件照辨識完的樣子）；紀錄裡沒有角色時 None。
    pub fn record_roles(&self) -> Option<bool> {
        self.lock().record_roles()
    }

    /// 假名對不上原文的行：`[(軌 id, 行 id, 部分對齊, [沒有讀音的漢字段])]`，照文件順序。
    pub fn kana_misaligned(&self) -> Vec<(u32, u32, bool, Vec<String>)> {
        self.lock()
            .kana_misaligned()
            .into_iter()
            .map(|(t, l, p, g)| (t.get(), l.get(), p, g))
            .collect()
    }

    /// 這一行照全假名打點的站：`([(所在單位或 None, 文字, 有效時間, 一起寫的單位或 None)], 行尾的有效時間)`。
    #[allow(clippy::type_complexity)]
    pub fn kana_stations(
        &self,
        track: u32,
        line: u32,
    ) -> PyResult<
        Option<(
            Vec<(Option<usize>, String, Option<i64>, Option<usize>)>,
            Option<i64>,
        )>,
    > {
        Ok(self.lock().kana_stations(id_of(track)?, id_of(line)?))
    }

    pub fn diagnostics_json(&self) -> (String, String, String) {
        let s = self.lock();
        (
            diags_json(s.read_diagnostics()),
            diags_json(&s.recognition().diagnostics),
            diags_json(s.notes()),
        )
    }

    /// 讀音自動推測的提示列行數（design/auto-reading §2.4）：`cjk` 是這首的「漢字當作」（`auto`、`ja`、`zh-Hant`、
    /// `zh-Hans`；看不懂的當 `auto`）。不是日文＝0。
    pub fn auto_reading_count(&self, cjk: &str) -> usize {
        self.lock().auto_reading_count(Cjk::parse(cjk))
    }

    /// 是不是日文（從選單硬跑時，不是日文先問；§2.1）。
    pub fn auto_reading_is_japanese(&self, cjk: &str) -> bool {
        self.lock().auto_reading_is_japanese(Cjk::parse(cjk))
    }

    /// 讀音自動推測的預覽（§2.2、§2.3）。放開 GIL。
    /// - `only`：選取的行 id（None＝整首）；`add`：使用者從「跳過」區逐行加進來的行 id。
    /// - `table`：讀「我的讀音表」的設定資料夾（None＝不查表）；`song`：這首的鍵（「這一首學到的」用）。
    ///
    /// 回 `{revision, items, skipped, failed}`；`items` 每列
    /// `{at: (軌序, 行序), track, line, from, to, surface, candidates, parts: [(from, to, reading)],
    /// confidence: high|mid|low, source: dictionary|my_table|none, kinds, same_song, checked}`
    /// （`at` 原樣交回 `auto_reading_commit`；`kinds` 只有辭典、`same_song` 只有讀音表才有值）；
    /// `skipped` 是整行跳過的行 id；`failed` 是引擎出錯的行數。
    #[pyo3(signature = (engine, only=None, add=Vec::new(), table=None, song=None))]
    pub fn auto_reading_preview<'py>(
        &self,
        py: Python<'py>,
        engine: &crate::autoread::ReadingEngine,
        only: Option<Vec<u32>>,
        add: Vec<u32>,
        table: Option<&crate::config::ConfigStore>,
        song: Option<String>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let only = only
            .map(|v| v.into_iter().map(id_of).collect::<PyResult<Vec<_>>>())
            .transpose()?;
        let add = add.into_iter().map(id_of).collect::<PyResult<Vec<_>>>()?;
        let eng = &engine.engine;
        let (p, ids) = py.detach(|| {
            let table = table.map_or_else(AutoTable::default, |c| autoread_table::load(&c.dir));
            let s = self.lock();
            let p = s.auto_reading_preview(
                only.as_deref(),
                &add,
                eng.as_ref(),
                &table,
                song.as_deref(),
                Some(eng.furigana()),
            );
            let doc = s.document();
            let ids: Vec<(u32, u32)> = p
                .items
                .iter()
                .map(|it| {
                    let t = &doc.tracks[it.at.0];
                    (t.id.get(), t.lines[it.at.1].id.get())
                })
                .collect();
            (p, ids)
        });
        let items = pyo3::types::PyList::empty(py);
        for (it, (track, line)) in p.items.iter().zip(ids) {
            let d = PyDict::new(py);
            d.set_item("at", it.at)?;
            d.set_item("track", track)?;
            d.set_item("line", line)?;
            d.set_item("from", it.from)?;
            d.set_item("to", it.to)?;
            d.set_item("surface", &it.surface)?;
            d.set_item("candidates", &it.candidates)?;
            d.set_item(
                "parts",
                it.parts
                    .iter()
                    .map(|x| (x.from, x.to, x.reading.as_str()))
                    .collect::<Vec<_>>(),
            )?;
            d.set_item(
                "confidence",
                match it.confidence {
                    Confidence::High => "high",
                    Confidence::Mid => "mid",
                    Confidence::Low => "low",
                },
            )?;
            let (source, kinds, same_song) = match it.source {
                GuessSource::Dictionary { kinds } => ("dictionary", Some(kinds), None),
                GuessSource::MyTable { same_song } => ("my_table", None, Some(same_song)),
                GuessSource::None => ("none", None, None),
            };
            d.set_item("source", source)?;
            d.set_item("kinds", kinds)?;
            d.set_item("same_song", same_song)?;
            d.set_item("checked", it.checked_by_default())?;
            items.append(d)?;
        }
        let d = PyDict::new(py);
        d.set_item("revision", p.revision)?;
        d.set_item("items", items)?;
        d.set_item(
            "skipped",
            p.skipped.iter().map(|i| i.get()).collect::<Vec<_>>(),
        )?;
        d.set_item("failed", p.failed)?;
        Ok(d)
    }

    /// 套用勾了的列（一個復原步驟 `auto_reading`）：`picks` 每列 `(at, from, to, reading, parts)`，`at`、`parts`
    /// 同預覽。回變更（同其他指令）另加 `results`：每列 None＝套上了，或原因 `gone`（行不見了、範圍超出）、
    /// `covered`（已經有讀音）、`splits_unit`（跨到單位的一半）。預覽之後文件改過了丟 `EditRefused("stale")`，
    /// 打點中丟 `EditRefused("tapping")`。
    #[allow(clippy::type_complexity)]
    pub fn auto_reading_commit<'py>(
        &self,
        py: Python<'py>,
        revision: u64,
        picks: Vec<(
            (usize, usize),
            usize,
            usize,
            String,
            Vec<(usize, usize, String)>,
        )>,
    ) -> PyResult<Bound<'py, PyDict>> {
        let picks: Vec<Pick> = picks
            .into_iter()
            .map(|(at, from, to, reading, parts)| Pick {
                at,
                from,
                to,
                reading,
                parts: parts
                    .into_iter()
                    .map(|(from, to, reading)| Piece { from, to, reading })
                    .collect(),
            })
            .collect();
        let (cs, results) = self
            .lock()
            .auto_reading_commit(revision, &picks)
            .map_err(|r| {
                EditRefused::new_err(match r {
                    AutoReadingRefusal::Stale => "stale",
                    AutoReadingRefusal::Tapping => "tapping",
                })
            })?;
        let d = change_dict(py, &cs)?;
        d.set_item(
            "results",
            results
                .iter()
                .map(|r| match r {
                    Ok(()) => None,
                    Err(Refused::Gone) => Some("gone"),
                    Err(Refused::Covered) => Some("covered"),
                    Err(Refused::SplitsUnit) => Some("splits_unit"),
                })
                .collect::<Vec<_>>(),
        )?;
        Ok(d)
    }
}

/// 前奏、間奏、尾奏的提示文字（每一種最多 16 句；每句的長度由核心截短）。
fn hints(
    intro: Vec<String>,
    interlude: Vec<String>,
    outro: Vec<String>,
) -> karastella_core::display::Hints {
    let cap = |mut v: Vec<String>| {
        v.truncate(16);
        v
    };
    karastella_core::display::Hints {
        intro: cap(intro),
        interlude: cap(interlude),
        outro: cap(outro),
    }
}
