//! Linux 桌面環境要的登記檔：`.desktop`（應用程式選單）與檔案類型（`.kstproj`）的 MIME 定義。
//!
//! 名稱取自 [`crate::brand`]：官方建置寫正式名稱，其他建置寫中性名稱加「非官方建置」標示。這裡只產生文字；
//! 寫到哪裡由打包的那一步決定（`cargo run -p karastella-core --example linux-desktop`）。圖示在 `assets/linux/icons/`。

use crate::brand::{self, App};

/// 專案檔的 MIME 類型（`.kstproj`；改名前的 `.ktnproj` 同一種）。
pub const PROJECT_MIME: &str = "application/x-karastella-project";

/// 專案檔的圖示名稱。以產品的識別名稱開頭：Flatpak 只匯出這樣命名的檔案（`.desktop`、圖示、檔案類型都是）。
pub const PROJECT_ICON: &str = "io.github.karastella.project";

/// 圖示主題要放的三個圖示：（`assets/icons/<套名>/` 裡的來源, 圖示主題的分類, 名稱）。
pub const ICONS: [(&str, &str, &str); 3] = [
    ("studio.svg", "apps", "io.github.karastella.studio"),
    ("lyrics.svg", "apps", "io.github.karastella.lyrics"),
    ("project.svg", "mimetypes", PROJECT_ICON),
];

/// 各語言的說明文字（`Comment`；第一個是沒有對應語言時用的英文）。語言代碼照 desktop entry 的寫法。
const LANGUAGES: [(&str, &str); 4] = [
    ("", "en"),
    ("zh_TW", "zh-Hant-TW"),
    ("ja", "ja"),
    ("ko", "ko"),
];

fn comment(app: App, ui_language: &str) -> &'static str {
    match (app, ui_language) {
        (App::Lyrics, "zh-Hant-TW") => "在桌面上顯示逐字歌詞",
        (App::Lyrics, "ja") => "歌詞をデスクトップに表示します",
        (App::Lyrics, "ko") => "바탕 화면에 가사를 표시합니다",
        (App::Lyrics, _) => "Show synchronized lyrics on the desktop",
        (_, "zh-Hant-TW") => "編輯逐字歌詞與時間標籤",
        (_, "ja") => "歌詞とタイムタグを編集します",
        (_, "ko") => "가사와 타임 태그를 편집합니다",
        (_, _) => "Edit lyrics and time tags",
    }
}

fn project_name(ui_language: &str) -> &'static str {
    match ui_language {
        "zh-Hant-TW" => "歌詞專案檔",
        "ja" => "歌詞プロジェクト",
        "ko" => "가사 프로젝트",
        _ => "Lyrics project",
    }
}

/// `Exec` 的引號寫法（desktop entry 規格「The Exec key」）：整個路徑放在雙引號裡，`"`、`` ` ``、`$`、`\` 前面加反斜線；
/// 值本身又是字串型別，反斜線要再加倍一次。寫不進去的回 `None`：控制字元（換行會多出一行設定）、`=`（規格不准）、
/// `%`（規格寫成 `%%`，但 GLib 找執行檔時不還原，整個程式會從選單消失）。
fn quote_exec(path: &str) -> Option<String> {
    if path.is_empty()
        || path
            .chars()
            .any(|c| c.is_control() || matches!(c, '=' | '%'))
    {
        return None;
    }
    let mut s = String::from("\"");
    for c in path.chars() {
        match c {
            '"' | '`' | '$' => {
                s.push_str("\\\\");
                s.push(c);
            }
            '\\' => s.push_str("\\\\\\\\"),
            _ => s.push(c),
        }
    }
    s.push('"');
    Some(s)
}

/// 一個程式的 `.desktop`（檔名是 [`brand::desktop_id`]＋`.desktop`）。`exec`：執行檔的完整路徑；路徑寫不進 `Exec` 時回 `None`。
#[must_use]
pub fn entry(app: App, exec: &str) -> Option<String> {
    let exec = quote_exec(exec)?;
    let id = brand::desktop_id(app);
    let mut s = String::from("[Desktop Entry]\nType=Application\nVersion=1.5\n");
    for (key, ui) in LANGUAGES {
        let k = if key.is_empty() {
            String::new()
        } else {
            format!("[{key}]")
        };
        s.push_str(&format!("Name{k}={}\n", brand::title(app, ui)));
        s.push_str(&format!("Comment{k}={}\n", comment(app, ui)));
    }
    let studio = app != App::Lyrics;
    // Studio 一次開一個檔（%f）；桌面歌詞不收檔案
    s.push_str(&format!("Exec={exec}{}\n", if studio { " %f" } else { "" }));
    s.push_str(&format!("Icon={id}\nTerminal=false\n"));
    s.push_str("Categories=AudioVideo;Audio;");
    s.push_str(if studio {
        "AudioVideoEditing;\n"
    } else {
        "Player;\n"
    });
    if studio {
        s.push_str(&format!("MimeType={PROJECT_MIME};\n"));
    }
    s.push_str(&format!("StartupNotify=true\nStartupWMClass={id}\n"));
    Some(s)
}

