//! 字型分段與中日判定（char-classes §9、§13 C-8；overlay-design §3）。
//!
//! - **分段**：照字位叢集切（不切「基底字＋組合字元、變體選擇符」）；每一段的代號照它第一個字的 Script：
//!   平假名、片假名 → `ja`；諺文 → `ko`；注音 → `zh-Hant`；拉丁 → `latin`；漢字 → 這一列的中日韓判定；
//!   emoji（Extended_Pictographic，以 emoji 方式呈現的）→ `emoji`；其他文字 → `other`。
//! - **Common、Inherited 的字**照 UAX #24：Script_Extensions 和前一段的文字系統有交集時跟著前一段（例：片假名詞裡的
//!   `ー`）；沒有交集、而且和中日韓有關時（例：接在拉丁字後面的全形標點）用這一列的判定；其餘跟著前一段，
//!   行首的跟著後一段。
//! - **中日判定**（一條軌一條軌）：這首的指定 ＞ 語言提示（主軌的 `lang`，或軌自己的）＞ 依內容判斷 ＞ 全域預設。
//!   依內容判斷用自動分軌的文字類別（authoring-conventions §6.3）：日類的行過半 → 日；韓類過半 → 韓；
//!   否則照 Unihan 的繁簡證據（§6.8）；沒有日、韓、中類的行 → 認不出（交給全域預設）。
//! - `zh`（沒分繁簡）的去處：全域預設是繁中或簡中時用它；是日文時用繁中。

use std::ops::Range;

use serde::Serialize;
use unicode_segmentation::UnicodeSegmentation;

use crate::chars::{TextClass, text_class};
use crate::unicode::{self, HanForm, ScriptExt};

/// 字型的代號（顯示視圖第 2 版的 `font`；畫面端照 `script_font_map` 換成字型清單）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum Font {
    #[serde(rename = "ja")]
    Ja,
    #[serde(rename = "zh-Hant")]
    ZhHant,
    #[serde(rename = "zh-Hans")]
    ZhHans,
    #[serde(rename = "zh")]
    Zh,
    #[serde(rename = "ko")]
    Ko,
    #[serde(rename = "latin")]
    Latin,
    #[serde(rename = "emoji")]
    Emoji,
    #[serde(rename = "other")]
    Other,
}

/// 中日韓判定的結果（漢字用哪一種字型）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cjk {
    Ja,
    ZhHant,
    ZhHans,
    /// 中文，沒分繁簡。
    Zh,
    Ko,
}

impl Cjk {
    #[must_use]
    pub fn font(self) -> Font {
        match self {
            Cjk::Ja => Font::Ja,
            Cjk::ZhHant => Font::ZhHant,
            Cjk::ZhHans => Font::ZhHans,
            Cjk::Zh => Font::Zh,
            Cjk::Ko => Font::Ko,
        }
    }

    /// 設定與紀錄裡的寫法（`ja`、`zh-Hant`、`zh-Hans`）；`auto` 與其他回傳 `None`。
    #[must_use]
    pub fn parse_setting(s: &str) -> Option<Cjk> {
        match s {
            "ja" => Some(Cjk::Ja),
            "zh-Hant" => Some(Cjk::ZhHant),
            "zh-Hans" => Some(Cjk::ZhHans),
            _ => None,
        }
    }

    /// 語言提示（BCP 47）→ 判定；不是中日韓的語言回傳 `None`（跳過這一順位）。`zh` 只定「中文」。
    #[must_use]
    pub fn from_lang(tag: &str) -> Option<Cjk> {
        let lower = tag.to_ascii_lowercase();
        let mut parts = lower.split(['-', '_']);
        match parts.next()? {
            "ja" => Some(Cjk::Ja),
            "ko" => Some(Cjk::Ko),
            "zh" | "yue" | "cmn" => {
                let rest: Vec<&str> = parts.collect();
                if rest
                    .iter()
                    .any(|p| *p == "hant" || *p == "tw" || *p == "hk" || *p == "mo")
                {
                    Some(Cjk::ZhHant)
                } else if rest
                    .iter()
                    .any(|p| *p == "hans" || *p == "cn" || *p == "sg" || *p == "my")
                {
                    Some(Cjk::ZhHans)
                } else {
                    Some(Cjk::Zh)
                }
            }
            _ => None,
        }
    }
}

/// 一條軌的中日判定要用的東西。
#[derive(Clone, Copy, Debug)]
pub struct CjkInputs<'a> {
    /// 這首的指定（「這首的漢字當作 ▸」；只用在主歌詞與沒有語言的同時歌詞軌）。
    pub song: Option<Cjk>,
    /// 語言提示：主歌詞與沒有語言的同時歌詞軌是主軌的 `lang`，其他軌是自己的。
    pub lang: Option<&'a str>,
    /// 全域預設（`cjk_default`）。
    pub default: Cjk,
}

