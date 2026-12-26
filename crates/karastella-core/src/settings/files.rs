//! 設定資料夾裡程式自己記的檔（`docs/spec/settings.md` §2、§9；design/dialogs §3.2）。
//!
//! - 記住的紀錄 `records/<種類>.json`（§9.1）：依檔案的選擇，筆數、每筆、每檔都有上限。
//! - 介面狀態 `state/ui.json`（§9.2）：畫面端組好的一份 JSON，核心只管大小與外殼。
//! - 「執行中」記號 `running-<程式>.json`（dialogs §3.2）：啟動時寫、正常結束時清；啟動時已經在就是上次沒正常結束。
//! - 自動存檔的待決清單 `state/autosave-pending.json`。
//! - 使用者用過的主機 `state/known-hosts.json`（project-format §2）。
//!
//! 全部經沙箱的設定資料夾能力（[`ConfigDir`]）：寫入一律加鎖、重讀、暫存檔加改名。這些檔都是外部資料：
//! 讀的時候驗證，看不懂的那一筆略過；整份看不懂當作空的、不覆寫（要清除或重設時先把壞檔改名保留）。

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::{Map, Value as Json, json};

use super::store::{LOCK_WAIT, SaveError, utc_stamp};
use crate::diag::{Diagnostic, Severity};
use crate::sandbox::{ConfigDir, IoError, ReadFailure};

/// 記住的紀錄每一筆的大小上限（§9.1）。
pub const MAX_RECORD_BYTES: usize = 16 * 1024;
/// 記住的紀錄每個檔的大小上限（§9.1）。
pub const MAX_RECORDS_FILE: u64 = 16 * 1024 * 1024;
/// 介面狀態的大小上限（§9.2）。
pub const MAX_UI_STATE: u64 = 4 * 1024 * 1024;
/// 執行中記號與待決清單的大小上限。
pub const MAX_SMALL: u64 = 256 * 1024;
/// 待決清單最多幾筆。
pub const MAX_PENDING: usize = 1_000;

pub const RECORDS_VERSION: i64 = 1;
pub const UI_VERSION: i64 = 1;
pub const PENDING_VERSION: i64 = 1;

/// 記住的紀錄的種類（§9.1）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordKind {
    Audio,
    Lyrics,
    Encoding,
}

impl RecordKind {
    pub fn parse(s: &str) -> Option<RecordKind> {
        match s {
            "audio" => Some(RecordKind::Audio),
            "lyrics" => Some(RecordKind::Lyrics),
            "encoding" => Some(RecordKind::Encoding),
            _ => None,
        }
    }

    pub fn file(self) -> &'static str {
        match self {
            RecordKind::Audio => "records/audio.json",
            RecordKind::Lyrics => "records/lyrics.json",
            RecordKind::Encoding => "records/encoding.json",
        }
    }

    /// 筆數上限。
    pub fn limit(self) -> usize {
        5_000
    }
}

/// 程式（Studio、桌面歌詞）：執行中記號各一份。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum App {
    Studio,
    Lyrics,
}

impl App {
    pub fn parse(s: &str) -> Option<App> {
        match s {
            "studio" => Some(App::Studio),
            "lyrics" => Some(App::Lyrics),
            _ => None,
        }
    }

    fn marker(self) -> &'static str {
        match self {
            App::Studio => "running-studio.json",
            App::Lyrics => "running-lyrics.json",
        }
    }
}

/// `YYYY-MM-DDTHH:MM:SSZ`（RFC 3339 的 UTC 寫法）。
pub fn rfc3339(t: SystemTime) -> String {
    let s = utc_stamp(t); // YYYYMMDD-HHMMSS
    format!(
        "{}-{}-{}T{}:{}:{}Z",
        &s[0..4],
        &s[4..6],
        &s[6..8],
        &s[9..11],
        &s[11..13],
        &s[13..15]
    )
}

/// 看起來是 [`rfc3339`] 寫出的樣子（這種寫法依字串比較就是依時間比較）。
pub(crate) fn is_stamp(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 20
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b'T',
            13 | 16 => *c == b':',
            19 => *c == b'Z',
            _ => c.is_ascii_digit(),
        })
}

pub(crate) fn lock_name(file: &str) -> String {
    format!("{file}.lock")
}

