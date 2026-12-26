//! 複製時間、特殊貼上（只貼時間；design/time-clipboard.md）。
//!
//! - **複製時間**：選取範圍（沒有範圍時：選在單位上＝那一個單位；選在行頭、行尾＝那一整行）裡每一行的行頭、行尾，
//!   每個單位的文字、開始、結束與讀音的逐字時間，記在這份文件的工作狀態（不進剪貼簿、不存檔）。另外照順序記下每一「站」
//!   （行頭、每個單位的開始、行尾；tap-flow §2.1）有沒有時間，給照順序貼用。沒有範圍、選在單位上時只算一站（
//!   畫面端直接寫、不開預覽）。
//! - **貼法**：
//!   - **照相同的字**：從目標選取的那一站起（選在單位上＝從那個單位，其他＝從那一行的第一個單位），往後取和複製時一樣多的行，
//!     最長共同子序列對位：對上的單位寫入複製來的時間（平移後）；複製時沒有的時間不寫。讀音的字也一樣時讀音的逐字時間一起寫。
//!     對上的是那一行的第一個（最後一個）單位、而且複製來的那一行有行頭（行尾）時，行頭（行尾）也跟著寫。
//!   - **照順序**：不看文字，複製來的第 n 站寫到目標的第 n 站（從選取的那一站起，跨行照列序；原樣行不算）。複製來沒有時間的站
//!     不寫；讀音的逐字時間不寫（PV-473）；目標的站不夠時寫到哪裡為止，剩下的算沒對上。
//! - **平移**：照原本的時間／平移到播放頭／對齊選取的字（目標選取的那一站原本的時間＝複製來對到它的那一站的時間；
//!   照相同的字時沒對上就退回複製來的第一個字）／每一行對齊目標行原本的行頭（每一行各自一個平移量；目標行沒有時間時
//!   照上一行的，第一行就沒有時擋下）。
//! - 平移後早於 0、或讓那一行的時間逆序（比前面的站早、比後面沒動的站晚）的站不寫，列為略過（time-clipboard §4.6；
//!   既有的標籤是刻意編的）；一個單位的開始、結束、讀音的逐字時間是一組，放不下就整組不寫。全部早於 0 時擋下。
//! - 複製來沒有、目標原本有的結束與讀音的逐字時間：還放得下就不動，放不下就跟著開始平移，最晚到下一站（[`carry_rest`]）。
//! - 一個都沒對上（照相同的字、沒有相同的字）與貼了也一樣分開回報（畫面端前者直接說明並提供照順序貼）。
//! - 會改你的時間標籤：先試算給你看，套用是一個復原步驟。

use super::Session;
use crate::edit::groups;
use crate::edit::history::{self, Step, StepLabel};
use crate::edit::selection::Station;
use crate::ir::{Document, Id, Line, LineKind, Ms, ReadingTiming, TrackRole};
use crate::time::offset_of;

type ClipReading = (String, Vec<(String, Option<Ms>)>);

#[derive(Clone, Debug, PartialEq, Eq)]
struct ClipUnit {
    text: String,
    start: Option<Ms>,
    end: Option<Ms>,
    readings: Vec<ClipReading>,
    /// 是那一行的第一個單位、而且那一行有行頭：行頭
    head: Option<Ms>,
    /// 是那一行的最後一個單位、而且那一行有行尾：行尾
    line_end: Option<Ms>,
}

/// 一站在一行裡的位置。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Spot {
    Head,
    Unit(usize),
    End,
}

/// 複製下來的一站：第幾行（複製來的行序）、它的時間。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ClipStation {
    line: usize,
    time: Option<Ms>,
}

/// 複製下來的時間（這份文件的工作狀態）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TimeClip {
    lines: Vec<Vec<ClipUnit>>,
    stations: Vec<ClipStation>,
    /// 只有一站（沒有範圍、選在單位上）
    single: bool,
    /// 多段選取複製來的：每一段在 `lines`、`stations` 裡的範圍（一段時是空的）
    segs: Vec<(std::ops::Range<usize>, std::ops::Range<usize>)>,
}

impl TimeClip {
    /// 有幾個單位。
    #[must_use]
    pub fn units(&self) -> usize {
        self.lines.iter().map(Vec::len).sum()
    }

    /// 有幾行（特殊貼上對話框的說明用）。
    #[must_use]
    pub fn lines(&self) -> usize {
        self.lines.len()
    }

    /// 有幾站（照順序貼用）。
    #[must_use]
    pub fn stations(&self) -> usize {
        self.stations.len()
    }

    /// 是不是只有一站（直接寫、不開預覽）。
    #[must_use]
    pub fn is_single(&self) -> bool {
        self.single
    }

    /// 複製來的有幾段。
    #[must_use]
    pub fn segments(&self) -> usize {
        self.segs.len().max(1)
    }

    /// 第 k 段自己的一份（行與站的編號從 0 起）。
    fn segment(&self, k: usize) -> TimeClip {
        let Some((lr, sr)) = self.segs.get(k).cloned() else {
            return self.clone();
        };
        TimeClip {
            lines: self.lines[lr.clone()].to_vec(),
            stations: self.stations[sr]
                .iter()
                .map(|s| ClipStation {
                    line: s.line - lr.start,
                    time: s.time,
                })
                .collect(),
            single: false,
            segs: Vec::new(),
        }
    }

    /// 複製來的開頭幾個字（一個都沒對上時的說明用）。
    #[must_use]
    pub fn head_text(&self, chars: usize) -> String {
        self.lines
            .iter()
            .flatten()
            .flat_map(|u| u.text.chars())
            .take(chars)
            .collect()
    }

    fn times(&self) -> impl Iterator<Item = i64> + '_ {
        self.lines
            .iter()
            .flatten()
            .flat_map(|u| {
                [u.start, u.end, u.head, u.line_end]
                    .into_iter()
                    .chain(u.readings.iter().flat_map(|r| r.1.iter().map(|s| s.1)))
                    .flatten()
                    .map(|m| i64::from(m.get()))
            })
            .chain(
                self.stations
                    .iter()
                    .filter_map(|s| s.time)
                    .map(|m| i64::from(m.get())),
            )
    }

    /// 對齊用的時間：第一個單位的開始，沒有時用那一行的行頭，再沒有用最早的時間。
    fn anchor(&self) -> Option<i64> {
        let first = self.lines.iter().flatten().next();
        first
            .and_then(|f| f.start.or(f.head))
            .map(|m| i64::from(m.get()))
            .or_else(|| self.times().min())
    }

    /// 複製來第 k 行的對齊點：行頭，沒有時第一個有時間的單位開始，再沒有時那一行最早的站。
    fn line_anchor(&self, k: usize) -> Option<i64> {
        if let Some(units) = self.lines.get(k) {
            if let Some(t) = units.first().and_then(|u| u.head) {
                return Some(i64::from(t.get()));
            }
            if let Some(t) = units.iter().find_map(|u| u.start) {
                return Some(i64::from(t.get()));
            }
        }
        self.stations
            .iter()
            .filter(|s| s.line == k)
            .find_map(|s| s.time)
            .map(|m| i64::from(m.get()))
    }
}

/// 貼法。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PasteHow {
    /// 照相同的字（最長共同子序列）
    #[default]
    SameText,
    /// 照順序：一站對一站，不看文字
    InOrder,
}

/// 平移的方式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteTimesMode {
    /// 照原本的時間
    Original,
    /// 平移到播放頭（有效時間的毫秒）
    Playhead(i64),
    /// 對齊選取的字（取代原本的「目標第一個字」）：目標選取的那一站原本的時間＝複製來對到它的那一站
    TargetStart,
    /// 每一行對齊目標行原本的行頭
    PerLine,
}

/// 目標的一行貼了什麼。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PastedLine {
    pub line: Id,
    pub text: String,
    /// 寫了時間的單位數（照順序時：站數）
    pub matched: usize,
    /// 對不上的單位（文字，照順序）；照順序時不列
    pub unmatched: Vec<String>,
    /// 這一行用的平移量
    pub delta: i64,
    /// 這一行沒有時間、照上一行的平移量（每一行對齊行頭）
    pub inherited: bool,
    /// 平移後早於 0 或會讓時間逆序、所以沒寫的站數
    pub skipped: usize,
    /// 複製來沒有、目標原本有的結束與讀音的逐字時間，因為放不下而跟著開始平移的有幾個
    pub carried: usize,
}

