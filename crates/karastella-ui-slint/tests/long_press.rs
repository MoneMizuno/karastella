//! 觸控尺寸時按住不放＝右鍵（design/tablet-adaptation §9 A-4；PV-441）：用 Slint 的測試後端送指標事件，
//! 看 Studio 工具列的速度下拉（有右鍵處理、點一下開下拉）——按住 0.5 秒叫右鍵、放開不算點一下；
//! 移動超過 10 px 不算長按；滑鼠尺寸（PC）時按住不放照舊只是點一下。不開視窗、不碰螢幕；時間用測試後端的假時間往前推。

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementRoot};
use karastella_ui_slint::{Kit, StudioContext, StudioWindow};
use slint::ComponentHandle;
use slint::platform::{PointerEventButton, WindowEvent};
use slint::private_unstable_api::re_exports::WindowInner;

fn at(x: f32, y: f32) -> slint::LogicalPosition {
    slint::LogicalPosition::new(x, y)
}

fn send(ui: &StudioWindow, e: WindowEvent) {
    ui.window().dispatch_event(e);
}

fn press(ui: &StudioWindow, p: slint::LogicalPosition, button: PointerEventButton) {
    send(ui, WindowEvent::PointerMoved { position: p });
    send(
        ui,
        WindowEvent::PointerPressed {
            position: p,
            button,
        },
    );
}

fn release(ui: &StudioWindow, p: slint::LogicalPosition, button: PointerEventButton) {
    send(
        ui,
        WindowEvent::PointerReleased {
            position: p,
            button,
        },
    );
}

/// 過了 0.65 秒（長按的門檻是 0.5 秒；計時器照測試後端的假時間走）。
fn hold() {
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(650));
}

fn popups(ui: &StudioWindow) -> usize {
    WindowInner::from_pub(ui.window()).active_popups().len()
}

fn close_popups(ui: &StudioWindow) {
    WindowInner::from_pub(ui.window()).close_all_popups();
}

/// 速度下拉的中間：工具列上（y < 120）最左邊那個下拉（觸控尺寸按鈕比較大，位置照實際版面找，不寫死）。
fn speed_center(ui: &StudioWindow) -> slint::LogicalPosition {
    let e = ui
        .root_element()
        .query_descendants()
        .match_accessible_role(AccessibleRole::Combobox)
        .find_all()
        .into_iter()
        .filter(|e| e.absolute_position().y < 120.0)
        .min_by(|a, b| a.absolute_position().x.total_cmp(&b.absolute_position().x))
        .expect("找得到速度下拉");
    let (p, s) = (e.absolute_position(), e.size());
    at(p.x + s.width / 2.0, p.y + s.height / 2.0)
}

#[test]
fn long_press_is_right_click_in_touch_mode() {
    use PointerEventButton::{Left, Right};
    i_slint_backend_testing::init_no_event_loop();
    let ui = StudioWindow::new().expect("主視窗");
    ui.window().set_size(slint::LogicalSize::new(1280.0, 800.0));
    ui.global::<Kit>().set_touch(true);
    // 右鍵處理第一步都是問「這一區的選單」：記下問了哪一區
    let asked: Rc<RefCell<Vec<String>>> = Rc::default();
    let log = asked.clone();
    ui.global::<StudioContext>()
        .on_prepare(move |area, _row, _unit, _x| {
            log.borrow_mut().push(area.to_string());
            area
        });
    ui.show().expect("顯示");
    let p = speed_center(&ui);
    let moved = at(p.x + 15.0, p.y);

    // 點一下：開下拉，不叫右鍵
    press(&ui, p, Left);
    release(&ui, p, Left);
    assert_eq!(popups(&ui), 1, "點一下開速度下拉");
    assert!(asked.borrow().is_empty(), "點一下不是右鍵");
    close_popups(&ui);

    // 按住 0.5 秒：叫右鍵（速度那一區 S21）；放開不算點一下（下拉不開）
    press(&ui, p, Left);
    assert!(asked.borrow().is_empty(), "還沒滿 0.5 秒");
    hold();
    assert_eq!(*asked.borrow(), vec!["S21".to_string()], "按住不放＝右鍵");
    release(&ui, p, Left);
    assert_eq!(popups(&ui), 0, "長按之後放開不算點一下");
    asked.borrow_mut().clear();

    // 長按過一次之後，下一次點一下照常
    press(&ui, p, Left);
    release(&ui, p, Left);
    assert_eq!(popups(&ui), 1, "長按之後點一下照常開下拉");
    close_popups(&ui);

    // 按下之後手指移動超過 10 px：不算長按
    press(&ui, p, Left);
    send(&ui, WindowEvent::PointerMoved { position: moved });
    hold();
    assert!(asked.borrow().is_empty(), "移動超過 10 px 不算長按");
    release(&ui, moved, Left);
    close_popups(&ui);

    // 滑鼠尺寸（PC）：按住不放照舊只是點一下
    ui.global::<Kit>().set_touch(false);
    let p = speed_center(&ui);
    press(&ui, p, Left);
    hold();
    assert!(asked.borrow().is_empty(), "PC 上按住不放不是右鍵");
    release(&ui, p, Left);
    assert_eq!(popups(&ui), 1, "PC 上放開照常是點一下");
    close_popups(&ui);

    // 真的右鍵：照舊
    press(&ui, p, Right);
    release(&ui, p, Right);
    assert_eq!(*asked.borrow(), vec!["S21".to_string()], "右鍵照舊");
}

