//! 專案檔 `.kstproj`（project-format；改名前是 `.ktnproj`，照樣能開）。
//!
//! - 容器（zip、上限、路徑規則）在 [`container`]。
//! - `project.json` 用這裡的**穩定型別**（不直接拿核心內部的型別，重構不會在不知不覺中改到檔案格式）。
//!   頂層、`reading`、`history`、`work` 裡看不懂的鍵用 flatten 原樣帶著，存回時照寫（project-format §3）。
//! - `lyric` 是 IR（ir-reference §11）：寬鬆解析（[`lenient`]），看不懂的欄位照 IR-8 保留、存回時沒改過的物件照寫。
//! - 版本比這個程式新（`format_version`、`ir_version`）：唯讀開啟、列出原因。開檔時的辨識結果版本較新：不用它、原樣寫回。
//! - 結構規則（§6.1）不過：開檔與存檔都照它的表修補（[`repair`]）、列出改了什麼，照樣可以編輯；表以外修不了的才唯讀開啟。
//! - `source/` 存讀入時的原檔，`lyric.source.stored_as` 指到它、`sha256` 是它的雜湊。

pub mod audio;
pub mod autosave;
pub mod container;
pub mod hosts;
pub mod lenient;
mod repair;

pub use audio::AudioRef;
pub use autosave::AutosaveInfo;

/// 專案檔的副檔名（不含點；存檔一律用這個）。
pub const EXTENSION: &str = "kstproj";
/// 改名前的副檔名（docs/design/branding.md §3：照樣能開、不再用來存）。
pub const LEGACY_EXTENSION: &str = "ktnproj";

/// project.json 的格式識別字（存檔一律寫這個）。
pub const FORMAT_ID: &str = "karastella-project";
/// 改名前的格式識別字（照樣認得；改名前的版本打不開寫新識別字的檔）。
pub const LEGACY_FORMAT_ID: &str = "kotonoha-project";

/// 依副檔名看是不是專案檔（新舊兩種副檔名都認；不分大小寫）。內容另外用 [`looks_like_project`] 判斷。
#[must_use]
pub fn is_project_path(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|e| {
        e.eq_ignore_ascii_case(EXTENSION) || e.eq_ignore_ascii_case(LEGACY_EXTENSION)
    })
}

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::diag::{ArgValue, Diagnostic, Severity};
use crate::display::SongInterlude;
use crate::formats::read::ReadError;
use crate::ir::{Document, IR_VERSION, Id};

pub use container::{Container, Limits};

/// 容器的版本（project-format §2：`format_version`）。
pub const FORMAT_VERSION: u32 = 1;
/// 開檔時的辨識結果的版本（project-format §3）。
pub const RECOGNITION_VERSION: u32 = 1;

/// 讀音顯示（project-format §2 `reading.display`；reading-annotation §3）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadingDisplay {
    None,
    #[default]
    Ruby,
    DualLine,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct ReadingJson {
    #[serde(default)]
    display: ReadingDisplay,
    #[serde(flatten)]
    unknown: Map<String, Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct HistoryJson {
    #[serde(default)]
    enabled: bool,
    #[serde(flatten)]
    unknown: Map<String, Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct ViewJson {
    /// 不顯示的非主軌（「顯示翻譯軌」「顯示同時歌詞軌」取消勾選的；studio-ui §1.9）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    hidden: Vec<Id>,
    #[serde(flatten)]
    unknown: Map<String, Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct WorkJson {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    view: Option<ViewJson>,
    /// 快速匯出的記憶（匯出那一步）：先原樣帶著
    #[serde(default, skip_serializing_if = "Option::is_none")]
    quick_export: Option<Value>,
    /// 這個專案上次匯出的選擇（design/dialogs §3.1：匯出對話框一開始帶入的第一層）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_export: Option<Value>,
    /// 還沒處理的辨識建議（驗證那一步）：先原樣帶著
    #[serde(default, skip_serializing_if = "Option::is_none")]
    suggestions: Option<Value>,
    /// 開檔時的辨識結果
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recognition: Option<Value>,
    /// 自動存檔才有（[`autosave`]）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    autosave: Option<Value>,
    /// 這一首的間奏設定：`{ "gap_ms"?, "marks": [{ "line", "interlude" }] }`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    interlude: Option<Value>,
    /// 演唱者照表的順序決定第一位與顏色（singer-display V-3）：只有 true 才寫
    #[serde(default, skip_serializing_if = "Option::is_none")]
    singers_by_list: Option<Value>,
    /// 讀音的樁（只存在專案檔）：`[{ "word", "reading", "cuts": [字數…] }]`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reading_stakes: Option<Value>,
    #[serde(flatten)]
    unknown: Map<String, Value>,
}

/// 讀音的樁：（單位 id, 第幾份讀音）→ 讀音文字裡的切點（第幾個字之後；由小到大、不重複、在 1～字數−1 之間）。
pub type ReadingStakes = std::collections::BTreeMap<(Id, usize), Vec<usize>>;

/// `work.reading_stakes` 讀成 [`ReadingStakes`]：看得懂的那幾項照收；不是陣列時 None。
fn stakes_from_value(v: &Value) -> Option<ReadingStakes> {
    let a = v.as_array()?;
    let mut out = ReadingStakes::new();
    for x in a {
        let Some(word) = x
            .get("word")
            .and_then(Value::as_i64)
            .and_then(|w| Id::try_from(w).ok())
        else {
            continue;
        };
        let reading = x
            .get("reading")
            .and_then(Value::as_u64)
            .and_then(|r| usize::try_from(r).ok())
            .unwrap_or(0);
        let mut cuts: Vec<usize> = x
            .get("cuts")
            .and_then(Value::as_array)
            .map(|c| {
                c.iter()
                    .filter_map(Value::as_u64)
                    .filter_map(|n| usize::try_from(n).ok())
                    .filter(|&n| n > 0)
                    .collect()
            })
            .unwrap_or_default();
        cuts.sort_unstable();
        cuts.dedup();
        if !cuts.is_empty() {
            out.insert((word, reading), cuts);
        }
    }
    Some(out)
}

fn stakes_to_value(s: &ReadingStakes) -> Value {
    Value::Array(
        s.iter()
            .map(|((word, reading), cuts)| serde_json::json!({ "word": word, "reading": reading, "cuts": cuts }))
            .collect(),
    )
}

/// `work.interlude` 讀成 [`SongInterlude`]：看得懂的部分照收（門檻範圍外、標記的形狀不對的那一項略過）；不是物件時 None。
fn interlude_from_value(v: &Value) -> Option<SongInterlude> {
    let o = v.as_object()?;
    let gap_ms = o
        .get("gap_ms")
        .and_then(Value::as_i64)
        .and_then(SongInterlude::valid_gap);
    let marks = o
        .get("marks")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|m| {
                    let line = m.get("line").and_then(Value::as_i64)?;
                    let on = m.get("interlude").and_then(Value::as_bool)?;
                    Some((Id::try_from(line).ok()?, on))
                })
                .collect()
        })
        .unwrap_or_default();
    Some(SongInterlude { gap_ms, marks })
}

