//! 控制面板（design/lyrics-ui §4）：沒有系統匣時自動打開、或從系統匣的「顯示控制面板」打開的
//! 小視窗，和系統匣（L1）同一組操作。按鈕交出指令 ID，和系統匣、熱鍵走同一個分派（[`crate::players::push_command`]）。
//!
//! - 只放 Rust 版已經做好的指令（和系統匣同一條規則）；排法照線框，Qt 版的「更多 ▾」（彈出整份 L1）沒有做——
//!   L1 的項目直接排在面板上（PV-156；樣式包、顯示在螢幕、這首的…在系統匣）。
//! - 字照 Qt 版的翻譯（`LyricsMenu`、`LyricsPanel`），助記符和系統匣同一組字母（lyrics-ui §9.3）；讀音顯示、字級與時間微調的
//!   小按鈕不設（和同一個視窗的其他字母會撞）。
//! - 關閉＝收起來（桌面歌詞照常執行）；這次執行第一次收起來時說明怎麼找回、怎麼結束（Qt 版的 PV-89）。

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use slint::ComponentHandle;

use crate::{ControlPanel, Notice, PanelText};

/// 控制面板的視窗與說明視窗。
pub struct Panel {
    win: ControlPanel,
    /// 沒有系統匣時自動打開的（系統匣之後出現時只收這種，lyrics-ui §4）
    pub auto_opened: bool,
    /// 你按 × 收起來過：沒有系統匣時不再自動打開（Qt 版 `_panel_dismissed`）
    dismissed: Rc<Cell<bool>>,
    _notice: Rc<RefCell<Option<Notice>>>,
}

/// 字照介面語言；拿掉助記符（「(&X)」整個拿掉）。
fn t(ctx: &str, id: &str, src: &str) -> slint::SharedString {
    crate::plain(&crate::tc(ctx, id, src)).into()
}

/// 選單的字，留著助記符（Alt＋字母按得到）。
fn m(id: &str, src: &str) -> slint::SharedString {
    crate::tc("LyricsMenu", id, src).into()
}

impl Panel {
    /// 建立（還不顯示）。`overlay`：透明 KTV 才有互動模式與重設寬度。
    pub fn new(overlay: bool) -> Result<Panel, slint::PlatformError> {
        let win = ControlPanel::new()?;
        win.set_text(PanelText {
            title: t("LyricsPanel", "", "桌面歌詞"),
            visible: m("lyrics.visible", "顯示桌面歌詞(&V)"),
            interactive: m("lyrics.interactive", "互動模式(&I)"),
            translation: m("lyrics.translation", "顯示翻譯(&T)"),
            reading: m("menu.lyrics.reading", "讀音顯示(&Y)"),
            none: t("LyricsMenu", "lyrics.reading.none", "不顯示(&N)"),
            ruby: t("LyricsMenu", "lyrics.reading.ruby", "ルビ(&R)"),
            dual: t("LyricsMenu", "lyrics.reading.dual", "雙行(&D)"),
            size: t("LyricsPanel", "", "字級"),
            reset: t("LyricsPanel", "", "重設"),
            adjust: t("LyricsPanel", "", "時間微調"),
            zero: t("LyricsPanel", "", "歸零"),
            reset_width: m("lyrics.resetWidth", "重設寬度(&D)"),
            mode: m("menu.lyrics.mode", "模式(&M)"),
            ktv: t("LyricsMenu", "lyrics.mode.ktv", "透明 KTV(&K)"),
            window: t("LyricsMenu", "lyrics.mode.window", "視窗樣式(&W)"),
            source: m("menu.lyrics.source", "來源播放器(&P)"),
            research: m("lyrics.research", "重新搜尋歌詞(&R)"),
            choose: m("lyrics.choose", "改選歌詞…(&C)"),
            editor: m("lyrics.openInEditor", "在編輯器開啟目前歌詞(&E)"),
            settings: m("lyrics.settings", "設定…(&S)"),
            quit: m("lyrics.quit", "結束桌面歌詞(&X)"),
        });
        win.set_interactive_enabled(overlay);
        win.set_reset_width_enabled(overlay);
        win.set_mode_index(i32::from(!overlay));
        win.on_command(|id| crate::players::push_command(id.to_string()));
        let notice: Rc<RefCell<Option<Notice>>> = Rc::default();
        let explained = Rc::new(Cell::new(false));
        let dismissed = Rc::new(Cell::new(false));
        let (n2, e2, d2) = (notice.clone(), explained.clone(), dismissed.clone());
        win.window().on_close_requested(move || {
            d2.set(true);
            if !e2.get() {
                e2.set(true);
                if let Ok(n) = Notice::new() {
                    n.set_message(
                        crate::tc(
                            "LyricsPanel",
                            "",
                            "控制面板已隱藏，桌面歌詞仍在執行中。若要再次顯示，請重新啟動桌面歌詞，或按一下系統匣圖示的「顯示控制面板」。若要結束，請按一下「結束桌面歌詞」。",
                        )
                        .into(),
                    );
                    n.set_ok_text(t("LyricsSettings", "", "確定"));
                    n.window()
                        .set_size(slint::LogicalSize::new(440.0, 140.0));
                    let w = n.as_weak();
                    n.on_ok(move || {
                        if let Some(n) = w.upgrade() {
                            let _ = n.hide();
                        }
                    });
                    let _ = n.show();
                    println!("控制面板：第一次收起來，說明怎麼找回");
                    *n2.borrow_mut() = Some(n);
                }
            }
            println!("控制面板：收起來");
            slint::CloseRequestResponse::HideWindow
        });
        Ok(Panel {
            win,
            auto_opened: false,
            dismissed,
            _notice: notice,
        })
    }

