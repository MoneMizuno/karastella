//! 「時間標籤」選單的整理工具（design/dialogs §8；studio-ui §2.2、§2.4）：行頭對齊第一個單位、修正零間隔重複標籤、
//! 修復逆序、停留字元補完，以及全曲偏移。
//!
//! - 都先試算、列出每一處（影響預覽），照你的選擇套用；在文件的複本上做完，套用時照修補一步復原（和行的指令一樣）。
//! - **作用在哪些軌**（studio-ui §1.9 的「整首的指令」）：行頭對齊、停留字元補完是主軌與同時歌詞軌；修正零間隔、
//!   修復逆序是所有有時間的軌（每條軌的文字、讀音各一條序列，和驗證相同；ir-reference §6.2）。
//! - **修正零間隔**（metadata-and-info-block §4）：`[t] [t]` 的前一個回推 `stall_autofill_offset_ms`；回推後不晚於
//!   再前一個的標出並跳過。
//! - **修復逆序**（dialogs §8）：只列驗證給 `time.non_monotonic` 的地方；逐項選改這一個（前後兩個的中點）、改前一個
//!   （它前後兩個的中點）、清除或不處理。缺前後、前後本身逆序、中點會變成零間隔的那一種不能選；兩種都不能選時預設
//!   不處理（「無法自動修」）。**不排序**。和行頭同值的第一個單位與行頭一起動（tap-flow §2.3）。
//! - 前面幾處的選擇會影響後面幾處能不能選：照順序一處一處做，後面的照前面改完的值判斷（已經不是問題的標「已解決」）。
//! - **停留字元補完**（space-pullback §1、§3）：只補「完全沒有標籤」、前面有發聲字的停留字元段；補在段的起點，
//!   時間＝下一個發聲字的開始 − offset，不晚於前一個標籤時改用中點，中點也不行就跳過。段在某個單位的尾巴時把那個
//!   單位切開（新單位的聲部、強調、格式屬性照原本的單位；讀音在前半）。既有標籤一律不動。

use std::collections::BTreeSet;

use unicode_normalization::UnicodeNormalization;

use super::Session;
use crate::chars::{self, Class, Letter};
use crate::diag::{Diagnostic, Location, Severity};
use crate::edit::history::{self, Step, StepLabel};
use crate::edit::seg::ranges_of;
use crate::edit::selection::{Selection, Station};
use crate::ir::{
    Document, Id, Line, LineKind, Ms, Offset, OffsetMs, OffsetOrigin, TrackRole, Word,
};
use crate::segment::{self, Sound};
use crate::time::{TimeContext, offset_of};
use crate::timecheck::{self, Finding, Sequence, Slot};

/// 哪一種整理。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TidyKind {
    AlignHeads,
    ZeroGap,
    Order,
    StallFill,
    /// 行尾對齊下一行的行頭
    EndOverlap,
}

/// 行尾對齊下一行的行頭：重疊在這以內的預設勾，更大的預設不勾（可能是刻意的；暫定 PV-165）。
pub const END_OVERLAP_MAX_MS: i64 = 300;

/// 範圍：全曲，或（只有停留字元補完）選取、這一次打點蓋過的行（離開打點時）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TidyScope {
    All,
    Selection,
    Tapped,
}

/// 每一處的選擇。行頭對齊、零間隔、停留字元補完用 `Apply`／`Skip`；修復逆序用 `This`／`Prev`／`Clear`／`Skip`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fix {
    Skip,
    Apply,
    This,
    Prev,
    Clear,
}

/// 停留字元補完的設定（`[timing] stall_*`；space-pullback §5）。`offset_ms` 也是修正零間隔回推的量。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct StallOptions {
    pub offset_ms: i64,
    pub space: bool,
    pub symbol: bool,
    pub sokuon: bool,
}

impl Default for StallOptions {
    fn default() -> StallOptions {
        StallOptions {
            offset_ms: 75,
            space: true,
            symbol: true,
            sokuon: false,
        }
    }
}

/// 預覽的一處。時間都是有效時間。
#[derive(Clone, Debug, PartialEq)]
pub struct TidyItem {
    pub track: Id,
    pub line: Id,
    /// 單位索引（讀音的也指它的單位）；行頭、行尾、對不上單位的假名是 None
    pub word: Option<usize>,
    pub reading: bool,
    /// 那個單位的文字（停留字元補完：停留字元段的文字）
    pub text: String,
    /// 現在的值（停留字元補完：沒有）
    pub time: Option<i64>,
    /// 序列上的鄰居：前面第二個、前面一個、後面一個（停留字元補完：前一個標籤、下一個發聲字的開始）
    pub before2: Option<i64>,
    pub before1: Option<i64>,
    pub after1: Option<i64>,
    /// 照目前的選擇改成（不改時 None；清除也是 None，看 `choice`）
    pub to: Option<i64>,
    /// 修復逆序：「改這一個」「改前一個」會改成的值（不能選時 None）
    pub this_to: Option<i64>,
    pub prev_to: Option<i64>,
    /// 行頭一起動（和行頭同值的第一個單位）
    pub head: bool,
    pub choice: Fix,
    /// 不能做的原因：`not_later`（回推後不晚於前一個）、`resolved`（前面的修正已經解決）、`unfixable`（兩種都不能選）、
    /// `too_close`（間隔太小）、`reading`（單位帶跨單位的讀音或讀音蓋到停留字元）、`explicit_end`（單位有明寫的結束）
    pub reason: Option<&'static str>,
}

/// 試算的結果。
#[derive(Clone, Debug)]
pub struct TidyPlan {
    pub revision: u64,
    pub kind: TidyKind,
    pub items: Vec<TidyItem>,
    /// 照目前的選擇會改的處數、行數
    pub changes: usize,
    pub lines: usize,
    /// 改了之後新出現的時間問題（驗證的時間規則）
    pub issues: Vec<Diagnostic>,
    doc: Document,
}

/// 不做的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TidyRefusal {
    ReadOnly,
    NoSelection,
    /// 沒有要整理的地方
    Nothing,
    /// 偏移超出範圍
    OutOfRange,
    Stale,
}

/// 全曲偏移的預覽。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OffsetPreview {
    pub old: i64,
    pub new: i64,
    /// 檔案裡會寫成的樣子（`[offset:+500]`、`@Offset=-500`）；這種格式沒有偏移標籤時 None
    pub written: Option<String>,
    /// 改了之後有效時間是負的、超出曲長的時間個數
    pub negative: usize,
    pub beyond: usize,
}

fn ms(v: i64) -> Option<Ms> {
    u32::try_from(v).ok().and_then(Ms::new)
}

fn tidy_tracks(kind: TidyKind, role: TrackRole) -> bool {
    match kind {
        TidyKind::AlignHeads | TidyKind::StallFill => {
            matches!(role, TrackRole::Main | TrackRole::Simultaneous)
        }
        TidyKind::ZeroGap | TidyKind::Order | TidyKind::EndOverlap => true,
    }
}

/// 一條序列的工作值（前面的修正改過的值；None＝清掉了）。
struct Work<'a> {
    seq: &'a Sequence,
    v: Vec<Option<i64>>,
}

impl Work<'_> {
    fn prev(&self, i: usize) -> Option<usize> {
        (0..i).rev().find(|&k| self.v[k].is_some())
    }

    fn next(&self, i: usize) -> Option<usize> {
        (i + 1..self.v.len()).find(|&k| self.v[k].is_some())
    }

    /// `i` 和緊接在前面、同一行的行頭同值（第一個單位）：連同行頭一起動（清除也一起，PV-23）。回傳那一群的索引。
    fn group_back(&self, i: usize) -> Vec<usize> {
        let p = self.seq.points[i];
        if p.slot == Slot::WordStart(0)
            && let Some(h) = self.prev(i)
            && self.seq.points[h].slot == Slot::Head
            && self.seq.points[h].li == p.li
            && self.v[h] == self.v[i]
        {
            return vec![h, i];
        }
        vec![i]
    }

    /// `i` 是行頭、緊接在後面的第一個單位同值：一起動。
    fn group_forward(&self, i: usize) -> Vec<usize> {
        let p = self.seq.points[i];
        if p.slot == Slot::Head
            && let Some(w) = self.next(i)
            && self.seq.points[w].slot == Slot::WordStart(0)
            && self.seq.points[w].li == p.li
            && self.v[w] == self.v[i]
        {
            return vec![i, w];
        }
        vec![i]
    }
}

