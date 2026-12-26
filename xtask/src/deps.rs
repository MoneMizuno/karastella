//! 相依的變化：每次發行前看一次相依數量的變化，新增大型相依要寫理由。
//!
//! `cargo xtask deps [--since <提交>]`：拿 `<提交>` 時的三份 Cargo.lock（主 workspace、`examples/plugin-rust`、`fuzz`，
//! 和建置原料包同一組）和工作樹現在的比，列出套件數、新增、移除、升降版。新增的分成「直接依賴」（本專案自己的
//! 套件在 Cargo.toml 寫的，要在發行說明寫理由）與「間接依賴」。`--since` 省略時用上一次發行：建置紀錄（`release/build-log.md`）最後一個
//! 「建置自提交 <雜湊>」，沒有建置紀錄時用最近的 git 標籤。唯讀：讀鎖檔與 `git show`，不寫任何檔。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::{Command, ExitCode};

/// 要比的鎖檔（相對於工作區根目錄；獨立的試驗專案不算）。
const LOCKS: &[&str] = &[
    "Cargo.lock",
    "examples/plugin-rust/Cargo.lock",
    "fuzz/Cargo.lock",
];

/// 一份鎖檔裡的一個套件。
#[derive(Debug, Clone, PartialEq, Eq)]
struct Package {
    name: String,
    version: String,
    /// 沒有 `source` 的是本專案自己的套件（路徑相依）
    local: bool,
    /// `dependencies` 裡的「名稱」或「名稱 版本」（去掉來源；鎖檔裡同名有好幾個版本時才寫版本）
    deps: Vec<String>,
}

/// 解析 Cargo.lock（第 3、4 版的格式：`[[package]]` 一段一個套件）。只取用得到的欄位。
fn parse_lock(text: &str) -> Vec<Package> {
    let mut out = Vec::new();
    let mut cur: Option<Package> = None;
    let mut in_deps = false;
    for line in text.lines() {
        let line = line.trim_end();
        // 新的一段（`[[package]]`、`[metadata]`…）：前一個套件收尾；`dependencies` 陣列裡的行都有縮排，不會被當成段落
        if !in_deps && line.starts_with('[') {
            if let Some(p) = cur.take() {
                out.push(p);
            }
            in_deps = false;
            if line == "[[package]]" {
                cur = Some(Package {
                    name: String::new(),
                    version: String::new(),
                    local: true,
                    deps: Vec::new(),
                });
            }
            continue;
        }
        let Some(p) = cur.as_mut() else { continue };
        if in_deps {
            if line == "]" {
                in_deps = false;
            } else if let Some(item) = line.trim().strip_prefix('"') {
                let item = item.trim_end_matches(',').trim_end_matches('"');
                // "名稱"、"名稱 版本" 或 "名稱 版本 (來源)"
                let spec: Vec<&str> = item.split(' ').take(2).collect();
                p.deps.push(spec.join(" "));
            }
            continue;
        }
        if let Some(v) = value(line, "name") {
            p.name = v;
        } else if let Some(v) = value(line, "version") {
            p.version = v;
        } else if line.starts_with("source = ") {
            p.local = false;
        } else if line == "dependencies = [" {
            in_deps = true;
        }
    }
    if let Some(p) = cur.take() {
        out.push(p);
    }
    out
}

/// `鍵 = "值"` 的值。
fn value(line: &str, key: &str) -> Option<String> {
    let rest = line.strip_prefix(key)?.strip_prefix(" = \"")?;
    Some(rest.strip_suffix('"')?.to_string())
}

/// 一份鎖檔的變化。
#[derive(Debug, Default, PartialEq, Eq)]
struct Diff {
    before: usize,
    after: usize,
    /// (名稱, 版本, 是不是直接依賴)
    added: Vec<(String, String, bool)>,
    removed: Vec<(String, String)>,
    /// (名稱, 舊版本, 新版本)：同名、各只有一個版本時
    changed: Vec<(String, String, String)>,
}

