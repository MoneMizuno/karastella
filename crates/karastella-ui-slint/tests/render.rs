//! 把桌面歌詞的畫面用 Slint 的軟體繪製器畫進記憶體（不開視窗、不碰螢幕），量畫出來的東西在哪裡。
//! 歌詞是合成的。這個檔自己一個行程（Slint 的平台一個行程只能設一次）。

use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use karastella_core::display::{Display, Options};
use karastella_core::formats::{FormatId, read::ReadOptions, read_as};
use karastella_ui_slint::{LyricsView, rows_of};
use karastella_view::fonts::FontTable;
use slint::ComponentHandle;
use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Platform, WindowAdapter};

const W: u32 = 400;
const H: u32 = 300;

thread_local! {
    static CLOCK: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

struct TestPlatform {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for TestPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }
    fn duration_since_start(&self) -> Duration {
        CLOCK.with(Cell::get)
    }
}

fn display(lrc: &str) -> Display {
    display_with(lrc, Options::default())
}

fn display_with(lrc: &str, opts: Options) -> Display {
    let out = read_as(FormatId::A2, lrc.as_bytes(), &ReadOptions::default())
        .expect("A2 讀得了")
        .expect("讀檔");
    Display::build(&out.document, &opts)
}

/// 畫一格：先把時鐘往前推（`animation-tick()` 才會變、`lyric-time` 才會重算），跑變更處理，再畫。
fn frame(window: &MinimalSoftwareWindow) -> Vec<PremultipliedRgbaColor> {
    CLOCK.with(|c| c.set(c.get() + Duration::from_millis(16)));
    slint::platform::update_timers_and_animations();
    window.request_redraw();
    let mut buf = vec![PremultipliedRgbaColor::default(); (W * H) as usize];
    window.draw_if_needed(|r| {
        r.render(&mut buf, W as usize);
    });
    buf
}

/// 已唱的顏色（KTV 預設 #40b0ff）的像素最右邊在哪一欄（只看上半部：第一列）。
fn sung_right_edge(buf: &[PremultipliedRgbaColor]) -> Option<u32> {
    let mut edge = None;
    for y in 0..H / 2 {
        for x in 0..W {
            let p = buf[(y * W + x) as usize];
            let near = |a: u8, b: u8| a.abs_diff(b) < 40;
            if near(p.red, 0x40) && near(p.green, 0xb0) && near(p.blue, 0xff) {
                edge = Some(edge.map_or(x, |e: u32| e.max(x)));
            }
        }
    }
    edge
}

/// 上半部（第一列）有字（未唱的白或已唱的藍）的最左、最右欄。
fn ink_span(buf: &[PremultipliedRgbaColor]) -> Option<(u32, u32)> {
    let mut span: Option<(u32, u32)> = None;
    for y in 0..H / 2 {
        for x in 0..W {
            let p = buf[(y * W + x) as usize];
            if p.red > 0x80 || p.blue > 0xc0 {
                span = Some(span.map_or((x, x), |(a, b)| (a.min(x), b.max(x))));
            }
        }
    }
    span
}

/// 一個行程只能設一次平台、一個視窗：所有情境放在同一個測試裡。
#[test]
fn rendering() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(TestPlatform {
        window: window.clone(),
    }))
    .expect("設平台");
    window.set_size(slint::PhysicalSize::new(W, H));
    a_long_line_pans_so_the_sweep_stays_in_the_middle(&window);
    rows_follow_the_align_setting(&window);
    countdown_dots_sit_above_the_left_of_the_row(&window);
    keys_reach_the_callback(&window);
}

/// 視窗模式的按鍵（示範的空白鍵、方向鍵）有傳到 Rust：只送給這個測試自己的視窗。
fn keys_reach_the_callback(window: &MinimalSoftwareWindow) {
    use slint::platform::{Key, WindowEvent};
    let ui = LyricsView::new().expect("建畫面");
    // 這裡的時間由測試直接給、每一格都要重算（播放中的那條路）
    ui.set_playing(true);
    // 這裡的位置都照「從上往下排」算（上緣的錨點；預設是貼著下緣）
    ui.set_align_bottom(false);
    ui.on_lyric_time(|_| 0.0);
    let got = Rc::new(std::cell::RefCell::new(Vec::<(String, bool)>::new()));
    let g2 = got.clone();
    ui.on_key(move |t, ctrl, _repeat| {
        g2.borrow_mut().push((t.to_string(), ctrl));
        true
    });
    ui.show().expect("顯示");
    frame(window);
    for text in [slint::SharedString::from(" "), Key::RightArrow.into()] {
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
    }
    // 按住 Ctrl 再按 ←（互動模式調寬度用）
    let ctrl: slint::SharedString = Key::Control.into();
    let left: slint::SharedString = Key::LeftArrow.into();
    window.dispatch_event(WindowEvent::KeyPressed { text: ctrl.clone() });
    window.dispatch_event(WindowEvent::KeyPressed { text: left.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text: left.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text: ctrl.clone() });
    frame(window);
    let right: slint::SharedString = Key::RightArrow.into();
    let got: Vec<(String, bool)> = got
        .borrow()
        .iter()
        .filter(|(t, _)| t.as_str() != ctrl.as_str())
        .cloned()
        .collect();
    assert_eq!(
        got,
        vec![
            (" ".to_string(), false),
            (right.to_string(), false),
            (left.to_string(), true)
        ]
    );
    ui.hide().ok();
}