/// 兩個時間的中點（取整數毫秒、往下）；會和其中一個同值時 None。
fn midpoint(lo: i64, hi: i64) -> Option<i64> {
    let m = lo + (hi - lo).div_euclid(2);
    (hi >= lo && m > lo && m < hi).then_some(m)
}

/// 一個停留字元段（補完的候選）。
#[derive(Clone, Debug)]
struct StallRun {
    ti: usize,
    li: usize,
    /// 段起點所在的單位；`split`：段起點在這個單位文字裡的位元組位置（0＝這個單位就從段起點開始、沒有時間）
    unit: usize,
    split: usize,
    text: String,
    prev: Option<i64>,
    next: i64,
    fill: Option<i64>,
    reason: Option<&'static str>,
    /// 單字之間的空格（[`word_gap`]）：補得了，但不提醒
    word_gap: bool,
}

/// 這一段只是單字之間的一個半形空格（「Hello world」；「singin' in」連著的撇號也算）：英文、韓文等用空格分開單字的
/// 文字，每個單字後面都有，不是停頓（space-pullback §4；PV-590）。前後有一邊是假名或漢字時不算。
fn word_gap(before: &str, run: &str, after: &str) -> bool {
    let spaced = |c: Option<Class>| {
        matches!(
            c,
            Some(Class::Letter(Letter::Latin | Letter::Hangul | Letter::Other(_)) | Class::Number)
        )
    };
    run.trim_matches(['\'', '’']) == " "
        && spaced(before.chars().rev().find_map(chars::class_of))
        && spaced(after.chars().next().and_then(chars::class_of))
}

/// 這一行有逐字時間：第一個以外的單位有開始，或有單位有明寫的結束（只有行頭時間的行跳過，space-pullback §3）。
fn word_timed(line: &Line) -> bool {
    line.words.iter().skip(1).any(|w| w.start.is_some())
        || line.words.iter().any(|w| w.end.is_some())
}

/// 一條軌裡 `li` 之後第一個有存下來的開始的 lyric 行的開始（行尾停留的「下一個發聲字」；space-pullback §3）。
fn next_line_start(lines: &[Line], li: usize) -> Option<Ms> {
    lines[li + 1..]
        .iter()
        .filter(|l| l.kind == LineKind::Lyric)
        .find_map(|l| l.start.or_else(|| l.words.first().and_then(|w| w.start)))
}

/// 一行裡完全沒有標籤的停留字元段（space-pullback §1、§3）。
fn stall_runs_in(doc: &Document, ti: usize, li: usize, o: &StallOptions) -> Vec<StallRun> {
    let line = &doc.tracks[ti].lines[li];
    let mut out = Vec::new();
    if line.kind != LineKind::Lyric || line.words.is_empty() || !word_timed(line) {
        return out;
    }
    let text: String = line.words.iter().map(|w| w.text.as_str()).collect();
    let ranges = ranges_of(line);
    let sounds = segment::sounds(&text);
    let stall = |s: Sound| match s {
        // 看不見的字不算停留字元，也不打斷停留字元段（PV-24）
        Sound::Space | Sound::Symbol | Sound::Invisible => true,
        Sound::Sokuon => o.sokuon,
        // 半形的 [ ] < >：不算停留字元、也不算發聲字（段在它前面就斷）
        Sound::Voiced | Sound::TagLike => false,
    };
    let wanted = |s: Sound| match s {
        Sound::Space => o.space,
        Sound::Symbol => o.symbol,
        Sound::Sokuon => o.sokuon,
        Sound::Voiced | Sound::Invisible | Sound::TagLike => false,
    };
    let mut g = 0;
    while g < sounds.len() {
        if !stall(sounds[g].1) {
            g += 1;
            continue;
        }
        let mut h = g;
        while h < sounds.len() && stall(sounds[h].1) {
            h += 1;
        }
        let rs = sounds[g].0;
        let re = sounds.get(h).map_or(text.len(), |x| x.0);
        let kinds: Vec<Sound> = sounds[g..h].iter().map(|x| x.1).collect();
        let voiced_before = sounds[..g].iter().any(|x| x.1 == Sound::Voiced)
            || sounds[..g]
                .iter()
                .any(|x| x.1 == Sound::Sokuon && !o.sokuon);
        g = h;
        // 行首的段（前面沒有發聲字）不補；段裡有一種納入的字就補整段（PV-24）
        if !voiced_before || !kinds.iter().any(|&k| wanted(k)) {
            continue;
        }
        // 段裡已有任何標籤：不動
        if ranges
            .iter()
            .zip(&line.words)
            .any(|(r, w)| r.start >= rs && r.start < re && w.start.is_some())
        {
            continue;
        }
        let Some(u) = ranges.iter().position(|r| r.start <= rs && rs < r.end) else {
            continue;
        };
        // 段後面同一個單位裡還有發聲字：那個字沒有自己的時間
        if re < ranges[u].end {
            continue;
        }
        let next = if re == text.len() {
            line.end
                .or_else(|| next_line_start(&doc.tracks[ti].lines, li))
        } else {
            ranges
                .iter()
                .position(|r| r.start == re)
                .and_then(|j| line.words[j].start)
        };
        let Some(next) = next.map(|m| i64::from(m.get())) else {
            continue;
        };
        let prev = std::iter::once(line.start)
            .chain(line.words[..=u].iter().flat_map(|w| [w.start, w.end]))
            .flatten()
            .map(|m| i64::from(m.get()))
            .max();
        let split = rs - ranges[u].start;
        let w = &line.words[u];
        let mut reason = None;
        // 單位有明寫的結束：不動（PV-24）
        if split > 0 && w.end.is_some() {
            reason = Some("explicit_end");
        } else if split > 0 && readings_block(line, u, &w.text[..split]) {
            reason = Some("reading");
        }
        let mut fill = next - o.offset_ms;
        if prev.is_some_and(|p| fill <= p) {
            fill = prev.and_then(|p| midpoint(p, next)).unwrap_or(-1);
        }
        let fill = (fill >= 0 && fill < next).then_some(fill);
        if fill.is_none() && reason.is_none() {
            reason = Some("too_close");
        }
        out.push(StallRun {
            ti,
            li,
            unit: u,
            split,
            text: text[rs..re].to_owned(),
            prev,
            next,
            fill,
            reason,
            word_gap: word_gap(&text[..rs], &text[rs..re], &text[re..]),
        });
    }
    out
}

/// 切開第 `u` 個單位時讀音會不會出問題：跨單位的讀音蓋到它、它自己的讀音跨到後面，或親文字範圍蓋到切開處之後。
fn readings_block(line: &Line, u: usize, head: &str) -> bool {
    let k = u32::try_from(head.chars().count()).unwrap_or(u32::MAX);
    for (j, w) in line.words.iter().enumerate() {
        for r in &w.readings {
            let span = usize::try_from(r.span.max(1)).unwrap_or(1);
            if j < u && j + span > u {
                return true;
            }
            if j == u && (span > 1 || r.base.is_some_and(|b| b.to > k)) {
                return true;
            }
        }
    }
    false
}

/// 渲染期安全呈現（space-pullback §2 (B)）：照寫入補完 (A) 同一套規則，在文件的**複本**上補好漏編的停留字元段
/// （空白與符號一律處理、促音照 `o.sokuon`，§1）；沒有要補的回傳 `None`（不複製）。既有的標籤一律不動。
#[must_use]
pub fn render_filled(doc: &Document, o: &StallOptions) -> Option<Document> {
    let o = StallOptions {
        space: true,
        symbol: true,
        ..*o
    };
    let mut todo: Vec<StallRun> = Vec::new();
    for (ti, t) in doc.tracks.iter().enumerate() {
        if !tidy_tracks(TidyKind::StallFill, t.role) {
            continue;
        }
        for li in 0..t.lines.len() {
            todo.extend(
                stall_runs_in(doc, ti, li, &o)
                    .into_iter()
                    .filter(|r| r.reason.is_none() && r.fill.is_some()),
            );
        }
    }
    if todo.is_empty() {
        return None;
    }
    let mut out = doc.clone();
    let mut next = out.next_id.get();
    // 同一行從後面的單位做起（切開會讓後面的索引往後挪）
    todo.sort_by_key(|r| (r.ti, r.li, std::cmp::Reverse(r.unit)));
    for r in todo {
        let Some(f) = r.fill.and_then(ms) else {
            continue;
        };
        let l = &mut out.tracks[r.ti].lines[r.li];
        if r.split == 0 {
            l.words[r.unit].start = Some(f);
        } else {
            let id = Id::new(next).unwrap_or(out.next_id);
            next = next.saturating_add(1);
            split_for_fill(l, r.unit, r.split, f, id);
        }
    }
    out.next_id = Id::new(next).unwrap_or(out.next_id);
    Some(out)
}

