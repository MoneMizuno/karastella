//! 設定（`docs/spec/settings.md`）：`karastella.toml` 的讀取、驗證、分層與寫回（改名前的 `kotonoha.toml` 由 `migrate` 複製過來）。
//!
//! - 讀（§3、§5）：外部資料。大小上限 1 MB、UTF-8（容許開頭的 BOM）；解析不了當作損壞，
//!   不認得的鍵保留不刪，型別或範圍不合的那一個鍵當作沒有。
//! - 分層（§4）：內建預設 ← 使用者全域 ← 專案；專案只能覆寫打 ✓ 的鍵。
//! - 寫（§6）：加鎖 → 重讀 → 只合併這次改動的鍵 → 暫存檔加改名；保留註解與順序（[`edit`]）。
//! - 位置（§2）：[`location`]。
//!
//! CLI 不讀設定檔，加 `--config <檔>` 才讀。

pub mod defaults;
pub mod edit;
pub mod files;
pub mod location;
pub mod migrate;
pub mod schema;
pub mod store;
pub mod temporary;

use std::collections::BTreeMap;

use encoding_rs::{Encoding, UTF_8};

use crate::diag::{Diagnostic, Severity};
use crate::formats::FormatId;
use crate::formats::read::{Limits, ReadOptions};
use crate::formats::write::{
    AssKaraoke, AssStyles, Decimals, LineEnding, OffsetOutput, PrefixOutput, ReadingOutput,
    SimultaneousOutput, SubtitleLayout, TrailingSpace, TranslationOutput, WriteOptions,
};
use schema::{Kind, Table};

/// 設定檔的大小上限（§3）。
pub const MAX_BYTES: u64 = 1024 * 1024;
/// 程式認得的設定檔格式版本（§7）。
pub const SETTINGS_VERSION: i64 = 1;
/// 設定檔名（§2）。
pub const FILE_NAME: &str = "karastella.toml";

/// 設定的值（TOML 或專案檔 JSON 讀進來的）。
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    List(Vec<Value>),
    Table(BTreeMap<String, Value>),
    /// TOML 的日期時間：沒有鍵用得到，一律算型別不合。
    Other,
}

impl Value {
    fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
}

/// 鍵的路徑（例：`["output", "format"]`、`["plugins", "options", "ext:a:b", "read", "unit"]`）。
pub type KeyPath = Vec<String>;

fn dotted(path: &[String]) -> String {
    path.join(".")
}

/// 一層設定：驗證過、認得的鍵。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layer {
    pub values: BTreeMap<KeyPath, Value>,
}

impl Layer {
    pub fn get(&self, path: &[&str]) -> Option<&Value> {
        let key: KeyPath = path.iter().map(|s| (*s).to_string()).collect();
        self.values.get(&key)
    }
}

/// 設定從哪裡來（`settings.unknown_key` 的 `source`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// `karastella.toml`（或 CLI 的 `--config`）。
    Global,
    /// 專案檔的 `settings`。
    Project,
}

impl Source {
    fn name(self) -> &'static str {
        match self {
            Source::Global => "global",
            Source::Project => "project",
        }
    }
}

/// 設定檔整體的狀態（§5）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileState {
    Ok,
    /// 損壞（解析不了、太大、不是 UTF-8）：用內建預設，不覆寫壞檔。
    Corrupt,
    /// 較新版本的程式存的：照認得的鍵讀，不寫回。
    Newer,
}

/// 讀一層設定的結果。
#[derive(Clone, Debug)]
pub struct Loaded {
    pub layer: Layer,
    pub state: FileState,
    pub diagnostics: Vec<Diagnostic>,
}

pub(crate) fn corrupt(line: Option<usize>, why: &str) -> Loaded {
    let mut d = Diagnostic::new(
        Severity::Error,
        "settings.corrupt",
        format!(
            "the settings file is damaged ({why}); built-in defaults are used and the file is not overwritten"
        ),
    );
    if let Some(l) = line {
        d = d.arg("line", i64::try_from(l).unwrap_or(i64::MAX));
    }
    Loaded {
        layer: Layer::default(),
        state: FileState::Corrupt,
        diagnostics: vec![d],
    }
}

