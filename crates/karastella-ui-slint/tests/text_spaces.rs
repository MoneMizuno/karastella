//! 共用文字框（ui/plainedit.slint）畫出來的樣子。用軟體算圖的測試平台（真的排版），不開視窗、不碰螢幕。
//!
//! - 文字面板的空白可視化（src/studio_spaces.rs；PV-450）：照主程式的順序打開面板、一格一格跑，看得到的每個空白都標、
//!   位置在字的中間；關掉之後跟著變。
//! - 原始碼模式的文字游標：字畫成透明（底下墊了上色的字）時，游標照樣看得到、會閃。
//!
//! 平台一個行程只能設一次，所以整個檔只有一個 `#[test]`。
#![cfg(kt_studio)]

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use karastella_ui_slint::studio_spaces::Spaces;
use karastella_ui_slint::{StudioSourceView, StudioTextTab, StudioWindow, TextSpace};
use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, Model};

thread_local!(static CLOCK: Cell<Duration> = const { Cell::new(Duration::ZERO) });

struct OneWindow(Rc<MinimalSoftwareWindow>);

impl Platform for OneWindow {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
    fn duration_since_start(&self) -> Duration {
        CLOCK.with(Cell::get)
    }
}

/// 跑一格：時鐘往前、變更處理、算標記、畫。
fn frame(window: &MinimalSoftwareWindow, spaces: &Spaces, style: i32) {
    CLOCK.with(|c| c.set(c.get() + Duration::from_millis(33)));
    slint::platform::update_timers_and_animations();
    spaces.tick(style);
    draw(window);
}

fn draw(window: &MinimalSoftwareWindow) -> Vec<PremultipliedRgbaColor> {
    window.request_redraw();
    let size = window.size();
    let mut buf = vec![PremultipliedRgbaColor::default(); (size.width * size.height) as usize];
    window.draw_if_needed(|r| {
        r.render(&mut buf, size.width as usize);
    });
    buf
}

/// 兩張圖不一樣的範圍：（左, 上, 寬, 高）；一樣時 None。
fn changed(
    a: &[PremultipliedRgbaColor],
    b: &[PremultipliedRgbaColor],
    width: usize,
) -> Option<(usize, usize, usize, usize)> {
    let of = |p: &PremultipliedRgbaColor| (p.red, p.green, p.blue);
    let at: Vec<(usize, usize)> = (0..a.len())
        .filter(|&i| of(&a[i]) != of(&b[i]))
        .map(|i| (i % width, i / width))
        .collect();
    let (x0, x1) = (at.iter().map(|p| p.0).min()?, at.iter().map(|p| p.0).max()?);
    let (y0, y1) = (at.iter().map(|p| p.1).min()?, at.iter().map(|p| p.1).max()?);
    Some((x0, y0, x1 - x0 + 1, y1 - y0 + 1))
}

fn marks(ui: &StudioWindow) -> Vec<TextSpace> {
    ui.global::<StudioTextTab>().get_spaces().iter().collect()
}

#[test]
fn every_visible_space_in_the_text_panel_is_marked() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(OneWindow(window.clone()))).expect("第一次設平台");
    let ui = StudioWindow::new().expect("主視窗");
    let g = ui.global::<StudioTextTab>();
    let spaces = Spaces::new(&ui);
    // 視窗還沒出現就打開面板、放好文字（和 studio --command 一樣的順序）
    g.set_text("good morning, blue sky\nよる\u{3000}の ".into());
    ui.set_tp_shown(true);
    spaces.tick(1);
    ui.show().expect("顯示");
    // 125% 的螢幕
    window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.25 });
    window.set_size(slint::PhysicalSize::new(1600, 1000));
    for _ in 0..8 {
        frame(&window, &spaces, 1);
    }
    let all = marks(&ui);
    assert_eq!(
        all.len(),
        5,
        "半形三個、全形一個、行尾一個（捲到 {}、高 {}）：{all:?}",
        g.get_view_y(),
        g.get_view_h()
    );
    // 第一行三個由左到右、第二行在下面
    assert!(all[0].x < all[1].x && all[1].x < all[2].x && all[0].y == all[2].y);
    assert!(all[3].y > all[2].y && all[4].y == all[3].y && all[3].x < all[4].x);
    // 關掉就沒有
    frame(&window, &spaces, 0);
    assert!(marks(&ui).is_empty());
    // 很多行：只標看得到的那幾行
    let long: String = (0..400).map(|_| "a b\n").collect();
    g.set_text(long.into());
    for _ in 0..3 {
        frame(&window, &spaces, 1);
    }
    let seen = marks(&ui).len();
    assert!(seen > 1 && seen < 100, "看得到的才標：{seen}");
    ui.set_tp_shown(false);
    source_caret(&ui, &window, &spaces);
    source_replace(&ui, &window, &spaces);
}

