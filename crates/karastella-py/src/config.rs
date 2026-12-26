//! 程式設定資料夾（settings §2、§5、§6、§9；design/dialogs §3.2）：`karastella.ConfigStore`。
//!
//! Python 端只有設定模組（`karastella_qt.settings`）會用它（sandbox-paths §7）。資料在邊界上以 JSON 字串交換，
//! 診斷是 diagnostics 的 JSON（`code`、`severity`、`args`、`message`）。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::SystemTime;

use karastella_core::autoread::table;
use karastella_core::diag::Diagnostic;
use karastella_core::sandbox::ConfigDir;
use karastella_core::settings::edit::Change;
use karastella_core::settings::files::{self, App, PreviousRun, RecordKind};
use karastella_core::settings::store::{self, SaveError};
use karastella_core::settings::{FileState, Value, location};
use pyo3::exceptions::{PyOSError, PyValueError};
use pyo3::prelude::*;
use serde_json::{Map, Value as Json, json};

// 存不了：`code` 是診斷代碼（`settings.not_writable`、`settings.corrupt`…），訊息是英文細節。
pyo3::create_exception!(karastella, SettingsNotSaved, PyOSError);

fn not_saved(e: &SaveError) -> PyErr {
    let d = e.diagnostic();
    SettingsNotSaved::new_err((d.code.clone(), d.message))
}

fn diags(list: &[Diagnostic]) -> String {
    serde_json::to_string(list).unwrap_or_else(|_| "[]".into())
}

fn parse_obj(text: &str, what: &str) -> PyResult<Map<String, Json>> {
    match serde_json::from_str::<Json>(text) {
        Ok(Json::Object(o)) => Ok(o),
        _ => Err(PyValueError::new_err(format!("{what} 要是 JSON 物件"))),
    }
}

fn refusal(r: table::Refusal) -> &'static str {
    match r {
        table::Refusal::BadSurface => "bad_surface",
        table::Refusal::Empty => "empty",
        table::Refusal::NotKana => "not_kana",
        table::Refusal::SameAsSurface => "same_as_surface",
        table::Refusal::TooLong => "too_long",
    }
}

/// 管理對話框用的一筆（不含最近幾首的鑰匙）。
fn entry_json(e: &table::Entry) -> Json {
    json!({"surface": e.surface, "reading": e.reading, "how": e.how.as_str(), "songs": e.songs, "last": e.last})
}

/// 復原用的完整一筆。
fn entry_full_json(e: &table::Entry) -> Json {
    json!({"surface": e.surface, "reading": e.reading, "how": e.how.as_str(), "songs": e.songs,
           "recent": e.recent, "last": e.last})
}

