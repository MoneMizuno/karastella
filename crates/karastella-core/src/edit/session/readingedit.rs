//! 讀音的指令（reading-annotation §4；design/dialogs §6；ir-reference §4.7）。
//!
//! - **假名行時間：共用主行 ↔ 獨立**：作用在選取的行（範圍時是範圍裡的每一行）。目前行是共用時全部改成獨立，否則全部改回
//!   共用。共用 → 獨立：從單位第一個字開始的讀音，把第一段隱含的時間寫成實際的值（單位存下來的開始；第一個單位沒有時用
//!   行頭——不寫推算的值），假名行的掃光不變。獨立 → 共用：丟掉 `reading_end`，以及從單位第一個字開始的讀音的第一段
//!   時間；先列出並詢問。有對不齊的整行假名的行一律是獨立：改回共用時略過，列出。
//! - **自動對齊假名**（整首，主軌與同時歌詞軌）：把對不齊的整行假名（`reading_unaligned`）對到各單位，照自動分軌的
//!   對齊（authoring-conventions §6.5）；對上了就拿掉整行假名，對不上的留著。不改假名行的時間模式（那些行原本就是獨立）。
//!   會丟讀音的逐字時間時先列出。
//! - **輸入整行假名**（目前行）：打一整行假名，照同一套對齊回填各單位的讀音；先清掉這一行的讀音與整行假名再對齊，
//!   同一個單位、同一個範圍、同一份文字的讀音留著原本的逐字時間，沒被新讀音蓋到的只存時間的讀音也留著；其餘算覆寫，
//!   它們的時間算丟掉。不改假名行的時間模式。對不上時不套用。
//! - **輸入ルビ**（design/dialogs §6；ir-reference §4.7、§12 IR-6）：親文字是選取的單位（同一行裡；可以跨幾個單位，
//!   選在行頭時是整行），可以再縮到其中幾個字。讀音的逐字時間是讀音每個字一格：有時間的字開始新的一段，空的格子併進
//!   前一段（PV-43）。共用的行裡，從單位第一個字開始的讀音第一段的時間就是單位的開始，不存。蓋到的既有讀音
//!   （含只存時間的讀音、跨到這裡的讀音）拿掉：文字不同或時間不見的算覆寫、丟時間，先列出。讀音留空＝拿掉這個範圍的讀音。
//!   這一行有對不齊的整行假名時不做（ir-reference §4.8 不做部分對齊；先自動對齊假名）。
//! - **從全假名文字檔匯入**（design/dialogs §6；只有主軌，studio-ui §1.9）：一行一行對主軌有單位的歌詞行，保留順序：
//!   照 tap-flow §6.2 用最長共同子序列找配對，「相同」換成「這一行假名對得上這一行原文」（PV-44；只比位置相近的行），
//!   對到的照「輸入整行假名」的規則換掉那一行的讀音；對不到的假名行列出、不套用。一律先給你看。
//! - 翻譯、羅馬字軌的行不掛讀音。都是一個復原步驟。

use std::collections::BTreeSet;

use super::Session;
use crate::chars::{Class, Letter, class_of};
use crate::edit::history::{self, Step, StepLabel};
use crate::edit::selection::Station;
use crate::ir::{
    Base, Document, Id, Line, LineKind, Ms, Reading, ReadingTiming, Segment, TrackRole, Word,
};

/// 做不了的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadingRefusal {
    ReadOnly,
    NoSelection,
    /// 翻譯、羅馬字軌不掛讀音
    NotReadingTrack,
    /// 沒有對不齊的整行假名（自動對齊假名）
    NoUnaligned,
    /// 打的假名對不上這一行（輸入整行假名）
    NotAligned,
    /// 沒有要改的
    Unchanged,
    /// 選的行都有對不齊的整行假名（一律是獨立），改不回共用
    OnlyUnaligned,
    /// 輸入ルビ：範圍跨了行
    CrossLine,
    /// 輸入ルビ：這一行有對不齊的整行假名
    HasUnaligned,
    /// 輸入ルビ：親文字的範圍不對、或時間的格數和讀音的字數不合
    BadRange,
    /// 輸入ルビ：時間減掉全曲偏移後是負的、或超出範圍
    BadTime,
    /// 分割讀音段：切點在要跟著前一個字的字（拗音、外來語的小書き、組合字元）前面
    BadSplit,
    Stale,
}

/// 「輸入ルビ」對話框的起始內容。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RubyTarget {
    pub line: Id,
    /// 選取的單位（第一個, 最後一個）
    pub units: (usize, usize),
    /// 選取的單位的文字（相接）
    pub text: String,
    /// 這個範圍上已經有的讀音（正好蓋住整個選取時；沒有時空字串）
    pub reading: String,
    /// 那份讀音每個字的開始（有效時間；併進前一段的字是 None）
    pub times: Vec<Option<i64>>,
    /// 第一個字的時間就是單位的開始、不存（共用的行裡、從單位第一個字開始時）
    pub first_fixed: bool,
}

/// 假名行時間模式切換的一行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimingItem {
    pub line: Id,
    pub text: String,
    /// 丟掉的時間（改回共用時：行尾與第一段的時間）
    pub lost: usize,
    /// 寫成實際值的時間（改成獨立時）
    pub written: usize,
    /// 有對不齊的整行假名，改回共用時略過
    pub skipped: bool,
}

/// 讀音指令的試算（三個指令共用的外殼）。
#[derive(Clone, Debug)]
pub struct ReadingPlan {
    pub revision: u64,
    /// 時間模式：改成哪一種（假名行時間切換）
    pub to: Option<ReadingTiming>,
    pub timing: Vec<TimingItem>,
    /// 自動對齊：（行, 文字, 對上了沒, 存不下的時間）；從全假名文字檔匯入：（行, 對到的假名, true, 丟的時間）
    pub aligned: Vec<(Id, String, bool, usize)>,
    /// 從全假名文字檔匯入：沒有對到任何一行的假名行
    pub unmatched: Vec<String>,
    /// 輸入整行假名：每個單位（文字, 對到的讀音）
    pub units: Vec<(String, Vec<String>)>,
    /// 輸入整行假名：有漢字、卻沒有讀音的單位
    pub unread: usize,
    /// 被覆寫的既有讀音份數（含整行假名）
    pub overwritten: usize,
    /// 會丟的讀音逐字時間
    pub lost: usize,
    pub needs_review: bool,
    kind: &'static str,
    doc: Document,
}

fn text_of(l: &Line) -> String {
    l.words.iter().map(|w| w.text.as_str()).collect()
}

fn scalar(s: &str) -> usize {
    s.chars().count()
}

/// 讀音在第一個單位文字上的範圍（span 大於 1 時到單位結尾）。
fn range_of(r: &Reading, len: usize) -> (usize, usize) {
    match &r.base {
        Some(b) if r.span <= 1 => (b.from as usize, b.to as usize),
        Some(b) => (b.from as usize, len),
        None => (0, len),
    }
}

fn base_text(w: &Word, r: &Reading) -> String {
    let (a, b) = range_of(r, scalar(&w.text));
    w.text.chars().skip(a).take(b - a).collect()
}

/// 只存時間的讀音（讀音文字和親文字相同）。
fn time_only(w: &Word, r: &Reading) -> bool {
    r.span <= 1 && r.text == base_text(w, r)
}

fn seg_times(r: &Reading) -> usize {
    r.segments.iter().filter(|s| s.start.is_some()).count()
}

fn has_han(text: &str) -> bool {
    text.chars()
        .any(|c| class_of(c) == Some(Class::Letter(Letter::Han)))
}

