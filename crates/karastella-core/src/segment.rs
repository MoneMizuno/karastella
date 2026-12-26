//! 切分規則（segmentation-and-tap §2；char-classes §3～§7；ir-reference §4.6、§12 IR-13）。
//!
//! 把一行的文字切成單位：回傳涵蓋整段文字、依序相接的位元組範圍。「字」是擴充字位叢集（char-classes §2.2）。
//!
//! - 基本單位：一個假名、漢字、諺文音節一個單位；拉丁與其他字母照詞（以 N 切開，詞內標點不切；拉丁可改成逐字母）；
//!   連續的數字一個單位，和字母緊接時算詞的一部分（char-classes §7）。
//! - 併前（可各自關掉）：促音、拗音、外來語拗音（含子音結尾）、長音併進緊接在前面的單位；`ヵヶゕゖ` 不併（§4.1）。
//! - N（標點、符號、空白、看不見的字）不單獨成單位：同一段空隙裡，第一個開頭類（§6.1）之前的附著前一個單位，
//!   從它起附著後一個單位；行首的附著後一個、行尾的附著前一個；整行都是 N 時整行一個單位。
//!   （同一段空隙照這樣切成前後兩半，單位才會是連續的範圍。）
//! - 指定要自成單位的範圍（有自己時間的 N 字與促音，§4.6、char-classes §13 C-6）照原樣留著，前後各自照規則切。

use std::collections::BTreeMap;
use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use crate::chars::{self, Class, Letter};
use crate::unicode;

/// 拉丁字的切法（settings `editor.latin_split`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LatinSplit {
    /// 以詞為單位（預設）。
    #[default]
    Word,
    /// 一個字母一個單位。
    Letter,
}

/// 切分規則的開關（settings `editor.segment_rules`；鍵名見 [`Rules::from_settings`]）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rules {
    /// 促音併前（`sokuon`）。
    pub sokuon: bool,
    /// 拗音併前（`youon`）。
    pub youon: bool,
    /// 外來語拗音併前，含子音結尾（`small_vowel`）。
    pub small_vowel: bool,
    /// 長音併前（`long_vowel`）。
    pub long_vowel: bool,
    /// 撥音併前（`hatsuon`）：`ん` `ン` `ﾝ` 接在假名後面時併進前一拍（もん｜だい）。核心預設關（顯示與辨識照原本的切法）；
    /// Studio 的產品預設開（暫定 PV-160：把 ん 當成連續）。
    pub hatsuon: bool,
    /// 長母音併前（`vowel_long`）：前一個假名的母音拉長的 `あいうえお`——ア段＋あ、イ段＋い、ウ段＋う、エ段＋え／い、
    /// オ段＋お／う——併進前一拍（そう｜ぞう）。核心預設關；Studio 預設開（PV-160）。
    pub vowel_long: bool,
    /// 雙母音併前（`vowel_pair`）：ア段＋い 併進前一拍（だい、ない）；ウ段、オ段＋い 是兩拍（つ｜い、こ｜い），不併。
    /// 核心預設關；Studio 預設開（PV-160）。
    /// segmentation-and-tap §2 原本寫「連母音預設不併」——這三個開關讓它照你的設定。
    pub vowel_pair: bool,
    /// 諺文以空白分詞（`hangul_word`；預設一個音節一個單位，char-classes §13 C-4）。
    pub hangul_word: bool,
    pub latin: LatinSplit,
    /// 切的是一個詞的讀音（ルビ），不是一行歌詞：詞裡沒有助詞，不看 [`starts_next_word`]。不是設定，由切讀音的地方開。
    pub within_word: bool,
}

impl Default for Rules {
    fn default() -> Rules {
        Rules {
            sokuon: true,
            youon: true,
            small_vowel: true,
            long_vowel: true,
            hatsuon: false,
            vowel_long: false,
            vowel_pair: false,
            hangul_word: false,
            latin: LatinSplit::Word,
            within_word: false,
        }
    }
}

impl Rules {
    /// 從設定值組（`editor.segment_rules` 的表與 `editor.latin_split`）；沒寫的鍵用預設，不認得的鍵不管
    /// （設定模組已經對不認得的鍵給過診斷）。
    #[must_use]
    pub fn from_settings(table: &BTreeMap<String, bool>, latin_split: Option<&str>) -> Rules {
        let d = Rules::default();
        let get = |k: &str, v: bool| table.get(k).copied().unwrap_or(v);
        Rules {
            sokuon: get("sokuon", d.sokuon),
            youon: get("youon", d.youon),
            small_vowel: get("small_vowel", d.small_vowel),
            long_vowel: get("long_vowel", d.long_vowel),
            hatsuon: get("hatsuon", d.hatsuon),
            vowel_long: get("vowel_long", d.vowel_long),
            vowel_pair: get("vowel_pair", d.vowel_pair),
            hangul_word: get("hangul_word", d.hangul_word),
            latin: if latin_split == Some("letter") {
                LatinSplit::Letter
            } else {
                LatinSplit::Word
            },
            within_word: d.within_word,
        }
    }
}

