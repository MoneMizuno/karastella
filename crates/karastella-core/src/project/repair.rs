//! 專案檔的結構修補（ir-reference §6.1 的表）：違反結構規則的地方照表丟掉或改正，其他照用、照樣可以編輯。
//!
//! 開檔與存檔都經過這裡。編輯的程式本來就不該做出這種文件；這一層讓漏掉的情形、別的程式或手動改過的檔
//! 不會整份變成只能檢視。修過之後仍然不合規的（表以外的值），由呼叫端照舊唯讀開啟。

use std::collections::BTreeSet;

use crate::diag::Diagnostic;
use crate::ir::{
    Document, Id, Line, LineKind, Marks, Reading, ReadingTiming, Segment, Track, TrackRole,
};
use crate::validate::check_structure;

/// 照表修補；回修補之前找到的違規（沒有時文件不動）。
pub(super) fn repair(doc: &mut Document) -> Vec<Diagnostic> {
    let found = check_structure(doc);
    if found.is_empty() {
        return found;
    }
    main_track(doc);
    ids(doc);
    for t in &mut doc.tracks {
        if t.role != TrackRole::Romanization {
            t.scheme = None;
        }
        for l in &mut t.lines {
            line_fields(l);
            readings(l);
        }
    }
    refs(doc);
    found
}

/// 主軌恰好一條：沒有時補一條空的，多條時第二條起改成同時歌詞軌。
fn main_track(doc: &mut Document) {
    let mut seen = false;
    for t in &mut doc.tracks {
        if t.role == TrackRole::Main {
            if seen {
                t.role = TrackRole::Simultaneous;
            }
            seen = true;
        }
    }
    if !seen {
        // 識別碼下面一起重新發號
        doc.tracks.insert(
            0,
            Track {
                id: doc.next_id,
                role: TrackRole::Main,
                name: None,
                lang: None,
                scheme: None,
                default_part: None,
                lines: Vec::new(),
            },
        );
    }
}

/// 識別碼不重複（後出現的重新發號），`next_id` 大於所有的。
fn ids(doc: &mut Document) {
    let mut max = doc.next_id.get() - 1;
    for s in &doc.singers {
        max = max.max(s.id.get());
    }
    for t in &doc.tracks {
        max = max.max(t.id.get());
        for l in &t.lines {
            max = max.max(l.id.get());
            for w in &l.words {
                max = max.max(w.id.get());
            }
        }
    }
    let mut next = max.saturating_add(1);
    let mut seen: BTreeSet<Id> = BTreeSet::new();
    let mut unique = |id: &mut Id| {
        if !seen.insert(*id)
            && let Some(fresh) = Id::new(next)
        {
            *id = fresh;
            seen.insert(fresh);
            next = next.saturating_add(1);
        }
    };
    for s in &mut doc.singers {
        unique(&mut s.id);
    }
    for t in &mut doc.tracks {
        unique(&mut t.id);
        for l in &mut t.lines {
            unique(&mut l.id);
            for w in &mut l.words {
                unique(&mut w.id);
            }
        }
    }
    if let Some(id) = Id::new(next) {
        doc.next_id = id;
    }
}

/// 行的欄位：原樣行只留 id、kind、raw、format_attrs；假名行的行尾與對不齊的整行假名只在時間獨立的行上。
fn line_fields(l: &mut Line) {
    if l.kind == LineKind::Passthrough {
        // 沒有原文時用它的文字，都沒有就是空行
        if l.raw.is_none() {
            l.raw = Some(l.words.iter().map(|w| w.text.as_str()).collect());
        }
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
        return;
    }
    if let Some(lr) = &mut l.reading_unaligned {
        lr.segments = usable(std::mem::take(&mut lr.segments), &lr.text);
    }
    l.reading_unaligned.take_if(|lr| lr.text.is_empty());
    if l.reading_unaligned.is_some() {
        l.reading_timing = ReadingTiming::Independent;
    }
    if l.reading_timing != ReadingTiming::Independent {
        l.reading_end = None;
    }
}

/// 相接不等於 `text` 的分段整組不要（文字留著）；空的段拿掉。
fn usable(mut segments: Vec<Segment>, text: &str) -> Vec<Segment> {
    segments.retain(|s| !s.text.is_empty());
    let joined: String = segments.iter().map(|s| s.text.as_str()).collect();
    if joined == text { segments } else { Vec::new() }
}

