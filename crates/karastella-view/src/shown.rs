//! 桌面歌詞「顯示哪些東西」的設定 → 核心的顯示選項（[`karastella_core::display::Options`]）。
//!
//! Qt 版在 Python 裡組（`apps/karastella_lyrics/app.py` 的 `DEFAULTS` 與建顯示時間軸那一段、`render/style.py` 的
//! `line_flow`、`render/hints.py`）；這裡是同一套規則的 Rust 版：讀不懂的值照內建預設（PV-79、PV-84、PV-108）。
//! 提示文字照介面語言造句：呼叫端給 `tr`（繁中原文 → 介面語言），這一層不碰翻譯。

use std::collections::BTreeMap;

use karastella_core::display::{Flow, Hints, Options, pick_translation};
use karastella_core::edit::session::StallOptions;
use karastella_core::fontrun::Cjk;
use karastella_core::ir::{Document, Id};
use karastella_core::project::ReadingDisplay;
use karastella_core::settings::{Layer, Settings, Value};
use karastella_core::time::TimeContext;

/// 前奏倒數門檻的上限（600 秒；PV-84）。
pub const COUNTDOWN_MAX_MS: i64 = 600_000;
/// 間奏的門檻（毫秒）：範圍與預設（PV-108）。
pub const GAP_MIN_MS: i64 = 1_000;
pub const GAP_MAX_MS: i64 = 600_000;
pub const DEFAULT_GAP_MS: i64 = 5_000;
/// 自訂提示文字最多幾個字（和核心的 `MAX_HINT_CHARS` 一樣）。
pub const CUSTOM_MAX: usize = 40;

/// 前奏、間奏、尾奏的提示（`[overlay] interlude_hint`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HintKind {
    /// ♪（預設）
    Note,
    /// 前奏／間奏／尾奏
    Position,
    /// 鼓勵標語
    Cheer,
    /// 仿 KTV 的標語：新名稱的意象，官方建置句尾署名
    Slogan,
    /// 仿 KTV 的標語：不帶名稱
    SloganPlain,
    /// `interlude_hint_text`（可放 `{title}`、`{artist}`）
    Custom,
    /// 不顯示
    None,
}

impl HintKind {
    fn parse(s: &str) -> HintKind {
        match s {
            "position" => HintKind::Position,
            "cheer" => HintKind::Cheer,
            "slogan" => HintKind::Slogan,
            "slogan_plain" => HintKind::SloganPlain,
            "custom" => HintKind::Custom,
            "none" => HintKind::None,
            _ => HintKind::Note,
        }
    }
}

/// 設定裡和「顯示哪些東西」有關的值（已照值域與預設整理好）。
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    /// 製作資訊名牌的樣式（`[overlay] credit_style`：`plate`｜`caption`｜`text`）。
    pub credit_style: String,
    pub reading: ReadingDisplay,
    pub simultaneous: bool,
    pub romanization: bool,
    pub translation_visible: bool,
    pub translation_track: String,
    /// `translation_fallback` 不是 `none`：指定的翻譯軌找不到時用第一個。
    pub translation_fallback_first: bool,
    pub cjk_default: Cjk,
    /// 前奏倒數的門檻；None＝不顯示。
    pub countdown_ms: Option<i64>,
    pub flow: Flow,
    pub lines: usize,
    pub interlude_gap_ms: i64,
    pub hint: HintKind,
    pub hint_text: String,
    /// `[timing] last_word_cap_ms`。
    pub cap_ms: i64,
    /// `[timing] stall_untagged_safe_render`（預設開）與它的提前量、促音。
    pub stall: Option<StallOptions>,
    /// 演唱者的標示（singer-display §4；`[overlay] singer_*`、`[overlay.singer_colors]`）。
    pub singers: karastella_core::display::Singers,
}

/// 固定的鍵（例：`[timing]`）存成「表.鍵」；開放的表格（`[overlay]`）整張存在表名底下。
fn get<'a>(layer: Option<&'a Layer>, table: &str, key: &str) -> Option<&'a Value> {
    let layer = layer?;
    layer
        .get(&[table, key])
        .or_else(|| match layer.get(&[table]) {
            Some(Value::Table(t)) => t.get(key),
            _ => None,
        })
}

fn boolean(v: Option<&Value>, default: bool) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        _ => default,
    }
}

