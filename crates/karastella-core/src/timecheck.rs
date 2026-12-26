//! 時間規則（`docs/spec/ir-reference.md` §6.2；參數見 `docs/spec/diagnostics.md` §5.2）。
//!
//! 時間順序一律只診斷，不擋、不自動改（既有的時間標籤不自動更改）。參數是有效時間。
//! `stall.untagged` 不在這裡：要看停留字元的設定，由編輯模型的整理工具給（`edit::session::Session::stall_reminders`）。
//! 每條序列也開放給整理工具（[`sequences`]：修正零間隔、修復逆序照驗證會報的地方改）。

use unicode_segmentation::UnicodeSegmentation;

use crate::diag::{Diagnostic, Location, Severity};
use crate::ir::{Document, Id, Line, LineKind, Ms, ReadingTiming, Track};
use crate::time::{TimeContext, TimeIndex, TrackTimes};

/// 檢查整份文件的時間規則。結構要先正確（[`crate::validate::check_structure`]）。
pub fn check_times(doc: &Document, ctx: TimeContext) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    // 每一行都要找下一個開始比較晚的行：沒有時間的大檔、很多行同時開始的檔不建索引會隨行數平方變慢
    let index = TimeIndex::new(doc);
    for track in &doc.tracks {
        let tt = TrackTimes::new(doc, track, ctx).indexed(&index);
        check_stored_values(&tt, &mut out);
        check_text_sequence(&tt, &mut out);
        check_reading_sequence(&tt, &mut out);
        check_start_after_end(&tt, &mut out);
        check_overlap(&tt, &mut out);
        check_readings_vs_base(&tt, &mut out);
        check_unaligned(track, &mut out);
    }
    out
}

fn warn(code: &str, message: &str, at: Location) -> Diagnostic {
    Diagnostic::new(Severity::Warning, code, message).at(at)
}

fn loc(track: Id, line: Id, word: Option<Id>) -> Location {
    Location {
        track: Some(track),
        line: Some(line),
        word,
        ..Location::default()
    }
}

fn lyric_lines(track: &Track) -> impl Iterator<Item = (usize, &Line)> {
    track
        .lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.kind == LineKind::Lyric)
}

/// 一個存下來的時間，以及它在序列裡的身分（判斷例外用）。
#[derive(Clone, Copy)]
struct Point {
    ms: Ms,
    li: usize,
    kind: PointKind,
    at_word: Option<Id>,
    slot: Slot,
}

/// 序列上的一個時間在一行裡的位置（整理工具改值用；design/dialogs §8）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Head,
    WordStart(usize),
    LineEnd,
    /// 第幾個單位的第幾個讀音的第幾段
    Reading(usize, usize, usize),
    /// 對不上單位的整行假名的第幾段
    Unaligned(usize),
    ReadingEnd,
}

impl Slot {
    /// 這個位置目前的值。
    #[must_use]
    pub fn get(self, line: &Line) -> Option<Ms> {
        match self {
            Slot::Head => line.start,
            Slot::WordStart(w) => line.words.get(w).and_then(|x| x.start),
            Slot::LineEnd => line.end,
            Slot::Reading(w, r, s) => line
                .words
                .get(w)
                .and_then(|x| x.readings.get(r))
                .and_then(|x| x.segments.get(s))
                .and_then(|x| x.start),
            Slot::Unaligned(s) => line
                .reading_unaligned
                .as_ref()
                .and_then(|x| x.segments.get(s))
                .and_then(|x| x.start),
            Slot::ReadingEnd => line.reading_end,
        }
    }

    /// 改這個位置的值（位置不存在時不做）。
    pub fn set(self, line: &mut Line, v: Option<Ms>) {
        let slot = match self {
            Slot::Head => Some(&mut line.start),
            Slot::WordStart(w) => line.words.get_mut(w).map(|x| &mut x.start),
            Slot::LineEnd => Some(&mut line.end),
            Slot::Reading(w, r, s) => line
                .words
                .get_mut(w)
                .and_then(|x| x.readings.get_mut(r))
                .and_then(|x| x.segments.get_mut(s))
                .map(|x| &mut x.start),
            Slot::Unaligned(s) => line
                .reading_unaligned
                .as_mut()
                .and_then(|x| x.segments.get_mut(s))
                .map(|x| &mut x.start),
            Slot::ReadingEnd => Some(&mut line.reading_end),
        };
        if let Some(x) = slot {
            *x = v;
        }
    }
}

