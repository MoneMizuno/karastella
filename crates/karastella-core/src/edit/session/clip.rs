//! 剪下、複製、貼上（ir-reference §11；studio-ui §1.9、§2.2「編輯」）。
//!
//! - **複製什麼**：範圍在一行裡、沒有蓋滿整行 → 那幾個單位；沒有範圍、選在單位上 → 那一個單位；其餘（選在行頭、
//!   範圍跨行或蓋滿整行）→ 範圍裡的整行（PV-28）。複製主軌的行時，會跟著一起刪除的配對行（翻譯、羅馬字，以及沒有
//!   自己時間的同時歌詞行，ir-reference §8）放進 `tracks`。
//! - **剪貼簿**：IR 片段（`ir.schema.json` 的 `fragment`，只給本程式貼上）、純文字、A2 文字（偏移換算進時間）。
//! - **剪下**：畫面先複製，再刪除——行用「刪除行」（範圍裡的每一行，配對行照 §8），單位用原地改字拿掉那幾個字。
//! - **貼上**（片段）：一律重新發號；時間照兩邊的偏移換成目標的標籤座標（貼上的是你看到的時間），換完是負的就不貼；
//!   演唱者照名稱併入。
//!   - 行：插在選取的那一行之後（非主軌時連同它後面沒配對也沒時間的行），同一條軌；沒有選取時接在主軌最後。
//!     貼在主軌時，配對行照軌的種類、語言、名稱對回各軌；對不到就新增一條同樣設定的軌，先給你看。
//!     貼在非主軌時新行不配對，片段裡的配對行不貼（配對只能指向主軌），先給你看。之後照組排好（studio-ui §1.9）。
//!   - 單位：插在選取的單位後面（選在行頭時插在最前面）；翻譯、羅馬字軌的行不插單位。
//! - **貼上**（外面來的文字）：照格式偵測讀（LRC 系列、字幕格式；認不出時當成沒有時間的 LRC），主軌的行當成片段的行貼上；
//!   沒有逐字時間的行照切分規則切。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::Session;
use super::lines::{LineItem, LinePlan, LineRefusal};
use crate::edit::groups;
use crate::edit::seg;
use crate::edit::selection::{Selection, Station};
use crate::formats::FormatId;
use crate::ir::{
    Document, IR_VERSION, Id, Line, LineKind, Ms, Offset, OffsetMs, OffsetOrigin, Singer, Track,
    TrackRole, Word,
};
use crate::segment::Rules;
use crate::time::offset_of;

/// 剪貼簿片段（ir-reference §11）。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Fragment {
    ir_version: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    lines: Vec<Line>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    words: Vec<Word>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tracks: Vec<Track>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    singers: Vec<Singer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    offset_ms: Option<i32>,
    /// 複製單位時那一行的假名行時間（貼到另一種的行時換寫法）；沒有時（舊的剪貼簿）照讀音推：從第一個字起的讀音有存第一段
    /// 的時間就是獨立，否則是共用
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reading_timing: Option<crate::ir::ReadingTiming>,
}

/// 複製的結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clip {
    /// IR 片段（JSON）
    pub json: String,
    /// 純文字（一行一行；單位就是接起來的文字）
    pub text: String,
    /// A2 文字（寫不出時是空的）
    pub lrc: String,
    /// 複製了幾行（單位時 0）、幾個單位（行時 0）
    pub lines: usize,
    pub words: usize,
}

/// 選取是哪一種：整行（軌索引, 行索引）或一行裡的單位（軌索引, 行索引, 第一個, 最後一個）。
enum Target {
    Lines(usize, Vec<usize>),
    Words(usize, usize, usize, usize),
}

fn text_of(l: &Line) -> String {
    l.words.iter().map(|w| w.text.as_str()).collect()
}

/// 這一行有沒有存下來的時間。
fn has_own_time(l: &Line) -> bool {
    l.start.is_some()
        || l.end.is_some()
        || l.reading_end.is_some()
        || l.words.iter().any(|w| {
            w.start.is_some()
                || w.end.is_some()
                || w.readings
                    .iter()
                    .any(|r| r.segments.iter().any(|s| s.start.is_some()))
        })
}

