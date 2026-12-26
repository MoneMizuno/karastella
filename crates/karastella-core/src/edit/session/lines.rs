//! 行的指令（studio-ui §2.2「歌詞」、§1.9、§2.4；design/tap-flow §5.1 的表；ir-reference §8）：
//! 插入行（在上方／在下方）、分割行、與下一行合併、刪除行。
//!
//! - 和切分一樣先試算（[`Session::line_plan`]）再套用（[`Session::line_commit`]）：試算在文件的複本上做完、照組排好，
//!   套用時和目前的文件比出修補（[`crate::edit::history::diff`]），整個是一個復原步驟。
//! - **分割行**：在選取的單位前面斷開；原本的行尾給後半行，後半行的行頭取它第一個單位的時間；配對行留給前半行；
//!   同時歌詞行的後半行不配對。不會丟時間，直接套用。格式屬性照 formats/README §10.9（模板兩半都拿掉、識別碼與
//!   壞掉的時間行的原文只留給前半）。
//! - **與下一行合併**：同一條軌的下一行（照軌裡的順序＝歌詞表的列序；原樣行略過）。前一行的行尾、後一行與它第一個
//!   單位不同值的行頭會丟；行層的欄位（演唱者、行標記、假名行時間…）不同時預設留前一行的，在影響預覽可以改留後一行的。合併主歌詞行時，
//!   配對行照 ir-reference §8：翻譯、羅馬字與沒有自己時間的同時歌詞行併進前一行在同一條軌的配對行（沒有就改配對到前一行），
//!   有自己時間的同時歌詞行不併——前一行在那條軌沒有配對行時改配對到前一行，否則解除配對、留著。
//! - **刪除行**：範圍跨好幾行時刪範圍裡的每一行（剪下、刪除鍵也走這裡）。主歌詞行的翻譯、羅馬字配對行一起刪；同時歌詞配對行有自己的時間就解除配對、留著，沒有就一起刪。
//!   有自己的時間（含跟著刪的配對行）先給你看（studio-ui §2.2）。
//! - **插入行**：一行空的歌詞行（沒有單位、沒有時間）。同時歌詞列上：在下方＝同一條軌、緊接在這一行後面，不配對；
//!   在上方＝這一行是那一組在那條軌上的第一行時不做（新行沒有配對也沒有時間，只能排在前一行後面，會跑到上一組；
//!   狀態列建議改用在下方），其餘插在上面。翻譯、羅馬字軌的行用翻譯面板新增，這裡不處理。
//! - 有對不齊的整行假名、或讀音照選的方式拆不開時，不分割也不合併（目前不支援）。

use super::Session;
use crate::edit::groups;
use crate::edit::history::{self, Step, StepLabel};
use crate::edit::seg::Loss;
use crate::edit::selection::{Selection, Station};
use crate::ir::{Document, Id, Line, LineKind, Ms, ReadingTiming, TrackRole};

/// 行的指令。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineAction {
    InsertAbove,
    InsertBelow,
    /// 分割行；切在跨單位ルビ中間時拒絕（`CrossingReading`），改用 `SplitWith` 選怎麼處理那份ルビ
    Split,
    /// 分割行，切在跨單位ルビ中間時照選的處理（IR-6；取消操作＝不做）
    SplitWith(CrossChoice),
    Join,
    /// 與下一行合併，行層的欄位（演唱者、行標記、假名行時間…）不同時留後一行的
    JoinKeepSecond,
    Delete,
}

/// 分割行切在跨單位ルビ中間時（ir-reference §12 IR-6）：拆成兩邊各自的讀音，或取消此ルビ。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CrossChoice {
    /// 取消此ルビ（連同它的逐字時間，先列出）
    Drop,
    /// 拆成兩邊各自的讀音：`at` 是讀音文字裡的位置；`keep`：共用主行的行裡後段第一個假名本來有時間時，改成獨立留著
    Cut { at: usize, keep: bool },
}

/// 預覽的一項。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineItem {
    pub track: Id,
    pub line: Id,
    /// inserted、deleted、split、joined、merged_pair（配對行併進前一行的配對行）、repaired（改配對到前一行）、unpaired（解除配對、留著）
    pub what: &'static str,
    pub before: String,
    pub after: String,
    pub losses: Vec<Loss>,
}

/// 試算的結果。
#[derive(Clone, Debug, PartialEq)]
pub struct LinePlan {
    pub revision: u64,
    /// 復原步驟的名稱：line_insert、line_split、line_join、line_delete
    pub kind: &'static str,
    pub items: Vec<LineItem>,
    /// 行層的欄位不同（留哪一行的見 `kept_second`）
    pub attr_conflicts: usize,
    /// 合併行：行層的欄位留後一行的（[`LineAction::JoinKeepSecond`]）
    pub kept_second: bool,
    /// 合併行：下一行在別組（非主軌）——併到那條軌的第幾行、那一行屬於主歌詞第幾行那一組（0＝第一行之前；studio-ui §1.9）
    pub joins_group: Option<(usize, usize)>,
    pub needs_review: bool,
    pub selection_after: Selection,
    doc: Document,
}

impl LinePlan {
    /// 別的指令（貼上）在複本上做完時組成試算結果。
    pub(super) fn new(
        revision: u64,
        kind: &'static str,
        items: Vec<LineItem>,
        needs_review: bool,
        selection_after: Selection,
        doc: Document,
    ) -> LinePlan {
        LinePlan {
            revision,
            kind,
            items,
            attr_conflicts: 0,
            kept_second: false,
            joins_group: None,
            needs_review,
            selection_after,
            doc,
        }
    }