fn interlude_to_value(it: &SongInterlude) -> Value {
    let mut o = Map::new();
    if let Some(g) = it.gap_ms {
        o.insert("gap_ms".into(), Value::from(g));
    }
    o.insert(
        "marks".into(),
        Value::Array(
            it.marks
                .iter()
                .map(|(id, on)| serde_json::json!({ "line": id, "interlude": on }))
                .collect(),
        ),
    );
    Value::Object(o)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct ProjectJson {
    format: String,
    format_version: u32,
    lyric: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    audio: Option<Value>,
    #[serde(default)]
    reading: ReadingJson,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    settings: Map<String, Value>,
    #[serde(default)]
    history: HistoryJson,
    #[serde(default)]
    work: WorkJson,
    #[serde(flatten)]
    unknown: Map<String, Value>,
}

/// 為什麼只能檢視。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadOnly {
    /// 版本比這個程式新（`project.newer_version`）
    Newer,
    /// 解完之後結構規則不過（`struct.*`）
    Structure,
}

/// `work.suggestions` 裡略過了的那幾條：（代碼, 行）；看不懂的項目不算。
fn skipped_from_value(v: Option<&Value>) -> Vec<(String, Id)> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|x| x.get("skipped").and_then(Value::as_bool) == Some(true))
        .filter_map(|x| {
            let id = u32::try_from(x.get("line")?.as_u64()?).ok()?;
            Some((x.get("code")?.as_str()?.to_string(), Id::new(id)?))
        })
        .collect()
}

/// 寫回 `work.suggestions`：原本沒略過的（別的版本寫的）照留，略過的照現在的；都沒有時不寫。
fn suggestions_to_value(kept: Option<&Value>, skipped: &[(String, Id)]) -> Option<Value> {
    let mut out: Vec<Value> = kept
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|x| x.get("skipped").and_then(Value::as_bool) != Some(true))
        .cloned()
        .collect();
    out.extend(skipped.iter().map(
        |(code, line)| serde_json::json!({ "code": code, "line": line.get(), "skipped": true }),
    ));
    if out.is_empty() {
        // 看不懂的（不是陣列）照原樣帶著
        kept.filter(|v| !v.is_array()).cloned()
    } else {
        Some(Value::Array(out))
    }
}

/// 讀出來的專案。`kept` 是存回時要照寫、但這一版的 Studio 不碰的部分。
#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    pub doc: Document,
    /// 讀專案檔的診斷（`project.*`、`struct.*`）
    pub diagnostics: Vec<Diagnostic>,
    /// 只能檢視時的原因
    pub read_only: Option<ReadOnly>,
    /// 開檔時的辨識結果是較新版本的：不用它（照原樣寫回）
    pub recognition_newer: bool,
    unknowns: lenient::Unknowns,
    pub reading: ReadingDisplay,
    pub hidden: Vec<Id>,
    /// 開檔時的辨識結果（`work.recognition`；有自己的版本號）
    pub recognition: Option<Value>,
    /// 讀入時的原檔（`source/` 裡 `lyric.source.stored_as` 那一份）
    pub source: Option<Vec<u8>>,
    /// 音檔（project-format §2 `audio`）
    pub audio: Option<AudioRef>,
    /// 快速匯出記住的上次匯出（`work.quick_export`；design/dialogs §3）
    pub quick_export: Option<Value>,
    /// 這個專案上次匯出的選擇（`work.last_export`；design/dialogs §3.1）：`{ "format", "options" }`
    pub last_export: Option<Value>,
    /// 自動存檔的資訊（`work.autosave`；正常的專案檔沒有）
    pub autosave: Option<AutosaveInfo>,
    /// 這一首的間奏設定（`work.interlude`）
    pub interlude: SongInterlude,
    /// 演唱者照表的順序決定第一位與顏色（`work.singers_by_list`；singer-display V-3）
    pub singers_by_list: bool,
    /// 讀音的樁（`work.reading_stakes`；只存在專案檔）
    pub reading_stakes: ReadingStakes,
    /// 略過了的辨識建議：（代碼, 行）（`work.suggestions`；studio-ui §1.9）
    pub skipped_suggestions: Vec<(String, Id)>,
    kept: Kept,
}