fn string<'a>(v: Option<&'a Value>, default: &'a str) -> &'a str {
    match v {
        Some(Value::Str(s)) => s,
        _ => default,
    }
}

/// 整數（浮點數也收，取整數部分；Qt 版 `int(v)`）。布林不算。
fn number(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Int(i)) => Some(*i as f64),
        Some(Value::Float(f)) if f.is_finite() => Some(*f),
        _ => None,
    }
}

impl Shown {
    /// `layer`：你的設定檔（`karastella.toml` 讀進來的那一層）；None＝全用內建預設。
    pub fn from_settings(layer: Option<&Layer>) -> Shown {
        let ov = |k: &str| get(layer, "overlay", k);
        let reading = match string(ov("reading_display"), "ruby") {
            "none" => ReadingDisplay::None,
            "dual" => ReadingDisplay::DualLine,
            _ => ReadingDisplay::Ruby,
        };
        let countdown_ms = match number(ov("intro_countdown_ms")) {
            None if ov("intro_countdown_ms").is_none() => Some(5_000),
            Some(v) if v > 0.0 && v <= COUNTDOWN_MAX_MS as f64 => Some(v as i64),
            _ => None,
        };
        let lines = match ov("lines_shown") {
            Some(Value::Int(n)) if (2..=4).contains(n) => *n as usize,
            _ => 2,
        };
        let interlude_gap_ms = gap(number(ov("interlude_gap_ms"))).unwrap_or(DEFAULT_GAP_MS);
        let tm = |k: &str| get(layer, "timing", k);
        let cap_ms = layer.map_or_else(
            || Settings::default().last_word_cap_ms,
            |l| Settings::resolve(&[l]).last_word_cap_ms,
        );
        let offset_ms = match tm("stall_autofill_offset_ms") {
            Some(Value::Int(n)) if *n != 0 => *n,
            _ => 75,
        };
        let stall = boolean(tm("stall_untagged_safe_render"), true).then_some(StallOptions {
            offset_ms,
            space: true,
            symbol: true,
            sokuon: boolean(tm("stall_include_sokuon"), false),
        });
        let singers = singers_from(layer);
        Shown {
            credit_style: match string(ov("credit_style"), "plate") {
                s @ ("plate" | "caption" | "text") => s.to_string(),
                _ => "plate".to_string(),
            },
            singers,
            reading,
            simultaneous: boolean(ov("simultaneous"), true),
            romanization: boolean(ov("romaji"), true),
            translation_visible: boolean(ov("translation_visible"), true),
            translation_track: string(ov("translation_track"), "auto").to_string(),
            translation_fallback_first: string(ov("translation_fallback"), "first") != "none",
            cjk_default: Cjk::parse_setting(string(ov("cjk_default"), "ja")).unwrap_or(Cjk::Ja),
            countdown_ms,
            flow: Flow::parse_setting(string(ov("line_flow"), "scroll")).unwrap_or_default(),
            lines,
            interlude_gap_ms,
            hint: HintKind::parse(string(ov("interlude_hint"), "note")),
            hint_text: string(ov("interlude_hint_text"), "").to_string(),
            cap_ms,
            stall,
        }
    }

    /// 核心的顯示選項。`duration_ms`：音檔長度（播放器給的；None＝照歌詞推算）；`song_cjk`、`song_gap_ms`：這一首記住的
    /// 「漢字當作」與間奏門檻；`hints`：[`hint_texts`] 造好的提示；`interlude_marks`：這一首的空白行標記。
    pub fn options(
        &self,
        doc: &Document,
        duration_ms: Option<i64>,
        song_cjk: Option<Cjk>,
        song_gap_ms: Option<i64>,
        hints: Hints,
        interlude_marks: BTreeMap<Id, bool>,
    ) -> Options {
        let cap = if self.cap_ms > 0 {
            self.cap_ms
        } else {
            TimeContext::DEFAULT_CAP_MS
        };
        let ctx = match duration_ms {
            Some(d) => TimeContext::with_audio(d).with_cap(cap),
            None => TimeContext::without_audio(doc).with_cap(cap),
        };
        Options {
            ctx,
            hidden: Default::default(),
            reading: self.reading,
            simultaneous: self.simultaneous,
            romanization: self.romanization,
            translations: pick_translation(
                doc,
                self.translation_visible,
                &self.translation_track,
                self.translation_fallback_first,
            ),
            song_cjk,
            cjk_default: self.cjk_default,
            countdown_gap_ms: self.countdown_ms,
            stall: self.stall,
            flow: self.flow,
            lines: self.lines,
            interlude_gap_ms: song_gap_ms
                .and_then(|g| gap(Some(g as f64)))
                .unwrap_or(self.interlude_gap_ms),
            hints,
            interlude_marks,
            singers: Some(self.singers.clone()),
            credits: self.credit_style != "text",
        }
    }
}

