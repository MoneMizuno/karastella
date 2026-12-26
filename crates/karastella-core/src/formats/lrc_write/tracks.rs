//! 非主軌的行：行內與另存的翻譯、羅馬字，插成獨立的行的同時歌詞（lrc-family §7.1、§7.5）。

use std::collections::BTreeMap;

use crate::diag::Location;
use crate::formats::write::{FileRole, OutFile, PosKey, TranslationOutput, WriteError};
use crate::ir::{Line, LineKind, Ms, Track, TrackRole};

use super::{Mode, Piece, Plan, Prec, Writer, Written, eff_head};

/// 寫好、還沒放進檔案的一個實體行。
pub(super) type Out = (String, PosKey, Location);

/// 同時歌詞行放在哪裡（§7.1 第 2 點之 1、5）。
#[derive(Default)]
pub(super) struct SimPlan {
    /// 第一個主軌歌詞行之前。
    pub start: Vec<Out>,
    /// 跟著主軌第 i 行（配對、同一個行頭或沒有時間）。
    pub attach: BTreeMap<usize, Vec<Out>>,
    /// 照時間插在主軌第 i 行那一組之前。
    pub before: BTreeMap<usize, Vec<Out>>,
    /// 照時間插在主軌第 i 行那一組之後。
    pub after: BTreeMap<usize, Vec<Out>>,
    /// 最後。
    pub end: Vec<Out>,
}

fn at(t: &Track, l: &Line) -> Location {
    Location {
        track: Some(t.id),
        line: Some(l.id),
        ..Location::default()
    }
}

/// 這一行有自己的時間（行頭、單位的開始或明寫結束、行尾）。
fn has_time(l: &Line) -> bool {
    l.start.is_some()
        || l.end.is_some()
        || l.words.iter().any(|w| w.start.is_some() || w.end.is_some())
}

/// 時間和主歌詞同步的翻譯、羅馬字行（§7.5「行內」）：除了行頭還有自己的時間（分句的開始、行尾），全都和 L 的某個時間同值，
/// 而且第二個單位起每一個都有開始——照 L 寫出的值（捨入、推移之後）寫，讀回來回得到原本的軌（分句同步，
/// authoring-conventions §6.4 第 3 點；只有行尾的本來就不算逐字時間）。其他的回 `None`（只寫行頭）。
fn phrase_synced(l: &Line, lw: &Written, x: &Line) -> Option<Written> {
    let more = x.words.len() > 1 || x.end.is_some() || x.words.iter().any(|w| w.end.is_some());
    if x.words.is_empty() || !more || x.words[1..].iter().any(|w| w.start.is_none()) {
        return None;
    }
    let head = |v: Ms| (eff_head(l) == Some(v)).then_some(lw.head).flatten();
    let start = |v: Ms| {
        l.words
            .iter()
            .zip(&lw.starts)
            .find_map(|(w, o)| (w.start == Some(v)).then_some(*o).flatten())
    };
    let end = |v: Ms| {
        l.words
            .iter()
            .zip(&lw.ends)
            .find_map(|(w, o)| (w.end == Some(v)).then_some(*o).flatten())
            .or_else(|| (l.end == Some(v)).then_some(lw.end).flatten())
    };
    // 沒有時間的照留；有時間但對不到 L 的，整行不算
    let from = |v: Option<Ms>| match v {
        None => Some(None),
        Some(v) => head(v).or_else(|| start(v)).or_else(|| end(v)).map(Some),
    };
    let to = |v: Option<Ms>| match v {
        None => Some(None),
        Some(v) => end(v).or_else(|| start(v)).or_else(|| head(v)).map(Some),
    };
    if from(x.start)?.is_some_and(|h| Some(h) != lw.head) {
        return None;
    }
    Some(Written {
        head: lw.head,
        starts: x
            .words
            .iter()
            .map(|w| from(w.start))
            .collect::<Option<_>>()?,
        ends: x.words.iter().map(|w| to(w.end)).collect::<Option<_>>()?,
        end: to(x.end)?,
    })
}

impl<'a> Writer<'a> {
    /// 換到別的軌做事（會失去的資訊記在那一條軌上）。
    fn on_track<R>(&mut self, ti: usize, f: impl FnOnce(&mut Self) -> R) -> R {
        let (pc, pi) = (self.cur, self.cur_idx);
        self.cur = self.doc.tracks.get(ti);
        self.cur_idx = ti;
        let r = f(self);
        self.cur = pc;
        self.cur_idx = pi;
        r
    }

