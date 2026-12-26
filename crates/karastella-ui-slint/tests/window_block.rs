//! 開著會改專案資料的對話框時，先開的視窗不能操作（design/dialogs §1；src/window_stack.rs 的 PC 那一段）。
//! 每個元件一個不開到螢幕上的視窗，和 PC 一樣。這個檔自己一個行程（Slint 的平台一個行程只能設一次）。
// 用到 Windows 才編的模組（Studio；lib.rs 的說明）
#![cfg(windows)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use karastella_ui_slint::studio_menus::Commands;
use karastella_ui_slint::window_stack;
use karastella_ui_slint::{StudioFindDialog, StudioNameDialog, StudioSpeedDialog, StudioWindow};
use slint::ComponentHandle;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, PointerEventButton, WindowAdapter, WindowEvent};

struct ManyWindows;

impl Platform for ManyWindows {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        let w = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        w.set_size(slint::PhysicalSize::new(1100, 720));
        Ok(w)
    }
}

/// 每個開著的視窗能不能操作（照開的先後）。
fn usable() -> Vec<bool> {
    window_stack::describe().iter().map(|x| x.0).collect()
}

fn click<C: ComponentHandle>(c: &C, x: f32, y: f32) {
    let position = slint::LogicalPosition::new(x, y);
    let button = PointerEventButton::Left;
    let w = c.window();
    w.dispatch_event(WindowEvent::PointerMoved { position });
    w.dispatch_event(WindowEvent::PointerPressed { position, button });
    w.dispatch_event(WindowEvent::PointerReleased { position, button });
}

#[test]
fn a_dialog_that_changes_the_song_blocks_the_windows_opened_before_it() {
    slint::platform::set_platform(Box::new(ManyWindows)).expect("設平台");

    let ui = StudioWindow::new().expect("主視窗");
    let ran: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let r = ran.clone();
    let commands = Commands::attach(&ui, move |id| r.borrow_mut().push(id));
    commands.show("edit.undo", true);
    let closed = Rc::new(Cell::new(0));
    let c = closed.clone();
    window_stack::on_close(&ui, move || {
        c.set(c.get() + 1);
        slint::CloseRequestResponse::KeepWindowShown
    });
    window_stack::show(&ui).expect("顯示主視窗");
    assert_eq!(usable(), [true]);
    assert!(!ui.get_blocked());
    Commands::press_menu(&ui, "edit.undo");
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    assert_eq!((ran.borrow().len(), closed.get()), (1, 1));

    // 尋找不擋：主視窗照樣能操作
    let find = StudioFindDialog::new().expect("尋找");
    window_stack::show(&find).expect("顯示尋找");
    assert_eq!(usable(), [true, true]);

    // 會改資料的：主視窗與尋找都不能操作——點、選單列、✕ 都不做；程式自己要做的照做
    let name = StudioNameDialog::new().expect("名稱");
    window_stack::show(&name).expect("顯示名稱");
    assert_eq!(usable(), [false, false, true]);
    assert!(ui.get_blocked());
    let zoomed = Rc::new(Cell::new(0));
    let z = zoomed.clone();
    ui.on_validation_clicked(move || z.set(z.get() + 1));
    for y in [20.0, 200.0, 400.0, 710.0] {
        for x in [20.0, 300.0, 600.0, 1000.0] {
            click(&ui, x, y);
        }
    }
    assert_eq!(zoomed.get(), 0);
    Commands::press_menu(&ui, "edit.undo");
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    assert_eq!((ran.borrow().len(), closed.get()), (1, 1), "都被擋下");
    Commands::trigger(&ui, "edit.undo");
    assert_eq!(ran.borrow().len(), 2, "對話框裡的按鈕要做的指令照做");

    // 再開一個：只有最上面那個能操作；關掉下面那個，上面的照樣擋著
    let speed = StudioSpeedDialog::new().expect("速度");
    window_stack::show(&speed).expect("顯示速度");
    assert_eq!(usable(), [false, false, false, true]);
    window_stack::hide(&name).expect("關名稱");
    assert_eq!(usable(), [false, false, true]);
    assert!(ui.get_blocked());

    // 從標題列的 ✕ 關掉（沒有經過 hide）：主視窗每一格的檢查把它拿掉
    speed.window().dispatch_event(WindowEvent::CloseRequested);
    window_stack::sweep();
    assert_eq!(usable(), [true, true]);
    assert!(!ui.get_blocked());
    Commands::press_menu(&ui, "edit.undo");
    assert_eq!(ran.borrow().len(), 3);

    // 沒人拿著的對話框不會一直擋著
    {
        let temp = StudioNameDialog::new().expect("暫時的");
        window_stack::show(&temp).expect("顯示暫時的");
        assert!(ui.get_blocked());
        temp.hide().expect("自己收起來");
    }
    window_stack::sweep();
    assert!(!ui.get_blocked());
}
