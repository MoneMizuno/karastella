//! 切分編輯（design/tap-flow §5；ir-reference §8「編輯時跟著起點字走」）：合併、分割、依規則重切。
//!
//! 三種都是「同一行的文字、換一組單位範圍」，共用 [`rebuild`]：
//! - **開始跟起點字，結束跟終點字**（tap-flow §5.1；起點字、終點字見 IR-13）：新單位的起點字和某個舊單位的
//!   起點字相同 → 保留那個舊單位的 id、開始時間、聲部、強調與格式屬性；不同 → 新的 id、沒有開始時間。
//!   明寫的結束跟著終點字。時間只會「留著」或「丟失」，不會移到別的字上；丟失的逐項列出。
//! - 合併時夾進來的單位聲部或強調不同：預設留起點字那一個的，列出有哪幾種（[`AttrChoice`]），在影響預覽可以改選
//!   （tap-flow §5.1 的表）。
//! - **讀音**跟著親文字的範圍重新掛上（[`crate::edit::readings`]：分割時整份讀音跨兩段、合併時把後一份隱含的
//!   第一段時間寫出來）；掛不上的少數情況照舊不做（`HasReadings`）。

use std::ops::Range;

use crate::edit::readings;
use crate::ir::{Id, Line, LineKind, Ms, Part, Word};
use crate::segment::{self, Rules};

/// 會丟的一個時間。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loss {
    /// 原本那個單位的 id 與文字
    pub word: Id,
    pub text: String,
    /// `true`＝明寫的結束；`false`＝開始
    pub end: bool,
    pub value: Ms,
}

/// 合成一個的單位裡聲部或強調不同：留哪一個的（tap-flow §5.1；預設起點字那一個）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttrChoice {
    /// 合成之後的單位
    pub word: Id,
    /// 有哪幾種（原本那個單位的文字, 聲部, 強調）：照順序，一樣的只列一次
    pub options: Vec<(String, Option<Part>, bool)>,
    /// 留第幾種
    pub chosen: usize,
}

/// 合成 `w` 的那幾個舊單位（`olds`）裡聲部或強調不同時要選的；都一樣時 None。
pub(crate) fn attr_choice(line: &Line, olds: &[usize], w: &Word) -> Option<AttrChoice> {
    let mut options: Vec<(String, Option<Part>, bool)> = Vec::new();
    let find = |options: &[(String, Option<Part>, bool)], x: &Word| {
        options
            .iter()
            .position(|o| (o.1, o.2) == (x.part, x.emphasis))
    };
    for o in olds.iter().map(|&i| &line.words[i]) {
        if find(&options, o).is_none() {
            options.push((o.text.clone(), o.part, o.emphasis));
        }
    }
    // 起點字換掉了、那個舊單位沒有留下字：它的聲部與強調也算一種
    let chosen = find(&options, w).unwrap_or_else(|| {
        options.insert(0, (w.text.clone(), w.part, w.emphasis));
        0
    });
    (options.len() > 1).then_some(AttrChoice {
        word: w.id,
        options,
        chosen,
    })
}

/// 一行換了切法的結果。
#[derive(Clone, Debug, PartialEq)]
pub struct Rebuilt {
    pub line: Line,
    pub losses: Vec<Loss>,
    /// 合成一個的單位裡，有聲部或強調不同的（預設留起點字那一個的）
    pub attr_choices: Vec<AttrChoice>,
}

/// 做不了的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegRefusal {
    /// 原樣行、沒有單位的行
    NotLyric,
    /// 讀音掛不上新的切法（跨單位的讀音碰到別的讀音，或第一段的時間沒有地方放；edit::readings）
    HasReadings,
    /// 選的單位不存在、沒有可以合併的另一個
    NoUnit,
    /// 只有一個字的單位不能分割、分割點不在字的邊界上
    CannotSplit,
    /// 切法沒變
    Unchanged,
}

fn text_of(line: &Line) -> String {
    line.words.iter().map(|w| w.text.as_str()).collect()
}

/// 目前每個單位在整行文字裡的範圍。
#[must_use]
pub fn ranges_of(line: &Line) -> Vec<Range<usize>> {
    let mut at = 0;
    line.words
        .iter()
        .map(|w| {
            let r = at..at + w.text.len();
            at = r.end;
            r
        })
        .collect()
}

