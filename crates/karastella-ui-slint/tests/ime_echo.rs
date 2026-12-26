//! 螢幕鍵盤輸入（android/slint-backend/ime_echo.rs、ime_change.rs）：用真的 Slint 輸入框，重播輸入法送來的更新，
//! 看回報給 Android 的內容。Android 那一邊（`SlintInputView`）的規則照抄在 [`Android`]。

#[path = "../android/slint-backend/ime_change.rs"]
mod ime_change;
#[path = "../android/slint-backend/ime_echo.rs"]
mod ime_echo;

use i_slint_core::InternalToken;
use i_slint_core::input::{InternalKeyEvent, KeyEvent, KeyEventType};
use i_slint_core::window::{
    InputMethodProperties, InputMethodRequest, WindowAdapterInternal, WindowInner,
};
use ime_change::{ImeChange, Update};
use ime_echo::{ImeEcho, from_focused};
use slint::platform::software_renderer::SoftwareRenderer;
use slint::platform::{Platform, Renderer, WindowAdapter, WindowEvent};
use slint::private_unstable_api::re_exports::{ItemTreeVTable, VRc};
use slint::{ComponentHandle, PhysicalSize, PlatformError, SharedString, Window};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

slint::slint! {
    #[edition = "1.19"]
    export component Field inherits Window {
        in-out property <string> text <=> input.text;
        in-out property <string> other <=> second.text;
        callback edited(string);
        public function to-second() { second.focus(); }
        public function to-first() { input.focus(); }
        public function leave() { input.clear-focus(); }
        width: 600px;
        height: 60px;
        forward-focus: input;
        input := TextInput {
            single-line: true;
            edited => { root.edited(self.text); }
        }
        second := TextInput { y: 30px; single-line: true; }
    }
}

/// 送回 Android 的一次通知：文字（含組字）、游標、組字的範圍。位置以字算（測試用的字都在基本平面，同 UTF-16）
#[derive(Clone, Debug, PartialEq)]
struct Echo {
    text: String,
    cursor: usize,
    anchor: usize,
    compose: (usize, usize),
}

/// 同後端的 `set_imm_data`：把組字插回文字裡
fn echo(p: &InputMethodProperties) -> Echo {
    let mut text = p.text.to_string();
    let (mut cursor, mut anchor) = (
        p.cursor_position,
        p.anchor_position.unwrap_or(p.cursor_position),
    );
    let len = p.preedit_text.len();
    text.insert_str(p.preedit_offset, &p.preedit_text);
    if cursor >= p.preedit_offset {
        cursor += len;
    }
    if anchor >= p.preedit_offset {
        anchor += len;
    }
    let at = |byte: usize| text[..byte].chars().count();
    Echo {
        cursor: at(cursor),
        anchor: at(anchor),
        compose: (at(p.preedit_offset), at(p.preedit_offset + len)),
        text: text.clone(),
    }
}

/// 只記下通知的視窗
struct Adapter {
    window: Window,
    renderer: SoftwareRenderer,
    ime_echo: ImeEcho<InputMethodProperties>,
    ime_change: ImeChange,
    /// 假裝沒有這份修改
    upstream: Cell<bool>,
    sent: RefCell<Vec<Echo>>,
}

impl WindowAdapter for Adapter {
    fn window(&self) -> &Window {
        &self.window
    }
    fn size(&self) -> PhysicalSize {
        PhysicalSize::new(600, 60)
    }
    fn renderer(&self) -> &dyn Renderer {
        &self.renderer
    }
    fn internal(&self, _: InternalToken) -> Option<&dyn WindowAdapterInternal> {
        Some(self)
    }
}

impl WindowAdapterInternal for Adapter {
    fn input_method_request(&self, request: InputMethodRequest) {
        match request {
            InputMethodRequest::Enable(p) => {
                self.ime_echo.forget();
                self.sent.borrow_mut().push(echo(&p));
            }
            InputMethodRequest::Update(p) => {
                if let Some(p) = self.ime_echo.offer(p) {
                    self.sent.borrow_mut().push(echo(&p));
                }
            }
            InputMethodRequest::Disable => {
                if !self.upstream.get() {
                    self.ime_change.leaving(&self.window);
                }
                self.ime_echo.forget();
            }
            _ => {}
        }
    }
}

