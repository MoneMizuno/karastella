//! 專案檔的容器（project-format §2、§2.1）：zip，讀的時候照上限與路徑規則**邊解邊數**（不相信標頭寫的大小）。
//!
//! - 認得的頂層：`project.json`、`source/`、`audio/`、`skins/`（保留）；其他頂層的檔案與資料夾是「看不懂的檔案」，
//!   原樣保留、計入上限（§3：存回時照寫）。
//! - 壓縮方法只收 stored 與 deflate；加密的項目、不安全的名稱、不分大小寫重複的名稱都整份拒絕。
//! - `audio/` 裡嵌入的音檔（每個最大 2 GiB）留在記憶體：播放要整份解碼，本來就要讀進來；文件的快照共用同一份（`Arc`）。
//! - 寫的時候也照同樣的上限；一律 deflate（`audio/` 用 stored：音檔已經壓縮過，再壓只花時間）。

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use unicode_normalization::UnicodeNormalization;
use zip::CompressionMethod;
use zip::write::SimpleFileOptions;

use crate::diag::ArgValue;
use crate::formats::read::ReadError;

/// 上限（project-format §2.1 的表）。
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub entries: usize,
    pub json_bytes: u64,
    pub json_depth: usize,
    pub source_bytes: u64,
    /// `source/` 全部加起來
    pub source_total: u64,
    pub audio_bytes: u64,
    pub other_bytes: u64,
    pub other_total: u64,
    pub total_bytes: u64,
    pub ratio: u64,
    pub time: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            entries: 4_096,
            json_bytes: 64 * 1024 * 1024,
            json_depth: 64,
            source_bytes: crate::formats::limits::FILE_BYTES,
            source_total: 256 * 1024 * 1024,
            audio_bytes: 2 * 1024 * 1024 * 1024,
            other_bytes: 64 * 1024 * 1024,
            other_total: 256 * 1024 * 1024,
            total_bytes: 4_608 * 1024 * 1024,
            ratio: 200,
            time: Duration::from_secs(10),
        }
    }
}

/// 設定檔的 `[advanced] unlimited_project_sources`（`settings::temporary`；只有 Studio 啟動時會打開，過期自動關）。
static UNLIMITED_SOURCES: AtomicBool = AtomicBool::new(false);

pub(crate) fn set_unlimited_sources(on: bool) {
    UNLIMITED_SOURCES.store(on, Ordering::Relaxed);
}

impl Limits {
    /// 讀寫專案檔用的上限：預設值，暫時開關打開時不檢查 `source/` 的合計（每一個檔的上限照舊）。
    #[must_use]
    pub fn current() -> Self {
        let mut l = Limits::default();
        if UNLIMITED_SOURCES.load(Ordering::Relaxed) {
            l.source_total = u64::MAX;
        }
        l
    }
}

/// 解開的容器。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Container {
    pub project_json: Vec<u8>,
    /// `source/` 裡的檔（名稱不含 `source/`）
    pub sources: BTreeMap<String, Vec<u8>>,
    /// `audio/` 裡嵌入的音檔：名稱（不含 `audio/`）與內容
    pub audio: BTreeMap<String, Arc<Vec<u8>>>,
    /// 看不懂的檔案（含 `skins/`）：完整名稱 → 內容，原樣保留
    pub others: BTreeMap<String, Vec<u8>>,
}

fn err(code: &str, args: &[(&str, ArgValue)], message: String) -> ReadError {
    ReadError {
        code: code.to_string(),
        args: args
            .iter()
            .map(|(k, v)| ((*k).to_string(), v.clone()))
            .collect(),
        at: None,
        message,
    }
}

fn bad_container(reason: &str, message: impl Into<String>) -> ReadError {
    err(
        "project.bad_container",
        &[("reason", ArgValue::from(reason))],
        message.into(),
    )
}

fn too_large(what: &str, limit: u64) -> ReadError {
    err(
        "project.too_large",
        &[
            ("what", ArgValue::from(what)),
            (
                "limit",
                ArgValue::Int(i64::try_from(limit).unwrap_or(i64::MAX)),
            ),
        ],
        format!("the project file exceeds the `{what}` limit ({limit})"),
    )
}