/// 已唱顏色的像素：（左右各一串連續的欄 → 幾個點, 最左欄, 最下面一列）。
fn sung_blobs(buf: &[PremultipliedRgbaColor]) -> (usize, Option<u32>, Option<u32>) {
    let near = |a: u8, b: u8| a.abs_diff(b) < 40;
    let is_sung =
        |p: PremultipliedRgbaColor| near(p.red, 0x40) && near(p.green, 0xb0) && near(p.blue, 0xff);
    let mut cols = vec![false; W as usize];
    let mut bottom = None;
    for y in 0..H {
        for x in 0..W {
            if is_sung(buf[(y * W + x) as usize]) {
                cols[x as usize] = true;
                bottom = Some(y);
            }
        }
    }
    let runs = cols.windows(2).filter(|w| !w[0] && w[1]).count() + usize::from(cols[0]);
    (runs, cols.iter().position(|c| *c).map(|x| x as u32), bottom)
}

/// 未唱的白字最上面一列與最左欄。
fn white_top_left(buf: &[PremultipliedRgbaColor]) -> Option<(u32, u32)> {
    let mut top = None;
    let mut left = None;
    for y in 0..H {
        for x in 0..W {
            let p = buf[(y * W + x) as usize];
            if p.red > 0xe0 && p.green > 0xe0 && p.blue > 0xe0 {
                top = Some(top.map_or(y, |t: u32| t.min(y)));
                left = Some(left.map_or(x, |l: u32| l.min(x)));
            }
        }
    }
    Some((top?, left?))
}

fn countdown_dots_sit_above_the_left_of_the_row(window: &MinimalSoftwareWindow) {
    // 第一句 6 秒開始、前面空 6 秒；倒數門檻 3 秒（PV-84 的規則由核心算範圍）
    let d = display_with(
        "[00:06.00]<00:06.00>あ<00:06.50>い<00:07.00>う<00:07.50>\n",
        Options {
            countdown_gap_ms: Some(3_000),
            ..Options::default()
        },
    );
    let look = karastella_view::look::look(None);
    let fonts = FontTable::new(&BTreeMap::new(), &HashSet::new(), "win32");
    let ui = LyricsView::new().expect("建畫面");
    // 這裡的時間由測試直接給、每一格都要重算（播放中的那條路）
    ui.set_playing(true);
    // 這裡的位置都照「從上往下排」算（上緣的錨點；預設是貼著下緣）
    ui.set_align_bottom(false);
    let now = Rc::new(Cell::new(0.0f32));
    let n2 = now.clone();
    ui.on_lyric_time(move |_| n2.get());
    ui.show().expect("顯示");
    let scene = d.scene_at(4_000);
    let cd = scene.countdown.expect("有倒數");
    let host_rows = rows_of(&scene, &look, &fonts);
    ui.set_rows(Rc::new(slint::VecModel::from(host_rows)).into());
    ui.set_cd_start(cd.start as f32);
    ui.set_cd_end(cd.end as f32);
    ui.set_cd_row(karastella_ui_slint::countdown_row(&scene).map_or(-1, |r| r as i32));
    let shot = |t: i64| {
        now.set(t as f32);
        frame(window);
        frame(window)
    };
    // 最後 3 秒前（還有 2.5 秒）：三個點；最後 1 秒內：一個點（右邊的先消失）
    let buf = shot(cd.end - 2_500);
    let (n3, dots_left, dots_bottom) = sung_blobs(&buf);
    assert_eq!(n3, 3, "倒數還有 2.5 秒時的點數");
    let (n1, _, _) = sung_blobs(&shot(cd.end - 500));
    assert_eq!(n1, 1, "倒數還有 0.5 秒時的點數");
    // 點在那一列文字的左上方：左緣對齊那一列（置中的列），整個在字的上面
    let (text_top, text_left) = white_top_left(&buf).expect("有未唱的字");
    let (dl, db) = (dots_left.expect("有點"), dots_bottom.expect("有點"));
    assert!(
        dl.abs_diff(text_left) < 10,
        "點的左緣 {dl}、字的左緣 {text_left}"
    );
    assert!(db < text_top, "點的下緣 {db}、字的上緣 {text_top}");
    assert!(text_left > 100, "置中的列不該貼左邊（{text_left}）");
    ui.hide().ok();
}

