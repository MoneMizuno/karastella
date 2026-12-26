//! 授權與第三方聲明、隱私說明（Studio 的說明選單與桌面歌詞的「關於」共用；Qt 版 `licenses.py`、`privacy.py`）。
//! 不分 Studio：桌面歌詞單獨建置（`--no-default-features`）也編得到。

use serde_json::Value as Json;

fn tl(src: &str) -> String {
    crate::tc("Licenses", "", src)
}

/// 程式資料夾的 `licenses/`（開發版 `target/studio/licenses`）：從執行檔往上找；找不到時 None。
#[must_use]
pub fn licenses_dir() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.parent()?.ancestors().take(4).find_map(|d| {
        [d.join("licenses"), d.join("studio").join("licenses")]
            .into_iter()
            .find(|p| p.join("licenses.json").is_file())
    })
}

/// 使用手冊（程式資料夾的 `manual/<語言>.html`；開發版往上找 `studio/manual`）：照介面語言開，沒有那種語言的（韓文）開英文版；
/// 找不到手冊時 None。程式資料夾以外的 `manual` 不看——那可能是別人的。和 Qt 版的 `karastella_qt.manual` 同一套規則。
#[must_use]
pub fn manual_page(language: &str) -> Option<std::path::PathBuf> {
    manual_near(std::env::current_exe().ok()?.parent()?, language)
}

fn manual_near(folder: &std::path::Path, language: &str) -> Option<std::path::PathBuf> {
    let dir = std::iter::once(folder.join("manual"))
        .chain(
            folder
                .ancestors()
                .take(4)
                .map(|d| d.join("studio").join("manual")),
        )
        .find(|p| p.join("en.html").is_file())?;
    let page = dir.join(match language {
        "zh-Hant-TW" => "zh-TW.html",
        "ja" => "ja.html",
        _ => "en.html",
    });
    Some(if page.is_file() {
        page
    } else {
        dir.join("en.html")
    })
}

/// 清單附在程式裡、沒有程式資料夾可讀的平台（Android：在安裝檔裡）怎麼讀。
type Embedded = std::sync::Arc<dyn Fn() -> Option<Vec<u8>> + Send + Sync>;
static EMBEDDED: std::sync::Mutex<Option<Embedded>> = std::sync::Mutex::new(None);

/// 登記附在程式裡的清單怎麼讀（[`load_licenses`] 沒有資料夾時用）。Android 關掉 App 再打開時行程還在、安裝檔要從新的 App 物件讀，
/// 所以每次都換成新的。
pub fn set_embedded(read: impl Fn() -> Option<Vec<u8>> + Send + Sync + 'static) {
    *EMBEDDED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(std::sync::Arc::new(read));
}

fn embedded() -> Option<Vec<u8>> {
    let read = EMBEDDED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()?;
    read()
}

/// 隱私說明（每種介面語言一份；和 Qt 版同一份檔）。
#[must_use]
pub fn privacy_text(lang: &str) -> &'static str {
    match lang {
        "zh-Hant-TW" => include_str!("../../../apps/karastella_qt/privacy/privacy.zh_TW.txt"),
        "ja" => include_str!("../../../apps/karastella_qt/privacy/privacy.ja.txt"),
        "ko" => include_str!("../../../apps/karastella_qt/privacy/privacy.ko.txt"),
        _ => include_str!("../../../apps/karastella_qt/privacy/privacy.en.txt"),
    }
}

/// 顯示用的隱私說明：產品名稱的佔位（`{app}`、`{studio}`、`{lyrics}`）照核心 `brand` 代入（docs/design/branding.md §1）。
#[must_use]
pub fn privacy_shown(lang: &str) -> String {
    // 選單路徑的「▸」同介面的其他句子換成「›」（字型常沒有）
    crate::glyph_safe(privacy_text(lang))
}

/// `licenses.json`（第 1 版；Qt 版 `licenses.load`）；沒有資料夾時讀附在程式裡的那一份。沒有或看不懂時 None。
#[must_use]
pub fn load_licenses(folder: Option<&std::path::Path>) -> Option<Json> {
    let bytes = match folder {
        Some(f) => {
            karastella_core::sandbox::read_any(&f.join("licenses.json"), 64 * 1024 * 1024).ok()?
        }
        None => embedded()?,
    };
    let data: Json = serde_json::from_slice(&bytes).ok()?;
    (data.get("v") == Some(&Json::from(1)) && data.get("entries").is_some_and(Json::is_array))
        .then_some(data)
}

fn s<'a>(e: &'a Json, k: &str) -> &'a str {
    e.get(k).and_then(Json::as_str).unwrap_or("")
}

/// 清單的一列：「名稱 版本 — 授權」。
#[must_use]
pub fn license_label(e: &Json) -> String {
    let lic = if s(e, "license").is_empty() {
        "?"
    } else {
        s(e, "license")
    };
    crate::tf(
        "Licenses",
        "{0} {1} — {2}",
        &[s(e, "name"), s(e, "version"), lic],
    )
    .replace("  —", " —")
}