/// 原始碼模式：游標畫得出來、會閃，移過之後馬上亮著。
fn source_caret(ui: &StudioWindow, window: &MinimalSoftwareWindow, spaces: &Spaces) {
    let g = ui.global::<StudioSourceView>();
    g.set_colored(true);
    g.set_styled(slint::StyledText::from_markdown("abc").expect("標記文字"));
    ui.set_source_text("abc".into());
    window.dispatch_event(WindowEvent::WindowActiveChanged(true));
    ui.set_source_mode(true);
    for _ in 0..4 {
        frame(window, spaces, 0);
    }
    let width = window.size().width as usize;
    // 一輪一秒多：每 0.1 秒一張，和第一張比
    let first = draw(window);
    let mut blinks = Vec::new();
    for _ in 0..12 {
        for _ in 0..3 {
            frame(window, spaces, 0);
        }
        blinks.push(changed(&first, &draw(window), width));
    }
    let caret = blinks
        .iter()
        .flatten()
        .next()
        .copied()
        .unwrap_or_else(|| panic!("游標沒有在閃：{blinks:?}"));
    assert!(
        caret.2 <= 3 && (10..=40).contains(&caret.3),
        "閃的應該只有一條細線：{caret:?}"
    );
    assert!(blinks.iter().any(Option::is_none), "閃回來：{blinks:?}");
    // 按 →：游標往右、而且亮著
    let before = draw(window);
    let right: slint::SharedString = slint::platform::Key::RightArrow.into();
    window.dispatch_event(WindowEvent::KeyPressed {
        text: right.clone(),
    });
    window.dispatch_event(WindowEvent::KeyReleased { text: right });
    frame(window, spaces, 0);
    let moved = changed(&before, &draw(window), width).expect("游標移了");
    assert!(moved.0 + moved.2 > caret.0 + 5, "{caret:?} → {moved:?}");
}

/// 原始碼模式的取代：直接進那個文字框——焦點在別處（尋找視窗、預覽）、按著 Alt 也一樣。
fn source_replace(ui: &StudioWindow, window: &MinimalSoftwareWindow, spaces: &Spaces) {
    let view = karastella_ui_slint::studio_source::View::new(ui);
    ui.set_source_text("ab ab".into());
    view.open("ab ab");
    for _ in 0..4 {
        frame(window, spaces, 0);
    }
    view.select(0, 2);
    assert_eq!(view.selection(), (0, 2), "找得到文字框");
    // 焦點移走：打的字不再進原始碼
    ui.invoke_focus_table();
    frame(window, spaces, 0);
    let press = |text: slint::SharedString| window.dispatch_event(WindowEvent::KeyPressed { text });
    press("z".into());
    assert_eq!(ui.get_source_text(), "ab ab", "焦點已經不在原始碼");
    press(slint::platform::Key::Alt.into());
    assert_eq!(view.replace_all(&[(0, 2), (3, 5)], "x"), 2);
    assert_eq!(ui.get_source_text(), "x x");
    view.select(0, 1);
    assert!(view.type_over(""), "空的＝刪掉");
    assert_eq!(ui.get_source_text(), " x");
}
