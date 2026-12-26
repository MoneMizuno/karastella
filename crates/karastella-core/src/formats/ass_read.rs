//! ASS／SSA 的 reader（`docs/spec/formats/ass.md` §3～§5；README §10.1）。
//!
//! 效果疊層的辨識（§4.1 ASS-4）是讀完之後的辨識，不在 reader 裡。

use std::collections::BTreeSet;

use crate::diag::{Diagnostic, Location, Severity};
use crate::formats::FormatId;
use crate::formats::ass_text;
use crate::formats::read::{
    self, Clock, Diags, LineOrigins, ReadError, ReadOptions, ReadOutput, at_src, col_of,
};
use crate::formats::srt_read::{TimeForm, read_time};
use crate::ir::{
    Attrs, Base, Document, IR_VERSION, Id, Line, LineKind, Marks, Meta, MetaTag, Ms, Reading,
    ReadingTiming, Segment, Singer, SingerKind, TagOrigin, Track, TrackRole, Word,
};
use crate::lines::SrcLine;
use crate::validate::is_lang_tag;

/// 標準的事件欄位（ASS）。
pub const STD_ASS: [&str; 10] = [
    "layer", "start", "end", "style", "name", "marginl", "marginr", "marginv", "effect", "text",
];
/// 標準的事件欄位（SSA）。
pub const STD_SSA: [&str; 10] = [
    "marked", "start", "end", "style", "name", "marginl", "marginr", "marginv", "effect", "text",
];

const KNOWN: [&str; 8] = [
    "[script info]",
    "[v4+ styles]",
    "[v4 styles]",
    "[events]",
    "[fonts]",
    "[graphics]",
    "[aegisub project garbage]",
    "[aegisub extradata]",
];

/// libass 分大小寫的鍵（§3.3）。
pub(crate) const LIBASS_KEYS: [&str; 11] = [
    "ScriptType",
    "PlayResX",
    "PlayResY",
    "LayoutResX",
    "LayoutResY",
    "Timer",
    "WrapStyle",
    "ScaledBorderAndShadow",
    "Kerning",
    "YCbCr Matrix",
    "Language",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Pre,
    Info,
    Styles,
    Events,
    Data,
    Other,
}

/// 已知的區段標頭（§3.2）：去掉開頭的空白後以它開頭（不分大小寫）。
pub fn known_header(line: &str) -> Option<&'static str> {
    let t = line.trim_start().to_ascii_lowercase();
    KNOWN.iter().copied().find(|h| t.starts_with(h))
}

/// 資料行（§3.1）：長度 1～80、每個字都在 U+0021～U+0060。
fn is_data_line(line: &str) -> bool {
    let n = line.chars().count();
    (1..=80).contains(&n) && line.chars().all(|c| ('\u{21}'..='\u{60}').contains(&c))
}

/// 欄位名正規化：去掉空白、小寫、`Actor` 當成 `Name`。
pub fn field_name(s: &str) -> String {
    let n: String = s
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    if n == "actor" { "name".into() } else { n }
}

/// 樣式名的比對（§3.4）：去掉開頭的 `*`，`Default` 不分大小寫。
pub fn style_key(s: &str) -> String {
    let t = s.trim().trim_start_matches('*');
    if t.eq_ignore_ascii_case("default") {
        "default".into()
    } else {
        t.to_string()
    }
}

/// 一個事件（第一趟）。
struct Ev {
    comment: bool,
    fields: Vec<(String, String)>,
    text: String,
    raw: String,
    src_line: u32,
}

enum Item {
    Pass(Vec<String>),
    Tag(MetaTag),
    Event(Ev),
}

/// 事件行切欄位（§3.4）：回傳（欄位、Text）。逗號不夠時 None。
pub fn split_event(content: &str, names: &[String]) -> Option<(Vec<(String, String)>, String)> {
    let ti = names.iter().position(|n| n == "text")?;
    let mut rest = content;
    let mut fields = Vec::with_capacity(ti);
    for name in &names[..ti] {
        let k = rest.find(',')?;
        // 同一個欄位名稱出現好幾次：照 libass，後面的蓋掉前面的（§3.4）
        if let Some(p) = fields
            .iter()
            .position(|(n, _): &(String, String)| n == name)
        {
            fields.remove(p);
        }
        fields.push((name.clone(), rest[..k].trim().to_string()));
        rest = &rest[k + 1..];
    }
    Some((fields, rest.to_string()))
}