/// 小書き假名的歸屬（char-classes §4.1）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Small {
    Sokuon,
    Youon,
    /// 外來語母音與子音結尾（同一條「外來語拗音併前」）。
    Vowel,
}

/// 一個字的種類（看前後文之後）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// 一般的假名（含 `ヵヶゕゖ`）、漢字。
    Base,
    Small(Small),
    /// 長音（`ー` `ｰ`，以及緊接在假名、漢字、長音後面的 `〜` `～`）。
    Long,
    Hangul,
    /// 拉丁或其他字母；帶 Script（同一種文字才連成詞）。
    Word(&'static str),
    Digit,
    /// 詞內標點（§6.2）：跟著前面的字成同一個單位，不是切分點；IR-13 照 N。
    Inner,
    /// N；`opening`：開頭類（附著後一個單位）。
    Silent {
        opening: bool,
    },
}

fn small_of(c: char) -> Option<Small> {
    let u = c as u32;
    Some(match c {
        'っ' | 'ッ' | 'ｯ' => Small::Sokuon,
        'ゃ' | 'ゅ' | 'ょ' | 'ャ' | 'ュ' | 'ョ' | 'ｬ' | 'ｭ' | 'ｮ' | 'ゎ' | 'ヮ' => {
            Small::Youon
        }
        '\u{1B132}' | '\u{1B155}' => Small::Youon,
        'ぁ' | 'ぃ' | 'ぅ' | 'ぇ' | 'ぉ' | 'ァ' | 'ィ' | 'ゥ' | 'ェ' | 'ォ' => {
            Small::Vowel
        }
        _ if (0xFF67..=0xFF6B).contains(&u) => Small::Vowel,
        _ if (0x1B150..=0x1B152).contains(&u) || (0x1B164..=0x1B166).contains(&u) => Small::Vowel,
        // 子音結尾：片假名語音擴充 16 個、小書き「ン」
        _ if (0x31F0..=0x31FF).contains(&u) || u == 0x1B167 => Small::Vowel,
        _ => return None,
    })
}

/// 這個字一定要跟著前一個假名（不能在它前面切開讀音段）：拗音的小書き、外來語的小書き母音與子音結尾（char-classes §4.1）。
#[must_use]
pub fn kana_attaches_to_previous(c: char) -> bool {
    matches!(small_of(c), Some(Small::Youon | Small::Vowel))
}

fn is_tilde(c: char) -> bool {
    matches!(c, '〜' | '～')
}

/// 詞內標點的字（§6.2）：拉丁、其他字母同一種文字之間的。
fn inner_latin(c: char) -> bool {
    matches!(c, '\'' | '’' | '-' | '‐' | '‑')
}

/// 片假名之間也算詞內的（§6.2、§13 C-5）。
fn inner_katakana(c: char) -> bool {
    matches!(c, '・' | '･' | '＝' | '゠') || inner_latin(c)
}

/// 一個字（字位叢集）的基底字分類，不看前後；組合符號、半形濁點開頭的（孤立的）是 N。
/// emoji 以字位叢集判斷（§5.1）：keycap 序列的基底是數字、`ℹ` 的一般分類是字母，都算符號。
fn base_class(g: &str) -> Option<Class> {
    let c = g.chars().next()?;
    if matches!(c, '\u{FF9E}' | '\u{FF9F}') {
        return None;
    }
    if g.ends_with('\u{20E3}') || unicode::is_extended_pictographic(c) {
        return Some(Class::Neutral);
    }
    chars::class_of(c)
}

fn script_of(g: &str) -> &'static str {
    g.chars().next().map_or("Unknown", unicode::script)
}

