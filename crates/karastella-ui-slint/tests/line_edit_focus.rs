//! 原地改字的框（歌詞表）收掉之後，焦點在哪裡：點了別的文字框（屬性分頁的時間）就留在那裡，接著打的字、退格不會落到歌詞表上
//! （退格在歌詞表上是「清除時間」）；按 Enter、Esc 才回歌詞表。
#![cfg(feature = "studio")]

use std::cell::RefCell;
use std::rc::Rc;

use i_slint_backend_testing::{AccessibleRole, ElementQuery};
use karastella_ui_slint::{Kit, StudioProps, StudioTable, StudioWindow, studio_table};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

struct Editor {
    ui: StudioWindow,
    /// 歌詞表收到的按鍵
    keys: Rc<RefCell<Vec<String>>>,
    /// 改字框交出來的（要不要套用, 字）
    done: Rc<RefCell<Vec<(bool, String)>>>,
}

/// 改字框開著、焦點在框裡；右邊是屬性分頁，時間欄寫著 01:40.120。
fn editing(touch: bool) -> Editor {
    let ui = StudioWindow::new().expect("主視窗");
    ui.global::<Kit>().set_touch(touch);
    ui.window().set_size(slint::LogicalSize::new(1300.0, 820.0));
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/formats/a2/016-ruby.lrc");
    let s = studio_table::open(&p, None, None).expect("開得起來");
    let (keys, done) = (Rc::new(RefCell::default()), Rc::new(RefCell::default()));
    let table = ui.global::<StudioTable>();
    table.set_rows(studio_table::rows(&s));
    let log: Rc<RefCell<Vec<String>>> = keys.clone();
    table.on_key(move |t, _, _, _, _| {
        log.borrow_mut().push(t.to_string());
        true
    });
    let props = ui.global::<StudioProps>();
    props.set_form(true);
    let labels = ["時間", "結束", "讀音", "演唱者", "聲部", "行標記", "配對"];
    props.set_labels(ModelRc::new(VecModel::from(
        labels.map(SharedString::from).to_vec(),
    )));
    props.set_time("01:40.120".into());
    // 和主程式同一套：先收掉框，再處理字
    let (w, log) = (ui.as_weak(), done.clone());
    ui.on_line_edit_done(move |commit, text| {
        let ui = w.unwrap();
        if ui.get_line_editing() {
            ui.set_line_editing(false);
            let log: &RefCell<Vec<(bool, String)>> = &log;
            log.borrow_mut().push((commit, text.to_string()));
        }
    });
    ui.show().expect("顯示");
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    ui.set_line_edit_text("かんじ".into());
    ui.set_line_edit_height(48.0);
    ui.set_line_editing(true);
    ui.set_line_edit_caret(9);
    ui.invoke_focus_line_edit();
    settle();
    Editor { ui, keys, done }
}

fn settle() {
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));
}

impl Editor {
    fn press(&self, key: impl Into<SharedString>) {
        let text: SharedString = key.into();
        let w = self.ui.window();
        w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        w.dispatch_event(WindowEvent::KeyReleased { text });
        settle();
    }

    /// 點屬性分頁的時間欄。
    fn click_time(&self) {
        let e = ElementQuery::from_root(&self.ui)
            .match_accessible_role(AccessibleRole::TextInput)
            .find_all()
            .into_iter()
            .find(|e| e.accessible_label().as_deref() == Some("時間"))
            .expect("時間欄");
        let (p, s) = (e.absolute_position(), e.size());
        let position = slint::LogicalPosition::new(p.x + s.width / 2.0, p.y + s.height / 2.0);
        let button = PointerEventButton::Left;
        let w = self.ui.window();
        w.dispatch_event(WindowEvent::PointerPressed { position, button });
        w.dispatch_event(WindowEvent::PointerReleased { position, button });
        settle();
    }

    fn time(&self) -> String {
        self.ui.global::<StudioProps>().get_time().to_string()
    }
}

#[test]
fn clicking_the_time_field_keeps_the_keys_away_from_the_table() {
    i_slint_backend_testing::init_no_event_loop();
    for touch in [true, false] {
        let e = editing(touch);
        e.press("x");
        e.click_time();
        // 改到一半的字照規則留下（移開＝套用）
        assert_eq!(*e.done.borrow(), [(true, "かんじx".to_string())]);
        e.press(Key::End);
        e.press(Key::Backspace);
        assert_eq!(e.time(), "01:40.12", "觸控 {touch}：退格刪的是時間欄的字");
        assert!(
            e.keys.borrow().is_empty(),
            "歌詞表收到 {:?}",
            e.keys.borrow()
        );
    }
}

#[test]
fn enter_and_escape_give_the_keys_back_to_the_table() {
    i_slint_backend_testing::init_no_event_loop();
    for (key, commit) in [(Key::Return, true), (Key::Escape, false)] {
        let e = editing(true);
        e.press(key);
        assert_eq!(*e.done.borrow(), [(commit, "かんじ".to_string())]);
        e.press(Key::DownArrow);
        assert_eq!(e.keys.borrow().len(), 1, "接著的按鍵給歌詞表");
        assert_eq!(e.time(), "01:40.120");
    }
}
