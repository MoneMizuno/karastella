//! 「翻譯」面板的格子打到一半：點另一列、換分頁、文件或選取從別處改了、捲到看不見，打好的字都要留下來；換了文件才不要。
#![cfg(feature = "studio")]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use i_slint_backend_testing::{AccessibleRole, ElementHandle, ElementQuery};
use karastella_core::edit::selection::{Selection, Station};
use karastella_core::edit::session::{SegAction, Session, TrackSpec};
use karastella_core::ir::{Id, TrackRole};
use karastella_ui_slint::studio_translation::{Host, Panel, TAB};
use karastella_ui_slint::{Kit, StudioPairTab, StudioWindow, studio_seg, studio_table};
use slint::ComponentHandle;
use slint::platform::{PointerEventButton, WindowEvent};

struct Editor {
    ui: StudioWindow,
    s: Rc<RefCell<Session>>,
    panel: Rc<Panel>,
    track: Id,
    main: Id,
    lines: Vec<Id>,
    tapping: Rc<Cell<bool>>,
}

fn settle() {
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));
}

/// 開著「翻譯」分頁的編輯器：一條空的翻譯軌，選在第一行。
fn editor() -> Editor {
    let ui = StudioWindow::new().expect("主視窗");
    ui.global::<Kit>().set_touch(true);
    ui.window().set_size(slint::LogicalSize::new(1300.0, 820.0));
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/formats/a2/016-ruby.lrc");
    let mut s = studio_table::open(&p, None, None).expect("開得起來");
    let (main, lines) = {
        let m = s.document().main_track().expect("主歌詞");
        (m.id, m.lines.iter().map(|l| l.id).collect::<Vec<_>>())
    };
    let (track, _) = s
        .add_track(&TrackSpec {
            role: TrackRole::Translation,
            name: None,
            lang: None,
            scheme: None,
            default_part: None,
            order: None,
        })
        .expect("新增翻譯軌");
    s.select(Selection::at(main, lines[0], Station::Head));
    let s = Rc::new(RefCell::new(s));
    let tapping = Rc::new(Cell::new(false));
    let me: Rc<RefCell<Option<Rc<Panel>>>> = Rc::default();
    let refresh: Rc<dyn Fn()> = {
        let me = me.clone();
        Rc::new(move || {
            let p = me.borrow().clone();
            if let Some(p) = p {
                p.refresh();
            }
        })
    };
    let (s1, s2, s3, t, r) = (
        s.clone(),
        s.clone(),
        s.clone(),
        tapping.clone(),
        refresh.clone(),
    );
    let panel = Panel::new(Host {
        with_session: Rc::new(move |f: &mut dyn FnMut(&mut Session)| {
            f(&mut s1.borrow_mut());
            true
        }),
        tapping: Rc::new(move || t.get()),
        // 主視窗的做法：換選取，下一輪計時器看到選取變了就重排面板
        jump: Rc::new(move |track, line| {
            s2.borrow_mut()
                .select(Selection::at(track, line, Station::Head));
            let r = r.clone();
            slint::Timer::single_shot(std::time::Duration::ZERO, move || r());
        }),
        changed: Rc::new(|| {}),
        status: Rc::new(|_: &str| {}),
    });
    panel.enable_editing(
        Rc::new(move |t, l, text| {
            let mut s = s3.borrow_mut();
            s.select(Selection::at(t, l, Station::Head));
            let rules = studio_seg::rules(None, None);
            let drop = Vec::new();
            let done = s.seg_apply(SegAction::EditText { text, drop }, &rules);
            assert!(matches!(done, Ok(Ok(_))), "改字直接套用");
        }),
        Rc::new(|_: &Session, _: &[&str]| None),
        Rc::new(|_| {}),
    );
    panel.attach(&ui);
    *me.borrow_mut() = Some(panel.clone());
    ui.show().expect("顯示");
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    ui.set_side_tabs(slint::ModelRc::new(slint::VecModel::from(
        ["屬性", "讀音", "翻譯", "驗證"]
            .map(slint::SharedString::from)
            .to_vec(),
    )));
    ui.set_side_tab(TAB);
    panel.set_open(true);
    settle();
    Editor {
        ui,
        s,
        panel,
        track,
        main,
        lines,
        tapping,
    }
}

