//! 讀檔的共通部分（`docs/spec/formats/README.md` §2～§5；契約見 ir-reference §9）：
//! 讀檔選項、結果、ReadError、資源上限、診斷的數量上限與排序、解碼與切行。
//!
//! 各格式的 reader 照這個順序用：[`decode`] → [`split`] → 逐行讀 → [`Diags::finish`]。

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use encoding_rs::Encoding;

use crate::diag::{ArgValue, Diagnostic, Location, Severity};
use crate::encoding::{self, Decision, Method, Options};
use crate::formats::FormatId;
use crate::ir::{Attrs, Document, Id, SourceInfo};
use crate::lines::{Lines, split_lines};

/// 資源上限（README §5.3；diagnostics §8 的診斷數量上限）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// 檔案大小（原檔位元組）。
    pub file_bytes: u64,
    /// 行數（一行多個時間的每一份算一行，原本那一行不另算）。
    pub line_count: usize,
    /// 單位數（含展開出來的行的單位）。
    pub unit_count: usize,
    /// 單行長度（解碼後的 UTF-8 位元組，不含換行）。
    pub line_bytes: usize,
    /// 讀檔時間（含解碼與讀完之後的處理）。
    pub timeout: Duration,
    /// 同一個代碼最多留幾條診斷（README §5.2）。
    pub diags_per_code: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            file_bytes: super::limits::FILE_BYTES,
            line_count: 100_000,
            unit_count: 2_000_000,
            line_bytes: 64 * 1024,
            timeout: Duration::from_secs(2),
            diags_per_code: 200,
        }
    }
}

/// 拆演唱者的預設分隔符（metadata-and-info-block §6 的 `artist_separators`）。
pub const DEFAULT_ARTIST_SEPARATORS: [&str; 9] =
    [";", "；", "、", "／", "/", ",", "×", "&", "feat."];

/// 讀檔選項（ir-reference §9）。指定格式不在這裡：呼叫哪一個 reader 就是哪一種格式。
#[derive(Clone, Debug)]
pub struct ReadOptions {
    /// 指定的（或這個檔記住的）編碼，覆蓋偵測（encoding-detection §3.3 第 1 步）。
    pub encoding: Option<(&'static Encoding, Method)>,
    pub limits: Limits,
    /// 語言提示（容器提供；填進主軌的 lang）。
    pub lang: Option<String>,
    /// 拆演唱者的分隔符。
    pub artist_separators: Vec<String>,
}

impl Default for ReadOptions {
    fn default() -> Self {
        ReadOptions {
            encoding: None,
            limits: Limits::default(),
            lang: None,
            artist_separators: DEFAULT_ARTIST_SEPARATORS
                .iter()
                .map(|s| s.to_string())
                .collect(),
        }
    }
}

/// 讀檔的結果。
#[derive(Clone, Debug)]
pub struct ReadOutput {
    pub document: Document,
    /// 照 README §5.2 排好的診斷。
    pub diagnostics: Vec<Diagnostic>,
    /// 交給讀完之後的辨識用的行來源（不存進 IR）。
    pub origins: LineOrigins,
}

/// 讀檔當下的行來源（authoring-conventions §6.1、§6.2）：辨識照原檔行號排行的順序，
/// 一行多個時間展開出來的行在分軌之後要重排。只在讀檔當下有，不存進 IR。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineOrigins {
    /// 主軌的行 → （原檔行號，同一行裡的順序）。一行多個時間展開出來的各份用原本那一行的行號、照標籤的順序；
    /// 字幕格式是 cue（或事件）開始的行號。
    pub order: BTreeMap<Id, (u32, u32)>,
    /// 一行多個時間展開出來的行（ir-reference §5.6）。
    pub expanded: BTreeSet<Id>,
}

/// 讀檔失敗（資源上限；diagnostics §3.2、§5.6）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadError {
    pub code: String,
    pub args: BTreeMap<String, ArgValue>,
    /// 只有 `limit.line_length` 用（那一行的 src_line）。
    pub at: Option<Box<Location>>,
    /// 英文，只給 CLI 與記錄檔。
    pub message: String,
}