/// 序列上相鄰兩個時間的問題（只有逆序與零間隔；同一處只報最具體的一條，和驗證相同）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finding {
    NonMonotonic,
    ZeroGap,
}

/// 一條時間序列上的一個點。
#[derive(Clone, Copy, Debug)]
pub struct SeqPoint {
    pub ms: Ms,
    /// 軌裡的行索引
    pub li: usize,
    pub slot: Slot,
}

/// 一條時間序列（ir-reference §6.2：每條軌的文字一條、讀音一條），以及驗證會報的地方（點的索引，指後面那一個）。
#[derive(Clone, Debug)]
pub struct Sequence {
    /// 軌索引
    pub track: usize,
    pub reading: bool,
    pub points: Vec<SeqPoint>,
    pub findings: Vec<(usize, Finding)>,
}

/// 每條軌的文字與讀音序列，以及驗證會給 `time.non_monotonic`、`time.zero_gap` 的地方（修正零間隔、修復逆序用）。
#[must_use]
pub fn sequences(doc: &Document, ctx: TimeContext) -> Vec<Sequence> {
    let mut out = Vec::new();
    for (ti, track) in doc.tracks.iter().enumerate() {
        let tt = TrackTimes::new(doc, track, ctx);
        for (reading, points) in [(false, text_points(track)), (true, reading_points(track))] {
            let findings = adjacent(&tt, &points)
                .into_iter()
                .filter_map(|(i, f)| match f {
                    Adjacent::NonMonotonic => Some((i, Finding::NonMonotonic)),
                    Adjacent::ZeroGap => Some((i, Finding::ZeroGap)),
                    Adjacent::HeadAfterFirst => None,
                })
                .collect();
            out.push(Sequence {
                track: ti,
                reading,
                points: points
                    .iter()
                    .map(|p| SeqPoint {
                        ms: p.ms,
                        li: p.li,
                        slot: p.slot,
                    })
                    .collect(),
                findings,
            });
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PointKind {
    Head,
    WordStart {
        first: bool,
    },
    LineEnd,
    Reading,
    /// 讀音序列裡的 reading_end（假名行的行尾）。
    ReadingEnd,
}

/// 序列裡相鄰兩個時間怎麼比（§6.2）。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Link {
    Compare,
    /// 這一行和前一行同時開始：序列從這一行重新開始，不和前一行比。
    Restart,
    /// 前一行的行尾蓋到這一行的開頭、只差在這一處：只算重疊，不報非單調。
    OverlapOnly,
}

/// `li` 前面最近的 lyric 行。
fn prev_lyric(track: &Track, li: usize) -> Option<usize> {
    track.lines[..li]
        .iter()
        .rposition(|l| l.kind == LineKind::Lyric)
}

/// `b` 和它前面最近的 lyric 行 `a` 的有效開始相同（同時開始的行）。
fn same_start(tt: &TrackTimes<'_>, a: usize, b: usize) -> bool {
    tt.line_start(a).is_some() && tt.line_start(a) == tt.line_start(b)
}

fn link(tt: &TrackTimes<'_>, points: &[Point], i: usize) -> Link {
    let (a, b) = (points[i - 1], points[i]);
    if a.li == b.li || prev_lyric(tt.track, b.li) != Some(a.li) {
        return Link::Compare;
    }
    if same_start(tt, a.li, b.li) {
        return Link::Restart;
    }
    let tail = matches!(a.kind, PointKind::LineEnd | PointKind::ReadingEnd)
        && b.ms < a.ms
        && i >= 2
        && points[i - 2].li == a.li
        && b.ms >= points[i - 2].ms;
    if tail {
        Link::OverlapOnly
    } else {
        Link::Compare
    }
}

// ---- 有效時間是負的、超出曲長 ----

fn check_stored_values(tt: &TrackTimes<'_>, out: &mut Vec<Diagnostic>) {
    let t = tt.track;
    for (_, line) in lyric_lines(t) {
        let mut values: Vec<(Ms, Option<Id>)> = Vec::new();
        values.extend(line.start.map(|m| (m, None)));
        values.extend(line.end.map(|m| (m, None)));
        values.extend(line.reading_end.map(|m| (m, None)));
        for w in &line.words {
            values.extend(w.start.iter().chain(w.end.iter()).map(|m| (*m, Some(w.id))));
            for r in &w.readings {
                values.extend(
                    r.segments
                        .iter()
                        .filter_map(|s| s.start)
                        .map(|m| (m, Some(w.id))),
                );
            }
        }
        if let Some(lr) = &line.reading_unaligned {
            values.extend(
                lr.segments
                    .iter()
                    .filter_map(|s| s.start)
                    .map(|m| (m, None)),
            );
        }
        // 超出曲長的：同一行只報一條（最早的那一個、這一行有幾個；diagnostics.md）
        let mut beyond: Option<(i64, Option<Id>, i64, u32)> = None;
        for (ms, word) in values {
            let e = tt.eff(ms);
            if e < 0 {
                out.push(
                    warn(
                        "time.effective_negative",
                        "effective time is negative",
                        loc(t.id, line.id, word),
                    )
                    .arg("time", e),
                );
            }
            if let Some(audio) = tt.ctx.audio_ms
                && e > audio
            {
                beyond = Some(match beyond {
                    Some((first, w, _, n)) if first <= e => (first, w, audio, n + 1),
                    Some((_, _, _, n)) => (e, word, audio, n + 1),
                    None => (e, word, audio, 1),
                });
            }
        }
        if let Some((e, word, audio, n)) = beyond {
            out.push(
                warn(
                    "time.beyond_duration",
                    "effective time is beyond the audio length",
                    loc(t.id, line.id, word),
                )
                .arg("time", e)
                .arg("duration", audio)
                .arg("count", n),
            );
        }
    }
}

/// 超出曲長的時間：（最早的那一個的有效時間, 有幾行）；沒有時 None。桌面歌詞寫進記錄檔用（lyrics-ui §5）。
#[must_use]
pub fn beyond_audio(doc: &Document, audio_ms: i64) -> Option<(i64, usize)> {
    use crate::diag::ArgValue;
    let ctx = TimeContext {
        cap_ms: TimeContext::DEFAULT_CAP_MS,
        duration_ms: Some(audio_ms),
        audio_ms: Some(audio_ms),
    };
    let times: Vec<i64> = check_times(doc, ctx)
        .iter()
        .filter(|d| d.code == "time.beyond_duration")
        .filter_map(|d| match d.args.get("time") {
            Some(ArgValue::Int(t)) => Some(*t),
            _ => None,
        })
        .collect();
    times.iter().min().map(|t| (*t, times.len()))
}

// ---- 文字的時間序列：non_monotonic、zero_gap、head_after_first_word ----

fn text_points(t: &Track) -> Vec<Point> {
    let mut points: Vec<Point> = Vec::new();
    for (li, line) in lyric_lines(t) {
        points.extend(line.start.map(|ms| Point {
            ms,
            li,
            kind: PointKind::Head,
            at_word: None,
            slot: Slot::Head,
        }));
        for (wi, w) in line.words.iter().enumerate() {
            points.extend(w.start.map(|ms| Point {
                ms,
                li,
                kind: PointKind::WordStart { first: wi == 0 },
                at_word: Some(w.id),
                slot: Slot::WordStart(wi),
            }));
        }
        points.extend(line.end.map(|ms| Point {
            ms,
            li,
            kind: PointKind::LineEnd,
            at_word: None,
            slot: Slot::LineEnd,
        }));
    }
    points
}

fn check_text_sequence(tt: &TrackTimes<'_>, out: &mut Vec<Diagnostic>) {
    compare_adjacent(tt, &text_points(tt.track), out);
}

/// 相鄰兩個時間的問題（點的索引指後面那一個）。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Adjacent {
    HeadAfterFirst,
    NonMonotonic,
    ZeroGap,
}

fn adjacent(tt: &TrackTimes<'_>, points: &[Point]) -> Vec<(usize, Adjacent)> {
    let mut out = Vec::new();
    for i in 1..points.len() {
        let (a, b) = (points[i - 1], points[i]);
        let how = link(tt, points, i);
        if how == Link::Restart {
            continue;
        }
        let head_then_first = a.kind == PointKind::Head
            && b.kind == PointKind::WordStart { first: true }
            && a.li == b.li;
        if b.ms < a.ms {
            if how == Link::OverlapOnly {
                // 同一處只報最具體的一條：track.overlap（§6.2）
            } else if head_then_first {
                // 同一處只報最具體的一條（§6.2）
                out.push((i, Adjacent::HeadAfterFirst));
            } else {
                out.push((i, Adjacent::NonMonotonic));
            }
        } else if b.ms == a.ms {
            let end_then_next_line =
                matches!(a.kind, PointKind::LineEnd | PointKind::ReadingEnd) && b.li != a.li;
            if !head_then_first && !end_then_next_line {
                out.push((i, Adjacent::ZeroGap));
            }
        }
    }
    out
}

fn compare_adjacent(tt: &TrackTimes<'_>, points: &[Point], out: &mut Vec<Diagnostic>) {
    let t = tt.track;
    for (i, what) in adjacent(tt, points) {
        let (a, b) = (points[i - 1], points[i]);
        let at = loc(t.id, t.lines[b.li].id, b.at_word);
        out.push(match what {
            Adjacent::HeadAfterFirst => warn(
                "line.head_after_first_word",
                "line head is later than its first unit",
                at,
            )
            .arg("head", tt.eff(a.ms))
            .arg("first", tt.eff(b.ms)),
            Adjacent::NonMonotonic => warn(
                "time.non_monotonic",
                "time is earlier than the previous one in its sequence",
                at,
            )
            .arg("time", tt.eff(b.ms))
            .arg("prev", tt.eff(a.ms)),
            Adjacent::ZeroGap => {
                warn("time.zero_gap", "two adjacent times are equal", at).arg("time", tt.eff(b.ms))
            }
        });
    }
}

// ---- 讀音的時間序列（每條軌一條，跨行連續） ----

fn reading_points(t: &Track) -> Vec<Point> {
    let mut points: Vec<Point> = Vec::new();
    for (li, line) in lyric_lines(t) {
        for (wi, w) in line.words.iter().enumerate() {
            for (ri, r) in w.readings.iter().enumerate() {
                for (si, s) in r.segments.iter().enumerate() {
                    points.extend(s.start.map(|ms| Point {
                        ms,
                        li,
                        kind: PointKind::Reading,
                        at_word: Some(w.id),
                        slot: Slot::Reading(wi, ri, si),
                    }));
                }
            }
        }
        if let Some(lr) = &line.reading_unaligned {
            for (si, s) in lr.segments.iter().enumerate() {
                points.extend(s.start.map(|ms| Point {
                    ms,
                    li,
                    kind: PointKind::Reading,
                    at_word: None,
                    slot: Slot::Unaligned(si),
                }));
            }
        }
        points.extend(line.reading_end.map(|ms| Point {
            ms,
            li,
            kind: PointKind::ReadingEnd,
            at_word: None,
            slot: Slot::ReadingEnd,
        }));
    }
    points
}

fn check_reading_sequence(tt: &TrackTimes<'_>, out: &mut Vec<Diagnostic>) {
    compare_adjacent(tt, &reading_points(tt.track), out);
}

// ---- 開始晚於明寫的結束 ----

fn check_start_after_end(tt: &TrackTimes<'_>, out: &mut Vec<Diagnostic>) {
    let t = tt.track;
    let report = |s: Ms, e: Ms, at: Location, out: &mut Vec<Diagnostic>| {
        if s > e {
            out.push(
                warn(
                    "time.start_after_end",
                    "start is later than its explicit end",
                    at,
                )
                .arg("start", tt.eff(s))
                .arg("end", tt.eff(e)),
            );
        }
    };
    for (_, line) in lyric_lines(t) {
        if let (Some(s), Some(e)) = (line.start, line.end) {
            report(s, e, loc(t.id, line.id, None), out);
        }
        for w in &line.words {
            if let (Some(s), Some(e)) = (w.start, w.end) {
                report(s, e, loc(t.id, line.id, Some(w.id)), out);
            }
        }
    }
}

// ---- 同一軌相鄰兩行重疊（資訊；同時開始的行不算） ----

fn check_overlap(tt: &TrackTimes<'_>, out: &mut Vec<Diagnostic>) {
    let t = tt.track;
    let lines: Vec<usize> = lyric_lines(t).map(|(li, _)| li).collect();
    for pair in lines.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if let (Some(end), Some(start)) = (tt.line_end(a), tt.line_start(b))
            && end > start
            && !same_start(tt, a, b)
        {
            out.push(
                Diagnostic::new(
                    Severity::Info,
                    "track.overlap",
                    "adjacent lines overlap in time",
                )
                .at(loc(t.id, t.lines[b].id, None))
                .arg("end", end)
                .arg("start", start),
            );
        }
    }
}