/// 讀一個 JSON 檔：`Ok(None)`＝沒有檔；`Err(診斷)`＝讀不了或看不懂。
pub(crate) fn read_json(
    dir: &ConfigDir,
    file: &str,
    max: u64,
) -> Result<Option<Json>, Box<Diagnostic>> {
    match dir.read(file, max) {
        Ok(bytes) => serde_json::from_slice::<Json>(&bytes)
            .map(Some)
            .map_err(|e| Box::new(corrupt(file, &format!("not valid JSON ({e})")))),
        Err(ReadFailure::Io(e)) if e.code == "io.not_found" => Ok(None),
        Err(ReadFailure::TooLarge { limit, .. }) => Err(Box::new(corrupt(
            file,
            &format!("larger than {limit} bytes"),
        ))),
        Err(ReadFailure::Io(e)) => {
            Err(Box::new(corrupt(file, &format!("could not be read ({e})"))))
        }
    }
}

fn corrupt(file: &str, why: &str) -> Diagnostic {
    Diagnostic::new(
        Severity::Error,
        "settings.corrupt",
        format!("`{file}` is damaged ({why}); it is treated as empty and not overwritten"),
    )
    .arg("file", file)
}

pub(crate) fn invalid(key: &str, why: &str) -> Diagnostic {
    Diagnostic::new(
        Severity::Warning,
        "settings.invalid_value",
        format!("an entry of `{key}` was skipped ({why})"),
    )
    .arg("key", key)
}

pub(crate) fn write_json(
    dir: &ConfigDir,
    file: &str,
    doc: &Json,
    max: u64,
) -> Result<(), SaveError> {
    let bytes = serde_json::to_vec_pretty(doc).map_err(|_| SaveError::Invalid(file.into()))?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max {
        return Err(SaveError::Invalid(file.into()));
    }
    dir.write_atomic(file, &bytes)
        .map_err(SaveError::NotWritable)
}

/// 壞檔改名成 `<檔名>.broken-<日期時間>` 保留（settings §5 的做法）；回傳新名稱。
pub(crate) fn keep_broken(
    dir: &ConfigDir,
    file: &str,
    now: SystemTime,
) -> Result<String, SaveError> {
    let stamp = utc_stamp(now);
    let mut backup = format!("{file}.broken-{stamp}");
    for n in 2..100 {
        match dir.rename_new(file, &backup) {
            Ok(()) => return Ok(backup),
            Err(e) if e.detail == "target already exists" => {
                backup = format!("{file}.broken-{stamp}-{n}");
            }
            Err(e) => return Err(SaveError::NotWritable(e)),
        }
    }
    Err(SaveError::NotWritable(IoError {
        code: "io.write_failed",
        path: dir.path().join(file),
        detail: "too many broken copies".into(),
    }))
}

// ───────────────────────── 記住的紀錄（§9.1）

/// 一筆記住的紀錄。
#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    /// 鍵（JSON 物件；比對時欄位順序不重要）。
    pub key: Map<String, Json>,
    pub value: Map<String, Json>,
    pub used_at: String,
}

/// 讀進來的紀錄。
#[derive(Clone, Debug, Default)]
pub struct Records {
    pub entries: Vec<Record>,
    /// 整份看不懂：當作空的，不覆寫（清除時先改名保留）。
    pub corrupt: bool,
    /// 較新版本的程式存的（`records_version` 比這一版大）：照讀認得的那幾筆，整份不寫回、不清除
    /// （免得刪掉新版本的欄位）。
    pub newer: bool,
    pub diagnostics: Vec<Diagnostic>,
}

impl Records {
    pub fn get(&self, key: &Map<String, Json>) -> Option<&Record> {
        self.entries.iter().find(|r| &r.key == key)
    }
}

