//! IR 的 JSON 與結構規則（ir-reference §6.1、§11）。樣本是自造的文字，不是歌詞。

use std::path::PathBuf;

use karastella_core::ir::Document;
use karastella_core::validate::check_structure;
use serde_json::{Value, json};

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/ir")
        .join(name);
    #[allow(clippy::disallowed_methods)] // 測試讀倉庫裡的樣本，不經產品的沙箱
    let text = std::fs::read_to_string(&path).expect("讀樣本");
    text
}

fn codes(doc: &Document) -> Vec<String> {
    check_structure(doc).into_iter().map(|d| d.code).collect()
}

fn has(doc: &Document, code: &str) -> bool {
    codes(doc).iter().any(|c| c == code)
}

/// 最小的合法文件，再用 JSON 改。
fn base_json() -> Value {
    json!({
        "ir_version": 1,
        "meta": {},
        "singers": [ { "id": 1, "name": "甲" } ],
        "tracks": [
            { "id": 2, "role": "main", "lines": [
                { "id": 3, "start": 1000, "singers": [1], "words": [
                    { "id": 4, "text": "漢字", "start": 1000 },
                    { "id": 5, "text": "明日", "start": 1500 }
                ] }
            ] },
            { "id": 6, "role": "translation", "lines": [
                { "id": 7, "pair": 3, "words": [ { "id": 8, "text": "例" } ] }
            ] }
        ],
        "next_id": 9
    })
}

fn doc(v: Value) -> Document {
    serde_json::from_value(v).expect("JSON 形狀正確")
}

fn words0(v: &mut Value) -> &mut Value {
    &mut v["tracks"][0]["lines"][0]["words"]
}

#[test]
fn appendix_d_parses_validates_and_round_trips() {
    let text = fixture("appendix-d.json");
    let d = Document::from_json(&text).expect("附錄 D 通過嚴格解析");
    assert!(check_structure(&d).is_empty(), "{:?}", check_structure(&d));
    let out = d.to_json().expect("寫成 JSON");
    let again = Document::from_json(&out).expect("重新解析");
    assert_eq!(d, again);
    // 預設值不寫出（§11）：附錄 D 明寫的 "kind": "person" 寫回時省略
    assert!(!out.contains("\"kind\""));
}

#[test]
fn base_document_is_clean() {
    assert!(codes(&doc(base_json())).is_empty());
}

#[test]
fn strict_parse_rejects_unknown_fields_and_ranges() {
    let mut v = base_json();
    v["surprise"] = json!(true);
    assert!(serde_json::from_value::<Document>(v).is_err());
    let mut v = base_json();
    v["tracks"][0]["lines"][0]["start"] = json!(360_000_000);
    assert!(
        serde_json::from_value::<Document>(v).is_err(),
        "Ms 上限是 359,999,999"
    );
    let mut v = base_json();
    v["next_id"] = json!(0);
    assert!(serde_json::from_value::<Document>(v).is_err(), "Id 從 1 起");
}

#[test]
fn duplicate_ids_and_next_id() {
    let mut v = base_json();
    words0(&mut v)[1]["id"] = json!(4);
    assert!(has(&doc(v), "struct.duplicate_id"));
    let mut v = base_json();
    v["next_id"] = json!(8);
    assert!(has(&doc(v), "struct.duplicate_id"));
}

#[test]
fn exactly_one_main_track() {
    let mut v = base_json();
    v["tracks"][1]["role"] = json!("main");
    if let Some(o) = v["tracks"][1]["lines"][0].as_object_mut() {
        o.remove("pair");
    }
    assert!(has(&doc(v), "struct.main_track"));
}

#[test]
fn dangling_references() {
    let mut v = base_json();
    v["tracks"][1]["lines"][0]["pair"] = json!(99);
    assert!(has(&doc(v), "struct.dangling_ref"), "pair 指到不存在的行");

    let mut v = base_json();
    v["tracks"][0]["lines"][0]["singers"] = json!([42]);
    assert!(has(&doc(v), "struct.dangling_ref"), "演唱者不在表裡");

    let mut v = base_json();
    if let Some(a) = v["tracks"][1]["lines"].as_array_mut() {
        a.push(json!({ "id": 9, "pair": 3 }));
    }
    v["next_id"] = json!(10);
    assert!(
        has(&doc(v), "struct.dangling_ref"),
        "同一條軌上兩行對到同一個主軌行"
    );

    let mut v = base_json();
    v["meta"]["tags"] = json!([ { "key": "ti", "value": "x", "origin": "lrc", "after_line": 77 } ]);
    assert!(
        has(&doc(v), "struct.dangling_ref"),
        "after_line 指到不存在的行"
    );
}

