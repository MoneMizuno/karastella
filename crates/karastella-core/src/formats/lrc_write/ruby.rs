//! `@Ruby` 的寫出（`docs/spec/formats/lrc-family.md` §6.3、§6.4）：沿用原字典，或重新產生。
//!
//! - 「讀回來的行」＝對象行照這次的寫法寫出、換掉寫不出的字，再用 reader 讀回來（不跑辨識、不計時）。
//! - 比對、驗證都直接用 reader 套字典（§6.2），結果只由輸入決定。

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use unicode_normalization::UnicodeNormalization;

use super::{Prec, Writer, is_ruby_key, round, time_only};
use crate::diag::{Diagnostic, Severity};
use crate::encoding::Method;
use crate::formats::lrc_lex::{Bracket, Shape, Token, scan};
use crate::formats::lrc_read::{self, ruby::LineIndex};
use crate::formats::read::{Limits, ReadOptions};
use crate::formats::write::Encoder;
use crate::ir::{Line, LineKind, ReadingTiming, TagOrigin};

/// `@Ruby` 怎麼寫。
pub(crate) enum RubyOut {
    /// 讀音輸出不含ルビ，或沒有讀音也沒有原字典。
    NotWritten,
    /// 照原樣寫回原本那些 `@Ruby` 行。
    Reuse,
    /// 重新產生的條目（已經寫成文字），放在原本第一條的位置，原本沒有就放在檔尾。
    Regen(Vec<String>),
    /// 這次不寫 `@Ruby`（計算量上限、驗證不一致）。
    Skipped,
}

/// 讀回來的行上的一份讀音：（對象行、範圍、讀音文字、有開始的段（在讀音裡的位置、時間））。
type Desc = (usize, usize, usize, String, Vec<(usize, u32)>);

/// 一份目標讀音（§6.3）。
#[derive(Clone, Debug)]
struct Target {
    /// 對象行的序號。
    k: usize,
    /// IR 的位置（列會失去用）。
    li: usize,
    wi: usize,
    /// 讀回來的行上的範圍。
    from: usize,
    to: usize,
    /// 親文字（NFC）。
    base: String,
    /// 讀み字串（讀音文字，有開始的段前面插內嵌標籤）。
    yomi: String,
    /// IR 有逐字時間。
    timed: bool,
    desc: Desc,
}

/// 一個親文字的出現處的記號（§6.3 第 2 點）。
#[derive(Clone, Debug, PartialEq, Eq)]
enum Mark {
    Yomi(String),
    NoReading,
    Ignore,
}

/// 一個出現處：（對象行、範圍的頭、範圍的尾、時間、記號、對到的目標讀音）。
type Occ = (usize, usize, usize, Option<u32>, Mark, Option<usize>);

/// 親文字的狀態（§6.3 第 5 點）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum State {
    Normal,
    Conservative,
    Drop,
}

/// 一條要寫的條目。
#[derive(Clone, Debug)]
struct Entry {
    base: String,
    /// None＝取消。
    yomi: Option<String>,
    range: Option<(u32, u32)>,
    /// 編號用的時間：寫了範圍的是範圍的開始，不寫的是它第一處的時間。
    time: Option<u32>,
}

/// 讀回來的行的資訊。
struct Back {
    line: Line,
    index: LineIndex,
    /// 前綴的字數（落在前綴裡的出現處「不管」）。
    prefix: usize,
}

fn back_opts() -> ReadOptions {
    ReadOptions {
        encoding: Some((encoding_rs::UTF_8, Method::Specified)),
        limits: Limits {
            timeout: Duration::MAX,
            ..Limits::default()
        },
        ..ReadOptions::default()
    }
}