/// 一行裡每個存下來的時間（含讀音）都照 `f` 換；有一個換不了（負的或超出上限）就回 false。
fn shift_line(l: &mut Line, delta: i64) -> bool {
    let mut ok = true;
    let mut f = |v: &mut Option<Ms>| {
        if let Some(m) = *v {
            match u32::try_from(i64::from(m.get()) + delta)
                .ok()
                .and_then(Ms::new)
            {
                Some(n) => *v = Some(n),
                None => ok = false,
            }
        }
    };
    f(&mut l.start);
    f(&mut l.end);
    f(&mut l.reading_end);
    for w in &mut l.words {
        shift_word(w, &mut f);
    }
    if let Some(r) = &mut l.reading_unaligned {
        for s in &mut r.segments {
            f(&mut s.start);
        }
    }
    ok
}

fn shift_word(w: &mut Word, f: &mut impl FnMut(&mut Option<Ms>)) {
    f(&mut w.start);
    f(&mut w.end);
    for r in &mut w.readings {
        for s in &mut r.segments {
            f(&mut s.start);
        }
    }
}

/// 單位的跨單位讀音不能跨出片段：縮到片段裡（親文字範圍跟著拿掉，整段當親文字；ir-reference §11）。
/// 縮完的讀音從第一個字起：在共用主行時間的行上，第一段的開始就是單位的開始，不另存（IR 結構規則）。
fn clamp_readings(words: &mut [Word], timing: Option<crate::ir::ReadingTiming>) {
    let n = words.len();
    for (k, w) in words.iter_mut().enumerate() {
        for r in &mut w.readings {
            let span = usize::try_from(r.span.max(1)).unwrap_or(1);
            if k + span > n {
                r.span = u32::try_from(n - k).unwrap_or(1);
                r.base = None;
                if timing == Some(crate::ir::ReadingTiming::Shared)
                    && let Some(seg) = r.segments.first_mut()
                {
                    seg.start = None;
                }
            }
        }
    }
}

impl Session {
    /// 複製、剪下作用在單位還是整行（PV-28）。
    fn clip_target(&self) -> Option<Target> {
        let (t, l) = self.selection.line?;
        let (ti, li) = self.locate(t, l)?;
        if let Some((_, spans)) = self.range_lines() {
            if let [(lid, Some((lo, hi)))] = spans.as_slice() {
                let n = self.doc.tracks[ti].lines[li].words.len();
                if !(*lo == 0 && *hi + 1 == n)
                    && let Some(k) = self.doc.tracks[ti].lines.iter().position(|x| x.id == *lid)
                {
                    return Some(Target::Words(ti, k, *lo, *hi));
                }
            }
            let lis = spans
                .iter()
                .filter_map(|(id, _)| self.doc.tracks[ti].lines.iter().position(|x| x.id == *id))
                .collect();
            return Some(Target::Lines(ti, lis));
        }
        match self.selection.station {
            Station::Unit(i) if i < self.doc.tracks[ti].lines[li].words.len() => {
                Some(Target::Words(ti, li, i, i))
            }
            _ => Some(Target::Lines(ti, vec![li])),
        }
    }

    /// 剪下時拿掉的是單位（回傳拿掉之後那一行的文字，給原地改字）；整行時 None（用「刪除行」）。
    #[must_use]
    pub fn cut_text(&self) -> Option<String> {
        match self.clip_target()? {
            Target::Words(ti, li, lo, hi) => {
                let l = &self.doc.tracks[ti].lines[li];
                Some(
                    l.words
                        .iter()
                        .enumerate()
                        .filter(|(k, _)| *k < lo || *k > hi)
                        .map(|(_, w)| w.text.as_str())
                        .collect(),
                )
            }
            Target::Lines(..) => None,
        }
    }

