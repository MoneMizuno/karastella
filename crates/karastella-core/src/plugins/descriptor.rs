//! 外掛描述檔 `karastella-plugin.toml`（`docs/spec/extension-and-abi.md` §2.2）。
//!
//! 不載入外掛（不執行它的程式碼）就能讀。是外部資料：先檢查大小，再照封閉的欄位驗證；
//! 有任何一條不合就拒載（`plugin.bad_descriptor`，args `rule`）。

use std::collections::BTreeMap;

use crate::settings::Value;
use crate::settings::schema::{is_format_id, is_plain_name, is_plugin_id};

/// 描述檔名。
pub const FILE_NAME: &str = "karastella-plugin.toml";
/// 描述檔的大小上限（65,536 位元組）。
pub const MAX_BYTES: u64 = 65_536;
/// 程式認得的描述檔版本。
pub const DESCRIPTOR_VERSION: i64 = 1;
/// 外掛介面的版本（Wasm 匯出 `koto_api_version` 的值，§2.3）。
pub const API_VERSION: i64 = 1;

/// 驗證不過的原因（diagnostics §6.2 `plugin.bad_descriptor` 的 `rule`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DescriptorError {
    pub rule: &'static str,
    /// 英文說明（哪個欄位），給 CLI 與記錄檔。
    pub detail: String,
}

fn fail<T>(rule: &'static str, detail: impl Into<String>) -> Result<T, DescriptorError> {
    Err(DescriptorError {
        rule,
        detail: detail.into(),
    })
}

/// 往返等級（ir-reference §10）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Roundtrip {
    Lossless,
    Semantic,
    Lossy,
}

/// 寫出的是文字還是位元組。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputKind {
    Text,
    Bytes,
}

/// 選項的型別與值。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OptionType {
    Bool {
        default: bool,
    },
    Enum {
        values: Vec<String>,
        default: String,
    },
    Int {
        min: i64,
        max: i64,
        default: i64,
    },
}

/// 讀或寫。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Read,
    Write,
}

/// 外掛自己的讀寫選項（`[[formats.options]]`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginOption {
    pub key: String,
    pub direction: Direction,
    pub kind: OptionType,
    /// 語言（`zh-Hant-TW`、`ja`、`en`）→ 標籤。
    pub label: BTreeMap<String, String>,
}

/// 一種格式（`[[formats]]`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormatDesc {
    pub id: String,
    pub name: String,
    pub extensions: Vec<String>,
    pub read: bool,
    pub write: bool,
    pub roundtrip: Roundtrip,
    pub output: OutputKind,
    pub offset_tag: bool,
    pub options: Vec<PluginOption>,
}

/// 驗證過的描述檔。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Descriptor {
    pub descriptor_version: i64,
    pub id: String,
    pub name: String,
    pub version: String,
    pub api_version: i64,
    pub license: Option<String>,
    /// Wasm 模組的檔名（外掛資料夾裡的單純檔名）。
    pub module: String,
    pub formats: Vec<FormatDesc>,
}

impl Descriptor {
    /// 一種格式的 FormatId：`ext:<外掛 id>:<格式 id>`。
    pub fn format_id(&self, format: &FormatDesc) -> String {
        format!("ext:{}:{}", self.id, format.id)
    }

    /// 標籤：目前語言 → `en` → 鍵（§2.2）。
    pub fn label<'a>(option: &'a PluginOption, lang: &str) -> &'a str {
        option
            .label
            .get(lang)
            .or_else(|| option.label.get("en"))
            .map_or(option.key.as_str(), String::as_str)
    }
}

fn chars(s: &str) -> usize {
    s.chars().count()
}

/// 取一個表格的欄位，不認得的鍵就拒（封閉）。
struct Fields<'a> {
    map: &'a BTreeMap<String, Value>,
    used: Vec<&'static str>,
    at: String,
}