/// 一行的讀音：範圍超出的丟掉、跨行的縮到行內、重疊的留前面的；時間共用的行上第一段不存開始。
fn readings(l: &mut Line) {
    l.words.retain(|w| !w.text.is_empty());
    let lens: Vec<u32> = l
        .words
        .iter()
        .map(|w| u32::try_from(w.text.chars().count()).unwrap_or(u32::MAX))
        .collect();
    let shared = l.reading_timing == ReadingTiming::Shared;
    // 被前面跨單位的讀音蓋到第幾個單位為止
    let mut covered = 0usize;
    for (wi, w) in l.words.iter_mut().enumerate() {
        let mut kept: Vec<(u32, u32, Reading)> = Vec::new();
        for mut r in std::mem::take(&mut w.readings) {
            if r.text.is_empty() || wi < covered {
                continue;
            }
            r.segments = usable(r.segments, &r.text);
            let want = usize::try_from(r.span.max(1)).unwrap_or(usize::MAX);
            let span = want.min(lens.len() - wi);
            let last = lens[wi + span - 1];
            if span != want
                && let Some(b) = &mut r.base
            {
                b.to = last;
            }
            r.span = u32::try_from(span).unwrap_or(1);
            let range = match r.base {
                None => (0, lens[wi]),
                Some(b) if span == 1 && b.from < b.to && b.to <= last => (b.from, b.to),
                Some(b) if span > 1 && b.from < lens[wi] && b.to >= 1 && b.to <= last => {
                    (b.from, lens[wi])
                }
                Some(_) => continue,
            };
            if kept.iter().any(|(a, b, _)| range.0 < *b && *a < range.1) {
                continue;
            }
            if shared
                && r.base.is_none_or(|b| b.from == 0)
                && let Some(first) = r.segments.first_mut()
            {
                first.start = None;
            }
            kept.push((range.0, range.1, r));
        }
        kept.sort_by_key(|(from, _, _)| *from);
        for (_, _, r) in &kept {
            covered = covered.max(wi + usize::try_from(r.span).unwrap_or(1));
        }
        w.readings = kept.into_iter().map(|(_, _, r)| r).collect();
    }
}