/// 項目名稱的檢查（§2.1「路徑」）；回傳拒絕的原因（英文，給記錄檔）。
pub fn check_entry_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("empty name".into());
    }
    if name.len() > 1_024 {
        return Err("name longer than 1024 bytes".into());
    }
    if name.contains('\\') {
        return Err("backslash in name".into());
    }
    if name.starts_with('/') || name.as_bytes().get(1) == Some(&b':') {
        return Err("absolute path or drive letter".into());
    }
    if name.chars().any(char::is_control) {
        return Err("control character in name".into());
    }
    // 資料夾項目以 / 結尾：最後一段是空的，略過
    let body = name.strip_suffix('/').unwrap_or(name);
    for seg in body.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err("empty, `.` or `..` segment".into());
        }
        if seg.len() > 255 {
            return Err("segment longer than 255 bytes".into());
        }
        crate::sandbox::check_name(seg).map_err(|e| format!("reserved or invalid segment: {e}"))?;
    }
    Ok(())
}

/// 不分大小寫比對用的鍵（NFC 後轉小寫）。
fn fold(name: &str) -> String {
    name.nfc().collect::<String>().to_lowercase()
}

/// `project.json` 的巢狀深度（字串裡的括號不算）。超過 `max` 時回 None。
pub fn json_depth(bytes: &[u8], max: usize) -> Option<usize> {
    let (mut depth, mut deepest) = (0usize, 0usize);
    let (mut in_str, mut escaped) = (false, false);
    for &b in bytes {
        if in_str {
            match (escaped, b) {
                (true, _) => escaped = false,
                (false, b'\\') => escaped = true,
                (false, b'"') => in_str = false,
                _ => {}
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' | b'[' => {
                depth += 1;
                deepest = deepest.max(depth);
                if deepest > max {
                    return None;
                }
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    Some(deepest)
}

/// 解開專案檔（位元組已經讀好；大小上限在取得位元組那一層）。
pub fn read(bytes: &[u8], limits: &Limits) -> Result<Container, ReadError> {
    let started = Instant::now();
    // 串流解出嵌入音檔的時間不算進上限（project-format §2.1）
    let mut audio_time = Duration::ZERO;
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| bad_container("not_zip", format!("not a zip archive: {e}")))?;
    if zip.len() > limits.entries {
        return Err(too_large("entries", limits.entries as u64));
    }
    let mut out = Container::default();
    let mut names = BTreeSet::new();
    let mut total = 0u64;
    let mut other_total = 0u64;
    let mut source_total = 0u64;
    let mut have_json = false;
    for i in 0..zip.len() {
        if started.elapsed().saturating_sub(audio_time) > limits.time {
            return Err(err(
                "limit.timeout",
                &[(
                    "limit",
                    ArgValue::Int(i64::try_from(limits.time.as_millis()).unwrap_or(i64::MAX)),
                )],
                "reading the project file took too long".into(),
            ));
        }
        // 先只看標頭：名稱、壓縮方法、加密
        let (name, method, encrypted, compressed, is_dir) = {
            let f = zip
                .by_index_raw(i)
                .map_err(|e| bad_container("corrupt", format!("entry {i}: {e}")))?;
            let name = std::str::from_utf8(f.name_raw())
                .map_err(|_| bad_container("bad_path", format!("entry {i}: name is not UTF-8")))?
                .to_string();
            (
                name,
                f.compression(),
                f.encrypted(),
                f.compressed_size(),
                f.is_dir(),
            )
        };
        check_entry_name(&name).map_err(|why| bad_container("bad_path", why))?;
        if !names.insert(fold(name.trim_end_matches('/'))) {
            return Err(bad_container(
                "duplicate_name",
                "two entries differ only in case or normalization",
            ));
        }
        if encrypted {
            return Err(bad_container("encrypted", "an entry is encrypted"));
        }
        if !matches!(
            method,
            CompressionMethod::Stored | CompressionMethod::Deflated
        ) {
            return Err(bad_container(
                "unsupported_method",
                format!("compression method {method:?}"),
            ));
        }
        if is_dir {
            continue;
        }
        let (kind, limit) = if name == "project.json" {
            ("json", limits.json_bytes)
        } else if name.starts_with("source/") {
            ("source", limits.source_bytes)
        } else if name.starts_with("audio/") {
            ("audio", limits.audio_bytes)
        } else {
            ("other", limits.other_bytes)
        };
        if kind == "audio" {
            // 嵌入的音檔：邊解邊數（大小、壓縮比），標頭寫的大小不拿來配置記憶體
            let audio_started = Instant::now();
            let mut f = zip
                .by_index(i)
                .map_err(|e| bad_container("corrupt", format!("entry {i}: {e}")))?;
            let mut buf = [0u8; 64 * 1024];
            let mut data = Vec::new();
            loop {
                let n = f
                    .read(&mut buf)
                    .map_err(|e| bad_container("corrupt", format!("entry {i}: {e}")))?;
                if n == 0 {
                    break;
                }
                data.extend_from_slice(&buf[..n]);
                let size = data.len() as u64;
                if size > limit {
                    return Err(too_large("entry_size", limit));
                }
                if size / compressed.max(1) > limits.ratio {
                    return Err(too_large("ratio", limits.ratio));
                }
            }
            total = total.saturating_add(data.len() as u64);
            if total > limits.total_bytes {
                return Err(too_large("total_size", limits.total_bytes));
            }
            audio_time = audio_time.saturating_add(audio_started.elapsed());
            out.audio.insert(
                name.strip_prefix("audio/").unwrap_or(&name).to_string(),
                Arc::new(data),
            );
            continue;
        }
        let mut data = Vec::new();
        {
            let f = zip
                .by_index(i)
                .map_err(|e| bad_container("corrupt", format!("entry {i}: {e}")))?;
            f.take(limit + 1)
                .read_to_end(&mut data)
                .map_err(|e| bad_container("corrupt", format!("entry {i}: {e}")))?;
        }
        let size = data.len() as u64;
        if size > limit {
            return Err(too_large(
                if kind == "json" {
                    "json_size"
                } else {
                    "entry_size"
                },
                limit,
            ));
        }
        if size > SMALL && size / compressed.max(1) > limits.ratio {
            return Err(too_large("ratio", limits.ratio));
        }
        total = total.saturating_add(size);
        if total > limits.total_bytes {
            return Err(too_large("total_size", limits.total_bytes));
        }
        match kind {
            "json" => {
                have_json = true;
                out.project_json = data;
            }
            "source" => {
                source_total = source_total.saturating_add(size);
                if source_total > limits.source_total {
                    return Err(too_large("total_size", limits.source_total));
                }
                out.sources.insert(
                    name.strip_prefix("source/").unwrap_or(&name).to_string(),
                    data,
                );
            }
            _ => {
                other_total = other_total.saturating_add(size);
                if other_total > limits.other_total {
                    return Err(too_large("total_size", limits.other_total));
                }
                out.others.insert(name, data);
            }
        }
    }
    if !have_json {
        return Err(bad_container("no_project_json", "no project.json"));
    }
    if json_depth(&out.project_json, limits.json_depth).is_none() {
        return Err(too_large("json_depth", limits.json_depth as u64));
    }
    Ok(out)
}

/// 解開後不超過這個大小的項目不看壓縮比：重複的歌詞也壓得很小，而這麼小的內容解開來沒有害處。
pub(crate) const SMALL: u64 = 1024 * 1024;

/// 壓縮之後會小到 1/100 以下嗎：這種改成不壓縮，讀的時候才不會被當成炸彈（先壓一次來量，只看夠大的）。
pub(crate) fn repetitive(data: &[u8]) -> bool {
    if data.len() as u64 <= SMALL {
        return false;
    }
    let mut probe = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let ok = probe.start_file("x", opts).is_ok() && probe.write_all(data).is_ok();
    match probe.finish() {
        Ok(c) if ok => data.len() / c.into_inner().len().max(1) >= 100,
        _ => true,
    }
}

/// 寫出容器（記憶體裡）；超過上限時回英文說明。
pub fn write(c: &Container, limits: &Limits) -> Result<Vec<u8>, String> {
    if c.audio
        .values()
        .any(|v| v.len() as u64 > limits.audio_bytes)
    {
        return Err("the embedded audio is too large".into());
    }
    if c.project_json.len() as u64 > limits.json_bytes {
        return Err("project.json is too large".into());
    }
    let sources = c.sources.values().map(|v| v.len() as u64);
    if sources.fold(0, u64::saturating_add) > limits.source_total {
        return Err("the original lyrics files are too large in total".into());
    }
    let entries = 1 + c.sources.len() + c.audio.len() + c.others.len();
    if entries > limits.entries {
        return Err("too many entries".into());
    }
    let mut seen = BTreeSet::new();
    let all = std::iter::once("project.json".to_string())
        .chain(c.sources.keys().map(|k| format!("source/{k}")))
        .chain(c.audio.keys().map(|k| format!("audio/{k}")))
        .chain(c.others.keys().cloned());
    for name in all {
        check_entry_name(&name)?;
        if !seen.insert(fold(&name)) {
            return Err(format!("duplicate entry name: {name}"));
        }
    }
    let mut buf = Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut buf);
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        let deflate = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let mut put = |name: &str, data: &[u8]| -> Result<(), String> {
            let how = if repetitive(data) { stored } else { deflate };
            z.start_file(name, how).map_err(|e| e.to_string())?;
            z.write_all(data).map_err(|e| e.to_string())
        };
        put("project.json", &c.project_json)?;
        for (k, v) in &c.sources {
            put(&format!("source/{k}"), v)?;
        }
        for (k, v) in &c.others {
            put(k, v)?;
        }
        for (k, v) in &c.audio {
            z.start_file(format!("audio/{k}"), stored)
                .map_err(|e| e.to_string())?;
            z.write_all(v).map_err(|e| e.to_string())?;
        }
        z.finish().map_err(|e| e.to_string())?;
    }
    Ok(buf.into_inner())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn original_files_have_a_total_limit() {
        let d = CompressionMethod::Stored;
        let small = Limits {
            source_total: 5,
            ..Limits::default()
        };
        let three = zip_of(&[
            ("project.json", b"{}", d),
            ("source/a.lrc", b"abc", d),
            ("source/b.lrc", b"def", d),
        ]);
        // 每一個都沒超過、加起來超過：讀不進來，也寫不出去
        let e = read(&three, &small).unwrap_err();
        assert_eq!(e.code, "project.too_large");
        let c = read(&three, &Limits::default()).unwrap();
        assert!(write(&c, &small).is_err());
        assert_eq!(Limits::default().source_total, 256 * 1024 * 1024);
        // 剛好在上限內
        let two = zip_of(&[("project.json", b"{}", d), ("source/a.lrc", b"abcde", d)]);
        assert!(read(&two, &small).is_ok());
    }

    fn zip_of(entries: &[(&str, &[u8], CompressionMethod)]) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            for (name, data, m) in entries {
                z.start_file(*name, SimpleFileOptions::default().compression_method(*m))
                    .unwrap();
                z.write_all(data).unwrap();
            }
            z.finish().unwrap();
        }
        buf.into_inner()
    }

    fn code(r: Result<Container, ReadError>) -> (String, String) {
        let e = r.unwrap_err();
        let detail = ["reason", "what"]
            .iter()
            .find_map(|k| e.args.get(*k))
            .map(|v| match v {
                ArgValue::Str(s) => s.clone(),
                ArgValue::Int(n) => n.to_string(),
            })
            .unwrap_or_default();
        (e.code, detail)
    }

    /// 資料夾的前綴只拿掉一次：原檔的名稱自己就叫 `source/…` 時不會蓋掉另一個。
    #[test]
    fn the_folder_prefix_is_removed_only_once() {
        let d = CompressionMethod::Deflated;
        let bytes = zip_of(&[
            ("project.json", b"{}", d),
            ("source/source/a.lrc", b"inner", d),
            ("source/a.lrc", b"outer", d),
        ]);
        let c = read(&bytes, &Limits::default()).expect("讀得回來");
        assert_eq!(c.sources.len(), 2);
        assert_eq!(c.sources["source/a.lrc"], b"inner");
        assert_eq!(c.sources["a.lrc"], b"outer");
    }

    #[test]
    fn roundtrip_keeps_sources_and_unknown_files() {
        let c = Container {
            project_json: br#"{"format":"karastella-project"}"#.to_vec(),
            sources: BTreeMap::from([("original.lrc".to_string(), b"[00:01.00]a".to_vec())]),
            audio: BTreeMap::from([("01 Song.flac".to_string(), Arc::new(vec![7u8; 100_000]))]),
            others: BTreeMap::from([("extra/notes.txt".to_string(), b"kept".to_vec())]),
        };
        let bytes = write(&c, &Limits::default()).unwrap();
        assert_eq!(read(&bytes, &Limits::default()).unwrap(), c);
    }

    #[test]
    fn rejects_bad_containers() {
        let d = CompressionMethod::Deflated;
        let l = Limits::default();
        assert_eq!(code(read(b"not a zip", &l)).1, "not_zip");
        assert_eq!(
            code(read(&zip_of(&[("source/a.lrc", b"x", d)]), &l)).1,
            "no_project_json"
        );
        assert_eq!(
            code(read(
                &zip_of(&[("project.json", b"{}", d), ("../evil", b"x", d)]),
                &l
            ))
            .1,
            "bad_path"
        );
        assert_eq!(
            code(read(
                &zip_of(&[("project.json", b"{}", d), ("source/CON", b"x", d)]),
                &l
            ))
            .1,
            "bad_path"
        );
        assert_eq!(
            code(read(
                &zip_of(&[
                    ("project.json", b"{}", d),
                    ("source/A.lrc", b"x", d),
                    ("source/a.lrc", b"y", d)
                ]),
                &l
            ))
            .1,
            "duplicate_name"
        );
    }

    /// 存得出去的一定打得開：內容重複到壓縮比很高的歌詞（一行兩萬個相同的字、八千個空白、好幾 MB 都一樣）。
    /// 以前存的（不管多重複都壓縮）小的也打得開。
    #[test]
    fn whatever_is_written_can_be_read_back() {
        let l = Limits::default();
        let long = "あ".repeat(20_000).into_bytes();
        let blank = format!("[00:01.00]a{}b\n", " ".repeat(8_000)).into_bytes();
        let huge = vec![b'x'; 5 * 1024 * 1024];
        for text in [&long, &blank, &huge] {
            let mut c = Container {
                project_json: b"{}".to_vec(),
                ..Container::default()
            };
            c.sources.insert("original.txt".into(), text.clone());
            c.others.insert("notes.txt".into(), text.clone());
            let back = read(&write(&c, &l).unwrap(), &l).unwrap();
            assert_eq!(back.sources, c.sources);
            assert_eq!(back.others, c.others);
        }
        let d = CompressionMethod::Deflated;
        let old = zip_of(&[
            ("project.json", b"{}", d),
            ("source/original.txt", &long, d),
        ]);
        assert_eq!(read(&old, &l).unwrap().sources["original.txt"], long);
    }

    #[test]
    fn counts_while_decompressing() {
        let d = CompressionMethod::Deflated;
        // 壓縮比極高的項目（防 zip bomb）
        let bomb = vec![0u8; 2 * 1024 * 1024];
        assert_eq!(
            code(read(
                &zip_of(&[("project.json", b"{}", d), ("x.bin", &bomb, d)]),
                &Limits::default()
            )),
            ("project.too_large".into(), "ratio".into())
        );
        // 解開後超過上限（上限調小來測）
        let l = Limits {
            json_bytes: 10,
            ..Limits::default()
        };
        assert_eq!(
            code(read(
                &zip_of(&[(
                    "project.json",
                    b"{\"aaaaaaaaaaaa\":1}",
                    CompressionMethod::Stored
                )]),
                &l
            ))
            .1,
            "json_size"
        );
        let deep = format!("{}{}", "[".repeat(70), "]".repeat(70));
        assert_eq!(
            code(read(
                &zip_of(&[("project.json", deep.as_bytes(), CompressionMethod::Stored)]),
                &Limits::default()
            ))
            .1,
            "json_depth"
        );
        let l = Limits {
            entries: 1,
            ..Limits::default()
        };
        assert_eq!(
            code(read(
                &zip_of(&[("project.json", b"{}", d), ("a", b"x", d)]),
                &l
            ))
            .1,
            "entries"
        );
    }

    #[test]
    fn depth_ignores_brackets_in_strings() {
        assert_eq!(json_depth(br#"{"a":"[[[[[\"]]"}"#, 64), Some(1));
        assert_eq!(json_depth(b"[[[]]]", 2), None);
    }
}