/// 讀 ASS 時間（§3.5）：回傳（毫秒、寫法、欄位裡有多餘的空白）。
fn read_ass_time(field: &str) -> Option<(TimeForm, bool)> {
    let t = field.trim();
    let b = t.as_bytes();
    let mut i = 0usize;
    let f = read_time(b, &mut i)?;
    (i == b.len()).then_some((f, t.len() != field.len()))
}

/// §3.5 表一、表二。回傳（代碼、form）。
fn time_form(f: &TimeForm, spaces: bool) -> Option<(&'static str, &'static str)> {
    let t1 = [
        ("comma", matches!(f.fraction, Some((',', _)))),
        ("no_hours", f.hour_digits.is_none()),
        ("fraction_digits", !matches!(f.fraction, Some((_, 2)))),
    ];
    if let Some((form, _)) = t1.iter().find(|x| x.1) {
        return Some(("time.player_mismatch", form));
    }
    // 小時補了前導零（位數比數值需要的多）。位數很多時 10 的次方會超出 i64：
    // 超出就表示數值一定比它小，算補了零
    let padded = f.hour_digits.is_some_and(|d| {
        d > 1
            && u32::try_from(d - 1)
                .ok()
                .and_then(|e| 10i64.checked_pow(e))
                .is_none_or(|p| f.hour_value < p)
    });
    let t2 = [
        ("hour_digits", padded),
        ("minute_digits", f.minute_digits != 2),
        ("second_digits", f.second_digits != 2),
        ("minute_over_59", f.minute_value >= 60),
        ("second_over_59", f.second_value >= 60),
        ("negative_sign", f.negative_sign && f.ms >= 0),
        ("spaces", spaces),
    ];
    t2.iter()
        .find(|x| x.1)
        .map(|(form, _)| ("time.nonstandard_tag", *form))
}

fn info(code: &str, msg: &str, at: Location) -> Diagnostic {
    Diagnostic::new(Severity::Info, code, msg).at(at)
}

fn new_line(id: Id, kind: LineKind) -> Line {
    Line {
        id,
        kind,
        start: None,
        end: None,
        words: Vec::new(),
        singers: Vec::new(),
        singer_prefix: None,
        marks: Marks::default(),
        pair: None,
        reading_timing: ReadingTiming::Shared,
        reading_end: None,
        reading_unaligned: None,
        seg_manual: false,
        trailing_ws: None,
        format_attrs: Attrs::new(),
        raw: None,
    }
}