impl Adapter {
    /// 上游的做法：整段刪掉再寫回去
    fn whole_text(&self, e: &Echo) -> InternalKeyEvent {
        let byte = |at: usize| e.text.char_indices().nth(at).map_or(e.text.len(), |c| c.0);
        let (from, to) = (byte(e.compose.0), byte(e.compose.1));
        let outside = |at: usize| {
            let at = byte(at);
            (if at <= from {
                at
            } else if at >= to {
                from + (at - to)
            } else {
                from
            }) as i32
        };
        let mut key_event = KeyEvent::default();
        key_event.text = SharedString::from(format!("{}{}", &e.text[..from], &e.text[to..]));
        let composing = from != to;
        InternalKeyEvent {
            event_type: if composing {
                KeyEventType::UpdateComposition
            } else {
                KeyEventType::CommitComposition
            },
            preedit_text: e.text[from..to].into(),
            preedit_selection: composing.then_some(0..(to - from) as i32),
            replacement_range: Some(i32::MIN..i32::MAX),
            cursor_position: Some(outside(e.cursor)),
            anchor_position: Some(outside(e.anchor)),
            key_event,
            ..Default::default()
        }
    }

    /// 同後端的 `callback_update_text`
    fn update_text(&self, e: &Echo) {
        let byte = |at: usize| e.text.char_indices().nth(at).map_or(e.text.len(), |c| c.0);
        let event = if self.upstream.get() {
            self.whole_text(e)
        } else {
            self.ime_echo.hold();
            self.ime_change.event(
                &self.window,
                Update {
                    text: &e.text,
                    cursor: byte(e.cursor),
                    anchor: byte(e.anchor),
                    compose: byte(e.compose.0)..byte(e.compose.1),
                },
            )
        };
        self.window.dispatch_event(WindowEvent::internal(event));
        if let Some(last) = self.ime_echo.release()
            && from_focused(&self.window, &last)
        {
            self.sent.borrow_mut().push(echo(&last));
        }
    }
}

struct Fake(Rc<Adapter>);
impl Platform for Fake {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }
}

/// Android 那一邊的可編輯文字：`SlintInputView.setText()` 與 `BaseInputConnection` 的規則
struct Android {
    slint: Rc<Adapter>,
    text: Vec<char>,
    cursor: usize,
    compose: Option<(usize, usize)>,
    /// 回報把文字換掉了幾次：組字的標記因此消失，輸入法會跟不上
    overwritten: usize,
}

impl Android {
    fn read(&mut self) {
        for e in self.slint.sent.take() {
            let new: Vec<char> = e.text.chars().collect();
            if new != self.text {
                self.text = new;
                self.compose = None;
                self.overwritten += 1;
            }
            self.cursor = e.cursor;
        }
    }

    /// 換掉組字中的字（沒有就插在游標），同 `BaseInputConnection.replaceText()`
    fn put(&mut self, s: &str, composing: bool) {
        let (from, to) = self.compose.unwrap_or((self.cursor, self.cursor));
        self.text.splice(from..to, s.chars());
        self.cursor = from + s.chars().count();
        self.compose = (composing && !s.is_empty()).then_some((from, self.cursor));
        self.report();
    }
    fn compose(&mut self, s: &str) {
        self.put(s, true);
    }
    fn commit(&mut self, s: &str) {
        self.put(s, false);
    }
    fn delete_before(&mut self, n: usize) {
        self.text.drain(self.cursor - n..self.cursor);
        self.cursor -= n;
        self.report();
    }
    /// `SlintEditable.update()`：排給 Slint，再讀它的回報
    fn report(&mut self) {
        self.slint.update_text(&Echo {
            text: self.text.iter().collect(),
            cursor: self.cursor,
            anchor: self.cursor,
            compose: self.compose.unwrap_or((self.cursor, self.cursor)),
        });
        self.read();
    }
    fn shown(&self) -> String {
        self.text.iter().collect()
    }
}

