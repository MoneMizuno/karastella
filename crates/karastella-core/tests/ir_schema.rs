//! `docs/spec/ir.schema.json` 的正反測試（ir-reference §11）：樣本的 IR 期望檔都要通過；不合規的每一種都要被擋下。
//! 樣本是合成的格式與辨識樣本。
#![allow(clippy::unwrap_used, clippy::disallowed_methods)]

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn load(p: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn validator() -> jsonschema::Validator {
    jsonschema::validator_for(&load(&root().join("docs/spec/ir.schema.json"))).unwrap()
}

/// `tests/fixtures/<種類>/<格式>/*.ir.json`
fn samples() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for kind in ["formats", "recognize"] {
        for dir in std::fs::read_dir(root().join("tests/fixtures").join(kind)).unwrap() {
            let dir = dir.unwrap().path();
            if !dir.is_dir() {
                continue;
            }
            for f in std::fs::read_dir(dir).unwrap() {
                let f = f.unwrap().path();
                if f.to_string_lossy().ends_with(".ir.json") {
                    out.push(f);
                }
            }
        }
    }
    out.sort();
    out
}

#[test]
fn every_expected_document_follows_the_schema() {
    let v = validator();
    let files = samples();
    assert!(files.len() > 200, "樣本少了：{}", files.len());
    for f in files {
        let doc = load(&f);
        let errors: Vec<String> = v
            .iter_errors(&doc)
            .map(|e| format!("{}：{e}", e.instance_path()))
            .collect();
        assert!(errors.is_empty(), "{}\n{}", f.display(), errors.join("\n"));
    }
}

#[test]
fn documents_that_break_a_rule_are_rejected() {
    let v = validator();
    let good = json!({
        "ir_version": 1,
        "meta": {},
        "singers": [{ "id": 5, "name": "甲" }],
        "tracks": [{
            "id": 1,
            "role": "main",
            "lines": [{
                "id": 2,
                "kind": "lyric",
                "start": 1000,
                "words": [{
                    "id": 3,
                    "text": "歌",
                    "start": 1000,
                    "readings": [{ "text": "うた", "segments": [{ "text": "うた" }] }]
                }]
            }]
        }],
        "next_id": 6
    });
    let errors: Vec<String> = v.iter_errors(&good).map(|e| e.to_string()).collect();
    assert!(errors.is_empty(), "基準要先合規：{errors:?}");

    // （說明，要改的位置，換成的值；None＝拿掉那個鍵）
    let cases: [(&str, &str, Option<Value>); 16] = [
        ("看不懂的版本", "/ir_version", Some(json!(2))),
        ("沒有曲目資訊", "/meta", None),
        ("沒有 next_id", "/next_id", None),
        ("沒有軌", "/tracks", Some(json!([]))),
        ("沒有主軌", "/tracks/0/role", Some(json!("translation"))),
        ("軌的角色不在清單", "/tracks/0/role", Some(json!("other"))),
        ("識別碼是 0", "/tracks/0/lines/0/id", Some(json!(0))),
        (
            "行的種類不在清單",
            "/tracks/0/lines/0/kind",
            Some(json!("other")),
        ),
        ("時間是負值", "/tracks/0/lines/0/start", Some(json!(-1))),
        (
            "時間超過上限",
            "/tracks/0/lines/0/start",
            Some(json!(360_000_000)),
        ),
        ("時間不是整數", "/tracks/0/lines/0/start", Some(json!(1.5))),
        ("時間是字串", "/tracks/0/lines/0/start", Some(json!("1000"))),
        ("單位沒有文字", "/tracks/0/lines/0/words/0/text", None),
        (
            "單位多了看不懂的鍵",
            "/tracks/0/lines/0/words/0/unknown",
            Some(json!(1)),
        ),
        (
            "讀音沒有內容",
            "/tracks/0/lines/0/words/0/readings/0/text",
            None,
        ),
        ("演唱者沒有名稱", "/singers/0/name", None),
    ];
    for (what, at, value) in cases {
        let mut doc = good.clone();
        let (parent, key) = at.rsplit_once('/').unwrap();
        let o = doc
            .pointer_mut(parent)
            .and_then(Value::as_object_mut)
            .unwrap();
        match value {
            Some(x) => o.insert(key.into(), x),
            None => o.remove(key),
        };
        assert!(!v.is_valid(&doc), "{what}：應該被擋下");
    }
}
