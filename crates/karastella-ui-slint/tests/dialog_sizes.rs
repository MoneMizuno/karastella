//! 每個對話框在電腦上打開時的大小：要看得到東西、要放得下內容（視窗照 `layout_info` 的建議值開，後端照最小值不讓它更小）。
//! 直接操作元件的測試量不出這件事：沒有自己寫高度的對話框打開只剩一條細縫時，它們照樣會過。
//! 用測試後端，不開視窗。
#![cfg(all(windows, kt_studio))]

use i_slint_backend_testing::{ElementHandle, ElementRoot};
use i_slint_core::input::TouchPhase;
use i_slint_core::lengths::{LogicalEdges, LogicalPoint};
use i_slint_core::platform::InternalEvent;
use slint::ComponentHandle;
use slint::platform::{PointerEventButton, WindowEvent};
use slint::private_unstable_api::re_exports::{
    ItemTreeRc, ItemTreeVTable, Orientation, VRc, WindowInner,
};

/// 打開時的（寬, 高）與內容最少要的（寬, 高）。高度照那個寬量：會換行的字，高和寬有關（後端也是這樣量）。
fn sizes(tree: &ItemTreeRc, win: &slint::Window) -> ((f32, f32), (f32, f32)) {
    let of = |o| VRc::borrow_pin(tree).as_ref().layout_info(o);
    let h = of(Orientation::Horizontal);
    let w = h.preferred_bounded();
    win.set_size(slint::LogicalSize::new(w, 100.0));
    let v = of(Orientation::Vertical);
    ((w, v.preferred_bounded()), (h.min, v.min))
}

/// 按鈕的（上緣, 下緣, 右緣）。
type Buttons = Vec<(f32, f32, f32)>;

fn buttons<C: ElementRoot>(d: &C) -> Buttons {
    ElementHandle::find_by_element_type_name(d, "KButton")
        .map(|e| (e.absolute_position(), e.size()))
        .filter(|(_, s)| s.width > 0.0 && s.height > 0.0)
        .map(|(at, s)| (at.y, at.y + s.height, at.x + s.width))
        .collect()
}

/// 右邊的捲軸：左緣往右 12、上端往下 20 的那一點。
fn grip<C: ElementRoot>(d: &C) -> Option<(f32, f32)> {
    ElementHandle::find_by_element_type_name(d, "KGrip")
        .next()
        .map(|e| {
            let at = e.absolute_position();
            (at.x + 12.0, at.y + 20.0)
        })
}

/// 手機橫放時的狀態列、手勢列、瀏海。
const BARS: (f32, f32, f32) = (24.0, 24.0, 41.0);

fn settle() {
    for _ in 0..3 {
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(50));
    }
}

/// 和手機上一樣疊在主畫面上（`window_stack::show` 的單一視窗）。`size`：扣掉系統列之前的畫面。
macro_rules! stack {
    ($d:expr, $size:expr) => {{
        let d = &$d;
        d.global::<karastella_ui_slint::Kit>().set_touch(true);
        let k = d.global::<karastella_ui_slint::KStack>();
        k.set_single(true);
        k.set_stacked(true);
        k.set_width(600.0);
        k.set_height(400.0);
        d.show().expect("顯示");
        d.window()
            .set_size(slint::LogicalSize::new($size.0, $size.1));
        let (top, bottom, left) = BARS;
        WindowInner::from_pub(d.window())
            .set_window_item_safe_area(LogicalEdges::new(top, bottom, left, 0.0));
        settle();
    }};
}

/// 一根手指在 (x, y) 按下、往上滑 `up`、放開。
fn swipe(w: &slint::Window, at: (f32, f32), up: f32) {
    drag(w, at, up, 0);
}

/// 同 [`swipe`]，按下之後先停 `hold` 毫秒。
fn drag(w: &slint::Window, (x, y): (f32, f32), up: f32, hold: u64) {
    let touch = |y: f32, phase| {
        w.dispatch_event(WindowEvent::internal(InternalEvent::Touch {
            id: 0,
            position: LogicalPoint::new(x, y),
            phase,
            event_time: None,
            history: Default::default(),
        }));
        i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
    };
    touch(y, TouchPhase::Started);
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(hold));
    for n in 1..=10_u8 {
        touch(y - up * f32::from(n) / 10.0, TouchPhase::Moved);
    }
    touch(y - up, TouchPhase::Ended);
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_secs(2));
}

