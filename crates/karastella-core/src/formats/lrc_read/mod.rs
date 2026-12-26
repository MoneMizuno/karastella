//! LRC 系列的 reader（`docs/spec/formats/lrc-family.md` §3～§5；四種寫法共用）。
//!
//! - a2 與 simple 的讀法完全相同：行首的方括號組是行頭，兩個以上是一行多個時間（§4.5）。
//! - spec 與 dot：兩種括號一樣，只看位置（§4.2、§4.3）。
//! - `@Ruby` 的套用在 [`ruby`]（§6）。

pub(crate) mod ruby;

use std::collections::BTreeSet;

use crate::diag::{Diagnostic, Location, Severity};
use crate::formats::FormatId;
use crate::formats::lrc_lex::{
    Bracket, Form, LrcLine, Shape, Tag, Token, classify, parse_time, scan,
};
use crate::formats::read::{
    self, Clock, Copied, Diags, LineOrigins, ReadError, ReadOptions, ReadOutput, at_src, col_of,
};
use crate::ir::{
    Attrs, Credit, CreditRole, Document, IR_VERSION, Id, Line, LineKind, Marks, Meta, MetaTag, Ms,
    Offset, OffsetMs, OffsetOrigin, ReadingTiming, TagOrigin, Track, TrackRole, Word,
};
use crate::lines::{SrcLine, is_blank, trim_ws};

/// 讀法（§1）：a2 與 simple 相同。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    A2,
    Spec,
    Dot,
}

impl Mode {
    /// LRC 系列以外的格式不該傳進來；當成 a2 讀。
    fn of(f: FormatId) -> Mode {
        match f {
            FormatId::Spec => Mode::Spec,
            FormatId::Dot => Mode::Dot,
            _ => Mode::A2,
        }
    }

    /// 這種讀法讀得出的值（§3.2：仕様書的秒單位標籤，分一位數或秒不是兩位數讀不出）。
    fn value(self, tag: &Tag<'_>) -> Option<(i64, Shape)> {
        let (v, shape) = tag.value?;
        let f = &tag.form;
        if self == Mode::Spec
            && shape == Shape::SecondsOnly
            && (f.minute_digits == 1 || f.second_digits != 2)
        {
            return None;
        }
        Some((v, shape))
    }
}

/// 標籤在一行裡的角色（§4.3）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Head,
    Start(usize),
    End(usize),
    LineEnd,
    Extra,
}

/// 一串標籤的角色：一個標籤時用 `single`；兩個以上時第一個是 `first`、最後一個是 `last`、中間多出來。
fn string_roles(n: usize, single: Role, first: Role, last: Role) -> Vec<Role> {
    match n {
        0 => Vec::new(),
        1 => vec![single],
        _ => {
            let mut v = vec![first];
            v.extend(std::iter::repeat_n(Role::Extra, n - 2));
            v.push(last);
            v
        }
    }
}

/// 一個讀得出的標籤的寫法紀錄（讀完整份之後判斷標準與非標準，§3.2）。
struct TagUse {
    at: Location,
    shape: Shape,
    form: Form,
    bracket_bad: bool,
}

/// 讀進來的一行。`copies` 不是空的＝一行多個時間的原行：`line` 是第一份（還沒發號），
/// `copies` 是其餘各份的行頭。
struct Entry {
    line: Line,
    copies: Vec<Ms>,
    /// 原檔行號。
    src: u32,
}

impl Entry {
    fn is_original(&self) -> bool {
        !self.copies.is_empty()
    }
}

