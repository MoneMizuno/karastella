//! 外掛 reader 的輸出驗收（`docs/spec/extension-and-abi.md` §2.4；ir-reference §6.1、§9）。
//!
//! 外掛的輸出是外部資料：先看大小、UTF-8、巢狀深度與重複的鍵，再照 Schema（serde 的
//! `deny_unknown_fields`）與結構規則驗證；不合就整份拒收，不替外掛修補。唯一的例外是
//! 保留給辨識的 format_attrs 鍵：剝掉並給 `plugin.reserved_attr`。

use std::collections::{BTreeMap, HashSet};
use std::fmt;

use serde::Deserialize;
use serde::de::{DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use sha2::{Digest, Sha256};

use crate::diag::{Diagnostic, Severity};
use crate::formats::read::Limits;
use crate::ir::Document;

/// `read_output` 的大小上限（§2.4）。
pub const MAX_OUTPUT_BYTES: usize = 256 * 1024 * 1024;
/// JSON 的巢狀深度上限（§2.4）。
pub const MAX_DEPTH: usize = 64;

/// 拒收的原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rejection {
    /// `plugin.invalid_output`，`rule` 照 diagnostics §6.2。
    Invalid { rule: &'static str, detail: String },
    /// 超過讀檔的資源上限：和內建 reader 同一個 `limit.*`（ReadError）。
    Limit { code: &'static str, limit: u64 },
}

pub(super) fn invalid(rule: &'static str, detail: impl Into<String>) -> Rejection {
    Rejection::Invalid {
        rule,
        detail: detail.into(),
    }
}

/// 收下的輸出。
#[derive(Clone, Debug, PartialEq)]
pub struct Accepted {
    pub document: Document,
    pub diagnostics: Vec<Diagnostic>,
}

/// 這次讀檔的情境：本程式要覆寫進 SourceInfo 的值與上限。
#[derive(Clone, Debug)]
pub struct Context<'a> {
    /// `ext:<外掛 id>:<格式 id>`。
    pub format_id: &'a str,
    /// 交給外掛的位元組（算 SHA-256）。
    pub source_bytes: &'a [u8],
    pub file_name: Option<&'a str>,
    /// 這次用的讀選項（記成 SourceInfo.options 的 `plugin.<key>`）。
    pub read_options: &'a BTreeMap<String, String>,
    pub limits: &'a Limits,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadOutputJson {
    document: Document,
    #[serde(default)]
    diagnostics: Option<Vec<Diagnostic>>,
}

/// 驗收外掛 reader 的輸出（§2.4）。
pub fn accept_read_output(json: &[u8], ctx: &Context<'_>) -> Result<Accepted, Rejection> {
    if json.len() > MAX_OUTPUT_BYTES {
        return Err(invalid("size", "read_output is larger than 256 MB"));
    }
    let text = std::str::from_utf8(json).map_err(|_| invalid("schema", "not UTF-8"))?;
    check_shape(text)?;
    let out: ReadOutputJson =
        serde_json::from_str(text).map_err(|e| invalid("schema", e.to_string()))?;
    if out.diagnostics.as_ref().is_some_and(Vec::is_empty) {
        return Err(invalid("schema", "diagnostics must be omitted when empty"));
    }
    let mut doc = out.document;
    // 識別類欄位由本程式覆寫、外掛填了也不用（§2.4）：先換掉，結構規則才不會因為它們拒收
    if let Some(src) = doc.source.as_mut() {
        src.format = ctx.format_id.to_string();
        src.sha256 = None;
        src.file_name = None;
        src.stored_as = None;
        src.encoding_confidence = None;
    }

    // 結構規則（ir-reference §6.1）
    if let Some(d) = crate::validate::check_structure(&doc)
        .into_iter()
        .find(|d| d.severity == Severity::Error)
    {
        let rule = match d.code.as_str() {
            "struct.duplicate_id" => "duplicate_id",
            "struct.main_track" => "main_track",
            "struct.dangling_ref" => "dangling_ref",
            "struct.invalid_reading" => "invalid_reading",
            "struct.invalid_field" => "invalid_field",
            _ => "schema",
        };
        return Err(invalid(rule, d.message));
    }

    // 資源上限（和內建 reader 同一套）
    let lines: usize = doc.tracks.iter().map(|t| t.lines.len()).sum();
    if lines > ctx.limits.line_count {
        return Err(Rejection::Limit {
            code: "limit.line_count",
            limit: u64::try_from(ctx.limits.line_count).unwrap_or(u64::MAX),
        });
    }
    let units: usize = doc
        .tracks
        .iter()
        .flat_map(|t| t.lines.iter())
        .map(|l| l.words.len())
        .sum();
    if units > ctx.limits.unit_count {
        return Err(Rejection::Limit {
            code: "limit.unit_count",
            limit: u64::try_from(ctx.limits.unit_count).unwrap_or(u64::MAX),
        });
    }

    // 外掛的診斷（diagnostics §2.4）
    let mut diags = Vec::new();
    for d in out.diagnostics.unwrap_or_default() {
        if !code_shape(&d.code) {
            return Err(invalid("schema", format!("`{}` is not a code", d.code)));
        }
        if !diagnostic_allowed(&d) {
            return Err(invalid(
                "diagnostic",
                format!("code `{}` cannot come from a plugin reader", d.code),
            ));
        }
        diags.push(d);
    }

    // SourceInfo：外掛只填檔案的事實，識別類欄位由本程式覆寫（§2.4）
    let mut src = doc.source.take().unwrap_or_else(|| crate::ir::SourceInfo {
        format: String::new(),
        encoding: None,
        encoding_confidence: None,
        bom: None,
        newline: None,
        final_newline: None,
        decimals: None,
        file_name: None,
        stored_as: None,
        sha256: None,
        unedited: false,
        options: BTreeMap::new(),
    });
    if let Some(k) = src.options.keys().find(|k| !k.starts_with("ext.")) {
        return Err(invalid(
            "source",
            format!("SourceInfo.options key `{k}` is not allowed"),
        ));
    }
    if let Some(enc) = &src.encoding
        && crate::encoding::parse_label(enc).is_none()
    {
        return Err(invalid(
            "encoding",
            format!("`{enc}` is not a usable encoding label"),
        ));
    }
    src.format = ctx.format_id.to_string();
    src.sha256 = Some(hex(&Sha256::digest(ctx.source_bytes)));
    src.file_name = ctx.file_name.map(str::to_string);
    src.stored_as = None;
    src.encoding_confidence = None;
    src.unedited = true;
    for (k, v) in ctx.read_options {
        src.options.insert(format!("plugin.{k}"), v.clone());
    }
    doc.source = Some(src);

    // 保留給辨識的鍵：剝掉，不拒收（ir-reference §6.3、§9）
    for t in &mut doc.tracks {
        for l in &mut t.lines {
            for key in ["reading_raw", "reading_raw_basis"] {
                if l.format_attrs.remove(key).is_some() {
                    diags.push(
                        Diagnostic::new(
                            Severity::Error,
                            "plugin.reserved_attr",
                            format!("the plugin set reserved attribute `{key}`; it was removed"),
                        )
                        .arg("key", key),
                    );
                }
            }
        }
    }

    crate::diag::cap_per_code(&mut diags, ctx.limits.diags_per_code);
    Ok(Accepted {
        document: doc,
        diagnostics: diags,
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 代碼的寫法（diagnostics §2.1）：`^[a-z][a-z0-9_]*\.[a-z][a-z0-9_]*$`。
pub(super) fn code_shape(code: &str) -> bool {
    let part = |p: &str| {
        p.chars().next().is_some_and(|c| c.is_ascii_lowercase())
            && p.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    };
    code.split_once('.')
        .is_some_and(|(a, b)| part(a) && part(b))
}

/// 外掛 reader 能回傳的代碼（diagnostics §2.4）：`ext.<名稱>`（錯誤、警告、資訊），
/// 或本程式產生於讀檔的代碼。本程式自己的流程與其他種類的代碼、提醒類不行。
fn diagnostic_allowed(d: &Diagnostic) -> bool {
    if d.severity == Severity::Reminder {
        return false;
    }
    let Some((scope, _)) = d.code.split_once('.') else {
        return false;
    };
    !matches!(
        scope,
        "plugin"
            | "limit"
            | "io"
            | "write"
            | "loss"
            | "export"
            | "settings"
            | "project"
            | "format"
            | "recognize"
            | "struct"
            | "overlay"
            | "ipc"
            | "channel"
            | "skin"
            | "log"
            | "audio"
            | "diag"
            | "abi"
    )
}

// ---------------------------------------------------------------- 深度與重複的鍵

/// 先走一遍 JSON：深度不超過 [`MAX_DEPTH`]、同一個物件裡沒有重複的鍵。
pub(super) fn check_shape(text: &str) -> Result<(), Rejection> {
    let mut de = serde_json::Deserializer::from_str(text);
    Shape { depth: 0 }.deserialize(&mut de).map_err(|e| {
        let msg = e.to_string();
        if msg.contains("duplicate key") || msg.contains("too deep") {
            invalid("schema", msg)
        } else {
            invalid("schema", format!("not valid JSON: {msg}"))
        }
    })?;
    de.end().map_err(|e| invalid("schema", e.to_string()))
}

struct Shape {
    depth: usize,
}

impl<'de> DeserializeSeed<'de> for Shape {
    type Value = ();
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Shape {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JSON")
    }

    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }
    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }
    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }
    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
    fn visit_str<E>(self, _: &str) -> Result<(), E> {
        Ok(())
    }
    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        let depth = self.depth + 1;
        if depth > MAX_DEPTH {
            return Err(serde::de::Error::custom("JSON nesting is too deep"));
        }
        while seq.next_element_seed(Shape { depth })?.is_some() {}
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let depth = self.depth + 1;
        if depth > MAX_DEPTH {
            return Err(serde::de::Error::custom("JSON nesting is too deep"));
        }
        let mut seen = HashSet::new();
        while let Some(key) = map.next_key::<String>()? {
            if !seen.insert(key.clone()) {
                return Err(serde::de::Error::custom(format!("duplicate key `{key}`")));
            }
            map.next_value_seed(Shape { depth })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = r#"{"ir_version":1,"meta":{},"singers":[{"id":1,"name":"A"}],"tracks":[{"id":2,"role":"main","lines":[{"id":3,"start":1000,"words":[{"id":4,"text":"x"}]}]}],"next_id":5}"#;

    fn ctx<'a>(limits: &'a Limits, opts: &'a BTreeMap<String, String>) -> Context<'a> {
        Context {
            format_id: "ext:demo:one",
            source_bytes: b"abc",
            file_name: Some("a.demo"),
            read_options: opts,
            limits,
        }
    }

    fn accept(json: &str) -> Result<Accepted, Rejection> {
        let limits = Limits::default();
        let opts = BTreeMap::from([("unit".to_string(), "ms".to_string())]);
        accept_read_output(json.as_bytes(), &ctx(&limits, &opts))
    }

    fn rule(json: &str) -> &'static str {
        match accept(json) {
            Err(Rejection::Invalid { rule, .. }) => rule,
            other => panic!("應該拒收：{other:?}"),
        }
    }

    #[test]
    fn accepts_and_overrides_source() {
        let json = format!(
            r#"{{"document":{},"diagnostics":[{{"severity":"warning","code":"ext.odd","message":"m"}}]}}"#,
            DOC.replace(
                r#""next_id":5"#,
                r#""source":{"format":"a2","unedited":false,"encoding":"shift_jis","options":{"ext.x":"1"}},"next_id":5"#
            )
        );
        let a = accept(&json).expect("收下");
        let src = a.document.source.expect("有 source");
        assert_eq!(src.format, "ext:demo:one");
        assert!(src.unedited);
        assert_eq!(src.file_name.as_deref(), Some("a.demo"));
        assert_eq!(
            src.sha256.as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        assert_eq!(src.encoding.as_deref(), Some("shift_jis"));
        assert_eq!(
            src.options.get("plugin.unit").map(String::as_str),
            Some("ms")
        );
        assert_eq!(src.options.get("ext.x").map(String::as_str), Some("1"));
        assert_eq!(a.diagnostics.len(), 1);

        // 識別類欄位填了不合法的值也不拒收，照樣覆寫（§2.4）
        let json = format!(
            r#"{{"document":{}}}"#,
            DOC.replace(
                r#""next_id":5"#,
                r#""source":{"format":"my format","sha256":"zz","encoding_confidence":7,"stored_as":"x"},"next_id":5"#
            )
        );
        let src = accept(&json)
            .expect("收下")
            .document
            .source
            .expect("有 source");
        assert_eq!(src.format, "ext:demo:one");
        assert_eq!(src.encoding_confidence, None);
        assert_eq!(src.stored_as, None);
    }

    #[test]
    fn rejections() {
        let wrap = |doc: &str| format!(r#"{{"document":{doc}}}"#);
        assert_eq!(rule("not json"), "schema");
        assert_eq!(
            rule(&format!(r#"{{"document":{DOC},"extra":1}}"#)),
            "schema"
        );
        assert_eq!(
            rule(&format!(r#"{{"document":{DOC},"diagnostics":[]}}"#)),
            "schema"
        );
        assert_eq!(
            rule(&wrap(&DOC.replace(r#""id":4"#, r#""id":3"#))),
            "duplicate_id"
        );
        assert_eq!(
            rule(&wrap(
                &DOC.replace(r#""role":"main""#, r#""role":"translation""#)
            )),
            "main_track"
        );
        // 重複的鍵、太深
        assert_eq!(
            rule(&wrap(
                &DOC.replace(r#""meta":{}"#, r#""meta":{},"meta":{}"#)
            )),
            "schema"
        );
        let deep = format!("{}{}", "[".repeat(80), "]".repeat(80));
        assert_eq!(rule(&deep), "schema");
        // 外掛不能用的代碼與提醒
        let diag = |code: &str, sev: &str| {
            format!(
                r#"{{"document":{DOC},"diagnostics":[{{"severity":"{sev}","code":"{code}","message":"m"}}]}}"#
            )
        };
        assert_eq!(rule(&diag("plugin.reserved_attr", "error")), "diagnostic");
        assert_eq!(rule(&diag("ext.note", "reminder")), "diagnostic");
        assert_eq!(rule(&diag("ext.a.b", "info")), "schema");
        // SourceInfo 的 options 只能是 ext.*，編碼要看得懂
        let src =
            |s: &str| wrap(&DOC.replace(r#""next_id":5"#, &format!(r#""source":{s},"next_id":5"#)));
        assert_eq!(
            rule(&src(r#"{"format":"a2","options":{"lrc.precision":"2"}}"#)),
            "source"
        );
        assert_eq!(
            rule(&src(r#"{"format":"a2","encoding":"replacement"}"#)),
            "encoding"
        );
    }

    #[test]
    fn reserved_attrs_are_stripped_and_limits_apply() {
        let doc = DOC.replace(
            r#""start":1000,"#,
            r#""start":1000,"format_attrs":{"reading_raw":"x","keep":"y"},"#,
        );
        let a = accept(&format!(r#"{{"document":{doc}}}"#)).expect("收下");
        let line = &a.document.tracks[0].lines[0];
        assert!(!line.format_attrs.contains_key("reading_raw"));
        assert!(line.format_attrs.contains_key("keep"));
        assert_eq!(a.diagnostics[0].code, "plugin.reserved_attr");

        let limits = Limits {
            unit_count: 0,
            ..Limits::default()
        };
        let opts = BTreeMap::new();
        let r = accept_read_output(
            format!(r#"{{"document":{DOC}}}"#).as_bytes(),
            &ctx(&limits, &opts),
        );
        assert_eq!(
            r,
            Err(Rejection::Limit {
                code: "limit.unit_count",
                limit: 0
            })
        );
    }

    #[test]
    fn truncates_per_code() {
        let mut d: Vec<Diagnostic> = (0..5)
            .map(|_| Diagnostic::new(Severity::Info, "ext.n", "m"))
            .collect();
        crate::diag::cap_per_code(&mut d, 2);
        let codes: Vec<&str> = d.iter().map(|x| x.code.as_str()).collect();
        assert_eq!(codes, vec!["ext.n", "ext.n", "diag.truncated"]);
    }
}