/// 一段文字的字與每個字的種類（看前後文）。
fn classify(text: &str) -> Vec<Glyph<'_>> {
    let gs: Vec<(usize, &str)> = text.grapheme_indices(true).collect();
    let mut out: Vec<Glyph> = Vec::with_capacity(gs.len());
    for (i, &(at, g)) in gs.iter().enumerate() {
        let c = g.chars().next().unwrap_or(' ');
        let class = base_class(g);
        let prev = out.last().map(|x| x.2);
        let letter_script = |k: Option<(usize, &str)>| -> Option<&'static str> {
            let (_, h) = k?;
            match base_class(h) {
                Some(Class::Letter(Letter::Latin | Letter::Other(_))) => Some(script_of(h)),
                Some(Class::Letter(Letter::Kana)) if script_of(h) == "Katakana" => Some("Katakana"),
                _ => None,
            }
        };
        let before = i.checked_sub(1).and_then(|k| gs.get(k).copied());
        let after = gs.get(i + 1).copied();
        let kind = if let Some(s) = small_of(c) {
            Kind::Small(s)
        } else if matches!(c, 'ー' | 'ｰ') {
            Kind::Long
        } else if is_tilde(c) {
            // 緊接在假名、漢字或長音後面才是長音（§4.2、§13 C-2）
            match prev {
                Some(Kind::Base | Kind::Small(_) | Kind::Long) => Kind::Long,
                _ => Kind::Silent { opening: false },
            }
        } else if (inner_latin(c) || inner_katakana(c))
            && letter_script(before).is_some()
            && letter_script(before) == letter_script(after)
            && (inner_latin(c) || letter_script(before) == Some("Katakana"))
        {
            Kind::Inner
        } else {
            match class {
                Some(Class::Letter(Letter::Kana | Letter::Han)) => Kind::Base,
                Some(Class::Letter(Letter::Hangul)) => Kind::Hangul,
                Some(Class::Letter(Letter::Latin | Letter::Other(_))) => Kind::Word(script_of(g)),
                Some(Class::Number) => Kind::Digit,
                _ => {
                    let opening = if matches!(c, '"' | '\'') {
                        // 方向不明的半形引號：前面是行首、空白或開頭類時算開頭類（§6.1）
                        match out.last() {
                            None => true,
                            Some((_, h, k)) => {
                                matches!(k, Kind::Silent { opening: true })
                                    || h.chars().all(unicode::is_white_space)
                            }
                        }
                    } else {
                        unicode::is_opening_punct(c) || matches!(c, '＜' | '<')
                    };
                    Kind::Silent { opening }
                }
            }
        };
        out.push((at, g, kind));
    }
    out
}

/// 這個字在 IR-13 算不算「不佔時間的字」（N，含詞內標點）。
fn silent_for_anchor(k: Kind) -> bool {
    matches!(k, Kind::Silent { .. } | Kind::Inner)
}

/// 假名的母音（`a` `i` `u` `e` `o`；拗音與小寫母音照它自己的音）；撥音、促音、長音、漢字與其他字是 None。
/// 片假名照對應的平假名（U+30A1–30F6 減 0x60）。
fn kana_vowel(g: &str) -> Option<char> {
    let mut c = g.chars().next()?;
    if ('\u{30A1}'..='\u{30F6}').contains(&c) {
        c = char::from_u32(c as u32 - 0x60)?;
    }
    let rows: [(char, &str); 5] = [
        ('a', "あかがさざただなはばぱまやらわぁゃゎ"),
        ('i', "いきぎしじちぢにひびぴみりぃゐ"),
        ('u', "うくぐすずつづぬふぶぷむゆるぅゅゔ"),
        ('e', "えけげせぜてでねへべぺめれぇゑ"),
        ('o', "おこごそぞとどのほぼぽもよろをぉょ"),
    ];
    rows.iter()
        .find(|(_, set)| set.contains(c))
        .map(|(v, _)| *v)
}

/// 母音的假名（平、片）照 `a` `i` `u` `e` `o`。
fn vowel_kana(g: &str) -> Option<char> {
    match g {
        "あ" | "ア" => Some('a'),
        "い" | "イ" => Some('i'),
        "う" | "ウ" => Some('u'),
        "え" | "エ" => Some('e'),
        "お" | "オ" => Some('o'),
        _ => None,
    }
}

/// 一個字：（位元組位置, 字, 種類）；[`classify`]。
type Glyph<'a> = (usize, &'a str, Kind);