/// 比兩份鎖檔（本專案自己的套件不算）。同名多版本時照「名稱＋版本」比，只有兩邊各一個版本才算升降版。
fn diff(old: &[Package], new: &[Package]) -> Diff {
    let ext = |ps: &[Package]| -> BTreeMap<String, BTreeSet<String>> {
        let mut m: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for p in ps.iter().filter(|p| !p.local) {
            m.entry(p.name.clone())
                .or_default()
                .insert(p.version.clone());
        }
        m
    };
    let (o, n) = (ext(old), ext(new));
    let direct: BTreeSet<&str> = new
        .iter()
        .filter(|p| p.local)
        .flat_map(|p| p.deps.iter().map(String::as_str))
        .collect();
    let mut d = Diff {
        before: o.values().map(BTreeSet::len).sum(),
        after: n.values().map(BTreeSet::len).sum(),
        ..Diff::default()
    };
    let empty = BTreeSet::new();
    let names: BTreeSet<&String> = o.keys().chain(n.keys()).collect();
    for name in names {
        let ov = o.get(name).unwrap_or(&empty);
        let nv = n.get(name).unwrap_or(&empty);
        if ov.len() == 1 && nv.len() == 1 && ov != nv {
            let (a, b) = (ov.iter().next(), nv.iter().next());
            if let (Some(a), Some(b)) = (a, b) {
                d.changed.push((name.clone(), a.clone(), b.clone()));
            }
            continue;
        }
        for v in nv.difference(ov) {
            // 只寫名稱＝鎖檔裡只有這一個版本；寫了版本就要對得上
            let is_direct =
                direct.contains(name.as_str()) || direct.contains(format!("{name} {v}").as_str());
            d.added.push((name.clone(), v.clone(), is_direct));
        }
        for v in ov.difference(nv) {
            d.removed.push((name.clone(), v.clone()));
        }
    }
    d
}

/// 上一次發行的提交：有建置紀錄（`release/build-log.md`）時取最後一個「建置自提交 <雜湊>」，
/// 沒有時取最近的 git 標籤（`git describe --tags --abbrev=0`）。
fn last_release(root: &Path) -> Option<String> {
    if let Ok(text) = std::fs::read_to_string(root.join("release/build-log.md")) {
        let mark = "建置自提交 ";
        if let Some(at) = text.rfind(mark) {
            let hash: String = text[at + mark.len()..]
                .chars()
                .take_while(char::is_ascii_hexdigit)
                .collect();
            if hash.len() >= 7 {
                return Some(hash);
            }
        }
    }
    let out = Command::new("git")
        .args(["describe", "--tags", "--abbrev=0"])
        .current_dir(root)
        .output()
        .ok()?;
    let tag = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !tag.is_empty()).then_some(tag)
}

