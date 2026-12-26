//! 「以指定方式重新開啟」要的資料（design/dialogs §3；encoding-detection §7.1、§7.3；formats/README §7.3）。
//!
//! - [`encoding_report`]：自動偵測的結果與級距，「常用」與「其他編碼」兩段，每一項整份照它解會換掉幾處（WHATWG 的錯誤數）。
//! - [`preview`]：照指定的編碼（或自動偵測）解前幾行；BOM 和選的編碼不一致時 BOM 照內容顯示（不切掉）。
//! - [`format_scores`]：每一種格式的偵測分數（照分數排；內建與外掛一起）。
//! - 記住的編碼與格式存在設定模組的 `records/encoding.json`；鍵是交給 reader 的位元組的 SHA-256。

use encoding_rs::Encoding;

use crate::encoding::{self, Level, Method, Options as EncOptions, decide, decode};
use crate::plugins::host::{Found, Host};

/// 「常用」那一段的順序（§7.1 第 2 段；§3.8 的候選排在它前面）。
pub const COMMON: &[&str] = &[
    "utf-8",
    "utf-16le",
    "utf-16be",
    "shift_jis",
    "euc-jp",
    "iso-2022-jp",
    "big5",
    "gbk",
    "gb18030",
    "euc-kr",
    "windows-1252",
];

/// 「其他編碼」（§4.1 其餘與 §4.2）。
pub const OTHER: &[&str] = &[
    "windows-1250",
    "windows-1251",
    "windows-1253",
    "windows-1254",
    "windows-1255",
    "windows-1256",
    "windows-1257",
    "windows-1258",
    "windows-874",
    "iso-8859-2",
    "iso-8859-3",
    "iso-8859-4",
    "iso-8859-5",
    "iso-8859-6",
    "iso-8859-7",
    "iso-8859-8",
    "iso-8859-8-i",
    "iso-8859-10",
    "iso-8859-13",
    "iso-8859-14",
    "iso-8859-15",
    "iso-8859-16",
    "koi8-r",
    "koi8-u",
    "ibm866",
    "macintosh",
    "x-mac-cyrillic",
];

/// 編碼清單的一項。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncodingChoice {
    /// WHATWG 標籤（小寫）
    pub label: String,
    /// 整份照它解會換掉幾處
    pub replaced: usize,
    /// 「常用」段（含 §3.8 的候選）；false＝「其他編碼」
    pub common: bool,
}

/// 自動偵測的結果與清單。
#[derive(Clone, Debug, PartialEq)]
pub struct EncodingReport {
    /// 自動偵測採用的
    pub detected: String,
    pub level: Option<Level>,
    pub method: Method,
    /// 被 BOM、容器或格式規定蓋過時，偵測本來的結果
    pub overridden: Option<String>,
    pub choices: Vec<EncodingChoice>,
}

fn replaced(bytes: &[u8], enc: &'static Encoding) -> usize {
    let d = decide(
        bytes,
        EncOptions {
            specified: Some((enc, Method::Specified)),
            format_requires_utf8: false,
        },
    );
    decode(bytes, &d, true).replaced.len()
}

/// 「指定編碼…」的清單（§7.1）：常用段照（換掉幾處由少到多、原本的順序）排，其他編碼照標籤排。
pub fn encoding_report(bytes: &[u8]) -> EncodingReport {
    let d = decide(bytes, EncOptions::default());
    let detected = encoding::label(d.encoding);
    let overridden = d
        .detected
        .filter(|(e, _)| *e != d.encoding)
        .map(|(e, _)| encoding::label(e));
    let mut order: Vec<String> = Vec::new();
    for e in d.alternatives.iter().map(|e| encoding::label(e)) {
        if !order.contains(&e) {
            order.push(e);
        }
    }
    for e in COMMON {
        if !order.iter().any(|x| x == e) {
            order.push((*e).to_string());
        }
    }
    let mut common: Vec<(usize, usize, String)> = order
        .into_iter()
        .enumerate()
        .filter_map(|(i, l)| encoding::parse_label(&l).map(|e| (replaced(bytes, e), i, l)))
        .collect();
    common.sort();
    let mut choices: Vec<EncodingChoice> = common
        .into_iter()
        .map(|(n, _, label)| EncodingChoice {
            label,
            replaced: n,
            common: true,
        })
        .collect();
    let mut other: Vec<&str> = OTHER
        .iter()
        .copied()
        .filter(|l| !choices.iter().any(|c| c.label == *l))
        .collect();
    other.sort_unstable();
    for l in other {
        if let Some(e) = encoding::parse_label(l) {
            choices.push(EncodingChoice {
                label: l.to_string(),
                replaced: replaced(bytes, e),
                common: false,
            });
        }
    }
    EncodingReport {
        detected,
        level: d.level,
        method: d.method,
        overridden,
        choices,
    }
}