fn rows_follow_the_align_setting(window: &MinimalSoftwareWindow) {
    let d = display(
        "[00:01.00]<00:01.00>あ<00:01.50>い<00:02.00>
",
    );
    let fonts = FontTable::new(&BTreeMap::new(), &HashSet::new(), "win32");
    let ui = LyricsView::new().expect("建畫面");
    // 這裡的時間由測試直接給、每一格都要重算（播放中的那條路）
    ui.set_playing(true);
    // 這裡的位置都照「從上往下排」算（上緣的錨點；預設是貼著下緣）
    ui.set_align_bottom(false);
    ui.on_lyric_time(|_| 1_200.0);
    ui.show().expect("顯示");
    let span = |align: &str| {
        let cfg = karastella_core::settings::parse_global(
            format!(
                "[overlay]
align = \"{align}\"
"
            )
            .as_bytes(),
        );
        let look = karastella_view::look::look(cfg.layer.get(&["overlay"]));
        let scene = d.scene_at(1_200);
        ui.set_rows(Rc::new(slint::VecModel::from(rows_of(&scene, &look, &fonts))).into());
        frame(window);
        ink_span(&frame(window)).expect("有字")
    };
    // 兩個字約 96 px：靠左貼著左邊留的 24 px，靠右貼著右邊，置中在中間
    let (l0, _) = span("left");
    assert!(l0 < 40, "靠左的左緣在 {l0}");
    let (_, r1) = span("right");
    assert!(r1 > W - 40, "靠右的右緣在 {r1}");
    let (c0, c1) = span("center");
    let mid = (c0 + c1) / 2;
    assert!(mid.abs_diff(W / 2) < 20, "置中的中點在 {mid}");
    ui.hide().ok();
}

fn a_long_line_pans_so_the_sweep_stays_in_the_middle(window: &MinimalSoftwareWindow) {
    // 一行 40 個「あ」、每個 100 ms，從 1 秒開始（主歌詞字級 48 px，整行約 1920 px，比 400 px 的視窗寬得多）
    let mut lrc = String::from("[00:01.00]");
    for i in 0..40 {
        let ms = 1_000 + i * 100;
        lrc.push_str(&format!("<00:{:02}.{:02}>あ", ms / 1000, (ms % 1000) / 10));
    }
    lrc.push_str("<00:05.00>\n[00:06.00]<00:06.00>い<00:06.50>\n");
    let d = display(&lrc);
    let look = karastella_view::look::look(None);
    let fonts = FontTable::new(&BTreeMap::new(), &HashSet::new(), "win32");

    let ui = LyricsView::new().expect("建畫面");
    // 這裡的時間由測試直接給、每一格都要重算（播放中的那條路）
    ui.set_playing(true);
    // 這裡的位置都照「從上往下排」算（上緣的錨點；預設是貼著下緣）
    ui.set_align_bottom(false);
    let now = Rc::new(Cell::new(0.0f32));
    let n2 = now.clone();
    ui.on_lyric_time(move |_| n2.get());
    ui.show().expect("顯示");

    let at = |t: f32| {
        now.set(t);
        let scene = d.scene_at(t as i64);
        ui.set_rows(Rc::new(slint::VecModel::from(rows_of(&scene, &look, &fonts))).into());
        // 第一格讓版面與變更處理跑完，第二格才是要量的
        frame(window);
        sung_right_edge(&frame(window))
    };

    // 開頭：還沒平移，掃到第一個字的一半（左邊留 2 px，Qt 版的 leftBleed）
    let start = at(1_050.0).expect("有已唱的像素");
    assert!((15..=40).contains(&start), "開頭掃到的地方在 {start}");
    // 中間：掃到的地方保持在可用寬的正中間（2 + 396 / 2 = 200）
    let mid = at(3_050.0).expect("有已唱的像素");
    assert!((190..=210).contains(&mid), "中間掃到的地方在 {mid}");
    // 結尾：不移過頭，最後一個字貼著可用寬的右邊（2 + 396 = 398）
    let end = at(4_990.0).expect("有已唱的像素");
    assert!((380..=W).contains(&end), "結尾掃到的地方在 {end}");
    ui.hide().ok();
}