/// 配對、演唱者與標籤的錨點：指不到的丟掉；同一條軌上重複配到同一行的，留前面的。
fn refs(doc: &mut Document) {
    let main: BTreeSet<Id> = doc
        .tracks
        .iter()
        .filter(|t| t.role == TrackRole::Main)
        .flat_map(|t| &t.lines)
        .filter(|l| l.kind == LineKind::Lyric)
        .map(|l| l.id)
        .collect();
    let singers: BTreeSet<Id> = doc.singers.iter().map(|s| s.id).collect();
    for t in &mut doc.tracks {
        let mut paired: BTreeSet<Id> = BTreeSet::new();
        for l in &mut t.lines {
            if let Some(p) = l.pair
                && (t.role == TrackRole::Main || !main.contains(&p) || !paired.insert(p))
            {
                l.pair = None;
            }
            let mut seen: BTreeSet<Id> = BTreeSet::new();
            l.singers.retain(|s| singers.contains(s) && seen.insert(*s));
        }
    }
    super::settle_tags(doc);
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::formats::FormatId;
    use crate::formats::read::ReadOptions;
    use crate::ir::{Base, LineReading, Ms};

    fn doc() -> Document {
        let mut r = crate::formats::read_as(
            FormatId::A2,
"[ti:x]\n[00:01.00]<00:01.00>海<00:01.50>を<00:02.00>見る<00:03.00>\n[00:01.00]看見大海\n[00:04.00]山に登る\n[00:04.00]攀登高山\n[00:07.00]空が青い\n[00:07.00]天空很藍\n@Ruby1=海,うみ\n".as_bytes(),
            &ReadOptions::default(),
        )
        .unwrap()
        .unwrap();
        crate::recognize::run(
            &mut r.document,
            &r.origins,
            &crate::recognize::Options {
                split: true,
                ..crate::recognize::Options::default()
            },
        );
        r.document
    }

    fn fixed(mut d: Document) -> (Document, Vec<Diagnostic>) {
        let found = repair(&mut d);
        assert_eq!(check_structure(&d), Vec::new(), "{found:?}");
        (d, found)
    }

    #[test]
    fn a_sound_document_is_left_alone() {
        let d = doc();
        let (after, found) = fixed(d.clone());
        assert!(found.is_empty());
        assert_eq!(after, d);
    }

    /// 編輯漏掉時會遇到的幾種：貼上的原樣行沒有原文、配對指到不見的行、對不齊的整行假名在時間共用的行上。
    #[test]
    fn what_editing_could_leave_behind_is_repaired() {
        let mut d = doc();
        let gone = Id::new(90_000).unwrap();
        let t = d
            .tracks
            .iter()
            .position(|t| t.role != TrackRole::Main)
            .unwrap();
        d.tracks[t].lines[0].pair = Some(gone);
        d.tracks[0].lines[0].reading_unaligned = Some(LineReading {
            text: "うみをみる".into(),
            segments: Vec::new(),
        });
        let extra = &mut d.tracks[0].lines[2];
        extra.kind = LineKind::Passthrough;
        extra.raw = None;
        let (after, found) = fixed(d);
        assert_eq!(after.tracks[t].lines[0].pair, None);
        assert_eq!(
            after.tracks[0].lines[0].reading_timing,
            ReadingTiming::Independent
        );
        assert_eq!(after.tracks[0].lines[2].raw.as_deref(), Some("空が青い"));
        // 每一則都說得出是哪一種
        for d in &found {
            assert!(
                d.args
                    .keys()
                    .any(|k| ["ref", "field"].contains(&k.as_str())),
                "{d:?}"
            );
        }
    }

    /// 亂改文件的結構：修補之後都合規、不當掉；歌詞的字只會因為整個單位是空的才少。
    #[test]
    fn scrambled_documents_become_sound() {
        let mut seed = 0x2545_F491_4F6C_DD1D_u64;
        let mut next = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            usize::try_from(seed % (n.max(1) as u64)).unwrap()
        };
        let sound = doc();
        assert!(sound.tracks.len() > 1);
        for _ in 0..2000 {
            let mut d = sound.clone();
            for _ in 0..=next(6) {
                let id = Id::new(u32::try_from(next(40) + 1).unwrap()).unwrap();
                let ti = next(d.tracks.len());
                let li = next(d.tracks[ti].lines.len());
                match next(12) {
                    0 => {
                        d.tracks[ti].role = [
                            TrackRole::Main,
                            TrackRole::Translation,
                            TrackRole::Simultaneous,
                        ][next(3)]
                    }
                    1 => d.tracks[ti].scheme = Some("hepburn".into()),
                    2 => d.next_id = id,
                    3 => d.tracks[ti].id = id,
                    4 => {
                        if let Some(tag) = d.meta.tags.first_mut() {
                            tag.after_line = Some(id);
                        }
                    }
                    5 => {
                        d.tracks.remove(ti);
                        if d.tracks.is_empty() {
                            d = sound.clone();
                        }
                    }
                    k => {
                        let Some(l) = d.tracks[ti].lines.get_mut(li) else {
                            continue;
                        };
                        match k {
                            6 => l.pair = Some(id),
                            7 => l.kind = LineKind::Passthrough,
                            8 => l.singers = vec![id, id],
                            9 => l.reading_end = Some(Ms::try_from(5000_i64).unwrap()),
                            10 => l.id = id,
                            _ => {
                                let n = l.words.len();
                                let Some(w) = l.words.get_mut(next(n)) else {
                                    continue;
                                };
                                let seg = |t: &str, s: Option<i64>| Segment {
                                    text: t.into(),
                                    start: s.map(|s| Ms::try_from(s).unwrap()),
                                };
                                w.readings.push(Reading {
                                    text: ["うみ", "", "み"][next(3)].into(),
                                    base: (next(2) == 0).then(|| Base {
                                        from: u32::try_from(next(3)).unwrap(),
                                        to: u32::try_from(next(4)).unwrap(),
                                    }),
                                    span: u32::try_from(next(5)).unwrap(),
                                    segments: [
                                        vec![],
                                        vec![seg("う", Some(1000)), seg("み", Some(1200))],
                                        vec![seg("", None)],
                                    ][next(3)]
                                    .clone(),
                                });
                            }
                        }
                    }
                }
            }
            fixed(d);
        }
    }
}
