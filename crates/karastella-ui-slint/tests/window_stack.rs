//! Android 的單一視窗上疊 Studio 與對話框（design/tablet-adaptation §9 A-3）：在 PC 上用「每次都回同一個視窗」的
//! 測試平台模擬 Slint 的 Android 後端，看顯示、疊、關掉之後視窗上的內容是不是對的那一層、畫不畫得出來。
//! 不開視窗、不碰螢幕。這個檔自己一個行程（Slint 的平台一個行程只能設一次）。

use std::rc::Rc;

use i_slint_backend_testing::{AccessibleRole, ElementQuery};
use karastella_ui_slint::window_stack::{self, Hosted};
use karastella_ui_slint::{KStack, StudioNameDialog, StudioSpeedDialog, StudioWindow};
use slint::ComponentHandle;
use slint::platform::software_renderer::{
    MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
};
use slint::platform::{Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::private_unstable_api::re_exports::{VRc, WindowInner};

const W: u32 = 1280;
const H: u32 = 800;

struct OneWindow {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for OneWindow {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }
}

/// 視窗上現在是不是這個元件。
fn on_screen<C: Hosted>(window: &MinimalSoftwareWindow, c: &C) -> bool {
    WindowInner::from_pub(window.window())
        .try_component()
        .is_some_and(|t| VRc::ptr_eq(&t, &c.item_tree()))
}

/// 畫一格，回傳畫出來的像素（確認換上去之後畫得出來、沒有崩潰）。
fn frame(window: &MinimalSoftwareWindow) -> Vec<[u8; 4]> {
    slint::platform::update_timers_and_animations();
    window.request_redraw();
    let mut buf = vec![PremultipliedRgbaColor::default(); (W * H) as usize];
    window.draw_if_needed(|r| {
        r.render(&mut buf, W as usize);
    });
    buf.iter()
        .map(|p| [p.red, p.green, p.blue, p.alpha])
        .collect()
}

#[test]
fn dialogs_stack_on_the_single_window() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(OneWindow {
        window: window.clone(),
    }))
    .expect("設平台");
    window.set_size(slint::PhysicalSize::new(W, H));
    window_stack::single_window(true);

    // 最底下：沒經過 window_stack 顯示的畫面（Android 上是播放器）
    let main = StudioWindow::new().expect("主視窗");
    main.show().expect("顯示主視窗");
    let base = frame(&window);
    assert!(on_screen(&window, &main));
    assert_eq!(window_stack::depth(), 0);
    window_stack::remember_base();

    // 先建好、顯示前就碰了 window 的對話框（例如慣例 Profile 的管理視窗）會把畫面換掉；底層照登記的算
    let eager = StudioNameDialog::new().expect("先建好的對話框");
    let _ = eager.window();
    assert!(
        on_screen(&window, &eager),
        "碰 window() 就換上去（Slint 的 Android 後端也是這樣）"
    );

    // 疊第一層
    let speed = StudioSpeedDialog::new().expect("速度");
    speed.set_window_title("速度".into());
    window_stack::show(&speed).expect("顯示速度");
    assert!(on_screen(&window, &speed), "顯示後換上對話框");
    assert_eq!(window_stack::depth(), 1);
    assert!(
        window_stack::stacked(),
        "有疊：Java 的返回鍵問得到（改成關最上面那一層、不關 App）"
    );
    assert!(window_stack::is_visible(&speed));
    assert!(window_stack::is_visible(&main), "底下那層還在疊裡");
    assert_ne!(frame(&window), base, "畫出來的是對話框");

    // 疊第二層，再關掉：回到第一層
    let name = StudioNameDialog::new().expect("名稱");
    window_stack::show(&name).expect("顯示名稱");
    assert!(on_screen(&window, &name));
    assert_eq!(window_stack::depth(), 2);
    frame(&window);
    window_stack::hide(&name).expect("關名稱");
    assert!(on_screen(&window, &speed), "關掉第二層回到第一層");
    assert!(!window_stack::is_visible(&name));
    assert_eq!(window_stack::depth(), 1);

    // 換回某一層時叫它登記的事（編輯器把鍵盤焦點放回歌詞表）：只在真的換回去時叫
    let back = Rc::new(std::cell::Cell::new(0));
    let b = back.clone();
    window_stack::on_return(&speed, move || b.set(b.get() + 1));
    // 最底下那一層（播放器）另外登記：全部關掉才叫
    let bottom = Rc::new(std::cell::Cell::new(0));
    let b = bottom.clone();
    window_stack::on_base_return(move || b.set(b.get() + 1));
    window_stack::show(&name).expect("疊名稱");
    assert_eq!(back.get(), 0);
    window_stack::hide(&name).expect("關名稱");
    assert_eq!(back.get(), 1, "換回速度那一層");
    assert_eq!(bottom.get(), 0, "下面還有一層，不算回到最底下");

    // 關掉一個不在最上面的：畫面不動
    window_stack::show(&name).expect("再顯示名稱");
    window_stack::hide(&speed).expect("關底下的速度");
    assert!(on_screen(&window, &name), "關的不是最上面那一個，畫面不換");
    assert_eq!(back.get(), 1);
    assert_eq!(window_stack::depth(), 1);

    // 同一個再顯示一次：不會疊兩份
    window_stack::show(&name).expect("重複顯示");
    assert_eq!(window_stack::depth(), 1);

    // 全部關掉：回到最底下，而且畫得跟一開始一樣
    window_stack::hide(&name).expect("關名稱");
    assert!(on_screen(&window, &main), "全部關掉回到最底下");
    assert_eq!(bottom.get(), 1, "換回最底下那一層");
    assert_eq!(window_stack::depth(), 0);
    assert!(!window_stack::stacked(), "沒有疊：返回鍵照播放器原本的處理");
    assert!(window_stack::is_visible(&main));
    assert_eq!(frame(&window), base, "回到最底下，畫面和一開始相同");

    // 先收到一旁（Studio 開著時打開播放器裡的設定頁）：露出最底下、返回鍵照沒有疊處理；放回來順序不變
    window_stack::show(&speed).expect("疊速度");
    window_stack::show(&name).expect("疊名稱");
    assert!(window_stack::set_aside());
    assert!(on_screen(&window, &main) && !window_stack::stacked());
    assert!(!window_stack::close_top(), "返回鍵交給最底下那一層");
    assert!(window_stack::is_visible(&speed) && window_stack::is_visible(&name));
    assert!(!window_stack::set_aside(), "已經收起來了");
    window_stack::bring_back();
    assert!(on_screen(&window, &name) && window_stack::depth() == 2);
    // 收著的時候關掉其中一個、又疊了別的：放回來時墊在下面
    assert!(window_stack::set_aside());
    window_stack::hide(&name).expect("關收著的名稱");
    window_stack::show(&eager).expect("收著時又疊一個");
    window_stack::bring_back();
    assert!(on_screen(&window, &eager) && window_stack::depth() == 2);
    window_stack::hide(&eager).expect("關上面的");
    assert!(on_screen(&window, &speed), "下面是收過的那一個");
    window_stack::hide(&speed).expect("關速度");
    assert!(on_screen(&window, &main) && window_stack::depth() == 0);
    window_stack::bring_back();
    assert!(on_screen(&window, &main), "沒有收著的就什麼都不做");

    // 關掉之後重開同一個對話框：照樣換上去
    window_stack::show(&speed).expect("重開速度");
    assert!(on_screen(&window, &speed));
    window_stack::hide(&speed).expect("關速度");
    assert!(on_screen(&window, &main));

    // 對話框被丟掉（關之前就沒人拿著）：疊裡的紀錄自己失效，關不掉的不會卡住
    {
        let temp = StudioNameDialog::new().expect("暫時的名稱");
        window_stack::show(&temp).expect("顯示暫時的");
        window_stack::show(&speed).expect("疊速度");
        assert_eq!(window_stack::depth(), 2);
    }
    window_stack::hide(&speed).expect("關速度");
    // 暫時的那一個已經沒人拿著（視窗記住的是最後顯示的速度）：跳過它，直接回到最底下
    assert!(on_screen(&window, &main), "失效的那層跳過");
    assert_eq!(window_stack::depth(), 0);
    frame(&window);

    // 對話框疊上來的樣子：照 PC 的大小置中，四周是底下那一層的截圖變暗
    window_stack::show(&speed).expect("速度");
    let ks = speed.global::<KStack>();
    assert!(ks.get_stacked(), "疊上來的樣子");
    assert!(
        (ks.get_width() - 300.0).abs() < 0.5,
        "照 PC 的建議寬度（300 px）：{}",
        ks.get_width()
    );
    let px = frame(&window);
    let lum = |p: [u8; 4]| u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]);
    let corner = |buf: &[[u8; 4]]| buf[(4 * W + 4) as usize];
    assert!(
        lum(corner(&px)) < lum(corner(&base)) || lum(corner(&base)) < 30,
        "四角是變暗的底圖：{:?} 對 {:?}",
        corner(&px),
        corner(&base)
    );

    // 標題列的 ✕：照這一層的關閉處理
    speed.global::<KStack>().invoke_close();
    assert!(on_screen(&window, &main), "✕ 關掉回到底下");
    assert_eq!(window_stack::depth(), 0);

    // 關閉處理說「不要關」：✕ 與返回鍵都不關
    window_stack::on_close(&speed, || slint::CloseRequestResponse::KeepWindowShown);
    window_stack::show(&speed).expect("速度");
    assert!(window_stack::close_top(), "有疊：返回鍵由疊處理");
    assert!(on_screen(&window, &speed), "關閉處理說不要關");
    speed.global::<KStack>().invoke_close();
    assert!(on_screen(&window, &speed));

    // 換成會關的處理（例：Studio 問完未存變更）：處理裡算一次、關掉
    let asked = Rc::new(std::cell::Cell::new(0));
    let a2 = asked.clone();
    window_stack::on_close(&speed, move || {
        a2.set(a2.get() + 1);
        slint::CloseRequestResponse::HideWindow
    });
    assert!(window_stack::close_top());
    assert_eq!(asked.get(), 1);
    assert!(on_screen(&window, &main));
    assert!(!window_stack::stacked(), "返回鍵關掉最後一層後不算有疊");
    assert!(!window_stack::close_top(), "沒有疊：返回鍵交給播放器");

    // 返回鍵先關開著的下拉：點開工具列的速度下拉，第一下只關下拉，第二下才交給播放器
    let popups = || WindowInner::from_pub(window.window()).active_popups().len();
    // 位置照元件找、不寫死座標（Linux 的系統字型寬度不同，工具列會位移；測試環境抓到）
    let speed = ElementQuery::from_root(&main)
        .match_accessible_role(AccessibleRole::Combobox)
        .find_all()
        .into_iter()
        .find(|e| e.accessible_value().is_some_and(|v| v.ends_with('×')))
        .expect("工具列的速度下拉");
    let (p, s) = (speed.absolute_position(), speed.size());
    let at = slint::LogicalPosition::new(p.x + s.width / 2.0, p.y + s.height / 2.0);
    window.window().dispatch_event(WindowEvent::PointerPressed {
        position: at,
        button: PointerEventButton::Left,
    });
    window
        .window()
        .dispatch_event(WindowEvent::PointerReleased {
            position: at,
            button: PointerEventButton::Left,
        });
    frame(&window);
    assert_eq!(popups(), 1, "點工具列的速度下拉會開出來");
    assert!(window_stack::close_top(), "有下拉：返回鍵先關下拉");
    assert_eq!(popups(), 0);
    assert!(on_screen(&window, &main));
    assert!(!window_stack::close_top(), "下拉關了、也沒有疊：交給播放器");

    // 文字框拿著焦點（螢幕鍵盤已收起）：返回鍵先送一次 Esc 給那一層（照 PC 的規則取消），不直接關；
    // 送過還在打字（這裡的取消不關、焦點沒離開）時，下一下照常關（Android 平板：原地改字開著時第二下關掉整個 Studio）
    let name = StudioNameDialog::new().expect("名稱");
    let cancels = Rc::new(std::cell::Cell::new(0));
    let c2 = cancels.clone();
    name.on_cancel(move || c2.set(c2.get() + 1));
    let closes = Rc::new(std::cell::Cell::new(0));
    let c3 = closes.clone();
    window_stack::on_close(&name, move || {
        c3.set(c3.get() + 1);
        slint::CloseRequestResponse::HideWindow
    });
    window_stack::show(&name).expect("名稱");
    window
        .window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    frame(&window);
    let field = ElementQuery::from_root(&name)
        .match_accessible_role(AccessibleRole::TextInput)
        .find_first()
        .expect("名稱的文字框");
    let (p, s) = (field.absolute_position(), field.size());
    let at = slint::LogicalPosition::new(p.x + s.width / 2.0, p.y + s.height / 2.0);
    window.window().dispatch_event(WindowEvent::PointerPressed {
        position: at,
        button: PointerEventButton::Left,
    });
    window
        .window()
        .dispatch_event(WindowEvent::PointerReleased {
            position: at,
            button: PointerEventButton::Left,
        });
    frame(&window);
    assert!(window_stack::typing_now(), "點了文字框＝在打字");
    assert!(window_stack::close_top(), "在打字：返回鍵由疊處理");
    assert_eq!(
        (cancels.get(), closes.get()),
        (1, 0),
        "第一下送 Esc＝對話框自己取消，不走關閉處理"
    );
    assert!(on_screen(&window, &name));
    assert!(window_stack::close_top());
    assert_eq!(closes.get(), 1, "送過 Esc 還在打字：第二下照常關");
    assert!(on_screen(&window, &main));
    assert!(!window_stack::typing_now(), "關掉那一層＝不算在打字");

    // 那一層自己的返回鍵處理：處理了（回真）就不關；沒處理才照關閉處理關（Studio 收起原地改字，Android 平板）
    let sp2 = StudioSpeedDialog::new().expect("速度");
    let backs = Rc::new(std::cell::Cell::new(0));
    let b2 = backs.clone();
    window_stack::on_back(&sp2, move || {
        b2.set(b2.get() + 1);
        b2.get() == 1
    });
    window_stack::show(&sp2).expect("速度");
    assert!(window_stack::close_top());
    assert_eq!(backs.get(), 1);
    assert!(on_screen(&window, &sp2), "第一下：那一層自己處理了，不關");
    assert!(window_stack::close_top());
    assert_eq!(backs.get(), 2);
    assert!(on_screen(&window, &main), "第二下：沒處理，照常關");

    keyboard_and_arrows_in_dialogs(&window);
    assert!(on_screen(&window, &main));

    menu_items_work_while_typing(&window);

    a_press_that_opens_a_dialog_is_not_a_long_press(&window);

    // PC 模式：直接 show／hide，不記疊
    window_stack::single_window(false);
    assert_eq!(window_stack::depth(), 0);
}

