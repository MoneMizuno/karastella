//! 診斷（`docs/spec/ir-reference.md` §7；代碼全表見 `docs/spec/diagnostics.md`）。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ir::Id;

/// 嚴重度（§7）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// 有內容無法照原樣表示（被夾住、被換掉、被略過）。
    Error,
    /// 時間或內容可疑。
    Warning,
    /// 說明。
    Info,
    /// 可關閉的建議（`[reminders]`）。
    Reminder,
}

/// 組句參數的值：字串或整數（§7；diagnostics §3.3）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ArgValue {
    Int(i64),
    Str(String),
}

impl From<&str> for ArgValue {
    fn from(v: &str) -> Self {
        ArgValue::Str(v.to_string())
    }
}

impl From<String> for ArgValue {
    fn from(v: String) -> Self {
        ArgValue::Str(v)
    }
}

impl From<i64> for ArgValue {
    fn from(v: i64) -> Self {
        ArgValue::Int(v)
    }
}

impl From<u32> for ArgValue {
    fn from(v: u32) -> Self {
        ArgValue::Int(i64::from(v))
    }
}

/// 位置（§7）：IR 位置給驗證面板，原檔位置給讀檔。
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Location {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word: Option<Id>,
    /// 第幾份讀音（從 0 起算）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reading: Option<u32>,
    /// 第幾段（從 0 起算）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segment: Option<u32>,
    /// Meta.tags 的第幾個（從 0 起算）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<u32>,
    /// 原檔第幾行（從 1 起算）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src_line: Option<u32>,
    /// 原檔第幾字（從 1 起算，以純量值計）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src_col: Option<u32>,
}

/// 一條診斷。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Diagnostic {
    pub severity: Severity,
    /// `範圍.名稱`，例：`struct.duplicate_id`。
    pub code: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub args: BTreeMap<String, ArgValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Location>,
    /// 英文，只給 CLI 與記錄檔（diagnostics §4.3）。
    pub message: String,
}

impl Diagnostic {
    /// 建立一條診斷。
    pub fn new(severity: Severity, code: &str, message: impl Into<String>) -> Diagnostic {
        Diagnostic {
            severity,
            code: code.to_string(),
            args: BTreeMap::new(),
            at: None,
            message: message.into(),
        }
    }

    /// 加一個參數。
    pub fn arg(mut self, name: &str, value: impl Into<ArgValue>) -> Diagnostic {
        self.args.insert(name.to_string(), value.into());
        self
    }

    /// 設定位置。
    pub fn at(mut self, at: Location) -> Diagnostic {
        self.at = Some(at);
        self
    }
}

/// 診斷數量上限（robustness §4；diagnostics §8）：同一個代碼最多留 `max` 條（照原本的順序留前面的），其餘略過，
/// 最後每個被截斷的代碼加一條 `diag.truncated`（args：`code`、`dropped`；它自己不受上限）。
pub fn cap_per_code(diags: &mut Vec<Diagnostic>, max: usize) {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut dropped: BTreeMap<String, usize> = BTreeMap::new();
    diags.retain(|d| {
        if d.code == "diag.truncated" {
            return true;
        }
        let n = counts.entry(d.code.clone()).or_insert(0);
        *n += 1;
        if *n > max {
            *dropped.entry(d.code.clone()).or_insert(0) += 1;
            false
        } else {
            true
        }
    });
    for (code, n) in dropped {
        diags.push(
            Diagnostic::new(
                Severity::Info,
                "diag.truncated",
                format!("{n} more `{code}` diagnostics were dropped"),
            )
            .arg("code", code.as_str())
            .arg("dropped", i64::try_from(n).unwrap_or(i64::MAX)),
        );
    }
}

#[cfg(test)]
mod cap_tests {
    use super::*;

    #[test]
    fn caps_each_code_and_appends_truncated_last() {
        let mut d: Vec<Diagnostic> = (0..5)
            .map(|_| Diagnostic::new(Severity::Warning, "time.zero_gap", "m"))
            .chain(std::iter::once(Diagnostic::new(
                Severity::Info,
                "track.overlap",
                "m",
            )))
            .collect();
        cap_per_code(&mut d, 2);
        let codes: Vec<&str> = d.iter().map(|x| x.code.as_str()).collect();
        assert_eq!(
            codes,
            vec![
                "time.zero_gap",
                "time.zero_gap",
                "track.overlap",
                "diag.truncated"
            ]
        );
        let last = d.last().map(|x| x.args.clone()).unwrap_or_default();
        assert_eq!(last.get("code"), Some(&ArgValue::from("time.zero_gap")));
        assert_eq!(last.get("dropped"), Some(&ArgValue::from(3_i64)));
    }
}
