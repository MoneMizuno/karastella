//! 影響預覽（design/dialogs §2 的共用樣式；Qt 版 `apps/karastella_studio/impact.py` 的 `ImpactPreview`）。
//!
//! - 一列一項：行、位置、改前、改後、結果（修改／會丟／要你選／略過）、丟什麼、你的選擇。
//! - 「只看會丟的」預設不勾；預設按鈕是「取消」；套用的按鈕寫明會丟幾個時間，沒有會丟的寫改了幾處。
//! - 按兩下一列、在清單上按 Enter：跳至位置（對話框不關）；↑↓ 移動、空白鍵切換勾選或換下一個選項；
//!   右鍵、選單鍵：跳至位置 ― 這一列的勾選或選值 ▸ ― 全部勾選／取消 ― 只看會丟的 ― 複製／複製清單。
//! - Slint 沒有強制回應的對話框：開著時主視窗照樣能操作；套用時核心照修訂號檢查，文件之間改過就不套用（「文件剛剛改過了」）。

use std::cell::RefCell;
use std::rc::Rc;

use karastella_core::ir::Id;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

/// 跳至位置：（行, 第幾個單位；None＝行頭）。
pub type Jump = (Id, Option<usize>);
type JumpTo = Rc<dyn Fn(Id, Option<usize>)>;

thread_local! {
    /// 主視窗的跳至位置（和「移至」同一條路：換選取、捲到那一列、重畫）
    static JUMP: RefCell<Option<JumpTo>> = const { RefCell::new(None) };
}

thread_local! {
    /// 主視窗把標出來的列對回現在的選取：有些指令要先問、問之前就先換了選取
    static RESYNC: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
}

/// 主視窗接上「標出來的列對回現在的選取」。
pub fn set_resync(f: Rc<dyn Fn()>) {
    RESYNC.with(|d| *d.borrow_mut() = Some(f));
}

/// 要先問的對話框沒有套用就關了，或開著時重新試算過（試算會換選取）。
pub fn resync() {
    if let Some(f) = RESYNC.with(|d| d.borrow().clone()) {
        f();
    }
}

/// 要先問的對話框：Esc、返回鍵、標題列的 ✕ 和按「取消」一樣，都要對回選取。
pub fn resync_on_close<C: crate::window_stack::Hosted>(dlg: &C) {
    crate::window_stack::on_close(dlg, || {
        resync();
        slint::CloseRequestResponse::HideWindow
    });
}

/// 選了留哪一個的聲部與強調：單位、第幾種。
pub type Choose = Rc<dyn Fn(Id, usize)>;

thread_local! {
    static CHOOSE: RefCell<Option<Choose>> = const { RefCell::new(None) };
}

/// 主視窗接上「留哪一個的聲部與強調」（核心的 `Session::seg_choose`）。
pub fn set_choose(f: Choose) {
    CHOOSE.with(|c| *c.borrow_mut() = Some(f));
}

/// 「你的選擇」下拉改了：是留哪一個的聲部與強調就記進試算、那一列換成新的選擇，回 true；其他的回 false（交給指令）。
fn choose_attr(dlg: &crate::StudioImpactDialog, i: usize, k: usize) -> bool {
    let rows = dlg.get_rows();
    let Some(mut r) = rows.row_data(i) else {
        return false;
    };
    let Some(word) = u32::try_from(r.attr).ok().and_then(Id::new) else {
        return false;
    };
    if let Some(f) = CHOOSE.with(|c| c.borrow().clone()) {
        println!("影響預覽：第 {i} 列留第 {k} 種聲部與強調");
        f(word, k);
        r.option_index = i32::try_from(k).unwrap_or(0);
        rows.set_row_data(i, r);
    }
    true
}

/// 主視窗接上跳至位置。
pub fn set_jump(f: JumpTo) {
    JUMP.with(|j| *j.borrow_mut() = Some(f));
}

/// 跳到這一行的這一個單位。
pub fn jump_to(line: Id, unit: Option<usize>) {
    let f = JUMP.with(|j| j.borrow().clone());
    if let Some(f) = f {
        f(line, unit);
    }
}

/// 一列的結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Modified,
    Loses,
    Choose,
    Skipped,
}

