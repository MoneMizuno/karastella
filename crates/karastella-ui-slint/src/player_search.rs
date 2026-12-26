//! 選歌的搜尋：比對的規則（design/player §5.10）。
//!
//! 只有不受畫面影響的那一層：字串怎麼折疊、一首歌對到哪個欄位、歌詞對到哪一句、結果怎麼排。
//! 搜尋框與結果的畫面在 `player_find.rs` 與 `ui/player.slint`。
//!
//! - 折疊：全形半形視為相同（再 NFC，半形濁點才合得起來）、大小寫折疊、片假名換平假名（核心 `unicode`、`chars` 同一套）。
//! - 查詢用空白切成幾個詞，每個詞都要對到（可以對到不同欄位）；空的查詢不算搜尋。

use karastella_core::{chars, unicode};
use unicode_normalization::UnicodeNormalization;

/// 對到的欄位（排序用：曲名先，歌詞最後）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Field {
    Title,
    Artist,
    Album,
    Lyrics,
}

/// 折疊成比對用的寫法。
#[must_use]
pub(crate) fn fold(s: &str) -> String {
    let w: String = s
        .chars()
        .map(unicode::width_fold)
        .collect::<String>()
        .nfc()
        .collect();
    unicode::case_fold(&w)
        .chars()
        .map(chars::to_hiragana)
        .collect()
}

/// 查詢：折疊後用空白切成的詞（全形空白也算，折疊時已換成半形）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Query {
    terms: Vec<String>,
}

impl Query {
    /// 空的（只有空白）回 None：不算搜尋，畫面回到原本那一層。
    #[must_use]
    pub(crate) fn new(text: &str) -> Option<Self> {
        let terms: Vec<String> = fold(text).split_whitespace().map(str::to_owned).collect();
        (!terms.is_empty()).then_some(Self { terms })
    }

    /// 一首歌的曲名、演出者、專輯：每個詞都對到某個欄位才算；回最前面那個對到的欄位（排序用）。
    #[must_use]
    pub(crate) fn meta_hit(&self, title: &str, artist: &str, album: &str) -> Option<Field> {
        let fields = [
            (Field::Title, fold(title)),
            (Field::Artist, fold(artist)),
            (Field::Album, fold(album)),
        ];
        let mut best: Option<Field> = None;
        for t in &self.terms {
            let f = fields.iter().find(|(_, v)| v.contains(t.as_str()))?.0;
            best = Some(best.map_or(f, |b| b.min(f)));
        }
        best
    }

    /// 歌詞內文：第一個把所有詞都包含的句子（原文，頭尾空白去掉）；沒有回 None。
    #[must_use]
    pub(crate) fn lyric_hit<'a, I>(&self, lines: I) -> Option<String>
    where
        I: IntoIterator<Item = &'a str>,
    {
        lines.into_iter().find_map(|l| {
            let f = fold(l);
            self.terms
                .iter()
                .all(|t| f.contains(t.as_str()))
                .then(|| l.trim().to_owned())
        })
    }
}

/// 歌詞檔的一行去掉時間標籤（`[…]`、`<…>`）與頭尾空白；整行是標籤（檔頭、ルビ定義）時回空的。
#[must_use]
pub(crate) fn strip_tags(line: &str) -> String {
    let t = line.trim();
    if t.starts_with('@') {
        return String::new();
    }
    let mut out = String::new();
    let mut depth: Option<char> = None;
    for c in t.chars() {
        match (depth, c) {
            (None, '[') => depth = Some(']'),
            (None, '<') => depth = Some('>'),
            (Some(close), x) if x == close => depth = None,
            (Some(_), _) => {}
            (None, x) => out.push(x),
        }
    }
    out.trim().to_string()
}

/// 歌詞檔的文字行（去掉時間標籤；讀不到、太大回空的）。搜尋在背景執行緒呼叫。
/// 字幕檔照核心的 reader 取文字（時間行、樣式不是歌詞）；其他照核心的編碼偵測解開（Shift_JIS、Big5 的舊檔也搜得到），
/// 只去掉標籤、不整份解析：幾千首也不必等。
#[must_use]
pub(crate) fn lyric_lines(path: &std::path::Path) -> Vec<String> {
    use karastella_core::formats::{FormatId, read::ReadOptions, read_as};
    let Ok(bytes) = karastella_core::sandbox::read_any(path, 1 << 20) else {
        return Vec::new();
    };
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let subtitle = match ext.as_str() {
        "srt" => Some(FormatId::Srt),
        "vtt" => Some(FormatId::Vtt),
        "ass" | "ssa" => Some(FormatId::Ass),
        _ => None,
    };
    if let Some(f) = subtitle {
        let Some(Ok(r)) = read_as(f, &bytes, &ReadOptions::default()) else {
            return Vec::new();
        };
        let lines = r.document.tracks.iter().flat_map(|t| &t.lines);
        return lines
            .map(|l| l.words.iter().map(|w| w.text.as_str()).collect::<String>())
            .flat_map(|t| {
                t.lines()
                    .map(|x| x.trim().to_string())
                    .collect::<Vec<String>>()
            })
            .filter(|t| !t.is_empty())
            .collect();
    }
    let how =
        karastella_core::encoding::decide(&bytes, karastella_core::encoding::Options::default());
    karastella_core::encoding::decode(&bytes, &how, true)
        .text
        .lines()
        .map(strip_tags)
        .filter(|l| !l.is_empty())
        .collect()
}