impl ReadError {
    fn limit(code: &str, args: &[(&str, ArgValue)], message: String) -> ReadError {
        ReadError {
            code: code.to_string(),
            args: args
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
            at: None,
            message,
        }
    }

    pub(crate) fn line_count(limit: usize) -> ReadError {
        ReadError::limit(
            "limit.line_count",
            &[("limit", int(limit))],
            format!("more than {limit} lines"),
        )
    }

    /// 檔案太大；`actual`＝實際（或展開到超過時的）大小。
    pub(crate) fn file_size(limit: u64, actual: u64) -> ReadError {
        ReadError::limit(
            "limit.file_size",
            &[("limit", int(limit)), ("actual", int(actual))],
            format!("{actual} bytes exceeds the limit of {limit} bytes"),
        )
    }

    pub(crate) fn unit_count(limit: usize) -> ReadError {
        ReadError::limit(
            "limit.unit_count",
            &[("limit", int(limit))],
            format!("more than {limit} units"),
        )
    }
}

fn int(n: impl TryInto<i64>) -> ArgValue {
    ArgValue::Int(n.try_into().unwrap_or(i64::MAX))
}

/// 不超過這麼大（位元組）的檔，讀檔時間的上限放寬 [`SMALL_FILE_SLACK`] 倍：計算量本來就小，正常幾毫秒就讀完；
/// 這時還超過上限的，是電腦忙到程式停頓（記憶體不夠、硬碟塞滿、剛從睡眠回來），不是檔案有問題。
const SMALL_FILE: usize = 64 * 1024;
const SMALL_FILE_SLACK: u32 = 10;

/// 讀檔的計時（README §5.3：reader 自己計時，到上限就停）。
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    start: Instant,
    limit: Duration,
}

impl Clock {
    /// `bytes`：原檔的大小。
    pub fn start(limits: &Limits, bytes: usize) -> Clock {
        let slack = if bytes <= SMALL_FILE {
            SMALL_FILE_SLACK
        } else {
            1
        };
        Clock {
            start: Instant::now(),
            limit: limits.timeout.saturating_mul(slack),
        }
    }

    /// 超過時間上限時回傳 `limit.timeout`。每一行（每一個 cue、每一條事件）呼叫一次：一行最長 64 KB，刻意寫得難讀時光一行就要
    /// 不少時間，隔很多行才看會晚很久才停。
    pub fn check(&self) -> Result<(), ReadError> {
        if self.start.elapsed() > self.limit {
            let ms = self.limit.as_millis();
            return Err(ReadError::limit(
                "limit.timeout",
                &[("limit", int(ms))],
                format!("reading took longer than {ms} ms"),
            ));
        }
        Ok(())
    }
}

/// 讀的時候照抄出來的文字（一行多個時間的每一份、`@Ruby` 套到的每一處、寫在每個單位的演唱者）：合計不超過檔案大小的上限
/// （README §5.3），幾十 KB 的檔才不會展開成好幾 GB。
#[derive(Clone, Copy, Debug)]
pub(crate) struct Copied {
    limit: u64,
    sum: u64,
}

impl Copied {
    pub(crate) fn new(limits: &Limits) -> Copied {
        Copied {
            limit: limits.file_bytes,
            sum: 0,
        }
    }

    /// 又照抄了 `bytes` 個位元組。
    pub(crate) fn add(&mut self, bytes: usize) -> Result<(), ReadError> {
        self.sum = self
            .sum
            .saturating_add(u64::try_from(bytes).unwrap_or(u64::MAX));
        if self.sum > self.limit {
            return Err(ReadError::file_size(self.limit, self.sum));
        }
        Ok(())
    }
}