    /// 行內的翻譯、羅馬字行：每一個主軌行（索引）後面要接的行（§7.5「行內」）。
    pub(super) fn inline(
        &mut self,
        lines: &[Line],
        plans: &[Plan],
        written: &[Written],
    ) -> BTreeMap<usize, Vec<Out>> {
        let mut out: BTreeMap<usize, Vec<Out>> = BTreeMap::new();
        if self.opts.translation != TranslationOutput::Inline {
            return out;
        }
        let prec_fmt = |p: Prec, v: u32| format!("[{}]", p.fmt(v));
        let prec = self.prec;
        for ti in crate::formats::sublayout::selected_tracks(self.doc, self.opts) {
            let track = &self.doc.tracks[ti];
            for (xi, x) in track.lines.iter().enumerate() {
                if x.kind != LineKind::Lyric {
                    continue;
                }
                let mi = x.pair.and_then(|p| {
                    lines
                        .iter()
                        .position(|l| l.id == p && l.kind == LineKind::Lyric)
                });
                let head = mi
                    .filter(|&m| plans[m] != Plan::Skip)
                    .and_then(|m| written[m].head);
                let (Some(mi), Some(h)) = (mi, head) else {
                    self.on_track(ti, |w| w.loss_line("loss.unpaired_line", xi, x));
                    continue;
                };
                let l = &lines[mi];
                // L 沒有單位、或只有標點、符號、空白：讀回來整組不分或主客對調
                let neutral = l.words.is_empty()
                    || chars_neutral(&l.words.iter().map(|w| w.text.as_str()).collect::<String>());
                let raw_ok = plans[mi] == Plan::Raw
                    && x.raw.is_some()
                    && self.raw_matches(x)
                    && x.start.map(Ms::get) == Some(h);
                let synced = (self.mode != Mode::Simple)
                    .then(|| phrase_synced(l, &written[mi], x))
                    .flatten();
                let text = if raw_ok {
                    x.raw.clone().unwrap_or_default()
                } else if let Some(wx) = synced {
                    self.on_track(ti, |w| w.gen_line(xi, x, &wx, prec))
                } else {
                    let lh = eff_head(l);
                    let own: Vec<Option<Ms>> = std::iter::once(x.start)
                        .chain(std::iter::once(x.end))
                        .chain(x.words.iter().flat_map(|w| [w.start, w.end]))
                        .collect();
                    self.on_track(ti, |w| {
                        if own.iter().flatten().any(|v| Some(*v) != lh) {
                            // 中間的時間寫不出：位置記到那個單位
                            match crate::formats::sublayout::inner_time(x) {
                                Some(i) => w.loss_word("loss.pair_time", xi, x, i),
                                None => w.loss_line("loss.pair_time", xi, x),
                            }
                        }
                        let body: String = x.words.iter().map(|w| w.text.as_str()).collect();
                        let body = w.text(&body, xi, x, None);
                        let pieces = vec![Piece::Tag(prec_fmt(prec, h)), Piece::Text(body)];
                        w.finish_line(xi, x, pieces)
                    })
                };
                if neutral {
                    self.on_track(ti, |w| w.loss_line("loss.track", xi, x));
                }
                out.entry(mi)
                    .or_default()
                    .push((text, (ti + 1, xi + 1, 0, 0), at(track, x)));
            }
        }
        out
    }