    /// 複製選取（沒有選取時 None）。
    #[must_use]
    pub fn copy_clip(&self) -> Option<Clip> {
        let target = self.clip_target()?;
        let offset = offset_of(&self.doc);
        let mut frag = Fragment {
            ir_version: IR_VERSION,
            offset_ms: (offset != 0).then(|| i32::try_from(offset).unwrap_or(0)),
            ..Fragment::default()
        };
        let mut lrc_doc = Document::new_empty();
        let main_id = lrc_doc.tracks[0].id;
        let (text, lines, words) = match target {
            Target::Words(ti, li, lo, hi) => {
                let l = &self.doc.tracks[ti].lines[li];
                let mut ws: Vec<Word> = l.words[lo..=hi].to_vec();
                clamp_readings(&mut ws, Some(l.reading_timing));
                frag.words.clone_from(&ws);
                frag.reading_timing = Some(l.reading_timing);
                let mut one = Line::new(Id::new(2).unwrap_or(main_id));
                one.start = ws.first().and_then(|w| w.start);
                one.words = ws;
                lrc_doc.tracks[0].lines.push(one);
                let text: String = frag.words.iter().map(|w| w.text.as_str()).collect();
                (text, 0, frag.words.len())
            }
            Target::Lines(ti, lis) => {
                let track = &self.doc.tracks[ti];
                let picked: Vec<&Line> = lis.iter().map(|&k| &track.lines[k]).collect();
                frag.lines = picked.iter().map(|l| (*l).clone()).collect();
                if track.role == TrackRole::Main {
                    let ids: Vec<Id> = picked.iter().map(|l| l.id).collect();
                    for t in self.doc.tracks.iter().filter(|t| t.role != TrackRole::Main) {
                        let pairs: Vec<Line> = t
                            .lines
                            .iter()
                            .filter(|l| l.pair.is_some_and(|p| ids.contains(&p)))
                            .filter(|l| t.role != TrackRole::Simultaneous || !has_own_time(l))
                            .cloned()
                            .collect();
                        if !pairs.is_empty() {
                            let mut c = t.clone();
                            c.lines = pairs;
                            frag.tracks.push(c);
                        }
                    }
                } else {
                    for l in &mut frag.lines {
                        l.pair = None;
                    }
                }
                lrc_doc.tracks[0].lines = frag
                    .lines
                    .iter()
                    .map(|l| {
                        let mut l = l.clone();
                        l.pair = None;
                        l
                    })
                    .collect();
                let text = picked
                    .iter()
                    .map(|l| text_of(l))
                    .collect::<Vec<_>>()
                    .join("\n");
                (text, frag.lines.len(), 0)
            }
        };
        let used: Vec<Id> = frag
            .lines
            .iter()
            .chain(frag.tracks.iter().flat_map(|t| t.lines.iter()))
            .flat_map(|l| l.singers.iter().copied())
            .collect();
        frag.singers = self
            .doc
            .singers
            .iter()
            .filter(|s| used.contains(&s.id))
            .cloned()
            .collect();
        // A2 文字：偏移換算進時間（你看到的時間）
        for l in &mut lrc_doc.tracks[0].lines {
            l.singers.clear();
            l.raw = None;
        }
        if offset != 0
            && let Ok(ms) = OffsetMs::try_from(offset)
        {
            lrc_doc.meta.offset = Some(Offset {
                ms,
                origin: OffsetOrigin::Other,
                raw: None,
            });
        }
        let mut opts = crate::formats::write::WriteOptions::new(FormatId::A2);
        opts.offset = crate::formats::write::OffsetOutput::Apply;
        let lrc = match crate::formats::write_as(&lrc_doc, &opts, None) {
            Some(Ok(out)) => out
                .files
                .first()
                .map(|f| String::from_utf8_lossy(&f.bytes).trim_end().to_owned())
                .unwrap_or_default(),
            _ => String::new(),
        };
        Some(Clip {
            json: serde_json::to_string(&frag).unwrap_or_default(),
            text,
            lrc,
            lines,
            words,
        })
    }

