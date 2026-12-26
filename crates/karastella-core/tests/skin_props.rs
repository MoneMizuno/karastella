//! 樣式包解析器的屬性測試：任何 `skin.toml` 與任何字型位元組都不崩潰，結果只有
//! 「驗證過的樣式包」或「拒絕＋原因」；驗證過的結果只含樣式包能設定的欄位，而且合乎值域。
//! 每次跑：每個屬性 256 個案例、固定種子。

use std::collections::BTreeMap;

use karastella_core::skin::{self, Skin};
use proptest::prelude::*;
use proptest::test_runner::{Config, FileFailurePersistence, RngSeed};

fn config() -> Config {
    if std::env::var_os("PROPTEST_CASES").is_some() {
        return Config::default();
    }
    Config {
        cases: 256,
        rng_seed: RngSeed::Fixed(0x736b_696e_7061_636b),
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(
            "proptest-regressions/skin_props.txt",
        ))),
        ..Config::default()
    }
}

const SEED: &str = r##"[skin]
format = 1
name = "Seed"
author = "someone"
fonts = ["fonts/A.ttf"]

[overlay]
sweep_colors = { unsung = "#FFFFFF", sung = "system:highlight" }
align = "center"
line_flow = "slots"
part_style = "dim_small"
emphasis_style = "large"
singer_chorus_color = "#112233"
singer_palette = ["#112233", "#445566"]
opacity = 70
offset_ms = 10

[overlay.fonts.main]
size = 48
weight = 700
outline = ""
shadow = "#000000"
shadow_alpha = 50
shadow_dx = 2
shadow_dy = 2

[overlay.script_font_map]
ja = ["A", "B"]

[overlay.layout]
anchor = "bottom"
margin = 48
"##;

/// 驗證過的結果：只有樣式包能設定的鍵。
fn only_skin_keys(s: &Skin) {
    let allowed = [
        "sweep_colors",
        "align",
        "sweep_easing",
        "line_flow",
        "part_style",
        "emphasis_style",
        "singer_chorus_color",
        "singer_palette",
        "window_background",
        "opacity",
        "fonts",
        "script_font_map",
        "layout",
    ];
    let o = s.overlay.as_object().expect("overlay 是表格");
    for k in o.keys() {
        assert!(allowed.contains(&k.as_str()), "多出 {k}");
    }
    if let Some(v) = o.get("opacity") {
        let n = v.as_i64().expect("整數");
        assert!((20..=100).contains(&n));
    }
    assert!(!s.name.is_empty() && !s.name.chars().any(char::is_control));
    for f in &s.fonts {
        assert!(!f.family.is_empty() && !f.family.chars().any(char::is_control));
    }
}

fn check(files: &BTreeMap<String, Vec<u8>>) {
    if let Ok(s) = skin::parse(files, &[]) {
        only_skin_keys(&s);
    }
}

/// 把種子的某一段換成隨機位元組。
fn mutate(seed: &[u8], at: usize, len: usize, junk: &[u8]) -> Vec<u8> {
    let at = at % (seed.len() + 1);
    let end = (at + len).min(seed.len());
    let mut v = seed[..at].to_vec();
    v.extend_from_slice(junk);
    v.extend_from_slice(&seed[end..]);
    v
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn random_manifests_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..2048)) {
        let mut files = BTreeMap::new();
        files.insert("skin.toml".to_owned(), bytes);
        check(&files);
    }

    #[test]
    fn mutated_manifests_never_panic(at in 0usize..2000, len in 0usize..64, junk in proptest::collection::vec(any::<u8>(), 0..64)) {
        let mut files = BTreeMap::new();
        files.insert("skin.toml".to_owned(), mutate(SEED.as_bytes(), at, len, &junk));
        files.insert("fonts/A.ttf".to_owned(), vec![0, 1, 0, 0]);
        check(&files);
    }

    #[test]
    fn random_fonts_never_panic(head in proptest::collection::vec(any::<u8>(), 0..512), magic in 0usize..4) {
        let mut font = [&[0u8, 1, 0, 0][..], b"OTTO", b"true", b"ttcf"][magic].to_vec();
        font.extend_from_slice(&head);
        let mut files = BTreeMap::new();
        files.insert("skin.toml".to_owned(), b"[skin]\nformat = 1\nname = \"x\"\nfonts = [\"f.ttf\"]\n".to_vec());
        files.insert("f.ttf".to_owned(), font);
        check(&files);
    }

    #[test]
    fn random_paths_never_panic(paths in proptest::collection::vec("[a-zA-Z0-9./\\\\:~ _-]{0,24}", 0..8)) {
        let mut files = BTreeMap::new();
        files.insert("skin.toml".to_owned(), b"[skin]\nformat = 1\nname = \"x\"\n".to_vec());
        for p in paths {
            files.insert(p, b"x".to_vec());
        }
        check(&files);
    }
}
