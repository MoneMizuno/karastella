//! 外掛 writer 的輸出驗收（`docs/spec/extension-and-abi.md` §2.5）。
//!
//! 二選一：成功 { files, losses?, notices? }，或違反政策 { error: { code: write.out_of_range,
//! positions } }。不合規就整份拒收（`write.plugin_failed`，`reason`＝`invalid_output`）。

use std::collections::BTreeSet;

use serde::Deserialize;

use super::output::{Rejection, check_shape, code_shape, invalid};
use crate::diag::{Diagnostic, Severity};
use crate::ir::Document;

/// `write_output` 的大小上限（§2.5）。
pub const MAX_WRITE_OUTPUT_BYTES: usize = 64 * 1024 * 1024;
/// 提示的數量上限（§2.5）。
pub const MAX_NOTICES: usize = 256;

/// 外掛宣告的輸出種類（描述檔 `output`）。
pub use super::descriptor::OutputKind;

/// 驗收時要對照的東西。
#[derive(Clone, Debug)]
pub struct WriteContext<'a> {
    /// 寫出的文件（核對位置）。
    pub document: &'a Document,
    pub output: OutputKind,
    /// 翻譯輸出是「另存」嗎（`host.translation`＝`separate`）。
    pub separate_translation: bool,
    /// 這次要輸出的翻譯軌（`host.translation_tracks`）。
    pub translation_tracks: &'a [u32],
    /// 每個輸出檔的上限（`[limits] file_mb`）。
    pub file_bytes: u64,
    /// 位置總數的上限（`[limits] units`）。
    pub max_positions: usize,
}

/// 輸出檔的用途。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Main,
    /// 另存的翻譯檔：那一條軌的識別碼。
    Translation(u32),
}

/// 輸出檔的內容：文字（本程式接著做編碼、BOM、換行）或位元組。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    Text(String),
    Bytes(Vec<u8>),
}

/// IR 位置（ir.schema.json 的 `ir_location`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IrLocation {
    #[serde(default)]
    pub track: Option<u32>,
    #[serde(default)]
    pub line: Option<u32>,
    #[serde(default)]
    pub word: Option<u32>,
    #[serde(default)]
    pub reading: Option<u32>,
    #[serde(default)]
    pub segment: Option<u32>,
    #[serde(default)]
    pub tag: Option<u32>,
}

/// 一類會失去的資訊：數量由本程式算，位置排序、去重。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loss {
    pub code: String,
    pub count: usize,
    pub positions: Vec<IrLocation>,
}

/// 主檔一個實體行的來源（模擬讀回用）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RowSource {
    /// 主檔的第幾個實體行（從 1 起算）。
    pub row: u32,
    /// IR 行的識別碼。
    pub line: u32,
    pub role: RowRole,
}

/// 實體行寫成的角色。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RowRole {
    Main,
    Reading,
    Translation,
    Romanization,
}

