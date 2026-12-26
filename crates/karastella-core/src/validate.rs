//! 結構規則的檢查（`docs/spec/ir-reference.md` §6.1，加上 Schema 裡 serde 型別表達不了的值檢查）。
//!
//! 這裡只**找出**違規、產生診斷，不修補：外掛的輸出違規就整份拒收（§6.1 註）；
//! 讀專案檔時的修補照 §6.1 的表另外做。時間規則（§6.2）在另一個模組。

use std::collections::{BTreeMap, BTreeSet};

use crate::diag::{Diagnostic, Location, Severity};
use crate::ir::{
    Document, IR_VERSION, Id, Line, LineKind, Marks, Reading, ReadingTiming, TrackRole, Word,
};

/// 檢查整份文件的結構；沒有違規時回傳空的清單。
pub fn check_structure(doc: &Document) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    check_values(doc, &mut out);
    check_ids(doc, &mut out);
    check_main_track(doc, &mut out);
    check_refs(doc, &mut out);
    for track in &doc.tracks {
        if track.scheme.is_some() && track.role != TrackRole::Romanization {
            out.push(err(
                "struct.invalid_field",
                "scheme is only allowed on a romanization track",
                loc_track(track.id),
            ));
        }
        for line in &track.lines {
            check_line_fields(track.id, line, &mut out);
            check_readings(track.id, line, &mut out);
        }
    }
    out
}