    /// 你收起來過（這次執行不再自動打開）。
    pub fn dismissed(&self) -> bool {
        self.dismissed.get()
    }

    /// 打開；已經開著時拉到最前。
    pub fn show(&self) {
        if let Err(e) = self.win.show() {
            println!("控制面板：打不開（{e}）");
        }
        crate::raise(self.win.window());
    }

    /// 收起來（系統匣出現時；把畫面畫成圖也用）。
    pub fn hide(&self) {
        let _ = self.win.hide();
    }

    pub fn is_visible(&self) -> bool {
        self.win.window().is_visible()
    }

    /// 狀態（系統匣的提示同一份）與勾選跟著實際的狀態。
    pub fn update(
        &self,
        lines: &[String],
        shown: bool,
        interactive: bool,
        marks: &(bool, String, i64),
        adjust: i64,
    ) {
        self.win.set_status(lines.join("\n").into());
        self.win.set_shown(shown);
        self.win.set_interactive(interactive);
        self.win.set_translation(marks.0);
        self.win.set_reading(marks.1.clone().into());
        self.win.set_adjust_text(
            crate::tc("LyricsPanel", "", "微調 {0} ms")
                .replace("{0}", &format!("{adjust:+}"))
                .into(),
        );
    }

    /// 來源播放器的清單（和系統匣的「來源播放器 ▸」同一份）、改選歌詞與在編輯器開啟能不能按；變了才換。
    pub fn set_extra(&self, sources: &[crate::tray::DynItem], can_choose: bool, has_lyrics: bool) {
        use slint::Model;
        let items: Vec<slint::SharedString> =
            sources.iter().map(|s| s.text.as_str().into()).collect();
        let ids: Vec<slint::SharedString> = sources.iter().map(|s| s.id.as_str().into()).collect();
        let same = self.win.get_source_ids().iter().eq(ids.iter().cloned())
            && self.win.get_source_items().iter().eq(items.iter().cloned());
        if !same {
            self.win
                .set_source_items(slint::ModelRc::new(slint::VecModel::from(items)));
            self.win
                .set_source_ids(slint::ModelRc::new(slint::VecModel::from(ids)));
        }
        let idx = sources.iter().position(|s| s.checked).unwrap_or(0);
        self.win.set_source_index(i32::try_from(idx).unwrap_or(0));
        self.win.set_can_choose(can_choose);
        self.win.set_has_lyrics(has_lyrics);
    }

    /// 測試用：大小（實體像素）與縮放。
    pub fn size_text(&self) -> String {
        let w = self.win.window();
        let s = w.size();
        format!("{}x{}（縮放 {}）", s.width, s.height, w.scale_factor())
    }

    /// 測試用：讓面板收到「縮放改變」（`dpi`）。
    #[cfg(windows)]
    pub fn simulate_dpi(&self, dpi: u32) {
        crate::simulate_dpi(self.win.window(), dpi);
    }

    /// 測試用：按視窗的關閉（和使用者按 × 一樣經過關閉的處理）。
    pub fn request_close(&self) {
        let _ = self
            .win
            .window()
            .dispatch_event_with_result(slint::platform::WindowEvent::CloseRequested);
    }

    /// 測試用：照指令 ID 按一下面板上的按鈕（和使用者按下一樣經過 `command` 回呼）。
    pub fn press(&self, id: &str) {
        self.win.invoke_command(id.into());
    }
}
