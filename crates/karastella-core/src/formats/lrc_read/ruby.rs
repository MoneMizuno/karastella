//! `@Ruby` 的讀入：套用字典（`docs/spec/formats/lrc-family.md` §6.1、§6.2）。
//!
//! - 原字典（`@Ruby` 行）照原樣留在 Meta.tags；這裡只建讀音。
//! - 比對在 NFC 之後的文字上做；範圍換回原文的純量值索引，頭尾落在 NFC 會合併的字中間的不算。
//! - 逐條、逐行找（不是多字串比對）；每一條檢查一次讀檔時間的上限。

use std::collections::{BTreeMap, BTreeSet};

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::{canonical_combining_class, compose, decompose_canonical};

use super::{Reader, TagUse};
use crate::diag::{ArgValue, Diagnostic, Location, Severity};
use crate::formats::lrc_lex::{Tag, Token, scan};
use crate::formats::read::{Clock, ReadError, col_of};
use crate::ir::{Base, Line, LineKind, MetaTag, Ms, Reading, Segment, TagOrigin};
use crate::lines::trim_ws;

/// 讀み裡一段的時間（相對於親文字的時間）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rel {
    None,
    Value(i64),
    Malformed,
}

/// 一條 `@Ruby`（§6.1）。
struct Rule {
    /// Meta.tags 的索引。
    tag: usize,
    /// 編號（去掉前導 0）。
    number: String,
    base_nfc: Vec<char>,
    /// 讀み留空＝取消。
    cancel: bool,
    /// 讀み去掉內嵌標籤之後的文字。
    text: String,
    /// 有內嵌標籤時的各段：（文字、開始）；第一段的開始是「第一段前面的標籤」。
    segs: Vec<(String, Rel)>,
    lo: Option<Ms>,
    hi: Option<Ms>,
}

impl Rule {
    fn has_range(&self) -> bool {
        self.lo.is_some() || self.hi.is_some()
    }

    fn in_range(&self, t: Ms) -> bool {
        self.lo.is_none_or(|lo| lo <= t) && self.hi.is_none_or(|hi| t <= hi)
    }
}

/// 編號的排序鍵：先比位數、再逐位比（位數再多也不會溢位）。
fn number_key(n: &str) -> (usize, &str) {
    (n.len(), n)
}

fn number_arg(n: &str) -> ArgValue {
    n.parse::<i64>()
        .map(ArgValue::Int)
        .unwrap_or_else(|_| ArgValue::Str(n.to_string()))
}

/// 一行的比對索引：NFC 之後的文字，與合併邊界對到的原文位置。
pub(crate) struct LineIndex {
    nfc: Vec<char>,
    /// NFC 的位置 → 原文的純量值索引（只有合併邊界上有值；長度是 nfc.len() + 1）。
    bound: Vec<Option<usize>>,
    /// 各單位在原文的開始（純量值索引），最後一個是整行的長度。
    pub(crate) starts: Vec<usize>,
}

fn first_decomposed(c: char) -> char {
    let mut first = None;
    decompose_canonical(c, |d| {
        first.get_or_insert(d);
    });
    first.unwrap_or(c)
}

impl LineIndex {
    pub(crate) fn new(l: &Line) -> LineIndex {
        let mut starts = Vec::with_capacity(l.words.len() + 1);
        let mut chars: Vec<char> = Vec::new();
        for w in &l.words {
            starts.push(chars.len());
            chars.extend(w.text.chars());
        }
        starts.push(chars.len());
        // 切成 NFC 不會跨過的小段：下一個字（分解後的第一個字）是基底字，
        // 而且不會和前一段 NFC 之後的最後一個字合成
        let mut nfc: Vec<char> = Vec::with_capacity(chars.len());
        let mut bound: Vec<Option<usize>> = vec![Some(0)];
        let mut chunk_start = 0usize;
        for i in 1..=chars.len() {
            let cut = match chars.get(i) {
                None => true,
                Some(&c) => {
                    let f = first_decomposed(c);
                    canonical_combining_class(f) == 0 && {
                        let last = chars[chunk_start..i].iter().copied().nfc().last();
                        last.is_none_or(|l| compose(l, f).is_none())
                    }
                }
            };
            if cut {
                let piece: Vec<char> = chars[chunk_start..i].iter().copied().nfc().collect();
                bound.extend(std::iter::repeat_n(None, piece.len().saturating_sub(1)));
                bound.push(Some(i));
                nfc.extend(piece);
                chunk_start = i;
            }
        }
        LineIndex { nfc, bound, starts }
    }

