//! ASS 的效果疊層（formats/ass §4.1、§12 ASS-4；authoring-conventions §6.16）。
//!
//! 同一句、同樣的時間的好幾個事件疊出外框或發光：Start、End、Name 都相同，而且拿掉覆寫區塊與振假名語法
//! 之後的文字相同的歌詞行是同一句的好幾層。`\k` 系列最多的那一層是歌詞（卡拉 OK 樣板的來源行優先；
//! 同樣多時取檔案裡先出現的），其餘改成原樣行（raw 照留、位置不變）。排在所有辨識的第一個；
//! 寫回 ASS 時那幾層照 raw 原位置輸出，不影響 SourceInfo.unedited。

use std::collections::{BTreeMap, BTreeSet};

use crate::diag::{Diagnostic, Location, Severity};
use crate::ir::{Document, Id, LineKind, Marks, Ms, ReadingTiming, TrackRole};

use super::text::line_text;
use super::{Item, Outcome};

/// `\k` 系列標籤的個數（照模板裡的覆寫區塊數）。
fn k_count(markup: &str) -> usize {
    let mut n = 0usize;
    let mut in_block = false;
    let b = markup.as_bytes();
    for i in 0..b.len() {
        match b[i] {
            b'{' => in_block = true,
            b'}' => in_block = false,
            // \kt 是時間設定，不是音節
            b'\\'
                if in_block
                    && i + 1 < b.len()
                    && (b[i + 1] == b'k' || b[i + 1] == b'K')
                    && b.get(i + 2) != Some(&b't') =>
            {
                n += 1;
            }
            _ => {}
        }
    }
    n
}

/// 找出效果疊層，把歌詞以外的層改成原樣行。
pub(crate) fn effect_layers(doc: &mut Document, out: &mut Outcome) {
    if doc.source.as_ref().is_none_or(|s| s.format != "ass") {
        return;
    }
    let Some(ti) = doc.tracks.iter().position(|t| t.role == TrackRole::Main) else {
        return;
    };
    let track_id = doc.tracks[ti].id;
    type Key = (Option<Ms>, Option<Ms>, Vec<Id>, String);
    let mut groups: BTreeMap<Key, Vec<usize>> = BTreeMap::new();
    for (i, l) in doc.tracks[ti].lines.iter().enumerate() {
        // 改成原樣行要有原文；沒有原文的是編輯時加上、改過的句子（例：貼上一模一樣的一句），不是效果的圖層
        if l.kind != LineKind::Lyric || l.start.is_none() || l.raw.is_none() {
            continue;
        }
        groups
            .entry((l.start, l.end, l.singers.clone(), line_text(l)))
            .or_default()
            .push(i);
    }
    let mut found: Vec<(usize, Vec<usize>)> = groups
        .into_values()
        .filter(|v| v.len() > 1)
        .map(|v| {
            let lines = &doc.tracks[ti].lines;
            let score = |i: usize| {
                let l = &lines[i];
                let source = l.format_attrs.get("ass.event").map(String::as_str) == Some("Comment");
                let k = l.format_attrs.get("ass.markup").map_or(0, |m| k_count(m));
                (source, k)
            };
            // 分數最高的；同分取先出現的
            let mut keep = v[0];
            for &i in &v[1..] {
                if score(i) > score(keep) {
                    keep = i;
                }
            }
            let copies = v.into_iter().filter(|&i| i != keep).collect();
            (keep, copies)
        })
        .collect();
    found.sort_by_key(|x| x.0);
    for (keep, copies) in found {
        let kept_id = doc.tracks[ti].lines[keep].id;
        let mut ids = Vec::new();
        for i in copies {
            let l = &mut doc.tracks[ti].lines[i];
            ids.push(l.id);
            l.kind = LineKind::Passthrough;
            l.start = None;
            l.end = None;
            l.words.clear();
            l.singers.clear();
            l.singer_prefix = None;
            l.marks = Marks::default();
            l.pair = None;
            l.reading_timing = ReadingTiming::Shared;
            l.reading_end = None;
            l.reading_unaligned = None;
            l.seg_manual = false;
            l.trailing_ws = None;
        }
        // 配對到那幾層的別軌的行，改配到留下的那一行
        let to: BTreeMap<Id, Option<Id>> = ids.iter().map(|&id| (id, Some(kept_id))).collect();
        super::apply::repair_pairs(doc, &to, &BTreeSet::new());
        out.diagnostics.push(
            Diagnostic::new(
                Severity::Info,
                "recognize.layer_copy",
                "effect layers of the same line were kept as passthrough lines",
            )
            .arg("count", i64::try_from(ids.len()).unwrap_or(i64::MAX))
            .at(Location {
                track: Some(track_id),
                line: Some(kept_id),
                ..Location::default()
            }),
        );
        out.items.push(Item::LayerCopy {
            line: kept_id,
            copies: ids,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::k_count;

    #[test]
    fn counts_karaoke_tags() {
        assert_eq!(k_count("{\\k20}a{\\kf30}b{\\K10\\ko5}c"), 4);
        assert_eq!(k_count("{\\kt10}a"), 0);
        assert_eq!(k_count("\\k20 outside"), 0);
    }
}