/// 讀音在一行裡的範圍（純量值索引，[from, to)）；超出時 None。
fn reading_range(l: &Line, wi: usize, r: &crate::ir::Reading) -> Option<(usize, usize)> {
    let starts: Vec<usize> = l
        .words
        .iter()
        .scan(0usize, |acc, w| {
            let s = *acc;
            *acc += w.text.chars().count();
            Some(s)
        })
        .collect();
    let span = usize::try_from(r.span.max(1)).ok()?;
    let last = wi.checked_add(span - 1)?;
    let lw = l.words.get(last)?;
    let (from, to) = match r.base {
        None => (starts[wi], starts[last] + lw.text.chars().count()),
        Some(b) => (
            starts[wi] + usize::try_from(b.from).ok()?,
            starts[last] + usize::try_from(b.to).ok()?,
        ),
    };
    (from < to).then_some((from, to))
}

/// 讀回來的行上的讀音（只存時間的不算）。
fn descs(k: usize, l: &Line) -> Vec<Desc> {
    let mut out = Vec::new();
    let text: Vec<char> = l.words.iter().flat_map(|w| w.text.chars()).collect();
    for (wi, w) in l.words.iter().enumerate() {
        for r in &w.readings {
            let Some((from, to)) = reading_range(l, wi, r) else {
                continue;
            };
            let base: String = text[from..to].iter().collect();
            if base.nfc().eq(r.text.nfc()) {
                continue;
            }
            let mut pos = 0usize;
            let mut segs = Vec::new();
            for s in &r.segments {
                if let Some(t) = s.start {
                    segs.push((pos, t.get()));
                }
                pos += s.text.chars().count();
            }
            out.push((k, from, to, r.text.clone(), segs));
        }
    }
    out.sort();
    out
}

