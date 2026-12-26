//! 觸控畫面（橫放的手機、電視、平板）上的選單列：介面庫的選單不會捲，放不下的收進「更多」（build.rs 的 `short_split`）。
//! 每一項都要在畫面裡，按下去的指令要和指令表上的同一個。
//! 平台一個行程只能設一次，所以整個檔只有一個 `#[test]`。
#![cfg(windows)]

use std::cell::RefCell;
use std::rc::Rc;

use i_slint_backend_testing::{ElementHandle, ElementRoot};
use karastella_ui_slint::studio_menus::{Commands, MENUBAR, Menu, Node, STUDIO_IDS};
use karastella_ui_slint::{Kit, StudioWindow};
use slint::ComponentHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};

const MORE: &str = "更多";

/// 開著的選單的一項：字、上緣、下緣。
struct Row {
    at: ElementHandle,
    text: String,
    top: f32,
    bottom: f32,
}

/// 開著的每一層選單的項目（先開的在前）。
fn rows(ui: &StudioWindow) -> Vec<Row> {
    ui.root_element()
        .query_descendants()
        .match_type_name("MenuItem")
        .find_all()
        .into_iter()
        .filter(|e| e.size().height > 0.0)
        .filter_map(|e| {
            let text = e
                .query_descendants()
                .find_all()
                .iter()
                .filter_map(ElementHandle::accessible_label)
                .find(|t| !t.is_empty() && t != "✓")?
                .to_string();
            let (top, h) = (e.absolute_position().y, e.size().height);
            Some(Row {
                at: e,
                text,
                top,
                bottom: top + h,
            })
        })
        .collect()
}

fn close(ui: &StudioWindow) {
    for _ in 0..8 {
        let text: slint::SharedString = Key::Escape.into();
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }
    assert!(rows(ui).is_empty(), "選單關得掉");
}