impl Editor {
    fn at(&self, e: &ElementHandle) -> slint::LogicalPosition {
        let (p, s) = (e.absolute_position(), e.size());
        slint::LogicalPosition::new(p.x + s.width / 2.0, p.y + s.height / 2.0)
    }

    fn click(&self, position: slint::LogicalPosition) {
        let button = PointerEventButton::Left;
        let w = self.ui.window();
        w.dispatch_event(WindowEvent::PointerPressed { position, button });
        w.dispatch_event(WindowEvent::PointerReleased { position, button });
        settle();
    }

    fn cell(&self) -> Option<ElementHandle> {
        let name = self.ui.global::<StudioPairTab>().get_text().column;
        ElementQuery::from_root(&self.ui)
            .match_accessible_role(AccessibleRole::TextInput)
            .find_all()
            .into_iter()
            .find(|e| e.accessible_label().as_ref() == Some(&name) && e.size().width > 0.0)
    }

    /// 在選到的那一列的格子裡打字（不按 Enter）。
    fn write(&self, text: &str) {
        self.click(self.at(&self.cell().expect("格子")));
        for c in text.chars() {
            let text = slint::SharedString::from(c);
            let w = self.ui.window();
            w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            w.dispatch_event(WindowEvent::KeyReleased { text });
        }
        settle();
    }

    /// 點面板的第 `i` 列（主歌詞那一欄）。
    fn click_row(&self, i: usize) {
        let text = self.pair_text(i).0;
        let e = ElementQuery::from_root(&self.ui)
            .find_all()
            .into_iter()
            .rfind(|e| {
                e.accessible_label().as_deref() == Some(text.as_str())
                    && e.absolute_position().x > 800.0
                    && e.size().width > 0.0
            })
            .unwrap_or_else(|| panic!("找不到第 {i} 列「{text}」"));
        self.click(self.at(&e));
    }

    /// 第 `i` 列的（主歌詞, 這條軌的字）。
    fn pair_text(&self, i: usize) -> (String, String) {
        let rows = self.s.borrow().pair_rows(self.track).expect("配對的列");
        (rows[i].main_text.clone(), rows[i].text.clone())
    }

    fn selected(&self) -> Id {
        self.s.borrow().selection().line.expect("有選取").1
    }
}

#[test]
fn clicking_another_row_keeps_what_was_typed_and_moves_there() {
    i_slint_backend_testing::init_no_event_loop();
    let e = editor();
    e.write("aa");
    assert_eq!(e.pair_text(0).1, "", "還沒離開就還沒套用");
    e.click_row(1);
    assert_eq!(e.pair_text(0).1, "aa");
    assert_eq!(e.selected(), e.lines[1], "選到點的那一列");
    // 第二列也打，再點回第一列改已經有的字
    e.write("bb");
    e.click_row(0);
    assert_eq!(e.pair_text(1).1, "bb");
    e.write("c");
    e.click_row(1);
    let first = e.pair_text(0).1;
    assert!(
        first.contains('c') && first.len() == 3,
        "改到的是「{first}」"
    );
    // 一次輸入一步：三次就退乾淨
    for _ in 0..3 {
        e.s.borrow_mut().undo();
    }
    assert_eq!((e.pair_text(0).1, e.pair_text(1).1), Default::default());
}

#[test]
fn switching_the_tab_or_changing_the_selection_elsewhere_keeps_it_too() {
    i_slint_backend_testing::init_no_event_loop();
    let e = editor();
    e.write("aa");
    // 點「屬性」分頁：主程式收到換頁就叫 `set_open`
    let tab = ElementQuery::from_root(&e.ui)
        .match_accessible_role(AccessibleRole::Tab)
        .find_all()
        .into_iter()
        .find(|t| t.accessible_label().as_deref() == Some("屬性"))
        .expect("屬性分頁");
    e.click(e.at(&tab));
    assert_eq!(e.ui.get_side_tab(), 0);
    e.panel.set_open(false);
    settle();
    assert_eq!(e.pair_text(0).1, "aa");

    let e = editor();
    e.write("aa");
    // 快捷鍵把選取移到第三行（格子不會失去焦點），面板照新的選取重排
    let there = Selection::at(e.main, e.lines[2], Station::Head);
    e.s.borrow_mut().select(there);
    e.panel.refresh();
    settle();
    assert_eq!(e.pair_text(0).1, "aa");
    assert_eq!(e.selected(), e.lines[2], "選取留在新的那一行");
}