/// 讀 ASS／SSA。
pub fn read(bytes: &[u8], opts: &ReadOptions) -> Result<ReadOutput, ReadError> {
    let clock = Clock::start(&opts.limits, bytes.len());
    let mut diags = Diags::new(&opts.limits);
    let src = read::decode(bytes, FormatId::Ass, opts, &mut diags)?;
    // 行數由 reader 分區段時數（README §5.3）
    let lines = read::split(&src, &opts.limits, false, &mut diags)?;
    let ls: Vec<SrcLine<'_>> = lines.lines.clone();
    // ---- 第一趟：區段、標籤、事件 ----
    let mut items: Vec<Item> = Vec::new();
    let mut section = Section::Pre;
    let mut ssa = false;
    let mut script_type: Option<String> = None;
    let mut styles: BTreeSet<String> = BTreeSet::new();
    let mut style_name_idx = 0usize;
    let mut format: Option<(Vec<String>, bool)> = None;
    let mut warned_missing_format = false;
    let mut wrap2 = false;
    let mut counted = 0usize;
    let mut seen_keys: BTreeSet<String> = BTreeSet::new();
    let mut k = 0usize;
    while k < ls.len() {
        let l = ls[k];
        let t = l.text;
        clock.check()?;
        // 資料區段：資料行先判（§3.1）；只有已知的區段標頭結束它
        if section == Section::Data && (is_data_line(t) || known_header(t).is_none()) {
            {
                if let Some(Item::Pass(v)) = items.last_mut() {
                    v.push(t.to_string());
                }
                k += 1;
                continue;
            }
        }
        if let Some(h) = known_header(t) {
            counted += 1;
            section = match h {
                "[script info]" => Section::Info,
                "[v4+ styles]" | "[v4 styles]" => {
                    if h == "[v4 styles]" && script_type.is_none() {
                        ssa = true;
                    }
                    Section::Styles
                }
                "[events]" => Section::Events,
                "[fonts]" | "[graphics]" => Section::Data,
                _ => Section::Other,
            };
            items.push(Item::Pass(vec![t.to_string()]));
            k += 1;
            continue;
        }
        counted += 1;
        let trimmed = t.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed.len() >= 2 {
            diags.push(info(
                "ass.unknown_section",
                "unknown section header; not switched",
                at_src(l.src_line, None),
            ));
            items.push(Item::Pass(vec![t.to_string()]));
            k += 1;
            continue;
        }
        let is_event = t.starts_with("Dialogue:") || t.starts_with("Comment:");
        if is_event && section != Section::Events {
            diags.push(info(
                "ass.stray_event",
                "event outside the [Events] section",
                at_src(l.src_line, None),
            ));
            items.push(Item::Pass(vec![t.to_string()]));
            k += 1;
            continue;
        }
        match section {
            Section::Info => {
                let lead = t.trim_start();
                let tag = !(lead.starts_with(';') || lead.starts_with("!:") || t.is_empty())
                    && t.contains(':');
                if tag {
                    let p = t.find(':').unwrap_or(0);
                    let key = t[..p].trim().to_string();
                    let value = t[p + 1..].trim().to_string();
                    let lower = key.to_ascii_lowercase();
                    if let Some(std) = LIBASS_KEYS.iter().find(|x| x.eq_ignore_ascii_case(&key))
                        && *std != key
                    {
                        diags.push(
                            Diagnostic::new(
                                Severity::Warning,
                                "ass.player_mismatch",
                                "libass does not use this key with this letter case",
                            )
                            .arg("kind", "key_case")
                            .at(at_src(l.src_line, None)),
                        );
                    }
                    if !seen_keys.insert(lower.clone()) {
                        diags.push(
                            info(
                                "meta.duplicate_tag",
                                "duplicate header key",
                                at_src(l.src_line, None),
                            )
                            .arg("key", key.as_str()),
                        );
                    }
                    match lower.as_str() {
                        "scripttype" => {
                            ssa = value.eq_ignore_ascii_case("v4.00");
                            script_type = Some(value.clone());
                        }
                        "wrapstyle" => wrap2 = value.trim() == "2",
                        _ => {}
                    }
                    items.push(Item::Tag(MetaTag {
                        key,
                        value,
                        origin: TagOrigin::Ass,
                        raw: Some(t.to_string()),
                        after_line: None,
                    }));
                } else {
                    items.push(Item::Pass(vec![t.to_string()]));
                }
            }
            Section::Styles => {
                if let Some(rest) = t.strip_prefix("Format:") {
                    style_name_idx = rest
                        .split(',')
                        .map(field_name)
                        .position(|n| n == "name")
                        .unwrap_or(0);
                } else if let Some(rest) = t.strip_prefix("Style:")
                    && let Some(name) = rest.split(',').nth(style_name_idx)
                {
                    styles.insert(style_key(name));
                }
                items.push(Item::Pass(vec![t.to_string()]));
            }
            Section::Events => {
                if let Some(rest) = t.strip_prefix("Format:") {
                    let names: Vec<String> = rest.split(',').map(field_name).collect();
                    let ok = ["start", "end", "text"]
                        .iter()
                        .all(|n| names.iter().any(|x| x == n));
                    if !ok {
                        diags.push(
                            Diagnostic::new(
                                Severity::Error,
                                "ass.bad_format",
                                "Format line has no Start, End or Text",
                            )
                            .at(at_src(l.src_line, None)),
                        );
                    } else if names != STD_ASS.map(String::from)
                        && names != STD_SSA.map(String::from)
                    {
                        diags.push(info(
                            "ass.nonstandard_format",
                            "Format line is not in the standard order",
                            at_src(l.src_line, None),
                        ));
                    }
                    format = Some((names, ok));
                    items.push(Item::Pass(vec![t.to_string()]));
                } else if is_event {
                    let comment = t.starts_with("Comment:");
                    let content = t[if comment { 8 } else { 9 }..].trim_start_matches(' ');
                    let (names, ok) = match &format {
                        Some(f) => f.clone(),
                        None => {
                            if !warned_missing_format {
                                warned_missing_format = true;
                                diags.push(info(
                                    "ass.missing_format",
                                    "event before any Format line in [Events]",
                                    at_src(l.src_line, None),
                                ));
                            }
                            let std = if ssa { STD_SSA } else { STD_ASS };
                            (std.iter().map(|s| s.to_string()).collect(), true)
                        }
                    };
                    match split_event(content, &names).filter(|_| ok) {
                        Some((fields, text)) => items.push(Item::Event(Ev {
                            comment,
                            fields,
                            text,
                            raw: t.to_string(),
                            src_line: l.src_line,
                        })),
                        None => {
                            if ok {
                                diags.push(
                                    Diagnostic::new(
                                        Severity::Error,
                                        "ass.bad_event",
                                        "event has too few fields",
                                    )
                                    .at(at_src(l.src_line, None)),
                                );
                            }
                            items.push(Item::Pass(vec![t.to_string()]));
                        }
                    }
                } else {
                    items.push(Item::Pass(vec![t.to_string()]));
                }
            }
            Section::Pre | Section::Data | Section::Other => {
                items.push(Item::Pass(vec![t.to_string()]));
            }
        }
        k += 1;
    }
    if script_type.is_none() {
        diags.push(Diagnostic::new(
            Severity::Info,
            "ass.missing_script_type",
            "no ScriptType in [Script Info]; VSFilter may not read the events",
        ));
    }
    // ---- 第二趟：事件 → 行 ----
    let effect_of = |e: &Ev| {
        e.fields
            .iter()
            .find(|(n, _)| n == "effect")
            .map(|(_, v)| v.to_ascii_lowercase())
            .unwrap_or_default()
    };
    let has_source = items
        .iter()
        .any(|it| matches!(it, Item::Event(e) if e.comment && effect_of(e) == "karaoke"));
    let has_fx = items
        .iter()
        .any(|it| matches!(it, Item::Event(e) if !e.comment && effect_of(e) == "fx"));
    if has_source {
        diags.push(Diagnostic::new(
            Severity::Info,
            "ass.karaoke_template",
            "the file was made with a karaoke template",
        ));
    } else if has_fx {
        diags.push(Diagnostic::new(
            Severity::Info,
            "ass.fx_without_source",
            "fx lines without a karaoke source line",
        ));
    }
    let mut r = Builder {
        next: 2,
        lines: Vec::new(),
        origins: LineOrigins::default(),
        tags: Vec::new(),
        singers: Vec::new(),
        title: None,
        lang: None,
        diags,
        player_mismatch: false,
        units: 0,
        unit_limit: opts.limits.unit_count,
    };
    let mut last_was_fx = false;
    for it in items {
        clock.check()?;
        match it {
            Item::Pass(v) => {
                last_was_fx = false;
                r.pass(v.join("\n"));
            }
            Item::Tag(mut t) => {
                last_was_fx = false;
                t.after_line = r.lines.last().map(|l| l.id);
                let lower = t.key.to_ascii_lowercase();
                if lower == "title" && r.title.is_none() && !t.value.is_empty() {
                    r.title = Some(t.value.clone());
                }
                if lower == "language" && r.lang.is_none() && is_lang_tag(&t.value) {
                    r.lang = Some(t.value.clone());
                }
                r.tags.push(t);
            }
            Item::Event(e) => {
                let effect = effect_of(&e);
                let fx = !e.comment && effect == "fx" && has_source;
                if fx {
                    counted -= 1;
                    if last_was_fx
                        && let Some(l) = r.lines.last_mut()
                        && let Some(raw) = &mut l.raw
                    {
                        raw.push('\n');
                        raw.push_str(&e.raw);
                    } else {
                        r.pass(e.raw.clone());
                    }
                    last_was_fx = true;
                    continue;
                }
                last_was_fx = false;
                if e.comment && effect != "karaoke" {
                    r.pass(e.raw.clone());
                    continue;
                }
                r.event(&e, wrap2, &styles)?;
            }
        }
    }
    // 資料區段的行不計入（第一趟只數了標頭）
    if counted > opts.limits.line_count {
        return Err(ReadError::line_count(opts.limits.line_count));
    }
    clock.check()?;
    let mut source = read::source_info(FormatId::Ass, &src, &lines);
    if r.player_mismatch {
        source
            .options
            .insert("subtitle.player_mismatch".into(), "on".into());
    }
    let track = Track {
        id: Id::new(1).unwrap_or_else(|| unreachable!()),
        role: TrackRole::Main,
        name: None,
        lang: r.lang.clone().or_else(|| opts.lang.clone()),
        scheme: None,
        default_part: None,
        lines: std::mem::take(&mut r.lines),
    };
    Ok(ReadOutput {
        document: Document {
            ir_version: IR_VERSION,
            meta: Meta {
                title: r.title.clone(),
                tags: std::mem::take(&mut r.tags),
                ..Meta::default()
            },
            singers: std::mem::take(&mut r.singers),
            tracks: vec![track],
            source: Some(source),
            next_id: Id::new(r.next).unwrap_or_else(|| unreachable!()),
        },
        diagnostics: r.diags.finish(),
        origins: std::mem::take(&mut r.origins),
    })
}