    pub fn losses(&self) -> usize {
        self.items.iter().map(|i| i.losses.len()).sum()
    }
}

/// 不做的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineRefusal {
    ReadOnly,
    NoSelection,
    /// 翻譯、羅馬字軌的行（插入、分割、合併不在這裡做）
    NotLineTrack,
    /// 分割：要選第二個以後的單位
    CannotSplitLine,
    /// 合併：同一條軌沒有下一行
    NoNextLine,
    /// 在上方：這一行是那一組在那條軌上的第一行
    InsertAboveFirstInGroup,
    /// 讀音跨到斷開處（照選的拆不開）、對不齊的整行假名（目前不支援）
    HasReadings,
    /// 分割行切在跨單位ルビ中間：要你選拆開或取消此ルビ（IR-6）
    CrossingReading,
    /// 原樣行不分割、不合併
    NotLyric,
    /// 貼上：剪貼簿的內容看不懂
    BadClip,
    /// 貼上：照偏移換算後有時間是負的
    NegativeTime,
    Stale,
}

fn text_of(l: &Line) -> String {
    l.words.iter().map(|w| w.text.as_str()).collect()
}

/// 這一行有沒有存下來的時間（ir-reference §8「有自己的時間」）。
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
        || l.reading_unaligned
            .as_ref()
            .is_some_and(|r| r.segments.iter().any(|s| s.start.is_some()))
}

/// 一行所有存下來的時間（刪除時列出）。
fn all_times(l: &Line) -> Vec<Loss> {
    let text = text_of(l);
    let mut out = Vec::new();
    let mut push = |end, v: Option<Ms>| {
        if let Some(value) = v {
            out.push(Loss {
                word: l.id,
                text: text.clone(),
                end,
                value,
            });
        }
    };
    push(false, l.start);
    push(true, l.end);
    push(true, l.reading_end);
    for w in &l.words {
        push(false, w.start);
        push(true, w.end);
        for r in &w.readings {
            for s in &r.segments {
                push(false, s.start);
            }
        }
    }
    if let Some(r) = &l.reading_unaligned {
        for s in r.segments.iter() {
            push(false, s.start);
        }
    }
    out
}

/// 拿掉模板（formats/README §10.9：文字變了）；`first`＝前半行（識別碼與壞掉的時間行的原文只留給它）。
fn split_attrs(l: &mut Line, first: bool) {
    l.format_attrs.retain(|k, _| {
        !k.ends_with(".markup")
            && (first
                || !matches!(
                    k.as_str(),
                    "vtt.id"
                        | "srt.bad_timing"
                        | "vtt.bad_timing"
                        | "reading_raw"
                        | "reading_raw_basis"
                ))
    });
}

/// 兩行接成一行（合併行、合併配對行共用）：回傳合併後的行與丟掉的時間。`second`：行層的欄位不同時留後一行的。
fn join_two(a: &Line, b: &Line, second: bool) -> (Line, Vec<Loss>) {
    let mut out = a.clone();
    let mut losses = Vec::new();
    let text = text_of(a);
    if let Some(v) = a.end {
        losses.push(Loss {
            word: a.id,
            text: text.clone(),
            end: true,
            value: v,
        });
    }
    if let Some(v) = a.reading_end {
        losses.push(Loss {
            word: a.id,
            text,
            end: true,
            value: v,
        });
    }
    // 後一行的行頭：和它第一個單位同值時時間仍在單位上；不同值（或沒有單位）才算丟
    if let Some(v) = b.start
        && b.words.first().and_then(|w| w.start) != Some(v)
    {
        losses.push(Loss {
            word: b.id,
            text: text_of(b),
            end: false,
            value: v,
        });
    }
    if second {
        out.singers.clone_from(&b.singers);
        out.marks = b.marks;
        out.singer_prefix.clone_from(&b.singer_prefix);
        out.seg_manual = b.seg_manual;
        if a.reading_timing != b.reading_timing {
            losses.extend(convert_timing(
                &mut out.words,
                a.start,
                a.reading_timing,
                b.reading_timing,
            ));
            out.reading_timing = b.reading_timing;
        }
    }
    let timing = out.reading_timing;
    // 兩行的假名行時間不同：合併後照留下的那一行的。另一行的讀音跟著換寫法——
    // 改成獨立：第一段的時間寫成實際的值（不丟）；改成共用：從第一個字起的讀音不能存第一段的時間，和單位的開始不同的列為丟失，
    // 讀音行尾也存不下（ir-reference §4.6）
    let mut b = b.clone();
    if timing != b.reading_timing {
        let line_start = b.start;
        losses.extend(convert_timing(
            &mut b.words,
            line_start,
            b.reading_timing,
            timing,
        ));
        if timing == ReadingTiming::Shared
            && let Some(v) = b.reading_end.take()
        {
            losses.push(Loss {
                word: b.id,
                text: text_of(&b),
                end: true,
                value: v,
            });
        }
        b.reading_timing = timing;
    }
    out.words.extend(b.words.iter().cloned());
    out.end = b.end;
    out.reading_end = b.reading_end;
    out.trailing_ws.clone_from(&b.trailing_ws);
    out.raw = None;
    out.format_attrs.retain(|k, _| !k.ends_with(".markup"));
    (out, losses)
}