/// 你的選擇：只顯示、勾選（勾著沒）、下拉（選項、選了第幾個）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Pick {
    #[default]
    None,
    Check(bool),
    Options(Vec<String>, usize),
    /// 合成一個的單位留哪一個的聲部與強調（單位, 有哪幾種, 選了第幾個）：選了就記進核心的試算（[`set_choose`]），不用重算
    Attr(Id, Vec<String>, usize),
}

/// 一列。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub line: String,
    pub place: String,
    pub before: String,
    pub after: String,
    pub result: Outcome,
    pub lost: String,
    pub choice: String,
    /// 你的選擇能不能操作（勾選框的字是 `choice`）
    pub pick: Pick,
    /// 跳至位置的目標（None＝這一列沒有位置，或由 `open` 的 `on_jump` 處理）
    pub jump: Option<Jump>,
    /// 會捨棄幾份讀音（按鈕分項計數；dialogs §2）
    pub readings: usize,
}

/// 照介面語言（情境 `Impact`），拿掉助記符「(&X)」與開頭的符號（⚠、◆：畫面上另外畫向量）。
fn t(src: &str) -> String {
    let s = crate::tc("Impact", "", src);
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '(' && it.peek() == Some(&'&') {
            let rest: String = it.clone().take(3).collect();
            if rest.chars().nth(2) == Some(')') {
                it.nth(2);
                continue;
            }
        }
        if c != '&' {
            out.push(c);
        }
    }
    out.trim_start_matches(['⚠', '◆', ' ', '\u{3000}'])
        .to_string()
}

/// 按鈕與勾選框的字：照介面語言、助記符留著（KButton／KCheck 畫面拿掉「&」、Alt＋字母可以按）。
fn tm(src: &str) -> String {
    crate::tc("Impact", "", src)
}

/// 結果欄的字。
#[must_use]
pub fn result_text(o: Outcome) -> String {
    match o {
        Outcome::Modified => t("修改"),
        Outcome::Loses => t("⚠ 將捨棄"),
        Outcome::Choose => t("◆ 需要選擇"),
        Outcome::Skipped => t("略過"),
    }
}

/// 套用按鈕的字：會丟時寫會丟幾個時間，不然寫改幾處。
#[must_use]
pub fn apply_text(losses: usize, readings: usize, count: usize) -> String {
    let mut gone = Vec::new();
    if losses > 0 {
        gone.push(t("{0} 個時間").replace("{0}", &losses.to_string()));
    }
    if readings > 0 {
        gone.push(t("{0} 份讀音").replace("{0}", &readings.to_string()));
    }
    if gone.is_empty() {
        tm("套用（改 {0} 處）(&A)").replace("{0}", &count.to_string())
    } else {
        tm("套用（將捨棄 {0}）(&A)").replace("{0}", &gone.join(&t("、")))
    }
}

