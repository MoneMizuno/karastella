//! 字型表（lyrics-ui §3.3「文字系統 → 字型」）。Qt 版 `apps/karastella_qt/render/fonts.py` 的 Rust 版，規則相同。
//!
//! 顯示視圖的每一段只帶字型代號（[`Font`]；核心 `fontrun` 分好段、`zh` 已照全域預設定好去處）；這裡把代號換成**一串字型**
//! （依序、缺字就用下一個、最後是系統預設）。和介面框架無關：「裝了哪些字型」由呼叫端給，「某個字型有沒有某個字」也由呼叫端查
//! （[`FontTable::check`] 的 `has_glyph`）。
//!
//! - **內建預設清單裡沒裝的**直接略過、不提示；**你自己設的字型沒裝**→ [`FontTable::missing_fonts`] 記下（`overlay.font_missing`）。
//! - 缺字：清單裡每個字型都沒有那個字時記一次那種文字（`overlay.glyph_missing`）；清單是空的（系統預設）就不查。
//! - emoji 用系統的彩色 emoji 字型（不讓你改；char-classes §5.1）。
//!
//! 和 Qt 版的差別：不查缺字的字用核心的一般分類大類判斷（標記 M*、其他 C*、分隔 Z*），比 Qt 版（Mn、Me、Cf、Cc、Zs、Zl、Zp）
//! 多略過 Mc（有寬度的組合標記）與 Cn、Co、Cs——只影響「要不要回報缺字」，不影響畫。

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use karastella_core::fontrun::Font;
use karastella_core::unicode::{General, general};

/// 預設字型表（暫定，PV-82）。沒裝的照順序略過；空清單＝系統預設。
pub fn default_families(font: Font) -> &'static [&'static str] {
    match font {
        Font::Ja => &["Noto Sans JP", "Yu Gothic UI", "Meiryo"],
        Font::ZhHant | Font::Zh => &["Noto Sans TC", "Microsoft JhengHei"],
        Font::ZhHans => &["Noto Sans SC", "Microsoft YaHei"],
        Font::Ko => &["Noto Sans KR", "Malgun Gothic"],
        Font::Latin | Font::Other | Font::Emoji => &[],
    }
}

/// 字型風格（`[overlay] font_style`）：一次換掉各文字系統的預設字型組。Qt 版 `render/fonts.py` 的 `STYLES`。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Style {
    /// 明體包（預設）
    #[default]
    Mincho,
    /// 黑體包（另外給，有裝才有）
    Gothic,
    /// 系統字型（[`default_families`]）
    System,
    /// 自訂：照 `[overlay.script_font_map]`
    Custom,
}

impl Style {
    /// 設定的值；不合的值照預設。沒設過但有你自己的字型表＝自訂（舊設定檔照原樣顯示，Qt 版 `font_style`）。
    #[must_use]
    pub fn parse(value: Option<&str>, has_user_map: bool) -> Self {
        match value {
            Some("mincho") => Self::Mincho,
            Some("gothic") => Self::Gothic,
            Some("system") => Self::System,
            Some("custom") => Self::Custom,
            _ if has_user_map => Self::Custom,
            _ => default_style(),
        }
    }
}

/// 裝了哪些字型包（PV-415）：0＝還不知道（照舊預設明體）；不然 bit7＝已知、bit0＝明體包、bit1＝黑體包。
static PACKS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// 記下裝了哪些字型包（桌面：註冊完程式附的與你的字型之後；Android：明體包裝好、註冊之後）。
pub fn set_available_packs(mincho: bool, gothic: bool) {
    PACKS.store(
        0x80 | u8::from(mincho) | (u8::from(gothic) << 1),
        std::sync::atomic::Ordering::SeqCst,
    );
}

/// 有沒有黑體包：設定的「字型風格」有它才列「黑體」（還不知道裝了什麼時當作沒有）。
#[must_use]
pub fn gothic_available() -> bool {
    PACKS.load(std::sync::atomic::Ordering::SeqCst) & 2 != 0
}

/// 沒設字型風格時的預設（PV-415）：有明體包用明體、只有黑體包用黑體、都沒有用系統字型；
/// 還不知道裝了什麼時照舊是明體。
#[must_use]
pub fn default_style() -> Style {
    let p = PACKS.load(std::sync::atomic::Ordering::SeqCst);
    if p & 0x80 == 0 || p & 1 != 0 {
        Style::Mincho
    } else if p & 2 != 0 {
        Style::Gothic
    } else {
        Style::System
    }
}