/// 單位的讀音從一種假名行時間換到另一種的寫法（合併行、貼上單位時；ir-reference §4.6）：
/// - 改成獨立：從第一個字起的讀音，第一段的時間寫成實際的值（單位的開始；第一個單位沒有時用 `line_start`），不丟。
/// - 改成共用：從第一個字起的讀音不能存第一段的時間；和單位的開始不同的，回傳為丟失。
pub(super) fn convert_timing(
    words: &mut [crate::ir::Word],
    line_start: Option<Ms>,
    from: ReadingTiming,
    to: ReadingTiming,
) -> Vec<Loss> {
    let mut losses = Vec::new();
    // 共用 → 共用也照規則整理一次：片段可能來自外部的剪貼簿，從第一個字起的讀音存著第一段的開始時拿掉（丟失照列）
    if from == to && to == ReadingTiming::Independent {
        return losses;
    }
    match to {
        ReadingTiming::Independent => {
            let Some(first) = words.first().map(|w| w.id) else {
                return losses;
            };
            let mut tmp = Line::new(first);
            tmp.start = line_start;
            tmp.reading_timing = ReadingTiming::Independent;
            tmp.words = words.to_vec();
            crate::recognize::first_times(&mut tmp, |_, _| true);
            for (w, n) in words.iter_mut().zip(tmp.words) {
                *w = n;
            }
        }
        ReadingTiming::Shared => {
            for (wi, w) in words.iter_mut().enumerate() {
                let eff = w.start.or(if wi == 0 { line_start } else { None });
                for r in &mut w.readings {
                    if !r.base.is_none_or(|x| x.from == 0) {
                        continue;
                    }
                    if let Some(v) = r.segments.first_mut().and_then(|seg| seg.start.take())
                        && Some(v) != eff
                    {
                        losses.push(Loss {
                            word: w.id,
                            text: w.text.clone(),
                            end: false,
                            value: v,
                        });
                    }
                }
            }
        }
    }
    losses
}

fn same_line_fields(a: &Line, b: &Line) -> bool {
    a.singers == b.singers
        && a.marks == b.marks
        && a.reading_timing == b.reading_timing
        && a.singer_prefix == b.singer_prefix
        && a.seg_manual == b.seg_manual
}

