//! LRC 系列的 writer（`docs/spec/formats/lrc-family.md` §7）。
//!
//! 這一步做的：主軌（原樣行、歌詞行的四種寫法）、檔頭標籤與偏移（§7.8）、精度與捨入（§7.2）、
//! 前綴（§7.6）、行尾空白（§7.7）、跳脫與換行（§7.11）、照 raw 寫（§7.9）、原檔位元組捷徑（ir §9）、
//! 會失去的資訊與 WriteError、讀音與非主軌「不輸出」。
//! `@Ruby` 的寫出在 [`ruby`]（§6.3、§6.4），雙行的假名行在 [`dual`]（§7.4），
//! 行內與另存的翻譯、插成獨立的行在 [`tracks`]（§7.1、§7.5）。
//! 模擬讀回在 [`readback`]（README §8.4）；寫出後的格式檢查各格式共用，在 `formats::reopen`（README §8.5）。

mod dual;
mod ruby;
mod tracks;

use std::collections::{BTreeMap, HashMap};

use ruby::RubyOut;

use unicode_normalization::UnicodeNormalization;

use crate::diag::{ArgValue, Diagnostic, Location, Severity};
use crate::encoding::Method;
use crate::formats::FormatId;
use crate::formats::lrc_lex::{LrcLine, Token, classify, scan};
use crate::formats::lrc_read;
use crate::formats::read::ReadOptions;
use crate::formats::write::{
    Decimals, Encoder, FileRole, Losses, OffsetOutput, OutFile, PosKey, PrefixOutput,
    ReadingOutput, TrailingSpace, WriteError, WriteOptions, WriteOutput,
};
use crate::ir::{Document, Id, Line, LineKind, Ms, OffsetOrigin, TagOrigin, Track, TrackRole};
use crate::lines::is_blank;

/// 寫法（§1）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    A2,
    Simple,
    Spec,
    Dot,
}

impl Mode {
    fn of(f: FormatId) -> Mode {
        match f {
            FormatId::Simple => Mode::Simple,
            FormatId::Spec => Mode::Spec,
            FormatId::Dot => Mode::Dot,
            _ => Mode::A2,
        }
    }

    fn is_lrc(f: &str) -> bool {
        matches!(f, "a2" | "simple" | "spec" | "dot")
    }
}

/// 時間的寫法（§7.2）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Prec {
    /// 點小數，0～3 位（0＝只寫到秒）。
    Dec(u8),
    /// 仕様書的拡張標籤 `mm:ss:xx`。
    SpecExt,
    /// 仕様書的秒單位 `mm:ss`。
    SpecSec,
}

impl Prec {
    fn unit(self) -> u32 {
        match self {
            Prec::Dec(n) => 10u32.pow(3 - u32::from(n.min(3))),
            Prec::SpecExt => 10,
            Prec::SpecSec => 1000,
        }
    }

    /// 寫得出的上限（含）。
    fn max(self) -> u32 {
        match self {
            Prec::Dec(_) => Ms::MAX,
            Prec::SpecExt => 5_999_990,
            Prec::SpecSec => 5_999_000,
        }
    }

    fn standard(mode: Mode) -> Prec {
        match mode {
            Mode::A2 | Mode::Simple => Prec::Dec(2),
            Mode::Dot => Prec::Dec(3),
            Mode::Spec => Prec::SpecExt,
        }
    }

    /// 這種寫法、這個精度單位的寫法。
    fn from_unit(mode: Mode, unit: u32, karaoke: bool) -> Prec {
        match mode {
            Mode::Spec if unit >= 1000 && !karaoke => Prec::SpecSec,
            Mode::Spec => Prec::SpecExt,
            Mode::Dot if unit >= 1000 => Prec::Dec(3),
            _ => Prec::Dec(match unit {
                u if u >= 1000 => 0,
                u if u >= 100 => 1,
                u if u >= 10 => 2,
                _ => 3,
            }),
        }
    }

    fn fmt(self, ms: u32) -> String {
        let (m, s, rest) = (ms / 60_000, (ms / 1000) % 60, ms % 1000);
        match self {
            Prec::Dec(0) | Prec::SpecSec => format!("{m:02}:{s:02}"),
            Prec::Dec(n) => {
                let n = u32::from(n.min(3));
                let frac = rest / 10u32.pow(3 - n);
                format!("{m:02}:{s:02}.{frac:0w$}", w = n as usize)
            }
            Prec::SpecExt => format!("{m:02}:{s:02}:{:02}", rest / 10),
        }
    }
}

fn round(v: u32, unit: u32) -> u32 {
    let r = (u64::from(v) + u64::from(unit / 2)) / u64::from(unit) * u64::from(unit);
    u32::try_from(r).unwrap_or(u32::MAX)
}

/// 一行裡時間的位置。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Slot {
    Head,
    Start(usize),
    LineEnd,
}

/// 每一行寫出的時間（捨入、推移之後）。
#[derive(Clone, Debug, Default)]
struct Written {
    head: Option<u32>,
    starts: Vec<Option<u32>>,
    ends: Vec<Option<u32>>,
    end: Option<u32>,
}

/// 一行怎麼寫。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Plan {
    /// 照 raw。
    Raw,
    /// 依 IR 重新產生。
    Gen,
    /// 不寫。
    Skip,
}

/// 寫出的一段：標籤或文字（判斷 §7.11 的跳脫用）。
enum Piece {
    Tag(String),
    Text(String),
}

/// 一個輸出的實體行。
struct OutLine {
    text: String,
    key: PosKey,
    at: Location,
}

struct Writer<'a> {
    doc: &'a Document,
    opts: &'a WriteOptions,
    mode: Mode,
    same_format: bool,
    main: Option<&'a Track>,
    main_idx: usize,
    /// 目前在寫的軌（會失去的資訊的位置；預設是主軌）。
    cur: Option<&'a Track>,
    cur_idx: usize,
    /// 這次寫出的時間精度（算好之後才有意義）。
    prec: Prec,
    losses: Losses,
    notices: Vec<Diagnostic>,
}

