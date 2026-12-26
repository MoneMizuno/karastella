//! 寫出非主軌的行與假名行時各格式共用的部分（lrc-family §7.1、§7.4、§7.5；formats/README §10.3）：
//! 選定要輸出的軌、配對到主軌行的羅馬字與翻譯行、假名行的文字。

use std::collections::BTreeMap;

use crate::formats::write::{TrackSelect, TranslationOutput, WriteOptions};
use crate::ir::{Document, Id, Line, LineKind, TrackRole};

/// 選定要輸出的翻譯、羅馬字軌（README §8.2）：羅馬字在前、翻譯在後，各照軌的順序（lrc-family §7.1 第 2 點之 4）。
/// 預設：讀入時辨識出行內的翻譯（`recognize.translation`）就全部輸出，否則第一條翻譯軌與所有羅馬字軌；
/// 指定了一條翻譯軌（`TrackSelect::One`）就是那一條與所有羅馬字軌。
pub(crate) fn selected_tracks(doc: &Document, opts: &WriteOptions) -> Vec<usize> {
    if opts.translation == TranslationOutput::None {
        return Vec::new();
    }
    let tracks = &doc.tracks;
    let one = match opts.tracks {
        TrackSelect::One(id) => tracks
            .iter()
            .position(|t| t.id == id && t.role == TrackRole::Translation),
        _ => None,
    };
    let all = opts.tracks == TrackSelect::All
        || doc
            .source
            .as_ref()
            .and_then(|s| s.options.get("recognize.translation"))
            .is_some_and(|v| v == "inline");
    let mut out: Vec<usize> = (0..tracks.len())
        .filter(|&i| tracks[i].role == TrackRole::Romanization)
        .collect();
    let tr = (0..tracks.len()).filter(|&i| tracks[i].role == TrackRole::Translation);
    if let Some(i) = one {
        out.push(i);
    } else if all {
        out.extend(tr);
    } else {
        out.extend(tr.take(1));
    }
    out
}

/// 另存檔建議的檔名後綴（lrc-family §7.5「另存」；字幕格式同樣的規則）：軌的語言碼；沒有語言時
/// `tr1`、`tr2`…（照軌的順序）；同名的第二條起加序號（例：`zh-Hant.2`）。`picks` 照軌的順序。
pub(crate) fn separate_suffixes(doc: &Document, picks: &[usize]) -> Vec<String> {
    let mut sorted = picks.to_vec();
    sorted.sort_unstable();
    let mut names: Vec<String> = Vec::new();
    let mut unnamed = 0usize;
    let mut by_track = BTreeMap::new();
    for ti in sorted {
        let base = match &doc.tracks[ti].lang {
            Some(l) => l.clone(),
            None => {
                unnamed += 1;
                format!("tr{unnamed}")
            }
        };
        let n = names.iter().filter(|x| **x == base).count();
        names.push(base.clone());
        by_track.insert(
            ti,
            if n == 0 {
                base
            } else {
                format!("{base}.{}", n + 1)
            },
        );
    }
    picks.iter().map(|ti| by_track[ti].clone()).collect()
}

/// 主軌行的識別碼 → 配對到它的（軌的位置, 行的位置）。
pub(crate) type Paired = BTreeMap<Id, Vec<(usize, usize)>>;

/// 配對到主軌各行的羅馬字、翻譯行（行內輸出時；選定的軌照 `selected_tracks` 的順序）：
/// 主軌行的識別碼 → （軌的位置, 行的位置）。配不到主軌歌詞行的行另外回傳。
pub(crate) fn paired(doc: &Document, opts: &WriteOptions) -> (Paired, Vec<(usize, usize)>) {
    let mut map: BTreeMap<Id, Vec<(usize, usize)>> = BTreeMap::new();
    let mut lonely = Vec::new();
    if opts.translation != TranslationOutput::Inline {
        return (map, lonely);
    }
    let main_lyrics: std::collections::BTreeSet<Id> = doc
        .tracks
        .iter()
        .filter(|t| t.role == TrackRole::Main)
        .flat_map(|t| t.lines.iter())
        .filter(|l| l.kind == LineKind::Lyric)
        .map(|l| l.id)
        .collect();
    for ti in selected_tracks(doc, opts) {
        for (li, x) in doc.tracks[ti].lines.iter().enumerate() {
            if x.kind != LineKind::Lyric {
                continue;
            }
            match x.pair.filter(|p| main_lyrics.contains(p)) {
                Some(p) => map.entry(p).or_default().push((ti, li)),
                None => lonely.push((ti, li)),
            }
        }
    }
    (map, lonely)
}

/// 這一行的文字從讀入之後沒有改過：`plain` 是它原文（raw）去掉標記的文字，同一個 cue 或事件有好幾行時 L 在最前面。
/// 改過時原本的假名行（`reading_raw`）不能照寫——指紋只看讀音，看不出原文改了字。
pub(crate) fn text_unchanged(l: &Line, prefix: Option<&str>, plain: &str) -> bool {
    let text: String = l.words.iter().map(|w| w.text.as_str()).collect();
    plain
        .strip_prefix(prefix.unwrap_or(""))
        .and_then(|x| x.strip_prefix(text.as_str()))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('\n'))
}

