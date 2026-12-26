//! 時間軸的兩指手勢（design/tablet-adaptation §4；PV-565、PV-569）：張開幾倍就放大幾倍；在波形上一起上下移是調波形高度，
//! 不縮放也不捲動。用測試後端直接送多指的觸控事件，不開視窗。

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use i_slint_core::input::{TouchHistory, TouchPhase};
use i_slint_core::platform::InternalEvent;
use karastella_ui_slint::touch_down::{self, Turn};
use karastella_ui_slint::{Kit, StudioBlock, StudioTimeline, StudioWindow};
use slint::ComponentHandle;
use slint::platform::WindowEvent;

#[derive(Default)]
struct Got {
    /// 波形高度一共捲了多少
    wave: f32,
    /// 最後一次的（縮放, 捲動）
    pinch: Option<(f32, f32)>,
}

thread_local! {
    /// 照電腦的做法（知道手指離開的那一刻）；否則照 Android（只知道放下過幾次）
    static PC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn touch(ui: &StudioWindow, id: i32, at: (f32, f32), phase: TouchPhase) {
    // 真的視窗由平台告訴它（touch_down.rs）
    if phase == TouchPhase::Started {
        touch_down::note(at.0, at.1);
    } else if phase == TouchPhase::Ended && PC.get() {
        touch_down::lifted();
    }
    ui.window()
        .dispatch_event(WindowEvent::internal(InternalEvent::Touch {
            id,
            position: i_slint_core::lengths::LogicalPoint::new(at.0, at.1),
            phase,
            event_time: None,
            history: TouchHistory::default(),
        }));
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(8));
}

/// 兩指從 (400, y)、(500, y) 走 `steps` 步，每步各移 `a`、`b`。
fn two_fingers(
    ui: &StudioWindow,
    got: &Rc<RefCell<Got>>,
    y: f32,
    steps: u8,
    a: (f32, f32),
    b: (f32, f32),
) -> Got {
    *got.borrow_mut() = Got::default();
    let at = |x: f32, d: (f32, f32), k: f32| (x + d.0 * k, y + d.1 * k);
    touch(ui, 0, (400.0, y), TouchPhase::Started);
    touch(ui, 1, (500.0, y), TouchPhase::Started);
    for k in 1..=steps {
        touch(ui, 0, at(400.0, a, k.into()), TouchPhase::Moved);
        touch(ui, 1, at(500.0, b, k.into()), TouchPhase::Moved);
    }
    touch(ui, 0, at(400.0, a, steps.into()), TouchPhase::Ended);
    touch(ui, 1, at(500.0, b, steps.into()), TouchPhase::Ended);
    std::mem::take(&mut *got.borrow_mut())
}

#[test]
fn spreading_zooms_by_the_real_ratio_and_moving_up_on_the_waveform_changes_its_height() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = StudioWindow::new().expect("主視窗");
    ui.global::<Kit>().set_touch(true);
    touch_down::wire(ui.window(), &ui.global::<Kit>(), "studio", || Turn::Both);
    let g = ui.global::<StudioTimeline>();
    g.set_shown(true);
    g.set_rows(1);
    let got = Rc::new(RefCell::new(Got::default()));
    let s = got.clone();
    g.on_wave_wheel(move |d, _| s.borrow_mut().wave += d);
    let s = got.clone();
    g.on_pinch(move |scale, x0, x| s.borrow_mut().pinch = Some((scale, x - x0)));
    ui.window().set_size(slint::LogicalSize::new(1280.0, 800.0));
    ui.show().expect("顯示");
    // 時間軸在狀態列（26）上面；波形是時間尺（24）下面的 64
    let wave = 800.0 - 26.0 - ui.get_tl_height() + 24.0 + 32.0;

    // 距離 100 → 300
    let r = two_fingers(&ui, &got, wave, 20, (-5.0, 0.0), (5.0, 0.0));
    let (scale, moved) = r.pinch.expect("有縮放");
    assert!((2.4..=3.1).contains(&scale), "張開 3 倍，放大 {scale} 倍");
    assert!(moved.abs() < 6.0 && r.wave == 0.0, "{moved}、{}", r.wave);

    // 一起往上，稍微斜（手指不會完全平行；完全平行的由 Android 後端補，見後端的說明）。Slint 要兩指歪了 5 度或距離差 8 px
    // 才認得是兩指手勢，那時兩指要還在波形上，所以一步只走 2～3 px
    let r = two_fingers(&ui, &got, wave, 40, (0.0, -2.0), (0.9, -3.0));
    assert!(r.wave > 60.0, "波形高度沒有變（{}）", r.wave);
    let (scale, moved) = r.pinch.unwrap_or((1.0, 0.0));
    assert!(
        (scale - 1.0).abs() < 0.02 && moved.abs() < 1.0,
        "調高度時不縮放（{scale}、{moved}）"
    );

    let top = 800.0 - 26.0 - ui.get_tl_height();
    fingers_on_a_block(&ui, top + 88.0 + 13.0);
    second_finger_slips_off_the_block(&ui, top + 88.0 + 13.0);
    // 第一指放在狀態列（兩指中間在時間軸裡：兩種平台都認得）、放在上面的歌詞表（中間不在時間軸裡：看手指離開的那一刻）
    let y = top + 88.0 + 13.0;
    first_finger_elsewhere(&ui, y, y + 30.0, 20);
    PC.set(true);
    first_finger_elsewhere(&ui, y, y + 30.0, 40);
    first_finger_elsewhere(&ui, y, y - 300.0, 50);
    PC.set(false);
    // 列內空白處、時間尺
    fingers_on_empty_space(&ui, top + 88.0 + 13.0);
    fingers_on_empty_space(&ui, top + 12.0);
}

