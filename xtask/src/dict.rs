//! `cargo xtask dict`：讀音自動推測用的辭典與逐字讀音資料（auto-reading §2.6、§2.7）。
//!
//! 來源放在 `.toolchain/downloads/`（不進 git；網址與雜湊在 `tools/sources.json`，由 `tools/fetch_sources.py` 下載）：
//! - `ipadic-2.7.0/mecab-ipadic-2.7.0-20070801.tar.gz`：MeCab 官方發行的 IPADIC（EUC-JP）。Lindera 鏡像（UTF-8）
//!   解開逐檔比過，內容相同；這裡只用官方那一份。
//! - `jmdictfurigana-2.3.1/JmdictFurigana.txt`：JmdictFurigana 2.3.1（CC BY-SA 4.0）。
//!
//! 產出 `target/dictionary/`：`ipadic/`（Lindera 6.2.0 的辭典格式＋IPADIC 的 COPYING）、`furigana/`（原檔照抄＋授權說明）、
//! `SHA256SUMS`（每個檔的 SHA-256；核心使用前照這份核對，§2.6 的「載入」）。發行時整個資料夾放進程式資料夾的 `dictionary/`。
//! 建置設定 `xtask/data/ipadic-metadata.json` 照抄 lindera-ipadic 6.2.0 的 `metadata.json`（MIT；聲明在 `xtask/data/NOTICE-lindera.txt`），只把編碼改成 EUC-JP。

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use sha2::{Digest, Sha256};

const IPADIC_DIR: &str = "mecab-ipadic-2.7.0-20070801";

const FURIGANA_NOTICE: &str = "JmdictFurigana 2.3.1
出處：https://github.com/Doublevil/JmdictFurigana
以 JMdict（Electronic Dictionary Research and Development Group, EDRDG）為底的逐字振假名對照。
授權：Creative Commons Attribution-ShareAlike 4.0（CC BY-SA 4.0），https://creativecommons.org/licenses/by-sa/4.0/
這個資料夾的 JmdictFurigana.txt 是原發行檔，沒有改動；本程式讀它時只取用寫法、讀音與逐字對應。
資料照 CC BY-SA 4.0 散佈；本程式的程式碼本身照 MIT／Apache-2.0。

本程式使用 JMdict 辭典檔的內容（經由 JmdictFurigana）。JMdict 辭典檔屬於 Electronic Dictionary Research and
Development Group（EDRDG），依該團體的授權使用：https://www.edrdg.org/edrdg/licence.html
JMdict 專案：https://www.edrdg.org/wiki/index.php/JMdict-EDICT_Dictionary_Project

This software uses material from the JMdict dictionary files (via JmdictFurigana). These files are the property
of the Electronic Dictionary Research and Development Group (EDRDG) and are used in conformance with the Group's
licence: https://www.edrdg.org/edrdg/licence.html
JMdict project: https://www.edrdg.org/wiki/index.php/JMdict-EDICT_Dictionary_Project
";

pub fn generate(root: &Path) -> ExitCode {
    match run(root) {
        Ok(out) => {
            println!("辭典與逐字讀音資料：{}", out.display());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("✗ {e}");
            ExitCode::from(1)
        }
    }
}

pub(crate) fn sha256_file(p: &Path) -> Result<String, String> {
    let b = std::fs::read(p).map_err(|e| format!("讀不到 {}：{e}", p.display()))?;
    Ok(hex(&Sha256::digest(&b)))
}

fn hex(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        let _ = write!(s, "{x:02x}");
    }
    s
}

/// `tools/sources.json` 的每一項。
pub(crate) fn sources() -> Result<Vec<serde_json::Value>, String> {
    let mut table: serde_json::Value =
        serde_json::from_str(include_str!("../../tools/sources.json"))
            .map_err(|e| format!("tools/sources.json：{e}"))?;
    match table["sources"].take() {
        serde_json::Value::Array(list) if !list.is_empty() => Ok(list),
        _ => Err("tools/sources.json 沒有 sources".into()),
    }
}