/// 讀 `karastella.toml` 的內容（§3、§5）。
pub fn parse_global(bytes: &[u8]) -> Loaded {
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_BYTES {
        return corrupt(None, "larger than 1 MB");
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let Ok(text) = std::str::from_utf8(bytes) else {
        return corrupt(None, "not UTF-8");
    };
    let doc = match text.parse::<toml_edit::DocumentMut>() {
        Ok(d) => d,
        Err(e) => {
            let line = e
                .span()
                .map(|r| text[..r.start.min(text.len())].matches('\n').count() + 1);
            return corrupt(line, "not valid TOML");
        }
    };
    let root = match edit::item_to_value(doc.as_item()) {
        Value::Table(t) => t,
        _ => BTreeMap::new(),
    };
    let mut out = Validator::new(Source::Global);
    let mut state = FileState::Ok;
    for (name, v) in &root {
        if name == "settings_version" {
            match v {
                Value::Int(n) if *n > SETTINGS_VERSION => {
                    state = FileState::Newer;
                    out.diags.push(Diagnostic::new(
                        Severity::Warning,
                        "settings.newer_version",
                        "the settings file was saved by a newer version; it is read but not written back",
                    ));
                }
                Value::Int(n) if *n >= 1 => {}
                _ => out.invalid(&["settings_version".to_string()]),
            }
            continue;
        }
        out.top(name, v);
    }
    Loaded {
        layer: out.layer,
        state,
        diagnostics: out.diags,
    }
}

/// 讀專案檔的 `settings`（§4）：JSON 物件，照 TOML 的表格巢狀。
pub fn parse_project(json: &serde_json::Value) -> Loaded {
    let mut out = Validator::new(Source::Project);
    match json_to_value(json) {
        Value::Table(root) => {
            for (name, v) in &root {
                out.top(name, v);
            }
        }
        _ => out.invalid(&["settings".to_string()]),
    }
    Loaded {
        layer: out.layer,
        state: FileState::Ok,
        diagnostics: out.diags,
    }
}

fn json_to_value(v: &serde_json::Value) -> Value {
    match v {
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::Number(n) => match n.as_i64() {
            Some(i) => Value::Int(i),
            None => n.as_f64().map_or(Value::Other, Value::Float),
        },
        serde_json::Value::String(s) => Value::Str(s.clone()),
        serde_json::Value::Array(a) => Value::List(a.iter().map(json_to_value).collect()),
        serde_json::Value::Object(o) => Value::Table(
            o.iter()
                .map(|(k, v)| (k.clone(), json_to_value(v)))
                .collect(),
        ),
        serde_json::Value::Null => Value::Other,
    }
}

/// 驗證一層設定（§5）。
struct Validator {
    source: Source,
    layer: Layer,
    diags: Vec<Diagnostic>,
}

impl Validator {
    fn new(source: Source) -> Validator {
        Validator {
            source,
            layer: Layer::default(),
            diags: Vec::new(),
        }
    }

    fn unknown(&mut self, path: &[String]) {
        self.diags.push(
            Diagnostic::new(
                Severity::Info,
                "settings.unknown_key",
                format!("unknown setting `{}` is kept but not used", dotted(path)),
            )
            .arg("key", dotted(path))
            .arg("source", self.source.name()),
        );
    }

    fn invalid(&mut self, path: &[String]) {
        self.diags.push(
            Diagnostic::new(
                Severity::Warning,
                "settings.invalid_value",
                format!(
                    "the value of `{}` is not valid; the default is used",
                    dotted(path)
                ),
            )
            .arg("key", dotted(path)),
        );
    }

    fn top(&mut self, name: &str, v: &Value) {
        let path = vec![name.to_string()];
        let Some(kind) = schema::table(name) else {
            self.unknown(&path);
            return;
        };
        let Value::Table(t) = v else {
            self.invalid(&path);
            return;
        };
        if kind == Table::Open {
            if self.source == Source::Project {
                self.unknown(&path);
            } else {
                self.layer.values.insert(path, v.clone());
            }
            return;
        }
        for (k, kv) in t {
            let p = vec![name.to_string(), k.clone()];
            match (name, k.as_str()) {
                ("conventions", "profiles") => self.profiles(kv),
                ("plugins", "options") => self.plugin_options(kv),
                ("reminders", _) => {
                    if !schema::is_plain_name(k) || self.source == Source::Project {
                        self.unknown(&p);
                    } else if matches!(kv.as_str(), Some("ask" | "never")) {
                        self.layer.values.insert(p, kv.clone());
                    } else {
                        self.invalid(&p);
                    }
                }
                ("shortcuts", action) if action != "tap_keys" => {
                    if !is_action_id(action) || self.source == Source::Project {
                        self.unknown(&p);
                    } else if let Some(v) = check(
                        Kind::StrList {
                            max_items: 4,
                            max_chars: 64,
                        },
                        kv,
                    ) {
                        self.layer.values.insert(p, v);
                    } else {
                        self.invalid(&p);
                    }
                }
                _ => self.fixed(name, k, kv),
            }
        }
    }

    fn fixed(&mut self, table: &str, name: &str, v: &Value) {
        let p = vec![table.to_string(), name.to_string()];
        let Some(key) = schema::key(table, name) else {
            self.unknown(&p);
            return;
        };
        if self.source == Source::Project && !key.project {
            self.unknown(&p);
            return;
        }
        match check(key.kind, v) {
            Some(v) => {
                self.layer.values.insert(p, v);
            }
            None => self.invalid(&p),
        }
    }

    fn profiles(&mut self, v: &Value) {
        let base = vec!["conventions".to_string(), "profiles".to_string()];
        if self.source == Source::Project {
            self.unknown(&base);
            return;
        }
        let Value::Table(t) = v else {
            self.invalid(&base);
            return;
        };
        for (i, (pname, pv)) in t.iter().enumerate() {
            let mut p = base.clone();
            p.push(pname.clone());
            let len = pname.chars().count();
            let Value::Table(entries) = pv else {
                self.invalid(&p);
                continue;
            };
            if i >= 32 || len == 0 || len > 64 || pname == "default" {
                self.invalid(&p);
                continue;
            }
            for (k, kv) in entries {
                let mut kp = p.clone();
                kp.push(k.clone());
                match schema::profile_key(k) {
                    Some(key) => match check(key.kind, kv) {
                        Some(v) => {
                            self.layer.values.insert(kp, v);
                        }
                        None => self.invalid(&kp),
                    },
                    None => self.unknown(&kp),
                }
            }
        }
    }

    fn plugin_options(&mut self, v: &Value) {
        let base = vec!["plugins".to_string(), "options".to_string()];
        if self.source == Source::Project {
            self.unknown(&base);
            return;
        }
        let Value::Table(t) = v else {
            self.invalid(&base);
            return;
        };
        for (fid, fv) in t {
            let mut p = base.clone();
            p.push(fid.clone());
            if !fid.starts_with("ext:") || !schema::is_format(fid) {
                self.unknown(&p);
                continue;
            }
            let Value::Table(dirs) = fv else {
                self.invalid(&p);
                continue;
            };
            for (dir, dv) in dirs {
                let mut dp = p.clone();
                dp.push(dir.clone());
                if dir != "read" && dir != "write" {
                    self.unknown(&dp);
                    continue;
                }
                let Value::Table(opts) = dv else {
                    self.invalid(&dp);
                    continue;
                };
                for (key, ov) in opts {
                    let mut op = dp.clone();
                    op.push(key.clone());
                    let scalar_ok = match ov {
                        Value::Bool(_) | Value::Int(_) => true,
                        Value::Str(s) => s.chars().count() <= 32,
                        _ => false,
                    };
                    if key.len() > 32 || !schema::is_plain_name(key) {
                        self.unknown(&op);
                    } else if scalar_ok {
                        self.layer.values.insert(op, ov.clone());
                    } else {
                        self.invalid(&op);
                    }
                }
            }
        }
    }
}

/// QAction ID（studio-ui）：英文字母開頭，英數字、`.`、`_`，最長 128 字。
fn is_action_id(s: &str) -> bool {
    s.len() <= 128
        && s.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_')
}

fn str_ok(s: &str, min: usize, max: usize) -> bool {
    let n = s.chars().count();
    n >= min && n <= max && !s.contains('\0')
}

/// 照種類檢查一個值；合格就回傳（正規化後的）值。
pub fn check(kind: Kind, v: &Value) -> Option<Value> {
    let ok = match (kind, v) {
        (Kind::Bool, Value::Bool(_)) => true,
        (Kind::Int { min, max }, Value::Int(n)) => *n >= min && *n <= max,
        (Kind::IntAny, Value::Int(n)) => *n >= 0 && *n <= i64::from(i32::MAX),
        (Kind::Num { min, max }, Value::Int(n)) => {
            #[allow(clippy::cast_precision_loss)]
            let f = *n as f64;
            f >= min && f <= max
        }
        (Kind::Num { min, max }, Value::Float(f)) => f.is_finite() && *f >= min && *f <= max,
        (Kind::Enum(vals), Value::Str(s)) => vals.contains(&s.as_str()),
        (Kind::AutoInt { .. }, Value::Str(s)) => s == "auto",
        (Kind::AutoInt { min, max }, Value::Int(n)) => *n >= min && *n <= max,
        (Kind::AutoBool, Value::Str(s)) => s == "auto",
        (Kind::AutoBool, Value::Bool(_)) => true,
        (
            Kind::Str {
                min_chars,
                max_chars,
            },
            Value::Str(s),
        ) => str_ok(s, min_chars, max_chars),
        (
            Kind::StrList {
                max_items,
                max_chars,
            },
            Value::List(items),
        ) => {
            items.len() <= max_items
                && items
                    .iter()
                    .all(|x| x.as_str().is_some_and(|s| str_ok(s, 1, max_chars)))
        }
        (Kind::EnumList(vals), Value::List(items)) => {
            let mut seen = Vec::new();
            items.iter().all(|x| match x.as_str() {
                Some(s) if vals.contains(&s) && !seen.contains(&s) => {
                    seen.push(s);
                    true
                }
                _ => false,
            })
        }
        (Kind::Label, Value::Str(s)) => crate::encoding::parse_label(s).is_some(),
        (Kind::Format, Value::Str(s)) => schema::is_format(s),
        (Kind::Path, Value::Str(s)) => str_ok(s, 1, schema::MAX_STR),
        (Kind::PathList { max_items }, Value::List(items)) => {
            items.len() <= max_items
                && items
                    .iter()
                    .all(|x| x.as_str().is_some_and(|s| str_ok(s, 1, schema::MAX_STR)))
        }
        (Kind::BoolTable, Value::Table(t)) => {
            t.len() <= schema::MAX_ITEMS
                && t.iter()
                    .all(|(k, v)| schema::is_plain_name(k) && matches!(v, Value::Bool(_)))
        }
        (Kind::Any, Value::Other) => false,
        (Kind::Any, _) => true,
        _ => false,
    };
    ok.then(|| v.clone())
}

// ---------------------------------------------------------------- 分層與核心用到的值

/// 核心（讀寫、辨識、CLI）用到的設定，已照分層取值（§4）。
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub output: Output,
    pub conventions: Conventions,
    /// `[metadata] artist_separators`。
    pub artist_separators: Vec<String>,
    /// `[metadata] artist_join_separator`。
    pub artist_join: crate::formats::write::JoinSep,
    /// `[timing] last_word_cap_ms`。
    pub last_word_cap_ms: i64,
    pub limits: Limits,
    /// `[limits] split_time_ms`（自動分軌的時間上限；Studio 與桌面歌詞用）。
    pub split_time_ms: u64,
    pub plugins: Plugins,
}

