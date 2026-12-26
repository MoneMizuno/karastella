//! 屬性測試與模糊測試的回歸共用的入口。

use std::time::Duration;

use karastella_core::encoding::Options;
use karastella_core::formats::read::{Limits, ReadOptions};
use karastella_core::formats::sniff::detect_with;
use karastella_core::formats::write::WriteOptions;
use karastella_core::formats::{FormatId, read_as, write_as};
use karastella_core::recognize;
use karastella_core::time::TimeContext;
use karastella_core::timecheck::check_times;
use karastella_core::validate::check_structure;

/// 讀檔選項：讀檔時間上限關掉，只看和機器無關的上限。
pub fn read_opts() -> ReadOptions {
    ReadOptions {
        limits: Limits {
            timeout: Duration::from_secs(3600),
            ..Limits::default()
        },
        ..ReadOptions::default()
    }
}

/// 一個輸入走過所有入口：sniffer、七種 reader、讀完之後的辨識、驗證、照原格式寫回。
/// 斷言：不 panic（由測試框架抓）、reader 與辨識之後的 IR 結構正確（ir-reference §9：reader 是全函式）。
pub fn exercise(bytes: &[u8]) -> Result<(), String> {
    let _ = detect_with(bytes, "lrc", Options::default());
    for f in FormatId::ORDER {
        let Some(Ok(mut r)) = read_as(f, bytes, &read_opts()) else {
            continue; // 資源上限的 ReadError 是合法的結果
        };
        let s = check_structure(&r.document);
        if !s.is_empty() {
            return Err(format!("{f} reader: {s:?}"));
        }
        let rec = recognize::Options {
            split: true,
            layers: true,
            ..recognize::Options::default()
        };
        let _ = recognize::run(&mut r.document, &r.origins, &rec);
        let s = check_structure(&r.document);
        if !s.is_empty() {
            return Err(format!("{f} after recognize: {s:?}"));
        }
        let _ = check_times(&r.document, TimeContext::without_audio(&r.document));
        // 寫出失敗（WriteError）是合法的結果；只要不 panic
        let w = WriteOptions::from_source(&r.document, f);
        let _ = write_as(&r.document, &w, None);
    }
    Ok(())
}
