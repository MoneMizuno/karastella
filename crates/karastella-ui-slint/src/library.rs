//! 選歌的「媒體庫」路線（design/player §5.3 C2）：Android 的媒體庫（MediaStore）查到的歌
//! → 分類（專輯演出者、演出者、專輯、類型、年份、最近加入）→ 一層一層往下 → 歌；以及搜尋（曲名、演出者、專輯）。
//!
//! 只排列，不查系統、不碰畫面：Java 端查好交一份清單（JSON，[`parse_tracks`]），這裡分組與排序；給人看的字在接線那一層。
//! 值照原樣（不改寫）；空的演出者、專輯歸到「（未知）」那一組（由接線那一層顯示）。

use std::collections::BTreeMap;
use std::path::PathBuf;

/// 媒體庫裡的一首歌。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Track {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album_artist: String,
    pub album: String,
    pub genre: String,
    pub year: Option<u32>,
    /// 加入媒體庫的時刻（Unix 秒）
    pub added: u64,
    pub duration_ms: u64,
    /// 曲目編號（媒體庫的寫法：光碟×1000＋曲目）
    pub track: u32,
}

/// Java 端交來的 JSON（陣列；每首 path、title、artist、album_artist、album、genre、year、added、duration、track）→ 清單。
/// 讀不懂的項目略過；沒有路徑的略過。首數不限。
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn parse_tracks(json: &str) -> Vec<Track> {
    let Ok(serde_json::Value::Array(a)) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let s = |v: &serde_json::Value, k: &str| {
        v.get(k)
            .and_then(|x| x.as_str())
            .unwrap_or_default()
            .trim()
            .to_owned()
    };
    let n =
        |v: &serde_json::Value, k: &str| v.get(k).and_then(serde_json::Value::as_u64).unwrap_or(0);
    a.iter()
        .filter_map(|v| {
            let path = s(v, "path");
            if path.is_empty() {
                return None;
            }
            Some(Track {
                path: PathBuf::from(path),
                title: s(v, "title"),
                artist: s(v, "artist"),
                album_artist: s(v, "album_artist"),
                album: s(v, "album"),
                genre: s(v, "genre"),
                year: u32::try_from(n(v, "year")).ok().filter(|y| *y > 0),
                added: n(v, "added"),
                duration_ms: n(v, "duration"),
                track: u32::try_from(n(v, "track")).unwrap_or(0),
            })
        })
        .collect()
}

/// 第一層的分類（藍圖 bp-player-library 的順序）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Category {
    AlbumArtist,
    Artist,
    Album,
    Genre,
    Year,
    /// 最近加入（30 天內，新的在前）
    Recent,
}

pub(crate) const CATEGORIES: [Category; 6] = [
    Category::AlbumArtist,
    Category::Artist,
    Category::Album,
    Category::Genre,
    Category::Year,
    Category::Recent,
];

/// 「最近加入」算幾天內。
pub(crate) const RECENT_DAYS: u64 = 30;

/// 專輯演出者：沒有時用演出者（主流播放器的慣例）。
fn album_artist_of(t: &Track) -> &str {
    if t.album_artist.is_empty() {
        &t.artist
    } else {
        &t.album_artist
    }
}

/// 一首歌在這個分類裡屬於哪一組（空字串＝未知；年份用數字字串；最近加入不分組）。
fn key_of(t: &Track, c: Category) -> String {
    match c {
        Category::AlbumArtist => album_artist_of(t).to_owned(),
        Category::Artist => t.artist.clone(),
        Category::Album => t.album.clone(),
        Category::Genre => t.genre.clone(),
        Category::Year => t.year.map(|y| y.to_string()).unwrap_or_default(),
        Category::Recent => String::new(),
    }
}

/// 這個分類有幾組（第一層「42 位」「58 張」用）；最近加入回首數。
pub(crate) fn group_count(tracks: &[Track], c: Category, now: u64) -> usize {
    match c {
        Category::Recent => recent(tracks, now).len(),
        _ => groups(tracks, c).len(),
    }
}

/// 年份的範圍（第一層「1998～2026」用）。
pub(crate) fn year_range(tracks: &[Track]) -> Option<(u32, u32)> {
    let ys = tracks.iter().filter_map(|t| t.year);
    let lo = ys.clone().min()?;
    Some((lo, ys.max()?))
}

/// 分類底下的組（名稱、首數）：照名稱排序（年份新的在前），未知（空字串）排最後。
pub(crate) fn groups(tracks: &[Track], c: Category) -> Vec<(String, usize)> {
    let mut m: BTreeMap<String, usize> = BTreeMap::new();
    for t in tracks {
        *m.entry(key_of(t, c)).or_default() += 1;
    }
    let mut v: Vec<(String, usize)> = m.into_iter().collect();
    v.sort_by(|a, b| {
        a.0.is_empty().cmp(&b.0.is_empty()).then_with(|| match c {
            Category::Year => b.0.cmp(&a.0),
            _ => a.0.to_lowercase().cmp(&b.0.to_lowercase()),
        })
    });
    v
}

/// 這一組的歌：專輯照曲目編號、其他照專輯再照曲目編號、最後照曲名。
pub(crate) fn songs_in(tracks: &[Track], c: Category, key: &str) -> Vec<Track> {
    let mut v: Vec<Track> = tracks
        .iter()
        .filter(|t| key_of(t, c) == key)
        .cloned()
        .collect();
    v.sort_by(|a, b| {
        a.album
            .to_lowercase()
            .cmp(&b.album.to_lowercase())
            .then(a.track.cmp(&b.track))
            .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
    });
    v
}

