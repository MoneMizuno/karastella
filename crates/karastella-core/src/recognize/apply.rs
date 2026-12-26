//! 自動分軌：照分析的結果改 IR（authoring-conventions §6.5 變成讀音與時間、§6.7、§6.8、§6.2 的重排、§6.1 的紀錄）。

use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};

use crate::chars::TextClass;
use crate::diag::{Diagnostic, Location, Severity};
use crate::formats::read::LineOrigins;
use crate::ir::{
    Base, Document, Id, Line, LineKind, LineReading, Ms, Reading, ReadingTiming, Segment, Track,
    TrackRole,
};

use super::align::{Elem, ElemKind};
use super::split::{
    Dest, Host, KanaHow, Plan, Role, build_cand, build_target, lang_of, timed_diff,
};
use super::text::{line_start, line_text, prefix_chars, same_form, same_text};
use super::{Item, Outcome};

/// 只存時間的讀音的一段範圍：開始、結束、其中的時間點。
type Stretch = (usize, usize, Vec<(usize, Ms)>);

/// §6.1 的順序。
type OrderKey = (u32, u32, usize);

/// 一個假名行併進讀音的工作。
struct Job {
    host: Id,
    cand: Id,
    how: KanaHow,
    basis: super::Basis,
}

fn find(doc: &Document, id: Id) -> Option<&Line> {
    doc.tracks
        .iter()
        .flat_map(|t| t.lines.iter())
        .find(|l| l.id == id)
}

fn find_mut(doc: &mut Document, id: Id) -> Option<&mut Line> {
    doc.tracks
        .iter_mut()
        .flat_map(|t| t.lines.iter_mut())
        .find(|l| l.id == id)
}

fn alloc(doc: &mut Document) -> Id {
    let id = doc.next_id;
    doc.next_id = Id::new(id.get().saturating_add(1)).unwrap_or(id);
    id
}

fn scalar(s: &str) -> usize {
    s.chars().count()
}

fn u(v: usize) -> u32 {
    u32::try_from(v).unwrap_or(u32::MAX)
}

/// 讀音在單位文字上的範圍（span 大於 1 時到單位結尾）。
fn range_of(r: &Reading, word_len: usize) -> (usize, usize) {
    match (r.base, r.span) {
        (None, _) => (0, word_len),
        (Some(b), 1) => (b.from as usize, b.to as usize),
        (Some(b), _) => (b.from as usize, word_len),
    }
}

/// 單位的錨點字：第一個不是標點、符號、空白的字（IR-13）。
fn word_anchor(text: &str) -> Option<usize> {
    crate::chars::classes(text)
        .iter()
        .position(|k| *k != crate::chars::Class::Neutral)
}

/// 照時間點把讀音文字切段。`points`：（讀音文字裡的位置，開始）。
fn segments(text: &str, points: &[(usize, Option<Ms>)]) -> Vec<Segment> {
    if points.iter().all(|p| p.1.is_none()) {
        return Vec::new();
    }
    let cs: Vec<char> = text.chars().collect();
    let mut cuts: BTreeMap<usize, Option<Ms>> = BTreeMap::new();
    cuts.insert(0, None);
    for &(o, v) in points {
        if o < cs.len() {
            let e = cuts.entry(o).or_insert(None);
            if v.is_some() {
                *e = v;
            }
        }
    }
    let keys: Vec<usize> = cuts.keys().copied().collect();
    keys.iter()
        .enumerate()
        .map(|(k, &a)| {
            let b = keys.get(k + 1).copied().unwrap_or(cs.len());
            Segment {
                text: cs[a..b].iter().collect(),
                start: cuts[&a],
            }
        })
        .collect()
}

/// 併一行假名行的結果。
#[derive(Default)]
struct Merge {
    lost: usize,
    made_independent: bool,
}

/// 新的讀音（還沒放進單位）。
struct NewReading {
    word: usize,
    reading: Reading,
    /// 第一個單位文字上的範圍（span 大於 1 時到單位結尾）。
    range: (usize, usize),
    times: usize,
}