/// 在第 `u` 個單位的 `split` 位元組處切開，後半是新的單位、開始是 `fill`。
fn split_for_fill(line: &mut Line, u: usize, split: usize, fill: Ms, id: Id) {
    let w = &mut line.words[u];
    let old: Vec<char> = w.text.chars().collect();
    let tail = w.text.split_off(split);
    // 只存時間的讀音（文字和親文字相同）跟著前半走：縮到前半的字（後半是補了時間的空白或符號，不帶讀音）。
    // 不縮的話它的文字還是整個單位的（例：「へ！」），和前半「へ」不再相同，顯示時被當成ルビ畫在頭上。
    // 真正的讀音不會落在空白、符號上，不動
    let head_len = w.text.chars().count();
    for r in &mut w.readings {
        if r.span > 1 {
            continue;
        }
        let (from, to) = match r.base {
            None => (0, old.len()),
            Some(b) => (
                usize::try_from(b.from).unwrap_or(0),
                usize::try_from(b.to).unwrap_or(0),
            ),
        };
        if to <= head_len || from >= head_len {
            continue;
        }
        let base_text: String = old
            .get(from..to)
            .map(|c| c.iter().collect())
            .unwrap_or_default();
        if base_text.nfc().ne(r.text.nfc()) {
            continue;
        }
        let keep = head_len - from;
        r.text = old[from..head_len].iter().collect();
        r.base = (from > 0).then(|| crate::ir::Base {
            from: u32::try_from(from).unwrap_or(0),
            to: u32::try_from(head_len).unwrap_or(0),
        });
        // 逐字段照順序留到 keep 個字為止
        let mut left = keep;
        let mut segs = Vec::new();
        for s in std::mem::take(&mut r.segments) {
            if left == 0 {
                break;
            }
            let n = s.text.chars().count();
            if n <= left {
                left -= n;
                segs.push(s);
            } else {
                segs.push(crate::ir::Segment {
                    text: s.text.chars().take(left).collect(),
                    start: s.start,
                });
                left = 0;
            }
        }
        r.segments = segs;
    }
    let mut n = Word::new(id, &tail);
    n.start = Some(fill);
    n.part = w.part;
    n.emphasis = w.emphasis;
    n.format_attrs = w.format_attrs.clone();
    line.words.insert(u + 1, n);
}

fn issue_key(d: &Diagnostic) -> (String, Option<Id>, Option<Id>, Option<Id>) {
    let at = d.at.as_ref();
    (
        d.code.clone(),
        at.and_then(|a| a.track),
        at.and_then(|a| a.line),
        at.and_then(|a| a.word),
    )
}

impl Session {
    fn tidy_ctx(audio_ms: Option<i64>) -> TimeContext {
        TimeContext {
            audio_ms,
            duration_ms: audio_ms,
            cap_ms: TimeContext::DEFAULT_CAP_MS,
        }
    }

    /// 停留字元補完的候選（範圍是選取時：範圍裡的行；沒有範圍時目前這一行，選到單位時只看那個單位後面）。
    fn stall_candidates(
        &self,
        scope: TidyScope,
        o: &StallOptions,
    ) -> Result<Vec<StallRun>, TidyRefusal> {
        let mut out = Vec::new();
        match scope {
            TidyScope::All => {
                for (ti, t) in self.doc.tracks.iter().enumerate() {
                    if !tidy_tracks(TidyKind::StallFill, t.role) {
                        continue;
                    }
                    for li in 0..t.lines.len() {
                        out.extend(stall_runs_in(&self.doc, ti, li, o));
                    }
                }
            }
            TidyScope::Tapped => {
                // 蓋過的行，加上它前一行（前一行行尾的停留字元段，「下一個發聲字」是這一行的開始）
                for (ti, t) in self.doc.tracks.iter().enumerate() {
                    if !tidy_tracks(TidyKind::StallFill, t.role) {
                        continue;
                    }
                    let mut want = BTreeSet::new();
                    for (li, l) in t.lines.iter().enumerate() {
                        if self.tap_touched.contains(&l.id) {
                            want.insert(li);
                            if let Some(p) =
                                (0..li).rev().find(|&k| t.lines[k].kind == LineKind::Lyric)
                            {
                                want.insert(p);
                            }
                        }
                    }
                    for li in want {
                        out.extend(stall_runs_in(&self.doc, ti, li, o));
                    }
                }
            }
            TidyScope::Selection => {
                let (t, l) = self.selection.line.ok_or(TidyRefusal::NoSelection)?;
                let (ti, _) = self.locate(t, l).ok_or(TidyRefusal::NoSelection)?;
                let spans = match self.range_lines() {
                    Some((_, spans)) => spans,
                    None => {
                        let unit = match self.selection.station {
                            Station::Unit(i) => Some((i, i)),
                            _ => None,
                        };
                        vec![(l, unit)]
                    }
                };
                for (lid, span) in spans {
                    let Some(li) = self.doc.tracks[ti].lines.iter().position(|x| x.id == lid)
                    else {
                        continue;
                    };
                    out.extend(
                        stall_runs_in(&self.doc, ti, li, o)
                            .into_iter()
                            .filter(|r| span.is_none_or(|(lo, hi)| (lo..=hi).contains(&r.unit))),
                    );
                }
            }
        }
        Ok(out)
    }

    /// 打點時每蓋一下的自動補完（space-pullback §7.1 P-2 的 A）：剛蓋的那一站正好是「下一個發聲字」的停留字元段
    /// （同一行裡、或前一行行尾的）、完全沒有標籤、補得進去的，補上，併進剛才那一步（一次 Ctrl+Z 一起退）。
    /// 既有標籤一律不動（既有時間不自動更改）。回傳補了幾處。
    /// 回傳（補了幾處, 游標那一行在游標前面多切出來的單位數）——切開單位後，游標那一站的單位位置要往後挪這麼多
    /// （不挪的話游標會指回同一個字）。
    pub(super) fn tap_autofill(&mut self, here: Selection, o: &StallOptions) -> (usize, usize) {
        let Some((tid, lid)) = here.line else {
            return (0, 0);
        };
        let Some((ti, li)) = self.locate(tid, lid) else {
            return (0, 0);
        };
        let line = &self.doc.tracks[ti].lines[li];
        let stamped = match here.station {
            Station::Head => line
                .start
                .or_else(|| line.words.first().and_then(|w| w.start)),
            Station::Unit(i) => line.words.get(i).and_then(|w| w.start),
            Station::End => line.end,
            _ => None,
        };
        let Some(stamped) = stamped.map(|m| i64::from(m.get())) else {
            return (0, 0);
        };
        if !tidy_tracks(TidyKind::StallFill, self.doc.tracks[ti].role) {
            return (0, 0);
        }
        // 剛蓋的那個單位（行頭算第一個單位；行尾是 None）：之前照它自動補的停留字元要跟著重算
        let stamped_word = match here.station {
            Station::Head => line.words.first().map(|w| w.id),
            Station::Unit(i) => line.words.get(i).map(|w| w.id),
            _ => None,
        };
        let mut lines = vec![li];
        if let Some(p) = (0..li)
            .rev()
            .find(|&k| self.doc.tracks[ti].lines[k].kind == LineKind::Lyric)
        {
            lines.push(p);
        }
        let before: Vec<Line> = lines
            .iter()
            .map(|&k| self.doc.tracks[ti].lines[k].clone())
            .collect();
        // 重打：照這個單位自動補、而且值沒被改過的，先拿掉時間，下面照這一下重新補
        let mut cleared = 0;
        for &k in &lines {
            let l = &mut self.doc.tracks[ti].lines[k];
            for w in &mut l.words {
                let Some(&(v, lid_of, from)) = self.tap_auto.get(&w.id) else {
                    continue;
                };
                if lid_of == lid && from == stamped_word && w.start == Some(v) {
                    w.start = None;
                    cleared += 1;
                }
            }
        }
        let mut todo: Vec<StallRun> = Vec::new();
        for &k in &lines {
            todo.extend(
                stall_runs_in(&self.doc, ti, k, o)
                    .into_iter()
                    .filter(|r| r.reason.is_none() && r.fill.is_some() && r.next == stamped),
            );
        }
        if todo.is_empty() {
            // 補不回去（例：選項改了）：拿掉的照原樣放回
            if cleared > 0 {
                for (&k, b) in lines.iter().zip(before) {
                    self.doc.tracks[ti].lines[k] = b;
                }
            }
            return (0, 0);
        }
        let mut shift = 0;
        let mut next = self.doc.next_id.get();
        todo.sort_by_key(|r| (r.li, std::cmp::Reverse(r.unit)));
        let mut count = 0;
        for r in &todo {
            let Some(f) = r.fill.and_then(ms) else {
                continue;
            };
            let l = &mut self.doc.tracks[ti].lines[r.li];
            if r.split == 0 {
                l.words[r.unit].start = Some(f);
                self.tap_auto
                    .insert(l.words[r.unit].id, (f, lid, stamped_word));
            } else {
                let id = Id::new(next).unwrap_or(self.doc.next_id);
                next = next.saturating_add(1);
                split_for_fill(l, r.unit, r.split, f, id);
                self.tap_auto.insert(id, (f, lid, stamped_word));
                if r.li == li && matches!(here.station, Station::Unit(i) if r.unit < i) {
                    shift += 1;
                }
            }
            count += 1;
        }
        self.doc.next_id = Id::new(next).unwrap_or(self.doc.next_id);
        let changed: Vec<(Id, Line, Line)> = lines
            .iter()
            .zip(before)
            .filter(|(k, b)| self.doc.tracks[ti].lines[**k] != *b)
            .map(|(&k, b)| (b.id, b, self.doc.tracks[ti].lines[k].clone()))
            .collect();
        self.history.amend_last(|step| {
            let Some(patch) = step.patches.iter_mut().find(|p| p.track == tid) else {
                return;
            };
            for (id, b, a) in changed {
                match patch.lines.iter_mut().find(|x| x.0 == id) {
                    Some(x) => x.2 = a,
                    None => patch.lines.push((id, b, a)),
                }
            }
        });
        self.revision += 1;
        self.rebuild_rows();
        (count, shift)
    }

