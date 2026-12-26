//! 哪些行要推（design/auto-reading §2.1、§2.4；PV-456）。
//!
//! 範圍：主軌與同時歌詞軌的歌詞行（原樣行、資訊行、結尾標記不算）。「已經有讀音」以行判斷，定義沿用
//! authoring-conventions §6.5「已經有假名行」：任何單位有讀音（含只存時間的讀音）、有對不齊的整行假名、
//! 有 `reading_raw`、或假名行時間模式是獨立。

use crate::chars::{self, Class, Letter, TextClass};
use crate::ir::{Document, Line, LineKind, ReadingTiming, Track, TrackRole};

/// 這首的「漢字當作」（音檔的紀錄 `records/audio.json` 的 `cjk`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cjk {
    #[default]
    Auto,
    Ja,
    /// 繁中或簡中。
    Zh,
}

impl Cjk {
    /// 紀錄裡的值（`auto`、`ja`、`zh-Hant`、`zh-Hans`）；看不懂的當 `auto`。
    #[must_use]
    pub fn parse(s: &str) -> Cjk {
        match s {
            "ja" => Cjk::Ja,
            "zh-Hant" | "zh-Hans" => Cjk::Zh,
            _ => Cjk::Auto,
        }
    }
}

/// 一行在文件裡的位置（軌、行）。
pub type At = (usize, usize);

/// 範圍裡的行分成兩堆。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scan {
    /// 要推的行（有漢字、還沒有讀音）。
    pub todo: Vec<At>,
    /// 已經有讀音、整行跳過的行（有漢字的；預覽的「跳過」區）。
    pub skipped: Vec<At>,
}

fn is_han(c: char) -> bool {
    matches!(chars::class_of(c), Some(Class::Letter(Letter::Han)))
}

/// 這行在範圍裡。
#[must_use]
pub fn in_scope(track: &Track, line: &Line) -> bool {
    matches!(track.role, TrackRole::Main | TrackRole::Simultaneous)
        && line.kind == LineKind::Lyric
        && !line.marks.info
        && !line.marks.end
}

/// 這行已經有讀音（§2.1）。
#[must_use]
pub fn has_reading(line: &Line) -> bool {
    line.words.iter().any(|w| !w.readings.is_empty())
        || line.reading_unaligned.is_some()
        || line.format_attrs.contains_key("reading_raw")
        || line.reading_timing == ReadingTiming::Independent
}

/// 這行有漢字。
#[must_use]
pub fn has_kanji(line: &Line) -> bool {
    line.words.iter().any(|w| w.text.chars().any(is_han))
}

/// 掃範圍：`only` 是選取的行（None＝整首）。
#[must_use]
pub fn scan(doc: &Document, only: Option<&[At]>) -> Scan {
    let mut s = Scan::default();
    for (ti, t) in doc.tracks.iter().enumerate() {
        for (li, l) in t.lines.iter().enumerate() {
            if only.is_some_and(|o| !o.contains(&(ti, li))) || !in_scope(t, l) || !has_kanji(l) {
                continue;
            }
            if has_reading(l) {
                s.skipped.push((ti, li));
            } else {
                s.todo.push((ti, li));
            }
        }
    }
    s
}

/// 是不是日文（PV-456）：主軌的語言欄 → 這首的「漢字當作」→ 範圍裡有字的行過半是日文（authoring-conventions §6.3 的文字類別）。
#[must_use]
pub fn is_japanese(doc: &Document, cjk: Cjk) -> bool {
    if let Some(lang) = doc
        .tracks
        .iter()
        .find(|t| t.role == TrackRole::Main)
        .and_then(|t| t.lang.as_deref())
        .filter(|l| !l.trim().is_empty())
    {
        let l = lang.trim().to_ascii_lowercase();
        return l == "ja" || l.starts_with("ja-");
    }
    match cjk {
        Cjk::Ja => return true,
        Cjk::Zh => return false,
        Cjk::Auto => {}
    }
    let (mut ja, mut counted) = (0usize, 0usize);
    for t in &doc.tracks {
        for l in t.lines.iter().filter(|l| in_scope(t, l)) {
            let text: String = l.words.iter().map(|w| w.text.as_str()).collect();
            let (class, digits_only) = chars::text_class(&text);
            if class == TextClass::Neutral || digits_only {
                continue;
            }
            counted += 1;
            if class == TextClass::Ja {
                ja += 1;
            }
        }
    }
    ja * 2 > counted
}

/// 提示列的 N（§2.4）：是日文時，要推的行數；不是日文＝0（不出提示列）。
#[must_use]
pub fn prompt_count(doc: &Document, cjk: Cjk) -> usize {
    if is_japanese(doc, cjk) {
        scan(doc, None).todo.len()
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{Id, Reading, Word};

    fn id(n: u32) -> Id {
        Id::new(n).unwrap_or_else(|| unreachable!())
    }

    fn line(n: u32, text: &str) -> Line {
        let mut l = Line::new(id(n));
        l.words.push(Word::new(id(n * 100), text));
        l
    }

    fn doc(role: TrackRole, lines: Vec<Line>) -> Document {
        let mut d = Document::new_empty();
        let mut t = Track::new(id(1), role);
        t.lines = lines;
        d.tracks = vec![t];
        d
    }

    #[test]
    fn scan_splits_todo_and_skipped() {
        let mut with_reading = line(3, "空が青い");
        with_reading.words[0].readings.push(Reading {
            text: "そら".into(),
            base: None,
            span: 1,
            segments: Vec::new(),
        });
        let mut independent = line(4, "海を見る");
        independent.reading_timing = ReadingTiming::Independent;
        let mut info = line(5, "作詞作曲");
        info.marks.info = true;
        let d = doc(
            TrackRole::Main,
            vec![
                line(1, "星が光る"),
                line(2, "ありがとう"),
                with_reading,
                independent,
                info,
            ],
        );
        let s = scan(&d, None);
        assert_eq!(s.todo, vec![(0, 0)]);
        assert_eq!(s.skipped, vec![(0, 2), (0, 3)]);
        // 只看選取的行
        let s = scan(&d, Some(&[(0, 1), (0, 2)]));
        assert!(s.todo.is_empty());
        assert_eq!(s.skipped, vec![(0, 2)]);
        // 翻譯軌不算
        assert_eq!(
            scan(
                &doc(TrackRole::Translation, vec![line(1, "星が光る")]),
                None
            ),
            Scan::default()
        );
    }

    #[test]
    fn japanese_or_not() {
        let ja = doc(
            TrackRole::Main,
            vec![line(1, "星が光る"), line(2, "海を見る"), line(3, "夜空")],
        );
        assert!(is_japanese(&ja, Cjk::Auto));
        assert_eq!(prompt_count(&ja, Cjk::Auto), 3);
        let zh = doc(
            TrackRole::Main,
            vec![line(1, "星星在發光"), line(2, "看見大海"), line(3, "夜空")],
        );
        assert!(!is_japanese(&zh, Cjk::Auto));
        assert_eq!(prompt_count(&zh, Cjk::Auto), 0);
        // 紀錄說這首的漢字當日文
        assert!(is_japanese(&zh, Cjk::Ja));
        // 軌的語言欄優先
        let mut tagged = zh.clone();
        tagged.tracks[0].lang = Some("ja-JP".into());
        assert!(is_japanese(&tagged, Cjk::Zh));
        tagged.tracks[0].lang = Some("zh-Hant".into());
        assert!(!is_japanese(&tagged, Cjk::Ja));
    }
}