/// 照順序判定。`content` 是依內容判斷（只在前面兩順位都沒有時才算）。
#[must_use]
pub fn resolve(inputs: CjkInputs<'_>, content: impl FnOnce() -> Option<Cjk>) -> Cjk {
    if let Some(c) = inputs.song {
        return c;
    }
    let hint = inputs.lang.and_then(Cjk::from_lang);
    match hint {
        Some(Cjk::Zh) => match content() {
            // 只定了「中文」：繁簡照內容
            Some(c @ (Cjk::ZhHant | Cjk::ZhHans)) => c,
            _ => Cjk::Zh,
        },
        Some(c) => c,
        None => content().unwrap_or(inputs.default),
    }
}

/// `zh`（沒分繁簡）的去處：全域預設是繁中或簡中時用它，否則用繁中。
#[must_use]
pub fn settle_zh(font: Font, default: Cjk) -> Font {
    match (font, default) {
        (Font::Zh, Cjk::ZhHans) => Font::ZhHans,
        (Font::Zh, _) => Font::ZhHant,
        (f, _) => f,
    }
}

/// 漢字的繁簡證據的多數（authoring-conventions §6.8）：繁多 → 繁、簡多 → 簡、一樣多或都沒有 → `None`。
#[must_use]
pub fn han_majority<'a>(texts: impl IntoIterator<Item = &'a str>) -> Option<HanForm> {
    let (mut t, mut s) = (0usize, 0usize);
    for x in texts {
        for ch in x.chars() {
            match unicode::han_form(ch) {
                Some(HanForm::Traditional) => t += 1,
                Some(HanForm::Simplified) => s += 1,
                None => {}
            }
        }
    }
    match t.cmp(&s) {
        std::cmp::Ordering::Greater => Some(HanForm::Traditional),
        std::cmp::Ordering::Less => Some(HanForm::Simplified),
        std::cmp::Ordering::Equal => None,
    }
}

fn zh_of(texts: &[&str]) -> Cjk {
    match han_majority(texts.iter().copied()) {
        Some(HanForm::Traditional) => Cjk::ZhHant,
        Some(HanForm::Simplified) => Cjk::ZhHans,
        None => Cjk::Zh,
    }
}

/// 整條軌依內容判斷（主歌詞看整首；翻譯、羅馬字軌也看整條軌）。
#[must_use]
pub fn judge_track(lines: &[&str]) -> Option<Cjk> {
    let (mut ja, mut ko, mut zh, mut counted) = (0usize, 0usize, 0usize, 0usize);
    for l in lines {
        match text_class(l).0 {
            TextClass::Ja => ja += 1,
            TextClass::Ko => ko += 1,
            TextClass::Zh => zh += 1,
            TextClass::Neutral => continue,
            _ => {}
        }
        counted += 1;
    }
    if ja + ko + zh == 0 {
        return None;
    }
    if ja * 2 > counted {
        Some(Cjk::Ja)
    } else if ko * 2 > counted {
        Some(Cjk::Ko)
    } else {
        Some(zh_of(lines))
    }
}

/// 一行依內容判斷（同時歌詞的行看自己那一行）。
#[must_use]
pub fn judge_line(text: &str) -> Option<Cjk> {
    match text_class(text).0 {
        TextClass::Ja => Some(Cjk::Ja),
        TextClass::Ko => Some(Cjk::Ko),
        TextClass::Zh => Some(zh_of(&[text])),
        _ => None,
    }
}

/// 這一行有假名（X-2 的例外用：主軌整首判成中文時，有假名的行用日文字型）。
#[must_use]
pub fn has_kana(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(unicode::script(c), "Hiragana" | "Katakana"))
}

#[derive(Clone, Copy)]
enum Kind {
    Fixed(Font),
    Han,
    /// Common、Inherited（`None`＝沒有明列的 Script_Extensions）。
    Follow(Option<ScriptExt>),
}

fn is_emoji(cluster: &str) -> bool {
    let Some(base) = cluster.chars().next() else {
        return false;
    };
    unicode::is_extended_pictographic(base)
        && (base as u32 >= 0x1F000 || cluster.contains(['\u{FE0F}', '\u{200D}', '\u{20E3}']))
}

