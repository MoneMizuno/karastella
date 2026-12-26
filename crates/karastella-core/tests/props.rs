//! 屬性測試：任何輸入都不崩潰、reader 的 IR 結構正確、編碼決定可重現。
//! 輸入是隨機位元組，或合成樣本（`tests/fixtures/`，自造的文字）的異常變形（robustness-and-safety §7）。
//! 每次跑：每個屬性 256 個案例、固定種子；讀檔時間上限關掉，只看和機器無關的上限。

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use karastella_core::compare::roundtrip;
use karastella_core::encoding::{self, Options};
use karastella_core::formats::sniff::detect_with;
use karastella_core::formats::{FormatId, read_as};
use karastella_core::ir::Document;
use karastella_core::validate::check_structure;
use proptest::prelude::*;
use proptest::test_runner::{Config, FileFailurePersistence, RngSeed};

mod common;
use common::read_opts;

/// 每次：固定種子、256 個案例。夜間（或手動）設 `PROPTEST_CASES`（例：10000）時改用 proptest 的預設——
/// 案例數照環境變數、新的隨機種子。
fn config() -> Config {
    if std::env::var_os("PROPTEST_CASES").is_some() {
        return Config::default();
    }
    Config {
        cases: 256,
        rng_seed: RngSeed::Fixed(0x6b6f_746f_6e6f_6861),
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(
            "proptest-regressions/props.txt",
        ))),
        ..Config::default()
    }
}

/// 合成樣本的原檔（格式樣本與自動分軌樣本）。
fn seeds() -> &'static [Vec<u8>] {
    static SEEDS: OnceLock<Vec<Vec<u8>>> = OnceLock::new();
    SEEDS.get_or_init(|| {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures");
        let mut out = Vec::new();
        collect(&root, &mut out);
        assert!(!out.is_empty(), "找不到合成樣本");
        out
    })
}

#[allow(clippy::disallowed_methods)]
fn collect(dir: &Path, out: &mut Vec<Vec<u8>>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            collect(&p, out);
        } else if p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| matches!(e, "lrc" | "kra" | "srt" | "vtt" | "ass" | "ssa"))
            && let Ok(b) = std::fs::read(&p)
        {
            out.push(b);
        }
    }
}

/// 異常變形（robustness-and-safety §7）：夾雜隨機位元組、截斷、刪掉一段、巨量重複、零寬與控制字元、時間數字亂掉。
#[derive(Clone, Debug)]
enum Mutation {
    Insert(usize, Vec<u8>),
    Delete(usize, usize),
    Truncate(usize),
    Repeat(usize, usize, usize),
    Special(usize, u8),
    Digit(usize, u8),
}

fn mutation() -> impl Strategy<Value = Mutation> {
    prop_oneof![
        (any::<usize>(), prop::collection::vec(any::<u8>(), 1..8))
            .prop_map(|(p, b)| Mutation::Insert(p, b)),
        (any::<usize>(), 1usize..16).prop_map(|(p, n)| Mutation::Delete(p, n)),
        any::<usize>().prop_map(Mutation::Truncate),
        (any::<usize>(), 1usize..32, 2usize..64).prop_map(|(p, n, k)| Mutation::Repeat(p, n, k)),
        (any::<usize>(), 0u8..8).prop_map(|(p, k)| Mutation::Special(p, k)),
        (any::<usize>(), any::<u8>()).prop_map(|(p, d)| Mutation::Digit(p, d)),
    ]
}

