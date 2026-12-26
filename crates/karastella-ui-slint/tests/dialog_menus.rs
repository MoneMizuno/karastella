//! Studio 對話框裡清單的右鍵選單（design/dialogs §11 D2、D7、D11、D12、D16；gui-style「右鍵選單必做」）：
//! 在一列上按右鍵＝選到那一列、叫出選單，第一項按得到。用 Slint 的測試後端送指標與按鍵事件，不開視窗、不碰螢幕。
#![cfg(feature = "studio")]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use karastella_ui_slint::{
    AlignGroupRow, BatchRow, ReopenRow, ShortcutRow, ShortcutsText, StudioAlignDialog,
    StudioBatchDialog, StudioLicensesWindow, StudioReopenDialog, StudioShortcutsDialog,
};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::private_unstable_api::re_exports::WindowInner;
use slint::{ComponentHandle, ModelRc, VecModel};

/// 在寫著 `label` 的那一列上按右鍵；回開著幾個選單。
fn right_click<C: ComponentHandle + i_slint_backend_testing::ElementRoot>(
    ui: &C,
    label: &str,
) -> usize {
    let e = ElementHandle::find_by_accessible_label(ui, label)
        .next()
        .unwrap_or_else(|| panic!("找不到「{label}」那一列"));
    let (p, s) = (e.absolute_position(), e.size());
    let position = slint::LogicalPosition::new(p.x + 6.0, p.y + s.height / 2.0);
    let w = ui.window();
    w.dispatch_event(WindowEvent::PointerMoved { position });
    let button = PointerEventButton::Right;
    w.dispatch_event(WindowEvent::PointerPressed { position, button });
    w.dispatch_event(WindowEvent::PointerReleased { position, button });
    WindowInner::from_pub(w).active_popups().len()
}

/// 在寫著 `label` 的那一列上按一下左鍵。
fn left_click<C: ComponentHandle + i_slint_backend_testing::ElementRoot>(ui: &C, label: &str) {
    let e = ElementHandle::find_by_accessible_label(ui, label)
        .next()
        .unwrap_or_else(|| panic!("找不到「{label}」那一列"));
    let (p, s) = (e.absolute_position(), e.size());
    let position = slint::LogicalPosition::new(p.x + 6.0, p.y + s.height / 2.0);
    let w = ui.window();
    w.dispatch_event(WindowEvent::PointerMoved { position });
    let button = PointerEventButton::Left;
    w.dispatch_event(WindowEvent::PointerPressed { position, button });
    w.dispatch_event(WindowEvent::PointerReleased { position, button });
}

