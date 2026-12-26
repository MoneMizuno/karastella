//! 觸控打點區（ui/stamp.slint；design/tablet-adaptation §2、PV-563）：兩手輪流快打、前一指還沒離開時，每一下都要在按下的
//! 瞬間算到。用測試後端直接送多指的觸控事件（Slint 把它們轉成滑鼠事件的那一段也走到）。不開視窗、不碰螢幕。

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementRoot};
use i_slint_core::input::{TouchHistory, TouchPhase};
use i_slint_core::platform::InternalEvent;
use karastella_ui_slint::touch_down::{Fingers, Turn};
use karastella_ui_slint::{Kit, LyricsView, Player, StudioTransport, StudioWindow};
use slint::ComponentHandle;
use slint::platform::WindowEvent;

const DOWN: TouchPhase = TouchPhase::Started;
const UP: TouchPhase = TouchPhase::Ended;

struct Pads {
    ui: StudioWindow,
    count: Rc<Cell<i32>>,
    left: (f32, f32),
    right: (f32, f32),
    /// 後按的手指優先（真的視窗打點時）；否則照 Slint 的做法（沒有改過的 Android 後端）
    last_wins: Cell<bool>,
    fingers: RefCell<Fingers<i32>>,
    now: Cell<Duration>,
}

impl Pads {
    fn touch(&self, id: i32, at: (f32, f32), phase: TouchPhase) {
        // 真的視窗由平台告訴它（touch_down.rs）
        if self.last_wins.get() {
            self.fingers.borrow_mut().before(
                self.ui.window(),
                (id, at),
                phase,
                self.now.get(),
                Turn::Last {
                    gesture: (0.0, 0.0),
                    button: self.ui.global::<Kit>().get_on_button(),
                },
            );
        } else if phase == DOWN {
            karastella_ui_slint::touch_down::note(at.0, at.1);
        }
        self.ui
            .window()
            .dispatch_event(WindowEvent::internal(InternalEvent::Touch {
                id,
                position: i_slint_core::lengths::LogicalPoint::new(at.0, at.1),
                phase,
                event_time: None,
                history: TouchHistory::default(),
            }));
        self.wait(Duration::from_millis(20));
    }

    fn wait(&self, t: Duration) {
        self.now.set(self.now.get() + t);
        i_slint_backend_testing::mock_elapsed_time(t);
    }

    /// 到現在蓋了幾次（問完歸零）。
    fn taken(&self) -> i32 {
        self.count.replace(0)
    }
}

/// 打點模式開著、打點區在最下面的主視窗。
fn pads() -> Pads {
    i_slint_backend_testing::init_no_event_loop();
    let ui = StudioWindow::new().expect("主視窗");
    ui.global::<Kit>().set_touch(true);
    // 觸控由 [`Pads::touch`] 自己送，不經視窗
    karastella_ui_slint::touch_down::wire(ui.window(), &ui.global::<Kit>(), "studio", || {
        Turn::Both
    });
    let g = ui.global::<StudioTransport>();
    g.set_tap_on(true);
    g.set_pad(1);
    g.set_pad_ready(true);
    let count = Rc::new(Cell::new(0));
    let n = count.clone();
    g.on_stamp(move || n.set(n.get() + 1));
    ui.window().set_size(slint::LogicalSize::new(1280.0, 800.0));
    ui.show().expect("顯示");
    let label = g.get_pad_texts();
    let name = slint::Model::row_data(&label, 1).expect("左手那一塊的字");
    let pad = ui
        .root_element()
        .query_descendants()
        .match_predicate(move |e| {
            e.accessible_role() == Some(AccessibleRole::Button)
                && e.accessible_label().as_ref() == Some(&name)
        })
        .find_first()
        .expect("找得到打點區");
    let (p, s) = (pad.absolute_position(), pad.size());
    let y = p.y + s.height / 2.0;
    Pads {
        ui,
        count,
        left: (p.x + s.width * 0.25, y),
        right: (p.x + s.width * 0.75, y),
        last_wins: Cell::new(false),
        fingers: RefCell::default(),
        now: Cell::default(),
    }
}

#[test]
fn every_tap_counts_the_moment_it_lands() {
    let p = pads();
    every_tap(&p);
    p.last_wins.set(true);
    p.ui.global::<StudioTransport>().set_pad_ready(true);
    p.wait(Duration::from_secs(1));
    every_tap(&p);
    p.ui.global::<StudioTransport>().set_pad_ready(true);
    p.wait(Duration::from_secs(1));
    the_last_finger_wins(&p);
}