/// 橫放的手機扣掉系統列之後的（寬, 高）。
const PHONES: [(f32, f32); 2] = [(812.0, 375.0), (890.0, 393.0)];

macro_rules! dialogs {
    ($($t:ident),* $(,)?) => {
        const NAMES: &[&str] = &[$(stringify!($t)),*];
        fn all() -> Vec<(&'static str, (f32, f32), (f32, f32))> {
            vec![$({
                let d = karastella_ui_slint::$t::new().expect(stringify!($t));
                let rc: VRc<ItemTreeVTable, _> = d.clone_strong().into();
                let (open, least) = sizes(&VRc::into_dyn(rc), d.window());
                (stringify!($t), open, least)
            }),*]
        }
        /// 疊在橫放的手機上：每個對話框照 `check` 看一次。
        fn on_phone(size: (f32, f32), check: &mut dyn FnMut(&'static str, &slint::Window, &dyn Fn() -> Buttons, &dyn Fn() -> Option<(f32, f32)>)) {
            $({
                let d = karastella_ui_slint::$t::new().expect(stringify!($t));
                stack!(d, size);
                check(stringify!($t), d.window(), &|| buttons(&d), &|| grip(&d));
            })*
        }
    };
}

dialogs!(
    ChooseLyrics,
    ControlPanel,
    FontLibraryDialog,
    Notice,
    SettingsWindow,
    StudioAboutWindow,
    StudioAlignDialog,
    StudioAutofillIntro,
    StudioBackupDialog,
    StudioBatchDialog,
    StudioCalibrationDialog,
    StudioCrossReadingDialog,
    StudioExportDialog,
    StudioFindDialog,
    StudioGotoDialog,
    StudioHelpWindow,
    StudioImpactDialog,
    StudioKanaLineDialog,
    StudioLicensesWindow,
    StudioLinksDialog,
    StudioMessage,
    StudioMetaDialog,
    StudioNameDialog,
    StudioOffsetDialog,
    StudioOptionsDialog,
    StudioPairDialog,
    StudioPasteNoMatch,
    StudioPasteTimesDialog,
    StudioPluginsDialog,
    StudioProfilesDialog,
    StudioReadingPairDialog,
    StudioReadingTableDialog,
    StudioRecogDialog,
    StudioRecoveryDialog,
    StudioReopenDialog,
    StudioRolesDialog,
    StudioRubyDialog,
    StudioShortcutsDialog,
    StudioSingerEditDialog,
    StudioSingersDialog,
    StudioSourceAsk,
    StudioSpeedDialog,
    StudioSplitDialog,
    StudioStartCard,
    StudioTextPanel,
    StudioTrackDeleteDialog,
    StudioTrackDialog,
    StudioTransformDialog,
    StudioValidationPanel,
    StudioWorkspaceManage,
);

/// `ui/` 裡繼承 `KDialog` 的元件都在上面的清單裡：新的對話框忘了列，就不會有人量它。
#[test]
#[allow(clippy::disallowed_methods)] // 測試讀自己的原始檔
fn every_dialog_is_listed() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/ui");
    let mut found = Vec::new();
    for f in std::fs::read_dir(dir).expect("ui 資料夾") {
        let p = f.expect("讀得到").path();
        if p.extension().is_none_or(|e| e != "slint") {
            continue;
        }
        let text = std::fs::read_to_string(&p).expect("讀得到");
        for l in text.lines() {
            if let Some(name) = l
                .strip_prefix("export component ")
                .and_then(|r| r.strip_suffix(" inherits KDialog {"))
            {
                found.push(name.to_string());
            }
        }
    }
    found.sort();
    assert!(found.len() > 40, "{found:?}");
    let missing: Vec<&String> = found
        .iter()
        .filter(|n| !NAMES.contains(&n.as_str()))
        .collect();
    assert!(missing.is_empty(), "沒有量到的對話框：{missing:?}");
}

