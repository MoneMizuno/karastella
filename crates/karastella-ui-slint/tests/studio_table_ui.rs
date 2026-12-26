//! Studio Rust 版的歌詞表：開一個合成樣本、把列交給主視窗，畫面上看得到
//! 欄名、行號、行頭時間、單位與ルビ、沒有時間的列寫「—」。用 Slint 的測試後端（不開真的視窗）。
//! 平台一個行程只能設一次，所以整個檔只有一個 `#[test]`。

use i_slint_backend_testing::{ElementHandle, ElementRoot};
use karastella_ui_slint::{StudioTable, StudioWindow, studio_table};
use slint::ComponentHandle;

fn labels(ui: &StudioWindow) -> Vec<String> {
    ui.root_element()
        .query_descendants()
        .find_all()
        .iter()
        .filter_map(ElementHandle::accessible_label)
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// 字中間的空白照量好的字寬放（量字要用畫面那條執行緒的字型集合，所以在這裡測）
fn spaces_inside_a_word_are_placed_by_measured_width() {
    let at = |t: &str| studio_table::inner_spaces(t, "");
    assert!(at("abc").is_empty());
    // 字尾的另外畫
    assert!(at("abc \u{3000}").is_empty());
    let one = at("ab ab ");
    assert!(one.len() == 1 && (one[0] - 0.5).abs() < 0.01, "{one:?}");
    let many = at("a b\u{3000}c\td");
    assert_eq!(many.len(), 3);
    assert!(many.windows(2).all(|w| w[0] < w[1]), "{many:?}");
    assert!(many.iter().all(|x| (0.0..1.0).contains(x)), "{many:?}");
}

#[test]
fn table_shows_the_opened_lyrics() {
    i_slint_backend_testing::init_no_event_loop();
    spaces_inside_a_word_are_placed_by_measured_width();
    let ui = StudioWindow::new().unwrap();
    karastella_ui_slint::use_for_tr_studio(&ui);
    ui.window().set_size(slint::LogicalSize::new(1000.0, 600.0));
    ui.show().unwrap();
    let h = studio_table::headers();
    ui.global::<StudioTable>()
        .set_headers(slint::ModelRc::new(slint::VecModel::from(
            h.iter()
                .map(|s| slint::SharedString::from(s.as_str()))
                .collect::<Vec<_>>(),
        )));
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/formats/a2/016-ruby.lrc");
    // 還沒有歌詞：預覽寫明；有了之後那句要不見，不能疊在歌詞上
    let empty = "（沒有歌詞）";
    assert!(labels(&ui).iter().any(|l| l == empty));
    let s = studio_table::open(&p, None, None).expect("開得起來");
    ui.global::<StudioTable>().set_rows(studio_table::rows(&s));
    let got = labels(&ui);
    assert!(!got.iter().any(|l| l == empty), "{got:?}");
    for want in [
        "#",
        "行頭",
        "演唱者",
        "單位",
        "1",
        "00:01.000",
        "漢",
        "字",
        "かんじ",
        "00:05.000",
    ] {
        assert!(
            got.iter().any(|l| l == want),
            "畫面上要有「{want}」：{got:?}"
        );
    }
    // 點一列：回報列號；點過後表有焦點，按鍵交給 Rust 判斷（StudioTable.key）
    let clicked = std::rc::Rc::new(std::cell::Cell::new(-1));
    let keys = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
    let c2 = clicked.clone();
    ui.global::<StudioTable>()
        .on_row_clicked(move |i| c2.set(i));
    let k2 = keys.clone();
    ui.global::<StudioTable>()
        .on_key(move |t, _shift, _ctrl, _alt, _repeat| {
            k2.borrow_mut().push(t.to_string());
            true
        });
    ui.root_element()
        .query_descendants()
        .match_predicate(|e| e.accessible_label().is_some_and(|l| l == "00:05.000"))
        .find_first()
        .expect("第 4 列的行頭")
        .mock_single_click(slint::platform::PointerEventButton::Left);
    assert_eq!(clicked.get(), 3);
    use slint::platform::{Key, WindowEvent};
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::DownArrow.into(),
    });
    let down: slint::SharedString = Key::DownArrow.into();
    assert_eq!(
        *keys.borrow(),
        [down.to_string()],
        "點過之後表有焦點，下鍵要交給 Rust"
    );
    // 第三行「日曜日」沒有逐字時間：單位是淡色（看不到顏色，只確認字在）；沒有演唱者寫「—」
    assert!(got.iter().any(|l| l == "日曜日"), "{got:?}");
    assert!(got.iter().any(|l| l == "—"), "{got:?}");
    every_surface_shortcut_arrives(&ui);
    window_shortcuts_arrive_when_nothing_else_wants_them(&ui);
    dragging_reports_the_cells_under_the_pointer(&ui);
}