/// 寫成 LRC 系列（`opts.format` 是 a2、simple、spec、dot 之一）。`original` 是原檔的位元組
/// （原檔位元組捷徑用；沒有就不走捷徑）。
pub fn write(
    doc: &Document,
    opts: &WriteOptions,
    original: Option<&[u8]>,
) -> Result<WriteOutput, WriteError> {
    let mode = Mode::of(opts.format);
    let src_format = doc.source.as_ref().map(|s| s.format.as_str());
    let same_format = src_format == Some(opts.format.as_str());
    let (main_idx, main) = doc
        .tracks
        .iter()
        .enumerate()
        .find(|(_, t)| t.role == TrackRole::Main)
        .map_or((0, None), |(i, t)| (i, Some(t)));
    let mut w = Writer {
        doc,
        opts,
        mode,
        same_format,
        main,
        main_idx,
        cur: main,
        cur_idx: main_idx,
        prec: Prec::standard(mode),
        losses: Losses::default(),
        notices: Vec::new(),
    };
    let karaoke = w.karaoke();
    let ext = if mode == Mode::Spec && karaoke {
        "kra"
    } else {
        "lrc"
    };
    // 原檔位元組捷徑（ir-reference §9）
    if let Some(bytes) = original
        && w.shortcut_ok()
    {
        return Ok(WriteOutput {
            files: vec![OutFile {
                role: FileRole::Main,
                suffix: None,
                ext: ext.into(),
                bytes: bytes.to_vec(),
            }],
            losses: Vec::new(),
            notices: Vec::new(),
        });
    }
    let lines: &[Line] = main.map_or(&[], |t| t.lines.as_slice());
    let offset = match opts.offset {
        OffsetOutput::Apply => doc.meta.offset.as_ref().map_or(0, |o| o.ms.get()),
        OffsetOutput::KeepTag => 0,
    };
    // 有效時間（換算偏移）；負的 → WriteError
    let eff = w.effective_times(lines, offset)?;
    let (prec, raised) = w.precision(&eff, karaoke);
    w.prec = prec;
    if raised {
        w.notices.push(Diagnostic::new(
            Severity::Info,
            "export.precision_raised",
            "some times do not fit the precision of the source; using the standard precision",
        ));
    }
    let src_unit = w.source_unit();
    // 照 raw 寫：時間的精度和讀入時相同、偏移沒有換算進時間（§7.9）
    let raw_allowed = same_format
        && opts.offset == OffsetOutput::KeepTag
        && !raised
        && src_unit.is_none_or(|u| u == prec.unit());
    let plans: Vec<Plan> = lines.iter().map(|l| w.plan(l, raw_allowed)).collect();
    let written = w.round_all(lines, &plans, &eff, prec)?;
    // §12 L-2：寫成仕様書時不寫的註解與看不懂的行
    for (li, l) in lines.iter().enumerate() {
        if plans[li] == Plan::Skip
            && l.kind == LineKind::Passthrough
            && l.raw.as_deref().is_some_and(|r| !is_blank(r))
        {
            w.loss_line("loss.passthrough", li, l);
        }
    }
    // 每一行的文字（照 raw 或重新產生）
    let texts: Vec<Option<String>> = lines
        .iter()
        .enumerate()
        .map(|(li, l)| match plans[li] {
            Plan::Raw => Some(l.raw.clone().unwrap_or_default()),
            Plan::Gen => Some(w.gen_line(li, l, &written[li], prec)),
            Plan::Skip => None,
        })
        .collect();
    // `@Ruby`（§6.3）
    // 兩者：`@Ruby` 寫不出、但假名行讀得回來的讀音不算失去（§7.4「兩者」）——先另外收著，模擬讀回之後再判斷
    let mut ruby_losses = Losses::default();
    let ruby = if opts.reading.ruby() {
        let saved = std::mem::take(&mut w.losses);
        let r = w.ruby(lines, &texts, prec, offset);
        ruby_losses = std::mem::replace(&mut w.losses, saved);
        r
    } else {
        RubyOut::NotWritten
    };
    // 假名行（§7.4）；不輸出雙行時，有 `reading_raw` 的行照雙行的做法比對寫法
    let kana: Vec<Option<String>> = lines
        .iter()
        .enumerate()
        .map(|(li, l)| {
            if opts.reading.dual() && plans[li] != Plan::Skip {
                w.kana_line(li, l, plans[li], &written[li], prec, offset)
            } else {
                if l.kind == LineKind::Lyric {
                    let computed = crate::formats::sublayout::kana_text(l);
                    w.reading_form(li, l, Some(&computed));
                }
                None
            }
        })
        .collect();
    // 行內的翻譯、羅馬字（§7.5）與同時歌詞（§7.1 第 2 點之 1、5）
    let inline = w.inline(lines, &plans, &written);
    let sim = w.simultaneous(lines, &plans, &written, offset, raw_allowed)?;
    // 組成檔案（§7.1）
    let mut out: Vec<OutLine> = Vec::new();
    let tags = w.header_plan(&ruby);
    for (text, key, at) in &tags.header {
        out.push(OutLine {
            text: text.clone(),
            key: *key,
            at: at.clone(),
        });
    }
    let push = |out: &mut Vec<OutLine>, v: Option<&Vec<tracks::Out>>| {
        for (text, key, at) in v.into_iter().flatten() {
            out.push(OutLine {
                text: text.clone(),
                key: *key,
                at: at.clone(),
            });
        }
    };
    let first_lyric = lines
        .iter()
        .enumerate()
        .position(|(i, l)| l.kind == LineKind::Lyric && plans[i] != Plan::Skip);
    for (li, l) in lines.iter().enumerate() {
        let key = (main_idx + 1, li + 1, 0, 0);
        let at = Location {
            track: main.map(|t| t.id),
            line: Some(l.id),
            ..Location::default()
        };
        if Some(li) == first_lyric {
            push(&mut out, Some(&sim.start));
        }
        push(&mut out, sim.before.get(&li));
        if let Some(text) = &texts[li] {
            out.push(OutLine {
                text: text.clone(),
                key,
                at: at.clone(),
            });
        }
        if let Some(k) = &kana[li] {
            out.push(OutLine {
                text: k.clone(),
                key: (main_idx + 1, li + 1, 0, 1),
                at,
            });
        }
        push(&mut out, inline.get(&li));
        push(&mut out, sim.attach.get(&li));
        if let Some(v) = tags.after.get(&l.id) {
            for (text, key, at) in v {
                out.push(OutLine {
                    text: text.clone(),
                    key: *key,
                    at: at.clone(),
                });
            }
        }
        push(&mut out, sim.after.get(&li));
    }
    if first_lyric.is_none() {
        push(&mut out, Some(&sim.start));
    }
    push(&mut out, Some(&sim.end));
    for (text, key, at) in &tags.tail {
        out.push(OutLine {
            text: text.clone(),
            key: *key,
            at: at.clone(),
        });
    }
    // 另存的翻譯檔：檔頭＝主檔所有的檔頭標籤（不含 `@Ruby`；錨在行上的也一起放在檔頭）
    let mut sep_header: Vec<tracks::Out> = tags
        .header
        .iter()
        .chain(tags.after.values().flatten())
        .filter(|(text, _, _)| !is_ruby_line(text))
        .cloned()
        .collect();
    sep_header.sort_by_key(|x| x.1);
    let extra_files = w.separate(lines, &plans, &written, offset, &sep_header, ext)?;
    w.singer_losses(lines, &plans);
    w.other_losses(lines, opts.reading == ReadingOutput::None);
    if let Some(n) = doc
        .source
        .as_ref()
        .and_then(|s| s.options.get("lrc.repeat_lines"))
        .and_then(|v| v.parse::<i64>().ok())
    {
        w.notices.push(
            Diagnostic::new(
                Severity::Info,
                "export.repeat_lines_split",
                "repeated lines will be written one copy per line",
            )
            .arg("count", n),
        );
    }
    if mode == Mode::Spec {
        let long = out.iter().filter(|l| l.text.chars().count() > 1024).count();
        if long > 0 {
            w.notices.push(
                Diagnostic::new(
                    Severity::Info,
                    "export.line_too_long",
                    "some lines are longer than the format allows; written as they are",
                )
                .arg(
                    "count",
                    ArgValue::Int(i64::try_from(long).unwrap_or(i64::MAX)),
                )
                .arg("limit", 1024i64),
            );
        }
    }
    let keys: Vec<PosKey> = out.iter().map(|o| o.key).collect();
    let bytes = w.encode(out);
    // 讀回來的辨識（README §8.4）
    {
        let unit = w.prec.unit();
        let conv = |m: Ms| -> u32 {
            let v =
                u32::try_from((i64::from(m.get()) + i64::from(offset)).max(0)).unwrap_or(u32::MAX);
            round(v, unit)
        };
        crate::formats::readback::Sim {
            doc,
            losses: &mut w.losses,
            notices: &mut w.notices,
        }
        .readback(
            opts.format,
            opts.encoding,
            &bytes,
            &crate::formats::readback::Layout::Lines(keys.clone()),
            &conv,
        );
    }
    if opts.reading == ReadingOutput::Both {
        let kana: std::collections::HashSet<(usize, usize)> = keys
            .iter()
            .filter(|k| k.0 > 0 && k.3 == 1)
            .map(|k| (k.0, k.1))
            .collect();
        let lost: std::collections::HashSet<(usize, usize)> = keys
            .iter()
            .filter(|k| k.0 > 0 && k.3 == 1 && w.losses.has("loss.track", (k.0, k.1, 0, 0)))
            .map(|k| (k.0, k.1))
            .collect();
        ruby_losses.retain(|code, key| {
            let reading = matches!(
                code,
                "loss.reading"
                    | "loss.reading_time"
                    | "loss.reading_span"
                    | "loss.reading_unaligned"
            );
            !(reading && kana.contains(&(key.0, key.1)) && !lost.contains(&(key.0, key.1)))
        });
    }
    w.losses.append(ruby_losses);
    if (opts.encoding == encoding_rs::UTF_16LE || opts.encoding == encoding_rs::UTF_16BE)
        && !opts.bom
    {
        w.notices.push(
            Diagnostic::new(
                Severity::Info,
                "export.utf16_no_bom",
                "UTF-16 without a BOM is not recognized by many players",
            )
            .arg("file", 0_i64),
        );
    }
    let mut files = vec![OutFile {
        role: FileRole::Main,
        suffix: None,
        ext: ext.into(),
        bytes,
    }];
    files.extend(extra_files);
    Ok(WriteOutput {
        files,
        losses: w.losses.finish(),
        notices: w.notices,
    })
}