/// 來源檔（相對路徑、SHA-256）：照 `tools/sources.json`
fn source(id: &str) -> Result<(String, String), String> {
    let item = sources()?
        .into_iter()
        .find(|i| i["id"] == id)
        .ok_or_else(|| format!("tools/sources.json 沒有 {id}"))?;
    match (item["path"].as_str(), item["sha256"].as_str()) {
        (Some(p), Some(h)) => Ok((p.into(), h.into())),
        _ => Err(format!("tools/sources.json 的 {id} 沒有位置或雜湊")),
    }
}

/// 辭典用到的來源。
const SOURCE_IDS: [&str; 2] = ["ipadic", "jmdict-furigana"];

/// 記著 `target/dictionary/` 是從哪兩份來源建的（雜湊與位置）。放在旁邊：不算辭典的內容，不進發行物。
const MADE_FROM: &str = "target/dictionary.sources";

fn made_from() -> Result<String, String> {
    SOURCE_IDS
        .iter()
        .map(|id| source(id).map(|(rel, hash)| format!("{hash}  {rel}\n")))
        .collect()
}

fn check_source(root: &Path, id: &str) -> Result<String, String> {
    let (rel, want) = source(id)?;
    let p = root.join(&rel);
    if !p.is_file() {
        return Err(format!(
            "沒有 {rel}：Windows 請執行 tools\\bootstrap.ps1；其他平台請執行 python3 tools/fetch_sources.py --for data"
        ));
    }
    let got = sha256_file(&p)?;
    if got != want {
        return Err(format!(
            "{rel} 的 SHA-256 不對（{got}，應該是 {want}）；請重新下載官方發行檔並核對雜湊"
        ));
    }
    Ok(rel)
}

fn run(root: &Path) -> Result<PathBuf, String> {
    let tar = check_source(root, "ipadic")?;
    let furi = root.join(check_source(root, "jmdict-furigana")?);
    let work = root.join("target/dictionary-src");
    let out = root.join("target/dictionary");
    for d in [&work, &out] {
        if d.exists() {
            std::fs::remove_dir_all(d).map_err(|e| format!("清不掉 {}：{e}", d.display()))?;
        }
    }
    std::fs::create_dir_all(&work).map_err(|e| format!("{}：{e}", work.display()))?;
    // 用相對路徑給 tar：GNU tar 會把磁碟代號加冒號當成遠端主機
    let ok = Command::new("tar")
        .args(["-xzf", &tar, "-C", "target/dictionary-src"])
        .current_dir(root)
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        return Err("解不開 IPADIC 的原始檔（tar）".into());
    }
    let src = work.join(IPADIC_DIR);
    let meta: lindera_dictionary::dictionary::metadata::Metadata =
        serde_json::from_str(include_str!("../data/ipadic-metadata.json"))
            .map_err(|e| format!("ipadic-metadata.json：{e}"))?;
    let ipadic = out.join("ipadic");
    lindera_dictionary::builder::DictionaryBuilder::new(meta)
        .build_dictionary(&src, &ipadic)
        .map_err(|e| format!("建辭典失敗：{e}"))?;
    std::fs::copy(src.join("COPYING"), ipadic.join("COPYING"))
        .map_err(|e| format!("COPYING：{e}"))?;
    let fdir = out.join("furigana");
    std::fs::create_dir_all(&fdir).map_err(|e| format!("{}：{e}", fdir.display()))?;
    std::fs::copy(&furi, fdir.join("JmdictFurigana.txt"))
        .map_err(|e| format!("JmdictFurigana.txt：{e}"))?;
    std::fs::write(fdir.join("NOTICE.txt"), FURIGANA_NOTICE)
        .map_err(|e| format!("NOTICE.txt：{e}"))?;
    // SHA256SUMS：照路徑排序，路徑用「/」
    let mut files = Vec::new();
    for sub in ["ipadic", "furigana"] {
        let mut v: Vec<_> = std::fs::read_dir(out.join(sub))
            .map_err(|e| format!("{sub}：{e}"))?
            .filter_map(Result::ok)
            .filter(|e| e.path().is_file())
            .map(|e| format!("{sub}/{}", e.file_name().to_string_lossy()))
            .collect();
        v.sort();
        files.extend(v);
    }
    let mut sums = String::new();
    for f in &files {
        let _ = writeln!(sums, "{}  {f}", sha256_file(&out.join(f))?);
    }
    std::fs::write(out.join("SHA256SUMS"), &sums).map_err(|e| format!("SHA256SUMS：{e}"))?;
    let total: u64 = files
        .iter()
        .filter_map(|f| std::fs::metadata(out.join(f)).ok())
        .map(|m| m.len())
        .sum();
    println!(
        "{} 個檔，共 {:.1} MB",
        files.len(),
        total as f64 / 1_048_576.0
    );
    std::fs::remove_dir_all(&work).map_err(|e| format!("清不掉 {}：{e}", work.display()))?;
    std::fs::write(root.join(MADE_FROM), made_from()?)
        .map_err(|e| format!("寫不了 {MADE_FROM}：{e}"))?;
    Ok(out)
}