/// 一組鍵（Qt 的可攜寫法）按下去要送的鍵：（先按住的修飾鍵, 字）。多媒體鍵、數字鍵盤的 Enter 是 None。
fn strokes(keys: &str) -> Option<(Vec<slint::platform::Key>, slint::SharedString)> {
    use slint::platform::Key;
    let mut parts: Vec<&str> = keys.split('+').collect();
    let last = parts.pop()?;
    let mut held = Vec::new();
    for m in &parts {
        held.push(match *m {
            "Ctrl" => Key::Control,
            "Shift" => Key::Shift,
            "Alt" => Key::Alt,
            _ => return None,
        });
    }
    let shift = parts.contains(&"Shift");
    // 測試用的事件只有字、沒有「不按修飾鍵時的字」：Ctrl＋Alt＋標點會被當成 AltGr 打出來的字（真的視窗分得出來，
    // 由操作測試按真的鍵驗）
    if parts.contains(&"Ctrl")
        && parts.contains(&"Alt")
        && last.chars().count() == 1
        && !last.chars().all(|c| c.is_ascii_alphanumeric())
    {
        return None;
    }
    let text: slint::SharedString = match last {
        "Return" => Key::Return.into(),
        "Backspace" => Key::Backspace.into(),
        "Space" => " ".into(),
        "Del" => Key::Delete.into(),
        "Ins" => Key::Insert.into(),
        "Home" => Key::Home.into(),
        "End" => Key::End.into(),
        "PgUp" => Key::PageUp.into(),
        "PgDown" => Key::PageDown.into(),
        "Left" => Key::LeftArrow.into(),
        "Right" => Key::RightArrow.into(),
        "Up" => Key::UpArrow.into(),
        "Down" => Key::DownArrow.into(),
        "F2" => Key::F2.into(),
        k if k.chars().count() == 1 => {
            let up = [("[", "{"), ("]", "}"), (",", "<"), (".", ">"), ("\\", "|")];
            match up.iter().find(|x| x.0 == k) {
                Some((_, u)) if shift => (*u).into(),
                _ if shift => k.to_uppercase().into(),
                _ => k.to_lowercase().into(),
            }
        }
        _ => return None,
    };
    Some((held, text))
}