    /// 試算貼上：`json` 是本程式的片段（優先），沒有時用 `text`（外面來的文字）。
    #[allow(clippy::too_many_lines)]
    pub fn paste_plan(
        &mut self,
        json: Option<&str>,
        text: Option<&str>,
        rules: &Rules,
    ) -> Result<LinePlan, LineRefusal> {
        self.line_pending = None;
        if self.read_only().is_some() {
            return Err(LineRefusal::ReadOnly);
        }
        let mut doc = self.doc.clone();
        let mut next = doc.next_id.get();
        let mut alloc = || {
            let id = Id::new(next).unwrap_or_else(|| unreachable!());
            next = next.saturating_add(1);
            id
        };
        let frag = match (json, text) {
            (Some(j), _) => serde_json::from_str::<Fragment>(j)
                .ok()
                .filter(|f| {
                    f.ir_version == IR_VERSION && (f.lines.is_empty() != f.words.is_empty())
                })
                .ok_or(LineRefusal::BadClip)?,
            (None, Some(t)) => text_fragment(t, rules, &mut alloc).ok_or(LineRefusal::BadClip)?,
            (None, None) => return Err(LineRefusal::BadClip),
        };
        let delta = i64::from(frag.offset_ms.unwrap_or(0)) - offset_of(&doc);
        // 演唱者：照名稱併入
        let mut singer_map: BTreeMap<Id, Id> = BTreeMap::new();
        for s in &frag.singers {
            let id = match doc.singers.iter().find(|x| x.name == s.name) {
                Some(x) => x.id,
                None => {
                    let mut n = s.clone();
                    n.id = alloc();
                    let id = n.id;
                    doc.singers.push(n);
                    id
                }
            };
            singer_map.insert(s.id, id);
        }
        let remap_singers = |l: &mut Line| {
            l.singers = l
                .singers
                .iter()
                .filter_map(|s| singer_map.get(s).copied())
                .collect();
        };
        let mut items = Vec::new();
        let sel = if frag.words.is_empty() {
            // ---- 行 ----
            let (ti, after) = match self.selection.line.and_then(|(t, l)| self.locate(t, l)) {
                Some((ti, li)) => {
                    let t = &doc.tracks[ti];
                    let mut k = li + 1;
                    if t.role != TrackRole::Main {
                        // 連同它後面沒配對也沒時間的行（它們跟著它）
                        while k < t.lines.len()
                            && t.lines[k].pair.is_none()
                            && !has_own_time(&t.lines[k])
                        {
                            k += 1;
                        }
                    }
                    (ti, k)
                }
                None => {
                    let ti = doc
                        .tracks
                        .iter()
                        .position(|t| t.role == TrackRole::Main)
                        .ok_or(LineRefusal::NoSelection)?;
                    (ti, doc.tracks[ti].lines.len())
                }
            };
            let tid = doc.tracks[ti].id;
            // 貼在非主軌時新行不配對（翻譯、羅馬字軌的行整行一個單位，照樣貼）
            let to_main = doc.tracks[ti].role == TrackRole::Main;
            let mut id_map: BTreeMap<Id, Id> = BTreeMap::new();
            let mut new_lines = Vec::with_capacity(frag.lines.len());
            for l in &frag.lines {
                let mut n = l.clone();
                let nid = alloc();
                id_map.insert(l.id, nid);
                n.id = nid;
                // 照原樣保留的行只有原文，其他的行貼上之後照內容重寫
                if n.kind != LineKind::Passthrough {
                    n.raw = None;
                }
                n.pair = None;
                for w in &mut n.words {
                    w.id = alloc();
                }
                if !shift_line(&mut n, delta) {
                    return Err(LineRefusal::NegativeTime);
                }
                remap_singers(&mut n);
                items.push(LineItem {
                    track: tid,
                    line: nid,
                    what: "inserted",
                    before: String::new(),
                    after: text_of(&n),
                    losses: Vec::new(),
                });
                new_lines.push(n);
            }
            let first = new_lines.first().map(|l| (l.id, l.words.is_empty()));
            doc.tracks[ti].lines.splice(after..after, new_lines);
            // 配對行
            for ft in &frag.tracks {
                let mut target = to_main
                    .then(|| {
                        doc.tracks.iter().position(|t| {
                            t.role == ft.role && t.lang == ft.lang && t.name == ft.name
                        })
                    })
                    .flatten();
                let pasted = |l: &Line| l.pair.is_some_and(|p| id_map.contains_key(&p));
                if to_main
                    && target.is_none()
                    && let Some(first) = ft.lines.iter().find(|l| pasted(l))
                    && let Some(what) = new_track_item(ft.role)
                {
                    // 對不到：新增一條同樣設定的軌
                    let mut t = ft.clone();
                    t.id = alloc();
                    t.lines.clear();
                    items.push(LineItem {
                        track: t.id,
                        line: first.id,
                        what,
                        before: String::new(),
                        after: ft.name.clone().or(ft.lang.clone()).unwrap_or_default(),
                        losses: Vec::new(),
                    });
                    target = Some(doc.tracks.len());
                    doc.tracks.push(t);
                }
                for l in &ft.lines {
                    let pair = l.pair.and_then(|p| id_map.get(&p).copied());
                    match (target, pair) {
                        (Some(k), Some(p)) => {
                            let mut n = l.clone();
                            n.id = alloc();
                            n.raw = None;
                            n.pair = Some(p);
                            for w in &mut n.words {
                                w.id = alloc();
                            }
                            if !shift_line(&mut n, delta) {
                                return Err(LineRefusal::NegativeTime);
                            }
                            remap_singers(&mut n);
                            items.push(LineItem {
                                track: doc.tracks[k].id,
                                line: n.id,
                                what: "inserted",
                                before: String::new(),
                                after: text_of(&n),
                                losses: Vec::new(),
                            });
                            doc.tracks[k].lines.push(n);
                        }
                        _ => items.push(LineItem {
                            track: tid,
                            line: l.id,
                            what: "pair_dropped",
                            before: text_of(l),
                            after: String::new(),
                            losses: Vec::new(),
                        }),
                    }
                }
            }
            match first {
                Some((id, empty)) => Selection::at(
                    tid,
                    id,
                    if empty {
                        Station::Head
                    } else {
                        Station::Unit(0)
                    },
                ),
                None => self.selection,
            }
        } else {
            // ---- 單位 ----
            let (t, l) = self.selection.line.ok_or(LineRefusal::NoSelection)?;
            let (ti, li) = self.locate(t, l).ok_or(LineRefusal::NoSelection)?;
            if !matches!(
                doc.tracks[ti].role,
                TrackRole::Main | TrackRole::Simultaneous
            ) {
                return Err(LineRefusal::NotLineTrack);
            }
            let line = &mut doc.tracks[ti].lines[li];
            if line.kind != LineKind::Lyric {
                return Err(LineRefusal::NotLyric);
            }
            let at = match self.selection.station {
                Station::Unit(i) => (i + 1).min(line.words.len()),
                _ => 0,
            };
            let before = text_of(line);
            let mut ws = frag.words.clone();
            clamp_readings(&mut ws, frag.reading_timing);
            for w in &mut ws {
                w.id = alloc();
                let mut ok = true;
                shift_word(w, &mut |v: &mut Option<Ms>| {
                    if let Some(m) = *v {
                        match u32::try_from(i64::from(m.get()) + delta)
                            .ok()
                            .and_then(Ms::new)
                        {
                            Some(n) => *v = Some(n),
                            None => ok = false,
                        }
                    }
                });
                if !ok {
                    return Err(LineRefusal::NegativeTime);
                }
            }
            // 貼到另一種假名行時間的行：讀音照目標行的寫法（存不下的第一段時間列為丟失）
            let from = frag.reading_timing.unwrap_or_else(|| {
                if ws.iter().any(|w| {
                    w.readings.iter().any(|r| {
                        r.base.is_none_or(|b| b.from == 0)
                            && r.segments.first().is_some_and(|s| s.start.is_some())
                    })
                }) {
                    crate::ir::ReadingTiming::Independent
                } else {
                    crate::ir::ReadingTiming::Shared
                }
            });
            let line_start = if at == 0 { line.start } else { None };
            let losses =
                super::lines::convert_timing(&mut ws, line_start, from, line.reading_timing);
            let n = ws.len();
            line.words.splice(at..at, ws);
            line.raw = None;
            line.format_attrs.retain(|k, _| !k.ends_with(".markup"));
            items.push(LineItem {
                track: t,
                line: l,
                what: "pasted_units",
                before,
                after: text_of(line),
                losses,
            });
            Selection::at(t, l, Station::Unit(at + n - 1))
        };
        doc.next_id = Id::new(next).unwrap_or(doc.next_id);
        groups::sort_by_groups(&mut doc);
        let review = items.iter().any(|i| {
            i.what == "pair_dropped" || i.what.starts_with("new_") || !i.losses.is_empty()
        });
        let plan = LinePlan::new(self.revision, "paste", items, review, sel, doc);
        self.line_pending = Some(plan.clone());
        Ok(plan)
    }
}

