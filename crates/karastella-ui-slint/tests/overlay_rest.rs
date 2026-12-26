//! 桌面歌詞什麼時候可以停止逐格重畫（`SlintHost::rest`）：畫面上沒有東西在動時休息，掃光與換頁照樣準時。
//! 時鐘是假的、歌詞是合成的，不開視窗。這個檔自己一個行程（Slint 的平台一個行程只能設一次）。

use std::cell::Cell;
use std::rc::Rc;

use karastella_core::display::{Display, Options};
use karastella_core::formats::{FormatId, read::ReadOptions, read_as};
use karastella_ui_slint::{LyricsTimeline, LyricsView, SlintHost, Timing};
use karastella_view::follow::{Follower, State};
use karastella_view::present::Presenter;
use slint::ComponentHandle;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};

struct Headless(Rc<MinimalSoftwareWindow>);

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

/// 兩句（1～3 秒）→ 空檔到 30 秒 → 一句（30～32 秒）。
const LRC: &str = "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>\n\
                   [00:02.00]<00:02.00>う<00:02.50>え<00:03.00>\n\
                   [00:30.00]<00:30.00>お<00:31.00>か<00:32.00>\n";
const SUNG: [(f64, f64); 3] = [(1000.0, 2000.0), (2000.0, 3000.0), (30_000.0, 32_000.0)];
const TICK_MS: f64 = 15.0;

/// 從頭播到 40 秒：每 15 ms 一次計時器，畫面在播放中時再走一格。回（每次計時器後的（時刻, 還在逐格重畫嗎）, 換頁的時刻）。
fn play(ui: &LyricsView, rest: bool) -> (Vec<(f64, bool)>, Vec<f64>) {
    let out = read_as(FormatId::A2, LRC.as_bytes(), &ReadOptions::default())
        .expect("A2 讀得了")
        .expect("讀檔");
    let display = Display::build(&out.document, &Options::default());
    let clock = Rc::new(Cell::new(0.0));
    let timing: Rc<Cell<Timing>> = Rc::default();
    let c = clock.clone();
    let mut p = Presenter::new(
        SlintHost::new(ui, timing),
        Follower::new(),
        Box::new(move || c.get()),
    );
    let s = p.follower.track(0.0);
    p.apply(Some(s));
    p.set_display(Some(LyricsTimeline(display)));
    let s = p.follower.set_state(State::Play, 0.0);
    p.apply(s);
    let (mut frames, mut pages) = (Vec::new(), Vec::new());
    while clock.get() < 40_000.0 {
        let n = clock.get() + TICK_MS;
        clock.set(n);
        // 位置每 240 ms 一則（連續兩則才開始走）
        if (n / TICK_MS) as i64 % 16 == 0 {
            let s = p.follower.position(n, n, n);
            p.apply(s);
        }
        let s = p.follower.tick(n);
        p.apply(s);
        if rest {
            p.host.rest(n);
        }
        // 畫面的那一格（LyricsPane 的 frame）：播放中才有
        if ui.get_playing() && p.host.switch_if_due(n) {
            p.page_switched();
            pages.push(n);
        }
        frames.push((n, ui.get_playing()));
    }
    // 播放中關掉播放器：改顯示一行訊息，不能繼續逐格重畫
    let s = p.follower.set_state(State::Play, clock.get());
    p.apply(s);
    p.show_message("", false);
    assert!(!ui.get_playing(), "顯示訊息時還在逐格重畫");
    (frames, pages)
}

#[test]
fn the_overlay_rests_only_when_nothing_moves() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(window.clone()))).expect("設平台");
    window.set_size(slint::PhysicalSize::new(400, 300));
    let ui = LyricsView::new().expect("建視窗");
    ui.show().expect("顯示");

    let (always, pages_always) = play(&ui, false);
    // 第二則位置（480 ms）之前還沒開始走
    let still: Vec<f64> = always
        .iter()
        .filter(|(n, on)| *n >= 480.0 && !on)
        .map(|(n, _)| *n)
        .collect();
    assert_eq!(still, [0.0; 0], "沒有叫 rest 的照舊一直重畫");
    let (frames, pages) = play(&ui, true);
    // 換頁的時刻一格都不差
    assert!(!pages.is_empty());
    assert_eq!(pages, pages_always);
    // 掃光的時候一定在重畫，而且開始之前就醒了
    for (a, b) in SUNG {
        for (n, on) in &frames {
            if (a - TICK_MS..=b + TICK_MS).contains(n) {
                assert!(on, "{n} ms 正在掃（{a}～{b}）卻停著");
            }
        }
    }
    // 27 秒的空檔與唱完之後幾乎都在休息
    for (from, to) in [(4_000.0, 29_000.0), (33_000.0, 40_000.0)] {
        let part: Vec<bool> = frames
            .iter()
            .filter(|(n, _)| (from..to).contains(n))
            .map(|(_, on)| *on)
            .collect();
        let awake = part.iter().filter(|on| **on).count();
        assert!(
            awake * 20 < part.len(),
            "{from}～{to} ms 有 {awake}／{} 格還在重畫",
            part.len()
        );
    }
}