/// 助詞後面的母音是下一個詞的開頭，不是把助詞拉長（PV-592）：机の｜お茶、君が｜いる、空を｜思う。第 `i` 個字是母音、它前一個
/// 看起來是助詞時 true。助詞前面沒有緊接的字（行首、空白與標點後面）不算，那裡的 はい、にい、とおい 是一個詞的開頭；
/// もう、とう 大多在詞裡（もう、行こう、待とう），不算；重複的（はいはい）是同一個詞說兩次，也不算。
fn starts_next_word(gs: &[Glyph], i: usize) -> bool {
    let (prev, cur) = (gs[i - 1].1, gs[i].1);
    if prev == "を" {
        return true;
    }
    if i < 2 || matches!(gs[i - 2].2, Kind::Silent { .. }) {
        return false;
    }
    let before = gs[i - 2].1;
    if i >= 3 && before == cur && gs[i - 3].1 == prev {
        return false;
    }
    let after_hiragana = before
        .chars()
        .next()
        .is_some_and(|c| ('\u{3041}'..='\u{3096}').contains(&c));
    match (prev, cur) {
        ("が" | "は", "あ" | "い") | ("に" | "や" | "で", "い") | ("の" | "も" | "と", "お") => {
            true
        }
        // 平假名後面的 のう、へい 大多在詞裡（きのう）
        ("の", "う") | ("へ", "い" | "え") => !after_hiragana,
        _ => false,
    }
}

/// 撥音、長母音、雙母音（PV-160）：第 `i` 個字（一般的假名）接在前一個後面時要不要併進前一拍。
fn joins_kana(rules: &Rules, gs: &[Glyph], i: usize) -> bool {
    let (prev, cur) = (gs[i - 1].1, gs[i].1);
    let after_kana = kana_vowel(prev).is_some();
    if matches!(cur, "ん" | "ン" | "ﾝ") {
        return rules.hatsuon && after_kana;
    }
    let (Some(p), Some(v)) = (kana_vowel(prev), vowel_kana(cur)) else {
        return false;
    };
    let long = matches!(
        (p, v),
        ('a', 'a') | ('i', 'i') | ('u', 'u') | ('e', 'e' | 'i') | ('o', 'o' | 'u')
    );
    let pair = matches!((p, v), ('a', 'i'));
    ((rules.vowel_long && long) || (rules.vowel_pair && pair))
        && (rules.within_word || !starts_next_word(gs, i))
}

/// 撥音、長母音、雙母音的規則（PV-160）下，`text` 裡從某個位置開始的那個假名要不要併進前一拍；給「合併 ん 與拉長的母音」
/// 判斷已經一字一格的行。整行只分類一次，回傳的函式拿來一個一個問。
pub fn joins_previous_kana<'a>(rules: &'a Rules, text: &'a str) -> impl Fn(usize) -> bool + 'a {
    let gs = classify(text);
    move |at| {
        gs.binary_search_by_key(&at, |x| x.0)
            .is_ok_and(|i| i > 0 && joins_kana(rules, &gs, i))
    }
}

/// 第 `i` 個字接在前一個後面時，要不要併進前一個字的那個單位。
fn joins(rules: &Rules, gs: &[Glyph], i: usize) -> bool {
    let (last, k) = (gs[i - 1].2, gs[i].2);
    match k {
        Kind::Base if matches!(last, Kind::Base | Kind::Small(Small::Youon | Small::Vowel)) => {
            joins_kana(rules, gs, i)
        }
        Kind::Small(Small::Sokuon) => rules.sokuon,
        Kind::Small(Small::Youon) => rules.youon,
        Kind::Small(Small::Vowel) => rules.small_vowel,
        Kind::Long => rules.long_vowel,
        Kind::Inner => true,
        Kind::Hangul => rules.hangul_word && matches!(last, Kind::Hangul),
        Kind::Word(s) => match last {
            Kind::Word(t) => s == t && !(s == "Latin" && rules.latin == LatinSplit::Letter),
            // 字母接在數字或詞內標點後面：同一個詞（例：4U）
            Kind::Digit | Kind::Inner => true,
            _ => false,
        },
        Kind::Digit => match last {
            Kind::Digit | Kind::Inner => true,
            Kind::Word(t) => !(t == "Latin" && rules.latin == LatinSplit::Letter),
            _ => false,
        },
        Kind::Base | Kind::Silent { .. } => false,
    }
}

