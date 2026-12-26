//! 桌面歌詞設定視窗的視窗層按鍵（lyrics-ui §1）：
//! Enter＝確定、Esc＝取消、Ctrl+Tab／Ctrl+PgDn 下一頁、Ctrl+Shift+Tab／Ctrl+PgUp 上一頁，到頭繞回另一頭。
//! 用 Slint 自己的測試後端（不開真的視窗），按鍵照真的鍵盤事件送（先按修飾鍵、再按鍵、再放開）。

use std::cell::Cell;
use std::rc::Rc;

use karastella_ui_slint::{SField, SRow, SettingsWindow};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, ModelRc, SharedString, StandardListViewItem, VecModel};

fn key(w: &SettingsWindow, k: impl Into<SharedString>, down: bool) {
    let text = k.into();
    let ev = if down {
        WindowEvent::KeyPressed { text }
    } else {
        WindowEvent::KeyReleased { text }
    };
    w.window().dispatch_event(ev);
}

/// 按住 `mods` 按一下 `k`。
fn chord(w: &SettingsWindow, mods: &[Key], k: impl Into<SharedString> + Clone) {
    for m in mods {
        key(w, *m, true);
    }
    key(w, k.clone(), true);
    key(w, k, false);
    for m in mods.iter().rev() {
        key(w, *m, false);
    }
}

#[test]
fn enter_escape_and_ctrl_tab_work_on_the_settings_window() {
    i_slint_backend_testing::init_no_event_loop();
    let w = SettingsWindow::new().expect("建得了設定視窗");
    let pages: Vec<StandardListViewItem> = ["一", "二", "三"]
        .iter()
        .map(|s| StandardListViewItem::from(*s))
        .collect();
    w.set_pages(ModelRc::new(VecModel::from(pages)));
    w.set_page(0);
    let (ok, cancel, changed) = (
        Rc::new(Cell::new(0)),
        Rc::new(Cell::new(0)),
        Rc::new(Cell::new(-1)),
    );
    {
        let ok = ok.clone();
        w.on_ok(move || ok.set(ok.get() + 1));
        let cancel = cancel.clone();
        w.on_cancel(move || cancel.set(cancel.get() + 1));
        let changed = changed.clone();
        w.on_page_changed(move |p| changed.set(p));
    }
    w.show().expect("顯示得了");
    w.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));

    // Ctrl+Tab：下一頁；最後一頁再按繞回第一頁
    chord(&w, &[Key::Control], Key::Tab);
    assert_eq!((w.get_page(), changed.get()), (1, 1));
    chord(&w, &[Key::Control], Key::PageDown);
    assert_eq!(w.get_page(), 2);
    chord(&w, &[Key::Control], Key::Tab);
    assert_eq!(w.get_page(), 0, "到頭繞回第一頁");
    // Ctrl+Shift+Tab、Ctrl+PgUp：上一頁（從第一頁繞到最後一頁）
    chord(&w, &[Key::Control, Key::Shift], Key::Backtab);
    assert_eq!(w.get_page(), 2);
    chord(&w, &[Key::Control], Key::PageUp);
    assert_eq!(w.get_page(), 1);
    // Enter＝確定、Esc＝取消（焦點在分頁清單上）
    assert_eq!((ok.get(), cancel.get()), (0, 0));
    chord(&w, &[], Key::Escape);
    assert_eq!((ok.get(), cancel.get()), (0, 1));
    chord(&w, &[], Key::Return);
    assert_eq!((ok.get(), cancel.get()), (1, 1));
    // 不按 Ctrl 的 Tab 不換頁（照常移動焦點）
    chord(&w, &[], Key::Tab);
    assert_eq!(w.get_page(), 1);
}

/// 用鍵盤按「清除…」：原本有焦點的按鈕換成確認的兩顆。Esc、Enter 先收掉確認，不關整個視窗；收掉之後照常。
#[test]
fn escape_closes_the_confirmation_opened_by_keyboard_first() {
    i_slint_backend_testing::init_no_event_loop();
    let w = SettingsWindow::new().expect("建得了設定視窗");
    w.set_pages(ModelRc::new(VecModel::from(vec![
        StandardListViewItem::from("一"),
    ])));
    let field = SField {
        idx: 7,
        kind: 9,
        label: "清除紀錄…".into(),
        suffix: "要清除嗎？".into(),
        enabled: true,
        ..SField::default()
    };
    w.set_rows(ModelRc::new(VecModel::from(vec![SRow {
        items: ModelRc::new(VecModel::from(vec![field])),
    }])));
    let (closed, cleared) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
    let c = closed.clone();
    w.on_cancel(move || c.set(c.get() + 1));
    let c = closed.clone();
    w.on_ok(move || c.set(c.get() + 100));
    let c = cleared.clone();
    w.on_clear_records(move |_| c.set(c.get() + 1));
    w.show().expect("顯示得了");
    w.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    for leave in [Key::Escape, Key::Return] {
        // 一直按 Tab，走到「清除…」按下去為止
        for _ in 0..12 {
            chord(&w, &[], Key::Tab);
            chord(&w, &[], Key::Space);
            if w.get_confirm() == 7 {
                break;
            }
        }
        assert_eq!((w.get_confirm(), closed.get()), (7, 0), "打開確認");
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));
        chord(&w, &[], leave);
        assert_eq!(
            (w.get_confirm(), closed.get()),
            (-1, 0),
            "{leave:?} 只收掉確認"
        );
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));
    }
    chord(&w, &[], Key::Escape);
    assert_eq!(
        (closed.get(), cleared.get()),
        (1, 0),
        "收掉之後再按才關視窗"
    );
}