/// 換成 `ranges` 這組單位範圍（涵蓋整行、依序相接）。`alloc` 發新的 id（從 `Document.next_id`）。
pub fn rebuild(
    line: &Line,
    ranges: &[Range<usize>],
    alloc: &mut dyn FnMut() -> Id,
) -> Result<Rebuilt, SegRefusal> {
    if line.kind != LineKind::Lyric || line.words.is_empty() {
        return Err(SegRefusal::NotLyric);
    }
    let text = text_of(line);
    let old = ranges_of(line);
    if old.as_slice() == ranges {
        return Err(SegRefusal::Unchanged);
    }
    debug_assert!(ranges.first().is_some_and(|r| r.start == 0));
    debug_assert!(ranges.last().is_some_and(|r| r.end == text.len()));
    let old_anchor = segment::anchors(&text, &old);
    let new_anchor = segment::anchors(&text, ranges);
    let mut words = Vec::with_capacity(ranges.len());
    let mut attr_choices = Vec::new();
    for (r, &(a, b)) in ranges.iter().zip(&new_anchor) {
        let same = old.iter().position(|o| o == r);
        if let Some(i) = same {
            // 範圍沒變：原樣留著（含讀音）
            words.push(line.words[i].clone());
            continue;
        }
        let kept = old_anchor.iter().position(|x| x.0 == a);
        let overlapping: Vec<usize> = (0..old.len())
            .filter(|&i| old[i].start < r.end && r.start < old[i].end)
            .collect();
        let mut w = match kept {
            Some(i) => {
                let mut w = line.words[i].clone();
                w.text = text[r.clone()].to_owned();
                w.end = None;
                w
            }
            None => {
                // 分出來的新單位：格式屬性照它原本所在的單位複製（ir-reference §8）
                let mut w = Word::new(alloc(), &text[r.clone()]);
                if let Some(&i) = overlapping.first() {
                    w.part = line.words[i].part;
                    w.emphasis = line.words[i].emphasis;
                    w.format_attrs = line.words[i].format_attrs.clone();
                }
                w
            }
        };
        w.readings.clear();
        attr_choices.extend(attr_choice(line, &overlapping, &w));
        // 明寫的結束跟著終點字
        w.end = old_anchor
            .iter()
            .position(|x| x.1 == b)
            .and_then(|i| line.words[i].end);
        words.push(w);
    }
    let mut losses = Vec::new();
    for (i, w) in line.words.iter().enumerate() {
        if let Some(v) = w.start
            && !new_anchor.iter().any(|x| x.0 == old_anchor[i].0)
        {
            losses.push(Loss {
                word: w.id,
                text: w.text.clone(),
                end: false,
                value: v,
            });
        }
        if let Some(v) = w.end
            && !new_anchor.iter().any(|x| x.1 == old_anchor[i].1)
        {
            losses.push(Loss {
                word: w.id,
                text: w.text.clone(),
                end: true,
                value: v,
            });
        }
    }
    // 讀音跟著親文字的範圍重新掛上
    readings::attach(&mut words, readings::collect(line), line.reading_timing)
        .map_err(|_| SegRefusal::HasReadings)?;
    let mut out = line.clone();
    out.words = words;
    Ok(Rebuilt {
        line: out,
        losses,
        attr_choices,
    })
}

/// 第 `i` 個單位和下一個合併。
pub fn merge(line: &Line, i: usize, alloc: &mut dyn FnMut() -> Id) -> Result<Rebuilt, SegRefusal> {
    let mut r = ranges_of(line);
    if i + 1 >= r.len() {
        return Err(SegRefusal::NoUnit);
    }
    let next = r.remove(i + 1);
    r[i].end = next.end;
    let mut out = rebuild(line, &r, alloc)?;
    out.line.seg_manual = true;
    Ok(out)
}

/// 第 `i` 個單位在 `at`（這個單位文字裡的位元組位置，都要在字的邊界上；一個以上）切開。
pub fn split(
    line: &Line,
    i: usize,
    at: &[usize],
    alloc: &mut dyn FnMut() -> Id,
) -> Result<Rebuilt, SegRefusal> {
    let w = line.words.get(i).ok_or(SegRefusal::NoUnit)?;
    let points = segment::split_points(&w.text);
    let mut at: Vec<usize> = at.to_vec();
    at.sort_unstable();
    at.dedup();
    if at.is_empty() || at.iter().any(|p| !points.contains(p)) {
        return Err(SegRefusal::CannotSplit);
    }
    let mut r = ranges_of(line);
    let base = r[i].start;
    let end = r[i].end;
    let mut pieces = Vec::with_capacity(at.len() + 1);
    let mut from = base;
    for p in at {
        pieces.push(from..base + p);
        from = base + p;
    }
    pieces.push(from..end);
    r.splice(i..=i, pieces);
    let mut out = rebuild(line, &r, alloc)?;
    out.line.seg_manual = true;
    Ok(out)
}