/// 字型包裡的字型家族（tools/fontpack.py；簡體中文預設也用尙古 TC）。系統字型、自訂沒有。
#[must_use]
pub fn pack_families(style: Style, font: Font) -> &'static [&'static str] {
    match (style, font) {
        (Style::Mincho, Font::Ja) => &["GenYoMin2 PJP"],
        (Style::Mincho, Font::ZhHant | Font::Zh | Font::ZhHans | Font::Latin) => {
            &["Shanggu Serif TC VF"]
        }
        (Style::Mincho, Font::Ko) => &["Source Han Serif KR"],
        (Style::Gothic, Font::Ja) => &["GenYoGothic2 PJP"],
        (Style::Gothic, Font::ZhHant | Font::Zh | Font::ZhHans | Font::Latin) => {
            &["Shanggu Sans TC VF"]
        }
        (Style::Gothic, Font::Ko) => &["Source Han Sans KR"],
        _ => &[],
    }
}

/// 風格的預設清單：字型包的，後面接系統字型（沒裝的照順序略過）。
#[must_use]
pub fn style_families(style: Style, font: Font) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in pack_families(style, font)
        .iter()
        .chain(default_families(font))
    {
        if !out.iter().any(|x| x == n) {
            out.push((*n).to_string());
        }
    }
    out
}

/// 系統的彩色 emoji 字型（PV-82）。`platform`：`win32`、`darwin`、其他。
pub fn emoji_families(platform: &str) -> &'static [&'static str] {
    match platform {
        "win32" => &["Segoe UI Emoji"],
        "darwin" => &["Apple Color Emoji"],
        _ => &["Noto Color Emoji"],
    }
}

/// 每種文字最多幾個字型、每個字型名多長（設定檔是你的，照樣防一下）。
pub const MAX_FAMILIES: usize = 16;
pub const MAX_NAME: usize = 200;

/// 設定 `[overlay.script_font_map]` 裡一種文字的值。
#[derive(Clone, Debug, PartialEq)]
pub enum UserValue {
    /// 清單；不是字串的項目是 None（略過）。
    List(Vec<Option<String>>),
    /// 不是清單（照預設）。
    NotList,
}

/// 可以自己設的代號（設定的鍵）。
fn settable(code: &str) -> Option<Font> {
    Some(match code {
        "ja" => Font::Ja,
        "zh-Hant" => Font::ZhHant,
        "zh-Hans" => Font::ZhHans,
        "ko" => Font::Ko,
        "latin" => Font::Latin,
        "other" => Font::Other,
        _ => return None,
    })
}

/// 代號的字串（設定與診斷用）。
pub fn code(font: Font) -> &'static str {
    match font {
        Font::Ja => "ja",
        Font::ZhHant => "zh-Hant",
        Font::ZhHans => "zh-Hans",
        Font::Zh => "zh",
        Font::Ko => "ko",
        Font::Latin => "latin",
        Font::Emoji => "emoji",
        Font::Other => "other",
    }
}

fn user_list(v: &UserValue) -> Option<Vec<String>> {
    let UserValue::List(items) = v else {
        return None;
    };
    let mut out: Vec<String> = Vec::new();
    for name in items.iter().take(MAX_FAMILIES).flatten() {
        let n = name.trim();
        if !n.is_empty() && n.chars().count() <= MAX_NAME && !out.iter().any(|x| x == n) {
            out.push(n.to_string());
        }
    }
    Some(out)
}

const ALL: [Font; 8] = [
    Font::Ja,
    Font::ZhHant,
    Font::ZhHans,
    Font::Zh,
    Font::Ko,
    Font::Latin,
    Font::Emoji,
    Font::Other,
];

pub struct FontTable {
    lists: HashMap<Font, Vec<String>>,
    /// 你自己設、但沒裝的字型：（代號, 字型名）。
    pub missing_fonts: Vec<(Font, String)>,
    /// 缺字的文字（每種記一次）。
    pub missing_glyphs: BTreeSet<&'static str>,
    glyph: HashMap<(Font, char), bool>,
}

impl FontTable {
    /// `user_map`：設定的 `[overlay.script_font_map]`（只寫你設過的那幾種）；`installed`：裝了的字型；`platform`：見 [`emoji_families`]。
    pub fn new(
        user_map: &BTreeMap<String, UserValue>,
        installed: &HashSet<String>,
        platform: &str,
    ) -> Self {
        Self::with_style(user_map, installed, platform, Style::Custom)
    }