impl Session {
    /// 試算行的指令（不改文件）；結果留著給 [`Session::line_commit`]。
    #[allow(clippy::too_many_lines)]
    pub fn line_plan(&mut self, action: LineAction) -> Result<LinePlan, LineRefusal> {
        self.line_pending = None;
        if self.read_only().is_some() {
            return Err(LineRefusal::ReadOnly);
        }
        if self.selection.line.is_none()
            && matches!(action, LineAction::InsertAbove | LineAction::InsertBelow)
        {
            return self.insert_at_end();
        }
        let (tid, lid) = self.selection.line.ok_or(LineRefusal::NoSelection)?;
        let (ti, li) = self.locate(tid, lid).ok_or(LineRefusal::NoSelection)?;
        let mut doc = self.doc.clone();
        let mut next = doc.next_id.get();
        let mut alloc = || {
            let id = Id::new(next).unwrap_or_else(|| unreachable!());
            next = next.saturating_add(1);
            id
        };
        let role = doc.tracks[ti].role;
        let line = doc.tracks[ti].lines[li].clone();
        let lyric_track = matches!(role, TrackRole::Main | TrackRole::Simultaneous);
        let mut items = Vec::new();
        let mut attr_conflicts = 0;
        let mut joins_group = None;
        let sel;
        let kind = match action {
            LineAction::InsertAbove | LineAction::InsertBelow => {
                if !lyric_track {
                    return Err(LineRefusal::NotLineTrack);
                }
                let at = if action == LineAction::InsertBelow {
                    li + 1
                } else {
                    if role == TrackRole::Simultaneous {
                        let main = doc.main_track().cloned();
                        let own = groups::owners(main.as_ref(), &doc.tracks[ti]);
                        if li == 0 || own[li - 1] != own[li] {
                            return Err(LineRefusal::InsertAboveFirstInGroup);
                        }
                    }
                    li
                };
                let mut new = Line::new(alloc());
                new.kind = LineKind::Lyric;
                items.push(LineItem {
                    track: tid,
                    line: new.id,
                    what: "inserted",
                    before: String::new(),
                    after: String::new(),
                    losses: Vec::new(),
                });
                sel = Selection::at(tid, new.id, Station::Head);
                doc.tracks[ti].lines.insert(at, new);
                "line_insert"
            }
            LineAction::Split | LineAction::SplitWith(_) => {
                if !lyric_track {
                    return Err(LineRefusal::NotLineTrack);
                }
                if line.kind != LineKind::Lyric {
                    return Err(LineRefusal::NotLyric);
                }
                let i = match self.selection.station {
                    Station::Unit(i) if i >= 1 && i < line.words.len() => i,
                    _ => return Err(LineRefusal::CannotSplitLine),
                };
                if line.reading_unaligned.is_some() {
                    return Err(LineRefusal::HasReadings);
                }
                let mut line = line;
                let bound = crate::edit::readings::unit_spans(&line.words)[i].0;
                if let Some((owner, reading)) = crate::edit::readings::crossing(&line, bound) {
                    let lost: Vec<(usize, String, Vec<Ms>)> = match action {
                        LineAction::SplitWith(CrossChoice::Cut { at, keep }) => {
                            crate::edit::readings::cut_at(&mut line, &[bound], &[at], keep)
                                .map_err(|_| LineRefusal::HasReadings)?
                        }
                        LineAction::SplitWith(CrossChoice::Drop) => {
                            line.words[owner].readings.retain(|r| *r != reading);
                            vec![(
                                owner,
                                reading.text.clone(),
                                reading.segments.iter().filter_map(|s| s.start).collect(),
                            )]
                        }
                        _ => return Err(LineRefusal::CrossingReading),
                    };
                    for (w, text, times) in lost {
                        let id = line.words.get(w).map_or(line.id, |x| x.id);
                        items.push(LineItem {
                            track: tid,
                            line: line.id,
                            what: "reading_dropped",
                            before: text.clone(),
                            after: String::new(),
                            losses: times
                                .into_iter()
                                .map(|value| Loss {
                                    word: id,
                                    text: text.clone(),
                                    end: false,
                                    value,
                                })
                                .collect(),
                        });
                    }
                }
                let mut first = line.clone();
                first.words.truncate(i);
                first.end = None;
                first.reading_end = None;
                first.marks.end = false;
                first.raw = None;
                first.trailing_ws = None;
                split_attrs(&mut first, true);
                let mut second = line.clone();
                second.id = alloc();
                second.words = line.words[i..].to_vec();
                second.start = second.words.first().and_then(|w| w.start);
                second.pair = None;
                second.singer_prefix = None;
                second.raw = None;
                split_attrs(&mut second, false);
                items.push(LineItem {
                    track: tid,
                    line: line.id,
                    what: "split",
                    before: text_of(&line),
                    after: format!("{} ／ {}", text_of(&first), text_of(&second)),
                    losses: Vec::new(),
                });
                sel = Selection::at(tid, second.id, Station::Unit(0));
                doc.tracks[ti].lines[li] = first;
                doc.tracks[ti].lines.insert(li + 1, second);
                "line_split"
            }
            LineAction::Join | LineAction::JoinKeepSecond => {
                let second = action == LineAction::JoinKeepSecond;
                if !lyric_track {
                    return Err(LineRefusal::NotLineTrack);
                }
                if line.kind != LineKind::Lyric {
                    return Err(LineRefusal::NotLyric);
                }
                let nj = (li + 1..doc.tracks[ti].lines.len())
                    .find(|&k| doc.tracks[ti].lines[k].kind == LineKind::Lyric)
                    .ok_or(LineRefusal::NoNextLine)?;
                let b = doc.tracks[ti].lines[nj].clone();
                if line.reading_unaligned.is_some() || b.reading_unaligned.is_some() {
                    return Err(LineRefusal::HasReadings);
                }
                if !same_line_fields(&line, &b) {
                    attr_conflicts += 1;
                }
                if role != TrackRole::Main {
                    let main = doc.main_track().cloned();
                    let own = groups::owners(main.as_ref(), &doc.tracks[ti]);
                    if own[li] != own[nj] {
                        joins_group = Some((
                            li + 1,
                            match own[li] {
                                groups::Owner::BeforeFirst => 0,
                                groups::Owner::Main(i) => i + 1,
                            },
                        ));
                    }
                }
                let (merged, losses) = join_two(&line, &b, second);
                items.push(LineItem {
                    track: tid,
                    line: line.id,
                    what: "joined",
                    before: format!("{} ／ {}", text_of(&line), text_of(&b)),
                    after: text_of(&merged),
                    losses,
                });
                sel = Selection::at(
                    tid,
                    line.id,
                    if b.words.is_empty() {
                        Station::Head
                    } else {
                        Station::Unit(line.words.len())
                    },
                );
                doc.tracks[ti].lines[li] = merged;
                doc.tracks[ti].lines.remove(nj);
                if role == TrackRole::Main {
                    // 配對行（ir-reference §8）
                    for t in doc.tracks.iter_mut().filter(|t| t.role != TrackRole::Main) {
                        let pa = t.lines.iter().position(|l| l.pair == Some(line.id));
                        let pbs: Vec<usize> = (0..t.lines.len())
                            .filter(|&k| t.lines[k].pair == Some(b.id))
                            .collect();
                        let mut remove = Vec::new();
                        let mut target = pa;
                        for k in pbs {
                            let pb = t.lines[k].clone();
                            let joins = t.role != TrackRole::Simultaneous || !has_own_time(&pb);
                            match (target, joins) {
                                (Some(a), true) => {
                                    let (m, losses) = join_two(&t.lines[a], &pb, second);
                                    items.push(LineItem {
                                        track: t.id,
                                        line: pb.id,
                                        what: "merged_pair",
                                        before: text_of(&pb),
                                        after: text_of(&m),
                                        losses,
                                    });
                                    t.lines[a] = m;
                                    remove.push(k);
                                }
                                (None, _) => {
                                    t.lines[k].pair = Some(line.id);
                                    target = Some(k);
                                    items.push(LineItem {
                                        track: t.id,
                                        line: pb.id,
                                        what: "repaired",
                                        before: text_of(&pb),
                                        after: text_of(&pb),
                                        losses: Vec::new(),
                                    });
                                }
                                (Some(_), false) => {
                                    t.lines[k].pair = None;
                                    items.push(LineItem {
                                        track: t.id,
                                        line: pb.id,
                                        what: "unpaired",
                                        before: text_of(&pb),
                                        after: text_of(&pb),
                                        losses: Vec::new(),
                                    });
                                }
                            }
                        }
                        for k in remove.into_iter().rev() {
                            t.lines.remove(k);
                        }
                    }
                }
                "line_join"
            }
            LineAction::Delete => {
                // 範圍跨好幾行：範圍裡的每一行
                let targets: Vec<Id> = match self.range_lines() {
                    Some((t, spans)) if t == tid && spans.len() > 1 => {
                        spans.into_iter().map(|(id, _)| id).collect()
                    }
                    _ => vec![line.id],
                };
                let first_at = doc.tracks[ti]
                    .lines
                    .iter()
                    .position(|l| targets.contains(&l.id))
                    .unwrap_or(li);
                for l in doc.tracks[ti]
                    .lines
                    .iter()
                    .filter(|l| targets.contains(&l.id))
                {
                    items.push(LineItem {
                        track: tid,
                        line: l.id,
                        what: "deleted",
                        before: text_of(l),
                        after: String::new(),
                        losses: all_times(l),
                    });
                }
                doc.tracks[ti].lines.retain(|l| !targets.contains(&l.id));
                let li = first_at;
                if role == TrackRole::Main {
                    for t in doc.tracks.iter_mut().filter(|t| t.role != TrackRole::Main) {
                        let mut keep = Vec::with_capacity(t.lines.len());
                        for mut l in std::mem::take(&mut t.lines) {
                            if !l.pair.is_some_and(|p| targets.contains(&p)) {
                                keep.push(l);
                                continue;
                            }
                            if t.role == TrackRole::Simultaneous && has_own_time(&l) {
                                l.pair = None;
                                items.push(LineItem {
                                    track: t.id,
                                    line: l.id,
                                    what: "unpaired",
                                    before: text_of(&l),
                                    after: text_of(&l),
                                    losses: Vec::new(),
                                });
                                keep.push(l);
                            } else {
                                items.push(LineItem {
                                    track: t.id,
                                    line: l.id,
                                    what: "deleted",
                                    before: text_of(&l),
                                    after: String::new(),
                                    losses: all_times(&l),
                                });
                            }
                        }
                        t.lines = keep;
                    }
                }
                let lines = &doc.tracks[ti].lines;
                sel = match lines
                    .get(li)
                    .or_else(|| li.checked_sub(1).and_then(|k| lines.get(k)))
                {
                    Some(l) => Selection::at(
                        tid,
                        l.id,
                        if l.words.is_empty() {
                            Station::Head
                        } else {
                            Station::Unit(0)
                        },
                    ),
                    None => Selection::default(),
                };
                "line_delete"
            }
        };
        doc.next_id = Id::new(next).unwrap_or(doc.next_id);
        groups::sort_by_groups(&mut doc);
        let losses: usize = items.iter().map(|i| i.losses.len()).sum();
        let pairs = items
            .iter()
            .any(|i| matches!(i.what, "merged_pair" | "repaired" | "unpaired"));
        let dropped = items.iter().any(|i| i.what == "reading_dropped");
        let review = losses > 0
            || attr_conflicts > 0
            || dropped
            || joins_group.is_some()
            || (kind == "line_join" && pairs);
        let plan = LinePlan {
            revision: self.revision,
            kind,
            items,
            attr_conflicts,
            kept_second: action == LineAction::JoinKeepSecond,
            joins_group,
            needs_review: review,
            selection_after: sel,
            doc,
        };
        self.line_pending = Some(plan.clone());
        Ok(plan)
    }