/// 假名行的文字（ir-reference §4.7「假名行的組成」；只有文字，不算時間）：有讀音的範圍寫讀音，
/// 其他字寫原文；對不齊的整行假名照它的文字。
pub(crate) fn kana_text(l: &Line) -> String {
    if let Some(lr) = &l.reading_unaligned {
        return lr.text.clone();
    }
    let mut out = String::new();
    let mut skip_until = 0usize;
    for (wi, word) in l.words.iter().enumerate() {
        if wi < skip_until {
            continue;
        }
        let chars: Vec<char> = word.text.chars().collect();
        let mut cursor = 0usize;
        let mut rs: Vec<&crate::ir::Reading> = word.readings.iter().collect();
        rs.sort_by_key(|r| r.base.map_or(0, |b| b.from));
        let mut spanned = false;
        for r in rs {
            let from = r.base.map_or(0, |b| b.from as usize).min(chars.len());
            out.extend(chars[cursor.min(from)..from].iter());
            out.push_str(&r.text);
            let span = usize::try_from(r.span.max(1)).unwrap_or(1);
            if span > 1 {
                skip_until = wi + span;
                let last_word = &l.words[(wi + span - 1).min(l.words.len() - 1)];
                let lc: Vec<char> = last_word.text.chars().collect();
                let to = r.base.map_or(lc.len(), |b| b.to as usize).min(lc.len());
                out.extend(lc[to..].iter());
                spanned = true;
                break;
            }
            cursor = r
                .base
                .map_or(chars.len(), |b| b.to as usize)
                .min(chars.len());
        }
        if !spanned && cursor < chars.len() {
            out.extend(chars[cursor..].iter());
        }
    }
    out
}

/// 主歌詞與同時歌詞整份都沒有讀音（只存時間的也算有），也沒有原本的假名行。
pub(crate) fn no_readings(doc: &Document) -> bool {
    doc.tracks
        .iter()
        .filter(|t| matches!(t.role, TrackRole::Main | TrackRole::Simultaneous))
        .flat_map(|t| t.lines.iter())
        .all(|l| {
            l.reading_unaligned.is_none()
                && l.reading_timing != crate::ir::ReadingTiming::Independent
                && !l.format_attrs.contains_key("reading_raw")
                && l.words.iter().all(|w| w.readings.is_empty())
        })
}

/// 這一行有沒有自己的讀音時間（只存時間的讀音、independent、對不齊的整行假名）。
pub(crate) fn kana_own_times(l: &Line) -> bool {
    l.reading_timing == crate::ir::ReadingTiming::Independent
        || l.reading_unaligned.is_some()
        || l.words.iter().enumerate().any(|(wi, w)| {
            w.readings
                .iter()
                .any(|r| crate::formats::lrc_write::time_only(l, wi, r))
        })
}

/// 假名行的文字與掃光點（ir-reference §5.2「讀音段」）：shared 是單位的有效開始與存了開始的讀音段，
/// independent 是讀音段的開始；對不齊的整行假名是它的段。位置是假名文字裡的純量值索引，時間是標籤座標。
pub(crate) fn kana_marks(l: &Line) -> (String, Vec<(usize, crate::ir::Ms)>) {
    let independent = l.reading_timing == crate::ir::ReadingTiming::Independent;
    let mut text = String::new();
    let mut marks = Vec::new();
    if let Some(lr) = &l.reading_unaligned {
        let mut p = 0usize;
        for s in &lr.segments {
            if let Some(v) = s.start {
                marks.push((p, v));
            }
            p += s.text.chars().count();
        }
        return (lr.text.clone(), marks);
    }
    let mut pos = 0usize;
    let mut skip_until = 0usize;
    for (wi, word) in l.words.iter().enumerate() {
        if wi < skip_until {
            continue;
        }
        let chars: Vec<char> = word.text.chars().collect();
        if !independent && let Some(v) = word.start.or(if wi == 0 { l.start } else { None }) {
            marks.push((pos, v));
        }
        let mut cursor = 0usize;
        let mut rs: Vec<&crate::ir::Reading> = word.readings.iter().collect();
        rs.sort_by_key(|r| r.base.map_or(0, |b| b.from));
        let mut spanned = false;
        for r in rs {
            let from = r.base.map_or(0, |b| b.from as usize).min(chars.len());
            let before: String = chars[cursor.min(from)..from].iter().collect();
            pos += before.chars().count();
            text.push_str(&before);
            if r.segments.is_empty() {
                pos += r.text.chars().count();
                text.push_str(&r.text);
            } else {
                for (k, s) in r.segments.iter().enumerate() {
                    if let Some(v) = s.start
                        && (independent || k > 0 || from > 0)
                    {
                        marks.push((pos, v));
                    }
                    pos += s.text.chars().count();
                    text.push_str(&s.text);
                }
            }
            let span = usize::try_from(r.span.max(1)).unwrap_or(1);
            if span > 1 {
                skip_until = wi + span;
                let last_word = &l.words[(wi + span - 1).min(l.words.len() - 1)];
                let lc: Vec<char> = last_word.text.chars().collect();
                let to = r.base.map_or(lc.len(), |b| b.to as usize).min(lc.len());
                let rest: String = lc[to..].iter().collect();
                pos += rest.chars().count();
                text.push_str(&rest);
                spanned = true;
                break;
            }
            cursor = r
                .base
                .map_or(chars.len(), |b| b.to as usize)
                .min(chars.len());
        }
        if !spanned && cursor < chars.len() {
            let rest: String = chars[cursor..].iter().collect();
            pos += rest.chars().count();
            text.push_str(&rest);
        }
    }
    // 同一個位置只留最後一個
    marks.dedup_by(|b, a| {
        a.0 == b.0 && {
            a.1 = b.1;
            true
        }
    });
    (text, marks)
}