/// 開一個影響預覽。`count`：會改幾處（None＝列數）。`on_apply`：按「套用」（對話框先關）；`on_jump`：按兩下第幾列。
/// 回傳對話框（呼叫端要留著它，不然畫面會消失）。
pub fn open(
    title: &str,
    rows: &[Row],
    summary: &str,
    losses: usize,
    count: Option<usize>,
    on_apply: impl Fn() + 'static,
    on_jump: impl Fn(usize) + 'static,
) -> Result<crate::StudioImpactDialog, slint::PlatformError> {
    let dlg = crate::StudioImpactDialog::new()?;
    dlg.set_window_title(t("{0}（預覽）").replace("{0}", title).into());
    dlg.set_only_text(tm("只看將捨棄的(&L)").into());
    dlg.set_headers(ModelRc::new(VecModel::from(
        ["行", "位置", "改前", "改後", "結果", "捨棄項目", "您的選擇"]
            .iter()
            .map(|h| SharedString::from(t(h)))
            .collect::<Vec<_>>(),
    )));
    fill(&dlg, rows, summary, losses, count);
    dlg.set_hint(t("↑↓ 移動　Enter 跳至位置　Menu 鍵：更多\n套用後可用 Ctrl+Z 復原").into());
    dlg.set_cancel_text(t("取消").into());
    let wk = dlg.as_weak();
    dlg.on_apply(move || {
        if let Some(d) = wk.upgrade() {
            let _ = crate::window_stack::hide(&d);
        }
        on_apply();
    });
    let wk = dlg.as_weak();
    dlg.on_cancel(move || {
        if let Some(d) = wk.upgrade() {
            let _ = crate::window_stack::hide(&d);
        }
        resync();
    });
    resync_on_close(&dlg);
    let wk = dlg.as_weak();
    dlg.on_jump(move |i| {
        let i = usize::try_from(i).unwrap_or(0);
        let row = wk.upgrade().and_then(|d| d.get_rows().row_data(i));
        let line = row
            .as_ref()
            .and_then(|r| u32::try_from(r.jump_line).ok())
            .and_then(Id::new);
        match (line, row) {
            (Some(line), Some(r)) => jump_to(line, usize::try_from(r.jump_unit).ok()),
            _ => on_jump(i),
        }
    });
    dlg.set_menu_text(ModelRc::new(VecModel::from(
        [
            "跳至位置(&J)",
            "選值(&V)",
            "全部勾選(&A)",
            "全部取消勾選(&N)",
            "只看將捨棄的(&L)",
            "複製(&C)",
            "複製清單(&T)",
        ]
        .iter()
        .map(|s| SharedString::from(crate::menu_label(&tm(s))))
        .collect::<Vec<_>>(),
    )));
    let wk = dlg.as_weak();
    dlg.on_row_option(move |i, k| {
        if let (Some(d), Ok(i), Ok(k)) = (wk.upgrade(), usize::try_from(i), usize::try_from(k)) {
            choose_attr(&d, i, k);
        }
    });
    let wk = dlg.as_weak();
    dlg.on_relocate(move || {
        if let Some(d) = wk.upgrade() {
            relocate(&d);
        }
    });
    let wk = dlg.as_weak();
    dlg.on_copy(move |row| {
        if let Some(d) = wk.upgrade() {
            let _ = crate::shell::set_clipboard_text(&copy_text(&d, row));
        }
    });
    let _ = crate::window_stack::show(&dlg);
    crate::raise(dlg.window());
    Ok(dlg)
}

/// 看得到的清單換過之後，目前那一列照全部裡的序號找回來（不在看得到的清單裡＝沒有目前這一列）。
fn relocate(dlg: &crate::StudioImpactDialog) {
    let id = dlg.get_current_id();
    let rows = if dlg.get_only_losses() {
        dlg.get_loss_rows()
    } else {
        dlg.get_rows()
    };
    let at = (0..rows.row_count()).find(|&i| rows.row_data(i).is_some_and(|r| r.index == id));
    dlg.set_current(at.and_then(|i| i32::try_from(i).ok()).unwrap_or(-1));
}