fn parse_records(kind: RecordKind, doc: Option<Json>) -> Records {
    let mut out = Records::default();
    let Some(doc) = doc else {
        return out;
    };
    let file = kind.file();
    let Some(obj) = doc.as_object() else {
        out.corrupt = true;
        out.diagnostics.push(corrupt(file, "not an object"));
        return out;
    };
    match obj.get("records_version").and_then(Json::as_i64) {
        Some(RECORDS_VERSION) => {}
        Some(v) if v > RECORDS_VERSION => {
            out.newer = true;
            out.diagnostics
                .push(SaveError::Newer.diagnostic().arg("file", file));
        }
        _ => {
            out.corrupt = true;
            out.diagnostics
                .push(corrupt(file, "unknown records_version"));
            return out;
        }
    }
    let Some(list) = obj.get("entries").and_then(Json::as_array) else {
        out.corrupt = true;
        out.diagnostics.push(corrupt(file, "no entries"));
        return out;
    };
    for e in list {
        match record_of(e) {
            Some(r)
                if serde_json::to_vec(e).map_or(usize::MAX, |b| b.len()) <= MAX_RECORD_BYTES =>
            {
                // 同一個鍵出現兩次：留後面的
                out.entries.retain(|x| x.key != r.key);
                out.entries.push(r);
            }
            _ => out.diagnostics.push(invalid(file, "not a valid entry")),
        }
    }
    out
}

fn record_of(e: &Json) -> Option<Record> {
    let o = e.as_object()?;
    Some(Record {
        key: o.get("key")?.as_object()?.clone(),
        value: o.get("value")?.as_object()?.clone(),
        used_at: o.get("used_at")?.as_str()?.to_string(),
    })
}

/// 從位元組讀記住的紀錄（備份檔裡的那一份）；規則同 [`load_records`]。
#[must_use]
pub fn parse_records_bytes(kind: RecordKind, bytes: &[u8]) -> Records {
    match serde_json::from_slice::<Json>(bytes) {
        Ok(doc) => parse_records(kind, Some(doc)),
        Err(e) => Records {
            corrupt: true,
            diagnostics: vec![corrupt(kind.file(), &format!("not valid JSON ({e})"))],
            ..Records::default()
        },
    }
}

/// 併進另一份紀錄（還原備份；backup-format §6）：同一個鍵留 `used_at` 較新的，超過上限刪最舊的。
pub fn merge_records(
    dir: &ConfigDir,
    kind: RecordKind,
    incoming: &[Record],
    now: SystemTime,
) -> Result<(), SaveError> {
    update_records(dir, kind, now, |entries, stamp| {
        // 在未來的時刻當作最舊（同 trim）
        let age = |r: &Record| {
            if is_stamp(&r.used_at) && r.used_at.as_str() <= stamp {
                r.used_at.clone()
            } else {
                String::new()
            }
        };
        let mut at: HashMap<String, usize> = entries
            .iter()
            .enumerate()
            .map(|(i, r)| (key_text(&r.key), i))
            .collect();
        for r in incoming {
            match at.get(&key_text(&r.key)) {
                Some(&i) if age(&entries[i]) >= age(r) => {}
                Some(&i) => entries[i] = r.clone(),
                None => {
                    at.insert(key_text(&r.key), entries.len());
                    entries.push(r.clone());
                }
            }
        }
    })
}

/// 鍵的比對寫法（欄位照名稱排）。
pub(crate) fn key_text(key: &Map<String, Json>) -> String {
    let sorted: std::collections::BTreeMap<&String, &Json> = key.iter().collect();
    serde_json::to_string(&sorted).unwrap_or_default()
}

/// 讀記住的紀錄（沒有檔＝空的）。
pub fn load_records(dir: &ConfigDir, kind: RecordKind) -> Records {
    match read_json(dir, kind.file(), MAX_RECORDS_FILE) {
        Ok(doc) => parse_records(kind, doc),
        Err(d) => Records {
            corrupt: true,
            diagnostics: vec![*d],
            ..Records::default()
        },
    }
}

/// 依 `used_at` 刪最舊的，直到筆數與檔案大小都在上限內；`used_at` 看不懂或在未來的當作最舊。
fn trim(entries: &mut Vec<Record>, limit: usize, now: &str) {
    let age = |r: &Record| -> String {
        if is_stamp(&r.used_at) && r.used_at.as_str() <= now {
            r.used_at.clone()
        } else {
            String::new()
        }
    };
    // 穩定排序：同樣舊的照原順序
    entries.sort_by_key(|r| std::cmp::Reverse(age(r)));
    entries.truncate(limit);
    while !entries.is_empty()
        && u64::try_from(records_doc(entries).to_string().len()).unwrap_or(u64::MAX)
            > MAX_RECORDS_FILE
    {
        entries.pop();
    }
}

