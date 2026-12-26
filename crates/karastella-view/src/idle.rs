//! 沒有歌詞時桌面歌詞顯示什麼（lyrics-ui §5；Qt 版 `apps/karastella_lyrics/app.py` 的 `idle_view`、`no_lyrics_view`、
//! `stopped_view`、`closed_view` 與 `one_line`）。
//!
//! - `[overlay] when_no_lyrics`：`title`（預設，淡色顯示曲名）｜`blank`（空白；剛找不到時先閃「找不到歌詞」3 秒）。
//! - `[overlay] when_player_stopped`：`idle`（預設，淡色顯示曲名）｜`hide`（空白）。
//! - `[overlay] when_player_closed`：`hide`（預設，空白）｜`idle`（空白、閒置的樣子）。
//!
//! 「找不到歌詞」這句由呼叫端照介面語言翻（`tr`）。

use karastella_core::settings::{Layer, Value};

/// 外部字串（曲名等）收成一行的上限（Qt 版 `EXTERNAL_MAX`，PV-92）。
pub const EXTERNAL_MAX: usize = 300;
/// 剛找不到歌詞時閃「找不到歌詞」多久。
pub const NOT_FOUND_FLASH_MS: u64 = 3_000;

/// 外部字串收成一行：換行與其他控制字元換成空白、連續空白當一個、太長的截斷（結尾補「…」）。
pub fn one_line(text: &str) -> String {
    let spaced: String = text
        .chars()
        .map(|c| {
            let u = c as u32;
            if u < 32 || (0x7F..0xA0).contains(&u) || c == '\u{2028}' || c == '\u{2029}' {
                ' '
            } else {
                c
            }
        })
        .collect();
    let s = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= EXTERNAL_MAX {
        s
    } else {
        let mut t: String = s.chars().take(EXTERNAL_MAX - 1).collect();
        t.push('…');
        t
    }
}

/// 檔名與路徑：雙向控制字元（可以偽裝副檔名）以看得見的符號顯示（例：〔U+202E〕；lyrics-ui §9.1、dialogs §1；
/// Qt 版 `visible_bidi`）。只影響顯示，複製與寫檔照原字串。
#[must_use]
pub fn visible_bidi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in one_line(text).chars() {
        if matches!(c, '\u{200E}' | '\u{200F}' | '\u{061C}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
        {
            out.push_str(&format!("〔U+{:04X}〕", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

/// 檔名（畫面上顯示用；[`visible_bidi`]）；沒有檔名時是整個路徑。
#[must_use]
pub fn file_label(path: &std::path::Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    visible_bidi(&name.to_string_lossy())
}

/// 要顯示的訊息：文字與是不是閒置（淡色）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub text: String,
    pub idle: bool,
    /// 顯示多久後換成空白（毫秒；None＝一直顯示）。
    pub flash_ms: Option<u64>,
}

impl View {
    fn idle(text: String) -> View {
        View {
            text,
            idle: true,
            flash_ms: None,
        }
    }
    fn blank() -> View {
        View {
            text: String::new(),
            idle: false,
            flash_ms: None,
        }
    }
}

/// 三個設定（讀不懂的照預設）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rules {
    pub no_lyrics_blank: bool,
    pub stopped_hide: bool,
    pub closed_idle: bool,
}

impl Rules {
    pub fn from_layer(layer: Option<&Layer>) -> Rules {
        let get = |k: &str| -> Option<&str> {
            match layer?.get(&["overlay"])? {
                Value::Table(t) => match t.get(k)? {
                    Value::Str(s) => Some(s.as_str()),
                    _ => None,
                },
                _ => None,
            }
        };
        Rules {
            no_lyrics_blank: get("when_no_lyrics") == Some("blank"),
            stopped_hide: get("when_player_stopped") == Some("hide"),
            closed_idle: get("when_player_closed") == Some("idle"),
        }
    }

    /// 還沒有歌詞（找的途中、剛開始）：淡色顯示曲名。
    pub fn waiting(&self, title: &str) -> View {
        View::idle(one_line(title))
    }

    /// 找不到歌詞。`flash`：剛找不到（設定是空白時先閃一下）。
    pub fn no_lyrics(&self, title: &str, flash: bool, tr: &dyn Fn(&str) -> String) -> View {
        if self.no_lyrics_blank {
            if flash {
                View {
                    text: tr("找不到歌詞"),
                    idle: false,
                    flash_ms: Some(NOT_FOUND_FLASH_MS),
                }
            } else {
                View::blank()
            }
        } else {
            View::idle(one_line(title))
        }
    }

    /// 播放器停止了。
    pub fn stopped(&self, title: &str) -> View {
        if self.stopped_hide {
            View::blank()
        } else {
            View::idle(one_line(title))
        }
    }

    /// 沒有播放中的播放器（關掉了）。
    pub fn closed(&self) -> View {
        if self.closed_idle {
            View::idle(String::new())
        } else {
            View::blank()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use karastella_core::settings::parse_global;

    fn id(s: &str) -> String {
        s.to_string()
    }

    #[test]
    fn defaults_show_the_title_and_hide_when_closed() {
        let r = Rules::from_layer(None);
        assert_eq!(r.waiting("曲\n名"), View::idle("曲 名".into()));
        assert_eq!(r.no_lyrics("曲名", true, &id), View::idle("曲名".into()));
        assert_eq!(r.stopped("曲名"), View::idle("曲名".into()));
        assert_eq!(r.closed(), View::blank());
    }

    #[test]
    fn the_other_choices() {
        let l = parse_global(
            b"[overlay]\nwhen_no_lyrics = \"blank\"\nwhen_player_stopped = \"hide\"\nwhen_player_closed = \"idle\"\n",
        )
        .layer;
        let r = Rules::from_layer(Some(&l));
        let f = r.no_lyrics("曲名", true, &id);
        assert_eq!(
            (f.text.as_str(), f.flash_ms),
            ("找不到歌詞", Some(NOT_FOUND_FLASH_MS))
        );
        assert_eq!(r.no_lyrics("曲名", false, &id), View::blank());
        assert_eq!(r.stopped("曲名"), View::blank());
        assert_eq!(r.closed(), View::idle(String::new()));
    }

    #[test]
    fn one_line_collapses_and_truncates() {
        assert_eq!(one_line("  a\tb\u{2028}c  "), "a b c");
        let long = "あ".repeat(400);
        let s = one_line(&long);
        assert_eq!(s.chars().count(), EXTERNAL_MAX);
        assert!(s.ends_with('…'));
    }
}