/// 一段字（`gs` 的 `lo..hi`）照規則切；回傳每個單位的字索引範圍。
fn cut(gs: &[Glyph], lo: usize, hi: usize, rules: &Rules) -> Vec<Range<usize>> {
    // 先切不是 N 的字（核心），記下每個核心單位的字範圍；中間夾著 N 的不併
    let mut cores: Vec<Range<usize>> = Vec::new();
    for i in lo..hi {
        if matches!(gs[i].2, Kind::Silent { .. }) {
            continue;
        }
        let adjacent = cores.last().is_some_and(|r| r.end == i);
        if adjacent && joins(rules, gs, i) {
            if let Some(r) = cores.last_mut() {
                r.end = i + 1;
            }
        } else {
            cores.push(i..i + 1);
        }
    }
    if cores.is_empty() {
        return if lo < hi {
            std::iter::once(lo..hi).collect()
        } else {
            Vec::new()
        };
    }
    // N 附著：每段空隙在第一個開頭類那裡分成前後兩半
    let n = cores.len();
    let mut out: Vec<Range<usize>> = Vec::with_capacity(n);
    let mut start = lo;
    for (j, core) in cores.iter().enumerate() {
        let gap_end = cores.get(j + 1).map_or(hi, |r| r.start);
        let end = if j + 1 == n {
            hi
        } else {
            (core.end..gap_end)
                .find(|&i| matches!(gs[i].2, Kind::Silent { opening: true }))
                .unwrap_or(gap_end)
        };
        out.push(start..end);
        start = end;
    }
    out
}

/// 照規則切一行的文字：涵蓋整段、依序相接的位元組範圍（空字串回空的）。
#[must_use]
pub fn segment(text: &str, rules: &Rules) -> Vec<Range<usize>> {
    segment_keeping(text, rules, &[])
}

/// 同 [`segment`]，但 `keep`（位元組範圍，依序、不重疊、落在字的邊界上）各自照原樣成一個單位，
/// 前後的部分各自照規則切（有自己時間的 N 字與促音，ir-reference §4.6、char-classes §13 C-6）。
/// 不在字的邊界上的範圍不理會。
#[must_use]
pub fn segment_keeping(text: &str, rules: &Rules, keep: &[Range<usize>]) -> Vec<Range<usize>> {
    let gs = classify(text);
    let index_of = |b: usize| -> Option<usize> {
        if b == text.len() {
            return Some(gs.len());
        }
        gs.binary_search_by_key(&b, |x| x.0).ok()
    };
    let mut pieces: Vec<(Range<usize>, bool)> = Vec::new();
    let mut at = 0usize;
    for r in keep {
        let (Some(a), Some(b)) = (index_of(r.start), index_of(r.end)) else {
            continue;
        };
        if a < at || a >= b {
            continue;
        }
        if at < a {
            pieces.push((at..a, false));
        }
        pieces.push((a..b, true));
        at = b;
    }
    if at < gs.len() {
        pieces.push((at..gs.len(), false));
    }
    let byte = |i: usize| gs.get(i).map_or(text.len(), |x| x.0);
    let mut out = Vec::new();
    for (r, fixed) in pieces {
        if fixed {
            out.push(byte(r.start)..byte(r.end));
        } else {
            out.extend(
                cut(&gs, r.start, r.end, rules)
                    .into_iter()
                    .map(|u| byte(u.start)..byte(u.end)),
            );
        }
    }
    out
}

/// 切行裡的一段 `text`，它前面緊接著 `before` 那個字：助詞要看前面的字才認得出來（讀音只蓋到「君」時的「がいる」）。
#[must_use]
pub fn segment_after(before: Option<char>, text: &str, rules: &Rules) -> Vec<Range<usize>> {
    let Some(b) = before else {
        return segment(text, rules);
    };
    let n = b.len_utf8();
    let all = segment_keeping(&format!("{b}{text}"), rules, std::slice::from_ref(&(0..n)));
    // `text` 以組合字元開頭、和前面那個字合成一個字時切不開：當作沒有前文
    if all.first().is_none_or(|r| r.end != n) {
        return segment(text, rules);
    }
    all[1..].iter().map(|r| r.start - n..r.end - n).collect()
}

/// 一行文字裡每個單位範圍的起點字與終點字（IR-13；位元組位置，取字的開頭）：第一個、最後一個不是 N 的字；
/// 全是 N 時照第一個與最後一個字。N 照整行的前後文判斷（例：`〜` 接在假名後面是長音）。
#[must_use]
pub fn anchors(text: &str, units: &[Range<usize>]) -> Vec<(usize, usize)> {
    let gs = classify(text);
    units
        .iter()
        .map(|u| {
            let inside: Vec<&(usize, &str, Kind)> = gs
                .iter()
                .filter(|x| x.0 >= u.start && x.0 < u.end)
                .collect();
            let voiced: Vec<usize> = inside
                .iter()
                .filter(|x| !silent_for_anchor(x.2))
                .map(|x| x.0)
                .collect();
            match (voiced.first(), voiced.last()) {
                (Some(&a), Some(&b)) => (a, b),
                _ => (
                    inside.first().map_or(u.start, |x| x.0),
                    inside.last().map_or(u.start, |x| x.0),
                ),
            }
        })
        .collect()
}

