//! 樣式包的分層（Qt 版 `apps/karastella_qt/skinpack.py` 的 `layer`）：`[overlay]` 底下樣式包能設定的鍵，
//! 實際用的值是「樣式包的值 ← 你的覆寫」；樣式包不能設定的鍵只看你的設定。
//!
//! 合併的深度照鍵（[`SKIN_KEYS`]）：0＝你的值整個取代；n＝逐鍵往下合併 n 層（例：`fonts` 是 2——角色 → 欄位，
//! 你只改主歌詞的大小時，樣式包設的字重照留）。樣式包的內容由核心的 `skin::parse` 驗證過（`Skin::overlay`）。
//! 系統色（`system:window`、`system:text`、`system:highlight`）在分層之後換成實際顏色（Qt 版 `resolve_colors`；
//! 顏色由呼叫端給，Windows 是 `karastella_shell::theme`）。

use std::collections::BTreeMap;

use karastella_core::settings::{Layer, Value};

/// 樣式包能設定的鍵與合併的深度（和 Qt 版 `SKIN_KEYS` 相同）。
pub const SKIN_KEYS: [(&str, usize); 13] = [
    ("sweep_colors", 1),
    ("align", 0),
    ("sweep_easing", 0),
    ("line_flow", 0),
    ("part_style", 0),
    ("emphasis_style", 0),
    ("singer_chorus_color", 0),
    ("singer_palette", 0),
    ("window_background", 0),
    ("opacity", 0),
    ("fonts", 2),
    ("script_font_map", 1),
    ("layout", 1),
];

/// 核心的樣式包內容（JSON）→ 設定的值。
pub fn from_json(v: &serde_json::Value) -> Value {
    match v {
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::Number(n) => n
            .as_i64()
            .map(Value::Int)
            .or_else(|| n.as_f64().map(Value::Float))
            .unwrap_or(Value::Other),
        serde_json::Value::String(s) => Value::Str(s.clone()),
        serde_json::Value::Array(a) => Value::List(a.iter().map(from_json).collect()),
        serde_json::Value::Object(m) => {
            Value::Table(m.iter().map(|(k, v)| (k.clone(), from_json(v))).collect())
        }
        serde_json::Value::Null => Value::Other,
    }
}

/// `mine`（你的覆寫）蓋在 `skin` 上：深度 0 整個取代；深度 n 逐鍵往下合併 n 層。
fn merge(skin: Option<&Value>, mine: Option<&Value>, depth: usize) -> Option<Value> {
    match (skin, mine) {
        (s, None) => s.cloned(),
        (Some(Value::Table(s)), Some(Value::Table(m))) if depth > 0 => {
            let mut out = s.clone();
            for (k, v) in m {
                if let Some(x) = merge(s.get(k), Some(v), depth - 1) {
                    out.insert(k.clone(), x);
                }
            }
            Some(Value::Table(out))
        }
        (_, m) => m.cloned(),
    }
}

/// 套了樣式包的 `[overlay]` 整張表：樣式包能設定的鍵照分層，其他照你的設定。
pub fn overlay_with(skin_overlay: &Value, mine: Option<&Value>) -> Value {
    let empty = BTreeMap::new();
    let mine_t = match mine {
        Some(Value::Table(t)) => t,
        _ => &empty,
    };
    let skin_t = match skin_overlay {
        Value::Table(t) => t,
        _ => &empty,
    };
    let mut out = mine_t.clone();
    for (key, depth) in SKIN_KEYS {
        if let Some(v) = merge(skin_t.get(key), mine_t.get(key), depth) {
            out.insert(key.to_string(), v);
        }
    }
    Value::Table(out)
}

/// 你的設定那一層換上套了樣式包的 `[overlay]`（其他表照舊）。`layer` 是 None（沒有設定檔）時只有樣式包。
pub fn layer_with(layer: Option<&Layer>, skin_overlay: &Value) -> Layer {
    let mut out = layer.cloned().unwrap_or_default();
    let key = vec!["overlay".to_string()];
    let merged = overlay_with(skin_overlay, out.values.get(&key));
    out.values.insert(key, merged);
    out
}

/// 值裡的系統色換成實際顏色（字串、表格、清單都往下找）；`system` 回 None 的照原樣（之後照「不合格式」處理）。
pub fn resolve_colors(v: &Value, system: &dyn Fn(&str) -> Option<String>) -> Value {
    match v {
        Value::Str(s) if s.starts_with("system:") => {
            system(s).map_or_else(|| v.clone(), Value::Str)
        }
        Value::Table(t) => Value::Table(
            t.iter()
                .map(|(k, x)| (k.clone(), resolve_colors(x, system)))
                .collect(),
        ),
        Value::List(l) => Value::List(l.iter().map(|x| resolve_colors(x, system)).collect()),
        _ => v.clone(),
    }
}