impl Writer<'_> {
    /// 照這次的寫法讀回來；`dict` 是 `@Ruby` 行。回傳和 `texts` 一一對應的行（讀不成一行的是 None）。
    fn read_back(&self, dict: &[String], texts: &[String]) -> Vec<Option<Line>> {
        let opts = back_opts();
        let mut whole = String::new();
        for d in dict.iter().chain(texts) {
            whole.push_str(d);
            whole.push('\n');
        }
        if let Ok(out) = lrc_read::read(whole.as_bytes(), self.opts.format, &opts)
            && out.document.tracks[0].lines.len() == texts.len()
        {
            return out.document.tracks[0]
                .lines
                .iter()
                .cloned()
                .map(Some)
                .collect();
        }
        // 有行讀成檔頭標籤（沒有時間、文字像檔頭標籤的行）：一行一行讀
        texts
            .iter()
            .map(|t| {
                let mut one = dict.join("\n");
                one.push('\n');
                one.push_str(t);
                lrc_read::read(one.as_bytes(), self.opts.format, &opts)
                    .ok()
                    .and_then(|o| o.document.tracks[0].lines.first().cloned())
            })
            .collect()
    }

    /// IR 的行上的位置 → 讀回來的行上的位置。前綴整段後移；換行換成空白（CRLF 的 LF 沒有對應）；
    /// 行首、行尾被拿掉的空白沒有對應。對不起來的行回傳 None（那一行的讀音寫不出）。
    fn position_map(&self, l: &Line, back: &Line) -> Option<Vec<Option<usize>>> {
        let ir: Vec<char> = l.words.iter().flat_map(|w| w.text.chars()).collect();
        let rb: Vec<char> = back.words.iter().flat_map(|w| w.text.chars()).collect();
        let prefix: Vec<char> = self.prefix(l).map_or(Vec::new(), |p| p.chars().collect());
        if !rb.starts_with(&prefix) {
            return None;
        }
        // 換行的轉換
        let mut conv: Vec<(char, Option<usize>)> = Vec::with_capacity(ir.len());
        let mut i = 0usize;
        while i < ir.len() {
            match ir[i] {
                '\r' if ir.get(i + 1) == Some(&'\n') => {
                    conv.push((' ', Some(i)));
                    i += 2;
                }
                '\r' | '\n' => {
                    conv.push((' ', Some(i)));
                    i += 1;
                }
                c => {
                    conv.push((c, Some(i)));
                    i += 1;
                }
            }
        }
        let rest = &rb[prefix.len()..];
        // 行首拿掉的空白（a）與行尾拿掉的空白
        let lead = conv
            .iter()
            .take_while(|(c, _)| *c == ' ' || *c == '\t')
            .count();
        let a = (0..=lead).find(|a| {
            conv.len() >= a + rest.len()
                && conv[*a..a + rest.len()]
                    .iter()
                    .map(|x| x.0)
                    .eq(rest.iter().copied())
                && conv[a + rest.len()..]
                    .iter()
                    .all(|x| x.0 == ' ' || x.0 == '\t')
        })?;
        let mut map = vec![None; ir.len()];
        for (j, (_, src)) in conv[a..a + rest.len()].iter().enumerate() {
            if let Some(s) = src {
                map[*s] = Some(prefix.len() + j);
            }
        }
        Some(map)
    }

    /// 原字典的時間寫法和這次該用的相同（§6.3 的例外；§6.4）。
    fn notation_ok(&self, dict: &[usize], prec: Prec) -> bool {
        dict.iter().all(|&i| {
            scan(&self.doc.meta.tags[i].value)
                .tokens
                .iter()
                .all(|t| match t {
                    Token::Text(_) => true,
                    Token::Tag(tag) => {
                        let f = &tag.form;
                        tag.bracket == Bracket::Square
                            && !f.spaces
                            && !f.hours
                            && !f.comma
                            && match (prec, tag.value.map(|v| v.1)) {
                                (Prec::Dec(0) | Prec::SpecSec, Some(Shape::SecondsOnly)) => true,
                                (Prec::Dec(n), Some(Shape::Point)) => {
                                    f.fraction == Some(usize::from(n))
                                }
                                (Prec::SpecExt, Some(Shape::Colon)) => true,
                                _ => false,
                            }
                    }
                })
        })
    }

    /// §6.3：沿用原字典，或重新產生。`offset` 是換算進時間的偏移（保留為標籤時是 0）。
    pub(super) fn ruby(
        &mut self,
        lines: &[Line],
        texts: &[Option<String>],
        prec: Prec,
        offset: i32,
    ) -> RubyOut {
        let tags = &self.doc.meta.tags;
        let dict: Vec<usize> = tags
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                t.origin == TagOrigin::Spec && is_ruby_key(&t.key.to_ascii_lowercase())
            })
            .map(|(i, _)| i)
            .collect();
        let target_lines: Vec<usize> = (0..lines.len())
            .filter(|&li| lines[li].kind == LineKind::Lyric && texts[li].is_some())
            .collect();
        let has_readings = target_lines
            .iter()
            .any(|&li| lines[li].words.iter().any(|w| !w.readings.is_empty()));
        if dict.is_empty() && !has_readings {
            return RubyOut::NotWritten;
        }
        let mut enc = Encoder::new(self.opts.encoding);
        let sanitized: Vec<String> = target_lines
            .iter()
            .map(|&li| enc.sanitize(texts[li].as_deref().unwrap_or("")).0)
            .collect();
        let backs: Vec<Option<Back>> = self
            .read_back(&[], &sanitized)
            .into_iter()
            .zip(&target_lines)
            .map(|(b, &li)| {
                let b = b?;
                let prefix = self.prefix(&lines[li]).map_or(0, |p| p.chars().count());
                Some(Back {
                    index: LineIndex::new(&b),
                    line: b,
                    prefix,
                })
            })
            .collect();
        // 目前的讀音 → 目標讀音
        let mut targets: Vec<Target> = Vec::new();
        // 沿用原字典的比較用：時間照 IR 的值
        let mut current: Vec<Desc> = Vec::new();
        let mut unwritable: Vec<(usize, usize, bool)> = Vec::new();
        for (k, &li) in target_lines.iter().enumerate() {
            let l = &lines[li];
            let back = backs[k].as_ref();
            let map = back.and_then(|b| self.position_map(l, &b.line));
            self.independent_check(li, l);
            for (wi, w) in l.words.iter().enumerate() {
                for r in &w.readings {
                    let timed = r.segments.iter().any(|s| s.start.is_some());
                    if time_only(l, wi, r) {
                        if timed {
                            self.loss_word("loss.reading_time", li, l, wi);
                        }
                        continue;
                    }
                    let mapped = match (back, &map, reading_range(l, wi, r)) {
                        (Some(b), Some(m), Some((from, to))) => {
                            let ids: Option<Vec<usize>> = m[from..to].iter().copied().collect();
                            ids.filter(|v| v.windows(2).all(|p| p[1] == p[0] + 1))
                                .map(|v| (b, v[0], v[v.len() - 1] + 1))
                        }
                        _ => None,
                    };
                    let Some((b, from, to)) = mapped else {
                        unwritable.push((li, wi, timed));
                        continue;
                    };
                    match self.target(k, (li, l, wi), r, b, (from, to), prec, offset, &mut enc) {
                        Some((t, cur)) => {
                            targets.push(t);
                            current.push(cur);
                        }
                        None => unwritable.push((li, wi, timed)),
                    }
                }
            }
        }
        for (li, wi, timed) in unwritable {
            self.loss_word("loss.reading", li, &lines[li], wi);
            if timed {
                self.loss_word("loss.reading_time", li, &lines[li], wi);
            }
        }
        // 原字典套在讀回來的行上
        let dict_lines: Vec<String> = dict
            .iter()
            .map(|&i| {
                let t = &tags[i];
                t.raw
                    .clone()
                    .unwrap_or_else(|| format!("@{}={}", t.key, t.value))
            })
            .collect();
        if !dict.is_empty() {
            let applied = self.read_back(&dict_lines, &sanitized);
            let found: Vec<Desc> = applied
                .iter()
                .enumerate()
                .flat_map(|(k, l)| l.as_ref().map_or(Vec::new(), |l| descs(k, l)))
                .collect();
            let mut cur = current.clone();
            cur.sort();
            let mut found_sorted = found;
            found_sorted.sort();
            if self.same_format && self.notation_ok(&dict, prec) && cur == found_sorted {
                return RubyOut::Reuse;
            }
            // 重新產生：原字典裡沒套用的條目列入會失去
            self.unused_entries(&dict, &dict_lines, &sanitized);
        }
        self.regenerate(lines, &backs, targets, prec, &sanitized)
    }

    /// 原字典裡沒套用的條目（套不到、寫法不成立、重複的）列入 `loss.meta`。
    fn unused_entries(&mut self, dict: &[usize], dict_lines: &[String], texts: &[String]) {
        let mut whole = dict_lines.join("\n");
        whole.push('\n');
        whole.push_str(&texts.join("\n"));
        let Ok(out) = lrc_read::read(whole.as_bytes(), self.opts.format, &back_opts()) else {
            return;
        };
        let mut unused: BTreeSet<usize> = BTreeSet::new();
        for d in &out.diagnostics {
            if matches!(
                d.code.as_str(),
                "reading.ruby_unused" | "reading.ruby_invalid" | "meta.duplicate_tag"
            ) && let Some(t) = d.at.as_ref().and_then(|a| a.tag)
                && let Some(&i) = usize::try_from(t).ok().and_then(|t| dict.get(t))
            {
                unused.insert(i);
            }
        }
        for i in unused {
            self.losses
                .add("loss.meta", super::tag_key(i), super::tag_at(i));
        }
    }

    /// independent 的行只輸出ルビ時（§7.4）：等效條件不成立 → `loss.reading_time`。
    fn independent_check(&mut self, li: usize, l: &Line) {
        if l.reading_timing != ReadingTiming::Independent {
            return;
        }
        let ok_words = l.words.iter().all(|w| {
            let Some(s) = w.start else {
                return true;
            };
            w.readings.iter().any(|r| {
                r.base.is_none_or(|b| b.from == 0)
                    && r.segments.first().and_then(|x| x.start) == Some(s)
            })
        });
        let ok_end = l.reading_end.is_none() || l.reading_end == l.end;
        if !(ok_words && ok_end) {
            self.loss_line("loss.reading_time", li, l);
        }
    }

    /// 一份目前的讀音 → 目標讀音（寫不出時 None）；另回傳沿用原字典比較用的描述（時間照 IR 的值）。
    #[allow(clippy::too_many_arguments)]
    fn target(
        &mut self,
        k: usize,
        (li, l, wi): (usize, &Line, usize),
        r: &crate::ir::Reading,
        b: &Back,
        (from, to): (usize, usize),
        prec: Prec,
        offset: i32,
        enc: &mut Encoder,
    ) -> Option<(Target, Desc)> {
        let unit = prec.unit();
        let rb_text: Vec<char> = b.line.words.iter().flat_map(|w| w.text.chars()).collect();
        let base: String = rb_text[from..to].iter().collect();
        // 寫不出：逗號、換行、標籤的外形、寫不出的字、頭尾有空白
        let bad = |s: &str, enc: &mut Encoder| {
            s.contains([',', '\n', '\r'])
                || scan(s).tokens.iter().any(|t| matches!(t, Token::Tag(_)))
                || enc.sanitize(s).1 > 0
                || s.starts_with([' ', '\t'])
                || s.ends_with([' ', '\t'])
        };
        if bad(&base, enc) || bad(&r.text, enc) {
            return None;
        }
        let u0 = b.index.unit_of(from);
        let u1 = b.index.unit_of(to - 1);
        let from_first = from == b.index.starts[u0];
        let t = b.line.words[u0].start.or(b.line.start).map(|m| m.get());
        // 上限：範圍之後依文字順序第一個寫出的時間
        let upper = {
            let ws = &b.line.words;
            let mut up = None;
            for (u, w) in ws.iter().enumerate().skip(u1) {
                if u > u1
                    && let Some(s) = w.start
                {
                    up = Some(s.get());
                    break;
                }
                if let Some(e) = w.end {
                    up = Some(e.get());
                    break;
                }
            }
            up.or(b.line.end.map(|m| m.get()))
        };
        // 段：沒有開始的段併進前一段
        let mut segs: Vec<(String, Option<u32>)> = Vec::new();
        for (j, s) in r.segments.iter().enumerate() {
            match (s.start, segs.last_mut()) {
                (None, Some(last)) if j > 0 => last.0.push_str(&s.text),
                _ => segs.push((s.text.clone(), s.start.map(|m| m.get()))),
            }
        }
        let mut yomi = String::new();
        let mut expect: Vec<(usize, u32)> = Vec::new();
        let mut cur_segs: Vec<(usize, u32)> = Vec::new();
        let mut pos = 0usize;
        let mut lost_time = false;
        let mut clamped = false;
        let mut rounded = false;
        for (j, (text, start)) in segs.iter().enumerate() {
            if let Some(s) = start {
                if !(j == 0 && from_first) {
                    cur_segs.push((pos, *s));
                }
                match t {
                    None => lost_time = true,
                    Some(_) if j == 0 && from_first => {}
                    Some(t) => {
                        let v = u32::try_from((i64::from(*s) + i64::from(offset)).max(0))
                            .unwrap_or(u32::MAX);
                        let mut w = round(v, unit);
                        if w != v {
                            rounded = true;
                        }
                        if let Some(up) = upper
                            && w > up
                        {
                            w = up;
                            clamped = true;
                        }
                        if w < t {
                            w = t;
                            clamped = true;
                        }
                        yomi.push_str(&format!("[{}]", prec.fmt(w - t)));
                        expect.push((pos, w));
                    }
                }
            }
            yomi.push_str(text);
            pos += text.chars().count();
        }
        if segs.is_empty() {
            yomi.push_str(&r.text);
        }
        if lost_time {
            self.loss_word("loss.reading_time", li, l, wi);
        }
        if rounded {
            self.loss_word("loss.rounding", li, l, wi);
        }
        if clamped {
            self.loss_word("loss.reading_clamped", li, l, wi);
        }
        let desc = (k, from, to, r.text.clone(), expect);
        let cur = (k, from, to, r.text.clone(), cur_segs);
        Some((
            Target {
                k,
                li,
                wi,
                from,
                to,
                base: base.nfc().collect(),
                yomi,
                timed: r.segments.iter().any(|s| s.start.is_some()),
                desc,
            },
            cur,
        ))
    }

    /// §6.3 第 1～5 點：重新產生並驗證。
    fn regenerate(
        &mut self,
        lines: &[Line],
        backs: &[Option<Back>],
        targets: Vec<Target>,
        prec: Prec,
        texts: &[String],
    ) -> RubyOut {
        let bases: BTreeSet<String> = targets.iter().map(|t| t.base.clone()).collect();
        let mut state: BTreeMap<String, State> =
            bases.iter().map(|b| (b.clone(), State::Normal)).collect();
        for _round in 0..8 {
            let (entries, active) = self.plan_entries(backs, &targets, &state);
            if entries.len() > 10_000 {
                return self.skip(lines, &targets, "entries");
            }
            let total = entries.len() + texts.len() + self.doc.meta.tags.len();
            if total > Limits::default().line_count {
                return self.skip(lines, &targets, "line_limit");
            }
            let rendered = number_and_render(entries, prec);
            // 驗證：寫成文字、讀回來比
            let back = self.read_back(&rendered, texts);
            let found: BTreeSet<Desc> = back
                .iter()
                .enumerate()
                .flat_map(|(k, l)| l.as_ref().map_or(Vec::new(), |l| descs(k, l)))
                .collect();
            let expected: BTreeSet<Desc> = targets
                .iter()
                .zip(&active)
                .filter(|(_, a)| **a)
                .map(|(t, _)| t.desc.clone())
                .collect();
            if found == expected {
                for (t, a) in targets.iter().zip(&active) {
                    if !*a {
                        self.loss_word("loss.reading", t.li, &lines[t.li], t.wi);
                        if t.timed {
                            self.loss_word("loss.reading_time", t.li, &lines[t.li], t.wi);
                        }
                    }
                }
                return RubyOut::Regen(rendered);
            }
            // 不一致處涉及的親文字往下一個狀態走一步
            let mut involved: BTreeSet<String> = BTreeSet::new();
            for d in expected.symmetric_difference(&found) {
                if let Some(b) = backs.get(d.0).and_then(|b| b.as_ref()) {
                    let text: Vec<char> =
                        b.line.words.iter().flat_map(|w| w.text.chars()).collect();
                    if let Some(s) = text.get(d.1..d.2) {
                        involved.insert(s.iter().collect::<String>().nfc().collect());
                    }
                }
            }
            let mut moved = false;
            for b in involved {
                let s = state.entry(b).or_insert(State::Normal);
                *s = match *s {
                    State::Normal => State::Conservative,
                    State::Conservative | State::Drop => State::Drop,
                };
                moved = true;
            }
            if !moved {
                break;
            }
        }
        self.skip(lines, &targets, "verify")
    }

    /// 這次不寫 `@Ruby`：所有讀音列入會失去，給提示。
    fn skip(&mut self, lines: &[Line], targets: &[Target], reason: &str) -> RubyOut {
        for t in targets {
            self.loss_word("loss.reading", t.li, &lines[t.li], t.wi);
            if t.timed {
                self.loss_word("loss.reading_time", t.li, &lines[t.li], t.wi);
            }
        }
        self.notices.push(
            Diagnostic::new(
                Severity::Info,
                "export.ruby_skipped",
                "@Ruby is not written this time; readings are lost",
            )
            .arg("reason", reason),
        );
        RubyOut::Skipped
    }

    /// §6.3 第 2 點：每個親文字照它的狀態決定條目。回傳（條目、每份目標讀音還在不在）。
    fn plan_entries(
        &self,
        backs: &[Option<Back>],
        targets: &[Target],
        state: &BTreeMap<String, State>,
    ) -> (Vec<Entry>, Vec<bool>) {
        let mut active = vec![true; targets.len()];
        for (i, t) in targets.iter().enumerate() {
            if state.get(&t.base) == Some(&State::Drop) {
                active[i] = false;
            }
        }
        let mut entries = Vec::new();
        for (base, st) in state {
            if *st == State::Drop {
                continue;
            }
            let pat: Vec<char> = base.chars().collect();
            // 所有出現處：（對象行、範圍、時間、記號、對到的目標讀音）
            let mut occ: Vec<Occ> = Vec::new();
            for (k, b) in backs.iter().enumerate() {
                let Some(b) = b else {
                    continue;
                };
                for (from, to) in b.index.find(&pat) {
                    let u0 = b.index.unit_of(from);
                    let time = b.line.words[u0].start.or(b.line.start).map(|m| m.get());
                    let hit = targets
                        .iter()
                        .position(|t| t.k == k && t.from == from && t.to == to && t.base == *base);
                    let mark = match hit.filter(|h| active[*h]) {
                        Some(h) => Mark::Yomi(targets[h].yomi.clone()),
                        None => {
                            let inside = targets.iter().zip(&active).any(|(t, a)| {
                                *a && t.k == k
                                    && t.from <= from
                                    && to <= t.to
                                    && t.base.chars().count() > pat.len()
                            });
                            if inside || from < b.prefix {
                                Mark::Ignore
                            } else {
                                Mark::NoReading
                            }
                        }
                    };
                    occ.push((k, from, to, time, mark, hit));
                }
            }
            // 比不到的目標讀音（例：和同一個親文字的另一處重疊）寫不出
            for (i, t) in targets.iter().enumerate() {
                if t.base == *base && !occ.iter().any(|o| o.5 == Some(i)) {
                    active[i] = false;
                }
            }
            occ.retain(|o| o.4 != Mark::Ignore);
            // 分不開的先拿掉：同一個時間、記號不全相同
            let mut by_time: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
            for (j, o) in occ.iter().enumerate() {
                if let Some(t) = o.3 {
                    by_time.entry(t).or_default().push(j);
                }
            }
            for js in by_time.values() {
                if js.iter().any(|&j| occ[j].4 != occ[js[0]].4) {
                    for &j in js {
                        if let Some(h) = occ[j].5 {
                            active[h] = false;
                        }
                        occ[j].4 = Mark::NoReading;
                    }
                }
            }
            let mut drop_untimed = *st == State::Conservative;
            loop {
                if drop_untimed {
                    for o in occ.iter_mut().filter(|o| o.3.is_none()) {
                        if let Some(h) = o.5 {
                            active[h] = false;
                        }
                        o.4 = Mark::NoReading;
                    }
                }
                match self.base_entries(base, *st, &occ) {
                    Some(e) => {
                        entries.extend(e);
                        break;
                    }
                    None if !drop_untimed => drop_untimed = true,
                    None => break,
                }
            }
        }
        (entries, active)
    }

    /// 一個親文字的條目；沒有時間的出現處讓兩種寫法都套不出來時 None。
    fn base_entries(&self, base: &str, st: State, occ: &[Occ]) -> Option<Vec<Entry>> {
        let entry = |yomi: Option<String>, range: Option<(u32, u32)>, time: Option<u32>| Entry {
            base: base.to_string(),
            yomi,
            range,
            time,
        };
        let mut timed: Vec<&Occ> = occ.iter().filter(|o| o.3.is_some()).collect();
        timed.sort_by_key(|o| (o.3, o.0, o.1));
        let untimed: Vec<&Mark> = occ.iter().filter(|o| o.3.is_none()).map(|o| &o.4).collect();
        if st == State::Conservative {
            // 每一處一條、範圍是那一處的時間；同一個時間合成一條
            let mut out: Vec<Entry> = Vec::new();
            for o in &timed {
                if let (Mark::Yomi(y), Some(t)) = (&o.4, o.3)
                    && !out.iter().any(|e| e.time == Some(t))
                {
                    out.push(entry(Some(y.clone()), Some((t, t)), Some(t)));
                }
            }
            return Some(out);
        }
        let first_time = |m: &Mark| timed.iter().find(|o| o.4 == *m).and_then(|o| o.3);
        let all: Vec<&Mark> = occ.iter().map(|o| &o.4).collect();
        if let Some(m0) = all.first()
            && all.iter().all(|m| m == m0)
        {
            return Some(match m0 {
                Mark::Yomi(y) => vec![entry(Some(y.clone()), None, first_time(m0))],
                _ => Vec::new(),
            });
        }
        if all.is_empty() {
            return Some(Vec::new());
        }
        // 一串一串
        let mut runs: Vec<(Mark, u32, u32)> = Vec::new();
        for o in &timed {
            let t = o.3.unwrap_or(0);
            match runs.last_mut() {
                Some(r) if r.0 == o.4 => r.2 = t,
                _ => runs.push((o.4.clone(), t, t)),
            }
        }
        let a_ok = untimed.iter().all(|m| **m == Mark::NoReading);
        let a: Vec<Entry> = runs
            .iter()
            .filter_map(|(m, lo, hi)| match m {
                Mark::Yomi(y) => Some(entry(Some(y.clone()), Some((*lo, *hi)), Some(*lo))),
                _ => None,
            })
            .collect();
        let yomis: BTreeSet<&String> = timed
            .iter()
            .filter_map(|o| match &o.4 {
                Mark::Yomi(y) => Some(y),
                _ => None,
            })
            .collect();
        let untimed_yomi: BTreeSet<&String> = untimed
            .iter()
            .filter_map(|m| match m {
                Mark::Yomi(y) => Some(y),
                _ => None,
            })
            .collect();
        let b_yomi = yomis.iter().next().or(untimed_yomi.iter().next()).copied();
        let b_ok = yomis.len() <= 1
            && b_yomi.is_some_and(|y| untimed.iter().all(|m| **m == Mark::Yomi(y.clone())));
        let b: Vec<Entry> = match b_yomi {
            Some(y) => {
                let mut v = vec![entry(
                    Some(y.clone()),
                    None,
                    first_time(&Mark::Yomi(y.clone())),
                )];
                v.extend(
                    runs.iter()
                        .filter(|r| r.0 == Mark::NoReading)
                        .map(|(_, lo, hi)| entry(None, Some((*lo, *hi)), Some(*lo))),
                );
                v
            }
            None => Vec::new(),
        };
        match (a_ok, b_ok) {
            (true, true) => Some(if b.len() < a.len() { b } else { a }),
            (true, false) => Some(a),
            (false, true) => Some(b),
            (false, false) => None,
        }
    }
}

