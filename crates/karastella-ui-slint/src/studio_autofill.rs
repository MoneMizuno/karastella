//! 打點時自動補停留字元的說明（Qt 版 `autofill_intro.py`；space-pullback §7.1 P-2、PV-106）：對話框的文字。
//! 藍圖階段：只有畫面與文字；接線（第一次進打點模式時跳出、依所按的鈕存設定）待版面定案後再做。

/// 字照 Qt 版（含助記符「(&T)」：畫面上 KButton／KRadio／KCheck 拿掉「&」、Alt＋字母可以按）。
fn ta(src: &str) -> slint::SharedString {
    crate::tc("AutofillIntro", "", src).into()
}

/// 對話框的字（翻譯和 Qt 版同一組 `AutofillIntro`）。
#[must_use]
pub fn texts() -> crate::AutofillText {
    crate::AutofillText {
        title: ta("打點時自動補停留字元"),
        intro: ta(
            "打點時，沒有時間的空格與標點（例如「Hello, world」中的「, 」）會被掃光緩慢掃過，看起來像是字被拉長。啟用自動補完後，{app} 會為這些位置補上一個時間（下一個字前 75 ms），讓前一個字亮到最後，空格與標點只在最後一瞬間掃過。您已標記的時間一律不變更。預設為關閉。",
        ),
        before_label: ta("套用前："),
        after_label: ta("套用後："),
        cell: ta(
            "補上時間時，標點與空格會切成獨立的一格（例如「Hello」「, 」「world」），打點時游標會跳過它們，不需要您蓋章。若要自行決定某個標點的時間，請先不要啟用，依一般的站蓋章。",
        ),
        tap: ta("每蓋一次章即補上剛經過的那一段(&T)"),
        exit: ta("離開打點模式時列出，勾選後套用(&E)"),
        note: ta("日後可在「選項 ▸ 時間與補完」變更。"),
        never: ta("不再提醒(&N)"),
        confirm: ta("確認（先不開）(&C)"),
        enable: ta("開啟(&O)"),
    }
}

/// 出圖：一開始的樣子（預設選「每蓋一次章即補上」）。
pub fn shot() -> Result<crate::StudioAutofillIntro, slint::PlatformError> {
    let d = crate::StudioAutofillIntro::new()?;
    d.set_text(texts());
    Ok(d)
}

/// 要不要跳說明（Qt 版 `should_show`）：自動補完還是關的（沒設＝關）、也沒勾過「不再提醒」。
#[must_use]
pub fn should_show(
    write: Option<&karastella_core::settings::Value>,
    reminder: Option<&karastella_core::settings::Value>,
) -> bool {
    use karastella_core::settings::Value;
    let off = match write {
        Some(Value::Str(m)) => m == "off",
        _ => true,
    };
    let never = matches!(reminder, Some(Value::Str(v)) if v == "never");
    off && !never
}

/// 按下的鈕要寫的設定（Qt 版 `ask`）：「開啟」寫選的模式（`tap`｜`exit`），勾了「不再提醒」寫 `never`。
#[must_use]
pub fn changes(
    enable: bool,
    mode: i32,
    never: bool,
) -> Vec<karastella_core::settings::edit::Change> {
    use karastella_core::settings::{Value, edit::Change};
    let mut c = Vec::new();
    if enable {
        let m = if mode == 1 { "exit" } else { "tap" };
        c.push(Change::set(
            &["timing", "stall_autofill_write"],
            Value::Str(m.into()),
        ));
    }
    if never {
        c.push(Change::set(
            &["reminders", "stall_autofill_intro"],
            Value::Str("never".into()),
        ));
    }
    c
}

/// 跳出說明（第一次進打點模式時）：建一次、之後重用；「開啟」「確認（先不開）」照按的存設定（設定資料夾沒有時不存），
/// 「開啟」之後叫 `enabled`（打點中馬上照新的設定補）。
pub fn open(
    slot: &std::rc::Rc<std::cell::RefCell<Option<crate::StudioAutofillIntro>>>,
    cfg: Option<std::rc::Rc<karastella_core::sandbox::ConfigDir>>,
    enabled: std::rc::Rc<dyn Fn()>,
) {
    use slint::ComponentHandle;
    if slot.borrow().is_none() {
        match shot() {
            Ok(d) => *slot.borrow_mut() = Some(d),
            Err(e) => {
                println!("自動補完說明：畫面打不開（{e}）");
                return;
            }
        }
    }
    let Some(d) = slot
        .borrow()
        .as_ref()
        .map(slint::ComponentHandle::clone_strong)
    else {
        return;
    };
    d.set_mode(0);
    d.set_never(false);
    let finish = move |w: &crate::StudioAutofillIntro, enable: bool| {
        let c = changes(enable, w.get_mode(), w.get_never());
        if let (Some(dir), false) = (cfg.as_deref(), c.is_empty())
            && let Err(e) = karastella_core::settings::store::save(dir, &c)
        {
            println!("自動補完說明：存不了設定（{}）", e.diagnostic().code);
        }
        println!(
            "自動補完說明：{}（模式 {}、不再提醒 {}）",
            if enable { "開啟" } else { "先不開" },
            w.get_mode(),
            w.get_never()
        );
        let _ = crate::window_stack::hide(w);
    };
    let finish = std::rc::Rc::new(finish);
    let (wk, f) = (d.as_weak(), finish.clone());
    d.on_enable(move || {
        if let Some(w) = wk.upgrade() {
            f(&w, true);
            enabled();
        }
    });
    let (wk, f) = (d.as_weak(), finish);
    d.on_confirm(move || {
        if let Some(w) = wk.upgrade() {
            f(&w, false);
        }
    });
    let _ = crate::window_stack::show(&d);
    println!("自動補完說明：打開");
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use karastella_core::settings::Value;

    #[test]
    fn shows_only_while_off_and_not_silenced() {
        let s = |x: &str| Value::Str(x.into());
        assert!(should_show(None, None));
        assert!(should_show(Some(&s("off")), Some(&s("ask"))));
        assert!(!should_show(Some(&s("tap")), None));
        assert!(!should_show(Some(&s("exit")), None));
        assert!(!should_show(None, Some(&s("never"))));
    }

    #[test]
    fn buttons_write_mode_and_reminder() {
        let paths = |c: Vec<karastella_core::settings::edit::Change>| {
            c.into_iter()
                .map(|x| (x.path.join("."), x.value))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            paths(changes(true, 0, false)),
            vec![(
                "timing.stall_autofill_write".into(),
                Some(Value::Str("tap".into()))
            )]
        );
        assert_eq!(
            paths(changes(true, 1, true)),
            vec![
                (
                    "timing.stall_autofill_write".into(),
                    Some(Value::Str("exit".into()))
                ),
                (
                    "reminders.stall_autofill_intro".into(),
                    Some(Value::Str("never".into()))
                ),
            ]
        );
        assert!(
            changes(false, 1, false).is_empty(),
            "先不開、沒勾不再提醒：什麼都不寫"
        );
    }
}