    /// 選取裡能補的停留字元段有幾處（S2 的「停留字元補完 ▸」只在後面接著未編標籤的停留字元時出現；不複製文件）。
    #[must_use]
    pub fn stall_fillable(&self, o: &StallOptions) -> usize {
        self.stall_candidates(TidyScope::Selection, o)
            .map(|v| {
                v.iter()
                    .filter(|r| r.reason.is_none() && r.fill.is_some())
                    .count()
            })
            .unwrap_or(0)
    }

    /// 漏編的停留字元提醒（`stall.untagged`；diagnostics §7）：間隔（前一個標籤到下一個發聲字）達到 `detect_gap_ms` 的。
    /// 單字之間的空格不列（[`word_gap`]）。
    #[must_use]
    pub fn stall_reminders(&self, o: &StallOptions, detect_gap_ms: i64) -> Vec<Diagnostic> {
        self.stall_candidates(TidyScope::All, o)
            .unwrap_or_default()
            .into_iter()
            // 間隔＝前一個標籤到下一個發聲字的開始（PV-26）
            .filter(|r| !r.word_gap && r.prev.is_some_and(|p| r.next - p >= detect_gap_ms))
            .map(|r| {
                let t = &self.doc.tracks[r.ti];
                let line = &t.lines[r.li];
                Diagnostic::new(
                    Severity::Reminder,
                    "stall.untagged",
                    "stall characters have no time tag",
                )
                .at(Location {
                    track: Some(t.id),
                    line: Some(line.id),
                    word: Some(line.words[r.unit].id),
                    ..Location::default()
                })
            })
            .collect()
    }

