//! Studio Rust 版的「工具 ▸ 批次轉換…」（design/dialogs §9.1、§11 D2；Qt 版 `apps/karastella_studio/batch.py`）。
//!
//! - 不強制回應，不改目前開的文件。來源唯讀讀取（加入檔案、加入資料夾；含子資料夾時不跟隨符號連結與 junction）；
//!   加入時先偵測格式與編碼，認不出的標 ✗、編碼信心低的標 ⚠（可逐檔指定編碼）。
//! - 輸出：格式與「匯出歌詞」相同（[`crate::studio_export::run`]；沒指定的編碼、BOM、換行照原檔與設定）；寫在工作目錄
//!   底下的輸出資料夾（預設「批次輸出」）。檔名相同時：加上編號另存／略過／取代（取代先確認會取代幾個）；批次內兩個來源
//!   對到同一個輸出名時一律加編號並標出；來源和輸出是同一個檔時擋下。
//! - 讀檔之後的辨識照設定；「這首記住的設定」預設不照，勾了才照、寫出的檔也得到紀錄（dialogs §9.3）。
//! - 一次轉一個；進度同時寫在狀態列。打點中自動暫停、離開打點中才繼續。停止：已轉完的保留，寫明「已完成 N 個、未處理 M 個」。
//!
//! 同一個骨架也做「工具 ▸ 批次整理曲目資訊…」（[`Batch::new_meta`]；Qt 版 `metabatch.py` 的 `MetaBatchDialog`；dialogs §9；
//! metadata-and-info-block §3；右鍵 D15）：輸出到「批次整理」，檔名與格式照原檔；
//! 正規化走核心的 `normalize_plan`／`normalize_commit`，會丟時間的那一行不改；沒有要整理的檔略過；選一個檔時預覽會改什麼；
//! 這首記住的設定不照也不轉。
//!
//! 偵測與轉換都在背景執行緒做（同 Qt 版），畫面用計時器收結果；按停止時正在轉的那一個不寫出。
//! 和 Qt 版不同（簡化，暫定 PV-367）：清單的右鍵選單改成清單下面一排按鈕（同 PV-366），指定編碼是按鈕旁的下拉。

use std::cell::{Cell, RefCell};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};

use karastella_core::edit::session::{NormalizeOptions, NormalizeRefusal, Session};
use karastella_core::sandbox::ConfigDir;
use karastella_core::scan::TreeList;
use karastella_core::settings::Settings;
use slint::{ComponentHandle as _, ModelRc, VecModel};

use crate::later::{Later, Start};
use crate::studio_export::{self, Choice, ENCODINGS, NEWLINES};

/// 「加入資料夾」收的副檔名（Qt 版 `LYRIC_PATTERNS`），後面接外掛格式的。
#[must_use]
pub fn exts() -> Vec<String> {
    ["lrc", "kra", "txt", "srt", "vtt", "ass", "ssa"]
        .iter()
        .map(|e| (*e).to_string())
        .chain(crate::ext::read_extensions())
        .collect()
}
/// 多久收一次背景工作的結果（毫秒）。
const POLL_MS: u64 = 50;

fn tb(src: &str) -> String {
    crate::tc("Batch", "", src)
}

/// 一項的狀態。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Ready,
    Unknown,
    Low,
    Done,
    Lossy,
    Failed,
    Skipped,
    Stopped,
    /// 剛加入、還在背景偵測格式與編碼
    Detecting,
}

/// 檔名相同時。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Collision {
    Number,
    Skip,
    Replace,
}

/// 下拉的順序（加上編號另存／略過／取代）。
pub const COLLISIONS: [Collision; 3] = [Collision::Number, Collision::Skip, Collision::Replace];

/// 清單的一項。
#[derive(Clone, Debug)]
pub struct Item {
    pub path: PathBuf,
    pub format: Option<String>,
    pub encoding: Option<String>,
    /// 編碼的信心級距（guess、probable、likely、certain；只有自動偵測時有）
    pub level: Option<&'static str>,
    pub forced_encoding: Option<String>,
    pub state: State,
    pub detail: String,
    pub outputs: Vec<PathBuf>,
}

impl Item {
    #[must_use]
    pub fn new(path: PathBuf) -> Item {
        Item {
            path,
            format: None,
            encoding: None,
            level: None,
            forced_encoding: None,
            state: State::Ready,
            detail: String::new(),
            outputs: Vec::new(),
        }
    }

    /// 編碼信心低（沒有指定編碼、級距是 guess 或 probable）。
    #[must_use]
    pub fn low(&self) -> bool {
        self.forced_encoding.is_none() && matches!(self.level, Some("guess" | "probable"))
    }

