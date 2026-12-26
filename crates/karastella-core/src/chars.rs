//! 字元類別（char-classes §3、§4、§8）與一行的文字類別（authoring-conventions §6.3）。
//!
//! 本模組的「字」是 Unicode 純量值（authoring-conventions §6 的字數已確認用純量值）；
//! 組合符號（gc＝M*）與半形濁點跟著前一個字分類，行首的當中性（char-classes §2.2）。

use unicode_normalization::UnicodeNormalization;

use crate::unicode::{self, General};

/// 字母的種類（char-classes §3）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Letter {
    Kana,
    Han,
    Hangul,
    Latin,
    /// 其他文字的字母，帶 Script 的英文長名稱。
    Other(&'static str),
}

/// 一個字的類別。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Class {
    Letter(Letter),
    /// 數字（gc＝N*；`〇` 照 Script 算漢字，char-classes §7）。
    Number,
    /// 標點、符號、空白、看不見的字、孤立的組合符號。
    Neutral,
}

/// 照清單算假名的字（Script 是 Common 或 Inherited）：`ー`、`ｰ`、半形濁點、組合用濁點。
fn listed_kana(c: char) -> bool {
    matches!(
        c,
        'ー' | 'ｰ' | '\u{FF9E}' | '\u{FF9F}' | '\u{3099}' | '\u{309A}'
    )
}

/// 諺文的填充字：Default_Ignorable，算看不見的字（char-classes §5.1）。
fn hangul_filler(c: char) -> bool {
    matches!(c, '\u{3164}' | '\u{FFA0}' | '\u{115F}' | '\u{1160}')
}

/// 單獨一個字的類別，不看前後（組合符號回 None，要跟著前一個字）。
#[must_use]
pub fn class_of(c: char) -> Option<Class> {
    if matches!(c, '\u{3099}' | '\u{309A}') {
        // 組合用濁點跟著前一個字（不孤立時就是假名的一部分）
        return None;
    }
    if listed_kana(c) {
        return Some(Class::Letter(Letter::Kana));
    }
    if c == '〆' {
        return Some(Class::Letter(Letter::Han));
    }
    if ('\u{3031}'..='\u{3035}').contains(&c) || hangul_filler(c) {
        return Some(Class::Neutral);
    }
    let gc = unicode::general(c);
    if gc == General::Mark {
        return None;
    }
    let script = unicode::script(c);
    Some(match script {
        "Hiragana" | "Katakana" => Class::Letter(Letter::Kana),
        "Han" => Class::Letter(Letter::Han),
        "Hangul" if gc == General::Letter => Class::Letter(Letter::Hangul),
        _ => match gc {
            General::Letter if script == "Latin" => Class::Letter(Letter::Latin),
            General::Letter => Class::Letter(Letter::Other(script)),
            General::Number => Class::Number,
            _ => Class::Neutral,
        },
    })
}

/// 一段文字每個純量值的類別（組合符號、半形濁點跟著前一個字；開頭的是中性）。
#[must_use]
pub fn classes(text: &str) -> Vec<Class> {
    let mut out: Vec<Class> = Vec::with_capacity(text.len());
    for c in text.chars() {
        let own = class_of(c).filter(|_| !matches!(c, '\u{FF9E}' | '\u{FF9F}'));
        out.push(own.unwrap_or_else(|| out.last().copied().unwrap_or(Class::Neutral)));
    }
    out
}

/// 一行的文字類別（authoring-conventions §6.3）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TextClass {
    Ja,
    Ko,
    Zh,
    Latin,
    /// 其他文字，帶 Script 的英文長名稱。
    Other(&'static str),
    Neutral,
}