/// 指令面的每一組快捷鍵照鍵盤事件送：歌詞表收得到、修飾鍵沒有漏，查出來就是那個指令。
/// 右鍵選單的 Shift+F10 與選單列的助記符不在這張表裡。
#[cfg(all(windows, kt_studio))]
fn every_surface_shortcut_arrives(ui: &StudioWindow) {
    use karastella_ui_slint::studio_menus::{SHORTCUTS, Scope};
    use karastella_ui_slint::studio_shortcuts as sc;
    use slint::platform::WindowEvent;
    let assign = sc::all_ids()
        .into_iter()
        .map(|id| (id.to_string(), sc::default_keys(id)))
        .collect();
    let table = sc::SurfaceKeys::new(&assign, &sc::default_taps());
    let hit = std::rc::Rc::new(std::cell::RefCell::new(None::<&'static str>));
    let h2 = hit.clone();
    ui.global::<StudioTable>()
        .on_key(move |t, shift, ctrl, alt, _repeat| {
            if let Some(id) = table.lookup(&t, shift, ctrl, alt) {
                *h2.borrow_mut() = Some(id);
            }
            true
        });
    ui.invoke_focus_table();
    let w = ui.window();
    let mut n = 0;
    for (id, scope, keys) in SHORTCUTS {
        if *scope != Scope::Surface {
            continue;
        }
        for k in *keys {
            let Some((held, text)) = strokes(k) else {
                continue;
            };
            *hit.borrow_mut() = None;
            for m in &held {
                w.dispatch_event(WindowEvent::KeyPressed { text: (*m).into() });
            }
            w.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            w.dispatch_event(WindowEvent::KeyReleased { text });
            for m in held.iter().rev() {
                w.dispatch_event(WindowEvent::KeyReleased { text: (*m).into() });
            }
            assert_eq!(*hit.borrow(), Some(*id), "按「{k}」");
            n += 1;
        }
    }
    assert!(n > 70, "只按了 {n} 組");
}

#[cfg(not(all(windows, kt_studio)))]
fn every_surface_shortcut_arrives(_ui: &StudioWindow) {}

/// 選單列攔不到的快捷鍵（第二組按鍵）：歌詞表沒有用的才到主視窗；歌詞表用掉的不會到。
fn window_shortcuts_arrive_when_nothing_else_wants_them(ui: &StudioWindow) {
    use karastella_ui_slint::StudioCommands;
    use slint::platform::{Key, WindowEvent};
    let got = std::rc::Rc::new(std::cell::RefCell::new(
        Vec::<(String, bool, bool, bool)>::new(),
    ));
    let g2 = got.clone();
    ui.global::<StudioCommands>()
        .on_other_key(move |t, shift, ctrl, alt, _repeat| {
            g2.borrow_mut().push((t.to_string(), shift, ctrl, alt));
            true
        });
    ui.global::<StudioTable>().on_key(|t, _, _, _, _| t == "d");
    ui.invoke_focus_table();
    let w = ui.window();
    let press = |held: Key, text: &str| {
        w.dispatch_event(WindowEvent::KeyPressed { text: held.into() });
        got.borrow_mut().clear();
        w.dispatch_event(WindowEvent::KeyPressed { text: text.into() });
        w.dispatch_event(WindowEvent::KeyReleased { text: text.into() });
        w.dispatch_event(WindowEvent::KeyReleased { text: held.into() });
        got.borrow().clone()
    };
    assert_eq!(
        press(Key::Control, "w"),
        [("w".to_string(), false, true, false)],
        "Ctrl+W"
    );
    let enter: slint::SharedString = Key::Return.into();
    assert_eq!(
        press(Key::Alt, &enter),
        [(enter.to_string(), false, false, true)],
        "Alt+Enter"
    );
    assert!(press(Key::Control, "d").is_empty(), "歌詞表用掉的不到這裡");
}

/// 按住一個單位往旁邊、往下拖：拖到哪一格就報哪一格（超過 5 px 才算拖曳）；放開之後不再報。
fn dragging_reports_the_cells_under_the_pointer(ui: &StudioWindow) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let over = std::rc::Rc::new(std::cell::RefCell::new(Vec::<(i32, i32)>::new()));
    let o2 = over.clone();
    ui.global::<StudioTable>()
        .on_drag_over(move |r, k| o2.borrow_mut().push((r, k)));
    let find = |text: &str| {
        let want = text.to_string();
        let e = ui
            .root_element()
            .query_descendants()
            .match_predicate(move |e| e.accessible_label().is_some_and(|l| l == want.as_str()))
            .find_first()
            .unwrap_or_else(|| panic!("畫面上找不到「{text}」"));
        let (p, s) = (e.absolute_position(), e.size());
        slint::LogicalPosition::new(p.x + s.width / 2.0, p.y + s.height / 2.0)
    };
    let (from, next, below) = (find("漢"), find("字"), find("日曜日"));
    let w = ui.window();
    let mv = |position| w.dispatch_event(WindowEvent::PointerMoved { position });
    let button = PointerEventButton::Left;
    mv(from);
    w.dispatch_event(WindowEvent::PointerPressed {
        position: from,
        button,
    });
    mv(slint::LogicalPosition::new(from.x + 3.0, from.y));
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
    assert!(over.borrow().is_empty(), "只動 3 px 不算拖曳");
    mv(next);
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
    assert_eq!(
        over.borrow().last(),
        Some(&(0, 1)),
        "拖到第一行的第二個單位"
    );
    mv(below);
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
    assert_eq!(over.borrow().last(), Some(&(2, 0)), "拖到第三行");
    w.dispatch_event(WindowEvent::PointerReleased {
        position: below,
        button,
    });
    let n = over.borrow().len();
    assert!(!ui.global::<StudioTable>().get_dragging(), "放開就結束");
    mv(next);
    i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(20));
    assert_eq!(over.borrow().len(), n, "放開之後不再選");
}