/// 診斷的收集：同一個代碼最多留 N 條，回傳前排序（README §5.2）。
#[derive(Debug)]
pub struct Diags {
    per_code: usize,
    list: Vec<Diagnostic>,
    /// 代碼 → （留下的條數、略過的條數）。
    counts: BTreeMap<String, (usize, usize)>,
}

impl Diags {
    pub fn new(limits: &Limits) -> Diags {
        Diags {
            per_code: limits.diags_per_code,
            list: Vec::new(),
            counts: BTreeMap::new(),
        }
    }

    /// 這個代碼已經留滿了：記成略過一條、回 true，呼叫端不必再組診斷、算位置（一行可以有幾萬處，每一處的位置都要從行首數）。
    pub(crate) fn full(&mut self, code: &str) -> bool {
        match self.counts.get_mut(code) {
            Some(c) if c.0 >= self.per_code => {
                c.1 += 1;
                true
            }
            _ => false,
        }
    }

    pub fn push(&mut self, d: Diagnostic) {
        let c = self.counts.entry(d.code.clone()).or_insert((0, 0));
        if c.0 < self.per_code {
            c.0 += 1;
            self.list.push(d);
        } else {
            c.1 += 1;
        }
    }

    /// 排序並加上 `diag.truncated`：照（src_line、src_col、代碼）穩定排序；
    /// 沒有原檔位置的排在最後（照產生的先後），`diag.truncated` 一律在最後。
    pub fn finish(self) -> Vec<Diagnostic> {
        let mut list = self.list;
        list.sort_by(|a, b| key(a).cmp(&key(b)));
        for (code, (_, dropped)) in self.counts {
            if dropped > 0 {
                list.push(
                    Diagnostic::new(
                        Severity::Info,
                        "diag.truncated",
                        format!("{dropped} more `{code}` diagnostics were dropped"),
                    )
                    .arg("code", code)
                    .arg("dropped", int(dropped)),
                );
            }
        }
        list
    }
}

/// 排序鍵：沒有原檔位置的一律排在後面，彼此不比（穩定排序保持產生的先後）。
fn key(d: &Diagnostic) -> (bool, u32, u32, &str) {
    match d
        .at
        .as_ref()
        .and_then(|a| a.src_line.map(|l| (l, a.src_col)))
    {
        Some((line, col)) => (false, line, col.unwrap_or(0), d.code.as_str()),
        None => (true, 0, 0, ""),
    }
}

/// 原檔位置。
pub fn at_src(src_line: u32, src_col: Option<u32>) -> Location {
    Location {
        src_line: Some(src_line),
        src_col,
        ..Location::default()
    }
}

/// 一行裡位元組位置 → src_col（以純量值計、從 1 起算）。
pub fn col_of(line: &str, byte_pos: usize) -> u32 {
    let n = line.get(..byte_pos).map_or(0, |s| s.chars().count());
    u32::try_from(n + 1).unwrap_or(u32::MAX)
}

/// 解碼的結果（README §3）。
#[derive(Debug)]
pub struct Source {
    pub text: String,
    pub decision: Decision,
    /// 解碼器換成 U+FFFD 的位置（純量值索引）。
    replaced: Vec<usize>,
}

/// 第 1～2 步：檔案大小、決定編碼、解碼。編碼的診斷移進 `diags`。
pub fn decode(
    bytes: &[u8],
    format: FormatId,
    opts: &ReadOptions,
    diags: &mut Diags,
) -> Result<Source, ReadError> {
    let size = bytes.len() as u64;
    let limit = opts.limits.file_bytes;
    if size > limit {
        return Err(ReadError::file_size(limit, size));
    }
    let mut decision = encoding::decide(
        bytes,
        Options {
            specified: opts.encoding,
            format_requires_utf8: format.requires_utf8(),
        },
    );
    for d in std::mem::take(&mut decision.diagnostics) {
        diags.push(d);
    }
    let d = encoding::decode(bytes, &decision, true);
    Ok(Source {
        text: d.text,
        decision,
        replaced: d.replaced,
    })
}

