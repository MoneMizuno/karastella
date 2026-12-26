//! 原地改字（design/tap-flow §6.1；ir-reference §8「換掉單位的起點字」）。
//!
//! 1. 改前與改後的文字逐字（字位叢集）比對，找出保留、刪除、新增、替換；長度相同的替換一個對一個。
//! 2. **只重切改動的地方**：兩邊都是保留的字之間，照原本的切法（包括你手動調整過的切分點；中間刪掉的字裡
//!    有單位的開頭，就還是一個開頭）；挨著新打或換掉的字的位置，照切分規則（例：新打的促音併進前一個單位）。
//! 3. 時間照 tap-flow §5.1 跟著字走：開始跟起點字、明寫的結束跟終點字，字被刪掉或換掉就丟（列出來）。
//! 4. **一對一換掉單位的起點字**（例：修正錯字）：預設保留原本的時間（ir-reference §8；tap-flow §9 第 7 項），
//!    列成「要你選」；你取消勾選才丟。換上的字不再是單位的起點字時照第 3 點丟，沒有選項。
//! - 翻譯、羅馬字軌的行整行一個單位：只換文字，時間與屬性不動（studio-ui §1.9）。
//! - 改字不改 `seg_manual`（ir-reference §4.5）。
//! - **讀音**：親文字的字都保留下來（中間沒有插進或刪掉字）的讀音，照新的切法重新掛上（[`crate::edit::readings`]）；
//!   親文字被改到的讀音丟掉，連同它的逐字時間列出來（`readings_lost`），先問過你。掛不上的少數情況不做
//!   （[`SegRefusal::HasReadings`]）。

use unicode_segmentation::UnicodeSegmentation;

use crate::edit::readings::{self, Placed};
use crate::edit::seg::{Loss, SegRefusal, ranges_of};
use crate::ir::{Id, Line, LineKind, Ms, Word};
use crate::segment::{self, Rules};

/// 換掉起點字、預設保留時間的一項（畫面上的「保留這個時間」）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeepChoice {
    /// 原本那個單位
    pub word: Id,
    /// 原本那個單位的文字
    pub text: String,
    pub value: Ms,
    /// 目前的選擇（`drop` 沒列它＝保留）
    pub keep: bool,
}

/// 親文字被改到、丟掉的一份讀音（連同它存下來的逐字時間）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadingLoss {
    /// 它原本所屬的單位
    pub word: Id,
    pub text: String,
    pub times: Vec<Ms>,
}

/// 改字的結果。
#[derive(Clone, Debug, PartialEq)]
pub struct Edited {
    pub line: Line,
    pub losses: Vec<Loss>,
    pub choices: Vec<KeepChoice>,
    /// 合成一個的單位裡聲部或強調不同的（預設留起點字那一個的）
    pub attr_choices: Vec<crate::edit::seg::AttrChoice>,
    /// 親文字被改到、丟掉的讀音
    pub readings_lost: Vec<ReadingLoss>,
}

/// 舊的字對到新的字：保留、一對一替換，或沒有（刪掉、不等長的替換）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Map {
    Equal(usize),
    Replaced(usize),
    Gone,
}