/// 演唱者標示的設定（singer-display §4、settings §8.14）：`singer_style`、`singer_single`、`singer_plates`、
/// `singer_chorus_color`、`[overlay.singer_colors]`；第一位的顏色是你的已唱色（`sweep_colors.sung`，沒設用內建）。
pub fn singers_from(layer: Option<&Layer>) -> karastella_core::display::Singers {
    use karastella_core::display::singers::{hex, name_key};
    let ov = |k: &str| get(layer, "overlay", k);
    let mut o = karastella_core::display::Singers {
        style: karastella_core::display::SingerStyle::from_key(match ov("singer_style") {
            Some(Value::Str(s)) => Some(s.as_str()),
            _ => None,
        }),
        single: boolean(ov("singer_single"), false),
        merged: string(ov("singer_plates"), "stack") == "merged",
        ..Default::default()
    };
    if let Some(c) = match ov("singer_chorus_color") {
        Some(Value::Str(s)) => hex(s),
        _ => None,
    } {
        o.chorus = c;
    }
    // 樣式包設的色盤（沒設時用內建的）
    if let Some(Value::List(v)) = ov("singer_palette") {
        let palette: Vec<String> = v
            .iter()
            .filter_map(|c| match c {
                Value::Str(s) => hex(s),
                _ => None,
            })
            .collect();
        if !palette.is_empty() {
            o.palette = palette;
        }
    }
    let sung = match ov("sweep_colors") {
        Some(Value::Table(t)) => match t.get("sung") {
            Some(Value::Str(s)) => hex(s),
            _ => None,
        },
        _ => None,
    };
    o.first = sung.unwrap_or_else(|| crate::style::KTV_SUNG.to_ascii_lowercase());
    if let Some(Value::Table(t)) = ov("singer_colors") {
        for (name, v) in t {
            if let Value::Str(c) = v
                && let Some(c) = hex(c)
            {
                o.table.insert(name_key(name), c);
            }
        }
    }
    o
}

/// 播放器預設偏移：和實際聲音比量到的「播放器回報的位置比聽到的早多少」（毫秒）。
pub const PLAYER_OFFSETS: [(&str, i64); 4] =
    [("fb2k", 9), ("vlc", 55), ("winamp", -2), ("aimp", 240)];
/// Linux 桌面環境報告的播放器（PV-571）。VLC 在 Linux 上量到的和上面那一個相同。
pub const DESKTOP_OFFSETS: [(&str, i64); 2] = [("rhythmbox", 7), ("elisa", 64)];

/// 外掛報的播放器代號 → 畫面上寫的名稱（不認得的照原樣）。
#[must_use]
pub fn player_name(id: &str) -> &str {
    match id {
        "fb2k" => "foobar2000",
        "vlc" => "VLC",
        "winamp" => "Winamp",
        "aimp" => "AIMP",
        "rhythmbox" => "Rhythmbox",
        "elisa" => "Elisa",
        x => x,
    }
}

/// 歌詞實際出現的時間要加的（正值＝延後；Qt 版 `total_offset`）：全域 `[overlay] offset_ms`＋播放器偏移（你在
/// `[overlay.player_offsets]` 設了就用你的，否則用 [`PLAYER_OFFSETS`]）＋本首微調。讀不懂的值當 0（播放器的照預設）。
pub fn total_offset(layer: Option<&Layer>, player: Option<&str>, adjust_ms: i64) -> i64 {
    let int = |v: Option<&Value>| match v {
        Some(Value::Int(i)) => Some(*i),
        Some(Value::Float(f)) if f.is_finite() => Some(*f as i64),
        _ => None,
    };
    let glob = int(get(layer, "overlay", "offset_ms")).unwrap_or(0);
    let player_ms = player.map_or(0, |p| {
        let mine = match get(layer, "overlay", "player_offsets") {
            Some(Value::Table(t)) => int(t.get(p)),
            _ => None,
        };
        mine.unwrap_or_else(|| {
            PLAYER_OFFSETS
                .iter()
                .chain(&DESKTOP_OFFSETS)
                .find(|(n, _)| *n == p)
                .map_or(0, |(_, ms)| *ms)
        })
    });
    glob + player_ms + adjust_ms
}