/// 第 3 步：切行、檢查行數與單行長度；順便給解碼的診斷。
/// `count_lines`＝false 時不檢查行數（ASS 由 reader 分區段時數，README §5.3）。
pub fn split<'a>(
    src: &'a Source,
    limits: &Limits,
    count_lines: bool,
    diags: &mut Diags,
) -> Result<Lines<'a>, ReadError> {
    if let Some(d) = encoding::leading_bom_diagnostic(&src.text) {
        diags.push(d);
    }
    let lines = split_lines(&src.text);
    if count_lines && lines.lines.len() > limits.line_count {
        return Err(ReadError::line_count(limits.line_count));
    }
    if let Some(l) = lines
        .lines
        .iter()
        .find(|l| l.text.len() > limits.line_bytes)
    {
        let limit = limits.line_bytes;
        let mut e = ReadError::limit(
            "limit.line_length",
            &[("limit", int(limit))],
            format!("line {} is longer than {limit} bytes", l.src_line),
        );
        e.at = Some(Box::new(at_src(l.src_line, None)));
        return Err(e);
    }
    decode_replaced(src, &lines, diags);
    Ok(lines)
}

/// `text.decode_replaced`：每一行一條，args 是換掉了幾處，at 是第一處（README §3.2）。
fn decode_replaced(src: &Source, lines: &Lines<'_>, diags: &mut Diags) {
    if src.replaced.is_empty() {
        return;
    }
    // 純量值索引 → 位元組位置
    let mut bytes_at = Vec::with_capacity(src.replaced.len());
    let mut want = src.replaced.iter().peekable();
    for (ci, (bi, _)) in src.text.char_indices().enumerate() {
        while want.peek().is_some_and(|w| **w == ci) {
            bytes_at.push(bi);
            want.next();
        }
        if want.peek().is_none() {
            break;
        }
    }
    let mut k = 0usize;
    for l in &lines.lines {
        let end = l.offset + l.text.len();
        while k < bytes_at.len() && bytes_at[k] < l.offset {
            k += 1;
        }
        let first = k;
        while k < bytes_at.len() && bytes_at[k] < end {
            k += 1;
        }
        if k > first {
            let col = col_of(l.text, bytes_at[first] - l.offset);
            diags.push(
                Diagnostic::new(
                    Severity::Error,
                    "text.decode_replaced",
                    "undecodable bytes were replaced with U+FFFD",
                )
                .arg("count", int(k - first))
                .at(at_src(l.src_line, Some(col))),
            );
        }
    }
}

