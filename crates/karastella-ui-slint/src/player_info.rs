//! 播放器的「資訊」分頁（design/player §5.5 E）：標籤與格式參數 → 依程度列出的資訊列。
//! 標籤由 `karastella_audio::tags::song_info` 讀（不解碼、封面只留一張給媒體通知、同一套上限）；這裡只排列與寫成給人看的值，
//! 標籤名稱是繁中原文、畫面上照介面語言翻（情境 Player）。

use std::path::PathBuf;

use crate::player::Sync;

/// 歌曲資訊分頁的一列（design/player §5.5 E）：`section` 非空＝小標題；標籤是繁中原文（畫面上再照介面語言翻）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InfoRow {
    pub section: &'static str,
    pub label: &'static str,
    pub value: String,
}

/// 資訊分頁要的東西（標籤與格式參數、歌詞、檔案）。
#[derive(Clone, Debug, Default)]
pub(crate) struct InfoInput {
    pub tags: karastella_audio::tags::SongInfo,
    /// 歌詞的同步程度（None＝還不知道）與從哪裡找到的（給人看的寫法）
    pub sync: Option<Sync>,
    pub lyric_from: String,
    /// 這份歌詞有什麼（讀音、翻譯…）、哪一種格式；歌詞檔的路徑（內嵌在音檔裡的沒有）
    pub lyric: Option<crate::player::LyricFacts>,
    pub lyric_path: Option<PathBuf>,
    /// 檔案大小（位元組）、路徑、修改時間（寫好的字）
    pub size: Option<u64>,
    pub path: Option<PathBuf>,
    pub modified: String,
    /// 播放器量到的長度（毫秒；容器沒記總取樣數時用）
    pub length_ms: Option<u64>,
}

/// 選欄位用的全部欄位（design/player §5.11）：（穩定的鍵, 標籤原文, 分區原文）。
/// 鍵存在 `records/player.json` 的 `info_custom`（不存畫面上的字，介面改字或換語言都對得上）。
pub(crate) const FIELDS: [(&str, &str, &str); 31] = [
    ("title", "曲名", "曲目"),
    ("artist", "演出者", "曲目"),
    ("album_artist", "專輯演出者", "曲目"),
    ("album", "專輯", "曲目"),
    ("lyricist", "作詞", "曲目"),
    ("composer", "作曲", "曲目"),
    ("arranger", "編曲", "曲目"),
    ("year", "年份", "曲目"),
    ("track", "曲目編號", "曲目"),
    ("genre", "類型", "曲目"),
    ("length", "長度", "曲目"),
    ("sync", "同步", "歌詞"),
    ("source", "來源", "歌詞"),
    ("content", "內容", "歌詞"),
    ("lyric_format", "歌詞格式", "歌詞"),
    ("lyric_path", "歌詞檔", "歌詞"),
    ("format", "格式", "檔案"),
    ("bitrate", "位元速率", "檔案"),
    ("sample_rate", "取樣率", "檔案"),
    ("bit_depth", "位元深度", "檔案"),
    ("channels", "聲道", "檔案"),
    ("replaygain", "ReplayGain", "檔案"),
    ("tags", "標籤", "檔案"),
    ("size", "大小", "檔案"),
    ("path", "路徑", "檔案"),
    ("modified", "修改時間", "檔案"),
    ("label", "出版", "檔案"),
    ("copyright", "版權", "檔案"),
    ("isrc", "ISRC", "檔案"),
    ("bpm", "BPM", "檔案"),
    ("comment", "註解", "檔案"),
];

/// 「自訂」預設的欄位（PV-421；「還原預設」回到這五欄）。
pub(crate) const CUSTOM_DEFAULT_KEYS: [&str; 5] = ["title", "artist", "composer", "sync", "format"];

/// 預設五欄的標籤原文（藍圖用；藍圖只在 Windows 編）。
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const CUSTOM_DEFAULT: [&str; 5] = ["曲名", "演出者", "作曲", "同步", "格式"];

/// 鍵 → 標籤原文（不認得的鍵回 None）。
#[must_use]
pub(crate) fn label_of(key: &str) -> Option<&'static str> {
    FIELDS
        .iter()
        .find(|(k, l, _)| *k == key && !l.is_empty())
        .map(|(_, l, _)| *l)
}

/// 記住的欄位：不認得的鍵拿掉、重複的拿掉；一個都沒有時用預設。
#[must_use]
pub(crate) fn custom_keys(saved: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for k in saved {
        if label_of(k).is_some() && !out.contains(k) {
            out.push(k.clone());
        }
    }
    if out.is_empty() {
        CUSTOM_DEFAULT_KEYS
            .iter()
            .map(|k| (*k).to_string())
            .collect()
    } else {
        out
    }
}