/// 一行的文字類別與「只有數字」（數字＋中性、至少一個數字）。
#[must_use]
pub fn text_class(text: &str) -> (TextClass, bool) {
    let (mut kana, mut han, mut hangul, mut latin, mut digits) = (0usize, 0, 0, 0, 0);
    let mut others: Vec<(&'static str, usize)> = Vec::new();
    // 先做 NFC（authoring-conventions §6.3）：分解形式的濁音不會數成兩個假名
    let text: String = text.nfc().collect();
    for k in classes(&text) {
        match k {
            Class::Letter(Letter::Kana) => kana += 1,
            Class::Letter(Letter::Han) => han += 1,
            Class::Letter(Letter::Hangul) => hangul += 1,
            Class::Letter(Letter::Latin) => latin += 1,
            Class::Letter(Letter::Other(s)) => match others.iter_mut().find(|o| o.0 == s) {
                Some(o) => o.1 += 1,
                None => others.push((s, 1)),
            },
            Class::Number => digits += 1,
            Class::Neutral => {}
        }
    }
    let other: usize = others.iter().map(|o| o.1).sum();
    let letters = kana + han + hangul + latin + other;
    let class = if kana >= 2 || (kana == 1 && 4 * kana >= letters) {
        TextClass::Ja
    } else if hangul > 0 {
        TextClass::Ko
    } else if han > 0 {
        TextClass::Zh
    } else if latin > 0 && latin >= other {
        TextClass::Latin
    } else if other > latin {
        // 最多的那一種；平手取名稱照純量值排序的第一個
        others.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        TextClass::Other(others[0].0)
    } else {
        TextClass::Neutral
    };
    (class, letters == 0 && digits > 0)
}

/// 演唱者前綴的冒號（singer-display §3.6.1）：全形、半形，與部分輸入法打出來的直排用、小字形、比號。
pub const PREFIX_COLONS: [char; 5] = ['：', ':', '\u{FE30}', '\u{FE55}', '\u{2236}'];
/// 前綴裡一個名字最多幾個字、一個前綴最多幾位、整個最多幾個字（singer-display §3.6）。
pub const NAME_MAX: usize = 16;
pub const NAMES_MAX: usize = 8;

/// 看起來是一個字的一段一段（字素）：結合的濁點、國旗、合起來的表情、南亞文字的組合都是一段。
pub fn graphemes(s: &str) -> impl Iterator<Item = &str> {
    unicode_segmentation::UnicodeSegmentation::graphemes(s, true)
}
pub const PREFIX_MAX: usize = 64;

/// 中點類（singer-display §3.6.1）：日文、半形、中文的間隔號，與長得一樣的圓點；比名字時視為同一個。
#[must_use]
pub fn is_middle_dot(c: char) -> bool {
    matches!(
        c,
        '\u{30FB}' | '\u{FF65}' | '\u{00B7}' | '\u{2027}' | '\u{2022}' | '\u{2219}' | '\u{22C5}'
    )
}

/// 可能是分開兩位、也可能是名字一部分的符號（singer-display §3.6.1）：中點類、被拿來當頓號的
/// `丶`、`&`、`+`、`×`、`/`。要看這首歌自己的證據（`recognize::prefix`）。
#[must_use]
pub fn may_join_names(c: char) -> bool {
    is_middle_dot(c) || c == '丶' || matches!(unicode::width_fold(c), '&' | '+' | '×' | '/')
}

/// 人名裡可以有的符號（全形的也算）；空白與 [`may_join_names`] 另外判斷。
#[must_use]
pub fn is_name_mark(c: char) -> bool {
    matches!(
        unicode::width_fold(c),
        '-' | '‐'
            | '\''
            | '’'
            | '.'
            | '!'
            | '?'
            | '☆'
            | '★'
            | '♪'
            | '_'
            | '@'
            | '#'
            | '~'
            | '〜'
            | '='
            | '゠'
    )
}

/// 照可能是連接的符號分開（空的那一段不算）。
pub fn name_parts(name: &str) -> impl Iterator<Item = &str> {
    name.split(may_join_names)
        .map(|p| p.trim_matches(unicode::is_white_space))
        .filter(|p| !p.is_empty())
}

/// 像不像名字：每一段 1～16 個字、中間最多一個空白，只有字母、數字與名字可以有的符號，整個至少一個字母。
/// 中間有空白的拉丁字母名字，每個詞都要大寫開頭（英文句子「she said: …」不是名字）。
#[must_use]
pub fn looks_like_name(name: &str) -> bool {
    let mut letter = false;
    let mut any = false;
    for part in name_parts(name) {
        any = true;
        let spaces = part.chars().filter(|c| unicode::is_white_space(*c)).count();
        if part.chars().count() > NAME_MAX || spaces > 1 {
            return false;
        }
        if spaces == 1
            && part
                .split(unicode::is_white_space)
                .any(|w| w.chars().next().is_some_and(char::is_lowercase))
        {
            return false;
        }
        for (c, k) in part.chars().zip(classes(part)) {
            match k {
                Class::Letter(_) => letter = true,
                Class::Number => {}
                Class::Neutral => {
                    if !is_name_mark(c) && !unicode::is_white_space(c) {
                        return false;
                    }
                }
            }
        }
    }
    any && letter
}

/// 不看前後文就認得的演唱者前綴（authoring-conventions §6.3）：去掉行首空白後，名字緊接著冒號（[`PREFIX_COLONS`]）。
/// 名字只有字母、數字、[`is_name_mark`] 與接好幾位用的符號（[`may_join_names`]），沒有空白、至少一個不是數字的字母；
/// 每一段 1～[`NAME_MAX`] 個字。回傳前綴（含行首空白與冒號）的位元組長度。
/// 其他寫法（名字中間有空白、「、」連接、`【名字】`）要看整首歌，在 `recognize::prefix`。
#[must_use]
pub fn prefix_len(text: &str) -> Option<usize> {
    let body = text.trim_start_matches(unicode::is_white_space);
    let lead = text.len() - body.len();
    // 整個的字數、這一段的字數、第幾段
    let (mut total, mut part, mut parts) = (0usize, 0usize, 1usize);
    let mut letter = false;
    let mut prev: Option<Class> = None;
    for (i, c) in body.char_indices() {
        if PREFIX_COLONS.contains(&c) {
            let end = i + c.len_utf8();
            // 網址（`https://…`）不是名字
            return (letter && !body[end..].starts_with("//")).then_some(lead + end);
        }
        total += 1;
        if may_join_names(c) {
            parts += 1;
            part = 0;
            prev = Some(Class::Neutral);
        } else {
            part += 1;
            let k = class_of(c).or(prev).unwrap_or(Class::Neutral);
            match k {
                Class::Letter(_) => letter = true,
                Class::Number => {}
                Class::Neutral if is_name_mark(c) => {}
                Class::Neutral => return None,
            }
            prev = Some(k);
        }
        if total > PREFIX_MAX || part > NAME_MAX || parts > NAMES_MAX {
            return None;
        }
    }
    None
}

/// 片假名換成平假名（char-classes §4.3）；沒有對應的字不變。
#[must_use]
pub fn to_hiragana(c: char) -> char {
    let u = c as u32;
    let m = match u {
        0x30A1..=0x30F6 | 0x30FD | 0x30FE => u - 0x60,
        0x1B164..=0x1B166 => u - 0x14,
        0x1B155 => 0x1B132,
        _ => u,
    };
    char::from_u32(m).unwrap_or(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn char_classes() {
        let k = |c| class_of(c);
        assert_eq!(k('あ'), Some(Class::Letter(Letter::Kana)));
        assert_eq!(k('ｱ'), Some(Class::Letter(Letter::Kana)));
        assert_eq!(k('ー'), Some(Class::Letter(Letter::Kana)));
        assert_eq!(k('\u{FF9E}'), Some(Class::Letter(Letter::Kana)));
        assert_eq!(k('゛'), Some(Class::Neutral));
        assert_eq!(k('・'), Some(Class::Neutral));
        assert_eq!(k('漢'), Some(Class::Letter(Letter::Han)));
        assert_eq!(k('〆'), Some(Class::Letter(Letter::Han)));
        assert_eq!(k('〇'), Some(Class::Letter(Letter::Han)));
        assert_eq!(k('々'), Some(Class::Letter(Letter::Han)));
        assert_eq!(k('한'), Some(Class::Letter(Letter::Hangul)));
        assert_eq!(k('\u{3164}'), Some(Class::Neutral));
        assert_eq!(k('a'), Some(Class::Letter(Letter::Latin)));
        assert_eq!(k('Ⅳ'), Some(Class::Number));
        assert_eq!(k('ж'), Some(Class::Letter(Letter::Other("Cyrillic"))));
        assert_eq!(k('〱'), Some(Class::Neutral));
        assert_eq!(k('7'), Some(Class::Number));
        assert_eq!(k('＜'), Some(Class::Neutral));
        assert_eq!(k('\u{0301}'), None);
        // 組合符號跟著前一個字；行首的是中性
        assert_eq!(
            classes("e\u{0301}\u{0301}"),
            vec![Class::Letter(Letter::Latin); 3]
        );
        assert_eq!(classes("\u{0301}a")[0], Class::Neutral);
        assert_eq!(classes("か\u{3099}")[1], Class::Letter(Letter::Kana));
    }

    #[test]
    fn line_classes() {
        assert_eq!(text_class("あい").0, TextClass::Ja);
        // 一個假名，佔字母四分之一以上
        assert_eq!(text_class("漢字の").0, TextClass::Ja);
        assert_eq!(text_class("漢字漢字の").0, TextClass::Zh);
        assert_eq!(text_class("한국어").0, TextClass::Ko);
        assert_eq!(text_class("abc").0, TextClass::Latin);
        assert_eq!(text_class("abc жж").0, TextClass::Latin);
        assert_eq!(text_class("ab жжж").0, TextClass::Other("Cyrillic"));
        // 平手取名稱排序的第一個（Cyrillic < Greek）
        assert_eq!(text_class("αж").0, TextClass::Other("Cyrillic"));
        assert_eq!(text_class("1, 2, 3"), (TextClass::Neutral, true));
        assert_eq!(text_class("// ♪"), (TextClass::Neutral, false));
    }

    #[test]
    fn prefixes() {
        assert_eq!(prefix_len("A：x"), Some("A：".len()));
        assert_eq!(prefix_len("  M:x"), Some(4));
        assert_eq!(prefix_len("A・B：x"), Some("A・B：".len()));
        assert_eq!(prefix_len("12:30"), None);
        assert_eq!(prefix_len("A B:x"), None);
        assert_eq!(prefix_len("x"), None);
        assert_eq!(prefix_len("：x"), None);
        assert_eq!(prefix_len(&format!("{}:", "a".repeat(16))), Some(17));
        assert_eq!(prefix_len(&format!("{}:", "a".repeat(17))), None);
        // 名字裡的符號、其他冒號；每一段各自算長度
        for s in [
            "DJ-NOVA：x",
            "A.B.:x",
            "Mio’：x",
            "甲！：x",
            "A︰x",
            "A﹕x",
            "A∶x",
            "甲&乙：x",
            "甲×乙：x",
        ] {
            assert_eq!(prefix_len(s), Some(s.len() - 1), "{s}");
        }
        let long = format!("{}・{}：", "a".repeat(16), "b".repeat(16));
        assert_eq!(prefix_len(&long), Some(long.len()));
        assert_eq!(prefix_len("https://example"), None);
        assert_eq!(prefix_len("★：x"), None, "至少要有一個字母");
        assert_eq!(prefix_len("甲、乙：x"), None, "「、」連接的要看整首歌");
    }

    #[test]
    fn hiragana() {
        assert_eq!(to_hiragana('カ'), 'か');
        assert_eq!(to_hiragana('ヶ'), 'ゖ');
        assert_eq!(to_hiragana('ヽ'), 'ゝ');
        assert_eq!(to_hiragana('ヷ'), 'ヷ');
        assert_eq!(to_hiragana('\u{1B155}'), '\u{1B132}');
        assert_eq!(to_hiragana('\u{1B165}'), '\u{1B151}');
    }
}