fn placeholder() -> Id {
    Id::new(1).unwrap_or_else(|| unreachable!())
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

fn new_word(id: Id, text: &str) -> Word {
    Word {
        id,
        text: text.to_string(),
        start: None,
        end: None,
        readings: Vec::new(),
        part: None,
        emphasis: false,
        format_attrs: Attrs::new(),
    }
}

/// 行的有效開始（ir-reference §5.2；標籤座標）。
fn eff_start(l: &Line) -> Option<Ms> {
    l.start.or_else(|| l.words.iter().find_map(|w| w.start))
}

/// §4.7 第 4 點。
fn seg_manual(l: &Line) -> bool {
    let w = &l.words;
    let timed = w.iter().any(|x| x.start.is_some() || x.end.is_some());
    timed
        && (w.len() >= 2
            || w.iter().any(|x| x.end.is_some())
            || w.iter().skip(1).any(|x| x.start.is_some())
            || w.first()
                .is_some_and(|x| x.start.is_some() && x.start != l.start))
}

struct Reader<'o> {
    mode: Mode,
    opts: &'o ReadOptions,
    diags: Diags,
    /// 下一個要發的號（1 是主軌）。
    next: u32,
    units: usize,
    entries: Vec<Entry>,
    /// 正在讀的那一行的原檔行號。
    cur_src: u32,
    /// 交給辨識的行來源。
    origins: LineOrigins,
    tags: Vec<MetaTag>,
    /// 每個 MetaTag 的原檔行號，與它前面最近的一行（entries 的索引）。
    tag_src: Vec<(u32, Option<usize>)>,
    uses: Vec<TagUse>,
    /// 有行內標籤的行（§3.3）。
    karaoke: bool,
    decimals: Option<u8>,
    readable: usize,
    all_seconds: bool,
    repeat_lines: usize,
    /// （有行尾標籤的行數、其中有行尾空白的）
    end_tag_lines: (usize, usize),
    /// （最後一個記號是文字的歌詞行數、其中以半形空白結尾的）
    text_last_lines: (usize, usize),
    copied: Copied,
}

/// 讀 LRC 系列（`format` 是 a2、simple、spec、dot 之一）。
pub fn read(bytes: &[u8], format: FormatId, opts: &ReadOptions) -> Result<ReadOutput, ReadError> {
    let clock = Clock::start(&opts.limits, bytes.len());
    let mut diags = Diags::new(&opts.limits);
    let src = read::decode(bytes, format, opts, &mut diags)?;
    let lines = read::split(&src, &opts.limits, true, &mut diags)?;
    clock.check()?;
    let mut r = Reader {
        mode: Mode::of(format),
        opts,
        diags,
        next: 2,
        units: 0,
        cur_src: 0,
        origins: LineOrigins::default(),
        entries: Vec::new(),
        tags: Vec::new(),
        tag_src: Vec::new(),
        uses: Vec::new(),
        karaoke: false,
        decimals: None,
        readable: 0,
        all_seconds: true,
        repeat_lines: 0,
        end_tag_lines: (0, 0),
        text_last_lines: (0, 0),
        copied: Copied::new(&opts.limits),
    };
    for l in &lines.lines {
        clock.check()?;
        r.line(l)?;
    }
    let mut track_lines = r.expand(&clock, lines.lines.len())?;
    let meta = r.meta();
    r.ruby(&mut track_lines, &meta.tags, &clock)?;
    let mut source = read::source_info(format, &src, &lines);
    source.decimals = r.decimals;
    if r.readable > 0 && r.all_seconds {
        source.options.insert("lrc.precision".into(), "s".into());
    }
    if r.repeat_lines > 0 {
        source
            .options
            .insert("lrc.repeat_lines".into(), r.repeat_lines.to_string());
    }
    if r.end_tag_lines.0 > 0 && r.end_tag_lines.0 == r.end_tag_lines.1 {
        source.options.insert("lrc.guard_space".into(), "on".into());
    }
    if r.text_last_lines.0 > 0 && r.text_last_lines.0 == r.text_last_lines.1 {
        source
            .options
            .insert("lrc.trailing_space".into(), "add".into());
    }
    r.nonstandard();
    clock.check()?;
    let track = Track {
        id: Id::new(1).unwrap_or_else(|| unreachable!()),
        role: TrackRole::Main,
        name: None,
        lang: opts.lang.clone(),
        scheme: None,
        default_part: None,
        lines: track_lines,
    };
    let document = Document {
        ir_version: IR_VERSION,
        meta,
        singers: Vec::new(),
        tracks: vec![track],
        source: Some(source),
        next_id: Id::new(r.next).unwrap_or_else(|| unreachable!()),
    };
    Ok(ReadOutput {
        document,
        diagnostics: r.diags.finish(),
        origins: r.origins,
    })
}