/// 打點時：一手扶著平板（手指碰到畫面）、另一手點打點區，每一下都算；扶著的那一指不會按到底下的按鈕。
/// 三指以上輪流也都算；剛按了按鈕、還沒放開就去打點，按鈕照算；系統把觸控收走時按鈕不會被按到。
fn the_last_finger_wins(p: &Pads) {
    let (l, r) = (p.left, p.right);
    let g = p.ui.global::<StudioTransport>();
    let homes = Rc::new(Cell::new(0));
    let n = homes.clone();
    g.on_home(move || n.set(n.get() + 1));
    g.set_has_audio(true);
    p.wait(Duration::from_millis(50));
    let name = slint::Model::row_data(&g.get_labels(), 0).expect("第一顆按鈕的字");
    let b =
        p.ui.root_element()
            .query_descendants()
            .match_predicate(move |e| {
                e.accessible_role() == Some(AccessibleRole::Button)
                    && e.accessible_label().as_ref() == Some(&name)
            })
            .find_first()
            .expect("找得到「回到開頭」");
    let (q, s) = (b.absolute_position(), b.size());
    let button = (q.x + s.width / 2.0, q.y + s.height / 2.0);
    // 按得到
    p.touch(0, button, DOWN);
    p.touch(0, button, UP);
    assert_eq!((homes.replace(0), p.taken()), (1, 0));
    p.wait(Duration::from_secs(1));
    // 扶著：在按鈕上、在歌詞表上
    for rest in [button, (l.0, 300.0)] {
        p.touch(0, rest, DOWN);
        p.wait(Duration::from_secs(2));
        for k in 0..6 {
            let at = if k % 2 == 0 { l } else { r };
            p.touch(1, at, DOWN);
            assert_eq!(p.taken(), 1, "扶著時的第 {k} 下");
            p.touch(1, at, UP);
        }
        // 兩根手指輪流、互相重疊
        for k in 0..6 {
            let (now, before) = (1 + k % 2, 2 - k % 2);
            p.touch(now, if k % 2 == 0 { l } else { r }, DOWN);
            assert_eq!(p.taken(), 1, "扶著、重疊的第 {k} 下");
            if k > 0 {
                p.touch(before, if k % 2 == 0 { r } else { l }, UP);
            }
        }
        p.touch(2, r, UP);
        p.touch(0, rest, UP);
        assert_eq!((homes.replace(0), p.taken()), (0, 0), "扶著的不算按了一下");
        p.wait(Duration::from_secs(1));
    }
    // 四指輪流、都還沒離開
    for id in 0..4 {
        p.touch(id, if id % 2 == 0 { l } else { r }, DOWN);
        assert_eq!(p.taken(), 1, "第 {id} 指");
    }
    for id in 0..4 {
        p.touch(id, if id % 2 == 0 { l } else { r }, UP);
    }
    assert_eq!(p.taken(), 0);
    p.wait(Duration::from_secs(1));
    // 剛按了按鈕、還沒放開
    p.touch(0, button, DOWN);
    p.touch(1, l, DOWN);
    assert_eq!((homes.replace(0), p.taken()), (1, 1), "按鈕與打點都算");
    p.touch(0, button, UP);
    p.touch(1, l, UP);
    assert_eq!((homes.replace(0), p.taken()), (0, 0));
    p.wait(Duration::from_secs(1));
    // 系統把觸控收走
    p.touch(0, button, DOWN);
    p.touch(0, button, TouchPhase::Cancelled);
    assert_eq!(homes.replace(0), 0, "收走的不算按了一下");
    p.wait(Duration::from_secs(1));
    p.touch(0, button, DOWN);
    p.touch(0, button, UP);
    assert_eq!(homes.replace(0), 1, "之後照常");
}

