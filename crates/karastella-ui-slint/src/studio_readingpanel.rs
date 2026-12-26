//! Studio Rust 版的「讀音」面板（檢視 ▸ 面板 ▸ 讀音，`view.panel.reading`；studio-ui §1.4；Qt 版
//! `apps/karastella_studio/panels.py` 的 `ReadingPanel`）。
//!
//! 常駐版的「輸入整行假名」：選取那一行的原文（唯讀）＋整行假名文字框（打字時即時試算，每個單位對到的假名與說明）＋套用，
//! 再加三個和選單同一個指令的工具按鈕（輸入ルビ…、自動對齊假名、假名行時間；能不能按照 `studio_reading::enabled`）。
//! - 試算與套用都只有一份邏輯：試算是軌的 `studio_reading::kana_preview`，套用是 `Reading::apply_kana_line`（會丟時間時先開影響預覽、
//!   一步復原；和「讀音 ▸ 輸入整行假名…」對話框同一條）。
//! - 打點模式中假名框與套用停用；沒有選取時寫「先選一行。」。
//!
//! 是主視窗右欄的「讀音」分頁（PV-406）：資料經 `StudioReadingTab` 給，
//! 「檢視 ▸ 面板 ▸ 讀音」＝切到這一頁。原文與假名用這首歌詞的字型（PV-408）。
//! 和 Qt 版不同（簡化，暫定 PV-373）：Qt 版是停靠面板；整行假名的右鍵選單（讀音 ▸）不做（選單列的「歌詞 ▸ 讀音」有同樣的指令）。

use std::rc::Rc;

use karastella_core::edit::session::Session;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

/// 三個工具按鈕：（指令 ID, 選單上的字）。
pub const TOOLS: [(&str, &str); 3] = [
    ("lyric.reading.ruby", "輸入ルビ…(&R)"),
    ("lyric.reading.autoAlign", "自動對齊假名(&A)"),
    (
        "lyric.reading.kanaTiming",
        "假名行時間：共用主行 ↔ 獨立(&T)",
    ),
];

fn tp(src: &str) -> String {
    crate::tc("Panels", "", src)
}

/// 每個單位對到的假名：有讀音的寫「原文（讀音）」，用「｜」接起來（Qt 版 `readings.units_text`）。
#[must_use]
pub fn units_text(units: &[(String, Vec<String>)]) -> String {
    units
        .iter()
        .map(|(text, readings)| {
            if readings.is_empty() {
                text.clone()
            } else {
                crate::tf("Readings", "{0}（{1}）", &[text, &readings.join("・")])
            }
        })
        .collect::<Vec<_>>()
        .join(&crate::tc("Readings", "", "｜"))
}

/// 選取那一行的原文（單位的字接起來）；沒有選取時 None。
#[must_use]
pub fn original_of(s: &Session) -> Option<String> {
    let (t, l) = s.selection().line?;
    let r = s.row_of(t, l)?;
    let v = s.row_view(r)?;
    Some(v.units.iter().map(|u| u.text.as_str()).collect())
}

/// 主視窗交給面板的東西。
pub struct Host {
    pub with_session: crate::studio_tidy::WithSession,
    /// 打點模式中（假名框與套用停用）
    pub tapping: Rc<dyn Fn() -> bool>,
    /// 軌的讀音模組（套用走它的 `apply_kana_line`）
    pub reading: Rc<crate::studio_reading::Reading>,
    /// 執行一個指令（三個工具按鈕；和按選單同一條路）
    pub command: Rc<dyn Fn(&str)>,
}

/// 右欄的第幾頁是讀音（屬性 0、讀音 1、翻譯 2、驗證 3）。
pub const TAB: i32 = 1;

/// 讀音分頁（主視窗一個；「開著」＝右欄選到這一頁）。
pub struct ReadingPanel {
    host: Host,
    ui: slint::Weak<crate::StudioWindow>,
}

impl ReadingPanel {
    pub fn new(host: Host, ui: &crate::StudioWindow) -> Rc<ReadingPanel> {
        let g = ui.global::<crate::StudioReadingTab>();
        let p = crate::plain;
        g.set_original_label(tp("原文行：").trim_end_matches(['：', ':']).into());
        // 標籤留著助記符：Alt＋K 把焦點移到整行假名的欄位（PV-502）
        g.set_kana_label(tp("整行假名(&K)：").trim_end_matches(['：', ':']).into());
        g.set_apply_text(tp("套用(&A)").into());
        g.set_tool_texts(ModelRc::new(VecModel::from(
            TOOLS
                .iter()
                .map(|(id, src)| SharedString::from(p(&crate::tc("Menu", id, src))))
                .collect::<Vec<_>>(),
        )));
        let panel = Rc::new(ReadingPanel {
            host,
            ui: ui.as_weak(),
        });
        let w = Rc::downgrade(&panel);
        g.on_edited(move |_t| {
            if let Some(p) = w.upgrade() {
                p.preview();
            }
        });
        let w = Rc::downgrade(&panel);
        g.on_apply(move || {
            if let Some(p) = w.upgrade() {
                p.apply();
            }
        });
        let w = Rc::downgrade(&panel);
        g.on_tool(move |i| {
            if let Some((p, (id, _))) = w
                .upgrade()
                .zip(usize::try_from(i).ok().and_then(|i| TOOLS.get(i)))
            {
                (p.host.command)(id);
            }
        });
        panel.refresh();
        panel
    }