fn apply(mut b: Vec<u8>, m: &Mutation) -> Vec<u8> {
    let at = |p: usize, len: usize| if len == 0 { 0 } else { p % (len + 1) };
    match m {
        Mutation::Insert(p, x) => {
            let i = at(*p, b.len());
            b.splice(i..i, x.iter().copied());
        }
        Mutation::Delete(p, n) => {
            let i = at(*p, b.len());
            let j = (i + n).min(b.len());
            b.drain(i..j);
        }
        Mutation::Truncate(p) => b.truncate(at(*p, b.len())),
        Mutation::Repeat(p, n, k) => {
            let i = at(*p, b.len());
            let j = (i + n).min(b.len());
            let chunk = b[i..j].to_vec();
            for _ in 0..*k {
                b.splice(j..j, chunk.iter().copied());
            }
        }
        Mutation::Special(p, k) => {
            // 零寬、BOM、NUL、CR、Tab、全形括號、未配對的括號
            let s: &[u8] = match k {
                0 => "\u{200B}".as_bytes(),
                1 => "\u{FEFF}".as_bytes(),
                2 => b"\0",
                3 => b"\r",
                4 => b"\t",
                5 => "\u{FF3B}".as_bytes(),
                6 => b"[",
                _ => b"<",
            };
            let i = at(*p, b.len());
            b.splice(i..i, s.iter().copied());
        }
        Mutation::Digit(p, d) => {
            // 時序錯置、缺數字：把某個數字換掉（或刪掉）
            let digits: Vec<usize> = (0..b.len()).filter(|i| b[*i].is_ascii_digit()).collect();
            if !digits.is_empty() {
                let i = digits[p % digits.len()];
                if d % 4 == 0 {
                    b.remove(i);
                } else {
                    b[i] = b'0' + d % 10;
                }
            }
        }
    }
    b
}

/// 合法樣本產生器：一條主軌，行與單位的時間遞增，單位可以有明寫結束；
/// 來源是 A2（10 ms 的倍數）或點毫秒（1 ms）。文字是英文、假名與漢字（自造，不是歌詞），單位結尾可以有空白；
/// 可以有檔頭的曲名與演唱者、配對到主行的翻譯軌。回傳（IR 的 JSON、來源格式）。
fn legal_doc() -> impl Strategy<Value = (String, FormatId)> {
    let word = (
        prop::collection::vec(
            prop::sample::select(vec!["a", "b", "c", "か", "な", "漢", "字"]),
            1..4,
        ),
        prop::option::of(1u32..80),
        prop::option::of(1u32..40),
        any::<bool>(),
    );
    let line = (
        1u32..300,
        prop::collection::vec(word, 1..6),
        prop::option::of(1u32..120),
    );
    let extras = (any::<bool>(), any::<bool>(), any::<bool>());
    (prop::collection::vec(line, 1..10), any::<bool>(), extras).prop_map(
        |(lines, fine, (meta, translation, spaces))| {
        let unit = if fine { 1 } else { 10 };
        let mut id = 1u32;
        let mut t = 0u32;
        let mut out = Vec::new();
        let mut tr = Vec::new();
        for (li, (gap, words, end)) in lines.into_iter().enumerate() {
            t += gap * unit;
            id += 1;
            let lid = id;
            let start = t;
            let mut ws = Vec::new();
            let n = words.len();
            for (k, (chars, step, wend, space)) in words.into_iter().enumerate() {
                id += 1;
                // 單位之間的空白（最後一個單位不加：行尾空白另有守護空格的規則）
                let text = if spaces && space && k + 1 < n {
                    chars.concat() + " "
                } else {
                    chars.concat()
                };
                let mut w = serde_json::json!({ "id": id, "text": text });
                // 第一個單位的開始和行頭同值；之後的單位有一半有開始
                if k == 0 {
                    w["start"] = serde_json::json!(t);
                } else if let Some(s) = step {
                    t += s * unit;
                    w["start"] = serde_json::json!(t);
                }
                // 明寫結束：有開始的單位才給，下一個開始不早於它
                if let (Some(e), Some(_)) = (wend, w.get("start")) {
                    t += e * unit;
                    w["end"] = serde_json::json!(t);
                }
                ws.push(w);
            }
            let mut l = serde_json::json!({ "id": lid, "start": start, "words": ws });
            if let Some(e) = end {
                t += e * unit;
                l["end"] = serde_json::json!(t);
            }
            out.push(l);
            if translation {
                id += 1;
                let tid = id;
                id += 1;
                let text = ["中文", "天空", "大海"][li % 3].to_string() + &"譯".repeat(li % 4 + 1);
                tr.push(serde_json::json!({
                    "id": tid, "pair": lid, "words": [ { "id": id, "text": text } ]
                }));
            }
        }
        let (format, decimals) = if fine { ("dot", 3) } else { ("a2", 2) };
        let mut tracks = vec![serde_json::json!({ "id": 1, "role": "main", "lines": out })];
        if translation {
            id += 1;
            // 語言照讀檔辨識會給的（authoring-conventions §6.8：繁體的證據）
            tracks.push(serde_json::json!({ "id": id, "role": "translation", "lang": "zh-Hant", "lines": tr }));
        }
        let meta = if meta {
            // 結構化欄位和檔頭標籤一起（檔頭輸出以 tags 為準，ir-reference §4.2）
            serde_json::json!({
                "title": "sample",
                "artists": ["someone"],
                "tags": [
                    { "key": "ti", "value": "sample", "origin": "lrc" },
                    { "key": "ar", "value": "someone", "origin": "lrc" }
                ]
            })
        } else {
            serde_json::json!({})
        };
        let json = serde_json::json!({
            "ir_version": 1,
            "meta": meta,
            "tracks": tracks,
            "source": { "format": format, "encoding": "utf-8", "bom": false, "newline": "lf", "decimals": decimals },
            "next_id": id + 1
        })
        .to_string();
        (json, if fine { FormatId::Dot } else { FormatId::A2 })
        },
    )
}