fn records_doc(entries: &[Record]) -> Json {
    json!({
        "records_version": RECORDS_VERSION,
        "entries": entries.iter().map(|r| json!({
            "key": r.key,
            "value": r.value,
            "used_at": r.used_at,
        })).collect::<Vec<_>>(),
    })
}

/// 改一份紀錄：加鎖 → 重讀 → `change` → 修剪 → 寫回。壞檔不寫（[`SaveError::Corrupt`]）。
fn update_records(
    dir: &ConfigDir,
    kind: RecordKind,
    now: SystemTime,
    change: impl FnOnce(&mut Vec<Record>, &str),
) -> Result<(), SaveError> {
    let file = kind.file();
    let _lock = dir
        .lock(&lock_name(file), LOCK_WAIT)
        .map_err(SaveError::NotWritable)?;
    let mut rec = load_records(dir, kind);
    if rec.corrupt {
        return Err(SaveError::Corrupt);
    }
    if rec.newer {
        return Err(SaveError::Newer);
    }
    let stamp = rfc3339(now);
    change(&mut rec.entries, &stamp);
    trim(&mut rec.entries, kind.limit(), &stamp);
    write_json(dir, file, &records_doc(&rec.entries), MAX_RECORDS_FILE)
}

/// 記下（或更新）一筆；`used_at` 設成現在。這一筆超過 16 KB 時不記（[`SaveError::Invalid`]）。
pub fn put_record(
    dir: &ConfigDir,
    kind: RecordKind,
    key: Map<String, Json>,
    value: Map<String, Json>,
    now: SystemTime,
) -> Result<(), SaveError> {
    let probe = Record {
        key,
        value,
        used_at: rfc3339(now),
    };
    let size = records_doc(std::slice::from_ref(&probe))["entries"][0]
        .to_string()
        .len();
    if size > MAX_RECORD_BYTES {
        return Err(SaveError::Invalid(kind.file().into()));
    }
    update_records(dir, kind, now, |entries, stamp| {
        entries.retain(|r| r.key != probe.key);
        entries.push(Record {
            used_at: stamp.to_string(),
            ..probe
        });
    })
}

/// 刪掉一筆（沒有這一筆也算成功）。
pub fn remove_record(
    dir: &ConfigDir,
    kind: RecordKind,
    key: &Map<String, Json>,
    now: SystemTime,
) -> Result<(), SaveError> {
    update_records(dir, kind, now, |entries, _| {
        entries.retain(|r| &r.key != key)
    })
}

/// 清除整份（lyrics-ui §3.1 的「清除」）。壞檔先改名保留再寫空的；回傳改名後的名稱。
pub fn clear_records(
    dir: &ConfigDir,
    kind: RecordKind,
    now: SystemTime,
) -> Result<Option<String>, SaveError> {
    let file = kind.file();
    let _lock = dir
        .lock(&lock_name(file), LOCK_WAIT)
        .map_err(SaveError::NotWritable)?;
    let rec = load_records(dir, kind);
    if rec.newer {
        return Err(SaveError::Newer);
    }
    let kept = if rec.corrupt {
        Some(keep_broken(dir, file, now)?)
    } else {
        None
    };
    write_json(dir, file, &records_doc(&[]), MAX_RECORDS_FILE)?;
    Ok(kept)
}

// ───────────────────────── 介面狀態（§9.2）

/// 讀進來的介面狀態。
#[derive(Clone, Debug, Default)]
pub struct UiState {
    /// `ui_version` 以外的內容（畫面端自己定的鍵）。
    pub state: Map<String, Json>,
    /// 看不懂而改名保留的壞檔（畫面要告知「回到內建配置」）。
    pub kept_broken: Option<String>,
    pub diagnostics: Vec<Diagnostic>,
}

const UI_FILE: &str = "state/ui.json";

thread_local! {
    /// 這條執行緒上一次讀到的（設定資料夾 → 內容）：存的時候和它比，只寫之後改了的地方。
    static SEEN: RefCell<HashMap<PathBuf, Map<String, Json>>> = RefCell::default();
}