/// 依規則重切整行（tap-flow §5.3）。有自己時間的 N 字與促音照原樣自成單位（ir-reference §4.6、char-classes §13 C-6）。
/// 合併 ん 與拉長的母音、雙母音：只有「後一個單位只有一個字、照目前的切分規則
/// （撥音、長母音、雙母音併前）該併進前一拍」時，把它併進前一個單位；其他單位不動（不是重切）。時間照「時間跟著起點字走」：
/// 被併掉的那個單位的開始丟掉、列出（[`rebuild`]）。算手動調整過的行。
pub fn kana_merge(
    line: &Line,
    rules: &Rules,
    alloc: &mut dyn FnMut() -> Id,
) -> Result<Rebuilt, SegRefusal> {
    use unicode_segmentation::UnicodeSegmentation;
    if line.kind != LineKind::Lyric || line.words.is_empty() {
        return Err(SegRefusal::NotLyric);
    }
    let text = text_of(line);
    let old = ranges_of(line);
    let mut out: Vec<Range<usize>> = Vec::with_capacity(old.len());
    for r in &old {
        if let Some(prev) = out.last_mut() {
            let piece = &text[r.clone()];
            let single = piece.graphemes(true).count() == 1;
            let last = text[prev.clone()].graphemes(true).next_back();
            if single
                && prev.end == r.start
                && last.is_some_and(|g| segment::joins_kana_after(rules, g, piece))
            {
                prev.end = r.end;
                continue;
            }
        }
        out.push(r.clone());
    }
    if out == old {
        return Err(SegRefusal::Unchanged);
    }
    let mut built = rebuild(line, &out, alloc)?;
    built.line.seg_manual = true;
    Ok(built)
}

/// 這一行現在有單位比照 `rules` 重切的結果粗（規則會在某個單位的中間切開；打點時那一站會一次停一整段，
/// 不好預測）。比規則細的不算（逐字打的行，規則只是會併起來）。和 [`resegment`] 同一套：有時間的停留字元、促音照留。
/// 不是歌詞行或沒有單位時 false。
#[must_use]
pub fn differs_from_rules(line: &Line, rules: &Rules) -> bool {
    if line.kind != LineKind::Lyric || line.words.is_empty() {
        return false;
    }
    let text = text_of(line);
    let old = ranges_of(line);
    let keep: Vec<Range<usize>> = line
        .words
        .iter()
        .zip(&old)
        .filter(|(w, r)| {
            w.start.is_some() && (segment::all_silent(&text, r) || segment::lone_sokuon(&text, r))
        })
        .map(|(_, r)| r.clone())
        .collect();
    // 規則的切點落在現在某個單位的中間
    segment::segment_keeping(&text, rules, &keep)
        .iter()
        .map(|r| r.end)
        .any(|b| old.iter().any(|o| o.start < b && b < o.end))
}

