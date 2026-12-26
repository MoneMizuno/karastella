//! 對話框裡的標準文字框：復原、重做與右鍵選單都經過我們自己的把關（src/undo_step.rs、src/text_menu.rs、ui/kit.slint 的
//! `KTextMenu`）。用真的「尋找與取代」對話框，各自開視窗（電腦）與疊在同一個視窗（手機）兩種都跑。

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use karastella_ui_slint::{StudioFindDialog, StudioWindow, window_stack};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, SharedString};

struct Pad(StudioFindDialog);

impl Pad {
    fn send(&self, e: WindowEvent) {
        self.0.window().dispatch_event(e);
    }
    /// 這一輪事件之後的事（屬性變了的處理、選單打開）
    fn settle(&self) {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(40));
    }
    fn press(&self, k: impl Into<SharedString>) {
        let text: SharedString = k.into();
        self.send(WindowEvent::KeyPressed { text: text.clone() });
        self.send(WindowEvent::KeyReleased { text });
        self.settle();
    }
    fn ctrl(&self, k: &str) {
        let ctrl: SharedString = Key::Control.into();
        self.send(WindowEvent::KeyPressed { text: ctrl.clone() });
        self.press(k);
        self.send(WindowEvent::KeyReleased { text: ctrl });
    }
    fn typed(&self, s: &str) {
        for c in s.chars() {
            self.press(c);
        }
    }
    /// Ctrl+Shift+Z（Ctrl+Y 由 undo_step 的測試驗）
    fn redo(&self) {
        let shift: SharedString = Key::Shift.into();
        self.send(WindowEvent::KeyPressed {
            text: shift.clone(),
        });
        self.ctrl("Z");
        self.send(WindowEvent::KeyReleased { text: shift });
    }
    /// 第 `k` 個文字框（0 尋找、1 取代為）的中間偏左
    fn at(&self, k: usize) -> LogicalPosition {
        let mut boxes: Vec<_> = ElementHandle::find_by_element_type_name(&self.0, "LineEdit")
            .filter(|e| e.accessible_role() == Some(AccessibleRole::TextInput))
            .map(|e| (e.absolute_position(), e.size()))
            .collect();
        boxes.sort_by(|a, b| a.0.y.total_cmp(&b.0.y));
        let (p, s) = boxes[k];
        LogicalPosition::new(p.x + 60.0, p.y + s.height / 2.0)
    }
    fn click(&self, k: usize, button: PointerEventButton) {
        let position = self.at(k);
        self.send(WindowEvent::PointerMoved { position });
        self.send(WindowEvent::PointerPressed { position, button });
        self.send(WindowEvent::PointerReleased { position, button });
        self.settle();
    }
    /// 第 `k` 個文字框按右鍵，選復原（假）或重做（真）
    fn menu(&self, k: usize, redo: bool) {
        self.click(k, PointerEventButton::Right);
        assert!(window_stack::popup_open(self.0.window()), "選單打得開");
        for _ in 0..=usize::from(redo) {
            self.press(Key::DownArrow);
        }
        self.press(Key::Return);
        assert!(!window_stack::popup_open(self.0.window()), "選了就收起來");
    }
}

fn both_boxes(p: &Pad) {
    let d = &p.0;
    p.click(0, PointerEventButton::Left);
    p.typed("abc");
    p.ctrl("a");
    p.typed("x");
    p.ctrl("z");
    assert_eq!(d.get_query(), "abc", "一次就回到原本的字");
    p.redo();
    assert_eq!(d.get_query(), "x");
    p.menu(0, false);
    assert_eq!(d.get_query(), "abc", "右鍵選單的復原");
    p.menu(0, true);
    assert_eq!(d.get_query(), "x", "右鍵選單的重做");
    // 直接點到另一格：沒有按過鍵，隔一下自己換好選單
    p.click(1, PointerEventButton::Left);
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(250));
    d.set_replacement("先換一份，才沒有上一輪的紀錄".into());
    p.settle();
    d.set_replacement("".into());
    p.settle();
    for by_menu in [true, false] {
        p.typed("abc");
        p.press(Key::LeftArrow);
        p.typed("x");
        if by_menu {
            p.menu(1, false);
        } else {
            p.ctrl("z");
        }
        assert_eq!(d.get_replacement(), "abc");
        // 復原之後改過字：重做不做事，也不會當掉
        p.ctrl("a");
        p.press(Key::Delete);
        if by_menu {
            p.menu(1, true);
        } else {
            p.redo();
        }
        assert_eq!(d.get_replacement(), "");
    }
}

#[test]
fn the_find_dialog_goes_through_our_own_undo() {
    i_slint_backend_testing::init_no_event_loop();
    for single in [false, true] {
        window_stack::single_window(single);
        let ui = StudioWindow::new().expect("主視窗");
        window_stack::show(&ui).expect("顯示主視窗");
        let d = StudioFindDialog::new().expect("尋找與取代");
        d.set_replace_mode(true);
        window_stack::show(&d).expect("顯示對話框");
        d.window()
            .dispatch_event(WindowEvent::WindowActiveChanged(true));
        let p = Pad(d);
        p.settle();
        both_boxes(&p);
        window_stack::hide(&p.0).expect("關掉");
        window_stack::hide(&ui).expect("關掉");
    }
    window_stack::single_window(false);
}