/// 把 `base` → `new` 改了的地方套到 `onto` 上：兩邊都是物件時一層一層比，其他的整個換掉。`base` 沒有、兩邊各自新增的物件
/// 也一層一層併（不然後存的會蓋掉先存的）。
fn carry_changes(base: &Map<String, Json>, new: &Map<String, Json>, onto: &mut Map<String, Json>) {
    for k in base.keys().filter(|k| !new.contains_key(*k)) {
        onto.remove(k);
    }
    for (k, v) in new {
        match (base.get(k), v) {
            (Some(b), v) if b == v => {}
            (b @ (None | Some(Json::Object(_))), Json::Object(n)) => match onto.get_mut(k) {
                Some(Json::Object(o)) => {
                    let none = Map::new();
                    carry_changes(b.and_then(Json::as_object).unwrap_or(&none), n, o);
                }
                _ => {
                    onto.insert(k.clone(), v.clone());
                }
            },
            _ => {
                onto.insert(k.clone(), v.clone());
            }
        }
    }
}

/// 把 `fields` 併進 `state[key]` 這個物件：原本就有、這裡沒提到的欄位留著（別的程式、較新的版本寫的）。
pub fn merge_into(state: &mut Map<String, Json>, key: &str, fields: Json) {
    match (state.get_mut(key), fields) {
        (Some(Json::Object(old)), Json::Object(new)) => old.extend(new),
        (_, fields) => {
            state.insert(key.into(), fields);
        }
    }
}

/// 讀介面狀態。看不懂就整份當作空的，並把壞檔改名保留（§9.2）；改名不成功時壞檔留著、之後也不覆寫。
pub fn load_ui_state(dir: &ConfigDir, now: SystemTime) -> UiState {
    let out = read_ui_state(dir, now);
    SEEN.with_borrow_mut(|s| s.insert(dir.path().to_path_buf(), out.state.clone()));
    out
}

fn read_ui_state(dir: &ConfigDir, now: SystemTime) -> UiState {
    if let Ok(out) = parse_ui_state(dir) {
        return out;
    }
    // 看不懂：拿到鎖之後再讀一次才判斷——等鎖的時候，別的程式可能剛寫好一份好的
    let lock = dir.lock(&lock_name(UI_FILE), LOCK_WAIT);
    let bad = match parse_ui_state(dir) {
        Ok(out) => return out,
        Err(bad) => bad,
    };
    let mut out = UiState {
        diagnostics: vec![*bad],
        ..UiState::default()
    };
    if lock.is_ok() {
        match keep_broken(dir, UI_FILE, now) {
            Ok(name) => out.kept_broken = Some(name),
            Err(e) => out.diagnostics.push(e.diagnostic()),
        }
    }
    out
}

/// 讀一次；看不懂時回診斷。
fn parse_ui_state(dir: &ConfigDir) -> Result<UiState, Box<Diagnostic>> {
    let mut out = UiState::default();
    match read_json(dir, UI_FILE, MAX_UI_STATE)? {
        None => {}
        Some(Json::Object(mut o))
            if o.get("ui_version").and_then(Json::as_i64) == Some(UI_VERSION) =>
        {
            o.remove("ui_version");
            out.state = o;
        }
        // 較新版本存的：整份當沒有、用預設的版面，不改名、不寫回
        Some(Json::Object(o))
            if o.get("ui_version")
                .and_then(Json::as_i64)
                .is_some_and(|v| v > UI_VERSION) =>
        {
            out.diagnostics
                .push(SaveError::Newer.diagnostic().arg("file", UI_FILE));
        }
        Some(_) => return Err(Box::new(corrupt(UI_FILE, "unknown layout or ui_version"))),
    }
    Ok(out)
}