/// 檔案類型的定義（`share/mime/packages/<產品的 id>.xml`）。專案檔是 zip：沒有這份定義時檔案管理員會當成壓縮檔打開。
#[must_use]
pub fn mime_xml() -> String {
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <mime-info xmlns=\"http://www.freedesktop.org/standards/shared-mime-info\">\n",
    );
    s.push_str(&format!("  <mime-type type=\"{PROJECT_MIME}\">\n"));
    for (key, ui) in LANGUAGES {
        let k = if key.is_empty() {
            String::new()
        } else {
            format!(" xml:lang=\"{key}\"")
        };
        s.push_str(&format!("    <comment{k}>{}</comment>\n", project_name(ui)));
    }
    s.push_str("    <sub-class-of type=\"application/zip\"/>\n");
    // 通用圖示也指定成同一個：GTK 先看桌面主題有沒有清單裡的任何一個名稱，才看程式附的（hicolor），
    // 不指定時主題自己的 `application-x-generic` 會先被選中，我們的圖示永遠不出現
    for tag in ["icon", "generic-icon"] {
        s.push_str(&format!("    <{tag} name=\"{PROJECT_ICON}\"/>\n"));
    }
    for ext in ["kstproj", "ktnproj"] {
        s.push_str(&format!("    <glob pattern=\"*.{ext}\"/>\n"));
    }
    s.push_str("  </mime-type>\n</mime-info>\n");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn studio_opens_projects_and_lyrics_takes_no_file() {
        let studio = entry(App::Studio, "/opt/karastella/karastella-studio").expect("寫得出");
        assert!(studio.starts_with("[Desktop Entry]\n"));
        assert!(studio.contains("\nExec=\"/opt/karastella/karastella-studio\" %f\n"));
        assert!(studio.contains("\nMimeType=application/x-karastella-project;\n"));
        assert!(studio.contains("\nIcon=io.github.karastella.studio\n"));
        // 測試不是官方建置：名稱是中性的、帶標示
        assert!(studio.contains("\nName=Lyric Studio (Unofficial build)\n"));
        assert!(studio.contains("\nName[zh_TW]=Lyric Studio（非官方建置）\n"));
        let lyrics = entry(App::Lyrics, "/opt/karastella/karastella-lyrics").expect("寫得出");
        assert!(lyrics.contains("\nExec=\"/opt/karastella/karastella-lyrics\"\n"));
        assert!(!lyrics.contains("MimeType"));
        // 每一行都是「鍵=值」，沒有空行（空行合法，但檢查工具會提醒）
        for text in [&studio, &lyrics] {
            assert!(text.lines().skip(1).all(|l| l.contains('=')), "{text}");
        }
    }

    #[test]
    fn exec_paths_are_quoted() {
        assert_eq!(quote_exec("/a b/c").as_deref(), Some("\"/a b/c\""));
        assert_eq!(quote_exec("/$x/c").as_deref(), Some("\"/\\\\$x/c\""));
        assert_eq!(quote_exec("/a\\b").as_deref(), Some("\"/a\\\\\\\\b\""));
        // 換行會多出一行設定：不收
        assert_eq!(quote_exec("/a\nExec=x"), None);
        assert_eq!(quote_exec("/100%/c"), None);
        assert_eq!(quote_exec("/a=b/c"), None);
        assert_eq!(entry(App::Studio, ""), None);
    }

    /// `.desktop` 的 `Icon=` 與檔案類型的圖示都要在圖示主題裡找得到（檔案由 tools/make_icons.py 產生）。
    #[test]
    fn every_named_icon_exists() {
        let theme = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/linux/icons/hicolor");
        assert_eq!(ICONS[0].2, brand::desktop_id(App::Studio));
        assert_eq!(ICONS[1].2, brand::desktop_id(App::Lyrics));
        assert_eq!(ICONS[2].2, PROJECT_ICON);
        let product = format!("{}.", brand::desktop_id(App::Product));
        assert!(ICONS.iter().all(|(_, _, n)| n.starts_with(&product)));
        for (_, category, name) in ICONS {
            for size in [
                "16x16", "22x22", "24x24", "32x32", "48x48", "64x64", "128x128", "256x256",
                "512x512",
            ] {
                let f = theme.join(size).join(category).join(format!("{name}.png"));
                assert!(f.is_file(), "沒有 {}", f.display());
            }
            let svg = theme
                .join("scalable")
                .join(category)
                .join(format!("{name}.svg"));
            assert!(svg.is_file(), "沒有 {}", svg.display());
        }
    }

    #[test]
    fn mime_covers_both_project_extensions() {
        let xml = mime_xml();
        assert!(xml.contains("*.kstproj") && xml.contains("*.ktnproj"));
        assert_eq!(xml.matches("<comment").count(), 4);
        for tag in ["icon", "generic-icon"] {
            assert!(xml.contains(&format!("<{tag} name=\"{PROJECT_ICON}\"/>")));
        }
        assert_eq!(xml.matches("<mime-type").count(), 1);
        assert_eq!(xml.matches("</mime-type>").count(), 1);
    }
}
