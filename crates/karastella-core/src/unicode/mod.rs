//! 固定版本的 Unicode 查表（char-classes §2.1、§2.3）：文字系統（Script）、一般分類的大類、
//! White_Space、全形與半形的對應、大小寫折疊，以及 Unihan 的日文讀音第一拍與繁簡證據
//! （authoring-conventions §6.5 依據 (c)、§6.8）。
//!
//! 表由 `cargo xtask unicode` 從 UCD 資料檔產生（`tables.rs`、`kjapanese.bin`），不在執行期讀系統的
//! Unicode 資料：每台電腦結果一樣。版本和 unicode-normalization、unicode-segmentation 相同。

#[rustfmt::skip]
#[allow(clippy::all, clippy::pedantic)]
mod tables;

/// 查表的 Unicode 版本。
pub const UNICODE_VERSION: (u8, u8, u8) = tables::UNICODE_VERSION;

/// 一般分類的大類（gc 的第一個字母）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum General {
    /// C*（含沒有分配的碼位）。
    Other,
    /// L*。
    Letter,
    /// M*。
    Mark,
    /// N*。
    Number,
    /// P*。
    Punctuation,
    /// S*。
    Symbol,
    /// Z*。
    Separator,
}

fn lookup3(table: &[(u32, u32, u8)], c: char) -> Option<u8> {
    let u = c as u32;
    let i = table.partition_point(|r| r.1 < u);
    table.get(i).filter(|r| r.0 <= u).map(|r| r.2)
}

/// 一般分類的大類。
#[must_use]
pub fn general(c: char) -> General {
    match lookup3(&tables::GENERAL, c) {
        Some(1) => General::Letter,
        Some(2) => General::Mark,
        Some(3) => General::Number,
        Some(4) => General::Punctuation,
        Some(5) => General::Symbol,
        Some(6) => General::Separator,
        _ => General::Other,
    }
}

/// Script 屬性的英文長名稱（例：`Latin`、`Han`、`Hiragana`）；沒有列的碼位是 `Unknown`。
#[must_use]
pub fn script(c: char) -> &'static str {
    lookup3(&tables::SCRIPTS, c)
        .and_then(|i| tables::SCRIPT_NAMES.get(usize::from(i)).copied())
        .unwrap_or("Unknown")
}

/// Script_Extensions 裡和字型分段有關的幾種。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ScriptExt(u8);

impl ScriptExt {
    pub const HIRAGANA: u8 = 1;
    pub const KATAKANA: u8 = 2;
    pub const HAN: u8 = 4;
    pub const HANGUL: u8 = 8;
    pub const BOPOMOFO: u8 = 16;
    pub const LATIN: u8 = 32;
    pub const OTHER: u8 = 64;

    /// 含這幾種裡的任一種。
    #[must_use]
    pub fn any(self, bits: u8) -> bool {
        self.0 & bits != 0
    }

    /// 和中日韓有關（平假名、片假名、漢字、諺文、注音）。
    #[must_use]
    pub fn cjk(self) -> bool {
        self.any(Self::HIRAGANA | Self::KATAKANA | Self::HAN | Self::HANGUL | Self::BOPOMOFO)
    }
}

/// 這個字明列的 Script_Extensions（`ScriptExtensions.txt`）；沒有列的字回傳 `None`（Script_Extensions＝自己的 Script）。
#[must_use]
pub fn script_extensions(c: char) -> Option<ScriptExt> {
    lookup3(&tables::SCRIPT_EXT, c).map(ScriptExt)
}

/// Extended_Pictographic 屬性（char-classes §5.1；emoji-data.txt）。
#[must_use]
pub fn is_extended_pictographic(c: char) -> bool {
    lookup3(&tables::EXT_PICT, c).is_some()
}

/// White_Space 屬性（char-classes §5.1 的 IR 層空白）。
#[must_use]
pub fn is_white_space(c: char) -> bool {
    let u = c as u32;
    let t = &tables::WHITE_SPACE;
    let i = t.partition_point(|r| r.1 < u);
    t.get(i).is_some_and(|r| r.0 <= u)
}

/// gc＝Ps（開括號）或 Pi（開引號）：開頭類的屬性部分（char-classes §6.1；`＜` `<` 與半形引號看位置，在 `segment`）。
#[must_use]
pub fn is_opening_punct(c: char) -> bool {
    let u = c as u32;
    let t = &tables::OPENING;
    let i = t.partition_point(|r| r.1 < u);
    t.get(i).is_some_and(|r| r.0 <= u)
}

/// 全形與半形視為相同時的對應（char-classes §8.1）：分解型別是 `<wide>`、`<narrow>` 的字換成分解的字，其他不變。
/// 換完要再做 NFC（半形濁點換成組合用濁點之後才能合成）。
#[must_use]
pub fn width_fold(c: char) -> char {
    let u = c as u32;
    tables::WIDTH
        .binary_search_by_key(&u, |r| r.0)
        .ok()
        .and_then(|i| char::from_u32(tables::WIDTH[i].1))
        .unwrap_or(c)
}

/// 大小寫折疊（CaseFolding.txt 的 C＋F，char-classes §8.3），接在 `out` 後面。
pub fn case_fold_into(c: char, out: &mut String) {
    let u = c as u32;
    match tables::CASE_FOLD.binary_search_by_key(&u, |r| r.0) {
        Ok(i) => {
            for &x in &tables::CASE_FOLD[i].1 {
                if x != 0 {
                    out.extend(char::from_u32(x));
                }
            }
        }
        Err(_) => out.push(c),
    }
}

/// 整個字串做大小寫折疊。
#[must_use]
pub fn case_fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    s.chars().for_each(|c| case_fold_into(c, &mut out));
    out
}