/// `[output]`（§8.2）。`None` 的欄位是「照格式或照來源」。
#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub format: String,
    pub reading_output: ReadingOutput,
    pub reading_bracket: bool,
    pub dual_fold: bool,
    pub translation: TranslationOutput,
    pub subtitle_layout: Option<SubtitleLayout>,
    pub simultaneous: SimultaneousOutput,
    pub singer_prefix: PrefixOutput,
    pub emphasis_bold: bool,
    pub offset: OffsetOutput,
    pub decimals: Decimals,
    pub decimals_dot: Decimals,
    pub encoding: &'static Encoding,
    /// `None`＝自動（ASS 帶、其他不帶）。
    pub bom: Option<bool>,
    pub newline: LineEnding,
    pub line_end_guard_space: bool,
    pub line_trailing_space: TrailingSpace,
    pub fix_player: bool,
    pub lang_tags: bool,
    pub ass_styles: Option<AssStyles>,
    pub ass_karaoke: Option<AssKaraoke>,
}

/// `[conventions]`（§8.3）的辨識選項。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conventions {
    pub recognize_info: bool,
    pub end_marker_words: Vec<String>,
    /// 演唱者前綴裡當「全員」的名字
    pub all_names: Vec<String>,
    pub recognize_prefix: bool,
    pub recognize_split: bool,
    pub recognize_position_fill: bool,
    pub recognize_layers: bool,
}