/// `SHA256SUMS` 列的每個檔都在、內容也相同。寫到一半中斷、被刪掉一個檔的不算備好：程式開得起來，
/// 只是「自動推測讀音」用不了，不會有人發現是檔案缺了。
fn complete(dir: &Path) -> bool {
    let Ok(list) = std::fs::read_to_string(dir.join("SHA256SUMS")) else {
        return false;
    };
    let mut lines = list.lines().filter(|l| !l.is_empty()).peekable();
    lines.peek().is_some()
        && lines.all(|l| {
            l.split_once("  ")
                .is_some_and(|(want, name)| sha256_file(&dir.join(name)).is_ok_and(|h| h == want))
        })
}

/// `cargo xtask check` 的一項：測試要用 `target/dictionary/`（tests/autoread_engine.rs）。已經建好就沿用，
/// 沒有時從原始檔建一次；來源換了版本或授權說明改過時重建。沒有原始檔的建置環境，可以直接放入在別處建好的
/// `target/dictionary/`。
pub fn ensure(root: &Path) -> bool {
    println!("── 辭典（target/dictionary/）");
    let out = root.join("target/dictionary");
    if out.join("SHA256SUMS").is_file() && !complete(&out) {
        println!("檔案不齊或內容不同，重新建立");
    } else if out.join("SHA256SUMS").is_file() {
        // 說明是程式裡寫的，改過之後要重建；沒有原始檔時照樣沿用（在別處建好的）
        let same = std::fs::read(out.join("furigana/NOTICE.txt"))
            .is_ok_and(|b| b == FURIGANA_NOTICE.as_bytes())
            && std::fs::read_to_string(root.join(MADE_FROM))
                .is_ok_and(|have| made_from().is_ok_and(|now| have == now));
        let sources = SOURCE_IDS
            .iter()
            .all(|id| source(id).is_ok_and(|(rel, _)| root.join(rel).is_file()));
        if same || !sources {
            println!("已經建好，沿用");
            return true;
        }
        println!("來源的版本或授權說明已經更新，重新建立");
    }
    match run(root) {
        Ok(_) => true,
        Err(e) => {
            println!("✗ {e}（或放入在別處建好的 target/dictionary/）");
            false
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::disallowed_methods)]
mod tests {
    /// 清單列的檔缺一個、或內容不同，都不算備好；空的清單也不算。
    #[test]
    fn a_dictionary_with_a_missing_or_changed_file_is_not_complete() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../target/tmp")
            .join(format!("xtask-dict-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(!super::complete(&dir), "沒有清單");
        std::fs::write(dir.join("SHA256SUMS"), "").unwrap();
        assert!(!super::complete(&dir), "空的清單");
        std::fs::write(dir.join("SHA256SUMS"), format!("{hash}  a.bin\n")).unwrap();
        assert!(!super::complete(&dir), "缺檔");
        std::fs::write(dir.join("a.bin"), b"abc").unwrap();
        assert!(super::complete(&dir));
        std::fs::write(dir.join("a.bin"), b"abd").unwrap();
        assert!(!super::complete(&dir), "內容不同");
        for f in ["a.bin", "SHA256SUMS"] {
            std::fs::remove_file(dir.join(f)).unwrap();
        }
        std::fs::remove_dir(&dir).unwrap();
    }
}