#[test]
fn invalid_readings() {
    let mut v = base_json();
    words0(&mut v)[0]["readings"] =
        json!([ { "text": "かんじ", "segments": [ { "text": "かん" }, { "text": "し" } ] } ]);
    assert!(
        has(&doc(v), "struct.invalid_reading"),
        "segments 相接不等於 text"
    );

    let mut v = base_json();
    words0(&mut v)[0]["readings"] = json!([ { "text": "じ", "base": { "from": 1, "to": 3 } } ]);
    assert!(has(&doc(v), "struct.invalid_reading"), "base 超出字數");

    let mut v = base_json();
    words0(&mut v)[1]["readings"] = json!([ { "text": "あした", "span": 2 } ]);
    assert!(has(&doc(v), "struct.invalid_reading"), "span 跨出行尾");

    let mut v = base_json();
    words0(&mut v)[0]["readings"] = json!([ { "text": "かんじあした", "span": 2 } ]);
    words0(&mut v)[1]["readings"] = json!([ { "text": "あした" } ]);
    assert!(
        has(&doc(v), "struct.invalid_reading"),
        "被跨到的範圍內另有讀音"
    );

    let mut v = base_json();
    words0(&mut v)[0]["readings"] = json!([
        { "text": "かん", "base": { "from": 0, "to": 2 } },
        { "text": "じ", "base": { "from": 1, "to": 2 } }
    ]);
    assert!(
        has(&doc(v), "struct.invalid_reading"),
        "同一個單位的兩份讀音重疊"
    );

    let mut v = base_json();
    words0(&mut v)[0]["readings"] = json!([ { "text": "かんじ", "segments": [
        { "text": "かん", "start": 1000 }, { "text": "じ", "start": 1200 }
    ] } ]);
    assert!(
        has(&doc(v), "struct.invalid_reading"),
        "shared 的行上第一段不存開始"
    );
}

#[test]
fn valid_readings_pass() {
    let mut v = base_json();
    words0(&mut v)[0]["readings"] = json!([
        { "text": "かん", "base": { "from": 0, "to": 1 } },
        { "text": "じ", "base": { "from": 1, "to": 2 }, "segments": [ { "text": "じ", "start": 1200 } ] }
    ]);
    assert!(codes(&doc(v)).is_empty());
}

#[test]
fn invalid_fields() {
    let mut v = base_json();
    if let Some(a) = v["tracks"][0]["lines"].as_array_mut() {
        a.push(json!({ "id": 9, "kind": "passthrough", "start": 5 }));
    }
    v["next_id"] = json!(10);
    let c = codes(&doc(v));
    assert_eq!(
        c.iter().filter(|x| *x == "struct.invalid_field").count(),
        2,
        "{c:?}"
    );

    let mut v = base_json();
    v["tracks"][0]["lines"][0]["reading_end"] = json!(2000);
    assert!(
        has(&doc(v), "struct.invalid_field"),
        "reading_end 只在 independent"
    );

    let mut v = base_json();
    v["tracks"][1]["scheme"] = json!("hepburn");
    assert!(
        has(&doc(v), "struct.invalid_field"),
        "scheme 只用在羅馬字軌"
    );
}

#[test]
fn invalid_values() {
    let mut v = base_json();
    v["tracks"][0]["lang"] = json!("j");
    v["singers"][0]["color"] = json!("red");
    v["source"] = json!({ "format": "mp3", "decimals": 4, "sha256": "ABC" });
    let c = codes(&doc(v));
    assert_eq!(
        c.iter().filter(|x| *x == "struct.invalid_value").count(),
        5,
        "{c:?}"
    );
}

/// 寫出的 JSON 留在 target/tmp，給 Schema 交叉驗證（測試只寫 target/）。
#[test]
fn serialized_output_is_kept_for_schema_check() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ir-out");
    #[allow(clippy::disallowed_methods)]
    std::fs::create_dir_all(&dir).expect("建資料夾");
    let a = Document::from_json(&fixture("appendix-d.json")).expect("附錄 D");
    let mut rich = base_json();
    words0(&mut rich)[0]["readings"] = json!([
        { "text": "かん", "base": { "from": 0, "to": 1 } },
        { "text": "じ", "base": { "from": 1, "to": 2 }, "segments": [ { "text": "じ", "start": 1200 } ] }
    ]);
    rich["tracks"][0]["lines"][0]["marks"] = json!({ "end": true });
    rich["source"] = json!({ "format": "a2", "encoding": "utf-8", "encoding_confidence": 0.8, "decimals": 2, "unedited": true });
    for (name, d) in [("appendix-d.json", a), ("rich.json", doc(rich))] {
        #[allow(clippy::disallowed_methods)]
        std::fs::write(dir.join(name), d.to_json().expect("寫成 JSON")).expect("寫檔");
    }
}
