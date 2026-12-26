//! 產品名稱（docs/design/branding.md）：名稱只在這裡定義一次，Python（經 `karastella-py`）與 Rust 的畫面都從這裡取。
//!
//! - **只有官方建置顯示正式名稱**（branding §2）：我方的發行流程建置時帶環境變數 `KARASTELLA_OFFICIAL_BRAND=1`，
//!   編進程式；其他任何建置（開發版、別人從原始碼建的）顯示中性名稱「Lyric Studio／Desktop Lyrics（非官方建置）」。
//!   照 Firefox 的 `brand.ftl`（沒有指定品牌時顯示 unofficial）與 LibreOffice 的 `%PRODUCTNAME`。
//! - 介面句子裡的名稱寫佔位 `{app}`（講個別程式時用 `{studio}`、`{lyrics}`），由翻譯函式在交給呼叫端之前代入
//!   （[`substitute`]；句中一律英文，zh-TW 也是）。
//! - 中文名稱只和英文並列在 zh-TW 的標題（[`title`]）；其他語言只用英文。

/// 句子裡的品牌佔位。
pub const PLACEHOLDER: &str = "{app}";

/// 發行流程帶的編譯期旗標（值要是 `1`）。
const OFFICIAL_FLAG: Option<&str> = option_env!("KARASTELLA_OFFICIAL_BRAND");

/// 這一份是不是官方建置（發行流程建出來的）。
#[must_use]
pub fn official() -> bool {
    OFFICIAL_FLAG == Some("1")
}

/// 名稱的用途（branding §1 的列）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum App {
    /// 產品（安裝程式、隱私說明、關於裡的產品名）
    Product,
    /// 編輯器 Studio
    Studio,
    /// 桌面歌詞 Lyrics
    Lyrics,
}

/// 介面語言（設定值 `general.ui_language` 解析後的那一種；看不懂的照英文）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Lang {
    ZhTw,
    Ja,
    En,
    Ko,
}

fn lang(code: &str) -> Lang {
    let c = code.to_ascii_lowercase().replace('_', "-");
    if c.starts_with("zh") {
        Lang::ZhTw
    } else if c.starts_with("ja") {
        Lang::Ja
    } else if c.starts_with("ko") {
        Lang::Ko
    } else {
        Lang::En
    }
}

/// 非官方建置固定加在名稱後面的標示（branding §1 ※）。
#[must_use]
pub fn unofficial_suffix(ui_language: &str) -> &'static str {
    match lang(ui_language) {
        Lang::ZhTw => "（非官方建置）",
        Lang::Ja => " (非公式ビルド)",
        Lang::Ko => " (비공식 빌드)",
        Lang::En => " (Unofficial build)",
    }
}

/// 英文名稱（執行檔、捷徑、工作列這種各語言相同的地方；非官方建置不帶標示）。
#[must_use]
pub fn english(app: App) -> &'static str {
    english_for(official(), app)
}

fn english_for(official: bool, app: App) -> &'static str {
    match (official, app) {
        (true, App::Product) => "Karastella",
        (true, App::Studio) => "Karastella Studio",
        (true, App::Lyrics) => "Karastella Lyrics",
        (false, App::Product | App::Studio) => "Lyric Studio",
        (false, App::Lyrics) => "Desktop Lyrics",
    }
}

/// 發行資料夾裡啟動程式的檔名（Windows）：官方建置是「Karastella Studio.exe」，非官方建置是「Lyric Studio.exe」。
/// 兩個程式互相找對方、修復捷徑都照它；`tools/release.py` 用同一套名稱排檔。
#[must_use]
pub fn executable(app: App) -> &'static str {
    executable_for(official(), app)
}

fn executable_for(official: bool, app: App) -> &'static str {
    match (official, app) {
        (true, App::Product | App::Studio) => "Karastella Studio.exe",
        (true, App::Lyrics) => "Karastella Lyrics.exe",
        (false, App::Product | App::Studio) => "Lyric Studio.exe",
        (false, App::Lyrics) => "Desktop Lyrics.exe",
    }
}