    fn name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    fn stem(&self) -> String {
        self.path
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// 狀態欄的字（✓ ⚠ ✗ 是畫的圖示，字只給螢幕閱讀器與複製結果）。
#[must_use]
pub fn mark(state: State) -> String {
    match state {
        State::Ready => "✓".into(),
        State::Low => "⚠".into(),
        State::Unknown => "✗".into(),
        State::Done => tb("成功"),
        State::Lossy => tb("成功（有損）"),
        State::Failed => tb("失敗"),
        State::Skipped => tb("略過"),
        State::Stopped => tb("未處理"),
        State::Detecting => String::new(),
    }
}

/// 畫面上的圖示：0 沒有、1 ✓、2 ⚠、3 ✗。
fn icon(state: State) -> i32 {
    match state {
        State::Ready | State::Done => 1,
        State::Low | State::Lossy => 2,
        State::Unknown | State::Failed => 3,
        State::Skipped | State::Stopped | State::Detecting => 0,
    }
}

/// 列資料夾的結果：檔案與略過的子資料夾數；讀不了選的那個資料夾時是原因。
pub(crate) type Listed = Result<TreeList, String>;

/// 資料夾裡副檔名在 `exts` 的檔（核心的 `scan::files_with`；`recursive` 時含子資料夾；不限個數與層數）。一律在背景列。
pub(crate) fn list_folder(folder: &Path, exts: &[String], recursive: bool) -> Start<Listed> {
    let (folder, exts) = (folder.to_path_buf(), exts.to_vec());
    Later::start(move |out| {
        karastella_core::scan::files_with(&folder, &exts, recursive, &|| out.stopped())
            .map_err(|e| e.to_string())
            .transpose()
    })
}

/// 加入時的偵測（格式、編碼、信心級距）；讀不到時標失敗。
pub fn detect(item: &mut Item, settings: &Settings) {
    let bytes = match karastella_core::sandbox::read_any(&item.path, settings.limits.file_bytes) {
        Ok(b) => b,
        Err(e) => {
            item.state = State::Failed;
            item.detail = crate::codes::read_failure(&e, &item.path).1;
            return;
        }
    };
    let ext = item
        .path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let d = crate::ext::with_host(|host| {
        host.detect(&bytes, &ext, karastella_core::encoding::Options::default())
    });
    item.format = d.format.map(|f| f.as_str().to_string());
    item.encoding = Some(d.encoding.encoding.name().to_ascii_lowercase());
    item.level = d.encoding.level.map(karastella_core::encoding::Level::name);
    let enc = item.encoding.clone().unwrap_or_default();
    match &item.format {
        None => {
            item.state = State::Unknown;
            item.detail = tb("無法辨識格式");
        }
        Some(_) if item.low() => {
            item.state = State::Low;
            item.detail = crate::tf(
                "Batch",
                "編碼信心低（{0}）：選這一項、按「指定編碼」",
                &[&enc],
            );
        }
        Some(fmt) => {
            item.state = State::Ready;
            item.detail = format!("{fmt} · {enc}");
        }
    }
}

/// 輸出資料夾：工作目錄底下的 `name`（空的＝工作目錄本身）；跑出工作目錄（絕對路徑、`..`）時 None。
#[must_use]
pub fn out_dir(workdir: &Path, name: &str) -> Option<PathBuf> {
    let rel = Path::new(name.trim());
    let mut out = workdir.to_path_buf();
    for c in rel.components() {
        match c {
            Component::Normal(x) => out.push(x),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(out)
}

/// 每一項的輸出路徑：批次內同名一律加編號（標出）；（路徑, 加了編號？）。和磁碟上已有的檔另外處理。
#[must_use]
pub fn plan(items: &[&Item], out: &Path, ext_of: &dyn Fn(&Item) -> String) -> Vec<(PathBuf, bool)> {
    let mut used = std::collections::BTreeSet::new();
    items
        .iter()
        .map(|item| {
            let ext = ext_of(item);
            let stem = item.stem();
            let mut n = 1;
            let mut name = format!("{stem}.{ext}");
            while used.contains(&name.to_lowercase()) {
                n += 1;
                name = format!("{stem} ({n}).{ext}");
            }
            used.insert(name.to_lowercase());
            (out.join(name), n > 1)
        })
        .collect()
}

/// 磁碟上已有同名的檔時，加編號找一個還沒有的名字（「名字 (2).lrc」起）。
#[must_use]
pub fn number_free(path: &Path, taken: &dyn Fn(&Path) -> bool) -> PathBuf {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = path
        .extension()
        .map(|s| format!(".{}", s.to_string_lossy()))
        .unwrap_or_default();
    let mut n = 2;
    let mut p = path.to_path_buf();
    while taken(&p) {
        p = path.with_file_name(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    p
}

fn same_file(a: &Path, b: &Path) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    real(a) == real(b)
}

/// 開一個來源（照設定的辨識；`records` 時照這首記住的設定；`encoding` 是逐檔指定的編碼）。
pub fn open(
    path: &Path,
    settings: &Settings,
    cfg: Option<&ConfigDir>,
    encoding: Option<&str>,
    records: bool,
) -> Result<Session, String> {
    use karastella_core::edit::open::{OpenFailure, OpenRequest, open_lyrics_with};
    use karastella_core::edit::songrecord::SongRecord;
    use karastella_core::settings::files::{RecordKind, load_records};
    let bytes = karastella_core::sandbox::read_any(path, settings.limits.file_bytes)
        .map_err(|e| crate::codes::read_failure(&e, path).1)?;
    let loaded = if records {
        cfg.map(|d| load_records(d, RecordKind::Lyrics))
    } else {
        None
    };
    let lookup = |key: &serde_json::Map<String, serde_json::Value>| {
        loaded
            .as_ref()
            .and_then(|r| r.get(key))
            .and_then(|e| SongRecord::from_value(&e.value))
    };
    let req = OpenRequest {
        bytes,
        file_name: path.file_name().map(|n| n.to_string_lossy().into_owned()),
        ext: path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default(),
        encoding: encoding.and_then(karastella_core::encoding::parse_label),
        ..OpenRequest::default()
    };
    let opened = crate::ext::with_host(|host| open_lyrics_with(host, settings, &req, &lookup))
        .map_err(|e| match e {
            OpenFailure::Unknown(_) => {
                crate::codes::code_text("format.unknown", &std::collections::BTreeMap::new())
            }
            OpenFailure::Read(e) => crate::codes::code_text(&e.code, &e.args),
            OpenFailure::Unavailable { format, .. } => format!("format.unavailable（{format}）"),
        })?;
    Ok(Session::from_opened(opened, req.bytes))
}

/// 這個檔有沒有記住的設定（照了或沒照都要標出）。
fn has_record(session: &Session, cfg: Option<&ConfigDir>) -> bool {
    use karastella_core::settings::files::{RecordKind, load_records};
    let (Some(cfg), Some((sha, fmt, enc))) = (cfg, session.source_key()) else {
        return false;
    };
    let mut key = serde_json::Map::new();
    key.insert("sha256".into(), sha.into());
    key.insert("format".into(), fmt.into());
    key.insert("encoding".into(), enc.into());
    load_records(cfg, RecordKind::Lyrics).get(&key).is_some()
}

/// 畫面上選的輸出選項。
#[derive(Clone, Debug)]
pub struct Options {
    pub format: String,
    pub choice: Choice,
    pub records: bool,
    pub collision: Collision,
    /// 批次整理曲目資訊：正規化的選項（有時是整理、格式照原檔）
    pub meta: Option<NormalizeOptions>,
}

/// 設定值（只看全域，不疊目前專案；Qt 版 `effective(settings, None)`）。
pub type Lookup = Rc<dyn Fn(&[&str]) -> Option<karastella_core::settings::Value>>;

/// 冒號（值, 繁中原文）。
pub const COLONS: [(&str, &str); 3] = [
    ("fullwidth", "全形（：）"),
    ("halfwidth", "半形（ : ）"),
    ("keep", "保持原樣"),
];
/// [ti] 的大小寫。
pub const CASES: [(&str, &str); 4] = [
    ("keep", "保持原樣"),
    ("as_display", "依顯示標題"),
    ("lower", "小寫"),
    ("title", "字首大寫"),
];

fn tm(src: &str) -> String {
    crate::tc("MetaBatch", "", src)
}

/// 預覽的一行（Qt 版 `item_text`）。
#[must_use]
pub fn item_text(what: &str, before: &str, after: &str, lost: usize) -> String {
    let name = match what {
        "title" => tm("標題"),
        "artist" => tm("演唱者"),
        "info_line" => tm("製作資訊行"),
        x => x.to_string(),
    };
    if lost > 0 {
        crate::tf(
            "MetaBatch",
            "{0}：{1}（將捨棄 {2} 個時間，未變更）",
            &[&name, before, &lost.to_string()],
        )
    } else {
        crate::tf("MetaBatch", "{0}：{1} → {2}", &[&name, before, after])
    }
}

fn source_format(s: &Session) -> String {
    s.document()
        .source
        .as_ref()
        .map_or_else(|| "a2".to_string(), |src| src.format.clone())
}

/// 轉檔時共用的：設定、寫到哪裡、紀錄在哪裡、有沒有按停止。
pub struct Place<'a> {
    pub settings: &'a Settings,
    pub workdir: &'a Path,
    pub cfg: Option<&'a ConfigDir>,
    pub cancel: &'a AtomicBool,
    pub keep: &'a Keep,
}

/// 選「取代」時也不取代的檔：加入清單的原檔，與這次批次才寫出的檔。
#[derive(Default)]
pub struct Keep {
    sources: Vec<PathBuf>,
    /// 原檔的實際位置（第一次要用時才查）
    real: std::sync::OnceLock<std::collections::HashSet<PathBuf>>,
    written: std::sync::Mutex<std::collections::HashSet<PathBuf>>,
}

impl Keep {
    fn new(sources: Vec<PathBuf>) -> Keep {
        Keep {
            sources,
            ..Keep::default()
        }
    }

    fn is_source(&self, p: &Path) -> bool {
        let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        self.real
            .get_or_init(|| self.sources.iter().map(|x| real(x)).collect())
            .contains(&real(p))
    }

    fn written(&self) -> std::sync::MutexGuard<'_, std::collections::HashSet<PathBuf>> {
        self.written
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// 轉一個檔（開、試寫、處理同名、寫進工作目錄、轉紀錄）：改 `item` 的狀態、說明與輸出。
pub fn convert(item: &mut Item, target: &Path, renamed: bool, opts: &Options, place: &Place<'_>) {
    let &Place {
        settings,
        workdir,
        cfg,
        cancel,
        keep,
    } = place;
    let mut session = match open(
        &item.path,
        settings,
        cfg,
        item.forced_encoding.as_deref(),
        opts.records,
    ) {
        Ok(s) => s,
        Err(e) => {
            item.state = State::Failed;
            item.detail = e;
            return;
        }
    };
    // 批次整理曲目資訊：先試算，沒有要整理的（或每一處都會丟時間）略過、不寫
    let mut normalized = None;
    let fmt = match &opts.meta {
        None => opts.format.clone(),
        Some(m) => {
            let plan = match session.normalize_plan(m) {
                Ok(p) => p,
                Err(NormalizeRefusal::Unchanged) => {
                    item.state = State::Skipped;
                    item.detail = tm("沒有需要整理之處");
                    return;
                }
                Err(e) => {
                    item.state = State::Failed;
                    item.detail = format!("{e:?}");
                    return;
                }
            };
            let done = plan.items.iter().filter(|i| i.lost_times == 0).count();
            let kept = plan.items.len() - done;
            if done == 0 {
                item.state = State::Skipped;
                item.detail = tm("沒有需要整理之處");
                return;
            }
            if let Err(e) = session.normalize_commit(plan) {
                item.state = State::Failed;
                item.detail = format!("{e:?}");
                return;
            }
            normalized = Some((done, kept));
            source_format(&session)
        }
    };
    let outcome = match studio_export::run(&session, settings, &fmt, &opts.choice) {
        Ok(o) => o,
        Err(e) => {
            item.state = State::Failed;
            item.detail = studio_export::blocked_text(&e);
            return;
        }
    };
    let (mut path, mut renamed) = (target.to_path_buf(), renamed);
    if same_file(&path, &item.path) {
        item.state = State::Failed;
        item.detail = tb("來源與輸出是同一個檔案：不寫入");
        return;
    }
    // 另存的翻譯檔也算
    let paths = studio_export::output_paths(&path, &outcome);
    if paths.iter().any(|p| p.exists()) {
        let mut collision = opts.collision;
        if collision == Collision::Replace {
            let written = keep.written();
            if paths.iter().any(|p| written.contains(p)) {
                collision = Collision::Number;
            } else if paths.iter().any(|p| keep.is_source(p)) {
                item.state = State::Failed;
                item.detail = tb("來源與輸出是同一個檔案：不寫入");
                return;
            }
        }
        match collision {
            Collision::Skip => {
                item.state = State::Skipped;
                item.detail = tb("已有同名的檔案：略過");
                return;
            }
            Collision::Number => {
                path = number_free(&path, &|p| {
                    studio_export::output_paths(p, &outcome)
                        .iter()
                        .any(|x| x.exists())
                });
                renamed = true;
            }
            Collision::Replace => {}
        }
    }
    // 按了停止：正在轉的這一個不寫（紀錄也不寫），不留半個檔
    if cancel.load(Ordering::SeqCst) {
        item.state = State::Stopped;
        item.detail = tb("停止時正在轉換：未寫出");
        return;
    }
    // 輸出資料夾還沒有時建起來（只在工作目錄裡）；先寫紀錄再寫檔（dialogs §9.3）
    let policy = karastella_core::sandbox::Policy {
        config_dir: cfg.map(|c| c.path().to_path_buf()),
        broad_confirmed: true,
        ..karastella_core::sandbox::Policy::default()
    };
    if let Some(parent) = path.parent() {
        let made = karastella_core::sandbox::Sandbox::open(workdir, &policy)
            .and_then(|sb| sb.create_dir_all(parent));
        if let Err(e) = made {
            item.state = State::Failed;
            item.detail = crate::codes::code_text(e.code, &std::collections::BTreeMap::new());
            return;
        }
    }
    let mut notes = Vec::new();
    if renamed {
        notes.push(crate::tf(
            "Batch",
            "同名，加了編號：{0}",
            &[&path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()],
        ));
    }
    let losses = outcome.out.losses.len();
    if losses > 0 {
        notes.push(crate::tf(
            "Batch",
            "會失去：{0}。",
            &[&studio_export::lost_names(&outcome.out.losses)],
        ));
    }
    if let Some((done, kept)) = normalized {
        notes.push(crate::tn(
            "MetaBatch",
            "整理了 %n 處",
            i64::try_from(done).unwrap_or(i64::MAX),
        ));
        if kept > 0 {
            notes.push(crate::tn(
                "MetaBatch",
                "%n 行將捨棄時間，未變更",
                i64::try_from(kept).unwrap_or(i64::MAX),
            ));
        }
    }
    let recog = crate::studio_table::summary_text(&session);
    if opts.meta.is_none() && !recog.is_empty() {
        notes.push(recog);
    }
    // 批次整理另存的檔：這首記住的設定不照也不轉（dialogs §9.3）
    if opts.meta.is_none() && has_record(&session, cfg) {
        if opts.records {
            let err = studio_export::transfer_records(&session, cfg, &path, &outcome);
            notes.push(tb("已套用這首記住的設定。"));
            if !err.is_empty() {
                notes.push(err);
            }
        } else {
            notes.push(tb("有這首記住的設定（未套用）。"));
        }
    }
    match studio_export::write(workdir, cfg.map(ConfigDir::path), &path, &outcome) {
        Ok((written, _)) => {
            keep.written().extend(written.iter().cloned());
            item.outputs = written;
        }
        Err(e) => {
            item.state = State::Failed;
            item.detail = e;
            return;
        }
    }
    item.state = if losses > 0 {
        State::Lossy
    } else {
        State::Done
    };
    item.detail = if notes.is_empty() {
        crate::tf(
            "Batch",
            "→ {0}",
            &[&path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()],
        )
    } else {
        notes.join(" ")
    };
}

/// 複製結果（路徑、狀態、說明；一行一項、tab 分隔）。
#[must_use]
pub fn results_text(items: &[Item]) -> String {
    items
        .iter()
        .map(|i| format!("{}\t{}\t{}", i.path.display(), mark(i.state), i.detail))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 問一句（標題, 內容）→ 回答是。
/// 選完／問完再接著做（PC 上當場呼叫；Android 等畫面回來才呼叫；design/tablet-adaptation §9 A-3）。
pub type Then<T> = Box<dyn FnOnce(T)>;
/// 問一句（標題, 內容, 動作的按鈕, 回答後接著做：有沒有按那個動作）。
pub type Confirm = Rc<dyn Fn(&str, &str, &str, Then<bool>)>;
/// 選檔（選完接著做：選好的檔；取消時空的）。
pub type PickFiles = Rc<dyn Fn(Then<Vec<PathBuf>>)>;
/// 選資料夾（選完接著做；取消是 None）。
pub type PickFolder = Rc<dyn Fn(Then<Option<PathBuf>>)>;

/// 主視窗交給對話框的東西。
pub struct Host {
    /// 工作目錄（沒設好時 None）
    pub workdir: Rc<dyn Fn() -> Option<PathBuf>>,
    /// 程式的設定資料夾（沒有時 None）
    pub config_dir: Rc<dyn Fn() -> Option<PathBuf>>,
    /// 生效的設定（全域疊上目前專案的覆寫）
    pub settings: Rc<dyn Fn() -> Settings>,
    /// 新文件的預設格式（`output.format`；沒寫時 a2）
    pub default_format: Rc<dyn Fn() -> String>,
    /// 打點中（播放中；轉換暫停）
    pub tapping: Rc<dyn Fn() -> bool>,
    pub status: Rc<dyn Fn(&str)>,
    /// 問一句（回答後接著做）
    pub confirm: Confirm,
    /// 檔案對話框（選完接著做）
    pub pick_files: PickFiles,
    pub pick_folder: PickFolder,
}

/// 背景工作的控制：停止、暫停（打點中）、還可以做幾個（測試用）。
#[derive(Default)]
struct Control {
    cancel: AtomicBool,
    paused: AtomicBool,
    permits: AtomicUsize,
}

/// 背景工作送回來的。
enum Msg {
    /// 開始處理這個檔
    Started(PathBuf),
    /// 做完（偵測或轉換）
    Done(Box<Item>),
}

/// 一條背景工作（偵測或轉換）；做完時傳送端關掉。
struct Worker {
    rx: Receiver<Msg>,
    ctl: Arc<Control>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.ctl.cancel.store(true, Ordering::SeqCst);
    }
}

/// 開一條背景工作：照順序對每一個 `jobs` 做 `work`；暫停時等著、停止時不再做下一個。
fn spawn<J: Send + 'static>(
    jobs: Vec<(Item, J)>,
    permits: usize,
    work: impl Fn(&mut Item, J, &Control) + Send + 'static,
) -> Worker {
    let (tx, rx) = std::sync::mpsc::channel();
    let ctl = Arc::new(Control {
        permits: AtomicUsize::new(permits),
        ..Control::default()
    });
    let (c, tr) = (ctl.clone(), crate::tr_snapshot());
    std::thread::spawn(move || {
        crate::use_tr_snapshot(tr);
        for (mut item, job) in jobs {
            while c.paused.load(Ordering::SeqCst) || c.permits.load(Ordering::SeqCst) == 0 {
                if c.cancel.load(Ordering::SeqCst) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            if c.cancel.load(Ordering::SeqCst) || tx.send(Msg::Started(item.path.clone())).is_err()
            {
                return;
            }
            work(&mut item, job, &c);
            if c.permits.load(Ordering::SeqCst) != usize::MAX {
                c.permits.fetch_sub(1, Ordering::SeqCst);
            }
            if tx.send(Msg::Done(Box::new(item))).is_err() {
                return;
            }
        }
    });
    Worker { rx, ctl }
}

/// 清單的一列。
fn row_of(it: &Item, selected: bool) -> crate::BatchRow {
    crate::BatchRow {
        name: karastella_view::idle::file_label(&it.path).into(),
        tip: karastella_view::idle::visible_bidi(&it.path.to_string_lossy()).into(),
        icon: icon(it.state),
        state: if icon(it.state) != 0
            && matches!(it.state, State::Ready | State::Low | State::Unknown)
        {
            "".into()
        } else {
            mark(it.state).into()
        },
        detail: it.detail.clone().into(),
        selected,
    }
}

/// 一個檔整理之後會改什麼（一行一項）；開不了時是原因。
fn preview_text(
    item: &Item,
    settings: &Settings,
    dir: Option<&Path>,
    o: &NormalizeOptions,
) -> String {
    let cfg = dir.and_then(|d| ConfigDir::open(d, false).ok());
    match open(
        &item.path,
        settings,
        cfg.as_ref(),
        item.forced_encoding.as_deref(),
        false,
    ) {
        Err(e) => e,
        Ok(mut s) => match s.normalize_plan(o) {
            Ok(p) if !p.items.is_empty() => p
                .items
                .iter()
                .map(|i| item_text(i.what, &i.before, &i.after, i.lost_times))
                .collect::<Vec<_>>()
                .join("\n"),
            Ok(_) | Err(NormalizeRefusal::Unchanged) => tm("沒有需要整理之處"),
            Err(e) => format!("{e:?}"),
        },
    }
}

/// 批次轉換的對話框（主視窗開一個，關了再開沿用清單）。
pub struct Batch {
    host: Host,
    win: crate::StudioBatchDialog,
    items: RefCell<Vec<Item>>,
    /// 畫面上的列（順序同 `items`）
    rows: Rc<VecModel<crate::BatchRow>>,
    selected: RefCell<Vec<usize>>,
    running: Cell<bool>,
    stopping: Cell<bool>,
    total: Cell<usize>,
    done: Cell<usize>,
    /// 這次還沒轉完的來源
    waiting: RefCell<std::collections::HashSet<PathBuf>>,
    /// 下一次最多做幾個（只有測試會設）
    permits: Cell<usize>,
    /// 轉換的背景工作（執行中才有）
    job: RefCell<Option<Worker>>,
    /// 偵測的背景工作（每加入一次一條）
    detecting: RefCell<Vec<Worker>>,
    detecting_count: Cell<usize>,
    /// 正在背景列的資料夾
    listing: RefCell<Option<Later<Listed>>>,
    /// 第幾次預覽（背景算完時不是最新的就丟掉）
    preview_turn: Arc<std::sync::atomic::AtomicU64>,
    /// 收背景的結果（有工作時才跑）
    timer: slint::Timer,
    /// 批次整理曲目資訊（有時）：設定值
    meta: Option<Lookup>,
}

impl Batch {
    /// 建（畫面先不顯示；[`Batch::show`] 才出來）。
    pub fn new(host: Host) -> Result<Rc<Batch>, slint::PlatformError> {
        Batch::build(host, None)
    }

    /// 「工具 ▸ 批次整理曲目資訊…」：同一個對話框的整理模式（`lookup` 讀 `[metadata]` 的設定）。
    pub fn new_meta(host: Host, lookup: Lookup) -> Result<Rc<Batch>, slint::PlatformError> {
        Batch::build(host, Some(lookup))
    }

    fn build(host: Host, meta: Option<Lookup>) -> Result<Rc<Batch>, slint::PlatformError> {
        let win = crate::StudioBatchDialog::new()?;
        texts(&win);
        if let Some(lookup) = &meta {
            meta_texts(&win, lookup);
        }
        let list = studio_export::formats();
        let formats: Vec<slint::SharedString> =
            list.iter().map(|(_, n, _)| n.as_str().into()).collect();
        win.set_formats(ModelRc::new(VecModel::from(formats)));
        let fmt = (host.default_format)();
        win.set_format_index(
            i32::try_from(list.iter().position(|(id, ..)| *id == fmt).unwrap_or(0)).unwrap_or(0),
        );
        let b = Rc::new(Batch {
            host,
            win,
            items: RefCell::default(),
            rows: Rc::default(),
            selected: RefCell::default(),
            running: Cell::new(false),
            stopping: Cell::new(false),
            total: Cell::new(0),
            done: Cell::new(0),
            waiting: RefCell::default(),
            permits: Cell::new(usize::MAX),
            job: RefCell::default(),
            detecting: RefCell::default(),
            detecting_count: Cell::new(0),
            listing: RefCell::default(),
            preview_turn: Arc::default(),
            timer: slint::Timer::default(),
            meta,
        });
        b.win.set_rows(ModelRc::from(b.rows.clone()));
        macro_rules! on {
            ($cb:ident, |$p:ident $(, $a:ident)*| $body:expr) => {{
                let w = Rc::downgrade(&b);
                b.win.$cb(move |$($a),*| {
                    if let Some($p) = w.upgrade() {
                        $body;
                    }
                });
            }};
        }
        on!(on_add_files, |p| p.add_files());
        on!(on_add_folder, |p| p.add_folder());
        on!(on_row_clicked, |p, i, shift, ctrl| p
            .click_row(i, shift, ctrl));
        on!(on_start_or_stop, |p| p.start_or_stop());
        on!(on_close_clicked, |p| p.close());
        // Esc：執行中＝停止（先確認），否則關閉
        on!(on_escape, |p| if p.stop_listing() {
        } else if p.running.get() {
            p.request_stop()
        } else {
            p.close();
        });
        on!(on_remove, |p| p.remove_selected());
        on!(on_retry, |p| p.retry_selected());
        on!(on_set_encoding, |p, i| p.set_encoding(i));
        on!(on_open_source, |p| p.open_folder(false));
        on!(on_open_output, |p| p.open_folder(true));
        on!(on_copy, |p| p.copy());
        on!(on_meta_changed, |p| p.preview());
        let w = Rc::downgrade(&b);
        // 執行中：先問，答完由 close 自己收起來
        crate::window_stack::on_close(&b.win, move || {
            if let Some(p) = w.upgrade()
                && p.running.get()
            {
                p.close();
                return slint::CloseRequestResponse::KeepWindowShown;
            }
            if let Some(p) = w.upgrade() {
                p.stop_listing();
            }
            slint::CloseRequestResponse::HideWindow
        });
        b.fill();
        Ok(b)
    }

    #[must_use]
    pub fn window(&self) -> &crate::StudioBatchDialog {
        &self.win
    }

    pub fn show(&self) {
        let _ = crate::window_stack::show(&self.win);
    }

    #[must_use]
    pub fn running(&self) -> bool {
        self.running.get()
    }

    // ------------------------------------------------------------------ 來源

    pub fn add_files(self: &Rc<Self>) {
        let w = Rc::downgrade(self);
        (self.host.pick_files)(Box::new(move |picked| {
            if let Some(p) = w.upgrade()
                && !picked.is_empty()
            {
                p.add_paths(&picked);
            }
        }));
    }

    pub fn add_folder(self: &Rc<Self>) {
        let w = Rc::downgrade(self);
        (self.host.pick_folder)(Box::new(move |folder| {
            if let (Some(p), Some(folder)) = (w.upgrade(), folder) {
                p.add_folder_path(&folder);
            }
        }));
    }

    /// 加入一個資料夾裡的歌詞檔（含子資料夾照勾選）。
    pub fn add_folder_path(self: &Rc<Self>, folder: &Path) {
        match list_folder(folder, &exts(), self.win.get_subfolders()) {
            Start::Done(r) => self.listed(r),
            Start::Later(l) => {
                *self.listing.borrow_mut() = Some(l);
                self.win.set_status(tb("正在列出資料夾…").into());
                self.update();
                self.watch();
            }
        }
    }

    /// 資料夾列好了：加進清單。
    fn listed(self: &Rc<Self>, r: Listed) {
        match r {
            Ok(l) => {
                let text = if l.skipped > 0 {
                    crate::tf(
                        "Batch",
                        "有 {0} 個子資料夾無法讀取，已略過。",
                        &[&l.skipped.to_string()],
                    )
                } else {
                    String::new()
                };
                self.win.set_status(text.into());
                self.add_paths(&l.files);
            }
            Err(e) => self
                .win
                .set_status(crate::tf("Batch", "無法讀取這個資料夾：{0}", &[&e]).into()),
        }
        self.update();
    }

    /// 停止背景列資料夾（什麼都不加）；沒有在列時回 false。
    fn stop_listing(&self) -> bool {
        if self.listing.take().is_none() {
            return false;
        }
        self.win.set_status(tb("已停止加入資料夾。").into());
        self.update();
        true
    }

    /// 加入檔案（同一個檔不重複加）。
    /// 先全部列出來，格式與編碼在背景偵測，不卡住畫面。
    pub fn add_paths(self: &Rc<Self>, paths: &[PathBuf]) {
        let mut fresh = Vec::new();
        {
            let mut items = self.items.borrow_mut();
            let mut known: std::collections::BTreeSet<String> = items
                .iter()
                .map(|i| i.path.to_string_lossy().to_lowercase())
                .collect();
            for p in paths {
                let key = p.to_string_lossy().to_lowercase();
                if known.contains(&key) {
                    continue;
                }
                known.insert(key);
                let mut item = Item::new(p.clone());
                item.state = State::Detecting;
                item.detail = tb("正在偵測…");
                fresh.push((item.clone(), ()));
                items.push(item);
            }
        }
        if !fresh.is_empty() {
            let settings = (self.host.settings)();
            self.detecting
                .borrow_mut()
                .push(spawn(fresh, usize::MAX, move |item, (), _| {
                    item.state = State::Ready;
                    item.detail = String::new();
                    detect(item, &settings);
                }));
            self.detecting_count.set(self.detecting.borrow().len());
            self.watch();
        }
        self.fill();
    }

    // ------------------------------------------------------------------ 清單

    /// 整張清單重畫（加入、移除、選取變了）。
    fn fill(&self) {
        let selected = self.selected.borrow();
        self.rows.set_vec(
            self.items
                .borrow()
                .iter()
                .enumerate()
                .map(|(i, it)| row_of(it, selected.contains(&i)))
                .collect::<Vec<_>>(),
        );
        drop(selected);
        self.update();
    }

    /// 背景做完的寫回清單，只重畫那幾列（一次加入上千個檔時，每次都整張重畫會卡）。
    fn store(&self, done: Vec<Item>) {
        use slint::Model;
        if done.is_empty() {
            return;
        }
        {
            let selected = self.selected.borrow();
            let mut items = self.items.borrow_mut();
            let at: std::collections::HashMap<PathBuf, usize> = items
                .iter()
                .enumerate()
                .map(|(i, it)| (it.path.clone(), i))
                .collect();
            for it in done {
                // 偵測時可能已經從清單移除了
                if let Some(&i) = at.get(&it.path) {
                    self.rows
                        .set_row_data(i, row_of(&it, selected.contains(&i)));
                    items[i] = it;
                }
            }
        }
        self.update();
    }

    fn click_row(&self, i: i32, shift: bool, ctrl: bool) {
        let Ok(i) = usize::try_from(i) else { return };
        if i >= self.items.borrow().len() {
            return;
        }
        {
            let mut sel = self.selected.borrow_mut();
            if ctrl {
                if let Some(k) = sel.iter().position(|&x| x == i) {
                    sel.remove(k);
                } else {
                    sel.push(i);
                }
            } else if shift && let Some(&anchor) = sel.first() {
                let (a, z) = (anchor.min(i), anchor.max(i));
                *sel = std::iter::once(anchor)
                    .chain((a..=z).filter(|&x| x != anchor))
                    .collect();
            } else {
                *sel = vec![i];
            }
        }
        self.fill();
        self.preview();
    }

    /// 選取（測試與鍵盤用）：第 `i` 列單選。
    pub fn select(&self, i: usize) {
        self.click_row(i32::try_from(i).unwrap_or(-1), false, false);
    }

    fn selected_items(&self) -> Vec<usize> {
        let mut s = self.selected.borrow().clone();
        s.sort_unstable();
        s.dedup();
        let n = self.items.borrow().len();
        s.retain(|&i| i < n);
        s
    }

    pub fn remove_selected(&self) {
        if self.running.get() {
            return;
        }
        let sel = self.selected_items();
        {
            let mut items = self.items.borrow_mut();
            for &i in sel.iter().rev() {
                items.remove(i);
            }
        }
        self.selected.borrow_mut().clear();
        self.fill();
    }

    pub fn retry_selected(self: &Rc<Self>) {
        if self.running.get() {
            return;
        }
        let settings = (self.host.settings)();
        let retry: Vec<usize> = self
            .selected_items()
            .into_iter()
            .filter(|&i| self.items.borrow()[i].state == State::Failed)
            .collect();
        for &i in &retry {
            detect(&mut self.items.borrow_mut()[i], &settings);
        }
        self.fill();
        self.start_with(Some(&retry));
    }

    /// 逐檔指定編碼（[`ENCODINGS`] 的第 `i` 個）。
    pub fn set_encoding(&self, i: i32) {
        let sel = self.selected_items();
        let (Some(&k), Some(enc)) = (
            sel.first(),
            usize::try_from(i).ok().and_then(|i| ENCODINGS.get(i)),
        ) else {
            return;
        };
        if sel.len() != 1 || self.running.get() {
            return;
        }
        {
            let mut items = self.items.borrow_mut();
            let item = &mut items[k];
            if item.format.is_none() {
                return;
            }
            item.forced_encoding = Some((*enc).to_string());
            item.state = State::Ready;
            item.detail = crate::tf("Batch", "指定的編碼：{0}", &[enc]);
        }
        self.fill();
    }

    fn open_folder(&self, output: bool) {
        let sel = self.selected_items();
        let [k] = sel[..] else { return };
        let items = self.items.borrow();
        let item = &items[k];
        let folder = if output {
            item.outputs.first().and_then(|p| p.parent())
        } else {
            item.path.parent()
        };
        if let Some(f) = folder {
            let _ = crate::shell::open_folder(f);
        }
    }

    /// 複製結果到剪貼簿。
    pub fn copy(&self) {
        let text = results_text(&self.items.borrow());
        let _ = crate::shell::set_clipboard_text(&text);
    }

    // ------------------------------------------------------------------ 執行

    fn options(&self) -> Options {
        let w = &self.win;
        let pick = |i: i32| usize::try_from(i).ok();
        let format = pick(w.get_format_index())
            .and_then(|i| studio_export::formats().into_iter().nth(i))
            .map_or_else(|| "a2".to_string(), |(id, ..)| id);
        let choice = Choice {
            // 第 0 項是「照原檔與設定」
            encoding: pick(w.get_encoding_index())
                .and_then(|i| i.checked_sub(1))
                .and_then(|i| ENCODINGS.get(i))
                .map(|e| (*e).to_string()),
            bom: match w.get_bom_index() {
                1 => Some(true),
                2 => Some(false),
                _ => None,
            },
            newline: pick(w.get_newline_index())
                .and_then(|i| i.checked_sub(1))
                .and_then(|i| NEWLINES.get(i))
                .map(|(k, _)| (*k).to_string()),
            ..Choice::default()
        };
        Options {
            format,
            choice,
            records: w.get_records(),
            collision: pick(w.get_collision_index())
                .and_then(|i| COLLISIONS.get(i))
                .copied()
                .unwrap_or(Collision::Number),
            meta: self.meta.as_ref().map(|l| self.meta_options(l)),
        }
    }

    /// 整理的選項（畫面上的冒號、大小寫、兩個勾選＋設定裡的標籤頭寫法、分隔符）。
    fn meta_options(&self, lookup: &Lookup) -> NormalizeOptions {
        use karastella_core::edit::session::{Colon, TitleCase};
        use karastella_core::settings::Value;
        let w = &self.win;
        let s = |path: &[&str]| match lookup(path) {
            Some(Value::Str(v)) if !v.is_empty() => Some(v),
            _ => None,
        };
        let artists = w.get_artists();
        let separators = if artists {
            match lookup(&["metadata", "artist_separators"]) {
                Some(Value::List(v)) => v
                    .into_iter()
                    .filter_map(|x| if let Value::Str(s) = x { Some(s) } else { None })
                    .collect(),
                // 設定檔沒寫時用預設值（只看全域，不疊目前專案）
                _ => karastella_core::formats::read::DEFAULT_ARTIST_SEPARATORS
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect(),
            }
        } else {
            Vec::new()
        };
        NormalizeOptions {
            colon: match w.get_colon_index() {
                1 => Colon::Halfwidth,
                2 => Colon::Keep,
                _ => Colon::Fullwidth,
            },
            title_case: match w.get_case_index() {
                1 => TitleCase::AsDisplay,
                2 => TitleCase::Lower,
                3 => TitleCase::Title,
                _ => TitleCase::Keep,
            },
            label_profile: w
                .get_labels()
                .then(|| s(&["metadata", "credit_label_profile"]).unwrap_or_else(|| "ja".into())),
            artist_separators: separators,
            artist_join: if artists {
                s(&["metadata", "artist_join_separator"]).unwrap_or_else(|| "、".into())
            } else {
                String::new()
            },
        }
    }

    /// 選一個檔時預覽會改什麼（整理模式）：開檔與試算在背景做，換了選取或選項時較早的那一次丟掉。
    pub fn preview(&self) {
        if self.meta.is_none() {
            return;
        }
        let turn = self.preview_turn.fetch_add(1, Ordering::SeqCst) + 1;
        let Some((item, settings, dir, o)) = self.preview_input() else {
            self.win.set_preview("".into());
            return;
        };
        let (now, win, tr) = (
            self.preview_turn.clone(),
            self.win.as_weak(),
            crate::tr_snapshot(),
        );
        std::thread::spawn(move || {
            crate::use_tr_snapshot(tr);
            let text = preview_text(&item, &settings, dir.as_deref(), &o);
            let _ = win.upgrade_in_event_loop(move |w| {
                if now.load(Ordering::SeqCst) == turn {
                    w.set_preview(text.into());
                }
            });
        });
    }

    /// 預覽要用的東西：只選一個、而且認得格式的檔才有。
    fn preview_input(&self) -> Option<(Item, Settings, Option<PathBuf>, NormalizeOptions)> {
        let lookup = self.meta.as_ref()?;
        let [k] = self.selected_items()[..] else {
            return None;
        };
        let item = self.items.borrow()[k].clone();
        item.format.as_ref()?;
        Some((
            item,
            (self.host.settings)(),
            (self.host.config_dir)(),
            self.meta_options(lookup),
        ))
    }

    fn runnable(&self, only: Option<&[usize]>) -> Vec<usize> {
        let items = self.items.borrow();
        (0..items.len())
            .filter(|i| only.is_none_or(|o| o.contains(i)))
            .filter(|&i| items[i].format.is_some() && items[i].state != State::Unknown)
            .collect()
    }

    pub fn start_or_stop(self: &Rc<Self>) {
        if self.stop_listing() {
            return;
        }
        if self.running.get() {
            self.request_stop();
        } else {
            self.start_with(None);
        }
    }

    /// 開始（`only`：只轉這幾項，重試用）。
    pub fn start_with(self: &Rc<Self>, only: Option<&[usize]>) {
        if self.running.get() {
            return;
        }
        let todo = self.runnable(only);
        if todo.is_empty() {
            self.win.set_status(tb("沒有可轉換的檔案。").into());
            return;
        }
        let out = (self.host.workdir)().and_then(|wd| out_dir(&wd, &self.win.get_folder()));
        let Some(out) = out else {
            self.win.set_status(
                tb("請先設定工作目錄（「檔案 ▸ 工作目錄 ▸ 變更…」），輸出位置必須位於工作目錄內。")
                    .into(),
            );
            return;
        };
        let opts = self.options();
        let ext = studio_export::ext_of(&opts.format);
        let meta = opts.meta.is_some();
        let names = {
            let items = self.items.borrow();
            let refs: Vec<&Item> = todo.iter().map(|&i| &items[i]).collect();
            // 整理模式：檔名與格式照原檔
            plan(&refs, &out, &|it: &Item| {
                if meta {
                    it.path
                        .extension()
                        .map_or_else(|| "txt".to_string(), |e| e.to_string_lossy().into_owned())
                } else {
                    ext.clone()
                }
            })
        };
        // 輸出位置已經有同名的檔：先問要不要取代，答「是」才開始（問完再接著做）
        let existing = if opts.collision == Collision::Replace {
            names.iter().filter(|(p, _)| p.exists()).count()
        } else {
            0
        };
        let w = Rc::downgrade(self);
        let go = move |yes: bool| {
            if let Some(p) = w.upgrade()
                && yes
            {
                p.begin(todo, names, opts);
            }
        };
        if existing > 0 {
            (self.host.confirm)(
                &tb("取代檔案"),
                &crate::tf(
                    "Batch",
                    "輸出位置已有 {0} 個同名的檔案。要取代嗎？",
                    &[&existing.to_string()],
                ),
                &tb("取代(&R)"),
                Box::new(go),
            );
        } else {
            go(true);
        }
    }

    /// 開始轉換（要不要取代已經問過）。
    fn begin(self: &Rc<Self>, todo: Vec<usize>, names: Vec<(PathBuf, bool)>, opts: Options) {
        if self.running.get() {
            return;
        }
        let Some(workdir) = (self.host.workdir)() else {
            return;
        };
        let jobs: Vec<(Item, (PathBuf, bool))> = {
            let items = self.items.borrow();
            todo.into_iter()
                .zip(names)
                .map(|(i, n)| (items[i].clone(), n))
                .collect()
        };
        self.total.set(jobs.len());
        *self.waiting.borrow_mut() = jobs.iter().map(|(it, _)| it.path.clone()).collect();
        let settings = (self.host.settings)();
        let config = (self.host.config_dir)();
        let keep = Keep::new(self.items.borrow().iter().map(|i| i.path.clone()).collect());
        *self.job.borrow_mut() = Some(spawn(
            jobs,
            self.permits.replace(usize::MAX),
            move |item, (target, renamed), ctl| {
                let cfg = config
                    .as_deref()
                    .and_then(|d| ConfigDir::open(d, false).ok());
                convert(
                    item,
                    &target,
                    renamed,
                    &opts,
                    &Place {
                        settings: &settings,
                        workdir: &workdir,
                        cfg: cfg.as_ref(),
                        cancel: &ctl.cancel,
                        keep: &keep,
                    },
                );
            },
        ));
        self.running.set(true);
        self.stopping.set(false);
        self.done.set(0);
        self.win
            .set_progress_max(i32::try_from(self.total.get()).unwrap_or(i32::MAX));
        self.win.set_progress(0);
        self.update();
        self.watch();
    }

    /// 有背景工作時定時收結果。
    fn watch(self: &Rc<Self>) {
        if self.timer.running() {
            return;
        }
        let w = Rc::downgrade(self);
        self.timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(POLL_MS),
            move || {
                if let Some(p) = w.upgrade() {
                    p.poll();
                }
            },
        );
    }

    /// 收背景工作的結果；都做完就停掉計時器。清單一次收完才重畫一次。
    pub fn poll(self: &Rc<Self>) {
        let listed = self.listing.borrow().as_ref().and_then(Later::take);
        if let Some(r) = listed {
            *self.listing.borrow_mut() = None;
            self.listed(r.unwrap_or_else(|| Ok(TreeList::default())));
        }
        let mut done = Vec::new();
        // 偵測
        let mut alive = Vec::new();
        for w in self.detecting.take() {
            loop {
                match w.rx.try_recv() {
                    Ok(m) => done.extend(self.apply(m, false)),
                    Err(TryRecvError::Empty) => {
                        alive.push(w);
                        break;
                    }
                    Err(TryRecvError::Disconnected) => break,
                }
            }
        }
        let detected = alive.len() != self.detecting_count.replace(alive.len());
        *self.detecting.borrow_mut() = alive;
        // 轉換：打點中暫停
        let mut ended = false;
        if self.running.get() {
            let tapping = (self.host.tapping)();
            let job = self.job.borrow();
            if let Some(w) = job.as_ref() {
                let was = w.ctl.paused.swap(tapping, Ordering::SeqCst);
                if tapping && !was {
                    let text = tb("批次轉換暫停：打點中，離開打點中才繼續。");
                    self.win.set_status(text.clone().into());
                    (self.host.status)(&text);
                }
                loop {
                    match w.rx.try_recv() {
                        Ok(m) => done.extend(self.apply(m, true)),
                        Err(TryRecvError::Empty) => break,
                        Err(TryRecvError::Disconnected) => {
                            ended = true;
                            break;
                        }
                    }
                }
            }
        }
        self.store(done);
        if ended {
            self.finish();
        } else if detected {
            // 偵測都做完了：可以開始
            self.update();
        }
        if !self.running.get()
            && self.detecting.borrow().is_empty()
            && self.listing.borrow().is_none()
        {
            self.timer.stop();
        }
    }

    /// 收一則結果：寫狀態列、算進度；做完的那一項回給呼叫端寫進清單。`converting`＝轉換的。
    fn apply(&self, m: Msg, converting: bool) -> Option<Item> {
        match m {
            Msg::Started(path) => {
                if converting {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let text = crate::tf(
                        "Batch",
                        "{0}／{1}　目前：{2}",
                        &[
                            &(self.done.get() + 1).to_string(),
                            &self.total.get().to_string(),
                            &name,
                        ],
                    );
                    self.win.set_status(text.clone().into());
                    (self.host.status)(&(tb("批次轉換 ") + &text));
                }
                None
            }
            Msg::Done(item) => {
                if converting {
                    self.waiting.borrow_mut().remove(&item.path);
                    if item.state != State::Stopped {
                        self.done.set(self.done.get() + 1);
                    }
                    self.win
                        .set_progress(i32::try_from(self.done.get()).unwrap_or(i32::MAX));
                }
                Some(*item)
            }
        }
    }

    /// 執行中按停止或 Esc：先確認。
    pub fn request_stop(self: &Rc<Self>) {
        if !self.running.get() || self.stopping.get() {
            return;
        }
        let w = Rc::downgrade(self);
        (self.host.confirm)(
            &tb("停止批次轉換"),
            &tb("要停止嗎？正在轉換的檔案將會捨棄，已完成的檔案會保留。"),
            &tb("停止(&S)"),
            Box::new(move |yes| {
                if let Some(p) = w.upgrade()
                    && yes
                {
                    p.ask_to_stop();
                }
            }),
        );
    }

    /// 停止（不問、不等）：不再做下一個；正在轉的那一個收尾之後由 [`Batch::poll`] 收，畫面照常能用（外掛的格式一個檔可能要幾秒）。
    fn ask_to_stop(&self) {
        if !self.running.get() {
            return;
        }
        self.stopping.set(true);
        if let Some(w) = self.job.borrow().as_ref() {
            w.ctl.cancel.store(true, Ordering::SeqCst);
        }
    }

    /// 停止並等正在轉的那一個收尾（結束程式前）：已轉完的保留，其餘標「未處理」；正在轉的那一個不寫出。
    pub fn stop(&self) {
        if !self.running.get() {
            return;
        }
        self.stopping.set(true);
        let worker = self.job.borrow_mut().take();
        if let Some(w) = worker {
            w.ctl.cancel.store(true, Ordering::SeqCst);
            // 等正在轉的那一個收尾（它不會再寫檔；一個檔最多一下子），結果才數得對
            let mut done = Vec::new();
            while let Ok(m) = w.rx.recv() {
                done.extend(self.apply(m, true));
            }
            self.store(done);
        }
        self.finish();
    }

    fn finish(&self) {
        *self.job.borrow_mut() = None;
        if self.stopping.get() {
            let waiting = self.waiting.take();
            for it in self.items.borrow_mut().iter_mut() {
                if waiting.contains(&it.path) {
                    it.state = State::Stopped;
                    it.detail = String::new();
                }
            }
        }
        self.waiting.take();
        self.running.set(false);
        let items = self.items.borrow();
        let count =
            |f: &dyn Fn(State) -> bool| items.iter().filter(|i| f(i.state)).count().to_string();
        let text = if self.stopping.get() {
            crate::tf(
                "Batch",
                "已停止：已完成 {0} 個、未處理 {1} 個。",
                &[
                    &self.done.get().to_string(),
                    &count(&|s| s == State::Stopped),
                ],
            )
        } else {
            crate::tf(
                "Batch",
                "結果：成功 {0}（其中有損 {1}）、失敗 {2}。",
                &[
                    &count(&|s| matches!(s, State::Done | State::Lossy)),
                    &count(&|s| s == State::Lossy),
                    &count(&|s| s == State::Failed),
                ],
            )
        };
        drop(items);
        self.stopping.set(false);
        self.win.set_status(text.clone().into());
        (self.host.status)(&(tb("批次轉換 ") + &text));
        self.fill();
    }

    fn update(&self) {
        // 背景列資料夾時和執行中一樣：先不能改，「開始」是「停止」
        let listing = self.listing.borrow().is_some();
        self.win.set_listing(listing);
        let running = self.running.get() || listing;
        let sel = self.selected_items();
        let items = self.items.borrow();
        let w = &self.win;
        w.set_running(running);
        w.set_can_start(
            running
                || (self.detecting.borrow().is_empty()
                    && items
                        .iter()
                        .any(|i| i.format.is_some() && i.state != State::Unknown)),
        );
        w.set_can_remove(!sel.is_empty() && !running);
        w.set_can_retry(!running && sel.iter().any(|&i| items[i].state == State::Failed));
        w.set_can_encoding(!running && sel.len() == 1 && items[sel[0]].format.is_some());
        w.set_can_open_source(sel.len() == 1);
        w.set_can_open_output(sel.len() == 1 && !items[sel[0]].outputs.is_empty());
        w.set_can_copy(!items.is_empty());
        let enc = sel
            .first()
            .and_then(|&i| {
                items[i]
                    .forced_encoding
                    .clone()
                    .or_else(|| items[i].encoding.clone())
            })
            .and_then(|e| ENCODINGS.iter().position(|x| *x == e))
            .unwrap_or(0);
        w.set_pick_encoding_index(i32::try_from(enc).unwrap_or(0));
    }

    /// 關閉：執行中先確認，確認了才停下關掉（問完再接著做）。
    pub fn close(self: &Rc<Self>) {
        self.stop_listing();
        if !self.running.get() || self.stopping.get() {
            let _ = crate::window_stack::hide(&self.win);
            return;
        }
        let w = Rc::downgrade(self);
        (self.host.confirm)(
            &tb("停止批次轉換"),
            &tb("批次轉換仍在執行中。要停止並關閉嗎？"),
            &tb("停止(&S)"),
            Box::new(move |yes| {
                if let Some(p) = w.upgrade()
                    && yes
                {
                    p.ask_to_stop();
                    let _ = crate::window_stack::hide(&p.win);
                }
            }),
        );
    }

    /// 結束程式前：還在執行就先確認（dialogs §9.1）；可以結束才呼叫 `go`。
    pub fn confirm_quit(self: &Rc<Self>, go: Then<()>) {
        if !self.running.get() {
            go(());
            return;
        }
        let w = Rc::downgrade(self);
        (self.host.confirm)(
            &tb("停止批次轉換"),
            &tb("批次轉換仍在執行中。要停止並結束嗎？"),
            &tb("停止(&S)"),
            Box::new(move |yes| {
                if let Some(p) = w.upgrade()
                    && yes
                {
                    p.stop();
                    go(());
                }
            }),
        );
    }

    /// 清單的內容（測試用）。
    #[must_use]
    pub fn items(&self) -> Vec<Item> {
        self.items.borrow().clone()
    }

    /// 測試用的指令（studio --command batch.*；Qt 版的畫面測試照同一條路）：
    /// `batch.add:<路徑>`（檔或資料夾）、`batch.subfolders:on|off`、`batch.folder:<名稱>`、`batch.format:<格式 id>`、
    /// `batch.collision:number|skip|replace`、`batch.records:on|off`、`batch.row:<i>`、`batch.encoding:<編碼>`、
    /// 整理模式另有 `batch.colon:fullwidth|halfwidth|keep`、`batch.case:keep|as_display|lower|title`、`batch.labels:on|off`、
    /// `batch.artists:on|off`、`batch.preview`（印出預覽）；掛鉤用 `batchMeta.*`（換成 `batch.*` 走同一套）。
    /// `batch.start`（同步做完）、`batch.stopAfter:<n>`（做 n 個就停）、`batch.remove`、`batch.retry`、`batch.dump`、`batch.copy`。
    pub fn test_command(self: &Rc<Self>, cmd: &str) {
        // 整理模式的掛鉤是 batchMeta.*：同一套指令
        let owned = cmd.strip_prefix("batchMeta.").map(|r| format!("batch.{r}"));
        let cmd = owned.as_deref().unwrap_or(cmd);
        let w = &self.win;
        let on = |v: &str| v == "on";
        if let Some(p) = cmd.strip_prefix("batch.add:") {
            let p = PathBuf::from(p);
            if p.is_dir() {
                self.add_folder_path(&p);
            } else {
                self.add_paths(&[p]);
            }
            // 掛鉤一條接一條跑：等偵測做完
            while !self.detecting.borrow().is_empty() {
                std::thread::sleep(std::time::Duration::from_millis(5));
                self.poll();
            }
        } else if let Some(p) = cmd.strip_prefix("batch.addNoWait:") {
            // 加入本身花多久（畫面停住的時間）；之後在背景偵測，計時器收結果
            let t0 = std::time::Instant::now();
            self.add_folder_path(Path::new(p));
            println!(
                "測試：批次 加入花了 {} ms、還在偵測 {}、能開始 {}",
                t0.elapsed().as_millis(),
                self.items
                    .borrow()
                    .iter()
                    .filter(|i| i.state == State::Detecting)
                    .count(),
                w.get_can_start()
            );
            // 之後每 0.5 秒看一次，偵測完就印（事件迴圈照常轉才印得出來）
            let me = Rc::downgrade(self);
            let watch = Rc::new(slint::Timer::default());
            let keep = watch.clone();
            watch.start(
                slint::TimerMode::Repeated,
                std::time::Duration::from_millis(500),
                move || {
                    let Some(p) = me.upgrade() else { return };
                    if p.detecting.borrow().is_empty() {
                        keep.stop();
                        println!(
                            "測試：批次 偵測完 {} ms、共 {}、可以轉 {}、能開始 {}",
                            t0.elapsed().as_millis(),
                            p.items.borrow().len(),
                            p.items
                                .borrow()
                                .iter()
                                .filter(|i| i.state == State::Ready)
                                .count(),
                            p.win.get_can_start()
                        );
                    }
                },
            );
        } else if let Some(v) = cmd.strip_prefix("batch.subfolders:") {
            w.set_subfolders(on(v));
        } else if let Some(v) = cmd.strip_prefix("batch.folder:") {
            w.set_folder(v.into());
        } else if let Some(v) = cmd.strip_prefix("batch.format:") {
            if let Some(i) = studio_export::formats().iter().position(|(id, ..)| id == v) {
                w.set_format_index(i32::try_from(i).unwrap_or(0));
            }
        } else if let Some(v) = cmd.strip_prefix("batch.collision:") {
            let i = ["number", "skip", "replace"]
                .iter()
                .position(|x| *x == v)
                .unwrap_or(0);
            w.set_collision_index(i32::try_from(i).unwrap_or(0));
        } else if let Some(v) = cmd.strip_prefix("batch.records:") {
            w.set_records(on(v));
        } else if let Some(v) = cmd.strip_prefix("batch.row:") {
            if let Ok(i) = v.parse() {
                self.select(i);
            }
        } else if let Some(v) = cmd.strip_prefix("batch.encoding:") {
            if let Some(i) = ENCODINGS.iter().position(|x| *x == v) {
                self.set_encoding(i32::try_from(i).unwrap_or(0));
            }
        } else if cmd == "batch.startNoWait" {
            // 照按「開始」：計時器收結果
            self.start_with(None);
        } else if cmd == "batch.start" || cmd.starts_with("batch.stopAfter:") {
            let stop_after: Option<usize> = cmd
                .strip_prefix("batch.stopAfter:")
                .and_then(|v| v.parse().ok());
            self.permits.set(stop_after.unwrap_or(usize::MAX));
            self.start_with(None);
            while self.running.get() {
                if stop_after.is_some_and(|n| self.done.get() >= n) {
                    self.stop();
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
                self.poll();
            }
        } else if cmd == "batch.remove" {
            self.remove_selected();
        } else if cmd == "batch.retry" {
            self.retry_selected();
            while self.running.get() {
                std::thread::sleep(std::time::Duration::from_millis(5));
                self.poll();
            }
        } else if let Some(v) = cmd.strip_prefix("batch.colon:") {
            let i = COLONS.iter().position(|(k, _)| *k == v).unwrap_or(0);
            w.set_colon_index(i32::try_from(i).unwrap_or(0));
        } else if let Some(v) = cmd.strip_prefix("batch.case:") {
            let i = CASES.iter().position(|(k, _)| *k == v).unwrap_or(0);
            w.set_case_index(i32::try_from(i).unwrap_or(0));
        } else if let Some(v) = cmd.strip_prefix("batch.labels:") {
            w.set_labels(on(v));
        } else if let Some(v) = cmd.strip_prefix("batch.artists:") {
            w.set_artists(on(v));
        } else if cmd == "batch.preview" {
            // 當場算完再印（畫面上是背景算；算法是同一個 preview_text）
            let text = self
                .preview_input()
                .map(|(item, settings, dir, o)| preview_text(&item, &settings, dir.as_deref(), &o))
                .unwrap_or_default();
            println!("批次：預覽「{}」", text.replace('\n', "⏎"));
        } else if cmd == "batch.copy" {
            println!(
                "批次：複製「{}」",
                results_text(&self.items.borrow()).replace('\n', "⏎")
            );
        } else if cmd == "batch.dump" {
            for i in self.items.borrow().iter() {
                let outs: Vec<String> = i
                    .outputs
                    .iter()
                    .map(|p| {
                        p.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    })
                    .collect();
                println!(
                    "測試：批次 {}｜{:?}｜{}｜{}",
                    i.name(),
                    i.state,
                    i.detail,
                    outs.join("、")
                );
            }
            println!("測試：批次 狀態「{}」", w.get_status());
        }
    }
}

/// 對話框上固定的字（三語；Qt 版 batch.py 同一批句子）。
fn texts(w: &crate::StudioBatchDialog) {
    let p = crate::plain;
    let s = |x: &str| slint::SharedString::from(p(&tb(x)));
    // 助記符留著：按鈕與勾選框（set_*_text）Alt＋字母按下去；帶字母的欄位標籤（set_*_label）Alt＋字母把焦點移到欄位（FormRow 的 KBuddy，PV-502）
    let k = |x: &str| slint::SharedString::from(tb(x));
    let list = |v: Vec<String>| {
        ModelRc::new(VecModel::from(
            v.into_iter()
                .map(slint::SharedString::from)
                .collect::<Vec<_>>(),
        ))
    };
    w.set_window_title(tb("批次轉換").into());
    w.set_source_label(s("來源（唯讀讀取）："));
    w.set_add_files_text(k("加入檔案…(&F)"));
    w.set_add_folder_text(k("加入資料夾…(&D)"));
    w.set_subfolders_text(k("含子資料夾(&U)"));
    w.set_headers(list(vec![tb("檔案"), tb("狀態"), tb("說明")]));
    w.set_format_label(k("輸出格式(&M)："));
    w.set_encoding_label(k("編碼(&E)："));
    w.set_encodings(list(
        std::iter::once(tb("依原檔與設定"))
            .chain(ENCODINGS.iter().map(|e| (*e).to_string()))
            .collect(),
    ));
    w.set_boms(list(vec![
        tb("BOM：依原檔與設定"),
        tb("加 BOM"),
        tb("不加 BOM"),
    ]));
    w.set_newlines(list(
        std::iter::once(tb("換行：依原檔與設定"))
            .chain(NEWLINES.iter().map(|(_, l)| (*l).to_string()))
            .collect(),
    ));
    w.set_folder_label(k("輸出位置(&O)：工作目錄／"));
    w.set_folder(tb("批次輸出").into());
    w.set_collision_label(k("檔名相同時(&N)："));
    w.set_collisions(list(vec![tb("加上編號另存"), tb("略過"), tb("取代")]));
    w.set_records_text(k(
        "使用這首記住的設定(&R)（各檔分別套用；預設不勾選，以確保結果可重現）",
    ));
    w.set_remove_text(k("移除(&R)"));
    w.set_retry_text(k("重試(&T)"));
    w.set_encoding_button_text(k("指定編碼…(&E)"));
    w.set_pick_encodings(list(ENCODINGS.iter().map(|e| (*e).to_string()).collect()));
    w.set_open_source_text(k("開啟來源所在資料夾(&S)"));
    w.set_open_output_text(k("開啟輸出所在資料夾(&O)"));
    w.set_copy_text(k("複製結果(&C)"));
    w.set_start_text(k("開始(&T)"));
    w.set_stop_text(k("停止(&T)"));
    w.set_close_text(k("關閉(&C)"));
}

/// 整理模式換掉的字與選項（Qt 版 `MetaBatchDialog`）。
fn meta_texts(w: &crate::StudioBatchDialog, lookup: &Lookup) {
    use karastella_core::settings::Value;
    // 助記符留著：勾選框 Alt＋字母按下去，欄位標籤 Alt＋字母把焦點移到欄位（PV-502）
    let k = |x: &str| slint::SharedString::from(tm(x));
    let list = |v: Vec<String>| {
        ModelRc::new(VecModel::from(
            v.into_iter()
                .map(slint::SharedString::from)
                .collect::<Vec<_>>(),
        ))
    };
    let get = |path: &[&str]| match lookup(path) {
        Some(Value::Str(v)) => Some(v),
        _ => None,
    };
    w.set_meta_mode(true);
    w.set_window_title(tm("批次整理曲目資訊").into());
    w.set_folder(tm("批次整理").into());
    w.set_colon_label(k("冒號(&L)："));
    w.set_colons(list(COLONS.iter().map(|(_, x)| tm(x)).collect()));
    let colon = get(&["metadata", "normalize_colon"]);
    w.set_colon_index(
        i32::try_from(
            COLONS
                .iter()
                .position(|(k, _)| Some(*k) == colon.as_deref())
                .unwrap_or(0),
        )
        .unwrap_or(0),
    );
    w.set_case_label(k("[ti] 大小寫(&I)："));
    w.set_cases(list(CASES.iter().map(|(_, x)| tm(x)).collect()));
    let case = get(&["metadata", "normalize_title_case"]);
    w.set_case_index(
        i32::try_from(
            CASES
                .iter()
                .position(|(k, _)| Some(*k) == case.as_deref())
                .unwrap_or(0),
        )
        .unwrap_or(0),
    );
    w.set_labels_text(k("製作資訊的標籤頭統一（作詞、作曲、編曲、歌）(&H)"));
    w.set_labels(true);
    w.set_artists_text(k("演唱者的分隔符統一(&A)"));
    w.set_artists(true);
    w.set_preview_placeholder(tm("選取一個檔案後，此處將列出變更內容。").into());
}

/// ui-shots 用的對話框：字、樣本列（選第 2 列）、進度 13／24、結果一句都填好。
pub fn shot_dialog() -> Result<crate::StudioBatchDialog, slint::PlatformError> {
    let w = crate::StudioBatchDialog::new()?;
    texts(&w);
    let formats: Vec<slint::SharedString> = studio_export::formats()
        .iter()
        .map(|(_, n, _)| n.as_str().into())
        .collect();
    w.set_formats(ModelRc::new(VecModel::from(formats)));
    w.set_rows(ModelRc::new(VecModel::from(sample_rows())));
    w.set_progress(13);
    w.set_progress_max(24);
    w.set_status(
        crate::tf(
            "Batch",
            "結果：成功 {0}（其中有損 {1}）、失敗 {2}。",
            &["12", "3", "1"],
        )
        .into(),
    );
    w.set_can_start(true);
    w.set_can_remove(true);
    w.set_can_encoding(true);
    w.set_can_open_source(true);
    w.set_can_open_output(true);
    w.set_can_copy(true);
    Ok(w)
}

/// ui-shots 用的「批次整理曲目資訊」：同一個對話框的整理模式（設定照預設），樣本列與批次轉換相同、沒有進度。
pub fn shot_meta_dialog() -> Result<crate::StudioBatchDialog, slint::PlatformError> {
    let w = crate::StudioBatchDialog::new()?;
    texts(&w);
    let lookup: Lookup = Rc::new(|_: &[&str]| None);
    meta_texts(&w, &lookup);
    w.set_rows(ModelRc::new(VecModel::from(sample_rows())));
    w.set_can_start(true);
    w.set_can_remove(true);
    w.set_can_open_source(true);
    Ok(w)
}

/// ui-shots 用的樣本列（四種狀態各一）。
#[must_use]
pub fn sample_rows() -> Vec<crate::BatchRow> {
    let row = |name: &str, state: State, detail: String, sel: bool| crate::BatchRow {
        name: name.into(),
        tip: name.into(),
        icon: icon(state),
        state: if matches!(state, State::Ready | State::Low | State::Unknown) {
            "".into()
        } else {
            mark(state).into()
        },
        detail: detail.into(),
        selected: sel,
    };
    vec![
        row(
            "a.lrc",
            State::Done,
            crate::tf("Batch", "→ {0}", &["a.lrc"]),
            false,
        ),
        row(
            "b.txt",
            State::Lossy,
            crate::tf(
                "Batch",
                "會失去：{0}。",
                &[&crate::codes::code_label("loss.word_time")],
            ),
            true,
        ),
        row("c.lrc", State::Unknown, tb("無法辨識格式"), false),
        row(
            "d.txt",
            State::Low,
            crate::tf(
                "Batch",
                "編碼信心低（{0}）：選這一項、按「指定編碼」",
                &["shift_jis"],
            ),
            false,
        ),
    ]
}

// 測試只清自己在 target/test-tmp 底下建的資料夾（和 settings_ui、studio_shortcuts 的測試同一個做法）
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::disallowed_methods)]
mod tests {
    use super::*;

    fn item(p: &str) -> Item {
        Item::new(PathBuf::from(p))
    }

    #[test]
    fn plan_numbers_names_that_collide_inside_the_batch() {
        let (a, b, c) = (item("x/a.lrc"), item("y/a.txt"), item("z/b.lrc"));
        let got = plan(&[&a, &b, &c], Path::new("out"), &|_| "lrc".into());
        assert_eq!(
            got,
            vec![
                (PathBuf::from("out/a.lrc"), false),
                (PathBuf::from("out/a (2).lrc"), true),
                (PathBuf::from("out/b.lrc"), false),
            ]
        );
    }

    #[test]
    fn out_dir_stays_inside_the_workdir() {
        let wd = Path::new("W");
        assert_eq!(out_dir(wd, "批次輸出"), Some(PathBuf::from("W/批次輸出")));
        assert_eq!(out_dir(wd, " "), Some(PathBuf::from("W")));
        assert_eq!(out_dir(wd, "a/./b"), Some(PathBuf::from("W/a/b")));
        assert_eq!(out_dir(wd, "../x"), None);
        assert_eq!(out_dir(wd, "/abs"), None);
    }

    #[test]
    fn low_confidence_only_without_a_forced_encoding() {
        let mut i = item("a.txt");
        i.level = Some("guess");
        assert!(i.low());
        i.forced_encoding = Some("shift_jis".into());
        assert!(!i.low());
        i.forced_encoding = None;
        i.level = Some("certain");
        assert!(!i.low());
    }

    /// 翻譯另存成一個檔時，那個檔也照「同名時」的設定；加入清單的原檔與這次才寫出的不取代。
    #[test]
    fn a_separate_translation_file_does_not_overwrite() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!("studio-batch-side-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (src, wd) = (dir.join("src"), dir.join("wd"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(wd.join("out")).unwrap();
        let song = src.join("song.lrc");
        std::fs::write(
            &song,
            "[00:01.00]夜の空に\n[00:01.00]在夜空裡\n[00:03.00]歌がひとつ\n[00:03.00]有一首歌\n[00:05.00]小さな声で\n[00:05.00]用小小的聲音\n[00:07.00]\n",
        )
        .unwrap();
        let settings = Settings::default();
        let cancel = AtomicBool::new(false);
        let target = out_dir(&wd, "out").unwrap().join("song.lrc");
        let run = |collision, keep: &Keep| {
            let mut choice = Choice::default();
            choice.overlay(&std::collections::BTreeMap::from([(
                "translation".to_string(),
                "separate".to_string(),
            )]));
            let opts = Options {
                format: "a2".into(),
                choice,
                records: false,
                collision,
                meta: None,
            };
            let mut it = Item::new(song.clone());
            detect(&mut it, &settings);
            convert(
                &mut it,
                &target,
                false,
                &opts,
                &Place {
                    settings: &settings,
                    workdir: &wd,
                    cfg: None,
                    cancel: &cancel,
                    keep,
                },
            );
            it
        };
        let first = run(Collision::Number, &Keep::default());
        assert_eq!(first.outputs.len(), 2, "{}", first.detail);
        let side = first.outputs[1].clone();
        // 主檔不在、翻譯檔是自己的：加編號與略過都不蓋掉
        std::fs::write(&side, "自己的翻譯").unwrap();
        for how in [Collision::Skip, Collision::Number] {
            let _ = std::fs::remove_file(&target);
            let it = run(how, &Keep::default());
            assert_eq!(std::fs::read_to_string(&side).unwrap(), "自己的翻譯");
            assert_eq!(it.outputs.len(), if how == Collision::Skip { 0 } else { 2 });
        }
        // 取代：在清單裡的不取代；這次才寫出的加編號；其餘照選的取代
        let it = run(Collision::Replace, &Keep::new(vec![side.clone()]));
        assert_eq!(it.state, State::Failed);
        assert_eq!(std::fs::read_to_string(&side).unwrap(), "自己的翻譯");
        let keep = Keep::default();
        let it = run(Collision::Replace, &keep);
        assert_eq!(it.outputs[1], side);
        assert_ne!(std::fs::read_to_string(&side).unwrap(), "自己的翻譯");
        let again = run(Collision::Replace, &keep);
        assert!(!again.outputs.contains(&side) && again.outputs.len() == 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn convert_writes_into_the_output_folder_and_numbers_existing_names() {
        // 只寫工作區的 target/（不寫系統的暫存資料夾）
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-tmp")
            .join(format!("studio-batch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let src = dir.join("src");
        let wd = dir.join("wd");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::create_dir_all(wd.join("out")).unwrap();
        std::fs::write(src.join("a.lrc"), "[00:01.00]<00:01.00>あ<00:02.00>\n").unwrap();
        std::fs::write(wd.join("out").join("a.srt"), "old").unwrap();
        let settings = Settings::default();
        let mut it = Item::new(src.join("a.lrc"));
        detect(&mut it, &settings);
        assert_eq!(it.state, State::Ready);
        let opts = Options {
            format: "srt".into(),
            choice: Choice::default(),
            records: false,
            collision: Collision::Number,
            meta: None,
        };
        let target = out_dir(&wd, "out").unwrap().join("a.srt");
        let cancel = AtomicBool::new(false);
        let place = Place {
            settings: &settings,
            workdir: &wd,
            cfg: None,
            cancel: &cancel,
            keep: &Keep::default(),
        };
        convert(&mut it, &target, false, &opts, &place);
        assert!(
            matches!(it.state, State::Done | State::Lossy),
            "{:?} {}",
            it.state,
            it.detail
        );
        assert_eq!(it.outputs, vec![wd.join("out").join("a (2).srt")]);
        assert_eq!(
            std::fs::read_to_string(wd.join("out").join("a.srt")).unwrap(),
            "old"
        );
        // 略過
        let mut again = Item::new(src.join("a.lrc"));
        detect(&mut again, &settings);
        let skip = Options {
            collision: Collision::Skip,
            ..opts
        };
        convert(&mut again, &target, false, &skip, &place);
        assert_eq!(again.state, State::Skipped);
        // 按了停止：正在轉的那一個不寫
        cancel.store(true, Ordering::SeqCst);
        let mut stopped = Item::new(src.join("a.lrc"));
        detect(&mut stopped, &settings);
        let other = wd.join("out").join("stopped.srt");
        convert(&mut stopped, &other, false, &skip, &place);
        assert_eq!(stopped.state, State::Stopped);
        assert!(!other.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 背景工作：照順序做、每個都送回來；暫停時等著，停止後不再做下一個。
    #[test]
    fn the_worker_keeps_the_order_and_can_be_paused_and_stopped() {
        let jobs = |n: usize| -> Vec<(Item, usize)> {
            (0..n)
                .map(|i| (Item::new(PathBuf::from(format!("{i}"))), i))
                .collect()
        };
        let mark = |it: &mut Item, i: usize, _: &Control| it.detail = i.to_string();
        let done = |w: &Worker| -> Vec<String> {
            w.rx.iter()
                .filter_map(|m| match m {
                    Msg::Done(it) => Some(it.detail.clone()),
                    Msg::Started(_) => None,
                })
                .collect()
        };
        let w = spawn(jobs(5), usize::MAX, mark);
        assert_eq!(done(&w), ["0", "1", "2", "3", "4"]);
        // 只准做兩個：做完兩個就等著，按停止後收工
        let w = spawn(jobs(5), 2, mark);
        let mut got = 0;
        while got < 2 {
            if let Ok(Msg::Done(_)) = w.rx.recv() {
                got += 1;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(60));
        assert!(matches!(w.rx.try_recv(), Err(TryRecvError::Empty)));
        w.ctl.cancel.store(true, Ordering::SeqCst);
        assert!(done(&w).is_empty());
    }
}