/// 逐字比對（最長共同子序列）；太長時只去頭尾相同的部分，中間當一整段替換。
fn diff(a: &[&str], b: &[&str]) -> (Vec<Map>, Vec<bool>) {
    let mut old = vec![Map::Gone; a.len()];
    let mut fresh = vec![true; b.len()];
    let mut pre = 0;
    while pre < a.len() && pre < b.len() && a[pre] == b[pre] {
        old[pre] = Map::Equal(pre);
        fresh[pre] = false;
        pre += 1;
    }
    let mut suf = 0;
    while suf < a.len() - pre && suf < b.len() - pre && a[a.len() - 1 - suf] == b[b.len() - 1 - suf]
    {
        old[a.len() - 1 - suf] = Map::Equal(b.len() - 1 - suf);
        fresh[b.len() - 1 - suf] = false;
        suf += 1;
    }
    let (ma, mb) = (&a[pre..a.len() - suf], &b[pre..b.len() - suf]);
    // 中間的部分：LCS（字數相乘不超過 40 萬時；一行歌詞遠小於此）
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    if ma.len().saturating_mul(mb.len()) <= 400_000 {
        let (n, m) = (ma.len(), mb.len());
        let mut t = vec![0u32; (n + 1) * (m + 1)];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                t[i * (m + 1) + j] = if ma[i] == mb[j] {
                    t[(i + 1) * (m + 1) + j + 1] + 1
                } else {
                    t[(i + 1) * (m + 1) + j].max(t[i * (m + 1) + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            if ma[i] == mb[j] {
                pairs.push((i, j));
                i += 1;
                j += 1;
            } else if t[(i + 1) * (m + 1) + j] >= t[i * (m + 1) + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    // 相同的字之間夾著的部分：等長時一對一替換
    let mut last = (0usize, 0usize);
    let mut blocks: Vec<((usize, usize), (usize, usize))> = Vec::new();
    for &(i, j) in &pairs {
        blocks.push(((last.0, i), (last.1, j)));
        old[pre + i] = Map::Equal(pre + j);
        fresh[pre + j] = false;
        last = (i + 1, j + 1);
    }
    blocks.push(((last.0, ma.len()), (last.1, mb.len())));
    for ((i0, i1), (j0, j1)) in blocks {
        if i1 - i0 == j1 - j0 {
            for k in 0..i1 - i0 {
                old[pre + i0 + k] = Map::Replaced(pre + j0 + k);
            }
        }
    }
    (old, fresh)
}

/// 把 `line` 的文字改成 `text`。`drop`：換掉起點字的那幾項你取消了「保留這個時間」的（單位 id）。
pub fn edit_text(
    line: &Line,
    text: &str,
    rules: &Rules,
    segmentable: bool,
    drop: &[Id],
    alloc: &mut dyn FnMut() -> Id,
) -> Result<Edited, SegRefusal> {
    if line.kind != LineKind::Lyric {
        return Err(SegRefusal::NotLyric);
    }
    let old_text: String = line.words.iter().map(|w| w.text.as_str()).collect();
    if old_text == text {
        return Err(SegRefusal::Unchanged);
    }
    let mut out = line.clone();
    if !segmentable {
        // 翻譯、羅馬字：整行一個單位
        out.words = if text.is_empty() {
            Vec::new()
        } else if let Some(first) = line.words.first() {
            let mut w = first.clone();
            w.text = text.to_owned();
            vec![w]
        } else {
            vec![Word::new(alloc(), text)]
        };
        let losses = if text.is_empty() {
            all_times(line)
        } else {
            Vec::new()
        };
        return Ok(Edited {
            line: out,
            losses,
            choices: Vec::new(),
            attr_choices: Vec::new(),
            readings_lost: Vec::new(),
        });
    }
    let og: Vec<(usize, &str)> = old_text.grapheme_indices(true).collect();
    let ng: Vec<(usize, &str)> = text.grapheme_indices(true).collect();
    let (map, fresh) = diff(
        &og.iter().map(|x| x.1).collect::<Vec<_>>(),
        &ng.iter().map(|x| x.1).collect::<Vec<_>>(),
    );
    let gi_old = |b: usize| og.binary_search_by_key(&b, |x| x.0).unwrap_or_else(|i| i);
    let gi_new = |b: usize| ng.binary_search_by_key(&b, |x| x.0).unwrap_or_else(|i| i);
    let old_ranges = ranges_of(line);
    let old_starts: Vec<usize> = old_ranges.iter().map(|r| gi_old(r.start)).collect();
    // 新文字的單位開頭
    let rule_starts: Vec<usize> = segment::segment(text, rules)
        .iter()
        .map(|r| gi_new(r.start))
        .collect();
    let mut back: Vec<Option<usize>> = vec![None; ng.len()];
    for (i, m) in map.iter().enumerate() {
        if let Map::Equal(j) = m {
            back[*j] = Some(i);
        }
    }
    let mut starts = Vec::new();
    for j in 0..ng.len() {
        let begin = if j == 0 {
            true
        } else if fresh[j] || fresh[j - 1] {
            rule_starts.contains(&j)
        } else {
            match (back[j - 1], back[j]) {
                (Some(p), Some(q)) => (p + 1..=q).any(|i| old_starts.contains(&i)),
                _ => rule_starts.contains(&j),
            }
        };
        if begin {
            starts.push(j);
        }
    }
    let byte = |j: usize| ng.get(j).map_or(text.len(), |x| x.0);
    let ranges: Vec<std::ops::Range<usize>> = starts
        .iter()
        .enumerate()
        .map(|(k, &j)| byte(j)..starts.get(k + 1).map_or(text.len(), |&n| byte(n)))
        .collect();
    let old_anchor = segment::anchors(&old_text, &old_ranges);
    let new_anchor = segment::anchors(text, &ranges);
    // 舊單位的起點字、終點字 → 新文字裡的字（索引）
    let to_new = |b: usize| -> Map { map.get(gi_old(b)).copied().unwrap_or(Map::Gone) };
    let mut words = Vec::with_capacity(ranges.len());
    let mut taken = vec![false; line.words.len()];
    let mut end_taken = vec![false; line.words.len()];
    let mut choices = Vec::new();
    let mut attr_choices = Vec::new();
    for (r, &(a, b)) in ranges.iter().zip(&new_anchor) {
        let ja = gi_new(a);
        let jb = gi_new(b);
        // 起點字對到這裡的舊單位
        let owner = (0..line.words.len()).find(|&i| match to_new(old_anchor[i].0) {
            Map::Equal(j) | Map::Replaced(j) => j == ja,
            Map::Gone => false,
        });
        let mut w = match owner {
            Some(i) => {
                taken[i] = true;
                let mut w = line.words[i].clone();
                w.text = text[r.clone()].to_owned();
                w.end = None;
                if matches!(to_new(old_anchor[i].0), Map::Replaced(_))
                    && let Some(v) = w.start
                {
                    let keep = !drop.contains(&w.id);
                    choices.push(KeepChoice {
                        word: w.id,
                        text: line.words[i].text.clone(),
                        value: v,
                        keep,
                    });
                    if !keep {
                        w.start = None;
                    }
                }
                w
            }
            None => {
                let mut w = Word::new(alloc(), &text[r.clone()]);
                // 沿用它裡面第一個保留的字原本所在的單位的聲部、強調與格式屬性
                let src = (gi_new(r.start)..gi_new(r.end))
                    .find_map(|j| back[j])
                    .and_then(|i| old_starts.iter().rposition(|&s| s <= i));
                if let Some(i) = src {
                    w.part = line.words[i].part;
                    w.emphasis = line.words[i].emphasis;
                    w.format_attrs = line.words[i].format_attrs.clone();
                }
                w
            }
        };
        // 合成一個的單位裡聲部或強調不同的（留起點字那一個的）
        let olds: Vec<usize> = (gi_new(r.start)..gi_new(r.end))
            .filter_map(|j| back[j])
            .filter_map(|i| old_starts.iter().rposition(|&s| s <= i))
            .collect();
        attr_choices.extend(crate::edit::seg::attr_choice(line, &olds, &w));
        // 明寫的結束跟著終點字（只有保留的字）
        w.end = None;
        if let Some(i) = (0..line.words.len())
            .find(|&i| line.words[i].end.is_some() && to_new(old_anchor[i].1) == Map::Equal(jb))
        {
            end_taken[i] = true;
            w.end = line.words[i].end;
        }
        words.push(w);
    }
    // 讀音：親文字的字都保留、而且在新文字裡還連在一起的，照新的切法掛回去；其餘丟掉並列出
    let old_scalar = scalar_starts(&og, &old_text);
    let new_scalar = scalar_starts(&ng, text);
    let mut kept: Vec<Placed> = Vec::new();
    let mut readings_lost = Vec::new();
    for (owner, p) in owners_of(line, readings::collect(line)) {
        let a = old_scalar.iter().position(|&s| s == p.from);
        let b = old_scalar.iter().position(|&s| s == p.to);
        let moved = match (a, b) {
            (Some(a), Some(b)) if a < b => {
                let js: Vec<Option<usize>> = (a..b)
                    .map(|i| match map[i] {
                        Map::Equal(j) => Some(j),
                        _ => None,
                    })
                    .collect();
                match js.first().copied().flatten() {
                    Some(j0) if js.iter().enumerate().all(|(k, j)| *j == Some(j0 + k)) => {
                        Some((new_scalar[j0], new_scalar[j0 + js.len()]))
                    }
                    _ => None,
                }
            }
            _ => None,
        };
        match moved {
            Some((from, to)) => kept.push(Placed { from, to, ..p }),
            None => readings_lost.push(ReadingLoss {
                word: owner,
                text: p.reading.text.clone(),
                times: p.reading.segments.iter().filter_map(|s| s.start).collect(),
            }),
        }
    }
    readings::attach(&mut words, kept, line.reading_timing).map_err(|_| SegRefusal::HasReadings)?;
    // 丟失：舊的開始沒留下來的（含取消保留的）、舊的明寫結束沒留下來的
    let mut losses = Vec::new();
    for (i, w) in line.words.iter().enumerate() {
        if let Some(v) = w.start
            && !words.iter().any(|n| n.id == w.id && n.start == Some(v))
        {
            losses.push(Loss {
                word: w.id,
                text: w.text.clone(),
                end: false,
                value: v,
            });
        }
        if let Some(v) = w.end
            && !end_taken[i]
        {
            losses.push(Loss {
                word: w.id,
                text: w.text.clone(),
                end: true,
                value: v,
            });
        }
    }
    out.words = words;
    Ok(Edited {
        line: out,
        losses,
        choices,
        attr_choices,
        readings_lost,
    })
}

/// 每個字位叢集開頭的純量值索引，最後多一個＝整段的字數。
fn scalar_starts(gs: &[(usize, &str)], text: &str) -> Vec<usize> {
    let mut out = Vec::with_capacity(gs.len() + 1);
    let mut at = 0;
    for (_, g) in gs {
        out.push(at);
        at += g.chars().count();
    }
    out.push(text.chars().count());
    out
}

/// 讀音和它原本所屬單位的 id（[`readings::collect`] 照單位順序排）。
fn owners_of(line: &Line, placed: Vec<Placed>) -> Vec<(Id, Placed)> {
    let owners = line
        .words
        .iter()
        .flat_map(|w| std::iter::repeat_n(w.id, w.readings.len()));
    owners.zip(placed).collect()
}

fn all_times(line: &Line) -> Vec<Loss> {
    let mut out = Vec::new();
    for w in &line.words {
        for (v, end) in [(w.start, false), (w.end, true)] {
            if let Some(value) = v {
                out.push(Loss {
                    word: w.id,
                    text: w.text.clone(),
                    end,
                    value,
                });
            }
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn line(units: &[(&str, Option<u32>)]) -> Line {
        let mut l = Line::new(Id::new(1).unwrap());
        l.words = units
            .iter()
            .enumerate()
            .map(|(k, (t, s))| {
                let mut w = Word::new(Id::new(u32::try_from(k).unwrap() + 2).unwrap(), *t);
                w.start = s.and_then(Ms::new);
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

    fn shape(l: &Line) -> Vec<(String, Option<u32>)> {
        l.words
            .iter()
            .map(|w| (w.text.clone(), w.start.map(Ms::get)))
            .collect()
    }

    fn ed(l: &Line, t: &str) -> Edited {
        edit_text(l, t, &Rules::default(), true, &[], &mut ids()).unwrap()
    }

    #[test]
    fn deleting_a_timed_unit_loses_only_its_time() {
        // tap-flow §6.1 的例：「かきくけこ」改成「かきけこ」，［く］的時間丟，其他不動
        let l = line(&[
            ("か", Some(1000)),
            ("き", Some(1200)),
            ("く", Some(1400)),
            ("け", Some(1600)),
            ("こ", None),
        ]);
        let e = ed(&l, "かきけこ");
        assert_eq!(
            shape(&e.line),
            [
                ("か".into(), Some(1000)),
                ("き".into(), Some(1200)),
                ("け".into(), Some(1600)),
                ("こ".into(), None)
            ]
        );
        assert_eq!(e.losses.len(), 1);
        assert_eq!(e.losses[0].value.get(), 1400);
        assert!(e.choices.is_empty());
    }

    #[test]
    fn new_characters_follow_the_rules_and_manual_cuts_stay() {
        // 新打的促音併進前一個單位
        let l = line(&[("な", Some(1000)), ("た", Some(1300))]);
        let e = ed(&l, "なった");
        assert_eq!(
            shape(&e.line),
            [("なっ".into(), Some(1000)), ("た".into(), Some(1300))]
        );
        assert!(e.losses.is_empty());
        // 手動併好的「たい」不動；後面加字照規則切
        let l = line(&[("たい", Some(1000))]);
        let e = ed(&l, "たいよ");
        assert_eq!(
            shape(&e.line),
            [("たい".into(), Some(1000)), ("よ".into(), None)]
        );
        // 刪掉單位開頭的字：後面那個字成為新的開頭（時間丟、列出）
        let l = line(&[("か", Some(1000)), ("くけ", Some(1400))]);
        let e = ed(&l, "かけ");
        assert_eq!(
            shape(&e.line),
            [("か".into(), Some(1000)), ("け".into(), None)]
        );
        assert_eq!(e.losses.len(), 1);
    }

    #[test]
    fn replacing_the_start_character_keeps_the_time_by_default() {
        let l = line(&[("か", Some(1000)), ("き", Some(1200))]);
        // 修正錯字：「き」→「ぎ」
        let e = ed(&l, "かぎ");
        assert_eq!(
            shape(&e.line),
            [("か".into(), Some(1000)), ("ぎ".into(), Some(1200))]
        );
        assert_eq!(e.choices.len(), 1);
        assert!(e.choices[0].keep && e.losses.is_empty());
        assert_eq!(e.line.words[1].id, l.words[1].id);
        // 取消勾選：丟
        let e = edit_text(
            &l,
            "かぎ",
            &Rules::default(),
            true,
            &[l.words[1].id],
            &mut ids(),
        )
        .unwrap();
        assert_eq!(e.line.words[1].start, None);
        assert_eq!(e.losses.len(), 1);
        assert!(!e.choices[0].keep);
        // 換成促音（併進前一個單位）：不再是起點字 → 照規則丟，沒有選項
        let e = ed(&l, "かっ");
        assert_eq!(shape(&e.line), [("かっ".into(), Some(1000))]);
        assert!(e.choices.is_empty() && e.losses.len() == 1);
    }

    #[test]
    fn punctuation_ends_and_translation_lines() {
        // 加標點不丟時間（IR-13）
        let l = line(&[("あ", Some(1000)), ("い", Some(1200))]);
        let e = ed(&l, "あ、い！");
        assert_eq!(
            shape(&e.line),
            [("あ、".into(), Some(1000)), ("い！".into(), Some(1200))]
        );
        assert!(e.losses.is_empty());
        // 明寫的結束跟著終點字
        let mut l = line(&[("あ", Some(1000)), ("い", Some(1200))]);
        l.words[1].end = Ms::new(1500);
        let e = ed(&l, "あいう");
        assert_eq!(e.line.words[1].end.map(Ms::get), Some(1500));
        assert!(e.losses.is_empty());
        let e = ed(&l, "あ");
        assert_eq!(e.losses.len(), 2);
        // 全部刪掉：所有時間都丟
        let e = ed(&l, "");
        assert!(e.line.words.is_empty() && e.losses.len() == 3);
        // 翻譯行：只換文字，時間留著
        let l = line(&[("hello", Some(1000))]);
        let e = edit_text(&l, "hello world", &Rules::default(), false, &[], &mut ids()).unwrap();
        assert_eq!(shape(&e.line), [("hello world".into(), Some(1000))]);
        assert_eq!(
            edit_text(&l, "hello", &Rules::default(), false, &[], &mut ids()).unwrap_err(),
            SegRefusal::Unchanged
        );
    }

    #[test]
    fn two_separate_edits_keep_the_middle() {
        let l = line(&[
            ("あ", Some(1000)),
            ("い", Some(1200)),
            ("う", Some(1400)),
            ("え", Some(1600)),
        ]);
        let e = ed(&l, "かいうけ");
        // 頭尾各換一個字（一對一）：保留時間的選項兩項，中間不動
        assert_eq!(e.choices.len(), 2);
        assert_eq!(e.line.words[1].start.map(Ms::get), Some(1200));
        assert_eq!(e.line.words[2].start.map(Ms::get), Some(1400));
    }
}