/// Linux 桌面環境認程式的識別名稱（`<這個>.desktop`、圖示主題的檔名、Wayland 的 app id、X11 的 `WM_CLASS`）。
/// 和 Android 的套件 ID 同一串（branding §1）；四處一致，工作列才會把視窗和圖示對在一起。
#[must_use]
pub fn desktop_id(app: App) -> &'static str {
    match app {
        App::Product => "io.github.karastella",
        App::Studio => "io.github.karastella.studio",
        App::Lyrics => "io.github.karastella.lyrics",
    }
}

/// 非官方建置可以選的圖示，第一套是預設（`tools/winres.rs`、`tools/make_icons.py` 同一份名單）。
pub const ICON_SETS: [&str; 4] = ["ripple", "bird", "shell", "rings"];

/// 這個建置用哪一套圖示（branding §1）：官方建置用正式的（空字串）；其他建置用建置時 `KARASTELLA_ICONS` 指定的一套。
/// 圖示檔放在各個圖示資料夾底下同名的子資料夾，正式的放在最上層。
#[must_use]
pub fn icon_set() -> &'static str {
    icon_set_for(official(), option_env!("KARASTELLA_ICONS"))
}

fn icon_set_for(official: bool, wanted: Option<&str>) -> &'static str {
    if official {
        return "";
    }
    ICON_SETS
        .into_iter()
        .find(|s| Some(*s) == wanted)
        .unwrap_or(ICON_SETS[0])
}

/// 中文名稱（只有官方建置的 zh-TW 標題用）。
fn chinese(app: App) -> &'static str {
    match app {
        App::Product => "歌籟史黛菈",
        App::Studio => "歌籟史黛菈・詞光工坊",
        App::Lyrics => "歌籟史黛菈・聚光燈",
    }
}

/// 標題用的名稱（視窗標題、關於、系統匣提示、控制面板標題）：
/// 官方建置 zh-TW 是「英文｜中文」，其他語言只有英文；非官方建置是中性名稱加標示。
#[must_use]
pub fn title(app: App, ui_language: &str) -> String {
    title_for(official(), app, ui_language)
}

fn title_for(official: bool, app: App, ui_language: &str) -> String {
    let name = english_for(official, app);
    if !official {
        return format!("{name}{}", unofficial_suffix(ui_language));
    }
    match lang(ui_language) {
        Lang::ZhTw => format!("{name}｜{}", chinese(app)),
        _ => name.to_owned(),
    }
}

/// 只有中文那一行（關於對話框的第二行；官方建置的 zh-TW 才有）。
#[must_use]
pub fn chinese_line(app: App, ui_language: &str) -> Option<&'static str> {
    (official() && lang(ui_language) == Lang::ZhTw).then(|| chinese(app))
}

/// 句子裡的名稱（`{app}` 代入的值）：官方建置是 Karastella，非官方建置是 Lyric Studio；各語言相同。
#[must_use]
pub fn in_sentence() -> &'static str {
    english(App::Product)
}

/// 發行序號（`cargo xtask release --serial <n>` 帶 `KARASTELLA_RELEASE_SERIAL`；開發版沒有＝None）。
fn release_serial() -> Option<u16> {
    option_env!("KARASTELLA_RELEASE_SERIAL")
        .and_then(|s| s.parse::<u16>().ok())
        .filter(|&n| n > 0)
}

/// 版本標示（關於對話框；和啟動程式的版本資源同一套寫法 `0.1.0-alpha.<序號>`）。
/// 回傳（標示, 是不是發行版）；開發版只有套件版本（`0.1.0`），畫面另外標「開發版」。
#[must_use]
pub fn version_label() -> (String, bool) {
    let base = env!("CARGO_PKG_VERSION");
    match release_serial() {
        Some(n) => (format!("{base}-alpha.{n}"), true),
        None => (base.to_owned(), false),
    }
}

/// 句子裡的品牌佔位與代入的名稱（各語言相同、不帶「非官方建置」標示——標示只在標題）：
/// `{app}` 產品、`{studio}` 編輯器、`{lyrics}` 桌面歌詞（例：「關於 {studio}(&A)」「{lyrics} 是另一個程式」）。
#[must_use]
pub fn placeholders() -> [(&'static str, &'static str); 3] {
    [
        (PLACEHOLDER, in_sentence()),
        ("{studio}", english(App::Studio)),
        ("{lyrics}", english(App::Lyrics)),
    ]
}

