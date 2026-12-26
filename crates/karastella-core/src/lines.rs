//! 切行（`docs/spec/formats/README.md` §4）。
//!
//! 換行只有 CRLF、LF、單獨的 CR；U+2028、U+2029、U+0085、U+000B、U+000C 是文字。
//! 檔尾的換行後面不算一行；空檔是零行。

use crate::ir::Newline;

/// 一行：文字不含換行；`src_line` 從 1 起算。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SrcLine<'a> {
    pub src_line: u32,
    pub text: &'a str,
    /// 這一行在整份文字裡的位元組位置（解碼錯誤對到行用）。
    pub offset: usize,
}

/// 切好的行與換行的事實（SourceInfo.newline、final_newline）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lines<'a> {
    pub lines: Vec<SrcLine<'a>>,
    /// 整份只出現一種換行 → 那一種；兩種以上 → `Mixed`；沒有換行 → None。
    pub newline: Option<Newline>,
    pub final_newline: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Seen {
    Lf,
    Crlf,
    Cr,
}

/// 切行。
pub fn split_lines<'a>(text: &'a str) -> Lines<'a> {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut seen: Vec<Seen> = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut n: u32 = 0;
    let mut push = |s: usize, e: usize, lines: &mut Vec<SrcLine<'a>>| {
        n = n.saturating_add(1);
        // 換行字元都是 ASCII，切點一定在字元邊界上
        lines.push(SrcLine {
            src_line: n,
            text: text.get(s..e).unwrap_or(""),
            offset: s,
        });
    };
    let mut final_newline = false;
    while i < bytes.len() {
        let kind = match bytes[i] {
            b'\r' if bytes.get(i + 1) == Some(&b'\n') => Some((Seen::Crlf, 2)),
            b'\r' => Some((Seen::Cr, 1)),
            b'\n' => Some((Seen::Lf, 1)),
            _ => None,
        };
        if let Some((k, len)) = kind {
            push(start, i, &mut lines);
            if !seen.contains(&k) {
                seen.push(k);
            }
            i += len;
            start = i;
            final_newline = i == bytes.len();
        } else {
            i += 1;
        }
    }
    if start < bytes.len() {
        push(start, bytes.len(), &mut lines);
        final_newline = false;
    }
    let newline = match seen.as_slice() {
        [] => None,
        [Seen::Lf] => Some(Newline::Lf),
        [Seen::Crlf] => Some(Newline::Crlf),
        [Seen::Cr] => Some(Newline::Cr),
        _ => Some(Newline::Mixed),
    };
    Lines {
        lines,
        newline,
        final_newline,
    }
}

/// 只有半形空白與 Tab（或是空的）的行（README §10.10、lrc-family §3.1）。
pub fn is_blank(s: &str) -> bool {
    s.chars().all(|c| c == ' ' || c == '\t')
}

/// 去掉頭尾的半形空白與 Tab。
pub fn trim_ws(s: &str) -> &str {
    s.trim_matches(|c| c == ' ' || c == '\t')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts<'a>(l: &Lines<'a>) -> Vec<&'a str> {
        l.lines.iter().map(|x| x.text).collect()
    }

    #[test]
    fn readme_examples() {
        let l = split_lines("a\nb\n");
        assert_eq!(texts(&l), ["a", "b"]);
        assert!(l.final_newline);
        assert_eq!(l.newline, Some(Newline::Lf));
        let l = split_lines("a\nb");
        assert_eq!(texts(&l), ["a", "b"]);
        assert!(!l.final_newline);
        let l = split_lines("");
        assert!(l.lines.is_empty());
        assert_eq!(l.newline, None);
    }

    #[test]
    fn crlf_cr_mixed_and_unicode_separators() {
        let l = split_lines("a\r\nb\rc\u{2028}d\u{85}e\n");
        assert_eq!(texts(&l), ["a", "b", "c\u{2028}d\u{85}e"]);
        assert_eq!(l.newline, Some(Newline::Mixed));
        assert_eq!(l.lines[2].src_line, 3);
        assert_eq!(split_lines("x\r\n").newline, Some(Newline::Crlf));
        let l = split_lines("\n\n");
        assert_eq!(texts(&l), ["", ""]);
    }
}