/// 寫好的 `@Ruby` 行。
fn is_ruby_line(text: &str) -> bool {
    let t = text.trim_start_matches([' ', '\t']);
    t.strip_prefix('@').is_some_and(|r| {
        r.get(..4).is_some_and(|k| k.eq_ignore_ascii_case("ruby"))
            && r[4..].starts_with(|c: char| c.is_ascii_digit())
    })
}

/// 檔頭標籤的去處。
struct TagPlan {
    /// 檔頭（after_line 沒有值的，與錨點找不到的）。
    header: Vec<(String, PosKey, Location)>,
    /// 錨在某一行之後的。
    after: HashMap<Id, Vec<(String, PosKey, Location)>>,
    /// 檔尾。
    tail: Vec<(String, PosKey, Location)>,
}

fn tag_key(i: usize) -> PosKey {
    (0, 0, 0, i + 1)
}

fn tag_at(i: usize) -> Location {
    Location {
        tag: u32::try_from(i).ok(),
        ..Location::default()
    }
}

/// 有結構化欄位的鍵（§5 的表）：（LRC 的鍵、仕様書的鍵）。
const FIELDS: [(Option<&str>, Option<&str>); 8] = [
    (Some("ti"), Some("title")),
    (Some("ar"), Some("artist")),
    (Some("al"), Some("album")),
    (Some("by"), Some("taggingby")),
    (None, Some("editedby")),
    (Some("lr"), None),
    (Some("au"), None),
    (Some("length"), None),
];

/// 換寫法時產生的仕様書鍵名。
fn spec_key_name(lower: &str) -> &'static str {
    match lower {
        "title" => "Title",
        "artist" => "Artist",
        "album" => "Album",
        "taggingby" => "TaggingBy",
        _ => "EditedBy",
    }
}

fn field_of(origin: TagOrigin, lower: &str) -> Option<usize> {
    FIELDS.iter().position(|(l, s)| match origin {
        TagOrigin::Lrc => *l == Some(lower),
        TagOrigin::Spec => *s == Some(lower),
        _ => false,
    })
}

fn is_ruby_key(lower: &str) -> bool {
    lower
        .strip_prefix("ruby")
        .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

/// 偏移標籤的值讀得出整數嗎（§5）。
fn offset_value(v: &str) -> Option<i64> {
    let d = v.strip_prefix(['+', '-']).unwrap_or(v);
    (!d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())).then(|| {
        let n = d.bytes().fold(0i64, |a, b| {
            a.saturating_mul(10).saturating_add(i64::from(b - b'0'))
        });
        if v.starts_with('-') { -n } else { n }
    })
}

impl<'a> Writer<'a> {
    fn main_at(&self, l: &Line, word: Option<Id>) -> Location {
        Location {
            track: self.cur.map(|t| t.id),
            line: Some(l.id),
            word,
            ..Location::default()
        }
    }

    /// §7.6「會失去的」：寫出之後照前綴辨識（含男女合唱前綴的延續）讀回來，演唱者和目前不同的行列入 loss.singer。
    fn singer_losses(&mut self, lines: &[Line], plans: &[Plan]) {
        let at: Vec<usize> = (0..lines.len())
            .filter(|&li| lines[li].kind == LineKind::Lyric && plans[li] != Plan::Skip)
            .collect();
        let rows: Vec<crate::recognize::Written> = at
            .iter()
            .map(|&li| {
                let l = &lines[li];
                crate::recognize::Written {
                    prefix: self.prefix(l),
                    text: l.words.iter().map(|w| w.text.as_str()).collect(),
                    info: l.marks.info,
                    no_singers: l.singers.is_empty(),
                }
            })
            .collect();
        let everyone = crate::recognize::everyone_names(self.doc);
        for (li, got) in at
            .into_iter()
            .zip(crate::recognize::readback(&rows, &everyone))
        {
            let l = &lines[li];
            if !crate::recognize::same_people(self.doc, &l.singers, &got, &everyone) {
                self.loss_line("loss.singer", li, l);
            }
        }
    }

    fn loss_line(&mut self, code: &'static str, li: usize, l: &Line) {
        let at = self.main_at(l, None);
        self.losses.add(code, (self.cur_idx + 1, li + 1, 0, 0), at);
    }

    fn loss_word(&mut self, code: &'static str, li: usize, l: &Line, wi: usize) {
        let at = self.main_at(l, l.words.get(wi).map(|w| w.id));
        self.losses
            .add(code, (self.cur_idx + 1, li + 1, wi + 1, 0), at);
    }

    /// 寫出的檔是卡拉 OK 型（§3.3）：有一行寫出行內標籤。
    fn karaoke(&self) -> bool {
        self.mode != Mode::Simple
            && self.main.is_some_and(|t| {
                t.lines.iter().any(|l| {
                    l.kind == LineKind::Lyric
                        && (l.end.is_some()
                            || l.words.iter().enumerate().any(|(i, w)| {
                                w.end.is_some()
                                    || (w.start.is_some() && (i > 0 || w.start != l.start))
                            }))
                })
            })
    }

    /// 原檔的精度單位（毫秒）；LRC 系列以外的來源或沒有紀錄時 None。
    fn source_unit(&self) -> Option<u32> {
        let src = self.doc.source.as_ref()?;
        if !Mode::is_lrc(&src.format) {
            return None;
        }
        if let Some(d) = src.decimals {
            return Some(10u32.pow(3 - u32::from(d.min(3))));
        }
        if src.options.get("lrc.precision").map(String::as_str) == Some("s") {
            return Some(1000);
        }
        (src.format == "spec").then_some(10)
    }

    /// §7.2 的精度。回傳（寫法、是不是因為寫不進原精度而改用標準精度）。
    fn precision(&self, eff: &[LineTimes], karaoke: bool) -> (Prec, bool) {
        let std = Prec::standard(self.mode);
        if let Decimals::Fixed(n) = self.opts.decimals
            && self.mode != Mode::Spec
        {
            let n = if self.mode == Mode::Dot {
                n.clamp(1, 3)
            } else {
                n.min(3)
            };
            return (Prec::Dec(n), false);
        }
        let Some(unit) = self.source_unit() else {
            return (std, false);
        };
        if self.same_format {
            if self.mode == Mode::Dot && unit >= 1000 {
                return (std, false);
            }
            let p = Prec::from_unit(self.mode, unit, karaoke);
            if p.unit() > std.unit() && eff.iter().any(|t| t.all().any(|v| v % p.unit() != 0)) {
                return (std, true);
            }
            (p, false)
        } else {
            (
                Prec::from_unit(self.mode, unit.min(std.unit()), karaoke),
                false,
            )
        }
    }

