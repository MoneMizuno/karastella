//! 時間語意：有效時間與推算（`docs/spec/ir-reference.md` §5.1、§5.2）。
//!
//! IR 存標籤座標；畫面、打點、比較曲長用的是**有效時間＝標籤值＋offset**（可能是負的）。
//! 推算出來的開始與結束不存進 IR。

use std::collections::HashMap;

use crate::diag::Location;
use crate::ir::{Document, Id, Line, LineKind, Ms, Track, TrackRole};

/// IR 的每一個時間欄位（ir-reference §4）：行的開始、結束、讀音結束；單位的開始、結束；
/// 讀音每一段的開始；對不齊的整行假名每一段的開始。`f` 拿到欄位與它的位置。
/// 偏移換算進時間、整份平移都用這一個，才不會漏掉欄位。
pub fn for_each_time(doc: &mut Document, mut f: impl FnMut(&mut Option<Ms>, Location)) {
    for t in &mut doc.tracks {
        let track = Some(t.id);
        for l in &mut t.lines {
            let at = Location {
                track,
                line: Some(l.id),
                ..Location::default()
            };
            f(&mut l.start, at.clone());
            f(&mut l.end, at.clone());
            f(&mut l.reading_end, at.clone());
            if let Some(u) = &mut l.reading_unaligned {
                for (si, sg) in u.segments.iter_mut().enumerate() {
                    f(
                        &mut sg.start,
                        Location {
                            segment: u32::try_from(si).ok(),
                            ..at.clone()
                        },
                    );
                }
            }
            for w in &mut l.words {
                let wat = Location {
                    word: Some(w.id),
                    ..at.clone()
                };
                f(&mut w.start, wat.clone());
                f(&mut w.end, wat.clone());
                for (ri, r) in w.readings.iter_mut().enumerate() {
                    for (si, sg) in r.segments.iter_mut().enumerate() {
                        f(
                            &mut sg.start,
                            Location {
                                reading: u32::try_from(ri).ok(),
                                segment: u32::try_from(si).ok(),
                                ..wat.clone()
                            },
                        );
                    }
                }
            }
        }
    }
}

/// 推算用的環境。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeContext {
    /// 推算結束時的上限（§12 IR-5；預設 5 秒，和桌面歌詞共用的設定）。
    pub cap_ms: i64,
    /// 曲長（有效時間的長度）：Studio 用音檔、桌面歌詞用播放器送來的值、
    /// CLI 與批次轉換用檔案寫的 length_ms（§5.2 第 5 步）。
    pub duration_ms: Option<i64>,
    /// 有音檔時的曲長；只有它存在時才跑 `time.beyond_duration`（§6.2）。
    pub audio_ms: Option<i64>,
}

impl TimeContext {
    /// 預設的上限（毫秒）。
    pub const DEFAULT_CAP_MS: i64 = 5_000;

    /// 沒有音檔的情況（CLI、批次轉換）：曲長取檔案寫的 length_ms。
    pub fn without_audio(doc: &Document) -> TimeContext {
        TimeContext {
            cap_ms: Self::DEFAULT_CAP_MS,
            duration_ms: doc.meta.length_ms.map(|m| i64::from(m.get())),
            audio_ms: None,
        }
    }

    /// 換成設定的上限（`[timing] last_word_cap_ms`，settings §8.6）。
    pub fn with_cap(self, cap_ms: i64) -> TimeContext {
        TimeContext { cap_ms, ..self }
    }

    /// 有音檔的情況（Studio、桌面歌詞）。
    pub fn with_audio(audio_ms: i64) -> TimeContext {
        TimeContext {
            cap_ms: Self::DEFAULT_CAP_MS,
            duration_ms: Some(audio_ms),
            audio_ms: Some(audio_ms),
        }
    }
}

/// 全曲偏移（毫秒；沒有時是 0）。
pub fn offset_of(doc: &Document) -> i64 {
    doc.meta
        .offset
        .as_ref()
        .map_or(0, |o| i64::from(o.ms.get()))
}

/// 整份要逐行推算時先建一次的索引（[`TrackTimes::indexed`]）：「下一個開始比較晚的行」與「配對的主行在第幾行」不必
/// 每一行都從頭找——很多行同時開始時，逐行往後找的時間隨行數平方增加。結果和沒有索引時一樣。
#[derive(Debug, Default)]
pub struct TimeIndex<'a> {
    tracks: Vec<IndexedTrack<'a>>,
}

#[derive(Debug)]
struct IndexedTrack<'a> {
    track: &'a Track,
    /// 行的識別碼 → 第幾行（重複時取第一個）
    at: HashMap<Id, usize>,
    /// 歌詞行有效開始的最大值，排成二元樹：`max[1]` 是全部，第 k 行在 `max[leaves + k]`；沒有開始的、不是歌詞的行是 `i64::MIN`
    max: Vec<i64>,
    leaves: usize,
}