    /// 由左而右、不重疊地找；回傳原文的範圍 [from, to)。
    pub(crate) fn find(&self, pat: &[char]) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let m = pat.len();
        if m == 0 || m > self.nfc.len() {
            return out;
        }
        let mut p = 0usize;
        while p + m <= self.nfc.len() {
            if self.nfc[p..p + m] == *pat
                && let (Some(from), Some(to)) = (self.bound[p], self.bound[p + m])
            {
                out.push((from, to));
                p += m;
            } else {
                p += 1;
            }
        }
        out
    }

    /// 含原文位置 `pos` 的單位。
    pub(crate) fn unit_of(&self, pos: usize) -> usize {
        let n = self.starts.len() - 1;
        self.starts[..n]
            .partition_point(|&s| s <= pos)
            .saturating_sub(1)
    }
}

/// 一行裡已經套上的一處（鍵是它在原文的開始；彼此不重疊）。
#[derive(Clone)]
struct Taken {
    to: usize,
    /// 佔用到哪裡：跨單位的佔到最後一個單位的尾。
    occupy: usize,
    /// `@Ruby` 的編號。
    number: String,
    /// 這一行裡第幾個套上的。
    order: usize,
}

/// 一處比對到的地方。
struct Hit {
    line: usize,
    from: usize,
    to: usize,
    u0: usize,
    u1: usize,
}

