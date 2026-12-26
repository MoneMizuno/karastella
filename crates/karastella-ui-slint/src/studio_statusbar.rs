//! Studio Rust 版狀態列右邊固定欄位的顯示開關（studio-ui §1.6、§3.2 S22；Qt 版 `apps/karastella_studio/statusbar.py`）。
//!
//! 「檢視 ▸ 狀態列欄位 ▸」與狀態列右鍵的同一個動態子選單：各欄一個勾選（動態子選單不設助記符）。
//! 記在介面狀態 `state/ui.json` 的 `status_fields`（{鍵: 顯示與否}；和 Qt 版同一個鍵、同一組欄位名，PV-67），
//! 沒記過的欄位照顯示。

use serde_json::{Map, Value as Json};

/// 欄位（和 Qt 版 `KEYS` 同順序）：專案與未存變更、工作目錄、輸出（Rust 版是主要輸出那一欄）、輸出裝置與校正、
/// 診斷計數、打點狀態、縮放比例（表的縮放）。
pub const KEYS: [&str; 7] = [
    "project",
    "workdir",
    "format",
    "device",
    "diagnostics",
    "tapping",
    "zoom",
];

/// 介面狀態裡的鍵。
pub const STATE_KEY: &str = "status_fields";

/// 子選單裡的名稱。
#[must_use]
pub fn title(key: &str) -> String {
    let src = match key {
        "project" => "專案與未存變更",
        "workdir" => "工作目錄",
        "format" => "輸出格式",
        "device" => "輸出裝置與校正",
        "diagnostics" => "診斷計數",
        "tapping" => "打點狀態",
        "zoom" => "縮放比例",
        other => other,
    };
    crate::tc("StatusBar", "", src)
}

/// 從介面狀態讀各欄顯示與否（沒記過、不是布林的照顯示）。
#[must_use]
pub fn load(state: &Map<String, Json>) -> [bool; 7] {
    let saved = state.get(STATE_KEY).and_then(Json::as_object);
    KEYS.map(|k| {
        saved
            .and_then(|m| m.get(k))
            .and_then(Json::as_bool)
            .unwrap_or(true)
    })
}

/// 寫回介面狀態（讀改寫：其他鍵照留）。
pub fn store(state: &mut Map<String, Json>, shown: &[bool; 7]) {
    let m: Map<String, Json> = KEYS
        .iter()
        .zip(shown)
        .map(|(k, on)| ((*k).to_string(), Json::Bool(*on)))
        .collect();
    state.insert(STATE_KEY.into(), Json::Object(m));
}

/// 動態子選單的項目。
#[must_use]
pub fn items(shown: &[bool; 7]) -> Vec<crate::DynItem> {
    KEYS.iter()
        .zip(shown)
        .map(|(k, on)| crate::DynItem {
            title: title(k).into(),
            enabled: true,
            checkable: true,
            checked: *on,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 和 Qt 版同一個鍵：讀得到 Qt 版存的，沒記過的照顯示；寫回不動其他鍵
    #[test]
    fn round_trip_keeps_other_keys() {
        let mut state: Map<String, Json> = serde_json::from_str(
            r#"{"status_fields": {"device": false, "zoom": "x"}, "other": 1}"#,
        )
        .expect("JSON");
        let shown = load(&state);
        assert_eq!(shown, [true, true, true, false, true, true, true]);
        let mut next = shown;
        next[1] = false;
        store(&mut state, &next);
        assert_eq!(load(&state), next);
        assert_eq!(state.get("other"), Some(&Json::from(1)));
        assert_eq!(items(&next).len(), 7);
    }
}
