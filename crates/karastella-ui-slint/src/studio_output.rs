//! Studio Rust 版的「檔案 ▸ 輸出設定…」與狀態列的主要輸出（Qt 版 `export.py` 的 `output_settings`、`install_status`、
//! `main_output_text`）。
//!
//! - 輸出設定＝「匯出歌詞」同一個對話框，「設為主要輸出」預設勾（主視窗開匯出對話框時照 [`set_main_default`]）。
//! - 狀態列右邊一直顯示主要輸出：「輸出：song.lrc・三行式」（有預設組時加短名）、還沒設定時「尚未設定輸出」、沒有文件時空白；
//!   點一下開輸出設定。工具提示照 Qt 版。

use karastella_core::edit::session::Session;
use serde_json::Value as Json;

fn te(src: &str) -> String {
    crate::tc("Export", "", src)
}

/// 主要輸出：專案工作狀態裡記的那一份（快速匯出記的 path、format、options、preset…）；沒有時 None。
#[must_use]
pub fn main_output(s: &Session) -> Option<&Json> {
    s.quick_export().filter(|v| v.is_object())
}

/// 預設組在狀態列的短名（Qt 版 `preset_short`）。
#[must_use]
pub fn preset_short(name: &str) -> String {
    match name {
        "three_line" => te("三行式"),
        x => x.to_string(),
    }
}

/// 狀態列那一欄（沒有文件時傳 None＝空白）。
#[must_use]
pub fn main_output_text(s: Option<&Session>) -> String {
    let Some(s) = s else { return String::new() };
    let Some(state) = main_output(s) else {
        return te("尚未設定輸出");
    };
    let path = state.get("path").and_then(Json::as_str).unwrap_or("");
    let name = std::path::Path::new(path)
        .file_name()
        .map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
    match state
        .get("preset")
        .and_then(Json::as_str)
        .filter(|p| !p.is_empty())
    {
        Some(p) => crate::tf("Export", "輸出：{0}・{1}", &[&name, &preset_short(p)]),
        None => crate::tf("Export", "輸出：{0}", &[&name]),
    }
}

/// 狀態列那一欄的工具提示。
#[must_use]
pub fn tooltip() -> String {
    te("主要輸出：「匯出」（Ctrl+E）將寫入此處。按一下可變更輸出設定。")
}

/// 匯出對話框的「設為主要輸出」預設勾不勾：輸出設定一律勾；一般匯出照 X-1（還沒有主要輸出、或快速匯出回退成對話框時勾）。
#[must_use]
pub fn set_main_default(output_settings: bool, has_main: bool, fallback: bool) -> bool {
    output_settings || !has_main || fallback
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn session() -> Session {
        use karastella_core::edit::open::{OpenRequest, open_lyrics};
        use karastella_core::plugins::host::{Host, NoCalls};
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let req = OpenRequest {
            bytes: b"[00:01.00]<00:01.00>a<00:02.00>\n".to_vec(),
            ext: "lrc".into(),
            ..OpenRequest::default()
        };
        let o = open_lyrics(&host, &karastella_core::settings::Settings::default(), &req).unwrap();
        Session::from_opened(o, req.bytes)
    }

    #[test]
    fn status_text_follows_the_quick_export_state() {
        assert_eq!(main_output_text(None), "");
        let mut s = session();
        assert_eq!(main_output_text(Some(&s)), "尚未設定輸出");
        s.set_quick_export(Some(
            serde_json::json!({"path": "out/song.lrc", "format": "a2"}),
        ));
        assert_eq!(main_output_text(Some(&s)), "輸出：song.lrc");
        s.set_quick_export(Some(
            serde_json::json!({"path": "song.lrc", "format": "a2", "preset": "three_line"}),
        ));
        assert_eq!(main_output_text(Some(&s)), "輸出：song.lrc・三行式");
    }

    #[test]
    fn output_settings_always_checks_set_main() {
        assert!(set_main_default(true, true, false));
        assert!(!set_main_default(false, true, false));
        assert!(set_main_default(false, false, false));
        assert!(set_main_default(false, true, true));
    }
}
