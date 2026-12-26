//! 數字欄（kit.slint 的 KNumber）的鍵盤：有焦點時 ↑／↓ 加減一格、PageUp／PageDown 加減十格；
//! 可以是負的欄位打得出「-」；打了數字再按 ↑ 從打的數字算；沒有焦點時按鍵不改值。
//! 設定頁改了數字就地更新（不重建），所以連按好幾下都有效——這裡照那個做法更新列（set_row_data）。
//! 用 Slint 自己的測試後端（不開真的視窗），按鍵照真的鍵盤事件送。

use std::cell::RefCell;
use std::rc::Rc;

use karastella_ui_slint::{SField, SRow, SettingsWindow};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, Model, ModelRc, SharedString, StandardListViewItem, VecModel};

fn press(w: &SettingsWindow, k: impl Into<SharedString>) {
    let text: SharedString = k.into();
    w.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    w.window().dispatch_event(WindowEvent::KeyReleased { text });
}

/// 一頁只有一個數字欄（-100～100，目前 5）的設定視窗；回（視窗、收到的值）。
fn window() -> (SettingsWindow, Rc<RefCell<Vec<i32>>>) {
    i_slint_backend_testing::init_no_event_loop();
    let w = SettingsWindow::new().expect("建得了設定視窗");
    w.set_pages(ModelRc::new(VecModel::from(vec![
        StandardListViewItem::from("時間"),
    ])));
    w.set_page(0);
    let field = SField {
        idx: 0,
        kind: 2,
        label: "全域時間偏移：".into(),
        value: 5,
        minimum: -100,
        maximum: 100,
        suffix: " ms".into(),
        enabled: true,
        ..Default::default()
    };
    let items = Rc::new(VecModel::from(vec![field]));
    w.set_rows(ModelRc::new(VecModel::from(vec![SRow {
        items: ModelRc::from(items.clone()),
    }])));
    let got = Rc::new(RefCell::new(Vec::new()));
    {
        let got = got.clone();
        w.on_int_changed(move |_, v| {
            got.borrow_mut().push(v);
            // 就地更新（和 settings_ui 的 patch_rows 一樣：不換模型）
            if let Some(mut f) = items.row_data(0) {
                f.value = v;
                items.set_row_data(0, f);
            }
        });
    }
    w.show().expect("顯示得了");
    w.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    (w, got)
}

/// 把焦點交給數字欄（Alt＋字母的那條路：mn-hit＝欄位、mn-seq 加一）。
fn focus_field(w: &SettingsWindow) {
    w.set_mn_hit(0);
    w.set_mn_seq(w.get_mn_seq() + 1);
}

#[test]
fn arrow_and_page_keys_step_the_focused_number_repeatedly() {
    let (w, got) = window();
    focus_field(&w);
    for _ in 0..3 {
        press(&w, Key::UpArrow);
    }
    press(&w, Key::DownArrow);
    press(&w, Key::PageDown);
    assert_eq!(
        *got.borrow(),
        vec![6, 7, 8, 7, -3],
        "連按都要有效（焦點沒有跑掉）"
    );
    press(&w, Key::PageUp);
    assert_eq!(got.borrow().last(), Some(&7));
}

#[test]
fn minus_sign_can_be_typed_and_arrows_start_from_the_typed_number() {
    let (w, got) = window();
    focus_field(&w);
    // 全選後打 -40，按 Enter
    press(&w, Key::Home);
    w.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    press(&w, Key::End);
    w.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
    for c in ["-", "4", "0"] {
        press(&w, c);
    }
    press(&w, Key::Return);
    assert_eq!(got.borrow().last(), Some(&-40), "負號要打得出來");
    // 再打 -12（不按 Enter）直接按 ↑：從 -12 算
    press(&w, Key::Home);
    w.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    press(&w, Key::End);
    w.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
    for c in ["-", "1", "2"] {
        press(&w, c);
    }
    press(&w, Key::UpArrow);
    assert_eq!(got.borrow().last(), Some(&-11));
}

/// 打字當下就交出合格的值，同一個值不交兩次；超出範圍的交夾過的值，框裡的字等按 Enter 才改。
#[test]
fn typed_numbers_are_reported_once_and_clamped_at_the_end() {
    let (w, got) = window();
    focus_field(&w);
    press(&w, Key::End);
    press(&w, "0");
    press(&w, Key::Return);
    assert_eq!(*got.borrow(), [50], "5 → 50，Enter 不再交一次");
    press(&w, "0");
    assert_eq!(*got.borrow(), [50, 100], "500 超出範圍：交上限");
    press(&w, Key::Backspace);
    assert_eq!(*got.borrow(), [50, 100, 50], "框裡還是 500，退一格是 50");
    press(&w, "0");
    press(&w, Key::Return);
    assert_eq!(*got.borrow(), [50, 100, 50, 100], "Enter 不再交一次");
    // 框裡也寫成夾過的：接著按 ↓ 從 100 算
    press(&w, Key::DownArrow);
    assert_eq!(got.borrow().last(), Some(&99));
}

#[test]
fn keys_do_nothing_without_focus() {
    let (w, got) = window();
    press(&w, Key::UpArrow);
    press(&w, Key::PageUp);
    assert!(
        got.borrow().is_empty(),
        "沒有焦點時不改值：{:?}",
        got.borrow()
    );
}