/// 專輯演出者底下先分專輯（藍圖：媒體庫 › 專輯演出者 › 某人 › 某專輯）：（專輯名、首數）。
pub(crate) fn albums_of(tracks: &[Track], album_artist: &str) -> Vec<(String, usize)> {
    let mine: Vec<Track> = tracks
        .iter()
        .filter(|t| album_artist_of(t) == album_artist)
        .cloned()
        .collect();
    groups(&mine, Category::Album)
}

/// 專輯演出者底下某張專輯的歌（照曲目編號）。
pub(crate) fn songs_of_album(tracks: &[Track], album_artist: &str, album: &str) -> Vec<Track> {
    let mine: Vec<Track> = tracks
        .iter()
        .filter(|t| album_artist_of(t) == album_artist)
        .cloned()
        .collect();
    songs_in(&mine, Category::Album, album)
}

/// 最近加入（`now` 往前 [`RECENT_DAYS`] 天內，新的在前）。
pub(crate) fn recent(tracks: &[Track], now: u64) -> Vec<Track> {
    let from = now.saturating_sub(RECENT_DAYS * 86_400);
    let mut v: Vec<Track> = tracks
        .iter()
        .filter(|t| t.added >= from && t.added > 0)
        .cloned()
        .collect();
    v.sort_by_key(|t| std::cmp::Reverse(t.added));
    v
}

/// 搜尋：曲名、演出者、專輯演出者、專輯含有每一個詞（空白分開，不分大小寫）。歌詞內文的搜尋在接線那一層（要讀檔）。
// 搜尋框還沒接（Android 的輸入法要另外驗；PV-423）
#[allow(dead_code)]
pub(crate) fn search(tracks: &[Track], query: &str) -> Vec<Track> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return Vec::new();
    }
    tracks
        .iter()
        .filter(|t| {
            let hay = format!("{}\n{}\n{}\n{}", t.title, t.artist, t.album_artist, t.album)
                .to_lowercase();
            words.iter().all(|w| hay.contains(w.as_str()))
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(
        title: &str,
        artist: &str,
        aa: &str,
        album: &str,
        year: u32,
        added: u64,
        track: u32,
    ) -> Track {
        Track {
            path: PathBuf::from(format!("/m/{title}.flac")),
            title: title.into(),
            artist: artist.into(),
            album_artist: aa.into(),
            album: album.into(),
            genre: "J-Pop".into(),
            year: (year > 0).then_some(year),
            added,
            duration_ms: 1,
            track,
        }
    }

    fn sample() -> Vec<Track> {
        vec![
            t("B 曲", "甲", "", "第一張", 2024, 1_000, 2),
            t("A 曲", "甲 feat. 乙", "甲", "第一張", 2024, 2_000, 1),
            t("C 曲", "丙", "丙", "第二張", 1998, 9_000_000, 1),
            t("D 曲", "", "", "", 0, 0, 0),
        ]
    }

    #[test]
    fn parse_skips_entries_without_a_path() {
        let v = parse_tracks(
            r#"[{"path":"/m/a.flac","title":"A","year":2024,"track":1003},{"title":"x"},3]"#,
        );
        assert_eq!(v.len(), 1);
        assert_eq!(
            (v[0].title.as_str(), v[0].year, v[0].track),
            ("A", Some(2024), 1003)
        );
        assert!(parse_tracks("not json").is_empty());
    }

    #[test]
    fn album_artist_falls_back_to_artist_and_unknown_goes_last() {
        let s = sample();
        let g = groups(&s, Category::AlbumArtist);
        assert_eq!(
            g,
            [
                ("丙".to_string(), 1),
                ("甲".to_string(), 2),
                (String::new(), 1)
            ]
        );
        assert_eq!(albums_of(&s, "甲"), [("第一張".to_string(), 2)]);
        // 專輯照曲目編號
        let songs: Vec<String> = songs_in(&s, Category::Album, "第一張")
            .into_iter()
            .map(|t| t.title)
            .collect();
        assert_eq!(songs, ["A 曲", "B 曲"]);
    }

    #[test]
    fn years_newest_first_and_recent_within_30_days() {
        let s = sample();
        let y: Vec<String> = groups(&s, Category::Year)
            .into_iter()
            .map(|g| g.0)
            .collect();
        assert_eq!(y, ["2024", "1998", ""]);
        assert_eq!(year_range(&s), Some((1998, 2024)));
        let now = 9_000_000 + 10;
        let r: Vec<String> = recent(&s, now).into_iter().map(|t| t.title).collect();
        assert_eq!(r, ["C 曲"]);
        assert_eq!(group_count(&s, Category::Recent, now), 1);
        assert_eq!(group_count(&s, Category::Artist, now), 4);
    }

    #[test]
    fn search_needs_every_word() {
        let s = sample();
        let hit: Vec<String> = search(&s, "甲 第一").into_iter().map(|t| t.title).collect();
        assert_eq!(hit, ["B 曲", "A 曲"]);
        assert!(search(&s, "  ").is_empty());
        assert_eq!(search(&s, "FEAT").len(), 1);
    }
}