/// 一項的全文（Qt 版 `entry_text`）。
#[must_use]
pub fn license_text(data: &Json, i: usize) -> String {
    let Some(e) = data.get("entries").and_then(|x| x.get(i)) else {
        return String::new();
    };
    let texts = data.get("texts");
    let lic = if s(e, "license").is_empty() {
        "?"
    } else {
        s(e, "license")
    };
    let mut lines = vec![
        format!("{} {}", s(e, "name"), s(e, "version"))
            .trim()
            .to_string(),
        crate::tf("Licenses", "授權：{0}", &[lic]),
    ];
    if !s(e, "source").is_empty() {
        lines.push(crate::tf("Licenses", "原始碼：{0}", &[s(e, "source")]));
    }
    let note = s(e, "note");
    if s(e, "kind") == "self" {
        lines.push(tl("本程式（核心、Studio、桌面歌詞）。"));
    } else if note == "lgpl" || note == "lgpl_missing" {
        lines.push(tl("依 LGPLv3 使用：以資料夾形式發佈，可將此程式庫替換為您自行建置的版本。對應版本的原始碼可從上方的網址取得。"));
        if note == "lgpl_missing" {
            lines.push(tl(
                "LGPLv3 與 GPLv3 的全文待附（正式發佈前從官方取得後收錄）。",
            ));
        }
    }
    lines.push(String::new());
    let files = e
        .get("texts")
        .and_then(Json::as_array)
        .cloned()
        .unwrap_or_default();
    if files.is_empty() && s(e, "kind") == "rust" {
        lines.push(tl("這個套件沒有附授權檔；授權全文請看它的原始碼庫。"));
    }
    for f in &files {
        lines.push(format!("──── {} ────", s(f, "file")));
        lines.push(
            texts
                .and_then(|t| t.get(s(f, "text")))
                .and_then(Json::as_str)
                .unwrap_or("")
                .to_string(),
        );
        lines.push(String::new());
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 沒有程式資料夾時讀附在程式裡的那一份；沒有登記、版本不對時當作沒有
    #[test]
    fn licenses_can_come_from_the_program_itself() {
        assert!(load_licenses(None).is_none(), "還沒登記");
        set_embedded(|| Some(br#"{"v":1,"entries":[{"name":"a"}],"texts":{}}"#.to_vec()));
        let d = load_licenses(None);
        assert_eq!(
            d.and_then(|d| d["entries"].as_array().map(Vec::len)),
            Some(1)
        );
    }

    /// 手冊照介面語言開；沒有那種語言的開英文版；沒有放手冊時不亂給，上一層別人的 `manual` 不算，開發版的位置算。
    #[test]
    #[allow(clippy::disallowed_methods)]
    fn the_manual_follows_the_interface_language() {
        let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("manual-page-{}", std::process::id()));
        let (exe, manual) = (top.join("bin"), top.join("bin").join("manual"));
        std::fs::create_dir_all(&exe).expect("建得了資料夾");
        std::fs::create_dir_all(&manual).expect("建得了資料夾");
        let page = |lang: &str| manual_near(&exe, lang);
        assert_eq!(page("en"), None, "沒有手冊");
        let (other, dev) = (top.join("manual"), top.join("studio").join("manual"));
        for d in [&other, &dev] {
            std::fs::create_dir_all(d).expect("建得了資料夾");
        }
        std::fs::write(other.join("en.html"), "x").expect("寫得了檔");
        assert_eq!(page("en"), None, "別人的手冊");
        std::fs::write(dev.join("en.html"), "x").expect("寫得了檔");
        assert_eq!(page("en"), Some(dev.join("en.html")), "開發版的位置");
        for f in [other.join("en.html"), dev.join("en.html")] {
            std::fs::remove_file(f).expect("刪得了檔");
        }
        for d in [&other, &dev, &top.join("studio")] {
            std::fs::remove_dir(d).expect("刪得了資料夾");
        }
        for f in ["zh-TW.html", "en.html", "ja.html"] {
            std::fs::write(manual.join(f), "x").expect("寫得了檔");
        }
        assert_eq!(page("zh-Hant-TW"), Some(manual.join("zh-TW.html")));
        assert_eq!(page("ja"), Some(manual.join("ja.html")));
        assert_eq!(page("ko"), Some(manual.join("en.html")));
        std::fs::remove_file(manual.join("ja.html")).expect("刪得了檔");
        assert_eq!(page("ja"), Some(manual.join("en.html")), "少了那一種");
        for f in ["zh-TW.html", "en.html"] {
            std::fs::remove_file(manual.join(f)).expect("刪得了檔");
        }
        for d in [&manual, &exe, &top] {
            std::fs::remove_dir(d).expect("刪得了資料夾");
        }
    }
}
