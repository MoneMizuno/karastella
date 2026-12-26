//! Karastella 的範例格式外掛：教學用的自造格式「Example lyrics」（`.exl`）。
//!
//! 格式：第一行是 `#EXL`；之後每一行是 `分:秒.百分秒|歌詞`（例：`00:12.50|...`）。
//! 每一行只有一個時間，整行是一個單位。
//!
//! 外掛在 Wasm 裡執行，沒有任何權限：它只能讀主程式放進來的輸入、把結果放在自己的記憶體裡。
//! 這裡的 `unsafe` 只用來讀寫外掛自己的記憶體；寫錯了也只會讓這一次呼叫失敗。

use serde::Deserialize;
use serde_json::{Value, json};

static mut OUT: Vec<u8> = Vec::new();

fn set_output(bytes: Vec<u8>) {
    // 單執行緒：Wasm 外掛一次只被呼叫一個函式
    unsafe { OUT = bytes };
}

fn input<'a>(ptr: i32, len: i32) -> &'a [u8] {
    if len <= 0 {
        return &[];
    }
    unsafe { std::slice::from_raw_parts(ptr as usize as *const u8, len as usize) }
}

#[unsafe(no_mangle)]
pub extern "C" fn koto_api_version() -> i32 {
    1
}

/// 主程式放輸入用：配置 `len` 位元組，交給主程式寫入（這次呼叫結束時整個實例都丟掉）。
#[unsafe(no_mangle)]
pub extern "C" fn koto_alloc(len: i32) -> i32 {
    let buf = vec![0u8; len.max(0) as usize].into_boxed_slice();
    Box::leak(buf).as_mut_ptr() as usize as i32
}

#[unsafe(no_mangle)]
pub extern "C" fn koto_output_ptr() -> i32 {
    unsafe { (*std::ptr::addr_of!(OUT)).as_ptr() as usize as i32 }
}

#[unsafe(no_mangle)]
pub extern "C" fn koto_output_len() -> i32 {
    unsafe { (*std::ptr::addr_of!(OUT)).len() as i32 }
}

#[unsafe(no_mangle)]
pub extern "C" fn koto_sniff(
    _f: i32,
    _fl: i32,
    head: i32,
    head_len: i32,
    _e: i32,
    _el: i32,
) -> i32 {
    let head = input(head, head_len);
    let head = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head);
    if head.starts_with(b"#EXL\n") || head.starts_with(b"#EXL\r\n") || head == b"#EXL" {
        950
    } else {
        0
    }
}

/// `分:秒.百分秒` → 毫秒。
fn parse_time(s: &str) -> Option<u64> {
    let (m, rest) = s.split_once(':')?;
    let (sec, cs) = rest.split_once('.')?;
    if m.len() != 2 || sec.len() != 2 || cs.len() != 2 {
        return None;
    }
    let m: u64 = m.parse().ok()?;
    let sec: u64 = sec.parse().ok()?;
    let cs: u64 = cs.parse().ok()?;
    (sec < 60).then_some((m * 60 + sec) * 1000 + cs * 10)
}

#[unsafe(no_mangle)]
pub extern "C" fn koto_read(_f: i32, _fl: i32, data: i32, data_len: i32, _i: i32, _il: i32) -> i32 {
    // 這個範例只認 UTF-8（主程式的編碼決定在 read_input 裡，這裡示範「自己解碼」）
    let text = String::from_utf8_lossy(input(data, data_len)).into_owned();
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(&text);
    let mut lines = Vec::new();
    let mut diags = Vec::new();
    let mut next_id = 2u64; // 1 是主軌
    for (i, raw) in text.lines().enumerate() {
        let src_line = i + 1;
        if i == 0 && raw.trim_end() == "#EXL" {
            continue;
        }
        if raw.trim().is_empty() {
            continue;
        }
        let parsed = raw
            .split_once('|')
            .and_then(|(t, lyric)| Some((parse_time(t)?, lyric)))
            .filter(|(_, lyric)| !lyric.is_empty());
        match parsed {
            Some((ms, lyric)) => {
                let line_id = next_id;
                let word_id = next_id + 1;
                next_id += 2;
                lines.push(json!({
                    "id": line_id,
                    "start": ms,
                    "words": [{ "id": word_id, "text": lyric }]
                }));
            }
            None => diags.push(json!({
                "severity": "warning",
                "code": "ext.bad_line",
                "message": "this line is not `mm:ss.cc|text`; it was skipped",
                "at": { "src_line": src_line }
            })),
        }
    }
    let mut track = json!({ "id": 1, "role": "main" });
    if !lines.is_empty() {
        track["lines"] = Value::Array(lines);
    }
    let mut out = json!({
        "document": {
            "ir_version": 1,
            "meta": {},
            "tracks": [track],
            "next_id": next_id,
            "source": { "format": "a2", "encoding": "utf-8" }
        }
    });
    if !diags.is_empty() {
        out["diagnostics"] = Value::Array(diags);
    }
    set_output(out.to_string().into_bytes());
    0
}

#[derive(Deserialize)]
struct WriteInput {
    document: Doc,
    #[serde(default)]
    plugin: WriteOptions,
}

/// 描述檔宣告的寫選項（主程式會補齊預設值；沒給時照描述檔的預設）。
#[derive(Deserialize)]
struct WriteOptions {
    #[serde(default = "yes")]
    trailing_newline: bool,
}