    /// 原檔位元組捷徑的條件：沒編輯過、寫回原格式、每個寫檔選項都和讀入時的寫法相同。
    fn shortcut_ok(&self) -> bool {
        let Some(src) = &self.doc.source else {
            return false;
        };
        let has_other_tracks = self.doc.tracks.iter().any(|t| t.role != TrackRole::Main);
        let defaults = WriteOptions::from_source(self.doc, self.opts.format);
        let decimals_same = match self.opts.decimals {
            Decimals::Auto => true,
            Decimals::Fixed(n) => src.decimals == Some(n),
        };
        src.unedited
            && self.same_format
            && !has_other_tracks
            && decimals_same
            && WriteOptions {
                decimals: Decimals::Auto,
                ..*self.opts
            } == defaults
    }

    /// §7.9：照 raw、重新產生或不寫。
    fn plan(&self, l: &Line, raw_allowed: bool) -> Plan {
        match l.kind {
            LineKind::Passthrough => {
                let Some(raw) = &l.raw else {
                    return Plan::Skip;
                };
                // LRC 系列以外的來源的原樣行不寫（README §10.3；srt §5）
                let src = self.doc.source.as_ref().map(|s| s.format.as_str());
                if !src.is_some_and(Mode::is_lrc) {
                    return Plan::Skip;
                }
                // §12 L-2：寫成仕様書時，別的寫法的註解與看不懂的行不寫（空行照留）
                let src_spec = src == Some("spec");
                if self.mode == Mode::Spec && !src_spec && !is_blank(raw) {
                    Plan::Skip
                } else {
                    Plan::Raw
                }
            }
            LineKind::Lyric => {
                if raw_allowed && self.raw_matches(l) {
                    Plan::Raw
                } else {
                    Plan::Gen
                }
            }
        }
    }

    /// 前綴（§7.6）：這一行會寫出的前綴。沒有看得到的字的行不寫。
    fn prefix(&self, l: &Line) -> Option<String> {
        if l.words.iter().all(|w| is_blank(&w.text)) {
            return None;
        }
        match self.opts.prefix {
            PrefixOutput::Keep => l.singer_prefix.clone(),
            PrefixOutput::Rebuild => {
                let names: Vec<&str> = l
                    .singers
                    .iter()
                    .filter_map(|id| self.doc.singers.iter().find(|s| s.id == *id))
                    .map(|s| s.name.as_str())
                    .collect();
                (!names.is_empty()).then(|| format!("{}：", names.join("・")))
            }
            PrefixOutput::None => None,
        }
    }

    /// raw 照 §3、§4 讀回來（去掉照選項寫出的前綴）和 IR 的那一行相同，而且行尾的選項不會改到它。
    fn raw_matches(&self, l: &Line) -> bool {
        let Some(raw) = &l.raw else {
            return false;
        };
        if self.trailing_changes(l) {
            return false;
        }
        let opts = ReadOptions {
            encoding: Some((encoding_rs::UTF_8, Method::Specified)),
            ..ReadOptions::default()
        };
        let Ok(back) = lrc_read::read(raw.as_bytes(), self.opts.format, &opts) else {
            return false;
        };
        let Some(b) = back.document.tracks.first().and_then(|t| t.lines.first()) else {
            return false;
        };
        if back.document.tracks[0].lines.len() != 1 || b.kind != LineKind::Lyric {
            return false;
        }
        let mut words: Vec<(String, Option<Ms>, Option<Ms>)> = b
            .words
            .iter()
            .map(|w| (w.text.clone(), w.start, w.end))
            .collect();
        if let Some(p) = self.prefix(l) {
            match words.first_mut() {
                Some(first) if first.0.starts_with(&p) => {
                    first.0 = first.0[p.len()..].to_string();
                    if first.0.is_empty() && first.1.is_none() && first.2.is_none() {
                        words.remove(0);
                    }
                }
                _ => return false,
            }
        }
        let mine: Vec<(String, Option<Ms>, Option<Ms>)> = l
            .words
            .iter()
            .map(|w| (w.text.clone(), w.start, w.end))
            .collect();
        words == mine && b.start == l.start && b.end == l.end && b.trailing_ws == l.trailing_ws
    }

    /// 最後寫出的記號是不是標籤（§7.7 的分法）。
    fn ends_with_tag(&self, l: &Line) -> bool {
        match self.mode {
            Mode::Simple => l.words.is_empty() && eff_head(l).is_some(),
            _ => {
                l.end.is_some()
                    || l.words.last().is_some_and(|w| w.end.is_some())
                    || (l.words.is_empty() && eff_head(l).is_some())
            }
        }
    }

    /// 行尾空白與守護空格的選項會不會改到這一行（照 raw 寫的條件）。
    fn trailing_changes(&self, l: &Line) -> bool {
        if self.ends_with_tag(l) {
            let has_end_tag = l.end.is_some() || l.words.last().is_some_and(|w| w.end.is_some());
            self.opts.guard_space
                && has_end_tag
                && l.trailing_ws.as_deref().is_none_or(|s| s.is_empty())
        } else {
            let text: String = l.words.iter().map(|w| w.text.as_str()).collect();
            match self.opts.trailing_space {
                TrailingSpace::Keep => false,
                TrailingSpace::Strip => {
                    text.ends_with([' ', '\t'])
                        && !l.words.last().is_some_and(|w| is_blank(&w.text))
                }
                TrailingSpace::Add => !text.is_empty() && !text.ends_with(' '),
            }
        }
    }

    /// 有效時間（換算偏移之後）；出現負值 → `write.negative_time`。
    fn effective_times(&self, lines: &[Line], offset: i32) -> Result<Vec<LineTimes>, WriteError> {
        let mut bad: Vec<Location> = Vec::new();
        let mut out = Vec::with_capacity(lines.len());
        for l in lines {
            let mut conv = |t: Option<Ms>, word: Option<Id>| -> Option<u32> {
                let t = t?;
                let v = i64::from(t.get()) + i64::from(offset);
                if v < 0 {
                    bad.push(self.main_at(l, word));
                    return Some(0);
                }
                Some(u32::try_from(v).unwrap_or(u32::MAX))
            };
            let start = conv(l.start, None);
            let end = conv(l.end, None);
            let starts = l.words.iter().map(|w| conv(w.start, Some(w.id))).collect();
            let ends = l.words.iter().map(|w| conv(w.end, Some(w.id))).collect();
            out.push(LineTimes {
                start,
                end,
                starts,
                ends,
            });
        }
        if !bad.is_empty() {
            return Err(WriteError {
                code: "write.negative_time".into(),
                args: BTreeMap::from([(
                    "count".to_string(),
                    ArgValue::Int(i64::try_from(bad.len()).unwrap_or(i64::MAX)),
                )]),
                positions: bad,
                message: "some times become negative after applying the offset".into(),
            });
        }
        Ok(out)
    }

    /// 第一個單位只有空白、後面緊接標籤、這一行沒寫前綴：不寫它的開始（§7.3 A2 第 3 點）。
    fn blank_first_exception(&self, l: &Line, has_prefix: bool) -> bool {
        let Some(w0) = l.words.first() else {
            return false;
        };
        !has_prefix
            && is_blank(&w0.text)
            && (w0.end.is_some()
                || l.words.get(1).is_some_and(|w| w.start.is_some())
                || (l.words.len() == 1 && l.end.is_some()))
    }

