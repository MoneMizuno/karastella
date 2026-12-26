//! 分層規則：核心與音訊、顯示、外掛執行環境這幾層
//! 不得（直接或間接）依賴任何介面或平台層的套件；平台 API（`windows`、`libc`）不直接出現在核心與顯示層。
//! 用 `cargo metadata` 的完整相依圖檢查，只看正常相依（測試用的 dev-dependencies 不算）。

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use std::process::Command;

/// 要保持乾淨的層（介面與平台以下）。
const PURE: &[&str] = &[
    "karastella-core",
    "karastella-audio",
    "karastella-stretch",
    "karastella-view",
    "karastella-plugin-runtime",
];

/// 上面那幾層不得碰到的套件（任何深度）。
const FORBIDDEN: &[&str] = &[
    "karastella-ui-slint",
    "karastella-py",
    "karastella-shell",
    "karastella-launcher",
    "karastella-cli",
    "slint",
    "pyo3",
    "winit",
];

/// 平台 API：這幾層不直接依賴（經別的套件間接用到不算，例：cap-std 自己用 windows-sys）。
const PLATFORM_DIRECT: &[(&str, &[&str])] = &[
    ("karastella-core", &["windows", "windows-sys", "libc"]),
    ("karastella-view", &["windows", "windows-sys", "libc"]),
];

pub fn check(root: &Path) -> bool {
    println!("── 分層規則（核心、音訊、顯示、外掛執行環境不依賴介面與平台層）");
    let out = match Command::new("cargo")
        .args(["metadata", "--format-version", "1", "--locked"])
        .current_dir(root)
        .output()
    {
        Ok(o) if o.status.success() => o.stdout,
        Ok(o) => {
            eprintln!(
                "✗ cargo metadata 失敗：{}",
                String::from_utf8_lossy(&o.stderr)
            );
            return false;
        }
        Err(e) => {
            eprintln!("✗ cargo metadata 無法執行：{e}");
            return false;
        }
    };
    let Ok(meta) = serde_json::from_slice::<serde_json::Value>(&out) else {
        eprintln!("✗ cargo metadata 的輸出讀不懂");
        return false;
    };
    let mut name_of: BTreeMap<String, String> = BTreeMap::new();
    for p in meta["packages"].as_array().into_iter().flatten() {
        if let (Some(id), Some(name)) = (p["id"].as_str(), p["name"].as_str()) {
            name_of.insert(id.to_string(), name.to_string());
        }
    }
    // 正常相依的邊：id → [id]
    let mut edges: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for n in meta["resolve"]["nodes"].as_array().into_iter().flatten() {
        let Some(id) = n["id"].as_str() else { continue };
        let normal = n["deps"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|d| {
                d["dep_kinds"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|k| k["kind"].is_null())
            })
            .filter_map(|d| d["pkg"].as_str().map(str::to_string))
            .collect();
        edges.insert(id.to_string(), normal);
    }
    let id_of = |name: &str| {
        name_of
            .iter()
            .find(|(_, n)| n.as_str() == name)
            .map(|(id, _)| id.clone())
    };
    let mut ok = true;
    for pure in PURE {
        let Some(start) = id_of(pure) else {
            eprintln!("✗ 找不到套件 {pure}");
            ok = false;
            continue;
        };
        // 廣度優先，記下怎麼走到的（報錯時列出路徑）
        let mut came: BTreeMap<String, String> = BTreeMap::new();
        let mut seen: BTreeSet<String> = BTreeSet::from([start.clone()]);
        let mut queue = VecDeque::from([start.clone()]);
        while let Some(id) = queue.pop_front() {
            for next in edges.get(&id).into_iter().flatten() {
                if !seen.insert(next.clone()) {
                    continue;
                }
                came.insert(next.clone(), id.clone());
                let name = name_of.get(next).map_or("?", String::as_str);
                if FORBIDDEN.contains(&name) {
                    let mut path = vec![name.to_string()];
                    let mut at = next.clone();
                    while let Some(prev) = came.get(&at) {
                        path.push(name_of.get(prev).cloned().unwrap_or_default());
                        at = prev.clone();
                    }
                    path.reverse();
                    eprintln!("✗ {pure} 依賴到 {name}：{}", path.join(" → "));
                    ok = false;
                }
                queue.push_back(next.clone());
            }
        }
    }
    for (pkg, banned) in PLATFORM_DIRECT {
        let Some(id) = id_of(pkg) else { continue };
        for next in edges.get(&id).into_iter().flatten() {
            let name = name_of.get(next).map_or("?", String::as_str);
            if banned.contains(&name) {
                eprintln!("✗ {pkg} 直接依賴平台 API {name}（平台 API 集中在 karastella-shell）");
                ok = false;
            }
        }
    }
    if ok {
        println!("{} 層都沒有碰到介面與平台層", PURE.len());
    }
    ok
}