/// 輸入整行假名的一行（「輸入整行假名」與「從全假名文字檔匯入」共用）：先清掉讀音與整行假名再對齊；同一個單位、範圍、
/// 文字的讀音留著原本的逐字時間，沒被新讀音蓋到的只存時間的讀音留著。回傳（新的行, 覆寫幾份, 丟幾個時間）；對不上時
/// `NotAligned`。
fn kana_into(old: &Line, text: &str) -> Result<(Line, usize, usize), ReadingRefusal> {
    let text = text.trim();
    let mut host = old.clone();
    for w in &mut host.words {
        w.readings.clear();
    }
    host.reading_unaligned = None;
    let mut overwritten = usize::from(old.reading_unaligned.is_some());
    let mut lost = old.reading_unaligned.as_ref().map_or(0, |u| {
        u.segments.iter().filter(|s| s.start.is_some()).count()
    });
    if !text.is_empty() {
        let kana = {
            let mut k = Line::new(old.id);
            k.words = vec![Word::new(old.id, text)];
            k
        };
        if crate::recognize::merge_kana(&mut host, &kana).is_none() {
            return Err(ReadingRefusal::NotAligned);
        }
    }
    // 新的讀音跨好幾個單位時，被跨到的單位上不能再有別的讀音
    let mut covered: BTreeSet<usize> = BTreeSet::new();
    for (wi, w) in host.words.iter().enumerate() {
        for r in &w.readings {
            covered.extend(wi + 1..wi + r.span.max(1) as usize);
        }
    }
    // 同一個單位、範圍、文字的讀音留著原本的逐字時間；沒被蓋到的只存時間的讀音留著
    for (wi, w) in host.words.iter_mut().enumerate() {
        let ow = &old.words[wi];
        let len = scalar(&w.text);
        for r in &mut w.readings {
            if let Some(o) = ow
                .readings
                .iter()
                .find(|o| o.text == r.text && o.base == r.base && o.span == r.span)
            {
                r.segments.clone_from(&o.segments);
            }
        }
        let taken: Vec<(usize, usize)> = w.readings.iter().map(|r| range_of(r, len)).collect();
        for o in &ow.readings {
            if time_only(ow, o) && !covered.contains(&wi) {
                let (a, b) = range_of(o, len);
                if !taken.iter().any(|&(x, y)| x < b && a < y) {
                    w.readings.push(o.clone());
                }
            }
        }
        w.readings.sort_by_key(|r| range_of(r, len).0);
        for o in &ow.readings {
            if !w.readings.contains(o) {
                overwritten += usize::from(!time_only(ow, o));
                lost += seg_times(o);
            }
        }
    }
    Ok((host, overwritten, lost))
}

impl Session {
    /// 選取的行（範圍時是範圍裡的每一行）：(軌的索引, [行的索引])。
    fn selected_lines(&self) -> Result<(usize, Vec<usize>), ReadingRefusal> {
        let (tid, lid) = self.selection.line.ok_or(ReadingRefusal::NoSelection)?;
        let (ti, li) = self.locate(tid, lid).ok_or(ReadingRefusal::NoSelection)?;
        if matches!(
            self.doc.tracks[ti].role,
            TrackRole::Translation | TrackRole::Romanization
        ) {
            return Err(ReadingRefusal::NotReadingTrack);
        }
        let rows = match self.range() {
            Some(r) => (r.start.0..=r.end.0).collect(),
            None => vec![li],
        };
        Ok((ti, rows))
    }

    fn reading_plan_out(&mut self, plan: ReadingPlan) -> ReadingPlan {
        self.reading_pending = Some(plan.clone());
        plan
    }

    /// 目前行的假名行文字（「輸入整行假名」預先填入；有讀音的範圍寫讀音、其他字寫原文；對不齊的整行假名照它的文字）。
    #[must_use]
    pub fn kana_line_text(&self) -> Option<String> {
        let (t, l) = self.selection.line?;
        let (ti, li) = self.locate(t, l)?;
        let line = &self.doc.tracks[ti].lines[li];
        (line.kind == LineKind::Lyric).then(|| crate::formats::sublayout::kana_text(line))
    }

    /// 這一行現在是不是獨立的假名行時間（選單的勾選）。
    #[must_use]
    pub fn kana_timing_independent(&self) -> Option<bool> {
        let (t, l) = self.selection.line?;
        let (ti, li) = self.locate(t, l)?;
        Some(self.doc.tracks[ti].lines[li].reading_timing == ReadingTiming::Independent)
    }

    /// 試算「假名行時間：共用主行 ↔ 獨立」。
    pub fn kana_timing_plan(&mut self) -> Result<ReadingPlan, ReadingRefusal> {
        self.reading_pending = None;
        if self.read_only().is_some() {
            return Err(ReadingRefusal::ReadOnly);
        }
        let (ti, rows) = self.selected_lines()?;
        let (tid, lid) = self.selection.line.ok_or(ReadingRefusal::NoSelection)?;
        let (_, cur) = self.locate(tid, lid).ok_or(ReadingRefusal::NoSelection)?;
        let to = if self.doc.tracks[ti].lines[cur].reading_timing == ReadingTiming::Shared {
            ReadingTiming::Independent
        } else {
            ReadingTiming::Shared
        };
        let mut doc = self.doc.clone();
        let mut items = Vec::new();
        for li in rows {
            let l = &mut doc.tracks[ti].lines[li];
            if l.kind != LineKind::Lyric || l.reading_timing == to {
                continue;
            }
            let mut item = TimingItem {
                line: l.id,
                text: text_of(l),
                lost: 0,
                written: 0,
                skipped: false,
            };
            match to {
                ReadingTiming::Independent => {
                    l.reading_timing = ReadingTiming::Independent;
                    item.written = crate::recognize::first_times(l, |_, _| true);
                }
                ReadingTiming::Shared => {
                    if l.reading_unaligned.is_some() {
                        item.skipped = true;
                        items.push(item);
                        continue;
                    }
                    l.reading_timing = ReadingTiming::Shared;
                    item.lost += usize::from(l.reading_end.take().is_some());
                    for w in &mut l.words {
                        let len = scalar(&w.text);
                        for r in &mut w.readings {
                            if range_of(r, len).0 == 0
                                && let Some(s) = r.segments.first_mut()
                                && s.start.take().is_some()
                            {
                                item.lost += 1;
                            }
                            if r.segments.iter().all(|s| s.start.is_none()) {
                                r.segments.clear();
                            }
                        }
                    }
                }
            }
            items.push(item);
        }
        if items.is_empty() {
            return Err(ReadingRefusal::Unchanged);
        }
        if items.iter().all(|x| x.skipped) {
            return Err(ReadingRefusal::OnlyUnaligned);
        }
        let lost = items.iter().map(|x| x.lost).sum();
        let needs_review = lost > 0 || items.iter().any(|x| x.skipped);
        Ok(self.reading_plan_out(ReadingPlan {
            revision: self.revision,
            to: Some(to),
            timing: items,
            aligned: Vec::new(),
            unmatched: Vec::new(),
            units: Vec::new(),
            unread: 0,
            overwritten: 0,
            lost,
            needs_review,
            kind: "kana_timing",
            doc,
        }))
    }

