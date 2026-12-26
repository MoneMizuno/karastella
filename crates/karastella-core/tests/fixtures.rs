//! 合成樣本（formats/README §9）。
//!
//! 掃 `tests/fixtures/formats/<格式>/` 與 `tests/fixtures/recognize/<格式>/`（自動分軌，authoring-conventions §7）：每個樣本檔配一個手寫的 `<名>.expect.toml`，以及由 bless
//! 產生、逐項確認過才提交的期望檔：`<名>.ir.json`、`<名>.diag.json`，每個寫出案例的
//! `<名>.<案例>.out`（位元組）與 `<名>.<案例>.json`（losses、notices，或 WriteError）。
//!
//! `.expect.toml`：
//! ```toml
//! format = "a2" # 期望的偵測結果；"unknown"＝認不出
//! read_as = "a2" # 選填：用這個格式讀（預設＝format）
//! roundtrip = "lossless" # 同格式往返：lossless | semantic | lossy（選填）
//! canonical = true # 規範樣本：要通過重新產生往返
//! via = ["spec"] # 換格式往返：寫成這些格式再讀回來，用換格式的比對（README §6；losses 列的不比）
//! recognize = ["split"] # 讀完之後的辨識（info、prefix、split、layers）：`<名>.rec.json` 是辨識結果，`.ir.json` 是辨識之後的 IR，之後各步都用辨識之後的
//! [[write]]
//! id = "spec" # 輸出檔名的一部分
//! to = "spec"
//! # 選填：reading = "ruby"|"none"、offset = "keep"|"apply"、decimals = "auto"|0～3、
//! # encoding、bom、newline = "lf"|"crlf"|"cr"、guard_space、trailing_space = "keep"|"strip"|"add"、
//! # prefix = "keep"|"rebuild"|"none"、fix_player、emphasis_bold、
//! # reading 另有 "dual_line"|"both"、translation = "inline"|"separate"|"none"、dual_fold、
//! # layout = "same"|"separate"（字幕格式的翻譯與假名行）
//! # （另存的翻譯檔存成 `<名>.<案例>.<後綴>.out`）
//! ```
//!
//! 平常只比、不寫；設 `KARASTELLA_BLESS=1`（`cargo xtask bless`）時把實際結果寫回期望檔。

#![allow(clippy::disallowed_methods, clippy::disallowed_types)] // 測試讀寫倉庫裡的樣本，不經產品的沙箱

use std::fs;
use std::path::{Path, PathBuf};

use karastella_core::compare::{
    CompareOptions, RoundtripError, compare, roundtrip as via_roundtrip,
};
use karastella_core::diag::Location;
use karastella_core::encoding::parse_label;
use karastella_core::formats::read::ReadOptions;
use karastella_core::formats::sniff::detect;
use karastella_core::formats::write::{
    AssKaraoke, AssStyles, Decimals, LineEnding, OffsetOutput, PrefixOutput, ReadingOutput,
    SubtitleLayout, TrailingSpace, TranslationOutput, WriteOptions,
};
use karastella_core::formats::{FormatId, read_as, write_as};

fn read_as_(
    bytes: &[u8],
    format: FormatId,
    opts: &ReadOptions,
) -> Result<karastella_core::formats::read::ReadOutput, karastella_core::formats::read::ReadError> {
    read_as(format, bytes, opts).expect("這個格式有 reader")
}

/// 讀回來；有辨識的樣本讀回來也照同樣的設定辨識（README §8.4 的讀回來的辨識）。
fn reread(bytes: &[u8], format: FormatId, rec: Option<&recognize::Options>) -> Document {
    let mut out = read_as_(bytes, format, &ReadOptions::default()).expect("讀回來");
    if let Some(o) = rec {
        recognize::run(&mut out.document, &out.origins, o);
    }
    out.document
}

fn write_as_(
    doc: &Document,
    opts: &WriteOptions,
    original: Option<&[u8]>,
) -> Result<karastella_core::formats::write::WriteOutput, karastella_core::formats::write::WriteError>
{
    write_as(doc, opts, original).expect("這個格式有 writer")
}
use karastella_core::ir::{Document, LineKind, Ms, TrackRole};
use karastella_core::recognize;
use serde_json::{Value, json};

fn bless() -> bool {
    std::env::var_os("KARASTELLA_BLESS").is_some()
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

fn format_id(s: &str) -> Option<FormatId> {
    FormatId::ORDER.iter().copied().find(|f| f.as_str() == s)
}

/// 期望檔、樣本以外的檔不是樣本。
fn is_sample(p: &Path) -> bool {
    let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    !(n.ends_with(".json") || n.ends_with(".toml") || n.ends_with(".out") || n.starts_with('.'))
}

/// 一次跑的結果。
struct Run {
    failures: Vec<String>,
    blessed: Vec<String>,
}

impl Run {
    /// 和期望檔比；bless 時寫回。
    fn expect_bytes(&mut self, case: &str, path: &Path, actual: &[u8]) {
        let current = fs::read(path).ok();
        if current.as_deref() == Some(actual) {
            return;
        }
        if bless() {
            fs::write(path, actual).expect("寫期望檔");
            self.blessed.push(path.display().to_string());
            return;
        }
        match current {
            None => self
                .failures
                .push(format!("{case}: missing {}", path.display())),
            Some(cur) => {
                let at = cur
                    .iter()
                    .zip(actual)
                    .position(|(a, b)| a != b)
                    .unwrap_or(cur.len().min(actual.len()));
                let around = |b: &[u8]| {
                    let s = at.saturating_sub(40);
                    let e = (at + 40).min(b.len());
                    String::from_utf8_lossy(&b[s..e]).into_owned()
                };
                self.failures.push(format!(
                    "{case}: {} differs at byte {at}\n  expected: {:?}\n  actual:   {:?}",
                    path.display(),
                    around(&cur),
                    around(actual)
                ));
            }
        }
    }

    fn expect_json(&mut self, case: &str, path: &Path, actual: &Value, strip: fn(&mut Value)) {
        let mut text = serde_json::to_string_pretty(actual).expect("JSON");
        text.push('\n');
        let current: Option<Value> = fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok());
        let same = current.as_ref().is_some_and(|c| {
            let (mut a, mut b) = (c.clone(), actual.clone());
            strip(&mut a);
            strip(&mut b);
            a == b
        });
        if same {
            return;
        }
        if bless() {
            fs::write(path, text).expect("寫期望檔");
            self.blessed.push(path.display().to_string());
            return;
        }
        match current {
            None => self
                .failures
                .push(format!("{case}: missing {}", path.display())),
            Some(mut c) => {
                let mut a = actual.clone();
                strip(&mut c);
                strip(&mut a);
                let (ptr, x, y) = first_diff(&c, &a, String::new());
                self.failures.push(format!(
                    "{case}: {} differs at {ptr}\n  expected: {x}\n  actual:   {y}",
                    path.display()
                ));
            }
        }
    }
}