impl<'a> TimeIndex<'a> {
    #[must_use]
    pub fn new(doc: &'a Document) -> TimeIndex<'a> {
        let offset = offset_of(doc);
        let own = |l: &Line| -> Option<i64> {
            l.start
                .or_else(|| l.words.iter().find_map(|w| w.start))
                .map(|m| i64::from(m.get()) + offset)
        };
        let ids = |t: &Track| {
            let mut at = HashMap::with_capacity(t.lines.len());
            for (k, l) in t.lines.iter().enumerate() {
                at.entry(l.id).or_insert(k);
            }
            at
        };
        let main = doc.main_track().map(|m| (m, ids(m)));
        let tracks = doc
            .tracks
            .iter()
            .map(|track| {
                let borrowed = |l: &Line| {
                    let (m, at) = main.as_ref()?;
                    if track.role == TrackRole::Main {
                        return None;
                    }
                    own(&m.lines[*at.get(&l.pair?)?])
                };
                let leaves = track.lines.len().next_power_of_two();
                let mut max = vec![i64::MIN; leaves * 2];
                for (k, l) in track.lines.iter().enumerate() {
                    if l.kind == LineKind::Lyric
                        && let Some(s) = own(l).or_else(|| borrowed(l))
                    {
                        max[leaves + k] = s;
                    }
                }
                for k in (1..leaves).rev() {
                    max[k] = max[2 * k].max(max[2 * k + 1]);
                }
                IndexedTrack {
                    track,
                    at: ids(track),
                    max,
                    leaves,
                }
            })
            .collect();
        TimeIndex { tracks }
    }

    /// 這條軌的索引；不是建索引時的那一條（例：臨時組出來的）時 None。
    fn of(&self, track: &Track) -> Option<&IndexedTrack<'a>> {
        self.tracks.iter().find(|t| std::ptr::eq(t.track, track))
    }
}

impl IndexedTrack<'_> {
    /// 第 `li` 行之後，第一個有效開始比 `from` 晚的歌詞行的開始。
    fn next_after(&self, li: usize, from: i64) -> Option<i64> {
        let mut k = self.leaves + li;
        // 往上走，直到右邊有夠晚的
        loop {
            if k <= 1 {
                return None;
            }
            if k.is_multiple_of(2) && self.max[k + 1] > from {
                k += 1;
                break;
            }
            k /= 2;
        }
        // 往下走，左邊優先
        while k < self.leaves {
            k *= 2;
            if self.max[k] <= from {
                k += 1;
            }
        }
        Some(self.max[k])
    }
}

/// 一條軌在推算時要用到的東西：軌、偏移、主軌（給非主軌的行借時間）。
#[derive(Clone, Copy)]
pub struct TrackTimes<'a> {
    pub track: &'a Track,
    pub offset: i64,
    pub main: Option<&'a Track>,
    pub ctx: TimeContext,
    pub(crate) index: Option<&'a TimeIndex<'a>>,
}