/// 歌詞表的單位：「點一下、停一下」的那一下，觸控時抬起才算；長按是右鍵選單，不算那一下
/// （不然改字框開在選單底下，拿不到焦點也關不掉）。
#[test]
fn a_long_press_on_a_unit_does_not_start_editing() {
    use PointerEventButton::Left;
    use karastella_ui_slint::{StudioTable, studio_table};
    i_slint_backend_testing::init_no_event_loop();
    let ui = StudioWindow::new().expect("主視窗");
    ui.window().set_size(slint::LogicalSize::new(1280.0, 800.0));
    ui.global::<Kit>().set_touch(true);
    let menus: Rc<RefCell<Vec<String>>> = Rc::default();
    let log = menus.clone();
    ui.global::<StudioContext>()
        .on_prepare(move |area, _row, _unit, _x| {
            log.borrow_mut().push(area.to_string());
            slint::SharedString::default()
        });
    let edits = Rc::new(std::cell::Cell::new(0));
    let n = edits.clone();
    ui.global::<StudioTable>()
        .on_unit_pressed(move |_, _, _| n.set(n.get() + 1));
    // 按下就叫（主程式在這裡停掉上一下的計時：點一下之後馬上按住不放，也只有長按選單）
    let downs = Rc::new(std::cell::Cell::new(0));
    let n = downs.clone();
    ui.global::<StudioTable>()
        .on_unit_clicked(move |_, _, _| n.set(n.get() + 1));
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/formats/a2/016-ruby.lrc");
    let s = studio_table::open(&p, None, None).expect("開得起來");
    ui.global::<StudioTable>().set_rows(studio_table::rows(&s));
    ui.show().expect("顯示");
    let e = ui
        .root_element()
        .query_descendants()
        .match_predicate(|e| e.accessible_label().is_some_and(|l| l == "漢"))
        .find_first()
        .expect("單位「漢」");
    let (p, s) = (e.absolute_position(), e.size());
    let p = at(p.x + s.width / 2.0, p.y + s.height / 2.0);

    press(&ui, p, Left);
    assert_eq!((downs.get(), edits.get()), (1, 0), "還沒抬起");
    release(&ui, p, Left);
    assert_eq!(edits.get(), 1, "點一下");
    hold();

    press(&ui, p, Left);
    assert_eq!(downs.get(), 2, "一按下就叫，不等長按");
    hold();
    release(&ui, p, Left);
    assert_eq!(*menus.borrow(), vec!["S2".to_string()], "長按＝右鍵選單");
    assert_eq!(edits.get(), 1, "長按不算");

    // 滑鼠尺寸（PC）：照舊按下就算
    ui.global::<Kit>().set_touch(false);
    let e = ui
        .root_element()
        .query_descendants()
        .match_predicate(|e| e.accessible_label().is_some_and(|l| l == "漢"))
        .find_first()
        .expect("單位「漢」");
    let (p, s) = (e.absolute_position(), e.size());
    let p = at(p.x + s.width / 2.0, p.y + s.height / 2.0);
    press(&ui, p, Left);
    assert_eq!(edits.get(), 2, "滑鼠按下");
    release(&ui, p, Left);
    assert_eq!(edits.get(), 2);
}
