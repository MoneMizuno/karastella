//! 自動分軌在 ASS 的做法（formats/ass §6，§12 ASS-3）：以樣式為單位。
//!
//! 主樣式群的行照開始相同成組；其他樣式的行照時間重疊配到主行；主樣式群以外的樣式一個樣式一欄
//! （互補的樣式合併）；同類樣式的行一律建議改成同時歌詞軌。這裡只做成組與樣式的資料，
//! 各步怎麼套在 `split`。

use std::collections::{BTreeMap, BTreeSet};

use crate::chars::TextClass;
use crate::ir::{Line, Ms};

use super::split::Info;
use super::syllable::{self, Table};

/// ASS 的樣式資料。
#[derive(Clone, Debug, Default)]
pub(crate) struct AssPlan {
    /// 每一行（Info 的索引）的樣式名稱。
    pub style_of: Vec<String>,
    /// 主樣式群。
    pub main_styles: BTreeSet<String>,
    /// 每個樣式的文字類別。
    pub style_class: BTreeMap<String, TextClass>,
    /// P 的文字類別。
    pub p_class: Option<TextClass>,
    /// 主樣式群以外的樣式的行（Info 的索引）。
    pub style_lines: BTreeSet<usize>,
    /// 沒有組的樣式行（Info 的索引）。
    pub orphans: Vec<usize>,
}

/// 平手的順序：日、漢、韓、拉丁、其他。
fn rank(c: TextClass) -> u8 {
    match c {
        TextClass::Ja => 0,
        TextClass::Zh => 1,
        TextClass::Ko => 2,
        TextClass::Latin => 3,
        TextClass::Other(_) => 4,
        TextClass::Neutral => 5,
    }
}

/// 行的有效區間（標籤座標）：開始到結束；沒有結束時長度 0。
fn span(l: &Line, start: Ms) -> (u32, u32) {
    let s = start.get();
    (s, l.end.map_or(s, Ms::get).max(s))
}

fn overlap(a: (u32, u32), b: (u32, u32)) -> u32 {
    a.1.min(b.1).saturating_sub(a.0.max(b.0))
}

/// 一個樣式是羅馬字樣式：拉丁詞至少 10 個、八成以上能切成日文音節。
fn romaji_style(texts: &[&str]) -> bool {
    let words: Vec<String> = texts.iter().flat_map(|t| syllable::words(t)).collect();
    let fit = words
        .iter()
        .filter(|w| syllable::fits(w, Table::Ja))
        .count();
    words.len() >= 10 && fit * 10 >= words.len() * 8
}