fn setup() -> (Field, Rc<Adapter>) {
    let adapter = Rc::new_cyclic(|w: &Weak<Adapter>| Adapter {
        window: Window::new(w.clone() as Weak<dyn WindowAdapter>),
        renderer: SoftwareRenderer::new(),
        ime_echo: ImeEcho::default(),
        ime_change: ImeChange::default(),
        upstream: Cell::new(false),
        sent: RefCell::default(),
    });
    slint::platform::set_platform(Box::new(Fake(adapter.clone()))).expect("假的平台");
    let ui = Field::new().expect("輸入框");
    ui.show().expect("顯示");
    adapter
        .window
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    (ui, adapter)
}

/// 換上另一個內容（開、關對話框時的做法），停在它的輸入框
fn switch(slint: &Rc<Adapter>, to: &Field) {
    let tree: VRc<ItemTreeVTable, _> = to.clone_strong().into();
    WindowInner::from_pub(&slint.window).set_component(&VRc::into_dyn(tree));
    to.invoke_to_first();
}

/// 點在第 `cursor` 個字後面，開始輸入
fn open(ui: &Field, slint: &Rc<Adapter>, text: &str, cursor: usize) -> Android {
    let mut a = Android {
        slint: slint.clone(),
        text: text.chars().collect(),
        cursor,
        compose: None,
        overwritten: 0,
    };
    ui.set_text(text.into());
    a.report();
    a.overwritten = 0;
    a
}

#[test]
fn typing_in_the_middle_keeps_the_composition_and_never_repeats_a_letter() {
    let (ui, slint) = setup();

    // 每一種輸入：Android 那一邊的文字一次都不會被回報換掉，組字的標記一直在
    for (text, cursor) in [("つくえ", 0), ("つくえ", 1), ("つくえ", 3), ("", 0)] {
        let (head, tail): (String, String) = (
            text.chars().take(cursor).collect(),
            text.chars().skip(cursor).collect(),
        );
        let mut a = open(&ui, &slint, text, cursor);
        // 假名：組字、換成漢字、確定
        a.compose("あ");
        assert_eq!(a.shown(), format!("{head}あ{tail}"));
        a.compose("あい");
        a.compose("愛");
        assert_eq!(a.compose, Some((cursor, cursor + 1)));
        a.commit("愛");
        // 注音：組字中的符號換成字
        a.compose("ㄇ");
        a.compose("ㄇㄚ˙");
        a.commit("嗎");
        // 直接輸入數字、刪掉一個字、組字刪到空
        a.commit("2");
        a.commit("3");
        a.delete_before(1);
        a.compose("k");
        a.compose("");
        let want = format!("{head}愛嗎2{tail}");
        assert_eq!((a.shown(), a.overwritten), (want.clone(), 0));
        assert_eq!((a.cursor, a.compose), (cursor + 3, None));
        assert_eq!(ui.get_text(), want);
    }

    // 電視的 Gboard 實際送來的順序（在第一個字後面打假名、刪光、再刪前面的字、選字、打英文與數字）
    let mut a = open(&ui, &slint, "つくえ", 1);
    for s in ["あ", "ああ", "ああか", "ああ", "あ", ""] {
        a.compose(s);
        assert_eq!((a.shown(), a.overwritten), (format!("つ{s}くえ"), 0));
    }
    // 沒有組字時，刪除鍵由 Slint 收：回報本來就會換掉文字
    let key: SharedString = slint::platform::Key::Backspace.into();
    slint
        .window
        .dispatch_event(WindowEvent::KeyPressed { text: key.clone() });
    slint
        .window
        .dispatch_event(WindowEvent::KeyReleased { text: key });
    a.read();
    assert_eq!((a.shown().as_str(), a.cursor), ("くえ", 0));
    a.overwritten = 0;
    a.compose("め");
    a.commit("め");
    for s in ["k", "kl", "kl2", "kl22", "kl22k"] {
        a.compose(s);
    }
    a.commit("kl22k");
    assert_eq!((a.shown().as_str(), a.overwritten), ("めkl22kくえ", 0));

    // App 在這期間改了文字：改過的結果送得到
    let weak = ui.as_weak();
    ui.on_edited(move |t| {
        if let Some(ui) = weak.upgrade() {
            ui.set_text(t.replace('x', "").as_str().into());
        }
    });
    let mut a = open(&ui, &slint, "12", 1);
    a.commit("x");
    assert_eq!((a.shown().as_str(), a.overwritten), ("12", 1));

    // 套用的期間焦點換到另一個欄位：Android 拿到的是新欄位的內容，舊欄位的不會蓋上去
    let weak = ui.as_weak();
    ui.set_other("べつ".into());
    let mut a = open(&ui, &slint, "つくえ", 1);
    ui.on_edited(move |_| weak.unwrap().invoke_to_second());
    a.commit("あ");
    assert_eq!(a.shown(), "べつ");
    assert_eq!(ui.get_other(), "べつ");

    // 期間失去焦點、沒有換到別的欄位：不送
    ui.on_edited(|_| {});
    ui.invoke_to_first();
    let mut a = open(&ui, &slint, "つくえ", 1);
    let weak = ui.as_weak();
    ui.on_edited(move |_| weak.unwrap().invoke_leave());
    a.commit("あ");
    assert_eq!((a.shown().as_str(), a.overwritten), ("つあくえ", 0));
    ui.on_edited(|_| {});
    ui.invoke_to_first();

    // 期間換上別的內容（關掉對話框）：舊的文字框還以為自己有焦點，它送的不算
    let below = Field::new().expect("底下那一層");
    below.set_text("した".into());
    // 新做的元件會自己換上視窗：先換回來
    switch(&slint, &ui);
    let mut a = open(&ui, &slint, "つくえ", 1);
    let (w, s) = (below.as_weak(), slint.clone());
    ui.on_edited(move |_| switch(&s, &w.unwrap()));
    a.commit("あ");
    assert_eq!(a.shown(), "した");
    ui.on_edited(|_| {});
    switch(&slint, &ui);
    slint.sent.take();

    undo_takes_back_only_what_was_typed(&ui, &slint);

    // 沒有這份修改時：游標在中間就會被換掉（上游修好了這裡會不過，那時整份修改可以拿掉）
    slint.upstream.set(true);
    let mut a = open(&ui, &slint, "つくえ", 1);
    a.compose("あ");
    assert!(a.overwritten > 0);
    assert_eq!(a.compose, None);
}