fn err(code: &str, message: &str, at: Location) -> Diagnostic {
    let d = Diagnostic::new(Severity::Error, code, message).at(at);
    // 訊息裡選哪一句（diagnostics §6.2）
    let pick = |rules: &[(&str, &'static str)]| {
        rules
            .iter()
            .find(|(part, _)| message.contains(part))
            .map(|(_, value)| *value)
    };
    let (key, value) = match code {
        "struct.dangling_ref" => (
            "ref",
            pick(&[
                ("after_line", "after_line"),
                ("singer", "singer"),
                ("pair", "pair"),
            ]),
        ),
        "struct.invalid_reading" => (
            "rule",
            pick(&[
                ("do not add up", "segments"),
                ("base is outside", "base"),
                ("first start", "first_segment"),
                ("span", "span"),
                ("sorted", "span"),
            ]),
        ),
        "struct.invalid_field" => (
            "field",
            pick(&[
                ("passthrough", "passthrough"),
                ("reading_end", "reading_end"),
                ("reading_unaligned", "reading_unaligned"),
                ("scheme", "scheme"),
            ]),
        ),
        _ => return d,
    };
    match value {
        Some(v) => d.arg(key, v),
        None => d,
    }
}

fn loc_track(track: Id) -> Location {
    Location {
        track: Some(track),
        ..Location::default()
    }
}

fn loc_line(track: Id, line: Id) -> Location {
    Location {
        track: Some(track),
        line: Some(line),
        ..Location::default()
    }
}

fn loc_word(track: Id, line: Id, word: Id) -> Location {
    Location {
        track: Some(track),
        line: Some(line),
        word: Some(word),
        ..Location::default()
    }
}

fn loc_reading(track: Id, line: Id, word: Id, reading: usize) -> Location {
    Location {
        reading: u32::try_from(reading).ok(),
        ..loc_word(track, line, word)
    }
}

/// 純量值的個數（§1 原則 7：位置一律用純量值索引）。
fn scalar_len(s: &str) -> u32 {
    u32::try_from(s.chars().count()).unwrap_or(u32::MAX)
}

// ---- Schema 的值（serde 型別表達不了的） ----

fn check_values(doc: &Document, out: &mut Vec<Diagnostic>) {
    let invalid = |message: &str, at: Location| err("struct.invalid_value", message, at);
    if doc.ir_version != IR_VERSION {
        out.push(Diagnostic::new(
            Severity::Error,
            "struct.invalid_value",
            format!("unsupported ir_version {}", doc.ir_version),
        ));
    }
    for s in &doc.singers {
        if s.name.is_empty() {
            out.push(invalid("singer name is empty", Location::default()));
        }
        if let Some(c) = &s.color
            && !is_hex_color(c)
        {
            out.push(invalid("singer color is not #RRGGBB", Location::default()));
        }
    }
    for t in &doc.tracks {
        if let Some(lang) = &t.lang
            && !is_lang_tag(lang)
        {
            out.push(invalid("track lang is not a language tag", loc_track(t.id)));
        }
        for l in &t.lines {
            if let Some(lr) = &l.reading_unaligned {
                if lr.text.is_empty() {
                    out.push(invalid(
                        "reading_unaligned text is empty",
                        loc_line(t.id, l.id),
                    ));
                }
                if lr.segments.iter().any(|s| s.text.is_empty()) {
                    out.push(invalid("segment text is empty", loc_line(t.id, l.id)));
                }
            }
            for w in &l.words {
                if w.text.is_empty() {
                    out.push(invalid("word text is empty", loc_word(t.id, l.id, w.id)));
                }
                for (ri, r) in w.readings.iter().enumerate() {
                    let at = loc_reading(t.id, l.id, w.id, ri);
                    if r.text.is_empty() {
                        out.push(invalid("reading text is empty", at.clone()));
                    }
                    if r.span == 0 {
                        out.push(invalid("reading span must be at least 1", at.clone()));
                    }
                    if r.base.is_some_and(|b| b.to == 0) {
                        out.push(invalid("reading base.to must be at least 1", at.clone()));
                    }
                    if r.segments.iter().any(|s| s.text.is_empty()) {
                        out.push(invalid("segment text is empty", at));
                    }
                }
            }
        }
    }
    if let Some(src) = &doc.source {
        if !is_format_id(&src.format) {
            out.push(invalid(
                "source format is not a known FormatId",
                Location::default(),
            ));
        }
        if let Some(e) = &src.encoding
            && (e.is_empty()
                || !e
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._:-".contains(c)))
        {
            out.push(invalid(
                "source encoding is not a lowercase label",
                Location::default(),
            ));
        }
        if let Some(c) = src.encoding_confidence
            && !(0.0..=1.0).contains(&c)
        {
            out.push(invalid(
                "encoding_confidence is out of 0..=1",
                Location::default(),
            ));
        }
        if let Some(d) = src.decimals
            && !(1..=3).contains(&d)
        {
            out.push(invalid("decimals must be 1, 2 or 3", Location::default()));
        }
        if let Some(h) = &src.sha256
            && !(h.len() == 64
                && h.chars()
                    .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)))
        {
            out.push(invalid(
                "sha256 is not 64 lowercase hex digits",
                Location::default(),
            ));
        }
    }
}

fn is_hex_color(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 7 && b[0] == b'#' && b[1..].iter().all(u8::is_ascii_hexdigit)
}