    /// §7.2：捨入、推移、上限。照 raw 寫的行的時間不能動。
    fn round_all(
        &mut self,
        lines: &[Line],
        plans: &[Plan],
        eff: &[LineTimes],
        prec: Prec,
    ) -> Result<Vec<Written>, WriteError> {
        let unit = prec.unit();
        // 序列：（行、位置、有效時間、能不能動）
        let mut seq: Vec<(usize, Slot, u32, bool)> = Vec::new();
        for (li, l) in lines.iter().enumerate() {
            let t = &eff[li];
            match plans[li] {
                Plan::Skip => continue,
                Plan::Raw => {
                    if let Some(v) = t.start {
                        seq.push((li, Slot::Head, v, false));
                    }
                    for (i, s) in t.starts.iter().enumerate() {
                        if let Some(v) = s {
                            seq.push((li, Slot::Start(i), *v, false));
                        }
                    }
                    if let Some(v) = t.end {
                        seq.push((li, Slot::LineEnd, v, false));
                    }
                }
                Plan::Gen => {
                    if l.kind != LineKind::Lyric {
                        continue;
                    }
                    if let Some(v) = t
                        .start
                        .or_else(|| t.starts.iter().flatten().next().copied())
                    {
                        seq.push((li, Slot::Head, v, true));
                    }
                    if self.mode != Mode::Simple {
                        let skip0 = self.blank_first_exception(l, self.prefix(l).is_some());
                        for (i, s) in t.starts.iter().enumerate() {
                            if let Some(v) = s
                                && !(i == 0 && skip0)
                            {
                                seq.push((li, Slot::Start(i), *v, true));
                            }
                        }
                        if let Some(v) = t.end {
                            seq.push((li, Slot::LineEnd, v, true));
                        }
                    }
                }
            }
        }
        let mut written: Vec<Written> = eff
            .iter()
            .map(|t| Written {
                head: None,
                starts: vec![None; t.starts.len()],
                ends: vec![None; t.ends.len()],
                end: None,
            })
            .collect();
        let mut prev: Option<(u32, u32)> = None;
        for &(li, slot, v, movable) in &seq {
            let r = if movable { round(v, unit) } else { v };
            let mut out = r;
            if let Some((pv, pw)) = prev {
                if v == pv && movable {
                    // 和前一個同值：照前一個寫出的值（保持同值）；那個值是捨入過的也要列
                    out = pw;
                    if out != v {
                        self.slot_loss("loss.rounding", li, &lines[li], slot);
                    }
                } else if v > pv && r <= pw {
                    if movable {
                        out = pw + unit;
                    }
                    self.slot_loss("loss.rounding_push", li, &lines[li], slot);
                } else if movable && r != v {
                    self.slot_loss("loss.rounding", li, &lines[li], slot);
                }
            } else if movable && r != v {
                self.slot_loss("loss.rounding", li, &lines[li], slot);
            }
            prev = Some((v, out));
            let w = &mut written[li];
            match slot {
                Slot::Head => w.head = Some(out),
                Slot::Start(i) => w.starts[i] = Some(out),
                Slot::LineEnd => w.end = Some(out),
            }
        }
        // Simple LRC 不寫單位的開始：只捨入（判斷和行頭同值用）
        if self.mode == Mode::Simple {
            for (li, t) in eff.iter().enumerate() {
                for (i, s) in t.starts.iter().enumerate() {
                    written[li].starts[i] = s.map(|v| round(v, unit));
                }
            }
        }
        // 單位的明寫結束：各自捨入，不參加推移
        for (li, l) in lines.iter().enumerate() {
            if plans[li] != Plan::Gen || self.mode == Mode::Simple {
                continue;
            }
            for (i, e) in eff[li].ends.iter().enumerate() {
                let Some(v) = e else {
                    continue;
                };
                let mut r = round(*v, unit);
                if r != *v {
                    self.loss_word("loss.rounding", li, l, i);
                }
                if let (Some(s), Some(orig_s)) = (written[li].starts[i], eff[li].starts[i])
                    && r < s
                    && *v >= orig_s
                {
                    r = s;
                    self.loss_word("loss.rounding_push", li, l, i);
                }
                written[li].ends[i] = Some(r);
            }
        }
        // 寫得出的上限（照 raw 寫的行不檢查）
        let max = prec.max();
        let mut bad: Vec<Location> = Vec::new();
        for (li, l) in lines.iter().enumerate() {
            if plans[li] != Plan::Gen {
                continue;
            }
            let w = &written[li];
            if w.head.is_some_and(|v| v > max) || w.end.is_some_and(|v| v > max) {
                bad.push(self.main_at(l, None));
            }
            for (i, word) in l.words.iter().enumerate() {
                if self.mode == Mode::Simple {
                    break;
                }
                if w.starts[i].is_some_and(|v| v > max) || w.ends[i].is_some_and(|v| v > max) {
                    bad.push(self.main_at(l, Some(word.id)));
                }
            }
        }
        if !bad.is_empty() {
            return Err(WriteError {
                code: "write.out_of_range".into(),
                args: BTreeMap::from([
                    (
                        "count".to_string(),
                        ArgValue::Int(i64::try_from(bad.len()).unwrap_or(i64::MAX)),
                    ),
                    ("max".to_string(), ArgValue::Int(i64::from(max))),
                ]),
                positions: bad,
                message: "some times exceed what this format can write".into(),
            });
        }
        Ok(written)
    }

    fn slot_loss(&mut self, code: &'static str, li: usize, l: &Line, slot: Slot) {
        match slot {
            Slot::Start(i) => self.loss_word(code, li, l, i),
            Slot::Head | Slot::LineEnd => self.loss_line(code, li, l),
        }
    }

    /// 單位或前綴的文字：換行換成一個空白（§7.11）。
    fn text(&mut self, s: &str, li: usize, l: &Line, wi: Option<usize>) -> String {
        if !s.contains(['\n', '\r']) {
            return s.to_string();
        }
        let n = s.matches("\r\n").count() + s.replace("\r\n", "").matches(['\n', '\r']).count();
        for _ in 0..n {
            match wi {
                Some(i) => self.loss_word("loss.line_break", li, l, i),
                None => self.loss_line("loss.line_break", li, l),
            }
        }
        s.replace("\r\n", " ").replace(['\n', '\r'], " ")
    }

