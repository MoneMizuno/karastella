//! 羅馬字音節（authoring-conventions 附錄 A）與英文常用詞（附錄 B）。
//!
//! 一個詞要能完整切成音節才算；不分大小寫，先做 NFC（全形照半形比，char-classes §8.4）。

use unicode_normalization::UnicodeNormalization;

use crate::unicode;

/// 音節表。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Table {
    /// 日文（平文式、訓令式、日本式的聯集，外加外來語音）。
    Ja,
    /// 漢語拼音與粵拼的聯集。
    Zh,
    /// 韓文（文化觀光部式）。
    Ko,
}

/// 比較用：全形換半形、NFC、大小寫折疊。
pub(crate) fn fold(word: &str) -> String {
    let w: String = word.chars().map(unicode::width_fold).collect();
    unicode::case_fold(&w.nfc().collect::<String>())
}

/// 以空白與標點切詞（詞中的 `'` 與 `-` 不切，char-classes §6.2）。
pub(crate) fn words(text: &str) -> Vec<String> {
    let cs: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    let letter = |c: char| {
        matches!(
            unicode::general(c),
            unicode::General::Letter | unicode::General::Number | unicode::General::Mark
        )
    };
    for (i, &c) in cs.iter().enumerate() {
        let inner = matches!(c, '\'' | '’' | '-' | '‐' | '‑')
            && i > 0
            && letter(cs[i - 1])
            && cs.get(i + 1).is_some_and(|&n| letter(n));
        if letter(c) || inner {
            cur.push(c);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// 這個詞能不能完整切成這張表的音節。
pub(crate) fn fits(word: &str, table: Table) -> bool {
    let w = fold(word);
    match table {
        Table::Ja => ja(&w),
        Table::Zh => zh(&w),
        Table::Ko => ko(&w),
    }
}

/// 從每個可到達的位置往後試；`step` 回傳從 p 開始一個音節之後可以到的位置。
fn reach(chars: &[char], step: impl Fn(&[char], usize, &mut Vec<usize>)) -> bool {
    let n = chars.len();
    if n == 0 {
        return false;
    }
    let mut ok = vec![false; n + 1];
    ok[0] = true;
    let mut next = Vec::new();
    for p in 0..n {
        if !ok[p] {
            continue;
        }
        next.clear();
        step(chars, p, &mut next);
        for &q in &next {
            if q <= n {
                ok[q] = true;
            }
        }
    }
    ok[n]
}

fn starts(chars: &[char], p: usize, s: &str) -> bool {
    s.chars()
        .enumerate()
        .all(|(k, c)| chars.get(p + k) == Some(&c))
}

fn len(s: &str) -> usize {
    s.chars().count()
}

const JA_CONS: &[&str] = &[
    "sh", "ch", "ts", "ky", "gy", "sy", "zy", "ty", "dy", "ny", "hy", "by", "py", "my", "ry", "jy",
    "kw", "gw", "k", "g", "s", "z", "t", "d", "n", "h", "b", "p", "m", "y", "r", "w", "f", "j",
    "v",
];
const JA_VOWELS: &[char] = &[
    'a', 'i', 'u', 'e', 'o', 'ā', 'ī', 'ū', 'ē', 'ō', 'â', 'î', 'û', 'ê', 'ô',
];

fn ja(w: &str) -> bool {
    let cs: Vec<char> = w.chars().collect();
    reach(&cs, |c, p, out| {
        let vowel_at = |k: usize| c.get(k).is_some_and(|x| JA_VOWELS.contains(x));
        // 〔子音〕母音〔h，只在 o 後面〕
        let mut heads = vec![p];
        for cons in JA_CONS {
            if starts(c, p, cons) {
                heads.push(p + len(cons));
            }
        }
        for h in heads {
            if vowel_at(h) {
                out.push(h + 1);
                if matches!(c[h], 'o' | 'ō' | 'ô') && c.get(h + 1) == Some(&'h') {
                    out.push(h + 2);
                }
            }
        }
        // 撥音
        if c[p] == 'n' {
            let nx = c.get(p + 1);
            if nx.is_none_or(|x| !JA_VOWELS.contains(x) && *x != 'y') {
                out.push(p + 1);
            }
            if matches!(nx, Some('\'' | '’' | '-')) {
                out.push(p + 2);
            }
        }
        if c[p] == 'm' && matches!(c.get(p + 1), Some('b' | 'm' | 'p')) {
            out.push(p + 1);
        }
        // 促音：下一個音節的子音重複一次，或 tch
        if p + 1 < c.len()
            && c[p] == c[p + 1]
            && c[p].is_ascii_lowercase()
            && !matches!(c[p], 'a' | 'i' | 'u' | 'e' | 'o' | 'n')
        {
            out.push(p + 1);
        }
        if starts(c, p, "tch") {
            out.push(p + 1);
        }
        // 音節之間的 `-` 當長音
        if p > 0 && c[p] == '-' {
            out.push(p + 1);
        }
    })
}

const PY_INITIALS: &[&str] = &[
    "zh", "ch", "sh", "b", "p", "m", "f", "d", "t", "n", "l", "g", "k", "h", "j", "q", "x", "r",
    "z", "c", "s", "y", "w",
];
const PY_FINALS: &[&str] = &[
    "a", "o", "e", "i", "u", "ü", "ai", "ei", "ui", "ao", "ou", "iu", "ie", "üe", "ue", "er", "an",
    "en", "in", "un", "ün", "ang", "eng", "ing", "ong", "ia", "iao", "ian", "iang", "iong", "ua",
    "uo", "uai", "uan", "uang", "ueng",
];
const JP_INITIALS: &[&str] = &[
    "ng", "gw", "kw", "b", "p", "m", "f", "d", "t", "n", "l", "g", "k", "h", "w", "z", "c", "s",
    "j",
];
const JP_FINALS: &[&str] = &[
    "aa", "aai", "aau", "aam", "aan", "aang", "aap", "aat", "aak", "a", "ai", "au", "am", "an",
    "ang", "ap", "at", "ak", "e", "ei", "eu", "em", "en", "eng", "ep", "et", "ek", "i", "iu", "im",
    "in", "ing", "ip", "it", "ik", "o", "oi", "ou", "on", "ong", "ot", "ok", "oe", "oeng", "oek",
    "eoi", "eon", "eot", "u", "ui", "un", "ung", "ut", "uk", "yu", "yun", "yut",
];

/// 拼音：去掉聲調符號（ü 留著）、`v` 與 `u:` 換成 ü。
fn pinyin_form(w: &str) -> Vec<char> {
    let mut out: Vec<char> = Vec::new();
    for c in w.nfd() {
        match c {
            '\u{0308}' => {
                if out.last() == Some(&'u') {
                    out.pop();
                    out.push('ü');
                }
            }
            '\u{0300}' | '\u{0301}' | '\u{0304}' | '\u{030C}' => {}
            _ => out.push(c),
        }
    }
    let s: String = out.into_iter().collect();
    s.replace("u:", "ü").replace('v', "ü").chars().collect()
}

fn zh(w: &str) -> bool {
    let py = pinyin_form(w);
    let raw: Vec<char> = w.chars().collect();
    syllables(&py, PY_INITIALS, PY_FINALS, '5', &[])
        || syllables(&raw, JP_INITIALS, JP_FINALS, '6', &["m", "ng"])
}

/// 〔聲母〕韻母〔聲調數字〕；音節之間可以有 `'`。`single`：單獨成音節的。
fn syllables(
    cs: &[char],
    initials: &[&str],
    finals: &[&str],
    max_tone: char,
    single: &[&str],
) -> bool {
    reach(cs, |c, p, out| {
        if p > 0 && c[p] == '\'' {
            out.push(p + 1);
            return;
        }
        let mut heads = vec![p];
        for i in initials {
            if starts(c, p, i) {
                heads.push(p + len(i));
            }
        }
        let mut ends = Vec::new();
        for h in heads {
            for f in finals {
                if starts(c, h, f) {
                    ends.push(h + len(f));
                }
            }
        }
        for s in single {
            if starts(c, p, s) {
                ends.push(p + len(s));
            }
        }
        for e in ends {
            out.push(e);
            if c.get(e).is_some_and(|d| ('1'..=max_tone).contains(d)) {
                out.push(e + 1);
            }
        }
    })
}

const KO_INITIALS: &[&str] = &[
    "kk", "tt", "pp", "ss", "jj", "ch", "g", "n", "d", "r", "l", "m", "b", "s", "j", "k", "t", "p",
    "h",
];
const KO_VOWELS: &[&str] = &[
    "yae", "yeo", "wae", "ae", "ya", "eo", "ye", "wa", "oe", "yo", "wo", "we", "wi", "yu", "eu",
    "ui", "a", "e", "o", "u", "i",
];
const KO_FINALS: &[&str] = &["ng", "k", "n", "t", "l", "m", "p", "g", "d", "b"];

fn ko(w: &str) -> bool {
    let cs: Vec<char> = w.chars().collect();
    reach(&cs, |c, p, out| {
        let mut heads = vec![p];
        for i in KO_INITIALS {
            if starts(c, p, i) {
                heads.push(p + len(i));
            }
        }
        for h in heads {
            for v in KO_VOWELS {
                if starts(c, h, v) {
                    let e = h + len(v);
                    out.push(e);
                    for f in KO_FINALS {
                        if starts(c, e, f) {
                            out.push(e + len(f));
                        }
                    }
                }
            }
        }
    })
}

/// 附錄 B 的英文常用詞（只用來判斷翻譯軌的語言要不要填 `en`，§6.8）。
const COMMON: &[&str] = &[
    "the", "a", "an", "and", "or", "but", "to", "of", "in", "on", "at", "for", "with", "from",
    "by", "is", "are", "was", "were", "be", "am", "i", "you", "he", "she", "it", "we", "they",
    "me", "my", "your", "his", "her", "our", "their", "this", "that", "what", "when", "where",
    "how", "all", "not", "no", "so", "if", "can", "will", "do", "don't", "just", "love", "oh",
    "yeah", "baby",
];

/// 這個詞是英文常用詞。
pub(crate) fn common_english(word: &str) -> bool {
    let w = fold(word).replace('’', "'");
    COMMON.contains(&w.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn japanese() {
        for w in [
            "sakura",
            "Tōkyō",
            "kitte",
            "shinbun",
            "shimbun",
            "konnichiwa",
            "ken'ichi",
            "matcha",
            "oh",
            "ohayou",
            "kyou",
            "fuji",
            "vi",
            "too",
            "ra-men",
        ] {
            assert!(fits(w, Table::Ja), "{w}");
        }
        for w in ["love", "street", "xyz", "the"] {
            assert!(!fits(w, Table::Ja), "{w}");
        }
    }

    #[test]
    fn chinese() {
        for w in [
            "ni3",
            "hǎo",
            "zhong'guo",
            "lǜ",
            "lv4",
            "nü",
            "xiang",
            "nei5",
            "ngo5",
            "m4",
            "gwong2",
        ] {
            assert!(fits(w, Table::Zh), "{w}");
        }
        // 「love」照附錄 A 切得成 lo＋üe（v 可以寫 ü）：規格本身的寬鬆，靠整欄的門檻擋
        assert!(fits("love", Table::Zh));
        for w in ["street", "the", "xyz"] {
            assert!(!fits(w, Table::Zh), "{w}");
        }
    }

    #[test]
    fn korean() {
        for w in ["saranghae", "hangeul", "annyeong", "kkot"] {
            assert!(fits(w, Table::Ko), "{w}");
        }
        assert!(!fits("street", Table::Ko));
    }

    #[test]
    fn split_words() {
        assert_eq!(
            words("don't stop, re-start!"),
            vec!["don't", "stop", "re-start"]
        );
        assert_eq!(words("  "), Vec::<String>::new());
        assert!(common_english("You"));
        assert!(common_english("DON’T"));
        assert!(!common_english("sakura"));
    }
}