fn entry_from_json(text: &str) -> PyResult<table::Entry> {
    let o = parse_obj(text, "before")?;
    let s = |k: &str| o.get(k).and_then(Json::as_str).unwrap_or("").to_string();
    let bad = || PyValueError::new_err("before 不是 readings_learn 回的那一筆");
    Ok(table::Entry {
        surface: s("surface"),
        reading: s("reading"),
        how: table::How::parse(&s("how")).ok_or_else(bad)?,
        songs: o
            .get("songs")
            .and_then(Json::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0),
        recent: o
            .get("recent")
            .and_then(Json::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Json::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        last: s("last"),
    })
}

fn rows_from_json(text: &str) -> PyResult<Vec<(String, String)>> {
    let v: Vec<(String, String)> = serde_json::from_str(text)
        .map_err(|_| PyValueError::new_err("rows 要是 [[寫法, 讀音], …]"))?;
    // 交進來的列照樣驗證（畫面端只會交 readings_read_tsv 讀出來的）
    Ok(v.into_iter()
        .filter_map(|(s, r)| {
            let s = table::check_surface(&s).ok()?;
            let r = table::check_reading(&s, &r).ok()?;
            Some((s, r))
        })
        .collect())
}

/// `[conventions.profiles."名稱"]` 的值：`{名稱: {鍵: 值}}`（驗證過的）。
fn profiles_of(layer: &karastella_core::settings::Layer) -> Map<String, Json> {
    let mut out: Map<String, Json> = Map::new();
    for (k, v) in &layer.values {
        if let [t, p, name, key] = k.as_slice()
            && t == "conventions"
            && p == "profiles"
        {
            let entry = out
                .entry(name.clone())
                .or_insert_with(|| Json::Object(Map::new()));
            if let Json::Object(m) = entry {
                m.insert(key.clone(), to_json(v));
            }
        }
    }
    out
}

pub(crate) fn to_json(v: &Value) -> Json {
    match v {
        Value::Bool(b) => json!(b),
        Value::Int(i) => json!(i),
        Value::Float(f) => json!(f),
        Value::Str(s) => json!(s),
        Value::List(l) => Json::Array(l.iter().map(to_json).collect()),
        Value::Table(t) => Json::Object(t.iter().map(|(k, v)| (k.clone(), to_json(v))).collect()),
        Value::Other => Json::Null,
    }
}

fn from_json(j: &Json) -> Option<Value> {
    Some(match j {
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n) => match n.as_i64() {
            Some(i) => Value::Int(i),
            None => Value::Float(n.as_f64()?),
        },
        Json::String(s) => Value::Str(s.clone()),
        Json::Array(a) => Value::List(a.iter().map(from_json).collect::<Option<_>>()?),
        Json::Object(o) => Value::Table(
            o.iter()
                .map(|(k, v)| Some((k.clone(), from_json(v)?)))
                .collect::<Option<BTreeMap<_, _>>>()?,
        ),
        Json::Null => return None,
    })
}

fn kind(s: &str) -> PyResult<RecordKind> {
    RecordKind::parse(s).ok_or_else(|| PyValueError::new_err("種類只能是 audio、lyrics、encoding"))
}

fn app(s: &str) -> PyResult<App> {
    App::parse(s).ok_or_else(|| PyValueError::new_err("程式只能是 studio、lyrics"))
}

/// 程式設定資料夾。寫檔與讀設定檔時放開 GIL（桌面歌詞在背景執行緒寫；磁碟忙時加鎖最多等 2 秒，畫面執行緒不能被卡住）。
#[pyclass(module = "karastella", frozen)]
pub struct ConfigStore {
    pub(crate) dir: ConfigDir,
}

#[pymethods]
impl ConfigStore {
    /// 這台電腦的程式設定資料夾（settings §2；可攜模式照標記）。算不出來時回 None。
    #[staticmethod]
    pub fn default_path() -> Option<PathBuf> {
        location::settings_dir(&location::current_env())
    }

    /// 改名後的設定搬移（docs/design/branding.md §4；核心 `settings::migrate`），在打開設定資料夾**之前**呼叫：
    /// `path` 是 None＝預設位置（新的不在、舊的在時整個資料夾複製過來，舊的保留）；給了資料夾＝只在裡面把
    /// `kotonoha.toml` 複製一份成 `karastella.toml`。回（狀態, 舊位置, 失敗原因）：狀態 "copied"／"failed"／"none"。
    /// 複製檔案時放開 GIL。
    #[staticmethod]
    #[pyo3(signature = (path=None))]
    pub fn migrate_legacy(
        py: Python<'_>,
        path: Option<PathBuf>,
    ) -> (&'static str, Option<PathBuf>, String) {
        use karastella_core::settings::migrate::{self, Migration};
        py.detach(|| match path {
            Some(dir) => {
                migrate::migrate_file(&dir);
                ("none", None, String::new())
            }
            None => {
                let env = location::current_env();
                let result = match migrate::migrate_default(&env) {
                    // 第三項：有幾個連結沒有複製（沒有時空字串）
                    Migration::Copied { from, links, .. } => (
                        "copied",
                        Some(from),
                        if links > 0 {
                            links.to_string()
                        } else {
                            String::new()
                        },
                    ),
                    Migration::Failed { from, reason } => ("failed", Some(from), reason),
                    Migration::NotNeeded => ("none", None, String::new()),
                };
                if let Some(d) = location::settings_dir(&env) {
                    migrate::migrate_file(&d);
                }
                result
            }
        })
    }