/// 照 §6.5 把假名行 `c` 併進 `host` 的讀音（`elems` 是對齊結果，T 略過 `t_skip` 個字、C 略過 `c_skip` 個字）。
#[allow(clippy::too_many_lines)]
fn merge_aligned(
    host: &mut Line,
    c: &Line,
    elems: &[Elem],
    t_skip: usize,
    c_skip: usize,
    force_independent: bool,
) -> Merge {
    let mut m = Merge::default();
    let (t, tmap) = build_target(host, t_skip);
    let cc = build_cand(c, c_skip);
    // 標籤點：（elem，讀音文字裡的位置，值）
    let mut points: Vec<(usize, usize, Ms)> = Vec::new();
    let raw_tags = super::split::cand_tags(c, c_skip).len();
    let mut attributed = 0usize;
    for q in 0..cc.len() {
        if let Some(v) = cc.tag(q) {
            attributed += 1;
            match elems.iter().position(|e| e.c.0 <= q && q < e.c.1) {
                Some(ei) => points.push((ei, q - elems[ei].c.0, v)),
                None => m.lost += 1,
            }
        }
    }
    // 好幾個算到同一個字上、或落在最後一個字之後的（落在標點上、被下一個字的標籤蓋掉的，共用主行時間時下面再看主行有沒有存）
    let collapsed = raw_tags.saturating_sub(attributed);
    // 前綴裡的標籤（和行頭同值的不算）
    let mut pos = 0usize;
    for w in &c.words {
        if pos < c_skip
            && let Some(s) = w.start
            && Some(s) != c.start
        {
            m.lost += 1;
        }
        pos += scalar(&w.text);
    }
    // 時間模式
    let covered = |s: usize| {
        elems.iter().any(|e| {
            matches!(e.kind, ElemKind::Reading | ElemKind::Unresolved) && e.t.0 < s && s < e.t.1
        })
    };
    let tag_at = |s: usize| {
        points
            .iter()
            .find(|p| p.1 == 0 && elems[p.0].t.0 == s)
            .map(|p| p.2)
    };
    // 單位邊界照錨點字比（單位裡第一個不是標點、符號、空白的字，IR-13）；被合成一份讀音蓋住的不算。
    // 主行沒有標籤的邊界，C 也沒寫才相容（§6.12 A-2）。第一個單位：主行沒有開始時比行頭，
    // C 沒寫單位的開始時用它的行頭（兩行同組，行頭相同）。
    // 部分對齊（對不上的段）：整行假名另外放進 reading_unaligned，這一行一律是 independent（ir-reference §4.8）
    let mut shared = !force_independent;
    for (s, &(w, o)) in tmap.iter().enumerate() {
        if !t.is_anchor(s) || covered(s) || word_anchor(&host.words[w].text) != Some(o) {
            continue;
        }
        let first = !tmap[..s].iter().any(|x| x.0 < w || (x.0 == w && x.1 < o)) && w == 0;
        let host_v = if first {
            host.words[0].start.or(host.start)
        } else {
            host.words[w].start
        };
        let c_v = match tag_at(s) {
            Some(v) => Some(v),
            None if first && c_skip == 0 => c.start,
            None => None,
        };
        if c_v != host_v {
            shared = false;
        }
    }
    // 單位開頭不是錨點字（標點、符號之類開頭）時，讀音行寫在單位第一個字上的時間：上面照錨點比不到它。
    // 共用主行時間時從第一個字開始的讀音第一段不存開始（ir-reference §4.7），那個時間要和主行單位的開始相同
    // 才能共用（模糊測試抓到）
    for (ei, e) in elems.iter().enumerate() {
        if e.kind == ElemKind::Unresolved {
            continue;
        }
        let Some(&(w, 0)) = tmap.get(e.t.0) else {
            continue;
        };
        if word_anchor(&host.words[w].text) == Some(0) {
            continue;
        }
        let host_v = if w == 0 {
            host.words[0].start.or(host.start)
        } else {
            host.words[w].start
        };
        let c_v = points.iter().find(|p| p.0 == ei && p.1 == 0).map(|p| p.2);
        if c_v.is_some_and(|v| Some(v) != host_v) {
            shared = false;
        }
    }
    if c.end != host.end {
        shared = false;
    }
    // 被蓋掉的標點上的標籤：共用主行時間、主行在同一個標點上存了同一個時間時不算存不下（假名行照抄原文裡的
    // 括號段之類）；其餘照舊記成存不下的時間
    let kept = if shared {
        let text: String = line_text(c).chars().skip(c_skip).collect();
        super::align::overwritten(&text, &super::split::cand_tags(c, c_skip))
            .into_iter()
            .filter(|&(ch, v)| {
                host.words
                    .iter()
                    .any(|w| w.start == Some(v) && w.text.starts_with(ch))
            })
            .count()
    } else {
        0
    };
    m.lost += collapsed.saturating_sub(kept);
    // 讀音
    let mut news: Vec<NewReading> = Vec::new();
    let mut time_only: BTreeMap<usize, Vec<(usize, Ms)>> = BTreeMap::new();
    for (ei, e) in elems.iter().enumerate() {
        let pts: Vec<(usize, Ms)> = points
            .iter()
            .filter(|p| p.0 == ei)
            .map(|p| (p.1, p.2))
            .collect();
        // 部分對齊的「對不上」：不建讀音；落在裡面的標籤是沒對上的讀音的時間，記成存不下的時間（LostTimes）
        if e.kind == ElemKind::Unresolved {
            m.lost += pts.len();
            continue;
        }
        if e.kind == ElemKind::Reading {
            // 防禦：讀音段一定蓋到至少一個字；萬一是空範圍（或超出），當成存不下的時間，不越界
            let (Some(&(w0, o0)), Some(&(w1, o1))) = (
                tmap.get(e.t.0),
                e.t.1
                    .checked_sub(1)
                    .and_then(|k| tmap.get(k))
                    .filter(|_| e.t.0 < e.t.1),
            ) else {
                m.lost += pts.len();
                continue;
            };
            // 讀音裡夾的空白拿掉（align 的讀音可以夾空白；例：「やまもと はなこ」→「やまもとはなこ」），逐字時間的位置跟著挪
            let raw_text = cc.slice(e.c.0, e.c.1);
            let keep: Vec<bool> = raw_text.chars().map(|ch| !ch.is_whitespace()).collect();
            let text: String = raw_text.chars().filter(|ch| !ch.is_whitespace()).collect();
            let remap = |o: usize| keep[..o.min(keep.len())].iter().filter(|&&k| k).count();
            let span = w1 - w0 + 1;
            let len0 = scalar(&host.words[w0].text);
            let len1 = scalar(&host.words[w1].text);
            let base = if o0 == 0 && o1 + 1 == len1 {
                None
            } else {
                Some(Base {
                    from: u(o0),
                    to: u(o1 + 1),
                })
            };
            let at_anchor = word_anchor(&host.words[w0].text) == Some(o0);
            let pp: Vec<(usize, Option<Ms>)> = pts
                .iter()
                .filter(|(o, _)| *o > 0 || !shared || !(at_anchor || o0 == 0))
                .map(|&(o, v)| (remap(o), Some(v)))
                .collect();
            let times = pp.len();
            news.push(NewReading {
                word: w0,
                reading: Reading {
                    segments: segments(&text, &pp),
                    text,
                    base,
                    span: u(span),
                },
                range: if span == 1 { (o0, o1 + 1) } else { (o0, len0) },
                times,
            });
        } else {
            for (_, v) in pts {
                let Some(&(w, o)) = tmap.get(e.t.0) else {
                    m.lost += 1;
                    continue;
                };
                if shared && (o == 0 || word_anchor(&host.words[w].text) == Some(o)) {
                    continue; // 錨點、單位的第一個字（共用時和主行單位的開始相同，上面比過）
                }
                time_only.entry(w).or_default().push((o, v));
            }
        }
    }
    // 放進單位：已經有讀音的不覆寫（文字相同、既有的沒有逐字時間時補時間）
    let before: Vec<usize> = host.words.iter().map(|w| w.readings.len()).collect();
    let had_readings = before.iter().any(|&n| n > 0);
    let spanned = |host: &Line, w: usize| -> bool {
        host.words[..w].iter().enumerate().any(|(k, x)| {
            x.readings
                .iter()
                .any(|r| r.span as usize > 1 && k + r.span as usize > w)
        })
    };
    for nr in news {
        let w = nr.word;
        let span = nr.reading.span as usize;
        let len = scalar(&host.words[w].text);
        let clash = host.words[w].readings.iter().position(|r| {
            let (a, b) = range_of(r, len);
            a < nr.range.1 && nr.range.0 < b
        });
        let blocked = spanned(host, w)
            || (span > 1
                && host.words[w + 1..w + span]
                    .iter()
                    .any(|x| !x.readings.is_empty()));
        match clash {
            Some(ri) => {
                let r = &mut host.words[w].readings[ri];
                if r.text == nr.reading.text
                    && r.segments.iter().all(|s| s.start.is_none())
                    && !nr.reading.segments.is_empty()
                {
                    r.segments = nr.reading.segments;
                } else {
                    m.lost += nr.times;
                }
            }
            None if blocked => m.lost += nr.times,
            None => {
                host.words[w].readings.push(nr.reading);
            }
        }
    }
    // 只存時間的讀音：從那個字到同一個單位裡下一份讀音之前（或單位結尾）
    for (w, mut tags) in time_only {
        tags.sort_by_key(|x| x.0);
        let len = scalar(&host.words[w].text);
        let ranges: Vec<(usize, usize)> = host.words[w]
            .readings
            .iter()
            .map(|r| range_of(r, len))
            .collect();
        if spanned(host, w) {
            m.lost += tags.len();
            continue;
        }
        let mut groups: Vec<Stretch> = Vec::new();
        for (o, v) in tags {
            if ranges.iter().any(|&(a, b)| a <= o && o < b) {
                m.lost += 1;
                continue;
            }
            let end = ranges
                .iter()
                .filter(|r| r.0 > o)
                .map(|r| r.0)
                .min()
                .unwrap_or(len);
            match groups.last_mut() {
                Some(g) if g.1 == end => g.2.push((o, v)),
                _ => groups.push((o, end, vec![(o, v)])),
            }
        }
        let wtext: Vec<char> = host.words[w].text.chars().collect();
        for (a, b, pts) in groups {
            let text: String = wtext[a..b].iter().collect();
            let pp: Vec<(usize, Option<Ms>)> = pts.iter().map(|&(o, v)| (o - a, Some(v))).collect();
            let base = (a > 0 || b < len).then_some(Base {
                from: u(a),
                to: u(b),
            });
            host.words[w].readings.push(Reading {
                segments: segments(&text, &pp),
                text,
                base,
                span: 1,
            });
        }
    }
    for w in &mut host.words {
        let len = scalar(&w.text);
        w.readings.sort_by_key(|r| range_of(r, len).0);
    }
    // C 的明寫結束存不下（和 T 在同一個位置明寫的結束同值的不算）
    let mut pos = 0usize;
    for w in &c.words {
        pos += scalar(&w.text);
        let Some(v) = w.end else { continue };
        let q = pos.saturating_sub(c_skip + 1);
        let kept = elems.iter().any(|e| {
            e.c.1 == q + 1 && {
                let (hw, ho) = tmap[e.t.1 - 1];
                ho + 1 == scalar(&host.words[hw].text) && host.words[hw].end == Some(v)
            }
        });
        if !kept {
            m.lost += 1;
        }
    }
    if !shared {
        to_independent(host, &before, &mut m, had_readings);
        host.reading_end = c.end;
    }
    m
}

