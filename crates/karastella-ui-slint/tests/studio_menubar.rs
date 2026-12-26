//! Studio Rust 版的選單列：照指令表產生、只放登記為做好的指令。
//! 用 Slint 的測試後端（不開真的視窗；沒有系統原生選單，選單列由 Slint 自己畫，所以元素樹裡看得到選單列的項目）。
//! 平台一個行程只能設一次，所以整個檔只有一個 `#[test]`。
// 用到 Windows 才編的模組（桌面歌詞設定、Studio；lib.rs 的說明）
#![cfg(windows)]

use std::cell::RefCell;
use std::rc::Rc;

use i_slint_backend_testing::{ElementHandle, ElementRoot};
use karastella_ui_slint::StudioWindow;
use karastella_ui_slint::studio_menus::{Block, Commands, MENUBAR, Node, STUDIO_IDS};
use slint::ComponentHandle;
use slint::platform::PointerEventButton;

/// 元素樹裡所有的無障礙標籤（選單列上的選單）。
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

/// 從選單列到這個指令的每一層文字（例：「播放(&P)」「速度(&S)」「1.5×(&5)」）。
fn path_of(id: &str) -> Vec<&'static str> {
    fn walk(nodes: &'static [Node], id: &str, acc: &mut Vec<&'static str>) -> bool {
        for n in nodes {
            match n {
                Node::Item(i, t) if *i == id => {
                    acc.push(t);
                    return true;
                }
                Node::Menu(m) => {
                    acc.push(m.text);
                    if walk(m.children, id, acc) {
                        return true;
                    }
                    acc.pop();
                }
                _ => {}
            }
        }
        false
    }
    let mut v = Vec::new();
    assert!(walk(MENUBAR, id, &mut v), "{id} 不在選單列");
    v
}

fn has(ui: &StudioWindow, text: &str) -> bool {
    labels(ui).iter().any(|l| l.contains(text))
}