/// 試算的結果。
#[derive(Clone, Debug)]
pub struct PasteTimesPlan {
    pub revision: u64,
    pub how: PasteHow,
    /// 平移了多少（毫秒；每一行各自時是第一行的）
    pub delta: i64,
    /// 每一行各自平移時的最小、最大平移量（其他方式兩個都是 `delta`）
    pub delta_range: (i64, i64),
    pub items: Vec<PastedLine>,
    /// 複製來的單位（照順序時：站）裡沒對上的有幾個
    pub clip_unmatched: usize,
    doc: Document,
}

impl PasteTimesPlan {
    /// 寫了時間的單位（照順序時：站）一共幾個。
    #[must_use]
    pub fn matched(&self) -> usize {
        self.items.iter().map(|x| x.matched).sum()
    }

    /// 略過的站一共幾個。
    #[must_use]
    pub fn skipped(&self) -> usize {
        self.items.iter().map(|x| x.skipped).sum()
    }

    /// 沒有要貼、但跟著開始平移的時間一共幾個（預覽要寫出來）。
    #[must_use]
    pub fn carried(&self) -> usize {
        self.items.iter().map(|x| x.carried).sum()
    }
}

/// 一段貼完的中間結果（多段時一段一段接著貼在同一份副本上）。
struct Partial {
    doc: Document,
    items: Vec<PastedLine>,
    deltas: Vec<(i64, bool)>,
    unmatched: usize,
}

/// 做不了的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeClipRefusal {
    ReadOnly,
    NoSelection,
    /// 選到的地方沒有任何時間可以複製
    NoTimes,
    /// 還沒有複製時間
    Empty,
    /// 對齊選取的字／每一行對齊行頭：目標沒有可以對齊的時間
    NoTargetTime,
    /// 平移後全部小於 0、晚於歌曲長度（或超出範圍）
    Negative,
    /// 照相同的字：一個字都沒對上
    NoMatch,
    /// 複製來的段數和目標選的段數不同（只支援段數相同）
    SegmentMismatch,
    /// 貼了也一樣
    Unchanged,
    Stale,
}

fn ms(v: i64) -> Option<Ms> {
    u32::try_from(v).ok().and_then(Ms::new)
}

/// 平移後的值能不能寫：早於 0、晚於歌曲長度（`limit` 是標籤的值）的不寫。
fn fit(v: i64, limit: Option<i64>) -> Option<Ms> {
    ms(v).filter(|_| limit.is_none_or(|l| v <= l))
}

fn at(o: Option<Ms>) -> Option<i64> {
    o.map(|m| i64::from(m.get()))
}

/// 一行裡一站目前的時間。
fn spot_time(l: &Line, s: Spot) -> Option<Ms> {
    match s {
        Spot::Head => l.start,
        Spot::Unit(u) => l.words.get(u).and_then(|w| w.start),
        Spot::End => l.end,
    }
}

fn set_spot(l: &mut Line, s: Spot, v: Option<Ms>) {
    match s {
        Spot::Head => l.start = v,
        Spot::Unit(u) => {
            if let Some(w) = l.words.get_mut(u) {
                w.start = v;
            }
        }
        Spot::End => l.end = v,
    }
}

/// 一行的站序：行頭、每個單位的開始、行尾。
fn spots(l: &Line) -> impl Iterator<Item = Spot> + '_ {
    std::iter::once(Spot::Head)
        .chain((0..l.words.len()).map(Spot::Unit))
        .chain(std::iter::once(Spot::End))
}

/// 目標行目前的對齊點：行頭，沒有時第一個有時間的單位開始。
fn target_line_anchor(l: &Line) -> Option<i64> {
    at(l.start.or_else(|| l.words.iter().find_map(|w| w.start)))
}

