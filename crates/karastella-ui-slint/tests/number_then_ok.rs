//! 數字欄（kit.slint 的 KNumber）：打完數字不離開那一格、直接按按鈕，用的是剛打的數字。
//! 按鈕點了不會拿走焦點，等離開那一格才交出值的話，「平移」會照舊的數字移、設定的「確定」存不到新的值。

use std::cell::RefCell;
use std::rc::Rc;

use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementQuery, ElementRoot};
use karastella_ui_slint::{
    SField, SRow, SettingsWindow, StudioOffsetDialog, StudioRubyDialog, StudioTransformDialog,
};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, ModelRc, SharedString, StandardListViewItem, VecModel};

fn press(w: &slint::Window, k: impl Into<SharedString>) {
    let text: SharedString = k.into();
    w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    w.dispatch_event(WindowEvent::KeyReleased { text });
    slint::platform::update_timers_and_animations();
}

fn click(w: &slint::Window, e: &ElementHandle) {
    let (p, s) = (e.absolute_position(), e.size());
    let position = slint::LogicalPosition::new(p.x + s.width / 2.0, p.y + s.height / 2.0);
    let button = PointerEventButton::Left;
    w.dispatch_event(WindowEvent::PointerPressed { position, button });
    slint::platform::update_timers_and_animations();
    w.dispatch_event(WindowEvent::PointerReleased { position, button });
    slint::platform::update_timers_and_animations();
}

/// 點第一個文字框、整個換成 `number`，不離開。
fn type_into<C: ComponentHandle + ElementRoot>(c: &C, number: &str) {
    c.show().expect("顯示");
    let w = c.window();
    w.dispatch_event(WindowEvent::WindowActiveChanged(true));
    let field = ElementQuery::from_root(c)
        .match_accessible_role(AccessibleRole::TextInput)
        .find_first()
        .expect("數字欄");
    click(w, &field);
    press(w, Key::End);
    for _ in 0..12 {
        press(w, Key::Backspace);
    }
    for ch in number.chars() {
        press(w, ch);
    }
}

#[test]
fn a_typed_number_counts_before_leaving_the_field() {
    i_slint_backend_testing::init_no_event_loop();

    let d = StudioOffsetDialog::new().expect("全曲偏移");
    let got = Rc::new(RefCell::new(Vec::new()));
    let g = got.clone();
    d.on_edited(move |v| g.borrow_mut().push(v));
    type_into(&d, "250");
    assert_eq!(got.borrow().last(), Some(&250), "全曲偏移");

    let d = StudioTransformDialog::new().expect("整段平移");
    d.set_delta(100);
    let got = Rc::new(RefCell::new(Vec::new()));
    let g = got.clone();
    d.on_delta_edited(move |v| g.borrow_mut().push(v));
    type_into(&d, "-200");
    assert_eq!(got.borrow().last(), Some(&-200), "整段平移");

    let d = StudioRubyDialog::new().expect("讀音");
    d.set_char_count(12);
    d.set_from_char(3);
    type_into(&d, "11");
    assert_eq!(d.get_from_char(), 11, "讀音的範圍");
}

/// 交出去的永遠是「照現在框裡的字，離開時會得到的值」：超出範圍的先交上下限，清空、只有「-」回到打字前的值。
#[test]
fn a_half_typed_number_never_stays_behind() {
    i_slint_backend_testing::init_no_event_loop();
    let run = |keys: &str| {
        let d = StudioTransformDialog::new().expect("整段平移");
        d.set_delta(200);
        let weak = d.as_weak();
        d.on_delta_edited(move |v| weak.unwrap().set_delta(v));
        type_into(&d, keys);
        d.get_delta()
    };
    assert_eq!(run("150"), 150);
    assert_eq!(run("4000000"), 3_600_000, "超過上限");
    assert_eq!(run("-4000000"), -3_600_000, "低於下限");
    assert_eq!(run(""), 200, "清空");
    assert_eq!(run("-"), 200, "只有負號");
    assert_eq!(run("15\u{8}"), 1, "退掉一個字");
    assert_eq!(run("15\u{8}\u{8}"), 200, "全部退掉");
}

#[test]
fn the_ok_button_of_the_settings_sees_the_typed_number() {
    i_slint_backend_testing::init_no_event_loop();
    let w = SettingsWindow::new().expect("設定");
    let item = StandardListViewItem::from("字型與語系");
    w.set_pages(ModelRc::new(VecModel::from(vec![item])));
    w.set_page(0);
    let field = SField {
        idx: 0,
        kind: 2,
        label: "字級".into(),
        value: 48,
        minimum: 8,
        maximum: 400,
        enabled: true,
        ..Default::default()
    };
    w.set_rows(ModelRc::new(VecModel::from(vec![SRow {
        items: ModelRc::new(VecModel::from(vec![field])),
    }])));
    let size = Rc::new(std::cell::Cell::new(48));
    let s = size.clone();
    w.on_int_changed(move |_, v| s.set(v));
    let stored = Rc::new(std::cell::Cell::new(0));
    let (s, t) = (size.clone(), stored.clone());
    w.on_ok(move || t.set(s.get()));
    let mut text = w.get_text();
    text.ok = "確定".into();
    w.set_text(text);
    type_into(&w, "36");
    let ok = ElementQuery::from_root(&w)
        .match_accessible_role(AccessibleRole::Button)
        .find_all()
        .into_iter()
        .find(|b| b.accessible_label().as_deref() == Some("確定"))
        .expect("確定");
    click(w.window(), &ok);
    assert_eq!(stored.get(), 36, "按「確定」時存的是剛打的");
}