struct Builder {
    next: u32,
    lines: Vec<Line>,
    origins: LineOrigins,
    tags: Vec<MetaTag>,
    singers: Vec<Singer>,
    title: Option<String>,
    lang: Option<String>,
    diags: Diags,
    player_mismatch: bool,
    units: usize,
    unit_limit: usize,
}

impl Builder {
    fn id(&mut self) -> Id {
        let v = Id::new(self.next).unwrap_or_else(|| unreachable!());
        self.next = self.next.saturating_add(1);
        v
    }

    fn pass(&mut self, raw: String) {
        let mut l = new_line(self.id(), LineKind::Passthrough);
        l.raw = Some(raw);
        self.lines.push(l);
    }

    fn clamp(&mut self, f: &TimeForm, at: Location) -> Option<Ms> {
        if f.ms < 0 {
            self.diags.push(
                Diagnostic::new(
                    Severity::Error,
                    "time.negative",
                    "negative time stored as 0",
                )
                .at(at),
            );
            return Ms::new(0);
        }
        if f.ms > i64::from(Ms::MAX) {
            self.diags.push(
                Diagnostic::new(
                    Severity::Error,
                    "time.out_of_range",
                    "time exceeds the IR limit; stored as the limit",
                )
                .at(at),
            );
            return Ms::new(Ms::MAX);
        }
        Ms::new(u32::try_from(f.ms).unwrap_or(Ms::MAX))
    }