pub fn resegment(
    line: &Line,
    rules: &Rules,
    alloc: &mut dyn FnMut() -> Id,
) -> Result<Rebuilt, SegRefusal> {
    if line.kind != LineKind::Lyric || line.words.is_empty() {
        return Err(SegRefusal::NotLyric);
    }
    let text = text_of(line);
    let old = ranges_of(line);
    let keep: Vec<Range<usize>> = line
        .words
        .iter()
        .zip(&old)
        .filter(|(w, r)| {
            w.start.is_some() && (segment::all_silent(&text, r) || segment::lone_sokuon(&text, r))
        })
        .map(|(_, r)| r.clone())
        .collect();
    let ranges = segment::segment_keeping(&text, rules, &keep);
    let mut out = rebuild(line, &ranges, alloc)?;
    out.line.seg_manual = false;
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::ir::{Part, Reading};

    fn reading(text: &str, span: u32) -> Reading {
        Reading {
            text: text.into(),
            base: None,
            span,
            segments: Vec::new(),
        }
    }

    /// 單位（文字, 開始, 結束）組成的一行；id 從 2 起。
    fn line(units: &[(&str, Option<u32>, Option<u32>)]) -> Line {
        let mut l = Line::new(Id::new(1).unwrap());
        l.words = units
            .iter()
            .enumerate()
            .map(|(k, (t, s, e))| {
                let mut w = Word::new(Id::new(u32::try_from(k).unwrap() + 2).unwrap(), *t);
                w.start = s.and_then(Ms::new);
                w.end = e.and_then(Ms::new);
                w
            })
            .collect();
        l
    }

    fn ids() -> impl FnMut() -> Id {
        let mut n = 100;
        move || {
            n += 1;
            Id::new(n).unwrap()
        }
    }

    fn shape(l: &Line) -> Vec<(String, Option<u32>, Option<u32>)> {
        l.words
            .iter()
            .map(|w| (w.text.clone(), w.start.map(Ms::get), w.end.map(Ms::get)))
            .collect()
    }

    #[test]
    fn the_table_in_tap_flow_5_1() {
        let mut next = ids();
        // 分割：［たい 13.050］→［た 13.050］［い —］
        let l = line(&[("たい", Some(13050), None)]);
        let r = split(&l, 0, &["た".len()], &mut next).unwrap();
        assert_eq!(
            shape(&r.line),
            [("た".into(), Some(13050), None), ("い".into(), None, None)]
        );
        assert!(r.losses.is_empty() && r.line.seg_manual);
        assert_eq!(r.line.words[0].id, l.words[0].id);
        assert_eq!(r.line.words[1].id, Id::new(101).unwrap());
        // 合併（只有前一個有時間）：沒有丟失
        let l = line(&[("た", Some(13050), None), ("い", None, None)]);
        let r = merge(&l, 0, &mut next).unwrap();
        assert_eq!(shape(&r.line), [("たい".into(), Some(13050), None)]);
        assert!(r.losses.is_empty());
        // 合併（只有後一個有時間）：13.220 會丟，不移給「た」
        let l = line(&[("た", None, None), ("い", Some(13220), None)]);
        let r = merge(&l, 0, &mut next).unwrap();
        assert_eq!(shape(&r.line), [("たい".into(), None, None)]);
        assert_eq!(r.losses.len(), 1);
        assert_eq!((r.losses[0].value.get(), r.losses[0].end), (13220, false));
        // 合併（兩個都有時間）
        let l = line(&[("た", Some(13050), None), ("い", Some(13220), None)]);
        let r = merge(&l, 0, &mut next).unwrap();
        assert_eq!(shape(&r.line), [("たい".into(), Some(13050), None)]);
        assert_eq!(r.losses[0].value.get(), 13220);
        // 依規則重切（促音併前）：12.950 會丟
        let l = line(&[("な", Some(12800), None), ("っ", Some(12950), None)]);
        // 有自己時間的促音自成單位：重切不併它
        assert_eq!(
            resegment(&l, &Rules::default(), &mut next).unwrap_err(),
            SegRefusal::Unchanged
        );
        let l = line(&[
            ("な", Some(12800), None),
            ("っ", None, None),
            ("た", None, None),
        ]);
        let r = resegment(&l, &Rules::default(), &mut next).unwrap();
        assert_eq!(
            shape(&r.line),
            [
                ("なっ".into(), Some(12800), None),
                ("た".into(), None, None)
            ]
        );
        assert!(r.losses.is_empty() && !r.line.seg_manual);
    }

    #[test]
    fn ends_follow_the_last_character() {
        let mut next = ids();
        // 合併：前一個的明寫結束不再是終點字 → 丟；後一個的結束留著
        let l = line(&[
            ("あ", Some(1000), Some(1400)),
            ("い", Some(1500), Some(1900)),
        ]);
        let r = merge(&l, 0, &mut next).unwrap();
        assert_eq!(shape(&r.line), [("あい".into(), Some(1000), Some(1900))]);
        assert_eq!(r.losses.len(), 2);
        assert!(r.losses.iter().any(|x| x.end && x.value.get() == 1400));
        assert!(r.losses.iter().any(|x| !x.end && x.value.get() == 1500));
        // 分割：結束跟著終點字到後一段
        let l = line(&[("あい", Some(1000), Some(1900))]);
        let r = split(&l, 0, &["あ".len()], &mut next).unwrap();
        assert_eq!(
            shape(&r.line),
            [
                ("あ".into(), Some(1000), None),
                ("い".into(), None, Some(1900))
            ]
        );
        assert!(r.losses.is_empty());
    }

    #[test]
    fn punctuation_does_not_take_time() {
        let mut next = ids();
        // 「あ、」和「い」合併：起點字是「あ」，時間留著；附著的標點增刪不丟（IR-13）
        let l = line(&[("あ、", Some(1000), None), ("い", Some(1200), None)]);
        let r = merge(&l, 0, &mut next).unwrap();
        assert_eq!(r.line.words[0].start.map(Ms::get), Some(1000));
        // 開頭的「「」和後面合併：起點字還是「あ」
        let l = line(&[("「", None, None), ("あ」", Some(1000), None)]);
        let r = merge(&l, 0, &mut next).unwrap();
        assert_eq!(shape(&r.line), [("「あ」".into(), Some(1000), None)]);
        assert!(r.losses.is_empty());
        // 有時間的標點單位併進去：它的時間丟（列出）
        let l = line(&[("あ", Some(1000), None), ("！", Some(1300), None)]);
        let r = merge(&l, 0, &mut next).unwrap();
        assert_eq!(r.losses.len(), 1);
        // 重切時有時間的標點自成單位
        let r = resegment(&l, &Rules::default(), &mut next);
        assert_eq!(r.unwrap_err(), SegRefusal::Unchanged);
    }

    #[test]
    fn refusals_and_attributes() {
        let mut next = ids();
        let l = line(&[("あ", None, None)]);
        assert_eq!(
            split(&l, 0, &[0], &mut next).unwrap_err(),
            SegRefusal::CannotSplit
        );
        assert_eq!(merge(&l, 0, &mut next).unwrap_err(), SegRefusal::NoUnit);
        // 分割點不在字的邊界上
        let l = line(&[("か\u{3099}き", None, None)]);
        assert_eq!(
            split(&l, 0, &["か".len()], &mut next).unwrap_err(),
            SegRefusal::CannotSplit
        );
        // 範圍會變的單位帶讀音：讀音跟著親文字重新掛上（edit::readings）
        let mut l = line(&[("漢", None, None), ("字", None, None)]);
        l.words[0].readings.push(reading("かん", 1));
        let r = merge(&l, 0, &mut next).unwrap();
        let rd = &r.line.words[0].readings[0];
        assert_eq!(
            (rd.span, rd.base),
            (1, Some(crate::ir::Base { from: 0, to: 1 }))
        );
        // 範圍沒變的單位帶讀音：照留
        let mut l = line(&[("漢", None, None), ("た", None, None), ("い", None, None)]);
        l.words[0].readings.push(reading("かん", 1));
        let r = merge(&l, 1, &mut next).unwrap();
        assert_eq!(r.line.words[0].readings.len(), 1);
        // 跨兩個單位的讀音，被跨到的單位併進後面：仍然跨兩段，親文字只到「字」
        let mut l = line(&[("漢", None, None), ("字", None, None), ("だ", None, None)]);
        l.words[0].readings.push(reading("かんじ", 2));
        let r = merge(&l, 1, &mut next).unwrap();
        let rd = &r.line.words[0].readings[0];
        assert_eq!(
            (rd.span, rd.base),
            (2, Some(crate::ir::Base { from: 0, to: 1 }))
        );
        // 兩個單位各有讀音，切開「漢字」之後「かんじ」跨過去又碰到「ご」：不做
        let mut l = line(&[("漢字", None, None), ("語", None, None)]);
        l.words[0].readings.push(reading("かんじ", 1));
        l.words[1].readings.push(reading("ご", 1));
        let r = rebuild(&l, &[0.."漢".len(), "漢".len().."漢字語".len()], &mut next);
        assert_eq!(r.unwrap_err(), SegRefusal::HasReadings);
        // 聲部不同：留起點字那一個的，算一處
        let mut l = line(&[("た", None, None), ("い", None, None)]);
        l.words[1].part = Some(Part::Backing);
        let r = merge(&l, 0, &mut next).unwrap();
        assert_eq!((r.line.words[0].part, r.attr_choices.len()), (None, 1));
        let c = &r.attr_choices[0];
        assert_eq!((c.word, c.chosen), (r.line.words[0].id, 0));
        assert_eq!(
            c.options,
            [
                ("た".to_string(), None, false),
                ("い".to_string(), Some(Part::Backing), false)
            ]
        );
        // 一次切好幾刀：開始留在第一段
        let l = line(&[("かきくけ", Some(13050), None)]);
        let r = split(&l, 0, &["かきく".len(), "か".len()], &mut next).unwrap();
        assert_eq!(
            shape(&r.line),
            [
                ("か".into(), Some(13050), None),
                ("きく".into(), None, None),
                ("け".into(), None, None)
            ]
        );
        assert_eq!(
            split(&l, 0, &[], &mut next).unwrap_err(),
            SegRefusal::CannotSplit
        );
        // 分出來的新單位沿用聲部
        let mut l = line(&[("たい", None, None)]);
        l.words[0].part = Some(Part::Backing);
        let r = split(&l, 0, &["た".len()], &mut next).unwrap();
        assert_eq!(r.line.words[1].part, Some(Part::Backing));
    }
}