/// 螢幕鍵盤現在該不該開著（最後一次通知）。
static KEYBOARD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 遙控器在對話框裡：方向鍵經過文字框不叫螢幕鍵盤、按確定才叫；經過下拉選單不換選項、按確定是打開它；
/// 換了一層之後都重新算（關掉停在文字框上的對話框，下一個照樣叫得出鍵盤）。
fn keyboard_and_arrows_in_dialogs(window: &MinimalSoftwareWindow) {
    use slint::platform::Key;
    use std::sync::atomic::Ordering;
    let on = || KEYBOARD.load(Ordering::Relaxed);
    let settle = || {
        for _ in 0..4 {
            frame(window);
        }
    };
    let press = |k: Key| {
        window.dispatch_event(WindowEvent::KeyPressed { text: k.into() });
        window.dispatch_event(WindowEvent::KeyReleased { text: k.into() });
        settle();
    };
    window_stack::set_typing_hook(|x| KEYBOARD.store(x, Ordering::Relaxed));

    let find = karastella_ui_slint::StudioFindDialog::new().expect("尋找");
    find.set_scopes([slint::SharedString::from("一"), "二".into(), "三".into()][..].into());
    let went = Rc::new(std::cell::Cell::new(0));
    let w = went.clone();
    find.on_find_next(move || w.set(w.get() + 1));
    let open_find = || {
        window_stack::show(&find).expect("顯示尋找");
        find.invoke_focus_query();
        settle();
    };
    open_find();
    assert!(on(), "一打開就停在文字框：叫出螢幕鍵盤");
    window_stack::hide(&find).expect("關尋找");
    settle();
    assert!(!on() && !window_stack::typing_now());

    // 上一個是停在文字框上關掉的：下一個走到文字框，照樣知道有沒有在打字
    let name = StudioNameDialog::new().expect("名稱");
    window_stack::show(&name).expect("顯示名稱");
    settle();
    press(Key::DownArrow);
    assert!(window_stack::typing_now(), "方向鍵走到文字框");
    assert!(!on(), "只是走到：不叫螢幕鍵盤");
    press(Key::Return);
    assert!(on(), "按確定才叫");
    // 走到文字框之後直接關掉：下一個對話框不受影響
    press(Key::DownArrow);
    window_stack::hide(&name).expect("關名稱");
    settle();
    assert!(!on());
    open_find();
    assert!(on(), "換了一層，方向鍵的事不算數");

    // 拿著焦點的元件不見了（清單重建）：方向鍵還走得動，不是只剩返回
    window_stack::hide(&find).expect("關尋找");
    settle();
    name.set_check_text("一併".into());
    window_stack::show(&name).expect("顯示名稱");
    settle();
    press(Key::DownArrow);
    press(Key::DownArrow);
    assert!(!window_stack::typing_now(), "停在勾選框上");
    name.set_check_text(slint::SharedString::new());
    // 先重畫一次，勾選框才真的不見；之後等計時器看到
    settle();
    std::thread::sleep(std::time::Duration::from_millis(200));
    settle();
    press(Key::DownArrow);
    assert!(window_stack::typing_now(), "從頭走起，又到了文字框");
    window_stack::hide(&name).expect("關名稱");
    settle();

    // 走一圈：每一站都看得出來，不停在對話框的按鍵層（文字框、確定、取消、文字框）
    let speed = StudioSpeedDialog::new().expect("速度");
    window_stack::show(&speed).expect("顯示速度");
    settle();
    assert!(
        !window_stack::typing_now(),
        "剛打開：不停在文字框，不叫鍵盤"
    );
    for (k, typing) in [
        (Key::DownArrow, true),
        (Key::DownArrow, false),
        (Key::DownArrow, false),
        (Key::DownArrow, true),
        (Key::UpArrow, false),
        (Key::UpArrow, false),
        (Key::UpArrow, true),
    ] {
        press(k);
        assert_eq!(window_stack::typing_now(), typing, "{k:?}");
    }
    window_stack::hide(&speed).expect("關速度");
    settle();

    // 比畫面高的對話框（電視）：走到畫面外的按鈕時整個往上移，走回第一個時回到原位
    window.set_size(slint::PhysicalSize::new(960, 540));
    let align = karastella_ui_slint::StudioAlignDialog::new().expect("多版本對齊");
    align.set_close_text("關閉".into());
    align.set_add_files_text("加入檔案".into());
    window_stack::show(&align).expect("顯示多版本對齊");
    settle();
    // 捲到畫面外的找不到
    let place = |label: &str| {
        ElementQuery::from_root(&align)
            .match_accessible_role(AccessibleRole::Button)
            .find_all()
            .into_iter()
            .find(|e| e.accessible_label().is_some_and(|l| l == label))
            .map(|e| (e.absolute_position().y, e.size().height))
    };
    // 焦點那一格的上緣（視窗座標）
    let spot = || {
        let inner = WindowInner::from_pub(window.window());
        let item = inner.focus_item.borrow().upgrade();
        item.map(|i| i.map_to_window(i.geometry().origin).y)
    };
    let wait = || {
        // 捲動有動畫：位置不再變了才算走完（電腦很忙時動畫走得慢，固定等一段時間會量到一半）
        let mut last = None;
        for i in 0..100 {
            std::thread::sleep(std::time::Duration::from_millis(40));
            settle();
            let now = spot();
            if i >= 8 && now == last {
                break;
            }
            last = now;
        }
    };
    let first = place("加入檔案");
    assert!(first.is_some());
    assert_eq!(place("關閉"), None, "一開始在畫面外");
    press(Key::UpArrow);
    wait();
    let (y, h) = place("關閉").expect("走到就看得到");
    assert!(y > 0.0 && y + h <= 540.0, "整顆看得到：{y}＋{h}");
    press(Key::DownArrow);
    wait();
    assert_eq!(place("加入檔案"), first, "第一個：回到原位");
    // 一直往下走一圈：每一站都在畫面裡，畫面外的沒有被略過，走得回第一個
    let focus = || {
        let inner = WindowInner::from_pub(window.window());
        let item = inner.focus_item.borrow().upgrade();
        item.expect("有焦點")
    };
    let home = focus();
    let mut stops = 0;
    loop {
        press(Key::DownArrow);
        wait();
        stops += 1;
        let now = focus();
        let area = now.geometry();
        let top = now.map_to_window(area.origin).y;
        assert!(
            top >= 0.0 && top + area.size.height <= 540.0,
            "第 {stops} 站在畫面裡：{top}"
        );
        if now == home {
            break;
        }
        assert!(stops < 30, "走得回第一個");
    }
    assert_eq!(place("加入檔案"), first);
    // 加入檔案、加入資料夾、含子資料夾、兩個清單、輸出位置、關閉
    assert_eq!(stops, 7);
    // 移上來的時候螢幕鍵盤打開：再往上移到鍵盤上面，兩種不會多移；收起來回到剛才的位置
    let field = || {
        let item = focus();
        let area = item.geometry();
        let top = item.map_to_window(area.origin).y;
        (top, top + area.size.height)
    };
    press(Key::UpArrow);
    press(Key::UpArrow);
    wait();
    let before = field();
    assert!(window_stack::typing_now(), "停在輸出位置");
    let keyboard = |y: f32, h: f32| {
        window.window().set_virtual_keyboard(
            slint::LogicalPosition::new(0.0, y),
            slint::LogicalSize::new(960.0, h),
            i_slint_core::InternalToken,
        );
    };
    keyboard(300.0, 240.0);
    press(Key::Return);
    wait();
    let (top, bottom) = field();
    assert!(
        top > 0.0 && bottom <= 300.0 && bottom > 240.0,
        "剛好在鍵盤上面：{top}～{bottom}"
    );
    keyboard(540.0, 0.0);
    wait();
    let after = field();
    // 捲動區自己也會用動畫把焦點捲進來，走到一半就被我們的移動蓋掉：停的地方會差兩三個像素（一列是 48）
    assert!(
        (after.0 - before.0).abs() < 6.0,
        "鍵盤收起來：回到剛才的位置（{before:?} → {after:?}）"
    );
    window_stack::hide(&align).expect("關多版本對齊");

    // 內容放得下的對話框：鍵盤打開時往上移，收起來之後會回到原位
    window_stack::show(&name).expect("顯示名稱");
    settle();
    press(Key::DownArrow);
    wait();
    assert!(window_stack::typing_now(), "停在文字框");
    let before = field();
    keyboard(200.0, 340.0);
    press(Key::Return);
    wait();
    let (top, bottom) = field();
    assert!(
        top > 0.0 && bottom <= 200.0 && top < before.0,
        "移到鍵盤上面：{before:?} → {top}～{bottom}"
    );
    keyboard(540.0, 0.0);
    wait();
    let after = field();
    assert!(
        (after.0 - before.0).abs() < 0.5,
        "鍵盤收起來：回到原位（{before:?} → {after:?}）"
    );
    window_stack::hide(&name).expect("關名稱");
    settle();

    // 曲目資訊的內容不是排版決定大小的：同樣走得到最下面的按鈕，底色蓋到最下面
    let meta = karastella_ui_slint::StudioMetaDialog::new().expect("曲目資訊");
    // 標籤長到要換行
    let label = slint::SharedString::from("アーティスト（1 行に 1 人）：");
    meta.set_text(karastella_ui_slint::MetaText {
        name: label.clone(),
        display: label.clone(),
        artists: label.clone(),
        album: label.clone(),
        credits: label,
        cancel: "キャンセル".into(),
        apply: "適用".into(),
        add: "行を追加".into(),
        ..Default::default()
    });
    window_stack::show(&meta).expect("顯示曲目資訊");
    settle();
    press(Key::UpArrow);
    wait();
    let (top, bottom) = field();
    assert!(
        top > 0.0 && bottom <= 540.0 - 16.0,
        "按鈕和下面的留白都看得到：{top}～{bottom}"
    );
    // 停在下面的欄位、鍵盤開著：直接跳到上面那一格，看得到
    press(Key::UpArrow);
    press(Key::UpArrow);
    wait();
    for _ in 0..12 {
        if window_stack::typing_now() {
            break;
        }
        press(Key::UpArrow);
        wait();
    }
    assert!(window_stack::typing_now(), "最下面的文字框");
    keyboard(300.0, 240.0);
    press(Key::Return);
    wait();
    for n in 0..4 {
        let (top, bottom) = field();
        assert!(
            top > -1.0 && bottom <= 300.0,
            "第 {n} 格在鍵盤上面看得到：{top}～{bottom}"
        );
        press(Key::Backtab);
        wait();
    }
    keyboard(540.0, 0.0);
    wait();
    // 左欄放不下時只有左欄捲：Tab 走到的每一格都看得到，「套用」一直在同一個地方
    let row = |role| karastella_ui_slint::CreditRow {
        role,
        label: "".into(),
        value: "名".into(),
    };
    meta.set_roles([slint::SharedString::from("作詞"), "作曲".into()][..].into());
    meta.set_credits([row(0), row(1), row(0), row(1), row(0)][..].into());
    settle();
    let apply = || {
        let b = ElementQuery::from_root(&meta)
            .match_accessible_role(AccessibleRole::Button)
            .find_all()
            .into_iter()
            .find(|b| b.accessible_label().as_deref() == Some("適用"))
            .expect("套用");
        let y = b.absolute_position().y;
        (y, y + b.size().height)
    };
    let fixed = apply();
    assert!(
        fixed.0 > 0.0 && fixed.1 <= 540.0 - 16.0,
        "套用看得到：{fixed:?}"
    );
    let mut tops = Vec::new();
    for n in 0..30 {
        press(Key::Tab);
        wait();
        let (top, bottom) = field();
        assert!(
            top > -1.0 && bottom <= 540.0 - 16.0,
            "第 {n} 格看得到：{top}～{bottom}"
        );
        assert_eq!(apply(), fixed, "第 {n} 格：套用沒有跟著捲");
        tops.push(top);
    }
    tops.dedup();
    assert!(tops.len() > 6, "真的走過很多格：{tops:?}");
    window_stack::hide(&meta).expect("關曲目資訊");
    window.set_size(slint::PhysicalSize::new(W, H));
    settle();

    // 下拉選單
    settle();
    window_stack::show(&find).expect("顯示尋找");
    settle();
    press(Key::DownArrow);
    assert!(window_stack::typing_now() && !on());
    press(Key::DownArrow);
    assert!(!window_stack::typing_now(), "離開文字框、停在下拉選單上");
    press(Key::Return);
    assert_eq!(went.get(), 0, "確定是打開選單，不是按主要按鈕");
    assert!(window_stack::close_top(), "返回鍵先關打開的選單");
    settle();
    assert!(on_screen(window, &find));
    press(Key::DownArrow);
    assert_eq!(find.get_scope_index(), 0, "只是經過，選項不變");
    // 開著一會兒再選：焦點沒有被搶走，選完還在這個下拉上
    press(Key::UpArrow);
    press(Key::Return);
    std::thread::sleep(std::time::Duration::from_millis(200));
    settle();
    press(Key::DownArrow);
    press(Key::Return);
    assert_eq!((find.get_scope_index(), went.get()), (1, 0));
    std::thread::sleep(std::time::Duration::from_millis(200));
    settle();
    press(Key::UpArrow);
    assert!(window_stack::typing_now(), "下拉的上一個是文字框");
    window_stack::hide(&find).expect("關尋找");
    settle();
}