/// 收下的寫出結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WriteAccepted {
    Written {
        files: Vec<(Role, Content)>,
        losses: Vec<Loss>,
        notices: Vec<Diagnostic>,
        /// 外掛給的實體行來源（選填）。
        lines: Option<Vec<RowSource>>,
    },
    /// 違反政策：時間超出這個格式能寫的範圍（`write.out_of_range`，WriteError）。
    OutOfRange { positions: Vec<IrLocation> },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileJson {
    role: String,
    #[serde(default)]
    track: Option<u32>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    bytes: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LossJson {
    code: String,
    positions: Vec<IrLocation>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RowJson {
    row: u32,
    line: u32,
    role: RowRole,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SuccessJson {
    files: Vec<FileJson>,
    #[serde(default)]
    losses: Option<Vec<LossJson>>,
    #[serde(default)]
    notices: Option<Vec<Diagnostic>>,
    #[serde(default)]
    lines: Option<Vec<RowJson>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ErrorBody {
    code: String,
    positions: Vec<IrLocation>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ErrorJson {
    error: ErrorBody,
}

/// 本程式自己的流程產生的提示，外掛不能用（diagnostics §2.4）。
fn host_only_notice(code: &str) -> bool {
    code.starts_with("export.reopen_")
        || code.starts_with("export.readback_")
        || code == "export.record_not_transferred"
        || code == "export.extension_mismatch"
}

/// 驗收外掛 writer 的輸出（§2.5）。
pub fn accept_write_output(
    json: &[u8],
    ctx: &WriteContext<'_>,
) -> Result<WriteAccepted, Rejection> {
    if json.len() > MAX_WRITE_OUTPUT_BYTES {
        return Err(invalid("size", "write_output is larger than 64 MB"));
    }
    let text = std::str::from_utf8(json).map_err(|_| invalid("schema", "not UTF-8"))?;
    check_shape(text)?;
    let ids = Ids::new(ctx.document);

    if let Ok(e) = serde_json::from_str::<ErrorJson>(text) {
        if e.error.code != "write.out_of_range" {
            return Err(invalid(
                "diagnostic",
                format!("`{}` cannot come from a plugin writer", e.error.code),
            ));
        }
        if e.error.positions.is_empty() {
            return Err(invalid("schema", "error.positions is empty"));
        }
        let positions = ids.check_all(e.error.positions, ctx.max_positions)?;
        return Ok(WriteAccepted::OutOfRange { positions });
    }
    let out: SuccessJson =
        serde_json::from_str(text).map_err(|e| invalid("schema", e.to_string()))?;

    // 檔案的組合（§2.5）
    if out.files.is_empty() || out.files.len() > 17 {
        return Err(invalid("schema", "files must have 1 to 17 entries"));
    }
    let mut files = Vec::new();
    let mut seen_tracks = BTreeSet::new();
    let mut mains = 0;
    for f in out.files {
        let role = match (f.role.as_str(), f.track) {
            ("main", None) => {
                mains += 1;
                Role::Main
            }
            ("translation", Some(t)) => {
                if !ctx.separate_translation
                    || !ctx.translation_tracks.contains(&t)
                    || !seen_tracks.insert(t)
                {
                    return Err(invalid(
                        "write_output",
                        format!("translation file for track {t} was not requested"),
                    ));
                }
                Role::Translation(t)
            }
            _ => return Err(invalid("schema", "role and track do not match")),
        };
        let content = match (ctx.output, f.text, f.bytes) {
            (OutputKind::Text, Some(t), None) => {
                if t.contains('\r') {
                    return Err(invalid("write_output", "text must use \\n only"));
                }
                Content::Text(t)
            }
            (OutputKind::Bytes, None, Some(b)) => {
                Content::Bytes(base64_decode(&b).ok_or_else(|| {
                    invalid("write_output", "bytes is not standard padded Base64")
                })?)
            }
            _ => {
                return Err(invalid(
                    "schema",
                    "text or bytes does not match the declared output",
                ));
            }
        };
        let len = match &content {
            Content::Text(t) => t.len(),
            Content::Bytes(b) => b.len(),
        };
        if u64::try_from(len).unwrap_or(u64::MAX) > ctx.file_bytes {
            return Err(invalid(
                "size",
                "an output file is larger than the file size limit",
            ));
        }
        files.push((role, content));
    }
    if mains != 1 {
        return Err(invalid(
            "write_output",
            "there must be exactly one main file",
        ));
    }

    // 會失去的分類
    let mut losses: Vec<Loss> = Vec::new();
    let mut budget = ctx.max_positions;
    for l in out.losses.unwrap_or_default() {
        if !code_shape(&l.code) || !(l.code.starts_with("loss.") || l.code.starts_with("ext.")) {
            return Err(invalid(
                "diagnostic",
                format!("`{}` is not a loss code", l.code),
            ));
        }
        if l.positions.is_empty() {
            return Err(invalid("schema", "losses[].positions is empty"));
        }
        let mut positions = ids.check_all(l.positions, budget)?;
        budget -= positions.len();
        match losses.iter_mut().find(|x| x.code == l.code) {
            Some(x) => {
                x.positions.append(&mut positions);
                x.positions.sort();
                x.positions.dedup();
                x.count = x.positions.len();
            }
            None => losses.push(Loss {
                code: l.code,
                count: positions.len(),
                positions,
            }),
        }
    }

    // 提示
    let notices = out.notices.unwrap_or_default();
    if notices.len() > MAX_NOTICES {
        return Err(invalid("size", "more than 256 notices"));
    }
    let mut codes = BTreeSet::new();
    for n in &notices {
        if !code_shape(&n.code) {
            return Err(invalid("schema", format!("`{}` is not a code", n.code)));
        }
        let ok_code = n.code.starts_with("ext.")
            || (n.code.starts_with("export.") && !host_only_notice(&n.code));
        if n.severity != Severity::Info || !ok_code || !codes.insert(n.code.clone()) {
            return Err(invalid(
                "diagnostic",
                format!("notice `{}` is not allowed", n.code),
            ));
        }
    }
    // 實體行的來源：行號在主檔的行數之內、不重複，IR 行要存在；數量照位置的上限
    let lines = match out.lines {
        None => None,
        Some(v) if v.is_empty() => {
            return Err(invalid("schema", "lines must be omitted when empty"));
        }
        Some(v) => {
            if v.len() > budget {
                return Err(invalid("size", "too many lines"));
            }
            let rows = files
                .iter()
                .find(|(r, _)| *r == Role::Main)
                .map_or(0, |(_, c)| match c {
                    Content::Text(t) => t.split('\n').count(),
                    Content::Bytes(b) => b.split(|x| *x == b'\n').count(),
                });
            let mut seen = BTreeSet::new();
            let mut out_rows = Vec::with_capacity(v.len());
            for r in v {
                let row_ok = r.row >= 1 && usize::try_from(r.row).is_ok_and(|n| n <= rows);
                if !row_ok || !seen.insert(r.row) || !ids.lines.contains(&r.line) {
                    return Err(invalid(
                        "write_output",
                        format!(
                            "lines entry for row {} does not match the output or the document",
                            r.row
                        ),
                    ));
                }
                out_rows.push(RowSource {
                    row: r.row,
                    line: r.line,
                    role: r.role,
                });
            }
            out_rows.sort_by_key(|r| r.row);
            Some(out_rows)
        }
    };
    Ok(WriteAccepted::Written {
        files,
        losses,
        notices,
        lines,
    })
}

/// 文件裡的識別碼，用來核對外掛給的位置。
struct Ids {
    tracks: BTreeSet<u32>,
    lines: BTreeSet<u32>,
    words: BTreeSet<u32>,
}

impl Ids {
    fn new(doc: &Document) -> Ids {
        let mut ids = Ids {
            tracks: BTreeSet::new(),
            lines: BTreeSet::new(),
            words: BTreeSet::new(),
        };
        for t in &doc.tracks {
            ids.tracks.insert(t.id.get());
            for l in &t.lines {
                ids.lines.insert(l.id.get());
                for w in &l.words {
                    ids.words.insert(w.id.get());
                }
            }
        }
        ids
    }

    fn check_all(
        &self,
        positions: Vec<IrLocation>,
        budget: usize,
    ) -> Result<Vec<IrLocation>, Rejection> {
        if positions.len() > budget {
            return Err(invalid("size", "too many positions"));
        }
        let mut out = Vec::with_capacity(positions.len());
        for p in positions {
            let empty = p == IrLocation::default();
            let bad = |set: &BTreeSet<u32>, v: Option<u32>| v.is_some_and(|v| !set.contains(&v));
            if empty
                || bad(&self.tracks, p.track)
                || bad(&self.lines, p.line)
                || bad(&self.words, p.word)
            {
                return Err(invalid(
                    "write_output",
                    "a position does not point into the document",
                ));
            }
            out.push(p);
        }
        out.sort();
        out.dedup();
        Ok(out)
    }
}

/// RFC 4648 §4 的標準 Base64：要有補齊的 `=`，不能有空白或換行。
fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let b = s.as_bytes();
    if !b.len().is_multiple_of(4) {
        return None;
    }
    let val = |c: u8| -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some(u32::from(c - b'A')),
            b'a'..=b'z' => Some(u32::from(c - b'a') + 26),
            b'0'..=b'9' => Some(u32::from(c - b'0') + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity(b.len() / 4 * 3);
    let chunks = b.chunks(4);
    let last = b.len() / 4;
    for (i, ch) in chunks.enumerate() {
        let pad = ch.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 || (pad > 0 && i + 1 != last) {
            return None;
        }
        let mut n = 0u32;
        for (k, &c) in ch.iter().enumerate() {
            let v = if k >= 4 - pad { 0 } else { val(c)? };
            n = (n << 6) | v;
        }
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        // 補齊的位元要是 0（標準寫法）
        if (pad == 1 && bytes[2] != 0) || (pad == 2 && (bytes[1] != 0 || bytes[2] != 0)) {
            return None;
        }
        out.extend_from_slice(&bytes[..3 - pad]);
    }
    Some(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn doc() -> Document {
        Document::from_json(
            r#"{"ir_version":1,"meta":{},"tracks":[{"id":1,"role":"main","lines":[{"id":2,"start":1000,"words":[{"id":3,"text":"x"}]}]},{"id":4,"role":"translation","lines":[{"id":5,"start":1000,"pair":2,"words":[{"id":6,"text":"y"}]}]}],"next_id":7}"#,
        )
        .unwrap()
    }

    fn ctx<'a>(d: &'a Document, kind: OutputKind, tracks: &'a [u32]) -> WriteContext<'a> {
        WriteContext {
            document: d,
            output: kind,
            separate_translation: !tracks.is_empty(),
            translation_tracks: tracks,
            file_bytes: 1024,
            max_positions: 100,
        }
    }

    fn rule(json: &str, c: &WriteContext<'_>) -> &'static str {
        match accept_write_output(json.as_bytes(), c) {
            Err(Rejection::Invalid { rule, .. }) => rule,
            other => panic!("應該拒收：{other:?}"),
        }
    }

    #[test]
    fn accepts_text_losses_and_notices() {
        let d = doc();
        let c = ctx(&d, OutputKind::Text, &[4]);
        let json = r#"{"files":[{"role":"main","text":"a\n"},{"role":"translation","track":4,"text":"b\n"}],
            "losses":[{"code":"loss.reading","positions":[{"line":2},{"track":1,"line":2,"word":3},{"line":2}]},{"code":"loss.reading","positions":[{"line":5}]}],
            "notices":[{"severity":"info","code":"ext.note","message":"m"}]}"#;
        let WriteAccepted::Written {
            files,
            losses,
            notices,
            lines,
        } = accept_write_output(json.as_bytes(), &c).unwrap()
        else {
            panic!("應該是寫出");
        };
        assert_eq!(files.len(), 2);
        assert_eq!(files[1].0, Role::Translation(4));
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0].count, 3);
        assert_eq!(notices.len(), 1);
        assert_eq!(lines, None);
    }

    #[test]
    fn lines_say_where_each_row_came_from() {
        let d = doc();
        let c = ctx(&d, OutputKind::Text, &[]);
        let json = r#"{"files":[{"role":"main","text":"h\na\nb"}],
            "lines":[{"row":3,"line":5,"role":"translation"},{"row":2,"line":2,"role":"main"}]}"#;
        let WriteAccepted::Written { lines, .. } =
            accept_write_output(json.as_bytes(), &c).unwrap()
        else {
            panic!("應該是寫出");
        };
        let lines = lines.unwrap();
        assert_eq!(lines[0].row, 2, "照行號排");
        assert_eq!(lines[1].role, RowRole::Translation);
        // 行號超出主檔、重複、IR 沒有這一行、空陣列、不認得的角色
        for bad in [
            r#"{"row":4,"line":2,"role":"main"}"#,
            r#"{"row":0,"line":2,"role":"main"}"#,
            r#"{"row":2,"line":9,"role":"main"}"#,
        ] {
            let j = format!(r#"{{"files":[{{"role":"main","text":"h\na\nb"}}],"lines":[{bad}]}}"#);
            assert_eq!(rule(&j, &c), "write_output", "{bad}");
        }
        let dup = r#"{"files":[{"role":"main","text":"h\na"}],"lines":[{"row":2,"line":2,"role":"main"},{"row":2,"line":5,"role":"main"}]}"#;
        assert_eq!(rule(dup, &c), "write_output");
        assert_eq!(
            rule(r#"{"files":[{"role":"main","text":"a"}],"lines":[]}"#, &c),
            "schema"
        );
        assert_eq!(
            rule(
                r#"{"files":[{"role":"main","text":"a"}],"lines":[{"row":1,"line":2,"role":"lead"}]}"#,
                &c
            ),
            "schema"
        );
    }

    #[test]
    fn out_of_range_error() {
        let d = doc();
        let c = ctx(&d, OutputKind::Text, &[]);
        let r = accept_write_output(
            br#"{"error":{"code":"write.out_of_range","positions":[{"word":3}]}}"#,
            &c,
        )
        .unwrap();
        assert_eq!(
            r,
            WriteAccepted::OutOfRange {
                positions: vec![IrLocation {
                    word: Some(3),
                    ..IrLocation::default()
                }]
            }
        );
        assert_eq!(
            rule(
                r#"{"error":{"code":"write.negative_time","positions":[{"word":3}]}}"#,
                &c
            ),
            "diagnostic"
        );
        assert_eq!(
            rule(
                r#"{"error":{"code":"write.out_of_range","positions":[{"word":99}]}}"#,
                &c
            ),
            "write_output"
        );
    }

    #[test]
    fn rejections() {
        let d = doc();
        let text = ctx(&d, OutputKind::Text, &[]);
        assert_eq!(rule(r#"{"files":[]}"#, &text), "schema");
        assert_eq!(
            rule(r#"{"files":[{"role":"main","text":"a\r\n"}]}"#, &text),
            "write_output"
        );
        assert_eq!(
            rule(r#"{"files":[{"role":"main","bytes":"YQ=="}]}"#, &text),
            "schema"
        );
        assert_eq!(
            rule(
                r#"{"files":[{"role":"main","text":"a"},{"role":"main","text":"b"}]}"#,
                &text
            ),
            "write_output"
        );
        assert_eq!(
            rule(
                r#"{"files":[{"role":"translation","track":4,"text":"b"}]}"#,
                &text
            ),
            "write_output"
        );
        assert_eq!(
            rule(r#"{"files":[{"role":"main","track":1,"text":"a"}]}"#, &text),
            "schema"
        );
        assert_eq!(
            rule(
                &format!(
                    r#"{{"files":[{{"role":"main","text":"{}"}}]}}"#,
                    "x".repeat(2000)
                ),
                &text
            ),
            "size"
        );
        assert_eq!(
            rule(
                r#"{"files":[{"role":"main","text":"a"}],"losses":[{"code":"export.x","positions":[{"line":2}]}]}"#,
                &text
            ),
            "diagnostic"
        );
        assert_eq!(
            rule(
                r#"{"files":[{"role":"main","text":"a"}],"losses":[{"code":"loss.x","positions":[{}]}]}"#,
                &text
            ),
            "write_output"
        );
        assert_eq!(
            rule(
                r#"{"files":[{"role":"main","text":"a"}],"losses":[{"code":"loss.x","positions":[{"src_line":1}]}]}"#,
                &text
            ),
            "schema"
        );
        assert_eq!(
            rule(
                r#"{"files":[{"role":"main","text":"a"}],"notices":[{"severity":"warning","code":"ext.n","message":"m"}]}"#,
                &text
            ),
            "diagnostic"
        );
        assert_eq!(
            rule(
                r#"{"files":[{"role":"main","text":"a"}],"notices":[{"severity":"info","code":"export.reopen_unknown","message":"m"}]}"#,
                &text
            ),
            "diagnostic"
        );
        assert_eq!(
            rule(
                r#"{"files":[{"role":"main","text":"a"}],"notices":[{"severity":"info","code":"ext.n","message":"m"},{"severity":"info","code":"ext.n","message":"m"}]}"#,
                &text
            ),
            "diagnostic"
        );
        assert_eq!(
            rule(
                r#"{"files":[{"role":"main","text":"a"}],"files":[]}"#,
                &text
            ),
            "schema"
        );
        let bytes = ctx(&d, OutputKind::Bytes, &[]);
        assert_eq!(
            rule(r#"{"files":[{"role":"main","bytes":"YQ"}]}"#, &bytes),
            "write_output"
        );
        assert_eq!(
            rule(r#"{"files":[{"role":"main","bytes":"Y Q=="}]}"#, &bytes),
            "write_output"
        );
    }

    #[test]
    fn base64() {
        assert_eq!(base64_decode("").unwrap(), b"");
        assert_eq!(base64_decode("YQ==").unwrap(), b"a");
        assert_eq!(base64_decode("YWI=").unwrap(), b"ab");
        assert_eq!(base64_decode("YWJj").unwrap(), b"abc");
        assert_eq!(base64_decode("+/+/").unwrap(), [0xfb, 0xff, 0xbf]);
        for bad in ["YQ", "YQ=", "Y===", "YR==", "YQ==YWJj", "YW-j", "YW_j"] {
            assert!(base64_decode(bad).is_none(), "{bad}");
        }
    }
}
