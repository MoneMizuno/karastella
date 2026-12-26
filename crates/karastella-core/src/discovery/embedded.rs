//! 內嵌歌詞的取出（plugin-ipc §4）。桌面歌詞與 Studio 的「匯入內嵌歌詞」用同一個函式，
//! 「這首記住的設定」的鍵（sha256）兩邊才會一樣（lyrics-ui §3.7）。
//!
//! - **ID3v2**（MP3 等）：核心自己讀 `USLT` 原始幀（[`super::id3`]）；標成 Latin-1 的照原始位元組交給 reader 的編碼偵測。
//! - **其他**（FLAC、Ogg 的 Vorbis comment，MP4 的 `©lyr` 等）：交給呼叫端實作的 [`TagReader`]（綁定層用音訊程式庫讀，
//!   僅讀取標籤、有大小上限）；照鍵比對：標準的歌詞標籤，另外比 `UNSYNCED LYRICS`（foobar2000 常用）、`TXXX:LYRICS`、
//!   `TXXX:UNSYNCEDLYRICS`。
//! - **一個檔有好幾份**：描述是空的優先，再來語言和偏好的語言相符的，再來第一份。
//! - 語言碼（ISO 639-2）換成 BCP 47，當讀檔的語言提示（主軌的 `lang`）；`und`、`xxx`、不認得的不給。

use std::path::Path;

use super::id3::{self, Text};
use crate::sandbox;

/// 內嵌歌詞最多幾位元組（1 MiB）。
pub const MAX_BYTES: usize = 1 << 20;

/// 讀標籤的介面（綁定層用音訊程式庫實作）。
pub trait TagReader {
    /// 這個音檔裡可能是歌詞的標籤：（鍵, 值, 語言）。讀不到時空的。
    fn lyrics_tags(&self, path: &Path) -> Vec<TagText>;
}

/// 一個標籤。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagText {
    /// 原始的鍵（例：`LYRICS`、`UNSYNCED LYRICS`、`©lyr`、`TXXX:LYRICS`）；`std` 是標準的歌詞標籤時可以是任何鍵。
    pub key: String,
    /// 程式庫認定這是標準的歌詞標籤。
    pub std_lyrics: bool,
    pub text: String,
    pub lang: Option<String>,
    pub desc: Option<String>,
}

/// 取出的內嵌歌詞：交給 reader 的位元組與語言提示。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Embedded {
    pub bytes: Vec<u8>,
    pub lang: Option<String>,
}

/// ISO 639-2（三字母）→ BCP 47；不認得、`und`、`zxx` 回傳 `None`。
#[must_use]
pub fn bcp47(iso639_2: &str) -> Option<String> {
    let l = iso639_2.trim().to_ascii_lowercase();
    let tag = match l.as_str() {
        "jpn" => "ja",
        "chi" | "zho" => "zh",
        "kor" => "ko",
        "eng" => "en",
        "fre" | "fra" => "fr",
        "ger" | "deu" => "de",
        "spa" => "es",
        "ita" => "it",
        "por" => "pt",
        "rus" => "ru",
        "tha" => "th",
        "vie" => "vi",
        "ind" => "id",
        _ if l.len() == 2 && l.chars().all(|c| c.is_ascii_lowercase()) => return Some(l),
        _ => return None,
    };
    Some(tag.to_owned())
}

fn is_lyrics_key(t: &TagText) -> bool {
    if t.std_lyrics {
        return true;
    }
    let k = t.key.to_ascii_uppercase();
    matches!(
        k.as_str(),
        "LYRICS"
            | "UNSYNCEDLYRICS"
            | "UNSYNCED LYRICS"
            | "©LYR"
            | "TXXX:LYRICS"
            | "TXXX:UNSYNCEDLYRICS"
            | "USLT"
    )
}

/// 好幾份時選哪一份：描述空的 ＞ 語言相符 ＞ 第一份。
fn pick<T>(
    items: &[T],
    desc: impl Fn(&T) -> &str,
    lang: impl Fn(&T) -> Option<String>,
    prefer: Option<&str>,
) -> Option<usize> {
    if items.is_empty() {
        return None;
    }
    let empty: Vec<usize> = (0..items.len())
        .filter(|&i| desc(&items[i]).trim().is_empty())
        .collect();
    let pool: Vec<usize> = if empty.is_empty() {
        (0..items.len()).collect()
    } else {
        empty
    };
    if let Some(p) = prefer
        && let Some(&i) = pool
            .iter()
            .find(|&&i| lang(&items[i]).is_some_and(|l| l.eq_ignore_ascii_case(p)))
    {
        return Some(i);
    }
    pool.first().copied()
}