/// [`layer_with`]＋系統色換成實際顏色（`[overlay]` 底下全部）。
pub fn layer_with_colors(
    layer: Option<&Layer>,
    skin_overlay: &Value,
    system: &dyn Fn(&str) -> Option<String>,
) -> Layer {
    let mut out = layer_with(layer, skin_overlay);
    let key = vec!["overlay".to_string()];
    if let Some(v) = out.values.get(&key) {
        let r = resolve_colors(v, system);
        out.values.insert(key, r);
    }
    out
}

#[cfg(test)]
mod tests {
    //! 照搬 `apps/tests/test_skins.py` 的 `test_layering_merges_key_by_key`。
    use super::*;

    fn j(s: &str) -> Value {
        from_json(&serde_json::from_str(s).expect("JSON"))
    }

    fn get<'a>(v: &'a Value, path: &[&str]) -> Option<&'a Value> {
        let mut cur = v;
        for p in path {
            let Value::Table(t) = cur else {
                return None;
            };
            cur = t.get(*p)?;
        }
        Some(cur)
    }

    #[test]
    fn layering_merges_key_by_key() {
        let skin = j(r##"{
            "fonts": {"main": {"size": 60, "weight": 700}, "ruby": {"color": "#112233"}},
            "sweep_colors": {"unsung": "#000000", "sung": "#ffffff"},
            "script_font_map": {"ja": ["A", "B"], "ko": ["K"]},
            "layout": {"anchor": "top", "margin": 10}
        }"##);
        let mine = j(r##"{
            "fonts": {"main": {"size": 30}},
            "sweep_colors": {"sung": "#ff0000"},
            "script_font_map": {"ja": ["Mine"]},
            "layout": {"margin": 99},
            "offset_ms": 50
        }"##);
        let got = overlay_with(&skin, Some(&mine));
        assert_eq!(
            get(&got, &["fonts"]),
            Some(&j(
                r##"{"main": {"size": 30, "weight": 700}, "ruby": {"color": "#112233"}}"##
            ))
        );
        assert_eq!(
            get(&got, &["sweep_colors"]),
            Some(&j(r##"{"unsung": "#000000", "sung": "#ff0000"}"##))
        );
        // 字型表以一種文字為單位整串取代
        assert_eq!(
            get(&got, &["script_font_map"]),
            Some(&j(r#"{"ja": ["Mine"], "ko": ["K"]}"#))
        );
        assert_eq!(
            get(&got, &["layout"]),
            Some(&j(r#"{"anchor": "top", "margin": 99}"#))
        );
        // 演唱者的合唱色與色盤、伴唱與強調的樣子：樣式包能設，你設過的那一項蓋過它
        let marks = j(
            r##"{"singer_chorus_color": "#112233", "singer_palette": ["#010203"], "part_style": "plain", "emphasis_style": "large"}"##,
        );
        let yours = j(r##"{"part_style": "dim_small"}"##);
        let mixed = overlay_with(&marks, Some(&yours));
        assert_eq!(
            mixed,
            j(
                r##"{"singer_chorus_color": "#112233", "singer_palette": ["#010203"], "part_style": "dim_small", "emphasis_style": "large"}"##
            )
        );
        // 只屬於你的鍵：樣式包不影響
        assert_eq!(get(&got, &["offset_ms"]), Some(&Value::Int(50)));
        // 你沒設的：照樣式包
        let only_skin = overlay_with(&skin, None);
        assert_eq!(
            get(&only_skin, &["layout", "anchor"]),
            Some(&Value::Str("top".into()))
        );
    }

    #[test]
    fn system_colors_are_resolved_after_layering() {
        let skin = j(
            r#"{"sweep_colors": {"unsung": "system:text", "sung": "system:highlight"}, "window_background": "system:window"}"#,
        );
        let sys = |s: &str| match s {
            "system:text" => Some("#ffffff".to_string()),
            "system:highlight" => Some("#881798".to_string()),
            _ => None,
        };
        let l = layer_with_colors(None, &skin, &sys);
        let o = l.get(&["overlay"]).expect("有 overlay");
        assert_eq!(
            get(o, &["sweep_colors", "unsung"]),
            Some(&Value::Str("#ffffff".into()))
        );
        assert_eq!(
            get(o, &["sweep_colors", "sung"]),
            Some(&Value::Str("#881798".into()))
        );
        // 不認得的照原樣
        assert_eq!(
            get(o, &["window_background"]),
            Some(&Value::Str("system:window".into()))
        );
    }

    #[test]
    fn the_skin_reaches_the_look() {
        let skin =
            j(r##"{"sweep_colors": {"unsung": "#102030", "sung": "#405060"}, "align": "left"}"##);
        let l = layer_with(None, &skin);
        let look = crate::look::look(l.get(&["overlay"]));
        assert_eq!(
            (look.unsung.as_str(), look.sung.as_str()),
            ("#102030", "#405060")
        );
        assert_eq!(look.align, crate::look::Align::Left);
    }
}