fn gap(v: Option<f64>) -> Option<i64> {
    v.filter(|g| (GAP_MIN_MS as f64..=GAP_MAX_MS as f64).contains(g))
        .map(|g| g as i64)
}

/// 自訂文字：換掉 `{title}`、`{artist}`，控制字元當空白、收成一行、截到上限（外部文字只當純文字）。
fn fill(text: &str, title: &str, artist: &str) -> String {
    let s = text.replace("{title}", title).replace("{artist}", artist);
    let spaced: String = s
        .chars()
        .map(|c| {
            let u = c as u32;
            if u < 32 || (0x7F..0xA0).contains(&u) {
                ' '
            } else {
                c
            }
        })
        .collect();
    spaced
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(CUSTOM_MAX)
        .collect()
}

/// 仿 KTV 標語：新名稱意象的那一組（Qt 版 `hints.slogans`；第一句當前奏、最後一句當尾奏）
const SLOGANS_STAR: [&str; 4] = [
    "星光一閃，歌聲接上",
    "歌聲稍歇，星光正亮",
    "下一句，換你發光",
    "字字如星，句句閃亮",
];
/// 仿 KTV 標語：不帶名稱的那一組（Qt 版 `hints.slogans_plain`）
const SLOGANS_PLAIN: [&str; 4] = [
    "千言萬語，一字一拍",
    "翻開歌詞的下一頁",
    "一字不漏，準時開唱",
    "字字有時，句句入耳",
];

