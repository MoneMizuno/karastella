//! 讀音自動推測的斷詞引擎（auto-reading §2.6）：從 `cargo xtask dict` 建好的 `target/dictionary/` 載入、斷詞；
//! 壞掉的辭典檔（改一個位元組、少檔、清單不對）回錯誤、不 panic。句子是一般的例句，不是歌詞。
//!
//! `target/dictionary/` 由 `cargo xtask check` 先建（沒有時建一次）；單獨跑這個測試前先 `cargo xtask dict`。
#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::path::{Path, PathBuf};

use karastella_core::autoread::engine::{self, FILES, LoadError};
use karastella_core::autoread::guess::Analyzer;

fn dict_dir() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let d = root.join("target/dictionary");
    assert!(
        d.join("SHA256SUMS").is_file(),
        "沒有 target/dictionary/：先跑 cargo xtask dict（cargo xtask check 會自動建）"
    );
    d
}

/// 複製一份辭典到測試自己的暫存資料夾（每個測試一份，互不影響）。
fn copy_dict(name: &str) -> PathBuf {
    let src = dict_dir();
    let dst = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("autoread-engine-{name}"));
    if dst.exists() {
        std::fs::remove_dir_all(&dst).unwrap();
    }
    for sub in ["ipadic", "furigana"] {
        std::fs::create_dir_all(dst.join(sub)).unwrap();
        for e in std::fs::read_dir(src.join(sub)).unwrap() {
            let e = e.unwrap();
            std::fs::copy(e.path(), dst.join(sub).join(e.file_name())).unwrap();
        }
    }
    std::fs::copy(src.join("SHA256SUMS"), dst.join("SHA256SUMS")).unwrap();
    dst
}

fn surfaces(text: &str, toks: &[karastella_core::autoread::guess::Token]) -> Vec<String> {
    let cs: Vec<char> = text.chars().collect();
    toks.iter()
        .map(|t| cs[t.from..t.to].iter().collect())
        .collect()
}

#[test]
fn loads_and_segments() {
    let e = engine::load(&dict_dir()).expect("辭典載入");
    let text = "今日は良い天気です";
    let toks = e.analyze(text).expect("斷得開");
    assert_eq!(
        surfaces(text, &toks),
        ["今日", "は", "良い", "天気", "です"]
    );
    let r: Vec<_> = toks.iter().map(|t| t.reading.as_deref()).collect();
    assert_eq!(r[0], Some("きょう"));
    assert_eq!(r[3], Some("てんき"));
    // 字（純量值）索引連續、蓋滿整行
    assert_eq!(toks.first().unwrap().from, 0);
    assert_eq!(toks.last().unwrap().to, text.chars().count());
    // 逐字讀音資料也一起載入了
    assert!(!e.furigana().is_empty());
}

#[test]
fn alternatives_for_words_with_several_readings() {
    let e = engine::load(&dict_dir()).unwrap();
    let toks = e.analyze("明日").unwrap();
    assert_eq!(toks.len(), 1);
    let t = &toks[0];
    let chosen = t.reading.clone().expect("有讀音");
    assert!(!t.alternatives.is_empty(), "明日 在 IPADIC 有好幾種讀法");
    assert!(!t.alternatives.contains(&chosen), "候選不重複第一個");
}

#[test]
fn unknown_and_empty_text() {
    let e = engine::load(&dict_dir()).unwrap();
    assert_eq!(e.analyze("").unwrap(), Vec::new());
    // 辭典沒有的（拉丁字母、表情符號）不給讀音、不 panic
    let toks = e.analyze("abc 😀").unwrap();
    assert!(
        toks.iter()
            .all(|t| t.reading.is_none() || t.alternatives.is_empty())
    );
}

#[test]
fn corrupted_byte_is_refused() {
    for rel in FILES {
        let d = copy_dict(&format!("byte-{}", rel.replace('/', "-")));
        let p = d.join(rel);
        let mut b = std::fs::read(&p).unwrap();
        let k = b.len() / 2;
        b[k] ^= 0x5a;
        std::fs::write(&p, &b).unwrap();
        // 最後一個是逐字讀音資料：壞了照樣能推，只是不拆到每個字，並說明原因
        let optional = rel == FILES[FILES.len() - 1];
        match engine::load(&d) {
            Err(LoadError::Broken(why)) if !optional => {
                assert!(why.contains(rel), "{rel}：{why}");
            }
            Ok(e) if optional => {
                assert!(e.furigana().is_empty(), "壞的那一份不用");
                let why = e.furigana_problem().expect("有說明");
                assert!(why.contains("JmdictFurigana.txt"), "{why}");
                assert!(!e.analyze("今日").unwrap().is_empty());
            }
            Err(other) => panic!("{rel}：{other:?}"),
            Ok(_) => panic!("{rel} 改過一個位元組還載入成功"),
        }
    }
}

#[test]
fn missing_file_and_bad_list() {
    let d = copy_dict("missing");
    std::fs::remove_file(d.join("ipadic/dict.vals")).unwrap();
    assert!(matches!(engine::load(&d), Err(LoadError::Missing(_))));

    let d = copy_dict("list");
    std::fs::write(d.join("SHA256SUMS"), "not a list\n").unwrap();
    assert!(matches!(engine::load(&d), Err(LoadError::Broken(_))));

    let d = copy_dict("nolist");
    std::fs::remove_file(d.join("SHA256SUMS")).unwrap();
    assert!(matches!(engine::load(&d), Err(LoadError::Missing(_))));

    assert!(matches!(
        engine::load(
            Path::new(env!("CARGO_TARGET_TMPDIR"))
                .join("no-such-dictionary")
                .as_path()
        ),
        Err(LoadError::Missing(_))
    ));
}

#[test]
fn progress_and_cancel() {
    let mut seen = Vec::new();
    engine::load_with(&dict_dir(), &mut |p| {
        seen.push(p);
        true
    })
    .expect("辭典載入");
    assert_eq!(seen.first(), Some(&0.0));
    assert_eq!(seen.last(), Some(&1.0));
    assert!(seen.windows(2).all(|w| w[0] <= w[1]), "{seen:?}");

    // 讀到一半取消
    let mut n = 0;
    let r = engine::load_with(&dict_dir(), &mut |_| {
        n += 1;
        n < 3
    });
    assert!(matches!(r, Err(LoadError::Cancelled)));
}