/// 從單位第一個字開始的讀音，把第一段隱含的時間寫成實際的值：單位存下來的開始（第一個單位沒有時用行頭；不寫推算的值）。
/// `pick(單位, 第幾份)` 決定哪幾份要寫。回傳寫了幾個。
pub(crate) fn first_times(host: &mut Line, mut pick: impl FnMut(usize, usize) -> bool) -> usize {
    let line_start = host.start;
    let mut n = 0;
    for (wi, w) in host.words.iter_mut().enumerate() {
        let eff = w.start.or(if wi == 0 { line_start } else { None });
        let len = scalar(&w.text);
        for (ri, r) in w.readings.iter_mut().enumerate() {
            if range_of(r, len).0 != 0 || !pick(wi, ri) {
                continue;
            }
            match r.segments.first_mut() {
                Some(s) if s.start.is_none() => {
                    s.start = eff;
                    n += usize::from(eff.is_some());
                }
                Some(_) => {}
                None => {
                    if eff.is_some() {
                        r.segments = vec![Segment {
                            text: r.text.clone(),
                            start: eff,
                        }];
                        n += 1;
                    }
                }
            }
        }
    }
    n
}

/// 改成 independent：原本就有的讀音把第一段隱含的時間寫成實際的值（ir-reference §4.7）。
fn to_independent(host: &mut Line, before: &[usize], m: &mut Merge, had: bool) {
    if host.reading_timing == ReadingTiming::Independent {
        return;
    }
    host.reading_timing = ReadingTiming::Independent;
    first_times(host, |wi, ri| ri < before.get(wi).copied().unwrap_or(0));
    if had {
        m.made_independent = true;
    }
}

