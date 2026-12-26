//! 原始碼模式（spec/source-mode.md；暫定 PV-140；Qt 版 `apps/karastella_studio/source_mode.py`）。
//!
//! - 檢視 ▸ 原始碼模式（Ctrl+/）：中央的歌詞表換成目前匯出格式的原文（核心 `Session::source_text`；UTF-8、LF），直接打字改；
//!   再按一次切回歌詞表時才讀回。
//! - 讀回（核心 `source_plan`）：文字沒變直接切回；變了先給預覽（行數、改了幾行、時間標籤多少、讀的時候的錯誤與警告），
//!   選「套用」整份換上（`source_commit`，一個復原步驟）、「繼續編輯」留在原始碼、「放棄修改」回到歌詞表、文件不動。
//! - 原始碼模式中：打點模式不能進來；其他會改文件的指令停用（播放、檢視、說明、尋找與取代、結束照常）。
//!   尋找、取代對著這一份文字（範圍不適用），找到的選起來；取代像打字一樣進去，可以復原。
//! - 打字停 0.3 秒後讀一次（`source_check`），說明列寫出錯誤、警告、提示的數目，有問題的那幾行標底色。
//! - 語法上色、播放時標出目前那一行、按住 Ctrl 點時間標籤跳播放頭（[`View`]；規則在 `studio_syntax.rs`）。
//! - 改過就按結束：先預覽，套用或放棄之後接著結束（Qt 版同）。

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use karastella_core::diag::Severity;
use karastella_core::edit::session::{SourcePlan, SourceRefusal};
use slint::ComponentHandle;
use slint::private_unstable_api::re_exports::{
    Item, ItemWeak, KeyEventResult, LogicalPoint, TextInput, WindowInner,
};

use crate::studio_syntax::{self as syntax, Entry};

fn t(s: &str) -> String {
    crate::tc("SourceMode", "", s)
}

/// 原始碼模式中照常可用的指令（Qt 版 `ALLOWED_PREFIXES`、`ALLOWED`）。
#[must_use]
pub fn allowed(id: &str) -> bool {
    id.starts_with("play.")
        || id.starts_with("view.")
        || id.starts_with("help.")
        || matches!(
            id,
            "file.quit" | "edit.find" | "edit.findNext" | "edit.findPrev" | "edit.replace"
        )
}

/// 原始碼模式中照常可用、做之前先讀回的指令（source-mode §3 第 6 點；Qt 版 `READ_BACK`）。
#[must_use]
pub fn reads_back(id: &str) -> bool {
    matches!(
        id,
        "file.save" | "file.saveAs" | "file.export" | "file.quickExport"
    )
}

/// 原始碼模式中停用的指令：會改文件的（切回歌詞表時整份照原始碼換上，那時改的會不見）。
#[must_use]
pub fn locked(id: &str) -> bool {
    !allowed(id) && !reads_back(id)
}

/// 打字停多久才讀一次（毫秒；Qt 版 `CHECK_DELAY_MS`）。
pub const CHECK_DELAY_MS: u64 = 300;

/// 這個格式放不下的寫成字（「讀音、聲部」），不是代碼（Qt 版 `loss_names`）。
fn loss_names(losses: &[(String, usize)]) -> String {
    let names: Vec<String> = losses
        .iter()
        .map(|(code, n)| {
            let args = std::collections::BTreeMap::from([(
                "count".to_string(),
                karastella_core::diag::ArgValue::Int(i64::try_from(*n).unwrap_or(i64::MAX)),
            )]);
            crate::codes::code_text(code, &args)
                .trim_end_matches('。')
                .to_string()
        })
        .collect();
    names.join(&t("、"))
}

/// 說明列：格式、讀不懂的地方的數目、這個格式放不下的東西（Qt 版 `_update_bar`）。
#[must_use]
pub fn bar_text(format: &str, counts: (usize, usize, usize), losses: &[(String, usize)]) -> String {
    // 平板多半沒有鍵盤：說選單在哪裡，不寫快捷鍵
    let how = if cfg!(target_os = "android") {
        "原始碼（{0}）：直接改；從「檢視 ▸ 原始碼模式」切回歌詞表時才套用。"
    } else {
        "原始碼（{0}）：直接改；Ctrl+/ 切回歌詞表時才套用。"
    };
    let mut parts = vec![t(how).replace("{0}", format)];
    let (e, w, i) = counts;
    if e + w + i > 0 {
        parts.push(crate::tf(
            "SourceMode",
            "無法解析之處：錯誤 {0}、警告 {1}、提示 {2}（已標示底色的行）",
            &[&e.to_string(), &w.to_string(), &i.to_string()],
        ));
    }
    if !losses.is_empty() {
        parts.push(t("這個格式放不下：{0}").replace("{0}", &loss_names(losses)));
    }
    parts.join("　")
}

