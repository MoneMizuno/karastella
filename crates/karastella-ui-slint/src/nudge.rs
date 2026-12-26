//! 桌面歌詞的時間微調（design/offset-nudge §4、§5.1；Qt 版 `apps/karastella_lyrics/nudge.py`）：
//! Rust 版電腦的桌面歌詞與 Android 的浮動歌詞共用。
//!
//! - 互動模式外框右上角一小組：目前值、−、＋（每次 [`STEP_MS`]，按住連續）、對齊…；一般的透明 KTV 什麼都不多畫。
//! - 點目前值在下面展開一排：±10 細修、歸零、記住這首、加到全域（Qt 版是彈出的小選單；Rust 版的歌詞視窗太矮、
//!   彈出的會被切，PV-481）。
//! - 點一下對齊：第一下準備、第二下（「按下去」）就是那一刻；全域熱鍵「對齊」一次到位（核心 `Display::align_offset`）。
//! - 每次改了在那一組下面浮出提示約 1.5 秒。
//!
//! 這裡只管畫面的狀態與字；微調值、記住這首、全域偏移由各自的事件迴圈（`players.rs`、`android_overlay.rs`）處理。

use karastella_view::present::AlignMiss;

/// −／＋ 一次的量。
pub const STEP_MS: i64 = 50;
/// ±10 細修。
pub const FINE_MS: i64 = 10;
/// 提示停留多久（毫秒）。
pub const TOAST_MS: f64 = 1500.0;

fn t(src: &str) -> String {
    crate::tc("Lyrics", "", src)
}

/// 「+120」「−80」「0」（負號用 U+2212，和選單的寫法一樣）。
#[must_use]
pub fn signed(ms: i64) -> String {
    match ms {
        m if m > 0 => format!("+{m}"),
        m if m < 0 => format!("\u{2212}{}", -m),
        _ => "0".into(),
    }
}

/// 改了之後的提示：「微調 +120 ms（全域 +50 ms）」（全域＝總偏移扣掉本首微調）。
#[must_use]
pub fn changed_text(adjust: i64, base: i64) -> String {
    t("微調 {0} ms（全域 {1} ms）")
        .replace("{0}", &signed(adjust))
        .replace("{1}", &signed(base))
}

/// 對齊的結果：好了寫新的微調值，沒改寫原因。
#[must_use]
pub fn align_text(r: Result<i64, AlignMiss>) -> String {
    match r {
        Ok(adjust) => t("已對齊：微調 {0} ms").replace("{0}", &signed(adjust)),
        Err(AlignMiss::NoLyrics) => t("沒有播放中的歌詞，未變更"),
        Err(AlignMiss::NoLine) => t("附近沒有句子的開頭，未變更（請在句子開始演唱的瞬間按下）"),
    }
}

#[must_use]
pub fn remember_text(on: bool, adjust: i64) -> String {
    if on {
        t("已記住：此曲下次播放時微調 {0} ms").replace("{0}", &signed(adjust))
    } else {
        t("不再記住這首的微調")
    }
}

#[must_use]
pub fn global_text(glob: i64) -> String {
    t("已加到全域偏移：全域 {0} ms").replace("{0}", &signed(glob))
}

/// 「微調的說明…」的標題與內文（Qt 版 `Nudge.help` 同四段）。
#[must_use]
pub fn help_text() -> (String, String) {
    (
        t("時間微調"),
        [
            t("微調僅影響歌詞出現的時間（正值＝歌詞延後），不會修改歌詞檔。"),
            t("−／＋ 每次 50 ms，按住可連續調整；小選單提供 ±10 ms 細調。換曲時歸零，除非已選取「記住這首的微調」。"),
            // 手機與平板沒有熱鍵的設定頁
            if cfg!(target_os = "android") {
                t("按一下對齊：按「對齊…」後，在下一句開始演唱的瞬間按「按下去」，即依該時刻對齊。")
            } else {
                t("按一下對齊：按「對齊…」後，在下一句開始演唱的瞬間按「按下去」，即依該時刻對齊。也可以在「設定 ▸ 熱鍵」指定「對齊」的熱鍵。")
            },
            t("所有歌曲的偏移量都相同時（例：更換藍牙耳機後），請使用「把這個值加到全域偏移」。"),
        ]
        .join("\n\n"),
    )
}

