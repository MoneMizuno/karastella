//! 自動分軌用到的文字處理：行的文字、前綴、「相同」的比法（authoring-conventions §6.3、§6.4 第 1、2 點）。

use unicode_normalization::UnicodeNormalization;

use crate::chars;
use crate::ir::{Line, Ms};
use crate::unicode;

/// 行的文字＝各單位文字依序相接（ir-reference §4.5）。
pub(crate) fn line_text(l: &Line) -> String {
    l.words.iter().map(|w| w.text.as_str()).collect()
}

/// 行首符合前綴樣式的部分有幾個字（純量值）；沒有前綴是 0。
pub(crate) fn prefix_chars(text: &str) -> usize {
    chars::prefix_len(text).map_or(0, |b| text[..b].chars().count())
}

/// 前綴的名字：去掉行首空白與結尾的全形「：」或半形 `:`。兩行的前綴相不相同只比名字——
/// 冒號的寬度不代表不同的人（authoring-conventions §6.4 第 1 點）。
pub(crate) fn prefix_name(prefix: &str) -> &str {
    prefix
        .trim_start_matches(unicode::is_white_space)
        .trim_end_matches(['：', ':'])
}

/// 兩行照 §6.4 第 1 點比是「相同」：略過前綴的文字相同，而且前綴的名字相同、都沒有前綴，或只有一邊有。
/// 前綴不同的（對唱，或前綴是另一行前綴的讀音）不算。
pub(crate) fn same_line(a: &str, b: &str) -> bool {
    let (ap, bp) = (prefix_chars(a), prefix_chars(b));
    let body = |s: &str, n: usize| s.chars().skip(n).collect::<String>();
    if !same_text(&body(a, ap), &body(b, bp)) {
        return false;
    }
    if ap == 0 || bp == 0 {
        return true;
    }
    let pre = |s: &str, n: usize| s.chars().take(n).collect::<String>();
    same_text(prefix_name(&pre(a, ap)), prefix_name(&pre(b, bp)))
}

/// 行的有效開始（標籤座標）：行頭；沒有時取第一個有開始時間的單位（ir-reference §5.2）。
pub(crate) fn line_start(l: &Line) -> Option<Ms> {
    l.start.or_else(|| l.words.iter().find_map(|w| w.start))
}

/// 「相同」用的寫法：NFC、半形片假名換全形、片假名換平假名、空白去頭尾並把連續的當一個。
/// 回傳寫法的每個字，與它來自原文的第幾個字。
pub(crate) fn same_form(text: &str) -> Vec<(char, usize)> {
    let src: Vec<char> = text.chars().collect();
    let mut out: Vec<(char, usize)> = Vec::new();
    let mut k = 0usize;
    while k < src.len() {
        // 一個基底字連同後面的組合符號一起正規化
        let mut e = k + 1;
        let fold = |c: char| {
            if ('\u{FF65}'..='\u{FF9F}').contains(&c) {
                unicode::width_fold(c)
            } else {
                c
            }
        };
        let mut cluster = vec![fold(src[k])];
        while e < src.len()
            && (unicode::general(src[e]) == unicode::General::Mark
                || matches!(src[e], '\u{FF9E}' | '\u{FF9F}'))
        {
            cluster.push(fold(src[e]));
            e += 1;
        }
        for c in cluster.into_iter().nfc() {
            if unicode::is_white_space(c) {
                if out.last().is_some_and(|x| x.0 != ' ') {
                    out.push((' ', k));
                } else if out.is_empty() {
                    // 開頭的空白去掉
                }
            } else {
                out.push((chars::to_hiragana(c), k));
            }
        }
        k = e;
    }
    while out.last().is_some_and(|x| x.0 == ' ') {
        out.pop();
    }
    out
}

/// 兩段文字照「相同」的比法一樣。
pub(crate) fn same_text(a: &str, b: &str) -> bool {
    let x: Vec<char> = same_form(a).into_iter().map(|p| p.0).collect();
    let y: Vec<char> = same_form(b).into_iter().map(|p| p.0).collect();
    x == y
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_forms() {
        assert!(same_text("カナ  です", " かな です "));
        assert!(same_text("ｶﾞｷﾞ", "がぎ"));
        assert!(same_text("か\u{3099}", "が"));
        assert!(!same_text("かな", "かなa"));
        let f = same_form(" a  b");
        assert_eq!(f, vec![('a', 1), (' ', 2), ('b', 4)]);
        assert_eq!(prefix_chars("A：x"), 2);
        assert_eq!(prefix_chars("x"), 0);
        assert_eq!(prefix_name(" A："), "A");
        assert!(same_line("A：かな", "A:カナ"));
        assert!(same_line("A：かな", "かな"));
        assert!(!same_line("A：かな", "B：かな"));
        assert!(!same_line("A：かな", "A：かに"));
    }
}