    /// 試算一種整理。`choices`：每一處的選擇（照上一次試算的順序；空的或比較短時其餘用預設）。
    /// `audio_ms`：音檔的長度（有效時間；新出現的問題要用）。
    #[allow(clippy::too_many_lines)]
    pub fn tidy_plan(
        &mut self,
        kind: TidyKind,
        scope: TidyScope,
        choices: &[Fix],
        stall: StallOptions,
        audio_ms: Option<i64>,
    ) -> Result<TidyPlan, TidyRefusal> {
        self.tidy_pending = None;
        if self.read_only().is_some() {
            return Err(TidyRefusal::ReadOnly);
        }
        let offset = offset_of(&self.doc);
        let eff = |v: i64| v + offset;
        let mut doc = self.doc.clone();
        let mut items: Vec<TidyItem> = Vec::new();
        let mut changed: BTreeSet<(usize, Id)> = BTreeSet::new();
        let choice = |k: usize, default: Fix| choices.get(k).copied().unwrap_or(default);
        match kind {
            TidyKind::AlignHeads => {
                for (ti, t) in self.doc.tracks.iter().enumerate() {
                    if !tidy_tracks(kind, t.role) {
                        continue;
                    }
                    for (li, l) in t.lines.iter().enumerate() {
                        if l.kind != LineKind::Lyric {
                            continue;
                        }
                        let (Some(h), Some(w0)) = (l.start, l.words.first().and_then(|w| w.start))
                        else {
                            continue;
                        };
                        if h == w0 {
                            continue;
                        }
                        let (h, w0) = (i64::from(h.get()), i64::from(w0.get()));
                        // 行頭晚於第一個單位（驗證會報的）預設勾；早於的可能是刻意的，預設不勾（PV-22）
                        let c = choice(items.len(), if h > w0 { Fix::Apply } else { Fix::Skip });
                        if c == Fix::Apply {
                            doc.tracks[ti].lines[li].start = ms(w0);
                            changed.insert((ti, l.id));
                        }
                        items.push(TidyItem {
                            track: t.id,
                            line: l.id,
                            word: None,
                            reading: false,
                            text: l.words[0].text.clone(),
                            time: Some(eff(h)),
                            before2: None,
                            before1: None,
                            after1: Some(eff(w0)),
                            to: (c == Fix::Apply).then_some(eff(w0)),
                            this_to: None,
                            prev_to: None,
                            head: true,
                            choice: if c == Fix::Apply {
                                Fix::Apply
                            } else {
                                Fix::Skip
                            },
                            reason: None,
                        });
                    }
                }
            }
            TidyKind::EndOverlap => {
                let ctx = Self::tidy_ctx(audio_ms);
                let index = crate::time::TimeIndex::new(&self.doc);
                for (ti, t) in self.doc.tracks.iter().enumerate() {
                    if !tidy_tracks(kind, t.role) {
                        continue;
                    }
                    let tt = crate::time::TrackTimes::new(&self.doc, t, ctx).indexed(&index);
                    let lyric: Vec<usize> = (0..t.lines.len())
                        .filter(|&i| t.lines[i].kind == LineKind::Lyric)
                        .collect();
                    for pair in lyric.windows(2) {
                        let (a, b) = (pair[0], pair[1]);
                        let (Some(end), Some(start)) = (tt.line_end(a), tt.line_start(b)) else {
                            continue;
                        };
                        // 和驗證的 track.overlap 同一套判斷（同時開始的兩行不算）
                        if end <= start || tt.line_start(a) == tt.line_start(b) {
                            continue;
                        }
                        let l = &t.lines[a];
                        // 只改明寫的行尾；行尾提早到比這一行最後一個單位的開始還早時不改
                        let last = (0..l.words.len()).filter_map(|w| tt.word_start(a, w)).max();
                        let reason = if l.end.is_none() {
                            Some("not_line_end")
                        } else if last.is_some_and(|s| s >= start) {
                            Some("too_close")
                        } else {
                            None
                        };
                        let default = if end - start <= END_OVERLAP_MAX_MS {
                            Fix::Apply
                        } else {
                            Fix::Skip
                        };
                        let c = if reason.is_none() {
                            choice(items.len(), default)
                        } else {
                            Fix::Skip
                        };
                        let c = if c == Fix::Apply {
                            Fix::Apply
                        } else {
                            Fix::Skip
                        };
                        if c == Fix::Apply {
                            let to = start - offset;
                            let line = &mut doc.tracks[ti].lines[a];
                            line.end = ms(to);
                            // 單位明寫的結束晚於新的行尾：一起收到行尾
                            for w in &mut line.words {
                                if w.end.is_some_and(|e| i64::from(e.get()) > to) {
                                    w.end = ms(to);
                                }
                            }
                            changed.insert((ti, l.id));
                        }
                        items.push(TidyItem {
                            track: t.id,
                            line: l.id,
                            word: None,
                            reading: false,
                            text: l.words.last().map(|w| w.text.clone()).unwrap_or_default(),
                            time: Some(end),
                            before2: None,
                            before1: None,
                            after1: Some(start),
                            to: (c == Fix::Apply).then_some(start),
                            this_to: None,
                            prev_to: None,
                            head: false,
                            choice: c,
                            reason,
                        });
                    }
                }
            }
            TidyKind::ZeroGap | TidyKind::Order => {
                let seqs = timecheck::sequences(&self.doc, Self::tidy_ctx(audio_ms));
                for seq in &seqs {
                    if !tidy_tracks(kind, self.doc.tracks[seq.track].role) {
                        continue;
                    }
                    let want = if kind == TidyKind::ZeroGap {
                        Finding::ZeroGap
                    } else {
                        Finding::NonMonotonic
                    };
                    let mut w = Work {
                        seq,
                        v: seq
                            .points
                            .iter()
                            .map(|p| Some(i64::from(p.ms.get())))
                            .collect(),
                    };
                    let track = &self.doc.tracks[seq.track];
                    for &(i, f) in &seq.findings {
                        if f != want {
                            continue;
                        }
                        let p = seq.points[i];
                        let line = &track.lines[p.li];
                        let word = match p.slot {
                            Slot::WordStart(k) | Slot::Reading(k, _, _) => Some(k),
                            _ => None,
                        };
                        let text = word
                            .and_then(|k| line.words.get(k))
                            .map(|x| x.text.clone())
                            .unwrap_or_default();
                        let mut item = TidyItem {
                            track: track.id,
                            line: line.id,
                            word,
                            reading: seq.reading,
                            text,
                            time: w.v[i].map(eff),
                            before2: None,
                            before1: None,
                            after1: None,
                            to: None,
                            this_to: None,
                            prev_to: None,
                            head: false,
                            choice: Fix::Skip,
                            reason: None,
                        };
                        let k = items.len();
                        let Some(a) = w.prev(i) else {
                            item.reason = Some("resolved");
                            items.push(item);
                            continue;
                        };
                        let (Some(va), Some(vb)) = (w.v[a], w.v[i]) else {
                            item.reason = Some("resolved");
                            items.push(item);
                            continue;
                        };
                        if kind == TidyKind::ZeroGap {
                            // 前一個（連同同值的行頭）回推 offset
                            let ga = w.group_back(a);
                            let z = w.prev(ga[0]);
                            item.before2 = z.and_then(|z| w.v[z]).map(eff);
                            item.before1 = Some(eff(va));
                            item.head = ga.len() > 1;
                            let p = seq.points[a];
                            item.word = match p.slot {
                                Slot::WordStart(k) | Slot::Reading(k, _, _) => Some(k),
                                _ => None,
                            };
                            let al = &track.lines[p.li];
                            item.line = al.id;
                            item.text = item
                                .word
                                .and_then(|k| al.words.get(k))
                                .map(|x| x.text.clone())
                                .unwrap_or_default();
                            item.time = Some(eff(va));
                            item.after1 = Some(eff(vb));
                            if va != vb {
                                item.reason = Some("resolved");
                                items.push(item);
                                continue;
                            }
                            let new = va - stall.offset_ms;
                            let ok = new >= 0
                                && eff(new) >= 0
                                && z.and_then(|z| w.v[z]).is_none_or(|vz| new > vz);
                            if !ok {
                                item.reason = Some("not_later");
                                items.push(item);
                                continue;
                            }
                            let c = choice(k, Fix::Apply);
                            if c == Fix::Apply {
                                for &g in &ga {
                                    w.v[g] = Some(new);
                                }
                                item.to = Some(eff(new));
                                item.choice = Fix::Apply;
                            }
                            items.push(item);
                            continue;
                        }
                        // 修復逆序
                        if vb >= va {
                            item.reason = Some("resolved");
                            items.push(item);
                            continue;
                        }
                        let gb = w.group_forward(i);
                        let ga = w.group_back(a);
                        let c_ix = w.next(*gb.last().unwrap_or(&i));
                        let z = w.prev(ga[0]);
                        let vc = c_ix.and_then(|c| w.v[c]);
                        let vz = z.and_then(|z| w.v[z]);
                        item.before2 = vz.map(eff);
                        item.before1 = Some(eff(va));
                        item.after1 = vc.map(eff);
                        item.head = gb.len() > 1 || ga.len() > 1;
                        let this_to = vc.and_then(|vc| midpoint(va, vc));
                        let prev_to = vz.and_then(|vz| midpoint(vz, vb));
                        item.this_to = this_to.map(eff);
                        item.prev_to = prev_to.map(eff);
                        // 預設：改這一個 → 改前一個 → 不處理（PV-23）
                        let default = if this_to.is_some() {
                            Fix::This
                        } else if prev_to.is_some() {
                            Fix::Prev
                        } else {
                            item.reason = Some("unfixable");
                            Fix::Skip
                        };
                        let c = match choice(k, default) {
                            Fix::This if this_to.is_some() => Fix::This,
                            Fix::Prev if prev_to.is_some() => Fix::Prev,
                            Fix::Clear => Fix::Clear,
                            _ => Fix::Skip,
                        };
                        match c {
                            Fix::This => {
                                for &g in &gb {
                                    w.v[g] = this_to;
                                }
                                item.to = this_to.map(eff);
                            }
                            Fix::Prev => {
                                for &g in &ga {
                                    w.v[g] = prev_to;
                                }
                                item.to = prev_to.map(eff);
                            }
                            Fix::Clear => {
                                for &g in &gb {
                                    w.v[g] = None;
                                }
                            }
                            _ => {}
                        }
                        item.choice = c;
                        items.push(item);
                    }
                    // 工作值寫回複本
                    for (k, p) in seq.points.iter().enumerate() {
                        let v = w.v[k];
                        if v != Some(i64::from(p.ms.get())) {
                            let l = &mut doc.tracks[seq.track].lines[p.li];
                            p.slot.set(l, v.and_then(ms));
                            changed.insert((seq.track, l.id));
                        }
                    }
                }
            }
            TidyKind::StallFill => {
                let runs = self.stall_candidates(scope, &stall)?;
                let mut next = doc.next_id.get();
                // 同一行從後面的單位做起（切開會讓後面的索引往後挪）
                let mut todo: Vec<(usize, &StallRun, Ms)> = Vec::new();
                for (k, r) in runs.iter().enumerate() {
                    let line = &self.doc.tracks[r.ti].lines[r.li];
                    let c = if r.reason.is_none() && r.fill.is_some() {
                        choice(k, Fix::Apply)
                    } else {
                        Fix::Skip
                    };
                    let c = if c == Fix::Apply {
                        Fix::Apply
                    } else {
                        Fix::Skip
                    };
                    if c == Fix::Apply
                        && let Some(f) = r.fill.and_then(ms)
                    {
                        todo.push((k, r, f));
                    }
                    items.push(TidyItem {
                        track: self.doc.tracks[r.ti].id,
                        line: line.id,
                        word: Some(r.unit),
                        reading: false,
                        text: r.text.clone(),
                        time: None,
                        before2: None,
                        before1: r.prev.map(eff),
                        after1: Some(eff(r.next)),
                        to: if c == Fix::Apply {
                            r.fill.map(eff)
                        } else {
                            None
                        },
                        this_to: None,
                        prev_to: None,
                        head: false,
                        choice: c,
                        reason: r.reason,
                    });
                }
                todo.sort_by_key(|(_, r, _)| (r.ti, r.li, std::cmp::Reverse(r.unit)));
                for (_, r, f) in todo {
                    let l = &mut doc.tracks[r.ti].lines[r.li];
                    if r.split == 0 {
                        l.words[r.unit].start = Some(f);
                    } else {
                        let id = Id::new(next).unwrap_or(doc.next_id);
                        next = next.saturating_add(1);
                        split_for_fill(l, r.unit, r.split, f, id);
                    }
                    changed.insert((r.ti, l.id));
                }
                doc.next_id = Id::new(next).unwrap_or(doc.next_id);
            }
        }
        if items.is_empty() {
            return Err(TidyRefusal::Nothing);
        }
        for &(ti, id) in &changed {
            if let Some(l) = doc.tracks[ti].lines.iter_mut().find(|l| l.id == id) {
                l.raw = None;
            }
        }
        crate::edit::groups::sort_by_groups(&mut doc);
        let ctx = Self::tidy_ctx(audio_ms);
        let before: BTreeSet<_> = timecheck::check_times(&self.doc, ctx)
            .iter()
            .map(issue_key)
            .collect();
        let issues: Vec<Diagnostic> = timecheck::check_times(&doc, ctx)
            .into_iter()
            .filter(|d| !before.contains(&issue_key(d)))
            .collect();
        let changes = items
            .iter()
            .filter(|x| !matches!(x.choice, Fix::Skip))
            .count();
        let plan = TidyPlan {
            revision: self.revision,
            kind,
            items,
            changes,
            lines: changed.len(),
            issues,
            doc,
        };
        self.tidy_pending = Some(plan.clone());
        Ok(plan)
    }