impl<'a> TrackTimes<'a> {
    /// 建立；`track` 必須在 `doc` 裡。
    pub fn new(doc: &'a Document, track: &'a Track, ctx: TimeContext) -> TrackTimes<'a> {
        TrackTimes {
            track,
            offset: offset_of(doc),
            main: doc.main_track(),
            ctx,
            index: None,
        }
    }

    /// 用先建好的索引（`index` 要從同一份文件建）。
    #[must_use]
    pub fn indexed(self, index: &'a TimeIndex<'a>) -> TrackTimes<'a> {
        TrackTimes {
            index: Some(index),
            ..self
        }
    }

    /// 標籤值換成有效時間。
    pub fn eff(&self, ms: Ms) -> i64 {
        i64::from(ms.get()) + self.offset
    }

    /// 索引超出範圍時回傳 None（公開函式都不 panic）。
    fn line(&self, li: usize) -> Option<&'a Line> {
        self.track.lines.get(li)
    }

    /// 這一行自己的時間決定的開始：行頭，沒有時第一個有開始的單位。
    fn own_line_start(&self, line: &Line) -> Option<i64> {
        line.start
            .or_else(|| line.words.iter().find_map(|w| w.start))
            .map(|m| self.eff(m))
    }

    fn paired_main(&self, line: &Line) -> Option<(TrackTimes<'a>, usize)> {
        let main = self.main?;
        if self.track.role == TrackRole::Main {
            return None;
        }
        let pair = line.pair?;
        let mi = match self.index.and_then(|x| x.of(main)) {
            Some(x) => *x.at.get(&pair)?,
            None => main.lines.iter().position(|l| l.id == pair)?,
        };
        Some((
            TrackTimes {
                track: main,
                ..*self
            },
            mi,
        ))
    }

    /// 行的有效開始（§5.2；非主軌的行沒有自己的時間時取 pair 所指主軌行的，§12.1 第 1 項）。
    pub fn line_start(&self, li: usize) -> Option<i64> {
        let line = self.line(li)?;
        self.own_line_start(line)
            .or_else(|| self.paired_main(line).and_then(|(m, mi)| m.line_start(mi)))
    }

    /// 單位的有效開始：自己的 start；沒有時，行內第一個單位用行頭（§5.2）。
    pub fn word_start(&self, li: usize, wi: usize) -> Option<i64> {
        let line = self.line(li)?;
        let w = line.words.get(wi)?;
        match (w.start, wi) {
            (Some(s), _) => Some(self.eff(s)),
            (None, 0) => line.start.map(|s| self.eff(s)),
            (None, _) => None,
        }
    }

    /// 從 `from` 推到下一行或曲長（第 4、5 步）並套上限；`from` 是起算的開始。
    fn end_from_later(&self, li: usize, from: Option<i64>) -> Option<i64> {
        let later = self.next_start(li, from.unwrap_or(i64::MIN));
        let found = later.or(self.ctx.duration_ms);
        match (from, found) {
            (Some(f), Some(e)) if e - f > self.ctx.cap_ms => Some(f + self.ctx.cap_ms),
            (Some(f), None) => Some(f + self.ctx.cap_ms),
            (_, e) => e,
        }
    }

    /// 單位的有效結束（§5.2 第 1～6 步與上限）。
    pub fn word_end(&self, li: usize, wi: usize) -> Option<i64> {
        let line = self.line(li)?;
        let w = line.words.get(wi)?;
        if let Some(e) = w.end {
            return Some(self.eff(e));
        }
        if let Some(next) = (wi + 1..line.words.len()).find_map(|k| self.word_start(li, k)) {
            return Some(next);
        }
        if let Some(e) = line.end {
            return Some(self.eff(e));
        }
        self.end_from_later(li, self.word_start(li, wi))
    }

    /// 行的有效結束（§5.2；非主軌的借時間規則見 §12.1 第 1 項）。
    pub fn line_end(&self, li: usize) -> Option<i64> {
        let line = self.line(li)?;
        if let Some(e) = line.end {
            return Some(self.eff(e));
        }
        if let Some((m, mi)) = self.paired_main(line) {
            let own: Vec<i64> = line
                .start
                .iter()
                .chain(
                    line.words
                        .iter()
                        .flat_map(|w| w.start.iter().chain(w.end.iter())),
                )
                .map(|ms| self.eff(*ms))
                .collect();
            if let Some(main_end) = m.line_end(mi)
                && own.iter().max().is_none_or(|latest| main_end > *latest)
            {
                return Some(main_end);
            }
        }
        if line.words.is_empty() {
            return self.end_from_later(li, self.line_start(li));
        }
        self.word_end(li, line.words.len() - 1)
    }
}

/// 字幕格式的 cue 時間（formats/README §10.3；§12.3 S-7）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CueTimes {
    /// 有效開始。
    pub start: i64,
    /// 有效結束（一定晚於開始）。
    pub end: i64,
    /// 用到了推算的上限（`loss.duration_cap`）。
    pub capped: bool,
    /// 明寫的行尾不晚於開始，沒有用（`loss.line_end`）。
    pub dropped_end: bool,
}