impl<'a> Fields<'a> {
    fn new(v: &'a Value, at: &str) -> Result<Fields<'a>, DescriptorError> {
        match v {
            Value::Table(map) => Ok(Fields {
                map,
                used: Vec::new(),
                at: at.to_string(),
            }),
            _ => fail("type", format!("{at} must be a table")),
        }
    }

    fn opt(&mut self, name: &'static str) -> Option<&'a Value> {
        self.used.push(name);
        self.map.get(name)
    }

    fn req(&mut self, name: &'static str) -> Result<&'a Value, DescriptorError> {
        let at = format!("{}{name}", self.at);
        self.opt(name).ok_or_else(|| DescriptorError {
            rule: "missing",
            detail: format!("{at} is missing"),
        })
    }

    fn string(&mut self, name: &'static str, max: usize) -> Result<String, DescriptorError> {
        let at = format!("{}{name}", self.at);
        match self.req(name)? {
            Value::Str(s) if chars(s) >= 1 && chars(s) <= max && !s.contains('\0') => Ok(s.clone()),
            Value::Str(_) => fail("range", format!("{at} is empty or too long")),
            _ => fail("type", format!("{at} must be a string")),
        }
    }

    fn opt_string(
        &mut self,
        name: &'static str,
        max: usize,
    ) -> Result<Option<String>, DescriptorError> {
        if self.map.contains_key(name) {
            self.string(name, max).map(Some)
        } else {
            self.used.push(name);
            Ok(None)
        }
    }

    fn boolean(
        &mut self,
        name: &'static str,
        default: Option<bool>,
    ) -> Result<bool, DescriptorError> {
        let at = format!("{}{name}", self.at);
        match (self.opt(name), default) {
            (Some(Value::Bool(b)), _) => Ok(*b),
            (Some(_), _) => fail("type", format!("{at} must be true or false")),
            (None, Some(d)) => Ok(d),
            (None, None) => fail("missing", format!("{at} is missing")),
        }
    }

    fn int(&mut self, name: &'static str) -> Result<i64, DescriptorError> {
        let at = format!("{}{name}", self.at);
        match self.req(name)? {
            Value::Int(n) => Ok(*n),
            _ => fail("type", format!("{at} must be an integer")),
        }
    }

    fn done(self) -> Result<(), DescriptorError> {
        for k in self.map.keys() {
            if !self.used.contains(&k.as_str()) {
                return fail(
                    "unknown_key",
                    format!("{}{k} is not a known field", self.at),
                );
            }
        }
        Ok(())
    }
}

/// 模組的檔名：單純的檔名（不含路徑分隔、`..`、磁碟代號、`:`；§2.1）。
fn is_plain_file_name(s: &str) -> bool {
    !s.contains(['/', '\\', ':']) && s != "." && s != ".." && crate::sandbox::check_name(s).is_ok()
}

/// 解析並驗證描述檔（§2.2）。`folder` 是外掛資料夾的名稱，要和 `id` 相同。
pub fn parse(bytes: &[u8], folder: &str) -> Result<Descriptor, DescriptorError> {
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_BYTES {
        return fail("size", "the descriptor is larger than 65536 bytes");
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let Ok(text) = std::str::from_utf8(bytes) else {
        return fail("toml", "the descriptor is not UTF-8");
    };
    let doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|e| DescriptorError {
            rule: "toml",
            detail: e.message().to_string(),
        })?;
    let root = crate::settings::edit::item_to_value(doc.as_item());
    let mut f = Fields::new(&root, "")?;

    let descriptor_version = f.int("descriptor_version")?;
    if descriptor_version > DESCRIPTOR_VERSION {
        return fail("version", "the descriptor is newer than this program");
    }
    if descriptor_version < 1 {
        return fail("range", "descriptor_version must be at least 1");
    }
    let id = f.string("id", 64)?;
    if !is_plugin_id(&id) {
        return fail(
            "range",
            "id must be lowercase letters, digits, '.', '_' or '-'",
        );
    }
    if id != folder {
        return fail(
            "id_mismatch",
            format!("id `{id}` differs from the folder name"),
        );
    }
    let name = f.string("name", 100)?;
    let version = f.string("version", 32)?;
    let api_version = f.int("api_version")?;
    let license = f.opt_string("license", 64)?;

    // Wasm 模組（§2.1）：外掛資料夾裡的單純檔名，副檔名 `.wasm`；所有平台共用同一個檔
    let module = f.string("module", 255)?;
    if !is_plain_file_name(&module) || !module.ends_with(".wasm") {
        return fail("module", "module must be a plain file name ending in .wasm");
    }

    let formats_v = f.req("formats")?;
    let Value::List(items) = formats_v else {
        return fail("type", "formats must be an array of tables ([[formats]])");
    };
    if items.is_empty() || items.len() > 16 {
        return fail("range", "formats must have 1 to 16 entries");
    }
    let mut formats = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let fd = parse_format(item, &format!("formats[{i}]."))?;
        if formats.iter().any(|x: &FormatDesc| x.id == fd.id) {
            return fail(
                "duplicate_format",
                format!("format id `{}` is repeated", fd.id),
            );
        }
        formats.push(fd);
    }
    f.done()?;
    Ok(Descriptor {
        descriptor_version,
        id,
        name,
        version,
        api_version,
        license,
        module,
        formats,
    })
}

fn parse_format(v: &Value, at: &str) -> Result<FormatDesc, DescriptorError> {
    let mut f = Fields::new(v, at)?;
    let id = f.string("id", 32)?;
    if !is_format_id(&id) {
        return fail(
            "range",
            format!("{at}id must be lowercase letters, digits, '_' or '-'"),
        );
    }
    let name = f.string("name", 100)?;
    let extensions = match f.req("extensions")? {
        Value::List(xs) if xs.len() <= 16 => {
            let mut out = Vec::new();
            for x in xs {
                match x {
                    Value::Str(s)
                        if !s.is_empty()
                            && s.len() <= 16
                            && s.chars()
                                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) =>
                    {
                        out.push(s.clone());
                    }
                    _ => {
                        return fail(
                            "range",
                            format!(
                                "{at}extensions must be lowercase letters or digits without a dot"
                            ),
                        );
                    }
                }
            }
            out
        }
        Value::List(_) => return fail("range", format!("{at}extensions has more than 16 entries")),
        _ => return fail("type", format!("{at}extensions must be an array")),
    };
    let read = f.boolean("read", None)?;
    let write = f.boolean("write", None)?;
    if !read && !write {
        return fail("range", format!("{at}read and write are both false"));
    }
    if write && extensions.is_empty() {
        return fail("missing", format!("{at}extensions is needed to write"));
    }
    let roundtrip = match f.req("roundtrip")? {
        Value::Str(s) if s == "lossless" => Roundtrip::Lossless,
        Value::Str(s) if s == "semantic" => Roundtrip::Semantic,
        Value::Str(s) if s == "lossy" => Roundtrip::Lossy,
        _ => {
            return fail(
                "range",
                format!("{at}roundtrip must be lossless, semantic or lossy"),
            );
        }
    };
    let output = match f.opt("output") {
        None => OutputKind::Text,
        Some(Value::Str(s)) if s == "text" => OutputKind::Text,
        Some(Value::Str(s)) if s == "bytes" => OutputKind::Bytes,
        Some(_) => return fail("range", format!("{at}output must be text or bytes")),
    };
    let offset_tag = f.boolean("offset_tag", Some(false))?;
    let mut options = Vec::new();
    if let Some(ov) = f.opt("options") {
        let Value::List(items) = ov else {
            return fail("type", format!("{at}options must be an array of tables"));
        };
        if items.len() > 32 {
            return fail("range", format!("{at}options has more than 32 entries"));
        }
        for (i, item) in items.iter().enumerate() {
            let o = parse_option(item, &format!("{at}options[{i}]."))?;
            if options
                .iter()
                .any(|x: &PluginOption| x.key == o.key && x.direction == o.direction)
            {
                return fail("range", format!("{at}options repeats `{}`", o.key));
            }
            options.push(o);
        }
    }
    f.done()?;
    Ok(FormatDesc {
        id,
        name,
        extensions,
        read,
        write,
        roundtrip,
        output,
        offset_tag,
        options,
    })
}

fn parse_option(v: &Value, at: &str) -> Result<PluginOption, DescriptorError> {
    let mut f = Fields::new(v, at)?;
    let key = f.string("key", 32)?;
    if !is_plain_name(&key) {
        return fail(
            "range",
            format!("{at}key must be lowercase letters, digits or '_'"),
        );
    }
    let direction = match f.req("for")? {
        Value::Str(s) if s == "read" => Direction::Read,
        Value::Str(s) if s == "write" => Direction::Write,
        _ => return fail("range", format!("{at}for must be read or write")),
    };
    let ty = match f.req("type")? {
        Value::Str(s) => s.clone(),
        _ => return fail("type", format!("{at}type must be a string")),
    };
    let kind = match ty.as_str() {
        "bool" => match f.req("default")? {
            Value::Bool(b) => OptionType::Bool { default: *b },
            _ => return fail("type", format!("{at}default must be true or false")),
        },
        "enum" => {
            let values = match f.req("values")? {
                Value::List(xs) if !xs.is_empty() && xs.len() <= 32 => {
                    let mut out: Vec<String> = Vec::new();
                    for x in xs {
                        match x {
                            Value::Str(s)
                                if !s.is_empty()
                                    && s.len() <= 32
                                    && s.chars().all(|c| {
                                        c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'
                                    })
                                    && !out.contains(s) =>
                            {
                                out.push(s.clone());
                            }
                            _ => return fail("range", format!("{at}values has an invalid entry")),
                        }
                    }
                    out
                }
                _ => return fail("range", format!("{at}values must have 1 to 32 entries")),
            };
            let default = match f.req("default")? {
                Value::Str(s) if values.contains(s) => s.clone(),
                _ => return fail("range", format!("{at}default must be one of values")),
            };
            OptionType::Enum { values, default }
        }
        "int" => {
            let min = f.int("min")?;
            let max = f.int("max")?;
            let lo = i64::from(i32::MIN);
            let hi = i64::from(i32::MAX);
            if min < lo || max > hi || min > max {
                return fail("range", format!("{at}min and max are out of range"));
            }
            let default = match f.req("default")? {
                Value::Int(n) if *n >= min && *n <= max => *n,
                _ => return fail("range", format!("{at}default must be between min and max")),
            };
            OptionType::Int { min, max, default }
        }
        _ => return fail("range", format!("{at}type must be bool, enum or int")),
    };
    let mut label = BTreeMap::new();
    if let Some(lv) = f.opt("label") {
        let mut lf = Fields::new(lv, &format!("{at}label."))?;
        for lang in ["zh-Hant-TW", "ja", "en"] {
            match lf.opt(lang) {
                Some(Value::Str(s)) if chars(s) >= 1 && chars(s) <= 100 => {
                    label.insert(lang.to_string(), s.clone());
                }
                Some(_) => return fail("range", format!("{at}label.{lang} is empty or too long")),
                None => {}
            }
        }
        lf.done()?;
    }
    f.done()?;
    Ok(PluginOption {
        key,
        direction,
        kind,
        label,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"
descriptor_version = 1
id = "example-format"
name = "Example Format"
version = "1.2.0"
api_version = 1
license = "MIT"

module = "example.wasm"

[[formats]]
id = "example"
name = "Example lyrics"
extensions = ["exl"]
read = true
write = true
roundtrip = "semantic"

[[formats.options]]
key = "unit"
for = "read"
type = "enum"
values = ["ms", "cs"]
default = "ms"
label = { zh-Hant-TW = "時間單位", en = "Time unit" }

[[formats]]
id = "example-old"
name = "Example (old)"
extensions = []
read = true
write = false
roundtrip = "lossy"
output = "bytes"
"#;

    fn rule(text: &str) -> &'static str {
        parse(text.as_bytes(), "example-format")
            .expect_err("應該拒載")
            .rule
    }

    #[test]
    fn good_descriptor() {
        let d = parse(GOOD.as_bytes(), "example-format").expect("合格");
        assert_eq!(d.formats.len(), 2);
        assert_eq!(d.format_id(&d.formats[0]), "ext:example-format:example");
        assert_eq!(d.formats[0].output, OutputKind::Text);
        assert_eq!(d.formats[1].output, OutputKind::Bytes);
        assert_eq!(d.module, "example.wasm");
        let o = &d.formats[0].options[0];
        assert_eq!(Descriptor::label(o, "ja"), "Time unit");
        assert_eq!(Descriptor::label(o, "zh-Hant-TW"), "時間單位");
        assert!(crate::settings::schema::is_format(
            &d.format_id(&d.formats[1])
        ));
    }

    #[test]
    fn rejections() {
        assert_eq!(
            rule(&GOOD.replace("id = \"example-format\"", "id = \"other\"")),
            "id_mismatch"
        );
        assert_eq!(
            rule(&GOOD.replace("descriptor_version = 1", "descriptor_version = 2")),
            "version"
        );
        assert_eq!(
            rule(&GOOD.replace("license = \"MIT\"", "license = \"MIT\"\nhomepage = \"x\"")),
            "unknown_key"
        );
        assert_eq!(
            rule(&GOOD.replace("name = \"Example Format\"\n", "")),
            "missing"
        );
        assert_eq!(
            rule(&GOOD.replace("api_version = 1", "api_version = \"1\"")),
            "type"
        );
        assert_eq!(
            rule(&GOOD.replace("\"example.wasm\"", "\"..\\\\evil.wasm\"")),
            "module"
        );
        assert_eq!(
            rule(&GOOD.replace("\"example.wasm\"", "\"C:evil.wasm\"")),
            "module"
        );
        assert_eq!(
            rule(&GOOD.replace("\"example.wasm\"", "\"sub/p.wasm\"")),
            "module"
        );
        assert_eq!(
            rule(&GOOD.replace("\"example.wasm\"", "\"example.dll\"")),
            "module"
        );
        assert_eq!(
            rule(&GOOD.replace("id = \"example-old\"", "id = \"example\"")),
            "duplicate_format"
        );
        assert_eq!(
            rule(&GOOD.replace("default = \"ms\"", "default = \"s\"")),
            "range"
        );
        assert_eq!(
            rule(&GOOD.replace("module = \"example.wasm\"", "module = 1")),
            "type"
        );
        assert_eq!(
            rule(&GOOD.replace("module = \"example.wasm\"\n", "")),
            "missing"
        );
        assert_eq!(rule("not toml ["), "toml");
        let big = format!("{GOOD}#{}", "x".repeat(70_000));
        assert_eq!(rule(&big), "size");
        let ext = GOOD.replace("[\"exl\"]", "[\".exl\"]");
        assert_eq!(rule(&ext), "range");
        let both = GOOD.replace("write = false", "write = false\nwrite2 = 1");
        assert_eq!(rule(&both), "unknown_key");
        let neither = GOOD.replace("read = true\nwrite = false", "read = false\nwrite = false");
        assert_eq!(rule(&neither), "range");
    }

    #[test]
    fn int_option_bounds() {
        let base = GOOD.replace(
            "type = \"enum\"\nvalues = [\"ms\", \"cs\"]\ndefault = \"ms\"",
            "type = \"int\"\nmin = 0\nmax = 10\ndefault = 5",
        );
        assert!(parse(base.as_bytes(), "example-format").is_ok());
        assert_eq!(rule(&base.replace("default = 5", "default = 11")), "range");
        assert_eq!(rule(&base.replace("min = 0", "min = 20")), "range");
        assert_eq!(rule(&base.replace("max = 10\n", "")), "missing");
    }
}