    /// 套用最近一次試算（修訂號要相同）；一個復原步驟。照目前的選擇沒有要改的時回 `Nothing`。
    pub fn tidy_commit(&mut self, revision: u64) -> Result<super::ChangeSet, TidyRefusal> {
        let plan = self.tidy_pending.take().ok_or(TidyRefusal::Stale)?;
        if plan.revision != revision || self.revision != revision {
            return Err(TidyRefusal::Stale);
        }
        if plan.changes == 0 {
            return Err(TidyRefusal::Nothing);
        }
        let patches = history::diff(&self.doc, &plan.doc);
        let lines: Vec<Id> = patches
            .iter()
            .flat_map(|p| p.lines.iter().map(|x| x.0))
            .collect();
        let reordered = patches.iter().any(|p| p.order.is_some());
        // 複本是同一個修訂號做的：next_id 只會往前（新的單位 id 不進修補，ir-reference §8）
        self.doc = plan.doc;
        let sel: Selection = self.selection;
        self.history.push(Step {
            label: StepLabel {
                kind: match plan.kind {
                    TidyKind::AlignHeads => "align_heads",
                    TidyKind::ZeroGap => "fix_zero_gap",
                    TidyKind::Order => "fix_order",
                    TidyKind::StallFill => "stall_fill",
                    TidyKind::EndOverlap => "fix_end_overlap",
                },
                at: None,
                value: Some(i64::try_from(plan.changes).unwrap_or(0)),
                count: plan.lines,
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
        Ok(self.change_set(lines, reordered))
    }

    /// 全曲偏移的預覽（新值是 IR 的方向：正值＝延後；ir-reference §5.4）。
    pub fn offset_preview(
        &self,
        new: i64,
        audio_ms: Option<i64>,
    ) -> Result<OffsetPreview, TidyRefusal> {
        if OffsetMs::try_from(new).is_err() {
            return Err(TidyRefusal::OutOfRange);
        }
        let mut negative = 0;
        let mut beyond = 0;
        let mut doc = self.doc.clone();
        crate::time::for_each_time(&mut doc, |v, _| {
            if let Some(m) = v {
                let e = i64::from(m.get()) + new;
                if e < 0 {
                    negative += 1;
                }
                if audio_ms.is_some_and(|len| e > len) {
                    beyond += 1;
                }
            }
        });
        let family = match (
            self.doc.meta.offset.as_ref().map(|o| o.origin),
            self.doc.source.as_ref().map(|s| s.format.as_str()),
        ) {
            (Some(OffsetOrigin::Spec), _) | (_, Some("spec")) => Some(true),
            (Some(OffsetOrigin::Lrc), _) | (_, Some("a2" | "dot" | "simple") | None) => Some(false),
            _ => None,
        };
        let written = family.map(|spec| {
            if spec {
                format!("@Offset={new}")
            } else if new == 0 {
                "[offset:0]".to_owned()
            } else if new < 0 {
                format!("[offset:+{}]", -new)
            } else {
                format!("[offset:-{new}]")
            }
        });
        Ok(OffsetPreview {
            old: offset_of(&self.doc),
            new,
            written: (new != 0).then_some(written).flatten(),
            negative,
            beyond,
        })
    }

    /// 改全曲偏移（只改 Meta.offset、不動任何標籤；0＝拿掉偏移）；一個復原步驟，畫面整份重排。
    pub fn set_offset(&mut self, new: i64) -> Result<super::ChangeSet, TidyRefusal> {
        if self.read_only().is_some() {
            return Err(TidyRefusal::ReadOnly);
        }
        let value = OffsetMs::try_from(new).map_err(|_| TidyRefusal::OutOfRange)?;
        if new == offset_of(&self.doc) {
            return Err(TidyRefusal::Nothing);
        }
        let before = self.doc.meta.clone();
        // 0＝拿掉偏移（PV-25）
        self.doc.meta.offset = if new == 0 {
            None
        } else {
            Some(Offset {
                ms: value,
                origin: before
                    .offset
                    .as_ref()
                    .map_or(OffsetOrigin::Other, |o| o.origin),
                raw: None,
            })
        };
        let after = self.doc.meta.clone();
        let sel = self.selection;
        self.history.push(Step {
            label: StepLabel {
                kind: "set_offset",
                at: None,
                value: Some(new),
                count: 0,
            },
            patches: Vec::new(),
            meta: Some(Box::new((before, after))),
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
        Ok(self.change_set(Vec::new(), true))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::edit::open::{OpenRequest, open_lyrics};

    #[test]
    fn a_time_only_reading_follows_the_head_when_a_symbol_is_split_off() {
        // 「へ！」上的只存時間的讀音：切出「！」之後縮成「へ」（顯示時才會被當成只存時間、不畫成ルビ）
        use crate::ir::{Base, Reading, Segment};
        let mut d = session("[00:01.00]<00:01.00>へ！<00:01.40>漢<00:02.00>\n")
            .document()
            .clone();
        let line = &mut d.tracks[0].lines[0];
        line.words[0].readings = vec![Reading {
            text: "へ！".into(),
            base: None,
            span: 1,
            segments: vec![Segment {
                text: "へ！".into(),
                start: Ms::new(1000),
            }],
        }];
        line.words[1].readings = vec![Reading {
            text: "かん".into(),
            base: None,
            span: 1,
            segments: Vec::new(),
        }];
        let next = d.next_id;
        split_for_fill(line, 0, "へ".len(), Ms::new(1300).unwrap(), next);
        let w = &line.words[0];
        assert_eq!(w.text, "へ");
        assert_eq!(w.readings[0].text, "へ");
        assert_eq!(w.readings[0].base, None);
        assert_eq!(w.readings[0].segments.len(), 1);
        assert_eq!(w.readings[0].segments[0].text, "へ");
        assert_eq!(line.words[1].text, "！");
        assert!(line.words[1].readings.is_empty());
        // 真正的讀音不動
        assert_eq!(line.words[2].readings[0].text, "かん");
        let _ = Base { from: 0, to: 1 };
    }
    use crate::plugins::host::{Host, NoCalls};
    use crate::settings::Settings;

    fn session(text: &str) -> Session {
        let calls = NoCalls;
        let host = Host::new(std::iter::empty(), &calls);
        let opened = open_lyrics(
            &host,
            &Settings::default(),
            &OpenRequest {
                bytes: text.as_bytes().to_vec(),
                ext: "lrc".into(),
                ..OpenRequest::default()
            },
        )
        .unwrap();
        Session::from_opened(opened, text.as_bytes().to_vec())
    }

    fn line_times(s: &Session, k: usize) -> Vec<Option<u32>> {
        let l = &s.document().main_track().unwrap().lines[k];
        let mut v = vec![l.start.map(Ms::get)];
        v.extend(l.words.iter().map(|w| w.start.map(Ms::get)));
        v.push(l.end.map(Ms::get));
        v
    }

    fn texts(s: &Session, k: usize) -> Vec<String> {
        s.document().main_track().unwrap().lines[k]
            .words
            .iter()
            .map(|w| w.text.clone())
            .collect()
    }

    fn plan(s: &mut Session, kind: TidyKind, choices: &[Fix]) -> TidyPlan {
        s.tidy_plan(kind, TidyScope::All, choices, StallOptions::default(), None)
            .unwrap()
    }

    #[test]
    fn align_heads_defaults_to_the_later_heads_and_undoes() {
        let mut s = session(
            "[00:05.00]<00:01.00>あ<00:01.50>い<00:02.00>\n[00:02.50]<00:03.00>う<00:03.50>\n",
        );
        let p = plan(&mut s, TidyKind::AlignHeads, &[]);
        assert_eq!(p.items.len(), 2);
        // 晚於第一個單位的預設勾、早於的不勾
        assert_eq!(
            (p.items[0].choice, p.items[1].choice),
            (Fix::Apply, Fix::Skip)
        );
        assert_eq!(p.changes, 1);
        s.tidy_commit(p.revision).unwrap();
        assert_eq!(line_times(&s, 0)[0], Some(1000));
        assert_eq!(line_times(&s, 1)[0], Some(2500));
        s.undo().unwrap();
        assert_eq!(line_times(&s, 0)[0], Some(5000));
        assert!(!s.dirty());
        // 兩個都勾
        let p = plan(&mut s, TidyKind::AlignHeads, &[Fix::Apply, Fix::Apply]);
        s.tidy_commit(p.revision).unwrap();
        assert_eq!(line_times(&s, 1)[0], Some(3000));
        // 都對齊了：沒有要整理的
        assert_eq!(
            s.tidy_plan(
                TidyKind::AlignHeads,
                TidyScope::All,
                &[],
                StallOptions::default(),
                None
            )
            .unwrap_err(),
            TidyRefusal::Nothing
        );
    }

    #[test]
    fn end_overlap_pulls_the_line_end_back_to_the_next_head() {
        // 第一行的行尾 2.05 蓋到第二行的 2.00（小重疊，預設勾）；第二行的行尾 4.50 蓋到第三行的 4.00
        // （500 ms，預設不勾）
        let mut s = session(
            "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.05>
[00:02.00]<00:02.00>う<00:03.00>え<00:04.50>
[00:04.00]<00:04.00>お<00:05.00>
",
        );
        let p = plan(&mut s, TidyKind::EndOverlap, &[]);
        assert_eq!(p.items.len(), 2);
        assert_eq!(
            (p.items[0].choice, p.items[1].choice),
            (Fix::Apply, Fix::Skip)
        );
        assert_eq!((p.items[0].time, p.items[0].to), (Some(2050), Some(2000)));
        assert_eq!(p.changes, 1);
        s.tidy_commit(p.revision).unwrap();
        let end = |s: &Session| s.document().tracks[0].lines[0].end.map(|m| m.get());
        assert_eq!(end(&s), Some(2000));
        s.undo().unwrap();
        assert_eq!(end(&s), Some(2050));
        // 第二處也勾：照選擇改
        let p = plan(&mut s, TidyKind::EndOverlap, &[Fix::Apply, Fix::Apply]);
        assert_eq!(p.changes, 2);
    }

    #[test]
    fn zero_gap_pushes_the_earlier_one_back() {
        // 「あ」的後面兩個相同的 2.000（空白與「い」）；第二行的「え」和行尾同值，回推後不晚於前一個
        let mut s = session(
            "[00:01.00]<00:01.00>あ<00:02.00> <00:02.00>い<00:03.00>\n[00:04.00]<00:04.00>う<00:04.05>え<00:04.05>\n",
        );
        let p = plan(&mut s, TidyKind::ZeroGap, &[]);
        assert_eq!(p.items.len(), 2);
        assert_eq!(p.items[0].to, Some(1925));
        assert_eq!(p.items[1].reason, Some("not_later"));
        assert_eq!(p.changes, 1);
        s.tidy_commit(p.revision).unwrap();
        assert_eq!(
            line_times(&s, 0),
            vec![Some(1000), Some(1000), Some(1925), Some(2000), Some(3000)]
        );
        // 和行頭同值的第一個單位：連同行頭一起回推
        let mut s = session("[00:01.00]<00:01.00>あ<00:01.00>い<00:02.00>\n");
        let p = plan(&mut s, TidyKind::ZeroGap, &[]);
        assert!(p.items[0].head);
        s.tidy_commit(p.revision).unwrap();
        assert_eq!(
            line_times(&s, 0),
            vec![Some(925), Some(925), Some(1000), Some(2000)]
        );
    }

    #[test]
    fn fix_order_offers_this_or_prev_and_never_sorts() {
        // 「う」比「い」早（1.200 < 1.500）：改這一個＝「い」與「え」的中點
        let mut s =
            session("[00:01.00]<00:01.00>あ<00:01.50>い<00:01.20>う<00:02.00>え<00:03.00>\n");
        let p = plan(&mut s, TidyKind::Order, &[]);
        assert_eq!(p.items.len(), 1);
        let it = &p.items[0];
        assert_eq!((it.this_to, it.prev_to), (Some(1750), Some(1100)));
        assert_eq!(it.choice, Fix::This);
        // 改前一個
        let p = plan(&mut s, TidyKind::Order, &[Fix::Prev]);
        s.tidy_commit(p.revision).unwrap();
        assert_eq!(
            line_times(&s, 0),
            vec![
                Some(1000),
                Some(1000),
                Some(1100),
                Some(1200),
                Some(2000),
                Some(3000)
            ]
        );
        assert_eq!(texts(&s, 0), ["あ", "い", "う", "え"]);
        s.undo().unwrap();
        // 清除
        let p = plan(&mut s, TidyKind::Order, &[Fix::Clear]);
        s.tidy_commit(p.revision).unwrap();
        assert_eq!(line_times(&s, 0)[3], None);
        // 前後都逆序、中點會零間隔：無法自動修
        let mut s = session("[00:01.00]<00:01.00>あ<00:01.001>い<00:01.000>う\n");
        let p = plan(&mut s, TidyKind::Order, &[]);
        assert!(p.items.iter().all(|x| x.reason == Some("unfixable")));
        assert_eq!(p.changes, 0);
        assert_eq!(s.tidy_commit(p.revision).unwrap_err(), TidyRefusal::Nothing);
    }

    #[test]
    fn tapping_fills_the_run_it_just_passed_in_the_same_step() {
        // P-2 的 A：蓋「い」時，前面「あ 」尾巴的空白（沒有標籤）補在「い」前 75 ms，和這一下同一個復原步驟
        use crate::edit::session::TapTarget;
        let mut s = session(
            "[00:01.00]<00:01.00>あ <00:02.00>い<00:03.00>
[00:04.00]<00:04.00>う。<00:05.00>え
",
        );
        s.tap_set_autofill(Some(StallOptions::default()));
        s.tap_enter(TapTarget::Word, true).unwrap();
        s.tap_stamp(1000, true).unwrap();
        let (_, st) = s.tap_stamp(2100, true).unwrap();
        assert_eq!(st.filled, 1);
        assert_eq!(texts(&s, 0), ["あ", " ", "い"]);
        assert_eq!(
            line_times(&s, 0),
            vec![Some(1000), Some(1000), Some(2025), Some(2100), Some(3000)]
        );
        s.undo().unwrap();
        assert_eq!(texts(&s, 0), ["あ ", "い"]);
        assert_eq!(
            line_times(&s, 0),
            vec![Some(1000), Some(1000), Some(2000), Some(3000)]
        );
        // 關掉時不補；離開打點時列出這次蓋過的行裡能補的
        let mut s = session(
            "[00:01.00]<00:01.00>あ <00:02.00>い<00:03.00>
[00:04.00]<00:04.00>う。<00:05.00>え
",
        );
        s.tap_enter(TapTarget::Word, true).unwrap();
        s.tap_stamp(1000, true).unwrap();
        let (_, st) = s.tap_stamp(2100, true).unwrap();
        assert_eq!(st.filled, 0);
        assert_eq!(s.tap_touched(), 1);
        let p = s
            .tidy_plan(
                TidyKind::StallFill,
                TidyScope::Tapped,
                &[],
                StallOptions::default(),
                None,
            )
            .unwrap();
        assert_eq!(
            p.items.iter().map(|x| x.text.as_str()).collect::<Vec<_>>(),
            [" "]
        );
        // 既有的標籤不動：已經有時間的空白不會被改
        let mut s = session(
            "[00:01.00]<00:01.00>あ<00:01.50> <00:02.00>い<00:03.00>
",
        );
        s.tap_set_autofill(Some(StallOptions::default()));
        s.tap_enter(TapTarget::Word, true).unwrap();
        s.tap_stamp(1000, true).unwrap();
        s.tap_stamp(1500, true).unwrap();
        let (_, st) = s.tap_stamp(2100, true).unwrap();
        assert_eq!(st.filled, 0);
        assert_eq!(line_times(&s, 0)[2], Some(1500));
    }

    #[test]
    fn restamping_recomputes_what_was_filled_automatically() {
        // 重打「い」時，之前照它自動補的空白跟著重算（同一步）；你手動改過的不再動
        use crate::edit::actions::TimeAction;
        use crate::edit::selection::Station;
        use crate::edit::session::TapTarget;
        let mut s = session(
            "[00:01.00]<00:01.00>あ <00:02.00>い<00:03.00>
",
        );
        let t = s.document().main_track().unwrap().id;
        let l0 = s.document().main_track().unwrap().lines[0].id;
        s.tap_set_autofill(Some(StallOptions::default()));
        s.tap_enter(TapTarget::Word, true).unwrap();
        s.tap_stamp(1000, true).unwrap();
        s.tap_stamp(2100, true).unwrap();
        assert_eq!(
            line_times(&s, 0),
            vec![Some(1000), Some(1000), Some(2025), Some(2100), Some(3000)]
        );
        // 重打「い」：空白照新的那一下重算
        s.tap_click(Selection::at(t, l0, Station::Unit(2))).unwrap();
        let (_, st) = s.tap_stamp(2500, true).unwrap();
        assert_eq!(st.filled, 1);
        assert_eq!(texts(&s, 0), ["あ", " ", "い"]);
        assert_eq!(line_times(&s, 0)[2..4], [Some(2425), Some(2500)]);
        // 一次復原回到上一下的樣子
        s.undo().unwrap();
        assert_eq!(line_times(&s, 0)[2..4], [Some(2025), Some(2100)]);
        // 手動微調過空白：之後重打「い」不再動它
        s.tap_click(Selection::at(t, l0, Station::Unit(1))).unwrap();
        s.apply_time(TimeAction::Nudge {
            station: Station::Unit(1),
            delta: 10,
        })
        .unwrap();
        s.tap_click(Selection::at(t, l0, Station::Unit(2))).unwrap();
        let (_, st) = s.tap_stamp(2600, true).unwrap();
        assert_eq!(st.filled, 0);
        assert_eq!(line_times(&s, 0)[2..4], [Some(2035), Some(2600)]);
    }

    #[test]
    fn cursor_moves_past_a_unit_split_for_the_fill() {
        // 補時間切開了游標前面的單位（「あ、」→「あ」「、」）：游標要到真正的下一個字「う」，
        // 不能指回剛蓋的「い」（每打一下都要點回下一個字）
        use crate::edit::selection::Station;
        use crate::edit::session::TapTarget;
        let mut s = session(
            "[00:01.00]<00:01.00>あ、<00:02.00>い<00:02.50>う<00:03.00>
",
        );
        s.tap_set_autofill(Some(StallOptions::default()));
        s.tap_enter(TapTarget::Word, true).unwrap();
        s.tap_stamp(1000, true).unwrap();
        let (_, st) = s.tap_stamp(2100, true).unwrap();
        assert_eq!(st.filled, 1);
        assert_eq!(texts(&s, 0), ["あ", "、", "い", "う"]);
        assert_eq!(st.at.station, Station::Unit(2), "蓋到的是「い」");
        assert_eq!(s.selection.station, Station::Unit(3), "游標在「う」");
        let (_, st) = s.tap_stamp(2600, true).unwrap();
        assert_eq!(st.at.station, Station::Unit(3));
        assert_eq!(line_times(&s, 0)[4], Some(2600), "「う」蓋到 2600");
    }

    #[test]
    fn half_width_tag_characters_are_never_stall_runs() {
        // P-3：半形的 [ ] < > 不當成停留字元
        use crate::segment::{Sound, sounds};
        let k: Vec<Sound> = sounds("a[b]<c>").into_iter().map(|x| x.1).collect();
        assert_eq!(
            k,
            [
                Sound::Voiced,
                Sound::TagLike,
                Sound::Voiced,
                Sound::TagLike,
                Sound::TagLike,
                Sound::Voiced,
                Sound::TagLike
            ]
        );
    }

    #[test]
    fn stall_fill_only_fills_untagged_runs() {
        // 「あ 」的空白沒有標籤（附著在「あ」）；「い」後面的「、」有自己的標籤（不動）；行尾的「。」補在行尾前
        let mut s =
            session("[00:01.00]<00:01.00>あ <00:02.00>い<00:02.50>、<00:02.60>う。<00:04.00>\n");
        let p = plan(&mut s, TidyKind::StallFill, &[]);
        let filled: Vec<(&str, Option<i64>)> =
            p.items.iter().map(|x| (x.text.as_str(), x.to)).collect();
        assert_eq!(filled, [(" ", Some(1925)), ("。", Some(3925))]);
        s.tidy_commit(p.revision).unwrap();
        assert_eq!(texts(&s, 0), ["あ", " ", "い", "、", "う", "。"]);
        assert_eq!(
            line_times(&s, 0),
            vec![
                Some(1000),
                Some(1000),
                Some(1925),
                Some(2000),
                Some(2500),
                Some(2600),
                Some(3925),
                Some(4000)
            ]
        );
        // id 不重複
        let ids: BTreeSet<Id> = s.document().main_track().unwrap().lines[0]
            .words
            .iter()
            .map(|w| w.id)
            .collect();
        assert_eq!(ids.len(), 6);
        s.undo().unwrap();
        assert_eq!(texts(&s, 0), ["あ ", "い", "、", "う。"]);
        // 間隔比 offset 小：補在中點；中點也不行就跳過
        let mut s = session("[00:01.00]<00:01.00>あ <00:01.05>い<00:01.051>う <00:01.052>え\n");
        let p = plan(&mut s, TidyKind::StallFill, &[]);
        assert_eq!(p.items[0].to, Some(1025));
        assert_eq!(p.items[1].reason, Some("too_close"));
        // 促音預設不算
        let mut s = session("[00:01.00]<00:01.00>あっ<00:02.00>い<00:03.00>\n");
        assert_eq!(
            s.tidy_plan(
                TidyKind::StallFill,
                TidyScope::All,
                &[],
                StallOptions::default(),
                None
            )
            .unwrap_err(),
            TidyRefusal::Nothing
        );
        let p = s
            .tidy_plan(
                TidyKind::StallFill,
                TidyScope::All,
                &[],
                StallOptions {
                    sokuon: true,
                    ..StallOptions::default()
                },
                None,
            )
            .unwrap();
        assert_eq!(p.items[0].to, Some(1925));
        // 只有行頭時間的行跳過
        let mut s = session("[00:01.00]あ い\n[00:03.00]う\n");
        assert_eq!(
            s.tidy_plan(
                TidyKind::StallFill,
                TidyScope::All,
                &[],
                StallOptions::default(),
                None
            )
            .unwrap_err(),
            TidyRefusal::Nothing
        );
    }

    #[test]
    fn stall_reminders_use_the_gap_threshold() {
        let s = session("[00:01.00]<00:01.00>あ <00:01.10>い　<00:03.00>う\n");
        let d = s.stall_reminders(&StallOptions::default(), 200);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].code, "stall.untagged");
    }

    #[test]
    fn spaces_between_words_are_not_reported() {
        let count = |text: &str| {
            session(text)
                .stall_reminders(&StallOptions::default(), 200)
                .len()
        };
        // 英文、韓文的單字之間：每個單字後面都有空格，不是停頓
        assert_eq!(
            count(
                "[00:01.00]<00:01.00>Hello <00:02.00>my <00:03.00>2 <00:04.00>friends<00:05.00>\n"
            ),
            0
        );
        assert_eq!(
            count("[00:01.00]<00:01.00>사랑해 <00:02.00>너를<00:03.00>\n"),
            0
        );
        assert_eq!(
            count("[00:01.00]<00:01.00>singin' <00:02.00>in<00:03.00>\n"),
            0
        );
        // 標點、全形空格、兩個空格、旁邊是假名或漢字：照舊提醒
        assert_eq!(
            count("[00:01.00]<00:01.00>Hello, <00:02.00>world<00:03.00>\n"),
            1
        );
        assert_eq!(
            count("[00:01.00]<00:01.00>Hello　<00:02.00>world<00:03.00>\n"),
            1
        );
        assert_eq!(
            count("[00:01.00]<00:01.00>Hello  <00:02.00>world<00:03.00>\n"),
            1
        );
        assert_eq!(
            count("[00:01.00]<00:01.00>愛 <00:02.00>love <00:03.00>歌<00:04.00>\n"),
            2
        );
        // 要補的時候照樣補得了
        let mut s = session("[00:01.00]<00:01.00>Hello <00:02.00>world<00:03.00>\n");
        let p = s
            .tidy_plan(
                TidyKind::StallFill,
                TidyScope::All,
                &[],
                StallOptions::default(),
                None,
            )
            .unwrap();
        assert_eq!(p.items.len(), 1);
    }

    #[test]
    fn offset_changes_only_the_meta_and_undoes() {
        let mut s = session("[offset:+500]\n[00:01.00]<00:01.00>あ<00:02.00>\n");
        assert_eq!(offset_of(s.document()), -500);
        let p = s.offset_preview(-1200, None).unwrap();
        assert_eq!(p.written.as_deref(), Some("[offset:+1200]"));
        assert_eq!(p.negative, 2);
        s.set_offset(250).unwrap();
        assert_eq!(offset_of(s.document()), 250);
        assert_eq!(line_times(&s, 0)[0], Some(1000));
        s.undo().unwrap();
        assert_eq!(offset_of(s.document()), -500);
        assert!(!s.dirty());
        s.set_offset(0).unwrap();
        assert!(s.document().meta.offset.is_none());
        assert_eq!(s.set_offset(0).unwrap_err(), TidyRefusal::Nothing);
    }
}