    /// 合併讀音段：選到的那一段（照全假名打點的站）和同一份讀音的下一段
    /// （`prev`＝前一段）合成一段——文字接起來、留前面那一段的時間，後面那一段的時間丟掉（一個復原步驟，回傳丟了幾個）。
    /// 選取留在合好的那一段。還沒分段的讀音（照切分規則切出來的站）本來就是一份，不必合。
    pub fn reading_merge(
        &mut self,
        prev: bool,
    ) -> Result<(super::ChangeSet, usize), ReadingRefusal> {
        if self.read_only().is_some() {
            return Err(ReadingRefusal::ReadOnly);
        }
        let (tid, lid) = self.selection.line.ok_or(ReadingRefusal::NoSelection)?;
        let Station::Kana(k) = self.selection.station else {
            return Err(ReadingRefusal::NoSelection);
        };
        let (ti, li) = self.locate(tid, lid).ok_or(ReadingRefusal::NoSelection)?;
        let before = self.doc.tracks[ti].lines[li].clone();
        let stops = crate::edit::actions::kana_stops(&before);
        let Some(crate::edit::actions::ReadingStop::Segment { w, r, s }) = stops.get(k).copied()
        else {
            return Err(ReadingRefusal::Unchanged);
        };
        let n = before.words[w].readings[r].segments.len();
        let a = if prev {
            s.checked_sub(1).ok_or(ReadingRefusal::Unchanged)?
        } else {
            if s + 1 >= n {
                return Err(ReadingRefusal::Unchanged);
            }
            s
        };
        let mut after = before.clone();
        let segs = &mut after.words[w].readings[r].segments;
        let gone = segs.remove(a + 1);
        segs[a].text.push_str(&gone.text);
        let lost = usize::from(gone.start.is_some());
        let k_after = crate::edit::actions::kana_stop_of(
            &crate::edit::actions::kana_stops(&after),
            w,
            r,
            Some(a),
        );
        self.doc.tracks[ti].lines[li] = after.clone();
        let sel_before = self.selection;
        if let Some(k2) = k_after {
            self.selection.station = Station::Kana(k2);
        }
        self.history.push(Step {
            label: StepLabel {
                kind: "reading_merge",
                at: Some((tid, lid, Some(w))),
                value: None,
                count: 1,
            },
            patches: vec![history::TrackPatch::changed(
                tid,
                vec![(lid, before, after)],
                None,
            )],
            meta: None,
            singers: None,
            tracks: None,
            settings: None,
            stakes: None,
            source: None,
            before: sel_before,
            after: self.selection,
        });
        self.revision += 1;
        self.rebuild_rows();
        Ok((self.change_set(vec![lid], false), lost))
    }

    /// 分割讀音段（合併的反操作）：選取要是一個讀音段（`Station::Kana` 指到 `ReadingStop::Segment`），
    /// 在那一段文字的第 `at` 個字之後切成兩段：前段留原本的時間，後段沒有時間（等打點）。選取留在前段；一個復原步驟。
    /// 切點要在 1..字數 之間（不然 `Unchanged`）；不能落在拗音、外來語的小書き、組合字元前面（`BadSplit`）。
    /// 還沒分段的讀音（整份一站或照規則切的一段）不在這裡切（`Unchanged`）。
    pub fn reading_split(&mut self, at: usize) -> Result<super::ChangeSet, ReadingRefusal> {
        if self.read_only().is_some() {
            return Err(ReadingRefusal::ReadOnly);
        }
        let (tid, lid) = self.selection.line.ok_or(ReadingRefusal::NoSelection)?;
        let Station::Kana(k) = self.selection.station else {
            return Err(ReadingRefusal::NoSelection);
        };
        let (ti, li) = self.locate(tid, lid).ok_or(ReadingRefusal::NoSelection)?;
        let before = self.doc.tracks[ti].lines[li].clone();
        let stops = crate::edit::actions::kana_stops(&before);
        let Some(crate::edit::actions::ReadingStop::Segment { w, r, s }) = stops.get(k).copied()
        else {
            return Err(ReadingRefusal::Unchanged);
        };
        let chars: Vec<char> = before.words[w].readings[r].segments[s]
            .text
            .chars()
            .collect();
        if at == 0 || at >= chars.len() {
            return Err(ReadingRefusal::Unchanged);
        }
        let next = chars[at];
        if crate::segment::kana_attaches_to_previous(next)
            || crate::unicode::general(next) == crate::unicode::General::Mark
            || matches!(next, '\u{FF9E}' | '\u{FF9F}' | '\u{200D}')
        {
            return Err(ReadingRefusal::BadSplit);
        }
        let mut after = before.clone();
        let segs = &mut after.words[w].readings[r].segments;
        let tail = Segment {
            text: chars[at..].iter().collect(),
            start: None,
        };
        segs[s].text = chars[..at].iter().collect();
        segs.insert(s + 1, tail);
        let k_after = crate::edit::actions::kana_stop_of(
            &crate::edit::actions::kana_stops(&after),
            w,
            r,
            Some(s),
        );
        self.doc.tracks[ti].lines[li] = after.clone();
        let sel_before = self.selection;
        if let Some(k2) = k_after {
            self.selection.station = Station::Kana(k2);
        }
        self.history.push(Step {
            label: StepLabel {
                kind: "reading_split",
                at: Some((tid, lid, Some(w))),
                value: None,
                count: 1,
            },
            patches: vec![history::TrackPatch::changed(
                tid,
                vec![(lid, before, after)],
                None,
            )],
            meta: None,
            singers: None,
            tracks: None,
            settings: None,
            stakes: None,
            source: None,
            before: sel_before,
            after: self.selection,
        });
        self.revision += 1;
        self.rebuild_rows();
        Ok(self.change_set(vec![lid], false))
    }

    /// 試算「清除讀音的時間」（選取範圍或目前行）：讀音的逐字時間、假名行的行尾、對不齊的整行假名的
    /// 逐字時間全部拿掉，讀音的文字留著；只存時間的讀音（文字和它蓋的字一樣）整份拿掉。單位的時間不動。
    pub fn reading_clear_times_plan(&mut self) -> Result<ReadingPlan, ReadingRefusal> {
        self.reading_clear_times_plan_in(false)
    }

    /// 同 [`Session::reading_clear_times_plan`]，但只清目前選到的那一個單位的讀音（驗證面板「讀音的時間落在這個字的範圍外」
    /// 的快速修正「清除此字讀音的時間」）。選到的不是單位時不做。
    pub fn reading_clear_unit_times_plan(&mut self) -> Result<ReadingPlan, ReadingRefusal> {
        self.reading_clear_times_plan_in(true)
    }

    fn reading_clear_times_plan_in(
        &mut self,
        unit_only: bool,
    ) -> Result<ReadingPlan, ReadingRefusal> {
        self.reading_pending = None;
        if self.read_only().is_some() {
            return Err(ReadingRefusal::ReadOnly);
        }
        let (ti, rows) = self.selected_lines()?;
        let only = if unit_only {
            match self.selection.station {
                Station::Unit(w) if self.range().is_none() => Some(w),
                _ => return Err(ReadingRefusal::NoSelection),
            }
        } else {
            None
        };
        let mut doc = self.doc.clone();
        let mut items = Vec::new();
        for li in rows {
            let l = &mut doc.tracks[ti].lines[li];
            if l.kind != LineKind::Lyric {
                continue;
            }
            if let Some(w) = only {
                let lost = l
                    .words
                    .get_mut(w)
                    .map_or(0, crate::edit::actions::clear_word_reading_times);
                if lost > 0 {
                    items.push(TimingItem {
                        line: l.id,
                        text: text_of(l),
                        lost,
                        written: 0,
                        skipped: false,
                    });
                }
                continue;
            }
            let mut lost = usize::from(l.reading_end.take().is_some());
            if let Some(lr) = &mut l.reading_unaligned {
                lost += lr.segments.iter().filter(|x| x.start.is_some()).count();
                lr.segments.clear();
            }
            for w in &mut l.words {
                let chars: Vec<char> = w.text.chars().collect();
                let len = chars.len();
                w.readings.retain_mut(|r| {
                    let n = r.segments.iter().filter(|x| x.start.is_some()).count();
                    if n == 0 {
                        return true;
                    }
                    lost += n;
                    r.segments.clear();
                    // 只存時間的讀音（文字就是它蓋的字）：時間拿掉後整份不留
                    let (a, b) = range_of(r, len);
                    let base: String = chars[a.min(len)..b.min(len)].iter().collect();
                    !(r.span <= 1 && r.text == base)
                });
            }
            if lost > 0 {
                items.push(TimingItem {
                    line: l.id,
                    text: text_of(l),
                    lost,
                    written: 0,
                    skipped: false,
                });
            }
        }
        if items.is_empty() {
            return Err(ReadingRefusal::Unchanged);
        }
        let lost = items.iter().map(|x| x.lost).sum();
        Ok(self.reading_plan_out(ReadingPlan {
            revision: self.revision,
            to: None,
            timing: items,
            aligned: Vec::new(),
            unmatched: Vec::new(),
            units: Vec::new(),
            unread: 0,
            overwritten: 0,
            lost,
            needs_review: true,
            kind: "reading_clear_times",
            doc,
        }))
    }

