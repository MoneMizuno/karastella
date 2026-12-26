//! 讀專案檔的 `lyric` 用寬鬆解析（ir-reference §11、§12 IR-8）。看得懂的欄位以 `ir.schema.json` 為準（IR 只有一個
//! 權威來源）：
//!
//! - 看不懂的欄位（schema 的 `additionalProperties: false` 之外的）：拿下來記在旁表（[`Unknowns`]），鍵是它所屬的
//!   物件——有 id 的物件用 id（搬到別的軌也跟得上），其他用從最近的有 id 的物件算起的路徑。給 `project.unknown_field`。
//! - 看不懂的列舉值、型別錯誤：選填欄位丟掉那個欄位，必要欄位丟掉整個物件；超出範圍照 schema 的範圍夾住。都給
//!   `struct.invalid_value`（`problem`＝`enum`／`type`／`range`）。
//! - schema 的條件規則（allOf／if-then）屬於 §6.1 的結構規則，解完之後另外檢查。
//! - 存回時（[`Unknowns::merge_into`]）：物件自己的欄位（不含子物件）和讀入時一樣，就把看不懂的欄位放回去；
//!   改過的丟掉，存檔前列出（[`Unknowns::would_drop`]）。

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde_json::{Map, Value};

use crate::diag::{Diagnostic, Severity};

fn schema() -> &'static Value {
    static S: OnceLock<Value> = OnceLock::new();
    S.get_or_init(|| {
        serde_json::from_str(include_str!("../../../../docs/spec/ir.schema.json"))
            .unwrap_or(Value::Null)
    })
}

fn resolve(node: &Value) -> &Value {
    let mut n = node;
    for _ in 0..16 {
        match n.get("$ref").and_then(Value::as_str) {
            Some(r) => {
                let name = r.trim_start_matches("#/$defs/");
                match schema().get("$defs").and_then(|d| d.get(name)) {
                    Some(t) => n = t,
                    None => return n,
                }
            }
            None => return n,
        }
    }
    n
}

/// 一個物件上看不懂的欄位，與讀入時這個物件自己的欄位（判斷有沒有改過用）。
type Aside = (Map<String, Value>, Map<String, Value>);

/// 看不懂的欄位的旁表。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Unknowns {
    /// 物件的鍵 → 那個物件的 [`Aside`]
    by_object: BTreeMap<String, Aside>,
}

