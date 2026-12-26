//! 畫面上的訊息框（design/tablet-adaptation §9 A-3b，`shell::on_screen`）：在 PC 上用「每次都回同一個視窗」的測試平台
//! 模擬 Android 的單一視窗，看疊上去、Enter／Esc／返回鍵的回答、按完回到底下那一層、`then` 只呼叫一次。
//! 不開視窗、不碰螢幕。這個檔自己一個行程（Slint 的平台一個行程只能設一次）。

use std::cell::RefCell;
use std::rc::Rc;

use karastella_ui_slint::StudioWindow;
use karastella_ui_slint::shell::{Kind, on_screen};
use karastella_ui_slint::window_stack;
use slint::ComponentHandle;
use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Key, Platform, WindowAdapter, WindowEvent};

const W: u32 = 1280;
const H: u32 = 800;

struct OneWindow {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for OneWindow {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }
}

fn frame(window: &MinimalSoftwareWindow) -> Vec<[u8; 4]> {
    slint::platform::update_timers_and_animations();
    window.request_redraw();
    let mut buf = vec![PremultipliedRgbaColor::default(); (W * H) as usize];
    window.draw_if_needed(|r| {
        r.render(&mut buf, W as usize);
    });
    buf.iter()
        .map(|p| [p.red, p.green, p.blue, p.alpha])
        .collect()
}

fn key(window: &MinimalSoftwareWindow, k: Key) {
    let t: slint::SharedString = k.into();
    window
        .window()
        .dispatch_event(WindowEvent::KeyPressed { text: t.clone() });
    window
        .window()
        .dispatch_event(WindowEvent::KeyReleased { text: t });
}

/// 剛出現的半秒不收按鍵（開出它的那一下多按的不算）：等過了再按。這個平台用真的時鐘。
fn settle(window: &MinimalSoftwareWindow) {
    frame(window);
    std::thread::sleep(std::time::Duration::from_millis(600));
    frame(window);
}

fn labels(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn message_box_on_the_single_window() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(OneWindow {
        window: window.clone(),
    }))
    .expect("設平台");
    window.set_size(slint::PhysicalSize::new(W, H));
    window_stack::single_window(true);
    let main = StudioWindow::new().expect("主視窗");
    main.show().expect("顯示主視窗");
    let base = frame(&window);
    window_stack::remember_base();

    let got: Rc<RefCell<Vec<usize>>> = Rc::default();
    let ask = |title: &str, buttons: &[&str], primary: usize, default: usize| {
        let g = got.clone();
        on_screen(
            Kind::Warning,
            title,
            "「demo.ktnproj」已經變更。\n\n要儲存變更嗎？",
            &labels(buttons),
            primary,
            default,
            false,
            move |i| g.borrow_mut().push(i),
        );
    };

    // 三選一：疊上去、畫得出來；Enter＝預設按鈕（儲存），按完回到底下、then 只叫一次
    ask("未儲存的變更", &["取消", "不儲存", "儲存"], 2, 2);
    assert_eq!(window_stack::depth(), 1, "疊上去一層");
    assert!(window_stack::stacked(), "返回鍵由疊處理（不關 App）");
    // 馬上按、不先畫一張：機器忙的時候畫一張就超過半秒，那一下就算數了
    key(&window, Key::Return);
    assert_ne!(frame(&window), base, "畫出來的是訊息框");
    assert!(got.borrow().is_empty(), "剛出現時多按的 Enter 不算");
    settle(&window);
    key(&window, Key::Return);
    frame(&window);
    assert_eq!(*got.borrow(), vec![2], "Enter＝預設按鈕");
    assert_eq!(window_stack::depth(), 0, "按完回到底下");
    key(&window, Key::Return);
    frame(&window);
    assert_eq!(got.borrow().len(), 1, "關掉之後不再回答");

    // Esc＝第 0 個（取消）
    ask("未儲存的變更", &["取消", "不儲存", "儲存"], 2, 2);
    frame(&window);
    key(&window, Key::Escape);
    frame(&window);
    assert_eq!(got.borrow().last(), Some(&0), "Esc＝取消");
    assert_eq!(window_stack::depth(), 0);

    // 返回鍵＝第 0 個，關掉這一層之後才回答（then 裡可以接著開別的對話框）
    ask("確認", &["取消", "確定"], 1, 0);
    frame(&window);
    assert!(window_stack::close_top(), "返回鍵由疊處理");
    assert_eq!(window_stack::depth(), 0, "返回鍵關掉訊息框");
    frame(&window);
    assert_eq!(got.borrow().last(), Some(&0), "返回鍵＝取消");
    assert_eq!(got.borrow().len(), 3);

    // 破壞性確認的預設是取消：Enter 不會按到「確定」
    ask("確認", &["取消", "確定"], 1, 0);
    settle(&window);
    key(&window, Key::Return);
    frame(&window);
    assert_eq!(got.borrow().last(), Some(&0), "Enter＝預設（取消）");

    // 回答裡接著開下一個訊息框：疊得上去
    let chained: Rc<RefCell<Vec<usize>>> = Rc::default();
    {
        let c = chained.clone();
        on_screen(
            Kind::Question,
            "第一個",
            "接著開下一個",
            &labels(&["確定"]),
            0,
            0,
            false,
            move |_| {
                let c2 = c.clone();
                on_screen(
                    Kind::Info,
                    "第二個",
                    "第一個關掉之後才開",
                    &labels(&["確定"]),
                    0,
                    0,
                    false,
                    move |i| c2.borrow_mut().push(i),
                );
            },
        );
    }
    settle(&window);
    key(&window, Key::Return);
    frame(&window);
    assert_eq!(window_stack::depth(), 1, "第二個疊上去");
    settle(&window);
    key(&window, Key::Return);
    frame(&window);
    assert_eq!(*chained.borrow(), vec![0]);
    assert_eq!(window_stack::depth(), 0);
    assert_eq!(frame(&window), base, "全部關掉，畫面回到一開始");
    let _ = main.window();
}
