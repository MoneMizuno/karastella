//! 曲目資訊在矮的畫面（電視、手機橫放）：製作資訊的表格整個展開、由外面那一層捲。用上下鍵換列時，選到的那一列要一直看得到。
//! 用測試後端排版面，不開視窗；它只找得到看得見的元件，所以整列都捲到外面時會找不到。
#![cfg(all(kt_studio, not(target_os = "android")))]

use std::time::Duration;

use i_slint_backend_testing::{ElementHandle, ElementQuery};
use karastella_ui_slint::{CreditRow, KStack, Kit, MetaText, StudioMetaDialog};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, ModelRc, SharedString};

const ROWS: usize = 10;

fn settle() {
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(300));
}

fn key(d: &StudioMetaDialog, k: impl Into<SharedString>) {
    let text = k.into();
    for ev in [
        WindowEvent::KeyPressed { text: text.clone() },
        WindowEvent::KeyReleased { text },
    ] {
        d.window().dispatch_event(ev);
    }
    settle();
}

fn click(d: &StudioMetaDialog, position: LogicalPosition) {
    let button = PointerEventButton::Left;
    for ev in [
        WindowEvent::PointerMoved { position },
        WindowEvent::PointerPressed { position, button },
        WindowEvent::PointerReleased { position, button },
    ] {
        d.window().dispatch_event(ev);
    }
    settle();
}

/// 第 `i` 列的「值」：（左, 上, 下）；捲到外面的是 `None`。
fn row(d: &StudioMetaDialog, i: usize) -> Option<(f32, f32, f32)> {
    let want = format!("第 {i} 列");
    let e = ElementQuery::from_root(d)
        .match_predicate(move |e: &ElementHandle| {
            e.accessible_value().is_some_and(|v| v == want.as_str())
        })
        .find_first()?;
    let (p, s) = (e.absolute_position(), e.size());
    Some((p.x, p.y, p.y + s.height))
}

/// 「套用」的上緣：上面那一塊才是可以捲的。
fn floor(d: &StudioMetaDialog) -> f32 {
    ElementHandle::find_by_accessible_label(d, "套用")
        .next()
        .expect("「套用」一直看得到")
        .absolute_position()
        .y
}

#[test]
fn the_selected_credit_stays_in_view_on_a_short_screen() {
    i_slint_backend_testing::init_no_event_loop();
    let d = StudioMetaDialog::new().expect("建得了曲目資訊");
    d.global::<Kit>().set_touch(true);
    let g = d.global::<KStack>();
    g.set_single(true);
    g.set_width(960.0);
    g.set_height(540.0);
    g.set_stacked(true);
    d.window().set_size(slint::LogicalSize::new(960.0, 540.0));
    d.set_text(MetaText {
        apply: "套用".into(),
        ..Default::default()
    });
    let rows: Vec<CreditRow> = (0..ROWS)
        .map(|i| CreditRow {
            value: format!("第 {i} 列").into(),
            ..Default::default()
        })
        .collect();
    d.set_credits(ModelRc::from(rows.as_slice()));
    d.show().expect("顯示得了");
    d.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    settle();
    assert!(
        row(&d, ROWS - 1).is_none(),
        "表格比畫面長，要捲才看得到最後一列"
    );

    // 捲到看得到第一列，按那一列最左邊的空白：選它，焦點到表格上
    let floor = floor(&d);
    let whole = |i: usize| row(&d, i).filter(|r| r.1 >= 0.0 && r.2 <= floor);
    let left = LogicalPosition::new(300.0, 200.0);
    for _ in 0..40 {
        if whole(0).is_some() {
            break;
        }
        d.window().dispatch_event(WindowEvent::PointerScrolled {
            position: left,
            delta_x: 0.0,
            delta_y: -30.0,
        });
        settle();
    }
    let (_, top, bottom) = whole(0).expect("捲得到第一列");
    click(&d, LogicalPosition::new(36.0, (top + bottom) / 2.0));
    assert_eq!(d.get_selected(), 0, "按到第一列");

    let shown = |i: usize| {
        assert_eq!(d.get_selected(), i32::try_from(i).unwrap());
        assert!(
            whole(i).is_some(),
            "選到第 {i} 列，但看不到整列：{:?}，可以捲的到 {floor}",
            row(&d, i)
        );
    };
    for i in 1..ROWS {
        key(&d, Key::DownArrow);
        shown(i);
    }
    for i in (0..ROWS - 1).rev() {
        key(&d, Key::UpArrow);
        shown(i);
    }
    key(&d, Key::End);
    shown(ROWS - 1);
    key(&d, Key::Home);
    shown(0);
}