    /// 照字型風格建：自訂＝你設的清單蓋在系統字型的預設上（同 [`FontTable::new`]）；其他風格＝風格的預設清單，不看你設的清單
    /// （Qt 版 `table_inputs`；樣式包的字型清單在非自訂風格不疊上去，PV-181）。
    pub fn with_style(
        user_map: &BTreeMap<String, UserValue>,
        installed: &HashSet<String>,
        platform: &str,
        style: Style,
    ) -> Self {
        let empty = BTreeMap::new();
        let user_map = if style == Style::Custom {
            user_map
        } else {
            &empty
        };
        let mut mine: HashMap<Font, Vec<String>> = HashMap::new();
        for (k, v) in user_map {
            if let (Some(f), Some(lst)) = (settable(k), user_list(v)) {
                mine.insert(f, lst);
            }
        }
        let mut lists = HashMap::new();
        let mut missing_fonts = Vec::new();
        for f in ALL {
            let (wanted, own): (Vec<String>, bool) = match f {
                Font::Emoji => (
                    emoji_families(platform)
                        .iter()
                        .map(|s| s.to_string())
                        .collect(),
                    false,
                ),
                // 核心已把 zh 定好去處（fontrun::settle_zh）；萬一還有就當繁中
                Font::Zh => continue,
                _ => match mine.get(&f) {
                    Some(l) => (l.clone(), true),
                    None => (style_families(style, f), false),
                },
            };
            if own {
                missing_fonts.extend(
                    wanted
                        .iter()
                        .filter(|n| !installed.contains(*n))
                        .map(|n| (f, n.clone())),
                );
            }
            lists.insert(
                f,
                wanted
                    .into_iter()
                    .filter(|n| installed.contains(n))
                    .collect(),
            );
        }
        let hant = lists.get(&Font::ZhHant).cloned().unwrap_or_default();
        lists.insert(Font::Zh, hant);
        Self {
            lists,
            missing_fonts,
            missing_glyphs: BTreeSet::new(),
            glyph: HashMap::new(),
        }
    }

    /// 這種文字實際用的字型清單（只含有裝的；空＝系統預設）。
    pub fn families(&self, font: Font) -> &[String] {
        self.lists.get(&font).map_or(&[], Vec::as_slice)
    }