/// 第一指在時間軸外面（`other`）、第二指在方塊右緣縮放，第一指先離開：剩下的那一指不會拖到邊緣、不會選到方塊；
/// 之後的一指照常。手指的編號從 `id` 起。
fn first_finger_elsewhere(ui: &StudioWindow, y: f32, other: f32, id: i32) {
    let g = ui.global::<StudioTimeline>();
    let did = Rc::new(RefCell::new((0u32, Vec::<f32>::new())));
    let d = did.clone();
    g.on_block_clicked(move |_| d.borrow_mut().0 += 1);
    let d = did.clone();
    g.on_drag_end(move |dx| d.borrow_mut().1.push(dx));
    // 先點一下（留著舊的手指編號）
    touch(ui, id, (450.0, y), TouchPhase::Started);
    touch(ui, id, (450.0, y), TouchPhase::Ended);
    assert_eq!(did.borrow().0, 1);
    touch(ui, id + 1, (450.0, other), TouchPhase::Started);
    touch(ui, id + 2, (506.0, y), TouchPhase::Started);
    for k in 1..=12u8 {
        let k = f32::from(k);
        touch(ui, id + 1, (450.0 - 3.0 * k, other), TouchPhase::Moved);
        touch(ui, id + 2, (506.0, y), TouchPhase::Moved);
    }
    touch(ui, id + 1, (414.0, other), TouchPhase::Ended);
    for k in 1..=10u8 {
        touch(
            ui,
            id + 2,
            (506.0 + 4.0 * f32::from(k), y),
            TouchPhase::Moved,
        );
    }
    touch(ui, id + 2, (546.0, y), TouchPhase::Ended);
    {
        let r = did.borrow();
        assert!(
            r.0 == 1 && r.1.iter().all(|d| d.abs() < 1.0),
            "第一指在 {other}：點了 {}、拖了 {:?}",
            r.0,
            r.1
        );
    }
    i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(1));
    touch(ui, id + 3, (450.0, y), TouchPhase::Started);
    touch(ui, id + 3, (450.0, y), TouchPhase::Ended);
    assert_eq!(did.borrow().0, 2, "之後的一指照樣點得到");
    i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(1));
}

/// 兩指都按在方塊右緣附近、沒有動到算手勢，第二指滑出方塊再離開：剩下的那一指移動時不會改到時間。
fn second_finger_slips_off_the_block(ui: &StudioWindow, y: f32) {
    let drags = Rc::new(RefCell::new(Vec::<f32>::new()));
    let d = drags.clone();
    ui.global::<StudioTimeline>()
        .on_drag_end(move |dx| d.borrow_mut().push(dx));
    for (pc, a, b) in [(false, 0, 1), (true, 0, 1), (true, 31, 32)] {
        PC.set(pc);
        touch(ui, a, (506.0, y), TouchPhase::Started);
        touch(ui, b, (504.0, y), TouchPhase::Started);
        for k in 1..=6u8 {
            touch(ui, b, (504.0 + f32::from(k), y), TouchPhase::Moved);
        }
        touch(ui, b, (510.0, y), TouchPhase::Ended);
        for k in 1..=10u8 {
            touch(ui, a, (506.0 + 4.0 * f32::from(k), y), TouchPhase::Moved);
        }
        touch(ui, a, (546.0, y), TouchPhase::Ended);
        let r = drags.borrow();
        assert!(
            r.iter().all(|d| d.abs() < 1.0),
            "電腦 {pc}、第一指的編號 {a}：{r:?}"
        );
    }
    PC.set(false);
}