/// 一筆結果：在原本清單裡的序號、對到的欄位、歌詞對到的那一句。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Hit {
    pub index: usize,
    pub field: Field,
    pub line: Option<String>,
}

/// 結果的順序：曲名、演出者、專輯對到的在前，歌詞對到的在後；同一種照原本的順序（§5.10）。
pub(crate) fn sort_hits(hits: &mut [Hit]) {
    hits.sort_by_key(|h| (h.field == Field::Lyrics, h.index));
}

/// 頂端那一行的數字：（曲名・演出者・專輯對到幾首, 歌詞對到幾首）。
#[must_use]
pub(crate) fn counts(hits: &[Hit]) -> (usize, usize) {
    let lyr = hits.iter().filter(|h| h.field == Field::Lyrics).count();
    (hits.len() - lyr, lyr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding_ignores_width_case_and_kana() {
        assert_eq!(fold("ＡＢＣ"), fold("abc"));
        assert_eq!(fold("ｶﾞｸ"), fold("がく"));
        assert_eq!(fold("サクラ"), "さくら");
        assert_eq!(fold("Straße"), fold("STRASSE"));
    }

    #[test]
    fn empty_query_is_not_a_search() {
        assert!(Query::new("").is_none());
        assert!(Query::new(" 　 ").is_none());
    }

    #[test]
    fn every_term_must_match_some_field() {
        let q = Query::new("樣本　ｂ").expect("查詢");
        // 「樣本」在曲名、「b」在曲名：曲名
        assert_eq!(q.meta_hit("樣本曲 B", "演唱者", ""), Some(Field::Title));
        // 「樣本」在演出者、「b」在專輯：最前面的是演出者
        assert_eq!(q.meta_hit("曲", "樣本演唱者", "Best"), Some(Field::Artist));
        // 「b」哪裡都沒有
        assert_eq!(q.meta_hit("樣本曲", "演唱者", ""), None);
    }

    #[test]
    fn lyric_hit_returns_the_first_matching_line() {
        let q = Query::new("アメ").expect("查詢");
        let lines = ["遠くで鐘が", "  春の雨が街を濡らす", "あめの ひの さんぽ"];
        assert_eq!(q.lyric_hit(lines), Some("あめの ひの さんぽ".to_owned()));
        let q = Query::new("雨").expect("查詢");
        assert_eq!(q.lyric_hit(lines), Some("春の雨が街を濡らす".to_owned()));
        assert_eq!(Query::new("雪").expect("查詢").lyric_hit(lines), None);
    }

    #[test]
    fn tags_are_stripped_from_lyric_lines() {
        assert_eq!(strip_tags("[00:01.00]<00:01.00>春<00:01.40>の雨"), "春の雨");
        assert_eq!(strip_tags("[ti:曲名]"), "");
        assert_eq!(strip_tags("@Ruby1=春,はる"), "");
        assert_eq!(strip_tags("  雨  "), "雨");
    }

    /// 舊編碼的歌詞檔與字幕檔也搜得到（內容是合成的句子）。
    #[test]
    #[allow(clippy::disallowed_methods)] // 測試寫自己的樣本檔
    fn old_encodings_and_subtitles_are_searched() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp")
            .join(format!("search-lines-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("測試資料夾");
        let put = |name: &str, bytes: &[u8]| {
            let p = dir.join(name);
            std::fs::write(&p, bytes).expect("寫樣本");
            lyric_lines(&p)
        };
        // Shift_JIS
        let jis = b"[00:01.00]\x89\xd4\x82\xaa\x8d\xe7\x82\xa2\x82\xc4\x81A\x95\x97\x82\xaa\x90\x81\x82\xad\n[00:02.00]\x8b\xf3\x82\xf0\x8c\xa9\x8f\xe3\x82\xb0\x82\xc4\x95\xe0\x82\xa2\x82\xc4\x82\xa2\x82\xad\n";
        assert_eq!(
            put("a.lrc", jis),
            ["花が咲いて、風が吹く", "空を見上げて歩いていく"]
        );
        assert_eq!(
            put(
                "b.srt",
                "1\n00:00:01,000 --> 00:00:02,000\n春の<i>雨</i>\n二行目\n".as_bytes()
            ),
            ["春の雨", "二行目"]
        );
        assert!(lyric_lines(&dir.join("沒有這個檔.lrc")).is_empty());
        std::fs::remove_dir_all(&dir).expect("收掉測試資料夾");
    }

    #[test]
    fn meta_hits_come_before_lyric_hits() {
        let h = |index, field| Hit {
            index,
            field,
            line: None,
        };
        let mut v = vec![
            h(0, Field::Lyrics),
            h(3, Field::Album),
            h(1, Field::Title),
            h(2, Field::Lyrics),
        ];
        sort_hits(&mut v);
        let order: Vec<usize> = v.iter().map(|x| x.index).collect();
        assert_eq!(order, vec![1, 3, 0, 2]);
        assert_eq!(counts(&v), (2, 2));
    }
}
