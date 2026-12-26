//! WebVTT 的 reader（`docs/spec/formats/webvtt.md` §3～§5；README §10.1）。

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use crate::diag::{Diagnostic, Location, Severity};
use crate::formats::FormatId;
use crate::formats::read::{
    self, Clock, Copied, Diags, LineOrigins, ReadError, ReadOptions, ReadOutput, at_src, col_of,
};
use crate::formats::srt_read::{TimeForm, looks_like_time_line, read_time};
use crate::formats::vtt_text::{self, CueText, Stamp, TextNote};
use crate::ir::{
    Attrs, Base, Document, IR_VERSION, Id, Line, LineKind, Marks, Meta, MetaTag, Ms, Reading,
    ReadingTiming, Segment, Singer, SingerKind, TagOrigin, Track, TrackRole, Word,
};
use crate::lines::{SrcLine, is_blank};
use crate::validate::is_lang_tag;

/// WebVTT 時間行的空白：半形空白、Tab、FF（§3.4）。
fn is_ws(b: u8) -> bool {
    b == b' ' || b == b'\t' || b == 0x0C
}

/// 讀好的時間行。
#[derive(Clone, Debug)]
pub struct VttTiming<'a> {
    pub start: TimeForm,
    pub end: TimeForm,
    pub rest: &'a str,
    /// 行首有空白、`-->` 的一側沒有空白或用了 FF、結束時間和設定之間沒有空白（§3.4 表二的 `spaces`）。
    pub spacing_off: bool,
}

/// 讀時間行（§3.4）；不合外形時 None。
pub fn parse_timing(line: &str) -> Option<VttTiming<'_>> {
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() && is_ws(b[i]) {
        i += 1;
    }
    let lead = i > 0;
    let start = read_time(b, &mut i)?;
    let s1 = i;
    while i < b.len() && is_ws(b[i]) {
        i += 1;
    }
    let before = &b[s1..i];
    if !b[i..].starts_with(b"-->") {
        return None;
    }
    i += 3;
    let s2 = i;
    while i < b.len() && is_ws(b[i]) {
        i += 1;
    }
    let after = &b[s2..i];
    let end = read_time(b, &mut i)?;
    let rest = &line[i..];
    let bad_side = |s: &[u8]| s.is_empty() || s.contains(&0x0C);
    let glued = !rest.is_empty() && !is_ws(rest.as_bytes()[0]);
    Some(VttTiming {
        start,
        end,
        rest,
        spacing_off: lead || bad_side(before) || bad_side(after) || glued,
    })
}

/// §3.4 表一：瀏覽器讀不了、或讀法不同的時間寫法。
pub(crate) fn is_player_mismatch(t: &TimeForm) -> bool {
    time_form(t).is_some_and(|x| x.0 == "time.player_mismatch")
}

/// §3.4 表一、表二（一個時間）。回傳（代碼、form）。
fn time_form(t: &TimeForm) -> Option<(&'static str, &'static str)> {
    let table1: [(&str, bool); 7] = [
        ("comma", matches!(t.fraction, Some((',', _)))),
        ("fraction_digits", !matches!(t.fraction, Some((_, 3)))),
        ("minute_digits", t.minute_digits != 2),
        ("second_digits", t.second_digits != 2),
        ("minute_over_59", t.minute_value >= 60),
        ("second_over_59", t.second_value >= 60),
        ("negative_sign", t.negative_sign),
    ];
    if let Some((f, _)) = table1.iter().find(|x| x.1) {
        return Some(("time.player_mismatch", f));
    }
    (t.hour_digits == Some(1)).then_some(("time.nonstandard_tag", "hour_digits"))
}