/// 兩指從空白的地方縮放，一指先離開、另一指還在移動：不捲、不跳、不拉範圍；之後用一指滑照樣是捲。
fn fingers_on_empty_space(ui: &StudioWindow, y: f32) {
    let g = ui.global::<StudioTimeline>();
    let did = Rc::new(RefCell::new((0u32, 0u32, 0u32)));
    let d = did.clone();
    g.on_pan_start(move || d.borrow_mut().0 += 1);
    let d = did.clone();
    g.on_seek(move |_| d.borrow_mut().1 += 1);
    let d = did.clone();
    g.on_band(move |_, _, _, _| d.borrow_mut().2 += 1);
    for first_leaves in [true, false] {
        touch(ui, 0, (700.0, y), TouchPhase::Started);
        touch(ui, 1, (900.0, y), TouchPhase::Started);
        for k in 1..=12u8 {
            let k = f32::from(k);
            touch(ui, 0, (700.0 - 4.0 * k, y), TouchPhase::Moved);
            touch(ui, 1, (900.0 + 4.0 * k, y), TouchPhase::Moved);
        }
        let (gone, stay, from) = if first_leaves {
            (0, 1, 948.0)
        } else {
            (1, 0, 652.0)
        };
        touch(ui, gone, (1600.0 - from, y), TouchPhase::Ended);
        for k in 1..=10u8 {
            touch(ui, stay, (from + 4.0 * f32::from(k), y), TouchPhase::Moved);
        }
        touch(ui, stay, (from + 40.0, y), TouchPhase::Ended);
        assert_eq!(*did.borrow(), (0, 0, 0), "剩下的那一指：（捲, 跳, 拉範圍）");
    }
    touch(ui, 0, (700.0, y), TouchPhase::Started);
    for k in 1..=10u8 {
        touch(ui, 0, (700.0 + 4.0 * f32::from(k), y), TouchPhase::Moved);
    }
    touch(ui, 0, (740.0, y), TouchPhase::Ended);
    assert_eq!(*did.borrow(), (1, 0, 0), "一指滑＝捲");
}

/// 兩指從歌詞方塊上開始（中間、左緣、右緣），一指先離開、另一指還在移動：不可以選到方塊、拉出範圍，也不可以改到時間；
/// 之後用一指點照樣選得到。
fn fingers_on_a_block(ui: &StudioWindow, y: f32) {
    #[derive(Default)]
    struct Did {
        clicked: u32,
        bands: u32,
        drags: Vec<f32>,
    }
    let g = ui.global::<StudioTimeline>();
    // 列名欄寬 88：方塊在畫面上是 388～508
    g.set_blocks(slint::ModelRc::new(slint::VecModel::from(vec![
        StudioBlock {
            x: 300.0,
            w: 120.0,
            drag_left: true,
            drag_right: true,
            ..StudioBlock::default()
        },
    ])));
    g.set_band_ok(true);
    let did = Rc::new(RefCell::new(Did::default()));
    let d = did.clone();
    g.on_block_clicked(move |_| d.borrow_mut().clicked += 1);
    let d = did.clone();
    g.on_band(move |_, _, _, _| d.borrow_mut().bands += 1);
    let d = did.clone();
    g.on_drag_end(move |dx| d.borrow_mut().drags.push(dx));
    // 最後一次縮放得很慢（4 秒）：手勢還在進行，不能把剩下的那一指當成點一下
    for (x, slow) in [(450.0, 0), (390.0, 0), (506.0, 0), (506.0, 4)] {
        for first_leaves in [true, false] {
            *did.borrow_mut() = Did::default();
            touch(ui, 0, (x, y), TouchPhase::Started);
            touch(ui, 1, (700.0, y), TouchPhase::Started);
            for k in 1..=12u8 {
                let k = f32::from(k);
                touch(ui, 0, (x - k, y), TouchPhase::Moved);
                touch(ui, 1, (700.0 + 4.0 * k, y), TouchPhase::Moved);
            }
            i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(slow));
            // 先離開一指；剩下的那一指移 40 px 才離開（在方塊上的那一指從原來的地方再走）
            let (gone, stay, from) = if first_leaves {
                (0, 1, 748.0)
            } else {
                (1, 0, x)
            };
            let left = if first_leaves { x - 12.0 } else { 748.0 };
            touch(ui, gone, (left, y), TouchPhase::Ended);
            for k in 1..=10u8 {
                touch(ui, stay, (from + 4.0 * f32::from(k), y), TouchPhase::Moved);
            }
            touch(ui, stay, (from + 40.0, y), TouchPhase::Ended);
            let r = did.borrow();
            assert!(
                r.clicked == 0 && r.bands == 0 && r.drags.iter().all(|d| d.abs() < 1.0),
                "從 {x} 開始（{}先離開）：點了 {} 次、拉了 {} 次範圍、拖了 {:?}",
                if first_leaves {
                    "方塊上的"
                } else {
                    "另一"
                },
                r.clicked,
                r.bands,
                r.drags
            );
            drop(r);
            // 之後的一指：照樣是點一下
            touch(ui, 0, (450.0, y), TouchPhase::Started);
            touch(ui, 0, (450.0, y), TouchPhase::Ended);
            assert_eq!(did.borrow().clicked, 1, "兩指之後的第一次點沒有反應");
        }
    }
    // 一指拖右緣：照樣改得到
    *did.borrow_mut() = Did::default();
    touch(ui, 0, (506.0, y), TouchPhase::Started);
    for k in 1..=10u8 {
        touch(ui, 0, (506.0 + 4.0 * f32::from(k), y), TouchPhase::Moved);
    }
    touch(ui, 0, (546.0, y), TouchPhase::Ended);
    let r = did.borrow();
    assert!(
        r.clicked == 0 && r.drags.len() == 1 && r.drags[0] > 30.0,
        "{:?}",
        r.drags
    );
}