/// 最長共同子序列的對位：（a 的索引, b 的索引），依序。
fn lcs(a: &[&str], b: &[&str]) -> Vec<(usize, usize)> {
    let (n, m) = (a.len(), b.len());
    let mut dp = vec![0u32; (n + 1) * (m + 1)];
    let at = |i: usize, j: usize| i * (m + 1) + j;
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[at(i, j)] = if a[i] == b[j] {
                dp[at(i + 1, j + 1)] + 1
            } else {
                dp[at(i + 1, j)].max(dp[at(i, j + 1)])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < n && j < m {
        if a[i] == b[j] {
            out.push((i, j));
            i += 1;
            j += 1;
        } else if dp[at(i + 1, j)] >= dp[at(i, j + 1)] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// 照相同的字貼時，這個單位除了開始還寫了哪些時間。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Extras {
    /// 自己的結束
    end: bool,
    /// 讀音的逐字時間
    readings: bool,
}

impl Extras {
    const ALL: Extras = Extras {
        end: true,
        readings: true,
    };
}

/// 一個單位這次寫上的時間裡最晚的一個：開始，加上 `wrote` 的那些（讀音行時間獨立的行不看讀音）。
fn latest(l: &Line, u: usize, wrote: Extras) -> Option<i64> {
    let w = l.words.get(u)?;
    let readings = wrote.readings && l.reading_timing != ReadingTiming::Independent;
    w.readings
        .iter()
        .filter(|_| readings)
        .flat_map(|r| &r.segments)
        .filter_map(|s| s.start)
        .chain(w.start)
        .chain(w.end.filter(|_| wrote.end))
        .map(|m| i64::from(m.get()))
        .max()
}

/// 貼了開始之後，複製來沒有、目標原本有的時間（自己的結束、讀音的逐字時間）：還放得下就不動；放不下（早於新的開始，
/// 或晚於下一站）就跟著開始平移同樣的量，最晚到下一站。`next`：這個單位後面第一個有時間的站。回傳移了幾個。
fn carry_rest(new: &mut Line, old: &Line, u: usize, wrote: Extras, next: Option<i64>) -> usize {
    let Some(start) = at(new.words[u].start) else {
        return 0;
    };
    let d = at(old.words[u].start).map_or(0, |o| start - o);
    let fits = |t: Ms| {
        let t = i64::from(t.get());
        t >= start && next.is_none_or(|n| t <= n)
    };
    let moved = |t: Ms| {
        let t = (i64::from(t.get()) + d).max(start);
        ms(next.map_or(t, |n| t.min(n)))
    };
    let own_line = new.reading_timing == ReadingTiming::Independent;
    let w = &mut new.words[u];
    let mut count = 0;
    if !wrote.end && w.end.is_some_and(|e| !fits(e)) {
        w.end = w.end.and_then(moved);
        count += 1;
    }
    if !wrote.readings && !own_line {
        for r in &mut w.readings {
            if r.segments.iter().filter_map(|s| s.start).any(|t| !fits(t)) {
                for s in &mut r.segments {
                    count += usize::from(s.start.is_some());
                    s.start = s.start.and_then(moved);
                }
            }
        }
    }
    count
}

/// 貼完一行之後的收尾。回傳（放回了幾站, 跟著開始平移的有幾個）。
///
/// 1. 寫了的站裡，平移後讓那一行的時間逆序的放回原本的值：比前面的站（寫好之後的）早，或比後面沒寫的站晚。`whole` 是連
///    自己的結束、讀音的逐字時間也一起寫的單位（照相同的字貼）：開始、結束、讀音是一組，任何一個放不下就整組放回，不會只放回
///    開始、留下貼上的結束。放回一站之後，前面寫好的站可能變成比它晚，所以重看到沒有逆序為止。
/// 2. 留下來的單位，複製來沒有而目標原本有的結束、讀音的逐字時間照 [`carry_rest`]。
fn settle_line(
    new: &mut Line,
    old: &Line,
    written: &[Spot],
    whole: &[(usize, Extras)],
) -> (usize, usize) {
    let order: Vec<Spot> = spots(old).collect();
    let n = old.words.len();
    let unit = |s: Spot| match s {
        Spot::Unit(u) => Some(u),
        _ => None,
    };
    // 站在 `order` 的位置：行頭、每個單位、行尾
    let place = |s: Spot| match s {
        Spot::Head => 0,
        Spot::Unit(u) => u + 1,
        Spot::End => n + 1,
    };
    let mut live = vec![false; order.len()];
    let mut extras = vec![Extras::default(); n];
    for &s in written {
        live[place(s)] = true;
    }
    for &(u, e) in whole {
        live[place(Spot::Unit(u))] = true;
        extras[u] = e;
    }
    let mut reverted = 0;
    loop {
        // 每一站的後面：沒寫的站裡最早的一個
        let mut next = vec![None; order.len()];
        let mut low: Option<i64> = None;
        for i in (0..order.len()).rev() {
            next[i] = low;
            if !live[i]
                && let Some(t) = at(spot_time(new, order[i]))
            {
                low = Some(low.map_or(t, |x: i64| x.min(t)));
            }
        }
        // 前面：每一站的時間，沒寫的單位連它自己的結束與讀音的逐字時間
        let mut high: Option<i64> = None;
        let mut bad = None;
        for (i, &s) in order.iter().enumerate() {
            let t = at(spot_time(new, s));
            if live[i] {
                let top = unit(s).map_or(t, |u| latest(new, u, extras[u]));
                let early = t.zip(high).is_some_and(|(t, h)| t < h);
                let late = top.zip(next[i]).is_some_and(|(t, n)| t > n);
                if early || late {
                    bad = Some(i);
                    break;
                }
            }
            high = high.max(match unit(s) {
                Some(u) if !live[i] => latest(new, u, Extras::ALL),
                _ => t,
            });
        }
        let Some(i) = bad else {
            break;
        };
        set_spot(new, order[i], spot_time(old, order[i]));
        if let Some(u) = unit(order[i]) {
            new.words[u].end = old.words[u].end;
            new.words[u].readings.clone_from(&old.words[u].readings);
        }
        live[i] = false;
        reverted += 1;
    }
    let (mut next, mut carried) = (at(new.end), 0);
    for u in (0..n).rev() {
        if live[u + 1] {
            carried += carry_rest(new, old, u, extras[u], next);
        }
        next = at(new.words[u].start).or(next);
    }
    (reverted, carried)
}

impl Session {
    /// 複製時間：回傳記下了幾個單位。
    pub fn copy_times(&mut self) -> Result<usize, TimeClipRefusal> {
        let (tid, lid) = self.selection.line.ok_or(TimeClipRefusal::NoSelection)?;
        let mut single = false;
        let multi = self.segment_spans();
        let (track, spans) = match (&multi, self.range_lines()) {
            (Some((t, segs)), _) => (*t, segs.iter().flatten().copied().collect()),
            (None, Some(r)) => r,
            (None, None) => {
                let (ti, li) = self.locate(tid, lid).ok_or(TimeClipRefusal::NoSelection)?;
                let n = self.doc.tracks[ti].lines[li].words.len();
                let span = match self.selection.station {
                    Station::Unit(i) if i < n => {
                        single = true;
                        Some((i, i))
                    }
                    _ if n > 0 => Some((0, n - 1)),
                    _ => None,
                };
                (tid, vec![(lid, span)])
            }
        };
        let ti = self
            .doc
            .tracks
            .iter()
            .position(|t| t.id == track)
            .ok_or(TimeClipRefusal::NoSelection)?;
        let mut clip = TimeClip {
            single,
            ..TimeClip::default()
        };
        // 多段：每一段有幾行（照 spans 的順序切）
        let mut cuts: Vec<usize> = multi
            .as_ref()
            .map(|(_, segs)| segs.iter().map(Vec::len).collect())
            .unwrap_or_default();
        cuts.reverse();
        let mut seg_left = cuts.pop();
        let (mut seg_lines, mut seg_stations) = (0usize, 0usize);
        let spans: Vec<(Id, Option<(usize, usize)>)> = spans;
        let total = spans.len();
        for (seen, (id, span)) in spans.into_iter().enumerate() {
            let Some(l) = self.doc.tracks[ti].lines.iter().find(|l| l.id == id) else {
                continue;
            };
            let Some((lo, hi)) = span else {
                continue;
            };
            let n = l.words.len();
            let k = clip.lines.len();
            // 站：範圍從第一個單位起才有行頭、到最後一個單位才有行尾；只有一站時只記那個單位的開始
            if lo == 0 && !single {
                clip.stations.push(ClipStation {
                    line: k,
                    time: l.start,
                });
            }
            for u in lo..=hi.min(n.saturating_sub(1)) {
                clip.stations.push(ClipStation {
                    line: k,
                    time: l.words[u].start,
                });
            }
            if hi + 1 == n && !single {
                clip.stations.push(ClipStation {
                    line: k,
                    time: l.end,
                });
            }
            let units = (lo..=hi)
                .filter_map(|k| l.words.get(k).map(|w| (k, w)))
                .map(|(k, w)| ClipUnit {
                    text: w.text.clone(),
                    start: w.start,
                    end: w.end,
                    readings: w
                        .readings
                        .iter()
                        .map(|r| {
                            (
                                r.text.clone(),
                                r.segments
                                    .iter()
                                    .map(|s| (s.text.clone(), s.start))
                                    .collect(),
                            )
                        })
                        .collect(),
                    head: if k == 0 { l.start } else { None },
                    line_end: if k + 1 == n { l.end } else { None },
                })
                .collect();
            clip.lines.push(units);
            if let Some(left) = seg_left.as_mut() {
                *left -= 1;
                if *left == 0 || seen + 1 == total {
                    clip.segs.push((
                        seg_lines..clip.lines.len(),
                        seg_stations..clip.stations.len(),
                    ));
                    seg_lines = clip.lines.len();
                    seg_stations = clip.stations.len();
                    seg_left = cuts.pop();
                }
            }
        }
        if clip.times().next().is_none() {
            return Err(TimeClipRefusal::NoTimes);
        }
        let n = clip.units();
        self.time_clip = Some(clip);
        Ok(n)
    }

    /// 有沒有複製下來的時間（特殊貼上可不可以用）；有的話是幾個單位。
    #[must_use]
    pub fn time_clip_units(&self) -> Option<usize> {
        self.time_clip.as_ref().map(TimeClip::units)
    }

    /// 複製下來的時間（畫面端看它是不是只有一站、開頭幾個字）。
    #[must_use]
    pub fn time_clip(&self) -> Option<&TimeClip> {
        self.time_clip.as_ref()
    }

    /// 音檔的長度（毫秒；沒有音檔時 None）：特殊貼上時晚於它的站不寫（time-clipboard §4）。畫面在試算之前給。
    pub fn set_audio_length(&mut self, ms: Option<i64>) {
        self.audio_length = ms.filter(|v| *v > 0);
    }

    /// 歌曲長度換成標籤的值（扣掉全曲偏移）。
    fn paste_limit(&self) -> Option<i64> {
        self.audio_length
            .map(|v| v - crate::time::offset_of(&self.doc))
    }

    /// 試算特殊貼上（只貼時間），照相同的字。
    pub fn paste_times_plan(
        &mut self,
        mode: PasteTimesMode,
    ) -> Result<PasteTimesPlan, TimeClipRefusal> {
        self.paste_times_plan_how(PasteHow::SameText, mode)
    }

    /// 試算特殊貼上（只貼時間）：選貼法與平移方式。
    pub fn paste_times_plan_how(
        &mut self,
        how: PasteHow,
        mode: PasteTimesMode,
    ) -> Result<PasteTimesPlan, TimeClipRefusal> {
        self.paste_times_pending = None;
        if self.read_only().is_some() {
            return Err(TimeClipRefusal::ReadOnly);
        }
        let clip = self.time_clip.clone().ok_or(TimeClipRefusal::Empty)?;
        let (tid, lid) = self.selection.line.ok_or(TimeClipRefusal::NoSelection)?;
        let (ti, li) = self.locate(tid, lid).ok_or(TimeClipRefusal::NoSelection)?;
        let part = if clip.segments() > 1 || self.segment_count() > 1 {
            self.plan_segments(&clip, how, mode)?
        } else {
            let st = self.selection.station;
            self.plan_one(&self.doc, &clip, how, (ti, li, st), mode)?
        };
        let plan = self.finish(how, ti, part)?;
        self.paste_times_pending = Some(plan.clone());
        Ok(plan)
    }

    /// `at`：（軌索引, 目標起點的行索引, 起點那一站）。
    fn plan_one(
        &self,
        base: &Document,
        clip: &TimeClip,
        how: PasteHow,
        at: (usize, usize, Station),
        mode: PasteTimesMode,
    ) -> Result<Partial, TimeClipRefusal> {
        let (ti, li, from) = at;
        match how {
            PasteHow::SameText => self.plan_same_text(base, clip, ti, li, from, mode),
            PasteHow::InOrder => self.plan_in_order(base, clip, ti, li, from, mode),
        }
    }

    /// 多段：段數相同時第 i 段貼到第 i 段，每段各自平移、照順序接著貼在同一份副本上。
    fn plan_segments(
        &self,
        clip: &TimeClip,
        how: PasteHow,
        mode: PasteTimesMode,
    ) -> Result<Partial, TimeClipRefusal> {
        let (track, segs) = match self.segment_spans() {
            Some(x) => x,
            None => {
                let (t, l) = self.selection.line.ok_or(TimeClipRefusal::NoSelection)?;
                let one = self
                    .lines_of(&self.selection)
                    .map_or_else(|| vec![(l, None)], |x| x.1);
                (t, vec![one])
            }
        };
        if segs.len() != clip.segments() {
            return Err(TimeClipRefusal::SegmentMismatch);
        }
        let ti = self
            .doc
            .tracks
            .iter()
            .position(|t| t.id == track)
            .ok_or(TimeClipRefusal::NoSelection)?;
        let mut base = self.doc.clone();
        let (mut items, mut deltas, mut unmatched) = (Vec::new(), Vec::new(), 0);
        let mut any = false;
        let mut last_err = TimeClipRefusal::NoMatch;
        for (k, seg) in segs.iter().enumerate() {
            let Some(&(lid, span)) = seg.first() else {
                continue;
            };
            let Some(li) = base.tracks[ti].lines.iter().position(|l| l.id == lid) else {
                continue;
            };
            let from = match span {
                Some((lo, _)) if lo > 0 => Station::Unit(lo),
                _ => Station::Head,
            };
            match self.plan_one(&base, &clip.segment(k), how, (ti, li, from), mode) {
                Ok(p) => {
                    any = true;
                    base = p.doc;
                    items.extend(p.items);
                    deltas.extend(p.deltas);
                    unmatched += p.unmatched;
                }
                // 這一段沒有相同的字：其他段照貼，這一段的單位都算沒對上
                Err(TimeClipRefusal::NoMatch) => unmatched += clip.segment(k).units(),
                Err(e) => last_err = e,
            }
        }
        if !any {
            return Err(last_err);
        }
        Ok(Partial {
            doc: base,
            items,
            deltas,
            unmatched,
        })
    }

    /// 平移量：每一行各自（`per`）時照目標第 k 行；其他方式整段一個。回傳（每一行的平移量, 這一行是不是照上一行）。
    fn deltas(
        &self,
        base: &Document,
        clip: &TimeClip,
        ti: usize,
        taken: &[usize],
        mode: PasteTimesMode,
        align: impl FnOnce() -> Result<i64, TimeClipRefusal>,
    ) -> Result<Vec<(i64, bool)>, TimeClipRefusal> {
        let lines = &base.tracks[ti].lines;
        let one = |d: i64| Ok(vec![(d, false); taken.len().max(1)]);
        match mode {
            PasteTimesMode::Original => one(0),
            PasteTimesMode::Playhead(eff) => {
                let anchor = clip.anchor().ok_or(TimeClipRefusal::NoTimes)?;
                one(eff - offset_of(&self.doc) - anchor)
            }
            PasteTimesMode::TargetStart => one(align()?),
            PasteTimesMode::PerLine => {
                let mut out = Vec::with_capacity(taken.len());
                let mut last: Option<i64> = None;
                for (k, &x) in taken.iter().enumerate() {
                    let own = target_line_anchor(&lines[x])
                        .zip(clip.line_anchor(k))
                        .map(|(t, c)| t - c);
                    match (own, last) {
                        (Some(d), _) => {
                            out.push((d, false));
                            last = Some(d);
                        }
                        (None, Some(d)) => out.push((d, true)),
                        (None, None) => return Err(TimeClipRefusal::NoTargetTime),
                    }
                }
                Ok(out)
            }
        }
    }

    /// 目標：從選取的那一行起往後取 `n` 行（原樣行不算）。
    fn target_lines(base: &Document, ti: usize, li: usize, n: usize) -> Vec<usize> {
        let lines = &base.tracks[ti].lines;
        (li..lines.len())
            .filter(|&x| lines[x].kind == LineKind::Lyric)
            .take(n)
            .collect()
    }

    fn plan_same_text(
        &self,
        base: &Document,
        clip: &TimeClip,
        ti: usize,
        li: usize,
        station: Station,
        mode: PasteTimesMode,
    ) -> Result<Partial, TimeClipRefusal> {
        let from = match station {
            Station::Unit(i) => i,
            _ => 0,
        };
        let lines = &base.tracks[ti].lines;
        let taken = Self::target_lines(base, ti, li, clip.lines.len());
        let window: Vec<(usize, usize)> = taken
            .iter()
            .flat_map(|&x| {
                let lo = if x == li { from } else { 0 };
                (lo..lines[x].words.len()).map(move |u| (x, u))
            })
            .collect();
        let src: Vec<(usize, &ClipUnit)> = clip
            .lines
            .iter()
            .enumerate()
            .flat_map(|(k, l)| l.iter().map(move |u| (k, u)))
            .collect();
        let a: Vec<&str> = src.iter().map(|u| u.1.text.as_str()).collect();
        let b: Vec<&str> = window
            .iter()
            .map(|&(x, u)| lines[x].words[u].text.as_str())
            .collect();
        let pairs = lcs(&a, &b);
        if pairs.is_empty() {
            return Err(TimeClipRefusal::NoMatch);
        }
        // 對齊選取的字：目標的第一個字＝複製來對到它的那一個（沒對上時複製來的第一個字）
        let align = || {
            let &(x, u) = window.first().ok_or(TimeClipRefusal::NoTargetTime)?;
            let l = &lines[x];
            let t = at(l.words[u].start.or(if u == 0 { l.start } else { None }))
                .ok_or(TimeClipRefusal::NoTargetTime)?;
            let c = pairs
                .iter()
                .find(|p| p.1 == 0)
                .and_then(|p| at(src[p.0].1.start.or(src[p.0].1.head)))
                .or_else(|| clip.anchor())
                .ok_or(TimeClipRefusal::NoTimes)?;
            Ok(t - c)
        };
        let deltas = self.deltas(base, clip, ti, &taken, mode, align)?;
        // 目標第 x 行用哪一個平移量：照它在 taken 的位置
        let delta_of = |x: usize| -> (i64, bool) {
            taken
                .iter()
                .position(|&t| t == x)
                .and_then(|k| deltas.get(k).copied())
                .unwrap_or(deltas[0])
        };
        let mut doc = base.clone();
        let mut matched = vec![false; window.len()];
        let mut written: Vec<Vec<Spot>> = vec![Vec::new(); lines.len()];
        // 連自己的結束、讀音的逐字時間也寫了的單位
        let mut whole: Vec<Vec<(usize, Extras)>> = vec![Vec::new(); lines.len()];
        let mut neg = vec![0usize; lines.len()];
        let mut any_ok = false;
        let mut any_neg = false;
        let limit = self.paste_limit();
        for &(si, wi) in &pairs {
            matched[wi] = true;
            let cu = src[si].1;
            let (x, u) = window[wi];
            let d = delta_of(x).0;
            // 平移後的值：複製來沒有時 `Ok(None)`，放不下（早於 0、晚於歌曲長度）時 `Err`
            let sh = |v: Option<Ms>| match v {
                Some(v) => fit(i64::from(v.get()) + d, limit).map(Some).ok_or(()),
                None => Ok(None),
            };
            let line = &mut doc.tracks[ti].lines[x];
            let n = line.words.len();
            let w = &mut line.words[u];
            // 讀音的字也一樣（份數、每一份的文字）：讀音的逐字時間一起寫
            let same = w.readings.len() == cu.readings.len()
                && w.readings
                    .iter()
                    .zip(&cu.readings)
                    .all(|(r, c)| r.text == c.0);
            let segments: Result<Vec<Option<Vec<crate::ir::Segment>>>, ()> = cu
                .readings
                .iter()
                .filter(|_| same)
                .map(|c| {
                    if c.1.iter().all(|s| s.1.is_none()) {
                        return Ok(None);
                    }
                    c.1.iter()
                        .map(|(t, s)| {
                            Ok(crate::ir::Segment {
                                text: t.clone(),
                                start: sh(*s)?,
                            })
                        })
                        .collect::<Result<Vec<_>, ()>>()
                        .map(Some)
                })
                .collect();
            // 開始、結束、讀音是一組：任何一個放不下就整組不寫
            if let (Ok(start), Ok(end), Ok(segments)) = (sh(cu.start), sh(cu.end), segments) {
                let mut wrote = Extras::default();
                if start.is_some() {
                    w.start = start;
                    written[x].push(Spot::Unit(u));
                }
                if end.is_some() {
                    w.end = end;
                    wrote.end = true;
                }
                for (r, segs) in w.readings.iter_mut().zip(segments) {
                    if let Some(segs) = segs {
                        r.segments = segs;
                        wrote.readings = true;
                    }
                }
                if wrote != Extras::default() {
                    whole[x].push((u, wrote));
                }
                any_ok |= start.is_some() || wrote != Extras::default();
            } else {
                any_neg = true;
                neg[x] += 1;
            }
            let mut edge = |v: Option<Ms>, spot: Spot| match sh(v) {
                Ok(Some(t)) => {
                    set_spot(line, spot, Some(t));
                    written[x].push(spot);
                    any_ok = true;
                }
                Ok(None) => {}
                Err(()) => {
                    any_neg = true;
                    neg[x] += 1;
                }
            };
            if u == 0 {
                edge(cu.head, Spot::Head);
            }
            if u + 1 == n {
                edge(cu.line_end, Spot::End);
            }
        }
        if any_neg && !any_ok {
            return Err(TimeClipRefusal::Negative);
        }
        let mut items = Vec::new();
        for &x in &taken {
            let old = &base.tracks[ti].lines[x];
            let (reverted, carried) =
                settle_line(&mut doc.tracks[ti].lines[x], old, &written[x], &whole[x]);
            let skipped = reverted + neg[x];
            let mine: Vec<usize> = (0..window.len()).filter(|&k| window[k].0 == x).collect();
            let (delta, inherited) = delta_of(x);
            items.push(PastedLine {
                line: old.id,
                text: old.words.iter().map(|w| w.text.as_str()).collect(),
                matched: mine.iter().filter(|&&k| matched[k]).count(),
                unmatched: mine
                    .iter()
                    .filter(|&&k| !matched[k])
                    .map(|&k| old.words[window[k].1].text.clone())
                    .collect(),
                delta,
                inherited,
                skipped,
                carried,
            });
        }
        Ok(Partial {
            doc,
            items,
            deltas,
            unmatched: src.len() - pairs.len(),
        })
    }

    fn plan_in_order(
        &self,
        base: &Document,
        clip: &TimeClip,
        ti: usize,
        li: usize,
        station: Station,
        mode: PasteTimesMode,
    ) -> Result<Partial, TimeClipRefusal> {
        let lines = &base.tracks[ti].lines;
        // 目標的站：從選取的那一站起，跨行照列序（原樣行不算）
        let first = match station {
            Station::Unit(i) => Spot::Unit(i),
            Station::End => Spot::End,
            _ => Spot::Head,
        };
        let mut targets: Vec<(usize, Spot)> = Vec::new();
        for x in (li..lines.len()).filter(|&x| lines[x].kind == LineKind::Lyric) {
            let all: Vec<Spot> = spots(&lines[x]).collect();
            let skip = if x == li {
                all.iter().position(|&s| s == first).unwrap_or(0)
            } else {
                0
            };
            targets.extend(all[skip..].iter().map(|&s| (x, s)));
            if targets.len() >= clip.stations.len() {
                break;
            }
        }
        targets.truncate(clip.stations.len());
        if targets.is_empty() {
            return Err(TimeClipRefusal::NoSelection);
        }
        let mut taken: Vec<usize> = Vec::new();
        for &(x, _) in &targets {
            if taken.last() != Some(&x) {
                taken.push(x);
            }
        }
        // 對齊選取的字：目標的第一站原本的時間＝複製來的第一站（第一站沒有時間時往後找第一個兩邊都有時間的）
        let align = || {
            clip.stations
                .iter()
                .zip(&targets)
                .find_map(|(c, &(x, s))| Some(at(spot_time(&lines[x], s))? - at(c.time)?))
                .ok_or(TimeClipRefusal::NoTargetTime)
        };
        let deltas = self.deltas(base, clip, ti, &taken, mode, align)?;
        let delta_of = |x: usize| -> (i64, bool) {
            taken
                .iter()
                .position(|&t| t == x)
                .and_then(|k| deltas.get(k).copied())
                .unwrap_or(deltas[0])
        };
        let mut doc = base.clone();
        let mut written: Vec<Vec<Spot>> = vec![Vec::new(); lines.len()];
        let mut neg = vec![0usize; lines.len()];
        let (mut any_ok, mut any_neg) = (false, false);
        for (c, &(x, s)) in clip.stations.iter().zip(&targets) {
            let Some(v) = c.time else {
                continue;
            };
            match fit(i64::from(v.get()) + delta_of(x).0, self.paste_limit()) {
                Some(t) => {
                    set_spot(&mut doc.tracks[ti].lines[x], s, Some(t));
                    written[x].push(s);
                    any_ok = true;
                }
                None => {
                    any_neg = true;
                    neg[x] += 1;
                }
            }
        }
        if any_neg && !any_ok {
            return Err(TimeClipRefusal::Negative);
        }
        let mut items = Vec::new();
        for &x in &taken {
            let old = &base.tracks[ti].lines[x];
            let (reverted, carried) =
                settle_line(&mut doc.tracks[ti].lines[x], old, &written[x], &[]);
            let skipped = reverted + neg[x];
            let (delta, inherited) = delta_of(x);
            items.push(PastedLine {
                line: old.id,
                text: old.words.iter().map(|w| w.text.as_str()).collect(),
                matched: written[x].len() - reverted,
                unmatched: Vec::new(),
                delta,
                inherited,
                skipped,
                carried,
            });
        }
        Ok(Partial {
            doc,
            items,
            deltas,
            unmatched: clip.stations.len() - targets.len(),
        })
    }

    fn finish(
        &self,
        how: PasteHow,
        ti: usize,
        part: Partial,
    ) -> Result<PasteTimesPlan, TimeClipRefusal> {
        let Partial {
            mut doc,
            items,
            deltas,
            unmatched: clip_unmatched,
        } = part;
        if doc.tracks[ti].role != TrackRole::Main {
            groups::sort_by_groups(&mut doc);
        }
        if doc == self.doc {
            return Err(TimeClipRefusal::Unchanged);
        }
        let own: Vec<i64> = deltas.iter().map(|d| d.0).collect();
        let lo = own.iter().copied().min().unwrap_or(0);
        let hi = own.iter().copied().max().unwrap_or(0);
        Ok(PasteTimesPlan {
            revision: self.revision,
            how,
            delta: own.first().copied().unwrap_or(0),
            delta_range: (lo, hi),
            items,
            clip_unmatched,
            doc,
        })
    }

    /// 套用最近一次的特殊貼上試算；一個復原步驟。
    pub fn paste_times_commit(
        &mut self,
        revision: u64,
    ) -> Result<super::ChangeSet, TimeClipRefusal> {
        let plan = self
            .paste_times_pending
            .take()
            .ok_or(TimeClipRefusal::Stale)?;
        if plan.revision != revision || self.revision != revision {
            return Err(TimeClipRefusal::Stale);
        }
        let patches = history::diff(&self.doc, &plan.doc);
        let lines: Vec<Id> = patches
            .iter()
            .flat_map(|p| p.lines.iter().map(|x| x.0))
            .collect();
        let count = plan.matched();
        self.doc = plan.doc;
        let sel = self.selection;
        self.history.push(Step {
            label: StepLabel {
                kind: "paste_times",
                at: None,
                value: None,
                count,
            },
            patches,
            meta: None,
            singers: None,
            tracks: None,
            settings: None,
            stakes: None,
            source: None,
            before: sel,
            after: sel,
        });
        self.revision += 1;
        self.rebuild_rows();
        Ok(self.change_set(lines, true))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::edit::open::{OpenRequest, open_lyrics};
    use crate::edit::selection::Selection;
    use crate::plugins::host::{Host, NoCalls};
    use crate::settings::Settings;

    // A 段（第 1、2 行）與幾乎相同的 B 段（第 3、4 行；第 4 行多一個「か」）：B 的時間是草稿
    const TEXT: &str = "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n\
                        [00:03.00]<00:03.00>う<00:03.50>え<00:04.00>\n\
                        [00:10.00]<00:10.00>あ<00:10.10>い<00:10.20>\n\
                        [00:12.00]<00:12.00>う<00:12.10>か<00:12.20>え<00:12.30>\n";

    fn session() -> Session {
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let opened = open_lyrics(
            &host,
            &Settings::default(),
            &OpenRequest {
                bytes: TEXT.as_bytes().to_vec(),
                ext: "lrc".into(),
                ..OpenRequest::default()
            },
        )
        .unwrap();
        Session::from_opened(opened, TEXT.as_bytes().to_vec())
    }

    fn ids(s: &Session) -> (Id, Vec<Id>) {
        let t = s.doc.main_track().unwrap();
        (t.id, t.lines.iter().map(|l| l.id).collect())
    }

    fn starts(s: &Session, li: usize) -> Vec<Option<u32>> {
        s.doc.main_track().unwrap().lines[li]
            .words
            .iter()
            .map(|w| w.start.map(Ms::get))
            .collect()
    }

    /// 選 A 段（第 1 行行頭到第 2 行行尾）複製時間。
    fn copy_a(s: &mut Session) {
        let (t, l) = ids(s);
        s.select(Selection::at(t, l[1], Station::End));
        s.selection.anchor = Some((l[0], Station::Head));
        assert_eq!(s.copy_times().unwrap(), 4);
    }

    #[test]
    fn paste_to_the_target_start_matches_the_same_text_and_lists_the_rest() {
        let mut s = session();
        copy_a(&mut s);
        let (t, l) = ids(&s);
        s.select(Selection::at(t, l[2], Station::Unit(0)));
        let plan = s.paste_times_plan(PasteTimesMode::TargetStart).unwrap();
        assert_eq!(plan.delta, 9_000);
        assert_eq!(plan.matched(), 4);
        assert_eq!(plan.items[1].unmatched, ["か"]);
        s.paste_times_commit(plan.revision).unwrap();
        assert_eq!(starts(&s, 2), [Some(10_000), Some(10_500)]);
        // 「か」對不上：原本的時間不動
        assert_eq!(starts(&s, 3), [Some(12_000), Some(12_100), Some(12_500)]);
        assert_eq!(
            s.doc.main_track().unwrap().lines[3].start.map(Ms::get),
            Some(12_000)
        );
        // A 段不動；一步復原
        assert_eq!(starts(&s, 0), [Some(1_000), Some(1_500)]);
        s.undo().unwrap();
        assert_eq!(starts(&s, 2), [Some(10_000), Some(10_100)]);
    }

    #[test]
    fn paste_to_the_playhead_and_as_is() {
        let mut s = session();
        copy_a(&mut s);
        let (t, l) = ids(&s);
        s.select(Selection::at(t, l[2], Station::Head));
        let plan = s
            .paste_times_plan(PasteTimesMode::Playhead(20_000))
            .unwrap();
        assert_eq!(plan.delta, 19_000);
        s.paste_times_commit(plan.revision).unwrap();
        assert_eq!(starts(&s, 2), [Some(20_000), Some(20_500)]);
        // 照原本的時間：B 段寫成 A 的時間
        let plan = s.paste_times_plan(PasteTimesMode::Original).unwrap();
        assert_eq!(plan.delta, 0);
        s.paste_times_commit(plan.revision).unwrap();
        assert_eq!(starts(&s, 2), [Some(1_000), Some(1_500)]);
        // 再貼一次：一樣
        assert_eq!(
            s.paste_times_plan(PasteTimesMode::Original).unwrap_err(),
            TimeClipRefusal::Unchanged
        );
    }

    fn unit(s: &Session, li: usize, u: usize) -> (Option<u32>, Option<u32>) {
        let w = &s.doc.main_track().unwrap().lines[li].words[u];
        (w.start.map(Ms::get), w.end.map(Ms::get))
    }

    #[test]
    fn a_unit_that_does_not_fit_goes_back_with_its_end_and_reading() {
        let mut s = session();
        // 複製來的「あ」有自己的結束與讀音的逐字時間；目標的「い」換成對不上的字
        let lines = &mut s.doc.tracks[0].lines;
        let reading = |a: u32, b: u32| {
            let segments = [a, b]
                .iter()
                .map(|&t| crate::ir::Segment {
                    text: "ア".into(),
                    start: Ms::new(t),
                })
                .collect();
            vec![crate::ir::Reading {
                text: "アア".into(),
                base: None,
                span: 1,
                segments,
            }]
        };
        lines[0].words[0].end = Ms::new(1_400);
        lines[0].words[0].readings = reading(1_000, 1_200);
        lines[2].words[0].end = Ms::new(10_050);
        lines[2].words[0].readings = reading(10_000, 10_020);
        lines[2].words[1].text = "お".into();
        copy_a(&mut s);
        let (t, l) = ids(&s);
        s.select(Selection::at(t, l[2], Station::Unit(0)));
        // 開始是同一個值、放得下，結束 10.40 比「お」10.10 晚：整個單位都不貼
        let plan = s.paste_times_plan(PasteTimesMode::TargetStart).unwrap();
        assert_eq!((plan.delta, plan.items[0].skipped), (9_000, 1));
        s.paste_times_commit(plan.revision).unwrap();
        assert_eq!(unit(&s, 2, 0), (Some(10_000), Some(10_050)));
        assert_eq!(unit(&s, 2, 1), (Some(10_100), None));
        let kept: Vec<Option<u32>> = s.doc.tracks[0].lines[2].words[0].readings[0]
            .segments
            .iter()
            .map(|g| g.start.map(Ms::get))
            .collect();
        assert_eq!(kept, [Some(10_000), Some(10_020)]);
        // 對得上的那一行照貼
        assert_eq!(starts(&s, 3), [Some(12_000), Some(12_100), Some(12_500)]);
    }

    #[test]
    fn putting_one_back_also_puts_back_what_it_would_cross() {
        let mut s = session();
        s.doc.tracks[0].lines[3].words[2].text = "お".into();
        s.doc.tracks[0].lines[3].words[1].text = "え".into();
        // 目標第 4 行：う 12.00、え 12.10、お 12.20；複製來 う 3.00、え 3.50
        copy_a(&mut s);
        let (t, l) = ids(&s);
        s.select(Selection::at(t, l[2], Station::Unit(0)));
        // う 寫成 12.15（比 お 早、放得下），え 是 12.65（比 お 晚、放回 12.10）；う 不可以留在 え 後面
        let plan = s
            .paste_times_plan(PasteTimesMode::Playhead(10_150))
            .unwrap();
        assert_eq!(plan.delta, 9_150);
        assert_eq!(plan.items[1].skipped, 3, "行頭、う、え");
        s.paste_times_commit(plan.revision).unwrap();
        assert_eq!(starts(&s, 3), [Some(12_000), Some(12_100), Some(12_200)]);
        assert_eq!(starts(&s, 2), [Some(10_150), Some(10_650)]);
    }

    /// 目標的單位有自己的結束、讀音的逐字時間，複製來的沒有：放得下就不動，放不下就跟著開始平移、最晚到下一站。
    #[test]
    fn times_the_copy_does_not_have_follow_the_start_when_they_no_longer_fit() {
        for how in [PasteHow::SameText, PasteHow::InOrder] {
            let mut s = session();
            // 目標：あ 10.00～10.08（讀音 10.00、10.04）、い 10.10；複製來：あ 1.00、い 1.50
            let w = &mut s.doc.tracks[0].lines[2].words[0];
            w.end = Ms::new(10_080);
            w.readings = vec![crate::ir::Reading {
                text: "アア".into(),
                base: None,
                span: 1,
                segments: [10_000, 10_040]
                    .iter()
                    .map(|&t| crate::ir::Segment {
                        text: "ア".into(),
                        start: Ms::new(t),
                    })
                    .collect(),
            }];
            copy_a(&mut s);
            let (t, l) = ids(&s);
            let at = if how == PasteHow::InOrder {
                Station::Head
            } else {
                Station::Unit(0)
            };
            s.select(Selection::at(t, l[2], at));
            let read = |s: &Session| -> Vec<Option<u32>> {
                s.doc.tracks[0].lines[2].words[0].readings[0]
                    .segments
                    .iter()
                    .map(|g| g.start.map(Ms::get))
                    .collect()
            };
            // 貼到 20.00：結束與讀音跟著移 10 秒，不會留在 10 秒（比開始還早）
            let plan = s
                .paste_times_plan_how(how, PasteTimesMode::Playhead(20_000))
                .unwrap();
            // 沒有要貼的也動了三個（結束、讀音兩段）：預覽要說
            assert_eq!((plan.items[0].skipped, plan.carried()), (0, 3));
            s.paste_times_commit(plan.revision).unwrap();
            assert_eq!(unit(&s, 2, 0), (Some(20_000), Some(20_080)), "{how:?}");
            assert_eq!(read(&s), [Some(20_000), Some(20_040)], "{how:?}");
            s.undo().unwrap();
            // 貼到 10.02：開始 10.02，結束 10.08 還放得下就不動；讀音的 10.00 放不下，兩段一起移
            let plan = s
                .paste_times_plan_how(how, PasteTimesMode::Playhead(10_020))
                .unwrap();
            s.paste_times_commit(plan.revision).unwrap();
            assert_eq!(unit(&s, 2, 0), (Some(10_020), Some(10_080)), "{how:?}");
            assert_eq!(read(&s), [Some(10_020), Some(10_060)], "{how:?}");
        }
    }

    /// 兩邊原本都照順序的行，不管怎麼貼，貼完每一站、每個單位自己的結束與讀音的逐字時間都照順序。
    #[test]
    fn pasting_never_leaves_a_line_out_of_order() {
        let mut seed = 0x9e37_79b9_u64;
        let mut rnd = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let (mut pasted, mut skipped) = (0, 0);
        for round in 0..4_000 {
            let mut s = session();
            // 兩行：第 1 行複製來、第 3 行是目標；字只有三種，長度 2～6，三分之一的單位有自己的結束
            for (li, base) in [(0usize, 1_000), (2, 10_000)] {
                let n = 2 + usize::try_from(rnd(5)).unwrap();
                let mut t = base;
                let id = s.doc.tracks[0].lines[li].words[0].clone();
                let mut words = Vec::new();
                for k in 0..n {
                    let mut w = id.clone();
                    w.id = Id::new(u32::try_from(1_000 + li * 100 + k).unwrap()).unwrap();
                    w.text = ["あ", "い", "う"][usize::try_from(rnd(3)).unwrap()].into();
                    w.start = (rnd(5) > 0).then(|| Ms::new(t)).flatten();
                    let end = t + u32::try_from(rnd(300)).unwrap();
                    w.end = (w.start.is_some() && rnd(3) == 0)
                        .then(|| Ms::new(end))
                        .flatten();
                    // 三分之一有讀音的逐字時間（在開始與結束之間）
                    w.readings = if w.start.is_some() && rnd(3) == 0 {
                        vec![crate::ir::Reading {
                            text: "アア".into(),
                            base: None,
                            span: 1,
                            segments: [t, t + (end - t) / 2]
                                .iter()
                                .map(|&v| crate::ir::Segment {
                                    text: "ア".into(),
                                    start: Ms::new(v),
                                })
                                .collect(),
                        }]
                    } else {
                        Vec::new()
                    };
                    t = end + u32::try_from(rnd(300)).unwrap();
                    words.push(w);
                }
                let l = &mut s.doc.tracks[0].lines[li];
                l.start = Ms::new(base);
                l.words = words;
                l.end = (rnd(3) > 0).then(|| Ms::new(t)).flatten();
            }
            s.doc.tracks[0].lines[3].start = Ms::new(90_000);
            let (t, l) = ids(&s);
            s.select(Selection::at(t, l[0], Station::End));
            s.selection.anchor = Some((l[0], Station::Head));
            s.copy_times().unwrap();
            let from = usize::try_from(rnd(2)).unwrap();
            s.select(Selection::at(t, l[2], Station::Unit(from)));
            let mode = match rnd(3) {
                0 => PasteTimesMode::TargetStart,
                1 => PasteTimesMode::PerLine,
                _ => PasteTimesMode::Playhead(9_800 + i64::try_from(rnd(900)).unwrap()),
            };
            let how = if rnd(2) == 0 {
                PasteHow::SameText
            } else {
                PasteHow::InOrder
            };
            let Ok(plan) = s.paste_times_plan_how(how, mode) else {
                continue;
            };
            pasted += 1;
            skipped += plan.items.iter().map(|x| x.skipped).sum::<usize>();
            s.paste_times_commit(plan.revision).unwrap();
            let line = &s.doc.tracks[0].lines[2];
            let mut last = 0;
            for (k, spot) in spots(line).enumerate() {
                if let Some(v) = at(spot_time(line, spot)) {
                    assert!(v >= last, "第 {round} 輪第 {k} 站 {v} < {last}：{line:?}");
                    last = v;
                }
                // 單位自己的結束與讀音的逐字時間：不早於開始、不晚於下一站
                if let Spot::Unit(u) = spot
                    && let Some(from) = at(line.words[u].start)
                {
                    let next = spots(line).skip(k + 1).find_map(|p| at(spot_time(line, p)));
                    let w = &line.words[u];
                    let rest = w
                        .readings
                        .iter()
                        .flat_map(|r| &r.segments)
                        .filter_map(|g| at(g.start))
                        .chain(at(w.end));
                    for e in rest {
                        assert!(
                            e >= from && next.is_none_or(|n| e <= n),
                            "第 {round} 輪單位 {u}：{e} 不在 {from}～{next:?}：{line:?}"
                        );
                    }
                }
            }
        }
        assert!(pasted > 2_000 && skipped > 500, "{pasted} {skipped}");
    }

    #[test]
    fn refusals() {
        let mut s = session();
        let (t, l) = ids(&s);
        s.select(Selection::at(t, l[2], Station::Unit(0)));
        assert_eq!(
            s.paste_times_plan(PasteTimesMode::Original).unwrap_err(),
            TimeClipRefusal::Empty
        );
        copy_a(&mut s);
        // 平移到播放頭之後會小於 0
        s.select(Selection::at(t, l[2], Station::Unit(0)));
        assert_eq!(
            s.paste_times_plan(PasteTimesMode::Playhead(-5_000))
                .unwrap_err(),
            TimeClipRefusal::Negative
        );
        // 目標第一個字沒有時間
        s.doc.tracks[0].lines[2].words[0].start = None;
        s.doc.tracks[0].lines[2].start = None;
        assert_eq!(
            s.paste_times_plan(PasteTimesMode::TargetStart).unwrap_err(),
            TimeClipRefusal::NoTargetTime
        );
        // 單位的複製：只有那一個字
        s.select(Selection::at(t, l[0], Station::Unit(1)));
        assert_eq!(s.copy_times().unwrap(), 1);
        assert_eq!(s.time_clip_units(), Some(1));
    }

    fn line(s: &Session, li: usize) -> (Option<u32>, Option<u32>) {
        let l = &s.doc.main_track().unwrap().lines[li];
        (l.start.map(Ms::get), l.end.map(Ms::get))
    }

    #[test]
    fn one_station_goes_straight_to_another_station() {
        // 選在單位上、沒有範圍＝只有一站；照順序貼到上一行的行尾＝把那個值寫上去
        let mut s = session();
        let (t, l) = ids(&s);
        s.select(Selection::at(t, l[1], Station::Unit(0)));
        assert_eq!(s.copy_times().unwrap(), 1);
        assert!(s.time_clip().unwrap().is_single());
        assert_eq!(s.time_clip().unwrap().stations(), 1);
        s.select(Selection::at(t, l[0], Station::End));
        let plan = s
            .paste_times_plan_how(PasteHow::InOrder, PasteTimesMode::Original)
            .unwrap();
        assert_eq!(plan.matched(), 1);
        s.paste_times_commit(plan.revision).unwrap();
        assert_eq!(line(&s, 0), (Some(1_000), Some(3_000)));
        s.undo().unwrap();
        assert_eq!(line(&s, 0), (Some(1_000), Some(2_000)));
    }

    #[test]
    fn in_order_ignores_the_text() {
        // 第 1 行整行（行頭、あ、い、行尾＝4 站）照順序貼到第 4 行（行頭、う、か、え、行尾）
        let mut s = session();
        let (t, l) = ids(&s);
        s.select(Selection::at(t, l[0], Station::Head));
        s.copy_times().unwrap();
        assert!(!s.time_clip().unwrap().is_single());
        assert_eq!(s.time_clip().unwrap().stations(), 4);
        s.select(Selection::at(t, l[3], Station::Head));
        // 照相同的字：一個都沒對上
        assert_eq!(
            s.paste_times_plan(PasteTimesMode::Original).unwrap_err(),
            TimeClipRefusal::NoMatch
        );
        let plan = s
            .paste_times_plan_how(PasteHow::InOrder, PasteTimesMode::Original)
            .unwrap();
        assert_eq!(plan.matched(), 4);
        assert_eq!(plan.skipped(), 0);
        s.paste_times_commit(plan.revision).unwrap();
        // 行頭←1000、う←1000、か←1500、え←2000（第 4 站是複製來的行尾）；第 4 行的行尾沒有對應的站，不動
        assert_eq!(starts(&s, 3), [Some(1_000), Some(1_500), Some(2_000)]);
        assert_eq!(line(&s, 3), (Some(1_000), Some(12_300)));
    }

    #[test]
    fn in_order_from_a_unit_runs_out_of_stations_and_skips_inversions() {
        // 從第 4 行的「か」起：か、え、行尾只有 3 站，複製來 4 站→1 站沒對上
        let mut s = session();
        let (t, l) = ids(&s);
        s.select(Selection::at(t, l[0], Station::Head));
        s.copy_times().unwrap();
        s.select(Selection::at(t, l[3], Station::Unit(1)));
        let plan = s
            .paste_times_plan_how(PasteHow::InOrder, PasteTimesMode::TargetStart)
            .unwrap();
        // 對齊選取的那一站：か（12100）↔ 複製來的第一站（行頭 1000）
        assert_eq!(plan.delta, 11_100);
        assert_eq!(plan.clip_unmatched, 1);
        s.paste_times_commit(plan.revision).unwrap();
        assert_eq!(starts(&s, 3), [Some(12_000), Some(12_100), Some(12_100)]);
        assert_eq!(line(&s, 3), (Some(12_000), Some(12_600)));
        // 平移到播放頭 0：か、え 會早於前面沒動的「う」（12000）→ 不寫；行尾寫成 1500 也早於前面 → 不寫；全部略過＝一樣
        s.select(Selection::at(t, l[3], Station::Unit(1)));
        assert_eq!(
            s.paste_times_plan_how(PasteHow::InOrder, PasteTimesMode::Playhead(0))
                .unwrap_err(),
            TimeClipRefusal::Unchanged
        );
    }

    #[test]
    fn each_line_aligns_to_its_own_head() {
        // A 段貼到 B 段，每一行各自對齊目標行原本的行頭
        let mut s = session();
        copy_a(&mut s);
        let (t, l) = ids(&s);
        s.doc.tracks[0].lines[3].start = Some(Ms::new(12_500).unwrap());
        s.select(Selection::at(t, l[2], Station::Head));
        let plan = s.paste_times_plan(PasteTimesMode::PerLine).unwrap();
        assert_eq!(plan.delta_range, (9_000, 9_500));
        assert_eq!(plan.items[1].delta, 9_500);
        assert!(!plan.items[1].inherited);
        s.paste_times_commit(plan.revision).unwrap();
        assert_eq!(starts(&s, 2), [Some(10_000), Some(10_500)]);
        // 第 4 行：行頭與「う」寫成 12500 會晚於後面沒對上的「か」（12100）→ 不寫（逆序）
        assert_eq!(plan.items[1].skipped, 2);
        assert_eq!(starts(&s, 3), [Some(12_000), Some(12_100), Some(13_000)]);
    }

    #[test]
    fn a_line_without_times_follows_the_line_above() {
        let mut s = session();
        copy_a(&mut s);
        let (t, l) = ids(&s);
        let b2 = &mut s.doc.tracks[0].lines[3];
        b2.start = None;
        for w in &mut b2.words {
            w.start = None;
        }
        s.select(Selection::at(t, l[2], Station::Head));
        let plan = s.paste_times_plan(PasteTimesMode::PerLine).unwrap();
        assert_eq!(plan.items[1].delta, 9_000);
        assert!(plan.items[1].inherited);
        // 第一行就沒有時間：擋下
        let b1 = &mut s.doc.tracks[0].lines[2];
        b1.start = None;
        for w in &mut b1.words {
            w.start = None;
        }
        assert_eq!(
            s.paste_times_plan(PasteTimesMode::PerLine).unwrap_err(),
            TimeClipRefusal::NoTargetTime
        );
    }

    #[test]
    fn align_to_the_selected_unit() {
        // 選 B 段第一行的「い」（10100）：對齊複製來對到它的「い」（1500），不是複製來的第一個字
        let mut s = session();
        copy_a(&mut s);
        let (t, l) = ids(&s);
        s.select(Selection::at(t, l[2], Station::Unit(1)));
        let plan = s.paste_times_plan(PasteTimesMode::TargetStart).unwrap();
        assert_eq!(plan.delta, 8_600);
    }

    #[test]
    fn head_text_for_the_no_match_message() {
        let mut s = session();
        copy_a(&mut s);
        assert_eq!(s.time_clip().unwrap().head_text(3), "あいう");
    }

    #[test]
    fn segments_paste_one_to_one_each_with_its_own_shift() {
        // 複製兩段（第 1 行、第 2 行）、目標也選兩段（第 3 行、第 4 行）：第 i 段貼到第 i 段，各自對齊
        let mut s = session();
        let (t, l) = ids(&s);
        s.select(Selection::at(t, l[0], Station::Head));
        s.add_segment(Selection::at(t, l[1], Station::Head));
        s.copy_times().unwrap();
        assert_eq!(s.time_clip().unwrap().segments(), 2);
        s.doc.tracks[0].lines[3].words[0].start = Some(Ms::new(12_500).unwrap());
        s.select(Selection::at(t, l[2], Station::Head));
        s.add_segment(Selection::at(t, l[3], Station::Head));
        let plan = s.paste_times_plan(PasteTimesMode::TargetStart).unwrap();
        assert_eq!(plan.items[0].delta, 9_000);
        assert_eq!(plan.items[1].delta, 9_500);
        s.paste_times_commit(plan.revision).unwrap();
        assert_eq!(starts(&s, 2), [Some(10_000), Some(10_500)]);
        assert_eq!(starts(&s, 3)[2], Some(13_000));
    }

    #[test]
    fn segments_must_match_in_number() {
        let mut s = session();
        let (t, l) = ids(&s);
        s.select(Selection::at(t, l[0], Station::Head));
        s.add_segment(Selection::at(t, l[1], Station::Head));
        s.copy_times().unwrap();
        s.select(Selection::at(t, l[2], Station::Head));
        assert_eq!(
            s.paste_times_plan(PasteTimesMode::Original).unwrap_err(),
            TimeClipRefusal::SegmentMismatch
        );
        // 反過來：複製一段、目標兩段
        copy_a(&mut s);
        s.select(Selection::at(t, l[2], Station::Head));
        s.add_segment(Selection::at(t, l[3], Station::Head));
        assert_eq!(
            s.paste_times_plan(PasteTimesMode::Original).unwrap_err(),
            TimeClipRefusal::SegmentMismatch
        );
    }
}