fn kind(cluster: &str) -> Kind {
    let Some(base) = cluster.chars().next() else {
        return Kind::Follow(None);
    };
    if is_emoji(cluster) {
        return Kind::Fixed(Font::Emoji);
    }
    match unicode::script(base) {
        "Hiragana" | "Katakana" => Kind::Fixed(Font::Ja),
        "Hangul" => Kind::Fixed(Font::Ko),
        "Bopomofo" => Kind::Fixed(Font::ZhHant),
        "Latin" => Kind::Fixed(Font::Latin),
        "Han" => Kind::Han,
        "Common" | "Inherited" | "Unknown" => Kind::Follow(unicode::script_extensions(base)),
        _ => Kind::Fixed(Font::Other),
    }
}

/// 一段（代號）能不能收 Script_Extensions 是 `scx` 的字。
fn compatible(font: Font, scx: ScriptExt) -> bool {
    match font {
        Font::Ja => scx.any(ScriptExt::HIRAGANA | ScriptExt::KATAKANA | ScriptExt::HAN),
        Font::ZhHant | Font::ZhHans | Font::Zh => scx.any(ScriptExt::HAN | ScriptExt::BOPOMOFO),
        Font::Ko => scx.any(ScriptExt::HANGUL | ScriptExt::HAN),
        Font::Latin => scx.any(ScriptExt::LATIN),
        Font::Other => scx.any(ScriptExt::OTHER),
        Font::Emoji => false,
    }
}