    /// 這個設定資料夾是可攜模式的那一個嗎（畫面上標示用）。
    #[getter]
    pub fn portable(&self) -> bool {
        karastella_core::settings::location::is_portable_dir(self.dir.path())
    }

    /// 設定的預設值（settings §8；選項畫面顯示沒寫的鍵用）：JSON 物件，鍵是「表格.鍵」。
    /// 能被專案覆寫的鍵（settings §4、§8 的「專案」欄）：`["output.format", …]`（表格類的鍵也列，例：
    /// `editor.segment_rules`）。
    #[staticmethod]
    pub fn project_keys() -> Vec<String> {
        karastella_core::settings::schema::KEYS
            .iter()
            .filter(|k| k.project)
            .map(|k| format!("{}.{}", k.table, k.name))
            .collect()
    }

    #[staticmethod]
    pub fn defaults() -> String {
        let m: Map<String, Json> = karastella_core::settings::defaults::defaults()
            .into_iter()
            .map(|(t, k, v)| (format!("{t}.{k}"), to_json(&v)))
            .collect();
        Json::Object(m).to_string()
    }

    /// 打開設定資料夾；`create` 時沒有就建立。
    #[staticmethod]
    #[pyo3(signature = (path, create=true))]
    pub fn open(path: PathBuf, create: bool) -> PyResult<Self> {
        ConfigDir::open(&path, create)
            .map(|dir| Self { dir })
            .map_err(|e| SettingsNotSaved::new_err((e.code, e.to_string())))
    }

    #[getter]
    pub fn path(&self) -> PathBuf {
        self.dir.path().to_path_buf()
    }

    /// 慣例 Profile（settings §8.3「慣例 Profile 的內容」）：`{名稱: {鍵: 值}}` 的 JSON（`default` 是內建的、不列）。
    pub fn profiles(&self) -> String {
        Json::Object(profiles_of(&store::load(&self.dir).layer)).to_string()
    }

    /// 匯入 Profile 檔（design/dialogs §9「慣例 Profile 管理」）：經沙箱唯讀讀取（上限 64 KiB），照設定檔同一套驗證，
    /// 只收 `[conventions.profiles."名稱"]` 的表。回 `{名稱: {鍵: 值}}` 的 JSON（沒有可用的 Profile 時是空的）；
    /// 讀不到或太大時丟 `OSError(代碼)`。
    #[staticmethod]
    pub fn read_profile_file(path: PathBuf) -> PyResult<String> {
        let bytes = karastella_core::sandbox::read_any(&path, 64 * 1024).map_err(|e| {
            PyOSError::new_err(match e {
                karastella_core::sandbox::ReadFailure::TooLarge { .. } => {
                    "limit.file_size".to_string()
                }
                karastella_core::sandbox::ReadFailure::Io(e) => e.code.to_string(),
            })
        })?;
        let loaded = karastella_core::settings::parse_global(&bytes);
        Ok(Json::Object(profiles_of(&loaded.layer)).to_string())
    }

    /// 讀 `karastella.toml`：回 `(狀態, {"output.format": 值…} 的 JSON, 診斷 JSON)`；狀態是 ok、corrupt、newer。
    pub fn load_settings(&self, py: Python<'_>) -> (String, String, String) {
        let l = py.detach(|| store::load(&self.dir));
        let state = match l.state {
            FileState::Ok => "ok",
            FileState::Corrupt => "corrupt",
            FileState::Newer => "newer",
        };
        let values: Map<String, Json> = l
            .layer
            .values
            .iter()
            .map(|(k, v)| (k.join("."), to_json(v)))
            .collect();
        (
            state.into(),
            Json::Object(values).to_string(),
            diags(&l.diagnostics),
        )
    }

