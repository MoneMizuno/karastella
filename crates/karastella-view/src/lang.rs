//! 介面語言（settings `general.ui_language`；Qt 版 `karastella_qt.i18n` 的 `resolve`、`from_system`）。

/// 支援的介面語言（設定值）。
pub const LANGUAGES: &[&str] = &["zh-Hant-TW", "ja", "en", "ko"];

/// 設定值（`system` 或四種之一；看不懂的照 `system`）→ 實際用的介面語言；`system` 照作業系統的顯示語言 `system`
/// （BCP 47 的清單，照第一個判斷）。
pub fn resolve(setting: &str, system: &[String]) -> &'static str {
    if let Some(l) = LANGUAGES.iter().find(|l| **l == setting) {
        return l;
    }
    from_system(system)
}

/// 作業系統的顯示語言 → 介面語言（settings Y-9）：繁體中文（台灣、香港、澳門，或寫明 Hant）→ zh-Hant-TW；日文 → ja；
/// 韓文 → ko；其他（含簡體中文）→ en。只看第一個。
pub fn from_system(system: &[String]) -> &'static str {
    let Some(first) = system.first() else {
        return "en";
    };
    let tag = first.replace('_', "-");
    let mut parts = tag.split('-');
    let lang = parts.next().unwrap_or("").to_ascii_lowercase();
    let rest: Vec<String> = parts.map(str::to_ascii_lowercase).collect();
    match lang.as_str() {
        "ja" => "ja",
        "ko" => "ko",
        "zh" if rest.iter().any(|r| r == "hans") => "en",
        "zh" if rest
            .iter()
            .any(|r| matches!(r.as_str(), "hant" | "tw" | "hk" | "mo")) =>
        {
            "zh-Hant-TW"
        }
        _ => "en",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(t: &[&str]) -> Vec<String> {
        t.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn system_language_follows_the_first_tag() {
        // 和 Qt 版 apps/tests/test_i18n.py 的 test_system_language 同一組
        for (tags, want) in [
            (&["zh-Hant-TW", "zh-TW"][..], "zh-Hant-TW"),
            (&["zh-Hant-HK"], "zh-Hant-TW"),
            (&["zh-MO"], "zh-Hant-TW"),
            (&["zh_TW"], "zh-Hant-TW"),
            (&["zh-Hans-CN"], "en"),
            (&["zh-CN"], "en"),
            (&["ja-JP"], "ja"),
            (&["ja"], "ja"),
            (&["ko-KR"], "ko"),
            (&["en-US"], "en"),
            (&["fr-FR", "ja-JP"], "en"),
            (&[], "en"),
        ] {
            assert_eq!(from_system(&v(tags)), want, "{tags:?}");
        }
    }

    #[test]
    fn a_setting_wins_over_the_system() {
        assert_eq!(resolve("ja", &v(&["en-US"])), "ja");
        assert_eq!(resolve("system", &v(&["ko-KR"])), "ko");
        assert_eq!(resolve("klingon", &v(&["zh-TW"])), "zh-Hant-TW");
    }
}