/// 成組。回傳（主樣式群的組〔Info 的索引，照 §6.1 的順序〕, 樣式資料）；其他樣式的行之後由 `attach` 配進組。
pub(crate) fn main_groups(
    infos: &[Info],
    lines: &[Line],
    word_timed: &dyn Fn(&Line) -> bool,
) -> (Vec<Vec<usize>>, AssPlan) {
    let mut plan = AssPlan {
        style_of: infos
            .iter()
            .map(|i| {
                lines[i.idx]
                    .format_attrs
                    .get("ass.style")
                    .cloned()
                    .unwrap_or_default()
            })
            .collect(),
        ..AssPlan::default()
    };
    // 每個樣式的行、第一次出現
    let mut by_style: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (k, s) in plan.style_of.iter().enumerate() {
        by_style.entry(s.clone()).or_default().push(k);
    }
    for (s, v) in &by_style {
        let mut count: BTreeMap<u8, (usize, TextClass)> = BTreeMap::new();
        for &k in v {
            let c = infos[k].class;
            if c != TextClass::Neutral {
                let e = count.entry(rank(c)).or_insert((0, c));
                e.0 += 1;
            }
        }
        let best = count
            .iter()
            .max_by_key(|(r, (n, _))| (*n, std::cmp::Reverse(**r)))
            .map_or(TextClass::Neutral, |(_, (_, c))| *c);
        plan.style_class.insert(s.clone(), best);
    }
    // P：行最多；平手：卡拉 OK 行多、不是羅馬字樣式、先出現
    let first = |s: &String| by_style[s].iter().map(|&k| infos[k].key).min();
    let p = by_style
        .keys()
        .max_by_key(|s| {
            let v = &by_style[*s];
            // 卡拉 OK 行＝有 `\k` 的行（ass §7.5）：只有一個音節的行單位沒有存開始，看單位的 ass.k
            let karaoke = v
                .iter()
                .filter(|&&k| {
                    let l = &lines[infos[k].idx];
                    word_timed(l) || l.words.iter().any(|w| w.format_attrs.contains_key("ass.k"))
                })
                .count();
            let texts: Vec<&str> = v.iter().map(|&k| infos[k].text.as_str()).collect();
            (
                v.len(),
                karaoke,
                !romaji_style(&texts),
                std::cmp::Reverse(first(s)),
            )
        })
        .cloned();
    let Some(p) = p else {
        return (Vec::new(), plan);
    };
    let p_class = plan.style_class[&p];
    plan.p_class = Some(p_class);
    plan.main_styles.insert(p.clone());
    // 主樣式群：文字類別和 P 相同，而且它的行八成以上和 P 的每一行重疊都不到自己長度一半
    let p_spans: Vec<(u32, u32)> = by_style[&p]
        .iter()
        .map(|&k| span(&lines[infos[k].idx], infos[k].start))
        .collect();
    for (s, v) in &by_style {
        if *s == p || plan.style_class[s] != p_class {
            continue;
        }
        let ok = v
            .iter()
            .filter(|&&k| {
                let sp = span(&lines[infos[k].idx], infos[k].start);
                let len = sp.1 - sp.0;
                p_spans.iter().all(|&ps| overlap(sp, ps) * 2 < len.max(1))
            })
            .count();
        if ok * 10 >= v.len() * 8 {
            plan.main_styles.insert(s.clone());
        }
    }
    // 主樣式群的行照開始相同成組
    let mut by_start: BTreeMap<Ms, Vec<usize>> = BTreeMap::new();
    for (k, i) in infos.iter().enumerate() {
        if plan.main_styles.contains(&plan.style_of[k]) {
            by_start.entry(i.start).or_default().push(k);
        } else {
            plan.style_lines.insert(k);
        }
    }
    let mut groups: Vec<Vec<usize>> = by_start
        .into_values()
        .map(|mut v| {
            v.sort_by_key(|&k| infos[k].key);
            v
        })
        .collect();
    groups.sort_by_key(|g| infos[g[0]].key);
    (groups, plan)
}

/// 其他樣式的每一行配到和它重疊最長的 M（至少是自己長度的一半；一樣長取開始較近、再取先出現的）。
/// `excluded` 是被整組排除的組；配不到、或配到被排除的組的行沒有組。回傳每一組加進來的行。
pub(crate) fn attach(
    plan: &mut AssPlan,
    infos: &[Info],
    lines: &[Line],
    groups: &[Vec<usize>],
    excluded: &[bool],
) -> Vec<Vec<usize>> {
    let mut extra: Vec<Vec<usize>> = vec![Vec::new(); groups.len()];
    let mains: Vec<(usize, (u32, u32), u32)> = groups
        .iter()
        .enumerate()
        .map(|(gi, g)| {
            let m = g[0];
            (
                gi,
                span(&lines[infos[m].idx], infos[m].start),
                infos[m].start.get(),
            )
        })
        .collect();
    let style_lines: Vec<usize> = plan.style_lines.iter().copied().collect();
    for k in style_lines {
        let sp = span(&lines[infos[k].idx], infos[k].start);
        let len = sp.1 - sp.0;
        let best = mains
            .iter()
            .map(|&(gi, ms, mstart)| (overlap(sp, ms), gi, mstart))
            .filter(|&(o, _, _)| o > 0 && o * 2 >= len)
            .max_by_key(|&(o, gi, mstart)| {
                (
                    o,
                    std::cmp::Reverse(mstart.abs_diff(sp.0)),
                    std::cmp::Reverse(gi),
                )
            });
        match best {
            Some((_, gi, _)) if !excluded[gi] => extra[gi].push(k),
            _ => plan.orphans.push(k),
        }
    }
    for v in &mut extra {
        v.sort_by_key(|&k| infos[k].key);
    }
    extra
}