/// 一層選單按下去的一項：指令，或再開一層（子選單的內容）。
#[derive(Clone, Copy)]
enum Want {
    Id(&'static str),
    Sub(&'static Menu),
}

struct Walk {
    ui: StudioWindow,
    got: Rc<RefCell<Vec<&'static str>>>,
    height: f32,
    /// 每一項都按一次（不然只看位置）
    press: bool,
    items: usize,
    most: usize,
    /// 收成「更多」的有哪幾份（最外層的選單）
    folded: Vec<String>,
}

impl Walk {
    /// 從選單列打開 `path`（每一層的字），回最裡面那一層的項目。
    fn open(&self, path: &[String]) -> Vec<Row> {
        close(&self.ui);
        let title = path[0].clone();
        self.ui
            .root_element()
            .query_descendants()
            .match_type_name("MenuBarItem")
            .find_all()
            .into_iter()
            .find(|e| {
                e.query_descendants()
                    .find_all()
                    .iter()
                    .any(|x| x.accessible_label().as_deref() == Some(title.as_str()))
            })
            .unwrap_or_else(|| panic!("選單列上沒有「{title}」"))
            .mock_single_click(PointerEventButton::Left);
        let mut before = 0;
        for name in &path[1..] {
            let now = rows(&self.ui);
            let at = now[before..]
                .iter()
                .find(|r| r.text == *name)
                .unwrap_or_else(|| panic!("{path:?}：找不到「{name}」"));
            at.at.mock_single_click(PointerEventButton::Left);
            before = now.len();
        }
        rows(&self.ui).into_iter().skip(before).collect()
    }

    /// 走完 `path` 這一層；`want`＝照指令表，這一層（含收進「更多」的）依序該有的。
    fn level(&mut self, path: &[String], want: &[(String, Want)]) {
        let got = self.open(path);
        let texts: Vec<String> = got.iter().map(|r| r.text.clone()).collect();
        self.most = self.most.max(got.len());
        for r in &got {
            assert!(
                r.top >= -0.5 && r.bottom <= self.height + 0.5,
                "{path:?}「{}」在 {:.0}～{:.0}，畫面高 {}",
                r.text,
                r.top,
                r.bottom,
                self.height
            );
        }
        let more = texts.last().is_some_and(|t| t == MORE);
        let here = texts.len() - usize::from(more);
        let names: Vec<&String> = want.iter().map(|w| &w.0).collect();
        assert_eq!(
            texts[..here].iter().collect::<Vec<_>>(),
            names[..here],
            "{path:?}"
        );
        assert!(more || here == want.len(), "{path:?} 少了項目");
        for (text, w) in &want[..here] {
            let mut next = path.to_vec();
            next.push(text.clone());
            match w {
                Want::Id(id) => {
                    self.items += 1;
                    if self.press {
                        self.got.borrow_mut().clear();
                        let at = self.open(path);
                        at.iter()
                            .find(|r| r.text == *text)
                            .expect("剛才還在")
                            .at
                            .mock_single_click(PointerEventButton::Left);
                        assert_eq!(*self.got.borrow(), [*id], "{next:?}");
                    }
                }
                // 內容由程式填的，這裡是空的
                Want::Sub(m) if m.children.is_empty() => {}
                Want::Sub(m) => self.level(&next, &wants(m.children)),
            }
        }
        if more {
            if path.len() == 1 {
                self.folded.push(path[0].clone());
            }
            let mut next = path.to_vec();
            next.push(MORE.into());
            self.level(&next, &want[here..]);
        }
    }
}

fn wants(nodes: &'static [Node]) -> Vec<(String, Want)> {
    nodes
        .iter()
        .filter_map(|n| match n {
            Node::Item(id, text) => Some((shown(text), Want::Id(id))),
            Node::Menu(m) => Some((shown(m.text), Want::Sub(m))),
            Node::Separator => None,
        })
        .collect()
}

/// 字裡的產品名稱執行時才代入；「關於 Qt」在這裡是「關於 Slint」。
fn shown(text: &str) -> String {
    let text = text.replace("關於 Qt(", "關於 Slint(");
    text.replace(
        "{studio}",
        karastella_core::brand::english(karastella_core::brand::App::Studio),
    )
}

#[test]
fn every_item_fits_on_a_short_screen_and_runs_its_own_command() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = StudioWindow::new().unwrap();
    ui.global::<Kit>().set_touch(true);
    let got = Rc::new(RefCell::new(Vec::<&'static str>::new()));
    let g = got.clone();
    let cmds = Commands::attach(&ui, move |id| g.borrow_mut().push(id));
    for id in STUDIO_IDS {
        cmds.show(id, true);
    }
    ui.show().unwrap();
    let mut walk = Walk {
        ui: ui.clone_strong(),
        got,
        height: 0.0,
        press: true,
        items: 0,
        most: 0,
        folded: Vec::new(),
    };
    let settle = || {
        for _ in 0..3 {
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));
        }
    };
    let mut counts = Vec::new();
    // 手機橫放（編輯器裡狀態列、手勢列收起來）、電視、平板：放不下的才收
    for (w, h, folded) in [
        (800.0, 360.0, 7),
        (890.0, 393.0, 7),
        (960.0, 540.0, 4),
        (1280.0, 777.0, 1),
        (1280.0, 800.0, 1),
        (1400.0, 1000.0, 0),
    ] {
        ui.window().set_size(slint::LogicalSize::new(w, h));
        settle();
        (walk.height, walk.press) = (h, h == 360.0 || h == 777.0);
        (walk.items, walk.most) = (0, 0);
        walk.folded.clear();
        for n in MENUBAR {
            let Node::Menu(m) = n else { continue };
            walk.level(&[shown(m.text)], &wants(m.children));
        }
        println!("{w}×{h}：{} 項，一層最多 {} 項", walk.items, walk.most);
        assert_eq!(walk.folded.len(), folded, "{w}×{h}：{:?}", walk.folded);
        counts.push(walk.items);
    }
    assert!(
        counts.iter().all(|n| *n == counts[0] && *n > 150),
        "{counts:?}"
    );
}