#[test]
fn every_dialog_opens_large_enough_for_its_content() {
    i_slint_backend_testing::init_no_event_loop();
    let mut bad = Vec::new();
    for (name, (w, h), (nw, nh)) in all() {
        println!("{name}：打開 {w:.0}×{h:.0}，內容至少 {nw:.0}×{nh:.0}");
        if w < 200.0 || h < 60.0 || w + 0.5 < nw || h + 0.5 < nh {
            bad.push(format!(
                "{name}：打開 {w:.0}×{h:.0}，內容至少 {nw:.0}×{nh:.0}"
            ));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// 橫放的手機放不下的對話框：手指往上滑，最底下的按鈕就在畫面裡；放得下的，一開始就在。
#[test]
fn the_buttons_can_be_reached_on_a_phone() {
    i_slint_backend_testing::init_no_event_loop();
    let mut bad = Vec::new();
    for (w, h) in PHONES {
        on_phone((w, h), &mut |name, win, buttons, grip| {
            let end = h - BARS.1;
            let lowest = |b: &Buttons| b.iter().map(|x| x.1).fold(0.0, f32::max);
            let first = lowest(&buttons());
            for _ in 0..4 {
                swipe(win, (BARS.2 + 6.0, h * 0.8), h * 0.6);
            }
            // 裡面有清單的：拖右邊的捲軸
            if let Some(at) = grip() {
                swipe(win, (at.0, at.1), -h);
                // 捲軸接手指的那一條在按鈕的右邊，不壓到（容許在外面一點點的誤差）
                let right = buttons().iter().map(|x| x.2).fold(0.0, f32::max);
                if right > at.0 - 11.0 && at.0 + 20.0 < w {
                    bad.push(format!("{name} {w}×{h}：捲軸在 {}，按鈕到 {right}", at.0));
                }
            }
            let then = lowest(&buttons());
            let right = buttons().iter().map(|x| x.2).fold(0.0, f32::max);
            println!(
                "{name} {w}×{h}：最底下的按鈕 {first:.0} → {then:.0}（畫面到 {end:.0}），最右 {right:.0}"
            );
            // 0＝看不到按鈕：這兩個沒有填內容時本來就沒有，其他的是到不了
            let none = ["StudioBackupDialog", "StudioMessage"].contains(&name);
            if then == 0.0 && !none {
                bad.push(format!("{name} {w}×{h}：到不了按鈕"));
            }
            if first.min(then) > end + 0.5 {
                bad.push(format!(
                    "{name} {w}×{h}：{first:.0} → {then:.0}，畫面到 {end:.0}"
                ));
            }
        });
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// 打點時自動補停留字元的說明：字照實際的。捲到底按得到「不再提醒」「確認」「開啟」，選項點第一下就有作用。
#[test]
fn the_autofill_notice_works_on_a_phone() {
    i_slint_backend_testing::init_no_event_loop();
    let d = karastella_ui_slint::StudioAutofillIntro::new().expect("說明");
    d.set_text(karastella_ui_slint::studio_autofill::texts());
    let done = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let log = done.clone();
    d.on_confirm(move || log.borrow_mut().push("確認"));
    let log = done.clone();
    d.on_enable(move || log.borrow_mut().push("開啟"));
    stack!(d, PHONES[0]);
    let w = d.window();
    let end = PHONES[0].1 - BARS.1;
    // 完全在畫面外的查不到
    let find = |text: &str| {
        ElementHandle::find_by_accessible_label(&d, text)
            .find(|e| e.size().width > 0.0)
            .map(|e| {
                let (at, size) = (e.absolute_position(), e.size());
                let x = at.x + size.width.min(24.0) / 2.0;
                slint::LogicalPosition::new(x, at.y + size.height / 2.0)
            })
    };
    let place = |text: &str| find(text).unwrap_or_else(|| panic!("找不到「{text}」"));
    let click = |text: &str| {
        let position = place(text);
        assert!(
            position.y < end,
            "「{text}」在 {}，畫面到 {end}",
            position.y
        );
        let button = PointerEventButton::Left;
        w.dispatch_event(WindowEvent::PointerPressed { position, button });
        w.dispatch_event(WindowEvent::PointerReleased { position, button });
        settle();
    };
    let shown = || find("開啟").is_some_and(|p| p.y < end);
    assert!(!shown(), "這個高度本來就放不下");
    // 從選項上面開始滑：只捲、不選
    let at = place("每蓋一次章即補上剛經過的那一段");
    swipe(w, (at.x, at.y), 200.0);
    assert_eq!(d.get_mode(), 0);
    assert!(shown(), "捲得動");
    click("離開打點模式時列出，勾選後套用");
    assert_eq!(d.get_mode(), 1);
    click("不再提醒");
    assert!(d.get_never());
    click("確認（先不開）");
    click("開啟");
    assert_eq!(*done.borrow(), ["確認", "開啟"]);
    // 放得下的平板：不捲
    w.set_size(slint::LogicalSize::new(1280.0, 800.0));
    settle();
    let y = place("開啟").y;
    swipe(w, (640.0, 500.0), 200.0);
    assert_eq!(place("開啟").y, y);
}

/// 裡面有自己會捲的東西的對話框要寫 `own-scroll: true`：不寫的話，放不下時外層會把直向的滑動攔走，清單捲不動。
#[test]
#[allow(clippy::disallowed_methods)] // 測試讀自己的原始檔
fn dialogs_with_lists_leave_the_swipe_to_them() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/ui");
    let (mut bad, mut marked) = (Vec::new(), 0);
    for f in std::fs::read_dir(dir).expect("ui 資料夾") {
        let p = f.expect("讀得到").path();
        if p.extension().is_none_or(|e| e != "slint") {
            continue;
        }
        let text = std::fs::read_to_string(&p).expect("讀得到");
        for part in text.split("\nexport component ").skip(1) {
            let Some((name, rest)) = part.split_once(" inherits KDialog {") else {
                continue;
            };
            if name.contains(char::is_whitespace) {
                continue;
            }
            let body: Vec<&str> = rest
                .split("\n}")
                .next()
                .unwrap_or_default()
                .lines()
                .map(|l| l.split("//").next().unwrap_or_default().trim())
                .collect();
            let scrolls = body.iter().any(|l| {
                l.split_once('{').is_some_and(|(l, _)| {
                    let kind = l.trim().rsplit([' ', ':', '=']).next().unwrap_or_default();
                    [
                        "ListView",
                        "StandardListView",
                        "ScrollView",
                        "Flickable",
                        "TextEdit",
                    ]
                    .contains(&kind)
                        || kind.ends_with("Pane")
                        || kind.ends_with("Body")
                })
            });
            let says = body.contains(&"own-scroll: true;");
            marked += usize::from(says);
            if scrolls != says {
                bad.push(name.to_string());
            }
        }
    }
    assert!(marked > 15, "{marked}");
    assert!(bad.is_empty(), "own-scroll 和內容不合：{bad:?}");
}

/// 有清單的對話框放不下時：在清單上滑捲的是清單，拖捲軸才捲整個對話框。
#[test]
fn a_list_scrolls_by_itself_in_a_tall_dialog() {
    i_slint_backend_testing::init_no_event_loop();
    let d = karastella_ui_slint::StudioImpactDialog::new().expect("影響預覽");
    d.set_rows(slint::ModelRc::new(slint::VecModel::from(vec![
        karastella_ui_slint::ImpactRow {
            line: "列".into(),
            ..Default::default()
        };
        60
    ])));
    stack!(d, (800.0, 380.0));
    // 內容會依資料變高變矮：找一個剛好放不下的高度
    let h = (18..=38)
        .rev()
        .map(|n| n as f32 * 10.0)
        .find(|h| {
            d.window().set_size(slint::LogicalSize::new(800.0, *h));
            settle();
            grip(&d).is_some()
        })
        .expect("再矮就放不下");
    println!("畫面高 {h}");
    let first = || {
        ElementHandle::find_by_accessible_label(&d, "列")
            .map(|e| e.absolute_position().y)
            .fold(f32::MAX, f32::min)
    };
    // 有捲軸＝比畫面高。這個高度比真的手機矮，清單至少還露出一列多
    let bar = grip(&d).expect("放不下，有捲軸");
    let list = ElementHandle::find_by_element_type_name(&d, "ListView")
        .find(|e| e.size().height > 0.0)
        .expect("清單");
    let (at, size) = (list.absolute_position(), list.size());
    println!("清單高 {:.0}", size.height);
    assert!(size.height >= 44.0, "清單高 {}", size.height);
    // 按下就滑，與按住一下再滑
    for hold in [0, 150] {
        let before = first();
        drag(
            d.window(),
            (at.x + 60.0, at.y + size.height * 0.8),
            size.height * 0.5,
            hold,
        );
        assert_eq!(list.absolute_position().y, at.y, "{hold}：對話框沒有跟著捲");
        assert!(first() != before, "{hold}：清單捲了");
    }
    swipe(d.window(), bar, -h);
    assert!(
        list.absolute_position().y < at.y - 5.0,
        "拖捲軸捲整個對話框"
    );
    swipe(d.window(), (bar.0, h - 60.0), h);
    assert_eq!(list.absolute_position().y, at.y, "拖得回來");
}