    /// 同時歌詞軌插成獨立的行（§7.1 第 2 點之 1、5；§7.5）。
    #[allow(clippy::too_many_lines)]
    pub(super) fn simultaneous(
        &mut self,
        lines: &[Line],
        plans: &[Plan],
        written: &[Written],
        offset: i32,
        raw_allowed: bool,
    ) -> Result<SimPlan, WriteError> {
        let mut sp = SimPlan::default();
        if self.opts.simultaneous != crate::formats::write::SimultaneousOutput::Insert {
            return Ok(sp);
        }
        let prec = self.prec;
        // 主軌的組：寫出的行頭
        let groups: Vec<(usize, u32)> = lines
            .iter()
            .enumerate()
            .filter(|(i, l)| l.kind == LineKind::Lyric && plans[*i] != Plan::Skip)
            .filter_map(|(i, _)| written[i].head.map(|h| (i, h)))
            .collect();
        let mut timed: Vec<(u32, usize, usize, Vec<Out>)> = Vec::new();
        for ti in 0..self.doc.tracks.len() {
            let track = &self.doc.tracks[ti];
            if track.role != TrackRole::Simultaneous {
                continue;
            }
            let sl = &track.lines;
            let eff = self.on_track(ti, |w| w.effective_times(sl, offset))?;
            let splans: Vec<Plan> = sl.iter().map(|l| self.plan(l, raw_allowed)).collect();
            let mut sw = self.on_track(ti, |w| w.round_all(sl, &splans, &eff, prec))?;
            // 沒有任何時間的行：借配對的主軌行寫出的行頭
            let pair_of = |l: &Line| {
                l.pair.and_then(|p| {
                    lines
                        .iter()
                        .position(|m| m.id == p && m.kind == LineKind::Lyric)
                        .filter(|&m| plans[m] != Plan::Skip)
                })
            };
            for (k, l) in sl.iter().enumerate() {
                if !has_time(l)
                    && let Some(m) = pair_of(l)
                {
                    sw[k].head = written[m].head;
                }
            }
            let mut last_timed: Option<usize> = None;
            for (k, l) in sl.iter().enumerate() {
                if l.kind != LineKind::Lyric {
                    continue;
                }
                let text = match splans[k] {
                    Plan::Raw => l.raw.clone().unwrap_or_default(),
                    Plan::Gen => self.on_track(ti, |w| w.gen_line(k, l, &sw[k], prec)),
                    Plan::Skip => continue,
                };
                let mut block: Vec<Out> = vec![(text, (ti + 1, k + 1, 0, 0), at(track, l))];
                if self.opts.reading.dual()
                    && let Some(kana) =
                        self.on_track(ti, |w| w.kana_line(k, l, splans[k], &sw[k], prec, offset))
                {
                    block.push((kana, (ti + 1, k + 1, 0, 1), at(track, l)));
                }
                self.on_track(ti, |w| w.loss_line("loss.track", k, l));
                let pair = pair_of(l);
                let head = sw[k].head;
                match (pair, head) {
                    (Some(m), _) if !has_time(l) || head == written[m].head => {
                        sp.attach.entry(m).or_default().extend(block);
                    }
                    (_, Some(h)) => {
                        timed.push((h, ti, k, block));
                        last_timed = Some(timed.len() - 1);
                    }
                    (_, None) => match last_timed {
                        // 沒配對也沒時間：跟著前一行
                        Some(t) => timed[t].3.extend(block),
                        None => sp.start.extend(block),
                    },
                }
            }
        }
        timed.sort_by_key(|x| (x.0, x.1, x.2));
        for (h, _, _, block) in timed {
            match groups.iter().rev().find(|g| g.1 == h) {
                Some(&(m, _)) => sp.after.entry(m).or_default().extend(block),
                None => match groups.iter().find(|g| g.1 > h) {
                    Some(&(m, _)) => sp.before.entry(m).or_default().extend(block),
                    None => sp.end.extend(block),
                },
            }
        }
        Ok(sp)
    }

    /// 另存的翻譯檔（§7.5「另存」）：每一條選定的軌一個檔，格式和主檔相同。
    pub(super) fn separate(
        &mut self,
        lines: &[Line],
        plans: &[Plan],
        written: &[Written],
        offset: i32,
        header: &[Out],
        ext: &'static str,
    ) -> Result<Vec<OutFile>, WriteError> {
        let mut files = Vec::new();
        if self.opts.translation != TranslationOutput::Separate {
            return Ok(files);
        }
        let prec = self.prec;
        let mut picks = crate::formats::sublayout::selected_tracks(self.doc, self.opts);
        picks.sort_unstable();
        let suffixes = crate::formats::sublayout::separate_suffixes(self.doc, &picks);
        for (ti, suffix) in picks.into_iter().zip(suffixes) {
            let track = &self.doc.tracks[ti];
            let tl = &track.lines;
            let eff = self.on_track(ti, |w| w.effective_times(tl, offset))?;
            let tplans: Vec<Plan> = tl
                .iter()
                .map(|l| {
                    if l.kind == LineKind::Lyric {
                        Plan::Gen
                    } else {
                        Plan::Skip
                    }
                })
                .collect();
            let mut tw = self.on_track(ti, |w| w.round_all(tl, &tplans, &eff, prec))?;
            for (k, l) in tl.iter().enumerate() {
                if tw[k].head.is_none()
                    && let Some(m) = l.pair.and_then(|p| lines.iter().position(|x| x.id == p))
                    && plans[m] != Plan::Skip
                {
                    tw[k].head = written[m].head;
                }
            }
            let mut out: Vec<super::OutLine> = header
                .iter()
                .map(|(text, key, at)| super::OutLine {
                    text: text.clone(),
                    key: *key,
                    at: at.clone(),
                })
                .collect();
            for (k, l) in tl.iter().enumerate() {
                if tplans[k] != Plan::Gen {
                    continue;
                }
                let text = self.on_track(ti, |w| w.gen_line(k, l, &tw[k], prec));
                out.push(super::OutLine {
                    text,
                    key: (ti + 1, k + 1, 0, 0),
                    at: at(track, l),
                });
            }
            let bytes = self.encode(out);
            // 建議的檔名：主檔名加「.語言碼」（sublayout::separate_suffixes）
            files.push(OutFile {
                role: FileRole::Translation(track.id),
                ext: ext.into(),
                suffix: Some(suffix),
                bytes,
            });
        }
        Ok(files)
    }
}

/// 只有標點、符號、空白（沒有字母也沒有數字）。
fn chars_neutral(s: &str) -> bool {
    crate::chars::classes(s)
        .iter()
        .all(|c| *c == crate::chars::Class::Neutral)
}