/// 原樣帶著、存回時照寫的部分。
#[derive(Clone, Debug, Default, PartialEq)]
struct Kept {
    /// `audio` 不是物件時（看不懂）照原樣帶著
    audio: Option<Value>,
    settings: Map<String, Value>,
    history: HistoryJson,
    reading_unknown: Map<String, Value>,
    view_unknown: Map<String, Value>,
    quick_export: Option<Value>,
    suggestions: Option<Value>,
    /// `work.interlude` 看不懂（不是物件）時照原樣帶著；這一首的間奏設定是空的時才寫回
    interlude: Option<Value>,
    /// `work.reading_stakes` 看不懂（不是陣列）時照原樣帶著；沒有樁時才寫回
    reading_stakes: Option<Value>,
    work_unknown: Map<String, Value>,
    unknown: Map<String, Value>,
    container: Container,
}

fn bad_json(reason: &str, message: impl Into<String>) -> ReadError {
    ReadError {
        code: "project.bad_json".into(),
        args: [("reason".to_string(), ArgValue::from(reason))].into(),
        at: None,
        message: message.into(),
    }
}

/// 檔頭的 4 個位元組像 zip（專案檔）。
pub fn looks_like_project(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
}

/// 檔頭標籤（`@Ruby`、`[ti:]`…）原本接在後面的那一行已經刪掉或併掉時，改成沒有位置（和匯出一樣放在檔頭）。
/// 不然存出去的專案檔結構不對，下次開啟只能檢視。回改了哪幾個標籤。
fn settle_tags(doc: &mut Document) -> Vec<usize> {
    let lines: std::collections::HashSet<crate::ir::Id> = doc
        .tracks
        .iter()
        .flat_map(|t| t.lines.iter().map(|l| l.id))
        .collect();
    let mut moved = Vec::new();
    for (i, tag) in doc.meta.tags.iter_mut().enumerate() {
        if tag.after_line.is_some_and(|a| !lines.contains(&a)) {
            tag.after_line = None;
            moved.push(i);
        }
    }
    moved
}