/// 打字的框有焦點時，選單列打開之後焦點離開、選單的內容跟著變（「復原」的快捷鍵放回去、名稱換了）：
/// 第一次點的那一項就要有作用（改完字點「儲存專案」沒有存到）。收起來之後才換上新的內容。
fn menu_items_work_while_typing(window: &MinimalSoftwareWindow) {
    use karastella_ui_slint::StudioCommands;
    use karastella_ui_slint::studio_menus::Commands;
    use std::cell::RefCell;
    let settle = || {
        for _ in 0..4 {
            frame(window);
        }
    };
    let click = |x: f32, y: f32| {
        let position = slint::LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        let w = window.window();
        w.dispatch_event(WindowEvent::PointerPressed { position, button });
        w.dispatch_event(WindowEvent::PointerReleased { position, button });
        settle();
    };
    window_stack::single_window(true);
    let ui = StudioWindow::new().expect("主視窗");
    let ran: Rc<RefCell<Vec<&'static str>>> = Rc::default();
    let r = ran.clone();
    let commands = Rc::new(Commands::attach(&ui, move |id| r.borrow_mut().push(id)));
    assert!(commands.show("edit.undo", true) && commands.show("edit.find", true));
    let c = commands.clone();
    ui.on_lend_undo(move |typing| {
        c.lend_undo(typing);
        // 改的字套用了：名稱與能不能按也變
        c.set_step_names(if typing { "" } else { "：改字" }, "");
        c.enable("edit.undo", !typing);
    });
    window_stack::show(&ui).expect("顯示");
    ui.set_source_text("甲".into());
    ui.set_source_mode(true);
    window
        .window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    settle();
    let name = || ui.global::<StudioCommands>().get_undo_name();
    assert_eq!(name(), "", "停在打字的框");
    let popup = || {
        let inner = WindowInner::from_pub(window.window());
        let p = inner.active_popups();
        p.iter()
            .find_map(|p| match &p.location {
                i_slint_core::window::PopupWindowLocation::ChildWindow(at) => {
                    let g = VRc::borrow_pin(&p.component).as_ref().item_geometry(0);
                    Some((at.x + g.origin.x, at.y + g.origin.y, g.width(), g.height()))
                }
                _ => None,
            })
            .expect("選單開著")
    };
    for n in 0..2 {
        // 選單列只有「編輯」
        click(20.0, 12.0);
        assert!(
            window_stack::popup_open(window.window()),
            "第 {n} 次：打開選單"
        );
        settle();
        assert_eq!(name(), "", "選單開著時內容不變");
        assert!(commands.is_enabled("edit.undo"), "程式看到的是現在的");
        // 最後一項：尋找
        let (x, y, w, h) = popup();
        click(x + w / 2.0, y + h - 14.0);
        assert!(!window_stack::popup_open(window.window()));
        assert_eq!(*ran.borrow(), ["edit.find"], "第 {n} 次：點了就做");
        ran.borrow_mut().clear();
    }
    // 動態子選單：選單開著時清單變了，按下時拿到的是畫面上那一份，現在的是新的——接的人比得出來
    let item = |t: &str| karastella_ui_slint::DynItem {
        title: t.into(),
        enabled: true,
        checkable: false,
        checked: false,
    };
    let picks = Rc::new(RefCell::new(Vec::new()));
    let (p, c) = (picks.clone(), commands.clone());
    Commands::on_dynamic(&ui, move |menu, j, picked| {
        p.borrow_mut()
            .push((j, picked == Some(c.dynamic_titles(menu))));
    });
    let device = "menu.play.device";
    let d = karastella_ui_slint::studio_menus::dynamic_menus()
        .iter()
        .position(|m| *m == device)
        .and_then(|d| i32::try_from(d).ok())
        .expect("輸出裝置");
    commands.set_dynamic(device, vec![item("一"), item("二")]);
    let pick = || {
        ui.global::<StudioCommands>().invoke_dynamic_activated(d, 1);
        settle();
        picks.borrow_mut().pop()
    };
    assert_eq!(pick(), Some((1, true)), "清單沒變");
    click(20.0, 12.0);
    commands.set_dynamic(device, vec![item("二")]);
    assert_eq!(pick(), Some((1, false)), "畫面上的還是舊的，內容已經換了");
    assert!(window_stack::close_top());

    // 選單列的每一個選單，第一層的每一項：打字的框有焦點時，點一次就要有作用
    let leaves: Vec<&str> = karastella_ui_slint::studio_menus::MENUBAR
        .iter()
        .filter_map(|n| match n {
            karastella_ui_slint::studio_menus::Node::Menu(m) => Some(m),
            _ => None,
        })
        .flat_map(|m| m.children.iter())
        .filter_map(|n| match n {
            karastella_ui_slint::studio_menus::Node::Item(id, _) => Some(*id),
            _ => None,
        })
        // 上面讓它在打字時不能按
        .filter(|id| *id != "edit.undo")
        .collect();
    for id in &leaves {
        commands.show(id, true);
    }
    // 這裡看的是點了有沒有反應，不收進「更多」（收起來的每一項在 phone_menus.rs）
    ui.global::<StudioCommands>().set_menu_room(100_000.0);
    settle();
    let quick = |x: f32, y: f32| {
        let position = slint::LogicalPosition::new(x, y);
        let button = PointerEventButton::Left;
        let w = window.window();
        for event in [
            WindowEvent::PointerPressed { position, button },
            WindowEvent::PointerReleased { position, button },
        ] {
            w.dispatch_event(event);
            slint::platform::update_timers_and_animations();
        }
        slint::platform::update_timers_and_animations();
    };
    let mut done = std::collections::BTreeSet::new();
    let mut last = -1.0;
    for x in (10..900).step_by(20).map(|x| x as f32) {
        quick(x, 12.0);
        if !window_stack::popup_open(window.window()) {
            continue;
        }
        let (left, top, w, h) = popup();
        window_stack::close_top();
        if (left - last).abs() < 1.0 {
            continue;
        }
        last = left;
        let mut y = top + 6.0;
        while y < top + h {
            slint::platform::update_timers_and_animations();
            assert_eq!(name(), "", "停在打字的框");
            quick(x, 12.0);
            quick(left + w / 2.0, y);
            done.extend(ran.borrow_mut().drain(..));
            while window_stack::popup_open(window.window()) {
                window_stack::close_top();
            }
            y += 12.0;
        }
    }
    let missed: Vec<_> = leaves.iter().filter(|id| !done.contains(*id)).collect();
    assert!(missed.is_empty(), "點了沒反應：{missed:?}");

    // 收起來、焦點也離開了打字的框：換上新的
    ui.invoke_focus_table();
    std::thread::sleep(std::time::Duration::from_millis(60));
    settle();
    assert_eq!(name(), "：改字");
    window_stack::hide(&ui).expect("關掉");
}