/// 寫介面狀態：先讀（[`load_ui_state`]）、改、再存；只寫同一條執行緒讀過之後改了的地方，別的程式、別的執行緒
/// 這段期間寫的留著。沒讀過就整份取代。大小超過 4 MB 不寫；壞檔還在（改名失敗）時不覆寫。
pub fn save_ui_state(dir: &ConfigDir, state: &Map<String, Json>) -> Result<(), SaveError> {
    let _lock = dir
        .lock(&lock_name(UI_FILE), LOCK_WAIT)
        .map_err(SaveError::NotWritable)?;
    let mut now = match read_json(dir, UI_FILE, MAX_UI_STATE) {
        Ok(None) => Map::new(),
        Ok(Some(Json::Object(o)))
            if o.get("ui_version").and_then(Json::as_i64) == Some(UI_VERSION) =>
        {
            o
        }
        Ok(Some(Json::Object(o)))
            if o.get("ui_version")
                .and_then(Json::as_i64)
                .is_some_and(|v| v > UI_VERSION) =>
        {
            return Err(SaveError::Newer);
        }
        _ => return Err(SaveError::Corrupt),
    };
    now.remove("ui_version");
    let base = SEEN.with_borrow(|s| s.get(dir.path()).cloned());
    carry_changes(base.as_ref().unwrap_or(&now.clone()), state, &mut now);
    now.remove("ui_version");
    let mut doc = Map::new();
    doc.insert("ui_version".into(), json!(UI_VERSION));
    doc.extend(now.clone());
    write_json(dir, UI_FILE, &Json::Object(doc), MAX_UI_STATE)?;
    SEEN.with_borrow_mut(|s| s.insert(dir.path().to_path_buf(), now));
    Ok(())
}

// ───────────────────────── 執行中記號（dialogs §3.2）

/// 開始執行時看到的上一次。
#[derive(Clone, Debug, PartialEq)]
pub enum PreviousRun {
    /// 上次正常結束（沒有記號）。
    Clean,
    /// 記號還在：上次沒有正常結束。內容讀得懂時附上（`pid`、`started_at`、`version`）。
    Unclean(Option<Map<String, Json>>),
}

/// 寫「執行中」記號；回傳上一次的狀況。要在確認沒有別的執行個體之後才呼叫（dialogs §3.2 的啟動順序）。
/// 寫不進去時回 [`SaveError::NotWritable`]（這次無法偵測當機，畫面要寫明）。
pub fn mark_running(
    dir: &ConfigDir,
    app: App,
    version: &str,
    now: SystemTime,
) -> Result<PreviousRun, SaveError> {
    let file = app.marker();
    let _lock = dir
        .lock(&lock_name(file), LOCK_WAIT)
        .map_err(SaveError::NotWritable)?;
    let previous = match dir.read(file, MAX_SMALL) {
        Err(ReadFailure::Io(e)) if e.code == "io.not_found" => PreviousRun::Clean,
        Ok(bytes) => PreviousRun::Unclean(
            serde_json::from_slice::<Json>(&bytes)
                .ok()
                .and_then(|j| j.as_object().cloned()),
        ),
        Err(_) => PreviousRun::Unclean(None),
    };
    let doc = json!({
        "pid": std::process::id(),
        "started_at": rfc3339(now),
        "version": version,
    });
    write_json(dir, file, &doc, MAX_SMALL)?;
    Ok(previous)
}

/// 正常結束時清掉記號（沒有也算成功）。
pub fn clear_running(dir: &ConfigDir, app: App) -> Result<(), SaveError> {
    let file = app.marker();
    let _lock = dir
        .lock(&lock_name(file), LOCK_WAIT)
        .map_err(SaveError::NotWritable)?;
    match dir.remove(file) {
        Ok(()) => Ok(()),
        Err(e) if e.code == "io.not_found" => Ok(()),
        Err(e) => Err(SaveError::NotWritable(e)),
    }
}

// ───────────────────────── 自動存檔的待決清單

/// 「稍後再決定」的一份自動存檔。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    /// 自動存檔的完整路徑（換過工作目錄時可能在舊位置）。
    pub path: String,
    pub session_id: String,
    pub added_at: String,
}

const PENDING_FILE: &str = "state/autosave-pending.json";

/// 讀待決清單（看不懂的那一筆略過；整份看不懂當作空的）。
pub fn load_pending(dir: &ConfigDir) -> (Vec<Pending>, Vec<Diagnostic>) {
    let doc = match read_json(dir, PENDING_FILE, MAX_SMALL) {
        Ok(None) => return (Vec::new(), Vec::new()),
        Ok(Some(d)) => d,
        Err(d) => return (Vec::new(), vec![*d]),
    };
    if doc.get("pending_version").and_then(Json::as_i64) != Some(PENDING_VERSION) {
        return (
            Vec::new(),
            vec![corrupt(PENDING_FILE, "unknown pending_version")],
        );
    }
    let mut out = Vec::new();
    let mut diags = Vec::new();
    for e in doc
        .get("entries")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
    {
        match pending_of(e) {
            Some(p) if !p.path.is_empty() && out.len() < MAX_PENDING => out.push(p),
            _ => diags.push(invalid(PENDING_FILE, "not a valid entry")),
        }
    }
    (out, diags)
}