/// 複製到剪貼簿的字（欄之間是 Tab）：`row`＝看得到的第幾列；-1＝看得到的全部，第一行是欄名。
#[must_use]
pub fn copy_text(dlg: &crate::StudioImpactDialog, row: i32) -> String {
    let rows = if dlg.get_only_losses() {
        dlg.get_loss_rows()
    } else {
        dlg.get_rows()
    };
    let line = |r: &crate::ImpactRow| {
        let picked = usize::try_from(r.option_index)
            .ok()
            .and_then(|i| r.options.row_data(i));
        [
            &r.line,
            &r.place,
            &r.before,
            &r.after,
            &r.result,
            &r.lost,
            picked.as_ref().unwrap_or(&r.choice),
        ]
        .map(SharedString::as_str)
        .join("\t")
    };
    if let Ok(i) = usize::try_from(row) {
        return rows.row_data(i).as_ref().map(line).unwrap_or_default();
    }
    let head: Vec<String> = dlg.get_headers().iter().map(|h| h.to_string()).collect();
    std::iter::once(head.join("\t"))
        .chain(rows.iter().map(|r| line(&r)))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 換內容（開的時候、選項改了重算之後）：摘要、列、套用按鈕的字與能不能按。
pub fn fill(
    dlg: &crate::StudioImpactDialog,
    rows: &[Row],
    summary: &str,
    losses: usize,
    count: Option<usize>,
) {
    dlg.set_summary(summary.into());
    let all: Vec<crate::ImpactRow> = rows
        .iter()
        .enumerate()
        .map(|(k, r)| crate::ImpactRow {
            index: i32::try_from(k).unwrap_or(i32::MAX),
            line: r.line.as_str().into(),
            place: r.place.as_str().into(),
            before: r.before.as_str().into(),
            after: r.after.as_str().into(),
            result: result_text(r.result).into(),
            loses: r.result == Outcome::Loses,
            choose: r.result == Outcome::Choose,
            lost: r.lost.as_str().into(),
            choice: r.choice.as_str().into(),
            pick: match &r.pick {
                Pick::None => 0,
                Pick::Check(_) => 1,
                Pick::Options(..) | Pick::Attr(..) => 2,
            },
            attr: match &r.pick {
                Pick::Attr(w, ..) => i32::try_from(w.get()).unwrap_or(0),
                _ => 0,
            },
            checked: matches!(r.pick, Pick::Check(true)),
            options: match &r.pick {
                Pick::Options(o, _) | Pick::Attr(_, o, _) => ModelRc::new(VecModel::from(
                    o.iter()
                        .map(|x| SharedString::from(x.as_str()))
                        .collect::<Vec<_>>(),
                )),
                _ => ModelRc::default(),
            },
            option_index: match &r.pick {
                Pick::Options(_, k) | Pick::Attr(_, _, k) => i32::try_from(*k).unwrap_or(0),
                _ => -1,
            },
            jump_line: r
                .jump
                .and_then(|(l, _)| i32::try_from(l.get()).ok())
                .unwrap_or(0),
            jump_unit: r
                .jump
                .and_then(|(_, u)| u)
                .and_then(|u| i32::try_from(u).ok())
                .unwrap_or(-1),
        })
        .collect();
    let losing: Vec<crate::ImpactRow> = all.iter().filter(|r| r.loses).cloned().collect();
    // 有勾選、下拉的清單每一列都高一點（鍵盤捲動照列高算）
    dlg.set_tall(rows.iter().any(|r| r.pick != Pick::None));
    dlg.set_any_check(rows.iter().any(|r| matches!(r.pick, Pick::Check(_))));
    dlg.set_rows(ModelRc::new(VecModel::from(all)));
    dlg.set_loss_rows(ModelRc::new(VecModel::from(losing)));
    relocate(dlg);
    let n = count.unwrap_or(rows.len());
    let readings = rows.iter().map(|r| r.readings).sum();
    dlg.set_apply_text(apply_text(losses, readings, n).into());
    dlg.set_can_apply(!rows.is_empty() && n > 0);
}

/// 測試用：`impact.key:<Up|Down|Home|End|Return|Space|Esc>`（清單拿到焦點後照按鍵送進去）、`impact.all:<0|1>`（選單的全部勾選／取消）、
/// `impact.copyText:<看得到的第幾列，-1＝全部>`（會放進剪貼簿的字；不碰真的剪貼簿）、`impact.dump`（摘要、按鈕與每一列，JSON）。
pub fn test_command(dlg: &crate::StudioImpactDialog, cmd: &str) -> bool {
    use slint::platform::{Key, WindowEvent};
    if let Some(k) = cmd.strip_prefix("impact.key:") {
        let key: SharedString = match k {
            "Up" => Key::UpArrow.into(),
            "Down" => Key::DownArrow.into(),
            "Home" => Key::Home.into(),
            "End" => Key::End.into(),
            "Return" => Key::Return.into(),
            "Space" => Key::Space.into(),
            "Esc" => Key::Escape.into(),
            _ => return false,
        };
        dlg.invoke_focus_list();
        let w = dlg.window();
        w.dispatch_event(WindowEvent::KeyPressed { text: key.clone() });
        w.dispatch_event(WindowEvent::KeyReleased { text: key });
        println!("測試：影響預覽 目前第 {} 列", dlg.get_current());
    } else if let Some(v) = cmd.strip_prefix("impact.all:") {
        dlg.invoke_all_checked(v == "1");
        let on = dlg.get_rows().iter().filter(|r| r.checked).count();
        println!("測試：影響預覽 勾著 {on} 列");
    } else if let Some(v) = cmd.strip_prefix("impact.copyText:") {
        let text = copy_text(dlg, v.parse().unwrap_or(-1));
        println!(
            "測試：影響預覽 複製「{}」",
            text.replace('\t', "｜").replace('\n', "⏎")
        );
    } else if cmd == "impact.dump" {
        let rows: Vec<_> = dlg
            .get_rows()
            .iter()
            .map(|r| {
                let options: Vec<String> = r.options.iter().map(String::from).collect();
                serde_json::json!({
                    "cells": [r.line.as_str(), r.place.as_str(), r.before.as_str(), r.after.as_str(), r.result.as_str(), r.lost.as_str(), r.choice.as_str()],
                    "check": (r.pick == 1).then_some(r.checked),
                    "options": options,
                    "option": (r.pick == 2).then_some(r.option_index),
                })
            })
            .collect();
        let all = serde_json::json!({
            "title": dlg.get_window_title().as_str(),
            "summary": dlg.get_summary().as_str(),
            "apply": crate::plain(&dlg.get_apply_text()),
            "rows": rows,
        });
        println!("測試：影響預覽內容 {all}");
    } else {
        return false;
    }
    true
}

/// 多一顆按鈕（排在「取消」與「套用」之間）：按了先關對話框再呼叫 `on_alt`；`default`：它是預設按鈕。
pub fn with_alt(
    dlg: &crate::StudioImpactDialog,
    text: &str,
    default: bool,
    on_alt: impl Fn() + 'static,
) {
    dlg.set_alt_text(text.into());
    dlg.set_alt_default(default);
    let wk = dlg.as_weak();
    dlg.on_alt(move || {
        if let Some(d) = wk.upgrade() {
            let _ = crate::window_stack::hide(&d);
        }
        on_alt();
    });
}

/// 「你的選擇」改了：`on_check(對話框, 哪幾列, 勾著沒)`（全部勾選時一次給好幾列）、`on_option(對話框, 第幾列, 選了第幾個)`；
/// 由指令重算一次、用 [`fill`] 換內容。
pub fn with_choices(
    dlg: &crate::StudioImpactDialog,
    on_check: impl Fn(&crate::StudioImpactDialog, &[usize], bool) + 'static,
    on_option: impl Fn(&crate::StudioImpactDialog, usize, usize) + 'static,
) {
    let on_check = Rc::new(on_check);
    let (wk, one) = (dlg.as_weak(), on_check.clone());
    dlg.on_row_checked(move |i, on| {
        if let (Some(d), Ok(i)) = (wk.upgrade(), usize::try_from(i)) {
            one(&d, &[i], on);
        }
    });
    let wk = dlg.as_weak();
    dlg.on_all_checked(move |on| {
        let Some(d) = wk.upgrade() else { return };
        let rows: Vec<usize> = d
            .get_rows()
            .iter()
            .enumerate()
            .filter(|(_, r)| r.pick == 1 && r.checked != on)
            .map(|(i, _)| i)
            .collect();
        if !rows.is_empty() {
            on_check(&d, &rows, on);
        }
    });
    let wk = dlg.as_weak();
    dlg.on_row_option(move |i, k| {
        if let (Some(d), Ok(i), Ok(k)) = (wk.upgrade(), usize::try_from(i), usize::try_from(k))
            && !choose_attr(&d, i, k)
        {
            on_option(&d, i, k);
        }
    });
}

/// 加上指令自己的選項（勾選框；`on_toggle(對話框, 勾著沒)` 由指令重算、用 [`fill`] 換內容）。
pub fn with_option(
    dlg: &crate::StudioImpactDialog,
    text: &str,
    checked: bool,
    on_toggle: impl Fn(&crate::StudioImpactDialog, bool) + 'static,
) {
    dlg.set_option_text(text.into());
    dlg.set_option_checked(checked);
    let wk = dlg.as_weak();
    dlg.on_option_toggled(move |on| {
        if let Some(d) = wk.upgrade() {
            on_toggle(&d, on);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_button_says_losses_or_count_and_symbols_are_drawn_not_written() {
        assert_eq!(apply_text(2, 0, 5), "套用（將捨棄 2 個時間）(&A)");
        assert_eq!(apply_text(1, 1, 5), "套用（將捨棄 1 個時間、1 份讀音）(&A)");
        assert_eq!(apply_text(0, 0, 3), "套用（改 3 處）(&A)");
        assert_eq!(result_text(Outcome::Loses), "將捨棄");
        assert_eq!(result_text(Outcome::Choose), "需要選擇");
    }
}