/// 讀專案檔。
pub fn read(bytes: &[u8], limits: &Limits) -> Result<Project, ReadError> {
    let mut c = container::read(bytes, limits)?;
    let v: Value = serde_json::from_slice(&c.project_json)
        .map_err(|e| bad_json("syntax", format!("project.json: {e}")))?;
    let Value::Object(obj) = v else {
        return Err(bad_json("not_object", "project.json is not an object"));
    };
    if !matches!(
        obj.get("format").and_then(Value::as_str),
        Some(FORMAT_ID | LEGACY_FORMAT_ID)
    ) {
        return Err(bad_json("not_project", "not a Karastella project"));
    }
    if !obj.get("lyric").is_some_and(Value::is_object) {
        return Err(bad_json("no_lyric", "no lyric object"));
    }
    let p: ProjectJson = serde_json::from_value(Value::Object(obj))
        .map_err(|e| bad_json("syntax", format!("project.json: {e}")))?;
    let mut diagnostics = Vec::new();
    let newer = |component: &str, version: u64| {
        Diagnostic::new(
            Severity::Info,
            "project.newer_version",
            format!("the {component} was saved by a newer version ({version})"),
        )
        .arg("component", component)
        .arg("version", i64::try_from(version).unwrap_or(i64::MAX))
    };
    let mut read_only = None;
    if p.format_version > FORMAT_VERSION {
        diagnostics.push(newer("container", u64::from(p.format_version)));
        read_only = Some(ReadOnly::Newer);
    }
    let ir_version = p
        .lyric
        .get("ir_version")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if ir_version > u64::from(IR_VERSION) {
        diagnostics.push(newer("ir", ir_version));
        read_only = Some(ReadOnly::Newer);
    }
    let recognition_newer = p
        .work
        .recognition
        .as_ref()
        .and_then(|r| r.get("version"))
        .and_then(Value::as_u64)
        .is_some_and(|v| v > u64::from(RECOGNITION_VERSION));
    if recognition_newer {
        diagnostics.push(newer("recognition", 0));
    }
    let mut lyric = p.lyric;
    if ir_version > u64::from(IR_VERSION)
        && let Some(o) = lyric.as_object_mut()
    {
        // 較新版本只用來檢視（唯讀、不會存回）：照目前的版本盡量解出看得懂的部分
        o.insert("ir_version".into(), Value::from(IR_VERSION));
    }
    let decoded = lenient::decode(lyric);
    diagnostics.extend(decoded.diagnostics);
    let value = decoded
        .value
        .ok_or_else(|| bad_json("no_lyric", "lyric is not a usable object"))?;
    let mut doc: Document =
        serde_json::from_value(value).map_err(|e| bad_json("syntax", format!("lyric: {e}")))?;
    // 只改放到檔頭、不影響編輯：留一則資訊，不算結構錯誤（ir-reference §6.1）
    for i in settle_tags(&mut doc) {
        let mut d = Diagnostic::new(
            Severity::Info,
            "struct.dangling_ref",
            "after_line does not point to an existing line; the tag was moved to the header",
        )
        .arg("ref", "after_line");
        d.at = Some(crate::diag::Location {
            tag: u32::try_from(i).ok(),
            ..crate::diag::Location::default()
        });
        diagnostics.push(d);
    }
    // 其他的結構規則照表修補；修不了的（表以外的值）只能檢視
    if read_only.is_none() {
        diagnostics.extend(repair::repair(&mut doc));
    }
    let left = crate::validate::check_structure(&doc);
    if !left.is_empty() && read_only.is_none() {
        read_only = Some(ReadOnly::Structure);
    }
    diagnostics.extend(left);
    let source = doc
        .source
        .as_ref()
        .and_then(|s| s.stored_as.as_deref())
        .and_then(|name| c.sources.get(name).cloned());
    c.project_json.clear();
    let view = p.work.view.unwrap_or_default();
    Ok(Project {
        doc,
        diagnostics,
        read_only,
        recognition_newer,
        unknowns: decoded.unknowns,
        reading: p.reading.display,
        hidden: view.hidden,
        recognition: p.work.recognition,
        source,
        audio: p.audio.as_ref().and_then(AudioRef::from_value),
        quick_export: p.work.quick_export.clone().filter(usable_export),
        last_export: p.work.last_export.filter(export_choice),
        autosave: p.work.autosave.as_ref().and_then(AutosaveInfo::from_value),
        interlude: p
            .work
            .interlude
            .as_ref()
            .and_then(interlude_from_value)
            .unwrap_or_default(),
        singers_by_list: p
            .work
            .singers_by_list
            .as_ref()
            .and_then(Value::as_bool)
            .unwrap_or(false),
        reading_stakes: p
            .work
            .reading_stakes
            .as_ref()
            .and_then(stakes_from_value)
            .unwrap_or_default(),
        skipped_suggestions: skipped_from_value(p.work.suggestions.as_ref()),
        kept: Kept {
            audio: p.audio.filter(|v| !v.is_object()),
            settings: p.settings,
            history: p.history,
            reading_unknown: p.reading.unknown,
            view_unknown: view.unknown,
            quick_export: p.work.quick_export,
            suggestions: p.work.suggestions,
            interlude: p
                .work
                .interlude
                .filter(|v| interlude_from_value(v).is_none()),
            reading_stakes: p
                .work
                .reading_stakes
                .filter(|v| stakes_from_value(v).is_none()),
            work_unknown: p.work.unknown,
            unknown: p.unknown,
            container: c,
        },
    })
}

/// 讀一個檔時的大小上限：專案檔可以嵌入音檔，照專案檔自己的上限（project-format §2.1）；其他照設定的 `file_bytes`。
pub fn read_limit(path: &std::path::Path, file_bytes: u64) -> u64 {
    if is_project_path(path) {
        file_bytes.max(Limits::default().total_bytes)
    } else {
        file_bytes
    }
}

/// 嵌入的音檔：（名稱, 內容）。內容和文件的快照共用同一份。
pub type EmbeddedAudio = (String, std::sync::Arc<Vec<u8>>);

impl Project {
    /// 專案覆寫的設定（`settings`；settings §4）：照原樣，驗證在 [`crate::settings::parse_project`]。
    pub fn settings(&self) -> &serde_json::Map<String, Value> {
        &self.kept.settings
    }

    pub fn set_settings(&mut self, settings: serde_json::Map<String, Value>) {
        self.kept.settings = settings;
    }

    /// 新的專案（從歌詞檔或空白開始）：`source` 是讀入時的原檔（新增的是 None）。
    pub fn new(doc: Document, source: Option<Vec<u8>>) -> Project {
        Project {
            doc,
            diagnostics: Vec::new(),
            read_only: None,
            recognition_newer: false,
            unknowns: lenient::Unknowns::default(),
            reading: ReadingDisplay::default(),
            hidden: Vec::new(),
            recognition: None,
            source,
            audio: None,
            quick_export: None,
            last_export: None,
            autosave: None,
            interlude: SongInterlude::default(),
            singers_by_list: false,
            reading_stakes: ReadingStakes::new(),
            skipped_suggestions: Vec::new(),
            kept: Kept::default(),
        }
    }