/// 從 ID3 的 `USLT` 選一份（`prefer`：偏好的語言，BCP 47）。
#[must_use]
pub fn from_id3(head: &[u8], prefer: Option<&str>) -> Option<Embedded> {
    let frames: Vec<id3::Uslt> = id3::uslt(head)
        .into_iter()
        .filter(|u| {
            !matches!(&u.text, Text::Raw(b) if b.is_empty())
                && !matches!(&u.text, Text::Utf8(s) if s.trim().is_empty())
        })
        .collect();
    let i = pick(&frames, |u| u.desc.as_str(), |u| bcp47(&u.lang), prefer)?;
    let u = &frames[i];
    let mut bytes = match &u.text {
        Text::Raw(b) => b.clone(),
        Text::Utf8(s) => s.as_bytes().to_vec(),
    };
    bytes.truncate(MAX_BYTES);
    Some(Embedded {
        bytes,
        lang: bcp47(&u.lang),
    })
}

/// 從其他格式的標籤選一份。
#[must_use]
pub fn from_tags(tags: &[TagText], prefer: Option<&str>) -> Option<Embedded> {
    let lyr: Vec<&TagText> = tags
        .iter()
        .filter(|t| is_lyrics_key(t) && !t.text.trim().is_empty())
        .collect();
    let i = pick(
        &lyr,
        |t| t.desc.as_deref().unwrap_or(""),
        |t| t.lang.as_deref().and_then(bcp47),
        prefer,
    )?;
    let t = lyr[i];
    let mut bytes = t.text.as_bytes().to_vec();
    if bytes.len() > MAX_BYTES {
        // 在字的邊界截斷
        let mut end = MAX_BYTES;
        while end > 0 && !t.text.is_char_boundary(end) {
            end -= 1;
        }
        bytes.truncate(end);
    }
    Some(Embedded {
        bytes,
        lang: t.lang.as_deref().and_then(bcp47),
    })
}

/// 取出音檔的內嵌歌詞：檔頭有 ID3v2 而且有 `USLT` 就用它；否則問 `reader`。讀不到、沒有時 `None`。
#[must_use]
pub fn extract(audio: &Path, reader: &dyn TagReader, prefer: Option<&str>) -> Option<Embedded> {
    let head_len = u64::try_from(id3::MAX_TAG + 10).unwrap_or(u64::MAX);
    if let Ok(head) = sandbox::read_head_any(audio, head_len)
        && let Some(e) = from_id3(&head, prefer)
    {
        return Some(e);
    }
    from_tags(&reader.lyrics_tags(audio), prefer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(key: &str, text: &str, lang: Option<&str>, desc: Option<&str>) -> TagText {
        TagText {
            key: key.into(),
            std_lyrics: false,
            text: text.into(),
            lang: lang.map(Into::into),
            desc: desc.map(Into::into),
        }
    }

    #[test]
    fn languages_map_to_bcp47() {
        assert_eq!(bcp47("JPN").as_deref(), Some("ja"));
        assert_eq!(bcp47("zho").as_deref(), Some("zh"));
        assert_eq!(bcp47("und"), None);
        assert_eq!(bcp47("xxx"), None);
    }

    #[test]
    fn keys_and_preference() {
        let tags = vec![
            tag("TITLE", "t", None, None),
            tag("UNSYNCED LYRICS", "described", Some("eng"), Some("note")),
            tag("UNSYNCED LYRICS", "english", Some("eng"), None),
            tag("LYRICS", "japanese", Some("jpn"), None),
        ];
        // 描述空的優先；其中語言相符的
        assert_eq!(
            from_tags(&tags, Some("ja")).map(|e| e.bytes),
            Some(b"japanese".to_vec())
        );
        // 沒有偏好：描述空的第一份
        let e = from_tags(&tags, None).unwrap_or_else(|| unreachable!());
        assert_eq!((e.bytes, e.lang), (b"english".to_vec(), Some("en".into())));
        // 不是歌詞的鍵不收
        assert_eq!(from_tags(&tags[..1], None), None);
        // 標準的歌詞標籤，鍵是什麼都收
        let std = TagText {
            std_lyrics: true,
            ..tag("©lyr", "mp4", None, None)
        };
        assert_eq!(
            from_tags(&[std], None).map(|e| e.bytes),
            Some(b"mp4".to_vec())
        );
    }
}
