//! 文字框的復原與重做（src/undo_step.rs）：用真的 Slint 文字框。

#[path = "../src/undo_step.rs"]
mod undo_step;

use i_slint_core::input::{InternalKeyEvent, KeyEvent, KeyEventType};
use slint::platform::software_renderer::SoftwareRenderer;
use slint::platform::{
    Clipboard, Key, Platform, PointerEventButton, Renderer, WindowAdapter, WindowEvent,
};
use slint::private_unstable_api::re_exports::{ItemTreeVTable, VRc};
use slint::{ComponentHandle, LogicalPosition, PhysicalSize, PlatformError, SharedString, Window};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};

slint::slint! {
    #[edition = "1.19"]
    // 和 Slint 的 LineEditBase 一樣的排法（右鍵選單包著輸入框、輸入框不報輔助角色、選單直接叫它的復原與重做）
    component Line inherits Rectangle {
        in-out property <string> text <=> input.text;
        in property <bool> locked;
        forward-focus: input;
        ContextMenuArea {
            Menu {
                MenuItem { title: "Undo"; activated => { input.undo(); } }
                MenuItem { title: "Redo"; activated => { input.redo(); } }
                MenuItem { title: "Paste"; activated => { input.paste(); } }
            }
            input := TextInput { single-line: true; read-only: root.locked; accessible-role: none; }
        }
    }
    export component Fields inherits Window {
        in-out property <string> text <=> line.text;
        in-out property <string> many <=> lines.text;
        in property <bool> locked;
        callback key(string, bool) -> bool;
        callback focused();
        in property <length> menu-x;
        in property <length> menu-y;
        in property <int> menu-seq;
        callback picked(int);
        changed menu-seq => { menu.show({ x: self.menu-x, y: self.menu-y }); }
        public function to-line() { line.focus(); }
        public function to-many() { lines.focus(); }
        width: 600px;
        height: 400px;
        forward-focus: line;
        menu := ContextMenuArea {
            x: 0;
            y: 0;
            width: 0;
            height: 0;
            enabled: false;
            Menu {
                MenuItem { title: "Undo"; activated => { root.picked(0); } }
                MenuItem { title: "Redo"; activated => { root.picked(1); } }
                MenuItem { title: "Cut"; activated => { root.picked(2); } }
                MenuItem { title: "Copy"; activated => { root.picked(3); } }
                MenuItem { title: "Paste"; activated => { root.picked(4); } }
                MenuItem { title: "Select All"; activated => { root.picked(5); } }
            }
        }
        FocusScope {
            capture-key-pressed(e) => {
                root.focused();
                e.modifiers.control && root.key(e.text, e.modifiers.shift) ? accept : reject
            }
            line := Line { x: 0; y: 0; width: 600px; height: 32px; locked: root.locked; }
            lines := TextInput { x: 0; y: 40px; width: 600px; height: 100px; single-line: false; }
        }
    }
}

struct Adapter {
    window: Window,
    renderer: SoftwareRenderer,
}

impl WindowAdapter for Adapter {
    fn window(&self) -> &Window {
        &self.window
    }
    fn size(&self) -> PhysicalSize {
        PhysicalSize::new(600, 400)
    }
    fn renderer(&self) -> &dyn Renderer {
        &self.renderer
    }
}

struct Fake(Rc<Adapter>, RefCell<Option<String>>);

impl Platform for Fake {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
    fn set_clipboard_text(&self, text: &str, _: Clipboard) {
        *self.1.borrow_mut() = Some(text.into());
    }
    fn clipboard_text(&self, _: Clipboard) -> Option<String> {
        self.1.borrow().clone()
    }
}

struct Pad {
    ui: Fields,
    many: bool,
    asked: Rc<RefCell<Vec<undo_step::Ask>>>,
    turn: Cell<bool>,
}

