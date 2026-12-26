//! 模糊測試目標共用的入口。斷言＝不 panic、讀檔時間上限關掉（結果不受機器快慢影響），其餘上限照預設。
//! 和主 workspace 的回歸測試（`crates/karastella-core/tests/common/mod.rs`）走一樣的路。

use std::collections::BTreeMap;
use std::time::Duration;

use karastella_core::encoding::{self, Options};
use karastella_core::formats::read::{Limits, ReadOptions};
use karastella_core::formats::sniff::detect_with;
use karastella_core::formats::write::WriteOptions;
use karastella_core::formats::{FormatId, read_as, write_as};
use karastella_core::recognize;
use karastella_core::time::TimeContext;
use karastella_core::timecheck::check_times;
use karastella_core::validate::check_structure;

fn read_opts() -> ReadOptions {
    ReadOptions {
        limits: Limits {
            timeout: Duration::from_secs(3600),
            ..Limits::default()
        },
        ..ReadOptions::default()
    }
}

/// 一種格式：讀 → 結構檢查（reader 是全函式，ir-reference §9）→ 辨識 → 時間檢查 → 照原格式寫回。
pub fn reader(f: FormatId, data: &[u8]) {
    let Some(Ok(mut r)) = read_as(f, data, &read_opts()) else {
        return;
    };
    assert!(check_structure(&r.document).is_empty(), "{f} reader 的 IR 結構不對");
    let rec = recognize::Options {
        split: true,
        layers: true,
        ..recognize::Options::default()
    };
    let _ = recognize::run(&mut r.document, &r.origins, &rec);
    assert!(check_structure(&r.document).is_empty(), "{f} 辨識之後的 IR 結構不對");
    let _ = check_times(&r.document, TimeContext::without_audio(&r.document));
    let w = WriteOptions::from_source(&r.document, f);
    let _ = write_as(&r.document, &w, None);
}

pub fn sniff(data: &[u8]) {
    for ext in ["lrc", "srt", "vtt", "ass", "txt", ""] {
        let _ = detect_with(data, ext, Options::default());
    }
}

pub fn encoding(data: &[u8]) {
    let d = encoding::detect(data);
    let _ = encoding::decode(data, &d, true);
    let d = encoding::decide(data, Options::default());
    let _ = encoding::decode(data, &d, true);
}

pub fn project(data: &[u8]) {
    let _ = karastella_core::project::looks_like_project(data);
    let limits = karastella_core::project::Limits::default();
    let Ok(p) = karastella_core::project::read(data, &limits) else {
        return;
    };
    // 可以編輯的專案：寫回去一定讀得回來，嵌入的音檔也還在
    if p.read_only().is_none()
        && let Ok(bytes) = p.write(&limits)
    {
        let back = karastella_core::project::read(&bytes, &limits).expect("自己寫的讀得回來");
        assert_eq!(back.embedded_audio(), p.embedded_audio());
    }
}

pub fn skin_toml(data: &[u8]) {
    let mut pack = BTreeMap::new();
    pack.insert("skin.toml".to_owned(), data.to_vec());
    let _ = karastella_core::skin::parse(&pack, &[]);
}

pub fn font_scan(data: &[u8]) {
    let _ = karastella_core::fontlib::faces(data);
}

pub fn bridge(data: &[u8]) {
    for line in data.split(|&b| b == b'\n') {
        let _ = karastella_core::bridge::parse(line);
    }
}

pub fn plugin_output(data: &[u8]) {
    let opts = BTreeMap::new();
    let limits = Limits::default();
    let ctx = karastella_core::plugins::output::Context {
        format_id: "ext:fuzz:fmt",
        source_bytes: b"",
        file_name: Some("f.x"),
        read_options: &opts,
        limits: &limits,
    };
    let _ = karastella_core::plugins::output::accept_read_output(data, &ctx);
}