fn pending_of(e: &Json) -> Option<Pending> {
    Some(Pending {
        path: e.get("path")?.as_str()?.to_string(),
        session_id: e.get("session_id")?.as_str()?.to_string(),
        added_at: e.get("added_at")?.as_str()?.to_string(),
    })
}

fn update_pending(
    dir: &ConfigDir,
    change: impl FnOnce(&mut Vec<Pending>),
) -> Result<(), SaveError> {
    let _lock = dir
        .lock(&lock_name(PENDING_FILE), LOCK_WAIT)
        .map_err(SaveError::NotWritable)?;
    if let Err(d) = read_json(dir, PENDING_FILE, MAX_SMALL)
        && d.code == "settings.corrupt"
    {
        return Err(SaveError::Corrupt);
    }
    let (mut list, _) = load_pending(dir);
    change(&mut list);
    list.truncate(MAX_PENDING);
    let doc = json!({
        "pending_version": PENDING_VERSION,
        "entries": list.iter().map(|p| json!({
            "path": p.path, "session_id": p.session_id, "added_at": p.added_at,
        })).collect::<Vec<_>>(),
    });
    write_json(dir, PENDING_FILE, &doc, MAX_SMALL)
}

/// 加進待決清單（同一個路徑只留一筆）。
pub fn add_pending(
    dir: &ConfigDir,
    path: &str,
    session_id: &str,
    now: SystemTime,
) -> Result<(), SaveError> {
    if path.is_empty() {
        return Err(SaveError::Invalid(PENDING_FILE.into()));
    }
    let entry = Pending {
        path: path.into(),
        session_id: session_id.into(),
        added_at: rfc3339(now),
    };
    update_pending(dir, |list| {
        list.retain(|p| p.path != entry.path);
        list.push(entry);
    })
}

/// 從待決清單拿掉（復原、捨棄之後）。
pub fn remove_pending(dir: &ConfigDir, path: &str) -> Result<(), SaveError> {
    update_pending(dir, |list| list.retain(|p| p.path != path))
}

// ───────────────────────── 用過的主機

const HOSTS_FILE: &str = "state/known-hosts.json";
const HOSTS_VERSION: i64 = 1;
/// 最多記幾台；滿了拿掉最早記的。
const MAX_HOSTS: usize = 64;

/// 使用者在這台電腦上自己用過的主機（小寫）：自己從那裡開過檔、指定過音檔。沒有、看不懂時是空的——再問一次就好。
#[must_use]
pub fn known_hosts(dir: &ConfigDir) -> Vec<String> {
    read_json(dir, HOSTS_FILE, MAX_SMALL)
        .ok()
        .flatten()
        .map_or_else(Vec::new, |d| hosts_in(&d))
}

fn hosts_in(doc: &Json) -> Vec<String> {
    if doc.get("hosts_version").and_then(Json::as_i64) != Some(HOSTS_VERSION) {
        return Vec::new();
    }
    doc.get("hosts")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .filter_map(Json::as_str)
        .filter(|h| !h.is_empty() && h.len() <= 255)
        .take(MAX_HOSTS)
        .map(str::to_string)
        .collect()
}

/// 檔案 `file` 裡寫的 `path` 可不可以直接去看（[`crate::project::hosts::may_look`]）；沒有設定資料夾時當作都沒用過。
#[must_use]
pub fn may_look(dir: Option<&ConfigDir>, path: &str, file: Option<&Path>) -> bool {
    crate::project::hosts::may_look(path, file, |h| {
        dir.is_some_and(|d| known_hosts(d).iter().any(|k| k == h))
    })
}