impl TrackTimes<'_> {
    /// 下一個開始比 `from` 晚的 lyric 行的有效開始。
    fn next_start(&self, li: usize, from: i64) -> Option<i64> {
        if let Some(x) = self.index.and_then(|x| x.of(self.track)) {
            return x.next_after(li, from);
        }
        self.track.lines[li + 1..]
            .iter()
            .enumerate()
            .filter(|(_, l)| l.kind == LineKind::Lyric)
            .find_map(|(k, _)| self.line_start(li + 1 + k).filter(|s| *s > from))
    }

    /// cue 的開始與結束：明寫的行尾晚於開始就用它；否則照 §5.2 推算（行尾當作沒有）。
    /// 沒有逐字時間的行（第一個以外的單位都沒有開始、也沒有明寫結束）推到下一行時不套上限。
    /// 推出來仍不晚於開始時用「開始＋上限」。推不出開始時 None。
    pub fn cue_times(&self, li: usize) -> Option<CueTimes> {
        let line = self.line(li)?;
        let start = self.line_start(li)?;
        let mut dropped_end = false;
        if let Some(e) = line.end {
            let e = self.eff(e);
            if e > start {
                return Some(CueTimes {
                    start,
                    end: e,
                    capped: false,
                    dropped_end: false,
                });
            }
            dropped_end = true;
        }
        // 非主軌的行：沒有自己的時間、或主軌行的結束晚於自己最晚的時間時，借 pair 所指主軌行的結束（§12.1 第 1 項）
        if let Some((m, mi)) = self.paired_main(line) {
            let own_latest = line
                .start
                .iter()
                .chain(
                    line.words
                        .iter()
                        .flat_map(|w| w.start.iter().chain(w.end.iter())),
                )
                .map(|ms| self.eff(*ms))
                .max();
            if let Some(mc) = m.cue_times(mi)
                && own_latest.is_none_or(|latest| mc.end > latest)
                && mc.end > start
            {
                return Some(CueTimes {
                    start,
                    end: mc.end,
                    capped: mc.capped,
                    dropped_end,
                });
            }
        }
        let cap = self.ctx.cap_ms;
        let word_timed = line.words.iter().skip(1).any(|w| w.start.is_some())
            || line.words.iter().any(|w| w.end.is_some());
        // 單位的明寫結束、下一個單位的開始（有逐字時間的行）
        let mut end: Option<i64> = None;
        let mut from = start;
        if word_timed && let Some(last) = line.words.len().checked_sub(1) {
            let w = &line.words[last];
            if let Some(e) = w.end {
                end = Some(self.eff(e));
            } else if let Some(s) = self.word_start(li, last) {
                from = s;
            }
        }
        let mut capped = false;
        let end = match end {
            Some(e) => e,
            None => match self.next_start(li, from) {
                Some(n) if !word_timed || n - from <= cap => n,
                Some(_) => {
                    capped = true;
                    from + cap
                }
                None => match self.ctx.duration_ms.filter(|d| *d > from) {
                    Some(d) if d - from <= cap => d,
                    _ => {
                        capped = true;
                        from + cap
                    }
                },
            },
        };
        if end <= start {
            return Some(CueTimes {
                start,
                end: start + cap,
                capped: true,
                dropped_end,
            });
        }
        Some(CueTimes {
            start,
            end,
            capped,
            dropped_end,
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// 有索引和逐行往後找，每一行的開始、結束、cue 時間都一樣：同時開始、倒退、沒有時間、不是歌詞、借主行時間的行都有。
    #[test]
    fn the_index_gives_the_same_times() {
        let mut x = 0x9E37_79B9_7F4A_7C15_u64;
        let mut rnd = |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % n
        };
        for round in 0..300u64 {
            let mut id = 10u64;
            let mut lines = |n: u64, pairs: &[u64], rnd: &mut dyn FnMut(u64) -> u64| {
                let mut ids = Vec::new();
                let v: Vec<serde_json::Value> = (0..n)
                    .map(|_| {
                        id += 2;
                        ids.push(id);
                        let mut l = serde_json::json!({
                            "id": id,
                            "kind": if rnd(8) == 0 { "passthrough" } else { "lyric" },
                            "words": [{ "id": id + 1, "text": "字" }],
                        });
                        if rnd(5) != 0 {
                            l["start"] = (rnd(6) * 1000).into();
                        }
                        if rnd(6) == 0 {
                            l["end"] = (rnd(6) * 1000).into();
                        }
                        if rnd(4) == 0 {
                            l["words"][0]["start"] = (rnd(6) * 1000).into();
                        }
                        if !pairs.is_empty() && rnd(4) != 0 {
                            let k = usize::try_from(rnd(pairs.len() as u64)).unwrap();
                            l["pair"] = pairs[k].into();
                        }
                        l
                    })
                    .collect();
                (v, ids)
            };
            let (main, ids) = lines(round % 20, &[], &mut rnd);
            let (other, _) = lines(1 + round % 7, &ids, &mut rnd);
            let tracks = serde_json::json!([
                { "id": 1, "role": "main", "lines": main },
                { "id": 2, "role": "translation", "lines": other },
            ]);
            let doc = Document {
                tracks: serde_json::from_value(tracks).unwrap(),
                ..crate::formats::lrc_read::read(
                    b"",
                    crate::formats::FormatId::Simple,
                    &crate::formats::read::ReadOptions::default(),
                )
                .unwrap()
                .document
            };
            let index = TimeIndex::new(&doc);
            for t in &doc.tracks {
                let plain = TrackTimes::new(&doc, t, TimeContext::without_audio(&doc));
                let fast = plain.indexed(&index);
                for li in 0..t.lines.len() {
                    assert_eq!(fast.line_start(li), plain.line_start(li));
                    assert_eq!(fast.line_end(li), plain.line_end(li));
                    assert_eq!(fast.cue_times(li), plain.cue_times(li));
                }
            }
        }
    }
}
