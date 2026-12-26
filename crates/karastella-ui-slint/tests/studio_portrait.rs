//! 直放的主視窗（design/tablet-adaptation §3、PV-567）：觸控、寬不到 1000 時右欄收到時間軸下面，預覽與分頁左右並排；
//! 橫放、滑鼠都在右邊，轉回橫放時寬度不變。視窗矮的時候右欄的高怎麼分也在這裡。用測試後端排版面，不開視窗。

use std::time::Duration;

use i_slint_backend_testing::{AccessibleRole, ElementRoot};
use karastella_ui_slint::{Kit, StudioTextTab, StudioWindow};
use slint::ComponentHandle;

/// 「屬性」分頁左上角的位置（視窗座標）。
fn tab(ui: &StudioWindow) -> (f32, f32) {
    let t = ui
        .root_element()
        .query_descendants()
        .match_predicate(|e| {
            e.accessible_role() == Some(AccessibleRole::Tab)
                && e.accessible_label().as_deref() == Some("屬性")
        })
        .find_first()
        .expect("找得到分頁");
    let p = t.absolute_position();
    (p.x, p.y)
}

fn resize(ui: &StudioWindow, w: f32, h: f32) {
    ui.window().set_size(slint::LogicalSize::new(w, h));
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(50));
}

#[test]
fn the_side_column_moves_below_the_timeline_only_in_portrait() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = StudioWindow::new().expect("主視窗");
    ui.global::<Kit>().set_touch(true);
    resize(&ui, 1200.0, 750.0);
    ui.show().expect("顯示");
    ui.invoke_fit_side(420.0);
    let (x, _) = tab(&ui);
    assert!(x > 1200.0 - 420.0 - 1.0, "橫放：在右邊（{x}）");

    resize(&ui, 750.0, 1200.0);
    let (x, y) = tab(&ui);
    assert!(
        (375.0..400.0).contains(&x),
        "直放：預覽在左半、分頁在右半（{x}）"
    );
    // 下面是右欄（預設 250）與狀態列 26
    assert!(y > 1200.0 - 26.0 - 250.0 - 1.0, "直放：在時間軸下面（{y}）");
    assert!((ui.get_pv_frame_w() - 375.0).abs() < 0.5);
    assert!((ui.get_pv_frame_h() - (250.0 - 28.0)).abs() < 0.5);
    // 預覽關掉：分頁佔滿整列
    ui.set_pv_shown(false);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(50));
    assert!(tab(&ui).0 < 40.0);
    ui.set_pv_shown(true);
    // 拖得再高也留得下歌詞表
    ui.set_side_h(4000.0);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(50));
    // （選單列由程式自己畫的組合，視窗裡少掉選單列那一條）
    let h = ui.get_pv_frame_h();
    let room = 1200.0 - 500.0 - 28.0;
    assert!((room - 60.0..=room).contains(&h), "{h}");
    ui.set_side_h(250.0);

    // 轉回橫放：回到右邊、寬度沒有被直放縮掉
    resize(&ui, 1200.0, 750.0);
    assert!((ui.get_side_w() - 420.0).abs() < 0.5, "{}", ui.get_side_w());
    assert!(tab(&ui).0 > 1200.0 - 420.0 - 1.0);

    // 滑鼠（電腦）：視窗窄也不搬
    ui.global::<Kit>().set_touch(false);
    resize(&ui, 960.0, 700.0);
    let (x, y) = tab(&ui);
    assert!(x >= 960.0 - 420.0 && y < 500.0, "電腦版不變（{x}, {y}）");
}

/// 視窗矮的時候，文字面板還看得到幾行可以編輯的文字：沒有自己拖過高的預覽先讓出來，分頁的內容再縮。
#[test]
fn a_short_window_still_shows_a_few_lines_of_text() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = StudioWindow::new().expect("主視窗");
    let at = |height: f32| {
        ui.window()
            .set_size(slint::LogicalSize::new(1100.0, height));
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(50));
        (
            ui.get_pv_frame_h(),
            ui.global::<StudioTextTab>().get_view_h(),
        )
    };
    at(900.0);
    ui.show().expect("顯示");
    assert!((at(640.0).0 - 210.0).abs() < 0.5, "文字面板關著：照舊");
    ui.set_tp_shown(true);
    let (preview, text) = at(900.0);
    assert!(
        (preview - 210.0).abs() < 0.5 && text > 60.0,
        "{preview} {text}"
    );
    for height in [760.0, 720.0, 640.0] {
        let (preview, text) = at(height);
        assert!(preview > 99.0, "{height}：預覽 {preview}");
        assert!(text >= 60.0, "{height}：文字只剩 {text}");
    }
    // 自己拖過的高照舊
    ui.set_pv_h(240.0);
    assert!((at(640.0).0 - 240.0).abs() < 0.5);
    ui.set_pv_h(0.0);
    ui.set_tp_shown(false);
    assert!((at(640.0).0 - 210.0).abs() < 0.5);
}
