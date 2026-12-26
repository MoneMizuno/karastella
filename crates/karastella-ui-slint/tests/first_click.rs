//! 點第一下就有作用：收鍵盤的 FocusScope 疊在可以點的東西上面時，預設會把拿焦點的那一下吃掉（要點第二下才選到）。

#![cfg(feature = "studio")]

use std::cell::Cell;
use std::rc::Rc;

use i_slint_backend_testing::{ElementQuery, ElementRoot};
use karastella_ui_slint::{
    AlignTableRow, FontLibRow, FontLibraryDialog, PluginRow, StudioAlignDialog,
    StudioPluginsDialog, StudioTransformDialog,
};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

fn show<C: ComponentHandle>(c: &C) {
    c.show().expect("顯示");
    c.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    slint::platform::update_timers_and_animations();
}

/// 在畫面上寫著 `text` 的地方按一下。
fn click<C: ComponentHandle + ElementRoot>(c: &C, text: &str, button: PointerEventButton) {
    let e = ElementQuery::from_root(c)
        .find_all()
        .into_iter()
        .find(|e| e.accessible_label().as_deref() == Some(text) && e.size().width > 0.0)
        .unwrap_or_else(|| panic!("找不到「{text}」"));
    let (p, s) = (e.absolute_position(), e.size());
    let position = slint::LogicalPosition::new(p.x + s.width.min(20.0) / 2.0, p.y + s.height / 2.0);
    let w = c.window();
    w.dispatch_event(WindowEvent::PointerPressed { position, button });
    slint::platform::update_timers_and_animations();
    w.dispatch_event(WindowEvent::PointerReleased { position, button });
    slint::platform::update_timers_and_animations();
}

fn strings(v: &[&str]) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        v.iter().map(|s| SharedString::from(*s)).collect::<Vec<_>>(),
    ))
}

#[test]
fn a_radio_button_is_chosen_by_the_first_click() {
    i_slint_backend_testing::init_no_event_loop();
    let left = PointerEventButton::Left;
    let d = StudioTransformDialog::new().expect("整段平移");
    d.set_scopes(strings(&["選取", "本行", "全曲"]));
    show(&d);
    // 焦點在數字欄時；接著每換一顆也只點一下
    for (text, index) in [("全曲", 2), ("本行", 1), ("選取", 0)] {
        click(&d, text, left);
        assert_eq!(d.get_scope_index(), index, "{text}");
    }
}

#[test]
fn a_list_row_is_chosen_by_the_first_click() {
    i_slint_backend_testing::init_no_event_loop();
    for button in [PointerEventButton::Left, PointerEventButton::Right] {
        // 每一種都用新開的對話框：焦點在別處
        let plugins = || {
            let d = StudioPluginsDialog::new().expect("擴充外掛");
            let row = |n: &str| PluginRow {
                name: n.into(),
                ..PluginRow::default()
            };
            d.set_rows(ModelRc::new(VecModel::from(vec![row("甲"), row("乙")])));
            d.set_paths(strings(&["丙", "丁"]));
            d
        };
        let got = Rc::new(Cell::new((-1, -1)));

        let d = plugins();
        let g = got.clone();
        d.on_pick(move |i| g.set((0, i)));
        show(&d);
        click(&d, "乙", button);
        assert_eq!(got.replace((-1, -1)), (0, 1), "外掛 {button:?}");

        let d = plugins();
        let g = got.clone();
        d.on_pick_path(move |i| g.set((0, i)));
        show(&d);
        click(&d, "丁", button);
        assert_eq!(got.replace((-1, -1)), (0, 1), "搜尋路徑 {button:?}");

        let d = FontLibraryDialog::new().expect("字型管理庫");
        let row = |n: &str| FontLibRow {
            family: n.into(),
            ..FontLibRow::default()
        };
        d.set_rows(ModelRc::new(VecModel::from(vec![row("戊"), row("己")])));
        let g = got.clone();
        d.on_pick(move |i| g.set((0, i)));
        show(&d);
        click(&d, "己", button);
        assert_eq!(got.replace((-1, -1)), (0, 1), "字型 {button:?}");

        let d = FontLibraryDialog::new().expect("字型管理庫");
        d.set_tab(1);
        d.set_dirs(strings(&["庚", "辛"]));
        show(&d);
        click(&d, "辛", button);
        assert_eq!(d.get_dir_current(), 1, "額外資料夾 {button:?}");

        let d = StudioAlignDialog::new().expect("同曲多版本對齊");
        d.set_headers(strings(&["甲版", "乙版", "採用"]));
        let row = |n: &str| AlignTableRow {
            field: n.into(),
            cells: strings(&[&format!("{n}一"), &format!("{n}二")]),
            missing: ModelRc::new(VecModel::from(vec![false, false])),
            ..AlignTableRow::default()
        };
        d.set_table(ModelRc::new(VecModel::from(vec![row("子"), row("丑")])));
        let g = got.clone();
        d.on_cell_clicked(move |r, c| g.set((r, c)));
        show(&d);
        click(&d, "丑二", button);
        assert_eq!(got.replace((-1, -1)), (1, 1), "對照表 {button:?}");
    }
}