/// 畫面上那一組的狀態。
#[derive(Default)]
pub struct Nudge {
    /// 按過「對齊…」、等第二下
    pub aligning: bool,
    /// 目前值下面那一排展開著
    pub more: bool,
    /// 提示與它到什麼時候（單調時鐘的毫秒；None＝一直顯示到下一次改，準備對齊時）
    toast: Option<(String, Option<f64>)>,
}

impl Nudge {
    pub fn toast(&mut self, text: String, now: f64) {
        self.toast = Some((text, Some(now + TOAST_MS)));
    }

    /// 第一下「對齊…」：準備好，提示一直顯示到第二下。
    pub fn arm(&mut self) {
        self.aligning = true;
        self.toast = Some((t("請在下一句開始演唱的瞬間按「按下去」"), None));
    }

    /// 結束互動模式、換曲：取消準備中的對齊、收起展開的那一排與提示。
    pub fn reset(&mut self) {
        self.aligning = false;
        self.more = false;
        self.toast = None;
    }

    /// 把狀態放到畫面上（每一格；沒變的不設）。
    pub fn show(&mut self, ui: &crate::LyricsView, adjust: i64, remembered: bool, now: f64) {
        if self
            .toast
            .as_ref()
            .and_then(|x| x.1)
            .is_some_and(|until| now >= until)
        {
            self.toast = None;
        }
        let text = t("微調 {0} ms").replace("{0}", &signed(adjust));
        if ui.get_nudge_text() != text.as_str() {
            ui.set_nudge_text(text.into());
        }
        let align = t(if self.aligning {
            "按下去"
        } else {
            "對齊…"
        });
        if ui.get_nudge_align_text() != align.as_str() {
            ui.set_nudge_align_text(align.into());
        }
        ui.set_nudge_aligning(self.aligning);
        ui.set_nudge_more(self.more);
        ui.set_nudge_remembered(remembered);
        let toast = self.toast.as_ref().map_or("", |x| x.0.as_str());
        if ui.get_nudge_toast() != toast {
            ui.set_nudge_toast(toast.into());
        }
        use slint::Model;
        if ui.get_nudge_labels().row_count() == 0 {
            ui.set_nudge_labels(slint::ModelRc::new(slint::VecModel::from(
                [
                    format!("\u{2212}{FINE_MS} ms"),
                    format!("+{FINE_MS} ms"),
                    crate::tc("LyricsMenu", "lyrics.adjust.reset", "歸零(&0)"),
                    crate::tc("LyricsMenu", "lyrics.adjust.remember", "記住這首的微調(&S)"),
                    crate::tc(
                        "LyricsMenu",
                        "lyrics.adjust.toGlobal",
                        "把這個值加到全域偏移(&G)",
                    ),
                ]
                .into_iter()
                .map(|s| slint::SharedString::from(strip_mnemonic(&s)))
                .collect::<Vec<_>>(),
            )));
        }
    }
}

/// 拿掉選單字的助記符（「歸零(&0)」→「歸零」、「&Tap to Align」→「Tap to Align」）：展開的那一排是按鈕，不是選單。
#[must_use]
pub fn strip_mnemonic(s: &str) -> String {
    let mut out = s.to_string();
    if let Some(i) = out.rfind("(&")
        && out[i..].ends_with(')')
        && out[i..].chars().count() == 4
    {
        out.truncate(i);
    }
    out.replace("&&", "\u{0}")
        .replace('&', "")
        .replace('\u{0}', "&")
        .trim_end()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_and_mnemonics() {
        assert_eq!(signed(120), "+120");
        assert_eq!(signed(-80), "\u{2212}80");
        assert_eq!(signed(0), "0");
        assert_eq!(strip_mnemonic("歸零(&0)"), "歸零");
        assert_eq!(strip_mnemonic("記住這首的微調(&S)"), "記住這首的微調");
        assert_eq!(
            strip_mnemonic("Add to &Global Offset"),
            "Add to Global Offset"
        );
        assert_eq!(strip_mnemonic("R&&B"), "R&B");
    }
}