    /// 試算「自動對齊假名」（整首，主軌與同時歌詞軌）。
    pub fn kana_align_plan(&mut self) -> Result<ReadingPlan, ReadingRefusal> {
        self.reading_pending = None;
        if self.read_only().is_some() {
            return Err(ReadingRefusal::ReadOnly);
        }
        let mut doc = self.doc.clone();
        let mut aligned = Vec::new();
        for t in &mut doc.tracks {
            if !matches!(t.role, TrackRole::Main | TrackRole::Simultaneous) {
                continue;
            }
            for l in &mut t.lines {
                let Some(un) = l.reading_unaligned.clone() else {
                    continue;
                };
                // 整行假名當成一行假名行：每一段一個單位、帶它的開始
                let mut kana = Line::new(l.id);
                kana.start = un.segments.first().and_then(|s| s.start).or(l.start);
                kana.words = if un.segments.is_empty() {
                    vec![Word::new(l.id, un.text.clone())]
                } else {
                    un.segments
                        .iter()
                        .map(|s| {
                            let mut w = Word::new(l.id, s.text.clone());
                            w.start = s.start;
                            w
                        })
                        .collect()
                };
                kana.end = l.reading_end;
                let mut host = l.clone();
                host.reading_unaligned = None;
                match crate::recognize::merge_kana(&mut host, &kana) {
                    Some(lost) => {
                        aligned.push((l.id, text_of(l), true, lost));
                        *l = host;
                    }
                    None => aligned.push((l.id, text_of(l), false, 0)),
                }
            }
        }
        if aligned.is_empty() {
            return Err(ReadingRefusal::NoUnaligned);
        }
        if aligned.iter().all(|x| !x.2) {
            return Err(ReadingRefusal::NotAligned);
        }
        let lost: usize = aligned.iter().map(|x| x.3).sum();
        Ok(self.reading_plan_out(ReadingPlan {
            revision: self.revision,
            to: None,
            timing: Vec::new(),
            aligned,
            unmatched: Vec::new(),
            units: Vec::new(),
            unread: 0,
            overwritten: 0,
            lost,
            needs_review: lost > 0,
            kind: "kana_align",
            doc,
        }))
    }

    /// 輸入的整行假名對不上時標出哪裡（dialogs §6）：照原文的順序，（原文的一段, 對到的假名（照原文寫的是空的）, 對不上）。
    /// 沒有選到行、沒有可以對的字時是空的。
    #[must_use]
    pub fn kana_line_spans(&self, text: &str) -> Vec<(String, String, bool)> {
        let Some((ti, li)) = self.selection.line.and_then(|(t, l)| self.locate(t, l)) else {
            return Vec::new();
        };
        let mut host = self.doc.tracks[ti].lines[li].clone();
        for w in &mut host.words {
            w.readings.clear();
        }
        host.reading_unaligned = None;
        let mut kana = Line::new(host.id);
        kana.words = vec![Word::new(host.id, text.trim())];
        crate::recognize::kana_spans(&host, &kana)
    }