/// `[plugins]`（§8.12）。
#[derive(Clone, Debug, PartialEq)]
pub struct Plugins {
    pub search_paths: Vec<String>,
    pub disabled: Vec<String>,
    /// 讀寫每次呼叫的計算量（單位：百萬 fuel；extension-and-abi §2.6）。
    pub call_budget: i64,
    /// sniff 每次呼叫的計算量（單位：百萬 fuel）。
    pub sniff_budget: i64,
    pub memory_limit_mb: i64,
    /// `options."<FormatId>".read`、`.write`（§8.12）：FormatId → `read.<鍵>`／`write.<鍵>` → 值。
    /// 值的型別在用到時照描述檔檢查（設定模組不知道外掛宣告了什麼）。
    pub options: BTreeMap<String, BTreeMap<String, Value>>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings::resolve(&[])
    }
}

/// `[plugins.options."<FormatId>".read|write]` 的值：上層蓋下層（專案檔不能有這個表，§8.12）。
fn plugin_options(layers: &[&Layer]) -> BTreeMap<String, BTreeMap<String, Value>> {
    let mut out: BTreeMap<String, BTreeMap<String, Value>> = BTreeMap::new();
    for layer in layers {
        for (path, v) in &layer.values {
            if let [a, b, fid, dir, key] = path.as_slice()
                && a == "plugins"
                && b == "options"
            {
                out.entry(fid.clone())
                    .or_default()
                    .insert(format!("{dir}.{key}"), v.clone());
            }
        }
    }
    out
}

