//! 元件高度的自動檢查：設定畫面的按鈕、文字框、下拉、
//! 數字框、勾選框不能被撐高或壓扁（元件 32 px；之前元件曾被撐高）。
//!
//! 做法：用 Slint 自己的測試後端（不開真的視窗）打開桌面歌詞設定（非觸控尺寸、860×600），每一頁量畫面上這幾種元件的高度。
//! 寬或高是 0 的（收合、沒顯示的）不算。
// 用到 Windows 才編的模組（桌面歌詞設定、Studio；lib.rs 的說明）
#![cfg(windows)]

use i_slint_backend_testing::{AccessibleRole, ElementQuery};
use karastella_ui_slint::SettingsUi;
use slint::ComponentHandle;

#[test]
fn lyrics_settings_controls_are_28_to_36_px_high() {
    i_slint_backend_testing::init_no_event_loop();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("target")
        .join("tmp")
        .join("component-heights");
    #[allow(clippy::disallowed_methods)]
    {
        std::fs::create_dir_all(&dir).expect("測試用的設定資料夾");
        std::fs::write(dir.join("karastella.toml"), "").expect("寫得出設定檔");
    }
    let ui = SettingsUi::open(dir).expect("開得了設定畫面");
    ui.window()
        .window()
        .set_size(slint::LogicalSize::new(860.0, 600.0));
    let roles = [
        AccessibleRole::Button,
        AccessibleRole::TextInput,
        AccessibleRole::Combobox,
        AccessibleRole::Spinbox,
        AccessibleRole::Checkbox,
    ];
    let mut problems: Vec<String> = Vec::new();
    let mut measured = 0usize;
    for page in 0..ui.page_count() {
        ui.show_page(i32::try_from(page).unwrap_or(0));
        ui.expand_fonts();
        let all = ElementQuery::from_root(ui.window())
            .match_descendants()
            .find_all();
        for e in all {
            let Some(role) = e.accessible_role() else {
                continue;
            };
            if !roles.contains(&role) {
                continue;
            }
            let s = e.size();
            if s.width <= 0.0 || s.height <= 0.0 {
                continue;
            }
            measured += 1;
            if !(28.0..=36.0).contains(&s.height) {
                let label = e
                    .accessible_label()
                    .map(|l| l.to_string())
                    .unwrap_or_default();
                problems.push(format!(
                    "第 {} 頁 {role:?}「{label}」高 {:.0} px",
                    page + 1,
                    s.height
                ));
            }
        }
    }
    problems.sort();
    problems.dedup();
    assert!(
        measured > 50,
        "量到的元件太少（{measured}），測試可能沒走到畫面"
    );
    assert!(
        problems.is_empty(),
        "元件高度不在 28～36 px：\n{}",
        problems.join("\n")
    );
}