impl Reader<'_> {
    fn ruby_at(&self, tag: usize, col: Option<u32>) -> Location {
        Location {
            tag: u32::try_from(tag).ok(),
            src_line: self.tag_src.get(tag).map(|s| s.0),
            src_col: col,
            ..Location::default()
        }
    }

    /// 讀一個 `@Ruby` 裡的時間標籤：值、寫法紀錄、小數位數（負的 → 0）。
    fn ruby_tag(&mut self, tag: &Tag<'_>, at: Location) -> Option<i64> {
        self.note_precision(tag);
        let (v, shape) = self.mode.value(tag)?;
        if v >= 0 {
            self.uses.push(TagUse {
                at,
                shape,
                form: tag.form,
                bracket_bad: false,
            });
        }
        Some(v)
    }

    fn ruby_invalid(&mut self, tag: usize, reason: &str) {
        let at = self.ruby_at(tag, None);
        self.diags.push(
            Diagnostic::new(
                Severity::Error,
                "reading.ruby_invalid",
                "@Ruby entry is malformed; not applied",
            )
            .arg("reason", reason)
            .at(at),
        );
    }

    /// §6.1：切欄位、讀時間與讀み。不成立時給 `reading.ruby_invalid`，回傳 None。
    fn parse_rule(&mut self, i: usize, t: &MetaTag, number: String) -> Option<Rule> {
        let value = t.value.as_str();
        // 欄位在原檔那一行的位置（算 src_col 用）
        let raw = t.raw.as_deref().unwrap_or("");
        let value_off = if value.is_empty() {
            None
        } else {
            raw.rfind(value)
        };
        let col = |off: usize| value_off.map(|v| col_of(raw, v + off));
        let mut fields: Vec<(usize, &str)> = Vec::new();
        let mut off = 0usize;
        for f in value.split(',') {
            fields.push((off, f));
            off += f.len() + 1;
        }
        if fields.len() > 4 {
            self.ruby_invalid(i, "fields");
            return None;
        }
        let base = fields[0].1;
        if base.is_empty() {
            self.ruby_invalid(i, "base");
            return None;
        }
        // 開始與結束
        let mut bounds = [None, None];
        for (k, slot) in bounds.iter_mut().enumerate() {
            let Some(&(foff, f)) = fields.get(k + 2) else {
                continue;
            };
            let lead = f.len() - f.trim_start_matches([' ', '\t']).len();
            let ft = trim_ws(f);
            if ft.is_empty() {
                continue;
            }
            let sc = scan(ft);
            let v = match sc.tokens.as_slice() {
                [Token::Tag(tag)] if tag.pos == 0 => {
                    let at = self.ruby_at(i, col(foff + lead));
                    self.ruby_tag(tag, at)
                }
                _ => None,
            };
            let Some(v) = v else {
                self.ruby_invalid(i, "time");
                return None;
            };
            *slot = Ms::new(u32::try_from(v.clamp(0, i64::from(Ms::MAX))).unwrap_or(Ms::MAX));
        }
        // 讀み
        let (roff, reading) = fields.get(1).copied().unwrap_or((0, ""));
        let cancel = reading.is_empty();
        let sc = scan(reading);
        let text: String = sc
            .tokens
            .iter()
            .filter_map(|x| match x {
                Token::Text(s) => Some(*s),
                Token::Tag(_) => None,
            })
            .collect();
        if !cancel && text.is_empty() {
            self.ruby_invalid(i, "reading");
            return None;
        }
        let mut segs: Vec<(String, Rel)> = Vec::new();
        if sc.tokens.iter().any(|x| matches!(x, Token::Tag(_))) {
            let mut pending: Vec<Tag<'_>> = Vec::new();
            for x in &sc.tokens {
                match x {
                    Token::Tag(tag) => pending.push(*tag),
                    Token::Text(s) => {
                        let rel = self.embedded(i, &mut pending, |p| col(roff + p));
                        segs.push((s.to_string(), rel));
                    }
                }
            }
            // 讀み最後面的標籤（後面沒有字）也算多出來
            for tag in pending {
                self.extra_embedded(i, col(roff + tag.pos));
            }
        }
        Some(Rule {
            tag: i,
            number,
            base_nfc: base.nfc().collect(),
            cancel,
            text,
            segs,
            lo: bounds[0],
            hi: bounds[1],
        })
    }

    fn extra_embedded(&mut self, i: usize, col: Option<u32>) {
        let at = self.ruby_at(i, col);
        self.diags.push(
            Diagnostic::new(
                Severity::Error,
                "time.extra_tag",
                "extra time tag inside @Ruby; not used",
            )
            .at(at),
        );
    }

    /// 一段前面的內嵌標籤：最後一個有效，前面的多出來；讀不出 → 那一段沒有開始。
    fn embedded(
        &mut self,
        i: usize,
        pending: &mut Vec<Tag<'_>>,
        col: impl Fn(usize) -> Option<u32>,
    ) -> Rel {
        let Some(last) = pending.pop() else {
            return Rel::None;
        };
        for tag in pending.drain(..) {
            self.extra_embedded(i, col(tag.pos));
        }
        let at = self.ruby_at(i, col(last.pos));
        match self.ruby_tag(&last, at.clone()) {
            Some(v) => Rel::Value(v),
            None => {
                self.diags.push(
                    Diagnostic::new(
                        Severity::Error,
                        "time.malformed_tag",
                        "time tag cannot be read",
                    )
                    .at(at),
                );
                Rel::Malformed
            }
        }
    }

    /// §6.2：套用字典。
    pub(super) fn ruby(
        &mut self,
        lines: &mut [Line],
        tags: &[MetaTag],
        clock: &Clock,
    ) -> Result<(), ReadError> {
        // 收集：同一個編號只用檔案裡的第一個（重複的診斷在 Meta 那一步給過了）
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut numbering: Vec<(String, bool)> = Vec::new();
        let mut first_tag: Option<usize> = None;
        let mut rules: Vec<Rule> = Vec::new();
        for (i, t) in tags.iter().enumerate() {
            if t.origin != TagOrigin::Spec {
                continue;
            }
            let lower = t.key.to_ascii_lowercase();
            let Some(digits) = lower.strip_prefix("ruby") else {
                continue;
            };
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            first_tag.get_or_insert(i);
            let trimmed = digits.trim_start_matches('0');
            let n = if trimmed.is_empty() { "0" } else { trimmed }.to_string();
            numbering.push((n.clone(), digits.starts_with('0')));
            if !seen.insert(n.clone()) {
                continue;
            }
            if let Some(r) = self.parse_rule(i, t, n) {
                rules.push(r);
            }
        }
        let Some(first_tag) = first_tag else {
            return Ok(());
        };
        // 編號不是從 1 連續（缺號、有前導 0）→ 整份一次
        let mut distinct: Vec<&String> = seen.iter().collect();
        distinct.sort_by(|a, b| number_key(a).cmp(&number_key(b)));
        let consecutive = distinct
            .iter()
            .enumerate()
            .all(|(k, n)| **n == (k + 1).to_string());
        if !consecutive || numbering.iter().any(|(_, zero)| *zero) {
            let at = self.ruby_at(first_tag, None);
            self.diags.push(
                Diagnostic::new(
                    Severity::Warning,
                    "reading.ruby_numbering",
                    "@Ruby numbers are not consecutive from 1",
                )
                .at(at),
            );
        }
        rules.sort_by(|a, b| number_key(&a.number).cmp(&number_key(&b.number)));
        clock.check()?;
        let index: Vec<Option<LineIndex>> = lines
            .iter()
            .map(|l| (l.kind == LineKind::Lyric && !l.words.is_empty()).then(|| LineIndex::new(l)))
            .collect();
        // 取消：在它的適用範圍裡、它比到的那一處，親文字相同的其他條目不套用
        let mut cancelled: BTreeSet<(usize, usize, usize, String)> = BTreeSet::new();
        for r in rules.iter().filter(|r| r.cancel) {
            clock.check()?;
            for h in hits(&index, &r.base_nfc) {
                if self.applies(r, &h, lines) {
                    cancelled.insert((h.line, h.from, h.to, r.base_nfc.iter().collect()));
                }
            }
        }
        // 其他條目：編號小的先套
        let mut taken: Vec<BTreeMap<usize, Taken>> = vec![BTreeMap::new(); lines.len()];
        for r in rules.iter().filter(|r| !r.cancel) {
            clock.check()?;
            let key: String = r.base_nfc.iter().collect();
            let mut used = false;
            let bytes = r.text.len() + r.segs.iter().map(|s| s.0.len()).sum::<usize>();
            for h in hits(&index, &r.base_nfc) {
                clock.check()?;
                if !cancelled.is_empty() && cancelled.contains(&(h.line, h.from, h.to, key.clone()))
                {
                    continue;
                }
                if !self.applies(r, &h, lines) {
                    continue;
                }
                let Some(ix) = &index[h.line] else {
                    continue;
                };
                let occupy_to = if h.u1 > h.u0 {
                    ix.starts[h.u1 + 1]
                } else {
                    h.to
                };
                // 蓋到同一段的有好幾個時，說最先套上的那一個
                let conflict = taken[h.line]
                    .range(..occupy_to)
                    .rev()
                    .take_while(|(_, t)| h.from < t.occupy)
                    .min_by_key(|(_, t)| t.order)
                    .map(|(a, t)| (*a, t.to, t.number.clone()));
                if let Some((a, to, n)) = conflict {
                    let inside = h.from >= a && h.to <= to && h.to - h.from < to - a;
                    if !inside {
                        let at = self.hit_at(r, &h, lines);
                        self.diags.push(
                            Diagnostic::new(
                                Severity::Warning,
                                "reading.ruby_overlap",
                                "two @Ruby entries overlap; the smaller number wins",
                            )
                            .arg("first", number_arg(&n))
                            .arg("second", number_arg(&r.number))
                            .at(at),
                        );
                    }
                    continue;
                }
                self.copied.add(bytes)?;
                let reading = self.build(r, &h, ix, lines);
                lines[h.line].words[h.u0].readings.push(reading);
                let order = taken[h.line].len();
                taken[h.line].insert(
                    h.from,
                    Taken {
                        to: h.to,
                        occupy: occupy_to,
                        number: r.number.clone(),
                        order,
                    },
                );
                used = true;
            }
            if !used {
                let at = self.ruby_at(r.tag, None);
                self.diags.push(
                    Diagnostic::new(
                        Severity::Info,
                        "reading.ruby_unused",
                        "@Ruby entry matched nothing",
                    )
                    .arg("number", number_arg(&r.number))
                    .at(at),
                );
            }
        }
        for (l, t) in lines.iter_mut().zip(&taken) {
            if !t.is_empty() {
                for w in &mut l.words {
                    w.readings.sort_by_key(|x| x.base.map_or(0, |b| b.from));
                }
            }
        }
        Ok(())
    }

    fn hit_at(&self, r: &Rule, h: &Hit, lines: &[Line]) -> Location {
        let l = &lines[h.line];
        Location {
            line: Some(l.id),
            word: l.words.get(h.u0).map(|w| w.id),
            ..self.ruby_at(r.tag, None)
        }
    }

    /// 親文字的時間：第一個字所在單位的開始，沒有時用行頭。
    fn parent_time(h: &Hit, lines: &[Line]) -> Option<Ms> {
        let l = &lines[h.line];
        l.words.get(h.u0).and_then(|w| w.start).or(l.start)
    }

    /// 適用範圍（§6.2 第 4 點）。親文字沒有時間：寫了範圍的不套用、沒寫的照套；都給 `reading.unresolved_time`。
    fn applies(&mut self, r: &Rule, h: &Hit, lines: &[Line]) -> bool {
        match Self::parent_time(h, lines) {
            Some(t) => r.in_range(t),
            None => {
                let at = self.hit_at(r, h, lines);
                self.diags.push(
                    Diagnostic::new(
                        Severity::Warning,
                        "reading.unresolved_time",
                        "the base text of @Ruby has no time",
                    )
                    .arg("number", number_arg(&r.number))
                    .at(at),
                );
                !r.has_range()
            }
        }
    }

    /// §6.2 第 6、7 點：建一份讀音。
    fn build(&mut self, r: &Rule, h: &Hit, ix: &LineIndex, lines: &[Line]) -> Reading {
        let (s0, e1) = (ix.starts[h.u0], ix.starts[h.u1 + 1]);
        let base = (h.from != s0 || h.to != e1).then(|| Base {
            from: u32::try_from(h.from - s0).unwrap_or(u32::MAX),
            to: u32::try_from(h.to - ix.starts[h.u1]).unwrap_or(u32::MAX),
        });
        let from_first_char = h.from == s0;
        let mut segments = Vec::new();
        if let Some(t) = Self::parent_time(h, lines) {
            for (k, (text, rel)) in r.segs.iter().enumerate() {
                let start = match rel {
                    Rel::Value(v) if k == 0 && from_first_char => {
                        if *v != 0 {
                            let at = self.hit_at(r, h, lines);
                            self.diags.push(
                                Diagnostic::new(
                                    Severity::Error,
                                    "reading.ruby_time_dropped",
                                    "the first start of a reading from the first character cannot be stored",
                                )
                                .at(at),
                            );
                        }
                        None
                    }
                    Rel::Value(v) => Some(self.absolute(t, *v, r, h, lines)),
                    Rel::None | Rel::Malformed => None,
                };
                segments.push(Segment {
                    text: text.clone(),
                    start,
                });
            }
            if segments.iter().all(|s| s.start.is_none()) {
                segments.clear();
            }
        }
        Reading {
            text: r.text.clone(),
            base,
            span: u32::try_from(h.u1 - h.u0 + 1).unwrap_or(u32::MAX),
            segments,
        }
    }

    /// 親文字的時間＋相對值；負的存 0、超過上限存上限（每一處一條診斷）。
    fn absolute(&mut self, t: Ms, v: i64, r: &Rule, h: &Hit, lines: &[Line]) -> Ms {
        let sum = i64::from(t.get()).saturating_add(v);
        let max = i64::from(Ms::MAX);
        let (code, msg) = if sum < 0 {
            ("time.negative", "negative time stored as 0")
        } else if sum > max {
            (
                "time.out_of_range",
                "time exceeds the IR limit; stored as the limit",
            )
        } else {
            return Ms::new(u32::try_from(sum).unwrap_or(Ms::MAX)).unwrap_or(t);
        };
        let at = self.hit_at(r, h, lines);
        self.diags
            .push(Diagnostic::new(Severity::Error, code, msg).at(at));
        let clamped = u32::try_from(sum.clamp(0, max)).unwrap_or(Ms::MAX);
        Ms::new(clamped).unwrap_or(t)
    }
}

/// 一條在所有行裡比到的地方（照行的順序、行內由左而右）。
fn hits(index: &[Option<LineIndex>], pat: &[char]) -> Vec<Hit> {
    let mut out = Vec::new();
    for (li, ix) in index.iter().enumerate() {
        let Some(ix) = ix else {
            continue;
        };
        for (from, to) in ix.find(pat) {
            out.push(Hit {
                line: li,
                from,
                to,
                u0: ix.unit_of(from),
                u1: ix.unit_of(to - 1),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn same_unicode_version() {
        // char-classes §2.3：切分與正規化固定在同一個 Unicode 版本
        let n = unicode_normalization::UNICODE_VERSION;
        let s = unicode_segmentation::UNICODE_VERSION;
        assert_eq!(
            (u64::from(n.0), u64::from(n.1), u64::from(n.2)),
            (s.0, s.1, s.2)
        );
    }
}
