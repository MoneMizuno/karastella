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
}
