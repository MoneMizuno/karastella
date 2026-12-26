//! 別的音樂 App 正在播的那首（design/player §5.13）：播放器選單「歌詞 ▸ 編輯其他 App 播放的歌詞…」。系統給的是曲名、演出者、
//! 專輯與長度，沒有檔案；音檔照媒體庫找，歌詞檔照「歌詞探索」找（和浮動歌詞跟著別的 App 時同一套）。

use std::path::PathBuf;

use crate::library::Track;

/// 系統的媒體工作階段說正在播什麼（`KarastellaActivity.nowPlaying` 的 JSON）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Playing {
    pub title: String,
    pub artist: String,
    /// 0＝不知道
    pub duration_ms: u64,
}

/// 沒有曲名的（廣告、直播…）當作沒有。
pub(crate) fn parse(json: &str) -> Option<Playing> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let s = |k: &str| {
        v.get(k)
            .and_then(serde_json::Value::as_str)
            .map(|x| x.trim().to_string())
            .unwrap_or_default()
    };
    let p = Playing {
        title: s("title"),
        artist: s("artist"),
        duration_ms: v
            .get("duration")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0),
    };
    (!p.title.is_empty()).then_some(p)
}

/// 比對用：全形半形、大小寫、連續空白當作一樣。
fn plain(s: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    s.nfkc()
        .collect::<String>()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// 長度差多少以內算同一首（各 App 與媒體庫的進位不同）
const SAME_LENGTH_MS: u64 = 3000;

/// 媒體庫裡是哪一個檔：曲名相同、演出者相同或其中一邊包含另一邊（合唱的寫法各 App 不同）、長度差 3 秒以內。演出者或長度
/// 有一邊不知道時看另一項；兩項都沒得比時不算（曲名相同的別首歌很多）。有好幾個時取長度最接近的。都不合回 None，不猜。
pub(crate) fn find_audio(tracks: &[Track], p: &Playing) -> Option<PathBuf> {
    let (title, artist) = (plain(&p.title), plain(&p.artist));
    tracks
        .iter()
        .filter(|t| plain(&t.title) == title)
        .filter(|t| {
            let a = plain(&t.artist);
            a.is_empty() || artist.is_empty() || a.contains(&artist) || artist.contains(&a)
        })
        .filter_map(|t| {
            let known = t.duration_ms > 0 && p.duration_ms > 0;
            if !known && (artist.is_empty() || plain(&t.artist).is_empty()) {
                return None;
            }
            let off = if known {
                t.duration_ms.abs_diff(p.duration_ms)
            } else {
                SAME_LENGTH_MS
            };
            (off <= SAME_LENGTH_MS).then_some((off, t))
        })
        .min_by_key(|(off, _)| *off)
        .map(|(_, t)| t.path.clone())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn track(path: &str, title: &str, artist: &str, duration_ms: u64) -> Track {
        Track {
            path: path.into(),
            title: title.into(),
            artist: artist.into(),
            duration_ms,
            ..Track::default()
        }
    }

    fn playing(title: &str, artist: &str, duration_ms: u64) -> Playing {
        Playing {
            title: title.into(),
            artist: artist.into(),
            duration_ms,
        }
    }

    #[test]
    fn reads_what_the_system_says_and_ignores_untitled_things() {
        let p = parse(r#"{"title":" 窓 ","artist":null,"duration":61000}"#).unwrap();
        assert_eq!(p, playing("窓", "", 61_000));
        assert_eq!(parse(r#"{"title":"","artist":"A"}"#), None);
        assert_eq!(parse("null"), None);
        assert_eq!(parse("{"), None);
    }

    #[test]
    fn the_audio_file_must_really_be_the_same_song() {
        let lib = [
            track("/a.flac", "Ｗｉｎｄｏｗ", "Aki", 200_000),
            track("/live.flac", "window", "aki", 260_000),
            track("/b.flac", "Window", "Someone Else", 200_000),
        ];
        // 全形半形、大小寫不分；長度分得出現場版
        let hit = |p: &Playing| find_audio(&lib, p);
        assert_eq!(
            hit(&playing("window", "AKI", 201_000)),
            Some("/a.flac".into())
        );
        assert_eq!(
            hit(&playing("window", "AKI", 259_000)),
            Some("/live.flac".into())
        );
        // 合唱的寫法
        assert_eq!(
            hit(&playing("Window", "Aki & Haru", 200_500)),
            Some("/a.flac".into())
        );
        // 長度對不上、曲名不同：不猜
        assert_eq!(hit(&playing("Window", "Aki", 100_000)), None);
        assert_eq!(hit(&playing("Windows", "Aki", 200_000)), None);
        // 不知道長度時照曲名與演出者
        assert_eq!(
            hit(&playing("Window", "Someone Else", 0)),
            Some("/b.flac".into())
        );
    }

    /// 演出者或長度有一項合就算；兩項都不知道時不猜。
    #[test]
    fn a_title_alone_is_not_enough() {
        let all = [
            track("/a.flac", "窓", "春風", 0),
            track("/b.flac", "傘", "", 61_000),
        ];
        let got = |p: &Playing| find_audio(&all, p);
        assert_eq!(got(&playing("窓", "春風", 90_000)), Some("/a.flac".into()));
        assert_eq!(got(&playing("傘", "星川", 60_000)), Some("/b.flac".into()));
        assert_eq!(got(&playing("窓", "", 90_000)), None);
        assert_eq!(got(&playing("傘", "星川", 0)), None);
    }
}