fn form_diag(code: &str, form: &str, at: Location) -> Diagnostic {
    let (sev, msg) = if code == "time.player_mismatch" {
        (
            Severity::Warning,
            "browsers cannot read this time, or read it differently",
        )
    } else {
        (Severity::Info, "time is not in the standard form")
    };
    Diagnostic::new(sev, code, msg).arg("form", form).at(at)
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

struct Reader<'o> {
    opts: &'o ReadOptions,
    diags: Diags,
    next: u32,
    units: usize,
    singers: Vec<Singer>,
    lines: Vec<Line>,
    origins: LineOrigins,
    tags: Vec<MetaTag>,
    seen_ids: BTreeSet<String>,
    player_mismatch: bool,
    /// （有時間的數量、其中不到 1 小時卻寫了小時的數量）
    hours: (usize, usize),
    first_cue_seen: bool,
    lang: Option<String>,
    copied: Copied,
}

/// 讀 WebVTT。
pub fn read(bytes: &[u8], opts: &ReadOptions) -> Result<ReadOutput, ReadError> {
    let clock = Clock::start(&opts.limits, bytes.len());
    let mut diags = Diags::new(&opts.limits);
    let src = read::decode(bytes, FormatId::Vtt, opts, &mut diags)?;
    if src.decision.encoding != encoding_rs::UTF_8 {
        diags.push(Diagnostic::new(
            Severity::Warning,
            "vtt.not_utf8",
            "the file is not decoded as UTF-8; browsers always read UTF-8",
        ));
    }
    let lines = read::split(&src, &opts.limits, true, &mut diags)?;
    let ls: Vec<SrcLine<'_>> = lines.lines.clone();
    let mut r = Reader {
        opts,
        diags,
        next: 2,
        units: 0,
        singers: Vec::new(),
        lines: Vec::new(),
        origins: LineOrigins::default(),
        tags: Vec::new(),
        seen_ids: BTreeSet::new(),
        player_mismatch: false,
        hours: (0, 0),
        first_cue_seen: false,
        lang: None,
        copied: Copied::new(&opts.limits),
    };
    let mut i = r.header(&ls);
    // 區塊（§3.2）
    while i < ls.len() {
        if ls[i].text.is_empty() {
            i += 1;
            continue;
        }
        let mut block: Vec<usize> = Vec::new();
        while i < ls.len() && !ls[i].text.is_empty() {
            if ls[i].text.contains("-->") {
                let ok =
                    block.is_empty() || (block.len() == 1 && !ls[block[0]].text.contains("-->"));
                if !ok {
                    let at = at_src(ls[i].src_line, None);
                    r.diags.push(info(
                        "cue.missing_blank",
                        "no blank line before the cue",
                        at,
                    ));
                    break;
                }
            }
            block.push(i);
            i += 1;
        }
        clock.check()?;
        r.block(&ls, &block)?;
    }
    clock.check()?;
    // 檔頭的 Language:（§4.4）
    if r.lang.is_none() {
        for t in &r.tags {
            if t.key.eq_ignore_ascii_case("language") {
                if is_lang_tag(&t.value) {
                    r.lang = Some(t.value.clone());
                    break;
                }
                r.diags.push(Diagnostic::new(
                    Severity::Info,
                    "vtt.bad_lang",
                    "the language is not a valid BCP 47 tag",
                ));
            }
        }
    }
    let mut source = read::source_info(FormatId::Vtt, &src, &lines);
    if r.player_mismatch {
        source
            .options
            .insert("subtitle.player_mismatch".into(), "on".into());
    }
    if r.hours.0 > 0 && r.hours.1 == 0 {
        source.options.insert("vtt.hours".into(), "omit".into());
    }
    let starts: Vec<Ms> = r.lines.iter().filter_map(|l| l.start).collect();
    if starts.windows(2).any(|w| w[1] < w[0]) {
        source.options.insert("vtt.unsorted".into(), "on".into());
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

impl Reader<'_> {
    fn id(&mut self) -> Id {
        let v = Id::new(self.next).unwrap_or_else(|| unreachable!());
        self.next = self.next.saturating_add(1);
        v
    }

    /// 簽章與檔頭（§3.1、§3.2、§5.1）。回傳第一個區塊開始找的行。
    fn header(&mut self, ls: &[SrcLine<'_>]) -> usize {
        let sig_ok = |t: &str| {
            t.strip_prefix("WEBVTT")
                .is_some_and(|r| r.is_empty() || r.starts_with([' ', '\t']))
        };
        let first_text = ls.iter().position(|l| !is_blank(l.text));
        let sig = if ls.first().is_some_and(|l| sig_ok(l.text)) {
            Some(0)
        } else {
            self.diags.push(
                Diagnostic::new(
                    Severity::Error,
                    "vtt.bad_signature",
                    "the first line is not a WEBVTT signature; browsers will not read this file",
                )
                .at(at_src(1, None)),
            );
            first_text.filter(|&k| {
                ls[k]
                    .text
                    .get(..6)
                    .is_some_and(|p| p.eq_ignore_ascii_case("WEBVTT"))
            })
        };
        let Some(k) = sig else {
            return 0;
        };
        let t = ls[k].text;
        let value = t.get(6..).unwrap_or("");
        let value = value.strip_prefix([' ', '\t']).unwrap_or(value).to_string();
        self.tags.push(MetaTag {
            key: "WEBVTT".into(),
            value,
            origin: TagOrigin::Vtt,
            raw: Some(t.to_string()),
            after_line: None,
        });
        let mut i = k + 1;
        while i < ls.len() && !ls[i].text.is_empty() && !ls[i].text.contains("-->") {
            let line = ls[i].text;
            let split = line.find([':', '=']);
            let (key, value) = match split {
                Some(p) => (line[..p].trim(), line[p + 1..].trim()),
                None => (line.trim(), ""),
            };
            self.tags.push(MetaTag {
                key: key.to_string(),
                value: value.to_string(),
                origin: TagOrigin::Vtt,
                raw: Some(line.to_string()),
                after_line: None,
            });
            self.diags.push(info(
                "vtt.header_line",
                "header line other than the signature",
                at_src(ls[i].src_line, None),
            ));
            i += 1;
        }
        i
    }

    fn note_time(&mut self, t: &TimeForm, at: Location) {
        self.hours.0 += 1;
        if t.hour_digits.is_some() && t.ms < 3_600_000 {
            self.hours.1 += 1;
        }
        if let Some((code, form)) = time_form(t) {
            if code == "time.player_mismatch" {
                self.player_mismatch = true;
            }
            self.diags.push(form_diag(code, form, at));
        }
    }

    fn clamp(&mut self, t: &TimeForm, at: Location) -> Option<Ms> {
        if t.ms < 0 {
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
        if t.ms > i64::from(Ms::MAX) {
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
        Ms::new(u32::try_from(t.ms).unwrap_or(Ms::MAX))
    }

    /// 一個區塊（§3.2～§4）。
    fn block(&mut self, ls: &[SrcLine<'_>], block: &[usize]) -> Result<(), ReadError> {
        let first = ls[block[0]];
        let time_at = block
            .iter()
            .take(2)
            .position(|&k| ls[k].text.contains("-->"));
        let Some(ti) = time_at else {
            // NOTE、STYLE、REGION、看不懂的區塊 → 原樣行
            let t = first.text;
            let word = |w: &str| {
                t == w
                    || t.strip_prefix(w)
                        .is_some_and(|r| r.trim_matches([' ', '\t', '\u{000C}']).is_empty())
            };
            let at = at_src(first.src_line, None);
            if word("STYLE") || word("REGION") {
                if self.first_cue_seen {
                    self.diags.push(
                        Diagnostic::new(
                            Severity::Warning,
                            "vtt.late_block",
                            "STYLE or REGION after the first cue; browsers skip it",
                        )
                        .at(at),
                    );
                }
            } else if !(t == "NOTE" || t.starts_with("NOTE ") || t.starts_with("NOTE\t")) {
                self.diags
                    .push(info("vtt.stray_block", "block that browsers skip", at));
            }
            let mut line = new_line(self.id(), LineKind::Passthrough);
            line.raw = Some(
                block
                    .iter()
                    .map(|&k| ls[k].text)
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
            self.lines.push(line);
            return Ok(());
        };
        let tl = ls[block[ti]];
        let lid = self.id();
        let mut line = new_line(lid, LineKind::Lyric);
        if ti == 1 {
            let id = first.text.to_string();
            if !self.seen_ids.insert(id.clone()) {
                self.diags.push(info(
                    "vtt.duplicate_id",
                    "cue identifier is used more than once",
                    at_src(first.src_line, None),
                ));
            }
            line.format_attrs.insert("vtt.id".into(), id);
        }
        let text_lines: Vec<&SrcLine<'_>> = block[ti + 1..].iter().map(|&k| &ls[k]).collect();
        let at_line = |col: Option<u32>| Location {
            line: Some(lid),
            ..at_src(tl.src_line, col)
        };
        let timing = parse_timing(tl.text);
        match &timing {
            Some(t) => {
                for x in [t.start, t.end] {
                    let at = at_line(Some(col_of(tl.text, x.pos)));
                    self.note_time(&x, at);
                }
                if t.spacing_off && time_form(&t.start).is_none() && time_form(&t.end).is_none() {
                    self.diags.push(form_diag(
                        "time.nonstandard_tag",
                        "spaces",
                        at_line(Some(1)),
                    ));
                }
                line.start = self.clamp(&t.start, at_line(Some(col_of(tl.text, t.start.pos))));
                line.end = self.clamp(&t.end, at_line(Some(col_of(tl.text, t.end.pos))));
                let settings = t.rest.trim_matches([' ', '\t', '\u{000C}']);
                if !settings.is_empty() {
                    line.format_attrs
                        .insert("vtt.settings".into(), settings.to_string());
                }
                if line.start.is_some() {
                    self.first_cue_seen = true;
                }
            }
            None => {
                self.diags.push(
                    Diagnostic::new(
                        Severity::Error,
                        "cue.bad_timing",
                        "the time line cannot be read; the cue has no time",
                    )
                    .arg("missing", "both")
                    .at(at_line(None)),
                );
                line.format_attrs
                    .insert("vtt.bad_timing".into(), tl.text.to_string());
            }
        }
        for l in &text_lines {
            if looks_like_time_line(l.text) {
                self.diags.push(info(
                    "time.tag_like_text",
                    "text looks like a time line without an arrow",
                    at_src(l.src_line, None),
                ));
            }
        }
        let text: String = text_lines
            .iter()
            .map(|l| l.text)
            .collect::<Vec<_>>()
            .join("\n");
        let mut raw = tl.text.to_string();
        for l in &text_lines {
            raw.push('\n');
            raw.push_str(l.text);
        }
        if timing.is_none() && text_lines.is_empty() {
            line.kind = LineKind::Passthrough;
            line.format_attrs.clear();
            line.raw = Some(
                block
                    .iter()
                    .map(|&k| ls[k].text)
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
            self.lines.push(line);
            return Ok(());
        }
        line.raw = Some(raw);
        if text.contains(['<', '&', '>']) {
            line.format_attrs.insert("vtt.markup".into(), text.clone());
        }
        // 文字裡的位置 → 原檔的行與字
        let offsets: Vec<usize> = text_lines
            .iter()
            .scan(0usize, |acc, l| {
                let s = *acc;
                *acc += l.text.len() + 1;
                Some(s)
            })
            .collect();
        let pos_at = |pos: usize| -> Location {
            let k = offsets.partition_point(|&o| o <= pos).saturating_sub(1);
            match text_lines.get(k) {
                Some(l) => Location {
                    line: Some(lid),
                    ..at_src(l.src_line, Some(col_of(l.text, pos - offsets[k])))
                },
                None => at_src(tl.src_line, None),
            }
        };
        let ct = vtt_text::parse(&text);
        for n in &ct.notes {
            let code = match n {
                TextNote::Unclosed(_) => "vtt.unclosed_tag",
                TextNote::Malformed(_) => "time.malformed_tag",
                TextNote::Ignored(_) => "vtt.ignored_tag",
            };
            if self.diags.full(code) {
                continue;
            }
            match n {
                TextNote::Unclosed(p) => self.diags.push(
                    Diagnostic::new(
                        Severity::Warning,
                        code,
                        "'<' without '>' read as text; browsers eat the text after it",
                    )
                    .at(pos_at(*p)),
                ),
                TextNote::Malformed(p) => self.diags.push(
                    Diagnostic::new(Severity::Error, code, "time tag cannot be read")
                        .at(pos_at(*p)),
                ),
                TextNote::Ignored(p) => {
                    self.diags
                        .push(info(code, "tag that browsers skip", pos_at(*p)))
                }
            }
        }
        self.cue_body(&mut line, &ct, &pos_at)?;
        self.origins.order.insert(line.id, (tl.src_line, 0));
        self.lines.push(line);
        Ok(())
    }

    /// 單位、時間戳、讀音、演唱者、語言（§4.1～§4.4）。
    fn cue_body(
        &mut self,
        line: &mut Line,
        ct: &CueText,
        pos_at: &dyn Fn(usize) -> Location,
    ) -> Result<(), ReadError> {
        let len = ct.base.len();
        // 單位：切分點之間有文字的段
        let mut cuts: BTreeSet<usize> = ct.stamps.iter().map(|s| s.0).collect();
        cuts.extend(ct.vbounds.iter().copied());
        cuts.insert(0);
        cuts.insert(len);
        let points: Vec<usize> = cuts.into_iter().filter(|&p| p <= len).collect();
        let ranges: Vec<(usize, usize)> = points
            .windows(2)
            .map(|w| (w[0], w[1]))
            .filter(|(a, b)| a < b)
            .collect();
        self.units += ranges.len();
        if self.units > self.opts.limits.unit_count {
            return Err(ReadError::unit_count(self.opts.limits.unit_count));
        }
        let mut words: Vec<Word> = ranges
            .iter()
            .map(|&(a, b)| Word {
                id: self.id(),
                text: ct.base[a..b].iter().collect(),
                start: None,
                end: None,
                readings: Vec::new(),
                part: None,
                emphasis: false,
                format_attrs: Attrs::new(),
            })
            .collect();
        // 照順序、不重疊：用二分搜尋找
        let unit_from = |p: usize| ranges.binary_search_by_key(&p, |r| r.0).ok();
        let unit_to = |p: usize| ranges.binary_search_by_key(&p, |r| r.1).ok();
        // 時間戳（§4.1）：同一個位置的一串一起看
        let mut k = 0usize;
        while k < ct.stamps.len() {
            let p = ct.stamps[k].0;
            let mut g: Vec<Stamp> = Vec::new();
            while k < ct.stamps.len() && ct.stamps[k].0 == p {
                g.push(ct.stamps[k].1);
                k += 1;
            }
            let before = p > 0 && !ranges.is_empty();
            let after = p < len && !ranges.is_empty();
            let n = g.len();
            // （時間戳、角色：Some(true)＝下一個單位的開始、Some(false)＝前一個單位的明寫結束、None＝多出來）
            let roles: Vec<Option<bool>> = (0..n)
                .map(|j| match (before, after) {
                    (true, true) if n == 1 => Some(true),
                    (true, true) if j == 0 => Some(false),
                    (true, true) if j == n - 1 => Some(true),
                    (false, true) if j == n - 1 => Some(true),
                    (true, false) if j == 0 => Some(false),
                    _ => None,
                })
                .collect();
            for (st, role) in g.iter().zip(roles) {
                let at = pos_at(st.pos);
                self.note_time(&st.form, at.clone());
                match role {
                    Some(true) => {
                        let v = self.clamp(&st.form, at);
                        if let Some(u) = unit_from(p) {
                            words[u].start = v;
                        }
                    }
                    Some(false) => {
                        let v = self.clamp(&st.form, at);
                        if let Some(u) = unit_to(p) {
                            words[u].end = v;
                        }
                    }
                    None => {
                        let same_as_end =
                            line.end.is_some_and(|e| i64::from(e.get()) == st.form.ms);
                        if !same_as_end {
                            self.diags.push(
                                Diagnostic::new(
                                    Severity::Error,
                                    "time.extra_tag",
                                    "extra time stamp; not used",
                                )
                                .at(at),
                            );
                        }
                    }
                }
            }
        }
        // 讀音（§4.2）
        // 已經放好的：開始 → 佔用到哪裡（彼此不重疊）
        let mut taken: BTreeMap<usize, usize> = BTreeMap::new();
        for g in &ct.groups {
            let at = pos_at(g.pos);
            let (a, b) = g.base;
            let reason = if a >= b {
                Some("base")
            } else if g.reading.is_empty() {
                Some("reading")
            } else {
                None
            };
            if let Some(reason) = reason {
                self.diags.push(
                    Diagnostic::new(
                        Severity::Error,
                        "reading.ruby_invalid",
                        "ruby has an empty base or reading; not applied",
                    )
                    .arg("reason", reason)
                    .at(at),
                );
                continue;
            }
            let (u0, u1) = (
                ranges.partition_point(|r| r.1 <= a),
                ranges.partition_point(|r| r.1 < b),
            );
            if u1 >= ranges.len() {
                continue;
            }
            let occupy_to = if u1 > u0 { ranges[u1].1 } else { b };
            if taken
                .range(..occupy_to)
                .next_back()
                .is_some_and(|(_, &to)| a < to)
            {
                self.diags.push(
                    Diagnostic::new(
                        Severity::Warning,
                        "reading.ruby_overlap",
                        "nested ruby; the inner one wins",
                    )
                    .at(at),
                );
                continue;
            }
            taken.insert(a, occupy_to);
            let from_first = a == ranges[u0].0;
            let unit_eff = words[u0].start.or(if u0 == 0 { line.start } else { None });
            let segments = self.segments(g, from_first, unit_eff, &at);
            let base = (a != ranges[u0].0 || b != ranges[u1].1).then(|| Base {
                from: u32::try_from(a - ranges[u0].0).unwrap_or(u32::MAX),
                to: u32::try_from(b - ranges[u1].0).unwrap_or(u32::MAX),
            });
            words[u0].readings.push(Reading {
                text: g.reading.clone(),
                base,
                span: u32::try_from(u1 - u0 + 1).unwrap_or(1),
                segments,
            });
        }
        for w in &mut words {
            w.readings.sort_by_key(|r| r.base.map_or(0, |x| x.from));
        }
        // 演唱者（§4.3）：照出現的順序，同一位只記一次（連著的字是同一位，只看換人的地方）
        let mut names: Vec<Rc<str>> = Vec::new();
        let mut seen: BTreeSet<Rc<str>> = BTreeSet::new();
        let mut last: Option<&Rc<str>> = None;
        for v in ct.voices.iter().flatten() {
            if last.is_none_or(|l| !Rc::ptr_eq(l, v)) && seen.insert(v.clone()) {
                names.push(v.clone());
            }
            last = Some(v);
        }
        for n in &names {
            let id = match self.singers.iter().find(|s| *s.name == **n) {
                Some(s) => s.id,
                None => {
                    let id = self.id();
                    self.singers.push(Singer {
                        id,
                        name: n.to_string(),
                        reading: None,
                        color: None,
                        kind: SingerKind::Person,
                    });
                    id
                }
            };
            line.singers.push(id);
        }
        let visible_outside = ct
            .base
            .iter()
            .zip(&ct.voices)
            .any(|(c, v)| !c.is_whitespace() && v.is_none());
        if !names.is_empty() && (ct.vcount > 1 || visible_outside) {
            for (w, &(a, _)) in words.iter_mut().zip(&ranges) {
                if let Some(v) = &ct.voices[a] {
                    self.copied.add(v.len())?;
                    w.format_attrs.insert("vtt.voice".into(), v.to_string());
                }
            }
        }
        // 語言（§4.4）：包住整個 cue 的 `<lang>`，取最外層合語法的
        let visible: Vec<usize> = (0..len).filter(|&p| !ct.base[p].is_whitespace()).collect();
        if let (Some(&lo), Some(&hi)) = (visible.first(), visible.last()) {
            let mut wrapping: Vec<&(usize, usize, String, usize)> = ct
                .langs
                .iter()
                .filter(|(s, e, ann, _)| *s <= lo && hi < *e && !ann.is_empty())
                .collect();
            wrapping.sort_by_key(|x| x.3);
            for (_, _, ann, _) in &wrapping {
                if is_lang_tag(ann) {
                    line.format_attrs.insert("vtt.lang".into(), ann.clone());
                    if self.lang.is_none() {
                        self.lang = Some(ann.clone());
                    }
                    break;
                }
                self.diags.push(Diagnostic::new(
                    Severity::Info,
                    "vtt.bad_lang",
                    "the language is not a valid BCP 47 tag",
                ));
            }
        }
        // seg_manual（§4.7）
        let timed = words.iter().any(|w| w.start.is_some() || w.end.is_some());
        let first_differs = words
            .first()
            .is_some_and(|w| w.start.is_some() && w.start != line.start);
        line.seg_manual = (timed
            && (words.len() >= 2 || words.iter().any(|w| w.end.is_some()) || first_differs))
            || (words.len() >= 2 && ct.vcount > 0);
        line.words = words;
        Ok(())
    }

    /// `<rt>` 裡的時間戳 → 段（§4.2）。
    fn segments(
        &mut self,
        g: &vtt_text::RubyGroup,
        from_first: bool,
        unit_eff: Option<Ms>,
        at: &Location,
    ) -> Vec<Segment> {
        let chars: Vec<char> = g.reading.chars().collect();
        let n = chars.len();
        // 每個位置有效的時間戳（最後一個）；結尾的與前面的多出來
        let mut points: Vec<(usize, Option<Ms>)> = Vec::new();
        let mut k = 0usize;
        while k < g.stamps.len() {
            let p = g.stamps[k].0;
            let mut grp: Vec<Stamp> = Vec::new();
            while k < g.stamps.len() && g.stamps[k].0 == p {
                grp.push(g.stamps[k].1);
                k += 1;
            }
            let last = grp.len() - 1;
            for (j, st) in grp.iter().enumerate() {
                self.note_time(&st.form, at.clone());
                if j == last && p < n {
                    let v = self.clamp(&st.form, at.clone());
                    points.push((p, v));
                } else {
                    self.diags.push(
                        Diagnostic::new(
                            Severity::Error,
                            "time.extra_tag",
                            "extra time stamp inside ruby; not used",
                        )
                        .at(at.clone()),
                    );
                }
            }
        }
        if points.is_empty() {
            return Vec::new();
        }
        let mut bounds: Vec<(usize, Option<Ms>)> = Vec::new();
        if points[0].0 != 0 {
            bounds.push((0, None));
        }
        bounds.extend(points);
        if from_first && bounds[0].0 == 0 && bounds[0].1.is_some() {
            if bounds[0].1 != unit_eff {
                self.diags.push(
                    Diagnostic::new(
                        Severity::Error,
                        "reading.ruby_time_dropped",
                        "the first start of a reading from the first character cannot be stored",
                    )
                    .at(at.clone()),
                );
            }
            bounds[0].1 = None;
        }
        let mut segs: Vec<Segment> = bounds
            .iter()
            .enumerate()
            .map(|(j, &(p, start))| {
                let end = bounds.get(j + 1).map_or(n, |b| b.0);
                Segment {
                    text: chars[p..end].iter().collect(),
                    start,
                }
            })
            .collect();
        if segs.iter().all(|s| s.start.is_none()) {
            segs.clear();
        }
        segs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timing() {
        let t = parse_timing("00:01.000 --> 00:02.000 align:start").expect("讀得出");
        assert_eq!((t.start.ms, t.end.ms, t.spacing_off), (1_000, 2_000, false));
        let t = parse_timing("00:01.000-->00:02.000align:start").expect("讀得出");
        assert!(t.spacing_off);
        assert!(parse_timing("00:01 --> 00:02").is_none());
    }
}
