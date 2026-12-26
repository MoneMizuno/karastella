//! 手機版固定橫向（直向的版面設計好之前），橫向時播放清單看得到、點得到。

use std::cell::Cell;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use i_slint_core::lengths::LogicalEdges;
use karastella_ui_slint::{Kit, LyricsView, PSong, Player};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::private_unstable_api::re_exports::WindowInner;
use slint::{ComponentHandle, ModelRc, VecModel};

#[test]
fn the_app_stays_in_landscape() {
    let manifest = include_str!("../android/AndroidManifest.xml");
    let activity = manifest
        .split("<activity")
        .find(|a| a.contains("io.github.karastella.KarastellaActivity"))
        .expect("主畫面");
    assert!(activity.contains("android:screenOrientation=\"sensorLandscape\""));
}

#[test]
fn a_phone_in_landscape_shows_the_queue() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = LyricsView::new().expect("播放器");
    ui.global::<Kit>().set_touch(true);
    let g = ui.global::<Player>();
    g.set_on(true);
    g.set_info_ready(true);
    g.set_lists_ready(true);
    g.set_list_ops_ready(true);
    g.set_queue_source("來源：Music".into());
    g.set_queue(ModelRc::new(VecModel::from(
        (0..9)
            .map(|i| PSong {
                name: slint::format!("樣本曲 {i}"),
                ..Default::default()
            })
            .collect::<Vec<_>>(),
    )));
    let picked = Rc::new(Cell::new(-1));
    let p = picked.clone();
    g.on_queue_pick(move |i| p.set(i));
    let removed = Rc::new(Cell::new(-1));
    let p = removed.clone();
    g.on_queue_remove(move |i| p.set(i));
    let status = "無法儲存清單";
    g.set_status(status.into());
    ui.show().expect("顯示");
    // （畫面, 系統列的上、下、右, 至少看得到幾首）；電視是留邊之後的高度，它和平板照舊有換清單那一排
    for ((w, h), (top, bottom, right), least, short) in [
        ((850.0, 411.0), (0.0, 0.0, 0.0), 3, true),
        ((800.0, 360.0), (0.0, 0.0, 0.0), 2, true),
        ((915.0, 411.0), (24.0, 0.0, 0.0), 3, true),
        ((915.0, 411.0), (24.0, 24.0, 48.0), 2, true),
        ((852.0, 394.0), (41.0, 24.0, 0.0), 2, true),
        ((864.0, 486.0), (0.0, 0.0, 0.0), 1, false),
        ((1400.0, 876.0), (0.0, 0.0, 0.0), 5, false),
    ] {
        ui.window().set_size(slint::LogicalSize::new(w, h));
        WindowInner::from_pub(ui.window())
            .set_window_item_safe_area(LogicalEdges::new(top, bottom, 0.0, right));
        for _ in 0..3 {
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));
        }
        assert_eq!(g.get_short(), short, "{w}×{h}");
        // 清單面板的下緣就是控制列的上緣：蓋在控制列底下的不算看得到
        let queue = ElementHandle::find_by_element_type_name(&ui, "PQueue")
            .next()
            .expect("清單面板");
        let end = queue.absolute_position().y + queue.size().height;
        // 選單列靠右的狀態文字（存不進去之類的訊息）沒有被面板蓋住
        let text = ElementHandle::find_by_accessible_label(&ui, status)
            .next()
            .expect("狀態文字");
        let (at, size) = (text.absolute_position(), text.size());
        assert!(size.width > 100.0, "{w}×{h}：狀態文字寬 {}", size.width);
        let left = queue.absolute_position();
        assert!(at.y + size.height <= left.y || at.x + size.width <= left.x);
        let rows: Vec<_> = ElementHandle::find_by_element_type_name(&ui, "PSongRow")
            .map(|r| (r.absolute_position(), r.size()))
            .filter(|(at, size)| at.y >= top && at.y + size.height <= end)
            .collect();
        println!("{w}×{h}：{} 首", rows.len());
        assert!(rows.len() >= least, "{w}×{h}：看得到 {} 首", rows.len());
        // 每一首都點得到
        for (n, (at, size)) in rows.iter().enumerate() {
            assert!(size.height >= 48.0);
            assert!(at.x + size.width <= w - right, "右邊的導覽列蓋到了");
            let y = at.y + size.height / 2.0;
            let position = slint::LogicalPosition::new(at.x + 60.0, y);
            let button = PointerEventButton::Left;
            ui.window()
                .dispatch_event(WindowEvent::PointerPressed { position, button });
            ui.window()
                .dispatch_event(WindowEvent::PointerReleased { position, button });
            let n = i32::try_from(n).unwrap();
            assert_eq!(picked.replace(-1), n);
            // 「✕」
            let position = slint::LogicalPosition::new(at.x + size.width - 20.0, y);
            ui.window()
                .dispatch_event(WindowEvent::PointerPressed { position, button });
            ui.window()
                .dispatch_event(WindowEvent::PointerReleased { position, button });
            assert_eq!(removed.replace(-1), n);
        }
    }
}

/// 對話框疊在播放器上時，標題列與按鈕都不在狀態列、瀏海、手勢列底下（疊在底下的按不到：標題的 ✕ 沒反應）。
#[cfg(feature = "studio")]
#[test]
fn dialogs_stay_clear_of_the_system_bars() {
    use karastella_ui_slint::{KStack, StudioLicensesWindow};
    i_slint_backend_testing::init_no_event_loop();
    let d = StudioLicensesWindow::new().expect("授權與第三方聲明");
    let (title, close) = ("標題", "關上");
    d.set_window_title(title.into());
    d.set_close_text(close.into());
    d.global::<Kit>().set_touch(true);
    let k = d.global::<KStack>();
    k.set_single(true);
    k.set_stacked(true);
    k.set_width(900.0);
    k.set_height(600.0);
    d.show().expect("顯示");
    // （畫面, 系統列的上、下、左、右）；沒有系統列時照舊四周留 16
    for ((w, h), (top, bottom, left, right)) in [
        ((852.0, 394.0), (41.0, 24.0, 41.0, 0.0)),
        ((852.0, 394.0), (41.0, 24.0, 0.0, 41.0)),
        ((915.0, 411.0), (24.0, 0.0, 0.0, 0.0)),
        ((1280.0, 800.0), (0.0, 0.0, 0.0, 0.0)),
    ] {
        d.window().set_size(slint::LogicalSize::new(w, h));
        WindowInner::from_pub(d.window())
            .set_window_item_safe_area(LogicalEdges::new(top, bottom, left, right));
        for _ in 0..3 {
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));
        }
        let place = |text: &str| {
            let e = ElementHandle::find_by_accessible_label(&d, text)
                .next()
                .unwrap_or_else(|| panic!("找不到「{text}」"));
            (e.absolute_position(), e.size())
        };
        let (at, _) = place(title);
        assert!(at.y >= top.max(16.0) - 0.5, "{w}×{h}：標題在 {}", at.y);
        assert!(at.x >= left.max(16.0) - 0.5, "{w}×{h}：標題在 {}", at.x);
        let (at, size) = place(close);
        let end = (at.x + size.width, at.y + size.height);
        assert!(end.1 <= h - bottom.max(16.0) + 0.5, "{w}×{h}：{end:?}");
        assert!(end.0 <= w - right.max(16.0) + 0.5, "{w}×{h}：{end:?}");
    }
}