/// 從上層往下找第一個有值的（`layers` 是低到高：全域、專案）。
struct Lookup<'a> {
    layers: &'a [&'a Layer],
}

impl Lookup<'_> {
    fn get(&self, table: &str, name: &str) -> Option<&Value> {
        let key = vec![table.to_string(), name.to_string()];
        self.layers.iter().rev().find_map(|l| l.values.get(&key))
    }
    fn bool(&self, table: &str, name: &str, d: bool) -> bool {
        match self.get(table, name) {
            Some(Value::Bool(b)) => *b,
            _ => d,
        }
    }
    fn int(&self, table: &str, name: &str, d: i64) -> i64 {
        match self.get(table, name) {
            Some(Value::Int(n)) => *n,
            _ => d,
        }
    }
    fn str(&self, table: &str, name: &str) -> Option<&str> {
        self.get(table, name).and_then(Value::as_str)
    }
    fn list(&self, table: &str, name: &str) -> Option<Vec<String>> {
        match self.get(table, name) {
            Some(Value::List(items)) => Some(
                items
                    .iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect(),
            ),
            _ => None,
        }
    }
    fn decimals(&self, name: &str) -> Decimals {
        match self.get("output", name) {
            Some(Value::Int(n)) => u8::try_from(*n).map_or(Decimals::Auto, Decimals::Fixed),
            _ => Decimals::Auto,
        }
    }
}