/// `git show <提交>:<路徑>`；那時還沒有這個檔就是 `None`。
fn git_show(root: &Path, rev: &str, path: &str) -> Option<String> {
    let out = Command::new("git")
        .args(["show", &format!("{rev}:{path}")])
        .current_dir(root)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// 印一份清單：標題與個數一行，內容每行 8 個（長的清單才讀得下去）。
fn print_list(title: &str, items: &[String]) {
    println!("  {title}（{} 個）：", items.len());
    for chunk in items.chunks(8) {
        println!("    {}", chunk.join("、"));
    }
}

pub fn run(root: &Path, args: &[String]) -> ExitCode {
    let since = match args {
        [] => match last_release(root) {
            Some(h) => h,
            None => {
                eprintln!(
                    "✗ 找不到上一次發行的提交（建置紀錄的「建置自提交 <雜湊>」或 git 標籤）；用 --since <提交> 指定"
                );
                return ExitCode::from(2);
            }
        },
        [flag, rev] if flag == "--since" => rev.clone(),
        _ => {
            eprintln!("用法：cargo xtask deps [--since <提交>]（省略時＝上一次發行）");
            return ExitCode::from(2);
        }
    };
    let ok = Command::new("git")
        .args([
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{since}^{{commit}}"),
        ])
        .current_dir(root)
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("✗ 找不到提交 {since}");
        return ExitCode::from(2);
    }
    println!("── 相依的變化：自 {since} 到工作樹");
    let mut new_direct = BTreeSet::new();
    for lock in LOCKS {
        let new = std::fs::read_to_string(root.join(lock)).unwrap_or_default();
        let old = git_show(root, &since, lock).unwrap_or_default();
        let d = diff(&parse_lock(&old), &parse_lock(&new));
        let sign = |n: usize, m: usize| {
            if m >= n {
                format!("+{}", m - n)
            } else {
                format!("−{}", n - m)
            }
        };
        println!(
            "\n{lock}：{} → {} 個套件（{}；新增 {}、移除 {}、升降版 {}）",
            d.before,
            d.after,
            sign(d.before, d.after),
            d.added.len(),
            d.removed.len(),
            d.changed.len()
        );
        let (direct, indirect): (Vec<_>, Vec<_>) = d.added.iter().partition(|a| a.2);
        new_direct.extend(direct.iter().map(|(n, v, _)| format!("{n} {v}")));
        if !direct.is_empty() {
            println!("  新增的直接依賴（發行說明要寫理由）：");
            for (n, v, _) in &direct {
                println!("    + {n} {v}");
            }
        }
        if !indirect.is_empty() {
            let list: Vec<String> = indirect
                .iter()
                .map(|(n, v, _)| format!("{n} {v}"))
                .collect();
            print_list("新增的間接依賴", &list);
        }
        if !d.removed.is_empty() {
            let list: Vec<String> = d.removed.iter().map(|(n, v)| format!("{n} {v}")).collect();
            print_list("移除", &list);
        }
        if !d.changed.is_empty() {
            let list: Vec<String> = d
                .changed
                .iter()
                .map(|(n, a, b)| format!("{n} {a} → {b}"))
                .collect();
            print_list("升降版", &list);
        }
    }
    println!(
        "\n新增的直接依賴共 {} 個（幾份鎖檔都有的算一次；照 B3，每個在發行說明寫一句為什麼要它）",
        new_direct.len()
    );
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = r#"version = 4

[[package]]
name = "app"
version = "0.1.0"
dependencies = [
 "a",
 "b 1.0.0",
]

[[package]]
name = "a"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "00"

[[package]]
name = "b"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "00"

[[package]]
name = "gone"
version = "0.3.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "00"
"#;

    const NEW: &str = r#"version = 4

[[package]]
name = "app"
version = "0.1.0"
dependencies = [
 "a",
 "b 1.0.0",
 "fresh",
]

[[package]]
name = "a"
version = "1.1.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "00"
dependencies = [
 "deep",
]

[[package]]
name = "b"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "00"

[[package]]
name = "b"
version = "2.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "00"

[[package]]
name = "deep"
version = "0.1.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "00"

[[package]]
name = "fresh"
version = "3.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "00"

[metadata]
"#;

    #[test]
    fn parses_packages_and_dependencies() {
        let ps = parse_lock(NEW);
        assert_eq!(ps.len(), 6);
        assert!(ps[0].local);
        assert_eq!(ps[0].deps, ["a", "b 1.0.0", "fresh"]);
        assert!(!ps[1].local);
        assert_eq!(ps[1].deps, ["deep"]);
    }

    #[test]
    fn diff_splits_direct_indirect_and_version_changes() {
        let d = diff(&parse_lock(OLD), &parse_lock(NEW));
        assert_eq!((d.before, d.after), (3, 5));
        assert_eq!(d.changed, [("a".into(), "1.0.0".into(), "1.1.0".into())]);
        assert_eq!(
            d.added,
            [
                // 本專案寫的是 "b 1.0.0"：2.0.0 是別人帶進來的
                ("b".into(), "2.0.0".into(), false),
                ("deep".into(), "0.1.0".into(), false),
                ("fresh".into(), "3.0.0".into(), true),
            ]
        );
        assert_eq!(d.removed, [("gone".into(), "0.3.0".into())]);
    }

    #[test]
    fn missing_old_lock_counts_everything_as_added() {
        let d = diff(&[], &parse_lock(NEW));
        assert_eq!(d.before, 0);
        assert_eq!(d.added.len(), 5);
    }
}
