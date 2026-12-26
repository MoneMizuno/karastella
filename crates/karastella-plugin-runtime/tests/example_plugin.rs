//! 範例外掛（examples/plugin-rust、examples/plugin-c，都編成 Wasm）走完整條路線：
//! 載入（沒有任何匯入）→ 偵測 → 讀 → 核心驗收 → 寫。
//! 範例外掛由 `cargo xtask check` 先建置；單獨跑這個測試前要先建置一次（見下面的訊息）。
#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use karastella_core::encoding::{Options, decide};
use karastella_core::formats::read::Limits as ReadLimits;
use karastella_core::plugins::input::read_input;
use karastella_core::plugins::output::{Context, accept_read_output};
use karastella_plugin_runtime::{Limits, Runtime};

fn wasm(rel: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/examples")
        .join(rel);
    std::fs::read(&path).unwrap_or_else(|_| {
        panic!(
            "找不到 {}；先執行 cargo xtask examples（建置範例外掛；cargo xtask check 也會做）",
            path.display()
        )
    })
}

const RUST: &str = "wasm32-unknown-unknown/release/karastella_example_plugin.wasm";
const C: &str = "c/karastella_example_plugin_c.wasm";

/// 兩行合格、一行不合；第二行有引號、反斜線、中文、emoji 與一個控制字元。
const SAMPLE: &[u8] = b"#EXL\r\n00:01.00|alpha\nnot a line\n00:02.50|say \"hi\" \\ \xE6\xAD\x8C \xF0\x9F\x98\x80 \x01\n";

fn round_trip(rel: &str) {
    let rt = Runtime::new(Limits::default()).unwrap();
    let plugin = rt.load(&wasm(rel)).expect("範例外掛沒有匯入，應該載得進來");

    assert_eq!(rt.sniff(&plugin, "example", SAMPLE, "exl"), Ok(950));
    assert_eq!(rt.sniff(&plugin, "example", b"[00:01.00]x", "lrc"), Ok(0));

    let decision = decide(SAMPLE, Options::default());
    let opts = BTreeMap::new();
    let input = read_input(&decision, None, &[], &BTreeMap::new());
    let json = rt.read(&plugin, "example", SAMPLE, &input).unwrap();

    let limits = ReadLimits::default();
    let ctx = Context {
        format_id: "ext:example-format:example",
        source_bytes: SAMPLE,
        file_name: Some("song.exl"),
        read_options: &opts,
        limits: &limits,
    };
    let accepted = accept_read_output(&json, &ctx).expect("範例外掛的輸出應該合規");
    let doc = &accepted.document;
    let texts: Vec<&str> = doc.tracks[0]
        .lines
        .iter()
        .map(|l| l.words[0].text.as_str())
        .collect();
    assert_eq!(texts, vec!["alpha", "say \"hi\" \\ 歌 😀 \u{1}"], "{rel}");
    let starts: Vec<u32> = doc.tracks[0]
        .lines
        .iter()
        .map(|l| l.start.unwrap().get())
        .collect();
    assert_eq!(starts, vec![1000, 2500]);
    assert_eq!(
        doc.source.as_ref().unwrap().format,
        "ext:example-format:example"
    );
    assert_eq!(accepted.diagnostics.len(), 1);
    assert_eq!(accepted.diagnostics[0].code, "ext.bad_line");

    // 寫回：write_input＝{ document, host, plugin }
    let write_input = serde_json::json!({
        "document": serde_json::to_value(doc).unwrap(),
        "host": {
            "reading_output": "ruby", "reading_bracket": false, "dual_fold": true,
            "translation": "inline", "simultaneous": "insert", "singer_prefix": "keep",
            "emphasis_bold": false, "offset": "keep_tag", "last_word_cap_ms": 5000
        },
        "plugin": {}
    })
    .to_string();
    let out = rt.write(&plugin, "example", &write_input).unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(
        v["files"][0]["text"], "#EXL\n00:01.00|alpha\n00:02.50|say \"hi\" \\ 歌 😀 \u{1}\n",
        "{rel}"
    );
    // 寫不出來的輸入：外掛自己回錯誤，主程式照常
    assert!(rt.write(&plugin, "example", "{not json").is_err());
}

#[test]
fn rust_example_plugin() {
    round_trip(RUST);
}

#[test]
fn c_example_plugin() {
    round_trip(C);
}

#[test]
fn c_plugin_keeps_its_output_valid_utf8() {
    let rt = Runtime::new(Limits::default()).unwrap();
    let plugin = rt.load(&wasm(C)).unwrap();
    // 不合法的 UTF-8 換成 U+FFFD，輸出仍是合法的 JSON
    let bad = b"#EXL\n00:01.00|a\xFFb\xC0\n";
    let json = rt.read(&plugin, "example", bad, "{}").unwrap();
    let v: serde_json::Value = serde_json::from_slice(&json).unwrap();
    assert_eq!(
        v["document"]["tracks"][0]["lines"][0]["words"][0]["text"],
        "a\u{FFFD}b\u{FFFD}"
    );
}