/// 按下的那一刻開了對話框（改字要先看影響預覽）：放開的事件送到對話框去，底下那一層不知道手指放開了。
/// 時間到了不能照樣跳出右鍵選單，對話框關掉之後也不能補跳。
fn a_press_that_opens_a_dialog_is_not_a_long_press(window: &MinimalSoftwareWindow) {
    use karastella_ui_slint::{Kit, StudioContext, StudioTable, studio_table};
    use std::cell::Cell;
    let settle = || {
        for _ in 0..4 {
            frame(window);
        }
    };
    let hold = || {
        std::thread::sleep(std::time::Duration::from_millis(650));
        settle();
    };
    window_stack::single_window(true);
    let ui = StudioWindow::new().expect("主視窗");
    ui.global::<Kit>().set_touch(true);
    let song = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/formats/a2/016-ruby.lrc");
    let s = studio_table::open(&song, None, None).expect("開得起來");
    ui.global::<StudioTable>().set_rows(studio_table::rows(&s));
    let menus = Rc::new(Cell::new(0));
    let n = menus.clone();
    ui.global::<StudioContext>().on_prepare(move |_, _, _, _| {
        n.set(n.get() + 1);
        slint::SharedString::default()
    });
    let preview = StudioNameDialog::new().expect("對話框");
    let opens = Rc::new(Cell::new(false));
    let (o, d) = (opens.clone(), preview.as_weak());
    ui.global::<StudioTable>().on_unit_clicked(move |_, _, _| {
        if let Some(d) = d.upgrade().filter(|_| o.get()) {
            window_stack::show(&d).expect("疊上來");
        }
    });
    window_stack::show(&ui).expect("顯示");
    settle();
    let e = ElementQuery::from_root(&ui)
        .match_predicate(|e| e.accessible_label().is_some_and(|l| l == "漢"))
        .find_first()
        .expect("單位「漢」");
    let (at, size) = (e.absolute_position(), e.size());
    let position = slint::LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
    let button = PointerEventButton::Left;
    let send = |e| window.window().dispatch_event(e);

    // 對照：沒有開對話框，按住就是右鍵
    send(WindowEvent::PointerPressed { position, button });
    hold();
    assert_eq!(menus.get(), 1, "按住不放＝右鍵選單");
    send(WindowEvent::PointerReleased { position, button });

    opens.set(true);
    send(WindowEvent::PointerPressed { position, button });
    assert!(on_screen(window, &preview), "按下就開了對話框");
    send(WindowEvent::PointerReleased { position, button });
    hold();
    assert_eq!(menus.get(), 1, "對話框開著，不跳出底下那一層的選單");
    window_stack::hide(&preview).expect("關掉");
    assert!(on_screen(window, &ui));
    hold();
    assert_eq!(menus.get(), 1, "關掉對話框之後也不補跳");

    // 按在行號上（整列那一塊是放開才算點一下）、對話框接著開了：放開送到對話框去，底下不算點過
    let rows = Rc::new(Cell::new(0));
    let n = rows.clone();
    (ui.global::<StudioTable>()).on_row_clicked(move |_| n.set(n.get() + 1));
    let number = slint::LogicalPosition::new(at.x.min(20.0), position.y);
    let press = |p| {
        send(WindowEvent::PointerPressed {
            position: p,
            button,
        });
    };
    let release = |p| {
        send(WindowEvent::PointerReleased {
            position: p,
            button,
        });
    };
    press(number);
    release(number);
    assert_eq!(rows.get(), 1, "對照：點一下行號");
    press(number);
    window_stack::show(&preview).expect("疊上來");
    release(number);
    settle();
    window_stack::hide(&preview).expect("關掉");
    settle();
    assert_eq!(rows.get(), 1, "放開送到對話框去了，不算點一下");

    // 之後照常
    opens.set(false);
    send(WindowEvent::PointerPressed { position, button });
    hold();
    assert_eq!(menus.get(), 2, "下一次按住照常");
    send(WindowEvent::PointerReleased { position, button });
}