/// 選單開著時按 ↓、Enter：第一項。
fn first_item<C: ComponentHandle>(ui: &C) {
    for k in [Key::DownArrow, Key::Return] {
        let text: slint::SharedString = k.into();
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

/// 清單剛打開、焦點還在別處：第一下就選到那一列（不會只拿到焦點），接著方向鍵換列。
#[test]
fn the_first_click_selects_the_row_and_the_arrows_follow() {
    i_slint_backend_testing::init_no_event_loop();
    let d = StudioBatchDialog::new().unwrap();
    let row = |name: &str| BatchRow {
        name: name.into(),
        ..BatchRow::default()
    };
    d.set_rows(model(vec![row("a.lrc"), row("b.lrc"), row("c.lrc")]));
    let picked: Rc<RefCell<Vec<i32>>> = Rc::default();
    let p = picked.clone();
    d.on_row_clicked(move |i, _, _| p.borrow_mut().push(i));
    d.show().unwrap();
    left_click(&d, "a.lrc");
    assert_eq!(*picked.borrow(), [0], "第一下就選到");
    let text: slint::SharedString = Key::DownArrow.into();
    d.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    d.window().dispatch_event(WindowEvent::KeyReleased { text });
    assert_eq!(*picked.borrow(), [0, 1], "方向鍵接著走");
    left_click(&d, "c.lrc");
    assert_eq!(*picked.borrow(), [0, 1, 2]);
    d.hide().unwrap();
}

#[test]
fn every_list_has_its_context_menu() {
    i_slint_backend_testing::init_no_event_loop();

    // 批次轉換（D2）：沒選到的列先改選它；已經選到的不動選取
    let d = StudioBatchDialog::new().unwrap();
    let row = |name: &str, selected: bool| BatchRow {
        name: name.into(),
        selected,
        ..BatchRow::default()
    };
    d.set_rows(model(vec![row("a.lrc", true), row("b.lrc", false)]));
    d.set_remove_text("移除(&R)".into());
    d.set_can_remove(true);
    let (picked, removed): (Rc<RefCell<Vec<i32>>>, Rc<Cell<bool>>) = Default::default();
    let p = picked.clone();
    d.on_row_clicked(move |i, _, _| p.borrow_mut().push(i));
    let r = removed.clone();
    d.on_remove(move || r.set(true));
    d.show().unwrap();
    assert_eq!(right_click(&d, "a.lrc"), 1, "批次轉換：右鍵叫出選單");
    assert!(picked.borrow().is_empty(), "已經選到的列不改選取");
    first_item(&d);
    assert!(removed.get(), "選單的第一項是「移除」");
    assert_eq!(right_click(&d, "b.lrc"), 1);
    assert_eq!(*picked.borrow(), [1], "沒選到的列先選它");
    d.hide().unwrap();

    // 快捷鍵（D7）
    let d = StudioShortcutsDialog::new().unwrap();
    d.set_text(ShortcutsText {
        record: "錄製(&E)".into(),
        ..ShortcutsText::default()
    });
    d.set_rows(model(vec![ShortcutRow {
        name: "儲存".into(),
        ..ShortcutRow::default()
    }]));
    d.set_can_record(true);
    let (picked, done): (Rc<Cell<i32>>, Rc<Cell<bool>>) = (Rc::new(Cell::new(-1)), Rc::default());
    let p = picked.clone();
    d.on_row_clicked(move |i| p.set(i));
    let r = done.clone();
    d.on_record(move || r.set(true));
    d.show().unwrap();
    assert_eq!(right_click(&d, "儲存"), 1, "快捷鍵：右鍵叫出選單");
    first_item(&d);
    assert!(picked.get() == 0 && done.get());
    d.hide().unwrap();

    // 重新開啟（D16）
    let d = StudioReopenDialog::new().unwrap();
    d.set_rows(model(vec![ReopenRow {
        name: "UTF-8".into(),
        ..ReopenRow::default()
    }]));
    d.set_ok_text("用這個重新開啟(&R)".into());
    d.set_can_ok(true);
    let done: Rc<Cell<bool>> = Rc::default();
    let r = done.clone();
    d.on_ok(move || r.set(true));
    d.show().unwrap();
    assert_eq!(right_click(&d, "UTF-8"), 1, "重新開啟：右鍵叫出選單");
    first_item(&d);
    assert!(done.get());
    d.hide().unwrap();

    // 對齊的分群清單（D11）
    let d = StudioAlignDialog::new().unwrap();
    d.set_group_rows(model(vec![AlignGroupRow {
        text: "song (1).lrc".into(),
        child: true,
        ..AlignGroupRow::default()
    }]));
    let picked = Rc::new(Cell::new(-1));
    let p = picked.clone();
    d.on_group_clicked(move |i| p.set(i));
    d.show().unwrap();
    assert_eq!(right_click(&d, "song (1).lrc"), 1, "對齊：右鍵叫出選單");
    assert_eq!(picked.get(), 0);
    d.hide().unwrap();

    // 授權清單
    let d = StudioLicensesWindow::new().unwrap();
    d.set_entries(model(vec!["Sample 1.0 — MIT".into()]));
    d.set_copy_text("複製(&C)".into());
    let done: Rc<Cell<bool>> = Rc::default();
    let r = done.clone();
    d.on_copy(move || r.set(true));
    d.show().unwrap();
    assert_eq!(right_click(&d, "Sample 1.0 — MIT"), 1, "授權：右鍵叫出選單");
    first_item(&d);
    assert!(done.get());
}
