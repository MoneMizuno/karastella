//! `docs/spec/project.schema.json`：本程式寫出的 project.json 都要通過；不合規的會被擋下。
//! IR 的部分照 `ir.schema.json`（以 $id 嵌進來解析）。樣本是合成的格式與辨識樣本。
#![allow(clippy::unwrap_used, clippy::disallowed_methods)]

use std::path::{Path, PathBuf};

use karastella_core::edit::open::{OpenRequest, open_lyrics};
use karastella_core::edit::session::Session;
use karastella_core::plugins::host::{Host, NoCalls};
use karastella_core::project::{Limits, container};
use karastella_core::settings::Settings;
use serde_json::Value;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn validator() -> jsonschema::Validator {
    let read = |p: &str| -> Value {
        serde_json::from_str(&std::fs::read_to_string(root().join(p)).unwrap()).unwrap()
    };
    let mut schema = read("docs/spec/project.schema.json");
    // ir.schema.json 有自己的 $id（urn:kotonoha:ir:1）：嵌成內含的資源，lyric 的 $ref 就解析得到
    schema["$defs"] = serde_json::json!({ "ir": read("docs/spec/ir.schema.json") });
    jsonschema::validator_for(&schema).unwrap()
}

fn project_json_of(file: &Path) -> Value {
    let bytes = std::fs::read(file).unwrap();
    let calls = NoCalls;
    let host = Host::new(std::iter::empty(), &calls);
    let ext = file
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let opened = open_lyrics(
        &host,
        &Settings::default(),
        &OpenRequest {
            bytes: bytes.clone(),
            ext,
            ..OpenRequest::default()
        },
    )
    .unwrap();
    let s = Session::from_opened(opened, bytes);
    let c = container::read(&s.project_bytes().unwrap(), &Limits::default()).unwrap();
    serde_json::from_slice(&c.project_json).unwrap()
}

fn samples() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for dir in [
        "tests/fixtures/recognize/a2",
        "tests/fixtures/recognize/simple",
        "tests/fixtures/recognize/srt",
        "tests/fixtures/recognize/vtt",
        "tests/fixtures/recognize/ass",
    ] {
        for e in std::fs::read_dir(root().join(dir)).unwrap() {
            let p = e.unwrap().path();
            let ext = p
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            if ["lrc", "srt", "vtt", "ass"].contains(&ext.as_str()) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

#[test]
fn written_projects_follow_the_schema() {
    let v = validator();
    let files = samples();
    assert!(files.len() > 20, "樣本太少：{}", files.len());
    for f in files {
        let json = project_json_of(&f);
        let errors: Vec<String> = v.iter_errors(&json).map(|e| e.to_string()).collect();
        assert!(
            errors.is_empty(),
            "{}: {errors:?}",
            f.file_name().unwrap().to_string_lossy()
        );
    }
}

#[test]
fn schema_rejects_what_it_should() {
    let v = validator();
    let f = samples().into_iter().next().unwrap();
    let good = project_json_of(&f);
    assert!(v.is_valid(&good));
    let bad = |edit: &dyn Fn(&mut Value)| {
        let mut x = good.clone();
        edit(&mut x);
        v.is_valid(&x)
    };
    assert!(!bad(&|x| x["format"] = "other".into()));
    assert!(!bad(&|x| x["reading"]["display"] = "sideways".into()));
    assert!(!bad(
        &|x| x["work"]["view"] = serde_json::json!({"hidden": [0]})
    ));
    assert!(!bad(&|x| x["lyric"]["tracks"] = "nope".into()));
    assert!(!bad(&|x| {
        x.as_object_mut().unwrap().remove("lyric");
    }));
    // 看不懂的頂層鍵：允許（較新版本的要原樣保留）
    assert!(bad(&|x| x["from_the_future"] = serde_json::json!({"a": 1})));
}

/// 這個專案上次匯出的選擇（`work.last_export`；design/dialogs §3.1）：
/// 存成專案再讀回來不變、不算未存變更，寫出的 project.json 通過 schema；不是物件時讀回當作沒有。
#[test]
fn last_export_survives_the_project() {
    use karastella_core::edit::open::open_project;

    let f = samples().into_iter().next().unwrap();
    let bytes = std::fs::read(&f).unwrap();
    let calls = NoCalls;
    let host = Host::new(std::iter::empty(), &calls);
    let ext = f
        .extension()
        .unwrap()
        .to_string_lossy()
        .to_ascii_lowercase();
    let opened = open_lyrics(
        &host,
        &Settings::default(),
        &OpenRequest {
            bytes: bytes.clone(),
            ext,
            ..OpenRequest::default()
        },
    )
    .unwrap();
    let mut s = Session::from_opened(opened, bytes);
    assert!(s.last_export().is_none());
    let choice = serde_json::json!({"format": "srt", "options": {"newline": "crlf", "reading": "dual_line"}});
    s.set_last_export(Some(choice.clone()));
    let saved = s.project_bytes().unwrap();
    let c = container::read(&saved, &Limits::default()).unwrap();
    let json: Value = serde_json::from_slice(&c.project_json).unwrap();
    assert_eq!(json["work"]["last_export"], choice);
    assert!(validator().is_valid(&json));
    let back = Session::from_project(open_project(&host, &Settings::default(), &saved).unwrap());
    assert_eq!(back.last_export(), Some(&choice));
    assert!(!back.dirty());
    let mut bad = json.clone();
    bad["work"]["last_export"] = "nope".into();
    assert!(!validator().is_valid(&bad));
}