/// 有焦點的文字框記著的選取：退回到一半時會超出現在的文字，那就是還有另一半
fn selection(w: &Window) -> (i32, i32) {
    let item = WindowInner::from_pub(w).focus_item.borrow().upgrade();
    let item = item.expect("有焦點");
    let input = item
        .downcast::<i_slint_core::items::TextInput>()
        .expect("文字框");
    let input = input.as_pin_ref();
    (
        input.anchor_position_byte_offset(),
        input.cursor_position_byte_offset(),
    )
}

/// 整段選起來、開始打字：Android 那一邊已經拿掉選取的字
fn open_selected(slint: &Rc<Adapter>, text: &str) -> Android {
    slint.sent.take();
    assert_eq!(selection(&slint.window), (0, text.len() as i32));
    Android {
        slint: slint.clone(),
        text: Vec::new(),
        cursor: 0,
        compose: None,
        overwritten: 0,
    }
}

fn key(w: &Window, k: impl Into<SharedString>) {
    let text = k.into();
    w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    w.dispatch_event(WindowEvent::KeyReleased { text });
}

fn ctrl(w: &Window, k: &str) {
    let text: SharedString = slint::platform::Key::Control.into();
    w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    key(w, k);
    w.dispatch_event(WindowEvent::KeyReleased { text });
}