fn every_tap(p: &Pads) {
    let (l, r) = (p.left, p.right);
    // 不重疊
    p.touch(0, l, DOWN);
    assert_eq!(p.taken(), 1, "按下就算，不等放開");
    p.touch(0, l, UP);
    p.touch(0, r, DOWN);
    p.touch(0, r, UP);
    assert_eq!(p.taken(), 1);
    // 前一指還沒離開：第二指按下的當下就算，抬起時不補
    p.touch(0, l, DOWN);
    p.touch(1, r, DOWN);
    assert_eq!(p.taken(), 2, "第二指按下的當下");
    p.touch(0, l, UP);
    p.touch(1, r, UP);
    assert_eq!(p.taken(), 0, "抬起時不可以再算");
    // 連續輪流、每一次都重疊
    p.touch(0, l, DOWN);
    p.touch(1, r, DOWN);
    p.touch(0, l, UP);
    p.touch(0, l, DOWN);
    p.touch(1, r, UP);
    p.touch(1, r, DOWN);
    p.touch(0, l, UP);
    p.touch(1, r, UP);
    assert_eq!(p.taken(), 4);
    // 重疊時手指滑動（Slint 當成縮放手勢）
    p.touch(0, l, DOWN);
    p.touch(1, r, DOWN);
    p.touch(0, (l.0 + 60.0, l.1), TouchPhase::Moved);
    p.touch(1, (r.0 - 60.0, r.1), TouchPhase::Moved);
    p.touch(0, (l.0 + 60.0, l.1), UP);
    p.touch(1, (r.0 - 60.0, r.1), UP);
    assert_eq!(p.taken(), 2);
    // 兩指都按著好幾秒才抬起一指（不動、或一直滑著）：抬起時不可以再算
    let secs = |n| p.wait(Duration::from_secs(n));
    for slide in [0.0, 60.0] {
        p.touch(0, l, DOWN);
        p.touch(1, r, DOWN);
        if slide > 0.0 {
            p.touch(0, (l.0 + slide, l.1), TouchPhase::Moved);
            p.touch(1, (r.0 - slide, r.1), TouchPhase::Moved);
        }
        assert_eq!(p.taken(), 2);
        secs(5);
        p.touch(0, (l.0 + slide, l.1), UP);
        p.touch(1, (r.0 - slide, r.1), UP);
        assert_eq!(p.taken(), 0, "按了很久才抬起（滑動 {slide}）");
    }
    // 一指按著打點區、另一指按別的地方（例：「復原」）：只算第一指那一下，哪一指先抬起都一樣
    let elsewhere = (l.0, 300.0);
    for first in [0, 1] {
        p.touch(0, l, DOWN);
        p.touch(1, elsewhere, DOWN);
        p.touch(first, if first == 0 { l } else { elsewhere }, UP);
        p.touch(1 - first, if first == 0 { elsewhere } else { l }, UP);
        assert_eq!(p.taken(), 1, "另一指在別的地方（先抬起第 {first} 指）");
        secs(1);
    }
    // 沒有補送成按下的（系統把觸控收走、另一指在別的地方）：下一次真的按下照算
    for (what, second, how) in [
        ("收走", r, TouchPhase::Cancelled),
        ("滑著被收走", r, TouchPhase::Cancelled),
        ("另一指在別的地方", elsewhere, UP),
    ] {
        p.touch(0, l, DOWN);
        p.touch(1, second, DOWN);
        if what == "滑著被收走" {
            p.touch(0, (l.0 + 60.0, l.1), TouchPhase::Moved);
            p.touch(1, (r.0 - 60.0, r.1), TouchPhase::Moved);
        }
        p.touch(0, l, how);
        p.touch(1, second, how);
        secs(1);
        p.taken();
        p.touch(0, l, DOWN);
        p.touch(0, l, UP);
        assert_eq!(p.taken(), 1, "{what}之後的第一下");
    }
    // 一指按著打點區、另一指在別的地方滑，先離開的不論是哪一指都只算第一指那一下（編號重複使用、不重複的都一樣）；
    // 系統收走之後的第一下照算
    let mut id = 6;
    for (unique, first_leaves) in [(false, false), (false, true), (true, false), (true, true)] {
        let (a, b) = if unique { (id, id + 1) } else { (0, 1) };
        id += 2;
        p.touch(a, l, DOWN);
        p.touch(b, elsewhere, DOWN);
        for k in 1..=6u8 {
            let k = f32::from(k) * 10.0;
            p.touch(b, (elsewhere.0 + k, elsewhere.1), TouchPhase::Moved);
            p.touch(a, (l.0, l.1), TouchPhase::Moved);
        }
        let there = (elsewhere.0 + 60.0, elsewhere.1);
        if first_leaves {
            p.touch(a, l, UP);
            p.touch(b, there, UP);
        } else {
            p.touch(b, there, UP);
            p.touch(a, l, UP);
        }
        assert_eq!(
            p.taken(),
            1,
            "另一指在別的地方滑（編號不重複 {unique}、先離開打點區的 {first_leaves}）"
        );
        secs(1);
    }
    p.touch(id, l, DOWN);
    p.touch(id + 1, r, DOWN);
    p.touch(id, l, TouchPhase::Cancelled);
    p.touch(id + 1, r, TouchPhase::Cancelled);
    assert_eq!(p.taken(), 2);
    p.touch(id + 2, l, DOWN);
    p.touch(id + 2, l, UP);
    assert_eq!(p.taken(), 1, "收走之後的第一下");
    // 收走之後改用滑鼠點
    p.touch(id + 3, l, DOWN);
    p.touch(id + 4, r, DOWN);
    p.touch(id + 3, l, TouchPhase::Cancelled);
    p.touch(id + 4, r, TouchPhase::Cancelled);
    p.taken();
    let (position, button) = (
        slint::LogicalPosition::new(l.0, l.1),
        slint::platform::PointerEventButton::Left,
    );
    p.ui.window()
        .dispatch_event(WindowEvent::PointerPressed { position, button });
    p.ui.window()
        .dispatch_event(WindowEvent::PointerReleased { position, button });
    assert_eq!(p.taken(), 1, "收走之後用滑鼠點");
    // 按著不放只算一次；之後照常
    p.touch(0, l, DOWN);
    secs(5);
    p.touch(0, l, UP);
    assert_eq!(p.taken(), 1);
    p.touch(0, r, DOWN);
    p.touch(0, r, UP);
    assert_eq!(p.taken(), 1);
    // 不能蓋的時候（沒有音檔、已經到最後一站）按了不算
    p.ui.global::<StudioTransport>().set_pad_ready(false);
    p.touch(0, l, DOWN);
    p.touch(0, l, UP);
    assert_eq!(p.taken(), 0);
}