/// 前奏、間奏、尾奏的提示文字（Qt 版 `hints.texts`）。`tr`：繁中原文 → 介面語言（情境 `InterludeHint`）。
pub fn hint_texts(
    kind: HintKind,
    custom: &str,
    title: &str,
    artist: &str,
    tr: &dyn Fn(&str) -> String,
) -> Hints {
    let one = |s: String| vec![s];
    let note = tr("♪");
    match kind {
        HintKind::None => Hints::default(),
        HintKind::Position => Hints {
            intro: one(tr("前奏")),
            interlude: one(tr("間奏")),
            outro: one(tr("尾奏")),
        },
        HintKind::Cheer => Hints {
            intro: one(tr("準備好了嗎？")),
            interlude: vec![
                tr("請掌聲鼓勵！"),
                tr("休息一下，喝口水"),
                tr("大家一起來！"),
            ],
            outro: one(tr("謝謝收聽！")),
        },
        HintKind::Slogan | HintKind::SloganPlain => {
            let s: Vec<String> = if kind == HintKind::Slogan {
                let sign = if karastella_core::brand::official() {
                    tr("——歌籟")
                } else {
                    String::new()
                };
                SLOGANS_STAR.iter().map(|x| tr(x) + &sign).collect()
            } else {
                SLOGANS_PLAIN.iter().map(|x| tr(x)).collect()
            };
            Hints {
                intro: one(s[0].clone()),
                interlude: s.clone(),
                outro: one(s[s.len() - 1].clone()),
            }
        }
        HintKind::Custom if !fill(custom, title, artist).is_empty() => {
            let t = fill(custom, title, artist);
            Hints {
                intro: one(t.clone()),
                interlude: one(t.clone()),
                outro: one(t),
            }
        }
        _ => Hints {
            intro: one(note.clone()),
            interlude: one(note.clone()),
            outro: one(note),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use karastella_core::settings::parse_global;

    fn shown(toml: &str) -> Shown {
        Shown::from_settings(Some(&parse_global(toml.as_bytes()).layer))
    }

    #[test]
    fn defaults_follow_the_qt_version() {
        let s = Shown::from_settings(None);
        assert_eq!(s.reading, ReadingDisplay::Ruby);
        assert!(s.simultaneous && s.romanization && s.translation_visible);
        assert_eq!(s.translation_track, "auto");
        assert!(s.translation_fallback_first);
        assert_eq!(s.cjk_default, Cjk::Ja);
        assert_eq!(s.countdown_ms, Some(5_000));
        assert_eq!((s.flow, s.lines), (Flow::Scroll, 2));
        assert_eq!(s.interlude_gap_ms, DEFAULT_GAP_MS);
        assert_eq!(s.hint, HintKind::Note);
        assert_eq!(s.stall.map(|x| (x.offset_ms, x.sokuon)), Some((75, false)));
        assert_eq!(s.cap_ms, Settings::default().last_word_cap_ms);
    }

    #[test]
    fn your_values_and_out_of_range_ones() {
        let s = shown(
            "[overlay]\nreading_display = \"dual\"\nromaji = false\nintro_countdown_ms = 0\nline_flow = \"slots\"\nlines_shown = 4\ninterlude_gap_ms = 999\ninterlude_hint = \"cheer\"\ncjk_default = \"zh-Hant\"\n[timing]\nstall_untagged_safe_render = false\n",
        );
        assert_eq!(s.reading, ReadingDisplay::DualLine);
        assert!(!s.romanization);
        // 0＝不顯示倒數；間奏門檻超出範圍照預設
        assert_eq!(s.countdown_ms, None);
        assert_eq!((s.flow, s.lines), (Flow::Slots, 4));
        assert_eq!(s.interlude_gap_ms, DEFAULT_GAP_MS);
        assert_eq!(s.hint, HintKind::Cheer);
        assert_eq!(s.cjk_default, Cjk::ZhHant);
        assert!(s.stall.is_none());
        // 行數超出 2～4 照預設；讀音方式不認得照 ruby
        let s = shown("[overlay]\nlines_shown = 9\nreading_display = \"dual_line\"\n");
        assert_eq!((s.lines, s.reading), (2, ReadingDisplay::Ruby));
    }

    #[test]
    fn offsets_add_up_like_the_qt_version() {
        assert_eq!(total_offset(None, Some("aimp"), 0), 240);
        assert_eq!(total_offset(None, Some("elisa"), 0), 64);
        assert_eq!(total_offset(None, Some("fake"), 0), 0);
        assert_eq!(total_offset(None, None, 30), 30);
        let l = parse_global(
            b"[overlay]
offset_ms = 100
[overlay.player_offsets]
vlc = 10
",
        )
        .layer;
        assert_eq!(total_offset(Some(&l), Some("vlc"), -5), 105);
        assert_eq!(total_offset(Some(&l), Some("fb2k"), 0), 109);
    }

    #[test]
    fn hint_texts_by_kind() {
        let id = |s: &str| s.to_string();
        let h = hint_texts(HintKind::Position, "", "", "", &id);
        assert_eq!((h.intro, h.outro), (vec![id("前奏")], vec![id("尾奏")]));
        assert_eq!(
            hint_texts(HintKind::None, "", "", "", &id),
            Hints::default()
        );
        let h = hint_texts(HintKind::Slogan, "", "", "", &id);
        assert_eq!(h.interlude.len(), 4);
        assert_eq!(h.outro, vec![h.interlude[3].clone()]);
        // 署名只在官方建置（測試是開發版：不署名）
        assert_eq!(h.intro, vec![id(SLOGANS_STAR[0])]);
        let p = hint_texts(HintKind::parse("slogan_plain"), "", "", "", &id);
        assert_eq!(p.interlude, SLOGANS_PLAIN.map(id).to_vec());
        assert!(p.interlude.iter().all(|s| !s.contains("歌籟")));
        // 自訂：換曲名與演唱者、控制字元變空白、收成一行、截到 40 字；空的照 ♪
        let h = hint_texts(HintKind::Custom, " {title}\n／ {artist} ", "歌", "人", &id);
        assert_eq!(h.intro, vec![id("歌 ／ 人")]);
        let long = "あ".repeat(50);
        let h = hint_texts(HintKind::Custom, &long, "", "", &id);
        assert_eq!(h.intro[0].chars().count(), CUSTOM_MAX);
        let h = hint_texts(HintKind::Custom, "  ", "", "", &id);
        assert_eq!(h.intro, vec![id("♪")]);
    }
}