/// §6.3 第 3 點：編號，寫成 `@Ruby` 行（§6.4：方括號、照這個檔的時間寫法）。
fn number_and_render(mut entries: Vec<Entry>, prec: Prec) -> Vec<String> {
    let mut out = Vec::with_capacity(entries.len());
    let mut n = 1usize;
    while !entries.is_empty() {
        let candidates: Vec<usize> = (0..entries.len())
            .filter(|&i| {
                let b = &entries[i].base;
                !entries
                    .iter()
                    .enumerate()
                    .any(|(j, e)| j != i && e.base.len() > b.len() && e.base.contains(b.as_str()))
            })
            .collect();
        let pick = candidates
            .iter()
            .copied()
            .min_by(|&x, &y| {
                let key = |e: &Entry| (e.time.is_none(), e.time, e.base.clone(), e.yomi.clone());
                key(&entries[x]).cmp(&key(&entries[y]))
            })
            .unwrap_or(0);
        let e = entries.remove(pick);
        let mut line = format!("@Ruby{n}={}", e.base);
        match (&e.yomi, e.range) {
            (Some(y), None) => line.push_str(&format!(",{y}")),
            (Some(y), Some((lo, hi))) => {
                line.push_str(&format!(",{y},[{}],[{}]", prec.fmt(lo), prec.fmt(hi)));
            }
            (None, Some((lo, hi))) => {
                line.push_str(&format!(",,[{}],[{}]", prec.fmt(lo), prec.fmt(hi)));
            }
            (None, None) => {}
        }
        out.push(line);
        n += 1;
    }
    out
}
