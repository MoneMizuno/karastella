//! 交給外掛的輸入（`docs/spec/extension-and-abi.md` §2.4）：`read_input` 的 JSON。

use std::collections::BTreeMap;

use serde_json::{Map, Value as Json, json};

use crate::encoding::{Decision, Method};

/// 外掛選項的值（描述檔宣告的型別）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OptValue {
    Bool(bool),
    Int(i64),
    Str(String),
}

fn method_name(m: Method) -> &'static str {
    match m {
        Method::Specified => "specified",
        Method::Remembered => "remembered",
        Method::Bom => "bom",
        Method::Container => "container",
        Method::Format => "format",
        Method::Detected => "detected",
        Method::Fallback => "fallback",
    }
}

fn options_json(opts: &BTreeMap<String, OptValue>) -> Json {
    let mut m = Map::new();
    for (k, v) in opts {
        let v = match v {
            OptValue::Bool(b) => Json::Bool(*b),
            OptValue::Int(i) => Json::from(*i),
            OptValue::Str(s) => Json::String(s.clone()),
        };
        m.insert(k.clone(), v);
    }
    Json::Object(m)
}

/// 組 `read_input`（ir.schema.json 的 `read_input`）：本程式的編碼決定、語言提示、
/// 演唱者分隔符，與這個格式的讀選項（已補齊預設值；沒有選項時是空物件）。
pub fn read_input(
    decision: &Decision,
    lang_hint: Option<&str>,
    artist_separators: &[String],
    plugin: &BTreeMap<String, OptValue>,
) -> String {
    let mut encoding = json!({
        "label": decision.label(),
        "method": method_name(decision.method),
        "bom_len": decision.bom_len,
    });
    if let (Some(level), Json::Object(m)) = (decision.level, &mut encoding) {
        m.insert("level".into(), Json::String(level.name().into()));
    }
    let mut host = json!({
        "encoding": encoding,
        "artist_separators": artist_separators,
    });
    if let (Some(lang), Json::Object(m)) = (lang_hint, &mut host) {
        m.insert("lang_hint".into(), Json::String(lang.into()));
    }
    json!({ "host": host, "plugin": options_json(plugin) }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoding::{Options, decide};

    #[test]
    fn read_input_shape() {
        let d = decide(b"\xEF\xBB\xBFabc", Options::default());
        let opts = BTreeMap::from([("unit".to_string(), OptValue::Str("ms".into()))]);
        let s = read_input(&d, Some("ja"), &["、".to_string()], &opts);
        assert_eq!(
            s,
            r#"{"host":{"artist_separators":["、"],"encoding":{"bom_len":3,"label":"utf-8","method":"bom"},"lang_hint":"ja"},"plugin":{"unit":"ms"}}"#
        );
        let empty = read_input(&d, None, &[], &BTreeMap::new());
        assert!(empty.ends_with(r#""plugin":{}}"#), "{empty}");
    }
}