    /// 對主視窗的讀音分頁做一件事（主視窗已經關掉＝什麼都不做）。
    fn tab<R: Default>(&self, f: impl FnOnce(crate::StudioReadingTab<'_>) -> R) -> R {
        self.ui
            .upgrade()
            .map(|ui| f(ui.global::<crate::StudioReadingTab>()))
            .unwrap_or_default()
    }

    /// 顯示＝右欄切到讀音這一頁（重填內容；工作區的「開著沒」由主視窗的旗標記）。
    pub fn show(&self) {
        self.refresh();
        if let Some(ui) = self.ui.upgrade() {
            ui.set_side_tab(TAB);
        }
    }

    /// 收起＝右欄正在讀音這一頁時回到屬性頁。
    pub fn hide(&self) {
        if let Some(ui) = self.ui.upgrade()
            && ui.get_side_tab() == TAB
        {
            ui.set_side_tab(0);
        }
    }

    /// 選取、文件、打點模式換了：重填原文、假名、試算與按鈕。
    pub fn refresh(&self) {
        let tapping = (self.host.tapping)();
        let mut got = None;
        let has_session = (self.host.with_session)(&mut |s: &mut Session| {
            got = Some(original_of(s).map(|o| (o, s.kana_line_text().unwrap_or_default())));
        });
        let mut font = "";
        let mut paired = false;
        (self.host.with_session)(&mut |s: &mut Session| {
            paired = crate::studio_reading::on_paired(s);
            font = s
                .selection()
                .line
                .and_then(|(t, _)| {
                    crate::studio_table::track_families(s.document())
                        .get(&t)
                        .copied()
                })
                .unwrap_or("");
        });
        self.tab(|w| w.set_font(font.into()));
        self.tab(|w| self.fill(&w, (has_session, tapping, paired), got.flatten()));
    }

    fn fill(
        &self,
        w: &crate::StudioReadingTab<'_>,
        (has_session, tapping, paired): (bool, bool, bool),
        got: Option<(String, String)>,
    ) {
        w.set_tool_enabled(ModelRc::new(VecModel::from(
            TOOLS
                .iter()
                .map(|(id, _)| crate::studio_reading::enabled(id, has_session, tapping, paired))
                .collect::<Vec<_>>(),
        )));
        match got {
            None => {
                w.set_original("".into());
                w.set_kana("".into());
                w.set_kana_enabled(false);
                w.set_can_apply(false);
                w.set_units("".into());
                w.set_warn("".into());
                w.set_note(tp("先選一行。").into());
            }
            Some((original, kana)) => {
                w.set_original(original.into());
                w.set_kana(kana.into());
                w.set_kana_enabled(!tapping);
                self.preview();
            }
        }
    }

    /// 打字時即時試算（軌的 `kana_preview`）。
    pub fn preview(&self) {
        let text = self.tab(|w| w.get_kana().to_string());
        let mut got = None;
        (self.host.with_session)(&mut |s: &mut Session| {
            got = Some(crate::studio_reading::kana_preview(s, &text));
        });
        let tapping = (self.host.tapping)();
        self.tab(|w| match got {
            Some(p) => {
                w.set_units(units_text(&p.units).into());
                w.set_note(p.note.into());
                w.set_warn(p.warn.into());
                w.set_can_apply(p.ok && !tapping);
            }
            None => {
                w.set_units("".into());
                w.set_note("".into());
                w.set_warn("".into());
                w.set_can_apply(false);
            }
        });
    }

    /// 套用：和「輸入整行假名…」同一個動作（`Reading::apply_kana_line`；有丟失時先給你看）。
    pub fn apply(&self) {
        let Some(text) = self.tab(|w| w.get_can_apply().then(|| w.get_kana().to_string())) else {
            return;
        };
        self.host.reading.apply_kana_line(&text);
    }

    /// 測試用：`readingPanel.select:<列>`、`readingPanel.kana:<字>`（填字並試算）、`readingPanel.apply`、`readingPanel.dump`。
    pub fn test_command(&self, cmd: &str) -> bool {
        let Some(ui) = self.ui.upgrade() else {
            return false;
        };
        let w = ui.global::<crate::StudioReadingTab>();
        if let Some(r) = cmd
            .strip_prefix("readingPanel.select:")
            .and_then(|v| v.parse::<usize>().ok())
        {
            // 選歌詞表的第 r 列（行頭）再重填
            (self.host.with_session)(&mut |s: &mut Session| {
                if let Some(v) = s.row_view(r) {
                    s.select(karastella_core::edit::selection::Selection::at(
                        v.track,
                        v.line,
                        karastella_core::edit::selection::Station::Head,
                    ));
                }
            });
            self.refresh();
        } else if let Some(t) = cmd.strip_prefix("readingPanel.kana:") {
            w.set_kana(t.into());
            self.preview();
        } else if cmd == "readingPanel.apply" {
            self.apply();
        } else if cmd == "readingPanel.dump" {
            println!(
                "測試：讀音面板 原文「{}」｜假名「{}」｜對到「{}」｜說明「{}」｜警示「{}」｜{}",
                w.get_original(),
                w.get_kana(),
                w.get_units(),
                w.get_note(),
                w.get_warn(),
                if w.get_can_apply() {
                    "可以套用"
                } else {
                    "不能套用"
                }
            );
            println!(
                "測試：讀音分頁 右欄第 {} 頁（讀音＝{TAB}）、字型「{}」",
                ui.get_side_tab(),
                w.get_font()
            );
        } else {
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_text_like_qt() {
        let u = vec![
            ("日本".to_string(), vec!["にほん".to_string()]),
            ("の".to_string(), Vec::new()),
            ("歌".to_string(), vec!["う".to_string(), "た".to_string()]),
        ];
        assert_eq!(units_text(&u), "日本（にほん）｜の｜歌（う・た）");
        assert_eq!(units_text(&[]), "");
    }
}
