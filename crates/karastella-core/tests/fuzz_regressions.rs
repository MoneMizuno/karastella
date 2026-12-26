//! 模糊測試的回歸：`fuzz/regressions/<target>/` 裡每一個抓過的崩潰輸入，
//! 每次都走過所有入口（含樣式包的 `skin.toml` 與字型檢查），確認修好之後不再崩潰。模糊測試本身在 Linux 上跑（`tools/fuzz.sh`）。

use std::path::{Path, PathBuf};

mod common;

/// `dir` 底下（含子資料夾）的每一個檔。
#[allow(clippy::disallowed_methods)]
fn files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            files_under(&p, out);
        } else {
            out.push(p);
        }
    }
}

/// 回歸輸入：`regressions/<target>/` 底下的檔（根目錄的說明檔不算）。
#[allow(clippy::disallowed_methods)]
fn inputs(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(root) {
        let mut targets: Vec<PathBuf> = rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_dir())
            .collect();
        targets.sort();
        for t in targets {
            files_under(&t, &mut out);
        }
    }
    out
}

#[test]
#[allow(clippy::disallowed_methods)]
fn every_regression_input_is_safe() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/regressions");
    assert!(root.is_dir(), "回歸庫的資料夾不在：{}", root.display());
    let files = inputs(&root);
    assert!(!files.is_empty(), "回歸庫是空的");
    let mut failed = Vec::new();
    for f in &files {
        let bytes = std::fs::read(f).expect("讀回歸輸入");
        if let Err(e) = common::exercise(&bytes) {
            failed.push(format!("{}: {e}", f.display()));
        }
        // 樣式包：同一份位元組當 `skin.toml`、也當附的字型檔，驗證只回結果、不崩潰
        let mut pack = std::collections::BTreeMap::new();
        pack.insert("skin.toml".to_owned(), bytes.clone());
        let _ = karastella_core::skin::parse(&pack, &[]);
        let mut pack = std::collections::BTreeMap::new();
        pack.insert(
            "skin.toml".to_owned(),
            b"[skin]
format = 1
name = \"F\"
fonts = [\"f.ttf\"]
"
            .to_vec(),
        );
        pack.insert("f.ttf".to_owned(), bytes.clone());
        let _ = karastella_core::skin::parse(&pack, &[]);
        // 字型資料夾的掃描：同一份位元組當字型檔
        let _ = karastella_core::fontlib::faces(&bytes);
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// 專案檔的回歸樣本（`regressions/project/`）：讀得進來、寫回去再讀一樣，嵌入的音檔也還在；從任何地方截斷都不崩潰。
#[test]
#[allow(clippy::disallowed_methods)]
fn project_samples_survive_a_rewrite_and_truncation() {
    use karastella_core::project::{Limits, read};
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/regressions/project");
    let mut files = Vec::new();
    files_under(&dir, &mut files);
    assert!(!files.is_empty(), "專案檔的樣本不在：{}", dir.display());
    let limits = Limits::default();
    let mut embedded = 0;
    for f in files {
        let bytes = std::fs::read(&f).expect("讀樣本");
        let p = read(&bytes, &limits).unwrap_or_else(|e| panic!("{}：{}", f.display(), e.code));
        let again = read(&p.write(&limits).expect("寫得回去"), &limits).expect("讀得回來");
        assert_eq!(again.embedded_audio(), p.embedded_audio());
        assert_eq!(again.doc, p.doc);
        embedded += usize::from(p.embedded_audio().is_some());
        for cut in (0..bytes.len()).step_by(37) {
            let _ = read(&bytes[..cut], &limits);
        }
    }
    assert!(embedded > 0, "至少一份有嵌入的音檔");
}