    /// §7.3：依 IR 重新產生一行。
    fn gen_line(&mut self, li: usize, l: &Line, w: &Written, prec: Prec) -> String {
        let (open, close) = match self.mode {
            Mode::A2 | Mode::Simple => ('<', '>'),
            Mode::Spec | Mode::Dot => ('[', ']'),
        };
        let tag = |v: u32, square: bool| -> Piece {
            if square {
                Piece::Tag(format!("[{}]", prec.fmt(v)))
            } else {
                Piece::Tag(format!("{open}{}{close}", prec.fmt(v)))
            }
        };
        let mut pieces: Vec<Piece> = Vec::new();
        let prefix = self.prefix(l);
        if let Some(h) = w.head {
            pieces.push(tag(h, true));
        }
        let n = l.words.len();
        if n == 0 {
            // 沒有文字的行。點毫秒的 `[行頭][行尾]` 後面沒有字時，讀起來是「同一行唱兩次」：不寫行尾
            match (w.head, w.end) {
                (Some(_), Some(e)) if matches!(self.mode, Mode::A2 | Mode::Spec) => {
                    pieces.push(tag(e, false));
                }
                _ if l.end.is_some() => self.loss_line("loss.line_end", li, l),
                _ => {}
            }
            return self.finish_line(li, l, pieces);
        }
        // 點毫秒、只有空白的行也一樣（`[行頭] [行尾]`）：只寫行頭，空白留著
        if self.mode == Mode::Dot
            && w.head.is_some()
            && prefix.is_none()
            && l.words.iter().all(|x| is_blank(&x.text))
        {
            for (i, word) in l.words.iter().enumerate() {
                if i > 0 {
                    self.loss_word("loss.unit_boundary", li, l, i);
                }
                if word.start.is_some() && !(i == 0 && w.starts[0] == w.head) {
                    self.loss_word("loss.word_time", li, l, i);
                }
                if word.end.is_some() {
                    self.loss_word("loss.word_end", li, l, i);
                }
                let t = self.text(&word.text, li, l, Some(i));
                pieces.push(Piece::Text(t));
            }
            if l.end.is_some() {
                self.loss_line("loss.line_end", li, l);
            }
            return self.finish_line(li, l, pieces);
        }
        if let Some(p) = &prefix {
            let p = self.text(p, li, l, None);
            pieces.push(Piece::Text(p));
        }
        if self.mode == Mode::Simple {
            for (i, word) in l.words.iter().enumerate() {
                if word.start.is_some() && !(i == 0 && w.starts[0] == w.head) {
                    self.loss_word("loss.word_time", li, l, i);
                }
                if word.end.is_some() {
                    self.loss_word("loss.word_end", li, l, i);
                }
                if i > 0 {
                    self.loss_word("loss.unit_boundary", li, l, i);
                }
                let t = self.text(&word.text, li, l, Some(i));
                pieces.push(Piece::Text(t));
            }
            if l.end.is_some() {
                self.loss_line("loss.line_end", li, l);
            }
            return self.finish_line(li, l, pieces);
        }
        let exception = self.blank_first_exception(l, prefix.is_some());
        // 第一個單位
        let w0 = &l.words[0];
        if exception {
            if w0.start.is_some() {
                self.loss_word("loss.word_time", li, l, 0);
            }
            if w0.end.is_some() {
                self.loss_word("loss.word_end", li, l, 0);
            }
            if l.words.get(1).is_some_and(|x| x.start.is_some()) {
                self.loss_word("loss.unit_boundary", li, l, 0);
            }
        } else if let Some(s) = w.starts[0] {
            let square_extra = matches!(self.mode, Mode::Spec | Mode::Dot);
            if square_extra {
                // 仕様書、點毫秒：和行頭不同值才另寫（有前綴時一定寫）
                if prefix.is_some() || Some(s) != w.head {
                    pieces.push(tag(s, true));
                }
            } else {
                pieces.push(tag(s, false));
            }
        }
        let t = self.text(&w0.text, li, l, Some(0));
        pieces.push(Piece::Text(t));
        // 前一個單位寫得出的明寫結束（例外時不寫）
        let mut prev_end = if exception { None } else { w.ends[0] };
        for i in 1..n {
            let word = &l.words[i];
            match (prev_end, w.starts[i]) {
                (Some(e), Some(s)) => {
                    pieces.push(tag(e, false));
                    pieces.push(tag(s, false));
                }
                (Some(_), None) => {
                    self.loss_word("loss.word_end", li, l, i - 1);
                    self.loss_word("loss.unit_boundary", li, l, i);
                }
                (None, Some(s)) => pieces.push(tag(s, false)),
                (None, None) => self.loss_word("loss.unit_boundary", li, l, i),
            }
            let t = self.text(&word.text, li, l, Some(i));
            pieces.push(Piece::Text(t));
            prev_end = w.ends[i];
        }
        // 行尾
        if n == 1 && exception {
            prev_end = None;
        }
        match (prev_end, w.end) {
            (Some(e), Some(le)) => {
                pieces.push(tag(e, false));
                pieces.push(tag(le, false));
            }
            (Some(e), None) => {
                pieces.push(tag(e, false));
                self.loss_word("loss.word_end", li, l, n - 1);
            }
            (None, Some(le)) => pieces.push(tag(le, false)),
            (None, None) => {
                // 最後一個單位只有空白而且有開始：空白變成 trailing_ws、開始變成行尾（§7.12）
                let last = &l.words[n - 1];
                if is_blank(&last.text) && w.starts[n - 1].is_some() && !(n == 1 && exception) {
                    self.loss_word("loss.unit_boundary", li, l, n - 1);
                    self.loss_word("loss.word_time", li, l, n - 1);
                }
            }
        }
        self.finish_line(li, l, pieces)
    }

    /// §7.7 的行尾、§7.11 的跳脫，接成一行。
    fn finish_line(&mut self, li: usize, l: &Line, mut pieces: Vec<Piece>) -> String {
        let last_is_tag = matches!(pieces.last(), Some(Piece::Tag(_)));
        if last_is_tag {
            let mut ws = l.trailing_ws.clone().unwrap_or_default();
            let tags = pieces.iter().filter(|p| matches!(p, Piece::Tag(_))).count();
            let has_end_tag = tags >= 2 || pieces.iter().any(|p| matches!(p, Piece::Text(_)));
            if self.opts.guard_space && has_end_tag && ws.is_empty() {
                ws.push(' ');
            }
            if !ws.is_empty() {
                pieces.push(Piece::Text(ws));
            }
        } else if let Some(Piece::Text(t)) = pieces.last_mut() {
            match self.opts.trailing_space {
                TrailingSpace::Keep => {}
                TrailingSpace::Strip => {
                    let only_blank = l.words.last().is_some_and(|w| is_blank(&w.text));
                    if !only_blank {
                        let kept = t.trim_end_matches([' ', '\t']).len();
                        t.truncate(kept);
                    }
                }
                TrailingSpace::Add => {
                    if !t.ends_with(' ') {
                        t.push(' ');
                    }
                }
            }
        }
        // §7.11：文字段裡有標籤的外形，或沒有時間的行像檔頭標籤、註解
        let mut text_as_tag = false;
        let mut run = String::new();
        let mut any_tag = false;
        let mut check = |run: &mut String| {
            if !run.is_empty() {
                if scan(run).tokens.iter().any(|t| matches!(t, Token::Tag(_))) {
                    text_as_tag = true;
                }
                run.clear();
            }
        };
        for p in &pieces {
            match p {
                Piece::Tag(_) => {
                    any_tag = true;
                    check(&mut run);
                }
                Piece::Text(t) => run.push_str(t),
            }
        }
        check(&mut run);
        let line: String = pieces
            .iter()
            .map(|p| match p {
                Piece::Tag(s) | Piece::Text(s) => s.as_str(),
            })
            .collect();
        if !any_tag
            && !matches!(
                classify(&line),
                LrcLine::Lyric | LrcLine::Blank | LrcLine::MultipleIdTags
            )
        {
            text_as_tag = true;
        }
        if text_as_tag {
            self.loss_line("loss.text_as_tag", li, l);
        }
        line
    }