/// 第 6 步的共通部分：SourceInfo（format、encoding、encoding_confidence、bom、newline、final_newline、unedited）。
/// decimals 與 options 由各格式填。
pub fn source_info(format: FormatId, src: &Source, lines: &Lines<'_>) -> SourceInfo {
    SourceInfo {
        format: format.as_str().to_string(),
        encoding: Some(src.decision.label()),
        encoding_confidence: src.decision.level.map(|l| l.value()),
        bom: Some(src.decision.bom()),
        newline: lines.newline,
        final_newline: Some(lines.final_newline),
        decimals: None,
        file_name: None,
        stored_as: None,
        sha256: None,
        unedited: true,
        options: Attrs::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 預設的資源上限照 formats/README §5.3（樣本 021 用小的上限測機制，這裡守住預設值）。
    #[test]
    fn default_limits_match_readme() {
        let l = Limits::default();
        assert_eq!(l.file_bytes, 32 * 1024 * 1024);
        assert_eq!(l.line_count, 100_000);
        assert_eq!(l.unit_count, 2_000_000);
        assert_eq!(l.line_bytes, 64 * 1024);
        assert_eq!(l.timeout, Duration::from_secs(2));
        assert_eq!(l.diags_per_code, 200);
    }

    /// 牆鐘的時間上限：過了上限就回 `limit.timeout`（樣本為了慢的機器把上限放寬，這裡守住機制本身）。
    #[test]
    fn the_clock_stops_reading_after_the_limit() {
        let limits = Limits {
            timeout: Duration::ZERO,
            ..Limits::default()
        };
        let clock = Clock::start(&limits, 0);
        let deadline = Instant::now() + Duration::from_millis(50);
        while Instant::now() < deadline && clock.check().is_ok() {}
        assert!(matches!(clock.check(), Err(e) if e.code == "limit.timeout"));
        let limits = Limits::default();
        assert!(
            Clock::start(&limits, 0).check().is_ok(),
            "預設的上限一開始不會到"
        );
        // 小檔放寬十倍，大檔照設定
        assert_eq!(Clock::start(&limits, 64 * 1024).limit.as_secs(), 20);
        assert_eq!(Clock::start(&limits, 64 * 1024 + 1).limit.as_secs(), 2);
    }

    #[test]
    fn truncation_and_order() {
        let limits = Limits {
            diags_per_code: 2,
            ..Limits::default()
        };
        let mut d = Diags::new(&limits);
        for line in [3u32, 1, 2] {
            d.push(Diagnostic::new(Severity::Info, "a.x", "").at(at_src(line, None)));
        }
        d.push(Diagnostic::new(Severity::Info, "b.y", ""));
        d.push(Diagnostic::new(Severity::Info, "a.z", "").at(at_src(1, Some(5))));
        let out = d.finish();
        let got: Vec<(&str, Option<u32>)> = out
            .iter()
            .map(|x| (x.code.as_str(), x.at.as_ref().and_then(|a| a.src_line)))
            .collect();
        assert_eq!(
            got,
            vec![
                ("a.x", Some(1)),
                ("a.z", Some(1)),
                ("a.x", Some(3)),
                ("b.y", None),
                ("diag.truncated", None)
            ]
        );
        assert_eq!(out[4].args["dropped"], ArgValue::Int(1));
    }

    #[test]
    fn decode_replaced_per_line() {
        let bytes = b"ok\nx\xffy\xfe\n\xff";
        let opts = ReadOptions {
            encoding: Some((encoding_rs::UTF_8, Method::Specified)),
            ..ReadOptions::default()
        };
        let mut d = Diags::new(&opts.limits);
        let src = decode(bytes, FormatId::A2, &opts, &mut d).expect("有值");
        let lines = split(&src, &opts.limits, true, &mut d).expect("有值");
        assert_eq!(lines.lines.len(), 3);
        let out = d.finish();
        let got: Vec<(u32, u32, &ArgValue)> = out
            .iter()
            .filter(|x| x.code == "text.decode_replaced")
            .map(|x| {
                let a = x.at.as_ref().expect("有值");
                (
                    a.src_line.expect("有值"),
                    a.src_col.expect("有值"),
                    &x.args["count"],
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![(2, 2, &ArgValue::Int(2)), (3, 1, &ArgValue::Int(1))]
        );
    }

    #[test]
    fn limits_fail_whole_file() {
        let opts = ReadOptions {
            limits: Limits {
                file_bytes: 3,
                ..Limits::default()
            },
            ..ReadOptions::default()
        };
        let mut d = Diags::new(&opts.limits);
        assert_eq!(
            decode(b"abcd", FormatId::A2, &opts, &mut d)
                .expect_err("要失敗")
                .code,
            "limit.file_size"
        );
        let opts = ReadOptions {
            limits: Limits {
                line_bytes: 2,
                line_count: 1,
                ..Limits::default()
            },
            ..ReadOptions::default()
        };
        let mut d = Diags::new(&opts.limits);
        let src = decode(b"abc", FormatId::A2, &opts, &mut d).expect("有值");
        let e = split(&src, &opts.limits, true, &mut d).expect_err("要失敗");
        assert_eq!(e.code, "limit.line_length");
        let src = decode(b"a\nb", FormatId::A2, &opts, &mut d).expect("有值");
        let e = split(&src, &opts.limits, true, &mut d).expect_err("要失敗");
        assert_eq!(e.code, "limit.line_count");
    }
}