impl Settings {
    /// 照分層取值（§4）：`layers` 由低到高（全域、專案）；沒有的用內建預設（§8）。
    pub fn resolve(layers: &[&Layer]) -> Settings {
        let l = Lookup { layers };
        let o = |name: &str| l.str("output", name);
        let defaults = Limits::default();
        let mb = |name: &str, d: i64| u64::try_from(l.int("limits", name, d)).unwrap_or(0);
        Settings {
            output: Output {
                format: o("format").unwrap_or("a2").to_string(),
                reading_output: match o("reading_output") {
                    Some("dual_line") => ReadingOutput::DualLine,
                    Some("both") => ReadingOutput::Both,
                    Some("none") => ReadingOutput::None,
                    _ => ReadingOutput::Ruby,
                },
                reading_bracket: l.bool("output", "reading_bracket", false),
                dual_fold: l.bool("output", "dual_fold", false),
                translation: match o("translation") {
                    Some("separate") => TranslationOutput::Separate,
                    Some("none") => TranslationOutput::None,
                    _ => TranslationOutput::Inline,
                },
                subtitle_layout: match o("subtitle_layout") {
                    Some("same") => Some(SubtitleLayout::Same),
                    Some("separate") => Some(SubtitleLayout::Separate),
                    _ => None,
                },
                simultaneous: match o("simultaneous") {
                    Some("none") => SimultaneousOutput::None,
                    _ => SimultaneousOutput::Insert,
                },
                singer_prefix: match o("singer_prefix") {
                    Some("rebuild") => PrefixOutput::Rebuild,
                    Some("none") => PrefixOutput::None,
                    _ => PrefixOutput::Keep,
                },
                emphasis_bold: l.bool("output", "emphasis_bold", false),
                offset: match o("offset") {
                    Some("apply") => OffsetOutput::Apply,
                    _ => OffsetOutput::KeepTag,
                },
                decimals: l.decimals("decimals"),
                decimals_dot: l.decimals("decimals_dot"),
                encoding: o("encoding")
                    .and_then(crate::encoding::parse_label)
                    .unwrap_or(UTF_8),
                bom: match l.get("output", "bom") {
                    Some(Value::Bool(b)) => Some(*b),
                    _ => None,
                },
                newline: match o("newline") {
                    Some("crlf") => LineEnding::Crlf,
                    Some("cr") => LineEnding::Cr,
                    _ => LineEnding::Lf,
                },
                line_end_guard_space: l.bool("output", "line_end_guard_space", false),
                line_trailing_space: match o("line_trailing_space") {
                    Some("add") => TrailingSpace::Add,
                    Some("strip") => TrailingSpace::Strip,
                    _ => TrailingSpace::Keep,
                },
                fix_player: l.bool("output", "fix_player", false),
                lang_tags: l.bool("output", "lang_tags", false),
                ass_styles: match o("ass_styles") {
                    Some("keep") => Some(AssStyles::Keep),
                    Some("tool") => Some(AssStyles::Tool),
                    _ => None,
                },
                ass_karaoke: match o("ass_karaoke") {
                    Some("keep") => Some(AssKaraoke::Keep),
                    Some("kf") => Some(AssKaraoke::Kf),
                    Some("k") => Some(AssKaraoke::K),
                    Some("ko") => Some(AssKaraoke::Ko),
                    _ => None,
                },
            },
            conventions: Conventions {
                recognize_info: l.bool("conventions", "recognize_info", true),
                end_marker_words: l
                    .list("conventions", "end_marker_words")
                    .unwrap_or_else(|| {
                        crate::recognize::END_WORDS
                            .iter()
                            .map(|s| (*s).to_string())
                            .collect()
                    }),
                all_names: l.list("conventions", "all_names").unwrap_or_else(|| {
                    crate::recognize::ALL_NAMES
                        .iter()
                        .map(|s| (*s).to_string())
                        .collect()
                }),
                recognize_prefix: l.bool("conventions", "recognize_prefix", true),
                recognize_split: l.bool("conventions", "recognize_split", true),
                recognize_position_fill: l.bool("conventions", "recognize_position_fill", true),
                recognize_layers: l.bool("conventions", "recognize_layers", true),
            },
            artist_separators: l
                .list("metadata", "artist_separators")
                .unwrap_or_else(|| ReadOptions::default().artist_separators),
            artist_join: l
                .str("metadata", "artist_join_separator")
                .and_then(crate::formats::write::JoinSep::new)
                .unwrap_or(crate::formats::write::JoinSep::DEFAULT),
            last_word_cap_ms: l.int(
                "timing",
                "last_word_cap_ms",
                crate::time::TimeContext::DEFAULT_CAP_MS,
            ),
            limits: Limits {
                file_bytes: mb("file_mb", 32) * 1024 * 1024,
                line_count: usize::try_from(l.int("limits", "lines", 100_000))
                    .unwrap_or(defaults.line_count),
                unit_count: usize::try_from(l.int("limits", "units", 2_000_000))
                    .unwrap_or(defaults.unit_count),
                line_bytes: usize::try_from(l.int("limits", "line_kb", 64) * 1024)
                    .unwrap_or(defaults.line_bytes),
                timeout: std::time::Duration::from_millis(mb("read_time_ms", 2000)),
                diags_per_code: usize::try_from(l.int("limits", "diagnostics_per_code", 200))
                    .unwrap_or(defaults.diags_per_code),
            },
            split_time_ms: mb("split_time_ms", 2000),
            plugins: Plugins {
                search_paths: l
                    .list("plugins", "search_paths")
                    .unwrap_or_else(|| vec!["extensions".to_string()]),
                disabled: l.list("plugins", "disabled").unwrap_or_default(),
                call_budget: l.int("plugins", "call_budget", 2000),
                sniff_budget: l.int("plugins", "sniff_budget", 50),
                memory_limit_mb: l.int("plugins", "memory_limit_mb", 256),
                options: plugin_options(layers),
            },
        }
    }