    /// 檔頭標籤（§7.8）與偏移。
    fn header_plan(&mut self, ruby: &RubyOut) -> TagPlan {
        let tags = &self.doc.meta.tags;
        let target_spec = self.mode == Mode::Spec;
        let target = if target_spec {
            TagOrigin::Spec
        } else {
            TagOrigin::Lrc
        };
        let src_family = match self.doc.source.as_ref().map(|s| s.format.as_str()) {
            Some("spec") => TagOrigin::Spec,
            _ => TagOrigin::Lrc,
        };
        let mut lines: Vec<Option<String>> = vec![None; tags.len()];
        // 偏移：採用的標籤（和來源格式同一族、讀得出的第一個；同一族沒有才用另一族）
        let readable: Vec<usize> = tags
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                t.key.eq_ignore_ascii_case("offset")
                    && matches!(t.origin, TagOrigin::Lrc | TagOrigin::Spec)
                    && offset_value(&t.value).is_some()
            })
            .map(|(i, _)| i)
            .collect();
        let adopted = readable
            .iter()
            .copied()
            .find(|i| tags[*i].origin == src_family)
            .or_else(|| readable.first().copied());
        let meta_offset = self.doc.meta.offset.as_ref();
        let mut new_offset: Option<String> = None;
        let keep_tag = self.opts.offset == OffsetOutput::KeepTag;
        if keep_tag && let Some(off) = meta_offset {
            let value = |spec: bool| -> String {
                let v = i64::from(off.ms.get());
                if spec {
                    v.to_string()
                } else if v == 0 {
                    "0".to_string()
                } else if v < 0 {
                    format!("+{}", -v)
                } else {
                    format!("-{v}")
                }
            };
            let offset_key = if target_spec { "Offset" } else { "offset" };
            let same_family = matches!(
                (off.origin, target),
                (OffsetOrigin::Lrc, TagOrigin::Lrc) | (OffsetOrigin::Spec, TagOrigin::Spec)
            );
            let text = match (&off.raw, adopted) {
                (Some(_), Some(i)) if self.same_format && tags[i].raw.is_some() => {
                    tags[i].raw.clone().unwrap_or_default()
                }
                (Some(raw), _) if same_family => render_tag(target_spec, offset_key, raw),
                _ => render_tag(target_spec, offset_key, &value(target_spec)),
            };
            match adopted {
                Some(i) if off.origin != OffsetOrigin::Other => lines[i] = Some(text),
                _ => new_offset = Some(text),
            }
        }
        for &i in &readable {
            if Some(i) == adopted && keep_tag && meta_offset.is_some() {
                continue;
            }
            if Some(i) == adopted && !keep_tag && meta_offset.is_some() {
                continue; // 換算進時間：採用的那一個不寫，不算失去
            }
            if keep_tag && self.same_format && meta_offset.is_some() {
                lines[i] = tags[i].raw.clone();
            } else {
                self.losses.add("loss.offset_tag", tag_key(i), tag_at(i));
            }
        }
        // 其他標籤
        // 同一個欄位：目標那一族有沒有標籤、目標那一族有值的第一個
        let mut field_has_target = [false; FIELDS.len()];
        let mut field_value: [Option<String>; FIELDS.len()] = Default::default();
        for t in tags {
            let lower = t.key.to_ascii_lowercase();
            if let Some(f) = field_of(t.origin, &lower)
                && t.origin == target
            {
                field_has_target[f] = true;
                if field_value[f].is_none() && !t.value.is_empty() {
                    field_value[f] = Some(t.value.clone());
                }
            }
        }
        let mut filled_empty = [false; FIELDS.len()];
        for (i, t) in tags.iter().enumerate() {
            let lower = t.key.to_ascii_lowercase();
            if lower == "offset" && readable.contains(&i) {
                continue;
            }
            if t.origin == TagOrigin::Spec && is_ruby_key(&lower) {
                match ruby {
                    // 沿用原字典：照原樣寫回原本那些行
                    RubyOut::Reuse => {
                        lines[i] = Some(
                            t.raw
                                .clone()
                                .unwrap_or_else(|| render_tag(true, &t.key, &t.value)),
                        );
                    }
                    // 重新產生：放在原本第一條的位置（下面處理）；不寫的不另列
                    RubyOut::Regen(_) | RubyOut::NotWritten | RubyOut::Skipped => {}
                }
                continue;
            }
            // WebVTT 的簽章標籤值是空的時沒有資訊，不列（README §10.3）
            if t.origin == TagOrigin::Vtt && t.key == "WEBVTT" && t.value.is_empty() {
                continue;
            }
            if !matches!(t.origin, TagOrigin::Lrc | TagOrigin::Spec) {
                self.losses.add("loss.meta", tag_key(i), tag_at(i));
                continue;
            }
            if self.same_format {
                lines[i] =
                    Some(t.raw.clone().unwrap_or_else(|| {
                        render_tag(t.origin == TagOrigin::Spec, &t.key, &t.value)
                    }));
                continue;
            }
            let field = field_of(t.origin, &lower);
            if t.origin == target {
                // 目標那一族都是空值、另一族有值：照解析值寫在目標那一族第一個標籤的位置
                let mut value = t.value.clone();
                if let Some(f) = field
                    && field_value[f].is_none()
                    && !filled_empty[f]
                {
                    filled_empty[f] = true;
                    if let Some(v) = self.parsed_field(f) {
                        value = v;
                        field_value[f] = Some(value.clone());
                    }
                }
                lines[i] = Some(if value == t.value {
                    t.raw
                        .clone()
                        .unwrap_or_else(|| render_tag(target_spec, &t.key, &t.value))
                } else {
                    render_tag(target_spec, &t.key, &value)
                });
                continue;
            }
            // 另一族的標籤
            match field.map(|f| (f, FIELDS[f])) {
                Some((f, (lk, sk))) => {
                    let counterpart = if target_spec { sk } else { lk };
                    match counterpart {
                        Some(k) if !field_has_target[f] => {
                            let key = if target_spec { spec_key_name(k) } else { k };
                            lines[i] = Some(render_tag(target_spec, key, &t.value));
                        }
                        Some(_) => {
                            // 目標那一族已經有：只寫目標那一族的；值不同的列入會失去
                            let written = field_value[f].clone().or_else(|| self.parsed_field(f));
                            if written.as_deref() != Some(t.value.as_str()) {
                                self.losses.add("loss.meta", tag_key(i), tag_at(i));
                            }
                        }
                        None if target_spec => {
                            // LRC 專屬的鍵寫成仕様書：不寫
                            self.losses.add("loss.meta", tag_key(i), tag_at(i));
                        }
                        None => {
                            lines[i] = t
                                .raw
                                .clone()
                                .or_else(|| Some(render_tag(true, &t.key, &t.value)))
                        }
                    }
                }
                None if t.origin == TagOrigin::Lrc && target_spec => {
                    self.losses.add("loss.meta", tag_key(i), tag_at(i));
                }
                None => {
                    lines[i] = Some(t.raw.clone().unwrap_or_else(|| {
                        render_tag(t.origin == TagOrigin::Spec, &t.key, &t.value)
                    }));
                }
            }
        }
        // 寫成仕様書（換寫法）：同一個名稱只寫有值的第一個
        if target_spec && !self.same_format {
            let mut by_name: BTreeMap<String, Vec<usize>> = BTreeMap::new();
            for (i, l) in lines.iter().enumerate() {
                if let Some(text) = l
                    && let Some(rest) = text.trim_start_matches([' ', '\t']).strip_prefix('@')
                {
                    let name: String = rest
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect::<String>()
                        .to_ascii_lowercase();
                    by_name.entry(name).or_default().push(i);
                }
            }
            for idx in by_name.values().filter(|v| v.len() > 1) {
                let keep = idx
                    .iter()
                    .copied()
                    .find(|i| !tags[*i].value.is_empty())
                    .unwrap_or(idx[0]);
                for &i in idx {
                    if i != keep {
                        lines[i] = None;
                        self.losses.add("loss.meta", tag_key(i), tag_at(i));
                    }
                }
            }
        }
        // 位置：after_line；錨點不在主軌時改用它配對的主軌行，再沒有就放檔頭
        let main_ids: Vec<Id> = self
            .main
            .map_or(Vec::new(), |t| t.lines.iter().map(|l| l.id).collect());
        let mut plan = TagPlan {
            header: Vec::new(),
            after: HashMap::new(),
            tail: Vec::new(),
        };
        for (i, text) in lines.into_iter().enumerate() {
            let Some(text) = text else {
                continue;
            };
            let entry = (text, tag_key(i), tag_at(i));
            match tags[i].after_line.and_then(|a| self.anchor(a, &main_ids)) {
                Some(a) => plan.after.entry(a).or_default().push(entry),
                None => plan.header.push(entry),
            }
        }
        if let Some(text) = new_offset {
            plan.header.push((text, (0, 0, 0, 0), Location::default()));
        }
        if let RubyOut::Regen(entries) = ruby {
            let first = tags.iter().position(|t| {
                t.origin == TagOrigin::Spec && is_ruby_key(&t.key.to_ascii_lowercase())
            });
            let block = entries
                .iter()
                .map(|e| (e.clone(), (0, 0, 0, 0), Location::default()));
            match first {
                None => plan.tail.extend(block),
                Some(i) => match tags[i].after_line.and_then(|a| self.anchor(a, &main_ids)) {
                    Some(a) => {
                        // 錨在同一行的標籤裡，照 tags 的順序插在原本那一條的位置
                        let v = plan.after.entry(a).or_default();
                        let at = v.iter().position(|x| x.1 > tag_key(i)).unwrap_or(v.len());
                        v.splice(at..at, block);
                    }
                    None => {
                        let at = plan
                            .header
                            .iter()
                            .position(|x| x.1 > tag_key(i))
                            .unwrap_or(plan.header.len());
                        plan.header.splice(at..at, block);
                    }
                },
            }
        }
        plan
    }

    /// 解析值（ir-reference §4.2）：用在「目標那一族都是空值」時。
    fn parsed_field(&self, f: usize) -> Option<String> {
        let m = &self.doc.meta;
        match f {
            0 => m.title.clone(),
            2 => m.album.clone(),
            3 => m.by.clone(),
            4 => m.edited_by.clone(),
            _ => {
                // artists 等：取另一族有值的第一個標籤的原值
                let (lk, sk) = FIELDS[f];
                m.tags
                    .iter()
                    .find(|t| {
                        let lower = t.key.to_ascii_lowercase();
                        !t.value.is_empty()
                            && ((t.origin == TagOrigin::Lrc && lk == Some(lower.as_str()))
                                || (t.origin == TagOrigin::Spec && sk == Some(lower.as_str())))
                    })
                    .map(|t| t.value.clone())
            }
        }
    }

    fn anchor(&self, a: Id, main_ids: &[Id]) -> Option<Id> {
        if main_ids.contains(&a) {
            return Some(a);
        }
        self.doc
            .tracks
            .iter()
            .filter(|t| t.role != TrackRole::Main)
            .flat_map(|t| t.lines.iter())
            .find(|l| l.id == a)
            .and_then(|l| l.pair)
            .filter(|p| main_ids.contains(p))
    }

    /// 讀音、聲部、強調、格式屬性、非主軌（不輸出）的會失去的資訊。
    fn other_losses(&mut self, lines: &[Line], readings: bool) {
        let cross = !self.same_format;
        if let Some(t) = self.main
            && t.default_part.is_some()
        {
            self.losses.add(
                "loss.part",
                (self.main_idx + 1, 0, 0, 0),
                Location {
                    track: Some(t.id),
                    ..Location::default()
                },
            );
        }
        for (li, l) in lines.iter().enumerate() {
            if cross
                && l.format_attrs
                    .keys()
                    .any(|k| k != "reading_raw" && k != "reading_raw_basis")
            {
                self.loss_line("loss.format_attrs", li, l);
            }
            if l.reading_unaligned.is_some() && !self.opts.reading.dual() {
                self.loss_line("loss.reading_unaligned", li, l);
            }
            // 只輸出雙行：有對不齊整行假名的行，各單位的讀音寫不出（ir-reference §4.8）
            let unaligned_only =
                l.reading_unaligned.is_some() && self.opts.reading == ReadingOutput::DualLine;
            if readings && l.reading_end.is_some() {
                self.loss_line("loss.reading_time", li, l);
            }
            for (wi, w) in l.words.iter().enumerate() {
                if w.part.is_some() {
                    self.loss_word("loss.part", li, l, wi);
                }
                if w.emphasis {
                    self.loss_word("loss.emphasis", li, l, wi);
                }
                if cross && !w.format_attrs.is_empty() {
                    self.loss_word("loss.format_attrs", li, l, wi);
                }
                for r in w.readings.iter().filter(|_| readings || unaligned_only) {
                    let timed = r.segments.iter().any(|s| s.start.is_some());
                    if !time_only(l, wi, r) {
                        self.loss_word("loss.reading", li, l, wi);
                    }
                    if timed {
                        self.loss_word("loss.reading_time", li, l, wi);
                    }
                }
            }
        }
        // 這次沒寫出的非主軌：翻譯、羅馬字 → loss.unpaired_line；同時歌詞 → loss.track
        let selected = crate::formats::sublayout::selected_tracks(self.doc, self.opts);
        for (ti, t) in self.doc.tracks.iter().enumerate() {
            let code = match t.role {
                TrackRole::Main => continue,
                TrackRole::Translation | TrackRole::Romanization if selected.contains(&ti) => {
                    continue;
                }
                TrackRole::Translation | TrackRole::Romanization => "loss.unpaired_line",
                TrackRole::Simultaneous
                    if self.opts.simultaneous
                        == crate::formats::write::SimultaneousOutput::Insert =>
                {
                    continue;
                }
                TrackRole::Simultaneous => "loss.track",
            };
            for (li, l) in t.lines.iter().enumerate() {
                if l.kind == LineKind::Lyric {
                    self.losses.add(
                        code,
                        (ti + 1, li + 1, 0, 0),
                        Location {
                            track: Some(t.id),
                            line: Some(l.id),
                            ..Location::default()
                        },
                    );
                }
            }
        }
    }

    /// 寫不出的字換成 `?`，接成檔。
    fn encode(&mut self, out: Vec<OutLine>) -> Vec<u8> {
        let mut enc = Encoder::new(self.opts.encoding);
        let nl = self.opts.newline.as_str();
        let final_nl = self
            .doc
            .source
            .as_ref()
            .and_then(|s| s.final_newline)
            .unwrap_or(true);
        let mut text = String::new();
        let n = out.len();
        for (k, l) in out.into_iter().enumerate() {
            let (s, bad) = enc.sanitize(&l.text);
            for _ in 0..bad {
                self.losses.add("loss.encoding", l.key, l.at.clone());
            }
            text.push_str(&s);
            if k + 1 < n || final_nl {
                text.push_str(nl);
            }
        }
        enc.encode(&text, self.opts.bom)
    }
}