/// 復原只退回剛才打的那一段；通知 App 的次數；離開欄位時還沒確定的組字
fn undo_takes_back_only_what_was_typed(ui: &Field, slint: &Rc<Adapter>) {
    let w = &slint.window;
    let edits = Rc::new(Cell::new(0));
    let n = edits.clone();
    ui.on_edited(move |_| n.set(n.get() + 1));
    let undo = |want: &[&str]| {
        for s in want {
            ctrl(w, "z");
            assert_eq!(ui.get_text(), *s);
        }
    };
    let redo = |want: &[&str]| {
        for s in want {
            ctrl(w, "y");
            assert_eq!(ui.get_text(), *s);
        }
    };

    // 中間打假名、連打兩段：一步退回打之前，再按也不會變空
    for at in 0..=3 {
        let (head, tail): (String, String) = (
            "つくえ".chars().take(at).collect(),
            "つくえ".chars().skip(at).collect(),
        );
        let mut a = open(ui, slint, "つくえ", at);
        edits.set(0);
        a.compose("k");
        a.compose("か");
        assert_eq!(
            (ui.get_text().as_str(), edits.get()),
            ("つくえ", 0),
            "組字中文字沒有變"
        );
        a.commit("か");
        a.compose("か");
        a.commit("か");
        let typed = format!("{head}かか{tail}");
        assert_eq!((ui.get_text().as_str(), edits.get()), (typed.as_str(), 2));
        // 只移動游標：不留紀錄
        a.cursor = 0;
        a.report();
        undo(&["つくえ", "つくえ"]);
        redo(&[&typed]);
    }

    // 選起來再打：退回時原本的字回來（刪掉與插入各一步，App 把兩步併成一步）
    let mut a = open(ui, slint, "one two", 7);
    slint.update_text(&Echo {
        text: "one two".into(),
        cursor: 7,
        anchor: 4,
        compose: (7, 7),
    });
    slint.sent.take();
    a.text.truncate(4);
    a.cursor = 4;
    a.compose("か");
    a.compose("かさ");
    a.commit("傘");
    assert_eq!((a.shown().as_str(), a.overwritten), ("one 傘", 0));
    undo(&["one "]);
    assert_eq!(selection(w), (4, 7), "插入之前有選取：和刪掉的那一步是一對");
    undo(&["one two"]);
    // 選起來、組字到一半就離開：同樣是一對
    ctrl(w, "a");
    let mut a = open_selected(slint, "one two");
    a.compose("か");
    ui.invoke_to_second();
    assert_eq!(ui.get_text(), "か");
    ui.invoke_to_first();
    undo(&[""]);
    assert_eq!(selection(w), (0, 7));
    undo(&["one two"]);
    // 選起來、組字之後取消：選取的字刪掉了，復原回得來
    ctrl(w, "a");
    let mut a = open_selected(slint, "one two");
    a.compose("か");
    a.compose("");
    assert_eq!((ui.get_text().as_str(), a.shown().as_str()), ("", ""));
    undo(&["one two"]);
    slint.sent.take();

    // 拿既有的字重新組字：字一直在；沒有改就沒有紀錄，改了只退回改的那一段
    let mut a = open(ui, slint, "one two", 7);
    edits.set(0);
    a.compose = Some((4, 7));
    a.report();
    assert_eq!(
        (ui.get_text().as_str(), a.compose),
        ("one two", Some((4, 7)))
    );
    a.commit("two");
    assert_eq!((ui.get_text().as_str(), edits.get()), ("one two", 0));
    undo(&["one two"]);
    a.compose = Some((4, 7));
    a.report();
    a.compose("twos");
    a.commit("twos");
    // 組完之後的下一個字照一般的組字
    a.compose("か");
    assert_eq!(
        (ui.get_text().as_str(), a.shown().as_str()),
        ("one twos", "one twosか")
    );
    a.compose("");
    assert_eq!((a.shown().as_str(), a.overwritten), ("one twos", 0));
    undo(&["one two"]);

    // 刪字：每次都通知 App，刪到空也是；游標在別的地方時也一樣
    let mut a = open(ui, slint, "あxい", 2);
    edits.set(0);
    a.delete_before(1);
    assert_eq!(
        (ui.get_text().as_str(), a.cursor, edits.get()),
        ("あい", 1, 1)
    );
    a.delete_before(1);
    a.cursor = 1;
    a.report();
    a.delete_before(1);
    assert_eq!(
        (ui.get_text().as_str(), edits.get(), a.overwritten),
        ("", 3, 0)
    );
    for (cursor, rest) in [(0, "あい"), (2, "あい"), (1, "い"), (0, "う")] {
        let mut a = open(ui, slint, "あいう", 3);
        edits.set(0);
        a.text = rest.chars().collect();
        a.cursor = cursor;
        a.report();
        assert_eq!(
            (ui.get_text().as_str(), a.cursor, edits.get()),
            (rest, cursor, 1)
        );
        assert_eq!(a.overwritten, 0);
    }

    // 隨意改成別的樣子：結果一定和輸入法說的一樣，一直復原會回到原本的字
    // 最後一個是「e＋重音」：Slint 收到時會合成一個字，不和輸入法說的比，只看復原
    let parts = ["", "a", "あ", "ああ", "é", "👨‍👩‍👧", "あい", "ab", "e\u{301}"];
    let mut seed = 7u32;
    let mut pick = |n: usize| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (seed >> 16) as usize % n
    };
    for round in 0..600 {
        let same = round < 300;
        let kinds = parts.len() - usize::from(same);
        let word = |pick: &mut dyn FnMut(usize) -> usize| {
            (0..3).map(|_| parts[pick(kinds)]).collect::<String>()
        };
        let first = word(&mut pick);
        let mut a = open(ui, slint, &first, 0);
        for _ in 0..4 {
            let next = word(&mut pick);
            a.text = next.chars().collect();
            a.cursor = pick(a.text.len() + 1);
            let to = a.cursor + pick(a.text.len() + 1 - a.cursor);
            a.compose = (to > a.cursor && pick(2) == 0).then_some((a.cursor, to));
            a.report();
            assert!(!same || (a.shown(), a.overwritten) == (next, 0));
        }
        a.compose = None;
        a.report();
        assert_eq!(ui.get_text(), a.shown());
        for _ in 0..12 {
            ctrl(w, "z");
        }
        assert_eq!(ui.get_text(), first);
        slint.sent.take();
    }

    // 組字到一半，手指按在別的地方、焦點還在（分頁、按鈕）：按下的那一刻字就進到框裡、通知 App，輸入法那一邊不受影響；
    // 接著打照樣只有一份，復原退回打之前
    for (text, at) in [("dd", 2), ("つくえ", 1), ("", 0)] {
        let (head, tail): (String, String) = (
            text.chars().take(at).collect(),
            text.chars().skip(at).collect(),
        );
        let all = |x: &str| format!("{head}{x}{tail}");
        let mut a = open(ui, slint, text, at);
        edits.set(0);
        a.compose("か");
        a.compose("かな");
        for first in [true, false] {
            assert_eq!(slint.ime_change.leaving(w), first, "只有第一次真的有");
            a.read();
            assert_eq!((ui.get_text(), edits.get()), (all("かな").into(), 1));
        }
        assert_eq!((a.shown(), a.overwritten), (all("かな"), 0));
        a.compose("かなで");
        a.commit("奏で");
        assert_eq!(ui.get_text(), all("奏で"));
        assert_eq!((a.shown(), a.overwritten), (all("奏で"), 0));
        a.compose("る");
        a.commit("る");
        assert_eq!(ui.get_text(), all("奏でる"));
        for _ in 0..6 {
            ctrl(w, "z");
        }
        assert_eq!(ui.get_text(), text);
        slint.sent.take();
    }
    // 之後輸入法放掉組字（`finishComposing`）：游標點到字中間，接著打的就在那裡
    let mut a = open(ui, slint, "", 0);
    a.compose("かな");
    assert!(slint.ime_change.leaving(w));
    a.read();
    a.compose = None;
    a.cursor = 1;
    a.report();
    a.compose("き");
    a.commit("き");
    assert_eq!((ui.get_text().as_str(), a.overwritten), ("かきな", 0));
    slint.sent.take();

    // 組字到一半直接點別的欄位、關掉對話框：組字留在原本的欄位、記進復原，回來按復原不會當掉
    let mut a = open(ui, slint, "", 0);
    for c in ["a", "b", "c"] {
        key(w, c);
    }
    key(w, slint::platform::Key::LeftArrow);
    key(w, slint::platform::Key::LeftArrow);
    a.read();
    assert_eq!((a.shown().as_str(), a.cursor), ("abc", 1));
    a.compose("か");
    edits.set(0);
    ui.invoke_to_second();
    assert_eq!((ui.get_text().as_str(), edits.get()), ("aかbc", 1));
    ui.invoke_to_first();
    undo(&["abc", ""]);
    // 打好的字前面組字：位置在一個字的中間也一樣
    let mut a = open(ui, slint, "", 0);
    a.compose("ㄏㄠˇ");
    a.commit("好");
    a.cursor = 0;
    a.report();
    a.compose("a");
    a.compose("ab");
    ui.invoke_to_second();
    assert_eq!(ui.get_text(), "ab好");
    ui.invoke_to_first();
    undo(&["好", "", ""]);
    slint.sent.take();
    ui.on_edited(|_| {});
    slint.sent.take();
}