/// 貼上時新增一條軌的那一項（影響預覽的「位置」）；主軌不會是配對行的軌。
fn new_track_item(role: TrackRole) -> Option<&'static str> {
    match role {
        TrackRole::Main => None,
        TrackRole::Translation => Some("new_translation"),
        TrackRole::Romanization => Some("new_romanization"),
        TrackRole::Simultaneous => Some("new_simultaneous"),
    }
}

/// 外面來的文字當成片段：照格式偵測讀，主軌的行；沒有逐字時間的行照切分規則切（PV-31）。
fn text_fragment(text: &str, rules: &Rules, alloc: &mut dyn FnMut() -> Id) -> Option<Fragment> {
    let bytes = text.as_bytes();
    let found = crate::formats::sniff::detect(bytes, "lrc").format;
    let format = found.unwrap_or(FormatId::A2);
    let read =
        crate::formats::read_as(format, bytes, &crate::formats::read::ReadOptions::default())?
            .ok()?;
    let doc = read.document;
    let main = doc.tracks.iter().find(|t| t.role == TrackRole::Main)?;
    let mut lines = Vec::new();
    for l in &main.lines {
        if l.kind != LineKind::Lyric {
            continue;
        }
        let mut l = l.clone();
        l.pair = None;
        l.singers.clear();
        let timed_words = l.words.iter().any(|w| w.start.is_some() || w.end.is_some());
        if !timed_words
            && l.words.len() == 1
            && let Ok(r) = seg::resegment(&l, rules, alloc)
        {
            l = r.line;
            l.seg_manual = false;
        }
        lines.push(l);
    }
    if lines.is_empty() {
        return None;
    }
    Some(Fragment {
        ir_version: IR_VERSION,
        lines,
        offset_ms: doc
            .meta
            .offset
            .as_ref()
            .map(|o| o.ms.get())
            .filter(|v| *v != 0),
        ..Fragment::default()
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::edit::open::{OpenRequest, open_lyrics};
    use crate::edit::session::{LineAction, Move};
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

    fn texts(s: &Session) -> Vec<String> {
        s.document()
            .main_track()
            .unwrap()
            .lines
            .iter()
            .map(text_of)
            .collect()
    }

    fn select(s: &mut Session, k: usize, st: Station) {
        let t = s.document().main_track().unwrap();
        let sel = Selection::at(t.id, t.lines[k].id, st);
        s.select(sel);
    }

    const TEXT: &str = "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n[00:03.00]<00:03.00>う<00:03.50>え<00:04.00>\n";

    /// 照原樣保留的行（註解、ASS 的檔頭）貼上之後仍有原文，文件合乎結構規則。
    #[test]
    fn pasted_passthrough_lines_keep_their_text() {
        let mut s = session("[# note]\n[00:01.00]あ\n[00:02.00]い\n");
        let main = s.document().main_track().unwrap();
        let (track, kinds): (Id, Vec<LineKind>) =
            (main.id, main.lines.iter().map(|l| l.kind).collect());
        let k = kinds
            .iter()
            .position(|k| *k == LineKind::Passthrough)
            .expect("有一行照原樣保留");
        let line = main.lines[k].id;
        s.select(Selection::at(track, line, Station::Head));
        let clip = s.copy_clip().unwrap();
        let plan = s
            .paste_plan(Some(&clip.json), None, &Rules::default())
            .unwrap();
        s.line_commit(plan.revision).unwrap();
        let raws: Vec<_> = s
            .document()
            .main_track()
            .unwrap()
            .lines
            .iter()
            .filter(|l| l.kind == LineKind::Passthrough)
            .map(|l| l.raw.clone())
            .collect();
        assert_eq!(
            raws,
            [Some("[# note]".to_string()), Some("[# note]".to_string())]
        );
        assert_eq!(crate::validate::check_structure(s.document()), Vec::new());
    }

    #[test]
    fn copy_lines_and_paste_after_with_new_ids() {
        let mut s = session(TEXT);
        select(&mut s, 0, Station::Head);
        let clip = s.copy_clip().unwrap();
        assert_eq!((clip.lines, clip.words, clip.text.as_str()), (1, 0, "あい"));
        assert!(clip.lrc.starts_with("[00:01.00]<00:01.00>あ"));
        select(&mut s, 1, Station::Head);
        let plan = s
            .paste_plan(Some(&clip.json), None, &Rules::default())
            .unwrap();
        assert!(!plan.needs_review);
        s.line_commit(plan.revision).unwrap();
        assert_eq!(texts(&s), ["あい", "うえ", "あい"]);
        // id 不重複
        let ids: std::collections::BTreeSet<Id> = s
            .document()
            .main_track()
            .unwrap()
            .lines
            .iter()
            .flat_map(|l| std::iter::once(l.id).chain(l.words.iter().map(|w| w.id)))
            .collect();
        assert_eq!(ids.len(), 3 + 6);
        s.undo().unwrap();
        assert_eq!(texts(&s), ["あい", "うえ"]);
        assert!(!s.dirty());
    }

    #[test]
    fn copy_units_and_paste_into_a_line() {
        let mut s = session(TEXT);
        select(&mut s, 0, Station::Unit(1));
        let clip = s.copy_clip().unwrap();
        assert_eq!((clip.words, clip.text.as_str()), (1, "い"));
        assert_eq!(s.cut_text().as_deref(), Some("あ"));
        select(&mut s, 1, Station::Unit(0));
        let plan = s
            .paste_plan(Some(&clip.json), None, &Rules::default())
            .unwrap();
        s.line_commit(plan.revision).unwrap();
        assert_eq!(texts(&s), ["あい", "ういえ"]);
        // 時間跟著（你看到的時間）
        let l = &s.document().main_track().unwrap().lines[1];
        assert_eq!(l.words[1].start.map(Ms::get), Some(1500));
    }

    #[test]
    fn offsets_convert_and_negative_is_refused() {
        // 來源偏移 −500（[offset:+500]）：看到的是 0.5 秒；貼到沒有偏移的文件就是 0.5 秒
        let mut src = session("[offset:+500]\n[00:01.00]<00:01.00>あ<00:02.00>\n");
        select(&mut src, 0, Station::Head);
        let clip = src.copy_clip().unwrap();
        assert!(clip.lrc.contains("[00:00.50]"));
        let mut dst = session(TEXT);
        select(&mut dst, 0, Station::Head);
        let plan = dst
            .paste_plan(Some(&clip.json), None, &Rules::default())
            .unwrap();
        dst.line_commit(plan.revision).unwrap();
        assert_eq!(
            dst.document().main_track().unwrap().lines[1]
                .start
                .map(Ms::get),
            Some(500)
        );
        // 目標的偏移是 +1000：0.5 秒換成標籤是 −0.5 → 不貼
        let mut late = session("[offset:-1000]\n[00:03.00]う\n");
        select(&mut late, 0, Station::Head);
        assert_eq!(
            late.paste_plan(Some(&clip.json), None, &Rules::default())
                .unwrap_err(),
            LineRefusal::NegativeTime
        );
    }

    #[test]
    fn pasting_text_from_outside() {
        let mut s = session(TEXT);
        select(&mut s, 1, Station::Head);
        let plan = s
            .paste_plan(
                None,
                Some("かきく\n[00:09.00]<00:09.00>け<00:09.50>こ\n"),
                &Rules::default(),
            )
            .unwrap();
        s.line_commit(plan.revision).unwrap();
        let t = s.document().main_track().unwrap();
        assert_eq!(texts(&s), ["あい", "うえ", "かきく", "けこ"]);
        // 沒有時間的行照規則切
        assert_eq!(t.lines[2].words.len(), 3);
        assert_eq!(t.lines[3].words[1].start.map(Ms::get), Some(9500));
        assert_eq!(
            s.paste_plan(Some("{\"bad\":1}"), None, &Rules::default())
                .unwrap_err(),
            LineRefusal::BadClip
        );
    }

    #[test]
    fn range_delete_and_cut_lines() {
        let mut s = session("[00:01.00]あ\n[00:02.00]い\n[00:03.00]う\n");
        select(&mut s, 0, Station::Head);
        s.extend_selection(Move::Down);
        let clip = s.copy_clip().unwrap();
        assert_eq!(clip.text, "あ\nい");
        let plan = s.line_plan(LineAction::Delete).unwrap();
        s.line_commit(plan.revision).unwrap();
        assert_eq!(texts(&s), ["う"]);
        select(&mut s, 0, Station::Head);
        let plan = s
            .paste_plan(Some(&clip.json), None, &Rules::default())
            .unwrap();
        s.line_commit(plan.revision).unwrap();
        assert_eq!(texts(&s), ["う", "あ", "い"]);
    }

    #[test]
    fn main_lines_carry_their_pair_lines() {
        let mut s = session(TEXT);
        let main: Vec<Id> = s
            .document()
            .main_track()
            .unwrap()
            .lines
            .iter()
            .map(|l| l.id)
            .collect();
        let tid = Id::new(90).unwrap();
        let mut tr = Track::new(tid, TrackRole::Translation);
        let mut l = Line::new(Id::new(91).unwrap());
        l.pair = Some(main[0]);
        l.words = vec![Word::new(Id::new(92).unwrap(), "A")];
        tr.lines.push(l);
        s.doc.tracks.push(tr);
        s.doc.next_id = Id::new(100).unwrap();
        s.rebuild_rows();
        select(&mut s, 0, Station::Head);
        let clip = s.copy_clip().unwrap();
        select(&mut s, 1, Station::Head);
        let plan = s
            .paste_plan(Some(&clip.json), None, &Rules::default())
            .unwrap();
        s.line_commit(plan.revision).unwrap();
        let t = s.document().tracks.iter().find(|t| t.id == tid).unwrap();
        assert_eq!(t.lines.len(), 2);
        let new_main = s.document().main_track().unwrap().lines[2].id;
        assert_eq!(t.lines[1].pair, Some(new_main));
        // 貼到翻譯軌：配對行不貼、先給你看
        s.select(Selection::at(tid, t.lines[0].id, Station::Head));
        let plan = s
            .paste_plan(Some(&clip.json), None, &Rules::default())
            .unwrap();
        assert!(plan.needs_review);
        assert!(plan.items.iter().any(|i| i.what == "pair_dropped"));
        // 貼到沒有這條軌的文件：新增一條，先給你看；一個復原步驟
        let mut other = session("[00:01.00]わ\n");
        select(&mut other, 0, Station::Head);
        let plan = other
            .paste_plan(Some(&clip.json), None, &Rules::default())
            .unwrap();
        assert!(plan.needs_review);
        assert_eq!(
            plan.items
                .iter()
                .filter(|i| i.what == "new_translation")
                .count(),
            1
        );
        other.line_commit(plan.revision).unwrap();
        assert!(structure_ok(&other));
        let d = other.document();
        assert_eq!(d.tracks.len(), 2);
        assert_eq!(d.tracks[1].role, TrackRole::Translation);
        assert_eq!(d.tracks[1].lines[0].pair, Some(d.tracks[0].lines[1].id));
        other.undo().unwrap();
        assert_eq!(other.document().tracks.len(), 1);
        other.redo().unwrap();
        assert_eq!(other.document().tracks.len(), 2);
    }

    fn structure_ok(s: &Session) -> bool {
        crate::validate::check_structure(s.document())
            .iter()
            .all(|d| d.severity != crate::diag::Severity::Error)
    }

    #[test]
    fn clamped_reading_on_a_shared_line_drops_its_first_start() {
        // 「、漢」＋「字」上一份跨單位的讀音（從第二個字起、存著第一段的開始）；只複製第一個單位
        let mut s = session(
            "@Ruby1=漢字,かんじ
[00:10.00]<00:10.00>漢<00:10.40>字<00:10.80>です<00:11.00>
[00:13.00]<00:13.00>う<00:14.00>
",
        );
        select(&mut s, 0, Station::Unit(0));
        let plan = s
            .seg_plan(
                super::super::SegAction::EditText {
                    text: "、漢字です".into(),
                    drop: Vec::new(),
                },
                &Rules::default(),
            )
            .unwrap();
        s.seg_commit(plan.revision).unwrap();
        assert!(structure_ok(&s));
        select(&mut s, 0, Station::Unit(0));
        let clip = s.copy_clip().unwrap();
        select(&mut s, 1, Station::Head);
        let plan = s
            .paste_plan(Some(&clip.json), None, &Rules::default())
            .unwrap();
        s.line_commit(plan.revision).unwrap();
        assert!(
            structure_ok(&s),
            "{:?}",
            crate::validate::check_structure(s.document())
        );
        let w = &s.document().main_track().unwrap().lines[1].words[0];
        assert_eq!(w.text, "、漢");
        assert!(
            w.readings[0].base.is_none()
                && w.readings[0].segments.iter().all(|x| x.start.is_none())
        );
    }

    #[test]
    fn outside_fragment_with_a_stored_first_start_is_tidied_on_a_shared_line() {
        // 外部來的片段寫著「共用」，但從第一個字起的讀音存著第一段的開始（不合規）：貼上後照規則拿掉
        let mut s = session(TEXT);
        let json = r#"{"ir_version":1,"words":[{"id":5,"text":"か","start":1000,"readings":[{"text":"か","segments":[{"text":"か","start":1200}]}]}],"reading_timing":"shared"}"#;
        select(&mut s, 0, Station::Unit(0));
        let plan = s.paste_plan(Some(json), None, &Rules::default()).unwrap();
        s.line_commit(plan.revision).unwrap();
        assert!(
            structure_ok(&s),
            "{:?}",
            crate::validate::check_structure(s.document())
        );
        assert_eq!(texts(&s)[0], "あかい");
    }
}
