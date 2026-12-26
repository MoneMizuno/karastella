//! 掃外掛的搜尋路徑（extension-and-abi §2.1）：不執行外掛的程式碼。
#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};

use karastella_core::plugins::{State, scan};

fn fresh(name: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("plugin-scan")
        .join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

fn plugin(dir: &Path, id: &str, extra: &str) {
    let folder = dir.join(id);
    fs::create_dir_all(&folder).unwrap();
    fs::write(
        folder.join("karastella-plugin.toml"),
        format!(
            "descriptor_version = 1\nid = \"{id}\"\nname = \"N\"\nversion = \"1\"\napi_version = 1\n{extra}\nmodule = \"p.wasm\"\n\n[[formats]]\nid = \"f\"\nname = \"F\"\nextensions = [\"ff\"]\nread = true\nwrite = true\nroundtrip = \"lossy\"\n"
        ),
    )
    .unwrap();
    // 模組檔只要存在（掃描不讀它）
    fs::write(folder.join("p.wasm"), b"").unwrap();
}

#[test]
fn scan_paths_in_order() {
    let root = fresh("order");
    let first = root.join("first");
    let second = root.join("second");
    plugin(&first, "alpha", "");
    plugin(&first, "beta", "");
    plugin(&second, "alpha", "");
    plugin(&second, "gamma", "homepage = \"x\"");
    plugin(&second, "delta", "");
    fs::remove_file(second.join("delta").join("p.wasm")).unwrap();
    fs::create_dir_all(second.join("empty")).unwrap();
    fs::write(second.join("stray.txt"), "not a plugin").unwrap();

    let s = scan(
        &[first.clone(), second.clone(), root.join("missing")],
        &["beta".to_string()],
    );
    let states: Vec<(String, &str)> = s
        .found
        .iter()
        .map(|f| {
            let name = f.folder.file_name().unwrap().to_string_lossy().into_owned();
            let st = match &f.state {
                State::Ready(_) => "ready",
                State::Disabled(_) => "disabled",
                State::Rejected(e) => e.rule,
                State::Duplicate { .. } => "duplicate",
            };
            (name, st)
        })
        .collect();
    assert_eq!(
        states,
        vec![
            ("alpha".into(), "ready"),
            ("beta".into(), "disabled"),
            ("alpha".into(), "duplicate"),
            ("delta".into(), "module"),
            ("empty".into(), "missing"),
            ("gamma".into(), "unknown_key"),
        ]
    );
    let ids: Vec<&str> = s.ready().map(|d| d.id.as_str()).collect();
    assert_eq!(ids, vec!["alpha"]);
    let codes: Vec<&str> = s.diagnostics.iter().map(|d| d.code.as_str()).collect();
    assert_eq!(
        codes,
        vec![
            "plugin.duplicate",
            "plugin.bad_descriptor",
            "plugin.bad_descriptor",
            "plugin.bad_descriptor"
        ]
    );
}