    /// 新文件的寫檔選項（§8.2；formats/README §8.2）。讀音輸出照 SRT 與 ASS 的對映。
    pub fn new_document_options(&self, format: FormatId) -> WriteOptions {
        let o = &self.output;
        let mut w = WriteOptions::new(format);
        w.reading = map_reading(format, o.reading_output);
        w.reading_bracket = o.reading_bracket;
        w.dual_fold = o.dual_fold;
        w.translation = o.translation;
        if let Some(l) = o.subtitle_layout {
            w.subtitle_layout = l;
        }
        w.simultaneous = o.simultaneous;
        w.prefix = o.singer_prefix;
        w.offset = o.offset;
        w.decimals = if format == FormatId::Dot {
            o.decimals_dot
        } else {
            o.decimals
        };
        w.encoding = if format == FormatId::Vtt {
            UTF_8
        } else {
            o.encoding
        };
        w.bom = o.bom.unwrap_or(format == FormatId::Ass);
        w.newline = o.newline;
        w.guard_space = o.line_end_guard_space;
        w.trailing_space = o.line_trailing_space;
        w.emphasis_bold = o.emphasis_bold;
        w.fix_player = o.fix_player;
        w.lang_tags = o.lang_tags;
        if let Some(s) = o.ass_styles {
            w.ass_styles = s;
        }
        if let Some(k) = o.ass_karaoke {
            w.ass_karaoke = k;
        }
        w.last_word_cap_ms = self.last_word_cap_ms;
        w.artist_join = self.artist_join;
        w
    }

    /// 有讀入來源時：原檔的寫法 ＞ 設定（ir-reference §9）。
    pub fn write_options(&self, doc: &crate::ir::Document, format: FormatId) -> WriteOptions {
        WriteOptions::from_source_with(doc, format, self.new_document_options(format))
    }

    /// 讀檔選項（資源上限、演唱者分隔符）。
    pub fn read_options(&self) -> ReadOptions {
        ReadOptions {
            limits: self.limits,
            artist_separators: self.artist_separators.clone(),
            ..ReadOptions::default()
        }
    }

    /// 辨識的選項（`[conventions]`）。
    pub fn recognize_options(&self) -> crate::recognize::Options {
        let c = &self.conventions;
        crate::recognize::Options {
            info: c.recognize_info,
            prefix: c.recognize_prefix,
            split: c.recognize_split,
            layers: c.recognize_layers,
            end_words: Some(c.end_marker_words.clone()),
            all_names: Some(c.all_names.clone()),
            no_position_fill: !c.recognize_position_fill,
            ..crate::recognize::Options::default()
        }
    }
}

/// 讀音輸出的對映（formats/README §10.12 S-8：SRT 沒有ルビ；ass §7.5 ASS-2：ルビ寫成雙行）。
fn map_reading(format: FormatId, r: ReadingOutput) -> ReadingOutput {
    match (format, r) {
        (FormatId::Srt, ReadingOutput::Ruby) => ReadingOutput::None,
        (FormatId::Srt | FormatId::Ass, ReadingOutput::Both)
        | (FormatId::Ass, ReadingOutput::Ruby) => ReadingOutput::DualLine,
        (_, r) => r,
    }
}

#[cfg(test)]
mod tests;