/// 漢字的繁簡證據（authoring-conventions §6.8）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HanForm {
    /// 有 kSimplifiedVariant、而且變體不含它自己（沒有 kTraditionalVariant）。
    Traditional,
    /// 有 kTraditionalVariant、而且變體不含它自己（沒有 kSimplifiedVariant）。
    Simplified,
}

/// 這個字算繁體證據、簡體證據，或都不算。
#[must_use]
pub fn han_form(c: char) -> Option<HanForm> {
    let u = c as u32;
    let t = &tables::HAN_EVIDENCE;
    match t.binary_search_by_key(&u, |r| r.0) {
        Ok(i) if t[i].1 == 1 => Some(HanForm::Traditional),
        Ok(i) if t[i].1 == 2 => Some(HanForm::Simplified),
        _ => None,
    }
}

static KJAPANESE: &[u8] = include_bytes!("kjapanese.bin");

fn read_u32(at: usize) -> Option<u32> {
    let b = KJAPANESE.get(at..at + 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Unihan kJapanese 裡這個字各個讀音的第一拍（去掉濁點與半濁點、換成平假名，char-classes §4.1、§4.3；
/// 開頭是 `ー` 或 `っ` 的讀音不算）。沒有讀音的字是空的。
#[must_use]
pub fn first_morae(c: char) -> Vec<&'static str> {
    let u = c as u32;
    let Some(n) = read_u32(0).and_then(|n| usize::try_from(n).ok()) else {
        return Vec::new();
    };
    // 碼位是遞增的：二分搜尋
    let (mut lo, mut hi) = (0usize, n);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        match read_u32(4 + mid * 4) {
            Some(v) if v < u => lo = mid + 1,
            Some(_) => hi = mid,
            None => return Vec::new(),
        }
    }
    if read_u32(4 + lo * 4) != Some(u) || lo >= n {
        return Vec::new();
    }
    let offs = 4 + n * 4;
    let ids = offs + (n + 1) * 4;
    let (Some(a), Some(b)) = (read_u32(offs + lo * 4), read_u32(offs + (lo + 1) * 4)) else {
        return Vec::new();
    };
    let (a, b) = (a as usize, b as usize);
    KJAPANESE
        .get(ids + a..ids + b)
        .unwrap_or(&[])
        .iter()
        .filter_map(|&i| tables::MORAE.get(usize::from(i)).copied())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_matches_other_unicode_crates() {
        assert_eq!(UNICODE_VERSION, unicode_normalization::UNICODE_VERSION);
        let (a, b, c) = unicode_segmentation::UNICODE_VERSION;
        assert_eq!(
            (
                u64::from(UNICODE_VERSION.0),
                u64::from(UNICODE_VERSION.1),
                u64::from(UNICODE_VERSION.2)
            ),
            (a, b, c)
        );
    }

    #[test]
    fn scripts_and_general() {
        assert_eq!(script('a'), "Latin");
        assert_eq!(script('Ａ'), "Latin");
        assert_eq!(script('あ'), "Hiragana");
        assert_eq!(script('ア'), "Katakana");
        assert_eq!(script('ｱ'), "Katakana");
        assert_eq!(script('漢'), "Han");
        assert_eq!(script('々'), "Han");
        assert_eq!(script('〆'), "Common");
        assert_eq!(script('한'), "Hangul");
        assert_eq!(script('ж'), "Cyrillic");
        assert_eq!(script('ー'), "Common");
        assert_eq!(script('\u{3099}'), "Inherited");
        assert_eq!(script('\u{10FFFF}'), "Unknown");
        assert_eq!(general('a'), General::Letter);
        assert_eq!(general('1'), General::Number);
        assert_eq!(general('〇'), General::Number);
        assert_eq!(general('、'), General::Punctuation);
        assert_eq!(general('＜'), General::Symbol);
        assert_eq!(general('\u{3099}'), General::Mark);
        assert_eq!(general('\u{3000}'), General::Separator);
        assert_eq!(general('\u{4E00}'), General::Letter);
        assert_eq!(general('\u{9FFF}'), General::Letter);
        assert_eq!(general('\u{E000}'), General::Other);
        assert!(is_white_space('\u{3000}'));
        assert!(is_white_space('\t'));
        assert!(!is_white_space('\u{200B}'));
    }

    #[test]
    fn width_and_case() {
        assert_eq!(width_fold('Ａ'), 'A');
        assert_eq!(width_fold('ｱ'), 'ア');
        assert_eq!(width_fold('\u{3000}'), ' ');
        assert_eq!(width_fold('\u{FF9E}'), '\u{3099}');
        assert_eq!(width_fold('①'), '①');
        assert_eq!(case_fold("ABCß"), "abcss");
        assert_eq!(case_fold("Ｌｏｖｅ"), "ｌｏｖｅ");
    }

    #[test]
    fn unihan() {
        // 「歌」的讀音有カ、うた：第一拍是 か、う
        let m = first_morae('歌');
        assert!(m.contains(&"か") && m.contains(&"う"), "{m:?}");
        // 「学」：ガク、まな → 去掉濁點的 か、ま
        let m = first_morae('学');
        assert!(m.contains(&"か") && m.contains(&"ま"), "{m:?}");
        assert!(first_morae('a').is_empty());
        assert_eq!(han_form('說'), Some(HanForm::Traditional));
        assert_eq!(han_form('说'), Some(HanForm::Simplified));
        // 變體含自己的不算（「体」的 kTraditionalVariant 含它自己）
        assert_eq!(han_form('体'), None);
        assert_eq!(han_form('體'), Some(HanForm::Traditional));
        assert_eq!(han_form('a'), None);
    }
}