// ---- 讀音和親文字的時間（shared 的行）、字位叢集 ----

fn check_readings_vs_base(tt: &TrackTimes<'_>, out: &mut Vec<Diagnostic>) {
    let t = tt.track;
    for (li, line) in lyric_lines(t) {
        for (wi, w) in line.words.iter().enumerate() {
            for (ri, r) in w.readings.iter().enumerate() {
                let at = Location {
                    reading: u32::try_from(ri).ok(),
                    ..loc(t.id, line.id, Some(w.id))
                };
                let span = usize::try_from(r.span.max(1)).unwrap_or(1);
                let last_wi = (wi + span - 1).min(line.words.len().saturating_sub(1));
                if let Some(b) = r.base {
                    let first_ok = is_boundary(&w.text, b.from);
                    let last_ok = is_boundary(&line.words[last_wi].text, b.to);
                    if !first_ok || !last_ok {
                        out.push(warn(
                            "reading.mid_grapheme",
                            "reading range splits a grapheme cluster",
                            at.clone(),
                        ));
                    }
                }
                if line.reading_timing != ReadingTiming::Shared {
                    continue;
                }
                let base_time = tt.word_start(li, wi);
                let next = next_tag_after(tt, li, last_wi);
                for s in r.segments.iter().filter_map(|s| s.start) {
                    let e = tt.eff(s);
                    if let Some(bt) = base_time
                        && e < bt
                    {
                        out.push(
                            warn(
                                "reading.time_before_base",
                                "reading time is earlier than its base text",
                                at.clone(),
                            )
                            .arg("time", e)
                            .arg("base", bt),
                        );
                    }
                    if let Some(n) = next
                        && e > n
                    {
                        out.push(
                            warn(
                                "reading.after_next_tag",
                                "reading time is later than the next time tag after its base text",
                                at.clone(),
                            )
                            .arg("time", e)
                            .arg("next", n),
                        );
                    }
                }
            }
        }
    }
}