    /// 沒有選取時插入行（歌詞表的空白處、表尾；studio-ui §3.2 S7）：接在主軌最後。
    fn insert_at_end(&mut self) -> Result<LinePlan, LineRefusal> {
        let mut doc = self.doc.clone();
        let ti = doc
            .tracks
            .iter()
            .position(|t| t.role == TrackRole::Main)
            .ok_or(LineRefusal::NoSelection)?;
        let id = doc.next_id;
        doc.next_id = Id::new(id.get().saturating_add(1)).unwrap_or(id);
        let tid = doc.tracks[ti].id;
        doc.tracks[ti].lines.push(Line::new(id));
        let plan = LinePlan {
            revision: self.revision,
            kind: "line_insert",
            items: vec![LineItem {
                track: tid,
                line: id,
                what: "inserted",
                before: String::new(),
                after: String::new(),
                losses: Vec::new(),
            }],
            attr_conflicts: 0,
            kept_second: false,
            joins_group: None,
            needs_review: false,
            selection_after: Selection::at(tid, id, Station::Head),
            doc,
        };
        self.line_pending = Some(plan.clone());
        Ok(plan)
    }

    /// 套用最近一次試算（修訂號要相同）；一個復原步驟。
    pub fn line_commit(&mut self, revision: u64) -> Result<super::ChangeSet, LineRefusal> {
        let plan = self.line_pending.take().ok_or(LineRefusal::Stale)?;
        if plan.revision != revision || self.revision != revision {
            return Err(LineRefusal::Stale);
        }
        // 多了一條軌（貼上時對不到的配對行）：整份軌清單記前後；演唱者表有變也記
        let ids = |d: &Document| d.tracks.iter().map(|t| t.id).collect::<Vec<_>>();
        let tracks = (ids(&self.doc) != ids(&plan.doc))
            .then(|| Box::new((self.doc.tracks.clone(), plan.doc.tracks.clone())));
        let singers = (self.doc.singers != plan.doc.singers)
            .then(|| Box::new((self.doc.singers.clone(), plan.doc.singers.clone())));
        let patches = history::diff(&self.doc, &plan.doc);
        let mut lines: Vec<Id> = patches
            .iter()
            .flat_map(|p| {
                p.lines
                    .iter()
                    .map(|x| x.0)
                    .chain(p.inserted.iter().map(|l| l.id))
            })
            .collect();
        lines.dedup();
        let (track, line) = plan
            .items
            .first()
            .map_or((None, None), |i| (Some(i.track), Some(i.line)));
        self.doc = plan.doc;
        self.history.push(Step {
            label: StepLabel {
                kind: plan.kind,
                at: track.zip(line).map(|(t, l)| (t, l, None)),
                value: None,
                count: 1,
            },
            patches: if tracks.is_some() {
                Vec::new()
            } else {
                patches
            },
            meta: None,
            singers,
            tracks,
            settings: None,
            stakes: None,
            source: None,
            before: self.selection,
            after: plan.selection_after,
        });
        self.selection = plan.selection_after;
        self.revision += 1;
        self.rebuild_rows();
        Ok(self.change_set(lines, true))
    }