/// 各自一個 cue 的假名行（README §10.3）：照掃光點切成單位的一行（前綴放在第一個單位前面，`<v>`、Name
/// 只有一位演唱者時跟著 L）。行頭是 L 的，結束是 L 的行尾（independent 的行用 reading_end）。
pub(crate) fn kana_line(l: &Line, prefix: Option<&str>) -> Line {
    let (text, marks) = kana_marks(l);
    let chars: Vec<char> = text.chars().collect();
    let mut cuts: Vec<(usize, Option<crate::ir::Ms>)> = vec![(0, None)];
    for &(p, v) in &marks {
        if p == 0 {
            cuts[0].1 = Some(v);
        } else if p < chars.len() {
            cuts.push((p, Some(v)));
        }
    }
    let mut words = Vec::new();
    for (k, &(a, v)) in cuts.iter().enumerate() {
        let b = cuts.get(k + 1).map_or(chars.len(), |c| c.0);
        let mut t: String = chars[a..b].iter().collect();
        if k == 0
            && let Some(p) = prefix
        {
            t = format!("{p}{t}");
        }
        if t.is_empty() {
            continue;
        }
        words.push(crate::ir::Word {
            id: l.id,
            text: t,
            start: v,
            end: None,
            readings: Vec::new(),
            part: None,
            emphasis: false,
            format_attrs: crate::ir::Attrs::new(),
        });
    }
    let independent =
        l.reading_timing == crate::ir::ReadingTiming::Independent || l.reading_unaligned.is_some();
    Line {
        words,
        end: if independent {
            l.reading_end.or(l.end)
        } else {
            l.end
        },
        singers: if l.singers.len() == 1 {
            l.singers.clone()
        } else {
            Vec::new()
        },
        singer_prefix: None,
        reading_timing: crate::ir::ReadingTiming::Shared,
        reading_end: None,
        reading_unaligned: None,
        raw: None,
        format_attrs: crate::ir::Attrs::new(),
        ..l.clone()
    }
}

/// 假名行的演唱者前綴（lrc-family §7.4）：這一行的演唱者都有讀音時寫讀音（用「・」接、最後接「：」），否則和 L 相同。
pub(crate) fn kana_prefix(doc: &Document, l: &Line, written: &str) -> String {
    let readings: Option<Vec<&str>> = l
        .singers
        .iter()
        .map(|id| {
            doc.singers
                .iter()
                .find(|s| s.id == *id)
                .and_then(|s| s.reading.as_deref())
        })
        .collect();
    match readings {
        Some(v) if !v.is_empty() => format!("{}：", v.join("・")),
        _ => written.to_string(),
    }
}

/// 一行中間的時間：第二個單位起、第一個有開始的單位。翻譯、羅馬字行寫不出自己的時間時，會失去的位置記到它
/// （匯出前只問中間的時間不見的，dialogs §3.1）；只有行頭、行尾的回 `None`。
pub(crate) fn inner_time(x: &Line) -> Option<usize> {
    (1..x.words.len()).find(|&i| x.words[i].start.is_some())
}

/// 這一行有自己的時間（行頭、行尾、單位的開始或明寫結束）。
pub(crate) fn has_own_time(l: &Line) -> bool {
    l.start.is_some()
        || l.end.is_some()
        || l.words.iter().any(|w| w.start.is_some() || w.end.is_some())
}

/// independent 的行寫成ルビ的等效條件（webvtt §6.3 第 4 點、ass §7.5；lrc-family §7.4）：每個有開始的單位都有從第一個字開始、
/// 第一段開始和單位開始同值的讀音（含只存時間的讀音），而且 reading_end 和行尾同值（或沒有）。
pub(crate) fn independent_equiv(l: &Line) -> bool {
    if l.reading_end.is_some() && l.reading_end != l.end {
        return false;
    }
    l.words.iter().enumerate().all(|(wi, w)| {
        let Some(us) = w.start.or(if wi == 0 { l.start } else { None }) else {
            return true;
        };
        w.readings.iter().any(|r| {
            r.base.is_none_or(|b| b.from == 0)
                && r.segments.first().is_some_and(|x| x.start == Some(us))
        })
    })
}