proptest! {
    #![proptest_config(config())]

    /// 合法樣本寫成七種格式再讀回來，照 ir-reference §10 相等（會失去的位置不比；formats/README §6）。
    #[test]
    fn legal_documents_round_trip((json, from) in legal_doc()) {
        let doc = Document::from_json(&json).map_err(|e| TestCaseError::fail(format!("{e:?}")))?;
        let s = check_structure(&doc);
        prop_assert!(s.is_empty(), "產生器的 IR 不合法：{:?}", s);
        for via in FormatId::ORDER {
            match roundtrip(&doc, from, via, None) {
                // 讀回來一定要相等：會失去的位置不比；模擬讀回（README §8.4）列了 loss.track 的行，比對器照
                // 「留在主軌多一行、字幕併進同一個 cue」正規化之後比——模擬讀回說回得來，就要真的回得來
                Ok(r) => prop_assert!(r.diffs.is_empty(), "via {}: {:?}", via, r.diffs),
                Err(e) => prop_assert!(false, "via {}: {:?}", via, e),
            }
        }
    }

    /// 任意位元組：不崩潰。
    #[test]
    fn any_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..2048)) {
        common::exercise(&bytes).map_err(TestCaseError::fail)?;
    }

    /// 合成樣本的異常變形：不崩潰、IR 結構正確。
    #[test]
    fn mutated_fixtures_never_panic(
        seed in any::<prop::sample::Index>(),
        ms in prop::collection::vec(mutation(), 1..6),
    ) {
        let base = seed.get(seeds()).clone();
        let bytes = ms.iter().fold(base, apply);
        common::exercise(&bytes).map_err(TestCaseError::fail)?;
    }

    /// 編碼決定可重現（跑兩次相同），sniffer 與 reader 用同一份決定。
    #[test]
    fn encoding_decision_is_reproducible(
        seed in any::<prop::sample::Index>(),
        ms in prop::collection::vec(mutation(), 0..4),
    ) {
        let bytes = ms.iter().fold(seed.get(seeds()).clone(), apply);
        let a = encoding::decide(&bytes, Options::default());
        let b = encoding::decide(&bytes, Options::default());
        prop_assert_eq!(a.encoding, b.encoding);
        prop_assert_eq!(a.bom_len, b.bom_len);
        let det = detect_with(&bytes, "lrc", Options::default());
        if let Some(f) = det.format
            && let Some(Ok(r)) = read_as(f, &bytes, &read_opts())
        {
            let used = r.document.source.as_ref().and_then(|s| s.encoding.clone());
            prop_assert_eq!(used, Some(encoding::label(det.encoding.encoding)), "{}", f);
        }
    }
}