    /// 存改動：`[(["output", "format"], "\"srt\""), (["editor", "follow_playhead"], None)]`；None＝改回預設（刪掉鍵）。
    pub fn save_settings(
        &self,
        py: Python<'_>,
        changes: Vec<(Vec<String>, Option<String>)>,
    ) -> PyResult<()> {
        let mut list = Vec::with_capacity(changes.len());
        for (path, value) in changes {
            let value = match value {
                None => None,
                Some(text) => {
                    let j: Json = serde_json::from_str(&text)
                        .map_err(|e| PyValueError::new_err(e.to_string()))?;
                    Some(from_json(&j).ok_or_else(|| PyValueError::new_err("值不能是 null"))?)
                }
            };
            list.push(Change { path, value });
        }
        py.detach(|| store::save(&self.dir, &list))
            .map_err(|e| not_saved(&e))
    }

    /// 「改用預設值並把壞檔改名保留」（settings §5）；回傳改名後的檔名。
    pub fn reset_corrupt_settings(&self) -> PyResult<String> {
        store::reset_corrupt(&self.dir, SystemTime::now()).map_err(|e| not_saved(&e))
    }

    /// 查一筆記住的紀錄：回值的 JSON 或 None。
    pub fn record_get(&self, kind: &str, key: &str) -> PyResult<Option<String>> {
        let key = parse_obj(key, "key")?;
        let r = files::load_records(&self.dir, self::kind(kind)?);
        Ok(r.get(&key)
            .map(|e| Json::Object(e.value.clone()).to_string()))
    }

    /// 讀整份紀錄：回 `(筆的 JSON 陣列, 壞檔?, 診斷 JSON)`。
    pub fn records(&self, kind: &str) -> PyResult<(String, bool, String)> {
        let r = files::load_records(&self.dir, self::kind(kind)?);
        let list: Vec<Json> = r
            .entries
            .iter()
            .map(|e| json!({"key": e.key, "value": e.value, "used_at": e.used_at}))
            .collect();
        Ok((
            Json::Array(list).to_string(),
            r.corrupt,
            diags(&r.diagnostics),
        ))
    }

    pub fn record_put(&self, kind: &str, key: &str, value: &str) -> PyResult<()> {
        let (key, value) = (parse_obj(key, "key")?, parse_obj(value, "value")?);
        files::put_record(&self.dir, self::kind(kind)?, key, value, SystemTime::now())
            .map_err(|e| not_saved(&e))
    }

    pub fn record_remove(&self, kind: &str, key: &str) -> PyResult<()> {
        let key = parse_obj(key, "key")?;
        files::remove_record(&self.dir, self::kind(kind)?, &key, SystemTime::now())
            .map_err(|e| not_saved(&e))
    }

    /// 清除一種紀錄；壞檔先改名保留，回傳改名後的名稱。
    pub fn records_clear(&self, kind: &str) -> PyResult<Option<String>> {
        files::clear_records(&self.dir, self::kind(kind)?, SystemTime::now())
            .map_err(|e| not_saved(&e))
    }

    // ───────── 我的讀音表（design/auto-reading §2.5；`dictionary/readings.json`）

    /// 讀整份：回 `(筆的 JSON 陣列, 壞檔?, 較新版本?, 診斷 JSON)`；每筆
    /// `{"surface", "reading", "how"（edited｜picked｜added｜imported）, "songs", "last"}`。
    pub fn readings(&self) -> (String, bool, bool, String) {
        let t = table::load(&self.dir);
        (
            Json::Array(t.entries.iter().map(entry_json).collect()).to_string(),
            t.corrupt,
            t.newer,
            diags(&t.diagnostics),
        )
    }