impl Default for WriteOptions {
    fn default() -> Self {
        WriteOptions {
            trailing_newline: true,
        }
    }
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
struct Doc {
    #[serde(default)]
    meta: Meta,
    tracks: Vec<Track>,
}

#[derive(Default, Deserialize)]
struct Meta {
    #[serde(default)]
    tags: Vec<Value>,
}

#[derive(Deserialize)]
struct Track {
    id: u64,
    role: String,
    #[serde(default)]
    lines: Vec<Line>,
}

#[derive(Deserialize)]
struct Line {
    id: u64,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    start: Option<u64>,
    #[serde(default)]
    end: Option<u64>,
    #[serde(default)]
    words: Vec<Word>,
    #[serde(default)]
    singers: Option<Value>,
    #[serde(default)]
    format_attrs: Option<Value>,
}

#[derive(Deserialize)]
struct Word {
    id: u64,
    text: String,
    #[serde(default)]
    start: Option<u64>,
    #[serde(default)]
    end: Option<u64>,
    #[serde(default)]
    readings: Option<Value>,
    #[serde(default)]
    part: Option<Value>,
    #[serde(default)]
    emphasis: bool,
    #[serde(default)]
    format_attrs: Option<Value>,
}

/// 寫不出的東西（formats/README §8.3）：代碼 → IR 位置。主程式負責計數、排序與去重。
#[derive(Default)]
struct Losses(Vec<(&'static str, Vec<Value>)>);

impl Losses {
    fn add(&mut self, code: &'static str, at: Value) {
        match self.0.iter_mut().find(|(c, _)| *c == code) {
            Some((_, v)) => v.push(at),
            None => self.0.push((code, vec![at])),
        }
    }

    fn to_json(&self) -> Value {
        let list = self.0.iter();
        Value::Array(
            list.map(|(c, v)| json!({ "code": c, "positions": v }))
                .collect(),
        )
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn koto_write(_f: i32, _fl: i32, inp: i32, inp_len: i32) -> i32 {
    let parsed: Result<WriteInput, _> = serde_json::from_slice(input(inp, inp_len));
    let Ok(w) = parsed else {
        set_output(br#"{"message":"write_input could not be parsed"}"#.to_vec());
        return 1;
    };
    let mut text = String::from("#EXL\n");
    let mut row = 1u64; // 第 1 行是 `#EXL`
    let mut rows = Vec::new(); // 每個寫出的行來自 IR 的哪一行（給模擬讀回）
    let mut lost = Losses::default();
    let mut too_late = Vec::new(); // `分` 只有兩位：100 分以後寫不了
    for i in 0..w.document.meta.tags.len() {
        lost.add("loss.meta", json!({ "tag": i }));
    }
    for t in &w.document.tracks {
        let at = |l: &Line| json!({ "track": t.id, "line": l.id });
        if t.role != "main" {
            // 這個格式只有一條軌
            let code = match t.role.as_str() {
                "translation" | "romanization" => "loss.unpaired_line",
                _ => "loss.track",
            };
            for l in t
                .lines
                .iter()
                .filter(|l| l.kind.as_deref() != Some("passthrough"))
            {
                lost.add(code, at(l));
            }
            continue;
        }
        for l in &t.lines {
            if l.kind.as_deref() == Some("passthrough") {
                lost.add("loss.passthrough", at(l));
                continue;
            }
            let start = match l.start {
                Some(ms) if ms < 100 * 60 * 1000 => ms,
                Some(_) => {
                    too_late.push(at(l));
                    continue;
                }
                None => {
                    lost.add("loss.untimed", at(l));
                    continue;
                }
            };
            if l.words.is_empty() {
                // `時間|` 讀回來是壞行：沒有文字的行不寫
                lost.add("ext.empty_line", at(l));
                continue;
            }
            if start % 10 != 0 {
                lost.add("loss.rounding", at(l));
            }
            if l.end.is_some() {
                lost.add("loss.line_end", at(l));
            }
            if l.singers.is_some() {
                lost.add("loss.singer", at(l));
            }
            if l.format_attrs.is_some() {
                lost.add("loss.format_attrs", at(l));
            }
            // 整行是一個單位：單位的切分與各自的時間都寫不出
            for (i, wd) in l.words.iter().enumerate() {
                let at = json!({ "track": t.id, "line": l.id, "word": wd.id });
                if wd.start.is_some_and(|s| i > 0 || s != start) {
                    lost.add("loss.word_time", at.clone());
                }
                if i > 0 {
                    lost.add("loss.unit_boundary", at.clone());
                }
                if wd.end.is_some() {
                    lost.add("loss.word_end", at.clone());
                }
                if wd.readings.is_some() {
                    lost.add("loss.reading", at.clone());
                }
                if wd.part.is_some() {
                    lost.add("loss.part", at.clone());
                }
                if wd.emphasis {
                    lost.add("loss.emphasis", at.clone());
                }
                if wd.format_attrs.is_some() {
                    lost.add("loss.format_attrs", at);
                }
            }
            let lyric: String = l.words.iter().map(|w| w.text.as_str()).collect();
            let cs = start / 10;
            text.push_str(&format!(
                "{:02}:{:02}.{:02}|{}\n",
                cs / 6000,
                cs / 100 % 60,
                cs % 100,
                lyric
            ));
            row += 1;
            rows.push(json!({ "row": row, "line": l.id, "role": "main" }));
        }
    }
    if !too_late.is_empty() {
        // 格式寫不了的時間範圍：不是「會失去」，整份不寫
        let out = json!({ "error": { "code": "write.out_of_range", "positions": too_late } });
        set_output(out.to_string().into_bytes());
        return 0;
    }
    if !w.plugin.trailing_newline && text.ends_with('\n') {
        text.pop();
    }
    let mut out = json!({ "files": [{ "role": "main", "text": text }] });
    if !lost.0.is_empty() {
        out["losses"] = lost.to_json();
    }
    if !rows.is_empty() {
        out["lines"] = Value::Array(rows);
    }
    set_output(out.to_string().into_bytes());
    0
}