/// 這一行有沒有讀音超出親文字的範圍（時間共用主行的行；寫成 @Ruby 時會被夾住）：這個單位的那一條的代碼
/// （`reading.time_before_base`、`reading.after_next_tag`）；沒有時 None。打點時當下提示用（tap-flow §2.7、§7）。
#[must_use]
pub fn reading_out_of_range(doc: &Document, track: Id, line: Id, word: Id) -> Option<&'static str> {
    let t = doc.tracks.iter().find(|x| x.id == track)?;
    let ctx = TimeContext {
        cap_ms: TimeContext::DEFAULT_CAP_MS,
        duration_ms: None,
        audio_ms: None,
    };
    let mut out = Vec::new();
    check_readings_vs_base(&TrackTimes::new(doc, t, ctx), &mut out);
    out.iter()
        .filter(|d| {
            d.at.as_ref()
                .is_some_and(|at| at.line == Some(line) && at.word == Some(word))
        })
        .find_map(|d| match d.code.as_str() {
            "reading.time_before_base" => Some("reading.time_before_base"),
            "reading.after_next_tag" => Some("reading.after_next_tag"),
            _ => None,
        })
}

/// 範圍之後依文字順序第一個存下來的時間（§4.7）：單位的明寫結束、單位的開始或行尾。
/// 範圍在單位中間結束時，下一個存下來的時間仍從這個單位的明寫結束找起。
fn next_tag_after(tt: &TrackTimes<'_>, li: usize, last_wi: usize) -> Option<i64> {
    let line = &tt.track.lines[li];
    let mut candidates = line.words[last_wi].end.into_iter().collect::<Vec<Ms>>();
    for w in &line.words[last_wi + 1..] {
        candidates.extend(w.start);
        candidates.extend(w.end);
    }
    candidates.extend(line.end);
    candidates.first().map(|m| tt.eff(*m))
}

/// `idx`（純量值索引）是不是字位叢集的邊界。
fn is_boundary(text: &str, idx: u32) -> bool {
    let Ok(idx) = usize::try_from(idx) else {
        return false;
    };
    let mut pos = 0usize;
    if idx == 0 {
        return true;
    }
    for g in text.graphemes(true) {
        pos += g.chars().count();
        if pos == idx {
            return true;
        }
        if pos > idx {
            return false;
        }
    }
    false
}

// ---- 對不上單位的整行假名（提醒） ----

fn check_unaligned(track: &Track, out: &mut Vec<Diagnostic>) {
    for (_, line) in lyric_lines(track) {
        if line.reading_unaligned.is_some() {
            out.push(
                Diagnostic::new(
                    Severity::Reminder,
                    "reading.unaligned",
                    "line has an unaligned reading line",
                )
                .at(loc(track.id, line.id, None)),
            );
        }
    }
}