/// 物件自己的欄位：不含子物件與物件陣列（它們各自有鍵）。
fn own(obj: &Map<String, Value>) -> Map<String, Value> {
    obj.iter()
        .filter(|(_, v)| match v {
            Value::Object(_) => false,
            Value::Array(a) => !a.iter().any(Value::is_object),
            _ => true,
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

fn child_key(parent: &str, seg: &str, value: &Value) -> String {
    match value.get("id").and_then(Value::as_u64) {
        Some(id) => format!("#{id}"),
        None => format!("{parent}/{seg}"),
    }
}

/// 解碼的結果。
pub struct Decoded {
    /// 清掉看不懂與不合規的東西之後的 `lyric`；根本不是物件時 None
    pub value: Option<Value>,
    pub unknowns: Unknowns,
    pub diagnostics: Vec<Diagnostic>,
}

/// 照 schema 清 `lyric`。
pub fn decode(lyric: Value) -> Decoded {
    let mut w = Walker {
        unknowns: Unknowns::default(),
        diagnostics: Vec::new(),
    };
    let value = w.walk(lyric, schema(), "", "");
    Decoded {
        value,
        unknowns: w.unknowns,
        diagnostics: w.diagnostics,
    }
}

struct Walker {
    unknowns: Unknowns,
    diagnostics: Vec<Diagnostic>,
}

fn type_ok(t: &str, v: &Value) -> bool {
    match t {
        "object" => v.is_object(),
        "array" => v.is_array(),
        "string" => v.is_string(),
        "boolean" => v.is_boolean(),
        "integer" => v.is_i64() || v.is_u64(),
        "number" => v.is_number(),
        "null" => v.is_null(),
        _ => true,
    }
}

impl Walker {
    fn invalid(&mut self, problem: &str, pointer: &str) {
        self.diagnostics.push(
            Diagnostic::new(
                Severity::Error,
                "struct.invalid_value",
                format!("{problem} problem at {pointer}"),
            )
            .arg("problem", problem)
            .arg("pointer", pointer),
        );
    }

    /// 回傳清過的值；整個值不合規時 None（由呼叫端決定丟欄位或丟物件）。
    /// `key` 是所屬物件的旁表鍵，`pointer` 是讀入時的 JSON 指標（給診斷）。
    fn walk(&mut self, v: Value, node: &Value, key: &str, pointer: &str) -> Option<Value> {
        let s = resolve(node);
        if let Some(e) = s.get("enum").and_then(Value::as_array)
            && !e.contains(&v)
        {
            self.invalid("enum", pointer);
            return None;
        }
        if let Some(c) = s.get("const")
            && c != &v
        {
            self.invalid("enum", pointer);
            return None;
        }
        let types: Vec<&str> = match s.get("type") {
            Some(Value::String(t)) => vec![t.as_str()],
            Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        if !types.is_empty() && !types.iter().any(|t| type_ok(t, &v)) {
            self.invalid("type", pointer);
            return None;
        }
        match v {
            Value::Object(obj) => Some(self.walk_object(obj, s, key, pointer)?),
            Value::Array(items) => {
                let item_schema = s.get("items").cloned().unwrap_or(Value::Bool(true));
                let mut out = Vec::with_capacity(items.len());
                for (i, item) in items.into_iter().enumerate() {
                    let k = child_key(key, &i.to_string(), &item);
                    let p = format!("{pointer}/{i}");
                    if let Some(x) = self.walk(item, &item_schema, &k, &p) {
                        out.push(x);
                    }
                }
                Some(Value::Array(out))
            }
            Value::Number(n) => {
                let (min, max) = (
                    s.get("minimum").and_then(Value::as_f64),
                    s.get("maximum").and_then(Value::as_f64),
                );
                let x = n.as_f64().unwrap_or(0.0);
                let clamped = match (min, max) {
                    (Some(lo), _) if x < lo => Some(lo),
                    (_, Some(hi)) if x > hi => Some(hi),
                    _ => None,
                };
                match clamped {
                    Some(c) => {
                        self.invalid("range", pointer);
                        Some(if types.contains(&"integer") {
                            Value::from(c as i64)
                        } else {
                            serde_json::Number::from_f64(c).map_or(Value::Null, Value::Number)
                        })
                    }
                    None => Some(Value::Number(n)),
                }
            }
            Value::String(t) => {
                if s.get("minLength")
                    .and_then(Value::as_u64)
                    .is_some_and(|m| (t.chars().count() as u64) < m)
                {
                    self.invalid("type", pointer);
                    return None;
                }
                Some(Value::String(t))
            }
            other => Some(other),
        }
    }

    fn walk_object(
        &mut self,
        obj: Map<String, Value>,
        s: &Value,
        key: &str,
        pointer: &str,
    ) -> Option<Value> {
        let props = s.get("properties").and_then(Value::as_object);
        let required: Vec<&str> = s
            .get("required")
            .and_then(Value::as_array)
            .map(|r| r.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let additional = s.get("additionalProperties");
        let mut kept = Map::new();
        let mut unknown = Map::new();
        for (k, v) in obj {
            let p = format!("{pointer}/{}", k.replace('~', "~0").replace('/', "~1"));
            let sub = props.and_then(|ps| ps.get(&k));
            let child = |value: &Value| child_key(key, &k, value);
            match (sub, additional) {
                (Some(sub), _) => {
                    let ck = child(&v);
                    match self.walk(v, sub, &ck, &p) {
                        Some(x) => {
                            kept.insert(k, x);
                        }
                        None if required.contains(&k.as_str()) => return None,
                        None => {}
                    }
                }
                (None, Some(Value::Bool(false))) => {
                    self.diagnostics.push(
                        Diagnostic::new(
                            Severity::Info,
                            "project.unknown_field",
                            format!("unknown field {p}; kept as is"),
                        )
                        .arg("pointer", p.as_str()),
                    );
                    unknown.insert(k, v);
                }
                (None, Some(extra)) if extra.is_object() => {
                    let ck = child(&v);
                    if let Some(x) = self.walk(v, extra, &ck, &p) {
                        kept.insert(k, x);
                    }
                }
                (None, _) => {
                    kept.insert(k, v);
                }
            }
        }
        if required.iter().any(|r| !kept.contains_key(*r)) {
            self.invalid("type", pointer);
            return None;
        }
        if !unknown.is_empty() {
            self.unknowns
                .by_object
                .insert(key.to_string(), (unknown, own(&kept)));
        }
        Some(Value::Object(kept))
    }
}

impl Unknowns {
    pub fn is_empty(&self) -> bool {
        self.by_object.is_empty()
    }

    /// 走過 `v`（目前文件寫成的 JSON），每個物件（先子後父）交給 `f`，帶著它的鍵。
    fn visit(&self, v: &mut Value, key: &str, f: &mut dyn FnMut(&str, &mut Map<String, Value>)) {
        match v {
            Value::Object(obj) => {
                for (name, child) in obj.iter_mut() {
                    let ck = child_key(key, name, child);
                    self.visit(child, &ck, f);
                }
                f(key, obj);
            }
            Value::Array(items) => {
                for (i, item) in items.iter_mut().enumerate() {
                    let ck = child_key(key, &i.to_string(), item);
                    self.visit(item, &ck, f);
                }
            }
            _ => {}
        }
    }

    /// 存回：自己的欄位沒改的物件，把看不懂的欄位放回去；回傳丟掉的（鍵, 欄位名稱）。
    pub fn merge_into(&self, current: &mut Value) -> Vec<(String, Vec<String>)> {
        let mut found: BTreeMap<String, bool> = BTreeMap::new();
        let mut dropped = Vec::new();
        let mut put = |key: &str, obj: &mut Map<String, Value>| {
            if let Some((unknown, before)) = self.by_object.get(key) {
                let same = own(obj) == *before;
                found.insert(key.to_string(), same);
                if same {
                    for (k, v) in unknown {
                        obj.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                }
            }
        };
        self.visit(current, "", &mut put);
        for (key, (unknown, _)) in &self.by_object {
            if found.get(key) != Some(&true) {
                dropped.push((key.clone(), unknown.keys().cloned().collect()));
            }
        }
        dropped
    }

    /// 存檔前列出這次會丟的（鍵, 欄位名稱）；不改 `current`。
    pub fn would_drop(&self, current: &Value) -> Vec<(String, Vec<String>)> {
        let mut copy = current.clone();
        self.merge_into(&mut copy)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    fn lyric() -> Value {
        json!({
            "ir_version": 1,
            "meta": {"title": "t", "future_meta": 1},
            "tracks": [{
                "id": 1, "role": "main",
                "lines": [
                    {"id": 2, "start": 1000, "glow": true,
                     "words": [{"id": 3, "text": "a", "shade": "x"}]},
                    {"id": 4, "kind": "chorus_line", "words": [{"id": 5, "text": "b"}]},
                    {"id": 6, "reading_timing": "sideways", "start": 400000000,
                     "words": [{"id": 7, "text": "c"}]}
                ]
            }],
            "next_id": 8
        })
    }

    #[test]
    fn unknown_fields_are_kept_aside_and_bad_values_cleaned() {
        let d = decode(lyric());
        let v = d.value.unwrap();
        // 看不懂的欄位拿下來
        assert!(v["meta"].get("future_meta").is_none());
        assert!(v["tracks"][0]["lines"][0].get("glow").is_none());
        // 選填欄位的列舉看不懂：丟欄位；範圍外：夾住
        let l = &v["tracks"][0]["lines"];
        assert!(l[2].get("reading_timing").is_none());
        assert_eq!(l[2]["start"], json!(359_999_999));
        // 解得開
        assert!(serde_json::from_value::<crate::ir::Document>(v.clone()).is_ok());
        let codes: Vec<&str> = d.diagnostics.iter().map(|x| x.code.as_str()).collect();
        assert_eq!(
            codes
                .iter()
                .filter(|c| **c == "project.unknown_field")
                .count(),
            3
        );
        assert!(codes.contains(&"struct.invalid_value"));
        assert_eq!(d.unknowns.by_object.len(), 3);
    }

    #[test]
    fn merge_back_only_into_unchanged_objects() {
        let d = decode(lyric());
        let mut v = d.value.unwrap();
        // 改第一行自己的欄位（開始時間）：那一行的 glow 丟掉；單位沒改，shade 放回
        v["tracks"][0]["lines"][0]["start"] = json!(1500);
        assert_eq!(
            d.unknowns.would_drop(&v),
            vec![("#2".to_string(), vec!["glow".to_string()])]
        );
        let dropped = d.unknowns.merge_into(&mut v);
        assert_eq!(dropped.len(), 1);
        assert_eq!(v["meta"]["future_meta"], json!(1));
        assert_eq!(v["tracks"][0]["lines"][0]["words"][0]["shade"], json!("x"));
        assert!(v["tracks"][0]["lines"][0].get("glow").is_none());
    }

    #[test]
    fn moved_objects_keep_their_unknowns() {
        let d = decode(lyric());
        let mut v = d.value.unwrap();
        // 單位 3 搬到別的行：照 id 找得到，照樣放回
        let w = v["tracks"][0]["lines"][0]["words"][0].take();
        v["tracks"][0]["lines"][0]["words"] = json!([{"id": 9, "text": "z"}]);
        v["tracks"][0]["lines"][1]["words"]
            .as_array_mut()
            .unwrap()
            .push(w);
        let dropped = d.unknowns.merge_into(&mut v);
        assert!(dropped.is_empty(), "{dropped:?}");
        assert_eq!(v["tracks"][0]["lines"][1]["words"][1]["shade"], json!("x"));
    }
}