/// 只存時間的讀音：讀音文字和親文字相同（NFC）。
#[must_use]
pub fn time_only(l: &Line, wi: usize, r: &crate::ir::Reading) -> bool {
    let span = usize::try_from(r.span.max(1)).unwrap_or(1);
    let Some(words) = l.words.get(wi..wi + span) else {
        return false;
    };
    let text: String = words.iter().map(|w| w.text.as_str()).collect();
    let chars: Vec<char> = text.chars().collect();
    let first_len = words[0].text.chars().count();
    let (from, to) = match r.base {
        None => (0, chars.len()),
        Some(b) => {
            let from = usize::try_from(b.from).unwrap_or(0);
            let to_rel = usize::try_from(b.to).unwrap_or(0);
            let to = if span == 1 {
                to_rel
            } else {
                chars.len() - words[span - 1].text.chars().count() + to_rel
            };
            (from.min(first_len), to.min(chars.len()))
        }
    };
    let base: String = chars
        .get(from..to)
        .map(|c| c.iter().collect())
        .unwrap_or_default();
    base.nfc().eq(r.text.nfc())
}

/// 行的有效開始的標籤值（§7.3 的 H）。
fn eff_head(l: &Line) -> Option<Ms> {
    l.start.or_else(|| l.words.iter().find_map(|w| w.start))
}

/// 檔頭標籤的標準寫法（ir-reference §4.2）：`[鍵:值]`、`@鍵=值`。
fn render_tag(spec: bool, key: &str, value: &str) -> String {
    if spec {
        format!("@{key}={value}")
    } else {
        format!("[{key}:{value}]")
    }
}

/// 一行的有效時間（換算偏移之後）。
#[derive(Clone, Debug)]
struct LineTimes {
    start: Option<u32>,
    end: Option<u32>,
    starts: Vec<Option<u32>>,
    ends: Vec<Option<u32>>,
}

impl LineTimes {
    fn all(&self) -> impl Iterator<Item = u32> + '_ {
        self.start
            .into_iter()
            .chain(self.end)
            .chain(self.starts.iter().flatten().copied())
            .chain(self.ends.iter().flatten().copied())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_formats() {
        assert_eq!(Prec::Dec(2).fmt(12_340), "00:12.34");
        assert_eq!(Prec::Dec(3).fmt(6_000_001), "100:00.001");
        assert_eq!(Prec::Dec(0).fmt(65_000), "01:05");
        assert_eq!(Prec::Dec(1).fmt(500), "00:00.5");
        assert_eq!(Prec::SpecExt.fmt(61_230), "01:01:23");
        assert_eq!(round(12_345, 10), 12_350);
        assert_eq!(round(12_344, 10), 12_340);
    }
}