    /// 一行現在的讀音：每個單位（文字, 讀音；只存時間的不列）。沒有這一行時是空的。
    #[must_use]
    pub fn line_readings(&self, line: Id) -> Vec<(String, Vec<String>)> {
        self.doc
            .tracks
            .iter()
            .find_map(|t| t.lines.iter().find(|l| l.id == line))
            .map(|l| {
                l.words
                    .iter()
                    .map(|w| {
                        let kana = w.readings.iter().filter(|r| !time_only(w, r));
                        (w.text.clone(), kana.map(|r| r.text.clone()).collect())
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// 試算「輸入整行假名」（目前行）：`text` 是打的整行假名。
    #[allow(clippy::too_many_lines)]
    pub fn kana_line_plan(&mut self, text: &str) -> Result<ReadingPlan, ReadingRefusal> {
        self.reading_pending = None;
        if self.read_only().is_some() {
            return Err(ReadingRefusal::ReadOnly);
        }
        let (tid, lid) = self.selection.line.ok_or(ReadingRefusal::NoSelection)?;
        let (ti, li) = self.locate(tid, lid).ok_or(ReadingRefusal::NoSelection)?;
        if matches!(
            self.doc.tracks[ti].role,
            TrackRole::Translation | TrackRole::Romanization
        ) {
            return Err(ReadingRefusal::NotReadingTrack);
        }
        let old = &self.doc.tracks[ti].lines[li];
        if old.kind != LineKind::Lyric || old.words.is_empty() {
            return Err(ReadingRefusal::NoSelection);
        }
        let (host, overwritten, lost) = kana_into(old, text)?;
        if host == *old {
            return Err(ReadingRefusal::Unchanged);
        }
        let units: Vec<(String, Vec<String>)> = host
            .words
            .iter()
            .map(|w| {
                (
                    w.text.clone(),
                    w.readings
                        .iter()
                        .filter(|r| !time_only(w, r))
                        .map(|r| r.text.clone())
                        .collect(),
                )
            })
            .collect();
        // 有漢字、卻沒有讀音的單位（跨單位的讀音蓋到的不算）
        let mut covered: BTreeSet<usize> = BTreeSet::new();
        for (wi, w) in host.words.iter().enumerate() {
            for r in &w.readings {
                if !time_only(w, r) {
                    covered.extend(wi..wi + r.span.max(1) as usize);
                }
            }
        }
        let unread = host
            .words
            .iter()
            .enumerate()
            .filter(|(wi, w)| has_han(&w.text) && !covered.contains(wi))
            .count();
        let mut doc = self.doc.clone();
        doc.tracks[ti].lines[li] = host;
        Ok(self.reading_plan_out(ReadingPlan {
            revision: self.revision,
            to: None,
            timing: Vec::new(),
            aligned: Vec::new(),
            unmatched: Vec::new(),
            units,
            unread,
            overwritten,
            lost,
            needs_review: overwritten > 0 || lost > 0,
            kind: "kana_line",
            doc,
        }))
    }

    /// 輸入ルビ的親文字：選取的單位（同一行）；選在行頭、行尾時是整行。
    fn ruby_units(&self) -> Result<(usize, usize, (usize, usize)), ReadingRefusal> {
        let (tid, lid) = self.selection.line.ok_or(ReadingRefusal::NoSelection)?;
        let (ti, li) = self.locate(tid, lid).ok_or(ReadingRefusal::NoSelection)?;
        if matches!(
            self.doc.tracks[ti].role,
            TrackRole::Translation | TrackRole::Romanization
        ) {
            return Err(ReadingRefusal::NotReadingTrack);
        }
        let line = &self.doc.tracks[ti].lines[li];
        if line.kind != LineKind::Lyric || line.words.is_empty() {
            return Err(ReadingRefusal::NoSelection);
        }
        let last = line.words.len() - 1;
        let units = match self.range() {
            Some(r) if r.start.0 != r.end.0 => return Err(ReadingRefusal::CrossLine),
            Some(r) => (r.start.1.min(last), r.end.1.min(last)),
            None => match self.selection.station {
                Station::Unit(i) => (i.min(last), i.min(last)),
                _ => (0, last),
            },
        };
        Ok((ti, li, units))
    }

    /// 「輸入ルビ」對話框的起始內容。
    pub fn ruby_target(&self) -> Result<RubyTarget, ReadingRefusal> {
        let (ti, li, (u0, u1)) = self.ruby_units()?;
        let line = &self.doc.tracks[ti].lines[li];
        let offset = crate::time::offset_of(&self.doc);
        let text: String = line.words[u0..=u1]
            .iter()
            .map(|w| w.text.as_str())
            .collect();
        let span = u32::try_from(u1 - u0 + 1).unwrap_or(u32::MAX);
        let whole = |r: &Reading| {
            r.span == span
                && match &r.base {
                    None => true,
                    Some(b) => {
                        b.from == 0
                            && b.to as usize
                                == scalar(if span > 1 {
                                    &line.words[u1].text
                                } else {
                                    &line.words[u0].text
                                })
                    }
                }
        };
        let (reading, times) = match line.words[u0].readings.iter().find(|r| whole(r)) {
            Some(r) => {
                let mut times = vec![None; scalar(&r.text)];
                let mut at = 0;
                for seg in &r.segments {
                    if let Some(t) = times.get_mut(at) {
                        *t = seg.start.map(|m| i64::from(m.get()) + offset);
                    }
                    at += scalar(&seg.text);
                }
                (r.text.clone(), times)
            }
            None => (String::new(), Vec::new()),
        };
        Ok(RubyTarget {
            line: line.id,
            units: (u0, u1),
            text,
            reading,
            times,
            first_fixed: line.reading_timing == ReadingTiming::Shared,
        })
    }

    /// 試算輸入ルビ：`from`、`to` 是親文字在選取文字裡的範圍（純量值索引，含頭不含尾）；`text` 是讀音（空＝拿掉）；
    /// `times` 是讀音每個字的開始（有效時間；None＝併進前一段），格數要和讀音的字數相同（全部 None 時可以是空的）。
    #[allow(clippy::too_many_lines)]
    pub fn ruby_plan(
        &mut self,
        from: usize,
        to: usize,
        text: &str,
        times: &[Option<i64>],
    ) -> Result<ReadingPlan, ReadingRefusal> {
        self.reading_pending = None;
        if self.read_only().is_some() {
            return Err(ReadingRefusal::ReadOnly);
        }
        let (ti, li, (u0, u1)) = self.ruby_units()?;
        let old = &self.doc.tracks[ti].lines[li];
        if old.reading_unaligned.is_some() {
            return Err(ReadingRefusal::HasUnaligned);
        }
        // 每個單位在整行文字裡的開頭
        let mut starts = Vec::with_capacity(old.words.len() + 1);
        let mut acc = 0usize;
        for w in &old.words {
            starts.push(acc);
            acc += scalar(&w.text);
        }
        starts.push(acc);
        let sel0 = starts[u0];
        let sel_len = starts[u1 + 1] - sel0;
        if from >= to || to > sel_len {
            return Err(ReadingRefusal::BadRange);
        }
        let (g0, g1) = (sel0 + from, sel0 + to);
        // 親文字落在哪幾個單位
        let w0 = (u0..=u1)
            .find(|&w| starts[w] <= g0 && g0 < starts[w + 1])
            .unwrap_or(u0);
        let w1 = (u0..=u1)
            .find(|&w| starts[w] < g1 && g1 <= starts[w + 1])
            .unwrap_or(u1);
        let o0 = g0 - starts[w0];
        let o1 = g1 - starts[w1];
        let span = w1 - w0 + 1;
        let text = text.trim();
        let n = scalar(text);
        if !times.is_empty() && times.len() != n {
            return Err(ReadingRefusal::BadRange);
        }
        let offset = crate::time::offset_of(&self.doc);
        let shared_anchor = old.reading_timing == ReadingTiming::Shared && o0 == 0;
        // 讀音的段：有時間的字開始新的一段
        let mut segments: Vec<Segment> = Vec::new();
        for (k, ch) in text.chars().enumerate() {
            let t = times.get(k).copied().flatten();
            let t = if k == 0 && shared_anchor { None } else { t };
            let start = match t {
                Some(eff) => Some(
                    crate::edit::actions::to_tag(eff, offset)
                        .map_err(|_| ReadingRefusal::BadTime)?,
                ),
                None => None,
            };
            if k == 0 || start.is_some() {
                segments.push(Segment {
                    text: ch.to_string(),
                    start,
                });
            } else if let Some(last) = segments.last_mut() {
                last.text.push(ch);
            }
        }
        if segments.iter().all(|s| s.start.is_none()) {
            segments.clear();
        }
        let new = (!text.is_empty()).then(|| {
            let len_last = scalar(&old.words[w1].text);
            let base = if o0 == 0 && o1 == len_last {
                None
            } else {
                Some(Base {
                    from: u32::try_from(o0).unwrap_or(u32::MAX),
                    to: u32::try_from(o1).unwrap_or(u32::MAX),
                })
            };
            Reading {
                text: text.to_string(),
                base,
                span: u32::try_from(span).unwrap_or(u32::MAX),
                segments,
            }
        });
        // 蓋到的既有讀音（整行文字上的範圍重疊）
        let range_in_line = |wi: usize, r: &Reading| -> (usize, usize) {
            let len = scalar(&old.words[wi].text);
            if r.span <= 1 {
                let (a, b) = range_of(r, len);
                (starts[wi] + a, starts[wi] + b)
            } else {
                let last = (wi + r.span as usize - 1).min(old.words.len() - 1);
                let a = r.base.as_ref().map_or(0, |b| b.from as usize);
                let b = r
                    .base
                    .as_ref()
                    .map_or(scalar(&old.words[last].text), |b| b.to as usize);
                (starts[wi] + a, starts[last] + b)
            }
        };
        let mut host = old.clone();
        let (mut overwritten, mut lost) = (0usize, 0usize);
        let mut removed_any = false;
        for (wi, w) in host.words.iter_mut().enumerate() {
            let ow = &old.words[wi];
            w.readings.retain(|r| {
                let (a, b) = range_in_line(wi, r);
                let hit = a < g1 && g0 < b;
                if hit {
                    removed_any = true;
                    let same_place = wi == w0
                        && new
                            .as_ref()
                            .is_some_and(|n| n.base == r.base && n.span == r.span);
                    match (&new, same_place) {
                        (Some(n), true) => {
                            if n.text != r.text {
                                overwritten += usize::from(!time_only(ow, r));
                                lost += seg_times(r);
                            } else {
                                // 同一份讀音：不見的時間才算丟
                                let keep: Vec<(usize, Option<Ms>)> = {
                                    let mut at = 0;
                                    n.segments
                                        .iter()
                                        .map(|s| {
                                            let x = (at, s.start);
                                            at += scalar(&s.text);
                                            x
                                        })
                                        .collect()
                                };
                                let mut at = 0;
                                for seg in &r.segments {
                                    if seg.start.is_some() && !keep.contains(&(at, seg.start)) {
                                        lost += 1;
                                    }
                                    at += scalar(&seg.text);
                                }
                            }
                        }
                        _ => {
                            overwritten += usize::from(!time_only(ow, r));
                            lost += seg_times(r);
                        }
                    }
                }
                !hit
            });
        }
        if new.is_none() && !removed_any {
            return Err(ReadingRefusal::Unchanged);
        }
        if let Some(n) = new {
            let len = scalar(&host.words[w0].text);
            host.words[w0].readings.push(n);
            host.words[w0].readings.sort_by_key(|r| range_of(r, len).0);
        }
        if host == *old {
            return Err(ReadingRefusal::Unchanged);
        }
        let units: Vec<(String, Vec<String>)> = host
            .words
            .iter()
            .map(|w| {
                (
                    w.text.clone(),
                    w.readings
                        .iter()
                        .filter(|r| !time_only(w, r))
                        .map(|r| r.text.clone())
                        .collect(),
                )
            })
            .collect();
        let mut doc = self.doc.clone();
        doc.tracks[ti].lines[li] = host;
        Ok(self.reading_plan_out(ReadingPlan {
            revision: self.revision,
            to: None,
            timing: Vec::new(),
            aligned: Vec::new(),
            unmatched: Vec::new(),
            units,
            unread: 0,
            overwritten,
            lost,
            needs_review: overwritten > 0 || lost > 0,
            kind: "ruby",
            doc,
        }))
    }

    /// 試算「從全假名文字檔匯入」：`lines` 是檔案的每一行（空行略過）。
    pub fn kana_import_plan(&mut self, lines: &[String]) -> Result<ReadingPlan, ReadingRefusal> {
        self.reading_pending = None;
        if self.read_only().is_some() {
            return Err(ReadingRefusal::ReadOnly);
        }
        let kana: Vec<&str> = lines
            .iter()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .collect();
        if kana.is_empty() {
            return Err(ReadingRefusal::Unchanged);
        }
        let ti = self
            .doc
            .tracks
            .iter()
            .position(|t| t.role == TrackRole::Main)
            .ok_or(ReadingRefusal::NoSelection)?;
        let main = &self.doc.tracks[ti];
        let targets: Vec<usize> = main
            .lines
            .iter()
            .enumerate()
            .filter(|(_, l)| l.kind == LineKind::Lyric && !l.words.is_empty())
            .map(|(i, _)| i)
            .collect();
        let (n, m) = (targets.len(), kana.len());
        let band = 10usize.max(n.abs_diff(m) + 5);
        // 對齊的總計算量（字數相乘）上限：超過的配對當作對不上
        let mut budget: u64 = 50_000_000;
        let mut fits: std::collections::BTreeMap<(usize, usize), (Line, usize, usize)> =
            std::collections::BTreeMap::new();
        for (i, &li) in targets.iter().enumerate() {
            let old = &main.lines[li];
            for (j, k) in kana
                .iter()
                .enumerate()
                .take(m.min(i + band + 1))
                .skip(i.saturating_sub(band))
            {
                let cost = (scalar(&text_of(old)) as u64).saturating_mul(scalar(k) as u64);
                if cost > budget {
                    continue;
                }
                budget -= cost;
                if let Ok(x) = kana_into(old, k) {
                    fits.insert((i, j), x);
                }
            }
        }
        // 最長共同子序列（保留順序）
        let mut dp = vec![vec![0u32; m + 1]; n + 1];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                dp[i][j] = if fits.contains_key(&(i, j)) {
                    dp[i + 1][j + 1] + 1
                } else {
                    dp[i + 1][j].max(dp[i][j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        while i < n && j < m {
            if fits.contains_key(&(i, j)) && dp[i][j] == dp[i + 1][j + 1] + 1 {
                pairs.push((i, j));
                i += 1;
                j += 1;
            } else if dp[i + 1][j] >= dp[i][j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
        if pairs.is_empty() {
            return Err(ReadingRefusal::NotAligned);
        }
        let matched: BTreeSet<usize> = pairs.iter().map(|p| p.1).collect();
        let unmatched: Vec<String> = kana
            .iter()
            .enumerate()
            .filter(|(k, _)| !matched.contains(k))
            .map(|(_, t)| (*t).to_string())
            .collect();
        let mut doc = self.doc.clone();
        let (mut overwritten, mut lost) = (0usize, 0usize);
        let mut aligned = Vec::new();
        for (pi, pj) in pairs {
            let li = targets[pi];
            let (host, ov, lo) = fits
                .remove(&(pi, pj))
                .unwrap_or_else(|| (main.lines[li].clone(), 0, 0));
            if host == main.lines[li] {
                continue;
            }
            overwritten += ov;
            lost += lo;
            aligned.push((host.id, kana[pj].to_string(), true, lo));
            doc.tracks[ti].lines[li] = host;
        }
        if aligned.is_empty() {
            return Err(ReadingRefusal::Unchanged);
        }
        Ok(self.reading_plan_out(ReadingPlan {
            revision: self.revision,
            to: None,
            timing: Vec::new(),
            aligned,
            unmatched,
            units: Vec::new(),
            unread: 0,
            overwritten,
            lost,
            needs_review: true,
            kind: "kana_import",
            doc,
        }))
    }

    /// 套用最近一次讀音指令的試算；一個復原步驟。
    pub fn reading_commit(&mut self, revision: u64) -> Result<super::ChangeSet, ReadingRefusal> {
        let plan = self.reading_pending.take().ok_or(ReadingRefusal::Stale)?;
        if plan.revision != revision || self.revision != revision {
            return Err(ReadingRefusal::Stale);
        }
        let patches = history::diff(&self.doc, &plan.doc);
        let lines: Vec<Id> = patches
            .iter()
            .flat_map(|p| p.lines.iter().map(|x| x.0))
            .collect();
        let count = lines.len();
        self.doc = plan.doc;
        let sel = self.selection;
        self.history.push(Step {
            label: StepLabel {
                kind: plan.kind,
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
        Ok(self.change_set(lines, false))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::edit::open::{OpenRequest, open_lyrics};
    use crate::edit::selection::{Selection, Station};
    use crate::ir::{LineReading, Ms, Segment};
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

    // 合成的句子（不是歌詞）：漢字二字＋假名
    const TEXT: &str = "[00:01.00]<00:01.00>漢<00:01.40>字<00:01.80>です<00:02.20>\n[00:03.00]<00:03.00>明<00:03.40>日<00:03.80>\n";

    fn select(s: &mut Session, li: usize) {
        let t = s.document().tracks[0].id;
        let l = s.document().tracks[0].lines[li].id;
        s.select(Selection::at(t, l, Station::Head));
    }

    fn readings(s: &Session, li: usize) -> Vec<(usize, String)> {
        s.document().tracks[0].lines[li]
            .words
            .iter()
            .enumerate()
            .flat_map(|(wi, w)| w.readings.iter().map(move |r| (wi, r.text.clone())))
            .collect()
    }

    fn spans(s: &Session, li: usize) -> Vec<(usize, String, u32)> {
        s.document().tracks[0].lines[li]
            .words
            .iter()
            .enumerate()
            .flat_map(|(wi, w)| w.readings.iter().map(move |r| (wi, r.text.clone(), r.span)))
            .collect()
    }

    /// 「かんじ」跨「漢」「字」兩個單位、第二段「じ」在 1.4 秒。
    fn with_timed_reading(s: &mut Session) {
        select(s, 0);
        let plan = s.kana_line_plan("かんじです").unwrap();
        s.reading_commit(plan.revision).unwrap();
        s.doc.tracks[0].lines[0].words[0].readings[0].segments = vec![
            Segment {
                text: "かん".into(),
                start: None,
            },
            Segment {
                text: "じ".into(),
                start: Ms::new(1400),
            },
        ];
        s.rebuild_rows();
    }

    /// 對不上時指出是哪一段（dialogs §6「對不齊的地方標出」）；一行現在的讀音列得出來。
    #[test]
    fn a_kana_line_that_does_not_fit_shows_where() {
        let mut s =
            session("[00:01.00]<00:01.00>風<00:02.00>が<00:03.00>空<00:04.00>へ<00:05.00>\n");
        let t = s.document().main_track().unwrap();
        let (tid, lid) = (t.id, t.lines[0].id);
        s.select(Selection::at(tid, lid, Station::Head));
        // 少打「空」的讀音：完整對齊不成立，標出「空」那一段
        assert_eq!(
            s.kana_line_plan("かぜがへ").unwrap_err(),
            ReadingRefusal::NotAligned
        );
        let spans = s.kana_line_spans("かぜがへ");
        assert_eq!(
            spans
                .iter()
                .map(|x| (x.0.as_str(), x.1.as_str(), x.2))
                .collect::<Vec<_>>(),
            [
                ("風", "かぜ", false),
                ("が", "", false),
                ("空", "", true),
                ("へ", "", false)
            ]
        );
        // 對得上的一行：沒有對不上的段
        assert!(s.kana_line_spans("かぜがそらへ").iter().all(|x| !x.2));
        let plan = s.kana_line_plan("かぜがそらへ").unwrap();
        s.reading_commit(plan.revision).unwrap();
        let now = s.line_readings(lid);
        assert_eq!(now[0], ("風".to_string(), vec!["かぜ".to_string()]));
        assert_eq!(now[1], ("が".to_string(), Vec::new()));
    }

    #[test]
    fn kana_line_aligns_to_units_and_keeps_times_of_equal_readings() {
        let mut s = session(TEXT);
        select(&mut s, 0);
        let plan = s.kana_line_plan("かんじです").unwrap();
        // 沒有時間的整行假名分不出漢、字各讀什麼：一份跨兩個單位的讀音（IR-6）；「です」照原文
        assert_eq!(plan.unread, 0);
        assert!(!plan.needs_review);
        assert_eq!(plan.units[0].1, ["かんじ"]);
        s.reading_commit(plan.revision).unwrap();
        assert_eq!(spans(&s, 0), [(0, "かんじ".into(), 2)]);
        // 模式不變
        assert_eq!(
            s.document().tracks[0].lines[0].reading_timing,
            ReadingTiming::Shared
        );
        s.undo().unwrap();
        assert!(readings(&s, 0).is_empty());
        // 同一份讀音（文字、範圍相同）留著原本的逐字時間；改成別的算覆寫、時間算丟
        with_timed_reading(&mut s);
        assert_eq!(
            s.kana_line_plan("かんじです").unwrap_err(),
            ReadingRefusal::Unchanged
        );
        let plan = s.kana_line_plan("おとこです").unwrap();
        assert_eq!((plan.overwritten, plan.lost), (1, 1));
        assert!(plan.needs_review);
        // 對不上：不套用
        assert_eq!(
            s.kana_line_plan("abc").unwrap_err(),
            ReadingRefusal::NotAligned
        );
        // 清空＝拿掉這一行的讀音
        let plan = s.kana_line_plan("").unwrap();
        assert_eq!((plan.overwritten, plan.lost), (1, 1));
    }

    #[test]
    fn clearing_reading_times_keeps_the_text_and_lists_losses() {
        // 讀音的逐字時間拿掉、文字留著；單位的時間不動；沒有時間可清時不做
        let mut s = session(TEXT);
        with_timed_reading(&mut s);
        let units_before: Vec<Option<Ms>> = s.document().tracks[0].lines[0]
            .words
            .iter()
            .map(|w| w.start)
            .collect();
        let plan = s.reading_clear_times_plan().unwrap();
        assert!(plan.lost >= 1 && plan.needs_review);
        s.reading_commit(plan.revision).unwrap();
        let l = &s.document().tracks[0].lines[0];
        let r = &l.words[0].readings[0];
        assert!(
            !r.text.is_empty() && r.segments.is_empty(),
            "文字留著、時間拿掉"
        );
        assert_eq!(
            l.words.iter().map(|w| w.start).collect::<Vec<_>>(),
            units_before
        );
        assert_eq!(
            s.reading_clear_times_plan().unwrap_err(),
            ReadingRefusal::Unchanged
        );
        // 復原回到有時間
        s.undo().unwrap();
        assert!(
            !s.document().tracks[0].lines[0].words[0].readings[0]
                .segments
                .is_empty()
        );
    }

    #[test]
    fn clearing_a_unit_time_also_clears_its_reading_times() {
        // 「清除時間」作用在單位時，連同這個單位讀音的逐字時間（讀音的字留著）
        use crate::edit::actions::TimeAction;
        let mut s = session(TEXT);
        with_timed_reading(&mut s);
        let t = s.document().tracks[0].id;
        let l = s.document().tracks[0].lines[0].id;
        s.select(Selection::at(t, l, Station::Unit(0)));
        s.apply_time(TimeAction::Clear {
            station: Station::Unit(0),
        })
        .unwrap();
        let line = &s.document().tracks[0].lines[0];
        assert_eq!(line.words[0].start, None);
        let r = &line.words[0].readings[0];
        assert!(
            !r.text.is_empty() && r.segments.is_empty(),
            "字留著、時間拿掉"
        );
        // 別的單位不動
        assert!(line.words[1].start.is_some());
        // 單位沒有時間、讀音也沒有時間：沒有可清的
        assert_eq!(
            s.apply_time(TimeAction::Clear {
                station: Station::Unit(0),
            })
            .unwrap_err(),
            crate::edit::actions::Refusal::Unchanged
        );
        // 單位沒有時間、讀音還有時間：照樣清讀音
        s.undo().unwrap();
        s.doc.tracks[0].lines[0].words[0].start = None;
        s.rebuild_rows();
        s.apply_time(TimeAction::Clear {
            station: Station::Unit(0),
        })
        .unwrap();
        assert!(
            s.document().tracks[0].lines[0].words[0].readings[0]
                .segments
                .is_empty()
        );
    }

    #[test]
    fn clearing_one_units_reading_times_leaves_the_rest_of_the_line() {
        // 驗證面板的快速修正「清除此字讀音的時間」：只有選到的那一個單位
        let mut s = session(TEXT);
        with_timed_reading(&mut s);
        s.doc.tracks[0].lines[0].reading_end = Ms::new(2200);
        s.rebuild_rows();
        let t = s.document().tracks[0].id;
        let l = s.document().tracks[0].lines[0].id;
        // 選到的不是單位：不做
        s.select(Selection::at(t, l, Station::Head));
        assert_eq!(
            s.reading_clear_unit_times_plan().unwrap_err(),
            ReadingRefusal::NoSelection
        );
        s.select(Selection::at(t, l, Station::Unit(0)));
        let plan = s.reading_clear_unit_times_plan().unwrap();
        assert_eq!(plan.lost, 1);
        s.reading_commit(plan.revision).unwrap();
        let line = &s.document().tracks[0].lines[0];
        assert!(line.words[0].readings[0].segments.is_empty());
        // 單位的時間、假名行的行尾不動（整行的「清除讀音的時間」才拿掉行尾）
        assert!(line.words[0].start.is_some());
        assert_eq!(line.reading_end, Ms::new(2200));
        assert_eq!(
            s.reading_clear_unit_times_plan().unwrap_err(),
            ReadingRefusal::Unchanged
        );
    }

    #[test]
    fn kana_timing_toggles_and_lists_losses() {
        let mut s = session(TEXT);
        with_timed_reading(&mut s);
        // 共用 → 獨立：第一段寫成單位存下來的開始（1.0 秒），不丟
        let plan = s.kana_timing_plan().unwrap();
        assert_eq!(plan.to, Some(ReadingTiming::Independent));
        assert_eq!(plan.timing[0].written, 1);
        assert!(!plan.needs_review);
        s.reading_commit(plan.revision).unwrap();
        let l = &s.document().tracks[0].lines[0];
        assert_eq!(l.reading_timing, ReadingTiming::Independent);
        let segs = &l.words[0].readings[0].segments;
        assert_eq!(
            (segs[0].start, segs[1].start),
            (Ms::new(1000), Ms::new(1400))
        );
        // 獨立 → 共用：丟掉行尾與第一段的時間（段內的「じ」留著），先列出
        s.doc.tracks[0].lines[0].reading_end = Ms::new(2200);
        s.rebuild_rows();
        let plan = s.kana_timing_plan().unwrap();
        assert_eq!(plan.to, Some(ReadingTiming::Shared));
        assert_eq!(plan.timing[0].lost, 2);
        assert!(plan.needs_review);
        s.reading_commit(plan.revision).unwrap();
        let l = &s.document().tracks[0].lines[0];
        let segs = &l.words[0].readings[0].segments;
        assert!(l.reading_end.is_none());
        assert_eq!((segs[0].start, segs[1].start), (None, Ms::new(1400)));
        // 有對不齊的整行假名：改回共用時略過
        s.doc.tracks[0].lines[1].reading_timing = ReadingTiming::Independent;
        s.doc.tracks[0].lines[1].reading_unaligned = Some(LineReading {
            text: "あした".into(),
            segments: Vec::new(),
        });
        s.rebuild_rows();
        select(&mut s, 1);
        assert_eq!(
            s.kana_timing_plan().unwrap_err(),
            ReadingRefusal::OnlyUnaligned
        );
        // 兩行一起改回共用：第一行改、第二行略過並列出
        s.doc.tracks[0].lines[0].reading_timing = ReadingTiming::Independent;
        s.rebuild_rows();
        let (t, l0, l1) = (
            s.document().tracks[0].id,
            s.document().tracks[0].lines[0].id,
            s.document().tracks[0].lines[1].id,
        );
        s.select(Selection {
            line: Some((t, l0)),
            station: Station::Head,
            anchor: Some((l1, Station::Head)),
        });
        let plan = s.kana_timing_plan().unwrap();
        assert_eq!(plan.timing.len(), 2);
        assert!(!plan.timing[0].skipped && plan.timing[1].skipped && plan.needs_review);
    }

    #[test]
    fn auto_align_places_unaligned_kana() {
        let mut s = session(TEXT);
        {
            let l = &mut s.doc.tracks[0].lines[1];
            l.reading_timing = ReadingTiming::Independent;
            l.reading_unaligned = Some(LineReading {
                text: "あした".into(),
                segments: vec![
                    Segment {
                        text: "あ".into(),
                        start: Ms::new(3000),
                    },
                    Segment {
                        text: "した".into(),
                        start: Ms::new(3400),
                    },
                ],
            });
            s.rebuild_rows();
        }
        let plan = s.kana_align_plan().unwrap();
        assert_eq!(plan.aligned.len(), 1);
        assert!(plan.aligned[0].2);
        s.reading_commit(plan.revision).unwrap();
        let l = &s.document().tracks[0].lines[1];
        assert!(l.reading_unaligned.is_none());
        assert_eq!(l.reading_timing, ReadingTiming::Independent);
        assert!(!readings(&s, 1).is_empty());
        // 沒有了：拒絕
        assert_eq!(
            s.kana_align_plan().unwrap_err(),
            ReadingRefusal::NoUnaligned
        );
    }

    #[test]
    fn ruby_input_on_units_and_ranges() {
        let mut s = session(TEXT);
        let t = s.document().tracks[0].id;
        let l = s.document().tracks[0].lines[0].id;
        // 選「漢」：整個單位、沒有既有讀音
        s.select(Selection::at(t, l, Station::Unit(0)));
        let target = s.ruby_target().unwrap();
        assert_eq!((target.text.as_str(), target.reading.as_str()), ("漢", ""));
        assert!(target.first_fixed);
        let plan = s.ruby_plan(0, 1, "かん", &[]).unwrap();
        assert!(!plan.needs_review);
        s.reading_commit(plan.revision).unwrap();
        assert_eq!(spans(&s, 0), [(0, "かん".into(), 1)]);
        // 再開：預先帶出這份讀音；改時間（第二個字 1.2 秒；共用的行第一段不存）
        let target = s.ruby_target().unwrap();
        assert_eq!(target.reading, "かん");
        let plan = s.ruby_plan(0, 1, "かん", &[Some(900), Some(1200)]).unwrap();
        assert!(!plan.needs_review);
        s.reading_commit(plan.revision).unwrap();
        let r = &s.document().tracks[0].lines[0].words[0].readings[0];
        assert_eq!(r.segments.len(), 2);
        assert_eq!(
            (r.segments[0].start, r.segments[1].start),
            (None, Ms::new(1200))
        );
        // 改讀音文字：覆寫、丟 1 個時間 → 先列出
        let plan = s.ruby_plan(0, 1, "かむ", &[]).unwrap();
        assert_eq!((plan.overwritten, plan.lost), (1, 1));
        // 範圍選兩個單位：一份跨單位的讀音，蓋到「漢」上那一份
        let (l0, _) = (l, ());
        s.select(Selection {
            line: Some((t, l0)),
            station: Station::Unit(1),
            anchor: Some((l0, Station::Unit(0))),
        });
        let plan = s.ruby_plan(0, 2, "かんじ", &[]).unwrap();
        assert_eq!((plan.overwritten, plan.lost), (1, 1));
        s.reading_commit(plan.revision).unwrap();
        assert_eq!(spans(&s, 0), [(0, "かんじ".into(), 2)]);
        // 只蓋「字」（選取文字的第 2 個字）：跨單位那一份被拿掉
        let plan = s.ruby_plan(1, 2, "じ", &[]).unwrap();
        assert_eq!(plan.overwritten, 1);
        // 讀音留空＝拿掉
        let plan = s.ruby_plan(0, 2, "", &[]).unwrap();
        s.reading_commit(plan.revision).unwrap();
        assert!(readings(&s, 0).is_empty());
        assert_eq!(
            s.ruby_plan(0, 2, "", &[]).unwrap_err(),
            ReadingRefusal::Unchanged
        );
        // 範圍不對、跨行、格數不合
        assert_eq!(
            s.ruby_plan(1, 1, "x", &[]).unwrap_err(),
            ReadingRefusal::BadRange
        );
        assert_eq!(
            s.ruby_plan(0, 1, "かん", &[None]).unwrap_err(),
            ReadingRefusal::BadRange
        );
        let l1 = s.document().tracks[0].lines[1].id;
        s.select(Selection {
            line: Some((t, l1)),
            station: Station::Unit(0),
            anchor: Some((l0, Station::Unit(0))),
        });
        assert_eq!(s.ruby_target().unwrap_err(), ReadingRefusal::CrossLine);
    }

    #[test]
    fn ruby_input_on_independent_lines_stores_the_first_time() {
        let mut s = session(TEXT);
        s.doc.tracks[0].lines[1].reading_timing = ReadingTiming::Independent;
        s.rebuild_rows();
        let t = s.document().tracks[0].id;
        let l = s.document().tracks[0].lines[1].id;
        s.select(Selection::at(t, l, Station::Unit(0)));
        assert!(!s.ruby_target().unwrap().first_fixed);
        let plan = s.ruby_plan(0, 1, "あ", &[Some(3050)]).unwrap();
        s.reading_commit(plan.revision).unwrap();
        let r = &s.document().tracks[0].lines[1].words[0].readings[0];
        assert_eq!(r.segments[0].start, Ms::new(3050));
        // 對不齊的整行假名在：不做
        s.doc.tracks[0].lines[1].reading_unaligned = Some(LineReading {
            text: "あした".into(),
            segments: Vec::new(),
        });
        s.rebuild_rows();
        assert_eq!(
            s.ruby_plan(0, 1, "あ", &[]).unwrap_err(),
            ReadingRefusal::HasUnaligned
        );
    }

    #[test]
    fn kana_file_import_pairs_lines_in_order() {
        let mut s = session("[00:01.00]漢字です\n[00:03.00]明日\n[00:05.00]空\n[00:07.00]海です\n");
        let lines: Vec<String> = ["かんじです", "", "あした", "まったくちがうぶん", "うみです"]
            .iter()
            .map(|x| (*x).to_string())
            .collect();
        let plan = s.kana_import_plan(&lines).unwrap();
        assert!(plan.needs_review);
        let got: Vec<&str> = plan.aligned.iter().map(|x| x.1.as_str()).collect();
        assert_eq!(got, ["かんじです", "あした", "うみです"]);
        assert_eq!(plan.unmatched, ["まったくちがうぶん"]);
        s.reading_commit(plan.revision).unwrap();
        assert!(!readings(&s, 0).is_empty() && !readings(&s, 1).is_empty());
        assert!(readings(&s, 2).is_empty() && !readings(&s, 3).is_empty());
        // 再匯入同一份：沒有要改的；全都對不上
        assert_eq!(
            s.kana_import_plan(&lines).unwrap_err(),
            ReadingRefusal::Unchanged
        );
        assert_eq!(
            s.kana_import_plan(&["xyz".to_string()]).unwrap_err(),
            ReadingRefusal::NotAligned
        );
        // 一步復原
        s.undo().unwrap();
        assert!((0..4).all(|i| readings(&s, i).is_empty()));
    }
}
