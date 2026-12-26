//! 雙行的假名行（lrc-family §7.4；ir-reference §4.7「假名行的組成」、§4.8）。

use crate::encoding::Method;
use crate::formats::FormatId;
use crate::formats::lrc_read;
use crate::formats::read::ReadOptions;
use crate::ir::{Line, Word};
use crate::lines::is_blank;

use super::{Mode, Piece, Plan, Prec, Writer, round, time_only};

/// 一行假名行的組成：文字、文字裡的時間點（純量值位置，寫出的值）、行尾、有沒有自己的時間。
struct Composed {
    text: String,
    marks: Vec<(usize, u32)>,
    end: Option<u32>,
    own: bool,
}

impl Writer<'_> {
    /// 讀入來源有 `@Ruby`（原字典）。
    fn source_has_ruby(&self) -> bool {
        self.doc.meta.tags.iter().any(|t| {
            t.origin == crate::ir::TagOrigin::Spec
                && super::is_ruby_key(&t.key.to_ascii_lowercase())
        })
    }

    /// 讀音狀態的指紋和 `reading_raw_basis` 相同（authoring-conventions §6.5）。
    fn basis_matches(&self, l: &Line) -> bool {
        l.format_attrs
            .get("reading_raw_basis")
            .is_some_and(|b| *b == crate::recognize::basis(l, &self.doc.singers))
    }

    /// 讀音的時間換成寫出的座標（偏移換算、捨入）；`prev` 是同一行前一個寫出的時間點。
    fn reading_time(
        &mut self,
        li: usize,
        l: &Line,
        v: u32,
        offset: i32,
        prec: Prec,
        prev: Option<u32>,
    ) -> u32 {
        let unit = prec.unit();
        let e = u32::try_from((i64::from(v) + i64::from(offset)).max(0)).unwrap_or(u32::MAX);
        let mut r = round(e, unit);
        if let Some(p) = prev
            && r < p
        {
            r = p;
            self.loss_line("loss.rounding_push", li, l);
        } else if r != e {
            self.loss_line("loss.rounding", li, l);
        }
        r
    }

    /// 照 ir-reference §4.7 組出假名行。
    fn compose(
        &mut self,
        li: usize,
        l: &Line,
        w: &super::Written,
        prec: Prec,
        offset: i32,
    ) -> Composed {
        let independent = l.reading_timing == crate::ir::ReadingTiming::Independent;
        let mut out = Composed {
            text: String::new(),
            marks: Vec::new(),
            end: None,
            own: independent,
        };
        let mut last: Option<u32> = w.head;
        if let Some(lr) = &l.reading_unaligned {
            out.own = true;
            let mut pos = 0usize;
            for s in &lr.segments {
                if let Some(v) = s.start {
                    let r = self.reading_time(li, l, v.get(), offset, prec, last);
                    out.marks.push((pos, r));
                    last = Some(r);
                }
                pos += s.text.chars().count();
            }
            out.text = lr.text.clone();
            out.end = l
                .reading_end
                .map(|v| self.reading_time(li, l, v.get(), offset, prec, last));
            return out;
        }
        let mut pos = 0usize;
        let mut skip_until = 0usize; // 被跨單位讀音蓋住的單位
        for (wi, word) in l.words.iter().enumerate() {
            let chars: Vec<char> = word.text.chars().collect();
            let mut cursor = 0usize;
            if wi < skip_until {
                continue;
            }
            if !independent
                && let Some(v) = w.starts.get(wi).copied().flatten()
                && self.mode != Mode::Simple
            {
                out.marks.push((pos, v));
                last = Some(v);
            }
            let mut rs: Vec<&crate::ir::Reading> = word.readings.iter().collect();
            rs.sort_by_key(|r| r.base.map_or(0, |b| b.from));
            for r in rs {
                if time_only(l, wi, r) {
                    out.own = true;
                }
                let span = usize::try_from(r.span.max(1)).unwrap_or(1);
                let from = r.base.map_or(0, |b| b.from as usize).min(chars.len());
                // 範圍前的原文
                let before: String = chars[cursor.min(from)..from].iter().collect();
                pos += before.chars().count();
                out.text.push_str(&before);
                // 讀音與它的段
                let mut seg_pos = pos;
                let segs: Vec<&crate::ir::Segment> = r.segments.iter().collect();
                if segs.is_empty() {
                    out.text.push_str(&r.text);
                    seg_pos += r.text.chars().count();
                } else {
                    for (k, s) in segs.iter().enumerate() {
                        let write = s.start.is_some() && (independent || k > 0 || from > 0);
                        if write && let Some(v) = s.start {
                            let rv = self.reading_time(li, l, v.get(), offset, prec, last);
                            out.marks.push((seg_pos, rv));
                            last = Some(rv);
                        }
                        out.text.push_str(&s.text);
                        seg_pos += s.text.chars().count();
                    }
                }
                pos = seg_pos;
                if span > 1 {
                    skip_until = wi + span;
                    let to = r.base.map_or(usize::MAX, |b| b.to as usize);
                    let last_word = &l.words[(wi + span - 1).min(l.words.len() - 1)];
                    let lc: Vec<char> = last_word.text.chars().collect();
                    let rest: String = lc[to.min(lc.len())..].iter().collect();
                    pos += rest.chars().count();
                    out.text.push_str(&rest);
                    cursor = chars.len();
                    break;
                }
                cursor = r
                    .base
                    .map_or(chars.len(), |b| b.to as usize)
                    .min(chars.len());
            }
            if cursor < chars.len() {
                let rest: String = chars[cursor..].iter().collect();
                pos += rest.chars().count();
                out.text.push_str(&rest);
            }
        }
        out.end = if independent {
            l.reading_end
                .map(|v| self.reading_time(li, l, v.get(), offset, prec, last))
        } else {
            w.end
        };
        out
    }

    /// L 的假名行（lrc-family §7.4）；不寫時 None。讀音與會失去的資訊在這裡判斷。
    pub(super) fn kana_line(
        &mut self,
        li: usize,
        l: &Line,
        plan: Plan,
        w: &super::Written,
        prec: Prec,
        offset: i32,
    ) -> Option<String> {
        if l.kind != crate::ir::LineKind::Lyric {
            return None;
        }
        // 原文優先（§7.9）
        if let Some(raw) = l.format_attrs.get("reading_raw")
            && plan == Plan::Raw
            && self.basis_matches(l)
            && (!self.source_has_ruby() || self.opts.reading == super::ReadingOutput::Both)
            && !self.raw_kana_trailing_changes(raw)
        {
            return Some(raw.clone());
        }
        let Some(head) = w.head else {
            // 讀回來不會成組：不寫假名行
            self.reading_losses(li, l);
            self.reading_form(li, l, None);
            return None;
        };
        let text: String = l.words.iter().map(|x| x.text.as_str()).collect();
        // 沒有字的行（間奏的空白行）沒有可讀的東西：不寫假名行（原檔有的照上面的 reading_raw 寫）。摺疊關的檔
        // 原本每一個空白行都被多寫一行，三行一組的檔讀回來結構就亂了（使用者的檔，lrc-family §7.4）
        // 有配對的翻譯、羅馬字時照舊寫：讀回來時那一組才排得一樣（三行一組的空白行＋翻譯；樣本 414）
        let paired = self
            .doc
            .tracks
            .iter()
            .any(|t| t.lines.iter().any(|x| x.pair == Some(l.id)));
        if text.trim().is_empty() && l.reading_unaligned.is_none() && !paired {
            return None;
        }
        let c = self.compose(li, l, w, prec, offset);
        let written = self.prefix(l);
        let prefix = written.as_ref().map(|p| self.kana_prefix(l, p));
        // 前綴的讀音（演唱者的讀音）和主行的前綴不同時，假名行和主行不算完全相同：摺掉的話演唱者的讀音就不見了（§7.4）
        if self.opts.dual_fold
            && !c.own
            && c.text == text
            && l.reading_unaligned.is_none()
            && prefix == written
        {
            self.reading_form(li, l, Some(&c.text));
            return None;
        }
        self.reading_form(li, l, Some(&c.text));
        let square = matches!(self.mode, Mode::Spec | Mode::Dot);
        let tag = |v: u32, sq: bool| {
            if sq || square {
                Piece::Tag(format!("[{}]", prec.fmt(v)))
            } else {
                Piece::Tag(format!("<{}>", prec.fmt(v)))
            }
        };
        let mut pieces = vec![tag(head, true)];
        if let Some(p) = prefix {
            pieces.push(Piece::Text(p));
        }
        let independent = l.reading_timing == crate::ir::ReadingTiming::Independent
            || l.reading_unaligned.is_some();
        if self.mode == Mode::Simple {
            // 讀音的逐字時間寫不出：照單位列（和模擬讀回同一個位置，只算一次）
            for (wi, word) in l.words.iter().enumerate() {
                if word
                    .readings
                    .iter()
                    .any(|r| r.segments.iter().any(|s| s.start.is_some()))
                {
                    self.loss_word("loss.reading_time", li, l, wi);
                }
            }
            if independent && (c.end.is_some() || l.reading_unaligned.is_some()) {
                self.loss_line("loss.reading_time", li, l);
            }
            pieces.push(Piece::Text(c.text.clone()));
        } else {
            let chars: Vec<char> = c.text.chars().collect();
            let mut cut = 0usize;
            for (k, (p, v)) in c.marks.iter().enumerate() {
                if *p > cut {
                    pieces.push(Piece::Text(chars[cut..*p].iter().collect()));
                    cut = *p;
                }
                // 第一個字上和行頭同值的時間：shared 照主行的寫法，independent 一定寫（§7.4）
                let first = *p == 0 && k == 0;
                let skip = first
                    && square
                    && !independent
                    && Some(*v) == Some(head)
                    && self.prefix(l).is_none();
                if !skip {
                    pieces.push(tag(*v, false));
                }
            }
            if cut < chars.len() {
                pieces.push(Piece::Text(chars[cut..].iter().collect()));
            }
            if let Some(e) = c.end {
                pieces.push(tag(e, false));
            }
        }
        let shadow = Line {
            trailing_ws: None,
            words: vec![Word {
                text: c.text,
                ..l.words.first().cloned().unwrap_or_else(|| Word {
                    id: l.id,
                    text: String::new(),
                    start: None,
                    end: None,
                    readings: Vec::new(),
                    part: None,
                    emphasis: false,
                    format_attrs: Default::default(),
                })
            }],
            ..l.clone()
        };
        Some(self.finish_line(li, &shadow, pieces))
    }

    /// 假名行的演唱者前綴：這一行的演唱者都有讀音時寫讀音（用「・」接、最後接「：」），否則和 L 相同。
    fn kana_prefix(&self, l: &Line, written: &str) -> String {
        let readings: Option<Vec<&str>> = l
            .singers
            .iter()
            .map(|id| {
                self.doc
                    .singers
                    .iter()
                    .find(|s| s.id == *id)
                    .and_then(|s| s.reading.as_deref())
            })
            .collect();
        match readings {
            Some(v) if !v.is_empty() => format!("{}：", v.join("・")),
            _ => written.to_string(),
        }
    }

    /// 行尾空白與守護空格的選項會不會改到照 `reading_raw` 寫的那一行。
    fn raw_kana_trailing_changes(&self, raw: &str) -> bool {
        let opts = ReadOptions {
            encoding: Some((encoding_rs::UTF_8, Method::Specified)),
            ..ReadOptions::default()
        };
        let Ok(back) = lrc_read::read(raw.as_bytes(), self.opts.format, &opts) else {
            return true;
        };
        match back.document.tracks.first().and_then(|t| t.lines.first()) {
            Some(b) => self.trailing_changes(b),
            None => true,
        }
    }

    /// 不寫假名行時，讀音列入會失去的資訊（§7.4「行頭」）。
    fn reading_losses(&mut self, li: usize, l: &Line) {
        for (wi, word) in l.words.iter().enumerate() {
            for r in &word.readings {
                if !time_only(l, wi, r) {
                    self.loss_word("loss.reading", li, l, wi);
                }
                if r.segments.iter().any(|s| s.start.is_some()) {
                    self.loss_word("loss.reading_time", li, l, wi);
                }
            }
        }
        if l.reading_unaligned.is_some() {
            self.loss_line("loss.reading_unaligned", li, l);
        }
    }

    /// `loss.reading_form`（§7.4「重寫時列出」）：L 有 `reading_raw`、這次沒照它寫時，算出的假名行文字和它不同。
    /// `computed` 是這次寫的（或算出來的）文字；None＝沒寫，用 L 的文字比。
    pub(super) fn reading_form(&mut self, li: usize, l: &Line, computed: Option<&str>) {
        let Some(raw) = l.format_attrs.get("reading_raw") else {
            return;
        };
        let src = self.doc.source.as_ref().and_then(|s| {
            FormatId::ORDER
                .iter()
                .copied()
                .find(|f| f.as_str() == s.format)
        });
        let Some(src) = src.filter(|f| f.is_lrc()) else {
            return;
        };
        let opts = ReadOptions {
            encoding: Some((encoding_rs::UTF_8, Method::Specified)),
            ..ReadOptions::default()
        };
        let raw_text: String = lrc_read::read(raw.as_bytes(), src, &opts)
            .ok()
            .and_then(|b| {
                b.document
                    .tracks
                    .first()
                    .and_then(|t| t.lines.first())
                    .cloned()
            })
            .map(|b| b.words.iter().map(|w| w.text.as_str()).collect())
            .unwrap_or_default();
        let l_text: String = l.words.iter().map(|w| w.text.as_str()).collect();
        let mine = computed.map_or(l_text, str::to_string);
        let strip = |s: &str, prefixed: bool| -> String {
            let s = if prefixed {
                crate::recognize::loose_len(s).map_or(s, |n| s[n..].trim_start_matches([' ', '\t']))
            } else {
                s
            };
            s.trim_end_matches([' ', '\t']).to_string()
        };
        let prefixed = self.prefix(l).is_some();
        if strip(&raw_text, prefixed) != strip(&mine, false) && !is_blank(&raw_text) {
            self.loss_line("loss.reading_form", li, l);
        }
    }
}