    /// 專案檔裡嵌入的音檔：（名稱, 內容）。有好幾份時取和音檔參考同名的，沒有同名的取第一份。
    pub fn embedded_audio(&self) -> Option<EmbeddedAudio> {
        let all = &self.kept.container.audio;
        self.audio
            .as_ref()
            .and_then(AudioRef::file_name)
            .and_then(|n| all.get_key_value(&n))
            .or_else(|| all.iter().next())
            .map(|(k, v)| (k.clone(), v.clone()))
    }

    /// 換掉嵌入的音檔（None＝不嵌入）；別的份（這個版本沒在用的）照樣保留。名稱放不進 zip 時改叫 `audio.<副檔名>`。
    pub fn set_embedded_audio(&mut self, audio: Option<EmbeddedAudio>) {
        if let Some((old, _)) = self.embedded_audio() {
            self.kept.container.audio.remove(&old);
        }
        if let Some((name, bytes)) = audio {
            let name = if container::check_entry_name(&format!("audio/{name}")).is_ok()
                && !name.contains('/')
            {
                name
            } else {
                let ext: String = name
                    .rsplit_once('.')
                    .map(|(_, e)| e.chars().filter(char::is_ascii_alphanumeric).collect())
                    .unwrap_or_default();
                format!("audio.{}", if ext.is_empty() { "bin" } else { &ext })
            };
            self.kept.container.audio.insert(name, bytes);
        }
    }

    /// 只能檢視（版本較新，或結構規則不過）。
    pub fn read_only(&self) -> Option<ReadOnly> {
        self.read_only
    }

    /// 存檔前列出這次會丟的看不懂的欄位：（所屬物件的鍵, 欄位名稱）。
    pub fn would_drop(&self) -> Vec<(String, Vec<String>)> {
        match serde_json::to_value(&self.doc) {
            Ok(v) => self.unknowns.would_drop(&v),
            Err(_) => Vec::new(),
        }
    }

    /// 寫成專案檔的位元組。原檔放在 `source/`（名稱照原檔的副檔名），`lyric.source` 記名稱與雜湊；看不懂的欄位
    /// 照 IR-8 放回沒改過的物件。只能檢視的專案不寫（回英文說明）。
    pub fn write(&self, limits: &Limits) -> Result<Vec<u8>, String> {
        self.write_to(limits, None)
    }

    /// 同 [`Project::write`]；`dest` 是要存的位置（音檔的相對路徑照它重算）。
    pub fn write_to(
        &self,
        limits: &Limits,
        dest: Option<&std::path::Path>,
    ) -> Result<Vec<u8>, String> {
        if let Some(why) = self.read_only {
            return Err(format!("the project is read-only ({why:?})"));
        }
        let mut doc = self.doc.clone();
        settle_tags(&mut doc);
        repair::repair(&mut doc);
        let mut c = self.kept.container.clone();
        if let (Some(bytes), Some(src)) = (&self.source, doc.source.as_mut()) {
            let ext = src
                .file_name
                .as_deref()
                .and_then(|n| n.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()))
                .filter(|e| {
                    !e.is_empty() && e.len() <= 16 && e.chars().all(|ch| ch.is_ascii_alphanumeric())
                })
                .unwrap_or_else(|| "txt".into());
            let name = src
                .stored_as
                .clone()
                .unwrap_or_else(|| format!("original.{ext}"));
            src.stored_as = Some(name.clone());
            src.sha256 = Some(
                Sha256::digest(bytes)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect(),
            );
            c.sources.insert(name, bytes.clone());
        }
        let k = &self.kept;
        let mut view_unknown = k.view_unknown.clone();
        view_unknown.retain(|key, _| key != "hidden");
        let view = (!self.hidden.is_empty() || !view_unknown.is_empty()).then(|| ViewJson {
            hidden: self.hidden.clone(),
            unknown: view_unknown,
        });
        let pj = ProjectJson {
            format: FORMAT_ID.into(),
            format_version: FORMAT_VERSION,
            lyric: {
                let mut v = serde_json::to_value(&doc).map_err(|e| e.to_string())?;
                self.unknowns.merge_into(&mut v);
                v
            },
            audio: match &self.audio {
                Some(a) => Some(a.to_value(dest)),
                None => k.audio.clone(),
            },
            reading: ReadingJson {
                display: self.reading,
                unknown: k.reading_unknown.clone(),
            },
            settings: k.settings.clone(),
            history: k.history.clone(),
            work: WorkJson {
                view,
                quick_export: self.quick_export.clone(),
                last_export: self.last_export.clone(),
                suggestions: suggestions_to_value(
                    k.suggestions.as_ref(),
                    &self.skipped_suggestions,
                ),
                recognition: self.recognition.clone(),
                autosave: self.autosave.as_ref().map(AutosaveInfo::to_value),
                interlude: if self.interlude.is_empty() {
                    k.interlude.clone()
                } else {
                    Some(interlude_to_value(&self.interlude))
                },
                singers_by_list: self.singers_by_list.then_some(Value::Bool(true)),
                reading_stakes: if self.reading_stakes.is_empty() {
                    k.reading_stakes.clone()
                } else {
                    Some(stakes_to_value(&self.reading_stakes))
                },
                unknown: k.work_unknown.clone(),
            },
            unknown: k.unknown.clone(),
        };
        c.project_json = serde_json::to_vec_pretty(&pj).map_err(|e| e.to_string())?;
        container::write(&c, limits)
    }
}