impl Reader<'_> {
    fn id(&mut self) -> Id {
        let id = Id::new(self.next).unwrap_or_else(|| unreachable!());
        self.next = self.next.saturating_add(1);
        id
    }

    fn add_units(&mut self, n: usize) -> Result<(), ReadError> {
        self.units += n;
        if self.units > self.opts.limits.unit_count {
            return Err(ReadError::unit_count(self.opts.limits.unit_count));
        }
        Ok(())
    }

    /// §3.1：一行。
    fn line(&mut self, l: &SrcLine<'_>) -> Result<(), ReadError> {
        self.cur_src = l.src_line;
        match classify(l.text) {
            LrcLine::Blank | LrcLine::Comment => {
                let mut line = new_line(self.id(), LineKind::Passthrough);
                line.raw = Some(l.text.to_string());
                self.entries.push(Entry {
                    line,
                    src: self.cur_src,
                    copies: Vec::new(),
                });
                Ok(())
            }
            LrcLine::AtTag { name, value } => {
                self.header(l, name, value, TagOrigin::Spec);
                Ok(())
            }
            LrcLine::IdTag { key, value } => {
                self.header(l, key, value, TagOrigin::Lrc);
                Ok(())
            }
            LrcLine::MultipleIdTags => {
                self.diags.push(
                    Diagnostic::new(
                        Severity::Info,
                        "meta.multiple_tags_in_line",
                        "more than one ID tag on one line; read as text",
                    )
                    .at(at_src(l.src_line, None)),
                );
                self.lyric(l)
            }
            LrcLine::Lyric => self.lyric(l),
        }
    }

    fn header(&mut self, l: &SrcLine<'_>, key: &str, value: &str, origin: TagOrigin) {
        self.tags.push(MetaTag {
            key: key.to_string(),
            value: trim_ws(value).to_string(),
            origin,
            raw: Some(l.text.to_string()),
            after_line: None,
        });
        self.tag_src
            .push((l.src_line, self.entries.len().checked_sub(1)));
    }

    /// §3.2 的小數位數與「只寫到秒」：歌詞行與 `@Ruby` 行裡讀得出的標籤。
    fn note_precision(&mut self, tag: &Tag<'_>) {
        let Some((_, shape)) = self.mode.value(tag) else {
            return;
        };
        self.readable += 1;
        match (shape, tag.form.fraction) {
            (Shape::SecondsOnly, _) | (Shape::Point, Some(0)) => {}
            (Shape::Point, Some(n)) => {
                let n = u8::try_from(n.min(3)).unwrap_or(3);
                self.decimals = Some(self.decimals.map_or(n, |d| d.max(n)));
                self.all_seconds = false;
            }
            _ => self.all_seconds = false,
        }
    }

    /// 讀一個標籤的值：讀不出、負的、超過上限都給診斷（§3.2）。
    fn take(&mut self, tag: &Tag<'_>, at: Location, bracket_bad: bool) -> Option<Ms> {
        let Some((v, shape)) = self.mode.value(tag) else {
            self.diags.push(
                Diagnostic::new(
                    Severity::Error,
                    "time.malformed_tag",
                    "time tag cannot be read",
                )
                .at(at),
            );
            return None;
        };
        if v < 0 {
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
        self.uses.push(TagUse {
            at: at.clone(),
            shape,
            form: tag.form,
            bracket_bad,
        });
        let max = i64::from(Ms::MAX);
        if v > max {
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
        Ms::new(u32::try_from(v).unwrap_or(Ms::MAX))
    }

    /// 歌詞行（§4）。
    fn lyric(&mut self, l: &SrcLine<'_>) -> Result<(), ReadError> {
        let text = l.text;
        let sc = scan(text);
        for pos in &sc.tag_like {
            self.diags.push(
                Diagnostic::new(
                    Severity::Info,
                    "time.tag_like_text",
                    "text looks like a broken time tag",
                )
                .at(at_src(l.src_line, Some(col_of(text, *pos)))),
            );
        }
        // 寫法的統計（§3.2 的小數位數、只寫到秒）
        for t in &sc.tokens {
            if let Token::Tag(tag) = t {
                self.note_precision(tag);
            }
        }
        // §4.1：行尾的空白
        let mut body: &[Token<'_>] = &sc.tokens;
        let mut trailing_ws = None;
        if let [rest @ .., Token::Tag(_), Token::Text(s)] = body
            && is_blank(s)
        {
            trailing_ws = Some(s.to_string());
            body = &body[..rest.len() + 1];
        }
        // §4.2：行首區
        let first_text = body
            .iter()
            .position(|t| matches!(t, Token::Text(s) if !is_blank(s)));
        let (head, rest) = body.split_at(first_text.unwrap_or(body.len()));
        let head_tags: Vec<Tag<'_>> = head
            .iter()
            .filter_map(|t| match t {
                Token::Tag(tag) => Some(*tag),
                Token::Text(_) => None,
            })
            .collect();
        // dot：整行只有方括號標籤（可以夾空白、沒有任何字）而且兩個以上時，是「同一個空白行出現在這些時間」
        // （lrc-family §4.2）——當成行首方括號組，照一行多個時間展開
        let dot_repeat = self.mode == Mode::Dot
            && first_text.is_none()
            && head_tags.len() >= 2
            && head_tags.iter().all(|t| t.bracket == Bracket::Square);
        // a2、simple：行首方括號組
        let (group, others): (Vec<Tag<'_>>, Vec<Tag<'_>>) = if self.mode == Mode::A2 || dot_repeat {
            let k = head_tags
                .iter()
                .position(|t| t.bracket == Bracket::Angle)
                .unwrap_or(head_tags.len());
            (head_tags[..k].to_vec(), head_tags[k..].to_vec())
        } else {
            (Vec::new(), head_tags.clone())
        };
        let readable_heads = group
            .iter()
            .filter(|t| self.mode.value(t).is_some())
            .count();
        let repeat = readable_heads >= 2;
        let units: Vec<&str> = rest
            .iter()
            .filter_map(|t| match t {
                Token::Text(s) => Some(*s),
                Token::Tag(_) => None,
            })
            .collect();
        // 發號：一行多個時間的原行不發號（展開時才發）
        let (line_id, word_ids) = if repeat {
            (placeholder(), vec![placeholder(); units.len()])
        } else {
            let lid = self.id();
            let w: Vec<Id> = units.iter().map(|_| self.id()).collect();
            (lid, w)
        };
        let ir_line = (!repeat).then_some(line_id);
        let loc = |tag: &Tag<'_>, word: Option<usize>| Location {
            line: ir_line,
            word: word
                .filter(|_| !repeat)
                .and_then(|w| word_ids.get(w).copied()),
            src_line: Some(l.src_line),
            src_col: Some(col_of(text, tag.pos)),
            ..Location::default()
        };
        // 行頭（a2、simple 的方括號組）
        let mut heads: Vec<Ms> = Vec::new();
        let mut head_tag: Option<Tag<'_>> = None;
        for tag in &group {
            let readable = self.mode.value(tag).is_some();
            if let Some(ms) = self.take(tag, loc(tag, None), false) {
                heads.push(ms);
            }
            if readable && head_tag.is_none() {
                head_tag = Some(*tag);
            }
        }
        // 行首串
        let has_head = self.mode != Mode::A2 || head_tag.is_some();
        let mut head_string: Vec<(Tag<'_>, bool)> = Vec::new();
        if let Some(h) = head_tag {
            head_string.push((h, true));
        }
        head_string.extend(others.iter().map(|t| (*t, false)));
        let has_text = !units.is_empty();
        let n = head_string.len();
        let roles = match (has_text, has_head) {
            (true, true) => string_roles(n, Role::Head, Role::Head, Role::Start(0)),
            (true, false) => string_roles(n, Role::Start(0), Role::Extra, Role::Start(0)),
            (false, true) => string_roles(n, Role::Head, Role::Head, Role::LineEnd),
            (false, false) => string_roles(n, Role::LineEnd, Role::Extra, Role::LineEnd),
        };
        let mut placed: Vec<(Tag<'_>, Role, bool)> = head_string
            .iter()
            .zip(roles)
            .map(|((t, already), r)| (*t, r, *already))
            .collect();
        // 行中串、行尾串
        let mut unit_index = 0usize;
        let mut pending: Vec<Tag<'_>> = Vec::new();
        let mut end_string = 0usize;
        for t in rest {
            match t {
                Token::Text(_) => {
                    if unit_index > 0 {
                        let roles = string_roles(
                            pending.len(),
                            Role::Start(unit_index),
                            Role::End(unit_index - 1),
                            Role::Start(unit_index),
                        );
                        placed.extend(pending.drain(..).zip(roles).map(|(t, r)| (t, r, false)));
                    }
                    unit_index += 1;
                }
                Token::Tag(tag) => pending.push(*tag),
            }
        }
        if has_text {
            end_string = pending.len();
            let last = units.len() - 1;
            let roles = string_roles(pending.len(), Role::LineEnd, Role::End(last), Role::LineEnd);
            placed.extend(pending.drain(..).zip(roles).map(|(t, r)| (t, r, false)));
        }
        // 值
        let mut line = new_line(line_id, LineKind::Lyric);
        let mut words: Vec<Word> = units
            .iter()
            .zip(&word_ids)
            .map(|(s, id)| new_word(*id, s))
            .collect();
        let mut word_time = false;
        let mut any_time = !heads.is_empty();
        for (tag, role, already) in &placed {
            if *role != Role::Head {
                self.karaoke = true;
            }
            if *role == Role::Extra {
                self.diags.push(
                    Diagnostic::new(
                        Severity::Error,
                        "time.extra_tag",
                        "extra time tag in a run of tags; not used",
                    )
                    .at(loc(tag, None)),
                );
                if self.mode.value(tag).is_some() {
                    word_time = true;
                }
                continue;
            }
            let bracket_bad = match self.mode {
                Mode::A2 => tag.bracket == Bracket::Square,
                Mode::Spec | Mode::Dot => tag.bracket == Bracket::Angle,
            };
            let word = match role {
                Role::Start(i) | Role::End(i) => Some(*i),
                _ => None,
            };
            if *already {
                // 方括號組裡的行頭已經讀過
                line.start = heads.first().copied();
                continue;
            }
            let v = self.take(tag, loc(tag, word), bracket_bad);
            if v.is_some() {
                any_time = true;
                if *role != Role::Head {
                    word_time = true;
                }
            }
            match role {
                Role::Head => line.start = v,
                Role::Start(i) => {
                    if let Some(w) = words.get_mut(*i) {
                        w.start = v;
                    }
                }
                Role::End(i) => {
                    if let Some(w) = words.get_mut(*i) {
                        w.end = v;
                    }
                }
                Role::LineEnd => line.end = v,
                Role::Extra => {}
            }
        }
        // §4.6：沒有文字、也沒有讀得出的時間 → 原樣行
        if !has_text && !any_time {
            line.kind = LineKind::Passthrough;
            line.raw = Some(text.to_string());
            self.entries.push(Entry {
                line,
                src: self.cur_src,
                copies: Vec::new(),
            });
            return Ok(());
        }
        self.add_units(words.len())?;
        line.words = std::mem::take(&mut words);
        line.trailing_ws = trailing_ws;
        line.seg_manual = seg_manual(&line);
        // §7.7 原檔的寫法
        let end_tag = if has_text {
            end_string > 0
        } else {
            placed.iter().any(|(_, r, _)| *r == Role::LineEnd)
        };
        if end_tag {
            self.end_tag_lines.0 += 1;
            if line.trailing_ws.as_deref().is_some_and(|s| !s.is_empty()) {
                self.end_tag_lines.1 += 1;
            }
        } else if has_text {
            self.text_last_lines.0 += 1;
            if units.last().is_some_and(|s| s.ends_with(' ')) {
                self.text_last_lines.1 += 1;
            }
        }
        if repeat {
            self.repeat_lines += 1;
            if word_time {
                self.diags.push(
                    Diagnostic::new(
                        Severity::Warning,
                        "line.repeat_with_word_times",
                        "repeated line has word times; only the first copy keeps them",
                    )
                    .arg("copies", u32::try_from(heads.len()).unwrap_or(u32::MAX))
                    .at(at_src(l.src_line, None)),
                );
            }
            line.start = heads.first().copied();
            self.entries.push(Entry {
                line,
                src: self.cur_src,
                copies: heads[1..].to_vec(),
            });
        } else {
            line.raw = Some(text.to_string());
            self.entries.push(Entry {
                line,
                src: self.cur_src,
                copies: Vec::new(),
            });
        }
        Ok(())
    }

    /// §4.5：展開一行多個時間；錨點改到拿掉原行之後的前一行。
    fn expand(&mut self, clock: &Clock, src_lines: usize) -> Result<Vec<Line>, ReadError> {
        let entries = std::mem::take(&mut self.entries);
        // 錨點：原行 → 它前面最近的一般行
        let mut resolved: Vec<Option<Id>> = Vec::with_capacity(entries.len());
        let mut last: Option<Id> = None;
        for e in &entries {
            if !e.is_original() {
                last = Some(e.line.id);
            }
            resolved.push(if e.is_original() {
                last
            } else {
                Some(e.line.id)
            });
        }
        for (tag, (_, anchor)) in self.tags.iter_mut().zip(&self.tag_src) {
            tag.after_line = anchor.and_then(|i| resolved[i]);
        }
        let mut lines: Vec<Line> = Vec::with_capacity(entries.len());
        let mut originals: Vec<(Line, Vec<Ms>, u32)> = Vec::new();
        let mut first_pos: Option<usize> = None;
        for e in entries {
            if e.is_original() {
                first_pos.get_or_insert(lines.len());
                originals.push((e.line, e.copies, e.src));
            } else {
                self.origins.order.insert(e.line.id, (e.src, 0));
                lines.push(e.line);
            }
        }
        if originals.is_empty() {
            return Ok(lines);
        }
        // 行數：原本那一行不算，每一份算一行
        let mut count = src_lines - originals.len();
        let fallback = first_pos.unwrap_or(0);
        for (first, rest, src) in originals {
            let template = first.clone();
            let text_bytes: usize = template.words.iter().map(|w| w.text.len()).sum();
            let times: Vec<Ms> = first.start.into_iter().chain(rest).collect();
            for (k, t) in times.into_iter().enumerate() {
                count += 1;
                if count > self.opts.limits.line_count {
                    return Err(ReadError::line_count(self.opts.limits.line_count));
                }
                let mut line = if k == 0 {
                    template.clone()
                } else {
                    self.add_units(template.words.len())?;
                    self.copied.add(text_bytes)?;
                    let mut c = new_line(placeholder(), LineKind::Lyric);
                    c.start = Some(t);
                    c.words = template
                        .words
                        .iter()
                        .map(|w| new_word(placeholder(), &w.text))
                        .collect();
                    c.seg_manual = template.seg_manual;
                    c
                };
                line.id = self.id();
                for w in &mut line.words {
                    w.id = self.id();
                }
                self.origins
                    .order
                    .insert(line.id, (src, u32::try_from(k).unwrap_or(u32::MAX)));
                self.origins.expanded.insert(line.id);
                let pos = lines
                    .iter()
                    .rposition(|x| {
                        x.kind == LineKind::Lyric && eff_start(x).is_some_and(|s| s <= t)
                    })
                    .map(|i| i + 1)
                    .or_else(|| lines.iter().position(|x| x.kind == LineKind::Lyric))
                    .unwrap_or(fallback);
                lines.insert(pos, line);
                clock.check()?;
            }
        }
        Ok(lines)
    }

    /// §5：檔頭標籤 → Meta。
    fn meta(&mut self) -> Meta {
        let tags = std::mem::take(&mut self.tags);
        let at = |i: usize, src: &[(u32, Option<usize>)]| Location {
            tag: u32::try_from(i).ok(),
            src_line: src.get(i).map(|s| s.0),
            ..Location::default()
        };
        // 重複與認不得的標籤
        let mut seen: BTreeSet<(bool, String)> = BTreeSet::new();
        for (i, t) in tags.iter().enumerate() {
            let k = t.key.to_ascii_lowercase();
            let spec = t.origin == TagOrigin::Spec;
            let ruby = ruby_number(&k).filter(|_| spec);
            let dup_key = match &ruby {
                Some(n) => format!("ruby#{n}"),
                None => k.clone(),
            };
            if !seen.insert((spec, dup_key)) {
                self.diags.push(
                    Diagnostic::new(Severity::Info, "meta.duplicate_tag", "duplicate header tag")
                        .arg("key", t.key.as_str())
                        .at(at(i, &self.tag_src)),
                );
            } else if ruby.is_none() && !known(t.origin, &k) {
                self.diags.push(
                    Diagnostic::new(
                        Severity::Info,
                        "meta.unknown_tag",
                        "unknown header tag kept as is",
                    )
                    .arg("key", t.key.as_str())
                    .at(at(i, &self.tag_src)),
                );
            }
        }
        let same = if self.mode == Mode::Spec {
            TagOrigin::Spec
        } else {
            TagOrigin::Lrc
        };
        let find = |origin: TagOrigin, key: &str| {
            tags.iter()
                .find(|t| {
                    t.origin == origin && t.key.eq_ignore_ascii_case(key) && !t.value.is_empty()
                })
                .map(|t| t.value.clone())
        };
        let pick = |lrc: &str, spec: &str| {
            let (a, b) = if same == TagOrigin::Spec {
                ((TagOrigin::Spec, spec), (TagOrigin::Lrc, lrc))
            } else {
                ((TagOrigin::Lrc, lrc), (TagOrigin::Spec, spec))
            };
            find(a.0, a.1).or_else(|| find(b.0, b.1))
        };
        let mut meta = Meta {
            title: pick("ti", "title"),
            artists: pick("ar", "artist")
                .map(|v| split_artists(&v, &self.opts.artist_separators))
                .unwrap_or_default(),
            album: pick("al", "album"),
            by: pick("by", "taggingby"),
            edited_by: find(TagOrigin::Spec, "editedby"),
            length_ms: find(TagOrigin::Lrc, "length")
                .and_then(|v| parse_time(&v))
                .and_then(|(v, _)| u32::try_from(v).ok())
                .and_then(Ms::new),
            ..Meta::default()
        };
        if let Some(v) = find(TagOrigin::Lrc, "lr") {
            meta.credits.push(Credit {
                role: CreditRole::Lyrics,
                label: None,
                value: v,
            });
        }
        if let Some(v) = find(TagOrigin::Lrc, "au") {
            meta.credits.push(Credit {
                role: CreditRole::Other,
                label: Some("au".into()),
                value: v,
            });
        }
        // 偏移
        let mut readable: Vec<(usize, i64)> = Vec::new();
        for (i, t) in tags.iter().enumerate() {
            if !t.key.eq_ignore_ascii_case("offset") {
                continue;
            }
            match parse_int(&t.value) {
                Some(v) => readable.push((i, v)),
                None => self.diags.push(
                    Diagnostic::new(
                        Severity::Warning,
                        "meta.offset_invalid",
                        "offset tag is not an integer; not used",
                    )
                    .arg("key", t.key.as_str())
                    .at(at(i, &self.tag_src)),
                ),
            }
        }
        let first_of = |origin: TagOrigin| {
            readable
                .iter()
                .find(|(i, _)| tags[*i].origin == origin)
                .copied()
        };
        let other = if same == TagOrigin::Spec {
            TagOrigin::Lrc
        } else {
            TagOrigin::Spec
        };
        let chosen = first_of(same).or_else(|| first_of(other));
        if let (Some(_), Some((j, _))) = (first_of(same), first_of(other)) {
            self.diags.push(
                Diagnostic::new(
                    Severity::Warning,
                    "meta.conflicting_offset",
                    "both kinds of offset tags are present; using the one of this format",
                )
                .at(at(j, &self.tag_src)),
            );
        }
        if let Some((i, v)) = chosen {
            let t = &tags[i];
            let (ms, origin) = if t.origin == TagOrigin::Lrc {
                (v.saturating_neg(), OffsetOrigin::Lrc)
            } else {
                (v, OffsetOrigin::Spec)
            };
            let lim = i64::from(OffsetMs::LIMIT);
            if !(-lim..=lim).contains(&ms) {
                self.diags.push(
                    Diagnostic::new(
                        Severity::Error,
                        "meta.offset_out_of_range",
                        "offset out of range; stored as the limit",
                    )
                    .at(at(i, &self.tag_src)),
                );
            }
            let ms = i32::try_from(ms.clamp(-lim, lim)).unwrap_or(0);
            meta.offset = OffsetMs::new(ms).map(|ms| Offset {
                ms,
                origin,
                raw: Some(t.value.clone()),
            });
        }
        meta.tags = tags;
        meta
    }

    /// §3.2「標準與非標準」：讀完整份之後判斷（行頭型、卡拉 OK 型要讀完才知道）。
    fn nonstandard(&mut self) {
        for u in std::mem::take(&mut self.uses) {
            if let Some(form) = form_name(self.mode, self.karaoke, &u) {
                self.diags.push(
                    Diagnostic::new(
                        Severity::Info,
                        "time.nonstandard_tag",
                        "time tag is not in the standard form of this format",
                    )
                    .arg("form", form)
                    .at(u.at),
                );
            }
        }
    }
}

/// §3.2 表的最後一欄：第一個符合、而且在這種讀法是非標準的。
fn form_name(mode: Mode, karaoke: bool, u: &TagUse) -> Option<&'static str> {
    let f = &u.form;
    let two = !f.hours && u.shape != Shape::Colon;
    if two && (f.minute_digits == 1 || (mode == Mode::Spec && f.minute_digits >= 3)) {
        return Some("minute_digits");
    }
    let mm_ss = two && f.minute_digits >= 2 && f.second_digits == 2 && f.second_value <= 59;
    if mode == Mode::Spec
        && u.shape == Shape::Point
        && mm_ss
        && matches!(f.fraction, Some(1..=3))
        && !f.comma
    {
        return Some("dot_form");
    }
    if u.shape == Shape::SecondsOnly && mm_ss {
        let standard = match mode {
            Mode::A2 => true,
            Mode::Dot => false,
            Mode::Spec => !karaoke && f.minute_digits == 2,
        };
        if !standard {
            return Some("seconds_only");
        }
    }
    if u.shape == Shape::Colon && mode != Mode::Spec {
        return Some("colon_form");
    }
    if two && f.second_digits != 2 {
        return Some("second_digits");
    }
    if two && f.second_value >= 60 {
        return Some("second_over_59");
    }
    if f.fraction.is_some_and(|n| n >= 4) {
        return Some("fraction_digits");
    }
    if f.comma {
        return Some("comma");
    }
    if f.spaces {
        return Some("spaces");
    }
    if f.hours {
        return Some("hours");
    }
    if f.empty_field {
        return Some("empty_field");
    }
    if f.negative_sign {
        return Some("negative_sign");
    }
    if u.bracket_bad {
        return Some("bracket");
    }
    None
}

/// `rubyN` 的編號（去掉前面的 0；§6.1：`@Ruby01` 與 `@Ruby1` 是同一個編號）。
fn ruby_number(lower_key: &str) -> Option<String> {
    let d = lower_key.strip_prefix("ruby")?;
    if d.is_empty() || !d.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let t = d.trim_start_matches('0');
    Some(if t.is_empty() { "0".into() } else { t.into() })
}

/// §5 的表裡的鍵（小寫）。
fn known(origin: TagOrigin, k: &str) -> bool {
    match origin {
        TagOrigin::Lrc => matches!(
            k,
            "ti" | "ar" | "al" | "by" | "lr" | "au" | "length" | "offset" | "re" | "tool" | "ve"
        ),
        TagOrigin::Spec => matches!(
            k,
            "title"
                | "artist"
                | "album"
                | "taggingby"
                | "editedby"
                | "offset"
                | "bgfile"
                | "bgfolder"
        ),
        _ => false,
    }
}

/// 偏移的值：整數，可以帶 `+` 或 `-`；飽和運算（§5）。
fn parse_int(v: &str) -> Option<i64> {
    let (neg, d) = match v.as_bytes().first() {
        Some(b'-') => (true, &v[1..]),
        Some(b'+') => (false, &v[1..]),
        _ => (false, v),
    };
    if d.is_empty() || !d.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n = d.bytes().fold(0i64, |acc, b| {
        acc.saturating_mul(10).saturating_add(i64::from(b - b'0'))
    });
    Some(if neg { -n } else { n })
}

/// 用分隔符拆演唱者（ASCII 不分大小寫）；去掉頭尾空白，空的不要。
pub(crate) fn split_artists(v: &str, seps: &[String]) -> Vec<String> {
    let lower = v.to_ascii_lowercase();
    let seps: Vec<String> = seps
        .iter()
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase())
        .collect();
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < lower.len() {
        if let Some(s) = seps.iter().find(|s| lower[i..].starts_with(s.as_str())) {
            out.push(&v[start..i]);
            i += s.len();
            start = i;
        } else {
            i += lower[i..].chars().next().map_or(1, char::len_utf8);
        }
    }
    out.push(&v[start..]);
    out.into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artists() {
        let seps: Vec<String> = read::DEFAULT_ARTIST_SEPARATORS
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(split_artists("A、B feat. C", &seps), ["A", "B", "C"]);
        assert_eq!(split_artists("A Feat. B", &seps), ["A", "B"]);
        assert_eq!(split_artists("solo", &seps), ["solo"]);
    }

    #[test]
    fn ints() {
        assert_eq!(parse_int("+500"), Some(500));
        assert_eq!(parse_int("-20"), Some(-20));
        assert_eq!(parse_int("1.5"), None);
        assert_eq!(parse_int(""), None);
        assert_eq!(parse_int("99999999999999999999999"), Some(i64::MAX));
    }
}