/// 把 `text` 切成字型段（位元組範圍＋代號）；相鄰、代號相同的合併。`row`＝這一列的中日韓判定（沒有時漢字用 `zh`）。
#[must_use]
pub fn runs(text: &str, row: Option<Cjk>) -> Vec<(Range<usize>, Font)> {
    let han = row.map_or(Font::Zh, Cjk::font);
    let clusters: Vec<(usize, &str)> = text.grapheme_indices(true).collect();
    let kinds: Vec<Kind> = clusters.iter().map(|(_, c)| kind(c)).collect();
    // 第一輪：固定的與漢字；跟隨的往前找
    let mut fonts: Vec<Option<Font>> = vec![None; kinds.len()];
    let mut prev: Option<Font> = None;
    for (i, k) in kinds.iter().enumerate() {
        let f = match *k {
            Kind::Fixed(f) => Some(f),
            Kind::Han => Some(han),
            Kind::Follow(scx) => match (prev, scx) {
                (Some(p), None) => Some(p),
                (Some(p), Some(x)) if compatible(p, x) => Some(p),
                (_, Some(x)) if x.cjk() && row.is_some() => Some(han),
                (Some(p), _) => Some(p),
                (None, _) => None,
            },
        };
        if f.is_some() {
            prev = f;
        }
        fonts[i] = f;
    }
    // 第二輪：行首還沒定的跟著後一段
    let mut next: Option<Font> = None;
    for i in (0..fonts.len()).rev() {
        match fonts[i] {
            Some(f) => next = Some(f),
            None => fonts[i] = Some(next.unwrap_or(if row.is_some() { han } else { Font::Other })),
        }
    }
    let mut out: Vec<(Range<usize>, Font)> = Vec::new();
    for (i, (at, c)) in clusters.iter().enumerate() {
        let f = fonts[i].unwrap_or(Font::Other);
        let end = at + c.len();
        match out.last_mut() {
            Some((r, last)) if *last == f => r.end = end,
            _ => out.push((*at..end, f)),
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn codes(text: &str, row: Option<Cjk>) -> Vec<(String, Font)> {
        runs(text, row)
            .into_iter()
            .map(|(r, f)| (text[r].to_owned(), f))
            .collect()
    }

    #[test]
    fn kana_han_latin_split() {
        assert_eq!(
            codes("Aあ漢", Some(Cjk::Ja)),
            [("A".into(), Font::Latin), ("あ漢".into(), Font::Ja)]
        );
        // 漢字照這一列的判定
        assert_eq!(
            codes("漢字", Some(Cjk::ZhHant)),
            [("漢字".into(), Font::ZhHant)]
        );
        assert_eq!(codes("漢字", None), [("漢字".into(), Font::Zh)]);
        assert_eq!(codes("한국", None), [("한국".into(), Font::Ko)]);
        assert_eq!(codes("ㄅㄆ", None), [("ㄅㄆ".into(), Font::ZhHant)]);
    }

    #[test]
    fn common_follows_the_previous_run_by_uax24() {
        // 片假名詞裡的長音跟著片假名，即使這一列判成中文
        assert_eq!(
            codes("ラーメン", Some(Cjk::ZhHant)),
            [("ラーメン".into(), Font::Ja)]
        );
        // 拉丁字後面的全形標點：和拉丁沒有交集 → 這一列的判定
        assert_eq!(
            codes("Hi、", Some(Cjk::Ja)),
            [("Hi".into(), Font::Latin), ("、".into(), Font::Ja)]
        );
        // 半形空白、ASCII 標點跟著前一段
        assert_eq!(codes("go!", Some(Cjk::Ja)), [("go!".into(), Font::Latin)]);
        // 行首的跟著後一段
        assert_eq!(codes("「あ", Some(Cjk::Ja)), [("「あ".into(), Font::Ja)]);
        assert_eq!(codes(" A", None), [(" A".into(), Font::Latin)]);
    }

    #[test]
    fn grapheme_clusters_are_not_split() {
        // 組合用濁點跟著它的字；IVS 跟著它的漢字
        let s = "か\u{3099}";
        assert_eq!(codes(s, Some(Cjk::Ja)), [(s.into(), Font::Ja)]);
        let ivs = "葛\u{E0100}";
        assert_eq!(codes(ivs, Some(Cjk::Ja)), [(ivs.into(), Font::Ja)]);
    }

    #[test]
    fn emoji_runs() {
        assert_eq!(
            codes("あ😀", Some(Cjk::Ja)),
            [("あ".into(), Font::Ja), ("😀".into(), Font::Emoji)]
        );
        // © 沒有 emoji 的呈現方式時當一般符號
        assert_eq!(codes("A©", None), [("A©".into(), Font::Latin)]);
        let flag = "❤\u{FE0F}";
        assert_eq!(codes(flag, None), [(flag.into(), Font::Emoji)]);
    }

    #[test]
    fn script_extension_and_emoji_tables() {
        let ext = unicode::script_extensions('ー').unwrap();
        assert!(ext.any(ScriptExt::HIRAGANA) && ext.any(ScriptExt::KATAKANA));
        assert!(unicode::script_extensions('、').unwrap().cjk());
        assert!(unicode::script_extensions('A').is_none());
        assert!(unicode::is_extended_pictographic('😀'));
        assert!(!unicode::is_extended_pictographic('A'));
    }

    #[test]
    fn track_and_line_judgment() {
        // 日類過半（全是漢字的那一行也照整首）
        assert_eq!(
            judge_track(&["ありがとう", "東京大学", "さよなら"]),
            Some(Cjk::Ja)
        );
        // 中文：繁簡證據
        assert_eq!(judge_track(&["我們說話", "時間過去"]), Some(Cjk::ZhHant));
        assert_eq!(judge_track(&["我们说话", "时间过去"]), Some(Cjk::ZhHans));
        // 認不出（只有拉丁與中性）
        assert_eq!(judge_track(&["Hello", "123"]), None);
        assert_eq!(judge_line("사랑해"), Some(Cjk::Ko));
        assert!(has_kana("東京へ") && !has_kana("東京"));
    }

    #[test]
    fn resolve_order_and_zh_destination() {
        let base = CjkInputs {
            song: None,
            lang: None,
            default: Cjk::Ja,
        };
        // 這首的指定最優先
        let song = CjkInputs {
            song: Some(Cjk::ZhHans),
            lang: Some("ja"),
            ..base
        };
        assert_eq!(resolve(song, || Some(Cjk::Ja)), Cjk::ZhHans);
        // 語言提示
        assert_eq!(
            resolve(
                CjkInputs {
                    lang: Some("ja-JP"),
                    ..base
                },
                || None
            ),
            Cjk::Ja
        );
        // 不是中日韓的提示跳過
        assert_eq!(
            resolve(
                CjkInputs {
                    lang: Some("en"),
                    ..base
                },
                || Some(Cjk::Ko)
            ),
            Cjk::Ko
        );
        // zh 只定中文、繁簡照內容
        assert_eq!(
            resolve(
                CjkInputs {
                    lang: Some("zh"),
                    ..base
                },
                || Some(Cjk::ZhHans)
            ),
            Cjk::ZhHans
        );
        assert_eq!(
            resolve(
                CjkInputs {
                    lang: Some("zh"),
                    ..base
                },
                || Some(Cjk::Ja)
            ),
            Cjk::Zh
        );
        // 認不出 → 全域預設
        assert_eq!(resolve(base, || None), Cjk::Ja);
        assert_eq!(settle_zh(Font::Zh, Cjk::Ja), Font::ZhHant);
        assert_eq!(settle_zh(Font::Zh, Cjk::ZhHans), Font::ZhHans);
        assert_eq!(settle_zh(Font::Ja, Cjk::ZhHans), Font::Ja);
        assert_eq!(Cjk::from_lang("zh-TW"), Some(Cjk::ZhHant));
        assert_eq!(Cjk::from_lang("zh-Hans-CN"), Some(Cjk::ZhHans));
    }
}