#[test]
fn finishing_does_nothing_without_a_change_and_forgets_with_a_new_document() {
    i_slint_backend_testing::init_no_event_loop();
    let e = editor();
    let before = e.s.borrow().revision();
    e.click(e.at(&e.cell().expect("格子")));
    assert!(e.panel.finish());
    e.write("a");
    assert!(e.panel.typing());
    // 換文件：不套用，之後焦點離開也不套用
    e.panel.forget();
    e.ui.invoke_end_typing();
    settle();
    e.panel.refresh();
    settle();
    assert!(!e.panel.typing());
    assert_eq!(e.s.borrow().revision(), before, "沒有多一步");

    // 打點模式中不能改：先收尾才進去，就留得住
    e.write("b");
    assert!(e.panel.finish());
    e.tapping.set(true);
    e.panel.refresh();
    settle();
    assert_eq!(e.pair_text(0).1, "b");
}

#[test]
fn scrolling_the_row_out_of_sight_and_back_shows_the_same_text() {
    i_slint_backend_testing::init_no_event_loop();
    let e = editor();
    // 字放大到清單只放得下一、兩列
    e.ui.global::<StudioPairTab>().set_scale(5.0);
    settle();
    e.write("aa");
    let position = e.at(&e.cell().expect("格子"));
    let wheel = |delta_y: f32| {
        e.ui.window().dispatch_event(WindowEvent::PointerScrolled {
            position,
            delta_x: 0.0,
            delta_y,
        });
        settle();
    };
    wheel(-400.0);
    let gone = e.cell().is_none();
    wheel(400.0);
    let shown = e.cell().and_then(|c| c.accessible_value());
    assert!(gone, "捲到看不見，格子拆掉了");
    assert_eq!(shown.as_deref(), Some("aa"));
    assert!(e.panel.finish());
    assert_eq!(e.pair_text(0).1, "aa");
}

#[test]
fn the_line_changed_meanwhile_is_not_overwritten_and_the_selection_is_put_back() {
    i_slint_backend_testing::init_no_event_loop();
    let e = editor();
    e.write("aa");
    assert!(e.panel.finish());
    settle();
    // 歌詞表選著主歌詞第一行，直接改它的翻譯：選取還是主歌詞，接著的「刪除行」不會刪到翻譯
    assert_eq!(e.selected(), e.lines[0]);
    e.write("b");
    assert!(e.panel.finish());
    settle();
    assert_eq!(e.selected(), e.lines[0]);
    assert_eq!(e.pair_text(0).1.len(), 3);

    // 復原拿掉了那一行（新增、改字兩步）：打的字留在同一行主歌詞旁
    e.write("c");
    e.s.borrow_mut().undo();
    e.s.borrow_mut().undo();
    assert_eq!(e.pair_text(0).1, "");
    assert!(e.panel.finish());
    settle();
    let kept = e.pair_text(0).1;
    assert_eq!(kept.len(), 4, "留下「{kept}」");

    // 打字的期間那一行被別的指令改過：不蓋回去，這次的儲存、關閉先不做
    e.write("d");
    {
        let mut s = e.s.borrow_mut();
        let line = s.pair_rows(e.track).expect("配對的列")[0]
            .line
            .expect("有這一行");
        s.select(Selection::at(e.track, line, Station::Head));
        let (text, drop) = ("zz".to_string(), Vec::new());
        let rules = studio_seg::rules(None, None);
        let done = s.seg_apply(SegAction::EditText { text, drop }, &rules);
        assert!(matches!(done, Ok(Ok(_))));
    }
    assert!(!e.panel.finish());
    assert_eq!(e.pair_text(0).1, "zz");
    assert!(e.panel.finish(), "再按一次就做");
}