/// 播放器的打點頁：上下兩排按鈕放不下時（平板直放、手機、字比較長的語言）換行，每一個都在畫面裡。
/// 直放時最容易切掉兩端（最右邊的「校正」）。
#[test]
fn quick_tap_buttons_stay_on_screen() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = LyricsView::new().expect("建畫面");
    ui.global::<Kit>().set_touch(true);
    ui.global::<Player>().set_on(true);
    ui.set_tap_mode(true);
    ui.set_tap_title("放不下時要截短的很長很長很長很長很長很長很長很長的曲名".into());
    ui.set_tap_clock(karastella_ui_slint::tapping::clock_text(762_310, 1_440_000).into());
    ui.set_tap_can_share(true);
    ui.set_tap_restored(true);
    ui.show().expect("顯示");
    // 測試後端每個字都算一個字寬：中日文接近真的寬，英文、韓文會算成將近兩倍，所以手機寬只量中日文
    let phone = [(360.0, 780.0), (412.0, 915.0)];
    let tablet = [(800.0, 1280.0), (1280.0, 800.0)];
    for (lang, sizes) in [
        ("", &phone[..]),
        ("ja", &phone[..]),
        ("", &tablet[..]),
        ("ja", &tablet[..]),
        ("en", &tablet[..]),
        ("ko", &tablet[..]),
    ] {
        slint::select_bundled_translation(lang).expect("換語言");
        for &(w, h) in sizes {
            ui.window().set_size(slint::LogicalSize::new(w, h));
            let all: Vec<_> =
                i_slint_backend_testing::ElementHandle::find_by_element_type_name(&ui, "QButton")
                    .collect();
            // 結束、四個打點對象、速度、存檔、分享、重來；下面十個
            assert_eq!(all.len(), 19, "{lang} {w}×{h}");
            // 頂列的時間也占一塊：不能蓋到旁邊的按鈕
            let clock = i_slint_backend_testing::ElementHandle::find_by_element_id(
                &ui,
                "TapPanel::clock-text",
            )
            .next()
            .expect("頂列的時間");
            let (c, cs) = (clock.absolute_position(), clock.size());
            assert!(
                c.x >= -0.5 && c.x + cs.width <= w + 0.5,
                "{lang} {w}×{h} 時間在畫面外"
            );
            let mut rows: Vec<(f32, f32, f32)> = Vec::new();
            for b in &all {
                let (p, s) = (b.absolute_position(), b.size());
                let name = b.accessible_label().unwrap_or_default();
                assert!(!name.is_empty(), "沒有名字的按鈕");
                assert!(
                    p.x >= -0.5
                        && p.x + s.width <= w + 0.5
                        && p.y >= -0.5
                        && p.y + s.height <= h + 0.5,
                    "{lang} {w}×{h}「{name}」在畫面外：{p:?} {s:?}"
                );
                assert!(
                    p.y >= c.y + cs.height
                        || p.y + s.height <= c.y
                        || p.x + s.width <= c.x + 0.5
                        || p.x >= c.x + cs.width - 0.5,
                    "{lang} {w}×{h}「{name}」被時間蓋到"
                );
                // 不疊到別的按鈕
                assert!(
                    !rows.iter().any(|r| (r.1 - p.y).abs() < 1.0
                        && p.x < r.0 + r.2 - 0.5
                        && r.0 < p.x + s.width - 0.5),
                    "{lang} {w}×{h}「{name}」疊到別的按鈕"
                );
                rows.push((p.x, p.y, s.width));
            }
        }
    }
}