/// 快速匯出記的位置（`path`）是不是工作目錄底下的相對路徑：專案檔可能是別人給的，帶著磁碟代號、根目錄或 `..` 的當作
/// 沒匯出過——畫面端會照它看檔案在不在、變過沒有，不能被帶到工作目錄外面。
fn inside_workdir(v: &Value) -> bool {
    use std::path::{Component, Path};
    v.get("path").and_then(Value::as_str).is_some_and(|p| {
        !p.is_empty()
            && !p.starts_with(['/', '\\'])
            && !(cfg!(windows) && p.contains(':'))
            && Path::new(p)
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
    })
}

/// 記住的匯出選擇：格式是字串、選項是一組（或沒有）。
fn export_choice(v: &Value) -> bool {
    v.get("format")
        .and_then(Value::as_str)
        .is_some_and(|f| !f.is_empty())
        && v.get("options")
            .is_none_or(|o| o.is_null() || o.is_object())
}

/// 快速匯出的紀錄能不能用：位置在工作目錄裡、每一欄的型別都對。手改過的、別人給的專案檔不合時當作沒匯出過，
/// 畫面端就不必每一欄都防。
fn usable_export(v: &Value) -> bool {
    let text = |x: &Value| x.is_null() || x.is_string();
    inside_workdir(v)
        && export_choice(v)
        && v.get("preset").is_none_or(text)
        && v.get("side")
            .is_none_or(|s| s.is_null() || s.as_object().is_some_and(|m| m.values().all(text)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::formats::FormatId;
    use crate::formats::read::ReadOptions;

    #[test]
    fn both_extensions_are_projects() {
        // 改名後存 .kstproj；改名前的 .ktnproj 照樣認得（docs/design/branding.md §3）
        use std::path::Path;
        assert!(is_project_path(Path::new("a.kstproj")));
        assert!(is_project_path(Path::new(r"D:\x\B.KSTPROJ")));
        assert!(is_project_path(Path::new("old.ktnproj")));
        assert!(!is_project_path(Path::new("song.lrc")));
        assert!(!is_project_path(Path::new("kstproj")));
        assert_eq!(autosave::file_name("abc"), "abc.kstproj");
    }

    #[test]
    fn a_quick_export_outside_the_working_folder_is_dropped() {
        let ok = |p: &str| inside_workdir(&serde_json::json!({ "path": p, "format": "a2" }));
        assert!(ok("song.lrc") && ok("out/歌/song.lrc"));
        for p in [
            "",
            "..",
            "../a.lrc",
            "out/../../a.lrc",
            "/etc/hosts",
            "\\\\host\\a.lrc",
        ] {
            assert!(!ok(p), "{p}");
        }
        #[cfg(windows)]
        for p in ["C:/a.lrc", "C:a.lrc", "a.lrc:stream"] {
            assert!(!ok(p), "{p}");
        }
        assert!(!inside_workdir(&serde_json::json!({ "format": "a2" })));
        assert!(!inside_workdir(&serde_json::json!("a.lrc")));
        // 讀進來：不合的當作沒匯出過，其他照讀
        let (d, bytes) = doc();
        let mut p = Project::new(d, Some(bytes));
        let limits = Limits::default();
        for (state, kept) in [
            (serde_json::json!({ "path": "a.lrc", "format": "a2" }), true),
            (
                serde_json::json!({ "path": "a.lrc", "format": "a2", "options": {}, "preset": null, "side": { "b.lrc": "0" } }),
                true,
            ),
            (
                serde_json::json!({ "path": "../a.lrc", "format": "a2" }),
                false,
            ),
            (serde_json::json!({ "path": "a.lrc" }), false),
            (serde_json::json!({ "path": "a.lrc", "format": 1 }), false),
            (
                serde_json::json!({ "path": "a.lrc", "format": "a2", "options": [1] }),
                false,
            ),
            (
                serde_json::json!({ "path": "a.lrc", "format": "a2", "preset": ["x"] }),
                false,
            ),
            (
                serde_json::json!({ "path": "a.lrc", "format": "a2", "side": "b" }),
                false,
            ),
        ] {
            p.quick_export = Some(state.clone());
            p.last_export = Some(state.clone());
            let back = read(&p.write(&limits).unwrap(), &limits).unwrap();
            assert_eq!(back.quick_export.is_some(), kept, "{state}");
            assert_eq!(back.last_export.is_some(), export_choice(&state), "{state}");
        }
    }

    fn doc() -> (Document, Vec<u8>) {
        // 合成的兩行，不是歌詞
        let bytes = b"[00:01.00]<00:01.00>a<00:01.50>b\n[00:03.00]<00:03.00>c\n".to_vec();
        let mut d = crate::formats::read_as(FormatId::A2, &bytes, &ReadOptions::default())
            .unwrap()
            .unwrap()
            .document;
        d.source.as_mut().unwrap().file_name = Some("song.lrc".into());
        (d, bytes)
    }

    #[test]
    fn save_and_reopen_is_identical() {
        let (d, bytes) = doc();
        let mut p = Project::new(d, Some(bytes.clone()));
        p.reading = ReadingDisplay::DualLine;
        p.hidden = vec![Id::new(7).unwrap()];
        p.recognition = Some(serde_json::json!({"version": 1, "items": []}));
        let file = p.write(&Limits::default()).unwrap();
        assert!(looks_like_project(&file));
        let back = read(&file, &Limits::default()).unwrap();
        assert_eq!(back.source.as_deref(), Some(bytes.as_slice()));
        let src = back.doc.source.as_ref().unwrap();
        assert_eq!(src.stored_as.as_deref(), Some("original.lrc"));
        assert_eq!(src.sha256.as_ref().map(String::len), Some(64));
        assert_eq!(back.reading, ReadingDisplay::DualLine);
        assert_eq!(back.hidden, p.hidden);
        assert_eq!(back.recognition, p.recognition);
        // 再存一次、再讀一次：完全相同（存讀穩定）
        let again = read(&back.write(&Limits::default()).unwrap(), &Limits::default()).unwrap();
        assert_eq!(again, back);
    }

    #[test]
    fn embedded_audio_round_trips_and_can_be_taken_out() {
        use std::sync::Arc;
        let (d, bytes) = doc();
        let mut p = Project::new(d, Some(bytes));
        assert!(p.embedded_audio().is_none());
        let audio = Arc::new((0..50_000u32).map(|i| (i % 251) as u8).collect::<Vec<_>>());
        p.set_embedded_audio(Some(("01 Song.flac".into(), audio.clone())));
        let file = p.write(&Limits::default()).unwrap();
        // 音檔不壓縮：檔案至少和音檔一樣大
        assert!(file.len() > audio.len());
        let mut back = read(&file, &Limits::default()).unwrap();
        assert_eq!(
            back.embedded_audio(),
            Some(("01 Song.flac".to_string(), audio.clone()))
        );
        // 換一份：舊的不留
        back.set_embedded_audio(Some(("other.mp3".into(), Arc::new(vec![1, 2, 3]))));
        assert_eq!(back.kept.container.audio.len(), 1);
        // 放不進 zip 的名稱
        back.set_embedded_audio(Some(("../a?.mp3".into(), audio)));
        assert_eq!(back.embedded_audio().unwrap().0, "audio.mp3");
        back.set_embedded_audio(None);
        let plain = read(&back.write(&Limits::default()).unwrap(), &Limits::default()).unwrap();
        assert!(plain.embedded_audio().is_none());
    }

    #[test]
    fn unknown_keys_and_files_are_kept() {
        let (d, bytes) = doc();
        let mut p = Project::new(d, Some(bytes));
        p.kept
            .unknown
            .insert("future".into(), serde_json::json!({"x": 1}));
        p.kept
            .work_unknown
            .insert("later".into(), serde_json::json!([1, 2]));
        p.kept
            .reading_unknown
            .insert("size".into(), serde_json::json!(3));
        p.kept
            .container
            .others
            .insert("notes/readme.txt".into(), b"keep".to_vec());
        let back = read(&p.write(&Limits::default()).unwrap(), &Limits::default()).unwrap();
        assert_eq!(
            back.kept.unknown.get("future"),
            Some(&serde_json::json!({"x": 1}))
        );
        assert_eq!(
            back.kept.work_unknown.get("later"),
            Some(&serde_json::json!([1, 2]))
        );
        assert_eq!(
            back.kept.reading_unknown.get("size"),
            Some(&serde_json::json!(3))
        );
        assert_eq!(
            back.kept
                .container
                .others
                .get("notes/readme.txt")
                .map(Vec::as_slice),
            Some(&b"keep"[..])
        );
    }

    /// 把 project.json 換成 `f` 改過的版本（測試用的手工專案檔）。
    fn tweak(file: &[u8], f: impl Fn(&mut Value)) -> Vec<u8> {
        let mut c = container::read(file, &Limits::default()).unwrap();
        let mut v: Value = serde_json::from_slice(&c.project_json).unwrap();
        f(&mut v);
        c.project_json = serde_json::to_vec(&v).unwrap();
        container::write(&c, &Limits::default()).unwrap()
    }

    #[test]
    fn unknown_lyric_fields_survive_and_are_listed_when_dropped() {
        let (d, bytes) = doc();
        let file = Project::new(d, Some(bytes))
            .write(&Limits::default())
            .unwrap();
        let file = tweak(&file, |v| {
            v["lyric"]["tracks"][0]["lines"][0]["future"] = serde_json::json!("keep me");
            v["lyric"]["meta"]["later"] = serde_json::json!(5);
        });
        let p = read(&file, &Limits::default()).unwrap();
        assert!(p.read_only().is_none());
        assert!(
            p.diagnostics
                .iter()
                .any(|d| d.code == "project.unknown_field")
        );
        assert!(p.would_drop().is_empty());
        // 沒改：原樣寫回
        let again = read(&p.write(&Limits::default()).unwrap(), &Limits::default()).unwrap();
        let back: Value = serde_json::from_slice(
            &container::read(
                &again.write(&Limits::default()).unwrap(),
                &Limits::default(),
            )
            .unwrap()
            .project_json,
        )
        .unwrap();
        assert_eq!(
            back["lyric"]["tracks"][0]["lines"][0]["future"],
            serde_json::json!("keep me")
        );
        assert_eq!(back["lyric"]["meta"]["later"], serde_json::json!(5));
        // 改了那一行自己的欄位：那一行上的看不懂欄位會丟，存檔前列得出來
        let mut changed = p.clone();
        changed.doc.tracks[0].lines[0].start = crate::ir::Ms::new(1234);
        assert_eq!(changed.would_drop().len(), 1);
    }

    /// 標籤寫在最後一行後面（`@Ruby` 最常見），那一行刪掉之後再存：重新開啟照樣能編輯，標籤還在；
    /// 已經存成那樣的檔也打得開。
    #[test]
    fn a_tag_after_a_deleted_line_does_not_lock_the_project() {
        let bytes = b"[00:01.00]a\n[00:03.00]c\n@Ruby1=a,b\n".to_vec();
        let mut d = crate::formats::read_as(FormatId::Spec, &bytes, &ReadOptions::default())
            .unwrap()
            .unwrap()
            .document;
        let last = d.tracks[0].lines.pop().unwrap().id;
        assert!(d.meta.tags.iter().any(|t| t.after_line == Some(last)));
        let file = Project::new(d, Some(bytes))
            .write(&Limits::default())
            .unwrap();
        let p = read(&file, &Limits::default()).unwrap();
        assert_eq!(p.read_only(), None, "{:?}", p.diagnostics);
        assert!(p.doc.meta.tags.iter().any(|t| t.key == "Ruby1"));
        // 舊的寫法存的
        let old = tweak(&file, |v| {
            for t in v["lyric"]["meta"]["tags"].as_array_mut().unwrap() {
                t["after_line"] = serde_json::json!(last.get());
            }
        });
        let p = read(&old, &Limits::default()).unwrap();
        assert_eq!(p.read_only(), None);
        assert!(
            p.diagnostics
                .iter()
                .any(|d| d.code == "struct.dangling_ref" && d.severity == Severity::Info)
        );
    }

    #[test]
    fn newer_or_broken_projects_are_read_only() {
        let (d, bytes) = doc();
        let file = Project::new(d, Some(bytes))
            .write(&Limits::default())
            .unwrap();
        let newer = read(
            &tweak(&file, |v| v["format_version"] = serde_json::json!(99)),
            &Limits::default(),
        )
        .unwrap();
        assert_eq!(newer.read_only(), Some(ReadOnly::Newer));
        assert!(newer.write(&Limits::default()).is_err());
        let newer_ir = read(
            &tweak(&file, |v| v["lyric"]["ir_version"] = serde_json::json!(2)),
            &Limits::default(),
        )
        .unwrap();
        assert_eq!(newer_ir.read_only(), Some(ReadOnly::Newer));
        // 兩條主軌：第二條起改成同時歌詞軌，照樣可以編輯
        let broken = read(
            &tweak(&file, |v| {
                let t = v["lyric"]["tracks"][0].clone();
                let mut t2 = t.clone();
                t2["id"] = serde_json::json!(900);
                t2["lines"] = serde_json::json!([]);
                v["lyric"]["tracks"] = serde_json::json!([t, t2]);
            }),
            &Limits::default(),
        )
        .unwrap();
        assert_eq!(broken.read_only(), None);
        let roles: Vec<_> = broken.doc.tracks.iter().map(|t| t.role).collect();
        assert_eq!(
            roles,
            [
                crate::ir::TrackRole::Main,
                crate::ir::TrackRole::Simultaneous
            ]
        );
        assert!(
            broken
                .diagnostics
                .iter()
                .any(|d| d.code.starts_with("struct."))
        );
        // 辨識結果的版本較新：照樣可以編輯，結果原樣寫回
        let rec = read(
            &tweak(&file, |v| {
                v["work"]["recognition"] = serde_json::json!({"version": 9, "x": 1})
            }),
            &Limits::default(),
        )
        .unwrap();
        assert!(rec.read_only().is_none() && rec.recognition_newer);
        let back = read(&rec.write(&Limits::default()).unwrap(), &Limits::default()).unwrap();
        assert_eq!(
            back.recognition,
            Some(serde_json::json!({"version": 9, "x": 1}))
        );
    }

    #[test]
    fn rejects_non_projects() {
        let c = |json: &str| {
            let cont = Container {
                project_json: json.as_bytes().to_vec(),
                ..Container::default()
            };
            read(
                &container::write(&cont, &Limits::default()).unwrap(),
                &Limits::default(),
            )
            .unwrap_err()
            .args
            .get("reason")
            .cloned()
        };
        assert_eq!(c("{oops"), Some(ArgValue::from("syntax")));
        assert_eq!(c("[1]"), Some(ArgValue::from("not_object")));
        assert_eq!(
            c(r#"{"format":"other"}"#),
            Some(ArgValue::from("not_project"))
        );
        // 新舊兩種格式識別字都認：都走到下一個檢查
        assert_eq!(
            c(r#"{"format":"kotonoha-project","format_version":1}"#),
            Some(ArgValue::from("no_lyric"))
        );
        assert_eq!(
            c(r#"{"format":"karastella-project","format_version":1}"#),
            Some(ArgValue::from("no_lyric"))
        );
    }
}