/// 編輯器的「輸入整行假名」「自動對齊假名」（reading-annotation §4；design/dialogs §6）：把假名行 `kana` 對齊到
/// `host`、照 §6.5 併進讀音（已經有讀音的地方不覆寫）。這兩個指令不改假名行的時間模式與行尾（ir-reference §4.7）：
/// 併完照原樣放回；`host` 是 independent 時，新放進去、從單位第一個字開始的讀音把第一段的時間寫成實際的值
/// （和改成 independent 時一樣，掃光不變）。對不上（含一對行的計算量超過上限）時回 None、`host` 不動；
/// 否則回傳存不下的時間個數。
pub(crate) fn merge_kana(host: &mut Line, kana: &Line) -> Option<usize> {
    let sk = super::split::skips(&line_text(host), &line_text(kana));
    let (t, _) = build_target(host, sk.t);
    let c = build_cand(kana, sk.c);
    let budget = super::Budget::default();
    if (t.len() as u64).saturating_mul(c.len() as u64) > budget.pair {
        return None;
    }
    let a = super::align::align(&t, &c, budget.pair.saturating_mul(4))?;
    let (timing, end) = (host.reading_timing, host.reading_end);
    let old: Vec<Vec<Reading>> = host.words.iter().map(|w| w.readings.clone()).collect();
    let m = merge_aligned(host, kana, &a.elems, sk.t, sk.c, false);
    host.reading_timing = timing;
    host.reading_end = end;
    if timing == ReadingTiming::Independent {
        let fresh: Vec<Vec<bool>> = host
            .words
            .iter()
            .enumerate()
            .map(|(wi, w)| w.readings.iter().map(|r| !old[wi].contains(r)).collect())
            .collect();
        first_times(host, |wi, ri| fresh[wi][ri]);
    }
    Some(m.lost)
}

/// 檔案裡的一行當作 `host` 的假名行（指定每組的角色、逐項選分類）：和自動分軌一樣併進讀音，時間模式與行尾照那一行的時間決定；
/// 對不上（含計算量超過上限）時整行放進對不齊的假名。
pub(crate) fn absorb_kana(host: &mut Line, kana: &Line) {
    let sk = super::split::skips(&line_text(host), &line_text(kana));
    let (t, _) = build_target(host, sk.t);
    let c = build_cand(kana, sk.c);
    let budget = super::Budget::default();
    let aligned = if (t.len() as u64).saturating_mul(c.len() as u64) > budget.pair {
        None
    } else {
        super::align::align(&t, &c, budget.pair.saturating_mul(4))
    };
    match aligned {
        Some(a) => merge_aligned(host, kana, &a.elems, sk.t, sk.c, false),
        None => merge_unaligned(host, kana),
    };
}

/// 假名行 `kana` 和 `host` 哪裡對得上、哪裡對不上（照原文的順序）：（原文的一段, 對到的假名（照原文寫的是空的）, 對不上）。
/// 沒有漢字之類可以對的字、行太長時是空的。
pub(crate) fn kana_spans(host: &Line, kana: &Line) -> Vec<(String, String, bool)> {
    let sk = super::split::skips(&line_text(host), &line_text(kana));
    let (t, _) = build_target(host, sk.t);
    let c = build_cand(kana, sk.c);
    let budget = super::Budget::default();
    if (t.len() as u64).saturating_mul(c.len() as u64) > budget.pair {
        return Vec::new();
    }
    let Some(a) = super::align::align_loosely(&t, &c, budget.pair.saturating_mul(4)) else {
        return Vec::new();
    };
    let text: Vec<char> = line_text(host).chars().skip(sk.t).collect();
    let piece = |a: usize, b: usize| text[a.min(b)..b.min(text.len())].iter().collect::<String>();
    let mut out: Vec<(String, String, bool)> = Vec::new();
    // 照原文寫的字（假名、標點）接成一段
    let plain = |out: &mut Vec<(String, String, bool)>, s: String| match out.last_mut() {
        _ if s.is_empty() => {}
        Some((x, k, false)) if k.is_empty() => x.push_str(&s),
        _ => out.push((s, String::new(), false)),
    };
    let mut at = 0;
    for e in &a.elems {
        plain(&mut out, piece(at, e.t.0));
        let here = piece(e.t.0, e.t.1);
        match e.kind {
            ElemKind::Literal | ElemKind::Verbatim => plain(&mut out, here),
            ElemKind::Reading => out.push((here, c.slice(e.c.0, e.c.1), false)),
            ElemKind::Unresolved => out.push((here, c.slice(e.c.0, e.c.1), true)),
        }
        at = e.t.1.max(at);
    }
    plain(&mut out, piece(at, text.len()));
    out
}