impl Pad {
    fn new() -> Self {
        let adapter = Rc::new_cyclic(|w: &Weak<Adapter>| Adapter {
            window: Window::new(w.clone() as Weak<dyn WindowAdapter>),
            renderer: SoftwareRenderer::new(),
        });
        slint::platform::set_platform(Box::new(Fake(adapter, RefCell::default())))
            .expect("假的平台");
        let ui = Fields::new().expect("畫面");
        let w = ui.as_weak();
        ui.on_key(move |text, shift| {
            w.upgrade()
                .is_some_and(|ui| undo_step::key(ui.window(), &text, shift))
        });
        let w = ui.as_weak();
        let asked: Rc<RefCell<Vec<undo_step::Ask>>> = Rc::default();
        let log = asked.clone();
        let open: undo_step::Open = Rc::new(move |a| {
            log.borrow_mut().push(a);
            if let Some(ui) = w.upgrade() {
                ui.set_menu_x(a.x);
                ui.set_menu_y(a.y);
                ui.set_menu_seq(ui.get_menu_seq() + 1);
            }
        });
        let w = ui.as_weak();
        let tree: VRc<ItemTreeVTable, _> = ui.clone_strong().into();
        let tree = VRc::downgrade(&VRc::into_dyn(tree));
        ui.on_focused(move || {
            if let Some(ui) = w.upgrade() {
                undo_step::own_menu(ui.window(), &tree, &open);
            }
        });
        let w = ui.as_weak();
        ui.on_picked(move |k| {
            if let Some(ui) = w.upgrade() {
                undo_step::pick(ui.window(), k);
            }
        });
        ui.show().expect("顯示");
        ui.window()
            .dispatch_event(WindowEvent::WindowActiveChanged(true));
        ui.invoke_to_line();
        Self {
            ui,
            many: false,
            asked,
            turn: Cell::default(),
        }
    }
    /// 換一份新的內容：先換成別的，和上一份剛好一樣時 Slint 才會把紀錄放掉
    fn start(&mut self, many: bool, text: &str) {
        self.many = many;
        for t in ["換一份", text] {
            if many {
                self.ui.set_many(t.into());
                self.ui.invoke_to_many();
            } else {
                self.ui.set_text(t.into());
                self.ui.invoke_to_line();
            }
            self.settle();
        }
        self.press(Key::End.into());
    }
    fn text(&self) -> String {
        if self.many {
            self.ui.get_many()
        } else {
            self.ui.get_text()
        }
        .into()
    }
    /// 讓「屬性變了」的處理跑完（真的程式裡每一輪事件之後都會跑）
    fn settle(&self) {
        slint::platform::update_timers_and_animations();
    }
    fn send(&self, e: WindowEvent) {
        self.ui.window().dispatch_event(e);
    }
    fn press(&self, text: SharedString) {
        self.send(WindowEvent::KeyPressed { text: text.clone() });
        self.send(WindowEvent::KeyReleased { text });
        self.settle();
    }
    fn hold(&self, with: Key, text: SharedString) {
        let with: SharedString = with.into();
        self.send(WindowEvent::KeyPressed { text: with.clone() });
        self.send(WindowEvent::KeyPressed { text: text.clone() });
        self.send(WindowEvent::KeyReleased { text });
        self.send(WindowEvent::KeyReleased { text: with });
        self.settle();
    }
    fn typed(&self, s: &str) {
        for c in s.chars() {
            self.press(SharedString::from(c));
        }
    }
    fn commit(&self, s: &str) {
        let mut key_event = KeyEvent::default();
        key_event.text = s.into();
        self.send(WindowEvent::internal(InternalKeyEvent {
            event_type: KeyEventType::CommitComposition,
            key_event,
            ..Default::default()
        }));
        self.settle();
    }
    fn ctrl(&self, k: &str) {
        self.hold(Key::Control, k.into());
    }
    fn undo(&self) {
        self.ctrl("z");
    }
    /// 重做：兩種按法輪流用
    fn redo(&self) {
        let turn = self.turn.get();
        self.turn.set(!turn);
        if turn && !cfg!(target_os = "macos") {
            self.ctrl("y");
        } else {
            let (c, s): (SharedString, SharedString) = (Key::Control.into(), Key::Shift.into());
            self.send(WindowEvent::KeyPressed { text: c.clone() });
            self.send(WindowEvent::KeyPressed { text: s.clone() });
            self.press("Z".into());
            self.send(WindowEvent::KeyReleased { text: s });
            self.send(WindowEvent::KeyReleased { text: c });
        }
    }
    /// 右鍵選單：按右鍵、選第 `k` 項（0 復原、1 重做、2 剪下、3 複製、4 貼上、5 全選）。多行的那一格沒有選單，直接做
    fn menu(&self, k: usize) {
        if self.many {
            match k {
                0 | 1 => {
                    undo_step::step(self.ui.window(), k == 1);
                    self.settle();
                }
                2 => self.ctrl("x"),
                3 => self.ctrl("c"),
                4 => self.ctrl("v"),
                _ => self.ctrl("a"),
            }
            return;
        }
        let position = LogicalPosition::new(30.0, 16.0);
        let button = PointerEventButton::Right;
        let n = self.asked.borrow().len();
        self.send(WindowEvent::PointerMoved { position });
        self.send(WindowEvent::PointerPressed { position, button });
        self.send(WindowEvent::PointerReleased { position, button });
        self.settle();
        let last = self.asked.borrow().get(n).copied().expect("開了我們的選單");
        assert_eq!((last.x, last.y), (30.0, 16.0));
        assert_eq!(last.filled, !self.text().is_empty());
        for _ in 0..=k {
            self.press(Key::DownArrow.into());
        }
        self.press(Key::Return.into());
    }
}