/// 使用者自己開了 `path`、或指定了它當音檔：在別台主機上時記下那台主機。在這台電腦上的、已經記過的不寫。
pub fn remember_host(dir: &ConfigDir, path: &str) -> Result<(), SaveError> {
    let Some(host) = crate::project::hosts::host_of(path) else {
        return Ok(());
    };
    if known_hosts(dir).contains(&host) {
        return Ok(());
    }
    let _lock = dir
        .lock(&lock_name(HOSTS_FILE), LOCK_WAIT)
        .map_err(SaveError::NotWritable)?;
    let doc = read_json(dir, HOSTS_FILE, MAX_SMALL).ok().flatten();
    let version = |d: &Json| d.get("hosts_version").and_then(Json::as_i64);
    if doc.as_ref().and_then(version) > Some(HOSTS_VERSION) {
        return Err(SaveError::Newer);
    }
    let mut hosts = doc.as_ref().map_or_else(Vec::new, hosts_in);
    hosts.retain(|h| *h != host);
    hosts.push(host);
    let over = hosts.len().saturating_sub(MAX_HOSTS);
    hosts.drain(..over);
    let doc = json!({ "hosts_version": HOSTS_VERSION, "hosts": hosts });
    write_json(dir, HOSTS_FILE, &doc, MAX_SMALL)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn rfc3339_matches_the_stamp_shape() {
        let t = UNIX_EPOCH + Duration::from_secs(951_868_799);
        assert_eq!(rfc3339(t), "2000-02-29T23:59:59Z");
        assert!(is_stamp(&rfc3339(t)));
        assert!(!is_stamp("2000-02-29 23:59:59Z"));
        assert!(!is_stamp("garbage"));
    }

    fn rec(k: i64, used_at: &str) -> Record {
        let mut key = Map::new();
        key.insert("n".into(), json!(k));
        Record {
            key,
            value: Map::new(),
            used_at: used_at.into(),
        }
    }

    #[test]
    fn trim_drops_the_oldest_and_treats_bad_times_as_oldest() {
        let now = "2000-01-29T00:00:00Z";
        let mut v = vec![
            rec(1, "2000-01-01T00:00:00Z"),
            rec(2, "not a time"),
            rec(3, "2000-01-20T00:00:00Z"),
            rec(4, "2099-01-01T00:00:00Z"), // 在未來
            rec(5, "2000-01-28T00:00:00Z"),
        ];
        trim(&mut v, 2, now);
        let kept: Vec<i64> = v.iter().map(|r| r.key["n"].as_i64().unwrap_or(0)).collect();
        assert_eq!(kept, vec![5, 3]);
    }

    #[test]
    fn records_parse_skips_bad_entries_and_keeps_the_last_duplicate() {
        let doc = json!({
            "records_version": 1,
            "entries": [
                {"key": {"a": 1}, "value": {"v": 1}, "used_at": "2000-01-01T00:00:00Z"},
                {"key": "not an object", "value": {}, "used_at": "x"},
                {"key": {"a": 1}, "value": {"v": 2}, "used_at": "2000-01-02T00:00:00Z"},
            ]
        });
        let r = parse_records(RecordKind::Audio, Some(doc));
        assert!(!r.corrupt);
        assert_eq!(r.entries.len(), 1);
        assert_eq!(r.entries[0].value["v"], json!(2));
        assert_eq!(r.diagnostics.len(), 1);
        assert_eq!(r.diagnostics[0].code, "settings.invalid_value");
    }

    #[test]
    fn records_from_a_newer_version_are_read_but_marked() {
        // 假的下一版：認得的筆照讀，標成 newer（不寫回由 update_records、clear_records 擋）
        let r = parse_records(
            RecordKind::Lyrics,
            Some(json!({"records_version": 2, "entries": [
                {"key": {"a": 1}, "value": {"v": 1}, "used_at": "2000-01-01T00:00:00Z", "added_in_v2": true}
            ]})),
        );
        assert!(r.newer && !r.corrupt);
        assert_eq!(r.entries.len(), 1);
        assert_eq!(r.diagnostics[0].code, "settings.newer_version");
    }

    #[test]
    fn records_with_an_older_or_odd_version_are_corrupt() {
        for v in [json!(0), json!("1"), Json::Null] {
            let r = parse_records(
                RecordKind::Lyrics,
                Some(json!({"records_version": v, "entries": []})),
            );
            assert!(r.corrupt && !r.newer);
            assert_eq!(r.diagnostics[0].code, "settings.corrupt");
        }
    }
}