/// 這個範圍是不是整個都是 N（有自己時間時自成單位的那種；ir-reference §4.6）。`text` 是整行的文字。
#[must_use]
pub fn all_silent(text: &str, unit: &Range<usize>) -> bool {
    classify(text)
        .iter()
        .filter(|x| x.0 >= unit.start && x.0 < unit.end)
        .all(|x| matches!(x.2, Kind::Silent { .. }))
}

/// 這個範圍是不是只有一個促音（有自己時間時自成單位，char-classes §13 C-6）。
#[must_use]
pub fn lone_sokuon(text: &str, unit: &Range<usize>) -> bool {
    let inside: Vec<Kind> = classify(text)
        .iter()
        .filter(|x| x.0 >= unit.start && x.0 < unit.end)
        .map(|x| x.2)
        .collect();
    inside.len() == 1 && inside[0] == Kind::Small(Small::Sokuon)
}

/// 停留字元補完看的字的種類（space-pullback §0；char-classes §5.2「停留字元」）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    /// 發聲字（含長音、數字、詞內標點）
    Voiced,
    /// IR 層空白
    Space,
    /// 標點、符號、孤立的組合符號、清單指定的 N
    Symbol,
    /// 促音（`include_sokuon` 關時當發聲字）
    Sokuon,
    /// 看不見的字：不佔時間，不算停留字元，也不打斷停留字元段
    Invisible,
    /// 半形的 `[` `]` `<` `>`（和時間標籤同一組字）：不當成空格或標點，停留字元的處理一律不碰（space-pullback §7.1 P-3）
    TagLike,
}

/// 一行文字每個字（字位叢集）的開頭位置與種類。看不見的字用一般分類 C*（空白以外）與諺文的填充字判斷。
#[must_use]
pub fn sounds(text: &str) -> Vec<(usize, Sound)> {
    classify(text)
        .into_iter()
        .map(|(at, g, k)| {
            let c = g.chars().next().unwrap_or(' ');
            let s = match k {
                _ if matches!(g, "[" | "]" | "<" | ">") => Sound::TagLike,
                Kind::Small(Small::Sokuon) => Sound::Sokuon,
                Kind::Silent { .. } => {
                    if g.chars().all(unicode::is_white_space) {
                        Sound::Space
                    } else if matches!(c, '\u{3164}' | '\u{FFA0}' | '\u{115F}' | '\u{1160}')
                        || (unicode::general(c) == unicode::General::Other
                            && !unicode::is_white_space(c))
                    {
                        Sound::Invisible
                    } else {
                        Sound::Symbol
                    }
                }
                _ => Sound::Voiced,
            };
            (at, s)
        })
        .collect()
}