    /// 一個歌詞事件（§4）。
    #[allow(clippy::too_many_lines)]
    fn event(&mut self, e: &Ev, wrap2: bool, styles: &BTreeSet<String>) -> Result<(), ReadError> {
        let field = |n: &str| {
            e.fields
                .iter()
                .find(|(k, _)| k == n)
                .map(|(_, v)| v.as_str())
        };
        let at = at_src(e.src_line, None);
        let text_col = e.raw.len() - e.text.len();
        let parsed = ass_text::parse(&e.text, wrap2);
        if parsed.drawing_only {
            self.pass(e.raw.clone());
            return Ok(());
        }
        let start = field("start").and_then(read_ass_time);
        let end = field("end").and_then(read_ass_time);
        if start.is_none() && end.is_none() && parsed.units.is_empty() {
            self.diags.push(
                Diagnostic::new(
                    Severity::Error,
                    "cue.bad_timing",
                    "the times cannot be read",
                )
                .arg("missing", "both")
                .at(at.clone()),
            );
            self.pass(e.raw.clone());
            return Ok(());
        }
        let lid = self.id();
        let mut line = new_line(lid, LineKind::Lyric);
        line.raw = Some(e.raw.clone());
        let at_line = Location {
            line: Some(lid),
            ..at.clone()
        };
        // 時間（§3.5）：每個事件最多一條寫法的診斷
        let form = [start, end]
            .iter()
            .flatten()
            .find_map(|(f, sp)| time_form(f, *sp));
        if let Some((code, f)) = form {
            if code == "time.player_mismatch" {
                self.player_mismatch = true;
                self.diags.push(
                    Diagnostic::new(
                        Severity::Warning,
                        code,
                        "libass cannot read this time, or reads it differently",
                    )
                    .arg("form", f)
                    .at(at_line.clone()),
                );
            } else {
                self.diags.push(
                    Diagnostic::new(Severity::Info, code, "time is not in the standard form")
                        .arg("form", f)
                        .at(at_line.clone()),
                );
            }
        }
        let missing = match (start.is_some(), end.is_some()) {
            (true, true) => None,
            (false, true) => Some("start"),
            (true, false) => Some("end"),
            (false, false) => Some("both"),
        };
        if let Some(m) = missing {
            self.diags.push(
                Diagnostic::new(
                    Severity::Error,
                    "cue.bad_timing",
                    "the times cannot be read",
                )
                .arg("missing", m)
                .at(at_line.clone()),
            );
        }
        line.start = start.and_then(|(f, _)| self.clamp(&f, at_line.clone()));
        line.end = end.and_then(|(f, _)| self.clamp(&f, at_line.clone()));
        // Text 的注意事項
        for n in &parsed.notes {
            if self.diags.full(n.code) {
                self.player_mismatch |= n.code == "time.player_mismatch";
                continue;
            }
            let col = Some(col_of(&e.raw, text_col + n.pos));
            let at = Location {
                line: Some(lid),
                ..at_src(e.src_line, col)
            };
            let sev = match n.code {
                "ass.k_no_param"
                | "ass.k_bad_param"
                | "ass.k_negative"
                | "ass.player_mismatch"
                | "time.player_mismatch" => Severity::Warning,
                "reading.ruby_invalid" | "reading.ruby_time_dropped" => Severity::Error,
                _ => Severity::Info,
            };
            if n.code == "time.player_mismatch" {
                self.player_mismatch = true;
            }
            let mut d = Diagnostic::new(sev, n.code, "see ass.md §3.6～§3.8").at(at);
            if let Some(f) = n.form {
                // ass.player_mismatch 的參數叫 kind（diagnostics §6.2；form 只給時間寫法）
                let name = if n.code == "ass.player_mismatch" {
                    "kind"
                } else {
                    "form"
                };
                d = d.arg(name, f);
            }
            if let Some(rz) = n.reason {
                d = d.arg("reason", rz);
            }
            self.diags.push(d);
        }
        // 單位與時間（§4.3）
        let ev_start = line.start.map(|m| i64::from(m.get()));
        let ev_end = line.end.map(|m| i64::from(m.get()));
        if parsed.karaoke
            && let (Some(s), Some(en)) = (ev_start, ev_end)
            && parsed.k_sum != en - s
        {
            self.diags.push(info(
                "ass.k_sum",
                "the karaoke durations do not add up to the event length",
                at_line.clone(),
            ));
        }
        self.units += parsed.units.len();
        if self.units > self.unit_limit {
            return Err(ReadError::unit_count(self.unit_limit));
        }
        let abs = |off: i64| -> Option<Ms> {
            let s = ev_start?;
            Ms::new(
                u32::try_from(s.saturating_add(off).clamp(0, i64::from(Ms::MAX)))
                    .unwrap_or(Ms::MAX),
            )
        };
        let n = parsed.units.len();
        let mut words: Vec<Word> = Vec::with_capacity(n);
        for (i, u) in parsed.units.iter().enumerate() {
            let mut w = Word {
                id: self.id(),
                text: u.text.clone(),
                start: None,
                end: None,
                readings: Vec::new(),
                part: None,
                emphasis: false,
                format_attrs: Attrs::new(),
            };
            if let Some(kind) = &u.kind {
                w.format_attrs.insert("ass.k".into(), kind.clone());
            }
            if let (Some(off), Some(_)) = (u.start, ev_start) {
                let st = abs(off);
                if !(i == 0 && off == 0) {
                    w.start = st;
                }
                // `\k` 的值在解析時已經飽和（可以到 i64 的上限），這裡的加法也要飽和（模糊測試抓到）
                let end_off = off.saturating_add(u.dur);
                let next_off = parsed.units.get(i + 1).and_then(|x| x.start);
                let ends_differ = match next_off {
                    Some(nx) => nx != end_off,
                    None => {
                        i + 1 == n
                            && ev_end.is_some_and(|en| {
                                Some(en) != ev_start.map(|s| s.saturating_add(end_off))
                            })
                    }
                };
                if ends_differ && (i + 1 < n || next_off.is_none()) {
                    w.end = abs(end_off);
                }
            }
            if let Some(rb) = &u.ruby {
                let len = u.text.chars().count();
                let base = (rb.base != (0, len)).then(|| Base {
                    from: u32::try_from(rb.base.0).unwrap_or(0),
                    to: u32::try_from(rb.base.1).unwrap_or(0),
                });
                let segments: Vec<Segment> = if ev_start.is_some() {
                    rb.segments
                        .iter()
                        .map(|(t, s)| Segment {
                            text: t.clone(),
                            start: s.and_then(abs),
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                let segments = if segments.iter().all(|s| s.start.is_none()) {
                    Vec::new()
                } else {
                    segments
                };
                w.readings.push(Reading {
                    text: rb.text.clone(),
                    base,
                    span: 1,
                    segments,
                });
            }
            words.push(w);
        }
        line.words = words;
        // 欄位（§4.2）
        for (k, v) in &e.fields {
            let key = match k.as_str() {
                "start" | "end" | "text" => continue,
                "name" => {
                    if !v.is_empty() {
                        let id = match self.singers.iter().find(|s| &s.name == v) {
                            Some(s) => s.id,
                            None => {
                                let id = self.id();
                                self.singers.push(Singer {
                                    id,
                                    name: v.clone(),
                                    reading: None,
                                    color: None,
                                    kind: SingerKind::Person,
                                });
                                id
                            }
                        };
                        line.singers.push(id);
                    }
                    continue;
                }
                "layer" => "ass.layer".to_string(),
                "marked" => "ass.marked".to_string(),
                "style" => {
                    if !styles.contains(&style_key(v)) {
                        self.diags.push(info(
                            "ass.unknown_style",
                            "the event uses a style that is not defined",
                            at_line.clone(),
                        ));
                    }
                    "ass.style".to_string()
                }
                "marginl" => "ass.margin_l".to_string(),
                "marginr" => "ass.margin_r".to_string(),
                "marginv" => "ass.margin_v".to_string(),
                "effect" => "ass.effect".to_string(),
                other => format!("ass.field.{other}"),
            };
            line.format_attrs.insert(key, v.clone());
        }
        if e.comment {
            line.format_attrs
                .insert("ass.event".into(), "Comment".into());
        }
        if e.text.contains(['{', '\\']) {
            line.format_attrs
                .insert("ass.markup".into(), e.text.clone());
        }
        // seg_manual（README §10.1）
        let w = &line.words;
        let timed = w.iter().any(|x| x.start.is_some() || x.end.is_some());
        line.seg_manual = timed
            && (w.len() >= 2
                || w.iter().any(|x| x.end.is_some())
                || w.first()
                    .is_some_and(|x| x.start.is_some() && x.start != line.start));
        self.origins.order.insert(line.id, (e.src_line, 0));
        self.lines.push(line);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_and_times() {
        let names: Vec<String> = STD_ASS.iter().map(|s| s.to_string()).collect();
        let (f, t) =
            split_event("0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a, b", &names).expect("切得出");
        assert_eq!(f.len(), 9);
        assert_eq!(t, "a, b");
        let (tf, sp) = read_ass_time(" 0:00:01.50 ").expect("讀得出");
        assert_eq!((tf.ms, sp), (1_500, true));
        assert_eq!(
            time_form(&read_ass_time("01:00:00.00").expect("x").0, false),
            Some(("time.nonstandard_tag", "hour_digits"))
        );
        assert_eq!(
            time_form(&read_ass_time("0:00:01.500").expect("x").0, false),
            Some(("time.player_mismatch", "fraction_digits"))
        );
        assert!(known_header("  [Script Info] extra").is_some());
        assert!(known_header("[V4 Styles+]").is_none());
    }

    /// `Format:` 行同名的欄位：照 libass，後面的蓋掉前面的（§3.4；屬性測試找到：
    /// 原本每個 Name 欄各加一位演唱者，同一個人在一行裡列兩次，IR 結構不合法）。
    #[test]
    fn duplicate_format_names_last_wins() {
        let names: Vec<String> = ["start", "end", "name", "name", "text"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let (f, t) = split_event("0:00:01.00,0:00:02.00,A,B,x", &names).expect("切得出");
        assert_eq!(f.iter().filter(|(n, _)| n == "name").count(), 1);
        assert!(f.contains(&("name".to_string(), "B".to_string())));
        assert_eq!(t, "x");
        let src = "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
                   Format: Start, End, Name, Name, Text\n\
                   Dialogue: 0:00:01.00,0:00:02.00,A,A,x\n";
        let r = read(src.as_bytes(), &ReadOptions::default()).expect("讀得出");
        assert!(crate::validate::check_structure(&r.document).is_empty());
        assert_eq!(r.document.singers.len(), 1);
    }
}