    /// 查這一段有沒有清單裡每個字型都沒有的字。有、而且是這種文字第一次缺字時回傳 `Some(清單)`（呼叫端回報
    /// `overlay.glyph_missing`）。`has_glyph(字型名, 字)`：那個字型有沒有那個字（由介面框架查）。
    pub fn check(
        &mut self,
        font: Font,
        text: &str,
        has_glyph: &dyn Fn(&str, char) -> bool,
    ) -> Option<Vec<String>> {
        let fams = self.families(font).to_vec();
        if fams.is_empty() || self.missing_glyphs.contains(code(font)) {
            return None;
        }
        for ch in text.chars() {
            let ok = *self.glyph.entry((font, ch)).or_insert_with(|| {
                matches!(
                    general(ch),
                    General::Mark | General::Other | General::Separator
                ) || fams.iter().any(|f| has_glyph(f, ch))
            });
            if !ok {
                self.missing_glyphs.insert(code(font));
                return Some(fams);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    //! 照搬 `apps/tests/test_fonts.py` 裡和介面框架無關的部分。
    use super::*;

    fn set(names: &[&str]) -> HashSet<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    fn list(items: &[Option<&str>]) -> UserValue {
        UserValue::List(items.iter().map(|x| x.map(str::to_string)).collect())
    }

    /// 字型風格：明體是預設、字型包的家族排在系統字型前面；非自訂時不看你設的清單；沒設風格但有清單＝自訂。
    #[test]
    fn styles_pick_their_pack_before_system_fonts() {
        assert_eq!(Style::parse(None, false), Style::Mincho);
        assert_eq!(Style::parse(None, true), Style::Custom, "舊設定檔");
        assert_eq!(Style::parse(Some("gothic"), true), Style::Gothic);
        assert_eq!(Style::parse(Some("nope"), false), Style::Mincho);
        let inst = set(&[
            "GenYoMin2 PJP",
            "Yu Gothic UI",
            "Shanggu Serif TC VF",
            "Mine",
        ]);
        let mut mine = BTreeMap::new();
        mine.insert("ja".to_string(), list(&[Some("Mine")]));
        let t = FontTable::with_style(&mine, &inst, "win32", Style::Mincho);
        assert_eq!(t.families(Font::Ja), ["GenYoMin2 PJP", "Yu Gothic UI"]);
        assert_eq!(
            t.families(Font::ZhHans),
            ["Shanggu Serif TC VF"],
            "簡體預設照樣用尙古 TC（FP-2）"
        );
        assert_eq!(t.families(Font::Latin), ["Shanggu Serif TC VF"]);
        assert!(t.missing_fonts.is_empty());
        let t = FontTable::with_style(&mine, &inst, "win32", Style::Custom);
        assert_eq!(t.families(Font::Ja), ["Mine"]);
        let t = FontTable::with_style(&mine, &inst, "win32", Style::System);
        assert_eq!(t.families(Font::Ja), ["Yu Gothic UI"]);
        let t = FontTable::with_style(&BTreeMap::new(), &inst, "win32", Style::Gothic);
        assert_eq!(
            t.families(Font::Ja),
            ["Yu Gothic UI"],
            "黑體包沒裝＝系統字型"
        );
    }

    #[test]
    fn defaults_skip_fonts_that_are_not_installed_without_a_notice() {
        let t = FontTable::new(
            &BTreeMap::new(),
            &set(&["Yu Gothic UI", "Microsoft JhengHei", "Malgun Gothic"]),
            "win32",
        );
        assert_eq!(t.families(Font::Ja), ["Yu Gothic UI"]);
        assert_eq!(t.families(Font::ZhHant), ["Microsoft JhengHei"]);
        assert!(t.families(Font::ZhHans).is_empty());
        assert_eq!(t.families(Font::Ko), ["Malgun Gothic"]);
        assert!(t.families(Font::Latin).is_empty() && t.families(Font::Other).is_empty());
        // 核心已定好 zh 的去處；萬一還有就當繁中
        assert_eq!(t.families(Font::Zh), t.families(Font::ZhHant));
        // emoji 用系統的彩色 emoji 字型（這裡假裝沒裝）
        assert!(t.families(Font::Emoji).is_empty());
        assert!(t.missing_fonts.is_empty());
        assert_eq!(default_families(Font::Ja)[0], "Noto Sans JP");
    }

    #[test]
    fn your_own_fonts_replace_the_default_and_missing_ones_are_reported() {
        let mut m = BTreeMap::new();
        m.insert(
            "ja".to_string(),
            list(&[
                Some("Meiryo"),
                Some("No Such Font"),
                Some("Meiryo"),
                Some(""),
                None,
            ]),
        );
        m.insert("latin".to_string(), list(&[Some("Segoe UI")]));
        m.insert("klingon".to_string(), list(&[Some("X")]));
        m.insert("ko".to_string(), UserValue::NotList);
        let t = FontTable::new(
            &m,
            &set(&["Meiryo", "Segoe UI", "Malgun Gothic", "Yu Gothic UI"]),
            "win32",
        );
        assert_eq!(t.families(Font::Ja), ["Meiryo"]);
        assert_eq!(t.families(Font::Latin), ["Segoe UI"]);
        // 不是清單的照預設
        assert_eq!(t.families(Font::Ko), ["Malgun Gothic"]);
        assert_eq!(
            t.missing_fonts,
            vec![(Font::Ja, "No Such Font".to_string())]
        );
    }

    #[test]
    fn emoji_uses_the_platform_color_font() {
        let none = BTreeMap::new();
        assert_eq!(
            FontTable::new(&none, &set(&["Segoe UI Emoji"]), "win32").families(Font::Emoji),
            ["Segoe UI Emoji"]
        );
        assert_eq!(
            FontTable::new(&none, &set(&["Apple Color Emoji"]), "darwin").families(Font::Emoji),
            ["Apple Color Emoji"]
        );
        assert_eq!(
            FontTable::new(&none, &set(&["Noto Color Emoji"]), "linux").families(Font::Emoji),
            ["Noto Color Emoji"]
        );
    }

    #[test]
    fn glyphs_no_font_in_the_list_has_are_reported_once_per_script() {
        let mut m = BTreeMap::new();
        m.insert("ko".to_string(), list(&[Some("Segoe UI")]));
        let mut t = FontTable::new(&m, &set(&["Segoe UI"]), "win32");
        // 假的查字：Segoe UI 只有拉丁字母
        let has = |_: &str, c: char| c.is_ascii();
        assert!(t.check(Font::Latin, "abc", &has).is_none());
        assert!(t.check(Font::Ko, "abc", &has).is_none());
        assert!(t.missing_glyphs.is_empty());
        assert_eq!(
            t.check(Font::Ko, "한글", &has),
            Some(vec!["Segoe UI".to_string()])
        );
        assert!(t.check(Font::Ko, "한", &has).is_none());
        assert_eq!(t.missing_glyphs.iter().copied().collect::<Vec<_>>(), ["ko"]);
        // 系統預設（空清單）不查
        assert!(t.check(Font::Other, "한", &has).is_none());
        // 空白與組合字元不算缺字
        let mut t2 = FontTable::new(&m, &set(&["Segoe UI"]), "win32");
        assert!(
            t2.check(Font::Ko, " \u{0301}\u{200b}", &|_, _| false)
                .is_none()
        );
    }
}