/// 選取之後打字、貼上、輸入法確定：復原一次就回到原本的字，重做一次就回到改好的。
fn replaced_text_comes_back_in_one_step(p: &mut Pad) {
    for many in [false, true] {
        for by in 0..3 {
            p.start(many, "あいう");
            p.ctrl("a");
            match by {
                0 => p.typed("xy"),
                1 => p.commit("さくら"),
                _ => {
                    p.ctrl("c");
                    p.ctrl("a");
                    p.ctrl("v");
                    p.typed("え");
                }
            }
            let done = p.text();
            p.undo();
            assert_eq!(p.text(), "あいう", "{many} {by}");
            p.redo();
            assert_eq!(p.text(), done, "{many} {by}");
            // 游標在剛補回來的字後面
            p.typed("!");
            assert_eq!(p.text(), format!("{done}!"), "{many} {by}");
        }
    }
}

/// 復原之後又改了字：重做不做事，不會插到舊的位置（落在一個字的中間時整個程式會當掉）。
fn redo_after_a_new_edit_does_nothing(p: &mut Pad) {
    for many in [false, true] {
        p.start(many, "");
        p.typed("あいう");
        p.press(Key::LeftArrow.into());
        p.typed("x");
        p.undo();
        assert_eq!(p.text(), "あいう");
        p.ctrl("a");
        p.press(Key::Delete.into());
        assert_eq!(p.text(), "");
        p.redo();
        assert_eq!(p.text(), "");
        // 之前的復原都還在
        p.undo();
        assert_eq!(p.text(), "あいう");
        p.undo();
        assert_eq!(p.text(), "");
        p.redo();
        assert_eq!(p.text(), "あいう");
        p.redo();
        assert_eq!(p.text(), "");
        p.redo();
        assert_eq!(p.text(), "");
    }
}

/// 重做之後游標在剛補回來的字後面、剛刪掉的地方，旁邊有一樣的字也一樣。
fn the_caret_after_redo(p: &mut Pad) {
    for many in [false, true] {
        for text in ["", "ヌヌ", "ヌヌヌヌ"] {
            // 在中間打一個一樣的字
            p.start(many, text);
            let half = text.chars().count() / 2;
            for _ in 0..half {
                p.press(Key::LeftArrow.into());
            }
            p.typed("ヌ");
            p.undo();
            p.redo();
            p.typed("|");
            let want = |at: usize| {
                let mut c: Vec<char> = "ヌ".repeat(text.chars().count() + 1).chars().collect();
                c.insert(at, '|');
                c.into_iter().collect::<String>()
            };
            assert_eq!(p.text(), want(text.chars().count() - half + 1));
            // 刪掉前一個字、後一個字
            for (key, at) in [(Key::Backspace, 1), (Key::Delete, 2)] {
                p.start(many, "ヌヌヌヌ");
                p.press(Key::Home.into());
                p.press(Key::RightArrow.into());
                p.press(Key::RightArrow.into());
                p.press(key.into());
                assert_eq!(p.text(), "ヌヌヌ");
                p.undo();
                p.redo();
                p.typed("|");
                assert_eq!(p.text().chars().position(|c| c == '|'), Some(at));
            }
        }
    }
}