#[test]
fn menubar_follows_registered_commands() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = StudioWindow::new().unwrap();
    let got = Rc::new(RefCell::new(Vec::<&'static str>::new()));
    let g = got.clone();
    let cmds = Commands::attach(&ui, move |id| g.borrow_mut().push(id));
    ui.window().set_size(slint::LogicalSize::new(900.0, 600.0));
    ui.show().unwrap();

    // 走訪順序：第 0 個是「檔案」選單本身
    assert_eq!(STUDIO_IDS[0], "menu.file");
    assert!(STUDIO_IDS.contains(&"file.quit") && STUDIO_IDS.contains(&"help.about"));

    // ① 什麼都還沒登記：選單列上沒有選單
    assert!(
        !has(&ui, "檔案"),
        "沒有做好的指令時不該有選單：{:?}",
        labels(&ui)
    );

    // ② 登記「結束」：「檔案」出現、其他選單沒有
    assert!(cmds.show("file.quit", true));
    assert!(
        has(&ui, "檔案"),
        "登記了 file.quit 應該有「檔案」：{:?}",
        labels(&ui)
    );
    assert!(!has(&ui, "說明"));
    // ③ 再登記「關於」：「說明」也出現；不在指令表的 ID 回 false
    assert!(cmds.show("help.about", true));
    assert!(has(&ui, "說明"));
    assert!(!cmds.show("沒有這個", true));
    // ④ 取消登記：跟著消失
    assert!(cmds.show("help.about", false));
    assert!(!has(&ui, "說明"));

    // ⑤ 點「檔案」打開子選單、點「結束」：照 ID 回報（測試後端的選單列是 Slint 自己畫的，子選單也在元素樹裡；
    //    標籤是原文含助記符）
    let find = |text: &'static str| {
        ui.root_element()
            .query_descendants()
            .match_predicate(move |e| e.accessible_label().is_some_and(|l| l == text))
            .find_first()
    };
    find("檔案(&F)")
        .expect("找得到「檔案」")
        .mock_single_click(PointerEventButton::Left);
    // 選單的項目（文字有助記符的；畫面上另有歌詞表的欄名等）
    let menu_labels: Vec<String> = labels(&ui)
        .into_iter()
        .filter(|l| l.contains("(&"))
        .collect();
    assert_eq!(menu_labels, ["檔案(&F)", "結束(&X)"]);
    find("結束(&X)")
        .expect("子選單有「結束」")
        .mock_single_click(PointerEventButton::Left);
    assert_eq!(*got.borrow(), ["file.quit"]);

    // 「關於」寫產品的名稱，不是佔位
    assert!(cmds.show("help.about", true));
    find("說明(&H)")
        .expect("找得到「說明」")
        .mock_single_click(PointerEventButton::Left);
    let about: Vec<String> = labels(&ui)
        .into_iter()
        .filter(|l| l.contains("(&A)"))
        .collect();
    assert_eq!(
        about,
        [format!(
            "關於 {}(&A)",
            karastella_core::brand::english(karastella_core::brand::App::Studio)
        )]
    );
    find("說明(&H)")
        .expect("找得到「說明」")
        .mock_single_click(PointerEventButton::Left);
    assert!(cmds.show("help.about", false));

    // ⑥ 不能按的：點了不回報；只有鍵盤用的指令（延伸選取）不在選單裡，不算停用
    assert!(cmds.enable("file.quit", false));
    assert!(!cmds.is_enabled("file.quit") && cmds.is_enabled("tag.extend.right"));

    // 整批停用（原始碼模式、打點中、多段）和各指令自己的條件分開記：原因重疊、期間自己的條件變了，結束後都回到對的狀態
    let undo = |id: &str| id == "edit.undo" || id == "edit.cut";
    assert!(cmds.enable("edit.undo", true));
    cmds.block(Block::Source, true, undo);
    assert!(!cmds.is_enabled("edit.undo") && !cmds.is_enabled("edit.cut"));
    assert_eq!(cmds.blocked_by("edit.cut"), Some(Block::Source));
    assert!(cmds.is_enabled("edit.copy") && cmds.blocked_by("edit.copy").is_none());
    cmds.block(Block::Segments, true, |id| id == "edit.cut");
    cmds.enable("edit.undo", true);
    assert!(!cmds.is_enabled("edit.undo"), "期間自己的條件成立也不能按");
    cmds.enable("edit.undo", false);
    cmds.block(Block::Source, false, undo);
    assert!(!cmds.is_enabled("edit.undo"), "結束後照自己最新的條件");
    assert!(!cmds.is_enabled("edit.cut"), "另一個原因還在");
    assert_eq!(cmds.blocked_by("edit.cut"), Some(Block::Segments));
    cmds.block(Block::Segments, false, |id| id == "edit.cut");
    cmds.enable("edit.undo", true);
    assert!(cmds.is_enabled("edit.undo") && cmds.is_enabled("edit.cut"));
    find("檔案(&F)")
        .expect("找得到「檔案」")
        .mock_single_click(PointerEventButton::Left);
    if let Some(q) = find("結束(&X)") {
        q.mock_single_click(PointerEventButton::Left);
    }
    assert_eq!(*got.borrow(), ["file.quit"], "不能按的不該回報");

    // ⑦ 快捷鍵（全域範圍的預設照 Qt 版；選單列在所有元件之前攔下）
    let chord = |mods: &[slint::platform::Key], key: &str| {
        use slint::platform::WindowEvent;
        let w = ui.window();
        for m in mods {
            w.dispatch_event(WindowEvent::KeyPressed { text: (*m).into() });
        }
        w.dispatch_event(WindowEvent::KeyPressed { text: key.into() });
        w.dispatch_event(WindowEvent::KeyReleased { text: key.into() });
        for m in mods.iter().rev() {
            w.dispatch_event(WindowEvent::KeyReleased { text: (*m).into() });
        }
    };
    use slint::platform::Key::{Control, Shift};
    got.borrow_mut().clear();
    chord(&[Control], "s");
    assert!(got.borrow().is_empty(), "還沒登記的指令，快捷鍵不該作用");
    assert!(cmds.show("file.save", true));
    chord(&[Control], "s");
    assert_eq!(*got.borrow(), ["file.save"]);
    // 有修飾鍵的差別：Ctrl＋Shift＋S 是另存
    assert!(cmds.show("file.saveAs", true));
    chord(&[Control, Shift], "S");
    assert_eq!(*got.borrow(), ["file.save", "file.saveAs"]);
    // 不能按：不回報
    assert!(cmds.enable("file.save", false));
    chord(&[Control], "s");
    assert_eq!(got.borrow().len(), 2);
    assert!(cmds.enable("file.save", true));
    // 取消快捷鍵、換成別的
    assert!(cmds.set_shortcut("file.save", None));
    chord(&[Control], "s");
    assert_eq!(got.borrow().len(), 2);
    assert!(cmds.set_shortcut("file.save", slint::Keys::from_parts(["Control", "K"]).ok()));
    chord(&[Control], "k");
    assert_eq!(*got.borrow(), ["file.save", "file.saveAs", "file.save"]);
    // 標點用名稱：Ctrl＋＋（放大；起是跟著焦點的 view.zoom.in）
    assert!(cmds.show("view.zoom.in", true));
    chord(&[Control], "+");
    assert_eq!(got.borrow().last(), Some(&"view.zoom.in"));

    // ⑧ 勾選（Qt 版的 checkable 與 QActionGroup）：點一下照規則改、選單上的「✓」跟著；程式從別處改也跟著
    let open = |id: &str| {
        let p = path_of(id);
        for t in &p[..p.len() - 1] {
            find(t)
                .unwrap_or_else(|| panic!("找不到「{t}」：{:?}", labels(&ui)))
                .mock_single_click(PointerEventButton::Left);
        }
        *p.last().unwrap()
    };
    let click = |id: &str| {
        let last = open(id);
        find(last)
            .unwrap_or_else(|| panic!("找不到「{last}」：{:?}", labels(&ui)))
            .mock_single_click(PointerEventButton::Left);
    };
    // 打開到那一層、看「✓」有幾個，再按 Esc 關掉
    let marks = |id: &str| {
        open(id);
        let n = labels(&ui).iter().filter(|l| l.as_str() == "✓").count();
        use slint::platform::WindowEvent;
        for _ in 0..4 {
            ui.window().dispatch_event(WindowEvent::KeyPressed {
                text: slint::platform::Key::Escape.into(),
            });
            ui.window().dispatch_event(WindowEvent::KeyReleased {
                text: slint::platform::Key::Escape.into(),
            });
        }
        n
    };
    assert!(cmds.show("tag.tapMode", true));
    got.borrow_mut().clear();
    assert_eq!(marks("tag.tapMode"), 0);
    click("tag.tapMode");
    assert_eq!(*got.borrow(), ["tag.tapMode"]);
    assert!(cmds.is_checked("tag.tapMode"));
    assert_eq!(marks("tag.tapMode"), 1, "勾了之後選單上要有 ✓");
    click("tag.tapMode");
    assert!(!cmds.is_checked("tag.tapMode"));
    assert_eq!(marks("tag.tapMode"), 0);
    // 程式從別處改（例：快捷鍵進了打點模式）
    assert!(cmds.check("tag.tapMode", true));
    assert_eq!(marks("tag.tapMode"), 1, "程式改了狀態，選單要跟著");
    // 互斥的一組（播放速度）：按 1.5× → 1.0× 取消；再按一次 1.5× 不會變成都沒勾
    for s in ["play.speed.100", "play.speed.150"] {
        assert!(cmds.show(s, true));
    }
    assert!(cmds.check("play.speed.100", true));
    assert_eq!(marks("play.speed.100"), 1);
    click("play.speed.150");
    assert!(cmds.is_checked("play.speed.150") && !cmds.is_checked("play.speed.100"));
    assert_eq!(marks("play.speed.150"), 1);
    click("play.speed.150");
    assert!(
        cmds.is_checked("play.speed.150"),
        "一定有一個勾著的一組，再按一次不取消"
    );
    assert_eq!(marks("play.speed.150"), 1);
    assert!(cmds.check("play.speed.100", true));
    assert!(!cmds.is_checked("play.speed.150"));
}