    /// 試算後不需要給你看就直接套用；需要的話回傳試算結果（畫面開預覽）。
    pub fn line_apply(
        &mut self,
        action: LineAction,
    ) -> Result<Result<super::ChangeSet, LinePlan>, LineRefusal> {
        let plan = self.line_plan(action)?;
        if plan.needs_review {
            return Ok(Err(plan));
        }
        self.line_commit(plan.revision).map(Ok)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::edit::open::{OpenRequest, open_lyrics};
    use crate::ir::{Track, Word};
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

    fn main_texts(s: &Session) -> Vec<String> {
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

    fn ms(v: u32) -> Option<Ms> {
        Ms::new(v)
    }

    /// 合併兩行、行層的欄位不同：預設留前一行的，可以改留後一行的（ir-reference §8）。
    #[test]
    fn joining_lines_can_keep_the_second_lines_fields() {
        let joined = |action: LineAction| {
            let mut s =
                session("[00:01.00]<00:01.00>あ<00:02.00>\n[00:03.00]<00:03.00>い<00:04.00>\n");
            let t = s.document().main_track().unwrap();
            let (tid, lid) = (t.id, t.lines[0].id);
            s.doc.tracks[0].lines[1].marks.end = true;
            s.select(Selection::at(tid, lid, Station::Head));
            let plan = s.line_plan(action).unwrap();
            assert!(plan.needs_review);
            assert_eq!(plan.attr_conflicts, 1);
            assert_eq!(plan.kept_second, action == LineAction::JoinKeepSecond);
            s.line_commit(plan.revision).unwrap();
            let l = &s.document().main_track().unwrap().lines[0];
            assert_eq!(l.words.len(), 2);
            l.marks.end
        };
        assert!(!joined(LineAction::Join));
        assert!(joined(LineAction::JoinKeepSecond));
    }

    #[test]
    fn split_and_join_round_trip() {
        let mut s =
            session("[00:01.00]<00:01.00>あ<00:01.30>い<00:01.60>う<00:02.00>\n[00:03.00]え\n");
        select(&mut s, 0, Station::Unit(1));
        let cs = s.line_apply(LineAction::Split).unwrap().unwrap();
        assert_eq!(main_texts(&s), ["あ", "いう", "え"]);
        let lines = &s.document().main_track().unwrap().lines;
        // 行尾給後半行；後半行的行頭取它第一個單位的時間
        assert_eq!((lines[0].start, lines[0].end), (ms(1000), None));
        assert_eq!((lines[1].start, lines[1].end), (ms(1300), ms(2000)));
        assert_eq!(cs.undo.unwrap().kind, "line_split");
        assert_eq!(cs.selection.station, Station::Unit(0));
        // 合併回去：後一行的行頭和第一個單位同值 → 不丟；前一行沒有行尾 → 不丟 → 直接套用
        select(&mut s, 0, Station::Unit(0));
        s.line_apply(LineAction::Join).unwrap().unwrap();
        assert_eq!(main_texts(&s), ["あいう", "え"]);
        let l = &s.document().main_track().unwrap().lines[0];
        assert_eq!((l.start, l.end), (ms(1000), ms(2000)));
        // 全部復原
        s.undo().unwrap();
        s.undo().unwrap();
        assert_eq!(main_texts(&s), ["あいう", "え"]);
        assert!(!s.dirty());
        s.redo().unwrap();
        assert_eq!(main_texts(&s), ["あ", "いう", "え"]);
        // 第一個單位不能分割（前半是空的）
        select(&mut s, 0, Station::Unit(0));
        assert_eq!(
            s.line_plan(LineAction::Split).unwrap_err(),
            LineRefusal::CannotSplitLine
        );
    }

    #[test]
    fn join_that_loses_times_needs_review() {
        // 前一行有行尾；後一行的行頭和第一個單位不同值 → 兩個時間會丟
        let mut s = session("[00:01.00]<00:01.00>あ<00:01.50>\n[00:03.00]<00:03.20>い<00:04.00>\n");
        select(&mut s, 0, Station::Unit(0));
        let plan = match s.line_apply(LineAction::Join).unwrap() {
            Err(p) => p,
            Ok(_) => panic!("要先給你看"),
        };
        assert_eq!(plan.losses(), 2);
        assert_eq!(main_texts(&s), ["あ", "い"]);
        s.line_commit(plan.revision).unwrap();
        assert_eq!(main_texts(&s), ["あい"]);
        // 最後一行：沒有下一行
        assert_eq!(
            s.line_plan(LineAction::Join).unwrap_err(),
            LineRefusal::NoNextLine
        );
    }

    #[test]
    fn insert_into_an_empty_document() {
        let mut s = Session::new_empty();
        s.line_apply(LineAction::InsertBelow).unwrap().unwrap();
        assert_eq!(main_texts(&s), [""]);
        assert!(s.selection().line.is_some());
        s.undo().unwrap();
        assert!(main_texts(&s).is_empty());
    }

    #[test]
    fn insert_and_delete_with_undo() {
        let mut s = session("[00:01.00]あ\n[00:03.00]い\n");
        select(&mut s, 0, Station::Unit(0));
        let cs = s.line_apply(LineAction::InsertBelow).unwrap().unwrap();
        assert_eq!(main_texts(&s), ["あ", "", "い"]);
        assert_eq!(cs.selection.station, Station::Head);
        s.line_apply(LineAction::InsertAbove).unwrap().unwrap();
        assert_eq!(main_texts(&s), ["あ", "", "", "い"]);
        // 空的行：沒有時間 → 直接刪
        s.line_apply(LineAction::Delete).unwrap().unwrap();
        assert_eq!(main_texts(&s), ["あ", "", "い"]);
        // 有時間的行：先給你看
        select(&mut s, 2, Station::Unit(0));
        let plan = s.line_apply(LineAction::Delete).unwrap().unwrap_err();
        assert_eq!(plan.losses(), 1);
        s.line_commit(plan.revision).unwrap();
        assert_eq!(main_texts(&s), ["あ", ""]);
        for _ in 0..4 {
            s.undo().unwrap();
        }
        assert_eq!(main_texts(&s), ["あ", "い"]);
        assert!(!s.dirty());
        for _ in 0..4 {
            s.redo().unwrap();
        }
        assert_eq!(main_texts(&s), ["あ", ""]);
    }

    /// 主軌兩行；翻譯軌各配一行；同時歌詞軌：配到第二行、一行有時間一行沒有。
    fn multi() -> Session {
        let mut s = session("[00:01.00]あ\n[00:03.00]い\n");
        let id = |n| Id::new(n).unwrap();
        let main: Vec<Id> = s
            .document()
            .main_track()
            .unwrap()
            .lines
            .iter()
            .map(|l| l.id)
            .collect();
        let mut tr = Track::new(id(90), TrackRole::Translation);
        for (k, (lid, t)) in [(91, "A"), (92, "B")].into_iter().enumerate() {
            let mut l = Line::new(id(lid));
            l.pair = Some(main[k]);
            l.words = vec![Word::new(id(lid + 10), t)];
            tr.lines.push(l);
        }
        let mut sim = Track::new(id(80), TrackRole::Simultaneous);
        let mut timed = Line::new(id(81));
        timed.pair = Some(main[1]);
        timed.start = ms(3100);
        timed.words = vec![Word::new(id(83), "x")];
        let mut untimed = Line::new(id(82));
        untimed.pair = Some(main[1]);
        untimed.words = vec![Word::new(id(84), "y")];
        sim.lines = vec![timed, untimed];
        s.doc.tracks.push(sim);
        s.doc.tracks.push(tr);
        s.doc.next_id = id(200);
        s.rebuild_rows();
        s
    }

    fn track(s: &Session, id: u32) -> &Track {
        s.document()
            .tracks
            .iter()
            .find(|t| t.id == Id::new(id).unwrap())
            .unwrap()
    }

    #[test]
    fn joining_main_lines_carries_pair_lines() {
        let mut s = multi();
        let first = s.document().main_track().unwrap().lines[0].id;
        select(&mut s, 0, Station::Unit(0));
        let plan = s.line_plan(LineAction::Join).unwrap();
        // 配對變動：先給你看
        assert!(plan.needs_review);
        s.line_commit(plan.revision).unwrap();
        // 翻譯：B 併進 A
        let tr = track(&s, 90);
        assert_eq!(tr.lines.len(), 1);
        assert_eq!(text_of(&tr.lines[0]), "AB");
        // 同時歌詞：前一行在那條軌沒有配對行 → 有時間的 x 改配對到前一行；沒有時間的 y 併進 x
        let sim = track(&s, 80);
        assert_eq!(sim.lines.len(), 1);
        assert_eq!(sim.lines[0].pair, Some(first));
        assert_eq!(text_of(&sim.lines[0]), "xy");
        s.undo().unwrap();
        assert_eq!(track(&s, 90).lines.len(), 2);
        assert_eq!(track(&s, 80).lines.len(), 2);
    }

    #[test]
    fn deleting_a_main_line_handles_pair_lines() {
        let mut s = multi();
        select(&mut s, 1, Station::Unit(0));
        let plan = s.line_plan(LineAction::Delete).unwrap();
        assert!(plan.needs_review);
        s.line_commit(plan.revision).unwrap();
        // 翻譯配對行一起刪；同時歌詞：有時間的解除配對、留著，沒有的一起刪
        assert_eq!(track(&s, 90).lines.len(), 1);
        let sim = track(&s, 80);
        assert_eq!(sim.lines.len(), 1);
        assert_eq!((sim.lines[0].id.get(), sim.lines[0].pair), (81, None));
        s.undo().unwrap();
        assert_eq!(track(&s, 80).lines.len(), 2);
        assert_eq!(track(&s, 90).lines.len(), 2);
    }

    /// 同時歌詞軌上和別組的下一行合併：寫明併到第幾行、在哪一組，先給你看；同一組的不必。
    #[test]
    fn joining_across_groups_says_where_it_goes() {
        let mut s = session("[00:01.00]あ\n[00:05.00]い\n");
        let id = |n: u32| Id::new(n).unwrap();
        let mut tr = Track::new(id(90), TrackRole::Simultaneous);
        for (n, ms, text) in [(91, 1_500, "a"), (93, 2_000, "b"), (95, 5_500, "c")] {
            let mut l = Line::new(id(n));
            l.start = crate::ir::Ms::new(ms);
            l.words = vec![Word::new(id(n + 1), text)];
            tr.lines.push(l);
        }
        s.doc.tracks.push(tr);
        s.doc.next_id = id(100);
        s.rebuild_rows();
        s.select(Selection::at(id(90), id(91), Station::Head));
        assert_eq!(s.line_plan(LineAction::Join).unwrap().joins_group, None);
        s.select(Selection::at(id(90), id(93), Station::Head));
        let plan = s.line_plan(LineAction::Join).unwrap();
        assert_eq!(plan.joins_group, Some((2, 1)));
        assert!(plan.needs_review);
    }

    #[test]
    fn insert_above_the_first_simultaneous_line_of_a_group_is_refused() {
        let mut s = multi();
        s.select(Selection::at(
            Id::new(80).unwrap(),
            Id::new(81).unwrap(),
            Station::Unit(0),
        ));
        assert_eq!(
            s.line_plan(LineAction::InsertAbove).unwrap_err(),
            LineRefusal::InsertAboveFirstInGroup
        );
        // 第二行（同一組）：可以插在上面；在下方也可以
        s.select(Selection::at(
            Id::new(80).unwrap(),
            Id::new(82).unwrap(),
            Station::Unit(0),
        ));
        s.line_apply(LineAction::InsertAbove).unwrap().unwrap();
        assert_eq!(track(&s, 80).lines.len(), 3);
        // 翻譯列：不在這裡插入
        s.select(Selection::at(
            Id::new(90).unwrap(),
            Id::new(91).unwrap(),
            Station::Unit(0),
        ));
        assert_eq!(
            s.line_plan(LineAction::InsertBelow).unwrap_err(),
            LineRefusal::NotLineTrack
        );
    }

    #[test]
    fn split_line_inside_a_cross_unit_reading_asks() {
        // 合成的句子：「漢」「字」兩個單位、一份跨兩個單位的讀音「かんじ」，「じ」在 1.3 秒（共用主行）
        let mut s = session("[00:01.00]<00:01.00>漢<00:01.40>字<00:01.80>です<00:02.20>\n");
        {
            let w = &mut s.doc.tracks[0].lines[0].words[0];
            w.readings.push(crate::ir::Reading {
                text: "かんじ".into(),
                base: None,
                span: 2,
                segments: vec![
                    crate::ir::Segment {
                        text: "かん".into(),
                        start: None,
                    },
                    crate::ir::Segment {
                        text: "じ".into(),
                        start: Ms::new(1300),
                    },
                ],
            });
            s.rebuild_rows();
        }
        let t = s.document().tracks[0].id;
        let l = s.document().tracks[0].lines[0].id;
        s.select(Selection::at(t, l, Station::Unit(1)));
        // 沒選：要你選
        assert_eq!(
            s.line_plan(LineAction::Split).unwrap_err(),
            LineRefusal::CrossingReading
        );
        // 取消此ルビ：先列出（連同時間）
        let plan = s
            .line_plan(LineAction::SplitWith(CrossChoice::Drop))
            .unwrap();
        assert!(plan.needs_review);
        assert_eq!(plan.losses(), 1);
        // 拆開：「かん｜じ」，後段的時間改成獨立留著，不丟
        let plan = s
            .line_plan(LineAction::SplitWith(CrossChoice::Cut {
                at: 2,
                keep: true,
            }))
            .unwrap();
        assert!(!plan.needs_review);
        s.line_commit(plan.revision).unwrap();
        let lines = &s.document().tracks[0].lines;
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].words[0].readings[0].text, "かん");
        assert_eq!(lines[1].words[0].readings[0].text, "じ");
        assert_eq!(
            lines[1].words[0].readings[0].segments[0].start,
            Ms::new(1300)
        );
        assert_eq!(
            lines[1].reading_timing,
            crate::ir::ReadingTiming::Independent
        );
        s.undo().unwrap();
        assert_eq!(s.document().tracks[0].lines.len(), 1);
        // 讀音的分割點不對（在頭上）：拆不開
        s.select(Selection::at(t, l, Station::Unit(1)));
        assert_eq!(
            s.line_plan(LineAction::SplitWith(CrossChoice::Cut {
                at: 0,
                keep: true
            }))
            .unwrap_err(),
            LineRefusal::HasReadings
        );
    }
}