    /// 檢查一組寫法與讀音：合格回 None，不合回原因代碼（`bad_surface`、`empty`、`not_kana`、`same_as_surface`、`too_long`）。
    #[staticmethod]
    pub fn readings_check(surface: &str, reading: &str) -> Option<&'static str> {
        let s = match table::check_surface(surface) {
            Ok(s) => s,
            Err(r) => return Some(refusal(r)),
        };
        table::check_reading(&s, reading).err().map(refusal)
    }

    /// 學一個讀音（預覽套用時）：回套用前那一筆的 JSON（沒有＝None），復原時交給 `readings_restore`。
    /// 滿了丟 `SettingsNotSaved("settings.invalid_value", …)`。
    pub fn readings_learn(
        &self,
        surface: &str,
        reading: &str,
        how: &str,
        song: Option<&str>,
    ) -> PyResult<Option<String>> {
        let how = table::How::parse(how)
            .ok_or_else(|| PyValueError::new_err("how 只能是 edited、picked、added、imported"))?;
        table::learn(&self.dir, surface, reading, how, song, SystemTime::now())
            .map(|b| b.map(|e| entry_full_json(&e).to_string()))
            .map_err(|e| not_saved(&e))
    }

    /// 復原：放回套用前的值（`before` 是 `readings_learn` 回的 JSON；None＝原本沒有）。
    pub fn readings_restore(
        &self,
        surface: &str,
        reading: &str,
        before: Option<&str>,
    ) -> PyResult<()> {
        let before = match before {
            Some(b) => Some(entry_from_json(b)?),
            None => None,
        };
        table::restore(&self.dir, surface, reading, before).map_err(|e| not_saved(&e))
    }

    /// 管理對話框的「新增…」：回 false＝已經有同一組。
    pub fn readings_add(&self, surface: &str, reading: &str) -> PyResult<bool> {
        table::add(&self.dir, surface, reading, SystemTime::now()).map_err(|e| not_saved(&e))
    }

    /// 管理對話框的「編輯…」：只改讀音、紀錄照舊；回 false＝那一筆已經不在了。
    pub fn readings_replace(&self, surface: &str, old: &str, new: &str) -> PyResult<bool> {
        table::replace(&self.dir, surface, old, new).map_err(|e| not_saved(&e))
    }

    pub fn readings_remove(&self, surface: &str, reading: &str) -> PyResult<()> {
        table::remove(&self.dir, surface, reading).map_err(|e| not_saved(&e))
    }

    /// 清除整份；壞檔先改名保留，回傳改名後的名稱。
    pub fn readings_clear(&self) -> PyResult<Option<String>> {
        table::clear(&self.dir, SystemTime::now()).map_err(|e| not_saved(&e))
    }

    /// 匯出用的 TSV 文字（一行「寫法<Tab>讀音」）。
    pub fn readings_export_tsv(&self) -> String {
        table::export_tsv(&table::load(&self.dir))
    }

    /// 讀要匯入的 TSV 檔（外部檔，最大 4 MiB）：回 `([[寫法, 讀音], …] 的 JSON, 不合的行號)`；讀不到或太大丟 `OSError(代碼)`。
    #[staticmethod]
    pub fn readings_read_tsv(path: PathBuf) -> PyResult<(String, Vec<usize>)> {
        let bytes = karastella_core::sandbox::read_any(&path, table::MAX_FILE).map_err(|e| {
            PyOSError::new_err(match e {
                karastella_core::sandbox::ReadFailure::TooLarge { .. } => {
                    "limit.file_size".to_string()
                }
                karastella_core::sandbox::ReadFailure::Io(e) => e.code.to_string(),
            })
        })?;
        let p = table::parse_tsv(&String::from_utf8_lossy(&bytes));
        Ok((json!(p.rows).to_string(), p.bad_lines))
    }

    /// 匯入前的預覽：回 `(新增, 已有, 滿了略過)`。
    pub fn readings_preview_import(&self, rows: &str) -> PyResult<(usize, usize, usize)> {
        let rows = rows_from_json(rows)?;
        let c = table::preview_import(&table::load(&self.dir), &rows);
        Ok((c.added, c.existing, c.full))
    }

    /// 匯入：回 `(新增, 已有, 滿了略過)`。
    pub fn readings_import(&self, rows: &str) -> PyResult<(usize, usize, usize)> {
        let rows = rows_from_json(rows)?;
        let c = table::import(&self.dir, &rows, SystemTime::now()).map_err(|e| not_saved(&e))?;
        Ok((c.added, c.existing, c.full))
    }

    /// 讀介面狀態：回 `(內容 JSON, 改名保留的壞檔或 None, 診斷 JSON)`。
    pub fn ui_state_load(&self) -> (String, Option<String>, String) {
        let s = files::load_ui_state(&self.dir, SystemTime::now());
        (
            Json::Object(s.state).to_string(),
            s.kept_broken,
            diags(&s.diagnostics),
        )
    }

    pub fn ui_state_save(&self, py: Python<'_>, state: &str) -> PyResult<()> {
        let s = parse_obj(state, "state")?;
        py.detach(|| files::save_ui_state(&self.dir, &s))
            .map_err(|e| not_saved(&e))
    }

    /// 寫「執行中」記號：回 `(上次正常結束?, 上次記號的 JSON 或 None)`。
    pub fn mark_running(&self, app: &str, version: &str) -> PyResult<(bool, Option<String>)> {
        // 走訪過的資料夾記在設定資料夾，下次開程式不必整個重讀（folder-scan §4）
        karastella_core::scan::remember_in(self.dir.path());
        match files::mark_running(&self.dir, self::app(app)?, version, SystemTime::now()) {
            Ok(PreviousRun::Clean) => Ok((true, None)),
            Ok(PreviousRun::Unclean(info)) => {
                Ok((false, info.map(|o| Json::Object(o).to_string())))
            }
            Err(e) => Err(not_saved(&e)),
        }
    }

    /// 暫時的進階開關（settings §8.16；Studio 啟動時叫一次，`crashed`＝上一次沒有正常結束）：
    /// 回 `off`、`on`、`expired_time`、`expired_crashes`，並套用到這次執行讀寫專案檔的上限。
    pub fn temporary_switches(&self, py: Python<'_>, crashed: bool) -> &'static str {
        py.detach(|| {
            karastella_core::settings::temporary::at_start(&self.dir, crashed, SystemTime::now())
                .as_str()
        })
    }

    /// 使用者字型資料夾（設定資料夾的 `fonts/`；design/font-library §1）。還沒有時也回這個位置（「開啟資料夾」前由呼叫端建）。
    pub fn fonts_dir(&self) -> PathBuf {
        karastella_core::fontlib::user_dir(&self.dir)
    }

    /// 「加入字型…」（font-library §3，FL-3）：確認是合格的字型、複製進使用者字型資料夾（同名不覆蓋，改成「名字 (2).ttf」），
    /// 回新的檔名。放開 GIL。失敗丟 `karastella.SaveFailed(代碼, 路徑, 細節)`：被拒是 `font.rejected`（細節是原因：
    /// `bad_font`、`unsupported`、`too_large`、`too_many`），讀不到原檔、寫不進去是沙箱的 `io.*`、`limit.file_size`。
    pub fn add_font(&self, py: Python<'_>, src: PathBuf) -> PyResult<String> {
        use karastella_core::fontlib::{AddError, add_font};
        use karastella_core::sandbox::ReadFailure;
        let r = py.detach(|| add_font(&self.dir, &src));
        r.map_err(|e| {
            let (code, path, detail) = match e {
                AddError::Rejected(why) => {
                    ("font.rejected".to_string(), src.clone(), why.to_string())
                }
                AddError::Read(ReadFailure::TooLarge { .. }) => (
                    "limit.file_size".to_string(),
                    src.clone(),
                    "too large".to_string(),
                ),
                AddError::Read(ReadFailure::Io(e)) => {
                    (e.code.to_string(), src.clone(), e.to_string())
                }
                AddError::Io(e) => (e.code.to_string(), self.fonts_dir(), e.to_string()),
            };
            crate::session::SaveFailed::new_err((code, path, detail))
        })
    }

    pub fn clear_running(&self, app: &str) -> PyResult<()> {
        files::clear_running(&self.dir, self::app(app)?).map_err(|e| not_saved(&e))
    }

    /// 清掉上次寫到一半就中斷（當掉、斷電）留下的暫存檔（sandbox-paths §3.2）：設定資料夾、工作目錄的最上層與
    /// `dirs`（最近存過檔的資料夾）。會列資料夾，在背景執行緒叫（釋放 GIL）。回傳刪了幾個。
    pub fn sweep_temps(
        &self,
        py: Python<'_>,
        workdir: Option<PathBuf>,
        dirs: Vec<PathBuf>,
    ) -> usize {
        let policy = karastella_core::sandbox::Policy {
            config_dir: Some(self.dir.path().to_path_buf()),
            broad_confirmed: true,
            ..Default::default()
        };
        py.detach(|| {
            self.dir.sweep_temps()
                + workdir.map_or(0, |w| {
                    karastella_core::sandbox::sweep_temps(&w, &policy, &dirs)
                })
        })
    }

    /// 選工作目錄之前的檢查（design/dialogs §3）：回 ok、missing、not_directory、settings_folder、
    /// program_folder、plugin_path、needs_confirm，或 `read_only:<細節>`。外掛搜尋路徑照這份設定算，
    /// 相對路徑以程式資料夾為準（同 CLI）。
    #[pyo3(signature = (path, broad_confirmed=false))]
    pub fn check_workdir(&self, path: PathBuf, broad_confirmed: bool) -> String {
        use karastella_core::sandbox::{Policy, WorkdirCheck, check_workdir};
        let program_dir = karastella_core::settings::location::program_dir();
        let loaded = store::load(&self.dir);
        let settings = karastella_core::settings::Settings::resolve(&[&loaded.layer]);
        let plugin_dirs = settings
            .plugins
            .search_paths
            .iter()
            .filter_map(|p| {
                let p = PathBuf::from(p);
                if p.is_absolute() {
                    Some(p)
                } else {
                    program_dir.as_ref().map(|d| d.join(p))
                }
            })
            .collect();
        let policy = Policy {
            config_dir: Some(self.dir.path().to_path_buf()),
            program_dir,
            plugin_dirs,
            broad_confirmed,
        };
        match check_workdir(&path, &policy) {
            WorkdirCheck::Ok => "ok".into(),
            WorkdirCheck::Missing => "missing".into(),
            WorkdirCheck::NotDirectory => "not_directory".into(),
            WorkdirCheck::Denied(why) => why.into(),
            WorkdirCheck::NeedsConfirm => "needs_confirm".into(),
            WorkdirCheck::ReadOnly(detail) => format!("read_only:{detail}"),
        }
    }

    /// 待決的自動存檔：回 `[(路徑, 工作階段 id, 加入時間)]` 與診斷 JSON。
    pub fn pending(&self) -> (Vec<(String, String, String)>, String) {
        let (list, d) = files::load_pending(&self.dir);
        (
            list.into_iter()
                .map(|p| (p.path, p.session_id, p.added_at))
                .collect(),
            diags(&d),
        )
    }

    pub fn pending_add(&self, path: &str, session_id: &str) -> PyResult<()> {
        files::add_pending(&self.dir, path, session_id, SystemTime::now())
            .map_err(|e| not_saved(&e))
    }

    pub fn pending_remove(&self, path: &str) -> PyResult<()> {
        files::remove_pending(&self.dir, path).map_err(|e| not_saved(&e))
    }

    /// 使用者自己開了 `path`、或指定了它當音檔：在別台主機上時記下那台主機（project-format §2）。
    pub fn host_used(&self, path: &str) -> PyResult<()> {
        files::remember_host(&self.dir, path).map_err(|e| not_saved(&e))
    }

    /// 檔案 `file` 裡寫的 `path` 可不可以直接去看：不在使用者沒有用過的主機上。
    #[pyo3(signature = (path, file=None))]
    pub fn may_look(&self, path: &str, file: Option<PathBuf>) -> bool {
        files::may_look(Some(&self.dir), path, file.as_deref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_and_values_convert_both_ways() {
        let j = json!({"a": [1, 2.5, "x", true], "b": {"c": 3}});
        let v = from_json(&j).unwrap_or(Value::Other);
        assert_eq!(to_json(&v), j);
        assert!(from_json(&json!({"a": null})).is_none());
    }
}