/// 前 `lines` 行的預覽：`encoding` 是 None 時照自動偵測。BOM 和選的編碼不一致時照內容顯示（不切掉）。
pub fn preview(bytes: &[u8], encoding: Option<&'static Encoding>, lines: usize) -> String {
    let d = decide(
        bytes,
        EncOptions {
            specified: encoding.map(|e| (e, Method::Specified)),
            format_requires_utf8: false,
        },
    );
    // 前 64 KiB 就夠 20 行；截斷處的半個字不算錯
    let head = &bytes[..bytes.len().min(64 * 1024)];
    let text = decode(head, &d, head.len() == bytes.len()).text;
    text.split_inclusive(['\n'])
        .take(lines)
        .collect::<String>()
        .trim_end_matches(['\r', '\n'])
        .to_string()
}

/// 每一種格式的偵測分數（照分數由高到低，同分照偵測的順序）：`encoding` 是指定的編碼。
pub fn format_scores(
    host: &Host<'_>,
    bytes: &[u8],
    ext: &str,
    encoding: Option<&'static Encoding>,
) -> Vec<(Found, u32)> {
    let d = host.detect(
        bytes,
        ext,
        EncOptions {
            specified: encoding.map(|e| (e, Method::Specified)),
            format_requires_utf8: false,
        },
    );
    let mut out: Vec<(Found, u32)> = d.ranked.clone();
    for f in &crate::formats::FormatId::ORDER {
        let found = Found::Builtin(*f);
        if !out.iter().any(|(x, _)| *x == found) {
            out.push((found, 0));
        }
    }
    for f in host.formats().iter().filter(|f| f.desc.read) {
        let found = Found::Ext(f.id.clone());
        if !out.iter().any(|(x, _)| *x == found) {
            out.push((found, 0));
        }
    }
    // 同分照偵測的順序（README §7.3：內建在前、照 FormatId::ORDER；穩定排序）
    out.sort_by_key(|x| std::cmp::Reverse(x.1));
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::plugins::host::NoCalls;

    #[test]
    fn shift_jis_bytes_rank_shift_jis_first() {
        let (bytes, _, _) = encoding_rs::SHIFT_JIS
            .encode("[00:01.00]あいうえお、かきくけこ\n[00:02.00]さしすせそ\n");
        let r = encoding_report(&bytes);
        assert_eq!(r.detected, "shift_jis");
        // 常用段照換掉幾處由少到多：解得乾淨的（shift_jis 與同樣解得乾淨的候選）在前
        let common: Vec<&EncodingChoice> = r.choices.iter().filter(|c| c.common).collect();
        assert!(common.windows(2).all(|w| w[0].replaced <= w[1].replaced));
        assert!(
            common
                .iter()
                .any(|c| c.label == "shift_jis" && c.replaced == 0)
        );
        assert!(
            r.choices
                .iter()
                .any(|c| c.label == "utf-8" && c.replaced > 0)
        );
        // 其他編碼在後面、照標籤排
        let other: Vec<&str> = r
            .choices
            .iter()
            .filter(|c| !c.common)
            .map(|c| c.label.as_str())
            .collect();
        let mut sorted = other.clone();
        sorted.sort_unstable();
        assert_eq!(other, sorted);
        assert!(
            r.choices
                .iter()
                .all(|c| c.label != "replacement" && c.label != "x-user-defined")
        );
    }

    #[test]
    fn preview_keeps_a_conflicting_bom_and_limits_lines() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        for i in 0..30 {
            bytes.extend(format!("[00:{i:02}.00]line {i}\n").as_bytes());
        }
        let p = preview(&bytes, None, 20);
        assert_eq!(p.lines().count(), 20);
        assert!(!p.starts_with('\u{FEFF}'));
        let latin = preview(&bytes, Some(encoding_rs::WINDOWS_1252), 20);
        assert!(latin.starts_with("ï»¿"));
    }

    #[test]
    fn format_scores_list_every_builtin_format_once() {
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let s = format_scores(&host, b"[00:01.00]<00:01.00>a<00:02.00>\n", "lrc", None);
        assert_eq!(s[0].0, Found::Builtin(crate::formats::FormatId::A2));
        assert_eq!(s.len(), crate::formats::FormatId::ORDER.len());
        assert!(s.windows(2).all(|w| w[0].1 >= w[1].1));
    }
}