/// 把句子裡的品牌佔位（[`placeholders`]）換成名稱；沒有佔位時原樣借出。
#[must_use]
pub fn substitute(text: &str) -> std::borrow::Cow<'_, str> {
    let found: Vec<_> = placeholders()
        .into_iter()
        .filter(|(k, _)| text.contains(k))
        .collect();
    if found.is_empty() {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut s = text.to_owned();
    for (k, v) in found {
        s = s.replace(k, v);
    }
    std::borrow::Cow::Owned(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn development_builds_are_unofficial() {
        // 測試不帶發行旗標：一律是非官方建置
        assert!(!official());
        assert_eq!(
            title(App::Studio, "zh-Hant-TW"),
            "Lyric Studio（非官方建置）"
        );
        assert_eq!(
            title(App::Lyrics, "en"),
            "Desktop Lyrics (Unofficial build)"
        );
        assert_eq!(title(App::Lyrics, "ja"), "Desktop Lyrics (非公式ビルド)");
        assert_eq!(title(App::Studio, "ko"), "Lyric Studio (비공식 빌드)");
        assert_eq!(chinese_line(App::Studio, "zh-Hant-TW"), None);
        assert_eq!(in_sentence(), "Lyric Studio");
        // 測試不帶發行序號：開發版
        assert_eq!(
            version_label(),
            (env!("CARGO_PKG_VERSION").to_owned(), false)
        );
    }

    #[test]
    fn official_names_follow_the_table() {
        // branding §1：zh-TW 的標題雙語，其他語言只有英文；句中一律英文
        assert_eq!(
            title_for(true, App::Studio, "zh-Hant-TW"),
            "Karastella Studio｜歌籟史黛菈・詞光工坊"
        );
        assert_eq!(
            title_for(true, App::Lyrics, "zh-Hant-TW"),
            "Karastella Lyrics｜歌籟史黛菈・聚光燈"
        );
        assert_eq!(
            title_for(true, App::Product, "zh-Hant-TW"),
            "Karastella｜歌籟史黛菈"
        );
        assert_eq!(title_for(true, App::Studio, "ja"), "Karastella Studio");
        assert_eq!(title_for(true, App::Lyrics, "ko"), "Karastella Lyrics");
        assert_eq!(english_for(true, App::Product), "Karastella");
        // 啟動程式的檔名就是英文名稱
        for official in [true, false] {
            for app in [App::Studio, App::Lyrics] {
                assert_eq!(
                    executable_for(official, app),
                    format!("{}.exe", english_for(official, app))
                );
            }
        }
    }

    #[test]
    fn only_official_builds_use_the_official_icons() {
        assert_eq!(icon_set_for(true, None), "");
        assert_eq!(icon_set_for(true, Some("bird")), "");
        assert_eq!(icon_set_for(false, None), "ripple");
        assert_eq!(icon_set_for(false, Some("bird")), "bird");
        assert_eq!(icon_set_for(false, Some("")), "ripple");
        // 每一套的來源都齊
        let icons = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/icons");
        for set in ICON_SETS.into_iter().chain([""]) {
            for name in [
                "studio",
                "studio-small",
                "lyrics",
                "lyrics-small",
                "project",
                "tray",
            ] {
                let f = icons.join(set).join(format!("{name}.svg"));
                assert!(f.is_file(), "沒有 {}", f.display());
            }
        }
    }

    #[test]
    fn placeholder_is_substituted_once_per_occurrence() {
        assert_eq!(
            substitute("歡迎使用 {app}。{0}"),
            "歡迎使用 Lyric Studio。{0}"
        );
        assert_eq!(substitute("{app} 與 {app}"), "Lyric Studio 與 Lyric Studio");
        // 個別程式的名稱：不帶「非官方建置」標示（標示只在標題）
        assert_eq!(substitute("關於 {studio}(&A)"), "關於 Lyric Studio(&A)");
        assert_eq!(
            substitute("{lyrics} 是另一個程式"),
            "Desktop Lyrics 是另一個程式"
        );
        assert!(matches!(
            substitute("沒有佔位"),
            std::borrow::Cow::Borrowed(_)
        ));
    }

    #[test]
    fn unknown_language_falls_back_to_english() {
        assert_eq!(unofficial_suffix("fr"), " (Unofficial build)");
        assert_eq!(unofficial_suffix("zh_TW"), "（非官方建置）");
    }
}
