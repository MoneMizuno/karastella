//! Slint 自己的測試後端（`i-slint-backend-testing`）能模擬到什麼程度。
//! 用真的控制面板（`ControlPanel`）：照無障礙標籤找按鈕與勾選框、模擬滑鼠點、按鍵（Tab、空白鍵），
//! 看指令有沒有送出、勾選有沒有跟著變、停用的按鈕點了沒反應。不開真的視窗、不碰螢幕。
//! 平台一個行程只能設一次，所以整個檔只有一個 `#[test]`。

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use i_slint_backend_testing::{ElementHandle, ElementRoot};
use karastella_ui_slint::{ControlPanel, PanelText};
use slint::ComponentHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};

fn text() -> PanelText {
    PanelText {
        title: "控制面板".into(),
        visible: "顯示歌詞".into(),
        interactive: "互動模式".into(),
        translation: "顯示翻譯".into(),
        reading: "讀音".into(),
        none: "不顯示".into(),
        ruby: "ルビ".into(),
        dual: "雙行".into(),
        size: "字的大小".into(),
        reset: "還原".into(),
        adjust: "本首微調".into(),
        zero: "歸零".into(),
        reset_width: "還原寬度".into(),
        settings: "設定…".into(),
        quit: "結束".into(),
        mode: "模式".into(),
        ktv: "透明 KTV".into(),
        window: "視窗樣式".into(),
        source: "來源播放器".into(),
        research: "重新搜尋歌詞".into(),
        choose: "改選歌詞…".into(),
        editor: "在編輯器開啟目前歌詞".into(),
    }
}

fn one(panel: &ControlPanel, label: &str) -> ElementHandle {
    let mut it = ElementHandle::find_by_accessible_label(panel, label);
    let e = it.next().unwrap_or_else(|| panic!("找不到「{label}」"));
    assert!(it.next().is_none(), "「{label}」不只一個");
    e
}

#[test]
fn testing_backend_reach() {
    i_slint_backend_testing::init_no_event_loop();
    let panel = ControlPanel::new().unwrap();
    panel.set_text(text());
    panel.set_status("來源：測試\n歌曲：（合成）".into());
    panel.set_reset_width_enabled(false);
    let got = Rc::new(RefCell::new(Vec::<String>::new()));
    let g = got.clone();
    panel.on_command(move |id| g.borrow_mut().push(id.to_string()));
    panel
        .window()
        .set_size(slint::LogicalSize::new(560.0, 320.0));
    panel.show().unwrap();

    // ① 照無障礙標籤找得到：按鈕、勾選框（Fluent 元件會把 text 當標籤）
    let t0 = Instant::now();
    let plus10 = one(&panel, "+10");
    let find_us = t0.elapsed().as_micros();
    assert_eq!(
        plus10.accessible_role(),
        Some(i_slint_backend_testing::AccessibleRole::Button)
    );
    let tr = one(&panel, "顯示翻譯");
    assert_eq!(tr.accessible_checkable(), Some(true));
    assert_eq!(tr.accessible_checked(), Some(true));

    // ② 模擬滑鼠點按鈕：指令送出
    let t1 = Instant::now();
    plus10.mock_single_click(PointerEventButton::Left);
    let click_us = t1.elapsed().as_micros();
    assert_eq!(*got.borrow(), ["lyrics.adjust.plus10"]);

    // ③ 點勾選框：勾選跟著變（雙向綁定到面板的屬性）、指令送出
    tr.mock_single_click(PointerEventButton::Left);
    assert!(!panel.get_translation());
    assert_eq!(tr.accessible_checked(), Some(false));
    assert_eq!(
        got.borrow().last().map(String::as_str),
        Some("lyrics.translation")
    );

    // ④ 無障礙的預設動作（螢幕閱讀器按下）也送得出
    one(&panel, "−100").invoke_accessible_default_action();
    assert_eq!(
        got.borrow().last().map(String::as_str),
        Some("lyrics.adjust.minus100")
    );

    // ⑤ 停用的按鈕：看得到是停用、點了沒有指令
    let rw = one(&panel, "還原寬度");
    assert_eq!(rw.accessible_enabled(), Some(false));
    let n = got.borrow().len();
    rw.mock_single_click(PointerEventButton::Left);
    assert_eq!(got.borrow().len(), n, "停用的按鈕不該送指令");

    // ⑥ 按鍵：Tab 移焦點、空白鍵按下有焦點的元件（不注入真的按鍵，只送進這個視窗）
    let key = |k: slint::SharedString| {
        panel
            .window()
            .dispatch_event(WindowEvent::KeyPressed { text: k.clone() });
        panel
            .window()
            .dispatch_event(WindowEvent::KeyReleased { text: k });
    };
    let before = got.borrow().len();
    // 焦點照畫面由上往下：來源播放器 ▾、模式 ▾，第三個是「顯示歌詞」勾選框（面板照線框補了兩個下拉）
    key(Key::Tab.into());
    key(Key::Tab.into());
    key(Key::Tab.into());
    key(" ".into());
    let after: Vec<String> = got.borrow()[before..].to_vec();
    assert_eq!(
        after,
        ["lyrics.visible"],
        "Tab 三次＋空白鍵應該按到第一個勾選框"
    );
    assert!(!panel.get_shown());

    // ⑦ 量：整份元素樹多大、找一次與點一次多久
    let all = panel.root_element().query_descendants().find_all().len();
    eprintln!(
        "S0-5：元素 {all} 個；照標籤找一次 {find_us} µs；模擬點一次 {click_us} µs；指令 {:?}",
        got.borrow()
    );
    panel.hide().unwrap();
}