/// 第一個不同的 JSON 指標與兩邊的值。
fn first_diff(a: &Value, b: &Value, at: String) -> (String, String, String) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let mut keys: Vec<&String> = x.keys().chain(y.keys()).collect();
            keys.sort();
            keys.dedup();
            for k in keys {
                match (x.get(k), y.get(k)) {
                    (Some(p), Some(q)) if p == q => {}
                    (Some(p), Some(q)) => return first_diff(p, q, format!("{at}/{k}")),
                    (p, q) => return (format!("{at}/{k}"), show(p), show(q)),
                }
            }
        }
        (Value::Array(x), Value::Array(y)) => {
            for (i, (p, q)) in x.iter().zip(y).enumerate() {
                if p != q {
                    return first_diff(p, q, format!("{at}/{i}"));
                }
            }
            if x.len() != y.len() {
                return (
                    format!("{at} (length)"),
                    x.len().to_string(),
                    y.len().to_string(),
                );
            }
        }
        _ => {}
    }
    (at, a.to_string(), b.to_string())
}

fn show(v: Option<&Value>) -> String {
    v.map_or("(none)".into(), |v| v.to_string())
}

/// IR 不比的部分（ir-reference §10）：raw、reading_raw、source 的 sha256 與 file_name。
fn strip_ir(v: &mut Value) {
    match v {
        Value::Object(m) => {
            m.remove("raw");
            m.remove("sha256");
            m.remove("file_name");
            if let Some(Value::Object(fa)) = m.get_mut("format_attrs") {
                fa.remove("reading_raw");
                fa.remove("reading_raw_basis");
                if fa.is_empty() {
                    m.remove("format_attrs");
                }
            }
            for x in m.values_mut() {
                strip_ir(x);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(strip_ir),
        _ => {}
    }
}

fn no_strip(_: &mut Value) {}

/// 診斷：不比 message。
fn diag_json(list: &[karastella_core::diag::Diagnostic]) -> Value {
    Value::Array(
        list.iter()
            .map(|d| {
                let mut v = serde_json::to_value(d).expect("JSON");
                if let Value::Object(m) = &mut v {
                    m.remove("message");
                }
                v
            })
            .collect(),
    )
}

/// 清掉 raw（README §6 的重新產生往返；lrc-family §11）。
fn strip_raw(doc: &mut Document) {
    for t in &mut doc.tracks {
        for l in &mut t.lines {
            if l.kind == LineKind::Lyric {
                l.raw = None;
            }
            l.format_attrs.remove("reading_raw");
            l.format_attrs.remove("reading_raw_basis");
        }
    }
    for t in &mut doc.meta.tags {
        t.raw = None;
    }
    if let Some(o) = &mut doc.meta.offset {
        o.raw = None;
    }
    if let Some(s) = &mut doc.source {
        s.unedited = false;
    }
}

/// 寫出案例的編輯（模擬 Studio 只改時間，README §10.7：raw 清掉、模板留著）：
/// `shift`＝所有時間加幾毫秒；`set_start`、`set_end`＝`[[行, 單位, 毫秒]]`、`set_head`＝`[[行, 毫秒]]`（毫秒 -1＝拿掉）；
/// `to_simultaneous`＝`[行, …]`（移到同時歌詞軌）；`set_part`＝`[[行, 單位, "backing"]]`（聲部，"none"＝拿掉）、
/// `set_emphasis`＝`[[行, 單位]]`（標成強調）——模擬 Studio 標聲部與強調；`set_title`＝"標題"（模擬「編輯曲目資訊」
/// 改標題：照 ir-reference §4.2 改同一族第一個標籤的值、清 raw，沒有就新增）；`set_singers`＝`[[行, ["名字", …]]]`
/// （照名字找演唱者表；改了演唱者的行清掉 singer_prefix，ir-reference §4.5）。
fn edit(doc: &Document, case: &toml::Table) -> Result<Option<Document>, String> {
    let shift = case.get("shift").and_then(toml::Value::as_integer);
    let list = |key: &str| -> Result<Vec<(usize, usize, i64)>, String> {
        let Some(v) = case.get(key) else {
            return Ok(Vec::new());
        };
        let arr = v.as_array().ok_or(format!("{key}: not an array"))?;
        arr.iter()
            .map(|x| {
                let t = x.as_array().filter(|t| t.len() == 3);
                let n: Vec<i64> = t
                    .map(|t| t.iter().filter_map(toml::Value::as_integer).collect())
                    .unwrap_or_default();
                match n.as_slice() {
                    [li, wi, ms] => Ok((
                        usize::try_from(*li).map_err(|e| e.to_string())?,
                        usize::try_from(*wi).map_err(|e| e.to_string())?,
                        *ms,
                    )),
                    _ => Err(format!("{key}: entries are [line, word, ms]")),
                }
            })
            .collect()
    };
    let (starts, ends) = (list("set_start")?, list("set_end")?);
    // set_head：改行頭（Line.start），每項 [行, 毫秒]
    let heads: Vec<(usize, i64)> = match case.get("set_head") {
        None => Vec::new(),
        Some(v) => v
            .as_array()
            .ok_or("set_head: not an array")?
            .iter()
            .map(|x| {
                let n: Vec<i64> = x
                    .as_array()
                    .map(|t| t.iter().filter_map(toml::Value::as_integer).collect())
                    .unwrap_or_default();
                match n.as_slice() {
                    [li, ms] => Ok((usize::try_from(*li).map_err(|e| e.to_string())?, *ms)),
                    _ => Err("set_head: entries are [line, ms]".to_string()),
                }
            })
            .collect::<Result<_, String>>()?,
    };
    // to_simultaneous：把主軌的這些行（照讀出來的順序，從 0 起）移到同時歌詞軌——模擬 Studio 的「移到軌」
    // （design/studio-ui §1.9）；配對到前面最近一個沒移走的主軌歌詞行，沒有就不配對（「第一行之前」）
    let to_sim: Vec<usize> = match case.get("to_simultaneous") {
        None => Vec::new(),
        Some(v) => v
            .as_array()
            .ok_or("to_simultaneous: not an array")?
            .iter()
            .map(|x| {
                x.as_integer()
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| "to_simultaneous: entries are line indices".to_string())
            })
            .collect::<Result<_, String>>()?,
    };
    // set_part：[行, 單位, 聲部]；set_emphasis：[行, 單位]
    let pair = |x: &toml::Value| -> Option<(usize, usize)> {
        let t = x.as_array()?;
        let li = usize::try_from(t.first()?.as_integer()?).ok()?;
        let wi = usize::try_from(t.get(1)?.as_integer()?).ok()?;
        Some((li, wi))
    };
    let parts: Vec<(usize, usize, Option<karastella_core::ir::Part>)> = match case.get("set_part") {
        None => Vec::new(),
        Some(v) => v
            .as_array()
            .ok_or("set_part: not an array")?
            .iter()
            .map(|x| {
                let (li, wi) = pair(x).ok_or("set_part: entries are [line, word, part]")?;
                let name = x
                    .as_array()
                    .and_then(|t| t.get(2))
                    .and_then(toml::Value::as_str)
                    .ok_or("set_part: entries are [line, word, part]")?;
                let part = if name == "none" {
                    None
                } else {
                    Some(
                        serde_json::from_value(json!(name))
                            .map_err(|_| format!("set_part: unknown part {name}"))?,
                    )
                };
                Ok((li, wi, part))
            })
            .collect::<Result<_, String>>()?,
    };
    let emph: Vec<(usize, usize)> = match case.get("set_emphasis") {
        None => Vec::new(),
        Some(v) => v
            .as_array()
            .ok_or("set_emphasis: not an array")?
            .iter()
            .map(|x| pair(x).ok_or_else(|| "set_emphasis: entries are [line, word]".to_string()))
            .collect::<Result<_, String>>()?,
    };
    let title = case.get("set_title").and_then(toml::Value::as_str);
    let singers: Vec<(usize, Vec<String>)> = match case.get("set_singers") {
        None => Vec::new(),
        Some(v) => v
            .as_array()
            .ok_or("set_singers: not an array")?
            .iter()
            .map(|x| {
                let t = x
                    .as_array()
                    .ok_or("set_singers: entries are [line, [names]]")?;
                let li = t
                    .first()
                    .and_then(toml::Value::as_integer)
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or("set_singers: entries are [line, [names]]")?;
                let names = t
                    .get(1)
                    .and_then(toml::Value::as_array)
                    .ok_or("set_singers: entries are [line, [names]]")?
                    .iter()
                    .filter_map(|n| n.as_str().map(String::from))
                    .collect();
                Ok((li, names))
            })
            .collect::<Result<_, String>>()?,
    };
    if shift.is_none()
        && title.is_none()
        && singers.is_empty()
        && parts.is_empty()
        && emph.is_empty()
        && starts.is_empty()
        && ends.is_empty()
        && heads.is_empty()
        && to_sim.is_empty()
    {
        return Ok(None);
    }
    let mut d = doc.clone();
    if let Some(t) = title {
        use karastella_core::ir::{MetaTag, TagOrigin};
        let (origin, key) = match d.source.as_ref().map(|s| s.format.as_str()) {
            Some("ass") => (TagOrigin::Ass, "Title"),
            Some("spec") => (TagOrigin::Spec, "Title"),
            _ => (TagOrigin::Lrc, "ti"),
        };
        d.meta.title = Some(t.to_string());
        match d
            .meta
            .tags
            .iter_mut()
            .find(|g| g.origin == origin && g.key.eq_ignore_ascii_case(key))
        {
            Some(g) => {
                g.value = t.to_string();
                g.raw = None;
            }
            None => d.meta.tags.push(
                serde_json::from_value::<MetaTag>(json!({
                    "key": key, "value": t, "origin": origin
                }))
                .map_err(|e| e.to_string())?,
            ),
        }
    }
    let mv = |m: &mut Option<Ms>, by: i64| {
        if let Some(v) = *m {
            *m = Ms::try_from(i64::from(v.get()) + by).ok();
        }
    };
    let ms = |v: i64| (v >= 0).then(|| Ms::try_from(v).ok()).flatten();
    let main = d
        .tracks
        .iter()
        .position(|t| t.role == TrackRole::Main)
        .ok_or("no main track")?;
    let mut touched: Vec<usize> = Vec::new();
    if let Some(by) = shift {
        for l in &mut d.tracks[main].lines {
            mv(&mut l.start, by);
            mv(&mut l.end, by);
            mv(&mut l.reading_end, by);
            for w in &mut l.words {
                mv(&mut w.start, by);
                mv(&mut w.end, by);
                for r in &mut w.readings {
                    for sg in &mut r.segments {
                        mv(&mut sg.start, by);
                    }
                }
            }
        }
        touched.extend(0..d.tracks[main].lines.len());
    }
    let lines = &mut d.tracks[main].lines;
    for (li, wi, v) in starts {
        let w = lines
            .get_mut(li)
            .and_then(|l| l.words.get_mut(wi))
            .ok_or(format!("set_start: no word {li}/{wi}"))?;
        w.start = ms(v);
        touched.push(li);
    }
    for (li, v) in heads {
        let l = lines.get_mut(li).ok_or(format!("set_head: no line {li}"))?;
        l.start = ms(v);
        touched.push(li);
    }
    for (li, names) in singers {
        let ids: Vec<karastella_core::ir::Id> = names
            .iter()
            .map(|n| {
                d.singers
                    .iter()
                    .find(|s| s.name == *n)
                    .map(|s| s.id)
                    .ok_or(format!("set_singers: no singer {n}"))
            })
            .collect::<Result<_, String>>()?;
        let l = d.tracks[main]
            .lines
            .get_mut(li)
            .ok_or(format!("set_singers: no line {li}"))?;
        l.singers = ids;
        l.singer_prefix = None;
        touched.push(li);
    }
    let lines = &mut d.tracks[main].lines;
    for (li, wi, part) in parts {
        let w = lines
            .get_mut(li)
            .and_then(|l| l.words.get_mut(wi))
            .ok_or(format!("set_part: no word {li}/{wi}"))?;
        w.part = part;
        touched.push(li);
    }
    for (li, wi) in emph {
        let w = lines
            .get_mut(li)
            .and_then(|l| l.words.get_mut(wi))
            .ok_or(format!("set_emphasis: no word {li}/{wi}"))?;
        w.emphasis = true;
        touched.push(li);
    }
    for (li, wi, v) in ends {
        let w = lines
            .get_mut(li)
            .and_then(|l| l.words.get_mut(wi))
            .ok_or(format!("set_end: no word {li}/{wi}"))?;
        w.end = ms(v);
        touched.push(li);
    }
    for li in touched {
        if lines[li].kind == LineKind::Lyric {
            lines[li].raw = None;
        }
    }
    if !to_sim.is_empty() {
        let main_lines = std::mem::take(&mut d.tracks[main].lines);
        let mut kept = Vec::new();
        let mut moved = Vec::new();
        let mut last_lyric: Option<karastella_core::ir::Id> = None;
        for (i, mut l) in main_lines.into_iter().enumerate() {
            if to_sim.contains(&i) {
                l.pair = last_lyric;
                moved.push(l);
            } else {
                if l.kind == LineKind::Lyric {
                    last_lyric = Some(l.id);
                }
                kept.push(l);
            }
        }
        if moved.len() != to_sim.len() {
            return Err("to_simultaneous: no such line".into());
        }
        d.tracks[main].lines = kept;
        let id = d.next_id;
        d.next_id = karastella_core::ir::Id::new(id.get() + 1).ok_or("ids exhausted")?;
        let mut t: karastella_core::ir::Track = serde_json::from_value(json!({
            "id": id.get(), "role": "simultaneous"
        }))
        .map_err(|e| e.to_string())?;
        t.lines = moved;
        d.tracks.push(t);
    }
    if let Some(s) = &mut d.source {
        s.unedited = false;
    }
    Ok(Some(d))
}

/// 一個寫出案例的寫檔選項。
fn write_options(doc: &Document, case: &toml::Table) -> Result<WriteOptions, String> {
    let s = |k: &str| case.get(k).and_then(|v| v.as_str());
    let to = s("to")
        .and_then(format_id)
        .ok_or("write.to missing or unknown")?;
    let mut o = WriteOptions::from_source(doc, to);
    if let Some(v) = s("reading") {
        o.reading = match v {
            "ruby" => ReadingOutput::Ruby,
            "dual_line" => ReadingOutput::DualLine,
            "both" => ReadingOutput::Both,
            "none" => ReadingOutput::None,
            _ => return Err(format!("unknown reading {v}")),
        };
    }
    if let Some(v) = s("translation") {
        o.translation = match v {
            "inline" => TranslationOutput::Inline,
            "separate" => TranslationOutput::Separate,
            "none" => TranslationOutput::None,
            _ => return Err(format!("unknown translation {v}")),
        };
    }
    if let Some(b) = case.get("reading_bracket").and_then(toml::Value::as_bool) {
        o.reading_bracket = b;
    }
    if let Some(b) = case.get("dual_fold").and_then(toml::Value::as_bool) {
        o.dual_fold = b;
    }
    if let Some(v) = s("layout") {
        o.subtitle_layout = match v {
            "same" => SubtitleLayout::Same,
            "separate" => SubtitleLayout::Separate,
            _ => return Err(format!("unknown layout {v}")),
        };
    }
    if let Some(v) = s("offset") {
        o.offset = if v == "apply" {
            OffsetOutput::Apply
        } else {
            OffsetOutput::KeepTag
        };
    }
    match case.get("decimals") {
        Some(toml::Value::Integer(n)) => {
            o.decimals = Decimals::Fixed(u8::try_from(*n).map_err(|_| "decimals")?);
        }
        Some(_) => o.decimals = Decimals::Auto,
        None => {}
    }
    if let Some(v) = s("encoding") {
        o.encoding = parse_label(v).ok_or("unknown encoding")?;
    }
    if let Some(b) = case.get("bom").and_then(toml::Value::as_bool) {
        o.bom = b;
    }
    if let Some(v) = s("newline") {
        o.newline = match v {
            "crlf" => LineEnding::Crlf,
            "cr" => LineEnding::Cr,
            _ => LineEnding::Lf,
        };
    }
    if let Some(b) = case.get("guard_space").and_then(toml::Value::as_bool) {
        o.guard_space = b;
    }
    if let Some(b) = case.get("fix_player").and_then(toml::Value::as_bool) {
        o.fix_player = b;
    }
    if let Some(b) = case.get("emphasis_bold").and_then(toml::Value::as_bool) {
        o.emphasis_bold = b;
    }
    if let Some(b) = case.get("lang_tags").and_then(toml::Value::as_bool) {
        o.lang_tags = b;
    }
    if let Some(v) = s("ass_styles") {
        o.ass_styles = if v == "tool" {
            AssStyles::Tool
        } else {
            AssStyles::Keep
        };
    }
    if let Some(v) = s("ass_karaoke") {
        o.ass_karaoke = match v {
            "kf" => AssKaraoke::Kf,
            "k" => AssKaraoke::K,
            "ko" => AssKaraoke::Ko,
            _ => AssKaraoke::Keep,
        };
    }
    if let Some(v) = s("trailing_space") {
        o.trailing_space = match v {
            "strip" => TrailingSpace::Strip,
            "add" => TrailingSpace::Add,
            _ => TrailingSpace::Keep,
        };
    }
    if let Some(v) = s("prefix") {
        o.prefix = match v {
            "rebuild" => PrefixOutput::Rebuild,
            "none" => PrefixOutput::None,
            _ => PrefixOutput::Keep,
        };
    }
    Ok(o)
}

fn locs(v: &[Location]) -> Value {
    serde_json::to_value(v).expect("JSON")
}

fn check(sample: &Path, run: &mut Run) {
    let case = sample
        .strip_prefix(root())
        .unwrap_or(sample)
        .display()
        .to_string()
        .replace('\\', "/");
    let dir = sample.parent().expect("資料夾");
    let file = sample.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let stem = sample.file_stem().and_then(|n| n.to_str()).unwrap_or(file);
    let at = |suffix: &str| dir.join(format!("{stem}{suffix}"));
    let Ok(expect_text) = fs::read_to_string(at(".expect.toml")) else {
        run.failures
            .push(format!("{case}: missing {stem}.expect.toml"));
        return;
    };
    let expect: toml::Table = match expect_text.parse() {
        Ok(t) => t,
        Err(e) => {
            run.failures.push(format!("{case}: bad expect.toml: {e}"));
            return;
        }
    };
    let bytes = fs::read(sample).expect("讀樣本");
    let ext = sample.extension().and_then(|e| e.to_str()).unwrap_or("");
    check_bytes(&case, dir, stem, &bytes, ext, &expect, run);
}

/// 一個樣本（檔案或照配方產生的位元組）跑全部的檢查；期望檔是 `dir/<stem><後綴>`。
#[allow(clippy::too_many_lines)]
fn check_bytes(
    case: &str,
    dir: &Path,
    stem: &str,
    bytes: &[u8],
    ext: &str,
    expect: &toml::Table,
    run: &mut Run,
) {
    let at = |suffix: &str| dir.join(format!("{stem}{suffix}"));
    // 1. 偵測
    let detected = detect(bytes, ext)
        .format
        .map_or("unknown", FormatId::as_str);
    let want = expect.get("format").and_then(|v| v.as_str()).unwrap_or("");
    if detected != want {
        run.failures
            .push(format!("{case}: detected {detected}, expected {want}"));
    }
    let read_as = expect
        .get("read_as")
        .and_then(|v| v.as_str())
        .unwrap_or(want);
    let Some(format) = format_id(read_as) else {
        return;
    };
    // 2. 讀（`read_error`：期望讀檔失敗的代碼，例：資源上限）
    let want_error = expect.get("read_error").and_then(|v| v.as_str());
    // `limits`：覆寫資源上限（例：用小的上限測展開出來的行與單位數，不必真的產生兩百萬個單位）
    let mut read_opts = ReadOptions::default();
    // 牆鐘的時間上限是保險（formats/README §3），不是這些樣本要測的：慢的機器跑除錯版讀上限邊緣的 10 萬行會剛好
    // 卡在 2 秒（例如較舊的雙核心電腦，021-limits 會時好時壞）。樣本一律放寬；計時本身由 formats::read 的單元測試守住
    read_opts.limits.timeout = std::time::Duration::from_secs(120);
    if let Some(l) = expect.get("limits").and_then(|v| v.as_table()) {
        let n = |k: &str| {
            l.get(k)
                .and_then(toml::Value::as_integer)
                .and_then(|x| usize::try_from(x).ok())
        };
        let lim = &mut read_opts.limits;
        lim.line_count = n("line_count").unwrap_or(lim.line_count);
        lim.unit_count = n("unit_count").unwrap_or(lim.unit_count);
        lim.line_bytes = n("line_bytes").unwrap_or(lim.line_bytes);
        lim.diags_per_code = n("diags_per_code").unwrap_or(lim.diags_per_code);
    }
    let out = match (read_as_(bytes, format, &read_opts), want_error) {
        (Ok(o), None) => o,
        (Err(e), Some(w)) if e.code == w => return,
        (Ok(_), Some(w)) => {
            run.failures
                .push(format!("{case}: expected ReadError {w}, but it read"));
            return;
        }
        (Err(e), _) => {
            run.failures.push(format!("{case}: ReadError {}", e.code));
            return;
        }
    };
    // `check_ir = false`：IR 太大、不存期望檔（例：診斷數量上限的樣本）
    let check_ir = expect.get("check_ir").and_then(toml::Value::as_bool) != Some(false);
    run.expect_json(
        case,
        &at(".diag.json"),
        &diag_json(&out.diagnostics),
        no_strip,
    );
    let mut doc = out.document;
    // 2b. 讀完之後的辨識
    let rec: Vec<String> = expect
        .get("recognize")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let rec_opts = (!rec.is_empty()).then(|| recognize::Options {
        info: rec.iter().any(|r| r == "info"),
        prefix: rec.iter().any(|r| r == "prefix"),
        split: rec.iter().any(|r| r == "split"),
        layers: rec.iter().any(|r| r == "layers"),
        ..recognize::Options::default()
    });
    if let Some(opts) = &rec_opts {
        let r = recognize::run(&mut doc, &out.origins, opts);
        let s = karastella_core::validate::check_structure(&doc);
        if !s.is_empty() {
            run.failures
                .push(format!("{case}: structure after recognition: {s:?}"));
        }
        let report = json!({
            "items": serde_json::to_value(&r.items).expect("JSON"),
            "diagnostics": diag_json(&r.diagnostics),
        });
        run.expect_json(case, &at(".rec.json"), &report, no_strip);
        let ir = serde_json::to_value(&doc).expect("JSON");
        run.expect_json(case, &at(".ir.json"), &ir, strip_ir);
    } else if check_ir {
        let ir = serde_json::to_value(&doc).expect("JSON");
        run.expect_json(case, &at(".ir.json"), &ir, strip_ir);
    }
    check_doc(
        case,
        &at,
        &doc,
        format,
        Some(bytes),
        rec_opts.as_ref(),
        expect,
        run,
    );
}

/// 讀進來（或直接給的 IR）之後的檢查：同格式往返、重新產生往返、換格式往返、寫出案例。
/// `bytes`：原檔的位元組（IR 當來源時沒有，同格式往返只能比 semantic、lossy）。
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn check_doc(
    case: &str,
    at: &dyn Fn(&str) -> PathBuf,
    doc: &Document,
    format: FormatId,
    bytes: Option<&[u8]>,
    rec_opts: Option<&recognize::Options>,
    expect: &toml::Table,
    run: &mut Run,
) {
    // 3. 同格式往返（關掉原檔位元組捷徑）
    if let Some(level) = expect.get("roundtrip").and_then(|v| v.as_str()) {
        roundtrip(case, doc, bytes, format, level, rec_opts, run);
    }
    // 4. 重新產生往返
    if expect.get("canonical").and_then(toml::Value::as_bool) == Some(true) {
        let mut stripped = doc.clone();
        strip_raw(&mut stripped);
        let opts = WriteOptions::from_source(&stripped, format);
        match write_as_(&stripped, &opts, None) {
            Ok(w) => {
                let back = reread(&w.files[0].bytes, format, rec_opts);
                let diffs = compare(doc, &back, &CompareOptions::default());
                if !diffs.is_empty() {
                    run.failures.push(format!(
                        "{case}: regenerated roundtrip: {}",
                        diffs.join("; ")
                    ));
                }
            }
            Err(e) => run.failures.push(format!(
                "{case}: regenerated roundtrip: WriteError {}",
                e.code
            )),
        }
    }
    // 4b. 換格式往返
    let vias = expect
        .get("via")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    for v in vias {
        let Some(via) = v.as_str().and_then(format_id) else {
            run.failures.push(format!("{case}: unknown via {v}"));
            continue;
        };
        // 寫法、讀回來與比對的設定和 CLI 的 roundtrip 共用（compare::roundtrip；README §6）
        match via_roundtrip(doc, format, via, rec_opts) {
            Ok(r) if r.diffs.is_empty() => {}
            Ok(r) => run
                .failures
                .push(format!("{case}: via {via}: {}", r.diffs.join("; "))),
            Err(RoundtripError::Write(e)) => run
                .failures
                .push(format!("{case}: via {via}: WriteError {}", e.code)),
            Err(e) => run.failures.push(format!("{case}: via {via}: {e:?}")),
        }
    }
    // 5. 寫出案例
    let cases = expect
        .get("write")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    for c in cases {
        let Some(c) = c.as_table() else {
            continue;
        };
        let id = c.get("id").and_then(|v| v.as_str()).unwrap_or("w");
        let name = format!("{case} [{id}]");
        let edited = match edit(doc, c) {
            Ok(d) => d,
            Err(e) => {
                run.failures.push(format!("{name}: {e}"));
                continue;
            }
        };
        let doc = edited.as_ref().unwrap_or(doc);
        let opts = match write_options(doc, c) {
            Ok(o) => o,
            Err(e) => {
                run.failures.push(format!("{name}: {e}"));
                continue;
            }
        };
        match write_as_(doc, &opts, None) {
            Ok(w) => {
                run.expect_bytes(&name, &at(&format!(".{id}.out")), &w.files[0].bytes);
                // 另存的翻譯檔：`<名>.<案例>.<後綴>.out`
                for f in &w.files[1..] {
                    let suffix = f.suffix.clone().unwrap_or_default();
                    run.expect_bytes(&name, &at(&format!(".{id}.{suffix}.out")), &f.bytes);
                }
                let losses: Vec<Value> = w
                    .losses
                    .iter()
                    .map(|l| json!({"code": l.code, "count": l.count, "positions": locs(&l.positions)}))
                    .collect();
                let report = json!({
                    "ext": w.files[0].ext,
                    "losses": losses,
                    "notices": diag_json(&w.notices),
                });
                run.expect_json(&name, &at(&format!(".{id}.json")), &report, no_strip);
            }
            Err(e) => {
                let report =
                    json!({"error": e.code, "args": e.args, "positions": locs(&e.positions)});
                run.expect_json(&name, &at(&format!(".{id}.json")), &report, no_strip);
            }
        }
    }
}

fn roundtrip(
    case: &str,
    doc: &Document,
    bytes: Option<&[u8]>,
    format: FormatId,
    level: &str,
    rec: Option<&recognize::Options>,
    run: &mut Run,
) {
    let opts = WriteOptions::from_source(doc, format);
    let w = match write_as_(doc, &opts, None) {
        Ok(w) => w,
        Err(e) => {
            run.failures
                .push(format!("{case}: roundtrip WriteError {}", e.code));
            return;
        }
    };
    let out = &w.files[0].bytes;
    match level {
        "lossless" => {
            let Some(bytes) = bytes else {
                run.failures.push(format!(
                    "{case}: lossless needs a source file, not an IR source"
                ));
                return;
            };
            if out.as_slice() != bytes {
                run.failures.push(format!(
                    "{case}: not lossless:\n{}",
                    String::from_utf8_lossy(out)
                ));
            }
        }
        "semantic" | "lossy" => {
            let back = reread(out, format, rec);
            let skip: Vec<Location> = w.losses.iter().flat_map(|l| l.positions.clone()).collect();
            if level == "semantic" && !skip.is_empty() {
                run.failures
                    .push(format!("{case}: semantic but has losses"));
            }
            if level == "lossy" && skip.is_empty() {
                run.failures.push(format!("{case}: lossy but no losses"));
            }
            let diffs = compare(
                doc,
                &back,
                &CompareOptions {
                    skip,
                    ..CompareOptions::default()
                },
            );
            if !diffs.is_empty() {
                run.failures
                    .push(format!("{case}: roundtrip: {}", diffs.join("; ")));
            }
        }
        _ => run
            .failures
            .push(format!("{case}: unknown roundtrip level {level}")),
    }
}

/// 直接用 IR 當來源的樣本（`<名>.src.json`；formats/README §6 第 3 點「或直接用 IR 當來源」）：
/// 讀檔造不出來的 IR（例：只有空白的單位、沒有行尾而只有最後一個單位的結束、主行只有標點的翻譯配對）
/// 用來測 writer。不跑偵測與讀檔，`<名>.expect.toml` 的 `format` 是當作讀入來源的格式；
/// 同格式往返只能比 semantic、lossy（沒有原檔的位元組）。
fn check_ir_source(src: &Path, run: &mut Run) {
    let case = src
        .strip_prefix(root())
        .unwrap_or(src)
        .display()
        .to_string()
        .replace('\\', "/");
    let dir = src.parent().expect("資料夾");
    let file = src.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let stem = file.strip_suffix(".src.json").unwrap_or(file);
    let at = |suffix: &str| dir.join(format!("{stem}{suffix}"));
    let expect: toml::Table = match fs::read_to_string(at(".expect.toml")).map(|t| t.parse()) {
        Ok(Ok(t)) => t,
        _ => {
            run.failures
                .push(format!("{case}: missing or bad {stem}.expect.toml"));
            return;
        }
    };
    let Some(format) = expect
        .get("format")
        .and_then(|v| v.as_str())
        .and_then(format_id)
    else {
        run.failures
            .push(format!("{case}: expect.toml needs format"));
        return;
    };
    let doc = match fs::read_to_string(src).map(|t| Document::from_json(&t)) {
        Ok(Ok(d)) => d,
        _ => {
            run.failures.push(format!("{case}: bad IR"));
            return;
        }
    };
    let s = karastella_core::validate::check_structure(&doc);
    if !s.is_empty() {
        run.failures.push(format!("{case}: IR structure: {s:?}"));
        return;
    }
    check_doc(&case, &at, &doc, format, None, None, &expect, run);
}

/// 照配方產生的樣本（`<名>.gen.toml`）：編碼、BOM、換行與資源上限的樣本由測試程式產生，
/// 不把二進位檔放進倉庫（formats/README §9）。每個變體當成一個樣本，期望檔是 `<名>.<變體>.*`。
/// ```toml
/// ext = "lrc"
/// [[variant]]
/// id = "utf16le-bom"
/// pieces = [{ s = "[00:01.00]a\n" }, { s = "a", n = 3 }] # 依序接起來（n 是次數，預設 1）
/// encoding = "utf-16le" # 預設 utf-8；其他用 WHATWG 的標籤（utf-16le、utf-16be 由這裡自己編）
/// bom = true
/// newline = "crlf" # lf（預設）| crlf | cr | mixed（依序 CRLF、LF、CR 輪流）
/// final_newline = false # 拿掉檔尾的換行
/// [variant.expect] # 和 `.expect.toml` 相同
/// format = "a2"
/// ```
fn check_generated(recipe: &Path, run: &mut Run) {
    let name = recipe
        .strip_prefix(root())
        .unwrap_or(recipe)
        .display()
        .to_string()
        .replace('\\', "/");
    let dir = recipe.parent().expect("資料夾");
    let file = recipe.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let stem = file.strip_suffix(".gen.toml").unwrap_or(file);
    let table: toml::Table = match fs::read_to_string(recipe).map(|t| t.parse()) {
        Ok(Ok(t)) => t,
        _ => {
            run.failures.push(format!("{name}: bad recipe"));
            return;
        }
    };
    let ext = table.get("ext").and_then(|v| v.as_str()).unwrap_or("lrc");
    let variants = table
        .get("variant")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if variants.is_empty() {
        run.failures.push(format!("{name}: no variants"));
    }
    for v in variants {
        let Some(v) = v.as_table() else {
            continue;
        };
        let id = v.get("id").and_then(|x| x.as_str()).unwrap_or("v");
        let case = format!("{name}#{id}");
        let Some(expect) = v.get("expect").and_then(|x| x.as_table()) else {
            run.failures
                .push(format!("{case}: missing [variant.expect]"));
            continue;
        };
        match generate(v) {
            Ok(bytes) => {
                let vstem = format!("{stem}.{id}");
                check_bytes(&case, dir, &vstem, &bytes, ext, expect, run);
            }
            Err(e) => run.failures.push(format!("{case}: {e}")),
        }
    }
}

/// 照一個變體的配方產生位元組。
fn generate(v: &toml::Table) -> Result<Vec<u8>, String> {
    let mut text = String::new();
    for p in v
        .get("pieces")
        .and_then(|x| x.as_array())
        .ok_or("missing pieces")?
    {
        let p = p.as_table().ok_or("piece is not a table")?;
        let s = p
            .get("s")
            .and_then(|x| x.as_str())
            .ok_or("piece without s")?;
        let n = p.get("n").and_then(toml::Value::as_integer).unwrap_or(1);
        let n = usize::try_from(n).map_err(|_| "bad n")?;
        text.push_str(&s.repeat(n));
    }
    if v.get("final_newline").and_then(toml::Value::as_bool) == Some(false) {
        while text.ends_with('\n') {
            text.pop();
        }
    }
    let newline = v.get("newline").and_then(|x| x.as_str()).unwrap_or("lf");
    let text = match newline {
        "lf" => text,
        "crlf" => text.replace('\n', "\r\n"),
        "cr" => text.replace('\n', "\r"),
        "mixed" => {
            let mut out = String::new();
            for (i, part) in text.split('\n').enumerate() {
                if i > 0 {
                    out.push_str(["\r\n", "\n", "\r"][(i - 1) % 3]);
                }
                out.push_str(part);
            }
            out
        }
        other => return Err(format!("unknown newline {other}")),
    };
    let label = v
        .get("encoding")
        .and_then(|x| x.as_str())
        .unwrap_or("utf-8");
    let bom = v.get("bom").and_then(toml::Value::as_bool) == Some(true);
    let mut out: Vec<u8> = Vec::new();
    match label {
        "utf-16le" | "utf-16be" => {
            let le = label == "utf-16le";
            if bom {
                out.extend(if le { [0xFF, 0xFE] } else { [0xFE, 0xFF] });
            }
            for u in text.encode_utf16() {
                out.extend(if le { u.to_le_bytes() } else { u.to_be_bytes() });
            }
        }
        _ => {
            let enc = encoding_rs::Encoding::for_label(label.as_bytes())
                .ok_or_else(|| format!("unknown encoding {label}"))?;
            if bom && enc == encoding_rs::UTF_8 {
                out.extend([0xEF, 0xBB, 0xBF]);
            }
            let (bytes, _, unmappable) = enc.encode(&text);
            if unmappable {
                return Err(format!("text is not representable in {label}"));
            }
            out.extend_from_slice(&bytes);
        }
    }
    Ok(out)
}

#[test]
fn fixtures() {
    assert!(
        !(bless() && std::env::var_os("CI").is_some()),
        "CI 裡不准更新期望檔"
    );
    let mut run = Run {
        failures: Vec::new(),
        blessed: Vec::new(),
    };
    let mut dirs: Vec<PathBuf> = ["formats", "recognize"]
        .iter()
        .flat_map(|sub| {
            fs::read_dir(root().join(sub))
                .map(|rd| {
                    rd.filter_map(|e| e.ok().map(|e| e.path()))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    let mut count = 0usize;
    for d in dirs {
        let mut files: Vec<PathBuf> = fs::read_dir(&d)
            .expect("樣本資料夾")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_file() && is_sample(p))
            .collect();
        files.sort();
        for f in files {
            count += 1;
            check(&f, &mut run);
        }
        // 照配方產生的樣本
        let mut recipes: Vec<PathBuf> = fs::read_dir(&d)
            .expect("樣本資料夾")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(".gen.toml"))
            })
            .collect();
        recipes.sort();
        for r in recipes {
            count += 1;
            check_generated(&r, &mut run);
        }
        // 直接用 IR 當來源的樣本
        let mut sources: Vec<PathBuf> = fs::read_dir(&d)
            .expect("樣本資料夾")
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(".src.json"))
            })
            .collect();
        sources.sort();
        for src in sources {
            count += 1;
            check_ir_source(&src, &mut run);
        }
    }
    for b in &run.blessed {
        println!("blessed: {b}");
    }
    assert!(count > 0, "沒有樣本");
    assert!(
        run.failures.is_empty(),
        "{} 個問題：\n{}",
        run.failures.len(),
        run.failures.join("\n")
    );
}
