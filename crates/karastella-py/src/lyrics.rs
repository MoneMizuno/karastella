//! 真實歌曲打點（SP2）的參考時間：讀逐字歌詞檔，列出主軌每個有時間標籤的字。

use karastella_core::formats::{read::ReadOptions, read_as, sniff};
use karastella_core::ir::LineKind;
use karastella_core::time::offset_of;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

const MAX_LYRIC_BYTES: u64 = 16 << 20;

/// （行序號, 有效時間毫秒, 字）
type Start = (usize, i64, String);

/// 回傳（格式名稱、[(行序號, 有效時間毫秒, 字)]）。只取主軌的歌詞行（不含資訊行），
/// 只取檔案裡寫了開始時間的字（推算出來的不算「已知正確」）。行頭後面直接接字時，第一個字的時間就是
/// 檔案裡寫的行頭（ir-reference §5.3；點毫秒、規格書的寫法都這樣寫），一樣算。
#[pyfunction]
pub fn lyric_starts(path: &str) -> PyResult<(String, Vec<Start>)> {
    let p = std::path::Path::new(path);
    let bytes = karastella_core::sandbox::read_any(p, MAX_LYRIC_BYTES)
        .map_err(|e| PyValueError::new_err(format!("讀不到歌詞檔：{e:?}")))?;
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
    let det = sniff::detect(&bytes, ext);
    let format = det
        .format
        .ok_or_else(|| PyValueError::new_err("無法辨識歌詞檔的格式"))?;
    let out = read_as(format, &bytes, &ReadOptions::default())
        .ok_or_else(|| PyValueError::new_err("這個格式沒有 reader"))?
        .map_err(|e| PyValueError::new_err(format!("讀檔失敗：{e:?}")))?;
    let doc = &out.document;
    let offset = offset_of(doc);
    let mut words = Vec::new();
    if let Some(track) = doc.main_track() {
        for (li, line) in track.lines.iter().enumerate() {
            if line.kind != LineKind::Lyric || line.marks.info {
                continue;
            }
            for (wi, w) in line.words.iter().enumerate() {
                if let Some(s) = w.start.or(if wi == 0 { line.start } else { None }) {
                    words.push((li, i64::from(s.get()) + offset, w.text.clone()));
                }
            }
        }
    }
    Ok((format.to_string(), words))
}