/// 單位文字的字（字位叢集）邊界（位元組位置，不含 0 與結尾）：分割單位能切的位置。
#[must_use]
pub fn split_points(text: &str) -> Vec<usize> {
    text.grapheme_indices(true)
        .map(|(i, _)| i)
        .filter(|&i| i > 0)
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    fn cut_text(text: &str, rules: &Rules) -> Vec<String> {
        segment(text, rules)
            .into_iter()
            .map(|r| text[r].to_owned())
            .collect()
    }

    fn d(text: &str) -> Vec<String> {
        cut_text(text, &Rules::default())
    }

    #[test]
    fn examples_from_the_spec() {
        // segmentation-and-tap §1 的三個例子（機械式預設）
        assert_eq!(d("牛乳飲みたい"), ["牛", "乳", "飲", "み", "た", "い"]);
        assert_eq!(
            d("見つけてくれた空が青かった"),
            [
                "見", "つ", "け", "て", "く", "れ", "た", "空", "が", "青", "かっ", "た"
            ]
        );
        assert_eq!(
            d("暑くなったら泳ぐ"),
            ["暑", "く", "なっ", "た", "ら", "泳", "ぐ"]
        );
    }

    #[test]
    fn small_kana_and_long_vowels() {
        assert_eq!(d("きゃ"), ["きゃ"]);
        assert_eq!(d("ティファ"), ["ティ", "ファ"]);
        assert_eq!(d("スーパー"), ["スー", "パー"]);
        // ヵヶ 不併；子音結尾併前
        assert_eq!(d("一ヶ月"), ["一", "ヶ", "月"]);
        assert_eq!(d("ト\u{31F0}"), ["ト\u{31F0}"]);
        // 行首的小書き、長音自成單位
        assert_eq!(d("ーっ"), ["ーっ"]);
        // 〜 接在假名後面是長音；行首、空白後是符號（附著）
        assert_eq!(d("あ〜い"), ["あ〜", "い"]);
        assert_eq!(d("〜あ"), ["〜あ"]);
        assert_eq!(d("あ 〜"), ["あ 〜"]);
        // 連母音不併
        assert_eq!(d("あい"), ["あ", "い"]);
    }

    #[test]
    fn hatsuon_and_vowel_runs_join_when_switched_on() {
        // PV-160（例：もんだい → もん｜だい、そうぞう → そう｜ぞう）；核心預設照舊不併
        let on = Rules {
            hatsuon: true,
            vowel_long: true,
            vowel_pair: true,
            ..Rules::default()
        };
        assert_eq!(cut_text("もんだい", &on), ["もん", "だい"]);
        assert_eq!(cut_text("そうぞう", &on), ["そう", "ぞう"]);
        assert_eq!(cut_text("せんせい", &on), ["せん", "せい"]);
        assert_eq!(cut_text("おおきい", &on), ["おお", "きい"]);
        assert_eq!(cut_text("ジャンプ", &on), ["ジャン", "プ"]);
        // 雙母音只併ア段＋い：ウ段、オ段＋い 是兩拍
        assert_eq!(cut_text("ついに", &on), ["つ", "い", "に"]);
        assert_eq!(cut_text("こい", &on), ["こ", "い"]);
        assert_eq!(cut_text("わるい", &on), ["わ", "る", "い"]);
        assert_eq!(cut_text("とおい", &on), ["とお", "い"]);
        assert_eq!(cut_text("ナイト", &on), ["ナイ", "ト"]);
        // 拗音後面的長母音：きょう
        assert_eq!(cut_text("きょうだい", &on), ["きょう", "だい"]);
        // 助詞後面的母音是下一個詞的開頭（PV-592）
        assert_eq!(cut_text("机のおと", &on), ["机", "の", "お", "と"]);
        assert_eq!(cut_text("君がいる", &on), ["君", "が", "い", "る"]);
        assert_eq!(
            cut_text("はこにいれた", &on),
            ["は", "こ", "に", "い", "れ", "た"]
        );
        assert_eq!(cut_text("それをおう", &on), ["そ", "れ", "を", "おう"]);
        assert_eq!(cut_text("空へいこう", &on), ["空", "へ", "い", "こう"]);
        assert_eq!(
            cut_text("今日はいい日", &on),
            ["今", "日", "は", "いい", "日"]
        );
        assert_eq!(cut_text("夢のうた", &on), ["夢", "の", "う", "た"]);
        // 同一個詞說兩次：兩次一樣
        assert_eq!(cut_text("はいはい", &on), ["はい", "はい"]);
        assert_eq!(cut_text("はあはあ", &on), ["はあ", "はあ"]);
        // 詞的開頭（行首、空白與標點後面）、助詞以外的假名、もう、とう 照樣併
        assert_eq!(cut_text("はい", &on), ["はい"]);
        assert_eq!(cut_text("ねえ、はい", &on), ["ねえ、", "はい"]);
        assert_eq!(cut_text("今もう", &on), ["今", "もう"]);
        assert_eq!(cut_text("待とう", &on), ["待", "とう"]);
        assert_eq!(cut_text("きのう", &on), ["き", "のう"]);
        assert_eq!(cut_text("見えない", &on), ["見", "え", "ない"]);
        // 行裡的一段：前面的字不在裡面也看得出助詞
        let part = |before, text: &str| -> Vec<String> {
            segment_after(before, text, &on)
                .into_iter()
                .map(|r| text[r].to_string())
                .collect()
        };
        assert_eq!(part(Some('君'), "がいる"), ["が", "い", "る"]);
        assert_eq!(part(None, "がいる"), ["がい", "る"]);
        assert_eq!(part(Some('、'), "はい"), ["はい"]);
        assert_eq!(part(Some('か'), "\u{3099}いる"), ["\u{3099}い", "る"]);
        assert!(part(Some('君'), "").is_empty());
        // 一個詞的讀音裡沒有助詞
        let ruby = Rules {
            within_word: true,
            ..on
        };
        assert_eq!(cut_text("ひがい", &on), ["ひ", "が", "い"]);
        assert_eq!(cut_text("ひがい", &ruby), ["ひ", "がい"]);
        // 漢字後面的 ん、母音不併；行首的 ん 自成一拍
        assert_eq!(cut_text("本い", &on), ["本", "い"]);
        assert_eq!(cut_text("んだ", &on), ["ん", "だ"]);
        // 中間夾著空白、標點時不併
        assert_eq!(cut_text("も、ん", &on), ["も、", "ん"]);
        // 各自的開關
        let only_n = Rules {
            hatsuon: true,
            ..Rules::default()
        };
        assert_eq!(cut_text("もんだい", &only_n), ["もん", "だ", "い"]);
        let only_long = Rules {
            vowel_long: true,
            ..Rules::default()
        };
        assert_eq!(cut_text("そうだい", &only_long), ["そう", "だ", "い"]);
        // 預設：照舊
        assert_eq!(d("もんだい"), ["も", "ん", "だ", "い"]);
        assert_eq!(
            Rules::from_settings(
                &[
                    ("hatsuon".to_string(), true),
                    ("vowel_pair".to_string(), true)
                ]
                .into_iter()
                .collect(),
                None
            ),
            Rules {
                hatsuon: true,
                vowel_pair: true,
                ..Rules::default()
            }
        );
    }

    #[test]
    fn switches() {
        let off = Rules {
            sokuon: false,
            youon: false,
            small_vowel: false,
            long_vowel: false,
            ..Rules::default()
        };
        assert_eq!(
            cut_text("なっきゃティー", &off),
            ["な", "っ", "き", "ゃ", "テ", "ィ", "ー"]
        );
        // 中間夾著空白時不併
        assert_eq!(d("な っ"), ["な ", "っ"]);
    }

    #[test]
    fn punctuation_attaches() {
        assert_eq!(d("あ、「い」う"), ["あ、", "「い」", "う"]);
        assert_eq!(d("「あ"), ["「あ"]);
        // 行尾的開頭類附著前一個
        assert_eq!(d("あ「"), ["あ「"]);
        // ＜ 是開頭類（清單）
        assert_eq!(d("あ＜い＞"), ["あ", "＜い＞"]);
        // 只有 N 的行：整行一個單位
        assert_eq!(d("、、！"), ["、、！"]);
        assert_eq!(d(""), Vec::<String>::new());
        // 空隙裡第一個開頭類起附著後一個（範圍連續）
        assert_eq!(d("あ「 」い"), ["あ", "「 」い"]);
    }

    #[test]
    fn latin_words_digits_and_hangul() {
        assert_eq!(d("Let's go"), ["Let's ", "go"]);
        assert_eq!(d("2026年"), ["2026", "年"]);
        assert_eq!(d("4U and B2B"), ["4U ", "and ", "B2B"]);
        let letters = Rules {
            latin: LatinSplit::Letter,
            ..Rules::default()
        };
        assert_eq!(cut_text("go!", &letters), ["g", "o!"]);
        // 拉丁緊接漢字時切開
        assert_eq!(d("CD盤"), ["CD", "盤"]);
        assert_eq!(d("사랑해"), ["사", "랑", "해"]);
        let hw = Rules {
            hangul_word: true,
            ..Rules::default()
        };
        assert_eq!(cut_text("사랑 해", &hw), ["사랑 ", "해"]);
        // 片假名之間的 ・ 是詞內：跟著前面的字
        assert_eq!(d("ア・イ"), ["ア・", "イ"]);
        // 半形引號看位置
        assert_eq!(d("a \"b\""), ["a ", "\"b\""]);
    }

    #[test]
    fn graphemes_stay_whole() {
        // 半形片假名＋半形濁點、組合用濁点、emoji 序列都是一個字
        assert_eq!(d("ｶﾞｷ"), ["ｶﾞ", "ｷ"]);
        assert_eq!(d("か\u{3099}き"), ["か\u{3099}", "き"]);
        assert_eq!(d("あ👨‍👩‍👧い"), ["あ👨‍👩‍👧", "い"]);
    }

    #[test]
    fn kept_ranges_and_anchors() {
        let text = "なっ、た";
        // 促音有自己的時間：自成單位；後面照規則
        let keep = [3..6];
        let r = segment_keeping(text, &Rules::default(), &keep);
        let got: Vec<&str> = r.iter().map(|x| &text[x.clone()]).collect();
        assert_eq!(got, ["な", "っ", "、た"]);
        assert!(lone_sokuon(text, &(3..6)));
        // 起點字、終點字略過 N
        let t = "「あい」";
        let a = anchors(t, &[0..t.len()]);
        assert_eq!(a, vec![("「".len(), "「あ".len())]);
        assert!(all_silent("、、", &(0..6)));
        assert_eq!(split_points("か\u{3099}き"), vec!["か\u{3099}".len()]);
    }
}