/// 按鍵與右鍵選單輪流用：算的是同一份。
fn keys_and_the_menu_share_one_history(p: &mut Pad) {
    for many in [false, true] {
        p.start(many, "");
        p.typed("あいう");
        p.press(Key::LeftArrow.into());
        p.typed("x");
        p.menu(0);
        assert_eq!(p.text(), "あいう");
        p.redo();
        assert_eq!(p.text(), "あいxう");
        p.undo();
        p.menu(1);
        assert_eq!(p.text(), "あいxう");
        p.menu(0);
        p.undo();
        assert_eq!(p.text(), "");
        p.menu(1);
        p.redo();
        assert_eq!(p.text(), "あいxう");
    }
}

/// 正在組字時不動；不能改的、焦點不在文字框上的不接這兩個鍵。
fn composing_and_read_only(p: &mut Pad) {
    p.start(false, "");
    p.typed("ab");
    let mut key_event = KeyEvent::default();
    key_event.text = SharedString::default();
    p.send(WindowEvent::internal(InternalKeyEvent {
        event_type: KeyEventType::UpdateComposition,
        key_event,
        preedit_text: "か".into(),
        ..Default::default()
    }));
    p.undo();
    assert_eq!(p.text(), "ab");
    p.commit("か");
    assert_eq!(p.text(), "abか");
    p.undo();
    assert_eq!(p.text(), "");
    p.ui.set_locked(true);
    assert!(!undo_step::step(p.ui.window(), true), "不能改的");
    p.ui.set_locked(false);
    p.redo();
    assert_eq!(p.text(), "abか");
}

/// 隨機操作：不當掉；復原只會停在畫面上出現過的字；一路復原到底是一開始的字、一路重做回到最後的字；改過之後重做不做事。
fn random_edits(p: &mut Pad) {
    let mut seed = 20u64;
    let mut roll = move |n: u64| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % n
    };
    let rounds = std::env::var("UNDO_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(150);
    for round in 0..rounds {
        let many = round % 3 == 2;
        let first = ["", "あいう", "one two"][roll(3) as usize];
        p.start(many, first);
        let mut seen: HashSet<String> = [p.text()].into();
        let mut log = Vec::new();
        for _ in 0..roll(40) + 5 {
            let op = roll(24);
            match op {
                0..=3 => p.typed(["あ", "x", "漢", " "][roll(4) as usize]),
                4 | 5 => p.commit(["さくら", "k", "🎵"][roll(3) as usize]),
                6 => p.press(Key::Backspace.into()),
                7 => p.press(Key::Delete.into()),
                8 => p.press([Key::LeftArrow, Key::RightArrow][roll(2) as usize].into()),
                9 => p.hold(
                    Key::Shift,
                    [Key::LeftArrow, Key::RightArrow, Key::Home][roll(3) as usize].into(),
                ),
                10 => p.ctrl("a"),
                11 => p.ctrl(["c", "x", "v"][roll(3) as usize]),
                12 | 13 => p.undo(),
                14 | 15 => p.redo(),
                16 | 17 => p.menu(0),
                18 | 19 => p.menu(1),
                20 | 21 => p.menu(4),
                22 => p.menu(2),
                _ => p.menu(5),
            }
            let now = p.text();
            log.push(format!("{op}:{now}"));
            let steps = (12..20).contains(&op);
            assert!(
                !steps || seen.contains(&now),
                "第 {round} 輪停在沒有出現過的字：{log:?}"
            );
            seen.insert(now);
        }
        // 一路復原到底、一路重做回來
        let last = p.text();
        let mut back = vec![last.clone()];
        loop {
            p.undo();
            let now = p.text();
            if back.last() == Some(&now) {
                break;
            }
            assert!(seen.contains(&now), "第 {round} 輪：{now}：{log:?}");
            back.push(now);
            assert!(back.len() < 200, "第 {round} 輪停不下來：{log:?}");
        }
        assert_eq!(p.text(), first, "第 {round} 輪：{log:?}");
        while back.pop().is_some() {
            let Some(want) = back.last() else { break };
            p.redo();
            assert_eq!(&p.text(), want, "第 {round} 輪重做：{log:?}");
        }
        assert_eq!(p.text(), last);
    }
}

// 平台只能設一次、畫面只能在一條執行緒上：全部放在一個測試裡依序跑
#[test]
fn undo_and_redo_in_text_boxes() {
    let mut p = Pad::new();
    replaced_text_comes_back_in_one_step(&mut p);
    redo_after_a_new_edit_does_nothing(&mut p);
    the_caret_after_redo(&mut p);
    keys_and_the_menu_share_one_history(&mut p);
    composing_and_read_only(&mut p);
    random_edits(&mut p);
}