/// 讀回的檢查：（錯誤, 警告, 提示）的數目。
#[must_use]
pub fn counts(diags: &[karastella_core::diag::Diagnostic]) -> (usize, usize, usize) {
    diags
        .iter()
        .fold((0, 0, 0), |(e, w, i), d| match d.severity {
            Severity::Error => (e + 1, w, i),
            Severity::Warning => (e, w + 1, i),
            _ => (e, w, i + 1),
        })
}

/// 有問題的行（從 0 起，不重複、由小到大）。
#[must_use]
pub fn problem_lines(diags: &[karastella_core::diag::Diagnostic]) -> Vec<usize> {
    let mut v: Vec<usize> = diags
        .iter()
        .filter(|d| {
            matches!(
                d.severity,
                Severity::Error | Severity::Warning | Severity::Info
            )
        })
        .filter_map(|d| d.at.as_ref()?.src_line)
        .filter_map(|n| usize::try_from(n).ok()?.checked_sub(1))
        .collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// 超過這麼多位元組就不上色：每打一個字都要重做一次標記文字與排版。
const COLOR_LIMIT: usize = 300_000;
/// 有問題的行最多標這麼多：每一行要問好幾次「這個高度是第幾行」。
const MARK_LIMIT: usize = 200;

/// 編輯區（`ui/sourceedit.slint`）的上色、底色與點時間標籤。
pub struct View {
    ui: slint::Weak<crate::StudioWindow>,
    /// 編輯區的文字框：問「這個位置是第幾個字」用。Slint 沒有公開的做法，經 `private_unstable_api`；升級 Slint 時要重看
    input: RefCell<ItemWeak>,
    text: RefCell<String>,
    starts: RefCell<Vec<usize>>,
    entries: RefCell<Vec<Entry>>,
    now: Cell<Option<(usize, usize)>>,
    problems: RefCell<Vec<usize>>,
    /// 底色還沒照現在的文字與狀態畫
    stale: Cell<bool>,
    marks: Rc<slint::VecModel<crate::SourceMark>>,
    /// 一次改好幾處（全部取代）：先不重新上色，改完再做一次
    batch: Cell<bool>,
}

impl View {
    #[must_use]
    pub fn new(ui: &crate::StudioWindow) -> Rc<View> {
        let me = Rc::new(View {
            ui: ui.as_weak(),
            input: RefCell::default(),
            text: RefCell::default(),
            starts: RefCell::default(),
            entries: RefCell::default(),
            now: Cell::new(None),
            problems: RefCell::default(),
            stale: Cell::new(false),
            marks: Rc::new(slint::VecModel::default()),
            batch: Cell::new(false),
        });
        let g = ui.global::<crate::StudioSourceView>();
        g.set_marks(slint::ModelRc::from(me.marks.clone()));
        let weak = Rc::downgrade(&me);
        g.on_colors_changed(move || {
            if let Some(me) = weak.upgrade() {
                me.recolor();
            }
        });
        me
    }

    /// 進入原始碼模式：換上這份文字（文字框是新的）。
    pub fn open(&self, text: &str) {
        *self.input.borrow_mut() = ItemWeak::default();
        self.problems.borrow_mut().clear();
        self.set_text(text);
    }

    /// 回到歌詞表：不留著整份文字。
    pub fn close(&self) {
        self.open("");
        self.marks.set_vec(Vec::new());
        self.stale.set(false);
    }

    /// 文字換了（進入、每次打字）：重新上色、重算每一行的時間。
    pub fn set_text(&self, text: &str) {
        if self.batch.get() {
            text.clone_into(&mut self.text.borrow_mut());
            return;
        }
        *self.starts.borrow_mut() = syntax::line_starts(text);
        *self.entries.borrow_mut() = syntax::line_times(text);
        text.clone_into(&mut self.text.borrow_mut());
        self.now.set(None);
        self.stale.set(true);
        self.recolor();
    }

    fn recolor(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let g = ui.global::<crate::StudioSourceView>();
        let hex = |c: slint::Color| format!("#{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue());
        let colors = syntax::Colors {
            time: hex(g.get_time_color()),
            meta: hex(g.get_meta_color()),
            at: hex(g.get_at_color()),
        };
        let text = self.text.borrow();
        let styled = (text.len() <= COLOR_LIMIT)
            .then(|| syntax::markdown(&text, &colors))
            .and_then(|m| slint::StyledText::from_markdown(&m).ok());
        g.set_colored(styled.is_some());
        g.set_styled(styled.unwrap_or_default());
    }

    /// 讀了一次：哪幾行有問題（從 0 起）。
    pub fn set_problems(&self, lines: Vec<usize>) {
        if *self.problems.borrow() != lines {
            *self.problems.borrow_mut() = lines;
            self.stale.set(true);
        }
    }

    /// 每一格：播放頭在 `tag`（標籤上的值，毫秒；沒有音訊時 None）——標出那時正在唱的那一行，SRT／WebVTT 是整個 cue。
    pub fn follow(&self, tag: Option<f64>) {
        let now = tag
            .and_then(|ms| syntax::current(&self.entries.borrow(), ms))
            .map(|e| (e.1, e.2));
        if now != self.now.get() {
            self.now.set(now);
            self.stale.set(true);
        }
        if self.stale.get() && self.paint().is_some() {
            self.stale.set(false);
        }
    }

    /// 目前標出來的行（從 0 起）與有問題的行（測試用）。
    #[must_use]
    pub fn marked(&self) -> (Option<(usize, usize)>, Vec<usize>, usize) {
        use slint::Model;
        (
            self.now.get(),
            self.problems.borrow().clone(),
            self.marks.row_count(),
        )
    }

    /// 照現在的狀態排底色；文字框還沒建好時回 None（下一格再試）。
    fn paint(&self) -> Option<()> {
        self.find_input()?;
        let now = self.now.get();
        let mut out = Vec::new();
        if let Some((a, b)) = now {
            let (y, h) = self.span(a, b)?;
            out.push(crate::SourceMark {
                y,
                h,
                problem: false,
            });
        }
        // 有問題的行畫在上面；剛刪掉幾行、還沒重讀時，超出去的先不畫
        let lines = self.starts.borrow().len();
        for &n in self
            .problems
            .borrow()
            .iter()
            .filter(|n| **n < lines)
            .take(MARK_LIMIT)
        {
            let (y, h) = self.span(n, n)?;
            out.push(crate::SourceMark {
                y,
                h,
                problem: true,
            });
        }
        self.marks.set_vec(out);
        Some(())
    }

    /// 編輯區的文字框：一進原始碼模式焦點就在它上面，那時記下來。
    fn find_input(&self) -> Option<()> {
        if self.input.borrow().upgrade().is_some() {
            return Some(());
        }
        let ui = self.ui.upgrade()?;
        let item = WindowInner::from_pub(ui.window())
            .focus_item
            .borrow()
            .clone();
        let is_it = item
            .upgrade()?
            .downcast::<TextInput>()
            .is_some_and(|t| t.as_pin_ref().text().as_str() == self.text.borrow().as_str());
        is_it.then(|| *self.input.borrow_mut() = item)
    }

    /// 對文字框做一件事（選取、讀選取）；還沒建好時 None。
    fn with_input<T>(
        &self,
        f: impl FnOnce(
            std::pin::Pin<&TextInput>,
            &Rc<dyn slint::platform::WindowAdapter>,
            &slint::private_unstable_api::re_exports::ItemRc,
        ) -> T,
    ) -> Option<T> {
        self.find_input()?;
        let ui = self.ui.upgrade()?;
        let adapter = WindowInner::from_pub(ui.window()).window_adapter();
        let rc = self.input.borrow().upgrade()?;
        let input = rc.downcast::<TextInput>()?;
        Some(f(input.as_pin_ref(), &adapter, &rc))
    }

    /// 選取的範圍（位元組；沒有選取時兩個相同）。
    #[must_use]
    pub fn selection(&self) -> (usize, usize) {
        self.with_input(|t, _, _| {
            let at = |v: i32| usize::try_from(v).unwrap_or(0);
            let (a, b) = (
                at(t.anchor_position_byte_offset()),
                at(t.cursor_position_byte_offset()),
            );
            (a.min(b), a.max(b))
        })
        .unwrap_or_default()
    }

    /// 選取一段（位元組），捲到看得到。
    pub fn select(&self, from: usize, to: usize) {
        let at = |v: usize| i32::try_from(v).unwrap_or(i32::MAX);
        self.with_input(|t, adapter, rc| {
            t.set_selection_offsets(adapter, rc, at(from), at(to));
        });
    }

    /// 把每一段（位元組，照前後順序）都換成 `text`：從後面往前換，換完才重新上色。回傳換了幾處。
    pub fn replace_all(&self, spans: &[(usize, usize)], text: &str) -> usize {
        self.batch.set(true);
        let mut n = 0;
        for &(a, b) in spans.iter().rev() {
            self.select(a, b);
            n += usize::from(self.type_over(text));
        }
        self.batch.set(false);
        let now = self.text.borrow().clone();
        self.set_text(&now);
        n
    }

    /// 選取的那一段換成 `text`：像打字一樣進去（可以復原）；空的＝刪掉。回傳換了沒。
    ///
    /// 直接交給文字框，不經過視窗：取代時焦點不一定在它這裡（尋找視窗開著；手機版的對話框和主畫面是同一個視窗），
    /// 按著 Alt 時（用 Alt＋字母按「取代」）也不會被當成助記符。
    pub fn type_over(&self, text: &str) -> bool {
        let text: slint::SharedString = if text.is_empty() {
            slint::platform::Key::Delete.into()
        } else {
            text.into()
        };
        self.with_input(|t, adapter, rc| {
            key_to(|e| t.key_event(e, adapter, rc), |e| e.key_event.text = text)
                == KeyEventResult::EventAccepted
        })
        .unwrap_or(false)
    }

    /// 文字框裡 `(x, y)` 是第幾個位元組。
    fn byte_at(&self, x: f32, y: f32) -> Option<usize> {
        let ui = self.ui.upgrade()?;
        let adapter = WindowInner::from_pub(ui.window()).window_adapter();
        let rc = self.input.borrow().upgrade()?;
        let input = rc.downcast::<TextInput>()?;
        let at =
            input
                .as_pin_ref()
                .byte_offset_for_position(LogicalPoint::new(x, y), &adapter, &rc);
        Some(at.0)
    }

    fn line_of(&self, byte: usize) -> usize {
        self.starts
            .borrow()
            .partition_point(|s| *s <= byte)
            .saturating_sub(1)
    }

    /// 第 `byte` 個位元組那一行畫在哪裡：（上緣, 高）；視窗還沒出現、還沒排好版時 None。
    fn row_at(&self, byte: usize) -> Option<(f32, f32)> {
        let ui = self.ui.upgrade()?;
        let adapter = WindowInner::from_pub(ui.window()).window_adapter();
        let rc = self.input.borrow().upgrade()?;
        let input = rc.downcast::<TextInput>()?;
        let r = adapter.renderer().text_input_cursor_rect_for_byte_offset(
            input.as_pin_ref(),
            &rc,
            byte,
            Default::default(),
        );
        (r.size.height > 0.0).then_some((r.origin.y, r.size.height))
    }

    /// 第 `first`～`last` 行（從 0 起）畫在哪裡：（上緣, 高）。每一行的高照用到的字型可能不同，所以用問的。
    #[must_use]
    pub fn span(&self, first: usize, last: usize) -> Option<(f32, f32)> {
        let (a, b) = {
            let starts = self.starts.borrow();
            (*starts.get(first)?, *starts.get(last)?)
        };
        let (top, _) = self.row_at(a)?;
        let (y, h) = self.row_at(b)?;
        Some((top, (y - top + h).max(1.0)))
    }

    /// 點在 `(x, y)`：（第幾個位元組, 那裡的時間標籤寫的毫秒）。點在字的右半邊時算前一個字。
    #[must_use]
    pub fn time_at(&self, x: f32, y: f32) -> Option<(usize, Option<i64>)> {
        let byte = self.byte_at(x, y)?;
        let line = self.line_of(byte);
        let text = self.text.borrow();
        let start = *self.starts.borrow().get(line)?;
        let row = text.get(start..)?.split('\n').next()?;
        let col = byte - start;
        let ms = syntax::ms_at(row, col).or_else(|| syntax::ms_at(row, col.checked_sub(1)?));
        Some((byte, ms))
    }
}

/// 預覽的內容（Qt 版 `summary`）。
#[must_use]
pub fn summary(plan: &SourcePlan, losses: &[(String, usize)]) -> String {
    let mut lines = vec![
        t("行數：{0} → {1}，改了 {2} 行")
            .replace("{0}", &plan.lines_before.to_string())
            .replace("{1}", &plan.lines_after.to_string())
            .replace("{2}", &plan.changed.to_string()),
        t("時間標籤：{0} → {1}")
            .replace("{0}", &plan.times_before.to_string())
            .replace("{1}", &plan.times_after.to_string()),
    ];
    if plan.errors > 0 || plan.warnings > 0 {
        lines.push(
            t("讀取時：錯誤 {0}、警告 {1}（可在驗證面板檢視）")
                .replace("{0}", &plan.errors.to_string())
                .replace("{1}", &plan.warnings.to_string()),
        );
    }
    if !losses.is_empty() {
        lines.push(
            t("這個格式無法保存的內容（切回時以原始碼為準，將會捨棄）：{0}")
                .replace("{0}", &loss_names(losses)),
        );
    }
    lines.join("\n")
}

/// ui-shots 用：套用前的預覽（假的數字：改了 2 行、1 個警告）；`ok` 是 false 時是讀不回來的樣子。
pub fn shot_ask(ok: bool) -> Result<crate::StudioSourceAsk, slint::PlatformError> {
    let d = crate::StudioSourceAsk::new()?;
    let body = if ok {
        [
            t("行數：{0} → {1}，改了 {2} 行")
                .replace("{0}", "24")
                .replace("{1}", "25")
                .replace("{2}", "2"),
            t("時間標籤：{0} → {1}")
                .replace("{0}", "180")
                .replace("{1}", "186"),
            t("讀取時：錯誤 {0}、警告 {1}（可在驗證面板檢視）")
                .replace("{0}", "0")
                .replace("{1}", "1"),
        ]
        .join("\n")
    } else {
        refusal_text(&SourceRefusal::Read("format.unknown".into()))
    };
    ask_texts(&d, &body, ok);
    Ok(d)
}

/// 讀不回來、寫不出來時的說明。
#[must_use]
pub fn refusal_text(r: &SourceRefusal) -> String {
    match r {
        SourceRefusal::Write(code) => t("無法寫出原始碼：{0}").replace("{0}", code),
        SourceRefusal::Read(code) => t("此原始碼無法讀回（{0}），無法套用。").replace("{0}", code),
        SourceRefusal::Stale => t("文件已變更，請重新切換。"),
        SourceRefusal::ReadOnly => crate::tc("TextPanel", "", "此文件僅供檢視，無法修改。"),
        SourceRefusal::Unchanged => String::new(),
    }
}

/// 預覽視窗的字（標題、內容、三顆按鈕；能不能套用）。
pub fn ask_texts(d: &crate::StudioSourceAsk, text: &str, can_apply: bool) {
    d.set_window_title(t("套用原始碼的修改").into());
    d.set_text(text.into());
    d.set_can_apply(can_apply);
    // 按鈕的字留著助記符（KButton 畫面拿掉「&」、Alt＋字母按得到）
    d.set_apply_text(t("套用(&A)").into());
    d.set_edit_text(t("繼續編輯(&E)").into());
    d.set_discard_text(t("放棄修改(&D)").into());
}

/// 做一個按鍵事件、交出去。介面庫沒有公開這個型別的名稱：由 `send` 裡收它的函式推得，所以 `send` 寫在 `fill` 前面。
fn key_to<E: Default, R>(send: impl FnOnce(&E) -> R, fill: impl FnOnce(&mut E)) -> R {
    let mut e = E::default();
    fill(&mut e);
    send(&e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_play_view_help_find_and_quit_stay_enabled() {
        assert!(allowed("play.toggle"));
        assert!(allowed("view.sourceMode"));
        assert!(allowed("help.about"));
        assert!(allowed("edit.find"));
        assert!(allowed("file.quit"));
        assert!(!allowed("file.save"));
        assert!(!allowed("edit.undo"));
        assert!(!allowed("file.save") && reads_back("file.save") && reads_back("file.quickExport"));
        assert!(!reads_back("tag.shift"));
        assert!(!allowed("tag.tapMode"));
    }

    #[test]
    fn bar_lists_counts_only_when_there_are_problems() {
        let quiet = bar_text("a2", (0, 0, 0), &[]);
        let noisy = bar_text("a2", (1, 2, 0), &[("loss.part".into(), 3)]);
        assert!(quiet.contains("a2") && !quiet.contains('　'));
        assert!(noisy.contains('1') && noisy.contains('2'), "{noisy}");
        // 寫的是「聲部」，不是代碼
        assert!(
            noisy.contains("聲部") && !noisy.contains("loss.part"),
            "{noisy}"
        );
    }
}
