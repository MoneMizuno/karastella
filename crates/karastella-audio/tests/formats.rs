//! Cargo.toml 開的每一種音訊格式都真的解得出聲音（相依套件的功能旗標要有測試覆蓋）。
//! Symphonia 是 `default-features = false`、逐一列格式；哪天少列一個（或升版時功能名稱改了），原本要等使用者開歌才發現——
//! MP3 的 ID3v2 就是這樣漏的。樣本是 `tests/fixtures/audio/` 的 0.2 秒、8 kHz 單聲道靜音（README 有產生方式）。
#![allow(clippy::unwrap_used, clippy::disallowed_methods)]

use std::path::{Path, PathBuf};

use karastella_audio::decode::decode;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/audio")
        .join(name)
}

/// （檔名, 副檔名, Cargo.toml 裡對應的功能）
const CASES: &[(&str, &str, &str)] = &[
    ("lyrics-tag.flac", "flac", "flac"),
    ("lyrics-tag.ogg", "ogg", "ogg＋vorbis"),
    ("lyrics-tag.m4a", "m4a", "isomp4＋aac"),
    ("lyrics-txxx.mp3", "mp3", "mp3"),
];

fn check(name: &str, ext: Option<&str>, feature: &str) {
    let bytes = std::fs::read(fixture(name)).unwrap();
    let d = decode(bytes, ext).unwrap_or_else(|e| panic!("{name}（功能 {feature}）解不出來：{e}"));
    assert_eq!(d.pcm.sample_rate, 8_000, "{name} 的取樣率");
    assert_eq!(d.pcm.channels, 1, "{name} 的聲道數");
    // 0.2 秒＝1600 個取樣；有損格式的開頭延遲與補白由 gapless 修掉，留一點餘裕給編碼器的區塊大小
    let frames = d.pcm.samples.len();
    assert!(
        (1_200..=2_400).contains(&frames),
        "{name} 解出 {frames} 個取樣，應該約 1600"
    );
    assert!(
        d.pcm.samples.iter().all(|s| s.is_finite()),
        "{name} 有不是數字的取樣"
    );
}

#[test]
fn every_enabled_format_decodes() {
    for (name, ext, feature) in CASES {
        check(name, Some(ext), feature);
    }
}

#[test]
fn formats_are_recognized_without_the_extension() {
    // 副檔名不對或沒有時（例：使用者改過檔名），照內容認
    for (name, _, feature) in CASES {
        check(name, None, feature);
    }
}

#[test]
fn wav_is_covered_by_the_unit_tests() {
    // WAV（功能 wav＋pcm）在 src/decode.rs 的單元測試用合成的檔逐取樣比對；這裡只確認那組測試還在
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/decode.rs"))
        .unwrap();
    assert!(src.contains("fn wav_decodes_sample_exact_from_the_first_sample"));
}