/// 和主行文字相同的行：時間照字的位置對應（§6.7 第 4、9 點）。
fn merge_same(host: &mut Line, c: &Line) -> Merge {
    let (ht, ct) = (line_text(host), line_text(c));
    let (hp, cp) = (prefix_chars(&ht), prefix_chars(&ct));
    let hf = same_form(&ht.chars().skip(hp).collect::<String>());
    let cf = same_form(&ct.chars().skip(cp).collect::<String>());
    let elems: Vec<Elem> = hf
        .iter()
        .zip(&cf)
        .filter(|(a, _)| a.0 != ' ')
        .map(|(a, b)| Elem {
            t: (a.1, a.1 + 1),
            c: (b.1, b.1 + 1),
            kind: ElemKind::Literal,
        })
        .collect();
    merge_aligned(host, c, &elems, hp, cp, false)
}

/// 對不齊的整行假名（§6.6 第 5 步、ir-reference §4.8）。
fn merge_unaligned(host: &mut Line, c: &Line) -> Merge {
    let mut m = Merge::default();
    // 沒有字的行沒有假名可以放
    if c.words.iter().all(|w| w.text.is_empty()) {
        return m;
    }
    let segs: Vec<Segment> = c
        .words
        .iter()
        .map(|w| Segment {
            text: w.text.clone(),
            start: w.start,
        })
        .collect();
    let segs = if segs.iter().all(|s| s.start.is_none()) {
        Vec::new()
    } else {
        segs
    };
    m.lost += c.words.iter().filter(|w| w.end.is_some()).count();
    host.reading_unaligned = Some(LineReading {
        text: line_text(c),
        segments: segs,
    });
    let before: Vec<usize> = host.words.iter().map(|w| w.readings.len()).collect();
    let had = before.iter().any(|&n| n > 0);
    to_independent(host, &before, &mut m, had);
    host.reading_end = c.end;
    m
}