/// 勾或取消一個欄位（至少留一欄：只剩這一欄時不能取消）。回改了沒有。
pub(crate) fn toggle_custom(keys: &mut Vec<String>, key: &str) -> bool {
    if label_of(key).is_none() {
        return false;
    }
    if let Some(i) = keys.iter().position(|k| k == key) {
        if keys.len() <= 1 {
            return false;
        }
        keys.remove(i);
    } else {
        keys.push(key.to_string());
    }
    true
}

/// 照程度列出（0 基本、1 中等、2 詳細、3 自訂）；沒有值的欄位不列，多個值用「、」接，標籤的值照原樣。
/// `tr`：值裡的固定字（無損、立體聲、平均…）照介面語言翻（標籤名稱由畫面那一層翻）。
#[must_use]
// 這個給藍圖出圖用（藍圖只在 Windows 編）；其他平台只有 info_rows_with 在用
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn info_rows(i: &InfoInput, level: i32, tr: &dyn Fn(&str) -> String) -> Vec<InfoRow> {
    let keys: Vec<String> = CUSTOM_DEFAULT_KEYS
        .iter()
        .map(|k| (*k).to_string())
        .collect();
    info_rows_with(i, level, tr, &keys)
}

/// 同 [`info_rows`]，「自訂」照 `custom`（欄位的鍵；順序照分區，不照勾的先後；§5.11）。
#[must_use]
pub(crate) fn info_rows_with(
    i: &InfoInput,
    level: i32,
    tr: &dyn Fn(&str) -> String,
    custom: &[String],
) -> Vec<InfoRow> {
    let t = &i.tags;
    let mut out: Vec<InfoRow> = Vec::new();
    let sec = |out: &mut Vec<InfoRow>, name: &'static str| {
        out.push(InfoRow {
            section: name,
            label: "",
            value: String::new(),
        });
    };
    let kv = |out: &mut Vec<InfoRow>, label: &'static str, value: String| {
        if !value.trim().is_empty() {
            out.push(InfoRow {
                section: "",
                label,
                value,
            });
        }
    };
    let join = |v: &[String]| v.join("、");
    let level = level.clamp(0, 3);
    let detail = if level == 3 { 2 } else { level };

    sec(&mut out, "曲目");
    kv(&mut out, "曲名", join(&t.title));
    kv(&mut out, "演出者", join(&t.artist));
    // 專輯演出者和演出者相同只列一個
    if t.album_artist != t.artist {
        kv(&mut out, "專輯演出者", join(&t.album_artist));
    }
    kv(&mut out, "專輯", join(&t.album));
    if detail >= 1 {
        kv(&mut out, "作詞", join(&t.lyricist));
        kv(&mut out, "作曲", join(&t.composer));
        kv(&mut out, "編曲", join(&t.arranger));
        kv(&mut out, "年份", t.date.clone().unwrap_or_default());
        let n = |a: Option<u64>, b: Option<u64>| match (a, b) {
            (Some(a), Some(b)) => format!("{a}／{b}"),
            (Some(a), None) => a.to_string(),
            _ => String::new(),
        };
        let track = n(t.track, t.track_total);
        let disc = n(t.disc, t.disc_total);
        kv(
            &mut out,
            "曲目編號",
            match (track.is_empty(), disc.is_empty()) {
                (false, false) => format!("{track}（{} {disc}）", tr("光碟")),
                (false, true) => track,
                (true, false) => format!("{} {disc}", tr("光碟")),
                (true, true) => String::new(),
            },
        );
        kv(&mut out, "類型", join(&t.genre));
        if let Some(ms) = t.duration_ms.or(i.length_ms) {
            let s = ms / 1000;
            kv(&mut out, "長度", format!("{}:{:02}", s / 60, s % 60));
        }
        sec(&mut out, "歌詞");
        kv(
            &mut out,
            "同步",
            match i.sync {
                Some(Sync::Word) => tr("逐字"),
                Some(Sync::Line) => tr("逐行"),
                Some(Sync::Plain) => tr("純文字"),
                Some(Sync::Missing) => tr("找不到"),
                None => String::new(),
            },
        );
        kv(&mut out, "來源", i.lyric_from.clone());
        if let Some(l) = &i.lyric {
            let has: Vec<String> = [
                (l.reading, "讀音"),
                (l.translation, "翻譯"),
                (l.romanization, "羅馬字"),
                (l.simultaneous, "同時歌詞"),
            ]
            .into_iter()
            .filter(|(on, _)| *on)
            .map(|(_, name)| tr(name))
            .collect();
            kv(&mut out, "內容", join(&has));
        }
    }
    if detail >= 2 {
        if let Some(f) = i.lyric.as_ref().and_then(|l| l.format.as_deref()) {
            kv(&mut out, "歌詞格式", crate::codes::format_name(f));
        }
        if let Some(p) = &i.lyric_path {
            kv(&mut out, "歌詞檔", p.display().to_string());
        }
        sec(&mut out, "檔案");
        let codec = t.codec.as_deref().unwrap_or_default();
        let lossless = matches!(codec, "flac" | "alac" | "wavpack") || codec.starts_with("pcm");
        kv(
            &mut out,
            "格式",
            if codec.is_empty() {
                String::new()
            } else if lossless {
                format!("{}（{}）", codec.to_ascii_uppercase(), tr("無損"))
            } else {
                codec.to_ascii_uppercase()
            },
        );
        // 位元速率：檔案大小÷長度（含標籤，算平均；標出「平均」）
        if let (Some(size), Some(ms)) = (i.size, t.duration_ms.or(i.length_ms))
            && ms > 0
        {
            let kbps = size.saturating_mul(8) / ms;
            kv(
                &mut out,
                "位元速率",
                format!("{} kbps（{}）", thousands(kbps), tr("平均")),
            );
        }
        if let Some(r) = t.sample_rate {
            let khz = f64::from(r) / 1000.0;
            kv(
                &mut out,
                "取樣率",
                if r % 1000 == 0 {
                    format!("{} kHz", r / 1000)
                } else {
                    format!("{khz:.1} kHz")
                },
            );
        }
        if let Some(b) = t.bits {
            kv(&mut out, "位元深度", format!("{b} bit"));
        }
        if let Some(c) = t.channels {
            kv(
                &mut out,
                "聲道",
                match c {
                    1 => format!("1（{}）", tr("單聲道")),
                    2 => format!("2（{}）", tr("立體聲")),
                    n => n.to_string(),
                },
            );
        }
        let rg = [
            t.replaygain_track
                .as_ref()
                .map(|g| format!("{} {g}", tr("曲目"))),
            t.replaygain_album
                .as_ref()
                .map(|g| format!("{} {g}", tr("專輯"))),
        ];
        kv(
            &mut out,
            "ReplayGain",
            rg.into_iter().flatten().collect::<Vec<_>>().join("・"),
        );
        kv(&mut out, "標籤", join(&t.tag_formats));
        if let Some(sz) = i.size {
            kv(
                &mut out,
                "大小",
                format!("{:.1} MB", sz as f64 / 1_048_576.0),
            );
        }
        if let Some(p) = &i.path {
            kv(&mut out, "路徑", p.display().to_string());
        }
        kv(&mut out, "修改時間", i.modified.clone());
        kv(&mut out, "出版", join(&t.label));
        kv(&mut out, "版權", join(&t.copyright));
        kv(&mut out, "ISRC", join(&t.isrc));
        if let Some(b) = t.bpm {
            kv(&mut out, "BPM", b.to_string());
        }
        kv(&mut out, "註解", join(&t.comment));
    }
    // 沒有內容的小標題拿掉
    let mut rows: Vec<InfoRow> = Vec::new();
    for (k, r) in out.iter().enumerate() {
        if !r.section.is_empty() && out.get(k + 1).is_none_or(|n| !n.section.is_empty()) {
            continue;
        }
        rows.push(r.clone());
    }
    if level == 3 {
        // 自訂：勾了的欄位、順序照分區（FIELDS 的順序）、不分小標題
        return FIELDS
            .iter()
            .filter(|(k, l, _)| !l.is_empty() && custom.iter().any(|c| c == k))
            .filter_map(|(_, l, _)| rows.iter().find(|r| r.label == *l).cloned())
            .collect();
    }
    rows
}

fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (k, c) in s.chars().enumerate() {
        if k > 0 && (s.len() - k).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn custom_fields_keep_section_order_and_at_least_one() {
        use super::{FIELDS, InfoInput, custom_keys, info_rows_with, label_of, toggle_custom};
        // 每個鍵都有標籤、標籤不重複
        let mut labels: Vec<&str> = FIELDS.iter().map(|(_, l, _)| *l).collect();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), FIELDS.len());
        assert_eq!(label_of("composer"), Some("作曲"));
        assert_eq!(label_of("nope"), None);
        // 記住的：不認得與重複的拿掉；空的用預設五欄
        let k = custom_keys(&[
            "album".into(),
            "nope".into(),
            "album".into(),
            "title".into(),
        ]);
        assert_eq!(k, ["album", "title"]);
        assert_eq!(custom_keys(&[]).len(), 5);
        // 至少留一欄
        let mut one = vec!["title".to_string()];
        assert!(!toggle_custom(&mut one, "title"));
        assert!(toggle_custom(&mut one, "album"));
        assert!(toggle_custom(&mut one, "title"));
        assert_eq!(one, ["album"]);
        // 列出來的順序照分區（專輯在曲名後面），不照勾的先後
        let mut i = InfoInput::default();
        i.tags.title = vec!["曲 A".into()];
        i.tags.album = vec!["專輯".into()];
        let id = |s: &str| s.to_string();
        let rows = info_rows_with(&i, 3, &id, &["album".into(), "title".into()]);
        let got: Vec<&str> = rows.iter().map(|r| r.label).collect();
        assert_eq!(got, ["曲名", "專輯"]);
    }

    #[test]
    fn info_rows_follow_the_levels_and_skip_empty_fields() {
        use super::{InfoInput, info_rows};
        use crate::player::Sync;
        let id = |s: &str| s.to_string();
        let mut i = InfoInput::default();
        i.tags.title = vec!["曲 A".into()];
        i.tags.artist = vec!["甲".into(), "乙".into()];
        i.tags.album_artist = vec!["甲".into(), "乙".into()];
        i.tags.album = vec!["專輯".into()];
        i.tags.composer = vec!["丙".into()];
        i.tags.track = Some(1);
        i.tags.track_total = Some(12);
        i.tags.codec = Some("flac".into());
        i.tags.sample_rate = Some(44_100);
        i.tags.bits = Some(24);
        i.tags.channels = Some(2);
        i.tags.duration_ms = Some(240_000);
        i.size = Some(36_420_000);
        i.sync = Some(Sync::Word);
        i.lyric_from = "音檔旁".into();
        i.lyric = Some(crate::player::LyricFacts {
            sync: Sync::Word,
            format: Some("a2".into()),
            reading: true,
            translation: true,
            romanization: false,
            simultaneous: false,
        });
        i.lyric_path = Some("曲 A.lrc".into());
        i.modified = "2000/1/1 上午 12:00".into();
        let labels = |lv: i32| -> Vec<&'static str> {
            info_rows(&i, lv, &id)
                .iter()
                .map(|r| {
                    if r.section.is_empty() {
                        r.label
                    } else {
                        r.section
                    }
                })
                .collect()
        };
        // 基本：專輯演出者和演出者相同只列一個；多個值用「、」
        assert_eq!(labels(0), ["曲目", "曲名", "演出者", "專輯"]);
        assert_eq!(info_rows(&i, 0, &id)[2].value, "甲、乙");
        // 中等：沒有作詞、編曲、年份、類型的就不列
        assert_eq!(
            labels(1),
            [
                "曲目",
                "曲名",
                "演出者",
                "專輯",
                "作曲",
                "曲目編號",
                "長度",
                "歌詞",
                "同步",
                "來源",
                "內容"
            ]
        );
        let d = info_rows(&i, 2, &id);
        let v = |l: &str| d.iter().find(|r| r.label == l).map(|r| r.value.clone());
        assert_eq!(v("曲目編號").as_deref(), Some("1／12"));
        assert_eq!(v("格式").as_deref(), Some("FLAC（無損）"));
        assert_eq!(v("取樣率").as_deref(), Some("44.1 kHz"));
        assert_eq!(v("位元速率").as_deref(), Some("1,214 kbps（平均）"));
        assert_eq!(v("聲道").as_deref(), Some("2（立體聲）"));
        assert_eq!(v("標籤"), None);
        // 歌詞：有什麼、哪一種格式、哪一個檔；音檔的修改時間
        assert_eq!(v("內容").as_deref(), Some("讀音、翻譯"));
        assert_eq!(v("歌詞格式").as_deref(), Some("A2 LRC"));
        assert_eq!(v("歌詞檔").as_deref(), Some("曲 A.lrc"));
        assert_eq!(v("修改時間").as_deref(), Some("2000/1/1 上午 12:00"));
        // 自訂：照預設的五個、不分小標題
        assert_eq!(labels(3), ["曲名", "演出者", "作曲", "同步", "格式"]);
        // 什麼都沒有：只剩空的，不留小標題
        assert!(info_rows(&InfoInput::default(), 2, &id).is_empty());
    }
}