/// `^[A-Za-z]{2,8}(-[A-Za-z0-9]{1,8})*$`
pub(crate) fn is_lang_tag(s: &str) -> bool {
    let mut parts = s.split('-');
    let first_ok = parts
        .next()
        .is_some_and(|p| (2..=8).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphabetic()));
    first_ok
        && parts.all(|p| (1..=8).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// ir.schema.json 的 `source.format`：內建格式或 `ext:<外掛 id>:<格式 id>`（ir-reference §4.9、§12.6）。
fn is_format_id(s: &str) -> bool {
    crate::settings::schema::is_format(s)
}

// ---- 識別碼（§6.1 第 1 列、§8） ----

fn check_ids(doc: &Document, out: &mut Vec<Diagnostic>) {
    let mut seen: BTreeSet<Id> = BTreeSet::new();
    let mut check = |id: Id, at: Location, out: &mut Vec<Diagnostic>| {
        if !seen.insert(id) {
            out.push(err(
                "struct.duplicate_id",
                "id is used more than once",
                at.clone(),
            ));
        }
        if id >= doc.next_id {
            out.push(err("struct.duplicate_id", "id is not below next_id", at));
        }
    };
    for s in &doc.singers {
        check(s.id, Location::default(), out);
    }
    for t in &doc.tracks {
        check(t.id, loc_track(t.id), out);
        for l in &t.lines {
            check(l.id, loc_line(t.id, l.id), out);
            for w in &l.words {
                check(w.id, loc_word(t.id, l.id, w.id), out);
            }
        }
    }
}

// ---- 主軌（§6.1 第 2 列） ----

fn check_main_track(doc: &Document, out: &mut Vec<Diagnostic>) {
    let mains = doc
        .tracks
        .iter()
        .filter(|t| t.role == TrackRole::Main)
        .count();
    if mains != 1 {
        out.push(
            Diagnostic::new(
                Severity::Error,
                "struct.main_track",
                format!("expected exactly one main track, found {mains}"),
            )
            .arg("count", u32::try_from(mains).unwrap_or(u32::MAX))
            .arg("problem", if mains == 0 { "missing" } else { "multiple" }),
        );
    }
}

// ---- 參照（§6.1 第 3～5 列） ----

fn check_refs(doc: &Document, out: &mut Vec<Diagnostic>) {
    let main_lyric_lines: BTreeSet<Id> = doc
        .tracks
        .iter()
        .filter(|t| t.role == TrackRole::Main)
        .flat_map(|t| t.lines.iter())
        .filter(|l| l.kind == LineKind::Lyric)
        .map(|l| l.id)
        .collect();
    let all_lines: BTreeSet<Id> = doc
        .tracks
        .iter()
        .flat_map(|t| t.lines.iter())
        .map(|l| l.id)
        .collect();
    let singers: BTreeSet<Id> = doc.singers.iter().map(|s| s.id).collect();

    for t in &doc.tracks {
        let mut paired: BTreeMap<Id, Id> = BTreeMap::new();
        for l in &t.lines {
            let at = loc_line(t.id, l.id);
            if let Some(p) = l.pair {
                if t.role == TrackRole::Main {
                    out.push(err(
                        "struct.dangling_ref",
                        "a main-track line cannot have pair",
                        at.clone(),
                    ));
                } else if !main_lyric_lines.contains(&p) {
                    out.push(err(
                        "struct.dangling_ref",
                        "pair does not point to a lyric line of the main track",
                        at.clone(),
                    ));
                } else if paired.insert(p, l.id).is_some() {
                    out.push(err(
                        "struct.dangling_ref",
                        "this main-track line is already paired by another line on this track",
                        at.clone(),
                    ));
                }
            }
            let mut line_singers: BTreeSet<Id> = BTreeSet::new();
            for s in &l.singers {
                if !singers.contains(s) {
                    out.push(err(
                        "struct.dangling_ref",
                        "singer id is not in the singer table",
                        at.clone(),
                    ));
                }
                if !line_singers.insert(*s) {
                    out.push(err(
                        "struct.invalid_field",
                        "singer id is listed twice on a line",
                        at.clone(),
                    ));
                }
            }
        }
    }
    for (i, tag) in doc.meta.tags.iter().enumerate() {
        if let Some(a) = tag.after_line
            && !all_lines.contains(&a)
        {
            out.push(err(
                "struct.dangling_ref",
                "after_line does not point to an existing line",
                Location {
                    tag: u32::try_from(i).ok(),
                    ..Location::default()
                },
            ));
        }
    }
}

// ---- 行的欄位（§6.1 第 10～12 列） ----

fn check_line_fields(track: Id, l: &Line, out: &mut Vec<Diagnostic>) {
    let at = loc_line(track, l.id);
    if l.kind == LineKind::Passthrough {
        let only_allowed = l.start.is_none()
            && l.end.is_none()
            && l.words.is_empty()
            && l.singers.is_empty()
            && l.singer_prefix.is_none()
            && l.marks == Marks::default()
            && l.pair.is_none()
            && l.reading_timing == ReadingTiming::Shared
            && l.reading_end.is_none()
            && l.reading_unaligned.is_none()
            && !l.seg_manual
            && l.trailing_ws.is_none();
        if !only_allowed {
            out.push(err(
                "struct.invalid_field",
                "a passthrough line may only have id, kind, raw and format_attrs",
                at.clone(),
            ));
        }
        if l.raw.is_none() {
            out.push(err(
                "struct.invalid_field",
                "a passthrough line must have raw",
                at.clone(),
            ));
        }
    }
    if l.reading_end.is_some() && l.reading_timing != ReadingTiming::Independent {
        out.push(err(
            "struct.invalid_field",
            "reading_end requires reading_timing = independent",
            at.clone(),
        ));
    }
    if l.reading_unaligned.is_some() && l.reading_timing != ReadingTiming::Independent {
        out.push(err(
            "struct.invalid_field",
            "reading_unaligned requires reading_timing = independent",
            at,
        ));
    }
}

// ---- 讀音（§6.1 第 6～9 列） ----

fn check_readings(track: Id, l: &Line, out: &mut Vec<Diagnostic>) {
    let bad = |message: &str, at: Location| err("struct.invalid_reading", message, at);
    if let Some(lr) = &l.reading_unaligned
        && !lr.segments.is_empty()
        && concat(&lr.segments) != lr.text
    {
        out.push(bad(
            "segments do not add up to the text",
            loc_line(track, l.id),
        ));
    }
    for (wi, w) in l.words.iter().enumerate() {
        // 這個單位裡各份讀音在單位文字上佔的範圍（span > 1 的讀音佔到單位結尾）
        let mut ranges: Vec<(u32, u32, usize)> = Vec::new();
        for (ri, r) in w.readings.iter().enumerate() {
            let at = loc_reading(track, l.id, w.id, ri);
            if !r.segments.is_empty() && concat(&r.segments) != r.text {
                out.push(bad("segments do not add up to the text", at.clone()));
            }
            let span = usize::try_from(r.span.max(1)).unwrap_or(usize::MAX);
            let last = wi.checked_add(span - 1).and_then(|i| l.words.get(i));
            let Some(last) = last else {
                out.push(bad("reading span crosses the end of the line", at));
                continue;
            };
            if let Some(range) = reading_range(w, last, r, span) {
                ranges.push((range.0, range.1, ri));
            } else {
                out.push(bad("reading base is outside the text", at.clone()));
                continue;
            }
            for covered in &l.words[wi + 1..wi + span] {
                if !covered.readings.is_empty() {
                    out.push(bad(
                        "another reading lies inside a spanned range",
                        at.clone(),
                    ));
                    break;
                }
            }
            let starts_at_first_char = r.base.is_none_or(|b| b.from == 0);
            if l.reading_timing == ReadingTiming::Shared
                && starts_at_first_char
                && r.segments.first().is_some_and(|s| s.start.is_some())
            {
                out.push(bad(
                    "on a shared line, a reading from the first character must not store its first start",
                    at,
                ));
            }
        }
        // 依範圍排序、不重疊
        for pair in ranges.windows(2) {
            let ((_, prev_end, _), (start, _, ri)) = (pair[0], pair[1]);
            if start < prev_end {
                out.push(bad(
                    "readings on a unit must be sorted and must not overlap",
                    loc_reading(track, l.id, w.id, ri),
                ));
            }
        }
    }
}

fn concat(segments: &[crate::ir::Segment]) -> String {
    segments.iter().map(|s| s.text.as_str()).collect()
}

/// 讀音在第一個單位文字上的範圍 [start, end)；base 超出字數時回傳 None。
fn reading_range(first: &Word, last: &Word, r: &Reading, span: usize) -> Option<(u32, u32)> {
    let first_len = scalar_len(&first.text);
    match (r.base, span) {
        (None, _) => Some((0, first_len)),
        (Some(b), 1) => (b.from < b.to && b.to <= first_len).then_some((b.from, b.to)),
        (Some(b), _) => {
            let last_len = scalar_len(&last.text);
            (b.from < first_len && b.to >= 1 && b.to <= last_len).then_some((b.from, first_len))
        }
    }
}