/// 讀音狀態的指紋（authoring-conventions §6.5 `reading_raw_basis`）：版本＋SHA-256。
pub(crate) fn basis(l: &Line, singers: &[crate::ir::Singer]) -> String {
    #[derive(serde::Serialize)]
    struct State<'a> {
        words: Vec<(usize, &'a [Reading])>,
        unaligned: &'a Option<LineReading>,
        timing: ReadingTiming,
        reading_end: Option<Ms>,
        singers: Vec<Option<&'a str>>,
    }
    let state = State {
        words: l
            .words
            .iter()
            .enumerate()
            .filter(|(_, w)| !w.readings.is_empty())
            .map(|(k, w)| (k, w.readings.as_slice()))
            .collect(),
        unaligned: &l.reading_unaligned,
        timing: l.reading_timing,
        reading_end: l.reading_end,
        singers: if l.singer_prefix.is_some() {
            l.singers
                .iter()
                .map(|id| {
                    singers
                        .iter()
                        .find(|s| s.id == *id)
                        .and_then(|s| s.reading.as_deref())
                })
                .collect()
        } else {
            Vec::new()
        },
    };
    let json = serde_json::to_string(&state).unwrap_or_default();
    let digest = Sha256::digest(json.as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("1:{hex}")
}

fn diag(code: &str, message: &str, reason: &str, track: Id, line: Id) -> Diagnostic {
    Diagnostic::new(Severity::Info, code, message)
        .arg("reason", reason)
        .at(Location {
            track: Some(track),
            line: Some(line),
            ..Location::default()
        })
}

/// 主軌上離開的行（`to`：那一行 → 改配到哪一行，None＝沒有）：配對到它的別軌的行跟著改。
/// 同一條軌上一行主歌詞最多被一行配對到——已經有的留著，`fresh`（這次搬來的）與改配的讓開。
pub(crate) fn repair_pairs(
    doc: &mut Document,
    to: &BTreeMap<Id, Option<Id>>,
    fresh: &BTreeSet<Id>,
) {
    // 改配到的那一行自己也離開時，再往下找（最多走完一輪，不會繞圈）
    let settle = |id: Id| -> Option<Id> {
        let mut at = Some(id);
        for _ in 0..=to.len() {
            match at.and_then(|a| to.get(&a)) {
                Some(next) => at = *next,
                None => return at,
            }
        }
        None
    };
    for t in &mut doc.tracks {
        if t.role == TrackRole::Main {
            continue;
        }
        let mut used: BTreeSet<Id> = t
            .lines
            .iter()
            .filter(|l| !fresh.contains(&l.id))
            .filter_map(|l| l.pair)
            .filter(|p| !to.contains_key(p))
            .collect();
        for l in &mut t.lines {
            let Some(p) = l.pair else { continue };
            if fresh.contains(&l.id) || to.contains_key(&p) {
                l.pair = settle(p).filter(|x| used.insert(*x));
            }
        }
    }
}

/// 套用分析的結果。
#[allow(clippy::too_many_lines)]
pub(crate) fn apply(
    doc: &mut Document,
    origins: &LineOrigins,
    plan: &Plan,
    existing_columns: bool,
    out: &mut Outcome,
) {
    let main_id = doc.tracks[plan.main].id;
    let line_id = |info: usize| plan.infos[info].id;
    // 整組不分
    for g in &plan.groups {
        if let Some(why) = g.skip
            && g.lines.len() > 1
        {
            out.items.push(Item::GroupSkipped {
                lines: g.lines.iter().map(|&k| line_id(k)).collect(),
                why,
            });
        }
    }
    // 工作清單
    let mut jobs: Vec<Job> = Vec::new();
    // （行, 欄, 配對的主行〔沒有配對時 None〕）
    let mut moves: Vec<(Id, usize, Option<Id>)> = Vec::new();
    for g in plan.groups.iter().filter(|g| g.skip.is_none()) {
        let m = line_id(g.lines[0]);
        for c in &g.cands {
            let id = line_id(c.info);
            match &c.dest {
                Dest::Kana(host, how, basis) => {
                    let host = match host {
                        Host::Main => m,
                        Host::Cand(si) => line_id(g.cands[*si].info),
                        Host::Line(x) => *x,
                    };
                    jobs.push(Job {
                        host,
                        cand: id,
                        how: how.clone(),
                        basis: *basis,
                    });
                }
                Dest::Column(col) => moves.push((id, *col, Some(m))),
                Dest::Follow(col) => moves.push((id, *col, None)),
                Dest::Suggest(r) => out.diagnostics.push(diag(
                    "recognize.suggest_simultaneous",
                    "this line looks like another part sung at the same time; kept on the main track",
                    r,
                    main_id,
                    id,
                )),
                Dest::Unclassified(r) => out.diagnostics.push(diag(
                    "recognize.unclassified",
                    "could not tell whether this line is a translation, a reading or another part; kept on the main track",
                    r,
                    main_id,
                    id,
                )),
                Dest::Open => {}
            }
        }
    }
    // ASS：沒有組的樣式行，它的樣式的欄成立時搬到同一條軌（沒有配對，formats/ass §6 第 6 點）
    for &(info, col) in &plan.orphan_cols {
        moves.push((line_id(info), col, None));
    }
    // 照位置補判、不在任何一組裡的行（§6.20）：配對到吸收了主行的那一行
    for &(id, col, pair) in &plan.paired_fills {
        moves.push((id, col, Some(pair)));
    }
    // 被不參加的行吸收的主行：配對改到那一行
    let mut repair: BTreeMap<Id, Id> = BTreeMap::new();
    for a in &plan.absorbed_mains {
        let x = line_id(a.info);
        let how = if a.same {
            let (Some(h), Some(c)) = (find(doc, a.host), find(doc, x)) else {
                continue;
            };
            KanaHow::Same {
                timed: timed_diff(h, c),
            }
        } else {
            match &a.aligned {
                Some((al, sk)) => KanaHow::Aligned(al.clone(), *sk),
                None => continue,
            }
        };
        jobs.push(Job {
            host: a.host,
            cand: x,
            how,
            basis: super::Basis::DualOnly,
        });
        repair.insert(x, a.host);
    }
    // ── 假名行併進讀音
    let mut absorbed: BTreeSet<Id> = BTreeSet::new();
    let mut new_raw: BTreeSet<Id> = BTreeSet::new();
    let mut dual_line = false;
    for job in &jobs {
        let Some(c) = find(doc, job.cand).cloned() else {
            continue;
        };
        let Some(host) = find_mut(doc, job.host) else {
            continue;
        };
        let merge = match &job.how {
            // 部分對齊：對得上的建成讀音（ルビ），整行假名原封不動放進 reading_unaligned（雙行顯示與寫回都用它，
            // 對不上那一段的假名不會掉）
            KanaHow::Aligned(a, sk) if !a.unresolved.is_empty() => {
                let mut m = merge_aligned(host, &c, &a.elems, sk.t, sk.c, true);
                let u = merge_unaligned(host, &c);
                m.made_independent |= u.made_independent;
                m
            }
            KanaHow::Aligned(a, sk) => merge_aligned(host, &c, &a.elems, sk.t, sk.c, false),
            KanaHow::Same { timed: true } => merge_same(host, &c),
            KanaHow::Same { timed: false } => Merge::default(),
            KanaHow::Unaligned => merge_unaligned(host, &c),
        };
        match &c.raw {
            Some(raw) => {
                host.format_attrs.insert("reading_raw".into(), raw.clone());
                new_raw.insert(job.host);
            }
            None => out.items.push(Item::NoRaw { line: job.cand }),
        }
        absorbed.insert(job.cand);
        dual_line = true;
        out.items.push(if matches!(job.how, KanaHow::Unaligned) {
            Item::Unaligned {
                line: job.cand,
                host: job.host,
            }
        } else {
            Item::Reading {
                line: job.cand,
                host: job.host,
                basis: job.basis,
                unresolved: match &job.how {
                    KanaHow::Aligned(al, _) => al.unresolved.clone(),
                    _ => Vec::new(),
                },
            }
        });
        if merge.lost > 0 {
            out.items.push(Item::LostTimes {
                line: job.cand,
                count: merge.lost,
            });
        }
        if merge.made_independent {
            out.items.push(Item::MadeIndependent { line: job.host });
        }
        // 錨在假名行上的檔頭標籤改錨到它掛上的那一行
        for (ti, tag) in doc.meta.tags.iter_mut().enumerate() {
            if tag.after_line == Some(job.cand) {
                tag.after_line = Some(job.host);
                out.items.push(Item::Reanchored {
                    tag: ti,
                    from: job.cand,
                    to: job.host,
                });
            }
        }
    }
    // ── 分軌（§6.8）
    let mut cols: Vec<usize> = moves
        .iter()
        .map(|m| m.1)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let count = |col: usize| moves.iter().filter(|m| m.1 == col).count();
    cols.sort_by_key(|&c| {
        (
            plan.columns[c].maybe_reading,
            std::cmp::Reverse(count(c)),
            plan.columns[c].first,
        )
    });
    let mut col_track: BTreeMap<usize, Id> = BTreeMap::new();
    let mut new_tracks: Vec<Track> = Vec::new();
    // 已有的翻譯、羅馬字軌（照文件裡的順序）：依慣例辨識時當作成立的欄，同一種的欄照順序用它們
    let mut existing: BTreeMap<bool, std::collections::VecDeque<Id>> = BTreeMap::new();
    if existing_columns {
        for t in &doc.tracks {
            match t.role {
                TrackRole::Translation => existing.entry(false).or_default().push_back(t.id),
                TrackRole::Romanization => existing.entry(true).or_default().push_back(t.id),
                _ => {}
            }
        }
    }
    let mut reused: BTreeSet<Id> = BTreeSet::new();
    for &col in &cols {
        let roman = plan.columns[col].role == Role::Romanization;
        if let Some(tid) = existing
            .get_mut(&roman)
            .and_then(std::collections::VecDeque::pop_front)
        {
            col_track.insert(col, tid);
            reused.insert(tid);
            continue;
        }
        let tid = alloc(doc);
        col_track.insert(col, tid);
        let c = &plan.columns[col];
        let members: Vec<&(Id, usize, Option<Id>)> = moves.iter().filter(|m| m.1 == col).collect();
        let lang = if c.role == Role::Romanization {
            None
        } else {
            // 合併的欄照行數多的那一種（平手用日）；不算文字和原文行相同的行
            let mut by: BTreeMap<TextClass, usize> = BTreeMap::new();
            let mut texts: Vec<String> = Vec::new();
            for (id, _, m) in &members {
                let info = plan.infos.iter().find(|i| i.id == *id);
                if let Some(i) = info {
                    *by.entry(i.class).or_insert(0) += 1;
                }
                let t = find(doc, *id).map(line_text).unwrap_or_default();
                let mt = m
                    .and_then(|m| find(doc, m))
                    .map(line_text)
                    .unwrap_or_default();
                if !same_text(&t, &mt) {
                    texts.push(t);
                }
            }
            let ja = by.get(&TextClass::Ja).copied().unwrap_or(0);
            let class = by
                .iter()
                .max_by_key(|(k, v)| (**v, **k == TextClass::Ja))
                .map(|(k, v)| if *v == ja { TextClass::Ja } else { *k })
                .unwrap_or(c.class);
            let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
            lang_of(class, &refs)
        };
        new_tracks.push(Track {
            id: tid,
            role: if c.role == Role::Romanization {
                TrackRole::Romanization
            } else {
                TrackRole::Translation
            },
            name: None,
            lang,
            scheme: None,
            default_part: None,
            lines: Vec::new(),
        });
    }
    // 搬行
    let moved: BTreeSet<Id> = moves.iter().map(|m| m.0).collect();
    let mut taken: BTreeMap<Id, Line> = BTreeMap::new();
    let main = &mut doc.tracks[plan.main];
    let before_ids: Vec<Id> = main.lines.iter().map(|l| l.id).collect();
    let mut keep = Vec::with_capacity(main.lines.len());
    for l in std::mem::take(&mut main.lines) {
        if moved.contains(&l.id) || absorbed.contains(&l.id) {
            taken.insert(l.id, l);
        } else {
            keep.push(l);
        }
    }
    main.lines = keep;
    for (id, col, m) in &moves {
        let Some(mut l) = taken.remove(id) else {
            continue;
        };
        let pair = m.map(|m| repair.get(&m).copied().unwrap_or(m));
        if let (Some(from), Some(to)) = (*m, pair)
            && from != to
        {
            out.items.push(Item::Repaired {
                line: *id,
                from,
                to,
            });
        }
        l.pair = pair;
        let removed: usize = l.words.iter().map(|w| w.readings.len()).sum();
        if removed > 0 {
            for w in &mut l.words {
                w.readings.clear();
            }
            out.items.push(Item::ReadingsRemoved {
                line: *id,
                count: removed,
            });
        }
        let tid = col_track[col];
        if let Some(t) = new_tracks.iter_mut().find(|t| t.id == tid) {
            t.lines.push(l);
        } else if reused.contains(&tid)
            && let Some(t) = doc.tracks.iter_mut().find(|t| t.id == tid)
        {
            t.lines.push(l);
        }
        out.items.push(Item::Moved {
            line: *id,
            track: tid,
            pair,
        });
    }
    for (kind, col) in &plan.doubts {
        let track = col.and_then(|c| col_track.get(&c).copied());
        out.items.push(Item::MaybeWrong { kind: *kind, track });
    }
    let changed = !moved.is_empty() || !absorbed.is_empty();
    doc.tracks.extend(new_tracks);
    // 配對到主軌上離開的行（併進讀音的、搬走的）：改配到掛上的那一行、它新配對的原文
    if changed {
        let mut to: BTreeMap<Id, Option<Id>> =
            jobs.iter().map(|j| (j.cand, Some(j.host))).collect();
        for (id, _, m) in &moves {
            to.insert(*id, m.map(|m| repair.get(&m).copied().unwrap_or(m)));
        }
        to.retain(|id, _| moved.contains(id) || absorbed.contains(id));
        repair_pairs(doc, &to, &moved);
    }
    // ── 一行多個時間的重排（§6.2）
    if changed {
        reorder(doc, origins, plan, &before_ids, out);
    }
    // 新軌裡的行照配對的主行在主軌的順序排
    let pos: BTreeMap<Id, usize> = doc.tracks[plan.main]
        .lines
        .iter()
        .enumerate()
        .map(|(i, l)| (l.id, i))
        .collect();
    let main_lines_starts: Vec<Option<Ms>> = doc.tracks[plan.main]
        .lines
        .iter()
        .map(|l| (l.kind == LineKind::Lyric).then(|| line_start(l)).flatten())
        .collect();
    for t in doc
        .tracks
        .iter_mut()
        .filter(|t| col_track.values().any(|x| *x == t.id))
    {
        // 沒有配對的行照開始時間：排在開始不晚於它的最後一個主軌行之後
        let main_starts: Vec<Option<Ms>> = main_lines_starts.clone();
        t.lines.sort_by_key(|l| {
            let at = match l.pair.and_then(|p| pos.get(&p).copied()) {
                Some(i) => i,
                None => line_start(l)
                    .and_then(|s| main_starts.iter().rposition(|m| m.is_some_and(|m| m <= s)))
                    .unwrap_or(0),
            };
            (at, line_start(l))
        });
    }
    // ── 指紋與紀錄（§6.1）
    let singers = doc.singers.clone();
    for id in new_raw {
        if let Some(l) = find_mut(doc, id) {
            let b = basis(l, &singers);
            l.format_attrs.insert("reading_raw_basis".into(), b);
        }
    }
    if let Some(src) = doc.source.as_mut() {
        if dual_line {
            src.options
                .insert("recognize.dual_line".into(), "on".into());
        }
        if plan.dual {
            let mut n = 0usize;
            let mut with = 0usize;
            let gone: BTreeSet<usize> = plan.absorbed_mains.iter().map(|a| a.info).collect();
            for g in plan
                .groups
                .iter()
                .filter(|g| g.skip.is_none() && !gone.contains(&g.lines[0]))
            {
                if plan_main_readable(plan, g.lines[0], doc) {
                    continue;
                }
                n += 1;
                if g.cands.iter().any(|c| {
                    matches!(
                        c.dest,
                        Dest::Kana(Host::Main, KanaHow::Same { timed: false }, _)
                    )
                }) {
                    with += 1;
                }
            }
            if n > 0 {
                let v = if with == n { "off" } else { "on" };
                if let Some(src) = doc.source.as_mut() {
                    src.options.insert("recognize.dual_fold".into(), v.into());
                }
            }
        }
        if let Some(src) = doc.source.as_mut() {
            if !moved.is_empty() {
                src.options
                    .insert("recognize.translation".into(), "inline".into());
            }
            if changed {
                src.unedited = false;
            }
        }
    }
}

/// 主行有沒有可讀段。
fn plan_main_readable(plan: &Plan, info: usize, doc: &Document) -> bool {
    find(doc, plan.infos[info].id).is_some_and(|l| build_target(l, 0).0.has_readable())
}

/// 一行多個時間的重排（authoring-conventions §6.2 最後一點）。
fn reorder(
    doc: &mut Document,
    origins: &LineOrigins,
    plan: &Plan,
    before: &[Id],
    out: &mut Outcome,
) {
    let main = &mut doc.tracks[plan.main];
    let present: BTreeSet<Id> = main.lines.iter().map(|l| l.id).collect();
    // 留在主軌、含展開出來的行的組
    let mut groups: Vec<(Ms, OrderKey, Vec<Id>)> = Vec::new();
    for g in plan.groups.iter() {
        let ids: Vec<Id> = g
            .lines
            .iter()
            .map(|&k| plan.infos[k].id)
            .filter(|id| present.contains(id))
            .collect();
        if ids.iter().any(|id| origins.expanded.contains(id)) {
            let k = &plan.infos[g.lines[0]];
            groups.push((k.start, k.key, ids));
        }
    }
    if groups.is_empty() {
        return;
    }
    groups.sort_by_key(|g| (g.0, g.1));
    let all: BTreeSet<Id> = groups.iter().flat_map(|g| g.2.iter().copied()).collect();
    let mut pool: BTreeMap<Id, Line> = BTreeMap::new();
    let mut rest = Vec::new();
    for l in std::mem::take(&mut main.lines) {
        if all.contains(&l.id) {
            pool.insert(l.id, l);
        } else {
            rest.push(l);
        }
    }
    let timed = |l: &Line| l.kind == LineKind::Lyric && line_start(l).is_some();
    for (start, _, ids) in groups {
        let n = rest
            .iter()
            .position(|l| timed(l) && line_start(l).is_some_and(|s| s > start));
        let first_lyric = rest.iter().position(|l| l.kind == LineKind::Lyric);
        let at = match n {
            Some(n) => match rest[..n].iter().rposition(timed) {
                Some(p) => p + 1,
                None => first_lyric.unwrap_or(n),
            },
            None => {
                let latest = rest
                    .iter()
                    .enumerate()
                    .filter(|(_, l)| timed(l))
                    .max_by_key(|(i, l)| (line_start(l), *i))
                    .map(|(i, _)| i);
                match latest {
                    Some(p) => p + 1,
                    None => first_lyric.unwrap_or(rest.len()),
                }
            }
        };
        let lines: Vec<Line> = ids.iter().filter_map(|id| pool.remove(id)).collect();
        for (k, l) in lines.into_iter().enumerate() {
            rest.insert(at + k, l);
        }
    }
    main.lines = rest;
    // 前後相鄰的行都沒變的不算搬動
    let neighbors = |v: &[Id]| -> BTreeMap<Id, (Option<Id>, Option<Id>)> {
        let kept: Vec<Id> = v
            .iter()
            .copied()
            .filter(|id| present.contains(id))
            .collect();
        kept.iter()
            .enumerate()
            .map(|(i, &id)| {
                (
                    id,
                    (i.checked_sub(1).map(|j| kept[j]), kept.get(i + 1).copied()),
                )
            })
            .collect()
    };
    let old = neighbors(before);
    let now_ids: Vec<Id> = main.lines.iter().map(|l| l.id).collect();
    let new = neighbors(&now_ids);
    let moved: Vec<Id> = all
        .iter()
        .copied()
        .filter(|id| old.get(id) != new.get(id))
        .collect();
    let mut moved_sorted = moved;
    moved_sorted.sort_by_key(|id| now_ids.iter().position(|x| x == id));
    if !moved_sorted.is_empty() {
        out.items.push(Item::Reordered {
            lines: moved_sorted,
        });
    }
}
